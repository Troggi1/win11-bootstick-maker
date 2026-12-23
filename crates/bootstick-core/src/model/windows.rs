//! Windows 11 installation settings, account modes, keyboard layout mappings, and official
//! Microsoft generic (non-activating) edition install keys.

use crate::model::os::TargetOs;
use crate::system::SystemLocaleDefaults;
use serde::{Deserialize, Serialize};

/// User account provisioning mode configured in `autounattend.xml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AccountMode {
    /// Creates a local Administrator account directly via `autounattend.xml` (no Microsoft account).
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
fn default_true() -> bool {
    true
}

/// Unattended Windows 11 installation parameters written into `autounattend.xml` and `ei.cfg`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsSettings {
    pub target_os: TargetOs,
    pub account_mode: AccountMode,
    pub computer_name: String,
    /// Windows display language (must match ISO language, e.g. `"en-US"` or `"de-DE"`).
    pub ui_language: String,
    /// Regional format for currency, date, and numbers (can differ from UI language, e.g. `"de-CH"`).
    #[serde(default = "default_user_locale")]
    pub user_locale: String,
    /// Keyboard layout, e.g. `"0409:00000409"` (EN-US), `"0407:00000407"` (DE-DE), `"0807:00000807"` (DE-CH).
    pub input_locale: String,
    /// Windows timezone ID, e.g. `"W. Europe Standard Time"` or `"Eastern Standard Time"`.
    pub timezone: String,
    /// Optional WIM image index (`None` = Windows Setup picks matching OEM edition or asks user).
    pub image_index: Option<u32>,
    /// Optional canonical Windows EditionID (e.g. `"Core"`, `"Professional"`) used to write `sources\ei.cfg`.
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
    /// Sets `ProtectYourPC = 3` (disables express telemetry prompts during OOBE).
    pub skip_privacy_questions: bool,
    /// Hide the "Let's connect you to a network" page in OOBE (LocalAccount only; MSA needs network!).
    /// On by default: Windows 11 Setup cannot continue past that page without internet, and the
    /// agent's "Try again" catches up on everything that needs internet after sign-in.
    #[serde(default = "default_true")]
    pub hide_wireless_setup: bool,
    /// Opt-in: after setup the agent removes the plaintext password from `autounattend.xml` on
    /// the USB stick (the stick then installs without a password). Off by default so the stick
    /// stays reusable; cached copies on the installed PC are always cleaned regardless.
    #[serde(default)]
    pub erase_usb_password_after_setup: bool,
    /// Copies this PC's Wi-Fi network (with its password) to the stick so the new Windows is online
    /// right away. Only used with a local account: with a Microsoft account Setup asks for Wi-Fi.
    #[serde(default)]
    pub bring_wifi: bool,
    /// Runtime-only list of display languages found in the currently selected Windows ISO.
    /// Not persisted in profile JSONs because each ISO brings its own language set.
    #[serde(skip)]
    pub iso_languages: Vec<String>,
}

impl WindowsSettings {
    /// Applies timezone, locale, UI language, and keyboard layout detected from the current PC.
    pub fn apply_system_defaults(&mut self, d: &SystemLocaleDefaults) {
        (
            self.ui_language,
            self.user_locale,
            self.input_locale,
            self.timezone,
        ) = (
            d.ui_language.clone(),
            d.user_locale.clone(),
            d.input_locale.clone(),
            d.timezone.clone(),
        );
    }

    /// Synchronizes `ui_language` with the languages available in the inspected Windows ISO.
    /// Region (`user_locale`) and keyboard (`input_locale`) remain untouched so e.g. a `de-DE`
    /// ISO can keep Swiss regional format (`de-CH`) and keyboard (`0807:00000807`).
    pub fn sync_ui_language_with_iso(&mut self, langs: &[String]) {
        self.iso_languages = langs.to_vec();
        if let Some(first) = langs.first() {
            self.ui_language = langs
                .iter()
                .find(|l| l.eq_ignore_ascii_case(self.ui_language.trim()))
                .unwrap_or(first)
                .clone();
        }
    }

    /// Selects a WIM image index and canonical edition ID, populating the matching generic install
    /// key when one exists.
    pub fn set_edition(&mut self, index: u32, edition_id: &str) {
        self.image_index = Some(index);
        self.edition_id = (!edition_id.is_empty()).then(|| edition_id.into());
        self.generic_product_key = generic_key_for_edition_id(edition_id).map(String::from);
    }

