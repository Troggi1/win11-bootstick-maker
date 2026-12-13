use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use bootstick_core::model::software::{
    download_file_name, sanitize_file_name, CustomSoftwareItem, CustomSoftwareSource,
};
use bootstick_core::system::{hidden_command, run_with_timeout};

use crate::tasks::winget::install_winget_package;

/// Silent installers that wait on a hidden dialog would otherwise block setup forever.
/// Interactive installers are visible to the user and keep running without a limit.
const SILENT_INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Executes a custom software item (custom WinGet ID, local installer staged in C:\ProgramData\Bootstick
/// or on the USB stick, or direct HTTPS URL).
pub fn install_custom_app(
    item: &CustomSoftwareItem,
    winget_exe: Option<&Path>,
    work_dir: &Path,
    usb_bootstick_dir: Option<&Path>,
    dry_run: bool,
) -> Result<String, String> {
    match &item.source {
        CustomSoftwareSource::WingetId { package_id } => {
            let exe = winget_exe.ok_or_else(|| {
                format!(
                    "WinGet is not ready — custom package '{}' ({}) skipped.",
                    item.name, package_id
                )
            })?;
            let out = install_winget_package(exe, package_id, &item.name, None, None, false, dry_run);
            if out.success {
                Ok(out.message)
            } else {
                Err(out.message)
            }
        }
        CustomSoftwareSource::LocalInstaller {
            staged_filename, ..
        } => {
            if dry_run {
                return Ok(format!(
                    "[Dry-Run] Local installer '{}' ({}) executed.",
                    item.name, staged_filename
                ));
            }
            // Prefer already-staged copy under C:\ProgramData\Bootstick\installers\ (so USB stick
            // does not even need to stay plugged in after first reboot), fallback to USB stick!
            // Never trust a path from the config: only a bare file name inside `installers`
            let file_name = sanitize_file_name(staged_filename);
            let staged_local = work_dir.join("installers").join(&file_name);
            let installer_path = if staged_local.is_file() {
                staged_local
            } else if let Some(usb_dir) = usb_bootstick_dir {
                usb_dir.join("installers").join(&file_name)
            } else {
                staged_local
            };

            if !installer_path.is_file() {
                return Err(format!(
                    "Installer file not found (neither locally nor on USB drive): {}",
                    installer_path.display()
                ));
            }
            run_installer_file(
                &installer_path,
                &item.name,
                &item.silent_args,
                item.interactive_fallback,
            )
        }
        CustomSoftwareSource::DirectUrl {
            url,
            filename,
            sha256,
        } => {
            if dry_run {
                return Ok(format!(
                    "[Dry-Run] URL installer '{}' ({}) simulated.",
                    item.name, url
                ));
            }
            let dest = std::env::temp_dir().join(format!("bootstick_{}", download_file_name(filename)));
            download_file(url, &dest)?;
            if let Some(expected_hash) = sha256.as_ref().filter(|s| !s.trim().is_empty()) {
                verify_sha256(&dest, expected_hash)?;
            }
            let res = run_installer_file(
                &dest,
                &item.name,
                &item.silent_args,
                item.interactive_fallback,
            );
            let _ = std::fs::remove_file(&dest);
            res
        }
    }
}

fn run_installer_file(
    path: &Path,
    display_name: &str,
    silent_args: &str,
    interactive_fallback: bool,
) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    let trimmed_args = sanitize_raw_args(silent_args);

    if ext == "msi" {
        let mut cmd = hidden_command("msiexec.exe");
        cmd.arg("/i").arg(path);
        if trimmed_args.is_empty() {
            cmd.args(["/qn", "/norestart"]);
        } else {
            append_installer_args(&mut cmd, &trimmed_args);
        }
        let out = run_with_timeout(cmd, SILENT_INSTALL_TIMEOUT, None);
        if out.timed_out {
            return Err(format!(
                "MSI installer '{display_name}' gave no result within 30 minutes and was terminated."
            ));
        }
        let Some(code) = out.exit_code else {
            return Err(format!("msiexec failed for '{display_name}': {}", out.combined_output()));
        };
        // 0 = OK, 3010 = OK (reboot required)
        if code == 0 || code == 3010 {
            return Ok(format!("'{}' (MSI) installed successfully.", display_name));
        }
        if interactive_fallback {
            let status2 = std::process::Command::new("msiexec.exe")
                .arg("/i")
                .arg(path)
                .status()
                .map_err(|e| format!("Interactive MSI launch failed: {e}"))?;
            if status2.success() || status2.code() == Some(3010) {
                return Ok(format!("'{}' installed interactively.", display_name));
            }
        }
        return Err(format!("MSI installer '{}' exited with code {code}.", display_name));
    }

    // Standard .exe installer
    if !trimmed_args.is_empty() {
        let mut cmd = hidden_command(&path.to_string_lossy());
        append_installer_args(&mut cmd, &trimmed_args);
        let out = run_with_timeout(cmd, SILENT_INSTALL_TIMEOUT, None);
        if out.timed_out {
            return Err(format!(
                "Installer '{display_name}' gave no result within 30 minutes and was terminated (silent args: '{silent_args}')."
            ));
        }
        let Some(code) = out.exit_code else {
            return Err(format!("Failed to start '{display_name}': {}", out.combined_output()));
        };
        if code == 0 || code == 3010 {
            return Ok(format!("'{}' installed silently.", display_name));
        }
        if !interactive_fallback {
            return Err(format!(
                "Installer '{}' exited with code {code} (silent args: '{}').",
                display_name, silent_args
            ));
        }
    }

    if interactive_fallback || trimmed_args.is_empty() {
        let status = std::process::Command::new(path)
            .status()
            .map_err(|e| format!("Interactive launch of '{display_name}' failed: {e}"))?;
        if status.success() || status.code() == Some(3010) {
            return Ok(format!("'{}' completed interactively.", display_name));
        }
        return Err(format!(
            "Interactive installer '{}' exited with code {:?}.",
            display_name,
            status.code()
        ));
    }

    Err(format!("Installer '{}' could not be executed.", display_name))
}

