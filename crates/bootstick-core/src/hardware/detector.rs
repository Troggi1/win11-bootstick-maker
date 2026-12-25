//! Hardware analysis and PC identity detection using Win32 APIs, DXGI, WMI, registry, and `sysinfo`.

use chrono::Utc;
use serde::Deserialize;
use std::collections::HashSet;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::SystemInformation::{
    FirmwareTypeBios, FirmwareTypeUefi, GetFirmwareType, FIRMWARE_TYPE,
};

use crate::error::Result;
use crate::hardware::pnp_check::{problem_code_description, query_problem_devices};
use crate::model::hardware::*;
use crate::system::{registry, utf16_z_to_string, wmi_helper};
use crate::usb::{to_gib, GIB, MIB};

const BASIC_DISPLAY_ID: &str = r"DISPLAY\BASIC";

fn set_non_empty(dst: &mut String, raw: Option<&str>) {
    if let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        *dst = s.into();
    }
}

fn q<T: for<'a> Deserialize<'a>>(wmi: &wmi::WMIConnection, sql: &str) -> Vec<T> {
    wmi.raw_query(sql).unwrap_or_default()
}

fn query_baseboard_and_uuid(
    wmi: &wmi::WMIConnection,
    mb: &mut MotherboardInfo,
    uuid: &mut Option<String>,
) {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct BB {
        manufacturer: Option<String>,
        product: Option<String>,
    }
    if let Some(b) = q::<BB>(wmi, "SELECT Manufacturer, Product FROM Win32_BaseBoard").first() {
        set_non_empty(&mut mb.manufacturer, b.manufacturer.as_deref());
        set_non_empty(&mut mb.product, b.product.as_deref());
    }
    #[derive(Deserialize)]
    struct SP {
        #[serde(rename = "UUID")]
        uuid: Option<String>,
    }
    if let Some(u) = q::<SP>(wmi, "SELECT UUID FROM Win32_ComputerSystemProduct")
        .first()
        .and_then(|f| f.uuid.as_deref())
    {
        *uuid = sanitize_system_uuid(u);
    }
}

fn default_motherboard() -> MotherboardInfo {
    let mut mb = MotherboardInfo {
        manufacturer: "Unknown".into(),
        product: "Unknown".into(),
        bios_vendor: "Unknown".into(),
        bios_version: "Unknown".into(),
    };
    for (f, k) in [
        (&mut mb.manufacturer, "BaseBoardManufacturer"),
        (&mut mb.product, "BaseBoardProduct"),
        (&mut mb.bios_vendor, "BIOSVendor"),
        (&mut mb.bios_version, "BIOSVersion"),
    ] {
        set_non_empty(
            f,
            registry::read_hklm_string(r"HARDWARE\DESCRIPTION\System\BIOS", k).as_deref(),
        );
    }
    mb
}

/// Lightweight PC identity detection for the Windows `specialize` phase: reads only BIOS registry
/// keys and two small WMI tables (`Win32_BaseBoard` + `Win32_ComputerSystemProduct`), skipping the
/// `sysinfo` scan, DXGI GPU enumeration, and PnP/TPM queries.
pub fn detect_pc_identity() -> PcIdentity {
    let (mut mb, mut uuid) = (default_motherboard(), None);
    if let Some(wmi) = wmi_helper::connect_wmi() {
        query_baseboard_and_uuid(&wmi, &mut mb, &mut uuid);
    }
    PcIdentity {
        system_uuid: uuid,
        motherboard_manufacturer: mb.manufacturer,
        motherboard_product: mb.product,
    }
}

