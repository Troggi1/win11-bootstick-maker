use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::catalog::CatalogBundle;
use crate::error::Result;
use crate::model::hardware::HardwareProfile;
use crate::model::os::TargetOs;
use crate::model::software::CustomSoftwareItem;
use crate::model::windows::WindowsSettings;

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverExportMode {
    /// Do not export any drivers from this PC (best if creating stick for a different PC).
    None,
    /// Export only critical third-party Network (Wi-Fi/Ethernet) and Storage (NVMe/RAID/VMD) drivers.
    NetworkAndStorage,
    /// Export all third-party drivers from the current PC via pnputil.
    AllThirdParty,
}

impl DriverExportMode {
    pub fn label(&self) -> &'static str {
        match self {
            DriverExportMode::None => "Do not export drivers (e.g. for a different PC)",
            DriverExportMode::NetworkAndStorage => {
                "Export Network & Storage drivers (recommended)"
            }
            DriverExportMode::AllThirdParty => "Export all third-party drivers",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartitionStrategy {
    /// GPT: 1.5 GB FAT32 UEFI Boot partition + NTFS data partition (fast, handles >4GB install.wim natively).
    DualPartitionGpt,
    /// Single FAT32 partition + automatic `DISM /Split-Image` if install.wim > 4 GB (highest legacy UEFI compatibility).
    SingleFat32Split,
}

impl PartitionStrategy {
    pub fn label(&self) -> &'static str {
        match self {
            PartitionStrategy::SingleFat32Split => {
                "Single FAT32 Partition + WIM Split (Recommended — 1 drive, maximum UEFI compatibility)"
            }
            PartitionStrategy::DualPartitionGpt => {
                "Dual-Partition GPT (FAT32 Boot + NTFS Data) — fast & required for install.esd > 4 GB"
            }
        }
    }
}

/// Complete serializable configuration written to `\bootstick\bootstick-config.json` on the USB stick
/// and used for saving/loading user profiles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupConfig {
    pub schema_version: u32,
    pub created_at: DateTime<Utc>,
    /// Unique build ID written to the stick so Windows Setup and bootstick-agent always match
    /// THIS exact stick and never accidentally pick up an older Bootstick.
    #[serde(default = "generate_build_id")]
    pub build_id: String,
    pub windows: WindowsSettings,
    pub selected_software_ids: Vec<String>,
    pub custom_software: Vec<CustomSoftwareItem>,
    pub remove_bloatware_ids: Vec<String>,
    pub enabled_tweak_ids: Vec<String>,
    pub driver_export: DriverExportMode,
    /// Selected recommended driver IDs from `hardware_profile.recommended_drivers`.
    #[serde(default)]
    pub selected_driver_ids: Vec<String>,
    pub partition_strategy: PartitionStrategy,
    pub hardware_profile: Option<HardwareProfile>,
    /// Optional local path to an offline AppInstaller .msixbundle (especially helpful for Windows 10).
    pub offline_appinstaller_path: Option<String>,
}

impl SetupConfig {
    pub fn default_recommended(catalogs: &CatalogBundle, target_os: TargetOs) -> Self {
        let windows = WindowsSettings {
            target_os,
            ..Default::default()
        };

        // No apps pre-selected by default (user picks manually or clicks "Detect Installed Apps")
        let selected_software_ids = Vec::new();

        let remove_bloatware_ids = catalogs
            .bloatware
            .iter()
            .filter(|b| b.default_remove && b.os.matches(target_os))
            .map(|b| b.id.clone())
            .collect();

        let enabled_tweak_ids = catalogs
            .tweaks
            .iter()
            .filter(|t| t.presets.iter().any(|p| p == "recommended") && t.os.matches(target_os))
            .map(|t| t.id.clone())
            .collect();

        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            created_at: Utc::now(),
            build_id: generate_build_id(),
            windows,
            selected_software_ids,
            custom_software: Vec::new(),
            remove_bloatware_ids,
            enabled_tweak_ids,
            driver_export: DriverExportMode::NetworkAndStorage,
            selected_driver_ids: Vec::new(),
            partition_strategy: PartitionStrategy::SingleFat32Split,
            hardware_profile: None,
            offline_appinstaller_path: None,
        }
    }

    pub fn apply_software_preset(&mut self, catalogs: &CatalogBundle, preset: &str) {
        self.selected_software_ids = catalogs
            .software
            .iter()
            .filter(|s| {
                s.os.matches(self.windows.target_os)
                    && s.presets.iter().any(|p| p == preset)
            })
            .map(|s| s.id.clone())
            .collect();
    }

    pub fn apply_tweak_preset(&mut self, catalogs: &CatalogBundle, preset: &str) {
        self.enabled_tweak_ids = catalogs
            .tweaks
            .iter()
            .filter(|t| {
                t.os.matches(self.windows.target_os)
                    && t.presets.iter().any(|p| p == preset)
            })
            .map(|t| t.id.clone())
            .collect();
    }

    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Returns a copy with any local account password cleared (never persist plaintext passwords
    /// in exported `.json` profiles or `bootstick-config.json` on the USB stick).
    pub fn redacted_clone(&self) -> Self {
        let mut copy = self.clone();
        if let crate::model::windows::AccountMode::LocalAccount { password, .. } =
            &mut copy.windows.account_mode
        {
            password.clear();
        }
        copy
    }

    pub fn save_redacted_to_file(&self, path: &Path) -> Result<()> {
        self.redacted_clone().save_to_file(path)
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let clean = raw.trim_start_matches('\u{feff}');
        let cfg: Self = serde_json::from_str(clean)?;
        Ok(cfg)
    }
}

pub fn generate_build_id() -> String {
    format!("bsm-{}", Utc::now().format("%Y%m%d-%H%M%S-%3f"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::windows::AccountMode;

    #[test]
    fn redacted_clone_strips_plaintext_password() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "TopSecretPassword!".into(),
        };

        let redacted = cfg.redacted_clone();
        match redacted.windows.account_mode {
            AccountMode::LocalAccount { password, username, .. } => {
                assert_eq!(username, "Max");
                assert!(password.is_empty());
            }
            _ => panic!("expected LocalAccount"),
        }
    }
}
