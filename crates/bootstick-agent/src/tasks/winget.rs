use std::io::Read;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bootstick_core::system::hidden_command;

/// WinGet: package already installed (`APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED`).
pub const WINGET_ALREADY_INSTALLED: i32 = 0x8A15_0061_u32 as i32;
/// WinGet: no applicable update found (`APPINSTALLER_CLI_ERROR_UPDATE_NOT_APPLICABLE`).
pub const WINGET_NO_UPDATE: i32 = 0x8A15_002B_u32 as i32;
/// WinGet: per-user package cannot be acted on while elevated (`APPINSTALLER_CLI_ERROR_ADMIN_CONTEXT_ACTION_PROHIBITED`).
pub const WINGET_ADMIN_CONTEXT_PROHIBITED: i32 = -1_978_335_107;
/// Windows Installer: another installation is already in progress.
pub const MSI_BUSY: i32 = 1618;
/// Exit codes indicating success with a recommended reboot (MSI + WinGet reboot codes).
pub const RESTART_CODES: [i32; 4] = [3010, 1641, -1_978_334_967, -1_978_334_965];

const PACKAGE_TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// Installs one AppX/MSIX package; the path is passed as `$env:BOOTSTICK_PACKAGE` (never
/// interpolated, so paths with `'` such as `C:\Users\O'Brien\...` work).
const ADD_APPX_SCRIPT: &str =
    "Add-AppxPackage -Path $env:BOOTSTICK_PACKAGE -ErrorAction SilentlyContinue";

/// Downloads and installs the official App Installer bundle to `$env:BOOTSTICK_DEST`.
const GET_WINGET_SCRIPT: &str = "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri 'https://aka.ms/getwinget' -OutFile $env:BOOTSTICK_DEST -UseBasicParsing; Add-AppxPackage -Path $env:BOOTSTICK_DEST -ErrorAction Stop";

/// Runs `$env:BOOTSTICK_PROGRAM $env:BOOTSTICK_ARGS` as a temporary interactive task with
/// `RunLevel Limited` and reports `RESULT:<uint32>`, `TIMEOUT` or `NOTSTARTED`.
///
/// On a busy system the task can still be `Queued` (or `Ready` with "has not run yet",
/// 267011 = SCHED_S_TASK_HAS_NOT_RUN) a few seconds after `Start-ScheduledTask`, so the script first
/// waits up to 60 s for the task to actually start (then reports `NOTSTARTED` instead of blocking
/// for the full install timeout), and only then waits up to 20 min for it to finish.
/// Battery settings are explicit: the Task Scheduler default refuses to start on battery power.
const NON_ELEVATED_TASK_SCRIPT: &str = r#"
$name = 'BootstickUserInstall-' + [guid]::NewGuid().ToString('N')
$action = New-ScheduledTaskAction -Execute $env:BOOTSTICK_PROGRAM -Argument $env:BOOTSTICK_ARGS
$principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings | Out-Null
try {
    Start-ScheduledTask -TaskName $name
    $startDeadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep -Seconds 2
        $state = (Get-ScheduledTask -TaskName $name).State
        $res = (Get-ScheduledTaskInfo -TaskName $name).LastTaskResult
    } while ((($state -eq 'Queued') -or ($state -eq 'Ready' -and $res -eq 267011)) -and (Get-Date) -lt $startDeadline)
    $deadline = (Get-Date).AddMinutes(20)
    while ((Get-ScheduledTask -TaskName $name).State -eq 'Running' -and (Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 3
    }
    $state = (Get-ScheduledTask -TaskName $name).State
    if ($state -eq 'Running' -or $state -eq 'Queued') {
        Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        Write-Output 'TIMEOUT'
    } else {
        $res = [uint32](Get-ScheduledTaskInfo -TaskName $name).LastTaskResult
        if ($res -eq 267011) { Write-Output 'NOTSTARTED' } else { Write-Output "RESULT:$res" }
    }
} finally {
    Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue | Out-Null
}
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WingetOutcome {
    pub success: bool,
    pub message: String,
    pub restart_recommended: bool,
}

