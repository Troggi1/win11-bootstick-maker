//! Top-level [`SetupConfig`] profile model, driver export planning, safe local-hardware
//! adoption, password redaction, and legacy v1 JSON migration.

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

/// Current JSON schema version written to `bootstick-config.json` and saved user profiles.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Coarse driver backup mode used as fallback when per-component driver selection is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverExportMode {
    /// Do not export any drivers from this PC (best if creating stick for a different PC).
    None,
    /// Export only critical third-party Network (Wi-Fi/Ethernet) and Storage (NVMe/RAID/VMD) drivers.
    NetworkAndStorage,
    /// Export all third-party drivers from the current PC via `pnputil`.
    AllThirdParty,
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
/// `autounattend.xml` — only produces clear GB instructions in `Reinstall_Guide.html`).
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

/// One internal drive entry in the guide-only disk install plan.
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
    /// Unique build ID written to the stick so Windows Setup and `bootstick-agent` always match
    /// THIS exact stick and never accidentally pick up an older Bootstick.
    #[serde(default = "generate_build_id")]
    pub build_id: String,
    pub windows: WindowsSettings,
    pub selected_software_ids: BTreeSet<String>,
    pub custom_software: Vec<CustomSoftwareItem>,
    pub remove_bloatware_ids: BTreeSet<String>,
    pub enabled_tweak_ids: BTreeSet<String>,
    /// Which list of settings the selection above was made with, see
    /// [`SetupConfig::update_old_selection`].
    #[serde(default)]
    pub settings_version: u32,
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
    /// `selected_driver_ids` field, so [`SetupConfig::driver_export_plan`] honors legacy
    /// `driver_export` instead of silently exporting zero drivers.
    #[serde(skip)]
    pub legacy_driver_selection: bool,
}

/// Current list of settings; raise it when new recommended ones are added.
const SETTINGS_VERSION: u32 = 2;

/// Single source of truth reconciling per-component `selected_driver_ids` with legacy
/// [`DriverExportMode`] for both disk-space estimation and actual driver export.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverExportPlan {
    pub winpe_boot: Vec<DriverCategory>,
    pub post_specialize: Vec<DriverCategory>,
    pub legacy_all_third_party: bool,
}

impl DriverExportPlan {
    /// Returns true when no WinPE boot drivers, post-specialize drivers, or legacy full export are planned.
    pub fn is_empty(&self) -> bool {
        self.winpe_boot.is_empty()
            && self.post_specialize.is_empty()
            && !self.legacy_all_third_party
    }
}

