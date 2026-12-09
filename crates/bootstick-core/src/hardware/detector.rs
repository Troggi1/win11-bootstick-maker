use chrono::Utc;
use sysinfo::System;

use crate::error::Result;
use crate::model::hardware::*;

/// Lightweight PC identity detection for the Windows `specialize` phase: reads only BIOS registry
/// keys and two small WMI tables (`Win32_BaseBoard` + `Win32_ComputerSystemProduct`), skipping the
/// expensive `sysinfo` process/memory scan, DXGI GPU enumeration, and PnP/TPM queries.
pub fn detect_pc_identity() -> PcIdentity {
    let mut mb = MotherboardInfo {
        manufacturer: "Unknown".into(),
        product: "Unknown".into(),
        bios_vendor: "Unknown".into(),
        bios_version: "Unknown".into(),
    };
    let mut system_uuid: Option<String> = None;

    #[cfg(windows)]
    {
        use serde::Deserialize;

        populate_motherboard_from_registry(&mut mb);

        if let Some(wmi_con) = crate::system::wmi_helper::connect_wmi() {
            #[derive(Deserialize)]
            #[serde(rename_all = "PascalCase")]
            struct Win32BaseBoard {
                manufacturer: Option<String>,
                product: Option<String>,
            }
            if let Ok(items) =
                wmi_con.raw_query::<Win32BaseBoard>("SELECT Manufacturer, Product FROM Win32_BaseBoard")
            {
                if let Some(bb) = items.first() {
                    if let Some(m) = bb.manufacturer.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        mb.manufacturer = m.to_string();
                    }
                    if let Some(p) = bb.product.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        mb.product = p.to_string();
                    }
                }
            }

            #[derive(Deserialize)]
            struct Win32ComputerSystemProduct {
                #[serde(rename = "UUID")]
                uuid: Option<String>,
            }
            if let Ok(items) = wmi_con
                .raw_query::<Win32ComputerSystemProduct>("SELECT UUID FROM Win32_ComputerSystemProduct")
            {
                if let Some(raw_uuid) = items.first().and_then(|f| f.uuid.as_deref()) {
                    system_uuid = sanitize_system_uuid(raw_uuid);
                }
            }
        }
    }

    PcIdentity {
        system_uuid,
        motherboard_manufacturer: mb.manufacturer,
        motherboard_product: mb.product,
    }
}