/// Performs a full hardware analysis of the current Windows PC using WMI, DXGI, Win32 APIs, and `sysinfo`.
pub fn detect_hardware() -> Result<HardwareProfile> {
    // Refresh only CPU and memory; network adapters and disks are only queried as a fallback below.
    let sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_memory(MemoryRefreshKind::everything())
            .with_cpu(CpuRefreshKind::everything()),
    );
    let total_memory_gb = to_gib(sys.total_memory());
    let hostname = System::host_name().unwrap_or_else(|| "UNKNOWN".into());
    let current_os_name = format!(
        "{} {}",
        System::name().unwrap_or_else(|| "Windows".into()),
        System::os_version().unwrap_or_default()
    )
    .trim()
    .into();
    let mut cpu = CpuInfo {
        name: sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Unknown CPU".into()),
        manufacturer: sys
            .cpus()
            .first()
            .map(|c| c.vendor_id().trim().to_string())
            .unwrap_or_else(|| "Unknown".into()),
        physical_cores: sys.physical_core_count().unwrap_or(0),
        logical_cores: sys.cpus().len(),
        architecture: std::env::consts::ARCH.into(),
    };
    let (mut gpus, mut motherboard, firmware, tpm) = (
        detect_gpus_dxgi(),
        default_motherboard(),
        detect_firmware_windows(),
        detect_tpm_windows(),
    );
    let (mut storage_devices, mut network_adapters, mut missing_drivers, mut system_uuid) =
        (Vec::new(), Vec::new(), Vec::new(), None);
    // Supplement via WMI for CPU, motherboard, BIOS, GPU driver versions, storage, network, and problem devices.
    populate_from_wmi(
        &mut cpu,
        &mut gpus,
        &mut motherboard,
        &mut storage_devices,
        &mut network_adapters,
        &mut missing_drivers,
        &mut system_uuid,
    );

    // Fallback to sysinfo for network adapters and disks if WMI was unavailable.
    if network_adapters.is_empty() {
        for (iface, _) in &sysinfo::Networks::new_with_refreshed_list() {
            let l = iface.to_lowercase();
            if ![
                "loopback",
                "bluetooth",
                "vethernet",
                "wsl",
                "tailscale",
                "wireguard",
            ]
            .iter()
            .any(|k| l.contains(k))
            {
                network_adapters.push(NetworkAdapterInfo {
                    name: iface.clone(),
                    manufacturer: "System Network Adapter".into(),
                    is_wifi: ["wi-fi", "wifi", "wlan", "wireless"]
                        .iter()
                        .any(|k| l.contains(k)),
                    pnp_device_id: None,
                });
            }
        }
    }
    if storage_devices.is_empty() {
        let sys_drv = format!(
            "{}\\",
            std::env::var("SystemDrive")
                .unwrap_or_else(|_| "C:".into())
                .trim_end_matches('\\')
        );
        for d in &sysinfo::Disks::new_with_refreshed_list() {
            if d.is_removable() {
                continue;
            }
            let (name, mount) = (
                d.name().to_string_lossy().trim().to_string(),
                d.mount_point().to_string_lossy().to_string(),
            );
            storage_devices.push(StorageDeviceInfo {
                model: if name.is_empty() {
                    format!("Drive {mount}")
                } else {
                    format!("{name} ({mount})")
                },
                interface_type: format!("{:?}", d.kind()),
                size_gb: d.total_space() / GIB,
                bus_kind: match d.kind() {
                    sysinfo::DiskKind::SSD => StorageBusKind::Ssd,
                    sysinfo::DiskKind::HDD => StorageBusKind::Hdd,
                    _ => StorageBusKind::Unknown,
                },
                is_current_system_disk: mount.eq_ignore_ascii_case(&sys_drv),
            });
        }
    }

    let win11_compatibility = evaluate_win11_compatibility(&firmware, &tpm, total_memory_gb);
    let mut profile = HardwareProfile {
        detected_at: Utc::now(),
        hostname,
        current_os_name,
        system_uuid,
        cpu,
        gpus,
        total_memory_gb,
        motherboard,
        firmware,
        tpm,
        storage_devices,
        network_adapters,
        win11_compatibility,
        recommended_drivers: Vec::new(),
        missing_drivers,
    };
    profile.recommended_drivers = build_recommended_drivers(&profile);
    Ok(profile)
}

