// Release builds are GUI programs: no black console window behind the agent window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod locator;
mod report;
mod state;
mod tasks;
mod ui;

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc;

use clap::{Parser, ValueEnum};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;

use crate::locator::AgentPaths;
use crate::report::{TaskRecord, TaskStatus};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Phase {
    Specialize,
    FirstLogon,
}

#[derive(Debug, Parser)]
#[command(
    name = "bootstick-agent",
    version,
    about = "Automated Post-Install Agent for Windows 11"
)]
struct Cli {
    /// Execution phase during Windows Setup
    #[arg(long, value_enum, default_value_t = Phase::FirstLogon)]
    phase: Phase,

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

/// A GUI-subsystem program has no console of its own. When started from a console (cmd.exe,
/// PowerShell, `--headless` in tests or the specialize `cmd /c` chain), attach to it so
/// `println!`/`eprintln!` and clap's help/errors stay visible. Returns `true` if a parent
/// console was attached.
#[cfg(windows)]
fn attach_parent_console() -> bool {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

#[cfg(not(windows))]
fn attach_parent_console() -> bool {
    true
}

/// Ensures a visible console window exists for the GUI-failure fallback so the user can watch
/// setup progress and respond to prompts instead of `first-logon` failing silently.
#[cfg(windows)]
fn ensure_console(already_attached: bool) {
    if already_attached {
        return;
    }
    use windows::Win32::System::Console::AllocConsole;
    unsafe {
        let _ = AllocConsole();
    }
}

#[cfg(not(windows))]
fn ensure_console(_already_attached: bool) {}

/// Unified console runner used by BOTH `--headless` (`interactive = false`) and the automatic
/// GUI-error fallback (`interactive = true`).
fn run_console(
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    interactive: bool,
) {
    let mut records: Vec<TaskRecord> = Vec::new();
    let mut retry_from: Option<Vec<TaskRecord>> = None;

    loop {
        let (tx, rx) = mpsc::channel();
        let p = paths.clone();
        let c = config.clone();
        let cat = catalogs.clone();
        let prev = retry_from.take();

        let worker = std::thread::spawn(move || {
            tasks::run_first_logon(&p, &c, &cat, dry_run, prev.as_deref(), &tx);
        });

        let mut need_network_msg: Option<String> = None;
        let mut final_report: Option<PathBuf> = None;

        while let Ok(ev) = rx.recv() {
            match ev {
                tasks::AgentEvent::InitTasks(list) => records = list,
                tasks::AgentEvent::TaskUpdated { id, status, detail } => {
                    if let Some(r) = records.iter_mut().find(|r| r.id == id) {
                        r.status = status;
                        r.detail = detail;
                    }
                }
                tasks::AgentEvent::Log(line) => println!("{line}"),
                tasks::AgentEvent::NeedNetwork { message } => {
                    eprintln!("[NETWORK] {message}");
                    need_network_msg = Some(message);
                }
                tasks::AgentEvent::Finished { report_path } => {
                    final_report = report_path;
                    break;
                }
            }
        }
        let _ = worker.join();

        let has_failed = records.iter().any(|r| r.status == TaskStatus::Failed);
        if interactive && need_network_msg.is_some() && has_failed {
            println!();
            println!(
                "Internet connection required for remaining tasks. Please connect to Wi-Fi or Ethernet,"
            );
            print!("then press Enter to retry failed tasks (or type 's' + Enter to skip): ");
            let _ = io::stdout().flush();
            let mut input = String::new();
            if io::stdin().read_line(&mut input).is_ok() {
                let trimmed = input.trim();
                if !trimmed.eq_ignore_ascii_case("s") && !trimmed.eq_ignore_ascii_case("skip") {
                    retry_from = Some(records.clone());
                    continue;
                }
            }
        }

        println!("Done! Report: {:?}", final_report);
        break;
    }

    if interactive {
        println!();
        print!("Automated setup finished. Press Enter to close this window...");
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
}

/// Named kernel mutex preventing two `first-logon` agent instances from running concurrently
/// (e.g., if a logon scheduled task collides with a manual launch or rapid sign-out/sign-in).
const FIRST_LOGON_MUTEX_NAME: &str = r"Global\BootstickAgentFirstLogon";
const FIRST_LOGON_MUTEX_FALLBACK: &str = r"Local\BootstickAgentFirstLogon";

#[cfg(windows)]
struct SingleInstanceGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(not(windows))]
struct SingleInstanceGuard;

/// Attempts to create and hold a named Windows mutex.
/// Returns `Ok(Some(guard))` if acquired, `Ok(None)` if another instance already holds it,
/// or `Err(())` if creation failed (e.g., access denied on `Global\` without elevation).
#[cfg(windows)]
fn try_acquire_named_mutex(name: &str) -> Result<Option<SingleInstanceGuard>, ()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(wide.as_ptr())) else {
            return Err(());
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return Ok(None);
        }
        Ok(Some(SingleInstanceGuard(handle)))
    }
}

#[cfg(not(windows))]
fn try_acquire_named_mutex(_name: &str) -> Result<Option<SingleInstanceGuard>, ()> {
    Ok(Some(SingleInstanceGuard))
}

enum MutexOutcome {
    Acquired(SingleInstanceGuard),
    AlreadyRunning,
    Unavailable,
}

