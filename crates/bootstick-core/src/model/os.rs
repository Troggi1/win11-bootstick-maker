//! Target OS metadata and [`SetupConfig`] validation rules (NetBIOS computer names, Windows
//! local account constraints, locale/ISO language checks, and Windows 11 bypass warnings).

use crate::model::{
    config::{SetupConfig, TargetScope},
    windows::AccountMode,
};
use serde::{Deserialize, Serialize};

/// Supported target operating system (Windows 11 x64 UEFI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetOs {
    #[default]
    #[serde(alias = "windows10")]
    Windows11,
}

impl TargetOs {
    /// Full display name including architecture and firmware requirement.
    pub fn display_name(&self) -> &'static str {
        "Windows 11 (x64, UEFI)"
    }

    /// Short human-readable OS name used in guides and summaries.
    pub fn short_name(&self) -> &'static str {
        "Windows 11"
    }

    /// Official Microsoft download page, opened right at the ISO section. (Real ISO links are
    /// created per visitor and expire after 24 hours, so the app cannot link to the file itself.)
    pub fn official_download_url(&self) -> &'static str {
        "https://www.microsoft.com/en-us/software-download/windows11#SoftwareDownload_Edition"
    }
}

/// Severity of a [`ValidationIssue`] returned by [`validate_setup_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationSeverity {
    Warning,
    Error,
}

/// A single validation error or advisory warning for a [`SetupConfig`] field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub severity: ValidationSeverity,
    pub field: String,
    pub message: String,
}

/// Windows reserved account names (localized built-ins, built-in groups, and DOS device names).
const RESERVED_USERS: &[&str] = &[
    "administrator",
    "administrateur",
    "administrador",
    "administratör",
    "администратор",
    "amministratore",
    "beheerder",
    "rendszergazda",
    "yönetici",
    "管理者",
    "관리자",
    "administrators",
    "users",
    "guests",
    "guest",
    "gast",
    "defaultaccount",
    "wdagutilityaccount",
    "system",
    "local",
    "krbtgt",
    "helpassistant",
    "none",
    "con",
    "prn",
    "aux",
    "nul",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
];
/// Characters forbidden in Windows local usernames (including `@` to prevent email addresses).
const FORBIDDEN_USER_CHARS: &[char] = &[
    '\\', '/', '[', ']', ':', ';', '|', '=', ',', '+', '*', '?', '<', '>', '"', '@',
];

