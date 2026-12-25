//! Registry tweak application, Windows System Restore Point creation, and
//! verified PowerShell undo-script generation (`Undo_Bootstick_Tweaks.ps1`).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::{
    config::SetupConfig,
    tweaks::{RegistryHive, RegistryValueType, TweakAction, TweakCatalogItem},
};
use bootstick_core::system::registry::{read_reg_raw, write_reg_raw};
use bootstick_core::system::{hidden_command, ps, to_wide_z};

/// Error of [`apply_tweak`] for a value that Windows protects. Its "UCPD" driver locks a few settings
/// (for example the widgets) soon after the installation; only the user can change them then.
pub const LOCKED_BY_WINDOWS: &str = "Windows only lets you change this yourself.";

/// Applies all registry and power-scheme actions of a single catalog tweak.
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
            } => set_registry_value(*hive, path, name, *value_type, value)?,
            TweakAction::PowerScheme { guid } => {
                let out = hidden_command("powercfg.exe")
                    .args(["/setactive", guid])
                    .output()
                    .map_err(|e| format!("Failed to start powercfg: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "Power plan {guid} failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ));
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
/// `-ErrorAction Continue` on `Write-Error` ensures `$failed = $true` still executes under `'Stop'`.
const RESTORE_POINT_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'; $name = 'SystemRestorePointCreationFrequency'
$prev = (Get-ItemProperty -Path $key -Name $name -ErrorAction SilentlyContinue).$name; $failed = $false
try {
 if (-not (Test-Path -Path $key)) { New-Item -Path $key | Out-Null }
 Set-ItemProperty -Path $key -Name $name -Type DWord -Value 0
 Enable-ComputerRestore -Drive "$($Env:SystemDrive)\" -ErrorAction SilentlyContinue
 Checkpoint-Computer -Description 'Bootstick Maker Setup' -RestorePointType 'MODIFY_SETTINGS'
 Write-Output 'OK'
} catch { Write-Error $_.Exception.Message -ErrorAction Continue; $failed = $true } finally {
 if ($null -eq $prev) { Remove-ItemProperty -Path $key -Name $name -ErrorAction SilentlyContinue }
 else { Set-ItemProperty -Path $key -Name $name -Type DWord -Value $prev -ErrorAction SilentlyContinue }
}
if ($failed) { exit 1 }"#;

/// Creates a Windows System Restore Point before applying tweaks (non-fatal if disabled/unsupported).
pub fn create_restore_point(dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok("[Dry-Run] System Restore Point creation simulated.".into());
    }
    ps::run(RESTORE_POINT_SCRIPT, ps::NO_ENV)
        .map(|_| "Windows System Restore Point ('Bootstick Maker Setup') created.".into())
        .map_err(|e| format!("Could not create System Restore Point: {e}"))
}

/// File name of the generated undo script inside the agent's work folder.
pub const UNDO_SCRIPT_NAME: &str = "Undo_Bootstick_Tweaks.ps1";

/// Helper functions at the top of the undo script. Every revert is verified by reading the value
/// back, so protected keys or values Windows rewrites are reported instead of a blanket "Done".
const UNDO_HELPERS: &str = r#"$ErrorActionPreference = 'Continue'
$script:UndoFailed = New-Object System.Collections.Generic.List[string]
function Undo-RemoveValue([string]$p, [string]$n) {
 $k = Get-Item -LiteralPath $p -ErrorAction SilentlyContinue; if (-not $k -or $null -eq $k.GetValue($n, $null)) { return }
 try { Remove-ItemProperty -LiteralPath $p -Name $n -Force -ErrorAction Stop } catch {}
 $k = Get-Item -LiteralPath $p -ErrorAction SilentlyContinue; if ($k -and $null -ne $k.GetValue($n, $null)) { $script:UndoFailed.Add("$p\$n") }
}
function Undo-SetValue([string]$p, [string]$n, [string]$t, [string]$v) {
 if (-not (Test-Path -LiteralPath $p)) { return }
 try { Set-ItemProperty -LiteralPath $p -Name $n -Type $t -Value $v -Force -ErrorAction Stop } catch {}
 $k = Get-Item -LiteralPath $p -ErrorAction SilentlyContinue; $now = if ($k) { $k.GetValue($n, $null) } else { $null }
 if ($null -eq $now -or [string]$now -ne $v) { $script:UndoFailed.Add("$p\$n") }
}
function Undo-RemoveKey([string]$p) {
 if (-not (Test-Path -LiteralPath $p)) { return }
 try { Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction Stop } catch {}
 if (Test-Path -LiteralPath $p) { $script:UndoFailed.Add($p) }
}
"#;

