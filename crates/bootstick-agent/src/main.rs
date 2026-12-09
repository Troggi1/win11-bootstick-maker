// Release builds are GUI programs: no black console window behind the agent window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod locator;
mod report;
mod state;
mod tasks;
mod ui;

use std::path::PathBuf;
use std::sync::mpsc;

use clap::{Parser, ValueEnum};

use bootstick_core::catalog::CatalogBundle;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Phase {
    Specialize,
    FirstLogon,
}

#[derive(Debug, Parser)]
#[command(
    name = "bootstick-agent",
    about = "Automated Post-Install Agent for Windows 10 and Windows 11"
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
/// `println!`/`eprintln!` and clap's help/errors stay visible. Started from Explorer or as a
/// FirstLogon command there is no parent console and this is a no-op.
#[cfg(windows)]
fn attach_parent_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

fn main() {
    attach_parent_console();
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
            if cli.headless {
                let (tx, rx) = mpsc::channel();
                let worker = std::thread::spawn(move || {
                    tasks::run_first_logon(&paths, &config, &catalogs, cli.dry_run, None, &tx);
                });
                while let Ok(ev) = rx.recv() {
                    match ev {
                        tasks::AgentEvent::Log(line) => println!("{line}"),
                        tasks::AgentEvent::NeedNetwork { message } => {
                            eprintln!("[NETWORK] {message}")
                        }
                        tasks::AgentEvent::Finished { report_path } => {
                            println!("Done! Report: {:?}", report_path);
                            break;
                        }
                        _ => {}
                    }
                }
                let _ = worker.join();
            } else if let Err(e) = ui::launch_agent_ui(paths, config, catalogs, cli.dry_run) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
}
