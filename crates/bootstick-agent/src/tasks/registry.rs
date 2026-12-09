use std::path::{Path, PathBuf};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::tweaks::{
    RegistryHive, RegistryValueType, TweakAction, TweakCatalogItem,
};
use bootstick_core::system::hidden_command;

pub fn apply_tweak(tweak: &TweakCatalogItem, dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok(format!(
            "[Dry-Run] Tweak '{}' ({} actions) simulated.",
            tweak.name,
            tweak.actions.len()
        ));
    }

    for action in &tweak.actions {
        match action {
            TweakAction::Registry {
                hive,
                path,
                name,
                value_type,
                value,
                ..
            } => {
                set_registry_value(*hive, path, name, *value_type, value)?;
            }
            TweakAction::PowerScheme { guid } => {
                let output = hidden_command("powercfg.exe")
                    .args(["/setactive", guid])
                    .output()
                    .map_err(|e| format!("Failed to start powercfg: {e}"))?;
                if !output.status.success() {
                    let err = String::from_utf8_lossy(&output.stderr);
                    return Err(format!("Power plan {guid} failed: {}", err.trim()));
                }
            }
        }
    }

    Ok(format!("'{}' applied successfully.", tweak.name))
}

/// Creates the restore point while temporarily lifting Windows' "one restore point per 24 h"
/// throttle (`SystemRestorePointCreationFrequency = 0`), then restores the user's previous value
/// (or removes it again) in `finally`, so the system setting is not changed permanently.
/// The key is only created if missing: `New-Item -Force` on an existing registry key would
/// replace it and wipe its other values.
/// System Protection stays enabled on purpose — disabling it again would delete the restore point.
const RESTORE_POINT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$name = 'SystemRestorePointCreationFrequency'
$prev = (Get-ItemProperty -Path $key -Name $name -ErrorAction SilentlyContinue).$name
$failed = $false
try {
    if (-not (Test-Path -Path $key)) { New-Item -Path $key | Out-Null }
    Set-ItemProperty -Path $key -Name $name -Type DWord -Value 0
    Enable-ComputerRestore -Drive $Env:SystemDrive -ErrorAction SilentlyContinue
    Checkpoint-Computer -Description 'Bootstick Maker Setup' -RestorePointType 'MODIFY_SETTINGS'
    Write-Output 'OK'
} catch {
    # -ErrorAction Continue: with 'Stop' Write-Error would rethrow and skip `$failed = $true`
    Write-Error $_.Exception.Message -ErrorAction Continue
    $failed = $true
} finally {
    if ($null -eq $prev) {
        Remove-ItemProperty -Path $key -Name $name -ErrorAction SilentlyContinue
    } else {
        Set-ItemProperty -Path $key -Name $name -Type DWord -Value $prev -ErrorAction SilentlyContinue
    }
}
if ($failed) { exit 1 }
"#;

/// Creates a Windows System Restore Point before applying tweaks (non-fatal if disabled/unsupported).
pub fn create_restore_point(dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok("[Dry-Run] System Restore Point creation simulated.".into());
    }

    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", RESTORE_POINT_SCRIPT])
        .output()
        .map_err(|e| format!("Failed to launch PowerShell for restore point: {e}"))?;

    if output.status.success() {
        Ok("Windows System Restore Point ('Bootstick Maker Setup') created.".into())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("Could not create System Restore Point: {err}"))
    }
}

/// Generates a clean PowerShell undo script (`Undo_Bootstick_Tweaks.ps1`) that reverts all
/// enabled registry tweaks back to their original Windows defaults.
pub fn generate_undo_script(config: &SetupConfig, catalogs: &CatalogBundle) -> String {
    let mut ps = String::new();
    ps.push_str("# Bootstick Maker — Undo Registry Tweaks\r\n");
    ps.push_str("# Run this script in PowerShell as Administrator to revert applied registry tweaks.\r\n\r\n");
    ps.push_str("$ErrorActionPreference = 'SilentlyContinue'\r\n");
    ps.push_str("Write-Host 'Reverting Bootstick Maker registry tweaks...' -ForegroundColor Cyan\r\n\r\n");

    for tweak in &catalogs.tweaks {
        if tweak.actions.is_empty()
            || !tweak.os.matches(config.windows.target_os)
            || !config.enabled_tweak_ids.contains(&tweak.id)
        {
            continue;
        }
        ps.push_str(&format!("# Tweak: {}\r\n", tweak.name));
        for action in &tweak.actions {
            match action {
                TweakAction::Registry {
                    hive,
                    path,
                    name,
                    value_type,
                    original_value,
                    ..
                } => {
                    let ps_hive = match hive {
                        RegistryHive::Hklm => "HKLM:",
                        RegistryHive::Hkcu => "HKCU:",
                    };
                    let full_path = format!("{ps_hive}\\{path}").replace('\'', "''");
                    let esc_name = name.replace('\'', "''");
                    let orig = original_value.as_deref().unwrap_or("<RemoveEntry>");

                    if orig == "<RemoveEntry>" {
                        if name.is_empty() {
                            // Classic context menu CLSID InprocServer32 key removal
                            let parent = path
                                .strip_suffix("\\InprocServer32")
                                .unwrap_or(path);
                            let full_parent = format!("{ps_hive}\\{parent}").replace('\'', "''");
                            ps.push_str(&format!(
                                "if (Test-Path -LiteralPath '{full_parent}') {{ Remove-Item -LiteralPath '{full_parent}' -Recurse -Force }}\r\n"
                            ));
                        } else {
                            ps.push_str(&format!(
                                "if (Test-Path -LiteralPath '{full_path}') {{ Remove-ItemProperty -LiteralPath '{full_path}' -Name '{esc_name}' -Force }}\r\n"
                            ));
                        }
                    } else {
                        let ps_type = match value_type {
                            RegistryValueType::Dword => "DWord",
                            RegistryValueType::String => "String",
                        };
                        let esc_val = orig.replace('\'', "''");
                        ps.push_str(&format!(
                            "if (Test-Path -LiteralPath '{full_path}') {{ Set-ItemProperty -LiteralPath '{full_path}' -Name '{esc_name}' -Type {ps_type} -Value '{esc_val}' -Force }}\r\n"
                        ));
                    }
                }
                TweakAction::PowerScheme { .. } => {
                    // Balanced power plan default
                    ps.push_str("powercfg.exe /setactive 381b4222-f694-41f0-9685-ff5bb260df2e\r\n");
                }
            }
        }
        ps.push_str("\r\n");
    }

    ps.push_str("Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue\r\n");
    ps.push_str("Start-Process explorer.exe\r\n");
    ps.push_str("Write-Host 'Done! All Bootstick Maker registry tweaks have been reverted.' -ForegroundColor Green\r\n");
    ps
}

