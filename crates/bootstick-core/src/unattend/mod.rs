use std::io::Cursor;

use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer;

use crate::error::{BootstickError, Result};
use crate::model::config::SetupConfig;
use crate::model::os::{TargetOs, ValidationSeverity};
use crate::model::windows::AccountMode;

const UNATTEND_NS: &str = "urn:schemas-microsoft-com:unattend";
const WCM_NS: &str = "http://schemas.microsoft.com/WMIConfig/2002/State";
const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";
const MS_PUBLIC_KEY_TOKEN: &str = "31bf3856ad364e35";

/// Windows Setup SMI schema hard limit (`MAX_PATH - 1`) for `RunSynchronousCommand/Path`.
/// Exceeding 259 characters causes Windows Setup to abort during `specialize` with `0x80220005`.
pub const MAX_RUN_SYNC_PATH_CHARS: usize = 259;

/// Documented Windows Setup SMI schema limit for `FirstLogonCommands/SynchronousCommand/CommandLine`.
pub const MAX_FIRST_LOGON_COMMAND_CHARS: usize = 1024;

/// Helper script written to `<data_root>\bootstick\stage.cmd` and launched during `specialize`.
/// Moving `mkdir`/`xcopy`/`bootstick-agent` into `stage.cmd` keeps `RunSynchronousCommand/Path`
/// around ~158 characters (well under Windows SMI's 259-character limit) and guarantees exit code 0
/// so a non-fatal agent error never aborts Windows Setup.
pub const STAGE_SPECIALIZE_CMD: &str = "@echo off\r\n\
mkdir C:\\ProgramData\\Bootstick 2>nul\r\n\
xcopy /E /I /Y \"%~1:\\bootstick\" \"C:\\ProgramData\\Bootstick\" >nul\r\n\
if exist C:\\ProgramData\\Bootstick\\bootstick-agent.exe (\r\n\
  C:\\ProgramData\\Bootstick\\bootstick-agent.exe --phase specialize\r\n\
)\r\n\
exit /b 0\r\n";

/// Generates a UTF-8 `autounattend.xml` supporting Windows 10 and Windows 11 (x64).
///
/// Design highlights:
/// - Does NOT auto-wipe disks in `windowsPE` so the user safely selects the target disk in Windows Setup.
/// - Uses `specialize` -> `RunSynchronous` instead of `SetupComplete.cmd`, because OEM product keys
///   embedded in UEFI firmware silently skip `SetupComplete.cmd`.
/// - Supports both Local Account (fully automated OOBE + AutoLogon once + FirstLogonCommands)
///   and Microsoft Account (interactive MSA login + elevated scheduled task handoff from specialize).
pub fn generate_autounattend_xml(config: &SetupConfig) -> Result<String> {
    let issues = config.validate();
    if let Some(err) = issues
        .iter()
        .find(|i| i.severity == ValidationSeverity::Error)
    {
        return Err(BootstickError::Validation(err.message.clone()));
    }

    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);

    // <?xml version="1.0" encoding="utf-8"?>
    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
        .map_err(xml_err)?;

    // <unattend xmlns="urn:schemas-microsoft-com:unattend">
    let mut root = BytesStart::new("unattend");
    root.push_attribute(("xmlns", UNATTEND_NS));
    writer.write_event(Event::Start(root)).map_err(xml_err)?;

    write_windows_pe_pass(&mut writer, config)?;
    write_specialize_pass(&mut writer, config)?;
    write_oobe_system_pass(&mut writer, config)?;

    writer
        .write_event(Event::End(BytesEnd::new("unattend")))
        .map_err(xml_err)?;

    let bytes = writer.into_inner().into_inner();
    let xml = String::from_utf8(bytes)
        .map_err(|e| BootstickError::Xml(format!("UTF-8 encoding failed: {e}")))?;

    validate_xml_well_formed(&xml)?;
    Ok(xml)
}