const DOWNLOAD_SCRIPT: &str = "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri $env:BOOTSTICK_URL -OutFile $env:BOOTSTICK_DEST -UseBasicParsing";

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(format!(
            "For security reasons, only HTTPS downloads are permitted: {url}"
        ));
    }
    // URL and destination go in as environment variables (no quoting/injection issues)
    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", DOWNLOAD_SCRIPT])
        .env("BOOTSTICK_URL", url)
        .env("BOOTSTICK_DEST", dest)
        .output()
        .map_err(|e| format!("Failed to start download: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Download of {url} failed: {}", err.trim()));
    }
    Ok(())
}

fn verify_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Hash read error: {e}"))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "SHA-256 checksum mismatch! Expected: {}, Got: {}",
            expected_hex.trim(),
            actual
        ))
    }
}

fn sanitize_raw_args(input: &str) -> String {
    input
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

/// Appends user-supplied installer switches verbatim on Windows via `CommandExt::raw_arg` so
/// embedded quotes (e.g. `/DIR="C:\Program Files\My App"` or `TARGETDIR="C:\Program Files\X"`)
/// are preserved exactly as Windows installers expect.
#[cfg(windows)]
fn append_installer_args(cmd: &mut std::process::Command, raw_args: &str) {
    use std::os::windows::process::CommandExt;
    cmd.raw_arg(raw_args);
}

#[cfg(not(windows))]
fn append_installer_args(cmd: &mut std::process::Command, raw_args: &str) {
    cmd.args(split_args(raw_args));
}

#[cfg(not(windows))]
fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_raw_args_preserves_embedded_quotes_and_strips_newlines() {
        let raw = "  /DIR=\"C:\\Program Files\\My App\"\r\n/VERYSILENT  ";
        assert_eq!(
            sanitize_raw_args(raw),
            "/DIR=\"C:\\Program Files\\My App\"  /VERYSILENT"
        );
    }
}
