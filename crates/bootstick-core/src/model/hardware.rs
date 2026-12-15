//! Hardware profile data types, storage tier classification, and PC identity matching.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Graphics adapter vendor classified by PCI vendor ID or adapter name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

impl GpuVendor {
    /// Classifies a GPU vendor from its PCI vendor ID (`0x10DE`, `0x1002`/`0x1022`, `0x8086`).
    pub fn from_pci_vendor_id(id: u32) -> Self {
        match id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            _ => Self::Unknown,
        }
    }

    /// Fallback vendor classification from a WMI display adapter name string.
    pub fn from_name(name: &str) -> Self {
        let l = name.to_lowercase();
        if ["nvidia", "geforce", "rtx", "gtx"]
            .iter()
            .any(|k| l.contains(k))
        {
            Self::Nvidia
        } else if l.contains("amd") || l.contains("radeon") {
            Self::Amd
        } else if l.contains("intel") {
            Self::Intel
        } else {
            Self::Unknown
        }
    }

    /// Human-readable GPU vendor name for UI labels and driver descriptions.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Unknown => "Unknown",
        }
    }
}

/// System boot firmware mode detected via `GetFirmwareType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareMode {
    Uefi,
    LegacyBios,
    Unknown,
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

/// Storage bus and media tier used to rank drives for Windows installation hints.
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
    /// Human-readable label for the storage tier.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Nvme => "NVMe SSD",
            Self::SataSsd => "SATA SSD",
            Self::Ssd => "SSD",
            Self::Hdd => "HDD",
            Self::Unknown => "Internal Drive",
        }
    }

    /// Higher score = faster / better suited for Windows installation.
    pub fn install_priority(&self) -> u8 {
        match self {
            Self::Nvme => 4,
            Self::SataSsd | Self::Ssd => 3,
            Self::Unknown => 2,
            Self::Hdd => 1,
        }
    }

    /// Maps Windows Storage WMI `MSFT_PhysicalDisk` `BusType` & `MediaType` codes.
    /// (`BusType`: 17 = NVMe, 11 = SATA; `MediaType`: 4 = SSD, 3 = HDD.)
    pub fn from_msft_codes(bus: u16, media: u16, model: &str) -> Self {
        match (bus, media) {
            (17, _) => Self::Nvme,
            (11, 4) => Self::SataSsd,
            (11, 3) => Self::Hdd,
            (_, 4) => Self::Ssd,
            (_, 3) => Self::Hdd,
            _ => Self::from_model_and_interface(model, ""),
        }
    }

    /// Heuristic fallback when `MSFT_PhysicalDisk` is unavailable (e.g. non-admin WMI fallback).
    pub fn from_model_and_interface(model: &str, iface: &str) -> Self {
        let (m, i) = (model.to_ascii_lowercase(), iface.to_ascii_lowercase());
        let has = |keys: &[&str]| keys.iter().any(|k| m.contains(k));
        if has(&[
            "nvme", "990 pro", "980 pro", "970 evo", "sn850", "sn770", "sn750", "sn580", "sn570",
            "kc3000", "p5 plus",
        ]) || i.contains("nvme")
        {
            Self::Nvme
        } else if has(&[
            "ssd",
            "evo",
            "qvo",
            "mx500",
            "bx500",
            "sa510",
            "sa500",
            "q5",
            "solid state",
        ]) {
            if ["ide", "sata", "ata"].iter().any(|k| i.contains(k)) {
                Self::SataSsd
            } else {
                Self::Ssd
            }
        } else if has(&[
            "hdd",
            "barracuda",
            "ironwolf",
            "wd blue",
            "wd red",
            "wd black",
            "skyhawk",
        ]) {
            Self::Hdd
        } else {
            Self::Unknown
        }
    }
}

/// Internal storage drive detected on the PC.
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

