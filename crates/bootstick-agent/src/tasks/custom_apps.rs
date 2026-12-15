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

const SILENT_INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const DOWNLOAD_SCRIPT: &str = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri $env:BOOTSTICK_URL -OutFile $env:BOOTSTICK_DEST -UseBasicParsing";

pub fn install_custom_app(
    item: &CustomSoftwareItem,
    winget_exe: Option<&Path>,
    work_dir: &Path,
    usb_dir: Option<&Path>,
    dry_run: bool,
) -> TaskOutcome {
    match &item.source {
        CustomSoftwareSource::WingetId { package_id } => match winget_exe {
            Some(exe) => {
                install_winget_package(exe, package_id, &item.name, None, None, false, dry_run)
            }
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

    if !is_msi && trimmed.is_empty() {
        return if interactive_fallback {
            interactive()
        } else {
            TaskOutcome::err(format!(
                "Installer '{name}' has no silent arguments and interactive fallback is disabled."
            ))
        };
    }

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
    fn custom_app_guards_and_reboot_codes_work() {
        assert_eq!(
            sanitize_raw_args("  /DIR=\"C:\\Program Files\\My App\"\r\n/VERYSILENT  "),
            "/DIR=\"C:\\Program Files\\My App\"  /VERYSILENT"
        );
        let out = run_installer_file(Path::new("setup.exe"), "App", "  ", false);
        assert!(!out.success && out.message.contains("no silent arguments"));
        for c in [3010, 1641] {
            let o = outcome_for_code(c, "ok".into(), "App").unwrap();
            assert!(o.success && o.restart_recommended);
        }
        assert!(outcome_for_code(1, "ok".into(), "App").is_none());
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
