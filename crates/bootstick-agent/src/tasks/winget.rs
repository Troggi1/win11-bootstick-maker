use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::tasks::TaskOutcome;
use bootstick_core::system::{
    find_winget_candidates, hidden_command, ps, quote_win32_arg, run_with_timeout,
};

pub const WINGET_ALREADY_INSTALLED: i32 = 0x8A15_0061_u32 as i32;
pub const WINGET_NO_UPDATE: i32 = 0x8A15_002B_u32 as i32;
pub const WINGET_ADMIN_CONTEXT_PROHIBITED: i32 = -1_978_335_107;
pub const MSI_BUSY: i32 = 1618;
pub const RESTART_CODES: [i32; 4] = [3010, 1641, -1_978_334_967, -1_978_334_965];
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(20 * 60);

const ADD_APPX_SCRIPT: &str =
    "Add-AppxPackage -Path $env:BOOTSTICK_PACKAGE -ErrorAction SilentlyContinue";
const GET_WINGET_SCRIPT: &str = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri 'https://aka.ms/getwinget' -OutFile $env:BOOTSTICK_DEST -UseBasicParsing; Add-AppxPackage -Path $env:BOOTSTICK_DEST -ErrorAction Stop";

const NON_ELEVATED_TASK_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$n = 'BootstickUserInstall-' + [guid]::NewGuid().ToString('N')
$a = New-ScheduledTaskAction -Execute $env:BOOTSTICK_PROGRAM -Argument $env:BOOTSTICK_ARGS
$p = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName $n -Action $a -Principal $p -Settings $settings | Out-Null
try {
 Start-ScheduledTask -TaskName $n
 $startDeadline = (Get-Date).AddSeconds(60)
 do { Start-Sleep -Seconds 2; $st = (Get-ScheduledTask -TaskName $n).State; $r = (Get-ScheduledTaskInfo -TaskName $n).LastTaskResult } while ((($st -eq 'Queued') -or ($st -eq 'Ready' -and $r -eq 267011)) -and (Get-Date) -lt $startDeadline)
 $dl = (Get-Date).AddMinutes(20)
 while ((Get-ScheduledTask -TaskName $n).State -eq 'Running' -and (Get-Date) -lt $dl) { Start-Sleep -Seconds 3 }
 $st = (Get-ScheduledTask -TaskName $n).State
 if ($st -eq 'Running') { Stop-ScheduledTask -TaskName $n -ErrorAction SilentlyContinue; Write-Output 'TIMEOUT' }
 elseif ($st -eq 'Queued') { Stop-ScheduledTask -TaskName $n -ErrorAction SilentlyContinue; Write-Output 'NOTSTARTED' }
 else {
  $i = Get-ScheduledTaskInfo -TaskName $n
  if ($null -eq $i -or $null -eq $i.LastTaskResult) { throw 'Missing LastTaskResult' }
  $r = [uint32]$i.LastTaskResult
  if ($r -eq 267011) { Write-Output 'NOTSTARTED' } else { Write-Output "RESULT:$r" }
 }
} finally { Unregister-ScheduledTask -TaskName $n -Confirm:$false -ErrorAction SilentlyContinue | Out-Null }"#;

pub fn check_internet() -> bool {
    [
        "cdn.winget.microsoft.com:443",
        "www.microsoft.com:443",
        "1.1.1.1:443",
    ]
    .into_iter()
    .filter_map(|h| h.to_socket_addrs().ok())
    .flat_map(|a| a.take(2))
    .any(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok())
}

pub fn ensure_winget_ready(usb_dir: Option<&Path>, dry_run: bool) -> Result<PathBuf, String> {
    if dry_run {
        return Ok(PathBuf::from("winget.exe"));
    }
    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    let _ = ps::command("Add-AppxPackage -RegisterByFamilyName -MainPackage 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe' -ErrorAction SilentlyContinue", ps::NO_ENV).output();
    for _ in 0..6 {
        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
        std::thread::sleep(Duration::from_secs(5));
    }

    if let Some(off) = usb_dir.map(|d| d.join("offline")).filter(|d| d.is_dir()) {
        if let Ok(entries) = std::fs::read_dir(&off) {
            let (mut deps, mut bundles) = (Vec::new(), Vec::new());
            for p in entries.flatten().map(|e| e.path()) {
                match p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_lowercase)
                    .as_deref()
                {
                    Some("msixbundle") => bundles.push(p),
                    Some("appx" | "msix") => deps.push(p),
                    _ => {}
                }
            }
            for pkg in deps.iter().chain(bundles.iter()) {
                let _ = ps::command(ADD_APPX_SCRIPT, &[("BOOTSTICK_PACKAGE", pkg.as_os_str())])
                    .output();
            }
        }
    }
    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    if check_internet() {
        let tmp = std::env::temp_dir().join("Microsoft.DesktopAppInstaller.msixbundle");
        let _ = ps::command(GET_WINGET_SCRIPT, &[("BOOTSTICK_DEST", tmp.as_os_str())]).output();
        let _ = std::fs::remove_file(&tmp);
        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
    }
    Err("WinGet (Microsoft App Installer) is not available on this system and could not be registered automatically. Tip: Open Microsoft Store and update 'App Installer'.".into())
}

