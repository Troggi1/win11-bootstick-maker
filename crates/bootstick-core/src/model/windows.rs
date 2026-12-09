use serde::{Deserialize, Serialize};

use crate::model::os::TargetOs;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AccountMode {
    /// Creates a local Administrator account directly via autounattend.xml (no Microsoft account).
    LocalAccount {
        username: String,
        display_name: String,
        /// Optional password (empty string = no password, user can set one later in Windows).
        password: String,
    },
    /// Shows the official Microsoft Account sign-in during OOBE; post-install runs right after login.
    MicrosoftAccount,
}

fn default_user_locale() -> String {
    "en-US".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsSettings {
    pub target_os: TargetOs,
    pub account_mode: AccountMode,
    pub computer_name: String,
    /// Windows display language (must match ISO language, e.g. "en-US" or "de-DE").
    pub ui_language: String,
    /// Regional format for currency, date, and numbers (can differ from UI language, e.g. "de-CH").
    #[serde(default = "default_user_locale")]
    pub user_locale: String,
    /// Keyboard layout, e.g. "0409:00000409" (EN-US), "0407:00000407" (DE-DE), "0807:00000807" (DE-CH).
    pub input_locale: String,
    /// Windows timezone ID, e.g. "W. Europe Standard Time" or "Eastern Standard Time".
    pub timezone: String,
    /// Optional WIM image index (None = Windows Setup picks matching OEM edition or asks user).
    pub image_index: Option<u32>,
    /// Optional canonical Windows EditionID (e.g. "Core", "Professional") used to write `sources\ei.cfg`.
    #[serde(default)]
    pub edition_id: Option<String>,
    /// Optional official Microsoft generic install key (skips the Product Key page without activating!).
    #[serde(default)]
    pub generic_product_key: Option<String>,
    /// Optional Win11 LabConfig bypasses for unsupported older hardware.
    pub bypass_tpm_check: bool,
    pub bypass_secure_boot_check: bool,
    pub bypass_ram_check: bool,
    pub bypass_cpu_check: bool,
    /// Sets ProtectYourPC = 3 (disables express telemetry prompts during OOBE).
    pub skip_privacy_questions: bool,
    /// Hide Wi-Fi prompt in OOBE (recommended only for LocalAccount; MSA needs network!).
    pub hide_wireless_setup: bool,
}

impl Default for WindowsSettings {
    fn default() -> Self {
        Self {
            target_os: TargetOs::Windows11,
            account_mode: AccountMode::LocalAccount {
                username: "User".into(),
                display_name: "User".into(),
                password: String::new(),
            },
            computer_name: "MY-PC".into(),
            ui_language: "en-US".into(),
            user_locale: "en-US".into(),
            input_locale: "0409:00000409".into(),
            timezone: "W. Europe Standard Time".into(),
            image_index: None,
            edition_id: None,
            generic_product_key: None,
            bypass_tpm_check: false,
            bypass_secure_boot_check: false,
            bypass_ram_check: false,
            bypass_cpu_check: false,
            skip_privacy_questions: true,
            hide_wireless_setup: false,
        }
    }
}

/// Maps a Windows edition display name (e.g. "Windows 11 Pro") to the canonical Setup EditionID
/// used in `sources\ei.cfg` (e.g. "Professional", "Core").
pub fn edition_id_from_name(edition_name: &str) -> Option<&'static str> {
    let lower = edition_name.to_lowercase();
    // "N" editions carry a separate word "N" ("Windows 11 Pro N", "Pro N for Workstations")
    let is_n = lower.split_whitespace().any(|w| w == "n");
    if lower.contains("for workstations") {
        Some(if is_n { "ProfessionalWorkstationN" } else { "ProfessionalWorkstation" })
    } else if lower.contains("pro education") {
        Some(if is_n { "ProfessionalEducationN" } else { "ProfessionalEducation" })
    } else if lower.contains("pro") {
        Some(if is_n { "ProfessionalN" } else { "Professional" })
    } else if lower.contains("home single language") {
        Some("CoreSingleLanguage")
    } else if lower.contains("home") {
        Some(if is_n { "CoreN" } else { "Core" })
    } else if lower.contains("education") {
        Some(if is_n { "EducationN" } else { "Education" })
    } else if lower.contains("enterprise ltsc") {
        Some(if is_n { "EnterpriseSN" } else { "EnterpriseS" })
    } else if lower.contains("enterprise") {
        Some(if is_n { "EnterpriseN" } else { "Enterprise" })
    } else {
        None
    }
}