/// Checks if the machine has working internet connectivity (needed for WinGet).
pub fn check_internet() -> bool {
    let hosts = [
        "cdn.winget.microsoft.com:443",
        "www.microsoft.com:443",
        "1.1.1.1:443",
    ];
    for host in hosts {
        if let Ok(addrs) = host.to_socket_addrs() {
            for addr in addrs.take(2) {
                if try_connect(addr) {
                    return true;
                }
            }
        }
    }
    false
}

fn try_connect(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok()
}

/// Ensures `winget.exe` is registered and usable on both fresh Windows 11 and Windows 10 installations.
pub fn ensure_winget_ready(
    usb_bootstick_dir: Option<&Path>,
    dry_run: bool,
) -> Result<PathBuf, String> {
    if dry_run {
        return Ok(PathBuf::from("winget.exe"));
    }

    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    // Step 1: Force-register built-in App Installer (solves Win11 async OOBE registration)
    let _ = hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Add-AppxPackage -RegisterByFamilyName -MainPackage 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe' -ErrorAction SilentlyContinue",
        ])
        .output();

    // App Installer registration can take several seconds after first login
    for _ in 0..6 {
        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
        std::thread::sleep(Duration::from_secs(5));
    }

    // Step 2: Check bundled offline AppInstaller .msixbundle on USB stick (important for Win10!)
    if let Some(dir) = usb_bootstick_dir {
        let offline_dir = dir.join("offline");
        if offline_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&offline_dir) {
                let mut bundles = Vec::new();
                let mut deps = Vec::new();
                for entry in entries.flatten() {
                    let p = entry.path();
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_lowercase())
                        .unwrap_or_default();
                    if ext == "msixbundle" {
                        bundles.push(p);
                    } else if ext == "appx" || ext == "msix" {
                        deps.push(p);
                    }
                }
                // Dependencies first, then the App Installer bundle itself
                for package in deps.iter().chain(bundles.iter()) {
                    let _ = hidden_command("powershell.exe")
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ADD_APPX_SCRIPT])
                        .env("BOOTSTICK_PACKAGE", package)
                        .output();
                }
            }
        }
    }

    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    // Step 3: Online download fallback from official Microsoft aka.ms/getwinget (Win10/Win11)
    if check_internet() {
        let temp_bundle = std::env::temp_dir().join("Microsoft.DesktopAppInstaller.msixbundle");
        let _ = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", GET_WINGET_SCRIPT])
            .env("BOOTSTICK_DEST", &temp_bundle)
            .output();
        let _ = std::fs::remove_file(&temp_bundle);

        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
    }

    Err("WinGet (Microsoft App Installer) is not available on this system and could not be registered automatically. Tip: Open Microsoft Store and update 'App Installer'.".into())
}