/// Acquires the global single-instance lock for `first-logon`, falling back to `Local\` if
/// `Global\` is denied. Returns `AlreadyRunning` ONLY when `ERROR_ALREADY_EXISTS` confirms
/// another agent instance is already active.
fn acquire_first_logon_mutex() -> MutexOutcome {
    match try_acquire_named_mutex(FIRST_LOGON_MUTEX_NAME) {
        Ok(Some(guard)) => MutexOutcome::Acquired(guard),
        Ok(None) => MutexOutcome::AlreadyRunning,
        Err(()) => match try_acquire_named_mutex(FIRST_LOGON_MUTEX_FALLBACK) {
            Ok(Some(guard)) => MutexOutcome::Acquired(guard),
            Ok(None) => MutexOutcome::AlreadyRunning,
            Err(()) => MutexOutcome::Unavailable,
        },
    }
}

/// Returns true when the current Windows logon belongs to OOBE's temporary staging account
/// (`defaultuser0`, etc.). Running `first-logon` under `defaultuser0` would apply HKCU tweaks and
/// per-user apps to the wrong profile and prematurely remove the `BootstickPostInstall` task.
fn is_oobe_temp_user(username: &str) -> bool {
    let lower = username.trim().to_ascii_lowercase();
    lower
        .strip_prefix("defaultuser")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

fn main() {
    let has_console = attach_parent_console();
    let cli = Cli::parse();

    let catalogs = match CatalogBundle::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Failed to load catalogs: {e}");
            std::process::exit(1);
        }
    };

    let mut paths = match locator::discover_paths(cli.config.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    let config = match locator::load_config(&paths) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    // Only ever use (and later sanitize) the stick this setup was actually built from
    paths.usb_bootstick_dir =
        locator::matching_usb_dir(paths.usb_bootstick_dir.take(), &config.build_id);

    match cli.phase {
        Phase::Specialize => {
            // Never abort Windows Setup in the specialize phase: log errors and ALWAYS return exit code 0!
            if let Err(e) = tasks::run_specialize(&paths, &config, &catalogs, cli.dry_run) {
                eprintln!("specialize phase warning: {e}");
                if !cli.dry_run {
                    let _ = std::fs::create_dir_all(&paths.work_dir);
                    let _ = std::fs::write(
                        paths.work_dir.join("specialize_error.log"),
                        format!("specialize phase error (Windows Setup was not blocked): {e}"),
                    );
                }
            }
        }
        Phase::FirstLogon => {
            let _single_instance = if !cli.dry_run {
                let current_user = std::env::var("USERNAME").unwrap_or_default();
                if is_oobe_temp_user(&current_user) {
                    let _ = std::fs::create_dir_all(&paths.work_dir);
                    let _ = std::fs::write(
                        paths.work_dir.join("agent_oobe_skip.log"),
                        format!(
                            "Skipped first-logon under OOBE temporary account '{current_user}'; waiting for real user logon.\n"
                        ),
                    );
                    return;
                }
                match acquire_first_logon_mutex() {
                    MutexOutcome::Acquired(guard) => Some(guard),
                    MutexOutcome::AlreadyRunning => {
                        let _ = std::fs::create_dir_all(&paths.work_dir);
                        let _ = std::fs::write(
                            paths.work_dir.join("agent_duplicate_skip.log"),
                            "Skipped duplicate first-logon launch because another Bootstick Agent instance is already running.\n",
                        );
                        return;
                    }
                    MutexOutcome::Unavailable => None,
                }
            } else {
                None
            };
            if cli.headless {
                run_console(paths, config, catalogs, cli.dry_run, false);
                drop(_single_instance);
                std::process::exit(0);
            } else if let Err(e) = ui::launch_agent_ui(
                paths.clone(),
                config.clone(),
                catalogs.clone(),
                cli.dry_run,
            ) {
                if !cli.dry_run {
                    let _ = std::fs::create_dir_all(&paths.work_dir);
                    let _ = std::fs::write(
                        paths.work_dir.join("agent_gui_error.log"),
                        format!("{e}\n"),
                    );
                }
                ensure_console(has_console);
                eprintln!("Notice: Could not open setup GUI ({e}).");
                println!("Continuing automated setup in console mode...");
                println!();
                run_console(paths, config, catalogs, cli.dry_run, true);
                drop(_single_instance);
                // Ensure no lingering wgpu/winit background thread blocks FirstLogonCommands.
                std::process::exit(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_oobe_temp_user, try_acquire_named_mutex};

    #[test]
    fn recognizes_oobe_defaultuser_accounts_only() {
        assert!(is_oobe_temp_user("defaultuser0"));
        assert!(is_oobe_temp_user("DEFAULTUSER0"));
        assert!(is_oobe_temp_user(" defaultuser1 "));
        assert!(!is_oobe_temp_user("defaultuser"));
        assert!(!is_oobe_temp_user("User"));
        assert!(!is_oobe_temp_user("Alice"));
        assert!(!is_oobe_temp_user(""));
    }

    #[cfg(windows)]
    #[test]
    fn named_mutex_blocks_second_concurrent_instance_and_releases_on_drop() {
        let name = format!(r"Local\BootstickTestMutex_{}", std::process::id());
        let first = try_acquire_named_mutex(&name)
            .expect("first mutex creation must succeed")
            .expect("first instance must acquire lock");

        let second = try_acquire_named_mutex(&name)
            .expect("second check must succeed without OS error");
        assert!(
            second.is_none(),
            "second concurrent instance must be blocked while first holds the mutex"
        );

        drop(first);

        let third = try_acquire_named_mutex(&name)
            .expect("re-acquiring after drop must succeed");
        assert!(third.is_some(), "lock must be free again after guard drop");
    }
}
