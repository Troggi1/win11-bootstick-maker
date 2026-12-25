//! Generates Windows 11 `autounattend.xml` answer files (`windowsPE`, `specialize`, and
//! `oobeSystem` passes) and the `specialize` staging helper script (`stage.cmd`), enforcing
//! Windows Setup SMI command-length limits and command-injection safeguards.

use crate::error::{BootstickError, Result};
use crate::model::{
    config::SetupConfig,
    os::ValidationSeverity,
    windows::{AccountMode, WindowsSettings},
};
use quick_xml::{
    events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event},
    Writer,
};
use std::io::Cursor;

/// Windows Setup SMI schema hard limit (`MAX_PATH - 1`) for `RunSynchronousCommand/Path`.
/// Exceeding 259 characters causes Windows Setup to abort during `specialize` with `0x80220005`.
pub const MAX_RUN_SYNC_PATH_CHARS: usize = 259;

/// Documented Windows Setup SMI schema limit for `FirstLogonCommands/SynchronousCommand/CommandLine`.
pub const MAX_FIRST_LOGON_COMMAND_CHARS: usize = 1024;

/// Helper script written to `<data_root>\bootstick\stage.cmd` and launched during `specialize`.
/// Moving `mkdir`/`xcopy`/`bootstick-agent` into `stage.cmd` keeps `RunSynchronousCommand/Path`
/// around ~158 characters (well under Windows SMI's 259-character limit), copies hidden and
/// read-only files (`/H /R`), and guarantees exit code 0 so a non-fatal agent error never
/// aborts Windows Setup. `staged.marker` tells the fallback command that everything was copied;
/// after a read error it is missing, and the fallback tries once more.
pub const STAGE_SPECIALIZE_CMD: &str = "@echo off\r\nmkdir C:\\ProgramData\\Bootstick 2>nul\r\nset copied=1\r\nxcopy /E /I /Y /H /R \"%~1:\\bootstick\" \"C:\\ProgramData\\Bootstick\" >nul\r\nif errorlevel 1 set copied=0\r\nif exist C:\\ProgramData\\Bootstick\\bootstick-agent.exe (\r\n  C:\\ProgramData\\Bootstick\\bootstick-agent.exe --phase specialize\r\n)\r\nif \"%copied%\"==\"1\" echo ok>C:\\ProgramData\\Bootstick\\staged.marker\r\nexit /b 0\r\n";

type XmlWriter = Writer<Cursor<Vec<u8>>>;

/// Generates a UTF-8 `autounattend.xml` for Windows 11 (x64, UEFI).
///
/// Design highlights:
/// - Does NOT auto-wipe disks in `windowsPE` so the user safely selects the target disk in Windows Setup.
/// - Uses `specialize` -> `RunSynchronous` instead of `SetupComplete.cmd`, because OEM product keys
///   embedded in UEFI firmware silently skip `SetupComplete.cmd`.
/// - Supports both Local Account (fully automated OOBE + AutoLogon once + `FirstLogonCommands`)
///   and Microsoft Account (interactive MSA login + elevated scheduled task handoff from `specialize`).
/// - Validates `build_id` strictly (`[A-Za-z0-9_-]`) before interpolating it into the `cmd.exe`
///   staging command, and verifies well-formed XML output.
pub fn generate_autounattend_xml(cfg: &SetupConfig) -> Result<String> {
    if let Some(err) = cfg
        .validate()
        .into_iter()
        .find(|i| i.severity == ValidationSeverity::Error)
    {
        return Err(BootstickError::Validation(err.message));
    }
    // Reject cmd.exe metacharacters, whitespace, and path traversal before interpolating `build_id`
    // into the specialize `RunSynchronousCommand/Path`.
    let build_id = match cfg.build_id.trim() {
        "" => "default",
        s if s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) =>
        {
            s
        }
        s => {
            return Err(BootstickError::Validation(format!(
                "Invalid build_id '{s}': only ASCII letters, digits, '-' and '_' are allowed."
            )))
        }
    };
    let mut w = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
        .map_err(xml_err)?;
    elem(
        &mut w,
        "unattend",
        &[("xmlns", "urn:schemas-microsoft-com:unattend")],
        |w| {
            write_windows_pe_pass(w, &cfg.windows)?;
            write_specialize_pass(w, cfg, build_id)?;
            write_oobe_system_pass(w, &cfg.windows)
        },
    )?;
    let xml = String::from_utf8(w.into_inner().into_inner())
        .map_err(|e| BootstickError::Xml(format!("UTF-8 encoding failed: {e}")))?;
    let (mut r, mut buf) = (quick_xml::Reader::from_str(&xml), Vec::new());
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Eof) => return Ok(xml),
            Ok(_) => buf.clear(),
            Err(e) => return Err(BootstickError::Xml(format!("Invalid XML: {e}"))),
        }
    }
}