fn find_working_winget() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    // Prefer explicit WindowsApps full path first (important for Task Scheduler non-elevated runs!)
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe"),
        );
    }
    candidates.push(PathBuf::from("winget.exe"));

    for candidate in candidates {
        if let Ok(out) = hidden_command(&candidate.to_string_lossy())
            .arg("--version")
            .output()
        {
            if out.status.success() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Installs a single WinGet package with:
/// - 20-minute timeout + full process-tree kill on hang
/// - `run_non_elevated` (RunLevel Limited Scheduled Task) for apps like Spotify that reject admin
/// - Automatic `MSI_BUSY` (1618) wait & retry (up to 3 attempts)
/// - Accurate classification of already-installed & reboot-required codes
pub fn install_winget_package(
    winget_exe: &Path,
    package_id: &str,
    display_name: &str,
    source: Option<&str>,
    requires_non_elevated: bool,
    dry_run: bool,
) -> WingetOutcome {
    if dry_run {
        let mode_note = if requires_non_elevated {
            " (unelevated)"
        } else {
            ""
        };
        return WingetOutcome {
            success: true,
            message: format!(
                "[Dry-Run] WinGet package '{}' ({}){} installed.",
                display_name, package_id, mode_note
            ),
            restart_recommended: false,
        };
    }

    let mut args = vec![
        "install".to_string(),
        "--id".to_string(),
        package_id.to_string(),
        "--exact".to_string(),
        "--silent".to_string(),
        "--accept-source-agreements".to_string(),
        "--accept-package-agreements".to_string(),
        "--disable-interactivity".to_string(),
    ];
    if let Some(src) = source {
        args.push("--source".to_string());
        args.push(src.to_string());
    }

    let winget_str = winget_exe.to_string_lossy().to_string();

    let mut use_non_elevated = requires_non_elevated;

    for attempt in 1..=3 {
        let (code, timed_out, details) = if use_non_elevated {
            run_non_elevated(&winget_str, &args)
        } else {
            let mut cmd = hidden_command(&winget_str);
            cmd.args(&args);
            run_with_timeout(cmd, PACKAGE_TIMEOUT)
        };

        if code == Some(MSI_BUSY) && attempt < 3 {
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }

        // If WinGet rejects elevated execution for a per-user package (-1978335107),
        // automatically switch to our non-elevated Scheduled Task fallback!
        if code == Some(WINGET_ADMIN_CONTEXT_PROHIBITED) && !use_non_elevated {
            use_non_elevated = true;
            continue;
        }

        let outcome = classify_exit_code(display_name, code, timed_out, &details);
        if outcome.success || timed_out || attempt >= 2 {
            return outcome;
        }

        // Single retry on transient non-timeout error
        std::thread::sleep(Duration::from_secs(4));
    }

    WingetOutcome {
        success: false,
        message: format!(
            "Installation of '{}' ({}) failed after multiple attempts.",
            display_name, package_id
        ),
        restart_recommended: false,
    }
}

pub fn classify_exit_code(
    display_name: &str,
    code: Option<i32>,
    timed_out: bool,
    details: &str,
) -> WingetOutcome {
    if timed_out {
        return WingetOutcome {
            success: false,
            message: format!(
                "'{}' aborted: timed out after 20 minutes (process terminated).",
                display_name
            ),
            restart_recommended: false,
        };
    }

    match code {
        Some(0) => WingetOutcome {
            success: true,
            message: format!("'{}' installed successfully.", display_name),
            restart_recommended: false,
        },
        Some(c) if c == WINGET_ALREADY_INSTALLED || c == WINGET_NO_UPDATE => WingetOutcome {
            success: true,
            message: format!("'{}' is already installed / up to date.", display_name),
            restart_recommended: false,
        },
        Some(c) if RESTART_CODES.contains(&c) => WingetOutcome {
            success: true,
            message: format!("'{}' installed (restart recommended when finished).", display_name),
            restart_recommended: true,
        },
        Some(c) => {
            let extra = if details.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", details.trim().chars().take(160).collect::<String>())
            };
            WingetOutcome {
                success: false,
                message: format!(
                    "Installation of '{}' failed (code {} / 0x{:08X}){extra}",
                    display_name, c, c as u32
                ),
                restart_recommended: false,
            }
        }
        None if details.lines().any(|l| l.trim() == "NOTSTARTED") => WingetOutcome {
            success: false,
            message: format!(
                "Windows Task Scheduler did not start the installer for '{}' (non-elevated mode).",
                display_name
            ),
            restart_recommended: false,
        },
        None => WingetOutcome {
            success: false,
            message: format!("Installation of '{}' ended without an exit code.", display_name),
            restart_recommended: false,
        },
    }
}

/// Executes a command with a strict timeout, killing the entire Windows process tree
/// (`taskkill /PID <id> /T /F`) if it hangs, AND bounding post-exit pipe draining to 8 seconds
/// so child processes that inherit stdout/stderr handles can never deadlock setup.
pub fn run_with_timeout(mut cmd: Command, timeout: Duration) -> (Option<i32>, bool, String) {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (None, false, format!("Failed to start process: {e}")),
    };

    let pid = child.id();
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    if let Some(mut s) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = out_tx.send(String::from_utf8_lossy(&buf).to_string());
        });
    } else {
        let _ = out_tx.send(String::new());
    }

    let (err_tx, err_rx) = std::sync::mpsc::channel();
    if let Some(mut s) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = err_tx.send(String::from_utf8_lossy(&buf).to_string());
        });
    } else {
        let _ = err_tx.send(String::new());
    }

    let start = Instant::now();
    let mut timed_out = false;
    let mut exit_code = None;

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = hidden_command("taskkill.exe")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .output();
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(_) => break,
        }
    }

    if timed_out {
        return (None, true, "Timeout".into());
    }

    // Wait at most 8 seconds for inherited pipes to close after the main process has exited
    let drain_limit = Duration::from_secs(8);
    let out = out_rx.recv_timeout(drain_limit).unwrap_or_default();
    let err = err_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();

    (exit_code, false, format!("{out} {err}").trim().to_string())
}