fn evaluate_win11_compatibility(
    fw: &FirmwareInfo,
    tpm: &TpmInfo,
    ram_gb: f64,
) -> Win11Compatibility {
    let (uefi_ok, ram_ok, tpm2_ok) = (
        fw.mode == FirmwareMode::Uefi,
        // 4 GB nominal RAM may report ~3.8 GiB usable.
        ram_gb >= 3.5,
        tpm.present.map(|p| p && tpm.version.contains("2.0")),
    );
    let mut warnings = Vec::new();
    if !uefi_ok {
        warnings.push("System is not running in UEFI mode (Legacy BIOS detected). Windows 11 requires UEFI by default.".into());
    }
    if fw.secure_boot_enabled == Some(false) {
        warnings.push("Secure Boot is currently disabled (recommended for Windows 11, or enable the bypass option).".into());
    }
    match tpm2_ok {
        Some(false) => warnings.push(
            "No active TPM 2.0 detected (enable fTPM/PTT in BIOS or use the bypass option).".into(),
        ),
        None => warnings
            .push("TPM status could not be verified without Administrator privileges.".into()),
        Some(true) => {}
    }
    if !ram_ok {
        warnings.push(format!(
            "Only {ram_gb:.1} GB RAM detected (Windows 11 requires at least 4 GB)."
        ));
    }
    Win11Compatibility {
        is_compatible: uefi_ok
            && ram_ok
            && fw.secure_boot_enabled != Some(false)
            && tpm2_ok != Some(false),
        uefi_ok,
        secure_boot_enabled: fw.secure_boot_enabled,
        tpm2_ok,
        ram_ok,
        warnings,
    }
}

fn rec_drv(
    id: &str,
    comp: String,
    name: impl Into<String>,
    reason: &str,
    cat: DriverCategory,
    wid: Option<&str>,
    sw: Option<&str>,
) -> RecommendedDriver {
    RecommendedDriver {
        id: id.into(),
        component_label: comp,
        driver_name: name.into(),
        reason: reason.into(),
        category: cat,
        winget_id: wid.map(String::from),
        catalog_software_id: sw.map(String::from),
        default_selected: true,
    }
}

