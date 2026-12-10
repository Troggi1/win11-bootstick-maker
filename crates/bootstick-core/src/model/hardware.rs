use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

impl GpuVendor {
    pub fn from_pci_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => GpuVendor::Nvidia,
            0x1002 | 0x1022 => GpuVendor::Amd,
            0x8086 => GpuVendor::Intel,
            _ => GpuVendor::Unknown,
        }
    }

    pub fn from_name(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("rtx") || lower.contains("gtx") {
            GpuVendor::Nvidia
        } else if lower.contains("amd") || lower.contains("radeon") {
            GpuVendor::Amd
        } else if lower.contains("intel") {
            GpuVendor::Intel
        } else {
            GpuVendor::Unknown
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Amd => "AMD",
            GpuVendor::Intel => "Intel",
            GpuVendor::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareMode {
    Uefi,
    LegacyBios,
    Unknown,
}

impl FirmwareMode {
    pub fn display_name(&self) -> &'static str {
        match self {
            FirmwareMode::Uefi => "UEFI",
            FirmwareMode::LegacyBios => "Legacy BIOS",
            FirmwareMode::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuInfo {
    pub name: String,
    pub manufacturer: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub architecture: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_mb: u64,
    pub driver_version: Option<String>,
    pub is_dedicated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotherboardInfo {
    pub manufacturer: String,
    pub product: String,
    pub bios_vendor: String,
    pub bios_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirmwareInfo {
    pub mode: FirmwareMode,
    pub secure_boot_enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TpmInfo {
    pub present: Option<bool>,
    pub version: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageBusKind {
    Nvme,
    SataSsd,
    Ssd,
    Hdd,
    #[default]
    Unknown,
}

impl StorageBusKind {
    pub fn label(&self) -> &'static str {
        match self {
            StorageBusKind::Nvme => "NVMe SSD",
            StorageBusKind::SataSsd => "SATA SSD",
            StorageBusKind::Ssd => "SSD",
            StorageBusKind::Hdd => "HDD",
            StorageBusKind::Unknown => "Internal Drive",
        }
    }

    /// Higher score = faster / better suited for Windows installation.
    pub fn install_priority(&self) -> u8 {
        match self {
            StorageBusKind::Nvme => 4,
            StorageBusKind::SataSsd => 3,
            StorageBusKind::Ssd => 3,
            StorageBusKind::Unknown => 2,
            StorageBusKind::Hdd => 1,
        }
    }

    /// Maps Windows Storage WMI `MSFT_PhysicalDisk` `BusType` & `MediaType` codes.
    /// (`BusType`: 17 = NVMe, 11 = SATA; `MediaType`: 4 = SSD, 3 = HDD.)
    pub fn from_msft_codes(bus_type: u16, media_type: u16, model: &str) -> Self {
        match (bus_type, media_type) {
            (17, _) => StorageBusKind::Nvme,
            (11, 4) => StorageBusKind::SataSsd,
            (11, 3) => StorageBusKind::Hdd,
            (_, 4) => StorageBusKind::Ssd,
            (_, 3) => StorageBusKind::Hdd,
            _ => Self::from_model_and_interface(model, ""),
        }
    }

    /// Heuristic fallback when `MSFT_PhysicalDisk` is unavailable (e.g. non-admin WMI fallback).
    pub fn from_model_and_interface(model: &str, interface_type: &str) -> Self {
        let m = model.to_ascii_lowercase();
        let i = interface_type.to_ascii_lowercase();
        if m.contains("nvme")
            || m.contains("990 pro")
            || m.contains("980 pro")
            || m.contains("970 evo")
            || m.contains("sn850")
            || m.contains("sn770")
            || m.contains("kc3000")
            || m.contains("p5 plus")
            || i.contains("nvme")
        {
            StorageBusKind::Nvme
        } else if m.contains("ssd")
            || m.contains("evo")
            || m.contains("qvo")
            || m.contains("mx500")
            || m.contains("bx500")
            || m.contains("solid state")
        {
            if i.contains("ide") || i.contains("sata") || i.contains("ata") {
                StorageBusKind::SataSsd
            } else {
                StorageBusKind::Ssd
            }
        } else if m.contains("hdd")
            || m.contains("barracuda")
            || m.contains("ironwolf")
            || m.contains("wd blue")
            || m.contains("wd red")
            || m.contains("wd black")
            || m.contains("skyhawk")
        {
            StorageBusKind::Hdd
        } else {
            StorageBusKind::Unknown
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageDeviceInfo {
    pub model: String,
    pub interface_type: String,
    pub size_gb: u64,
    /// Bus/media speed tier (NVMe > SATA SSD > HDD) for install target recommendation.
    #[serde(default)]
    pub bus_kind: StorageBusKind,
    /// True if Windows currently boots/runs from this physical disk.
    #[serde(default)]
    pub is_current_system_disk: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkAdapterInfo {
    pub name: String,
    pub manufacturer: String,
    pub is_wifi: bool,
    pub pnp_device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Win11Compatibility {
    pub is_compatible: bool,
    pub uefi_ok: bool,
    pub secure_boot_enabled: Option<bool>,
    pub tpm2_ok: Option<bool>,
    pub ram_ok: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverCategory {
    Network,
    Storage,
    GpuDisplay,
    ChipsetAndAudio,
    CompanionTool,
}

impl DriverCategory {
    pub fn label(&self) -> &'static str {
        match self {
            DriverCategory::Network => "Network",
            DriverCategory::Storage => "Storage",
            DriverCategory::GpuDisplay => "Graphics",
            DriverCategory::ChipsetAndAudio => "Motherboard & Audio",
            DriverCategory::CompanionTool => "Driver Tool",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedDriver {
    pub id: String,
    pub component_label: String,
    pub driver_name: String,
    pub reason: String,
    pub category: DriverCategory,
    /// If set, also installs this official companion software via WinGet (e.g. NVIDIA App).
    #[serde(default)]
    pub winget_id: Option<String>,
    /// If set, matches a software catalog ID so it isn't installed twice.
    #[serde(default)]
    pub catalog_software_id: Option<String>,
    pub default_selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingDriverDevice {
    pub name: String,
    pub pnp_device_id: String,
    pub error_code: u32,
    pub status_hint: String,
    pub recommended_action: String,
    #[serde(default)]
    pub download_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareRecommendation {
    pub title: String,
    pub reason: String,
    pub suggested_software_id: Option<String>,
    pub suggested_tweak_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub detected_at: DateTime<Utc>,
    pub hostname: String,
    pub current_os_name: String,
    /// SMBIOS System UUID (filtered against dummy placeholder UUIDs) for safe PC matching during driver restore.
    #[serde(default)]
    pub system_uuid: Option<String>,
    pub cpu: CpuInfo,
    pub gpus: Vec<GpuInfo>,
    pub total_memory_gb: f64,
    pub motherboard: MotherboardInfo,
    pub firmware: FirmwareInfo,
    pub tpm: TpmInfo,
    pub storage_devices: Vec<StorageDeviceInfo>,
    pub storage_controllers: Vec<String>,
    pub network_adapters: Vec<NetworkAdapterInfo>,
    pub is_laptop: bool,
    pub win11_compatibility: Win11Compatibility,
    pub recommendations: Vec<HardwareRecommendation>,
    #[serde(default)]
    pub recommended_drivers: Vec<RecommendedDriver>,
    /// Devices reported by Windows Device Manager with missing or broken drivers (ConfigManagerErrorCode != 0).
    #[serde(default)]
    pub missing_drivers: Vec<MissingDriverDevice>,
}

/// Lightweight hardware identity used during Windows `specialize` to verify that staged PC
/// drivers belong to THIS exact machine (without running a full process/DXGI/PnP hardware scan).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcIdentity {
    pub system_uuid: Option<String>,
    pub motherboard_manufacturer: String,
    pub motherboard_product: String,
}

impl HardwareProfile {
    pub fn has_dedicated_gpu(&self) -> bool {
        self.gpus.iter().any(|g| g.is_dedicated)
    }

    pub fn has_gpu_vendor(&self, vendor: GpuVendor) -> bool {
        self.gpus.iter().any(|g| g.vendor == vendor)
    }

    pub fn has_wifi(&self) -> bool {
        self.network_adapters.iter().any(|n| n.is_wifi)
    }

    pub fn has_special_storage_controller(&self) -> bool {
        self.storage_controllers.iter().any(|c| {
            let l = c.to_lowercase();
            l.contains("vmd") || l.contains("raid") || l.contains("rst") || l.contains("optane")
        })
    }

    pub fn pc_identity(&self) -> PcIdentity {
        PcIdentity {
            system_uuid: self.system_uuid.clone(),
            motherboard_manufacturer: self.motherboard.manufacturer.clone(),
            motherboard_product: self.motherboard.product.clone(),
        }
    }

    /// Returns true if `other` is almost certainly the exact same physical PC:
    /// - When BOTH sides have a valid SMBIOS UUID, they MUST match (different UUIDs are always
    ///   different PCs, even with identical motherboard models).
    /// - Only when at least one UUID is missing do we fall back to motherboard manufacturer +
    ///   product, rejecting common OEM SMBIOS placeholders (e.g. `"Default string"`).
    pub fn matches_pc_identity(&self, other: &PcIdentity) -> bool {
        if let (Some(a), Some(b)) = (
            self.system_uuid.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            other.system_uuid.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        ) {
            return a.eq_ignore_ascii_case(b);
        }
        let m1 = self.motherboard.manufacturer.trim();
        let p1 = self.motherboard.product.trim();
        let m2 = other.motherboard_manufacturer.trim();
        let p2 = other.motherboard_product.trim();
        !is_generic_smbios_placeholder(m1)
            && !is_generic_smbios_placeholder(p1)
            && m1.eq_ignore_ascii_case(m2)
            && p1.eq_ignore_ascii_case(p2)
    }

    /// Convenience wrapper comparing two full hardware profiles.
    pub fn matches_same_pc(&self, other: &HardwareProfile) -> bool {
        self.matches_pc_identity(&other.pc_identity())
    }

    /// Returns the index of the drive Windows currently runs from (`is_current_system_disk`).
    ///
    /// Used as the ONLY safe default pre-selection for the install guide: a faster secondary
    /// drive (e.g. a 4 TB NVMe data disk alongside a SATA Windows SSD) must NEVER be
    /// pre-selected for deletion. Returns `None` if the current system disk was not detected.
    pub fn current_system_disk_index(&self) -> Option<usize> {
        self.storage_devices
            .iter()
            .position(|d| d.is_current_system_disk)
    }

    /// If another internal drive (`>= 64 GB`) is in a strictly faster tier than the current
    /// Windows system disk (e.g. an NVMe SSD while Windows currently sits on a SATA SSD or HDD),
    /// returns its index strictly as a non-selected UI hint (never pre-selected!).
    pub fn faster_alternative_disk_index(&self) -> Option<usize> {
        let sys_idx = self.current_system_disk_index()?;
        let sys_priority = self.storage_devices[sys_idx].bus_kind.install_priority();
        self.storage_devices
            .iter()
            .enumerate()
            .filter(|(idx, d)| {
                *idx != sys_idx
                    && d.size_gb >= 64
                    && d.bus_kind.install_priority() > sys_priority
            })
            .max_by_key(|(_, d)| (d.bus_kind.install_priority(), d.size_gb))
            .map(|(idx, _)| idx)
    }
}

pub fn is_generic_smbios_placeholder(raw: &str) -> bool {
    let norm = raw.trim().to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "" | "unknown"
            | "unbekannt"
            | "default string"
            | "to be filled by o.e.m."
            | "to be filled by oem"
            | "system manufacturer"
            | "system product name"
            | "not specified"
            | "not applicable"
            | "none"
            | "n/a"
            | "oem"
            | "o.e.m."
            | "invalid"
            | "base board"
            | "motherboard"
    )
}

pub fn sanitize_system_uuid(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_uppercase();
    let placeholders = [
        "",
        "00000000-0000-0000-0000-000000000000",
        "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
        "03000200-0400-0500-0006-000700080009",
    ];
    if placeholders.contains(&trimmed.as_str()) {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_strictly_to_current_system_disk_and_only_hints_faster_drive() {
        let mut hw = HardwareProfile {
            detected_at: Utc::now(),
            hostname: "TEST-PC".into(),
            current_os_name: "Windows 11".into(),
            system_uuid: None,
            cpu: CpuInfo {
                name: "CPU".into(),
                manufacturer: "AMD".into(),
                physical_cores: 8,
                logical_cores: 16,
                architecture: "x86_64".into(),
            },
            gpus: Vec::new(),
            total_memory_gb: 32.0,
            motherboard: MotherboardInfo {
                manufacturer: "ASUSTeK".into(),
                product: "B650".into(),
                bios_vendor: "AMI".into(),
                bios_version: "1".into(),
            },
            firmware: FirmwareInfo {
                mode: FirmwareMode::Uefi,
                secure_boot_enabled: Some(true),
            },
            tpm: TpmInfo {
                present: Some(true),
                version: "2.0".into(),
                note: None,
            },
            storage_devices: vec![
                StorageDeviceInfo {
                    model: "Seagate BarraCuda 4TB".into(),
                    interface_type: "SATA".into(),
                    size_gb: 3726,
                    bus_kind: StorageBusKind::Hdd,
                    is_current_system_disk: false,
                },
                StorageDeviceInfo {
                    model: "Samsung SSD 850 EVO 500GB".into(),
                    interface_type: "SATA".into(),
                    size_gb: 465,
                    bus_kind: StorageBusKind::SataSsd,
                    is_current_system_disk: true,
                },
                StorageDeviceInfo {
                    model: "Samsung SSD 990 PRO 4TB".into(),
                    interface_type: "NVMe".into(),
                    size_gb: 3726,
                    bus_kind: StorageBusKind::Nvme,
                    is_current_system_disk: false,
                },
            ],
            storage_controllers: Vec::new(),
            network_adapters: Vec::new(),
            is_laptop: false,
            win11_compatibility: Win11Compatibility {
                is_compatible: true,
                uefi_ok: true,
                secure_boot_enabled: Some(true),
                tpm2_ok: Some(true),
                ram_ok: true,
                warnings: Vec::new(),
            },
            recommendations: Vec::new(),
            recommended_drivers: Vec::new(),
            missing_drivers: Vec::new(),
        };

        // Windows runs on SATA SSD (idx 1) -> NEVER pre-select the 4 TB NVMe data drive!
        assert_eq!(hw.current_system_disk_index(), Some(1));
        // The faster NVMe is surfaced only as an optional hint (idx 2).
        assert_eq!(hw.faster_alternative_disk_index(), Some(2));

        // Without any detected system disk -> pre-select NOTHING!
        hw.storage_devices[1].is_current_system_disk = false;
        assert_eq!(hw.current_system_disk_index(), None);
        assert_eq!(hw.faster_alternative_disk_index(), None);
    }

    #[test]
    fn matches_pc_identity_rejects_different_uuids_and_oem_placeholders() {
        let mut hw = HardwareProfile {
            detected_at: Utc::now(),
            hostname: "TEST-PC".into(),
            current_os_name: "Windows 11".into(),
            system_uuid: Some("11111111-1111-1111-1111-111111111111".into()),
            cpu: CpuInfo {
                name: "CPU".into(),
                manufacturer: "AMD".into(),
                physical_cores: 8,
                logical_cores: 16,
                architecture: "x86_64".into(),
            },
            gpus: Vec::new(),
            total_memory_gb: 32.0,
            motherboard: MotherboardInfo {
                manufacturer: "ASUSTeK COMPUTER INC.".into(),
                product: "ROG STRIX B650-A".into(),
                bios_vendor: "AMI".into(),
                bios_version: "1".into(),
            },
            firmware: FirmwareInfo {
                mode: FirmwareMode::Uefi,
                secure_boot_enabled: Some(true),
            },
            tpm: TpmInfo {
                present: Some(true),
                version: "2.0".into(),
                note: None,
            },
            storage_devices: Vec::new(),
            storage_controllers: Vec::new(),
            network_adapters: Vec::new(),
            is_laptop: false,
            win11_compatibility: Win11Compatibility {
                is_compatible: true,
                uefi_ok: true,
                secure_boot_enabled: Some(true),
                tpm2_ok: Some(true),
                ram_ok: true,
                warnings: Vec::new(),
            },
            recommendations: Vec::new(),
            recommended_drivers: Vec::new(),
            missing_drivers: Vec::new(),
        };

        // Different valid UUIDs must NEVER match even with identical motherboard model
        let other_uuid = PcIdentity {
            system_uuid: Some("22222222-2222-2222-2222-222222222222".into()),
            motherboard_manufacturer: "ASUSTeK COMPUTER INC.".into(),
            motherboard_product: "ROG STRIX B650-A".into(),
        };
        assert!(!hw.matches_pc_identity(&other_uuid));

        // Same UUID matches
        let same_uuid = PcIdentity {
            system_uuid: Some("11111111-1111-1111-1111-111111111111".into()),
            motherboard_manufacturer: String::new(),
            motherboard_product: String::new(),
        };
        assert!(hw.matches_pc_identity(&same_uuid));

        // Missing UUIDs with generic OEM placeholders must NEVER match
        hw.system_uuid = None;
        hw.motherboard.manufacturer = "Default string".into();
        hw.motherboard.product = "Default string".into();
        let placeholder_other = PcIdentity {
            system_uuid: None,
            motherboard_manufacturer: "Default string".into(),
            motherboard_product: "Default string".into(),
        };
        assert!(!hw.matches_pc_identity(&placeholder_other));

        hw.motherboard.manufacturer = "To be filled by O.E.M.".into();
        hw.motherboard.product = "B650".into();
        let oem_other = PcIdentity {
            system_uuid: None,
            motherboard_manufacturer: "To be filled by O.E.M.".into(),
            motherboard_product: "B650".into(),
        };
        assert!(!hw.matches_pc_identity(&oem_other));

        // Missing UUIDs with real, specific motherboard model still match
        hw.motherboard.manufacturer = "ASUSTeK COMPUTER INC.".into();
        hw.motherboard.product = "ROG STRIX B650-A".into();
        let real_board = PcIdentity {
            system_uuid: None,
            motherboard_manufacturer: "ASUSTeK COMPUTER INC.".into(),
            motherboard_product: "ROG STRIX B650-A".into(),
        };
        assert!(hw.matches_pc_identity(&real_board));
    }
}
