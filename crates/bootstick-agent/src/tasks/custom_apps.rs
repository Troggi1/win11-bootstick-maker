//! Execution of user-defined custom software items: custom WinGet IDs, staged
//! local `.exe`/`.msi` installers, and direct HTTPS downloads with optional SHA-256 verification.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::time::Duration;

use bootstick_core::model::software::{
    download_file_name, sanitize_file_name, CustomSoftwareItem, CustomSoftwareSource,
};
use bootstick_core::system::{hidden_command, ps, run_with_timeout, TempGuard};
use bootstick_core::usb::verify::sha256_file_stream;

use crate::tasks::{winget::install_winget_package, TaskOutcome};

/// Silent installers that wait on a hidden dialog would otherwise block setup forever.
/// Interactive installers are visible to the user and keep running without a limit.
const SILENT_INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Upper bound for direct HTTPS installer downloads so a stalled transfer cannot hang setup.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// URL and destination are passed via environment variables (no PowerShell quoting/injection
/// issues), with `$ErrorActionPreference = 'Stop'` so HTTP errors surface reliably.
const DOWNLOAD_SCRIPT: &str = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri $env:BOOTSTICK_URL -OutFile $env:BOOTSTICK_DEST -UseBasicParsing";

/// Executes a custom software item (custom WinGet ID, local installer staged in
/// `C:\ProgramData\Bootstick` or on the USB stick, or direct HTTPS URL).
pub fn install_custom_app(
    item: &CustomSoftwareItem,
    winget_exe: Option<&Path>,
    work_dir: &Path,
    usb_dir: Option<&Path>,
    dry_run: bool,
) -> TaskOutcome {
    match &item.source {
        CustomSoftwareSource::WingetId { package_id } => match winget_exe {
            Some(exe) => install_winget_package(
                exe, package_id, &item.name, None, None, None, false, dry_run,
            ),
            None => TaskOutcome::err(format!(
                "WinGet is not ready — custom package '{}' ({package_id}) skipped.",
                item.name
            )),
        },
        CustomSoftwareSource::LocalInstaller {
            staged_filename, ..
        } => {
            if dry_run {
                return TaskOutcome::ok(format!(
                    "[Dry-Run] Local installer '{}' ({staged_filename}) executed.",
                    item.name
                ));
            }
            // Prefer already-staged copy under C:\ProgramData\Bootstick\installers\ (so the USB
            // stick does not need to stay plugged in after the first reboot), falling back to USB.
            // Never trust a path from the config: only allow a bare filename inside `installers`.
            let name = sanitize_file_name(staged_filename);
            let local = work_dir.join("installers").join(&name);
            let path = if local.is_file() {
                local
            } else if let Some(u) = usb_dir {
                u.join("installers").join(&name)
            } else {
                local
            };
            if !path.is_file() {
                return TaskOutcome::err(format!(
                    "Installer file not found (neither locally nor on USB drive): {}",
                    path.display()
                ));
            }
            run_installer_file(
                &path,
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
                return TaskOutcome::ok(format!(
                    "[Dry-Run] URL installer '{}' ({url}) simulated.",
                    item.name
                ));
            }
            // `TempGuard` ensures the downloaded temporary file is removed on every exit path
            // (download failure, SHA-256 mismatch, or installer completion).
            let dest = TempGuard(
                std::env::temp_dir().join(format!("bootstick_{}", download_file_name(filename))),
            );
            if let Err(e) = download_file(url, &dest.0) {
                return TaskOutcome::err(e);
            }
            if let Some(exp) = sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                match sha256_file_stream(&dest.0) {
                    Ok(act) if act.eq_ignore_ascii_case(exp) => {}
                    Ok(act) => {
                        return TaskOutcome::err(format!(
                            "SHA-256 checksum mismatch! Expected: {exp}, Got: {act}"
                        ))
                    }
                    Err(e) => return TaskOutcome::err(format!("Hash read error: {e}")),
                }
            }
            run_installer_file(
                &dest.0,
                &item.name,
                &item.silent_args,
                item.interactive_fallback,
            )
        }
    }
}

/// Maps Windows installer exit codes: `0` = success, `3010`/`1641` = success (reboot recommended).
fn outcome_for_code(code: i32, ok_msg: String, name: &str) -> Option<TaskOutcome> {
    match code {
        0 => Some(TaskOutcome::ok(ok_msg)),
        3010 | 1641 => Some(TaskOutcome::ok_restart(format!(
            "'{name}' installed (restart recommended when finished)."
        ))),
        _ => None,
    }
}

fn run_interactive(mut cmd: std::process::Command, name: &str, msi: bool) -> TaskOutcome {
    match cmd.status() {
        Ok(s) => s
            .code()
            .and_then(|c| {
                outcome_for_code(
                    c,
                    format!(
                        "'{name}' {} interactively.",
                        if msi { "installed" } else { "completed" }
                    ),
                    name,
                )
            })
            .unwrap_or_else(|| {
                TaskOutcome::err(format!(
                    "Interactive {}installer '{name}' exited with code {:?}.",
                    if msi { "MSI " } else { "" },
                    s.code()
                ))
            }),
        Err(e) => TaskOutcome::err(format!("Interactive launch of '{name}' failed: {e}")),
    }
}