fn build_recommended_drivers(hw: &HardwareProfile) -> Vec<RecommendedDriver> {
    use DriverCategory::*;
    // 1. Network (Wi-Fi / Ethernet)
    let net = if hw.network_adapters.is_empty() {
        "Network Adapter (LAN / Wi-Fi)".into()
    } else {
        hw.network_adapters
            .iter()
            .take(2)
            .map(|n| n.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    // 2. Storage / NVMe / VMD / RAID
    let stor = if hw.storage_devices.is_empty() {
        "SSD / Storage Controller".into()
    } else {
        hw.storage_devices
            .iter()
            .take(2)
            .map(|d| format!("{} ({} GB)", d.model, d.size_gb))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = vec![
        rec_drv(
            "drv_network",
            format!("Network: {net}"),
            "Wi-Fi and Network",
            "Internet works right after the installation, so your apps can download.",
            Network,
            None,
            None,
        ),
        rec_drv(
            "drv_storage",
            format!("Storage: {stor}"),
            "Drives and SSDs",
            "The Windows installation finds all your drives.",
            Storage,
            None,
            None,
        ),
    ];
    // 3. Dedicated / Primary GPU
    if let Some(gpu) = hw
        .gpus
        .iter()
        .find(|g| g.is_dedicated)
        .or_else(|| hw.gpus.first())
    {
        let vram = if gpu.vram_mb >= 1024 {
            format!(" ({:.1} GB VRAM)", gpu.vram_mb as f64 / 1024.0)
        } else {
            String::new()
        };
        out.push(rec_drv(
            "drv_gpu_display",
            format!("Graphics Card: {}{vram}", gpu.name),
            format!("{} Graphics", gpu.vendor.display_name()),
            "Your screen has the right resolution and speed right away.",
            GpuDisplay,
            None,
            None,
        ));
    }
    // Check all GPUs (not just the primary display adapter) so multi-GPU systems still receive
    // the NVIDIA App recommendation. Only published in the Microsoft Store (the old winget ID
    // "Nvidia.NVIDIAApp" is gone); installed through catalog entry "nvidia-app" (source "msstore").
    if let Some(nv) = hw.gpus.iter().find(|g| g.vendor == GpuVendor::Nvidia) {
        out.push(rec_drv(
            "drv_nvidia_app",
            format!("NVIDIA GPU: {}", nv.name),
            "NVIDIA App (newest graphics driver)",
            "The official NVIDIA app. It keeps your graphics driver up to date.",
            CompanionTool,
            Some("XP8CLZL93F5Z4P"),
            Some("nvidia-app"),
        ));
    }
    // AMD only offers its driver on its website: it becomes a step of "Next Steps".
    // Next to an NVIDIA card it is only the small chip in the processor, Windows Update is enough.
    let nvidia = hw.has_gpu_vendor(GpuVendor::Nvidia);
    if let Some(amd) = hw
        .gpus
        .iter()
        .find(|g| g.vendor == GpuVendor::Amd && !nvidia)
    {
        out.push(rec_drv(
            "drv_amd_software",
            format!("AMD GPU: {}", amd.name),
            "AMD Software: Adrenalin Edition (from amd.com)",
            "Newest AMD graphics driver. After the setup, Bootstick opens the download page for you.",
            CompanionTool,
            None,
            Some("amd-adrenalin"),
        ));
    }
    // 4. Motherboard / Chipset / Audio / Bluetooth / USB
    let board = if !matches!(hw.motherboard.product.as_str(), "Unknown" | "Unbekannt") {
        format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product)
    } else {
        hw.cpu.name.clone()
    };
    out.push(rec_drv(
        "drv_chipset_audio",
        format!("Motherboard: {board}"),
        "Sound, Bluetooth and USB",
        "Sound, Bluetooth and USB ports work right away.",
        ChipsetAndAudio,
        None,
        None,
    ));
    // 5. Intel Driver & Support Assistant when Intel Wi-Fi or Intel GPU is detected
    if hw
        .network_adapters
        .iter()
        .any(|n| n.name.to_lowercase().contains("intel"))
        || hw.has_gpu_vendor(GpuVendor::Intel)
    {
        out.push(rec_drv(
            "drv_intel_dsa",
            "Intel Wi-Fi / Graphics / Chipset".into(),
            "Intel Driver & Support Assistant",
            "The official Intel tool. It finds newer Intel drivers for you.",
            CompanionTool,
            Some("Intel.IntelDriverAndSupportAssistant"),
            None,
        ));
    }
    out
}

fn detect_firmware_windows() -> FirmwareInfo {
    let mut ft = FIRMWARE_TYPE::default();
    // SAFETY: `ft` is a valid, properly aligned stack-allocated `FIRMWARE_TYPE` out-parameter;
    // `GetFirmwareType` initializes it on success and returns a Win32 `Result`.
    let mode = if unsafe { GetFirmwareType(&mut ft) }.is_ok() {
        if ft == FirmwareTypeUefi {
            FirmwareMode::Uefi
        } else if ft == FirmwareTypeBios {
            FirmwareMode::LegacyBios
        } else {
            FirmwareMode::Unknown
        }
    } else {
        FirmwareMode::Unknown
    };
    FirmwareInfo {
        mode,
        secure_boot_enabled: registry::read_hklm_dword(
            r"SYSTEM\CurrentControlSet\Control\SecureBoot\State",
            "UEFISecureBootEnabled",
        )
        .map(|v| v == 1),
    }
}

fn detect_gpus_dxgi() -> Vec<GpuInfo> {
    // SAFETY: `CreateDXGIFactory1` has no caller invariants beyond requesting a valid DXGI
    // interface (`IDXGIFactory1`) and returns an owned COM smart pointer on success.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut gpus = Vec::new();
    for idx in 0.. {
        // SAFETY: `factory` is a valid `IDXGIFactory1` COM pointer from `CreateDXGIFactory1`;
        // `EnumAdapters1` returns `DXGI_ERROR_NOT_FOUND` once `idx` passes the last adapter.
        let Ok(a) = (unsafe { factory.EnumAdapters1(idx) }) else {
            break;
        };
        // SAFETY: `a` is a valid `IDXGIAdapter1` COM pointer returned by `EnumAdapters1`;
        // `GetDesc1` fills and returns a plain-old-data `DXGI_ADAPTER_DESC1` value.
        let Ok(d) = (unsafe { a.GetDesc1() }) else {
            continue;
        };
        // Skip software adapters (e.g. Microsoft Basic Render Driver, PCI vendor 0x1414).
        if (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || d.VendorId == 0x1414 {
            continue;
        }
        let Some(name) = utf16_z_to_string(&d.Description) else {
            continue;
        };
        if gpus.iter().any(|g: &GpuInfo| g.name == name) {
            continue;
        }
        let (vendor, vram_mb, l) = (
            GpuVendor::from_pci_vendor_id(d.VendorId),
            (d.DedicatedVideoMemory as u64) / MIB,
            name.to_lowercase(),
        );
        let is_dedicated = match vendor {
            GpuVendor::Nvidia => true,
            GpuVendor::Amd => vram_mb >= 1024 && !l.contains("graphics"),
            GpuVendor::Intel => l.contains("arc") && vram_mb >= 2048,
            GpuVendor::Unknown => vram_mb >= 1024,
        };
        gpus.push(GpuInfo {
            name,
            vendor,
            vram_mb,
            driver_version: None,
            is_dedicated,
        });
    }
    gpus
}

fn detect_tpm_windows() -> TpmInfo {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Tpm {
        #[serde(rename = "IsEnabled_InitialValue")]
        enabled: Option<bool>,
        spec_version: Option<String>,
    }
    match wmi_helper::connect_wmi_namespace(r"ROOT\CIMV2\Security\MicrosoftTpm").and_then(|c| {
        c.raw_query::<Tpm>("SELECT IsEnabled_InitialValue, SpecVersion FROM Win32_Tpm")
            .ok()
    }) {
        Some(res) => match res.first() {
            Some(t) => {
                let v = t.spec_version.as_deref().unwrap_or("Unknown");
                TpmInfo {
                    present: Some(t.enabled.unwrap_or(true)),
                    version: v.split(',').next().unwrap_or(v).trim().into(),
                    note: None,
                }
            }
            None => TpmInfo {
                present: Some(false),
                version: "Not found".into(),
                note: None,
            },
        },
        None => TpmInfo {
            present: None,
            version: "Unknown".into(),
            note: Some("Administrator privileges are required to query TPM status.".into()),
        },
    }
}

fn populate_from_wmi(
    cpu: &mut CpuInfo,
    gpus: &mut Vec<GpuInfo>,
    mb: &mut MotherboardInfo,
    storage: &mut Vec<StorageDeviceInfo>,
    nics: &mut Vec<NetworkAdapterInfo>,
    missing: &mut Vec<MissingDriverDevice>,
    uuid: &mut Option<String>,
) {
    let Some(wmi) = wmi_helper::connect_wmi() else {
        tracing::warn!("WMI connection failed");
        return;
    };

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Cpu {
        name: Option<String>,
        manufacturer: Option<String>,
        number_of_cores: Option<u32>,
        number_of_logical_processors: Option<u32>,
    }
    let items = q::<Cpu>(
        &wmi,
        "SELECT Name, Manufacturer, NumberOfCores, NumberOfLogicalProcessors FROM Win32_Processor",
    );
    if let Some(f) = items.first() {
        set_non_empty(&mut cpu.name, f.name.as_deref());
        set_non_empty(&mut cpu.manufacturer, f.manufacturer.as_deref());
        let phys: usize = items
            .iter()
            .filter_map(|c| c.number_of_cores)
            .map(|v| v as usize)
            .sum();
        let logi: usize = items
            .iter()
            .filter_map(|c| c.number_of_logical_processors)
            .map(|v| v as usize)
            .sum();
        if phys > 0 {
            cpu.physical_cores = phys;
        }
        if logi > 0 {
            cpu.logical_cores = logi;
        }
    }
    query_baseboard_and_uuid(&wmi, mb, uuid);

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Bios {
        manufacturer: Option<String>,
        #[serde(rename = "SMBIOSBIOSVersion")]
        ver: Option<String>,
    }
    if let Some(b) = q::<Bios>(
        &wmi,
        "SELECT Manufacturer, SMBIOSBIOSVersion FROM Win32_BIOS",
    )
    .first()
    {
        set_non_empty(&mut mb.bios_vendor, b.manufacturer.as_deref());
        set_non_empty(&mut mb.bios_version, b.ver.as_deref());
    }

    // GPUs (enrich driver versions or fallback if DXGI returned empty)
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Video {
        name: Option<String>,
        driver_version: Option<String>,
        #[serde(rename = "AdapterRAM")]
        ram: Option<u64>,
    }
    // Decided once BEFORE the loop: otherwise the first WMI GPU added as fallback would
    // make `gpus` non-empty and silently drop every further adapter.
    let had_dxgi = !gpus.is_empty();
    for vc in q::<Video>(
        &wmi,
        "SELECT Name, DriverVersion, AdapterRAM FROM Win32_VideoController",
    ) {
        let Some(name) = vc
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        // DXGI filters this adapter out (software vendor 0x1414), so WMI is the only place
        // where a missing GPU driver shows up.
        if is_basic_display_adapter(&name) {
            if !missing.iter().any(|m| m.pnp_device_id == BASIC_DISPLAY_ID) {
                missing.push(basic_display_missing_driver());
            }
        } else if let Some(ex) = gpus.iter_mut().find(|g| g.name.eq_ignore_ascii_case(&name)) {
            ex.driver_version = vc.driver_version;
        } else if !had_dxgi {
            let (v, mb) = (GpuVendor::from_name(&name), vc.ram.unwrap_or(0) / MIB);
            gpus.push(GpuInfo {
                name,
                vendor: v,
                vram_mb: mb,
                driver_version: vc.driver_version,
                is_dedicated: v == GpuVendor::Nvidia || mb >= 1024,
            });
        }
    }

    // Disks (internal/non-USB): prefer MSFT_PhysicalDisk + MSFT_Disk for exact NVMe/SATA/SSD/HDD
    // bus types and system-disk status, falling back cleanly to Win32_DiskDrive if unavailable.
    let msft = detect_internal_storage_via_msft();
    if !msft.is_empty() {
        storage.extend(msft);
    } else {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Disk {
            model: Option<String>,
            interface_type: Option<String>,
            size: Option<u64>,
        }
        for d in q::<Disk>(
            &wmi,
            "SELECT Model, InterfaceType, Size FROM Win32_DiskDrive",
        ) {
            let iface = d.interface_type.unwrap_or_else(|| "Unknown".into());
            if iface.eq_ignore_ascii_case("USB") {
                continue;
            }
            let model = d
                .model
                .unwrap_or_else(|| "Unknown Drive".into())
                .trim()
                .to_string();
            let bus_kind = StorageBusKind::from_model_and_interface(&model, &iface);
            storage.push(StorageDeviceInfo {
                model,
                interface_type: iface,
                size_gb: d.size.unwrap_or(0) / GIB,
                bus_kind,
                is_current_system_disk: false,
            });
        }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Nic {
        name: Option<String>,
        manufacturer: Option<String>,
        physical_adapter: Option<bool>,
        #[serde(rename = "PNPDeviceID")]
        pnp: Option<String>,
    }
    for nic in q::<Nic>(
        &wmi,
        "SELECT Name, Manufacturer, PhysicalAdapter, PNPDeviceID FROM Win32_NetworkAdapter",
    )
    .into_iter()
    .filter(|n| n.physical_adapter == Some(true))
    {
        let Some(name) = nic
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        let l = name.to_lowercase();
        if [
            "bluetooth",
            "virtual",
            "hyper-v",
            "wan miniport",
            "tap-",
            "wireguard",
        ]
        .iter()
        .any(|k| l.contains(k))
        {
            continue;
        }
        nics.push(NetworkAdapterInfo {
            name,
            manufacturer: nic.manufacturer.unwrap_or_else(|| "Unknown".into()),
            is_wifi: ["wi-fi", "wifi", "wireless", "wlan", "802.11"]
                .iter()
                .any(|k| l.contains(k)),
            pnp_device_id: nic.pnp,
        });
    }

    for dev in query_problem_devices() {
        let (recommended_action, download_url) =
            suggest_missing_driver_source(&dev.pnp_device_id, &mb.manufacturer);
        missing.push(MissingDriverDevice {
            name: dev.name,
            pnp_device_id: dev.pnp_device_id,
            error_code: dev.error_code,
            status_hint: problem_code_description(dev.error_code),
            recommended_action,
            download_url,
        });
    }
}

/// "Microsoft Basic Display Adapter" means Windows runs without the GPU vendor driver.
fn is_basic_display_adapter(name: &str) -> bool {
    name.to_lowercase().contains("microsoft basic display")
}

fn basic_display_missing_driver() -> MissingDriverDevice {
    MissingDriverDevice {
        name: "Microsoft Basic Display Adapter (Missing GPU Driver)".into(), pnp_device_id: BASIC_DISPLAY_ID.into(), error_code: 28,
        status_hint: "Generic fallback graphics driver is active instead of your GPU vendor driver.".into(),
        recommended_action: "Install your official NVIDIA, AMD, or Intel graphics driver after reinstalling Windows.".into(), download_url: None,
    }
}

fn suggest_missing_driver_source(pnp: &str, mb: &str) -> (String, Option<String>) {
    const PCI: &[(&[&str], &str, &str)] = &[
        (&["VEN_10DE"], "Install the official NVIDIA GeForce / Studio driver (cannot be exported because it is currently missing on this PC).", "https://www.nvidia.com/drivers"),
        (&["VEN_1022", "VEN_1002"], "Download the official AMD Chipset / Adrenalin driver package for your CPU/GPU.", "https://www.amd.com/en/support/download/drivers.html"),
        (&["VEN_8086"], "Download the official Intel driver via Intel Driver & Support Assistant or Windows Update.", "https://www.intel.com/content/www/us/en/support/detect.html"),
    ];
    let up = pnp.to_uppercase();
    if let Some((_, msg, url)) = PCI
        .iter()
        .find(|(ids, _, _)| ids.iter().any(|id| up.contains(id)))
    {
        return ((*msg).into(), Some((*url).into()));
    }
    const MB: &[(&[&str], &str, &str)] = &[
        (
            &["asus"],
            "ASUS",
            "https://www.asus.com/support/download-center/",
        ),
        (
            &["msi", "micro-star"],
            "MSI",
            "https://www.msi.com/support/download",
        ),
        (
            &["gigabyte", "aorus"],
            "Gigabyte",
            "https://www.gigabyte.com/Support",
        ),
        (
            &["asrock"],
            "ASRock",
            "https://www.asrock.com/support/index.asp",
        ),
        (
            &["dell", "alienware"],
            "Dell",
            "https://www.dell.com/support/home",
        ),
        (&["lenovo"], "Lenovo", "https://pcsupport.lenovo.com/"),
        (&["hp", "hewlett"], "HP", "https://support.hp.com/drivers"),
    ];
    let mbl = mb.to_lowercase();
    let (v, u) = MB
        .iter()
        .find(|(ks, _, _)| ks.iter().any(|k| mbl.contains(k)))
        .map(|(_, n, u)| (*n, Some((*u).to_string())))
        .unwrap_or(("your motherboard manufacturer", None));
    (format!("Cannot be backed up because no driver is currently installed. Run Windows Update or download the chipset/device driver from {v}."), u)
}

fn detect_internal_storage_via_msft() -> Vec<StorageDeviceInfo> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Phys {
        device_id: Option<String>,
        friendly_name: Option<String>,
        bus_type: Option<u16>,
        media_type: Option<u16>,
        size: Option<u64>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Disk {
        number: Option<u32>,
        is_boot: Option<bool>,
    }
    let Some(wmi) = wmi_helper::connect_wmi_namespace(r"ROOT\Microsoft\Windows\Storage") else {
        return Vec::new();
    };
    // Use `IsBoot` ONLY (the disk holding the Windows C: partition), NOT `IsSystem` (the EFI
    // partition can live on a separate secondary/data disk when Windows was installed with two
    // drives plugged in — checking `IsSystem` could falsely mark a data disk as the OS drive).
    let sys: HashSet<u32> = q::<Disk>(&wmi, "SELECT Number, IsBoot FROM MSFT_Disk")
        .into_iter()
        .filter(|d| d.is_boot == Some(true))
        .filter_map(|d| d.number)
        .collect();
    let mut out: Vec<_> = q::<Phys>(
        &wmi,
        "SELECT DeviceId, FriendlyName, BusType, MediaType, Size FROM MSFT_PhysicalDisk",
    )
    .into_iter()
    // Skip USB (7), SD (12), and File Backed Virtual (15) drives.
    .filter(|p| !matches!(p.bus_type.unwrap_or(0), 7 | 12 | 15))
    .map(|p| {
        let (code, model) = (
            p.bus_type.unwrap_or(0),
            p.friendly_name
                .unwrap_or_else(|| "Internal Drive".into())
                .trim()
                .to_string(),
        );
        let bus_kind = StorageBusKind::from_msft_codes(code, p.media_type.unwrap_or(0), &model);
        let iface = match code {
            17 => "NVMe",
            11 => "SATA",
            10 => "SAS",
            3 => "ATA",
            1 => "SCSI",
            _ => bus_kind.label(),
        };
        StorageDeviceInfo {
            model,
            interface_type: iface.into(),
            size_gb: p.size.unwrap_or(0) / GIB,
            bus_kind,
            is_current_system_disk: p
                .device_id
                .as_deref()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .is_some_and(|n| sys.contains(&n)),
        }
    })
    .collect();
    // Order current Windows system disk first, then fastest / largest drives for clear presentation.
    out.sort_by_key(|d| {
        (
            std::cmp::Reverse(d.is_current_system_disk),
            std::cmp::Reverse(d.bus_kind.install_priority()),
            std::cmp::Reverse(d.size_gb),
            d.model.to_lowercase(),
        )
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_basic_display_adapter_names() {
        assert!(is_basic_display_adapter("Microsoft Basic Display Adapter"));
        assert!(is_basic_display_adapter("MICROSOFT BASIC DISPLAY ADAPTER"));
        assert!(!is_basic_display_adapter("NVIDIA GeForce RTX 4070"));
        assert!(!is_basic_display_adapter("Microsoft Basic Render Driver"));
        assert_eq!(
            basic_display_missing_driver().pnp_device_id,
            BASIC_DISPLAY_ID
        );
    }

    #[test]
    fn recommends_nvidia_app_on_multi_gpu_systems() {
        let mut hw = crate::model::hardware::test_profile("B650");
        hw.gpus = vec![
            GpuInfo {
                name: "AMD Radeon 780M".into(),
                vendor: GpuVendor::Amd,
                vram_mb: 2048,
                driver_version: None,
                is_dedicated: true,
            },
            GpuInfo {
                name: "NVIDIA GeForce RTX 4070".into(),
                vendor: GpuVendor::Nvidia,
                vram_mb: 12288,
                driver_version: None,
                is_dedicated: true,
            },
        ];
        let has = |hw: &HardwareProfile, id: &str| {
            build_recommended_drivers(hw).iter().any(|d| d.id == id)
        };
        assert!(has(&hw, "drv_nvidia_app") && !has(&hw, "drv_amd_software"));
        hw.gpus.pop();
        assert!(!has(&hw, "drv_nvidia_app") && has(&hw, "drv_amd_software"));
    }
}
