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
const REMOVE_APPX_BATCH_SCRIPT: &str = "\
$patterns = $env:BOOTSTICK_PATTERNS -split ';' | Where-Object { $_ }\n\
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }\n\
function Test-Bloat([string]$n) { ($patterns | Where-Object { $n -like \"*$_*\" }) -and -not ($protected | Where-Object { $n -like \"*$_*\" }) }\n\
if ($env:BOOTSTICK_PROVISIONED -eq '1') {\n\
  Get-AppxProvisionedPackage -Online | Where-Object { Test-Bloat $_.DisplayName } | ForEach-Object { Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction SilentlyContinue | Out-Null }\n\
} else {\n\
  Get-AppxPackage | Where-Object { Test-Bloat $_.Name } | ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName -ErrorAction SilentlyContinue }\n\
}";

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
        match check_removable_pattern(&item.package_pattern) {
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

    let patterns: Vec<&str> = valid.iter().map(|i| i.package_pattern.as_str()).collect();
    match batch_removal_command(provisioned, &patterns).output() {
        Ok(o) if o.status.success() => results.extend(valid.into_iter().map(|i| {
            (
                i.id.clone(),
                Ok(if provisioned {
                    format!("Provisioned package '{}' cleaned up.", i.name)
                } else {
                    format!("'{}' removed (if present).", i.name)
                }),
            )
        })),
        Ok(o) => {
            let (err, suf) = (
                String::from_utf8_lossy(&o.stderr).trim().to_string(),
                if provisioned { " (Provisioned)" } else { "" },
            );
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
    let (p, prot) = (patterns.join(";"), PROTECTED_APPX_PREFIXES.join(";"));
    ps::command(
        REMOVE_APPX_BATCH_SCRIPT,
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
        let item = BloatwareCatalogItem {
            id: "broken".into(),
            name: "Broken".into(),
            package_pattern: "  ".into(),
            description: String::new(),
            risk: bootstick_core::model::tweaks::RiskLevel::Safe,
            default_remove: true,
        };
        let u = remove_user_bloatware_batch(&[&item], true);
        assert_eq!(u.len(), 1);
        assert!(u[0].1.is_err());
        let p = remove_provisioned_bloatware_batch(&[&item], true);
        assert_eq!(p.len(), 1);
        assert!(p[0].1.is_err());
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
