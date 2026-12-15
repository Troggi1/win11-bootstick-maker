#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::{to_wide_z, OwnedHandle};

use crate::locator::{AgentPaths, PROGRAM_DATA_DIR};
use crate::report::{TaskRecord, TaskStatus};
use crate::tasks::{apply_task_update, AgentEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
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
    #[arg(long, value_enum, default_value_t = Phase::FirstLogon)]
    phase: Phase,
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long, default_value_t = false)]
    dry_run: bool,
    #[arg(long, default_value_t = false)]
    headless: bool,
}

pub(crate) fn write_work_log(work_dir: &Path, filename: &str, content: &str, dry_run: bool) {
    if !dry_run {
        let _ = std::fs::create_dir_all(work_dir);
        let _ = std::fs::write(work_dir.join(filename), content);
    }
}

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
            tasks::run_first_logon(&p, &c, &cat, dry_run, prev.as_deref(), &tx)
        });
        let (mut need_net, mut rep) = (false, None);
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
                AgentEvent::NeedNetwork { message } => {
                    eprintln!("[NETWORK] {message}");
                    need_net = true;
                }
                AgentEvent::Finished { report_path } => {
                    rep = report_path;
                    break;
                }
            }
        }
        let _ = worker.join();
        if interactive && need_net && recs.iter().any(|r| r.status == TaskStatus::Failed) {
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

fn try_acquire_named_mutex(name: &str) -> Result<Option<OwnedHandle>, ()> {
    let w = to_wide_z(name);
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

fn is_oobe_temp_user(u: &str) -> bool {
    u.trim()
        .to_ascii_lowercase()
        .strip_prefix("defaultuser")
        .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
}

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
    let has_console = unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() };
    let cli = Cli::parse();
    let catalogs = CatalogBundle::load().unwrap_or_else(|e| {
        handle_init_err(
            cli.phase,
            cli.dry_run,
            format!("Failed to load catalogs: {e}"),
        )
    });
    let mut paths = locator::discover_paths(cli.config.as_deref())
        .unwrap_or_else(|e| handle_init_err(cli.phase, cli.dry_run, e));
    let config =
        locator::load_config(&paths).unwrap_or_else(|e| handle_init_err(cli.phase, cli.dry_run, e));
    paths.usb_bootstick_dir =
        locator::matching_usb_dir(paths.usb_bootstick_dir.take(), &config.build_id);

    match cli.phase {
        Phase::Specialize => {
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
        Phase::FirstLogon => {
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
                            write_work_log(&paths.work_dir, "agent_duplicate_skip.log", "Skipped duplicate first-logon launch because another Bootstick Agent instance is already running.\n", false);
                            return;
                        }
                        Err(()) => continue,
                    }
                }
            }
            if cli.headless {
                run_console(paths, config, catalogs, cli.dry_run, false);
            } else if let Err(e) =
                ui::launch_agent_ui(paths.clone(), config.clone(), catalogs.clone(), cli.dry_run)
            {
                write_work_log(
                    &paths.work_dir,
                    "agent_gui_error.log",
                    &format!("{e}\n"),
                    cli.dry_run,
                );
                if !has_console {
                    unsafe {
                        let _ = AllocConsole();
                    }
                }
                eprintln!("Notice: Could not open setup GUI ({e}).\nContinuing automated setup in console mode...\n");
                run_console(paths, config, catalogs, cli.dry_run, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_oobe_temp_user, try_acquire_named_mutex};

    #[test]
    fn recognizes_oobe_defaultuser_and_enforces_named_mutex() {
        for ok in ["defaultuser0", "DEFAULTUSER0", " defaultuser1 "] {
            assert!(is_oobe_temp_user(ok));
        }
        for bad in ["defaultuser", "User", "Alice", ""] {
            assert!(!is_oobe_temp_user(bad));
        }
        let name = format!(r"Local\BootstickTestMutex_{}", std::process::id());
        let first = try_acquire_named_mutex(&name).unwrap().unwrap();
        assert!(try_acquire_named_mutex(&name).unwrap().is_none());
        drop(first);
        assert!(try_acquire_named_mutex(&name).unwrap().is_some());
    }
}
