//! Safe batch removal of provisioned and per-user Windows AppX bloatware packages,
//! plus dedicated OneDrive uninstallation.

use std::path::Path;
use std::time::Duration;

use bootstick_core::catalog::{is_safe_bloatware_pattern, PROTECTED_APPX_PREFIXES};
use bootstick_core::model::tweaks::BloatwareCatalogItem;
use bootstick_core::system::{hidden_command, ps, run_with_timeout};

/// Upper bound for `OneDriveSetup.exe /uninstall` so a stuck uninstaller cannot block setup.
const ONEDRIVE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Removes all provisioned (`BOOTSTICK_PROVISIONED=1`) or current-user (`BOOTSTICK_PROVISIONED=0`)
/// AppX packages matching any `;`-delimited pattern in `$env:BOOTSTICK_PATTERNS` while filtering
/// EVERY matched real package name against `$env:BOOTSTICK_PROTECTED`.
///
/// Prints `FAILED|<package>|<message>` for every package that is still there after its removal
/// failed. Exits non-zero only if the installed packages could not be listed at all.
const REMOVE_APPX_BATCH_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\n\
$patterns = $env:BOOTSTICK_PATTERNS -split ';' | Where-Object { $_ }\n\
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }\n\
function Test-Bloat([string]$n) { ($patterns | Where-Object { $n -like \"*$_*\" }) -and -not ($protected | Where-Object { $n -like \"*$_*\" }) }\n\
function Write-Failure([string]$n, $e) { Write-Output \"FAILED|$n|$((\"$($e.Exception.Message)\" -replace '\\s+', ' ').Trim())\" }\n\
if ($env:BOOTSTICK_PROVISIONED -eq '1') {\n\
  foreach ($p in @(Get-AppxProvisionedPackage -Online | Where-Object { Test-Bloat $_.DisplayName })) {\n\
    try { Remove-AppxProvisionedPackage -Online -PackageName $p.PackageName -ErrorAction Stop | Out-Null }\n\
    catch { $e = $_; if (Get-AppxProvisionedPackage -Online | Where-Object { $_.PackageName -eq $p.PackageName }) { Write-Failure $p.DisplayName $e } }\n\
  }\n\
} else {\n\
  foreach ($p in @(Get-AppxPackage | Where-Object { (Test-Bloat $_.Name) -and -not $_.NonRemovable })) {\n\
    try { Remove-AppxPackage -Package $p.PackageFullName -ErrorAction Stop }\n\
    catch { $e = $_; if (Get-AppxPackage | Where-Object { $_.PackageFullName -eq $p.PackageFullName }) { Write-Failure $p.Name $e } }\n\
  }\n\
}\n\
exit 0";

/// Removes all selected provisioned AppX packages during `specialize` in **one single PowerShell
/// call** (saving repeated PowerShell startup overhead while still validating every pattern and
/// checking every matched real package name against `PROTECTED_APPX_PREFIXES`).
pub fn remove_provisioned_bloatware_batch(
    items: &[&BloatwareCatalogItem],
    dry_run: bool,
) -> Vec<(String, Result<String, String>)> {
    remove_batch(items, true, dry_run)
}

/// Removes all selected user-level AppX packages in **one single PowerShell call** (plus OneDrive
/// via `OneDriveSetup.exe /uninstall` when selected).
pub fn remove_user_bloatware_batch(
    items: &[&BloatwareCatalogItem],
    dry_run: bool,
) -> Vec<(String, Result<String, String>)> {
    remove_batch(items, false, dry_run)
}

fn remove_batch(
    items: &[&BloatwareCatalogItem],
    provisioned: bool,
    dry_run: bool,
) -> Vec<(String, Result<String, String>)> {
    let (mut results, mut valid) = (Vec::new(), Vec::new());
    for &item in items {
        if item.package_pattern == "__SPECIAL_ONEDRIVE__" {
            let res = if provisioned {
                Ok("OneDrive will be handled during user sign-in.".into())
            } else {
                uninstall_onedrive(dry_run)
            };
            results.push((item.id.clone(), res));
            continue;
        }
        match item.patterns().try_for_each(check_removable_pattern) {
            Ok(()) => valid.push(item),
            Err(e) => results.push((item.id.clone(), Err(e))),
        }
    }
    if valid.is_empty() {
        return results;
    }
    if dry_run {
        let kind = if provisioned {
            "Provisioned package"
        } else {
            "User AppX"
        };
        results.extend(valid.into_iter().map(|i| {
            (
                i.id.clone(),
                Ok(format!("[Dry-Run] {kind} '{}' removed.", i.package_pattern)),
            )
        }));
        return results;
    }

    let patterns: Vec<&str> = valid.iter().flat_map(|i| i.patterns()).collect();
    let suf = if provisioned { " (Provisioned)" } else { "" };
    match batch_removal_command(provisioned, &patterns).output() {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            results.extend(valid.into_iter().map(|i| {
                (
                    i.id.clone(),
                    match removal_failure(i, &stdout) {
                        Some(why) => Err(format!("Failed to remove '{}'{suf}: {why}", i.name)),
                        None if provisioned => {
                            Ok(format!("Provisioned package '{}' cleaned up.", i.name))
                        }
                        None => Ok(format!("'{}' removed (if present).", i.name)),
                    },
                )
            }));
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            results.extend(valid.into_iter().map(|i| {
                (
                    i.id.clone(),
                    Err(format!("Failed to remove '{}'{suf}: {err}", i.name)),
                )
            }));
        }
        Err(e) => results.extend(valid.into_iter().map(|i| {
            (
                i.id.clone(),
                Err(format!("Failed to start PowerShell: {e}")),
            )
        })),
    }
    results
}

/// Finds the first `FAILED|<package>|<message>` line of [`REMOVE_APPX_BATCH_SCRIPT`] that belongs
/// to `item`, using the same case-insensitive "contains" match as the script.
fn removal_failure(item: &BloatwareCatalogItem, stdout: &str) -> Option<String> {
    stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("FAILED|")?.split_once('|'))
        .find(|(pkg, _)| {
            let pkg = pkg.to_lowercase();
            item.patterns().any(|p| pkg.contains(&p.to_lowercase()))
        })
        .map(|(pkg, msg)| format!("{pkg}: {msg}"))
}

fn uninstall_onedrive(dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok("[Dry-Run] OneDrive uninstall simulated.".into());
    }
    let _ = hidden_command("taskkill.exe")
        .args(["/F", "/IM", "OneDrive.exe"])
        .output();
    let mut ran = false;
    for path in [
        r"C:\Windows\System32\OneDriveSetup.exe",
        r"C:\Windows\SysWOW64\OneDriveSetup.exe",
    ] {
        if Path::new(path).is_file() {
            let mut cmd = hidden_command(path);
            cmd.arg("/uninstall");
            let out = run_with_timeout(cmd, ONEDRIVE_TIMEOUT, None);
            if out.timed_out {
                return Err("OneDrive uninstall timed out after 5 minutes.".into());
            }
            if out.exit_code.is_none() {
                return Err(format!(
                    "Failed to run OneDriveSetup.exe: {}",
                    out.combined_output()
                ));
            }
            ran = true;
            break;
        }
    }
    // Remove OneDrive autostart from current user.
    let _ = hidden_command("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "OneDriveSetup",
            "/f",
        ])
        .output();
    Ok(if ran {
        "Microsoft OneDrive uninstalled."
    } else {
        "OneDriveSetup was not present (already removed)."
    }
    .into())
}