/// Restarts Explorer without opening an extra File Explorer window and prints a verified summary;
/// exits with code 1 if any value could not be reverted.
const UNDO_FOOTER: &str = r#"Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2
for ($i = 0; $i -lt 72 -and -not (Get-Process -Name explorer -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 250 }
if (-not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
if ($script:UndoFailed.Count -eq 0) { Write-Host 'Done! All Bootstick Maker registry tweaks have been reverted.' -ForegroundColor Green }
else {
 Write-Host ("Done, but {0} value(s) could not be reverted (protected by Windows or rewritten by Windows):" -f $script:UndoFailed.Count) -ForegroundColor Yellow
 $script:UndoFailed | ForEach-Object { Write-Host "  $_" -ForegroundColor Yellow }; exit 1
}"#;

/// Generates a clean PowerShell undo script (`Undo_Bootstick_Tweaks.ps1`) that reverts all
/// enabled registry tweaks back to their original Windows defaults.
pub fn generate_undo_script(config: &SetupConfig, catalogs: &CatalogBundle) -> String {
    let mut ps = String::from("# Bootstick Maker - Undo Registry Tweaks\r\n# Run this script in PowerShell as Administrator to revert applied registry tweaks.\r\n\r\n");
    ps.push_str(&UNDO_HELPERS.replace('\n', "\r\n"));
    ps.push_str(
        "Write-Host 'Reverting Bootstick Maker registry tweaks...' -ForegroundColor Cyan\r\n\r\n",
    );
    let esc = |s: &str| s.replace('\'', "''");
    for tweak in catalogs
        .tweaks
        .iter()
        .filter(|t| !t.actions.is_empty() && config.enabled_tweak_ids.contains(&t.id))
    {
        let _ = write!(ps, "# Tweak: {}\r\n", tweak.name.replace(['\r', '\n'], " "));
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
                    let (full, ename) = (esc(&format!("{ps_hive}\\{path}")), esc(name));
                    let orig = original_value.as_deref().unwrap_or("<RemoveEntry>");
                    if orig == "<RemoveEntry>" {
                        if name.is_empty() {
                            // Classic context menu CLSID InprocServer32 key removal
                            let parent = path.strip_suffix("\\InprocServer32").unwrap_or(path);
                            let _ = write!(
                                ps,
                                "Undo-RemoveKey '{}'\r\n",
                                esc(&format!("{ps_hive}\\{parent}"))
                            );
                        } else {
                            let _ = write!(ps, "Undo-RemoveValue '{full}' '{ename}'\r\n");
                        }
                    } else {
                        let ty = match value_type {
                            RegistryValueType::Dword => "DWord",
                            RegistryValueType::String => "String",
                        };
                        let _ = write!(
                            ps,
                            "Undo-SetValue '{full}' '{ename}' '{ty}' '{}'\r\n",
                            esc(orig)
                        );
                    }
                }
                TweakAction::PowerScheme { .. } => {
                    // Balanced power plan default
                    ps.push_str("powercfg.exe /setactive 381b4222-f694-41f0-9685-ff5bb260df2e\r\n")
                }
            }
        }
        ps.push_str("\r\n");
    }
    ps.push_str(&UNDO_FOOTER.replace('\n', "\r\n"));
    ps
}