/// Returns true if `key` is missing or explicitly `null` in `map`, removing `null` entries so
/// Serde `#[serde(default = ...)]` kicks in during legacy v1 profile deserialization.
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
    /// Creates a new configuration with recommended bloatware removals and privacy tweaks enabled.
    ///
    /// No apps are pre-selected by default (the user picks manually or runs "Detect Installed Apps").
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
            settings_version: SETTINGS_VERSION,
            driver_export: DriverExportMode::NetworkAndStorage,
            selected_driver_ids: BTreeSet::new(),
            target_scope: TargetScope::ThisPc,
            hardware_profile: None,
            disk_install_plan: Vec::new(),
            verify_after_copy: false,
            legacy_driver_selection: false,
        }
    }

    /// Brings the selection of a profile from version 1.2 or older up to date: whoever had all
    /// recommended settings also gets the new ones; everybody else keeps exactly their choice.
    pub fn update_old_selection(&mut self) {
        if self.settings_version >= SETTINGS_VERSION {
            return;
        }
        self.settings_version = SETTINGS_VERSION;
        let add_new = |ids: &mut BTreeSet<String>, old: &[&str], new: &[&str]| {
            if old.iter().all(|id| ids.contains(*id)) {
                ids.extend(new.iter().map(|id| id.to_string()));
            }
        };
        add_new(
            &mut self.enabled_tweak_ids,
            &[
                "telemetry-minimal",
                "disable-advertising-id",
                "disable-activity-history",
                "disable-consumer-features",
                "disable-feedback-prompts",
                "disable-copilot",
                "disable-recall",
                "edge-debloat",
                "disable-wpbt",
                "prevent-device-companion-apps",
                "disable-delivery-optimization",
            ],
            &[
                "no-start-settings-ads",
                "no-finish-setup-reminder",
                "no-personalized-offers",
                "no-cloud-search",
                "private-typing-voice",
                "no-app-tracking",
            ],
        );
        add_new(
            &mut self.remove_bloatware_ids,
            &[
                "bing-news",
                "bing-weather",
                "bing-finance",
                "bing-sports",
                "clipchamp",
                "solitaire",
                "office-hub",
                "get-started",
                "feedback-hub",
                "teams-personal",
                "people",
                "skype",
                "cortana",
                "power-automate",
                "zune-video",
            ],
            &["linkedin", "dev-home"],
        );
        // "Turn off OneDrive sync" and removing OneDrive became one switch.
        if self.enabled_tweak_ids.remove("disable-onedrive-sync") {
            self.remove_bloatware_ids.insert("onedrive".into());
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

    /// Validates all Windows target settings and returns any errors or warnings.
    pub fn validate(&self) -> Vec<ValidationIssue> {
        validate_setup_config(self)
    }

    /// True when this PC's Wi-Fi network goes onto the stick.
    pub fn brings_wifi(&self) -> bool {
        self.windows.bring_wifi
            && matches!(self.windows.account_mode, AccountMode::LocalAccount { .. })
    }

    /// Total count of selected catalog apps plus custom software items.
    pub fn selected_app_count(&self) -> usize {
        self.selected_software_ids.len() + self.custom_software.len()
    }

    /// Returns the drive marked [`DiskGuideAction::InstallWindows`] in the guide plan, if any.
    pub fn target_install_drive(&self) -> Option<&DiskInstallPlanEntry> {
        self.disk_install_plan
            .iter()
            .find(|d| d.action == DiskGuideAction::InstallWindows)
    }

    /// Returns true if any two drives in the guide plan are within 2 GB of each other in size.
    pub fn has_similar_sized_drives(&self) -> bool {
        self.disk_install_plan.iter().enumerate().any(|(i, a)| {
            self.disk_install_plan[i + 1..]
                .iter()
                .any(|b| a.size_gb.abs_diff(b.size_gb) <= 2)
        })
    }

    /// Reconciles `selected_driver_ids` (when a hardware profile with recommended drivers is
    /// present) and legacy `driver_export` into a single export plan.
    ///
    /// Always returns an empty plan when `target_scope == TargetScope::AnotherPc`.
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

    /// Serializes this configuration as pretty-printed JSON to `path`, creating parent directories
    /// when `path` has a non-empty parent (safely handling bare filenames like `"profile.json"`).
    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Returns a copy with any local account password cleared (never persist plaintext passwords
    /// in exported `.json` profiles or `bootstick-config.json` on the USB stick).
    pub fn redacted_clone(&self) -> Self {
        let mut copy = self.clone();
        if let AccountMode::LocalAccount { password, .. } = &mut copy.windows.account_mode {
            password.clear();
        }
        copy
    }

    /// Saves a password-redacted copy of this configuration to `path`.
    pub fn save_redacted_to_file(&self, path: &Path) -> Result<()> {
        self.redacted_clone().save_to_file(path)
    }

    /// Replaces the hardware profile and disk install plan with those of THIS (creator) PC, and
    /// prunes any foreign `selected_driver_ids` that do not exist in `local.recommended_drivers`
    /// (unless `legacy_driver_selection` is active).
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
        if let Some(ref hw) = local {
            if !self.legacy_driver_selection {
                self.selected_driver_ids
                    .retain(|id| hw.recommended_drivers.iter().any(|d| &d.id == id));
            }
        }
        self.hardware_profile = local;
        self
    }

    /// Loads a [`SetupConfig`] from a JSON file (stripping any UTF-8 BOM) and applies legacy v1
    /// compatibility migrations for missing or explicit `null` `user_locale` and
    /// `selected_driver_ids` fields.
    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let mut value: serde_json::Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
        // Strip explicit `null` keys before deserialization so Serde defaults apply cleanly.
        let missing_locale = value
            .get_mut("windows")
            .and_then(|w| w.as_object_mut())
            .is_some_and(|w| strip_null_key(w, "user_locale"));
        let missing_drivers = value
            .as_object_mut()
            .is_some_and(|o| strip_null_key(o, "selected_driver_ids"));
        let mut cfg: Self = serde_json::from_value(value)?;
        // Legacy v1 profiles had no `user_locale` field; inherit `ui_language` instead of `en-US`.
        if missing_locale && !cfg.windows.ui_language.trim().is_empty() {
            cfg.windows.user_locale = cfg.windows.ui_language.clone();
        }
        // Legacy v1 profiles had no `selected_driver_ids` field; keep honoring `driver_export`.
        if missing_drivers && cfg.driver_export != DriverExportMode::None {
            cfg.legacy_driver_selection = true;
        }
        Ok(cfg)
    }
}

