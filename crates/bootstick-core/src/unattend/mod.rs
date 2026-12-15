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

pub const MAX_RUN_SYNC_PATH_CHARS: usize = 259;
pub const MAX_FIRST_LOGON_COMMAND_CHARS: usize = 1024;
pub const STAGE_SPECIALIZE_CMD: &str = "@echo off\r\nmkdir C:\\ProgramData\\Bootstick 2>nul\r\nxcopy /E /I /Y /H /R \"%~1:\\bootstick\" \"C:\\ProgramData\\Bootstick\" >nul\r\nif exist C:\\ProgramData\\Bootstick\\bootstick-agent.exe (\r\n  C:\\ProgramData\\Bootstick\\bootstick-agent.exe --phase specialize\r\n)\r\nexit /b 0\r\n";

type XmlWriter = Writer<Cursor<Vec<u8>>>;

pub fn generate_autounattend_xml(cfg: &SetupConfig) -> Result<String> {
    if let Some(err) = cfg
        .validate()
        .into_iter()
        .find(|i| i.severity == ValidationSeverity::Error)
    {
        return Err(BootstickError::Validation(err.message));
    }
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
        component(w, "Microsoft-Windows-International-Core-WinPE", |w| {
            elem(w, "SetupUILanguage", &[], |w| {
                text_elem(w, "UILanguage", win.ui_language.trim())
            })?;
            write_international(w, win)
        })?;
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
        component(w, "Microsoft-Windows-Shell-Setup", |w| {
            text_elems(
                w,
                &[
                    ("ComputerName", win.computer_name.trim()),
                    ("TimeZone", win.timezone.trim()),
                ],
            )
        })?;
        component(w, "Microsoft-Windows-Deployment", |w| {
            elem(w, "RunSynchronous", &[], |w| {
                let mut order = 1;
                if matches!(win.account_mode, AccountMode::LocalAccount { .. }) {
                    write_run_sync(
                        w,
                        order,
                        "Prevent local account password expiration (42-day Windows default)",
                        "net.exe accounts /maxpwage:UNLIMITED",
                    )?;
                    order += 1;
                }
                let stage = format!(
                    r"cmd.exe /c for %d in (D E F G H I J K L M N O P Q R S T U V W X Y Z) do if exist %d:\bootstick\build-{build_id}.marker %d:\bootstick\stage.cmd %d"
                );
                write_run_sync(
                    w,
                    order,
                    "Stage Bootstick files to C: and run Post-Install Agent (specialize phase)",
                    &stage,
                )
            })
        })?;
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
        component(w, "Microsoft-Windows-International-Core", |w| {
            write_international(w, win)
        })?;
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
    fn generates_local_msa_bitlocker_and_enforces_smi_limits() {
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.build_id = crate::model::config::generate_build_id();
        (
            cfg.windows.bypass_tpm_check,
            cfg.windows.bypass_secure_boot_check,
            cfg.windows.bypass_ram_check,
            cfg.windows.bypass_cpu_check,
        ) = (true, true, true, true);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max Mustermann".into(),
            password: "Secret&<123>".into(),
            require_password_change_at_next_login: false,
        };
        let xml = generate_autounattend_xml(&cfg).unwrap();
        for s in [
            "BypassTPMCheck",
            "<HideOnlineAccountScreens>true</HideOnlineAccountScreens>",
            "<Name>Max</Name>",
            "Secret&amp;&lt;123&gt;",
            r"stage.cmd %d",
            "bootstick-agent.exe --phase first-logon",
            "net.exe accounts /maxpwage:UNLIMITED",
            ".marker",
            "<HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>",
            "<ProtectYourPC>3</ProtectYourPC>",
            "<Key/>",
            "<WillShowUI>OnError</WillShowUI>",
            "<PreventDeviceEncryption>true</PreventDeviceEncryption>",
            "<TCGSecurityActivationDisabled>1</TCGSecurityActivationDisabled>",
        ] {
            assert!(xml.contains(s), "missing {s}");
        }
        assert!(
            !xml.contains("BypassNRO")
                && STAGE_SPECIALIZE_CMD.contains("/H /R")
                && STAGE_SPECIALIZE_CMD.contains("--phase specialize")
        );
        let spec = xml
            .split("<settings pass=\"specialize\">")
            .nth(1)
            .unwrap()
            .split("</settings>")
            .next()
            .unwrap();
        assert_eq!(
            (
                xml.matches("PreventDeviceEncryption").count(),
                spec.matches("PreventDeviceEncryption").count(),
                xml.matches("TCGSecurityActivationDisabled").count(),
                spec.matches("TCGSecurityActivationDisabled").count()
            ),
            (2, 2, 2, 2)
        );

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
                        assert!(
                            t.unescape().unwrap().chars().count()
                                <= if tg == "Path" {
                                    paths += 1;
                                    MAX_RUN_SYNC_PATH_CHARS
                                } else {
                                    cmds += 1;
                                    MAX_FIRST_LOGON_COMMAND_CHARS
                                }
                        );
                    }
                }
                Event::End(_) => tag = None,
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        assert!(paths >= 6 && cmds == 1);

        cfg.enabled_tweak_ids.remove("disable-bitlocker-auto");
        (
            cfg.windows.hide_wireless_setup,
            cfg.windows.skip_privacy_questions,
        ) = (false, false);
        (
            cfg.windows.ui_language,
            cfg.windows.user_locale,
            cfg.windows.input_locale,
        ) = ("de-DE".into(), "de-CH".into(), "0807:00000807".into());
        cfg.windows.generic_product_key =
            crate::model::windows::generic_key_for_edition_id("Professional").map(String::from);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "ShouldNotAppearOnUsb".into(),
            require_password_change_at_next_login: true,
        };
        let xml2 = generate_autounattend_xml(&cfg).unwrap();
        assert!(
            !xml2.contains("ShouldNotAppearOnUsb")
                && xml2.contains("<Value></Value>")
                && !xml2.contains("ProtectYourPC")
                && !xml2.contains("SecureStartup-FilterDriver")
                && xml2.contains("<UserLocale>de-CH</UserLocale>")
                && xml2.contains("VK7JG-NPHTM-C97JM-9MPGT-3V66T")
        );

        cfg.windows.hide_wireless_setup = true;
        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        let xml_msa = generate_autounattend_xml(&cfg).unwrap();
        assert!(
            xml_msa.contains("<HideOnlineAccountScreens>false</HideOnlineAccountScreens>")
                && xml_msa.contains("<HideWirelessSetupInOOBE>false</HideWirelessSetupInOOBE>")
                && !xml_msa.contains("<LocalAccounts>")
                && !xml_msa.contains("maxpwage")
        );
        for bad in [
            "x".repeat(200),
            "foo&calc".into(),
            "bad id".into(),
            "../evil".into(),
        ] {
            cfg.build_id = bad;
            assert!(matches!(
                generate_autounattend_xml(&cfg),
                Err(BootstickError::Validation(_))
            ));
        }
    }
}