/// Puts single settings back to the Windows default (the same steps as the undo script).
pub fn turn_off_tweaks(
    ids: &BTreeSet<String>,
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    dry_run: bool,
) -> Result<(), String> {
    if dry_run {
        return Ok(());
    }
    let mut only = config.clone();
    only.enabled_tweak_ids = ids.iter().cloned().collect();
    ps::run(&generate_undo_script(&only, catalogs), ps::NO_ENV)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Writes `Undo_Bootstick_Tweaks.ps1` into `work_dir` when at least one enabled tweak can be undone.
/// Only returns `Some(path)` if the file was actually written (or in `dry_run`), since the report
/// and UI point users directly to this path.
pub fn write_undo_script(
    work_dir: &Path,
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    dry_run: bool,
) -> Option<PathBuf> {
    if !catalogs.has_undoable_tweaks(&config.enabled_tweak_ids) {
        return None;
    }
    let path = work_dir.join(UNDO_SCRIPT_NAME);
    if dry_run {
        return Some(path);
    }
    let _ = std::fs::create_dir_all(work_dir);
    std::fs::write(&path, generate_undo_script(config, catalogs).as_bytes())
        .ok()
        .map(|_| path)
}

/// Writes a DWORD or UTF-16LE `REG_SZ` value via [`write_reg_raw`], reporting the exact Win32
/// error code on failure.
fn set_registry_value(
    hive: RegistryHive,
    subkey: &str,
    name: &str,
    vt: RegistryValueType,
    val: &str,
) -> Result<(), String> {
    let root = match hive {
        RegistryHive::Hklm => HKEY_LOCAL_MACHINE,
        RegistryHive::Hkcu => HKEY_CURRENT_USER,
    };
    let (ty, bytes): (_, Vec<u8>) = match vt {
        RegistryValueType::Dword => (
            REG_DWORD,
            val.trim()
                .parse::<u32>()
                .map_err(|e| format!("Invalid DWORD value '{val}': {e}"))?
                .to_le_bytes()
                .to_vec(),
        ),
        RegistryValueType::String => (
            REG_SZ,
            to_wide_z(val)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        ),
    };
    // Nothing to do, and a protected value would refuse even the same content.
    if read_reg_raw(root, subkey, name).is_some_and(|(t, now)| t == ty && now == bytes) {
        return Ok(());
    }
    write_reg_raw(root, subkey, name, ty, &bytes).map_err(|code| {
        if code == ERROR_ACCESS_DENIED.0 {
            LOCKED_BY_WINDOWS.into()
        } else {
            format!(
                "Could not set registry value {hive:?}\\{subkey}\\{name} (Windows error {code})"
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_point_script_restores_the_frequency_setting() {
        for s in [
            "$prev = (Get-ItemProperty",
            "finally {",
            "Remove-ItemProperty -Path $key -Name $name",
            "if (-not (Test-Path -Path $key))",
            r#"-Drive "$($Env:SystemDrive)\""#,
            "Write-Error $_.Exception.Message -ErrorAction Continue",
        ] {
            assert!(RESTORE_POINT_SCRIPT.contains(s), "{s}");
        }
        // Must never recreate (and thereby wipe) an existing registry key
        assert!(!RESTORE_POINT_SCRIPT.contains("New-Item -Path $key -Force"));
    }

    #[test]
    fn generates_undo_script_for_enabled_tweaks() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let script = generate_undo_script(&cfg, &cat);
        // VM test findings: verified reverts instead of a blanket "Done", obsolete values removed
        for s in [
            "Undo Registry Tweaks",
            "DisableWpbtExecution",
            "HideFileExt",
            "AllowNewsAndInterests",
            "Start-Process explorer.exe",
            "Undo-RemoveValue 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection' 'AllowTelemetry'",
            "could not be reverted",
            "exit 1",
        ] {
            assert!(script.contains(s), "{s}");
        }
        for bad in [
            "TaskbarDa",
            "EnableFeeds",
            "CurrentVersion\\Policies\\DataCollection",
            "ConfigureChatAutoInstall",
            "SilentlyContinue'\r\n",
            "Remove-ItemProperty -LiteralPath 'HK",
        ] {
            assert!(!script.contains(bad), "unexpected {bad}");
        }
    }

    #[test]
    fn undo_script_path_only_reported_when_written() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let base = std::env::temp_dir().join(format!("bootstick_undo_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Writable folder -> script exists and its path is reported
        assert!(write_undo_script(&base, &cfg, &cat, false)
            .unwrap()
            .is_file());

        // Only tweaks without registry actions -> nothing to undo, so no script
        let mut only_setup = cfg.clone();
        only_setup.enabled_tweak_ids = ["disable-bitlocker-auto".to_string()].into();
        assert!(write_undo_script(&base, &only_setup, &cat, false).is_none());

        // "work_dir" is actually a file -> writing fails -> no path may be reported
        let blocker = base.join("not_a_dir");
        std::fs::write(&blocker, "x").unwrap();
        assert!(write_undo_script(&blocker, &cfg, &cat, false).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    /// Runs the real helper functions against a throw-away HKCU test key (never touches tweaks).
    #[test]
    fn undo_helpers_verify_reverts_and_report_failures() {
        let key = format!(
            r"HKCU:\Software\BootstickUndoHelperTest_{}",
            std::process::id()
        );
        let ps_test = format!(
            "{UNDO_HELPERS}\nNew-Item -Path '{key}\\Sub' -Force | Out-Null\n\
             New-ItemProperty -Path '{key}' -Name 'Gone' -Value 1 -PropertyType DWord -Force | Out-Null\n\
             New-ItemProperty -Path '{key}' -Name 'Back' -Value 0 -PropertyType DWord -Force | Out-Null\n\
             Undo-RemoveValue '{key}' 'Gone'; Undo-RemoveValue '{key}' 'NeverExisted'\n\
             Undo-SetValue '{key}' 'Back' 'DWord' '1'; Undo-SetValue '{key}' 'Broken' 'DWord' 'not-a-number'\n\
             Undo-RemoveKey '{key}\\Sub'; $k = Get-Item -LiteralPath '{key}'\n\
             Write-Output ('gone=' + ($null -eq $k.GetValue('Gone', $null)))\n\
             Write-Output ('back=' + $k.GetValue('Back', $null))\n\
             Write-Output ('sub=' + (Test-Path -LiteralPath '{key}\\Sub'))\n\
             Write-Output ('failed=' + ($script:UndoFailed -join ';'))\n\
             Remove-Item -LiteralPath '{key}' -Recurse -Force\n"
        );
        let text = String::from_utf8_lossy(
            &ps::command(&ps_test, ps::NO_ENV)
                .output()
                .expect("powershell")
                .stdout,
        )
        .into_owned();
        // Only the value that really could not be set is reported (missing values are no failure)
        for s in [
            "gone=True",
            "back=1",
            "sub=False",
            &format!(r"failed={key}\Broken"),
        ] {
            assert!(text.contains(s), "{text}");
        }
    }
}
