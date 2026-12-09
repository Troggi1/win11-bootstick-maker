use serde::{Deserialize, Serialize};

use crate::model::config::SetupConfig;

/// Supported target operating systems. Designed to be extensible (e.g. Linux in v2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetOs {
    Windows11,
    Windows10,
}

impl TargetOs {
    pub fn display_name(&self) -> &'static str {
        match self {
            TargetOs::Windows11 => "Windows 11 (x64, UEFI)",
            TargetOs::Windows10 => "Windows 10 (x64, UEFI)",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            TargetOs::Windows11 => "Windows 11",
            TargetOs::Windows10 => "Windows 10",
        }
    }

    pub fn official_download_url(&self) -> &'static str {
        match self {
            TargetOs::Windows11 => "https://www.microsoft.com/en-us/software-download/windows11",
            TargetOs::Windows10 => "https://www.microsoft.com/en-us/software-download/windows10ISO",
        }
    }

    pub fn requires_win11_hardware_checks(&self) -> bool {
        matches!(self, TargetOs::Windows11)
    }
}

/// Filters catalog entries by applicable Windows version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsApplicability {
    Both,
    Win11,
    Win10,
}

impl OsApplicability {
    pub fn matches(&self, target: TargetOs) -> bool {
        matches!(
            (self, target),
            (OsApplicability::Both, _)
                | (OsApplicability::Win11, TargetOs::Windows11)
                | (OsApplicability::Win10, TargetOs::Windows10)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub severity: ValidationSeverity,
    pub field: String,
    pub message: String,
}

/// Extensible OS backend abstraction so future targets (e.g. Linux) can plug into bootstick-core.
pub trait OsBackend {
    fn target_os(&self) -> TargetOs;
    fn display_name(&self) -> &'static str;
    fn supports_driver_export(&self) -> bool;
    fn validate_config(&self, config: &SetupConfig) -> Vec<ValidationIssue>;
}

pub struct WindowsBackend {
    target: TargetOs,
}

impl WindowsBackend {
    pub fn new(target: TargetOs) -> Self {
        Self { target }
    }
}

impl OsBackend for WindowsBackend {
    fn target_os(&self) -> TargetOs {
        self.target
    }

    fn display_name(&self) -> &'static str {
        self.target.display_name()
    }

    fn supports_driver_export(&self) -> bool {
        true
    }

    fn validate_config(&self, config: &SetupConfig) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();

        // Computer name check (NetBIOS rules: 1-15 chars, alphanumeric + hyphen, no leading/trailing hyphen)
        let cname = config.windows.computer_name.trim();
        if cname.is_empty() || cname.len() > 15 {
            issues.push(ValidationIssue {
                severity: ValidationSeverity::Error,
                field: "computer_name".into(),
                message: "Computer name must be between 1 and 15 characters long.".into(),
            });
        } else if !cname.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || cname.starts_with('-')
            || cname.ends_with('-')
        {
            issues.push(ValidationIssue {
                severity: ValidationSeverity::Error,
                field: "computer_name".into(),
                message: "Computer name may only contain letters (A-Z), digits (0-9), and hyphens (not at the start or end).".into(),
            });
        } else if cname.chars().all(|c| c.is_ascii_digit()) {
            issues.push(ValidationIssue {
                severity: ValidationSeverity::Error,
                field: "computer_name".into(),
                message: "Computer name cannot consist of digits only (Windows rejects it).".into(),
            });
        }

        // Local account checks
        if let crate::model::windows::AccountMode::LocalAccount {
            username,
            ..
        } = &config.windows.account_mode
        {
            const RESERVED_USERNAMES: &[&str] = &[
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
                "guest",
                "gast",
                "defaultaccount",
                "wdagutilityaccount",
                "system",
                "local",
                "krbtgt",
                "helpassistant",
                "none",
            ];
            let trimmed = username.trim();
            let lower = trimmed.to_lowercase();
            let forbidden = ['\\', '/', '[', ']', ':', ';', '|', '=', ',', '+', '*', '?', '<', '>', '"'];
            // Characters, not UTF-8 bytes: "Jürgen" is 6 characters even though it is 7 bytes
            if trimmed.is_empty() || trimmed.chars().count() > 20 {
                issues.push(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    field: "username".into(),
                    message: "Username must be between 1 and 20 characters long.".into(),
                });
            } else if trimmed.ends_with('.') {
                issues.push(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    field: "username".into(),
                    message: "Username cannot end with a period ('.').".into(),
                });
            } else if trimmed.chars().any(|c| forbidden.contains(&c)) {
                issues.push(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    field: "username".into(),
                    message: "Username contains invalid Windows characters.".into(),
                });
            } else if RESERVED_USERNAMES.contains(&lower.as_str()) {
                issues.push(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    field: "username".into(),
                    message: "Reserved Windows account names (e.g. Administrator, Guest, SYSTEM, DefaultAccount) cannot be used.".into(),
                });
            } else if trimmed.eq_ignore_ascii_case(cname) {
                issues.push(ValidationIssue {
                    severity: ValidationSeverity::Error,
                    field: "username".into(),
                    message: "Username and computer name cannot be identical on Windows.".into(),
                });
            }
        }

        if !config.windows.iso_languages.is_empty()
            && !config
                .windows
                .iso_languages
                .iter()
                .any(|lang| lang.eq_ignore_ascii_case(config.windows.ui_language.trim()))
        {
            issues.push(ValidationIssue {
                severity: ValidationSeverity::Error,
                field: "ui_language".into(),
                message: format!(
                    "Windows display language '{}' is not included in the selected ISO (available: {}).",
                    config.windows.ui_language,
                    config.windows.iso_languages.join(", ")
                ),
            });
        }

        if self.target == TargetOs::Windows10 {
            issues.push(ValidationIssue {
                severity: ValidationSeverity::Warning,
                field: "target_os".into(),
                message: "Note: Mainstream support for Windows 10 Home/Pro ended in October 2025 (only ESU/LTSC continue receiving regular security updates).".into(),
            });
        }

        if let Some(hw) = &config.hardware_profile {
            if self.target == TargetOs::Windows11 && !hw.win11_compatibility.is_compatible {
                let mut active_reasons = Vec::new();
                if !hw.win11_compatibility.uefi_ok {
                    active_reasons.push("System is running in Legacy BIOS instead of UEFI mode");
                }
                if hw.win11_compatibility.secure_boot_enabled == Some(false)
                    && !config.windows.bypass_secure_boot_check
                {
                    active_reasons.push("Secure Boot is currently disabled in BIOS");
                }
                if hw.win11_compatibility.tpm2_ok == Some(false)
                    && !config.windows.bypass_tpm_check
                {
                    active_reasons.push("TPM 2.0 is not enabled or not detected");
                }
                if !hw.win11_compatibility.ram_ok && !config.windows.bypass_ram_check {
                    active_reasons.push("Less than 4 GB RAM detected");
                }

                if !active_reasons.is_empty() {
                    issues.push(ValidationIssue {
                        severity: ValidationSeverity::Warning,
                        field: "win11_bypass".into(),
                        message: format!(
                            "Hardware scan notice: {}. You can enable this in BIOS or check the matching bypass option above.",
                            active_reasons.join("; ")
                        ),
                    });
                }
            }
        }

        issues
    }
}

