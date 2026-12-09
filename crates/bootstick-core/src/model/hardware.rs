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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageDeviceInfo {
    pub model: String,
    pub interface_type: String,
    pub size_gb: u64,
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

    /// Returns true if `other` is almost certainly the exact same physical PC (either via valid
    /// SMBIOS UUID or matching non-generic motherboard manufacturer + product).
    pub fn matches_pc_identity(&self, other: &PcIdentity) -> bool {
        if let (Some(a), Some(b)) = (&self.system_uuid, &other.system_uuid) {
            if !a.is_empty() && a.eq_ignore_ascii_case(b) {
                return true;
            }
        }
        let m1 = self.motherboard.manufacturer.trim();
        let p1 = self.motherboard.product.trim();
        let m2 = other.motherboard_manufacturer.trim();
        let p2 = other.motherboard_product.trim();
        !m1.is_empty()
            && !p1.is_empty()
            && !m1.eq_ignore_ascii_case("Unknown")
            && !p1.eq_ignore_ascii_case("Unknown")
            && !m1.eq_ignore_ascii_case("Unbekannt")
            && !p1.eq_ignore_ascii_case("Unbekannt")
            && m1.eq_ignore_ascii_case(m2)
            && p1.eq_ignore_ascii_case(p2)
    }

    /// Convenience wrapper comparing two full hardware profiles.
    pub fn matches_same_pc(&self, other: &HardwareProfile) -> bool {
        self.matches_pc_identity(&other.pc_identity())
    }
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
