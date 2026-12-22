//! Data types for bloatware removal entries, privacy/system tweaks, presets, and BIOS hotkeys.

use serde::{Deserialize, Serialize};

/// Impact classification displayed on bloatware and tweak items in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Optional,
    Caution,
}

/// Windows installation phase during which a tweak action is executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TweakPhase {
    Specialize,
    FirstLogon,
}

/// Target Windows registry hive for a registry tweak action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistryHive {
    #[serde(rename = "HKLM")]
    Hklm,
    #[serde(rename = "HKCU")]
    Hkcu,
}

/// Registry value type supported by declarative tweak actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryValueType {
    Dword,
    String,
}

/// A single reversible system configuration action inside a [`TweakCatalogItem`].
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

/// Entry in `bloatware.json` describing a removable preinstalled Windows AppX package or OneDrive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BloatwareCatalogItem {
    pub id: String,
    pub name: String,
    pub package_pattern: String,
    /// Further package names of the same app (e.g. `MSTeams`, the successor of `MicrosoftTeams`).
    #[serde(default)]
    pub extra_patterns: Vec<String>,
    pub description: String,
    pub default_remove: bool,
}

impl BloatwareCatalogItem {
    /// All package name patterns that belong to this entry.
    pub fn patterns(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.package_pattern)
            .chain(&self.extra_patterns)
            .map(String::as_str)
    }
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

/// Entry in `tweaks.json` describing a privacy, security, or quality-of-life Windows tweak.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TweakCatalogItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub phase: TweakPhase,
    pub risk: RiskLevel,
    #[serde(default)]
    pub presets: Vec<TweakPreset>,
    pub actions: Vec<TweakAction>,
}

impl TweakCatalogItem {
    /// Returns true if this tweak belongs to the given [`TweakPreset`].
    pub fn has_preset(&self, preset: TweakPreset) -> bool {
        self.presets.contains(&preset)
    }

    /// True for personal taste / QoL tweaks shown in the dedicated "Extras" section independently
    /// of the Privacy & Security preset cards.
    pub fn is_extra(&self) -> bool {
        self.category.eq_ignore_ascii_case("Extras")
    }
}

/// Motherboard/OEM entry in `bios_hotkeys.json` mapping vendor keywords to Boot Menu & BIOS keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiosHotkeyEntry {
    pub vendor_keywords: Vec<String>,
    pub display_name: String,
    pub boot_menu_key: String,
    pub bios_key: String,
}
