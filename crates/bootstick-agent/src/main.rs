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
            if !cli.dry_run {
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
            }
            if cli.headless {
                run_console(paths, config, catalogs, cli.dry_run, false);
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
                // Ensure no lingering wgpu/winit background thread blocks FirstLogonCommands.
                std::process::exit(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_oobe_temp_user;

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
}
