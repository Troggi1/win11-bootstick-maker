use serde::{Deserialize, Serialize};

use crate::model::os::OsApplicability;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Optional,
    Caution,
}

impl RiskLevel {
    pub fn label(&self) -> &'static str {
        match self {
            RiskLevel::Safe => "Safe",
            RiskLevel::Optional => "Optional",
            RiskLevel::Caution => "Caution",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TweakPhase {
    Specialize,
    FirstLogon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistryHive {
    #[serde(rename = "HKLM")]
    Hklm,
    #[serde(rename = "HKCU")]
    Hkcu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryValueType {
    Dword,
    String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TweakAction {
    Registry {
        hive: RegistryHive,
        path: String,
        name: String,
        value_type: RegistryValueType,
        value: String,
        #[serde(default)]
        original_value: Option<String>,
    },
    PowerScheme {
        guid: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BloatwareCatalogItem {
    pub id: String,
    pub name: String,
    pub package_pattern: String,
    pub description: String,
    pub os: OsApplicability,
    pub risk: RiskLevel,
    pub default_remove: bool,
}

/// Preset levels for privacy & system tweaks (unknown preset names in external override JSONs
/// deserialize safely into `Other`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TweakPreset {
    Minimal,
    Recommended,
    Strict,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TweakCatalogItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub os: OsApplicability,
    pub phase: TweakPhase,
    pub risk: RiskLevel,
    #[serde(default)]
    pub presets: Vec<TweakPreset>,
    pub actions: Vec<TweakAction>,
}

impl TweakCatalogItem {
    pub fn has_preset(&self, preset: TweakPreset) -> bool {
        self.presets.contains(&preset)
    }

    /// True for personal taste / QoL tweaks shown in the dedicated "Extras" section independently
    /// of the Privacy & Security preset cards.
    pub fn is_extra(&self) -> bool {
        self.category.eq_ignore_ascii_case("Extras")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiosHotkeyEntry {
    pub vendor_keywords: Vec<String>,
    pub display_name: String,
    pub boot_menu_key: String,
    pub bios_key: String,
}