fn find_working_winget() -> Option<PathBuf> {
    find_winget_candidates().into_iter().find(|c| {
        hidden_command(&c.to_string_lossy())
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

pub fn install_winget_package(
    winget_exe: &Path,
    pkg_id: &str,
    name: &str,
    source: Option<&str>,
    loc: Option<&str>,
    non_elevated: bool,
    dry_run: bool,
) -> TaskOutcome {
    if dry_run {
        return TaskOutcome::ok(format!(
            "[Dry-Run] WinGet package '{name}' ({pkg_id}){} installed.",
            if non_elevated { " (unelevated)" } else { "" }
        ));
    }
    let mut args: Vec<String> = [
        "install",
        "--id",
        pkg_id,
        "--exact",
        "--silent",
        "--accept-source-agreements",
        "--accept-package-agreements",
        "--disable-interactivity",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    if let Some(s) = source {
        args.extend(["--source".into(), s.into()]);
    }
    if let Some(l) = loc.map(expand_env_vars).filter(|l| !l.trim().is_empty()) {
        args.extend(["--location".into(), l]);
    }

    let exe = winget_exe.to_string_lossy();
    let (mut unelev, mut msi_r, mut trans_r) = (non_elevated, 0u8, 0u8);
    loop {
        let (code, to, details) = if unelev {
            run_non_elevated(&exe, &args)
        } else {
            let mut cmd = hidden_command(&exe);
            cmd.args(&args);
            let o = run_with_timeout(cmd, PACKAGE_TIMEOUT, None);
            (o.exit_code, o.timed_out, o.combined_output())
        };
        if code == Some(MSI_BUSY) && msi_r < 2 {
            msi_r += 1;
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }
        if code == Some(WINGET_ADMIN_CONTEXT_PROHIBITED) && !unelev {
            unelev = true;
            continue;
        }
        let out = classify_exit_code(name, code, to, &details);
        if out.success || to || trans_r >= 1 {
            return out;
        }
        trans_r += 1;
        std::thread::sleep(Duration::from_secs(4));
    }
}

pub fn classify_exit_code(
    name: &str,
    code: Option<i32>,
    timed_out: bool,
    details: &str,
) -> TaskOutcome {
    if timed_out {
        return TaskOutcome::err(format!(
            "'{name}' aborted: timed out after 20 minutes (process terminated)."
        ));
    }
    match code {
        Some(0) => TaskOutcome::ok(format!("'{name}' installed successfully.")),
        Some(c) if c == WINGET_ALREADY_INSTALLED || c == WINGET_NO_UPDATE => {
            TaskOutcome::ok(format!("'{name}' is already installed / up to date."))
        }
        Some(c) if RESTART_CODES.contains(&c) => TaskOutcome::ok_restart(format!(
            "'{name}' installed (restart recommended when finished)."
        )),
        Some(c) => {
            let extra = winget_failure_detail(details)
                .map(|d| format!(" — {d}"))
                .unwrap_or_default();
            TaskOutcome::err(format!(
                "Installation of '{name}' failed (code {c} / 0x{:08X}){extra}",
                c as u32
            ))
        }
        None if details.lines().any(|l| l.trim() == "NOTSTARTED") => TaskOutcome::err(format!(
            "Windows Task Scheduler did not start the installer for '{name}' (non-elevated mode)."
        )),
        None => TaskOutcome::err(format!(
            "Installation of '{name}' ended without an exit code."
        )),
    }
}

fn run_non_elevated(program: &str, args: &[String]) -> (Option<i32>, bool, String) {
    let line = args
        .iter()
        .map(|a| quote_win32_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let out = run_with_timeout(
        ps::command(
            NON_ELEVATED_TASK_SCRIPT,
            &[
                ("BOOTSTICK_PROGRAM", program),
                ("BOOTSTICK_ARGS", line.as_str()),
            ],
        ),
        PACKAGE_TIMEOUT + Duration::from_secs(150),
        None,
    );
    if out.timed_out {
        return (None, true, "Timeout".into());
    }
    let text = out.combined_output();
    let (code, to) = parse_task_result(&text);
    (code, to, text)
}

pub fn expand_env_vars(input: &str) -> String {
    let (mut out, mut rest) = (String::new(), input);
    while let Some(s) = rest.find('%') {
        out.push_str(&rest[..s]);
        let after = &rest[s + 1..];
        if let Some(e) = after.find('%') {
            if let Ok(val) = Some(&after[..e])
                .filter(|n| !n.is_empty())
                .ok_or(())
                .and_then(|n| std::env::var(n).map_err(|_| ()))
            {
                out.push_str(&val);
                rest = &after[e + 1..];
                continue;
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    out
}

pub fn winget_failure_detail(output: &str) -> Option<String> {
    output
        .split(['\n', '\r'])
        .map(str::trim)
        .rfind(|l| {
            !l.is_empty()
                && !l
                    .chars()
                    .all(|c| matches!(c, '-' | '\\' | '|' | '/' | ' ' | '█' | '▒' | '░'))
                && !l.contains('█')
                && !l.contains('▒')
                && !l.starts_with("RESULT:")
        })
        .map(|l| l.chars().take(160).collect())
}

pub fn parse_task_result(stdout: &str) -> (Option<i32>, bool) {
    for line in stdout.lines().rev().map(str::trim) {
        if line == "TIMEOUT" {
            return (None, true);
        }
        if line == "NOTSTARTED" {
            return (None, false);
        }
        if let Some(u) = line
            .strip_prefix("RESULT:")
            .and_then(|r| r.trim().parse::<u32>().ok())
        {
            return (Some(u as i32), false);
        }
    }
    (None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winget_env_details_exit_codes_and_scripts_work() {
        let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();
        if !pf86.is_empty() {
            assert_eq!(
                expand_env_vars(r"%PROGRAMFILES(X86)%\Battle.net"),
                format!(r"{pf86}\Battle.net")
            );
            assert_eq!(
                expand_env_vars(r"100% of %PROGRAMFILES(X86)%\X"),
                format!(r"100% of {pf86}\X")
            );
        }
        assert_eq!(
            expand_env_vars("%BOOTSTICK_UNKNOWN_VAR%\\x"),
            "%BOOTSTICK_UNKNOWN_VAR%\\x"
        );
        assert_eq!(expand_env_vars("100% sure"), "100% sure");

        let out = "   - \r  ██████▒▒▒▒  1.00 MB\r\nEs wurde kein Paket gefunden.\r\nRESULT:2316632084\r\n";
        assert_eq!(
            winget_failure_detail(out).as_deref(),
            Some("Es wurde kein Paket gefunden.")
        );
        assert_eq!(winget_failure_detail("  -  \r  \\  \r\n"), None);

        let (c, to) = parse_task_result("RESULT:2316632161\n");
        assert!(
            !to && c == Some(WINGET_ALREADY_INSTALLED)
                && classify_exit_code("Spotify", c, to, "").success
        );
        let (c2, to2) = parse_task_result("RESULT:2147942402\n");
        assert!(!to2 && !classify_exit_code("Spotify", c2, to2, "").success);
        assert_eq!(parse_task_result("TIMEOUT\n"), (None, true));
        assert_eq!(parse_task_result("NOTSTARTED\n"), (None, false));
        let ns = classify_exit_code("Spotify", None, false, "NOTSTARTED");
        assert!(!ns.success && ns.message.contains("did not start"));
        for rc in [3010, -1_978_334_967] {
            let o = classify_exit_code("App", Some(rc), false, "");
            assert!(o.success && o.restart_recommended);
        }

        for s in [ADD_APPX_SCRIPT, GET_WINGET_SCRIPT, NON_ELEVATED_TASK_SCRIPT] {
            assert!(s.contains("$env:BOOTSTICK_"));
        }
        for n in [
            "$ErrorActionPreference = 'Stop'",
            "-Execute $env:BOOTSTICK_PROGRAM",
            "-Argument $env:BOOTSTICK_ARGS",
            "'Queued'",
            "267011",
            "$startDeadline = (Get-Date).AddSeconds(60)",
            "-AllowStartIfOnBatteries",
            "-Settings $settings",
            "Missing LastTaskResult",
        ] {
            assert!(NON_ELEVATED_TASK_SCRIPT.contains(n), "missing {n}");
        }
    }
}
