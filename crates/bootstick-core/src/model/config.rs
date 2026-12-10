use std::collections::BTreeSet;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::catalog::CatalogBundle;
use crate::error::Result;
use crate::model::hardware::{DriverCategory, HardwareProfile, StorageBusKind};
use crate::model::os::{validate_setup_config, TargetOs, ValidationIssue};
use crate::model::software::CustomSoftwareItem;
use crate::model::tweaks::TweakPreset;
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

/// Whether this Bootstick is tailored for reinstalling THIS PC (enables local driver export,
/// current PC's Windows edition auto-selection, and the personal drive guide) or intended as
/// a clean generic Windows 11 installer for another PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetScope {
    #[default]
    ThisPc,
    AnotherPc,
}

/// Pure guide-only action for an internal drive on the creator PC (NEVER wipes disks in
/// `autounattend.xml` — only produces clear GB + model instructions in `Reinstall_Guide.html`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskGuideAction {
    /// Target drive where the user plans to install Windows (delete old partitions & install here).
    InstallWindows,
    /// Keep all partitions and data on this drive untouched.
    #[default]
    KeepUntouched,
    /// Secondary drive the user intentionally plans to erase during Windows Setup.
    WipeAlso,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInstallPlanEntry {
    pub model: String,
    pub size_gb: u64,
    #[serde(default)]
    pub bus_kind: StorageBusKind,
    pub action: DiskGuideAction,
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
    pub selected_software_ids: BTreeSet<String>,
    pub custom_software: Vec<CustomSoftwareItem>,
    pub remove_bloatware_ids: BTreeSet<String>,
    pub enabled_tweak_ids: BTreeSet<String>,
    pub driver_export: DriverExportMode,
    /// Selected recommended driver IDs from `hardware_profile.recommended_drivers`.
    #[serde(default)]
    pub selected_driver_ids: BTreeSet<String>,
    /// Whether this stick is built for reinstalling THIS PC or for another PC.
    #[serde(default)]
    pub target_scope: TargetScope,
    pub hardware_profile: Option<HardwareProfile>,
    /// Optional guide-only drive plan for Step 3 of `Reinstall_Guide.html` (never auto-wipes!).
    #[serde(default)]
    pub disk_install_plan: Vec<DiskInstallPlanEntry>,
    /// Optional post-copy unbuffered SHA-256 verification of key files written to the USB drive.
    #[serde(default)]
    pub verify_after_copy: bool,
    /// Runtime-only marker set when loading a legacy v1 profile that did not have a
    /// `selected_driver_ids` field, so `driver_export_plan()` honors legacy `driver_export`
    /// instead of silently exporting zero drivers.
    #[serde(skip)]
    pub legacy_driver_selection: bool,
}

/// Single source of truth reconciling per-component `selected_driver_ids` with legacy
/// `DriverExportMode` for both disk-space estimation and actual driver export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverExportPlan {
    pub winpe_boot: Vec<DriverCategory>,
    pub post_specialize: Vec<DriverCategory>,
    pub legacy_all_third_party: bool,
}

impl DriverExportPlan {
    pub fn is_empty(&self) -> bool {
        self.winpe_boot.is_empty() && self.post_specialize.is_empty() && !self.legacy_all_third_party
    }
}

