//! WinGet (`winget.exe`) readiness checks, offline/online App Installer bootstrapping,
//! elevated and non-elevated (`RunLevel Limited`) package installation, and exit-code classification.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::tasks::TaskOutcome;
use bootstick_core::system::{
    find_winget_candidates, hidden_command, ps, quote_win32_arg, run_with_timeout,
};

/// WinGet: package already installed (`APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED`).
pub const WINGET_ALREADY_INSTALLED: i32 = 0x8A15_0061_u32 as i32;
/// WinGet: no applicable update found (`APPINSTALLER_CLI_ERROR_UPDATE_NOT_APPLICABLE`).
pub const WINGET_NO_UPDATE: i32 = 0x8A15_002B_u32 as i32;
/// WinGet codes for "not allowed as administrator": the installer refuses to run elevated
/// (`APPINSTALLER_CLI_ERROR_INSTALLER_PROHIBITS_ELEVATION`), or the installed per-user package
/// cannot be changed while elevated (`APPINSTALLER_CLI_ERROR_ADMIN_CONTEXT_ACTION_PROHIBITED`).
const ELEVATION_REJECTED_CODES: [i32; 2] = [0x8A15_0056_u32 as i32, 0x8A15_007D_u32 as i32];
/// Another installation is already in progress: WinGet's own code
/// (`APPINSTALLER_CLI_ERROR_INSTALL_INSTALL_IN_PROGRESS`, which it reports instead of the raw
/// Windows Installer code) and Windows Installer's `ERROR_INSTALL_ALREADY_RUNNING`.
const INSTALL_BUSY_CODES: [i32; 2] = [0x8A15_0102_u32 as i32, 1618];
/// Exit codes indicating success with a recommended reboot (MSI + WinGet reboot codes).
pub const RESTART_CODES: [i32; 4] = [3010, 1641, -1_978_334_967, -1_978_334_965];
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Upper bound for each step that gets WinGet itself ready.
const BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Installs one AppX/MSIX package; the path is passed as `$env:BOOTSTICK_PACKAGE` (never
/// interpolated, so paths with `'` such as `C:\Users\O'Brien\...` work).
const ADD_APPX_SCRIPT: &str =
    "Add-AppxPackage -Path $env:BOOTSTICK_PACKAGE -ErrorAction SilentlyContinue";

/// Downloads and installs the official App Installer bundle to `$env:BOOTSTICK_DEST`.
const GET_WINGET_SCRIPT: &str = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri 'https://aka.ms/getwinget' -OutFile $env:BOOTSTICK_DEST -UseBasicParsing; Add-AppxPackage -Path $env:BOOTSTICK_DEST -ErrorAction Stop";

/// Runs `$env:BOOTSTICK_PROGRAM $env:BOOTSTICK_ARGS` as a temporary interactive task with
/// `RunLevel Limited` and reports `RESULT:<uint32>`, `TIMEOUT`, or `NOTSTARTED`.
///
/// VM-verified behaviors:
/// - `$ErrorActionPreference = 'Stop'` ensures registration/query failures abort loudly instead
///   of silently proceeding.
/// - On a busy system the task can remain `Queued` (or `Ready` with `267011 = SCHED_S_TASK_HAS_NOT_RUN`)
///   shortly after `Start-ScheduledTask`, so we wait up to 60 s for it to actually start.
/// - If still `Queued` after the wait, reports `NOTSTARTED`; if still `Running` after 20 min,
///   stops the task and reports `TIMEOUT`.
/// - Refuses a missing/`$null` `LastTaskResult` (throws instead of coercing `$null` to `0`).
/// - The program is resolved to its full path first: Task Scheduler does not search the per-user
///   `PATH` entry `%LOCALAPPDATA%\Microsoft\WindowsApps`, so a bare `winget.exe` ends in `0x80070002`.
/// - Task Scheduler gives console programs a visible window. `conhost.exe --headless` prevents that
///   but always exits with 0, so a small wrapper inside it writes the real exit code to a file.
/// - Battery settings are explicit because Task Scheduler's default refuses to start on battery.
const NON_ELEVATED_TASK_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$n = 'BootstickUserInstall-' + [guid]::NewGuid().ToString('N')
$exe = (Get-Command $env:BOOTSTICK_PROGRAM -CommandType Application | Select-Object -First 1).Source
$f = Join-Path ([IO.Path]::GetTempPath()) "$n.txt"
$q = { param($v) "'" + $v.Replace("'", "''") + "'" }
$run = '$i = New-Object Diagnostics.ProcessStartInfo ' + (& $q $exe) + ', ' + (& $q $env:BOOTSTICK_ARGS) + '; $i.UseShellExecute = $false; $p = [Diagnostics.Process]::Start($i); $p.WaitForExit(); $f = ' + (& $q $f) + '; [IO.File]::WriteAllText("$f.tmp", [string]$p.ExitCode); [IO.File]::Move("$f.tmp", $f)'
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($run))
$sys = [Environment]::SystemDirectory
$a = New-ScheduledTaskAction -Execute "$sys\conhost.exe" -Argument "--headless `"$sys\WindowsPowerShell\v1.0\powershell.exe`" -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $enc"
$p = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName $n -Action $a -Principal $p -Settings $settings | Out-Null
try {
 Start-ScheduledTask -TaskName $n
 $startDeadline = (Get-Date).AddSeconds(60)
 do { Start-Sleep -Seconds 2; $st = (Get-ScheduledTask -TaskName $n).State; $r = (Get-ScheduledTaskInfo -TaskName $n).LastTaskResult } while ((($st -eq 'Queued') -or ($st -eq 'Ready' -and $r -eq 267011)) -and (Get-Date) -lt $startDeadline)
 $dl = (Get-Date).AddMinutes(20)
 while (-not (Test-Path -LiteralPath $f) -and (Get-ScheduledTask -TaskName $n).State -eq 'Running' -and (Get-Date) -lt $dl) { Start-Sleep -Seconds 3 }
 $st = (Get-ScheduledTask -TaskName $n).State
 if (Test-Path -LiteralPath $f) { $c = [int][IO.File]::ReadAllText($f); Write-Output "RESULT:$([BitConverter]::ToUInt32([BitConverter]::GetBytes($c), 0))" }
 elseif ($st -eq 'Running') { Stop-ScheduledTask -TaskName $n -ErrorAction SilentlyContinue; Write-Output 'TIMEOUT' }
 elseif ($st -eq 'Queued') { Stop-ScheduledTask -TaskName $n -ErrorAction SilentlyContinue; Write-Output 'NOTSTARTED' }
 else {
  $i = Get-ScheduledTaskInfo -TaskName $n
  if ($null -eq $i -or $null -eq $i.LastTaskResult) { throw 'Missing LastTaskResult' }
  $r = [uint32]$i.LastTaskResult
  if ($r -eq 267011) { Write-Output 'NOTSTARTED' } elseif ($r -eq 0) { throw 'Missing exit code' } else { Write-Output "RESULT:$r" }
 }
} finally { Unregister-ScheduledTask -TaskName $n -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; Remove-Item -LiteralPath $f, "$f.tmp" -ErrorAction SilentlyContinue }"#;

/// Checks whether the machine has working outbound TCP/443 connectivity (needed for WinGet
/// and Windows Update).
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

/// Ensures `winget.exe` is registered and usable on fresh Windows 11 installations:
/// 1. Force-registers the built-in App Installer package (handles async OOBE registration).
/// 2. Installs optional offline `.appx`/`.msix` dependencies and `.msixbundle` from `offline/`.
/// 3. Falls back to downloading the official bundle from `https://aka.ms/getwinget`.
pub fn ensure_winget_ready(usb_dir: Option<&Path>, dry_run: bool) -> Result<PathBuf, String> {
    if dry_run {
        return Ok(PathBuf::from("winget.exe"));
    }
    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    // Step 1: Force-register built-in App Installer (solves Win11 async OOBE registration).
    let register = ps::command("Add-AppxPackage -RegisterByFamilyName -MainPackage 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe' -ErrorAction SilentlyContinue", ps::NO_ENV);
    run_with_timeout(register, BOOTSTRAP_TIMEOUT, None);
    // App Installer registration can take several seconds after first login.
    for _ in 0..6 {
        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
        std::thread::sleep(Duration::from_secs(5));
    }

    // Step 2: Install optional bundled offline AppInstaller packages (dependencies first, then bundles).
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
                let add = ps::command(ADD_APPX_SCRIPT, &[("BOOTSTICK_PACKAGE", pkg.as_os_str())]);
                run_with_timeout(add, BOOTSTRAP_TIMEOUT, None);
            }
        }
    }
    if let Some(p) = find_working_winget() {
        return Ok(p);
    }

    // Step 3: Online download fallback from official Microsoft aka.ms/getwinget.
    if check_internet() {
        let tmp = std::env::temp_dir().join("Microsoft.DesktopAppInstaller.msixbundle");
        let get = ps::command(GET_WINGET_SCRIPT, &[("BOOTSTICK_DEST", tmp.as_os_str())]);
        run_with_timeout(get, BOOTSTRAP_TIMEOUT, None);
        let _ = std::fs::remove_file(&tmp);
        if let Some(p) = find_working_winget() {
            return Ok(p);
        }
    }
    Err("WinGet (Microsoft App Installer) is not available on this system and could not be registered automatically. Tip: Open Microsoft Store and update 'App Installer'.".into())
}