fn write_windows_pe_pass(w: &mut XmlWriter, win: &WindowsSettings) -> Result<()> {
    elem(w, "settings", &[("pass", "windowsPE")], |w| {
        // 1. Language / keyboard inside WinPE (supports separate UI language & regional format, e.g. de-DE + de-CH).
        component(w, "Microsoft-Windows-International-Core-WinPE", |w| {
            elem(w, "SetupUILanguage", &[], |w| {
                text_elem(w, "UILanguage", win.ui_language.trim())
            })?;
            write_international(w, win)
        })?;
        // 2. Microsoft-Windows-Setup (EULA, optional edition index, optional Win11 LabConfig bypasses).
        component(w, "Microsoft-Windows-Setup", |w| {
            if let Some(idx) = win.image_index {
                nest(w, &["ImageInstall", "OSImage", "InstallFrom"], |w| {
                    elem(w, "MetaData", &[("wcm:action", "add")], |w| {
                        text_elems(w, &[("Key", "/IMAGE/INDEX"), ("Value", &idx.to_string())])
                    })
                })?;
            }
            elem(w, "UserData", &[], |w| {
                text_elem(w, "AcceptEula", "true")?;
                elem(w, "ProductKey", &[], |w| {
                    match win
                        .generic_product_key
                        .as_deref()
                        .map(str::trim)
                        .filter(|k| !k.is_empty())
                    {
                        Some(k) => text_elem(w, "Key", k)?,
                        None => w
                            .write_event(Event::Empty(BytesStart::new("Key")))
                            .map_err(xml_err)?,
                    }
                    text_elem(w, "WillShowUI", "OnError")
                })
            })?;
            // Optional Windows 11 hardware-requirement LabConfig bypasses.
            let active: Vec<_> = [
                (win.bypass_tpm_check, "TPM 2.0", "BypassTPMCheck"),
                (
                    win.bypass_secure_boot_check,
                    "Secure Boot",
                    "BypassSecureBootCheck",
                ),
                (win.bypass_ram_check, "RAM", "BypassRAMCheck"),
                (win.bypass_cpu_check, "CPU", "BypassCPUCheck"),
            ]
            .into_iter()
            .filter(|(on, _, _)| *on)
            .collect();
            if !active.is_empty() {
                elem(w, "RunSynchronous", &[], |w| {
                    for (i, (_, l, v)) in active.iter().enumerate() {
                        write_run_sync(
                            w,
                            i + 1,
                            &format!("Bypass {l} Check"),
                            &format!(
                                r"reg.exe add HKLM\SYSTEM\Setup\LabConfig /v {v} /t REG_DWORD /d 1 /f"
                            ),
                        )?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    })
}

fn write_specialize_pass(w: &mut XmlWriter, cfg: &SetupConfig, build_id: &str) -> Result<()> {
    let win = &cfg.windows;
    elem(w, "settings", &[("pass", "specialize")], |w| {
        // 1. Computer name & timezone.
        component(w, "Microsoft-Windows-Shell-Setup", |w| {
            text_elems(
                w,
                &[
                    ("ComputerName", win.computer_name.trim()),
                    ("TimeZone", win.timezone.trim()),
                ],
            )
        })?;
        // 2. Stage & run bootstick-agent.exe in SYSTEM context (works even with UEFI OEM product keys!).
        component(w, "Microsoft-Windows-Deployment", |w| {
            elem(w, "RunSynchronous", &[], |w| {
                // Match THIS exact USB stick via its unique build_id marker and invoke \bootstick\stage.cmd,
                // which copies the bootstick folder to C:\ProgramData\Bootstick and runs the specialize agent.
                // Keeping the staging logic in stage.cmd keeps <Path> well under SMI's 259-char hard limit.
                let stage = format!(
                    r"for %d in (D E F G H I J K L M N O P Q R S T U V W X Y Z) do if exist %d:\bootstick\build-{build_id}.marker %d:\bootstick\stage.cmd %d"
                );
                // `conhost --headless` runs it without the black window Setup would otherwise show for
                // minutes.
                write_run_sync(
                    w,
                    1,
                    "Stage Bootstick files to C: and run Post-Install Agent (specialize phase)",
                    &format!("conhost.exe --headless cmd.exe /c {stage}"),
                )?;
                // Does nothing after a successful run. Without it, a PC where the hidden start fails
                // would end up with no apps and settings at all.
                write_run_sync(
                    w,
                    2,
                    "Stage Bootstick files (only if the hidden start did not work)",
                    &format!(
                        r"cmd.exe /c if not exist C:\ProgramData\Bootstick\staged.marker {stage}"
                    ),
                )
            })
        })?;
        // 3. Official documented unattend components to prevent automatic BitLocker device encryption.
        //    Both SecureStartup-FilterDriver and EnhancedStorage-Adm are valid in `specialize`
        //    (EnhancedStorage-Adm is specialize-only in Microsoft's SMI schema).
        if cfg.enabled_tweak_ids.contains("disable-bitlocker-auto") {
            component(w, "Microsoft-Windows-SecureStartup-FilterDriver", |w| {
                text_elem(w, "PreventDeviceEncryption", "true")
            })?;
            component(w, "Microsoft-Windows-EnhancedStorage-Adm", |w| {
                text_elem(w, "TCGSecurityActivationDisabled", "1")
            })?;
        }
        Ok(())
    })
}

fn write_oobe_system_pass(w: &mut XmlWriter, win: &WindowsSettings) -> Result<()> {
    let is_local = matches!(win.account_mode, AccountMode::LocalAccount { .. });
    elem(w, "settings", &[("pass", "oobeSystem")], |w| {
        // 1. International Core (UI language + separate regional UserLocale).
        component(w, "Microsoft-Windows-International-Core", |w| {
            write_international(w, win)
        })?;
        // 2. Shell Setup (OOBE, Account Mode, FirstLogonCommands).
        component(w, "Microsoft-Windows-Shell-Setup", |w| {
            elem(w, "OOBE", &[], |w| {
                text_elems(
                    w,
                    &[
                        ("HideEULAPage", "true"),
                        ("HideOEMRegistrationScreen", "true"),
                        (
                            "HideOnlineAccountScreens",
                            if is_local { "true" } else { "false" },
                        ),
                        // Never hide wireless setup in Microsoft Account mode since MSA requires internet.
                        (
                            "HideWirelessSetupInOOBE",
                            if is_local && win.hide_wireless_setup {
                                "true"
                            } else {
                                "false"
                            },
                        ),
                    ],
                )?;
                // Any ProtectYourPC value hides the OOBE privacy page ("1" would even enable ALL telemetry).
                // Only emit it when the user explicitly wants the questions skipped (3 = most private).
                if win.skip_privacy_questions {
                    text_elem(w, "ProtectYourPC", "3")?;
                }
                Ok(())
            })?;
            if let AccountMode::LocalAccount {
                username,
                display_name,
                password,
                require_password_change_at_next_login,
            } = &win.account_mode
            {
                // Never write a plaintext password onto the stick when the user chose "set at next login".
                let (user, pwd) = (
                    username.trim(),
                    if *require_password_change_at_next_login {
                        ""
                    } else {
                        password.as_str()
                    },
                );
                let disp = if display_name.trim().is_empty() {
                    user
                } else {
                    display_name.trim()
                };
                nest(w, &["UserAccounts", "LocalAccounts"], |w| {
                    elem(w, "LocalAccount", &[("wcm:action", "add")], |w| {
                        elem(w, "Password", &[], |w| {
                            text_elems(w, &[("Value", pwd), ("PlainText", "true")])
                        })?;
                        text_elems(
                            w,
                            &[
                                ("Description", "Local administrator account (Bootstick)"),
                                ("DisplayName", disp),
                                ("Group", "Administrators"),
                                ("Name", user),
                            ],
                        )
                    })
                })?;
                // <AutoLogon> (once, so FirstLogonCommands immediately hands off to bootstick-agent).
                elem(w, "AutoLogon", &[], |w| {
                    elem(w, "Password", &[], |w| {
                        text_elems(w, &[("Value", pwd), ("PlainText", "true")])
                    })?;
                    text_elems(
                        w,
                        &[("Enabled", "true"), ("LogonCount", "1"), ("Username", user)],
                    )
                })?;
                elem(w, "FirstLogonCommands", &[], |w| {
                    elem(w, "SynchronousCommand", &[("wcm:action", "add")], |w| {
                        let cmd =
                            r"C:\ProgramData\Bootstick\bootstick-agent.exe --phase first-logon";
                        ensure_len(
                            "FirstLogonCommands/CommandLine",
                            cmd,
                            MAX_FIRST_LOGON_COMMAND_CHARS,
                        )?;
                        text_elems(
                            w,
                            &[
                                ("Order", "1"),
                                ("CommandLine", cmd),
                                ("Description", "Start Bootstick Automated Setup"),
                            ],
                        )
                    })
                })?;
            }
            Ok(())
        })
    })
}

fn write_international(w: &mut XmlWriter, win: &WindowsSettings) -> Result<()> {
    text_elems(
        w,
        &[
            ("InputLocale", win.input_locale.trim()),
            ("SystemLocale", win.user_locale.trim()),
            ("UILanguage", win.ui_language.trim()),
            ("UserLocale", win.user_locale.trim()),
        ],
    )
}

fn component(
    w: &mut XmlWriter,
    name: &str,
    body: impl FnOnce(&mut XmlWriter) -> Result<()>,
) -> Result<()> {
    elem(
        w,
        "component",
        &[
            ("name", name),
            ("processorArchitecture", "amd64"),
            ("publicKeyToken", "31bf3856ad364e35"),
            ("language", "neutral"),
            ("versionScope", "nonSxS"),
            (
                "xmlns:wcm",
                "http://schemas.microsoft.com/WMIConfig/2002/State",
            ),
            ("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
        ],
        body,
    )
}

fn nest(
    w: &mut XmlWriter,
    tags: &[&str],
    body: impl FnOnce(&mut XmlWriter) -> Result<()>,
) -> Result<()> {
    match tags.split_first() {
        Some((&f, r)) => elem(w, f, &[], |w| nest(w, r, body)),
        None => body(w),
    }
}

fn elem(
    w: &mut XmlWriter,
    tag: &str,
    attrs: &[(&str, &str)],
    body: impl FnOnce(&mut XmlWriter) -> Result<()>,
) -> Result<()> {
    let mut s = BytesStart::new(tag);
    for &(k, v) in attrs {
        s.push_attribute((k, v));
    }
    w.write_event(Event::Start(s)).map_err(xml_err)?;
    body(w)?;
    w.write_event(Event::End(BytesEnd::new(tag)))
        .map_err(xml_err)
}

fn text_elem(w: &mut XmlWriter, tag: &str, text: &str) -> Result<()> {
    elem(w, tag, &[], |w| {
        w.write_event(Event::Text(BytesText::new(text)))
            .map_err(xml_err)
    })
}
fn text_elems(w: &mut XmlWriter, pairs: &[(&str, &str)]) -> Result<()> {
    for &(k, v) in pairs {
        text_elem(w, k, v)?;
    }
    Ok(())
}
fn ensure_len(field: &str, v: &str, max: usize) -> Result<()> {
    let n = v.chars().count();
    if n > max {
        Err(BootstickError::Validation(format!(
            "Unattend {field} exceeds Windows SMI limit of {max} chars ({n} chars): {v}"
        )))
    } else {
        Ok(())
    }
}
fn write_run_sync(w: &mut XmlWriter, order: usize, desc: &str, path: &str) -> Result<()> {
    ensure_len("RunSynchronousCommand/Path", path, MAX_RUN_SYNC_PATH_CHARS)?;
    elem(w, "RunSynchronousCommand", &[("wcm:action", "add")], |w| {
        text_elems(
            w,
            &[
                ("Order", &order.to_string()),
                ("Description", desc),
                ("Path", path),
            ],
        )
    })
}
fn xml_err<E: std::fmt::Display>(e: E) -> BootstickError {
    BootstickError::Xml(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBundle;

    #[test]
    fn generates_valid_win11_local_account_xml() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.bypass_tpm_check = true;
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max Mustermann".into(),
            password: "Secret&<123>".into(),
            require_password_change_at_next_login: false,
        };

        let xml = generate_autounattend_xml(&cfg).expect("XML generation must succeed");
        for s in [
            "BypassTPMCheck",
            "<HideOnlineAccountScreens>true</HideOnlineAccountScreens>",
            "<Name>Max</Name>",
            "Secret&amp;&lt;123&gt;",
            r"stage.cmd %d",
            "bootstick-agent.exe --phase first-logon",
            "conhost.exe --headless cmd.exe /c for %d in",
            r"cmd.exe /c if not exist C:\ProgramData\Bootstick\staged.marker for %d in",
            ".marker",
            // VM test finding: offline OOBE is stuck on the network page unless it is hidden
            "<HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>",
        ] {
            assert!(xml.contains(s), "missing {s}");
        }
        assert!(!xml.contains("BypassNRO"));
        assert!(STAGE_SPECIALIZE_CMD.contains("/H /R"));
        assert!(STAGE_SPECIALIZE_CMD.contains(r"C:\ProgramData\Bootstick\staged.marker"));
        assert!(STAGE_SPECIALIZE_CMD.contains("bootstick-agent.exe --phase specialize"));

        // Explicit opt-out is still honored
        cfg.windows.hide_wireless_setup = false;
        let xml_opt_out = generate_autounattend_xml(&cfg).unwrap();
        assert!(xml_opt_out.contains("<HideWirelessSetupInOOBE>false</HideWirelessSetupInOOBE>"));
    }

    #[test]
    fn all_unattend_commands_stay_within_windows_smi_limits_and_reject_oversized_build_id() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.build_id = crate::model::config::generate_build_id();
        (
            cfg.windows.bypass_tpm_check,
            cfg.windows.bypass_secure_boot_check,
            cfg.windows.bypass_ram_check,
            cfg.windows.bypass_cpu_check,
        ) = (true, true, true, true);

        let xml = generate_autounattend_xml(&cfg).expect("XML with realistic build_id must pass");
        let (mut r, mut buf, mut tag, mut paths, mut cmds) =
            (quick_xml::Reader::from_str(&xml), Vec::new(), None, 0, 0);
        loop {
            match r.read_event_into(&mut buf).unwrap() {
                Event::Start(e) => {
                    let n = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    if n == "Path" || n == "CommandLine" {
                        tag = Some(n);
                    }
                }
                Event::Text(t) => {
                    if let Some(ref tg) = tag {
                        let text = t.unescape().unwrap();
                        let limit = if tg == "Path" {
                            paths += 1;
                            MAX_RUN_SYNC_PATH_CHARS
                        } else {
                            cmds += 1;
                            MAX_FIRST_LOGON_COMMAND_CHARS
                        };
                        assert!(
                            text.chars().count() <= limit,
                            "{tg} exceeded {limit} chars ({}): {text}",
                            text.chars().count()
                        );
                    }
                }
                Event::End(_) => tag = None,
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        assert!(paths >= 6, "expected >= 6 <Path> tags, got {paths}");
        assert_eq!(cmds, 1, "expected 1 <CommandLine> tag");

        // An artificially huge build_id that pushes <Path> past 259 chars must fail with Validation.
        cfg.build_id = "x".repeat(200);
        let err = generate_autounattend_xml(&cfg).expect_err("oversized <Path> must be rejected");
        assert!(matches!(err, BootstickError::Validation(_)), "got {err:?}");
    }

    #[test]
    fn rejects_invalid_build_id_characters() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        for bad in ["foo&calc", "bad id", "../evil"] {
            cfg.build_id = bad.into();
            assert!(
                matches!(
                    generate_autounattend_xml(&cfg),
                    Err(BootstickError::Validation(_))
                ),
                "expected Validation error for build_id {bad:?}"
            );
        }
    }

    #[test]
    fn separates_swiss_user_locale_and_emits_generic_pro_key() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        (
            cfg.windows.ui_language,
            cfg.windows.user_locale,
            cfg.windows.input_locale,
        ) = ("de-DE".into(), "de-CH".into(), "0807:00000807".into());
        cfg.windows.generic_product_key =
            crate::model::windows::generic_key_for_edition_id("Professional").map(String::from);

        let xml = generate_autounattend_xml(&cfg).expect("XML should generate");
        assert!(xml.contains("<UILanguage>de-DE</UILanguage>"));
        assert!(xml.contains("<UserLocale>de-CH</UserLocale>"));
        assert!(xml.contains("<InputLocale>0807:00000807</InputLocale>"));
        assert!(xml.contains("VK7JG-NPHTM-C97JM-9MPGT-3V66T"));
    }

    #[test]
    fn generates_valid_win11_microsoft_account_xml() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.hide_wireless_setup = true;
        cfg.windows.account_mode = AccountMode::MicrosoftAccount;

        let xml = generate_autounattend_xml(&cfg).expect("XML generation must succeed");
        assert!(xml.contains("<HideOnlineAccountScreens>false</HideOnlineAccountScreens>"));
        assert!(xml.contains("<HideWirelessSetupInOOBE>false</HideWirelessSetupInOOBE>"));
        assert!(!xml.contains("<LocalAccounts>"));
        assert!(!xml.contains("maxpwage"));
        assert!(xml.contains(r"stage.cmd %d"));
    }

    #[test]
    fn protect_your_pc_only_emitted_when_skipping_privacy_questions() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());

        cfg.windows.skip_privacy_questions = true;
        assert!(generate_autounattend_xml(&cfg)
            .unwrap()
            .contains("<ProtectYourPC>3</ProtectYourPC>"));

        cfg.windows.skip_privacy_questions = false;
        assert!(
            !generate_autounattend_xml(&cfg)
                .unwrap()
                .contains("ProtectYourPC"),
            "privacy page must stay visible (and telemetry must not default to 'all on')"
        );
    }

    #[test]
    fn rejects_identical_username_and_computername() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.computer_name = "ALICE".into();
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "alice".into(),
            display_name: "Alice".into(),
            password: String::new(),
            require_password_change_at_next_login: false,
        };
        assert!(generate_autounattend_xml(&cfg).is_err());
    }

    #[test]
    fn require_password_change_never_writes_plaintext_password_to_xml() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "ShouldNotAppearOnUsb".into(),
            require_password_change_at_next_login: true,
        };

        let xml = generate_autounattend_xml(&cfg).unwrap();
        assert!(!xml.contains("ShouldNotAppearOnUsb"));
        assert!(xml.contains("<Value></Value>"));
    }

    #[test]
    fn emits_empty_product_key_when_no_generic_key_is_set() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.generic_product_key = None;

        let xml = generate_autounattend_xml(&cfg).unwrap();
        assert!(xml.contains("<ProductKey>"));
        assert!(xml.contains("<Key/>"));
        assert!(xml.contains("<WillShowUI>OnError</WillShowUI>"));
    }

    #[test]
    fn bitlocker_specialize_components_follow_disable_bitlocker_tweak() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        assert!(cfg.enabled_tweak_ids.contains("disable-bitlocker-auto"));

        let xml_on = generate_autounattend_xml(&cfg).unwrap();
        // Must appear exactly once, and strictly inside <settings pass="specialize">
        // (EnhancedStorage-Adm is specialize-only in Microsoft's SMI schema).
        let spec = xml_on
            .split("<settings pass=\"specialize\">")
            .nth(1)
            .unwrap()
            .split("</settings>")
            .next()
            .unwrap();
        assert_eq!(xml_on.matches("PreventDeviceEncryption").count(), 2);
        assert_eq!(spec.matches("PreventDeviceEncryption").count(), 2);
        assert_eq!(xml_on.matches("TCGSecurityActivationDisabled").count(), 2);
        assert_eq!(spec.matches("TCGSecurityActivationDisabled").count(), 2);
        assert!(spec.contains("<PreventDeviceEncryption>true</PreventDeviceEncryption>"));
        assert!(spec.contains("<TCGSecurityActivationDisabled>1</TCGSecurityActivationDisabled>"));

        cfg.enabled_tweak_ids.remove("disable-bitlocker-auto");
        let xml_off = generate_autounattend_xml(&cfg).unwrap();
        assert!(!xml_off.contains("Microsoft-Windows-SecureStartup-FilterDriver"));
        assert!(!xml_off.contains("Microsoft-Windows-EnhancedStorage-Adm"));
    }
}
