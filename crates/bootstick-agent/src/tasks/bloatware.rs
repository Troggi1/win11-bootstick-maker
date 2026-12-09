use bootstick_core::catalog::{is_protected_appx, PROTECTED_APPX_PREFIXES};
use bootstick_core::model::tweaks::BloatwareCatalogItem;
use bootstick_core::system::hidden_command;

/// Removes all selected provisioned AppX packages during `specialize` in **one single PowerShell
/// call** (saving repeated PowerShell startup overhead while still validating every pattern and
/// checking every matched real package name against `PROTECTED_APPX_PREFIXES`).
pub fn remove_provisioned_bloatware_batch(
    items: &[&BloatwareCatalogItem],
    dry_run: bool,
) -> Vec<(String, Result<String, String>)> {
    let mut results: Vec<(String, Result<String, String>)> = Vec::new();
    let mut valid_items: Vec<&BloatwareCatalogItem> = Vec::new();

    for &item in items {
        if item.package_pattern == "__SPECIAL_ONEDRIVE__" {
            results.push((
                item.id.clone(),
                Ok("OneDrive will be handled during user sign-in.".into()),
            ));
            continue;
        }
        match check_removable_pattern(&item.package_pattern) {
            Ok(()) => valid_items.push(item),
            Err(e) => results.push((item.id.clone(), Err(e))),
        }
    }

    if valid_items.is_empty() {
        return results;
    }

    if dry_run {
        for item in valid_items {
            results.push((
                item.id.clone(),
                Ok(format!(
                    "[Dry-Run] Provisioned package '{}' removed.",
                    item.package_pattern
                )),
            ));
        }
        return results;
    }

    let patterns: Vec<&str> = valid_items
        .iter()
        .map(|i| i.package_pattern.as_str())
        .collect();
    match batch_removal_command(REMOVE_PROVISIONED_BATCH_SCRIPT, &patterns).output() {
        Ok(o) if o.status.success() => {
            for item in valid_items {
                results.push((
                    item.id.clone(),
                    Ok(format!("Provisioned package '{}' cleaned up.", item.name)),
                ));
            }
        }
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            for item in valid_items {
                results.push((
                    item.id.clone(),
                    Err(format!(
                        "Failed to remove '{}' (Provisioned): {stderr}",
                        item.name
                    )),
                ));
            }
        }
        Err(e) => {
            for item in valid_items {
                results.push((
                    item.id.clone(),
                    Err(format!("Failed to start PowerShell: {e}")),
                ));
            }
        }
    }

    results
}

/// Removes all selected user-level AppX packages in **one single PowerShell call** (plus OneDrive
/// via `OneDriveSetup.exe /uninstall` when selected).
pub fn remove_user_bloatware_batch(
    items: &[&BloatwareCatalogItem],
    dry_run: bool,
) -> Vec<(String, Result<String, String>)> {
    let mut results: Vec<(String, Result<String, String>)> = Vec::new();
    let mut valid_appx: Vec<&BloatwareCatalogItem> = Vec::new();

    for &item in items {
        if item.package_pattern == "__SPECIAL_ONEDRIVE__" {
            results.push((item.id.clone(), uninstall_onedrive(dry_run)));
            continue;
        }
        match check_removable_pattern(&item.package_pattern) {
            Ok(()) => valid_appx.push(item),
            Err(e) => results.push((item.id.clone(), Err(e))),
        }
    }

    if valid_appx.is_empty() {
        return results;
    }

    if dry_run {
        for item in valid_appx {
            results.push((
                item.id.clone(),
                Ok(format!(
                    "[Dry-Run] User AppX '{}' removed.",
                    item.package_pattern
                )),
            ));
        }
        return results;
    }

    let patterns: Vec<&str> = valid_appx
        .iter()
        .map(|i| i.package_pattern.as_str())
        .collect();
    match batch_removal_command(REMOVE_USER_PACKAGES_BATCH_SCRIPT, &patterns).output() {
        Ok(o) if o.status.success() => {
            for item in valid_appx {
                results.push((
                    item.id.clone(),
                    Ok(format!("'{}' removed (if present).", item.name)),
                ));
            }
        }
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            for item in valid_appx {
                results.push((
                    item.id.clone(),
                    Err(format!("Failed to remove '{}': {stderr}", item.name)),
                ));
            }
        }
        Err(e) => {
            for item in valid_appx {
                results.push((
                    item.id.clone(),
                    Err(format!("Failed to start PowerShell: {e}")),
                ));
            }
        }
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

    let candidates = [
        r"C:\Windows\System32\OneDriveSetup.exe",
        r"C:\Windows\SysWOW64\OneDriveSetup.exe",
    ];

    let mut ran = false;
    for path in candidates {
        if std::path::Path::new(path).is_file() {
            let _ = hidden_command(path).arg("/uninstall").output();
            ran = true;
            break;
        }
    }

    // Remove OneDrive autostart from current user
    let _ = hidden_command("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "OneDriveSetup",
            "/f",
        ])
        .output();

    if ran {
        Ok("Microsoft OneDrive uninstalled.".into())
    } else {
        Ok("OneDriveSetup was not present (already removed).".into())
    }
}