/// Performs a full hardware analysis of the current Windows PC using WMI, DXGI, Win32 APIs and sysinfo.
pub fn detect_hardware() -> Result<HardwareProfile> {
    // new_all() already loads everything once; a second refresh_all() only doubled the scan time
    let sys = System::new_all();

    let total_memory_gb = (sys.total_memory() as f64) / (1024.0 * 1024.0 * 1024.0);
    let hostname = System::host_name().unwrap_or_else(|| "UNKNOWN".to_string());
    let current_os_name = format!(
        "{} {}",
        System::name().unwrap_or_else(|| "Windows".into()),
        System::os_version().unwrap_or_default()
    )
    .trim()
    .to_string();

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
        architecture: std::env::consts::ARCH.to_string(),
    };

    #[cfg(windows)]
    let mut gpus: Vec<GpuInfo> = detect_gpus_dxgi();
    #[cfg(not(windows))]
    let mut gpus: Vec<GpuInfo> = Vec::new();
    let mut motherboard = MotherboardInfo {
        manufacturer: "Unknown".into(),
        product: "Unknown".into(),
        bios_vendor: "Unknown".into(),
        bios_version: "Unknown".into(),
    };
    #[cfg(windows)]
    populate_motherboard_from_registry(&mut motherboard);

    let mut storage_devices = Vec::new();
    let mut storage_controllers = Vec::new();
    let mut network_adapters = Vec::new();
    let mut missing_drivers = Vec::new();
    let mut is_laptop = false;
    let mut system_uuid: Option<String> = None;

    #[cfg(windows)]
    let firmware = detect_firmware_windows();
    #[cfg(not(windows))]
    let firmware = FirmwareInfo {
        mode: FirmwareMode::Unknown,
        secure_boot_enabled: None,
    };

    #[cfg(windows)]
    let tpm = detect_tpm_windows();
    #[cfg(not(windows))]
    let tpm = TpmInfo {
        present: None,
        version: "Unknown".into(),
        note: None,
    };

    #[cfg(windows)]
    {
        // Supplement via WMI for Mainboard, BIOS, CPU, Storage, Network, Battery & GPU driver versions
        populate_from_wmi(
            &mut cpu,
            &mut gpus,
            &mut motherboard,
            &mut storage_devices,
            &mut storage_controllers,
            &mut network_adapters,
            &mut missing_drivers,
            &mut is_laptop,
            &mut system_uuid,
        );
    }

    // Fallback to sysinfo for network adapters and disks if WMI was unavailable
    if network_adapters.is_empty() {
        let networks = sysinfo::Networks::new_with_refreshed_list();
        for (iface_name, _) in &networks {
            let lower = iface_name.to_lowercase();
            if lower.contains("loopback")
                || lower.contains("bluetooth")
                || lower.contains("vethernet")
                || lower.contains("wsl")
                || lower.contains("tailscale")
                || lower.contains("wireguard")
            {
                continue;
            }
            let is_wifi = lower.contains("wi-fi")
                || lower.contains("wifi")
                || lower.contains("wlan")
                || lower.contains("wireless");
            network_adapters.push(NetworkAdapterInfo {
                name: iface_name.clone(),
                manufacturer: "System Network Adapter".into(),
                is_wifi,
                pnp_device_id: None,
            });
        }
    }

    if storage_devices.is_empty() {
        let disks = sysinfo::Disks::new_with_refreshed_list();
        for disk in &disks {
            if disk.is_removable() {
                continue;
            }
            let name = disk.name().to_string_lossy().trim().to_string();
            let mount = disk.mount_point().to_string_lossy().to_string();
            let label = if name.is_empty() {
                format!("Drive {mount}")
            } else {
                format!("{name} ({mount})")
            };
            let bus_kind = match disk.kind() {
                sysinfo::DiskKind::SSD => StorageBusKind::Ssd,
                sysinfo::DiskKind::HDD => StorageBusKind::Hdd,
                _ => StorageBusKind::Unknown,
            };
            let is_current_system_disk = mount.eq_ignore_ascii_case("C:\\");
            storage_devices.push(StorageDeviceInfo {
                model: label,
                interface_type: format!("{:?}", disk.kind()),
                size_gb: disk.total_space() / (1024 * 1024 * 1024),
                bus_kind,
                is_current_system_disk,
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
        storage_controllers,
        network_adapters,
        is_laptop,
        win11_compatibility,
        recommendations: Vec::new(),
        recommended_drivers: Vec::new(),
        missing_drivers,
    };

    profile.recommendations = build_recommendations(&profile);
    profile.recommended_drivers = build_recommended_drivers(&profile);
    Ok(profile)
}

fn evaluate_win11_compatibility(
    firmware: &FirmwareInfo,
    tpm: &TpmInfo,
    total_memory_gb: f64,
) -> Win11Compatibility {
    let uefi_ok = firmware.mode == FirmwareMode::Uefi;
    let ram_ok = total_memory_gb >= 3.5; // 4 GB nominal may report ~3.8 GiB usable
    let tpm2_ok = match tpm.present {
        Some(true) => Some(tpm.version.contains("2.0")),
        Some(false) => Some(false),
        None => None,
    };

    let mut warnings = Vec::new();
    if !uefi_ok {
        warnings.push("System is not running in UEFI mode (Legacy BIOS detected). Windows 11 requires UEFI by default.".into());
    }
    if firmware.secure_boot_enabled == Some(false) {
        warnings.push("Secure Boot is currently disabled (recommended for Windows 11, or enable the bypass option).".into());
    }
    match tpm2_ok {
        Some(false) => warnings.push("No active TPM 2.0 detected (enable fTPM/PTT in BIOS or use the bypass option).".into()),
        None => warnings.push("TPM status could not be verified without Administrator privileges.".into()),
        Some(true) => {}
    }
    if !ram_ok {
        warnings.push(format!(
            "Only {:.1} GB RAM detected (Windows 11 requires at least 4 GB).",
            total_memory_gb
        ));
    }

    let is_compatible = uefi_ok
        && ram_ok
        && firmware.secure_boot_enabled != Some(false)
        && tpm2_ok != Some(false);

    Win11Compatibility {
        is_compatible,
        uefi_ok,
        secure_boot_enabled: firmware.secure_boot_enabled,
        tpm2_ok,
        ram_ok,
        warnings,
    }
}

fn build_recommendations(hw: &HardwareProfile) -> Vec<HardwareRecommendation> {
    let mut recs = Vec::new();

    if hw.has_gpu_vendor(GpuVendor::Nvidia) {
        recs.push(HardwareRecommendation {
            title: "NVIDIA Graphics Card Detected".into(),
            reason: "The NVIDIA App can be installed automatically to keep your graphics drivers up to date.".into(),
            suggested_software_id: Some("nvidia-app".into()),
            suggested_tweak_id: None,
        });
    }

    if hw.has_dedicated_gpu() {
        recs.push(HardwareRecommendation {
            title: "Dedicated GPU Detected".into(),
            reason: "Visual C++ runtimes and optionally Steam / disabling Game DVR are great additions for gaming PCs.".into(),
            suggested_software_id: Some("vcredist-x64".into()),
            suggested_tweak_id: Some("disable-game-dvr".into()),
        });
    }

    if hw.has_wifi() || hw.has_special_storage_controller() {
        recs.push(HardwareRecommendation {
            title: "Driver Export (Network & Storage) Recommended".into(),
            reason: "Wi-Fi adapter or special storage controller (e.g. Intel VMD/RAID) detected. Exporting to $WinPEDriver$ ensures drives and internet work immediately during setup.".into(),
            suggested_software_id: None,
            suggested_tweak_id: None,
        });
    }

    if hw.is_laptop {
        recs.push(HardwareRecommendation {
            title: "Laptop / Battery Detected".into(),
            reason: "For better battery life, keep the default 'Balanced' power plan instead of 'High Performance'.".into(),
            suggested_software_id: None,
            suggested_tweak_id: None,
        });
    } else {
        recs.push(HardwareRecommendation {
            title: "Desktop PC Detected".into(),
            reason: "Optionally enable the 'High Performance' power plan.".into(),
            suggested_software_id: None,
            suggested_tweak_id: Some("power-high-performance".into()),
        });
    }

    recs
}

fn build_recommended_drivers(hw: &HardwareProfile) -> Vec<RecommendedDriver> {
    let mut drivers = Vec::new();

    // 1. Network (Wi-Fi / Ethernet)
    let net_label = if hw.network_adapters.is_empty() {
        "Network Adapter (LAN / Wi-Fi)".to_string()
    } else {
        hw.network_adapters
            .iter()
            .take(2)
            .map(|n| n.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    drivers.push(RecommendedDriver {
        id: "drv_network".into(),
        component_label: format!("Network: {net_label}"),
        driver_name: "Network & Wi-Fi Drivers (back up from current PC)".into(),
        reason: "Ensures internet (Wi-Fi/Ethernet) works immediately after Windows installation so apps can download automatically.".into(),
        category: DriverCategory::Network,
        winget_id: None,
        catalog_software_id: None,
        default_selected: true,
    });

    // 2. Storage / NVMe / VMD / RAID
    let storage_label = if hw.storage_devices.is_empty() {
        "SSD / Storage Controller".to_string()
    } else {
        hw.storage_devices
            .iter()
            .take(2)
            .map(|d| format!("{} ({} GB)", d.model, d.size_gb))
            .collect::<Vec<_>>()
            .join(", ")
    };
    drivers.push(RecommendedDriver {
        id: "drv_storage".into(),
        component_label: format!("Storage: {storage_label}"),
        driver_name: "Storage & SSD Controller Drivers (in $WinPEDriver$)".into(),
        reason: "Ensures NVMe SSDs and Intel VMD/RAID controllers are detected right inside Windows Setup.".into(),
        category: DriverCategory::Storage,
        winget_id: None,
        catalog_software_id: None,
        default_selected: true,
    });

    // 3. Dedicated / Primary GPU(s)
    if let Some(primary_gpu) = hw.gpus.iter().find(|g| g.is_dedicated).or_else(|| hw.gpus.first()) {
        let vram_str = if primary_gpu.vram_mb >= 1024 {
            format!(" ({:.1} GB VRAM)", primary_gpu.vram_mb as f64 / 1024.0)
        } else {
            String::new()
        };
        drivers.push(RecommendedDriver {
            id: "drv_gpu_display".into(),
            component_label: format!("Graphics Card: {}{vram_str}", primary_gpu.name),
            driver_name: format!(
                "{} Graphics Driver (back up current PC driver)",
                primary_gpu.vendor.display_name()
            ),
            reason: "Backs up your working signed graphics driver so full resolution and refresh rate are available right away.".into(),
            category: DriverCategory::GpuDisplay,
            winget_id: None,
            catalog_software_id: None,
            default_selected: true,
        });

        if primary_gpu.vendor == GpuVendor::Nvidia {
            drivers.push(RecommendedDriver {
                id: "drv_nvidia_app".into(),
                component_label: format!("NVIDIA GPU: {}", primary_gpu.name),
                driver_name: "NVIDIA App (automatic driver updates via WinGet)".into(),
                reason: "Official NVIDIA companion app for Game Ready / Studio drivers and GPU settings.".into(),
                category: DriverCategory::CompanionTool,
                winget_id: Some("Nvidia.NVIDIAApp".into()),
                catalog_software_id: Some("nvidia-app".into()),
                default_selected: true,
            });
        }
    }

    // 4. Motherboard / Chipset / Audio / Bluetooth / USB
    let board_label = if hw.motherboard.product != "Unknown" && hw.motherboard.product != "Unbekannt" {
        format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product)
    } else {
        hw.cpu.name.clone()
    };
    drivers.push(RecommendedDriver {
        id: "drv_chipset_audio".into(),
        component_label: format!("Motherboard: {board_label}"),
        driver_name: "Chipset, Audio, Bluetooth & USB Drivers".into(),
        reason: "Exports your motherboard & onboard drivers so sound, Bluetooth, and USB ports work right out of the box.".into(),
        category: DriverCategory::ChipsetAndAudio,
        winget_id: None,
        catalog_software_id: None,
        default_selected: true,
    });

    // 5. Intel Driver & Support Assistant when Intel Wi-Fi or Intel GPU is detected
    let has_intel_hw = hw
        .network_adapters
        .iter()
        .any(|n| n.name.to_lowercase().contains("intel"))
        || hw.has_gpu_vendor(GpuVendor::Intel);
    if has_intel_hw {
        drivers.push(RecommendedDriver {
            id: "drv_intel_dsa".into(),
            component_label: "Intel Wi-Fi / Graphics / Chipset".into(),
            driver_name: "Intel Driver & Support Assistant (via WinGet)".into(),
            reason: "Official Intel tool that automatically detects and installs missing or newer Intel Wi-Fi, Bluetooth, and graphics drivers.".into(),
            category: DriverCategory::CompanionTool,
            winget_id: Some("Intel.IntelDriverAndSupportAssistant".into()),
            catalog_software_id: None,
            default_selected: true,
        });
    }

    drivers
}

#[cfg(windows)]
fn populate_motherboard_from_registry(mb: &mut MotherboardInfo) {
    use crate::system::registry::read_hklm_string;

    if let Some(v) = read_hklm_string(
        "HARDWARE\\DESCRIPTION\\System\\BIOS",
        "BaseBoardManufacturer",
    ) {
        mb.manufacturer = v;
    }
    if let Some(v) = read_hklm_string("HARDWARE\\DESCRIPTION\\System\\BIOS", "BaseBoardProduct") {
        mb.product = v;
    }
    if let Some(v) = read_hklm_string("HARDWARE\\DESCRIPTION\\System\\BIOS", "BIOSVendor") {
        mb.bios_vendor = v;
    }
    if let Some(v) = read_hklm_string("HARDWARE\\DESCRIPTION\\System\\BIOS", "BIOSVersion") {
        mb.bios_version = v;
    }
}

#[cfg(windows)]
fn detect_firmware_windows() -> FirmwareInfo {
    use windows::Win32::System::SystemInformation::{
        FirmwareTypeBios, FirmwareTypeUefi, GetFirmwareType, FIRMWARE_TYPE,
    };

    let mut fw_type = FIRMWARE_TYPE::default();
    let mode = unsafe {
        if GetFirmwareType(&mut fw_type).is_ok() {
            if fw_type == FirmwareTypeUefi {
                FirmwareMode::Uefi
            } else if fw_type == FirmwareTypeBios {
                FirmwareMode::LegacyBios
            } else {
                FirmwareMode::Unknown
            }
        } else {
            FirmwareMode::Unknown
        }
    };

    let secure_boot_enabled = crate::system::registry::read_hklm_dword(
        "SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State",
        "UEFISecureBootEnabled",
    )
    .map(|v| v == 1);

    FirmwareInfo {
        mode,
        secure_boot_enabled,
    }
}

#[cfg(windows)]
fn detect_gpus_dxgi() -> Vec<GpuInfo> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    let mut gpus = Vec::new();
    let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
        Ok(f) => f,
        Err(_) => return gpus,
    };

    let mut index = 0u32;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(a) => a,
            Err(_) => break,
        };
        index += 1;

        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
                || desc.VendorId == 0x1414;
            if is_software {
                continue;
            }

            let nul_pos = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..nul_pos])
                .trim()
                .to_string();
            let vendor = GpuVendor::from_pci_vendor_id(desc.VendorId);
            let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
            let is_dedicated = match vendor {
                GpuVendor::Nvidia => true,
                GpuVendor::Amd => vram_mb >= 1024 && !name.to_lowercase().contains("graphics"),
                GpuVendor::Intel => name.to_lowercase().contains("arc") && vram_mb >= 2048,
                GpuVendor::Unknown => vram_mb >= 1024,
            };

            if !gpus.iter().any(|g: &GpuInfo| g.name == name) {
                gpus.push(GpuInfo {
                    name,
                    vendor,
                    vram_mb,
                    driver_version: None,
                    is_dedicated,
                });
            }
        }
    }

    gpus
}