pub fn write_undo_script(
    work_dir: &Path,
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    dry_run: bool,
) -> Option<PathBuf> {
    if config.enabled_tweak_ids.is_empty() {
        return None;
    }
    let content = generate_undo_script(config, catalogs);
    let path = work_dir.join("Undo_Bootstick_Tweaks.ps1");
    if dry_run {
        return Some(path);
    }
    let _ = std::fs::create_dir_all(work_dir);
    // Only report the path if the script really exists (the report and UI point users to it)
    std::fs::write(&path, content.as_bytes()).ok().map(|_| path)
}

#[cfg(windows)]
fn set_registry_value(
    hive: RegistryHive,
    subkey: &str,
    value_name: &str,
    value_type: RegistryValueType,
    value: &str,
) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let root = match hive {
        RegistryHive::Hklm => HKEY_LOCAL_MACHINE,
        RegistryHive::Hkcu => HKEY_CURRENT_USER,
    };

    let mut subkey_w: Vec<u16> = subkey.encode_utf16().collect();
    subkey_w.push(0);

    let mut name_w: Vec<u16> = value_name.encode_utf16().collect();
    name_w.push(0);

    unsafe {
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        );

        if status.is_err() {
            return Err(format!(
                "Could not open/create registry key: {:?}\\{} ({:?})",
                hive, subkey, status
            ));
        }

        let set_status = match value_type {
            RegistryValueType::Dword => {
                let num: u32 = value
                    .trim()
                    .parse()
                    .map_err(|e| format!("Invalid DWORD value '{value}': {e}"))?;
                let bytes = num.to_le_bytes();
                RegSetValueExW(
                    hkey,
                    PCWSTR(name_w.as_ptr()),
                    0,
                    REG_DWORD,
                    Some(&bytes),
                )
            }
            RegistryValueType::String => {
                let mut val_w: Vec<u16> = value.encode_utf16().collect();
                val_w.push(0);
                let byte_slice = std::slice::from_raw_parts(
                    val_w.as_ptr() as *const u8,
                    val_w.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(
                    hkey,
                    PCWSTR(name_w.as_ptr()),
                    0,
                    REG_SZ,
                    Some(byte_slice),
                )
            }
        };

        let _ = RegCloseKey(hkey);

        if set_status.is_err() {
            return Err(format!(
                "Could not set registry value: {:?}\\{}\\{} ({:?})",
                hive, subkey, value_name, set_status
            ));
        }
    }

    Ok(())
}

#[cfg(not(windows))]
fn set_registry_value(
    _hive: RegistryHive,
    _subkey: &str,
    _value_name: &str,
    _value_type: RegistryValueType,
    _value: &str,
) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bootstick_core::model::os::TargetOs;

    #[test]
    fn undo_script_path_only_reported_when_written() {
        let catalogs = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        let base = std::env::temp_dir().join(format!("bootstick_undo_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Writable folder -> script exists and its path is reported
        let written = write_undo_script(&base, &cfg, &catalogs, false).unwrap();
        assert!(written.is_file());

        // "work_dir" is actually a file -> writing fails -> no path may be reported
        let blocker = base.join("not_a_dir");
        std::fs::write(&blocker, "x").unwrap();
        assert!(write_undo_script(&blocker, &cfg, &catalogs, false).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn restore_point_script_restores_the_frequency_setting() {
        let s = RESTORE_POINT_SCRIPT;
        assert!(s.contains("$prev = (Get-ItemProperty"));
        assert!(s.contains("finally {"));
        assert!(s.contains("Remove-ItemProperty -Path $key -Name $name"));
        // Must never recreate (and thereby wipe) an existing registry key
        assert!(!s.contains("New-Item -Path $key -Force"));
        assert!(s.contains("if (-not (Test-Path -Path $key))"));
        assert!(s.contains("Write-Error $_.Exception.Message -ErrorAction Continue"));
    }

    #[test]
    fn generates_undo_script_for_enabled_tweaks() {
        let catalogs = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
        let script = generate_undo_script(&cfg, &catalogs);
        assert!(script.contains("Undo Registry Tweaks"));
        assert!(script.contains("DisableWpbtExecution"));
        assert!(script.contains("HideFileExt"));
        assert!(script.contains("AllowNewsAndInterests"));
        assert!(!script.contains("TaskbarDa"));
        assert!(script.contains("Start-Process explorer.exe"));
    }
}