/// Validates all Windows target settings on a [`SetupConfig`]: NetBIOS computer name, local
/// account constraints (character length, forbidden/control chars including `@`, DOS device names,
/// built-in groups/accounts, computer-name collision), required locale/timezone fields, ISO UI
/// language compatibility, and Windows 11 hardware compatibility notices.
pub fn validate_setup_config(cfg: &SetupConfig) -> Vec<ValidationIssue> {
    let mut out = Vec::new();
    let mut err = |f: &str, m: String| {
        out.push(ValidationIssue {
            severity: ValidationSeverity::Error,
            field: f.into(),
            message: m,
        })
    };

    // Computer name check (NetBIOS rules: 1-15 ASCII chars, alphanumeric + hyphen, no leading/trailing hyphen, not all digits).
    let cn = cfg.windows.computer_name.trim();
    if cn.is_empty() || cn.chars().count() > 15 {
        err(
            "computer_name",
            "The PC name needs 1 to 15 characters.".into(),
        );
    } else if !cn.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        err(
            "computer_name",
            "PC name: only letters (A-Z), numbers and hyphens, no spaces.".into(),
        );
    } else if cn.starts_with('-') || cn.ends_with('-') {
        err(
            "computer_name",
            "The PC name cannot start or end with a hyphen.".into(),
        );
    } else if cn.chars().all(|c| c.is_ascii_digit()) {
        err(
            "computer_name",
            "The PC name needs at least one letter.".into(),
        );
    }

    // Local account checks.
    if let AccountMode::LocalAccount { username, .. } = &cfg.windows.account_mode {
        let (u, lo) = (username.trim(), username.trim().to_lowercase());
        // Characters, not UTF-8 bytes: "Jürgen" is 6 characters even though it is 7 bytes.
        if u.is_empty() || u.chars().count() > 20 {
            err("username", "The username needs 1 to 20 characters.".into());
        } else if u.ends_with('.') {
            err("username", "The username cannot end with a period.".into());
        } else if u
            .chars()
            .any(|c| c.is_control() || FORBIDDEN_USER_CHARS.contains(&c))
        {
            err(
                "username",
                "Windows does not allow these characters: \\ / [ ] : ; | = , + * ? < > \" @".into(),
            );
        } else if RESERVED_USERS.contains(&lo.as_str()) {
            err(
                "username",
                "Windows uses this name itself. Please choose another username.".into(),
            );
        } else if u.eq_ignore_ascii_case(cn) {
            err(
                "username",
                "The username and the PC name must be different.".into(),
            );
        }
    }

    for (f, v, lbl) in [
        (
            "ui_language",
            &cfg.windows.ui_language,
            "Windows display language",
        ),
        ("user_locale", &cfg.windows.user_locale, "Regional format"),
        ("input_locale", &cfg.windows.input_locale, "Keyboard layout"),
        ("timezone", &cfg.windows.timezone, "Timezone"),
    ] {
        if v.trim().is_empty() {
            err(f, format!("{lbl} cannot be empty."));
        }
    }
    if !cfg.windows.iso_languages.is_empty()
        && !cfg
            .windows
            .iso_languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(cfg.windows.ui_language.trim()))
    {
        err("ui_language", format!("Windows display language '{}' is not included in the selected ISO (available: {}).", cfg.windows.ui_language, cfg.windows.iso_languages.join(", ")));
    }
    if cfg.target_scope == TargetScope::ThisPc {
        if let Some(hw) = cfg
            .hardware_profile
            .as_ref()
            .filter(|h| !h.win11_compatibility.is_compatible)
        {
            let c = &hw.win11_compatibility;
            let reasons: Vec<_> = [
                (
                    !c.uefi_ok,
                    "System is running in Legacy BIOS instead of UEFI mode",
                ),
                (
                    c.secure_boot_enabled == Some(false) && !cfg.windows.bypass_secure_boot_check,
                    "Secure Boot is currently disabled in BIOS",
                ),
                (
                    c.tpm2_ok == Some(false) && !cfg.windows.bypass_tpm_check,
                    "TPM 2.0 is not enabled or not detected",
                ),
                (
                    !c.ram_ok && !cfg.windows.bypass_ram_check,
                    "Less than 4 GB RAM detected",
                ),
            ]
            .into_iter()
            .filter_map(|(b, m)| b.then_some(m))
            .collect();
            if !reasons.is_empty() {
                out.push(ValidationIssue { severity: ValidationSeverity::Warning, field: "win11_bypass".into(), message: format!("Hardware scan notice: {}. You can enable this in BIOS or check the matching bypass option above.", reasons.join("; ")) });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBundle;

    fn errors_for(cn: &str, u: &str) -> Vec<String> {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.windows.computer_name = cn.into();
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: u.into(),
            display_name: u.into(),
            password: String::new(),
            require_password_change_at_next_login: false,
        };
        cfg.validate()
            .into_iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
            .map(|i| i.field)
            .collect()
    }

    #[test]
    fn username_length_counts_characters_not_bytes() {
        assert!(errors_for("MY-PC", &"ä".repeat(20)).is_empty());
        assert_eq!(errors_for("MY-PC", &"ä".repeat(21)), vec!["username"]);
    }

    #[test]
    fn computer_name_rejects_digits_only_and_non_ascii() {
        assert_eq!(errors_for("12345", "Max"), vec!["computer_name"]);
        assert_eq!(errors_for("ÜÜÜÜÜÜÜÜ", "Max"), vec!["computer_name"]);
        assert!(errors_for("PC-2026", "Max.Mustermann").is_empty());
    }

    #[test]
    fn reserved_forbidden_and_computer_matching_usernames_are_rejected() {
        for bad in [
            "Administrator",
            "Administrateur",
            "Administratör",
            "DefaultAccount",
            "WDAGUtilityAccount",
            "SYSTEM",
            "Local",
            "KRBTGT",
            "HelpAssistant",
            "NONE",
            "Max.",
            "max@gmail.com",
            "Bad\x07User",
            "CON",
            "NUL",
            "Administrators",
            "my-pc",
        ] {
            assert_eq!(errors_for("MY-PC", bad), vec!["username"], "{bad}");
        }
        assert!(errors_for("MY-PC", "Max.Mustermann").is_empty());
    }

    #[test]
    fn rejects_empty_timezone_and_ui_language_not_in_iso_languages() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        (
            cfg.windows.timezone,
            cfg.windows.ui_language,
            cfg.windows.iso_languages,
        ) = ("   ".into(), "en-US".into(), vec!["de-DE".into()]);
        assert_eq!(
            cfg.validate()
                .into_iter()
                .filter(|i| i.severity == ValidationSeverity::Error)
                .map(|i| i.field)
                .collect::<Vec<_>>(),
            vec!["timezone", "ui_language"]
        );

        (cfg.windows.timezone, cfg.windows.user_locale) =
            ("W. Europe Standard Time".into(), "de-CH".into());
        cfg.windows.sync_ui_language_with_iso(&["de-DE".into()]);
        assert_eq!(cfg.windows.ui_language, "de-DE");
        assert_eq!(cfg.windows.user_locale, "de-CH");
        assert!(cfg
            .validate()
            .into_iter()
            .all(|i| i.severity != ValidationSeverity::Error));
    }
}