/// Runs a WinGet installer WITHOUT Administrator privileges via a temporary interactive
/// Scheduled Task (`RunLevel Limited`). Required by installers like Spotify.
/// Emits `RESULT:<uint32>` or `TIMEOUT` over stdout to avoid PowerShell 5.1's `exit $uint32 -> 0` bug!
fn run_non_elevated(program: &str, args: &[String]) -> (Option<i32>, bool, String) {
    let arg_line = args
        .iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let mut cmd = hidden_command("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", NON_ELEVATED_TASK_SCRIPT])
        .env("BOOTSTICK_PROGRAM", program)
        .env("BOOTSTICK_ARGS", &arg_line);
    let (_, timed_out, output) = run_with_timeout(cmd, PACKAGE_TIMEOUT + Duration::from_secs(90));
    if timed_out {
        return (None, true, "Timeout".into());
    }
    let (code, task_timeout) = parse_task_result(&output);
    (code, task_timeout, output)
}

pub fn parse_task_result(stdout: &str) -> (Option<i32>, bool) {
    for line in stdout.lines().rev() {
        let trimmed = line.trim();
        if trimmed == "TIMEOUT" {
            return (None, true);
        }
        if trimmed == "NOTSTARTED" {
            // Task Scheduler never ran the task: no exit code, but not a timeout either
            return (None, false);
        }
        if let Some(rest) = trimmed.strip_prefix("RESULT:") {
            if let Ok(u) = rest.trim().parse::<u32>() {
                return (Some(u as i32), false);
            }
        }
    }
    (None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uint32_winget_results_without_ps51_zero_bug() {
        // 0x8A150061 = 2316632161 (already installed)
        let (code, timed_out) = parse_task_result("RESULT:2316632161\n");
        assert!(!timed_out);
        assert_eq!(code, Some(WINGET_ALREADY_INSTALLED));
        let out = classify_exit_code("Spotify", code, timed_out, "");
        assert!(out.success);

        // 0x80070002 = 2147942402 (file not found -> must stay FAILED, never 0!)
        let (code2, timed_out2) = parse_task_result("RESULT:2147942402\n");
        assert!(!timed_out2);
        let out2 = classify_exit_code("Spotify", code2, timed_out2, "");
        assert!(!out2.success);

        // Timeout
        let (code3, timed_out3) = parse_task_result("TIMEOUT\n");
        assert!(timed_out3);
        assert_eq!(code3, None);
        assert!(!classify_exit_code("Spotify", code3, timed_out3, "").success);

        // Task never started -> failure, but not reported as a timeout
        assert_eq!(parse_task_result("NOTSTARTED\n"), (None, false));
        let not_started = classify_exit_code("Spotify", None, false, "NOTSTARTED");
        assert!(!not_started.success);
        assert!(not_started.message.contains("did not start"));

        // Reboot required (3010 + WinGet reboot codes)
        let out4 = classify_exit_code("VC++", Some(3010), false, "");
        assert!(out4.success);
        assert!(out4.restart_recommended);

        let out5 = classify_exit_code("App", Some(-1_978_334_967), false, "");
        assert!(out5.success);
        assert!(out5.restart_recommended);
    }

    #[test]
    fn powershell_scripts_take_values_from_environment_not_interpolation() {
        for script in [ADD_APPX_SCRIPT, GET_WINGET_SCRIPT, NON_ELEVATED_TASK_SCRIPT] {
            assert!(script.contains("$env:BOOTSTICK_"));
        }
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("-Execute $env:BOOTSTICK_PROGRAM"));
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("-Argument $env:BOOTSTICK_ARGS"));
        // Waits for the task to leave Queued / "has not run yet" before judging the result
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("'Queued'"));
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("267011"));
        // Start phase has its own short limit; the task may start on battery power
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("$startDeadline = (Get-Date).AddSeconds(60)"));
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("-AllowStartIfOnBatteries"));
        assert!(NON_ELEVATED_TASK_SCRIPT.contains("-Settings $settings"));
    }
}