/// Generates a timestamped, ASCII-safe unique build ID (e.g. `bsm-20260101-120000-000`).
pub fn generate_build_id() -> String {
    format!("bsm-{}", Utc::now().format("%Y%m%d-%H%M%S-%3f"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::hardware::{test_profile, RecommendedDriver, StorageDeviceInfo};

    fn sample_net_driver() -> RecommendedDriver {
        RecommendedDriver {
            id: "drv_net".into(),
            component_label: "LAN".into(),
            driver_name: "LAN".into(),
            reason: String::new(),
            category: DriverCategory::Network,
            winget_id: None,
            catalog_software_id: None,
            default_selected: true,
        }
    }

    #[test]
    fn loaded_profile_never_keeps_a_foreign_hardware_profile() {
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
        assert!(loaded.hardware_profile.is_some());

        let mut local = test_profile("THIS-BOARD");
        local.recommended_drivers.push(sample_net_driver());
        let adopted = loaded.clone().with_local_hardware(Some(local));
        assert_eq!(
            adopted.hardware_profile.unwrap().motherboard.product,
            "THIS-BOARD"
        );
        // Foreign disk plan and foreign driver IDs must never leak onto another PC
        assert!(adopted.disk_install_plan.is_empty());
        assert_eq!(
            adopted.selected_driver_ids,
            ["drv_net".into()].into_iter().collect()
        );

        let without_local = loaded.with_local_hardware(None);
        assert!(without_local.hardware_profile.is_none());
        assert!(without_local.disk_install_plan.is_empty());
    }

    #[test]
    fn default_disk_plan_preselects_only_system_disk_and_nothing_when_unknown() {
        let mut local = test_profile("THIS-BOARD");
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
        assert_eq!(plan[0].action, DiskGuideAction::InstallWindows);
        assert_eq!(plan[1].action, DiskGuideAction::KeepUntouched);

        // If no system disk is detected, NOTHING is pre-selected!
        local.storage_devices[0].is_current_system_disk = false;
        let plan_unknown = SetupConfig::default_disk_install_plan(&local);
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
            password: "Secret!".into(),
            require_password_change_at_next_login: false,
        };
        match cfg.redacted_clone().windows.account_mode {
            AccountMode::LocalAccount {
                username, password, ..
            } => {
                assert_eq!(username, "Max");
                assert!(password.is_empty());
            }
            _ => panic!("expected LocalAccount"),
        }
    }

    #[test]
    fn loads_legacy_v1_profile_json_with_null_and_missing_new_fields() {
        let legacy = r#"{"schema_version":1,"created_at":"2026-01-01T12:00:00Z","windows":{"target_os":"windows11","account_mode":{"mode":"local_account","username":"Alex","display_name":"Alex","password":""},"computer_name":"ALEX-PC","ui_language":"de-DE","user_locale":null,"input_locale":"0407:00000407","timezone":"W. Europe Standard Time","image_index":null,"bypass_tpm_check":false,"bypass_secure_boot_check":false,"bypass_ram_check":false,"bypass_cpu_check":false,"skip_privacy_questions":true,"hide_wireless_setup":false},"selected_software_ids":["firefox","firefox","vlc"],"custom_software":[],"remove_bloatware_ids":["bing-news"],"enabled_tweak_ids":["dark-mode","dark-mode"],"driver_export":"network_and_storage","selected_driver_ids":null,"partition_strategy":"single_fat32_split","hardware_profile":null}"#;
        let tmp =
            std::env::temp_dir().join(format!("bootstick_legacy_v1_{}.json", std::process::id()));
        std::fs::write(&tmp, legacy).unwrap();
        let v1 = SetupConfig::load_from_file(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(v1.selected_software_ids.len(), 2);
        assert!(v1.selected_software_ids.contains("firefox"));
        assert!(v1.selected_software_ids.contains("vlc"));
        assert_eq!(v1.enabled_tweak_ids.len(), 1);
        assert!(!v1.verify_after_copy);
        // Legacy v1 missing/null user_locale must inherit ui_language ("de-DE"), not "en-US"
        assert_eq!(v1.windows.user_locale, "de-DE");
        // Legacy v1 missing/null selected_driver_ids must still export drivers per legacy driver_export
        assert!(v1.legacy_driver_selection);

        let mut local = test_profile("THIS-BOARD");
        local.recommended_drivers.push(sample_net_driver());
        let adopted = v1.with_local_hardware(Some(local));
        assert_eq!(
            adopted.driver_export_plan().winpe_boot,
            vec![DriverCategory::Network, DriverCategory::Storage]
        );
        assert!(matches!(
            adopted.windows.account_mode,
            AccountMode::LocalAccount {
                require_password_change_at_next_login: false,
                ..
            }
        ));
    }

    #[test]
    fn loads_legacy_v1_win10_dual_partition_profile_as_win11() {
        let win10 = r#"{"schema_version":1,"created_at":"2026-01-01T12:00:00Z","windows":{"target_os":"windows10","account_mode":{"mode":"microsoft_account"},"computer_name":"LEGACY-PC","ui_language":"de-DE","input_locale":"0407:00000407","timezone":"W. Europe Standard Time","image_index":null,"bypass_tpm_check":false,"bypass_secure_boot_check":false,"bypass_ram_check":false,"bypass_cpu_check":false,"skip_privacy_questions":true,"hide_wireless_setup":false},"selected_software_ids":["7zip"],"custom_software":[],"remove_bloatware_ids":["bing-news"],"enabled_tweak_ids":["dark-mode"],"driver_export":"network_and_storage","partition_strategy":"dual_partition_gpt","hardware_profile":null,"offline_appinstaller_path":"C:\\temp\\appinstaller.msixbundle"}"#;
        let loaded: SetupConfig = serde_json::from_str(win10).unwrap();
        assert_eq!(loaded.windows.target_os, TargetOs::Windows11);
        assert_eq!(loaded.target_scope, TargetScope::ThisPc);
        assert!(loaded.selected_software_ids.contains("7zip"));
    }

    #[test]
    fn old_profiles_get_the_new_recommended_settings() {
        let cat = CatalogBundle::load().unwrap();
        let new = SetupConfig::default_recommended(&cat);
        let is_new = |id: &str| id.starts_with("no-") || id == "private-typing-voice";
        let mut old = new.clone();
        old.settings_version = 0;
        old.enabled_tweak_ids.retain(|id| !is_new(id));
        old.remove_bloatware_ids.remove("linkedin");
        old.remove_bloatware_ids.remove("dev-home");
        // Was recommended until 1.3.1; a saved choice stays.
        old.remove_bloatware_ids.insert("teams-personal".into());

        let mut all = old.clone();
        all.update_old_selection();
        assert_eq!(all.enabled_tweak_ids, new.enabled_tweak_ids);
        assert!(all.remove_bloatware_ids.remove("teams-personal"));
        assert_eq!(all.remove_bloatware_ids, new.remove_bloatware_ids);

        // An own choice stays an own choice
        let mut own = old.clone();
        own.enabled_tweak_ids.remove("disable-recall");
        own.enabled_tweak_ids.insert("disable-onedrive-sync".into());
        own.remove_bloatware_ids.remove("solitaire");
        own.update_old_selection();
        assert!(!own.enabled_tweak_ids.iter().any(|id| is_new(id)));
        assert!(!own.remove_bloatware_ids.contains("linkedin"));
        assert!(!own.enabled_tweak_ids.contains("disable-onedrive-sync"));
        assert!(own.remove_bloatware_ids.contains("onedrive"));

        // Only once: what is switched off in the new version stays off
        let mut off = new.clone();
        off.enabled_tweak_ids.remove("no-cloud-search");
        off.update_old_selection();
        assert!(!off.enabled_tweak_ids.contains("no-cloud-search"));
    }
}