/// Driver backup or companion-tool category shown in the driver selection UI.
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
    /// Human-readable category label.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Network => "Network",
            Self::Storage => "Storage",
            Self::GpuDisplay => "Graphics",
            Self::ChipsetAndAudio => "Motherboard & Audio",
            Self::CompanionTool => "Driver Tool",
        }
    }
}

/// Recommended driver backup item or vendor companion tool derived from detected hardware.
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

/// Hardware device currently reporting a missing or broken driver in Device Manager.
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

/// Full snapshot of the creator PC's detected hardware, Windows 11 readiness, and driver recommendations.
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
    pub network_adapters: Vec<NetworkAdapterInfo>,
    pub win11_compatibility: Win11Compatibility,
    #[serde(default)]
    pub recommended_drivers: Vec<RecommendedDriver>,
    /// Devices reported by Windows Device Manager with missing or broken drivers (`ConfigManagerErrorCode != 0`).
    #[serde(default)]
    pub missing_drivers: Vec<MissingDriverDevice>,
}

/// Lightweight hardware identity used during Windows `specialize` to verify that staged PC
/// drivers belong to THIS exact machine (without running a full DXGI/PnP hardware scan).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcIdentity {
    pub system_uuid: Option<String>,
    pub motherboard_manufacturer: String,
    pub motherboard_product: String,
}

impl HardwareProfile {
    /// Returns true if any detected GPU belongs to `vendor`.
    pub fn has_gpu_vendor(&self, vendor: GpuVendor) -> bool {
        self.gpus.iter().any(|g| g.vendor == vendor)
    }

    /// Extracts the lightweight [`PcIdentity`] fields from this profile.
    pub fn pc_identity(&self) -> PcIdentity {
        PcIdentity {
            system_uuid: self.system_uuid.clone(),
            motherboard_manufacturer: self.motherboard.manufacturer.clone(),
            motherboard_product: self.motherboard.product.clone(),
        }
    }

    /// Returns true if `other` is almost certainly the exact same physical PC:
    /// - When BOTH sides have a valid, non-placeholder SMBIOS UUID (checked via
    ///   [`sanitize_system_uuid`]), they MUST match (different UUIDs are always different PCs,
    ///   even with identical motherboard models).
    /// - Only when at least one UUID is missing or a placeholder do we fall back to motherboard
    ///   manufacturer + product, rejecting common OEM SMBIOS placeholders (e.g. `"Default string"`).
    pub fn matches_pc_identity(&self, other: &PcIdentity) -> bool {
        if let (Some(a), Some(b)) = (
            self.system_uuid.as_deref().and_then(sanitize_system_uuid),
            other.system_uuid.as_deref().and_then(sanitize_system_uuid),
        ) {
            return a.eq_ignore_ascii_case(&b);
        }
        let (m1, p1) = (
            self.motherboard.manufacturer.trim(),
            self.motherboard.product.trim(),
        );
        let (m2, p2) = (
            other.motherboard_manufacturer.trim(),
            other.motherboard_product.trim(),
        );
        !is_generic_smbios_placeholder(m1)
            && !is_generic_smbios_placeholder(p1)
            && m1.eq_ignore_ascii_case(m2)
            && p1.eq_ignore_ascii_case(p2)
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
        let sys_prio = self.storage_devices[sys_idx].bus_kind.install_priority();
        self.storage_devices
            .iter()
            .enumerate()
            .filter(|(i, d)| {
                *i != sys_idx && d.size_gb >= 64 && d.bus_kind.install_priority() > sys_prio
            })
            .max_by_key(|(_, d)| (d.bus_kind.install_priority(), d.size_gb))
            .map(|(i, _)| i)
    }
}