#[cfg(windows)]
fn detect_tpm_windows() -> TpmInfo {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32Tpm {
        #[serde(rename = "IsEnabled_InitialValue")]
        is_enabled_initial_value: Option<bool>,
        spec_version: Option<String>,
    }

    match crate::system::wmi_helper::connect_wmi_namespace("ROOT\\CIMV2\\Security\\MicrosoftTpm") {
        Some(wmi_con) => match wmi_con
            .raw_query::<Win32Tpm>("SELECT IsEnabled_InitialValue, SpecVersion FROM Win32_Tpm")
        {
            Ok(results) => {
                if let Some(tpm) = results.first() {
                    let version = tpm
                        .spec_version
                        .clone()
                        .unwrap_or_else(|| "Unknown".into());
                    let short_ver = version.split(',').next().unwrap_or(&version).trim().to_string();
                    TpmInfo {
                        present: Some(tpm.is_enabled_initial_value.unwrap_or(true)),
                        version: short_ver,
                        note: None,
                    }
                } else {
                    TpmInfo {
                        present: Some(false),
                        version: "Not found".into(),
                        note: None,
                    }
                }
            }
            Err(_) => TpmInfo {
                present: None,
                version: "Unknown".into(),
                note: Some("Administrator privileges are required to query TPM status.".into()),
            },
        },
        None => TpmInfo {
            present: None,
            version: "Unknown".into(),
            note: Some("Administrator privileges are required to query TPM status.".into()),
        },
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn populate_from_wmi(
    cpu: &mut CpuInfo,
    gpus: &mut Vec<GpuInfo>,
    motherboard: &mut MotherboardInfo,
    storage_devices: &mut Vec<StorageDeviceInfo>,
    storage_controllers: &mut Vec<String>,
    network_adapters: &mut Vec<NetworkAdapterInfo>,
    missing_drivers: &mut Vec<MissingDriverDevice>,
    is_laptop: &mut bool,
    system_uuid: &mut Option<String>,
) {
    use serde::Deserialize;

    let Some(wmi_con) = crate::system::wmi_helper::connect_wmi() else {
        tracing::warn!("WMI connection failed");
        return;
    };

    // CPU
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct WmiCpu {
        name: Option<String>,
        manufacturer: Option<String>,
        number_of_cores: Option<u32>,
        number_of_logical_processors: Option<u32>,
    }
    if let Ok(items) = wmi_con.raw_query::<WmiCpu>(
        "SELECT Name, Manufacturer, NumberOfCores, NumberOfLogicalProcessors FROM Win32_Processor",
    ) {
        if let Some(c) = items.first() {
            if let Some(n) = &c.name {
                if !n.trim().is_empty() {
                    cpu.name = n.trim().to_string();
                }
            }
            if let Some(m) = &c.manufacturer {
                if !m.trim().is_empty() {
                    cpu.manufacturer = m.trim().to_string();
                }
            }
            if let Some(cores) = c.number_of_cores {
                cpu.physical_cores = cores as usize;
            }
            if let Some(logical) = c.number_of_logical_processors {
                cpu.logical_cores = logical as usize;
            }
        }
    }

    // Motherboard
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32BaseBoard {
        manufacturer: Option<String>,
        product: Option<String>,
    }
    if let Ok(items) = wmi_con
        .raw_query::<Win32BaseBoard>("SELECT Manufacturer, Product FROM Win32_BaseBoard")
    {
        if let Some(bb) = items.first() {
            if let Some(m) = &bb.manufacturer {
                if !m.trim().is_empty() {
                    motherboard.manufacturer = m.trim().to_string();
                }
            }
            if let Some(p) = &bb.product {
                if !p.trim().is_empty() {
                    motherboard.product = p.trim().to_string();
                }
            }
        }
    }

    // BIOS
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32Bios {
        manufacturer: Option<String>,
        #[serde(rename = "SMBIOSBIOSVersion")]
        smbios_bios_version: Option<String>,
    }
    if let Ok(items) = wmi_con
        .raw_query::<Win32Bios>("SELECT Manufacturer, SMBIOSBIOSVersion FROM Win32_BIOS")
    {
        if let Some(bios) = items.first() {
            if let Some(m) = &bios.manufacturer {
                motherboard.bios_vendor = m.trim().to_string();
            }
            if let Some(v) = &bios.smbios_bios_version {
                motherboard.bios_version = v.trim().to_string();
            }
        }
    }

    // GPUs (enrich driver versions or fallback if DXGI returned empty)
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32VideoController {
        name: Option<String>,
        driver_version: Option<String>,
        #[serde(rename = "AdapterRAM")]
        adapter_ram: Option<u64>,
    }
    if let Ok(items) = wmi_con.raw_query::<Win32VideoController>(
        "SELECT Name, DriverVersion, AdapterRAM FROM Win32_VideoController",
    ) {
        // Decided once BEFORE the loop: otherwise the first WMI GPU added as fallback would
        // make `gpus` non-empty and silently drop every further adapter.
        let dxgi_found_gpus = !gpus.is_empty();
        for vc in items {
            let name = match vc.name {
                Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                _ => continue,
            };
            // DXGI filters this adapter out (software vendor 0x1414), so WMI is the only place
            // where a missing GPU driver shows up.
            if is_basic_display_adapter(&name) {
                if !missing_drivers.iter().any(|m| m.pnp_device_id == BASIC_DISPLAY_ID) {
                    missing_drivers.push(basic_display_missing_driver());
                }
                continue;
            }
            if let Some(existing) = gpus
                .iter_mut()
                .find(|g| g.name.eq_ignore_ascii_case(&name))
            {
                existing.driver_version = vc.driver_version;
            } else if !dxgi_found_gpus {
                let vendor = GpuVendor::from_name(&name);
                let vram_mb = vc.adapter_ram.unwrap_or(0) / (1024 * 1024);
                gpus.push(GpuInfo {
                    name,
                    vendor,
                    vram_mb,
                    driver_version: vc.driver_version,
                    is_dedicated: vendor == GpuVendor::Nvidia || vram_mb >= 1024,
                });
            }
        }
    }

    // Disks (internal/non-USB): prefer MSFT_PhysicalDisk + MSFT_Disk for exact NVMe/SATA/SSD/HDD
    // bus types and system-disk status, falling back cleanly to Win32_DiskDrive if unavailable.
    let msft_disks = detect_internal_storage_via_msft();
    if !msft_disks.is_empty() {
        storage_devices.extend(msft_disks);
    } else {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Win32DiskDrive {
            model: Option<String>,
            interface_type: Option<String>,
            size: Option<u64>,
        }
        if let Ok(items) = wmi_con
            .raw_query::<Win32DiskDrive>("SELECT Model, InterfaceType, Size FROM Win32_DiskDrive")
        {
            for d in items {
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
                storage_devices.push(StorageDeviceInfo {
                    model,
                    interface_type: iface,
                    size_gb: d.size.unwrap_or(0) / (1024 * 1024 * 1024),
                    bus_kind,
                    is_current_system_disk: false,
                });
            }
        }
    }

    // Storage controllers (detect Intel VMD / RST / RAID)
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32ScsiController {
        name: Option<String>,
    }
    if let Ok(items) = wmi_con
        .raw_query::<Win32ScsiController>("SELECT Name FROM Win32_SCSIController")
    {
        for sc in items {
            if let Some(name) = sc.name {
                let n = name.trim().to_string();
                if !n.is_empty() && !storage_controllers.contains(&n) {
                    storage_controllers.push(n);
                }
            }
        }
    }

    // Physical network adapters
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32NetworkAdapter {
        name: Option<String>,
        manufacturer: Option<String>,
        physical_adapter: Option<bool>,
        #[serde(rename = "PNPDeviceID")]
        pnp_device_id: Option<String>,
    }
    if let Ok(items) = wmi_con.raw_query::<Win32NetworkAdapter>(
        "SELECT Name, Manufacturer, PhysicalAdapter, PNPDeviceID FROM Win32_NetworkAdapter",
    ) {
        for nic in items {
            if nic.physical_adapter != Some(true) {
                continue;
            }
            let name = match nic.name {
                Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                _ => continue,
            };
            let lower = name.to_lowercase();
            // Skip virtual/bluetooth adapters
            if lower.contains("bluetooth")
                || lower.contains("virtual")
                || lower.contains("hyper-v")
                || lower.contains("wan miniport")
                || lower.contains("tap-")
                || lower.contains("wireguard")
            {
                continue;
            }
            let is_wifi = lower.contains("wi-fi")
                || lower.contains("wifi")
                || lower.contains("wireless")
                || lower.contains("wlan")
                || lower.contains("802.11");
            network_adapters.push(NetworkAdapterInfo {
                name,
                manufacturer: nic.manufacturer.unwrap_or_else(|| "Unknown".into()),
                is_wifi,
                pnp_device_id: nic.pnp_device_id,
            });
        }
    }

    // Battery presence -> Laptop check
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32Battery {
        #[allow(dead_code)]
        name: Option<String>,
    }
    if let Ok(items) = wmi_con.raw_query::<Win32Battery>("SELECT Name FROM Win32_Battery") {
        *is_laptop = !items.is_empty();
    }

    // SMBIOS System UUID (filtered against known placeholder UUIDs)
    #[derive(Deserialize)]
    struct Win32ComputerSystemProduct {
        #[serde(rename = "UUID")]
        uuid: Option<String>,
    }
    if let Ok(items) = wmi_con
        .raw_query::<Win32ComputerSystemProduct>("SELECT UUID FROM Win32_ComputerSystemProduct")
    {
        if let Some(first) = items.first() {
            if let Some(ref raw_uuid) = first.uuid {
                *system_uuid = sanitize_system_uuid(raw_uuid);
            }
        }
    }

    // Missing or problem hardware devices (Device Manager ConfigManagerErrorCode != 0)
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32PnPEntity {
        name: Option<String>,
        #[serde(rename = "PNPDeviceID")]
        pnp_device_id: Option<String>,
        config_manager_error_code: Option<u32>,
    }
    if let Ok(items) = wmi_con.raw_query::<Win32PnPEntity>(
        "SELECT Name, PNPDeviceID, ConfigManagerErrorCode FROM Win32_PnPEntity WHERE ConfigManagerErrorCode != 0",
    ) {
        for dev in items {
            let code = dev.config_manager_error_code.unwrap_or(0);
            // Skip Code 22 (manually disabled by user) and Code 0 (healthy)
            if code == 0 || code == 22 {
                continue;
            }
            let name = dev
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown Hardware Device")
                .to_string();
            let pnp_id = dev.pnp_device_id.unwrap_or_default().trim().to_string();
            let status_hint = match code {
                28 => "No driver installed (Device Manager Code 28).".to_string(),
                1 => "Device is not configured properly (Code 1).".to_string(),
                18 => "Driver needs to be reinstalled (Code 18).".to_string(),
                31 => "Driver failed to load properly (Code 31).".to_string(),
                _ => format!("Device reported a driver error (Code {code})."),
            };
            let (recommended_action, download_url) =
                suggest_missing_driver_source(&pnp_id, &motherboard.manufacturer);
            missing_drivers.push(MissingDriverDevice {
                name,
                pnp_device_id: pnp_id,
                error_code: code,
                status_hint,
                recommended_action,
                download_url,
            });
        }
    }
}

const BASIC_DISPLAY_ID: &str = r"DISPLAY\BASIC";

/// "Microsoft Basic Display Adapter" means Windows runs without the GPU vendor driver.
fn is_basic_display_adapter(name: &str) -> bool {
    name.to_lowercase().contains("microsoft basic display")
}

fn basic_display_missing_driver() -> MissingDriverDevice {
    MissingDriverDevice {
        name: "Microsoft Basic Display Adapter (Missing GPU Driver)".into(),
        pnp_device_id: BASIC_DISPLAY_ID.into(),
        error_code: 28,
        status_hint: "Generic fallback graphics driver is active instead of your GPU vendor driver.".into(),
        recommended_action: "Install your official NVIDIA, AMD, or Intel graphics driver after reinstalling Windows.".into(),
        download_url: None,
    }
}

fn suggest_missing_driver_source(pnp_id: &str, mb_vendor: &str) -> (String, Option<String>) {
    let upper = pnp_id.to_uppercase();
    if upper.contains("VEN_10DE") {
        (
            "Install the official NVIDIA GeForce / Studio driver (cannot be exported because it is currently missing on this PC).".into(),
            Some("https://www.nvidia.com/drivers".into()),
        )
    } else if upper.contains("VEN_1022") || upper.contains("VEN_1002") {
        (
            "Download the official AMD Chipset / Adrenalin driver package for your CPU/GPU.".into(),
            Some("https://www.amd.com/en/support/download/drivers.html".into()),
        )
    } else if upper.contains("VEN_8086") {
        (
            "Download the official Intel driver via Intel Driver & Support Assistant or Windows Update.".into(),
            Some("https://www.intel.com/content/www/us/en/support/detect.html".into()),
        )
    } else {
        let mb_lower = mb_vendor.to_lowercase();
        let (vendor_name, url) = if mb_lower.contains("asus") {
            ("ASUS", Some("https://www.asus.com/support/download-center/".into()))
        } else if mb_lower.contains("msi") || mb_lower.contains("micro-star") {
            ("MSI", Some("https://www.msi.com/support/download".into()))
        } else if mb_lower.contains("gigabyte") || mb_lower.contains("aorus") {
            ("Gigabyte", Some("https://www.gigabyte.com/Support".into()))
        } else if mb_lower.contains("asrock") {
            ("ASRock", Some("https://www.asrock.com/support/index.asp".into()))
        } else if mb_lower.contains("dell") || mb_lower.contains("alienware") {
            ("Dell", Some("https://www.dell.com/support/home".into()))
        } else if mb_lower.contains("lenovo") {
            ("Lenovo", Some("https://pcsupport.lenovo.com/".into()))
        } else if mb_lower.contains("hp") || mb_lower.contains("hewlett") {
            ("HP", Some("https://support.hp.com/drivers".into()))
        } else {
            ("your motherboard manufacturer", None)
        };
        (
            format!(
                "Cannot be backed up because no driver is currently installed. Run Windows Update or download the chipset/device driver from {vendor_name}."
            ),
            url,
        )
    }
}

#[cfg(windows)]
fn detect_internal_storage_via_msft() -> Vec<StorageDeviceInfo> {
    use serde::Deserialize;
    use std::collections::HashSet;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct MsftPhysicalDisk {
        device_id: Option<String>,
        friendly_name: Option<String>,
        bus_type: Option<u16>,
        media_type: Option<u16>,
        size: Option<u64>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct MsftDisk {
        number: Option<u32>,
        is_boot: Option<bool>,
    }

    let Some(wmi_con) =
        crate::system::wmi_helper::connect_wmi_namespace(r"ROOT\Microsoft\Windows\Storage")
    else {
        return Vec::new();
    };

    // Use `IsBoot` ONLY (the disk holding the Windows C: partition), NOT `IsSystem` (the EFI
    // partition can live on a separate secondary/data disk when Windows was installed with two
    // drives plugged in — checking `IsSystem` could falsely mark a data disk as the OS drive).
    let mut system_disk_numbers: HashSet<u32> = HashSet::new();
    if let Ok(disks) = wmi_con.raw_query::<MsftDisk>("SELECT Number, IsBoot FROM MSFT_Disk") {
        for d in disks {
            if d.is_boot.unwrap_or(false) {
                if let Some(num) = d.number {
                    system_disk_numbers.insert(num);
                }
            }
        }
    }

    let Ok(phys) = wmi_con.raw_query::<MsftPhysicalDisk>(
        "SELECT DeviceId, FriendlyName, BusType, MediaType, Size FROM MSFT_PhysicalDisk",
    ) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for p in phys {
        let bus_code = p.bus_type.unwrap_or(0);
        // Skip USB (7), SD (12), File Backed Virtual (15)
        if matches!(bus_code, 7 | 12 | 15) {
            continue;
        }
        let media_code = p.media_type.unwrap_or(0);
        let model = p
            .friendly_name
            .unwrap_or_else(|| "Internal Drive".into())
            .trim()
            .to_string();
        let bus_kind = StorageBusKind::from_msft_codes(bus_code, media_code, &model);
        let iface = match bus_code {
            17 => "NVMe",
            11 => "SATA",
            10 => "SAS",
            3 => "ATA",
            1 => "SCSI",
            _ => bus_kind.label(),
        }
        .to_string();
        let is_system = p
            .device_id
            .as_deref()
            .and_then(|id| id.trim().parse::<u32>().ok())
            .is_some_and(|n| system_disk_numbers.contains(&n));

        out.push(StorageDeviceInfo {
            model,
            interface_type: iface,
            size_gb: p.size.unwrap_or(0) / (1024 * 1024 * 1024),
            bus_kind,
            is_current_system_disk: is_system,
        });
    }

    // Order current Windows system disk first, then fastest / largest drives for clear presentation
    out.sort_by(|a, b| {
        (
            std::cmp::Reverse(a.is_current_system_disk),
            std::cmp::Reverse(a.bus_kind.install_priority()),
            std::cmp::Reverse(a.size_gb),
            a.model.to_lowercase(),
        )
            .cmp(&(
                std::cmp::Reverse(b.is_current_system_disk),
                std::cmp::Reverse(b.bus_kind.install_priority()),
                std::cmp::Reverse(b.size_gb),
                b.model.to_lowercase(),
            ))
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
        assert_eq!(basic_display_missing_driver().pnp_device_id, BASIC_DISPLAY_ID);
    }
}
