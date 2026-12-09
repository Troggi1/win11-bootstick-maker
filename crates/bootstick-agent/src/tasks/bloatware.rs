use bootstick_core::catalog::is_protected_appx;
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

    if is_protected_appx(&item.package_pattern) {
        return Err(format!(
            "Safety guard active: '{}' is a protected system component and will not be removed.",
            item.package_pattern
        ));
    }

    if dry_run {
        return Ok(format!(
            "[Dry-Run] Provisioned package '{}' removed.",
            item.package_pattern
        ));
    }

    let safe_pattern = sanitize_ps_single_quoted(&item.package_pattern);
    let script = format!(
        "Get-AppxProvisionedPackage -Online | Where-Object {{ $_.DisplayName -like '*{safe_pattern}*' }} | ForEach-Object {{ Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction SilentlyContinue | Out-Null }}"
    );

    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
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

    if is_protected_appx(&item.package_pattern) {
        return Err(format!(
            "Safety guard active: '{}' will not be removed.",
            item.package_pattern
        ));
    }

    if dry_run {
        return Ok(format!(
            "[Dry-Run] User AppX '{}' removed.",
            item.package_pattern
        ));
    }

    let safe_pattern = sanitize_ps_single_quoted(&item.package_pattern);
    let script = format!(
        "Get-AppxPackage -Name '*{safe_pattern}*' | ForEach-Object {{ Remove-AppxPackage -Package $_.PackageFullName -ErrorAction SilentlyContinue }}"
    );

    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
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

fn sanitize_ps_single_quoted(input: &str) -> String {
    input
        .replace('\'', "''")
        .replace(['`', '$', ';', '|', '&'], "")
}
