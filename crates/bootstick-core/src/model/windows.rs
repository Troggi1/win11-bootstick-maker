use crate::model::os::TargetOs;
use crate::system::SystemLocaleDefaults;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AccountMode {
    LocalAccount {
        username: String,
        display_name: String,
        password: String,
        #[serde(default)]
        require_password_change_at_next_login: bool,
    },
    MicrosoftAccount,
}

fn default_user_locale() -> String {
    "en-US".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsSettings {
    pub target_os: TargetOs,
    pub account_mode: AccountMode,
    pub computer_name: String,
    pub ui_language: String,
    #[serde(default = "default_user_locale")]
    pub user_locale: String,
    pub input_locale: String,
    pub timezone: String,
    pub image_index: Option<u32>,
    #[serde(default)]
    pub edition_id: Option<String>,
    #[serde(default)]
    pub generic_product_key: Option<String>,
    pub bypass_tpm_check: bool,
    pub bypass_secure_boot_check: bool,
    pub bypass_ram_check: bool,
    pub bypass_cpu_check: bool,
    pub skip_privacy_questions: bool,
    #[serde(default = "default_true")]
    pub hide_wireless_setup: bool,
    #[serde(default)]
    pub erase_usb_password_after_setup: bool,
    #[serde(skip)]
    pub iso_languages: Vec<String>,
}

impl WindowsSettings {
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
    pub fn set_edition(&mut self, index: u32, edition_id: &str) {
        self.image_index = Some(index);
        self.edition_id = (!edition_id.is_empty()).then(|| edition_id.into());
        self.generic_product_key = generic_key_for_edition_id(edition_id).map(String::from);
    }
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
            iso_languages: Vec::new(),
        }
    }
}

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
    fn keyboard_layouts_and_generic_keys_are_valid() {
        for (l, id) in KEYBOARD_LAYOUTS {
            let (a, b) = id.split_once(':').expect(l);
            assert!(
                a.len() == 4
                    && b.len() == 8
                    && a.chars().chain(b.chars()).all(|c| c.is_ascii_hexdigit()),
                "{l}"
            );
        }
        assert_eq!(
            (
                keyboard_layout_label("0807:00000807"),
                keyboard_layout_label("100C:0000100C"),
                keyboard_layout_label("0411:00000411")
            ),
            (
                Some("German (Switzerland)"),
                Some("French (Switzerland)"),
                None
            )
        );
        for (id, k) in [
            ("Core", Some("YTMG3-N6DKC-DKB77-7M9GH-8HVX7")),
            ("CoreN", Some("4CPRK-NM3K3-X6XXQ-RXX86-WXCHW")),
            ("CoreSingleLanguage", Some("BT79Q-G7N6G-PGBYW-4YWX6-6F4BT")),
            ("Professional", Some("VK7JG-NPHTM-C97JM-9MPGT-3V66T")),
            ("ProfessionalN", Some("2B87N-8KFHP-DKV6R-Y2C8J-PKCKT")),
            ("Education", None),
            ("", None),
        ] {
            assert_eq!(generic_key_for_edition_id(id), k, "{id}");
        }
    }
}