fn write_windows_pe_pass(writer: &mut Writer<Cursor<Vec<u8>>>, config: &SetupConfig) -> Result<()> {
    let win = &config.windows;
    start_settings(writer, "windowsPE")?;

    // 1. Language / keyboard inside WinPE (supports separate UI language & regional format, e.g. de-DE + de-CH!)
    start_component(writer, "Microsoft-Windows-International-Core-WinPE")?;
    writer
        .write_event(Event::Start(BytesStart::new("SetupUILanguage")))
        .map_err(xml_err)?;
    write_text_elem(writer, "UILanguage", &win.ui_language)?;
    writer
        .write_event(Event::End(BytesEnd::new("SetupUILanguage")))
        .map_err(xml_err)?;
    write_text_elem(writer, "InputLocale", &win.input_locale)?;
    write_text_elem(writer, "SystemLocale", &win.user_locale)?;
    write_text_elem(writer, "UILanguage", &win.ui_language)?;
    write_text_elem(writer, "UserLocale", &win.user_locale)?;
    end_component(writer)?;

    // 2. Microsoft-Windows-Setup (EULA, optional edition index, optional Win11 LabConfig bypasses)
    start_component(writer, "Microsoft-Windows-Setup")?;

    if let Some(index) = win.image_index {
        writer
            .write_event(Event::Start(BytesStart::new("ImageInstall")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::Start(BytesStart::new("OSImage")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::Start(BytesStart::new("InstallFrom")))
            .map_err(xml_err)?;

        let mut meta = BytesStart::new("MetaData");
        meta.push_attribute(("wcm:action", "add"));
        writer.write_event(Event::Start(meta)).map_err(xml_err)?;
        write_text_elem(writer, "Key", "/IMAGE/INDEX")?;
        write_text_elem(writer, "Value", &index.to_string())?;
        writer
            .write_event(Event::End(BytesEnd::new("MetaData")))
            .map_err(xml_err)?;

        writer
            .write_event(Event::End(BytesEnd::new("InstallFrom")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::End(BytesEnd::new("OSImage")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::End(BytesEnd::new("ImageInstall")))
            .map_err(xml_err)?;
    }

    writer
        .write_event(Event::Start(BytesStart::new("UserData")))
        .map_err(xml_err)?;
    write_text_elem(writer, "AcceptEula", "true")?;
    writer
        .write_event(Event::Start(BytesStart::new("ProductKey")))
        .map_err(xml_err)?;
    match win.generic_product_key.as_deref().map(str::trim) {
        Some(key) if !key.is_empty() => write_text_elem(writer, "Key", key)?,
        _ => writer
            .write_event(Event::Empty(BytesStart::new("Key")))
            .map_err(xml_err)?,
    }
    write_text_elem(writer, "WillShowUI", "OnError")?;
    writer
        .write_event(Event::End(BytesEnd::new("ProductKey")))
        .map_err(xml_err)?;
    writer
        .write_event(Event::End(BytesEnd::new("UserData")))
        .map_err(xml_err)?;

    // Optional Windows 11 hardware-requirement LabConfig bypasses
    if win.target_os == TargetOs::Windows11 {
        let mut cmds: Vec<(&str, &str)> = Vec::new();
        if win.bypass_tpm_check {
            cmds.push((
                "Bypass TPM 2.0 Check",
                r"reg.exe add HKLM\SYSTEM\Setup\LabConfig /v BypassTPMCheck /t REG_DWORD /d 1 /f",
            ));
        }
        if win.bypass_secure_boot_check {
            cmds.push((
                "Bypass Secure Boot Check",
                r"reg.exe add HKLM\SYSTEM\Setup\LabConfig /v BypassSecureBootCheck /t REG_DWORD /d 1 /f",
            ));
        }
        if win.bypass_ram_check {
            cmds.push((
                "Bypass RAM Check",
                r"reg.exe add HKLM\SYSTEM\Setup\LabConfig /v BypassRAMCheck /t REG_DWORD /d 1 /f",
            ));
        }
        if win.bypass_cpu_check {
            cmds.push((
                "Bypass CPU Check",
                r"reg.exe add HKLM\SYSTEM\Setup\LabConfig /v BypassCPUCheck /t REG_DWORD /d 1 /f",
            ));
        }

        if !cmds.is_empty() {
            writer
                .write_event(Event::Start(BytesStart::new("RunSynchronous")))
                .map_err(xml_err)?;
            for (idx, (desc, path)) in cmds.iter().enumerate() {
                write_run_sync_cmd(writer, idx + 1, desc, path)?;
            }
            writer
                .write_event(Event::End(BytesEnd::new("RunSynchronous")))
                .map_err(xml_err)?;
        }
    }

    end_component(writer)?;
    end_settings(writer)?;
    Ok(())
}

fn write_specialize_pass(writer: &mut Writer<Cursor<Vec<u8>>>, config: &SetupConfig) -> Result<()> {
    let win = &config.windows;
    start_settings(writer, "specialize")?;

    // 1. Computer name & timezone
    start_component(writer, "Microsoft-Windows-Shell-Setup")?;
    write_text_elem(writer, "ComputerName", win.computer_name.trim())?;
    write_text_elem(writer, "TimeZone", &win.timezone)?;
    end_component(writer)?;

    // 2. Stage & run bootstick-agent.exe in SYSTEM context (works even with UEFI OEM product keys!)
    start_component(writer, "Microsoft-Windows-Deployment")?;
    writer
        .write_event(Event::Start(BytesStart::new("RunSynchronous")))
        .map_err(xml_err)?;

    let mut order = 1usize;

    // Prevent 42-day Windows password expiration on local accounts created via unattend
    if matches!(win.account_mode, AccountMode::LocalAccount { .. }) {
        write_run_sync_cmd(
            writer,
            order,
            "Prevent local account password expiration (42-day Windows default)",
            "net.exe accounts /maxpwage:UNLIMITED",
        )?;
        order += 1;
    }

    // Match THIS exact USB stick via its unique build_id marker and invoke \bootstick\stage.cmd,
    // which copies the bootstick folder to C:\ProgramData\Bootstick and runs the specialize agent.
    // Keeping the staging logic in stage.cmd keeps <Path> well under SMI's 259-char hard limit!
    let build_id = if config.build_id.trim().is_empty() {
        "default"
    } else {
        config.build_id.trim()
    };
    let marker = format!("build-{build_id}.marker");
    let stage_and_run_cmd = format!(
        r#"cmd.exe /c for %d in (D E F G H I J K L M N O P Q R S T U V W X Y Z) do if exist %d:\bootstick\{marker} %d:\bootstick\stage.cmd %d"#
    );

    write_run_sync_cmd(
        writer,
        order,
        "Stage Bootstick files to C: and run Post-Install Agent (specialize phase)",
        &stage_and_run_cmd,
    )?;

    writer
        .write_event(Event::End(BytesEnd::new("RunSynchronous")))
        .map_err(xml_err)?;
    end_component(writer)?;

    // 3. Official documented unattend components to prevent automatic BitLocker device encryption.
    //    Both SecureStartup-FilterDriver and EnhancedStorage-Adm are valid in `specialize`
    //    (EnhancedStorage-Adm is specialize-only in Microsoft's SMI schema).
    if config.enabled_tweak_ids.contains("disable-bitlocker-auto") {
        start_component(writer, "Microsoft-Windows-SecureStartup-FilterDriver")?;
        write_text_elem(writer, "PreventDeviceEncryption", "true")?;
        end_component(writer)?;

        start_component(writer, "Microsoft-Windows-EnhancedStorage-Adm")?;
        write_text_elem(writer, "TCGSecurityActivationDisabled", "1")?;
        end_component(writer)?;
    }

    end_settings(writer)?;
    Ok(())
}

fn write_oobe_system_pass(writer: &mut Writer<Cursor<Vec<u8>>>, config: &SetupConfig) -> Result<()> {
    let win = &config.windows;
    start_settings(writer, "oobeSystem")?;

    // 1. International Core (UI language + separate regional UserLocale!)
    start_component(writer, "Microsoft-Windows-International-Core")?;
    write_text_elem(writer, "InputLocale", &win.input_locale)?;
    write_text_elem(writer, "SystemLocale", &win.user_locale)?;
    write_text_elem(writer, "UILanguage", &win.ui_language)?;
    write_text_elem(writer, "UserLocale", &win.user_locale)?;
    end_component(writer)?;

    // 2. Shell Setup (OOBE, Account Mode, FirstLogonCommands)
    start_component(writer, "Microsoft-Windows-Shell-Setup")?;

    let is_local = matches!(win.account_mode, AccountMode::LocalAccount { .. });

    // <OOBE>
    writer
        .write_event(Event::Start(BytesStart::new("OOBE")))
        .map_err(xml_err)?;
    write_text_elem(writer, "HideEULAPage", "true")?;
    write_text_elem(writer, "HideOEMRegistrationScreen", "true")?;
    write_text_elem(
        writer,
        "HideOnlineAccountScreens",
        if is_local { "true" } else { "false" },
    )?;
    // Never hide wireless setup in Microsoft Account mode since MSA requires internet.
    let hide_wifi = is_local && win.hide_wireless_setup;
    write_text_elem(
        writer,
        "HideWirelessSetupInOOBE",
        if hide_wifi { "true" } else { "false" },
    )?;
    // Any ProtectYourPC value hides the OOBE privacy page ("1" would even enable ALL telemetry).
    // Only emit it when the user explicitly wants the questions skipped (3 = most private).
    if win.skip_privacy_questions {
        write_text_elem(writer, "ProtectYourPC", "3")?;
    }
    writer
        .write_event(Event::End(BytesEnd::new("OOBE")))
        .map_err(xml_err)?;

    if let AccountMode::LocalAccount {
        username,
        display_name,
        password,
        require_password_change_at_next_login,
    } = &win.account_mode
    {
        let clean_user = username.trim();
        let clean_display = if display_name.trim().is_empty() {
            clean_user
        } else {
            display_name.trim()
        };
        // Never write a plaintext password onto the stick when the user chose "set at next login".
        let effective_password = if *require_password_change_at_next_login {
            ""
        } else {
            password.as_str()
        };

        // <UserAccounts><LocalAccounts><LocalAccount>
        writer
            .write_event(Event::Start(BytesStart::new("UserAccounts")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::Start(BytesStart::new("LocalAccounts")))
            .map_err(xml_err)?;

        let mut acc = BytesStart::new("LocalAccount");
        acc.push_attribute(("wcm:action", "add"));
        writer.write_event(Event::Start(acc)).map_err(xml_err)?;

        writer
            .write_event(Event::Start(BytesStart::new("Password")))
            .map_err(xml_err)?;
        write_text_elem(writer, "Value", effective_password)?;
        write_text_elem(writer, "PlainText", "true")?;
        writer
            .write_event(Event::End(BytesEnd::new("Password")))
            .map_err(xml_err)?;

        write_text_elem(writer, "Description", "Local administrator account (Bootstick)")?;
        write_text_elem(writer, "DisplayName", clean_display)?;
        write_text_elem(writer, "Group", "Administrators")?;
        write_text_elem(writer, "Name", clean_user)?;

        writer
            .write_event(Event::End(BytesEnd::new("LocalAccount")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::End(BytesEnd::new("LocalAccounts")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::End(BytesEnd::new("UserAccounts")))
            .map_err(xml_err)?;

        // <AutoLogon> (once, so FirstLogonCommands immediately hands off to bootstick-agent)
        writer
            .write_event(Event::Start(BytesStart::new("AutoLogon")))
            .map_err(xml_err)?;
        writer
            .write_event(Event::Start(BytesStart::new("Password")))
            .map_err(xml_err)?;
        write_text_elem(writer, "Value", effective_password)?;
        write_text_elem(writer, "PlainText", "true")?;
        writer
            .write_event(Event::End(BytesEnd::new("Password")))
            .map_err(xml_err)?;
        write_text_elem(writer, "Enabled", "true")?;
        write_text_elem(writer, "LogonCount", "1")?;
        write_text_elem(writer, "Username", clean_user)?;
        writer
            .write_event(Event::End(BytesEnd::new("AutoLogon")))
            .map_err(xml_err)?;

        // <FirstLogonCommands>
        writer
            .write_event(Event::Start(BytesStart::new("FirstLogonCommands")))
            .map_err(xml_err)?;

        let mut cmd = BytesStart::new("SynchronousCommand");
        cmd.push_attribute(("wcm:action", "add"));
        writer.write_event(Event::Start(cmd)).map_err(xml_err)?;
        write_text_elem(writer, "Order", "1")?;
        let first_logon_cmd = r"C:\ProgramData\Bootstick\bootstick-agent.exe --phase first-logon";
        ensure_command_length(
            "FirstLogonCommands/CommandLine",
            first_logon_cmd,
            MAX_FIRST_LOGON_COMMAND_CHARS,
        )?;
        write_text_elem(writer, "CommandLine", first_logon_cmd)?;
        write_text_elem(
            writer,
            "Description",
            "Start Bootstick Automated Setup",
        )?;
        writer
            .write_event(Event::End(BytesEnd::new("SynchronousCommand")))
            .map_err(xml_err)?;

        writer
            .write_event(Event::End(BytesEnd::new("FirstLogonCommands")))
            .map_err(xml_err)?;
    }

    end_component(writer)?;

    end_settings(writer)?;
    Ok(())
}

fn start_settings(writer: &mut Writer<Cursor<Vec<u8>>>, pass: &str) -> Result<()> {
    let mut elem = BytesStart::new("settings");
    elem.push_attribute(("pass", pass));
    writer.write_event(Event::Start(elem)).map_err(xml_err)?;
    Ok(())
}

fn end_settings(writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<()> {
    writer
        .write_event(Event::End(BytesEnd::new("settings")))
        .map_err(xml_err)?;
    Ok(())
}

fn start_component(writer: &mut Writer<Cursor<Vec<u8>>>, name: &str) -> Result<()> {
    let mut elem = BytesStart::new("component");
    elem.push_attribute(("name", name));
    elem.push_attribute(("processorArchitecture", "amd64"));
    elem.push_attribute(("publicKeyToken", MS_PUBLIC_KEY_TOKEN));
    elem.push_attribute(("language", "neutral"));
    elem.push_attribute(("versionScope", "nonSxS"));
    elem.push_attribute(("xmlns:wcm", WCM_NS));
    elem.push_attribute(("xmlns:xsi", XSI_NS));
    writer.write_event(Event::Start(elem)).map_err(xml_err)?;
    Ok(())
}

fn end_component(writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<()> {
    writer
        .write_event(Event::End(BytesEnd::new("component")))
        .map_err(xml_err)?;
    Ok(())
}

fn ensure_command_length(field: &str, value: &str, max_chars: usize) -> Result<()> {
    let len = value.chars().count();
    if len > max_chars {
        return Err(BootstickError::Validation(format!(
            "Unattend {field} exceeds Windows SMI limit of {max_chars} chars ({len} chars): {value}"
        )));
    }
    Ok(())
}

fn write_run_sync_cmd(
    writer: &mut Writer<Cursor<Vec<u8>>>,
    order: usize,
    description: &str,
    path: &str,
) -> Result<()> {
    ensure_command_length("RunSynchronousCommand/Path", path, MAX_RUN_SYNC_PATH_CHARS)?;
    let mut elem = BytesStart::new("RunSynchronousCommand");
    elem.push_attribute(("wcm:action", "add"));
    writer.write_event(Event::Start(elem)).map_err(xml_err)?;
    write_text_elem(writer, "Order", &order.to_string())?;
    write_text_elem(writer, "Description", description)?;
    write_text_elem(writer, "Path", path)?;
    writer
        .write_event(Event::End(BytesEnd::new("RunSynchronousCommand")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_text_elem(writer: &mut Writer<Cursor<Vec<u8>>>, tag: &str, text: &str) -> Result<()> {
    writer
        .write_event(Event::Start(BytesStart::new(tag)))
        .map_err(xml_err)?;
    writer
        .write_event(Event::Text(BytesText::new(text)))
        .map_err(xml_err)?;
    writer
        .write_event(Event::End(BytesEnd::new(tag)))
        .map_err(xml_err)?;
    Ok(())
}

fn validate_xml_well_formed(xml: &str) -> Result<()> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(BootstickError::Xml(format!("Invalid XML: {e}"))),
        }
        buf.clear();
    }
    Ok(())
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
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.bypass_tpm_check = true;
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max Mustermann".into(),
            password: "Secret&<123>".into(),
            require_password_change_at_next_login: false,
        };

        let xml = generate_autounattend_xml(&cfg).expect("XML generation must succeed");
        assert!(xml.contains("BypassTPMCheck"));
        assert!(xml.contains("<HideOnlineAccountScreens>true</HideOnlineAccountScreens>"));
        assert!(xml.contains("<Name>Max</Name>"));
        assert!(xml.contains("Secret&amp;&lt;123&gt;")); // properly XML-escaped!
        assert!(xml.contains(r"stage.cmd %d"));
        assert!(STAGE_SPECIALIZE_CMD.contains("bootstick-agent.exe --phase specialize"));
        assert!(xml.contains("bootstick-agent.exe --phase first-logon"));
        assert!(xml.contains("net.exe accounts /maxpwage:UNLIMITED"));
        assert!(xml.contains(".marker"));
        assert!(!xml.contains("BypassNRO"));
    }

    #[test]
    fn all_unattend_commands_stay_within_windows_smi_limits_and_reject_oversized_build_id() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.build_id = crate::model::config::generate_build_id();
        cfg.windows.bypass_tpm_check = true;
        cfg.windows.bypass_secure_boot_check = true;
        cfg.windows.bypass_ram_check = true;
        cfg.windows.bypass_cpu_check = true;

        let xml = generate_autounattend_xml(&cfg).expect("XML with realistic build_id must pass");

        let mut reader = quick_xml::Reader::from_str(&xml);
        let mut buf = Vec::new();
        let mut active_tag: Option<String> = None;
        let mut checked_paths = 0usize;
        let mut checked_cmds = 0usize;
        loop {
            match reader.read_event_into(&mut buf).unwrap() {
                Event::Start(e) => {
                    let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    if name == "Path" || name == "CommandLine" {
                        active_tag = Some(name);
                    }
                }
                Event::Text(t) => {
                    if let Some(ref tag) = active_tag {
                        let text = t.unescape().unwrap();
                        let limit = if tag == "Path" {
                            checked_paths += 1;
                            MAX_RUN_SYNC_PATH_CHARS
                        } else {
                            checked_cmds += 1;
                            MAX_FIRST_LOGON_COMMAND_CHARS
                        };
                        assert!(
                            text.chars().count() <= limit,
                            "{tag} exceeded {limit} chars ({}): {text}",
                            text.chars().count()
                        );
                    }
                }
                Event::End(_) => active_tag = None,
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        assert!(checked_paths >= 6, "expected >= 6 <Path> tags, got {checked_paths}");
        assert_eq!(checked_cmds, 1, "expected 1 <CommandLine> tag");

        // An artificially huge build_id that pushes <Path> past 259 chars must fail with Validation.
        cfg.build_id = "x".repeat(200);
        let err = generate_autounattend_xml(&cfg).expect_err("oversized <Path> must be rejected");
        assert!(matches!(err, BootstickError::Validation(_)), "got {err:?}");
    }

    #[test]
    fn separates_swiss_user_locale_and_emits_generic_pro_key() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.ui_language = "de-DE".into();
        cfg.windows.user_locale = "de-CH".into();
        cfg.windows.input_locale = "0807:00000807".into();
        cfg.windows.generic_product_key =
            crate::model::windows::generic_key_for_edition_id("Professional")
                .map(String::from);

        let xml = generate_autounattend_xml(&cfg).expect("XML should generate");
        assert!(xml.contains("<UILanguage>de-DE</UILanguage>"));
        assert!(xml.contains("<UserLocale>de-CH</UserLocale>"));
        assert!(xml.contains("<InputLocale>0807:00000807</InputLocale>"));
        assert!(xml.contains("VK7JG-NPHTM-C97JM-9MPGT-3V66T"));
    }

    #[test]
    fn generates_valid_win10_microsoft_account_xml() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows10);
        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        cfg.windows.bypass_tpm_check = true; // Must NOT emit LabConfig for Win10!

        let xml = generate_autounattend_xml(&cfg).expect("XML generation must succeed");
        assert!(!xml.contains("LabConfig"));
        assert!(xml.contains("<HideOnlineAccountScreens>false</HideOnlineAccountScreens>"));
        assert!(xml.contains("<HideWirelessSetupInOOBE>false</HideWirelessSetupInOOBE>"));
        assert!(!xml.contains("<LocalAccounts>"));
        assert!(!xml.contains("maxpwage:UNLIMITED"));
        assert!(xml.contains(r"stage.cmd %d"));
    }

    #[test]
    fn protect_your_pc_only_emitted_when_skipping_privacy_questions() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);

        cfg.windows.skip_privacy_questions = true;
        let xml = generate_autounattend_xml(&cfg).unwrap();
        assert!(xml.contains("<ProtectYourPC>3</ProtectYourPC>"));

        cfg.windows.skip_privacy_questions = false;
        let xml = generate_autounattend_xml(&cfg).unwrap();
        assert!(
            !xml.contains("ProtectYourPC"),
            "privacy page must stay visible (and telemetry must not default to 'all on')"
        );
    }

    #[test]
    fn rejects_identical_username_and_computername() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.computer_name = "TROGGI".into();
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "troggi".into(),
            display_name: "Troggi".into(),
            password: String::new(),
            require_password_change_at_next_login: false,
        };

        assert!(generate_autounattend_xml(&cfg).is_err());
    }

    #[test]
    fn require_password_change_never_writes_plaintext_password_to_xml() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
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
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        cfg.windows.generic_product_key = None;

        let xml = generate_autounattend_xml(&cfg).unwrap();
        assert!(xml.contains("<ProductKey>"));
        assert!(xml.contains("<Key/>"));
        assert!(xml.contains("<WillShowUI>OnError</WillShowUI>"));
    }

    #[test]
    fn bitlocker_specialize_components_follow_disable_bitlocker_tweak() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        assert!(cfg.enabled_tweak_ids.contains("disable-bitlocker-auto"));

        let xml_on = generate_autounattend_xml(&cfg).unwrap();
        // Must appear exactly once, and strictly inside <settings pass="specialize">
        // (EnhancedStorage-Adm is specialize-only in Microsoft's SMI schema).
        assert_eq!(
            xml_on
                .matches("Microsoft-Windows-SecureStartup-FilterDriver")
                .count(),
            1
        );
        assert_eq!(
            xml_on
                .matches("Microsoft-Windows-EnhancedStorage-Adm")
                .count(),
            1
        );
        let spec_start = xml_on
            .find(r#"<settings pass="specialize">"#)
            .expect("specialize pass must exist");
        let oobe_start = xml_on
            .find(r#"<settings pass="oobeSystem">"#)
            .expect("oobeSystem pass must exist");
        let in_spec = &xml_on[spec_start..oobe_start];
        assert!(in_spec.contains("Microsoft-Windows-SecureStartup-FilterDriver"));
        assert!(in_spec.contains("<PreventDeviceEncryption>true</PreventDeviceEncryption>"));
        assert!(in_spec.contains("Microsoft-Windows-EnhancedStorage-Adm"));
        assert!(in_spec.contains("<TCGSecurityActivationDisabled>1</TCGSecurityActivationDisabled>"));
        assert!(!xml_on[..spec_start].contains("Microsoft-Windows-SecureStartup-FilterDriver"));
        assert!(!xml_on[oobe_start..].contains("Microsoft-Windows-EnhancedStorage-Adm"));

        cfg.enabled_tweak_ids.remove("disable-bitlocker-auto");
        let xml_off = generate_autounattend_xml(&cfg).unwrap();
        assert!(!xml_off.contains("Microsoft-Windows-SecureStartup-FilterDriver"));
        assert!(!xml_off.contains("Microsoft-Windows-EnhancedStorage-Adm"));
    }
}