impl SetupConfig {
    pub fn default_recommended(catalogs: &CatalogBundle) -> Self {
        let windows = WindowsSettings {
            target_os: TargetOs::Windows11,
            ..Default::default()
        };

        // No apps pre-selected by default (user picks manually or clicks "Detect Installed Apps")
        let selected_software_ids = BTreeSet::new();

        let remove_bloatware_ids = catalogs
            .bloatware
            .iter()
            .filter(|b| b.default_remove)
            .map(|b| b.id.clone())
            .collect();

        let enabled_tweak_ids = catalogs
            .tweaks
            .iter()
            .filter(|t| t.has_preset(TweakPreset::Recommended))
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
            selected_driver_ids: BTreeSet::new(),
            target_scope: TargetScope::ThisPc,
            hardware_profile: None,
            disk_install_plan: Vec::new(),
            verify_after_copy: false,
            legacy_driver_selection: false,
        }
    }

    /// Builds a safe default guide-only disk plan from `hw`: ONLY the current Windows system disk
    /// is pre-selected as `InstallWindows` (never a faster data drive!). If no system disk could
    /// be detected, every drive defaults to `KeepUntouched` so the user must choose explicitly.
    pub fn default_disk_install_plan(hw: &HardwareProfile) -> Vec<DiskInstallPlanEntry> {
        let sys_idx = hw.current_system_disk_index();
        hw.storage_devices
            .iter()
            .enumerate()
            .map(|(idx, d)| DiskInstallPlanEntry {
                model: d.model.clone(),
                size_gb: d.size_gb,
                bus_kind: d.bus_kind,
                action: if sys_idx == Some(idx) {
                    DiskGuideAction::InstallWindows
                } else {
                    DiskGuideAction::KeepUntouched
                },
            })
            .collect()
    }

    pub fn validate(&self) -> Vec<ValidationIssue> {
        validate_setup_config(self)
    }

    /// Reconciles `selected_driver_ids` (when a hardware profile with recommended drivers is
    /// present) and legacy `driver_export` into a single export plan.
    /// Always returns an empty plan when `target_scope == TargetScope::AnotherPc`.
    pub fn driver_export_plan(&self) -> DriverExportPlan {
        if self.target_scope == TargetScope::AnotherPc {
            return DriverExportPlan {
                winpe_boot: Vec::new(),
                post_specialize: Vec::new(),
                legacy_all_third_party: false,
            };
        }
        if !self.legacy_driver_selection {
            if let Some(hw) = self
                .hardware_profile
                .as_ref()
                .filter(|hw| !hw.recommended_drivers.is_empty())
            {
                let mut winpe_boot = Vec::new();
                let mut post_specialize = Vec::new();
                for drv in &hw.recommended_drivers {
                    if !self.selected_driver_ids.contains(&drv.id) {
                        continue;
                    }
                    match drv.category {
                        DriverCategory::Network | DriverCategory::Storage => {
                            if !winpe_boot.contains(&drv.category) {
                                winpe_boot.push(drv.category);
                            }
                        }
                        DriverCategory::GpuDisplay | DriverCategory::ChipsetAndAudio => {
                            if !post_specialize.contains(&drv.category) {
                                post_specialize.push(drv.category);
                            }
                        }
                        DriverCategory::CompanionTool => {}
                    }
                }
                return DriverExportPlan {
                    winpe_boot,
                    post_specialize,
                    legacy_all_third_party: false,
                };
            }
        }
        match self.driver_export {
                DriverExportMode::None => DriverExportPlan {
                    winpe_boot: Vec::new(),
                    post_specialize: Vec::new(),
                    legacy_all_third_party: false,
                },
                DriverExportMode::NetworkAndStorage => DriverExportPlan {
                    winpe_boot: vec![DriverCategory::Network, DriverCategory::Storage],
                    post_specialize: Vec::new(),
                    legacy_all_third_party: false,
                },
                DriverExportMode::AllThirdParty => DriverExportPlan {
                    winpe_boot: vec![DriverCategory::Network, DriverCategory::Storage],
                    post_specialize: Vec::new(),
                    legacy_all_third_party: true,
                },
        }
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

    /// Replaces the hardware profile with the one detected on THIS (creator) PC.
    ///
    /// Drivers are always exported from the creator PC, and the agent only installs them when the
    /// target matches `hardware_profile`. A profile file saved on another PC must therefore never
    /// bring its own hardware profile along — otherwise drivers of this PC would be force-installed
    /// onto the other PC.
    pub fn with_local_hardware(mut self, local: Option<HardwareProfile>) -> Self {
        self.disk_install_plan = local
            .as_ref()
            .map(Self::default_disk_install_plan)
            .unwrap_or_default();
        self.hardware_profile = local;
        self
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let clean = raw.trim_start_matches('\u{feff}');
        let value: serde_json::Value = serde_json::from_str(clean)?;
        let mut cfg: Self = serde_json::from_value(value.clone())?;

        // Legacy v1 profiles had no `user_locale` field; default to `ui_language` instead of `en-US`
        let missing_user_locale = value
            .get("windows")
            .and_then(|w| w.get("user_locale"))
            .is_none_or(|v| v.is_null());
        if missing_user_locale && !cfg.windows.ui_language.trim().is_empty() {
            cfg.windows.user_locale = cfg.windows.ui_language.clone();
        }

        // Legacy v1 profiles had no `selected_driver_ids` field; keep honoring `driver_export`
        let missing_selected_drivers = value.get("selected_driver_ids").is_none_or(|v| v.is_null());
        if missing_selected_drivers && cfg.driver_export != DriverExportMode::None {
            cfg.legacy_driver_selection = true;
        }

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

    fn sample_hw(board: &str) -> HardwareProfile {
        use crate::model::hardware::*;
        HardwareProfile {
            detected_at: Utc::now(),
            hostname: board.into(),
            current_os_name: "Windows".into(),
            system_uuid: None,
            cpu: CpuInfo {
                name: "CPU".into(),
                manufacturer: "Vendor".into(),
                physical_cores: 4,
                logical_cores: 8,
                architecture: "x86_64".into(),
            },
            gpus: Vec::new(),
            total_memory_gb: 16.0,
            motherboard: MotherboardInfo {
                manufacturer: "ASUSTeK".into(),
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
        }
    }

    #[test]
    fn loaded_profile_never_keeps_a_foreign_hardware_profile() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut saved_on_other_pc = SetupConfig::default_recommended(&catalogs);
        saved_on_other_pc.hardware_profile = Some(sample_hw("OTHER-BOARD"));
        saved_on_other_pc.disk_install_plan = vec![DiskInstallPlanEntry {
            model: "Foreign SSD".into(),
            size_gb: 931,
            bus_kind: StorageBusKind::Nvme,
            action: DiskGuideAction::InstallWindows,
        }];

        // Round-trip through JSON like a real profile file
        let loaded: SetupConfig =
            serde_json::from_str(&serde_json::to_string(&saved_on_other_pc).unwrap()).unwrap();
        assert!(loaded.hardware_profile.is_some());

        let adopted = loaded.clone().with_local_hardware(Some(sample_hw("THIS-BOARD")));
        assert_eq!(
            adopted.hardware_profile.unwrap().motherboard.product,
            "THIS-BOARD"
        );
        // Foreign disk plan must never leak onto another PC
        assert!(adopted.disk_install_plan.is_empty());

        // Local scan not finished yet -> no hardware profile or disk plan at all
        let without_local = loaded.with_local_hardware(None);
        assert!(without_local.hardware_profile.is_none());
        assert!(without_local.disk_install_plan.is_empty());
    }

    #[test]
    fn default_disk_plan_preselects_only_system_disk_and_nothing_when_unknown() {
        use crate::model::hardware::StorageDeviceInfo;

        let mut hw = sample_hw("PC");
        hw.storage_devices = vec![
            StorageDeviceInfo {
                model: "SATA System SSD".into(),
                interface_type: "SATA".into(),
                size_gb: 465,
                bus_kind: StorageBusKind::SataSsd,
                is_current_system_disk: true,
            },
            StorageDeviceInfo {
                model: "Large NVMe Data Drive".into(),
                interface_type: "NVMe".into(),
                size_gb: 3726,
                bus_kind: StorageBusKind::Nvme,
                is_current_system_disk: false,
            },
        ];

        let plan = SetupConfig::default_disk_install_plan(&hw);
        assert_eq!(plan[0].action, DiskGuideAction::InstallWindows);
        assert_eq!(plan[1].action, DiskGuideAction::KeepUntouched);

        // If no system disk is detected, NOTHING is pre-selected!
        hw.storage_devices[0].is_current_system_disk = false;
        let plan_unknown = SetupConfig::default_disk_install_plan(&hw);
        assert!(plan_unknown
            .iter()
            .all(|d| d.action == DiskGuideAction::KeepUntouched));
    }

    #[test]
    fn another_pc_scope_never_exports_local_drivers() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert!(!cfg.driver_export_plan().is_empty());

        cfg.target_scope = TargetScope::AnotherPc;
        assert!(cfg.driver_export_plan().is_empty());
    }

    #[test]
    fn redacted_clone_strips_plaintext_password() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "TopSecretPassword!".into(),
            require_password_change_at_next_login: false,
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

    #[test]
    fn loads_legacy_v1_profile_json_with_arrays_and_missing_new_fields() {
        let legacy_json = r#"{
            "schema_version": 1,
            "created_at": "2026-01-01T12:00:00Z",
            "windows": {
                "target_os": "windows11",
                "account_mode": {
                    "mode": "local_account",
                    "username": "Alex",
                    "display_name": "Alex",
                    "password": ""
                },
                "computer_name": "ALEX-PC",
                "ui_language": "de-DE",
                "input_locale": "0407:00000407",
                "timezone": "W. Europe Standard Time",
                "image_index": null,
                "bypass_tpm_check": false,
                "bypass_secure_boot_check": false,
                "bypass_ram_check": false,
                "bypass_cpu_check": false,
                "skip_privacy_questions": true,
                "hide_wireless_setup": false
            },
            "selected_software_ids": ["firefox", "firefox", "vlc"],
            "custom_software": [],
            "remove_bloatware_ids": ["bing-news"],
            "enabled_tweak_ids": ["dark-mode", "dark-mode"],
            "driver_export": "network_and_storage",
            "partition_strategy": "single_fat32_split",
            "hardware_profile": null,
            "offline_appinstaller_path": null
        }"#;

        let tmp_path = std::env::temp_dir().join(format!(
            "bootstick_legacy_v1_test_{}.json",
            std::process::id()
        ));
        std::fs::write(&tmp_path, legacy_json).unwrap();
        let loaded = SetupConfig::load_from_file(&tmp_path)
            .expect("legacy v1 profile must still load cleanly via load_from_file");
        let _ = std::fs::remove_file(&tmp_path);

        assert_eq!(loaded.selected_software_ids.len(), 2);
        assert!(loaded.selected_software_ids.contains("firefox"));
        assert!(loaded.selected_software_ids.contains("vlc"));
        assert_eq!(loaded.enabled_tweak_ids.len(), 1);
        assert!(!loaded.verify_after_copy);
        // Legacy v1 missing user_locale must inherit ui_language ("de-DE"), not "en-US"
        assert_eq!(loaded.windows.user_locale, "de-DE");
        // Legacy v1 missing selected_driver_ids must still export drivers per legacy driver_export
        assert!(loaded.legacy_driver_selection);
        let mut hw = sample_hw("LOCAL-BOARD");
        hw.recommended_drivers.push(crate::model::hardware::RecommendedDriver {
            id: "drv_net".into(),
            component_label: "LAN".into(),
            driver_name: "LAN".into(),
            category: DriverCategory::Network,
            reason: String::new(),
            default_selected: true,
            catalog_software_id: None,
            winget_id: None,
        });
        let with_hw = loaded.with_local_hardware(Some(hw));
        let plan = with_hw.driver_export_plan();
        assert!(plan.winpe_boot.contains(&DriverCategory::Network));
        assert!(plan.winpe_boot.contains(&DriverCategory::Storage));
        assert!(matches!(
            with_hw.windows.account_mode,
            AccountMode::LocalAccount {
                require_password_change_at_next_login: false,
                ..
            }
        ));
    }

    #[test]
    fn loads_legacy_v1_win10_dual_partition_profile_as_win11() {
        let legacy_win10_json = r#"{
            "schema_version": 1,
            "created_at": "2026-01-01T12:00:00Z",
            "windows": {
                "target_os": "windows10",
                "account_mode": { "mode": "microsoft_account" },
                "computer_name": "LEGACY-PC",
                "ui_language": "de-DE",
                "input_locale": "0407:00000407",
                "timezone": "W. Europe Standard Time",
                "image_index": null,
                "bypass_tpm_check": false,
                "bypass_secure_boot_check": false,
                "bypass_ram_check": false,
                "bypass_cpu_check": false,
                "skip_privacy_questions": true,
                "hide_wireless_setup": false
            },
            "selected_software_ids": ["7zip"],
            "custom_software": [],
            "remove_bloatware_ids": ["bing-news"],
            "enabled_tweak_ids": ["dark-mode"],
            "driver_export": "network_and_storage",
            "partition_strategy": "dual_partition_gpt",
            "hardware_profile": null,
            "offline_appinstaller_path": "C:\\temp\\appinstaller.msixbundle"
        }"#;

        let loaded: SetupConfig = serde_json::from_str(legacy_win10_json)
            .expect("legacy Win10 / Dual-Partition v1 profile must still load cleanly");
        assert_eq!(loaded.windows.target_os, TargetOs::Windows11);
        assert_eq!(loaded.target_scope, TargetScope::ThisPc);
        assert!(loaded.selected_software_ids.contains("7zip"));
    }
}