/// Rejects delimiter/wildcard injection, overly broad patterns, and protected Windows components
/// via [`is_safe_bloatware_pattern`].
fn check_removable_pattern(p: &str) -> Result<(), String> {
    if p.trim() == "__SPECIAL_ONEDRIVE__" || !is_safe_bloatware_pattern(p) {
        return Err(format!(
            "Safety guard active: package pattern '{p}' is unsafe or protected and was skipped."
        ));
    }
    Ok(())
}

/// Passes patterns and the protected list as environment variables to avoid PowerShell quoting or
/// command-injection issues.
fn batch_removal_command(provisioned: bool, patterns: &[&str]) -> std::process::Command {
    removal_script_command(REMOVE_APPX_BATCH_SCRIPT, provisioned, patterns)
}

fn removal_script_command(
    script: &str,
    provisioned: bool,
    patterns: &[&str],
) -> std::process::Command {
    let (p, prot) = (patterns.join(";"), PROTECTED_APPX_PREFIXES.join(";"));
    ps::command(
        script,
        &[
            ("BOOTSTICK_PROVISIONED", if provisioned { "1" } else { "0" }),
            ("BOOTSTICK_PATTERNS", p.as_str()),
            ("BOOTSTICK_PROTECTED", prot.as_str()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, pattern: &str, extra: &[&str]) -> BloatwareCatalogItem {
        BloatwareCatalogItem {
            id: id.into(),
            name: id.into(),
            package_pattern: pattern.into(),
            extra_patterns: extra.iter().map(|s| s.to_string()).collect(),
            description: String::new(),
            default_remove: true,
        }
    }

    /// Runs the real script against mock cmdlets (functions shadow cmdlets, so no real package is
    /// touched). `Bad.*` packages cannot be removed, `Gone.*` fail but have disappeared anyway.
    fn run_mocked(provisioned: bool, patterns: &[&str], setup: &str) -> std::process::Output {
        let mock = r#"
$script:pkgs = 'Good.App','Bad.App','Gone.App','Bad.System','Microsoft.WindowsStore.Good.App' | ForEach-Object {
  [pscustomobject]@{ Name=$_; DisplayName=$_; PackageFullName="${_}_1"; PackageName="${_}_1"; NonRemovable=($_ -eq 'Bad.System') } }
function Get-AppxPackage { $script:pkgs }
function Get-AppxProvisionedPackage([switch]$Online) { $script:pkgs }
function Invoke-MockRemove([string]$Id) {
  [Console]::WriteLine("REMOVE $Id")
  if ($Id -notlike 'Bad.*') { $script:pkgs = @($script:pkgs | Where-Object { $_.PackageName -ne $Id }) }
  if ($Id -notlike 'Good.*') { Write-Error "Removal of $Id`nwas denied" }
}
function Remove-AppxPackage { [CmdletBinding()] param([string]$Package) Invoke-MockRemove $Package }
function Remove-AppxProvisionedPackage { [CmdletBinding()] param([switch]$Online, [string]$PackageName) Invoke-MockRemove $PackageName }
"#;
        let script = format!("{mock}\n{setup}\n{REMOVE_APPX_BATCH_SCRIPT}");
        removal_script_command(&script, provisioned, patterns)
            .output()
            .unwrap()
    }

    #[test]
    fn failed_removals_are_reported_for_the_affected_item_only() {
        let (good, bad, gone) = (
            item("good", "Good.App", &[]),
            item("bad", "Other.Name", &["bad.app"]),
            item("gone", "Gone.App", &[]),
        );
        for provisioned in [true, false] {
            let out = run_mocked(
                provisioned,
                &["Good.App", "Other.Name", "bad.app", "Gone.App"],
                "",
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{out:?}");
            for id in ["Good.App_1", "Bad.App_1", "Gone.App_1"] {
                assert!(stdout.contains(&format!("REMOVE {id}")), "{stdout}");
            }
            // Protected real names stay untouched even though the pattern matches them.
            assert!(!stdout.contains("REMOVE Microsoft.WindowsStore"));
            assert_eq!(removal_failure(&good, &stdout), None);
            assert_eq!(removal_failure(&gone, &stdout), None);
            assert_eq!(
                removal_failure(&bad, &stdout).as_deref(),
                Some("Bad.App: Removal of Bad.App_1 was denied")
            );
        }
    }

    #[test]
    fn windows_components_are_skipped_and_listing_errors_are_not_hidden() {
        // Packages Windows marks as non-removable are never attempted (they would always fail).
        let out = run_mocked(false, &["Bad.System"], "");
        assert!(out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("Bad.System"));

        for provisioned in [true, false] {
            let out = run_mocked(
                provisioned,
                &["Good.App"],
                "function Get-AppxPackage { Write-Error 'no access' }; function Get-AppxProvisionedPackage { Write-Error 'no access' }",
            );
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("no access"));
        }
    }

    #[test]
    fn overly_broad_or_protected_patterns_are_rejected() {
        for bad in [
            "",
            "   ",
            "*",
            "**",
            "?*",
            "ab",
            "[a-z]foo",
            "Micro*",
            "Microsoft.Foo;a",
            ";Microsoft.BingNews",
            "Microsoft.BingNews;",
            "Microsoft.Foo\na",
            "Microsoft.WindowsStore",
            "Microsoft.Windows",
            "Store",
        ] {
            assert!(check_removable_pattern(bad).is_err(), "{bad:?}");
        }
        assert!(check_removable_pattern("Microsoft.BingNews").is_ok());

        // Even in dry-run the guard runs before anything else
        for broken in [
            item("broken", "  ", &[]),
            item("broken", "Microsoft.BingNews", &["Store"]),
        ] {
            let u = remove_user_bloatware_batch(&[&broken], true);
            assert_eq!(u.len(), 1);
            assert!(u[0].1.is_err());
            let p = remove_provisioned_bloatware_batch(&[&broken], true);
            assert_eq!(p.len(), 1);
            assert!(p[0].1.is_err());
        }
    }

    #[test]
    fn protected_packages_are_filtered_on_real_names_not_just_the_pattern() {
        for s in [
            "$env:BOOTSTICK_PATTERNS -split ';'",
            "$env:BOOTSTICK_PROTECTED -split ';'",
            "-not ($protected | Where-Object { $n -like \"*$_*\" })",
        ] {
            assert!(REMOVE_APPX_BATCH_SCRIPT.contains(s));
        }
        let cmd = batch_removal_command(false, &["Microsoft.BingNews", "Microsoft.BingWeather"]);
        let prot = cmd
            .get_envs()
            .find(|(k, _)| *k == "BOOTSTICK_PROTECTED")
            .and_then(|(_, v)| v)
            .unwrap()
            .to_string_lossy();
        assert!(prot.contains("Microsoft.WindowsStore"));
        assert!(prot.contains("Microsoft.DesktopAppInstaller"));
    }
}
