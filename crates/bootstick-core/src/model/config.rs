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
use crate::model::windows::{AccountMode, WindowsSettings};

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverExportMode {
    None,
    NetworkAndStorage,
    AllThirdParty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetScope {
    #[default]
    ThisPc,
    AnotherPc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskGuideAction {
    InstallWindows,
    #[default]
    KeepUntouched,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupConfig {
    pub schema_version: u32,
    pub created_at: DateTime<Utc>,
    #[serde(default = "generate_build_id")]
    pub build_id: String,
    pub windows: WindowsSettings,
    pub selected_software_ids: BTreeSet<String>,
    pub custom_software: Vec<CustomSoftwareItem>,
    pub remove_bloatware_ids: BTreeSet<String>,
    pub enabled_tweak_ids: BTreeSet<String>,
    pub driver_export: DriverExportMode,
    #[serde(default)]
    pub selected_driver_ids: BTreeSet<String>,
    #[serde(default)]
    pub target_scope: TargetScope,
    pub hardware_profile: Option<HardwareProfile>,
    #[serde(default)]
    pub disk_install_plan: Vec<DiskInstallPlanEntry>,
    #[serde(default)]
    pub verify_after_copy: bool,
    #[serde(skip)]
    pub legacy_driver_selection: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverExportPlan {
    pub winpe_boot: Vec<DriverCategory>,
    pub post_specialize: Vec<DriverCategory>,
    pub legacy_all_third_party: bool,
}

impl DriverExportPlan {
    pub fn is_empty(&self) -> bool {
        self.winpe_boot.is_empty()
            && self.post_specialize.is_empty()
            && !self.legacy_all_third_party
    }
}

fn strip_null_key(map: &mut serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    match map.get(key) {
        None => true,
        Some(v) if v.is_null() => {
            map.remove(key);
            true
        }
        _ => false,
    }
}

impl SetupConfig {
    pub fn default_recommended(catalogs: &CatalogBundle) -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            created_at: Utc::now(),
            build_id: generate_build_id(),
            windows: WindowsSettings {
                target_os: TargetOs::Windows11,
                ..Default::default()
            },
            selected_software_ids: BTreeSet::new(),
            custom_software: Vec::new(),
            remove_bloatware_ids: catalogs
                .bloatware
                .iter()
                .filter(|b| b.default_remove)
                .map(|b| b.id.clone())
                .collect(),
            enabled_tweak_ids: catalogs
                .tweaks
                .iter()
                .filter(|t| t.has_preset(TweakPreset::Recommended))
                .map(|t| t.id.clone())
                .collect(),
            driver_export: DriverExportMode::NetworkAndStorage,
            selected_driver_ids: BTreeSet::new(),
            target_scope: TargetScope::ThisPc,
            hardware_profile: None,
            disk_install_plan: Vec::new(),
            verify_after_copy: false,
            legacy_driver_selection: false,
        }
    }

    pub fn default_disk_install_plan(hw: &HardwareProfile) -> Vec<DiskInstallPlanEntry> {
        let sys_idx = hw.current_system_disk_index();
        hw.storage_devices
            .iter()
            .enumerate()
            .map(|(i, d)| DiskInstallPlanEntry {
                model: d.model.clone(),
                size_gb: d.size_gb,
                bus_kind: d.bus_kind,
                action: if sys_idx == Some(i) {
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
    pub fn selected_app_count(&self) -> usize {
        self.selected_software_ids.len() + self.custom_software.len()
    }
    pub fn target_install_drive(&self) -> Option<&DiskInstallPlanEntry> {
        self.disk_install_plan
            .iter()
            .find(|d| d.action == DiskGuideAction::InstallWindows)
    }
    pub fn has_similar_sized_drives(&self) -> bool {
        self.disk_install_plan.iter().enumerate().any(|(i, a)| {
            self.disk_install_plan[i + 1..]
                .iter()
                .any(|b| a.size_gb.abs_diff(b.size_gb) <= 2)
        })
    }

    pub fn driver_export_plan(&self) -> DriverExportPlan {
        if self.target_scope == TargetScope::AnotherPc {
            return DriverExportPlan::default();
        }
        use DriverCategory::*;
        if !self.legacy_driver_selection {
            if let Some(hw) = self
                .hardware_profile
                .as_ref()
                .filter(|h| !h.recommended_drivers.is_empty())
            {
                let mut plan = DriverExportPlan::default();
                for drv in hw
                    .recommended_drivers
                    .iter()
                    .filter(|d| self.selected_driver_ids.contains(&d.id))
                {
                    let target = match drv.category {
                        Network | Storage => &mut plan.winpe_boot,
                        GpuDisplay | ChipsetAndAudio => &mut plan.post_specialize,
                        CompanionTool => continue,
                    };
                    if !target.contains(&drv.category) {
                        target.push(drv.category);
                    }
                }
                return plan;
            }
        }
        match self.driver_export {
            DriverExportMode::None => DriverExportPlan::default(),
            DriverExportMode::NetworkAndStorage => DriverExportPlan {
                winpe_boot: vec![Network, Storage],
                ..Default::default()
            },
            DriverExportMode::AllThirdParty => DriverExportPlan {
                winpe_boot: vec![Network, Storage],
                legacy_all_third_party: true,
                ..Default::default()
            },
        }
    }

    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn redacted_clone(&self) -> Self {
        let mut copy = self.clone();
        if let AccountMode::LocalAccount { password, .. } = &mut copy.windows.account_mode {
            password.clear();
        }
        copy
    }

    pub fn save_redacted_to_file(&self, path: &Path) -> Result<()> {
        self.redacted_clone().save_to_file(path)
    }

    pub fn with_local_hardware(mut self, local: Option<HardwareProfile>) -> Self {
        self.disk_install_plan = local
            .as_ref()
            .map(Self::default_disk_install_plan)
            .unwrap_or_default();
        if let Some(ref hw) = local {
            if !self.legacy_driver_selection {
                self.selected_driver_ids
                    .retain(|id| hw.recommended_drivers.iter().any(|d| &d.id == id));
            }
        }
        self.hardware_profile = local;
        self
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let mut value: serde_json::Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
        let missing_locale = value
            .get_mut("windows")
            .and_then(|w| w.as_object_mut())
            .is_some_and(|w| strip_null_key(w, "user_locale"));
        let missing_drivers = value
            .as_object_mut()
            .is_some_and(|o| strip_null_key(o, "selected_driver_ids"));
        let mut cfg: Self = serde_json::from_value(value)?;
        if missing_locale && !cfg.windows.ui_language.trim().is_empty() {
            cfg.windows.user_locale = cfg.windows.ui_language.clone();
        }
        if missing_drivers && cfg.driver_export != DriverExportMode::None {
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
    use crate::model::hardware::{test_profile, RecommendedDriver, StorageDeviceInfo};

    #[test]
    fn profile_hardware_adoption_redaction_and_legacy_v1_load_work() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.hardware_profile = Some(test_profile("OTHER-BOARD"));
        cfg.selected_driver_ids = ["drv_foreign".into(), "drv_net".into()]
            .into_iter()
            .collect();
        cfg.disk_install_plan = vec![DiskInstallPlanEntry {
            model: "Foreign".into(),
            size_gb: 931,
            bus_kind: StorageBusKind::Nvme,
            action: DiskGuideAction::InstallWindows,
        }];
        let loaded: SetupConfig =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();

        let mut local = test_profile("THIS-BOARD");
        local.recommended_drivers.push(RecommendedDriver {
            id: "drv_net".into(),
            component_label: "LAN".into(),
            driver_name: "LAN".into(),
            reason: String::new(),
            category: DriverCategory::Network,
            winget_id: None,
            catalog_software_id: None,
            default_selected: true,
        });
        let adopted = loaded.clone().with_local_hardware(Some(local.clone()));
        assert_eq!(
            (
                adopted
                    .hardware_profile
                    .unwrap()
                    .motherboard
                    .product
                    .as_str(),
                adopted.disk_install_plan.is_empty()
            ),
            ("THIS-BOARD", true)
        );
        assert_eq!(
            adopted.selected_driver_ids,
            ["drv_net".into()].into_iter().collect()
        );
        assert!(loaded.with_local_hardware(None).hardware_profile.is_none());

        local.storage_devices = vec![
            StorageDeviceInfo {
                model: "SATA".into(),
                interface_type: "SATA".into(),
                size_gb: 465,
                bus_kind: StorageBusKind::SataSsd,
                is_current_system_disk: true,
            },
            StorageDeviceInfo {
                model: "NVMe".into(),
                interface_type: "NVMe".into(),
                size_gb: 3726,
                bus_kind: StorageBusKind::Nvme,
                is_current_system_disk: false,
            },
        ];
        let plan = SetupConfig::default_disk_install_plan(&local);
        assert_eq!(
            (plan[0].action, plan[1].action),
            (
                DiskGuideAction::InstallWindows,
                DiskGuideAction::KeepUntouched
            )
        );
        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert!(!cfg.driver_export_plan().is_empty());
        cfg.target_scope = TargetScope::AnotherPc;
        assert!(cfg.driver_export_plan().is_empty());
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "Secret!".into(),
            require_password_change_at_next_login: false,
        };
        match cfg.redacted_clone().windows.account_mode {
            AccountMode::LocalAccount {
                username, password, ..
            } => assert_eq!((username.as_str(), password.as_str()), ("Max", "")),
            _ => panic!("expected LocalAccount"),
        }

        let legacy = r#"{"schema_version":1,"created_at":"2026-01-01T12:00:00Z","windows":{"target_os":"windows11","account_mode":{"mode":"local_account","username":"Alex","display_name":"Alex","password":""},"computer_name":"ALEX-PC","ui_language":"de-DE","user_locale":null,"input_locale":"0407:00000407","timezone":"W. Europe Standard Time","image_index":null,"bypass_tpm_check":false,"bypass_secure_boot_check":false,"bypass_ram_check":false,"bypass_cpu_check":false,"skip_privacy_questions":true,"hide_wireless_setup":false},"selected_software_ids":["firefox","firefox","vlc"],"custom_software":[],"remove_bloatware_ids":["bing-news"],"enabled_tweak_ids":["dark-mode","dark-mode"],"driver_export":"network_and_storage","selected_driver_ids":null,"partition_strategy":"single_fat32_split","hardware_profile":null}"#;
        let tmp =
            std::env::temp_dir().join(format!("bootstick_legacy_v1_{}.json", std::process::id()));
        std::fs::write(&tmp, legacy).unwrap();
        let v1 = SetupConfig::load_from_file(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            (
                v1.selected_software_ids.len(),
                v1.enabled_tweak_ids.len(),
                v1.windows.user_locale.as_str(),
                v1.legacy_driver_selection
            ),
            (2, 1, "de-DE", true)
        );
        assert_eq!(
            v1.with_local_hardware(Some(local))
                .driver_export_plan()
                .winpe_boot,
            vec![DriverCategory::Network, DriverCategory::Storage]
        );

        let win10 = legacy
            .replace("\"windows11\"", "\"windows10\"")
            .replace("\"user_locale\":null,", "")
            .replace("\"selected_driver_ids\":null,", "");
        let loaded10: SetupConfig = serde_json::from_str(&win10).unwrap();
        assert_eq!(
            (loaded10.windows.target_os, loaded10.target_scope),
            (TargetOs::Windows11, TargetScope::ThisPc)
        );
    }
}