    /// Clears any explicit WIM image index, edition ID, and generic install key.
    pub fn clear_edition(&mut self) {
        (self.image_index, self.edition_id, self.generic_product_key) = (None, None, None);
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
            erase_usb_password_after_setup: false,
            bring_wifi: true,
            iso_languages: Vec::new(),
        }
    }
}

/// Returns Microsoft's official generic (non-activating) retail install key per canonical EditionID
/// (from the WIM `<EDITIONID>` tag). These keys NEVER activate Windows — they solely let Windows
/// Setup skip the Product Key screen and select the matching edition on PCs without a BIOS OEM key.
pub fn generic_key_for_edition_id(id: &str) -> Option<&'static str> {
    match id {
        "Core" => Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7"),
        "CoreN" => Some("4CPRK-NM3K3-X6XXQ-RXX86-WXCHW"),
        "CoreSingleLanguage" => Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT"),
        "Professional" => Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T"),
        "ProfessionalN" => Some("2B87N-8KFHP-DKV6R-Y2C8J-PKCKT"),
        _ => None,
    }
}

/// Selectable keyboard layouts for `<InputLocale>` (`<langid>:<layout KLID>`), labelled the way
/// Windows Settings names them.
pub const KEYBOARD_LAYOUTS: &[(&str, &str)] = &[
    ("German (Switzerland)", "0807:00000807"),
    ("German (Germany)", "0407:00000407"),
    ("German (Austria)", "0c07:00000407"),
    ("French (Switzerland)", "100c:0000100c"),
    ("French (France)", "040c:0000040c"),
    ("French (Belgium)", "080c:0000080c"),
    ("Italian (Italy)", "0410:00000410"),
    ("Italian (Switzerland)", "0810:0000100c"),
    ("English (United States)", "0409:00000409"),
    ("English (United States, International)", "0409:00020409"),
    ("English (United Kingdom)", "0809:00000809"),
    ("Spanish (Spain)", "0c0a:0000040a"),
    ("Portuguese (Portugal)", "0816:00000816"),
    ("Portuguese (Brazil)", "0416:00000416"),
    ("Dutch (Netherlands)", "0413:00020409"),
    ("Dutch (Belgium)", "0813:00000813"),
    ("Swedish", "041d:0000041d"),
    ("Danish", "0406:00000406"),
    ("Norwegian", "0414:00000414"),
    ("Finnish", "040b:0000040b"),
    ("Polish", "0415:00000415"),
    ("Czech", "0405:00000405"),
    ("Turkish", "041f:0000041f"),
];

/// Human-readable name of a keyboard layout, if it is one of [`KEYBOARD_LAYOUTS`].
pub fn keyboard_layout_label(id: &str) -> Option<&'static str> {
    KEYBOARD_LAYOUTS
        .iter()
        .find(|(_, k)| k.eq_ignore_ascii_case(id.trim()))
        .map(|(l, _)| *l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_layouts_are_valid() {
        for (l, id) in KEYBOARD_LAYOUTS {
            let (a, b) = id.split_once(':').expect(l);
            assert_eq!(a.len(), 4, "{l}");
            assert_eq!(b.len(), 8, "{l}");
            assert!(
                a.chars().chain(b.chars()).all(|c| c.is_ascii_hexdigit()),
                "{l}"
            );
        }
        assert_eq!(
            keyboard_layout_label("0807:00000807"),
            Some("German (Switzerland)")
        );
        assert_eq!(
            keyboard_layout_label("100C:0000100C"),
            Some("French (Switzerland)")
        );
        assert_eq!(keyboard_layout_label("0411:00000411"), None);
    }

    #[test]
    fn generic_keys_map_directly_from_canonical_edition_id() {
        for (id, k) in [
            ("Core", Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7")),
            ("CoreN", Some("4CPRK-NM3K3-X6XXQ-RXX86-WXCHW")),
            ("CoreSingleLanguage", Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT")),
            ("Professional", Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T")),
            ("ProfessionalN", Some("2B87N-8KFHP-DKV6R-Y2C8J-PKCKT")),
            ("ProfessionalEducation", None),
            ("ProfessionalWorkstationN", None),
            ("Education", None),
            ("", None),
        ] {
            assert_eq!(generic_key_for_edition_id(id), k, "{id}");
        }
    }
}