/// Removes all provisioned packages matching any pattern in `$env:BOOTSTICK_PATTERNS` (`;`-delimited)
/// while filtering EVERY matched real `DisplayName` against `$env:BOOTSTICK_PROTECTED`.
const REMOVE_PROVISIONED_BATCH_SCRIPT: &str = r#"
$patterns = $env:BOOTSTICK_PATTERNS -split ';' | Where-Object { $_ }
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }
Get-AppxProvisionedPackage -Online |
    Where-Object {
        $n = $_.DisplayName
        ($patterns | Where-Object { $n -like "*$_*" }) -and
        -not ($protected | Where-Object { $n -like "*$_*" })
    } |
    ForEach-Object { Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction SilentlyContinue | Out-Null }
"#;

/// Same as [`REMOVE_PROVISIONED_BATCH_SCRIPT`] for the current user's installed AppX packages.
const REMOVE_USER_PACKAGES_BATCH_SCRIPT: &str = r#"
$patterns = $env:BOOTSTICK_PATTERNS -split ';' | Where-Object { $_ }
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }
Get-AppxPackage |
    Where-Object {
        $n = $_.Name
        ($patterns | Where-Object { $n -like "*$_*" }) -and
        -not ($protected | Where-Object { $n -like "*$_*" })
    } |
    ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName -ErrorAction SilentlyContinue }
"#;

/// Rejects delimiter injection (`;` / control chars), overly broad patterns (`< 3` non-wildcard
/// chars), or protected Windows components.
fn check_removable_pattern(pattern: &str) -> Result<(), String> {
    if pattern.contains(';') || pattern.chars().any(|c| c.is_control()) {
        return Err(format!(
            "Safety guard active: package pattern '{pattern}' contains forbidden delimiter ';' or control characters and was skipped."
        ));
    }
    let core = pattern.trim().trim_matches(['*', '?']);
    if core.chars().count() < 3 {
        return Err(format!(
            "Safety guard active: package pattern '{pattern}' is too broad and was skipped."
        ));
    }
    if is_protected_appx(pattern) {
        return Err(format!(
            "Safety guard active: '{pattern}' is a protected system component and will not be removed."
        ));
    }
    Ok(())
}

/// Patterns and protected list go in as environment variables (no quoting/injection issues).
fn batch_removal_command(script: &str, patterns: &[&str]) -> std::process::Command {
    let mut cmd = hidden_command("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("BOOTSTICK_PATTERNS", patterns.join(";"))
        .env("BOOTSTICK_PROTECTED", PROTECTED_APPX_PREFIXES.join(";"));
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overly_broad_or_protected_patterns_are_rejected() {
        for broad in ["", "   ", "*", "**", "?*", "ab"] {
            assert!(check_removable_pattern(broad).is_err(), "{broad:?}");
        }
        for injected in [
            "Microsoft.Foo;a",
            ";Microsoft.BingNews",
            "Microsoft.BingNews;",
            "Microsoft.Foo\na",
        ] {
            assert!(
                check_removable_pattern(injected).is_err(),
                "delimiter injection must be rejected: {injected:?}"
            );
        }
        assert!(check_removable_pattern("Microsoft.WindowsStore").is_err());
        assert!(check_removable_pattern("Microsoft.BingNews").is_ok());

        // Even in dry-run the guard runs before anything else
        let item = BloatwareCatalogItem {
            id: "broken".into(),
            name: "Broken override".into(),
            package_pattern: "  ".into(),
            description: String::new(),
            os: bootstick_core::model::os::OsApplicability::Both,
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
        for script in [
            REMOVE_PROVISIONED_BATCH_SCRIPT,
            REMOVE_USER_PACKAGES_BATCH_SCRIPT,
        ] {
            assert!(script.contains("$env:BOOTSTICK_PATTERNS -split ';'"));
            assert!(script.contains("$env:BOOTSTICK_PROTECTED -split ';'"));
            assert!(script.contains("-not ($protected | Where-Object { $n -like \"*$_*\" })"));
        }
        let cmd = batch_removal_command(
            REMOVE_USER_PACKAGES_BATCH_SCRIPT,
            &["Microsoft.BingNews", "Microsoft.BingWeather"],
        );
        let protected = cmd
            .get_envs()
            .find(|(k, _)| *k == "BOOTSTICK_PROTECTED")
            .and_then(|(_, v)| v)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(protected.contains("Microsoft.WindowsStore"));
        assert!(protected.contains("Microsoft.DesktopAppInstaller"));
    }
}