/// Returns true if `raw` is empty or matches a common generic SMBIOS OEM placeholder string.
pub fn is_generic_smbios_placeholder(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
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

/// Normalizes an SMBIOS System UUID to uppercase and returns `None` for empty or known dummy
/// placeholder UUIDs (`00000000-...`, `FFFFFFFF-...`, `03000200-...`).
pub fn sanitize_system_uuid(raw: &str) -> Option<String> {
    let t = raw.trim().to_uppercase();
    (!matches!(
        t.as_str(),
        "" | "00000000-0000-0000-0000-000000000000"
            | "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF"
            | "03000200-0400-0500-0006-000700080009"
    ))
    .then_some(t)
}

#[cfg(test)]
pub(crate) fn test_profile(board: &str) -> HardwareProfile {
    HardwareProfile {
        detected_at: Utc::now(),
        hostname: board.into(),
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
            manufacturer: "ASUSTeK COMPUTER INC.".into(),
            product: board.into(),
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
        network_adapters: Vec::new(),
        win11_compatibility: Win11Compatibility {
            is_compatible: true,
            uefi_ok: true,
            secure_boot_enabled: Some(true),
            tpm2_ok: Some(true),
            ram_ok: true,
            warnings: Vec::new(),
        },
        recommended_drivers: Vec::new(),
        missing_drivers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_strictly_to_current_system_disk_and_only_hints_faster_drive() {
        let mut hw = test_profile("ROG STRIX B650-A");
        hw.storage_devices = vec![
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
        ];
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
    fn classifies_wd_blue_nvme_sata_ssd_and_hdd_models() {
        assert_eq!(
            StorageBusKind::from_model_and_interface("WD Blue SN580 1TB", ""),
            StorageBusKind::Nvme
        );
        assert_eq!(
            StorageBusKind::from_model_and_interface("WD Blue SA510 500GB", "SATA"),
            StorageBusKind::SataSsd
        );
        assert_eq!(
            StorageBusKind::from_model_and_interface("WD Blue 2TB", "SATA"),
            StorageBusKind::Hdd
        );
    }

    #[test]
    fn matches_pc_identity_rejects_different_uuids_and_oem_placeholders() {
        let id = |uuid: Option<&str>, m: &str, p: &str| PcIdentity {
            system_uuid: uuid.map(String::from),
            motherboard_manufacturer: m.into(),
            motherboard_product: p.into(),
        };
        let mut hw = test_profile("ROG STRIX B650-A");
        hw.system_uuid = Some("11111111-1111-1111-1111-111111111111".into());
        // Different valid UUIDs must NEVER match even with identical motherboard model
        assert!(!hw.matches_pc_identity(&id(
            Some("22222222-2222-2222-2222-222222222222"),
            "ASUSTeK COMPUTER INC.",
            "ROG STRIX B650-A"
        )));
        // Same UUID matches
        assert!(hw.matches_pc_identity(&id(Some("11111111-1111-1111-1111-111111111111"), "", "")));

        // Placeholder UUIDs + generic OEM placeholders must NEVER match
        hw.system_uuid = Some("00000000-0000-0000-0000-000000000000".into());
        hw.motherboard.manufacturer = "Default string".into();
        hw.motherboard.product = "Default string".into();
        assert!(!hw.matches_pc_identity(&id(
            Some("00000000-0000-0000-0000-000000000000"),
            "Default string",
            "Default string"
        )));

        hw.system_uuid = None;
        hw.motherboard.manufacturer = "To be filled by O.E.M.".into();
        hw.motherboard.product = "B650".into();
        assert!(!hw.matches_pc_identity(&id(None, "To be filled by O.E.M.", "B650")));

        // Missing UUIDs with real, specific motherboard model still match (but not if either field is empty)
        hw.motherboard.manufacturer = "ASUSTeK COMPUTER INC.".into();
        hw.motherboard.product = "ROG STRIX B650-A".into();
        assert!(hw.matches_pc_identity(&id(None, "ASUSTeK COMPUTER INC.", "ROG STRIX B650-A")));
        assert!(!hw.matches_pc_identity(&id(None, "", "ROG STRIX B650-A")));
        assert!(!hw.matches_pc_identity(&id(None, "ASUSTeK COMPUTER INC.", "")));
    }
}