fn run_installer_file(
    path: &Path,
    name: &str,
    silent_args: &str,
    interactive_fallback: bool,
) -> TaskOutcome {
    let is_msi = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("msi"));
    let trimmed = sanitize_raw_args(silent_args);

    let interactive = || {
        let mut c = if is_msi {
            let mut m = std::process::Command::new("msiexec.exe");
            m.arg("/i").arg(path);
            m
        } else {
            std::process::Command::new(path)
        };
        let _ = &mut c;
        run_interactive(c, name, is_msi)
    };

    // An `.exe` without silent arguments cannot be run unattended: only launch it interactively
    // when the user explicitly opted into `interactive_fallback`.
    if !is_msi && trimmed.is_empty() {
        return if interactive_fallback {
            interactive()
        } else {
            TaskOutcome::err(format!(
                "Installer '{name}' has no silent arguments and interactive fallback is disabled."
            ))
        };
    }

    // Pass user-supplied installer switches verbatim via `CommandExt::raw_arg` so embedded quotes
    // (e.g. `/DIR="C:\Program Files\My App"` or `TARGETDIR="C:\Program Files\X"`) are preserved.
    let cmd = if is_msi {
        let mut c = hidden_command("msiexec.exe");
        c.arg("/i").arg(path);
        if trimmed.is_empty() {
            c.args(["/qn", "/norestart"]);
        } else {
            c.raw_arg(&trimmed);
        }
        c
    } else {
        let mut c = hidden_command(&path.to_string_lossy());
        c.raw_arg(&trimmed);
        c
    };

    let out = run_with_timeout(cmd, SILENT_INSTALL_TIMEOUT, None);
    if out.timed_out {
        return TaskOutcome::err(format!(
            "{} '{name}' gave no result within 30 minutes and was terminated.",
            if is_msi { "MSI installer" } else { "Installer" }
        ));
    }
    let Some(code) = out.exit_code else {
        return TaskOutcome::err(format!(
            "Failed to start '{name}': {}",
            out.combined_output()
        ));
    };
    let ok_msg = if is_msi {
        format!("'{name}' (MSI) installed successfully.")
    } else {
        format!("'{name}' installed silently.")
    };
    if let Some(ok) = outcome_for_code(code, ok_msg, name) {
        return ok;
    }
    if interactive_fallback {
        return interactive();
    }
    TaskOutcome::err(format!(
        "{} '{name}' exited with code {code}.",
        if is_msi { "MSI installer" } else { "Installer" }
    ))
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let trimmed = url.trim();
    // Byte-slice prefix check is UTF-8-safe (never panics if byte index 8 splits a multi-byte char).
    if !trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"https://"))
    {
        return Err(format!(
            "For security reasons, only HTTPS downloads are permitted: {url}"
        ));
    }
    ps::run_with_timeout_cancel(
        DOWNLOAD_SCRIPT,
        &[
            ("BOOTSTICK_URL", OsStr::new(trimmed)),
            ("BOOTSTICK_DEST", dest.as_os_str()),
        ],
        DOWNLOAD_TIMEOUT,
        None,
    )
    .map(|_| ())
    .map_err(|e| format!("Download of {trimmed} failed: {e}"))
}

fn sanitize_raw_args(input: &str) -> String {
    input.replace(['\r', '\n'], " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_raw_args_preserves_embedded_quotes_and_strips_newlines() {
        assert_eq!(
            sanitize_raw_args("  /DIR=\"C:\\Program Files\\My App\"\r\n/VERYSILENT  "),
            "/DIR=\"C:\\Program Files\\My App\"  /VERYSILENT"
        );
    }

    #[test]
    fn exe_without_silent_args_fails_when_interactive_fallback_disabled() {
        let out = run_installer_file(Path::new("setup.exe"), "App", "  ", false);
        assert!(!out.success);
        assert!(out.message.contains("no silent arguments"));
    }

    #[test]
    fn outcome_for_code_marks_reboot_codes_as_restart_recommended() {
        for c in [3010, 1641] {
            let o = outcome_for_code(c, "ok".into(), "App").unwrap();
            assert!(o.success);
            assert!(o.restart_recommended);
        }
        assert!(outcome_for_code(1, "ok".into(), "App").is_none());
    }

    #[test]
    fn download_file_enforces_https_safely_on_http_and_utf8_urls() {
        assert!(download_file(
            "http://example.com/a.exe",
            &std::env::temp_dir().join("bs_http.bin")
        )
        .is_err());
        assert!(download_file(
            "www.schön.ch/app.exe",
            &std::env::temp_dir().join("bs_utf8.bin")
        )
        .is_err());
        assert!(DOWNLOAD_SCRIPT.contains("$ErrorActionPreference='Stop'"));
    }
}
