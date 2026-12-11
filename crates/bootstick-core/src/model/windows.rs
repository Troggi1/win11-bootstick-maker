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
        /// When true, the account is created with NO password on the USB stick; AutoLogon and the
        /// post-install agent run hands-free, and at the very end of `first-logon` the agent sets
        /// `net user <user> /logonpasswordchg:yes` so Windows prompts for a password on next login.
        #[serde(default)]
        require_password_change_at_next_login: bool,
    },
    /// Shows the official Microsoft Account sign-in during OOBE; post-install runs right after login.
    MicrosoftAccount,
}

fn default_user_locale() -> String {
    "en-US".into()
}

fn default_hide_wireless_setup() -> bool {
    true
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
    /// Hide the "Let's connect you to a network" page in OOBE (LocalAccount only; MSA needs network!).
    /// On by default: Windows 11 Setup cannot continue past that page without internet, and the
    /// agent's "Retry Failed" catches up on everything that needs internet after sign-in.
    #[serde(default = "default_hide_wireless_setup")]
    pub hide_wireless_setup: bool,
    /// Runtime-only list of display languages found in the currently selected Windows ISO.
    /// Not persisted in profile JSONs because each ISO brings its own language set.
    #[serde(skip)]
    pub iso_languages: Vec<String>,
}

impl WindowsSettings {
    /// Applies timezone, locale, UI language, and keyboard layout detected from the current PC.
    pub fn apply_system_defaults(&mut self, defaults: &crate::system::SystemLocaleDefaults) {
        self.ui_language = defaults.ui_language.clone();
        self.user_locale = defaults.user_locale.clone();
        self.input_locale = defaults.input_locale.clone();
        self.timezone = defaults.timezone.clone();
    }

    /// Synchronizes `ui_language` with the languages available in the inspected Windows ISO.
    /// Region (`user_locale`) and keyboard (`input_locale`) remain untouched so e.g. a `de-DE`
    /// ISO can keep Swiss regional format (`de-CH`) and keyboard (`0807:00000807`).
    pub fn sync_ui_language_with_iso(&mut self, languages: &[String]) {
        self.iso_languages = languages.to_vec();
        if languages.is_empty() {
            return;
        }
        if let Some(matched) = languages
            .iter()
            .find(|l| l.eq_ignore_ascii_case(self.ui_language.trim()))
        {
            self.ui_language = matched.clone();
        } else {
            self.ui_language = languages[0].clone();
        }
    }
}

impl Default for WindowsSettings {
    fn default() -> Self {
        Self {
            target_os: TargetOs::Windows11,
            account_mode: AccountMode::LocalAccount {
                username: "User".into(),
                display_name: "User".into(),
                password: String::new(),
                require_password_change_at_next_login: false,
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
            hide_wireless_setup: true,
            iso_languages: Vec::new(),
        }
    }
}

/// Returns Microsoft's official generic (non-activating) retail install key per canonical EditionID
/// (from the WIM `<EDITIONID>` tag). These keys NEVER activate Windows — they solely let Windows
/// Setup skip the Product Key screen and select the matching edition on PCs without a BIOS OEM key.
pub fn generic_key_for_edition_id(edition_id: &str) -> Option<&'static str> {
    match edition_id {
        "Core" => Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7"),
        "CoreN" => Some("4CPRK-NM3K3-X6XXQ-RXX86-WXCHW"),
        "CoreSingleLanguage" => Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT"),
        "Professional" => Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T"),
        "ProfessionalN" => Some("2B87N-8KFHP-DKV6R-Y2C8J-PKCKT"),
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
        timezone: "Eastern Standard Time",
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
    fn generic_keys_map_directly_from_canonical_edition_id() {
        let cases = [
            ("Core", Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7")),
            ("CoreN", Some("4CPRK-NM3K3-X6XXQ-RXX86-WXCHW")),
            ("CoreSingleLanguage", Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT")),
            ("Professional", Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T")),
            ("ProfessionalN", Some("2B87N-8KFHP-DKV6R-Y2C8J-PKCKT")),
            ("ProfessionalEducation", None),
            ("ProfessionalWorkstationN", None),
            ("Education", None),
            ("", None),
        ];
        for (edition_id, key) in cases {
            assert_eq!(generic_key_for_edition_id(edition_id), key, "{edition_id}");
        }
    }
}