fn find_working_winget() -> Option<PathBuf> {
    find_winget_candidates().into_iter().find(|c| {
        let mut cmd = hidden_command(&c.to_string_lossy());
        cmd.arg("--version");
        run_with_timeout(cmd, Duration::from_secs(60), None).success()
    })
}

/// Many installers open their app at the end. Its window would cover the setup, and some apps even
/// ask for permissions then. Closes every window that belongs to a program whose Start menu entry was
/// just created. `BOOTSTICK_APP` names a process that also has to go when it runs without a window.
/// Services, installers and everything that was already open stay untouched.
const CLOSE_OPENED_APPS_SCRIPT: &str = r#"
$since = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$env:BOOTSTICK_SINCE).LocalDateTime
$until = Get-Date
$session = (Get-Process -Id $PID).SessionId
$shell = New-Object -ComObject WScript.Shell
$shared = @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:LOCALAPPDATA, "$env:LOCALAPPDATA\Programs", $env:APPDATA, $env:ProgramData)
$folders = @(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:ProgramData\Microsoft\Windows\Start Menu" -Recurse -Filter *.lnk -ErrorAction SilentlyContinue |
    Where-Object { $_.CreationTime -ge $since -and $_.CreationTime -le $until } |
    ForEach-Object { $shell.CreateShortcut($_.FullName).TargetPath } | Where-Object { $_ -match '^[A-Za-z]:\\.+\\' } |
    ForEach-Object { Split-Path $_ } | Where-Object { $_ -notin $shared -and -not "$_\".StartsWith("$env:SystemRoot\", 'OrdinalIgnoreCase') } |
    Select-Object -Unique)
if (-not $folders -and -not $env:BOOTSTICK_APP) { return }
$end = $until.AddSeconds(45)
while ((Get-Date) -lt $end) {
    Get-Process -ErrorAction SilentlyContinue | Where-Object {
        $p = $_
        $p.SessionId -eq $session -and $p.Id -ne $PID -and
        (($env:BOOTSTICK_APP -and $p.Name -eq $env:BOOTSTICK_APP) -or
            ($p.MainWindowHandle -ne 0 -and $p.Path -and ($folders | Where-Object { $p.Path.StartsWith("$_\", 'OrdinalIgnoreCase') }))) -and
        $p.StartTime -ge $since -and $p.StartTime -lt (Get-Date).AddSeconds(-4)
    } | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}"#;

/// Closes apps that opened themselves after an installation that began at `since`; runs next to the
/// following steps.
pub fn close_opened_apps(
    since: SystemTime,
    process: Option<String>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let since = since
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
            .to_string();
        let env = [
            ("BOOTSTICK_SINCE", since),
            ("BOOTSTICK_APP", process.unwrap_or_default()),
        ];
        let _ = ps::command(CLOSE_OPENED_APPS_SCRIPT, &env).output();
    })
}

/// Installs a single WinGet package with:
/// - 20-minute timeout + full process-tree kill on hang
/// - `run_non_elevated` (`RunLevel Limited` Scheduled Task) for apps like Spotify that reject admin
/// - Automatic fallback to non-elevated mode on [`ELEVATION_REJECTED_CODES`]
/// - Bounded retries: up to 2 waits/retries on [`INSTALL_BUSY_CODES`] and 1 retry on transient error
/// - Accurate classification of already-installed & reboot-required codes
#[allow(clippy::too_many_arguments)]
pub fn install_winget_package(
    winget_exe: &Path,
    pkg_id: &str,
    name: &str,
    source: Option<&str>,
    loc: Option<&str>,
    installer_type: Option<&str>,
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
    if let Some(t) = installer_type {
        args.extend(["--installer-type".into(), t.into()]);
    }

    let exe = winget_exe.to_string_lossy();
    install_with_retries(
        name,
        non_elevated,
        |unelevated| {
            if unelevated {
                return run_non_elevated(&exe, &args);
            }
            let mut cmd = hidden_command(&exe);
            cmd.args(&args);
            let o = run_with_timeout(cmd, PACKAGE_TIMEOUT, None);
            (o.exit_code, o.timed_out, o.combined_output())
        },
        std::thread::sleep,
    )
}

/// Retry policy of [`install_winget_package`]. `run(unelevated)` performs one install attempt and
/// returns `(exit_code, timed_out, output)`.
fn install_with_retries(
    name: &str,
    non_elevated: bool,
    mut run: impl FnMut(bool) -> (Option<i32>, bool, String),
    mut wait: impl FnMut(Duration),
) -> TaskOutcome {
    let (mut unelev, mut busy_r, mut trans_r) = (non_elevated, 0u8, 0u8);
    loop {
        let (code, to, details) = run(unelev);
        if code.is_some_and(|c| INSTALL_BUSY_CODES.contains(&c)) && busy_r < 2 {
            busy_r += 1;
            wait(Duration::from_secs(30));
            continue;
        }
        // Switch to the non-elevated Scheduled Task when the package refuses administrator rights.
        if code.is_some_and(|c| ELEVATION_REJECTED_CODES.contains(&c)) && !unelev {
            unelev = true;
            continue;
        }
        let out = classify_exit_code(name, code, to, &details);
        if out.success || to || trans_r >= 1 {
            return out;
        }
        // Single retry on transient non-timeout error.
        trans_r += 1;
        wait(Duration::from_secs(4));
    }
}

/// Classifies a WinGet exit code, timeout flag, and captured output into a [`TaskOutcome`].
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

/// Runs a WinGet installer WITHOUT Administrator privileges via a temporary interactive
/// Scheduled Task (`RunLevel Limited`). Required by installers like Spotify.
/// Emits `RESULT:<uint32>`, `TIMEOUT`, or `NOTSTARTED` over stdout to avoid PowerShell 5.1's
/// `exit $uint32 -> 0` bug.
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

/// Expands `%NAME%` environment variables (case-insensitive on Windows); unknown names and
/// unmatched `%` characters stay as-is.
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

/// Extracts the last meaningful line of WinGet output (its actual error message), skipping the
/// spinner (`-`, `\`, `|`, `/`), progress bars, and `RESULT:` markers.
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

/// Parses the `RESULT:<uint32>`, `TIMEOUT`, or `NOTSTARTED` marker line emitted by
/// [`NON_ELEVATED_TASK_SCRIPT`].
pub fn parse_task_result(stdout: &str) -> (Option<i32>, bool) {
    for line in stdout.lines().rev().map(str::trim) {
        if line == "TIMEOUT" {
            return (None, true);
        }
        if line == "NOTSTARTED" {
            // Task Scheduler never ran the task: no exit code, but not a timeout either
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
    fn expands_env_vars_for_install_location() {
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
        assert_eq!(expand_env_vars("C:\\plain"), "C:\\plain");
        assert_eq!(expand_env_vars("100% sure"), "100% sure");
    }

    #[test]
    fn failure_detail_skips_spinner_and_progress_noise() {
        let out = "   - \r  ██████▒▒▒▒  1.00 MB\r\nEs wurde kein Paket gefunden.\r\nRESULT:2316632084\r\n";
        assert_eq!(
            winget_failure_detail(out).as_deref(),
            Some("Es wurde kein Paket gefunden.")
        );
        assert_eq!(winget_failure_detail("  -  \r  \\  \r\n"), None);
    }

    #[test]
    fn parses_uint32_winget_results_without_ps51_zero_bug() {
        // 0x8A150061 = 2316632161 (already installed)
        let (c, to) = parse_task_result("RESULT:2316632161\n");
        assert!(!to);
        assert_eq!(c, Some(WINGET_ALREADY_INSTALLED));
        assert!(classify_exit_code("Spotify", c, to, "").success);

        // 0x80070002 = 2147942402 (file not found -> must stay FAILED, never 0!)
        let (c2, to2) = parse_task_result("RESULT:2147942402\n");
        assert!(!to2);
        assert!(!classify_exit_code("Spotify", c2, to2, "").success);

        // Timeout
        assert_eq!(parse_task_result("TIMEOUT\n"), (None, true));
        assert!(!classify_exit_code("Spotify", None, true, "").success);

        // Task never started -> failure, not reported as a timeout
        assert_eq!(parse_task_result("NOTSTARTED\n"), (None, false));
        let ns = classify_exit_code("Spotify", None, false, "NOTSTARTED");
        assert!(!ns.success);
        assert!(ns.message.contains("did not start"));

        // Reboot required (3010 + WinGet reboot codes)
        for rc in [3010, -1_978_334_967] {
            let o = classify_exit_code("App", Some(rc), false, "");
            assert!(o.success);
            assert!(o.restart_recommended);
        }
    }

    /// Replays `codes` as successive exit codes; returns the outcome, the elevation mode of every
    /// attempt, and the waits in seconds.
    fn replay(codes: &[i32]) -> (TaskOutcome, Vec<bool>, Vec<u64>) {
        let (mut modes, mut waits, mut next) = (Vec::new(), Vec::new(), codes.iter());
        let out = install_with_retries(
            "App",
            false,
            |unelevated| {
                modes.push(unelevated);
                let code = *next.next().expect("no further attempt expected");
                (Some(code), false, String::new())
            },
            |d| waits.push(d.as_secs()),
        );
        (out, modes, waits)
    }

    #[test]
    fn switches_to_non_elevated_when_the_installer_refuses_admin_rights() {
        // Values as printed by `winget error 0x8A150056` / `0x8A15007D`
        for code in [-1_978_335_146, -1_978_335_107] {
            let (out, modes, waits) = replay(&[code, 0]);
            assert!(out.success);
            assert_eq!(modes, [false, true]);
            assert!(waits.is_empty());
        }
    }

    #[test]
    fn waits_for_another_running_installation_before_giving_up() {
        // WinGet reports 0x8A150102 instead of Windows Installer's raw 1618.
        for busy in [-1_978_334_974, 1618] {
            let (out, modes, waits) = replay(&[busy, busy, 0]);
            assert!(out.success);
            assert_eq!(modes.len(), 3);
            assert_eq!(waits, [30, 30]);

            let (out, _, waits) = replay(&[busy; 4]);
            assert!(!out.success);
            assert_eq!(waits, [30, 30, 4]);
        }
    }

    /// Runs the real Task Scheduler script against the installed WinGet (changes nothing):
    /// `cargo test -p bootstick-agent -- --ignored task_scheduler`
    #[test]
    #[ignore = "registers a temporary scheduled task and needs WinGet"]
    fn task_scheduler_finds_winget_without_a_full_path() {
        let (code, timed_out, text) = run_non_elevated("winget.exe", &["--version".into()]);
        assert_eq!((code, timed_out), (Some(0), false), "{text}");
    }

    /// `cargo test -p bootstick-agent -- --ignored task_scheduler`
    #[test]
    #[ignore = "registers a temporary scheduled task"]
    fn task_scheduler_returns_the_real_exit_code() {
        for want in [5, -1_978_335_189] {
            let args = ["/c".into(), "exit".into(), want.to_string()];
            let (code, timed_out, text) = run_non_elevated("cmd.exe", &args);
            assert_eq!((code, timed_out), (Some(want), false), "{text}");
        }
    }

    #[test]
    fn powershell_scripts_take_values_from_environment_not_interpolation() {
        for s in [ADD_APPX_SCRIPT, GET_WINGET_SCRIPT, NON_ELEVATED_TASK_SCRIPT] {
            assert!(s.contains("$env:BOOTSTICK_"));
        }
        assert!(GET_WINGET_SCRIPT.contains("$ErrorActionPreference='Stop'"));
        for n in [
            "$ErrorActionPreference = 'Stop'",
            "Get-Command $env:BOOTSTICK_PROGRAM -CommandType Application",
            "conhost.exe",
            "--headless",
            "$env:BOOTSTICK_ARGS",
            "Missing exit code",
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
