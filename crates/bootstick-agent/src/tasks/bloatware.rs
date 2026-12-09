use bootstick_core::catalog::{is_protected_appx, PROTECTED_APPX_PREFIXES};
use bootstick_core::model::tweaks::BloatwareCatalogItem;
use bootstick_core::system::hidden_command;

/// Removes provisioned AppX packages during the `specialize` (SYSTEM) phase so they never install
/// into newly created user profiles.
pub fn remove_provisioned_bloatware(
    item: &BloatwareCatalogItem,
    dry_run: bool,
) -> Result<String, String> {
    if item.package_pattern == "__SPECIAL_ONEDRIVE__" {
        return Ok("OneDrive will be handled during user sign-in.".into());
    }

    check_removable_pattern(&item.package_pattern)?;

    if dry_run {
        return Ok(format!(
            "[Dry-Run] Provisioned package '{}' removed.",
            item.package_pattern
        ));
    }

    let output = removal_command(REMOVE_PROVISIONED_SCRIPT, &item.package_pattern)
        .output()
        .map_err(|e| format!("Failed to start PowerShell: {e}"))?;

    if output.status.success() {
        Ok(format!("Provisioned package '{}' cleaned up.", item.name))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "Failed to remove '{}' (Provisioned): {}",
            item.name,
            stderr.trim()
        ))
    }
}

/// Removes user-level AppX packages (or OneDrive) during `first-logon`.
pub fn remove_user_bloatware(
    item: &BloatwareCatalogItem,
    dry_run: bool,
) -> Result<String, String> {
    if item.package_pattern == "__SPECIAL_ONEDRIVE__" {
        return uninstall_onedrive(dry_run);
    }

    check_removable_pattern(&item.package_pattern)?;

    if dry_run {
        return Ok(format!(
            "[Dry-Run] User AppX '{}' removed.",
            item.package_pattern
        ));
    }

    let output = removal_command(REMOVE_USER_PACKAGES_SCRIPT, &item.package_pattern)
        .output()
        .map_err(|e| format!("Failed to start PowerShell: {e}"))?;

    if output.status.success() {
        Ok(format!("'{}' removed (if present).", item.name))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("Failed to remove '{}': {}", item.name, stderr.trim()))
    }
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

/// Removes provisioned packages whose DisplayName matches `*$env:BOOTSTICK_PATTERN*`.
///
/// The wildcard can match more than the catalog author intended (and external catalog overrides
/// are allowed), so the protected list is checked against every REAL package name found — not
/// just against the search pattern.
const REMOVE_PROVISIONED_SCRIPT: &str = r#"
$pattern = '*' + $env:BOOTSTICK_PATTERN + '*'
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }
Get-AppxProvisionedPackage -Online |
    Where-Object { $_.DisplayName -like $pattern } |
    Where-Object { $n = $_.DisplayName; -not ($protected | Where-Object { $n -like "*$_*" }) } |
    ForEach-Object { Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction SilentlyContinue | Out-Null }
"#;

/// Same as [`REMOVE_PROVISIONED_SCRIPT`] for the current user's installed packages.
const REMOVE_USER_PACKAGES_SCRIPT: &str = r#"
$pattern = '*' + $env:BOOTSTICK_PATTERN + '*'
$protected = $env:BOOTSTICK_PROTECTED -split ';' | Where-Object { $_ }
Get-AppxPackage |
    Where-Object { $_.Name -like $pattern } |
    Where-Object { $n = $_.Name; -not ($protected | Where-Object { $n -like "*$_*" }) } |
    ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName -ErrorAction SilentlyContinue }
"#;

/// Rejects patterns that would match far too much: the scripts search `*pattern*`, so an empty,
/// whitespace or wildcard-only pattern from a broken catalog override would remove EVERY
/// non-protected AppX package. Also rejects patterns naming a protected system component.
fn check_removable_pattern(pattern: &str) -> Result<(), String> {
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

/// Pattern and protected list go in as environment variables (no quoting/injection issues).
fn removal_command(script: &str, package_pattern: &str) -> std::process::Command {
    let mut cmd = hidden_command("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("BOOTSTICK_PATTERN", package_pattern)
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
        assert!(remove_user_bloatware(&item, true).is_err());
        assert!(remove_provisioned_bloatware(&item, true).is_err());
    }

    #[test]
    fn protected_packages_are_filtered_on_real_names_not_just_the_pattern() {
        for script in [REMOVE_PROVISIONED_SCRIPT, REMOVE_USER_PACKAGES_SCRIPT] {
            assert!(script.contains("$env:BOOTSTICK_PATTERN"));
            assert!(script.contains("$env:BOOTSTICK_PROTECTED -split ';'"));
            assert!(script.contains("-not ($protected | Where-Object { $n -like \"*$_*\" })"));
        }
        let cmd = removal_command(REMOVE_USER_PACKAGES_SCRIPT, "Microsoft.BingNews");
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
