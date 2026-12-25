//! Entry point for `bootstick-agent`, the automated Windows post-install agent.
//!
//! Runs in two phases invoked by `autounattend.xml` and the logon scheduled task:
//! - `--phase specialize`: offline system preparation during Windows Setup (never blocks Setup).
//! - `--phase first-logon`: interactive GUI (or console fallback / `--headless`) post-install runner.

// Release builds are GUI programs: no black console window behind the agent window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod leave;
mod locator;
mod report;
mod state;
mod tasks;
mod ui;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use clap::{Parser, ValueEnum};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Console::{AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONINFORMATION, MB_OK,
    SW_RESTORE,
};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::{is_elevated, relaunch_elevated, to_wide_z, OwnedHandle};

use crate::locator::{AgentPaths, PROGRAM_DATA_DIR};
use crate::report::{TaskRecord, TaskStatus};
use crate::tasks::{apply_task_update, AgentEvent, RunControl};
use crate::ui::StartMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Phase {
    Specialize,
    FirstLogon,
    /// Opened later from the stick (or the Start menu while something is still missing): finish, add
    /// apps or change settings.
    Manage,
}

#[derive(Debug, Parser)]
#[command(
    name = "bootstick-agent",
    version,
    about = "Automated Post-Install Agent for Windows 11"
)]
struct Cli {
    /// Execution phase; always passed by Windows Setup and the logon task. Without it (e.g. a
    /// double-click in Explorer) the agent only shows a notice and changes nothing.
    #[arg(long, value_enum)]
    phase: Option<Phase>,
    /// Optional explicit path to bootstick-config.json (for testing / Dry-Run)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Simulates all steps without making system changes
    #[arg(long, default_value_t = false)]
    dry_run: bool,
    /// Runs first-logon without a GUI window (e.g. for automated tests)
    #[arg(long, default_value_t = false)]
    headless: bool,
}

const NOT_FOR_MANUAL_START: &str = "This PC was not set up with this stick, so there is nothing to change here.\n\nNothing was changed on this PC.\n\nTo create a stick, open BootstickMaker.exe instead.";

/// Returns the phase to run, or `None` when the agent was opened without an explicit `--phase`.
///
/// A plain double-click must never start the setup: with a finished stick plugged in, the agent
/// would find its config and set up the PC the stick was created on. Dry-runs change nothing and
/// may omit the phase. On a PC that was set up with this stick (`known_pc`) the window opens and
/// waits for the user.
fn resolve_phase(phase: Option<Phase>, dry_run: bool, known_pc: bool) -> Option<Phase> {
    phase
        .or(dry_run.then_some(Phase::FirstLogon))
        .or(known_pc.then_some(Phase::Manage))
}

/// True for `C:\ProgramData\Bootstick\bootstick-agent.exe` with its saved setup next to it.
fn is_installed_copy() -> bool {
    std::env::current_exe().is_ok_and(|e| {
        e.parent()
            .is_some_and(|d| d.to_string_lossy().eq_ignore_ascii_case(PROGRAM_DATA_DIR))
    }) && Path::new(PROGRAM_DATA_DIR)
        .join("bootstick-config.json")
        .is_file()
}

/// Brings the window that is already open to the front.
fn show_open_window() {
    let title = to_wide_z(ui::WINDOW_TITLE);
    // SAFETY: `title` is NUL-terminated and outlives the call; a stale window handle only makes
    // the following calls fail.
    unsafe {
        if let Ok(w) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
            let _ = ShowWindow(w, SW_RESTORE);
            let _ = SetForegroundWindow(w);
        }
    }
}