/// Returns Microsoft's official generic retail install key for Home or Pro editions.
/// These keys NEVER activate Windows — they solely let Windows Setup skip the Product Key screen
/// and select the matching edition on PCs without a BIOS OEM key.
///
/// Derived from the same EditionID that is written to `sources\ei.cfg`, so key and ei.cfg can
/// never disagree (e.g. "Home Single Language" gets the CoreSingleLanguage key, not the Home key).
pub fn generic_key_for_edition_name(edition_name: &str) -> Option<&'static str> {
    edition_id_from_name(edition_name).and_then(generic_key_for_edition_id)
}

/// Generic (non-activating) install keys per canonical EditionID.
pub fn generic_key_for_edition_id(edition_id: &str) -> Option<&'static str> {
    match edition_id {
        "Core" => Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7"),
        "CoreN" => Some("3KHY7-WNT83-DGQKR-F7HPR-844BM"),
        "CoreSingleLanguage" => Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT"),
        "Professional" => Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T"),
        "ProfessionalN" => Some("MH37W-N47XK-V7XM9-C7227-GCQG9"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LocalePreset {
    pub label: &'static str,
    pub ui_language: &'static str,
    pub user_locale: &'static str,
    pub input_locale: &'static str,
    pub timezone: &'static str,
}

pub const LOCALE_PRESETS: &[LocalePreset] = &[
    LocalePreset {
        label: "English (United States)",
        ui_language: "en-US",
        user_locale: "en-US",
        input_locale: "0409:00000409",
        timezone: "W. Europe Standard Time",
    },
    LocalePreset {
        label: "English (United Kingdom)",
        ui_language: "en-GB",
        user_locale: "en-GB",
        input_locale: "0809:00000809",
        timezone: "GMT Standard Time",
    },
    LocalePreset {
        label: "German (Switzerland — CHF & CH Keyboard)",
        ui_language: "de-DE",
        user_locale: "de-CH",
        input_locale: "0807:00000807",
        timezone: "W. Europe Standard Time",
    },
    LocalePreset {
        label: "German (Germany)",
        ui_language: "de-DE",
        user_locale: "de-DE",
        input_locale: "0407:00000407",
        timezone: "W. Europe Standard Time",
    },
    LocalePreset {
        label: "German (Austria)",
        ui_language: "de-DE",
        user_locale: "de-AT",
        input_locale: "0c07:00000407",
        timezone: "W. Europe Standard Time",
    },
    LocalePreset {
        label: "French (Switzerland)",
        ui_language: "fr-FR",
        user_locale: "fr-CH",
        input_locale: "100c:0000100c",
        timezone: "W. Europe Standard Time",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_key_always_matches_the_ei_cfg_edition() {
        let cases = [
            ("Windows 11 Home", Some("Core"), Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7")),
            ("Windows 11 Home N", Some("CoreN"), Some("3KHY7-WNT83-DGQKR-F7HPR-844BM")),
            (
                "Windows 11 Home Single Language",
                Some("CoreSingleLanguage"),
                Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT"),
            ),
            ("Windows 11 Pro", Some("Professional"), Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T")),
            ("Windows 11 Pro N", Some("ProfessionalN"), Some("MH37W-N47XK-V7XM9-C7227-GCQG9")),
            ("Windows 11 Pro Education", Some("ProfessionalEducation"), None),
            ("Windows 11 Pro N for Workstations", Some("ProfessionalWorkstationN"), None),
            ("Windows 11 Education", Some("Education"), None),
        ];
        for (name, edition, key) in cases {
            assert_eq!(edition_id_from_name(name), edition, "{name}");
            assert_eq!(generic_key_for_edition_name(name), key, "{name}");
        }
    }

    #[test]
    fn n_edition_detection_needs_a_separate_word() {
        // Words merely starting with "n" must not turn an edition into an N edition
        assert_eq!(edition_id_from_name("Windows 11 Home nightly"), Some("Core"));
        assert_eq!(edition_id_from_name("Windows 11 Pro"), Some("Professional"));
    }
}