pub fn backend_for(target: TargetOs) -> Box<dyn OsBackend> {
    Box::new(WindowsBackend::new(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBundle;
    use crate::model::windows::AccountMode;

    fn errors_for(computer_name: &str, username: &str) -> Vec<String> {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.computer_name = computer_name.into();
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: username.into(),
            display_name: username.into(),
            password: String::new(),
            require_password_change_at_next_login: false,
        };
        backend_for(TargetOs::Windows11)
            .validate_config(&cfg)
            .into_iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
            .map(|i| i.field)
            .collect()
    }

    #[test]
    fn username_length_counts_characters_not_bytes() {
        // 20 characters with umlauts (> 20 bytes) is still valid
        assert!(errors_for("MY-PC", &"ä".repeat(20)).is_empty());
        assert_eq!(errors_for("MY-PC", &"ä".repeat(21)), vec!["username"]);
    }

    #[test]
    fn digits_only_computer_name_is_rejected() {
        assert_eq!(errors_for("12345", "Max"), vec!["computer_name"]);
        assert!(errors_for("PC-2026", "Max").is_empty());
    }

    #[test]
    fn reserved_usernames_and_trailing_dot_are_rejected() {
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
        ] {
            assert_eq!(errors_for("MY-PC", bad), vec!["username"], "{bad}");
        }
        assert!(errors_for("MY-PC", "Max.Mustermann").is_empty());
    }

    #[test]
    fn rejects_ui_language_not_in_iso_languages() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.ui_language = "en-US".into();
        cfg.windows.iso_languages = vec!["de-DE".into()];

        let errs: Vec<String> = backend_for(TargetOs::Windows11)
            .validate_config(&cfg)
            .into_iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
            .map(|i| i.field)
            .collect();
        assert_eq!(errs, vec!["ui_language"]);

        // Syncing automatically switches UI language to ISO language while keeping user_locale
        cfg.windows.user_locale = "de-CH".into();
        cfg.windows.sync_ui_language_with_iso(&["de-DE".into()]);
        assert_eq!(cfg.windows.ui_language, "de-DE");
        assert_eq!(cfg.windows.user_locale, "de-CH");
        assert!(backend_for(TargetOs::Windows11)
            .validate_config(&cfg)
            .into_iter()
            .all(|i| i.severity != ValidationSeverity::Error));
    }
}