fn show_manual_start_notice() {
    let (text, title) = (
        to_wide_z(NOT_FOR_MANUAL_START),
        to_wide_z("Bootstick Setup"),
    );
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the blocking call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Writes a diagnostic log file inside `work_dir` unless running in `dry_run` mode.
pub(crate) fn write_work_log(work_dir: &Path, filename: &str, content: &str, dry_run: bool) {
    if !dry_run {
        let _ = std::fs::create_dir_all(work_dir);
        let _ = std::fs::write(work_dir.join(filename), content);
    }
}

/// Unified console runner used by both `--headless` (`interactive = false`) and the automatic
/// GUI-error fallback (`interactive = true`).
fn run_console(
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    interactive: bool,
) {
    let (mut recs, mut retry) = (Vec::<TaskRecord>::new(), None::<Vec<TaskRecord>>);
    loop {
        let (tx, rx) = mpsc::channel();
        let (p, c, cat, prev) = (
            paths.clone(),
            config.clone(),
            catalogs.clone(),
            retry.take(),
        );
        let worker = std::thread::spawn(move || {
            let ctl = RunControl::default();
            tasks::run_first_logon(&p, &c, &cat, dry_run, prev.as_deref(), &ctl, &tx)
        });
        let mut rep = None;
        while let Ok(ev) = rx.recv() {
            match ev {
                AgentEvent::InitTasks(l) => recs = l,
                AgentEvent::TaskUpdated {
                    id,
                    status,
                    detail,
                    restart_recommended,
                } => apply_task_update(&mut recs, &id, status, detail, restart_recommended),
                AgentEvent::Log(l) => println!("{l}"),
                AgentEvent::Offline(_) | AgentEvent::TurnOffFailed(_) => {}
                AgentEvent::Finished { report_path } => {
                    rep = report_path;
                    break;
                }
            }
        }
        let _ = worker.join();
        if interactive && recs.iter().any(|r| r.status == TaskStatus::NoInternet) {
            print!("\nInternet connection required for remaining tasks. Please connect to Wi-Fi or Ethernet,\nthen press Enter to retry failed tasks (or type 's' + Enter to skip): ");
            let _ = io::stdout().flush();
            let mut input = String::new();
            if matches!(io::stdin().read_line(&mut input), Ok(n) if n > 0)
                && !matches!(input.trim().to_ascii_lowercase().as_str(), "s" | "skip")
            {
                retry = Some(recs.clone());
                continue;
            }
        }
        println!("Done! Report: {rep:?}");
        break;
    }
    if interactive {
        print!("\nAutomated setup finished. Press Enter to close this window...");
        let _ = io::stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
}

/// Attempts to create and hold a named Windows kernel mutex preventing two `first-logon` agent
/// instances from running concurrently (e.g. a logon scheduled task colliding with a manual launch).
///
/// Returns `Ok(Some(guard))` if acquired, `Ok(None)` if another instance already holds the mutex
/// (`ERROR_ALREADY_EXISTS` or `ERROR_ACCESS_DENIED` when another elevated/different-session instance
/// owns the existing mutex), or `Err(())` for other OS errors so the caller can fall back to `Local\`.
fn try_acquire_named_mutex(name: &str) -> Result<Option<OwnedHandle>, ()> {
    let w = to_wide_z(name);
    // SAFETY: `w` is a NUL-terminated UTF-16 buffer valid for the duration of `CreateMutexW`.
    // Any returned handle is immediately wrapped in `OwnedHandle` so it is closed on drop, and
    // `GetLastError` is read immediately after `CreateMutexW` on the same thread.
    unsafe {
        match CreateMutexW(None, false, PCWSTR(w.as_ptr())) {
            Ok(h) => {
                let g = OwnedHandle(h);
                Ok((GetLastError() != ERROR_ALREADY_EXISTS).then_some(g))
            }
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Ok(None),
            Err(_) => Err(()),
        }
    }
}

/// Returns `true` when the current Windows logon belongs to OOBE's temporary staging account
/// (`defaultuser0`, etc.). Running `first-logon` under `defaultuser0` would apply HKCU tweaks and
/// per-user apps to the wrong profile and prematurely remove the `BootstickPostInstall` task.
fn is_oobe_temp_user(u: &str) -> bool {
    u.trim()
        .to_ascii_lowercase()
        .strip_prefix("defaultuser")
        .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
}

/// Logs startup failures and exits cleanly (`0`) in `specialize` so Windows Setup is never aborted,
/// or exits non-zero (`1`) in `first-logon`.
fn handle_init_err(phase: Phase, dry_run: bool, msg: String) -> ! {
    eprintln!("{msg}");
    if phase == Phase::Specialize {
        write_work_log(
            Path::new(PROGRAM_DATA_DIR),
            "specialize_error.log",
            &format!("{msg}\n"),
            dry_run,
        );
        std::process::exit(0);
    }
    std::process::exit(1);
}

fn main() {
    // A GUI-subsystem program has no console of its own. When started from a console (cmd.exe,
    // PowerShell, `--headless` in tests, or the specialize `cmd /c` chain), attach to it so
    // `println!`/`eprintln!` and clap's help/errors stay visible.
    // SAFETY: `AttachConsole(ATTACH_PARENT_PROCESS)` takes no pointers and is safe to call at
    // process startup; failure simply indicates there is no parent console to attach to.
    let has_console = unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() };
    let cli = Cli::parse();
    let stick_config = leave::config_next_to_program();
    let known_pc = is_installed_copy() || stick_config.is_some();
    let Some(phase) = resolve_phase(cli.phase, cli.dry_run, known_pc) else {
        eprintln!("{NOT_FOR_MANUAL_START}");
        if !cli.headless {
            show_manual_start_notice();
        }
        std::process::exit(2);
    };
    if phase == Phase::Manage && !cli.dry_run {
        // Without the saved setup of this PC there is nothing to manage.
        if !known_pc {
            if !cli.headless {
                show_manual_start_notice();
            }
            std::process::exit(2);
        }
        if !is_elevated() {
            // Declined: simply do nothing.
            let _ = relaunch_elevated(&["--phase".into(), "manage".into()]);
            return;
        }
    }
    let catalogs = CatalogBundle::load().unwrap_or_else(|e| {
        handle_init_err(phase, cli.dry_run, format!("Failed to load catalogs: {e}"))
    });
    let config_file = cli
        .config
        .or(stick_config.filter(|_| phase == Phase::Manage));
    let mut paths = locator::discover_paths(config_file.as_deref())
        .unwrap_or_else(|e| handle_init_err(phase, cli.dry_run, e));
    let config =
        locator::load_config(&paths).unwrap_or_else(|e| handle_init_err(phase, cli.dry_run, e));
    // Only ever use (and later sanitize) the stick this setup was actually built from.
    paths.usb_bootstick_dir =
        locator::matching_usb_dir(paths.usb_bootstick_dir.take(), &config.build_id);

    match phase {
        Phase::Specialize => {
            // Never abort Windows Setup in the specialize phase: log errors and ALWAYS return exit code 0!
            if let Err(e) = tasks::run_specialize(&paths, &config, &catalogs, cli.dry_run) {
                eprintln!("specialize phase warning: {e}");
                write_work_log(
                    &paths.work_dir,
                    "specialize_error.log",
                    &format!("specialize phase error (Windows Setup was not blocked): {e}"),
                    cli.dry_run,
                );
            }
        }
        Phase::FirstLogon | Phase::Manage => {
            let mut _guard = None;
            // VM-verified: skip OOBE temporary defaultuser* sessions and serialize duplicate launches via named mutex.
            if !cli.dry_run {
                let user = std::env::var("USERNAME").unwrap_or_default();
                if is_oobe_temp_user(&user) {
                    write_work_log(&paths.work_dir, "agent_oobe_skip.log", &format!("Skipped first-logon under OOBE temporary account '{user}'; waiting for real user logon.\n"), false);
                    return;
                }
                for name in [
                    r"Global\BootstickAgentFirstLogon",
                    r"Local\BootstickAgentFirstLogon",
                ] {
                    match try_acquire_named_mutex(name) {
                        Ok(Some(g)) => {
                            _guard = Some(g);
                            break;
                        }
                        Ok(None) => {
                            if phase == Phase::Manage {
                                show_open_window();
                                return;
                            }
                            write_work_log(&paths.work_dir, "agent_duplicate_skip.log", "Skipped duplicate first-logon launch because another Bootstick Agent instance is already running.\n", false);
                            return;
                        }
                        Err(()) => continue,
                    }
                }
            }
            let mode = if phase == Phase::Manage {
                StartMode::Manage
            } else {
                StartMode::Setup
            };
            if cli.headless {
                run_console(paths.clone(), config, catalogs, cli.dry_run, false);
            } else if let Err(e) = ui::launch_agent_ui(
                paths.clone(),
                config.clone(),
                catalogs.clone(),
                cli.dry_run,
                mode,
            ) {
                write_work_log(
                    &paths.work_dir,
                    "agent_gui_error.log",
                    &format!("{e}\n"),
                    cli.dry_run,
                );
                // Ensure a visible console window exists for the GUI-failure fallback so the user
                // can watch setup progress and respond to prompts instead of failing silently.
                if !has_console {
                    // SAFETY: `AllocConsole` takes no pointers and is only called when no console
                    // is attached (`!has_console`).
                    unsafe {
                        let _ = AllocConsole();
                    }
                }
                eprintln!("Notice: Could not open setup GUI ({e}).\nContinuing automated setup in console mode...\n");
                run_console(paths.clone(), config, catalogs, cli.dry_run, true);
            }
            if !cli.dry_run {
                tasks::autostart::resume_all();
            }
            if !cli.dry_run
                && paths.on_this_pc()
                && state::AgentState::load(&paths.work_dir).leaving
            {
                leave::finish(&paths.work_dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_oobe_temp_user, resolve_phase, try_acquire_named_mutex, Cli, Phase};
    use clap::Parser;

    #[test]
    fn double_click_without_phase_never_starts_the_setup() {
        let phase = |args: &[&str]| {
            let cli = Cli::parse_from(std::iter::once(&"bootstick-agent.exe").chain(args));
            resolve_phase(cli.phase, cli.dry_run, false)
        };
        assert_eq!(phase(&[]), None);
        assert_eq!(phase(&["--headless"]), None);
        assert_eq!(phase(&["--config", "x.json"]), None);
        assert_eq!(phase(&["--dry-run"]), Some(Phase::FirstLogon));
        // Exactly how autounattend.xml, stage.cmd and the logon tasks start the agent
        assert_eq!(phase(&["--phase", "first-logon"]), Some(Phase::FirstLogon));
        assert_eq!(phase(&["--phase", "specialize"]), Some(Phase::Specialize));
        // Start menu entry on the new PC, and a double-click on the installed copy
        assert_eq!(phase(&["--phase", "manage"]), Some(Phase::Manage));
        assert_eq!(resolve_phase(None, false, true), Some(Phase::Manage));
    }

    #[test]
    fn recognizes_oobe_defaultuser_accounts_only() {
        for ok in ["defaultuser0", "DEFAULTUSER0", " defaultuser1 "] {
            assert!(is_oobe_temp_user(ok));
        }
        for bad in ["defaultuser", "User", "Alice", ""] {
            assert!(!is_oobe_temp_user(bad));
        }
    }

    #[test]
    fn named_mutex_blocks_second_concurrent_instance_and_releases_on_drop() {
        let name = format!(r"Local\BootstickTestMutex_{}", std::process::id());
        let first = try_acquire_named_mutex(&name)
            .expect("first mutex creation must succeed")
            .expect("first instance must acquire lock");
        assert!(
            try_acquire_named_mutex(&name)
                .expect("second check must succeed without OS error")
                .is_none(),
            "second concurrent instance must be blocked while first holds the mutex"
        );
        drop(first);
        assert!(
            try_acquire_named_mutex(&name)
                .expect("re-acquiring after drop must succeed")
                .is_some(),
            "lock must be free again after guard drop"
        );
    }
}
