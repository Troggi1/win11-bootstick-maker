pub mod bloatware;
pub mod custom_apps;
pub mod registry;
pub mod winget;

use std::sync::mpsc::Sender;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::tweaks::TweakPhase;
use bootstick_core::model::windows::AccountMode;
use bootstick_core::system::{hidden_command, run_with_timeout};

use crate::locator::AgentPaths;
use crate::report::{
    clear_autologon_credentials, finalize_and_write_report, TaskRecord, TaskStatus,
};
use crate::state::AgentState;

#[derive(Debug, Clone)]
pub enum AgentEvent {
    InitTasks(Vec<TaskRecord>),
    TaskUpdated {
        id: String,
        status: TaskStatus,
        detail: String,
    },
    Log(String),
    NeedNetwork {
        message: String,
    },
    Finished {
        report_path: Option<std::path::PathBuf>,
    },
}

/// Registers the one-time First-Logon task for Microsoft Account mode.
///
/// `specialize` runs as SYSTEM, so a plain `schtasks /Create` (without a principal) would make the
/// task run as SYSTEM in invisible session 0: no agent window, HKCU tweaks in the SYSTEM hive,
/// no per-user WinGet. A group principal (BUILTIN\Administrators, language-independent SID) runs
/// the task elevated inside the session of whichever administrator logs on — the first Microsoft
/// account created during OOBE is always a member.
const MSA_FIRST_LOGON_TASK_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$action = New-ScheduledTaskAction -Execute 'C:\ProgramData\Bootstick\bootstick-agent.exe' -Argument '--phase first-logon'
$trigger = New-ScheduledTaskTrigger -AtLogOn
$principal = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-544' -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskName 'BootstickPostInstall' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
"#;

/// Kills Explorer and lets Windows restart the shell itself (AutoRestartShell). Only if no
/// Explorer comes back is it started manually — an unconditional `Start-Process explorer.exe`
/// right after `Stop-Process` opens an extra File Explorer window.
const RESTART_EXPLORER_SCRIPT: &str = "Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 3; if (-not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }";

/// Staged payload folders under `C:\ProgramData\Bootstick` that are only needed during setup.
/// The agent, config, state, report and undo script stay.
const STAGED_PAYLOAD_DIRS: [&str; 3] = ["drivers", "installers", "offline"];

/// Deletes the staged payload folders and returns the number of bytes freed.
fn cleanup_staged_payload(work_dir: &std::path::Path) -> u64 {
    fn dir_size(dir: &std::path::Path) -> u64 {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| match e.file_type() {
                        Ok(t) if t.is_dir() => dir_size(&e.path()),
                        _ => e.metadata().map(|m| m.len()).unwrap_or(0),
                    })
                    .sum()
            })
            .unwrap_or(0)
    }

    STAGED_PAYLOAD_DIRS
        .iter()
        .map(|name| work_dir.join(name))
        .filter(|dir| dir.is_dir())
        .map(|dir| {
            let size = dir_size(&dir);
            if std::fs::remove_dir_all(&dir).is_ok() {
                size
            } else {
                0
            }
        })
        .sum()
}

/// True for tasks that can only run through WinGet (catalog apps and custom WinGet packages).
fn task_needs_winget(task_id: &str, config: &SetupConfig) -> bool {
    if task_id.starts_with("sw_") {
        return true;
    }
    config.custom_software.iter().any(|c| {
        task_id == format!("custom_{}", c.id)
            && matches!(
                c.source,
                bootstick_core::model::software::CustomSoftwareSource::WingetId { .. }
            )
    })
}

/// `ERROR_SUCCESS_REBOOT_REQUIRED`: drivers were installed, a restart completes them.
const PNPUTIL_REBOOT_REQUIRED: i32 = 3010;
/// `ERROR_NO_MORE_ITEMS`: nothing to install (no matching device or drivers already up to date).
const PNPUTIL_NOTHING_TO_DO: i32 = 259;

/// `pnputil /add-driver … /install` reports several success variants besides 0; GPU and chipset
/// drivers in particular almost always return 3010.
fn pnputil_install_succeeded(code: Option<i32>) -> bool {
    matches!(code, Some(0 | PNPUTIL_REBOOT_REQUIRED | PNPUTIL_NOTHING_TO_DO))
}

/// Backed-up drivers come from the PC that created the stick. Install them only when this PC is
/// provably the same one; without a saved profile or a verified identity we cannot know -> skip.
fn staged_drivers_match_this_pc(
    saved: Option<&bootstick_core::model::hardware::HardwareProfile>,
    current: Option<&bootstick_core::model::hardware::PcIdentity>,
) -> bool {
    match (saved, current) {
        (Some(saved_hw), Some(current_id)) => saved_hw.matches_pc_identity(current_id),
        _ => false,
    }
}

/// Runs the `specialize` phase (SYSTEM context, headless, before user profile creation).
pub fn run_specialize(
    paths: &AgentPaths,
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    dry_run: bool,
) -> Result<(), String> {
    let mut state = AgentState::load(&paths.work_dir);
    let mut log_lines = Vec::new();
    log_lines.push(format!(
        "=== Bootstick Agent: specialize phase (dry_run={dry_run}) ==="
    ));

    // 1. Machine-wide HKLM tweaks & power plan
    for tweak in &catalogs.tweaks {
        if tweak.phase != TweakPhase::Specialize
            || tweak.actions.is_empty()
            || !tweak.os.matches(config.windows.target_os)
            || !config.enabled_tweak_ids.contains(&tweak.id)
        {
            continue;
        }
        let task_id = format!("spec_tweak_{}", tweak.id);
        if state.is_done(&task_id) {
            continue;
        }
        match registry::apply_tweak(tweak, dry_run) {
            Ok(msg) => {
                log_lines.push(format!("[OK] {msg}"));
                state.mark_done(task_id);
            }
            Err(e) => log_lines.push(format!("[ERROR] Tweak '{}': {e}", tweak.name)),
        }
    }

    // 2. Remove Provisioned AppX bloatware before any user logs in
    for item in &catalogs.bloatware {
        if !item.os.matches(config.windows.target_os)
            || !config.remove_bloatware_ids.contains(&item.id)
        {
            continue;
        }
        let task_id = format!("spec_bloat_{}", item.id);
        if state.is_done(&task_id) {
            continue;
        }
        match bloatware::remove_provisioned_bloatware(item, dry_run) {
            Ok(msg) => {
                log_lines.push(format!("[OK] {msg}"));
                state.mark_done(task_id);
            }
            Err(e) => log_lines.push(format!("[WARN] Bloatware '{}': {e}", item.name)),
        }
    }

    // 2.5 Install staged non-boot device drivers (GPU/Chipset/Audio) copied from \bootstick\drivers\
    // ONLY when running on the matching source PC (SMBIOS UUID or Motherboard match) so drivers
    // are never forced onto completely different hardware!
    let staged_drivers_dir = paths.work_dir.join("drivers");
    if staged_drivers_dir.is_dir() && !state.is_done("spec_drivers") {
        // Lightweight BIOS/SMBIOS identity check (no full process/DXGI scan during specialize)
        let current_id = bootstick_core::hardware::detect_pc_identity();
        let same_pc =
            staged_drivers_match_this_pc(config.hardware_profile.as_ref(), Some(&current_id));
        if same_pc {
            if dry_run {
                log_lines.push(
                    "[OK] [Dry-Run] Backed-up device drivers (GPU/Chipset/Audio) installed.".into(),
                );
            } else {
                let pattern = staged_drivers_dir.join("*.inf");
                let mut cmd = hidden_command("pnputil.exe");
                cmd.args(["/add-driver", &pattern.to_string_lossy(), "/subdirs", "/install"]);
                let out = run_with_timeout(cmd, std::time::Duration::from_secs(15 * 60), None);
                if out.timed_out {
                    log_lines.push("[WARN] pnputil driver install timed out after 15 minutes.".into());
                } else if pnputil_install_succeeded(out.exit_code) {
                    let note = if out.exit_code == Some(PNPUTIL_REBOOT_REQUIRED) {
                        " (restart required to finish)"
                    } else {
                        ""
                    };
                    log_lines.push(format!(
                        "[OK] Backed-up device drivers (GPU/Chipset/Audio) installed{note}."
                    ));
                    state.mark_done("spec_drivers");
                } else {
                    log_lines.push(format!(
                        "[WARN] pnputil driver install exited with {:?}: {}",
                        out.exit_code,
                        out.combined_output()
                    ));
                }
            }
        } else {
            log_lines.push(
                "[INFO] Target PC differs from source PC (or could not be verified) — backed-up PC drivers were safely skipped."
                    .into(),
            );
            state.mark_done("spec_drivers");
        }
    }

    // 3. In Microsoft Account mode, FirstLogonCommands may run non-elevated or be affected by UAC.
    // Register a one-time elevated Scheduled Task triggered at interactive logon so bootstick-agent
    // launches smoothly right after the user signs into their Microsoft Account.
    if matches!(config.windows.account_mode, AccountMode::MicrosoftAccount) && !dry_run {
        let out = hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                MSA_FIRST_LOGON_TASK_SCRIPT,
            ])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                log_lines.push(
                    "[OK] Registered one-time First-Logon task (Microsoft Account mode).".into(),
                );
            }
            Ok(o) => {
                log_lines.push(format!(
                    "[WARN] Scheduled Task registration failed: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ));
            }
            Err(e) => log_lines.push(format!(
                "[WARN] PowerShell launch for First-Logon task registration failed: {e}"
            )),
        }
    }

    state.specialize_completed = true;
    state.save(&paths.work_dir, dry_run);

    if !dry_run {
        let _ = std::fs::create_dir_all(&paths.work_dir);
        let _ = std::fs::write(paths.work_dir.join("specialize.log"), log_lines.join("\n"));
    } else {
        for line in log_lines {
            println!("{line}");
        }
    }

    Ok(())
}

/// Builds the full ordered task list for the `first-logon` phase.
pub fn build_first_logon_tasks(
    config: &SetupConfig,
    catalogs: &CatalogBundle,
) -> Vec<TaskRecord> {
    let mut tasks = Vec::new();

    // Safety restore point before applying tweaks or bloatware removal
    let has_agent_tweaks = catalogs.tweaks.iter().any(|t| {
        !t.actions.is_empty()
            && t.os.matches(config.windows.target_os)
            && config.enabled_tweak_ids.contains(&t.id)
    });
    if has_agent_tweaks || !config.remove_bloatware_ids.is_empty() {
        tasks.push(TaskRecord {
            id: "create_restore_point".into(),
            label: "Create System Restore Point & Undo Script".into(),
            category: "Safety".into(),
            status: TaskStatus::Pending,
            restart_recommended: false,
            detail: "Waiting...".into(),
        });
    }

    // User-level bloatware cleanup
    for item in &catalogs.bloatware {
        if item.os.matches(config.windows.target_os)
            && config.remove_bloatware_ids.contains(&item.id)
        {
            tasks.push(TaskRecord {
                id: format!("bloat_{}", item.id),
                label: item.name.clone(),
                category: "Bloatware".into(),
                status: TaskStatus::Pending,
                restart_recommended: false,
                detail: "Waiting...".into(),
            });
        }
    }

    // User-level & remaining tweaks
    for tweak in &catalogs.tweaks {
        if tweak.phase == TweakPhase::FirstLogon
            && !tweak.actions.is_empty()
            && tweak.os.matches(config.windows.target_os)
            && config.enabled_tweak_ids.contains(&tweak.id)
        {
            tasks.push(TaskRecord {
                id: format!("tweak_{}", tweak.id),
                label: tweak.name.clone(),
                category: tweak.category.clone(),
                status: TaskStatus::Pending,
                restart_recommended: false,
                detail: "Waiting...".into(),
            });
        }
    }

    let needs_winget = !config.selected_software_ids.is_empty()
        || config.custom_software.iter().any(|c| {
            matches!(
                c.source,
                bootstick_core::model::software::CustomSoftwareSource::WingetId { .. }
            )
        });

    if needs_winget {
        tasks.push(TaskRecord {
            id: "bootstrap_winget".into(),
            label: "Check & prepare WinGet package manager".into(),
            category: "System".into(),
            status: TaskStatus::Pending,
            restart_recommended: false,
            detail: "Waiting...".into(),
        });
    }

    for sw in &catalogs.software {
        if sw.os.matches(config.windows.target_os)
            && config.selected_software_ids.contains(&sw.id)
        {
            tasks.push(TaskRecord {
                id: format!("sw_{}", sw.id),
                label: sw.name.clone(),
                category: "Software".into(),
                status: TaskStatus::Pending,
                restart_recommended: false,
                detail: format!("WinGet: {}", sw.winget_id),
            });
        }
    }

    for custom in &config.custom_software {
        tasks.push(TaskRecord {
            id: format!("custom_{}", custom.id),
            label: custom.name.clone(),
            category: "Custom Software".into(),
            status: TaskStatus::Pending,
            restart_recommended: false,
            detail: custom.source_label(),
        });
    }

    tasks
}

/// Runs the `first-logon` phase and streams progress events to the GUI (or headless listener).
///
/// `retry_from`: the task list of a previous run ("Retry Failed"). Only its failed tasks run
/// again; every other task keeps its previous status, so neither the UI nor the final report
/// turns earlier successes into "Skipped".
pub fn run_first_logon(
    paths: &AgentPaths,
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    dry_run: bool,
    retry_from: Option<&[TaskRecord]>,
    tx: &Sender<AgentEvent>,
) {
    let mut state = AgentState::load(&paths.work_dir);
    let retrying = retry_from.is_some();
    let mut records = match retry_from {
        Some(previous) => previous.to_vec(),
        None => build_first_logon_tasks(config, catalogs),
    };
    let retry_ids: Vec<String> = records
        .iter()
        .filter(|r| retrying && r.status == TaskStatus::Failed)
        .map(|r| r.id.clone())
        .collect();
    // User-level tweaks successfully applied during THIS run (decides the Explorer restart)
    let mut tweaks_applied_now: Vec<String> = Vec::new();

    // Clear Winlogon AutoAdminLogon & DefaultPassword immediately at start of first-logon
    // (never wait 20+ minutes until after software installation completes!)
    clear_autologon_credentials(dry_run);

    if !retrying {
        let _ = tx.send(AgentEvent::InitTasks(records.clone()));
    }

    let _ = tx.send(AgentEvent::Log(format!(
        "Starting automated setup for {} (Dry-Run: {})...",
        config.windows.target_os.display_name(),
        dry_run
    )));

    let should_run = |task_id: &str, state: &AgentState| -> bool {
        if retrying {
            return retry_ids.iter().any(|f| f == task_id);
        }
        !state.is_done(task_id)
    };

    // Helper to update a task record and emit event
    let update_task = |records: &mut Vec<TaskRecord>, id: &str, status: TaskStatus, detail: String| {
        if let Some(r) = records.iter_mut().find(|r| r.id == id) {
            r.status = status;
            r.detail = detail.clone();
        }
        let _ = tx.send(AgentEvent::TaskUpdated {
            id: id.to_string(),
            status,
            detail: detail.clone(),
        });
        let _ = tx.send(AgentEvent::Log(format!("[{:?}] {id}: {detail}", status)));
    };

    // 0. Create System Restore Point & write Undo_Bootstick_Tweaks.ps1 before modifying settings
    if records.iter().any(|r| r.id == "create_restore_point") {
        if !should_run("create_restore_point", &state) {
            if !retrying {
                update_task(
                    &mut records,
                    "create_restore_point",
                    TaskStatus::Skipped,
                    "Already completed.".into(),
                );
            }
        } else {
            update_task(
                &mut records,
                "create_restore_point",
                TaskStatus::Running,
                "Creating Windows System Restore Point & Undo script...".into(),
            );
            let undo_path = registry::write_undo_script(&paths.work_dir, config, catalogs, dry_run);
            let undo_note = undo_path
                .map(|p| format!(" Undo script saved to {}.", p.display()))
                .unwrap_or_default();
            match registry::create_restore_point(dry_run) {
                Ok(msg) => {
                    state.mark_done("create_restore_point");
                    state.save(&paths.work_dir, dry_run);
                    update_task(
                        &mut records,
                        "create_restore_point",
                        TaskStatus::Success,
                        format!("{msg}{undo_note}"),
                    );
                }
                Err(e) => {
                    // Non-fatal: mark skipped so it doesn't look like a critical failure on VMs/fresh installs
                    state.mark_done("create_restore_point");
                    state.save(&paths.work_dir, dry_run);
                    update_task(
                        &mut records,
                        "create_restore_point",
                        TaskStatus::Skipped,
                        format!("Restore point skipped ({e}).{undo_note}"),
                    );
                }
            }
        }
    }

    // 1. User-level bloatware removal
    for item in &catalogs.bloatware {
        let task_id = format!("bloat_{}", item.id);
        if !records.iter().any(|r| r.id == task_id) {
            continue;
        }
        if !should_run(&task_id, &state) {
            if !retrying {
                update_task(&mut records, &task_id, TaskStatus::Skipped, "Already completed.".into());
            }
            continue;
        }
        update_task(
            &mut records,
            &task_id,
            TaskStatus::Running,
            "Removing...".into(),
        );
        match bloatware::remove_user_bloatware(item, dry_run) {
            Ok(msg) => {
                state.mark_done(&task_id);
                state.save(&paths.work_dir, dry_run);
                update_task(&mut records, &task_id, TaskStatus::Success, msg);
            }
            Err(e) => update_task(&mut records, &task_id, TaskStatus::Failed, e),
        }
    }

    // 2. User-level privacy & explorer tweaks
    for tweak in &catalogs.tweaks {
        let task_id = format!("tweak_{}", tweak.id);
        if !records.iter().any(|r| r.id == task_id) {
            continue;
        }
        if !should_run(&task_id, &state) {
            if !retrying {
                update_task(&mut records, &task_id, TaskStatus::Skipped, "Already completed.".into());
            }
            continue;
        }
        update_task(
            &mut records,
            &task_id,
            TaskStatus::Running,
            "Applying...".into(),
        );
        match registry::apply_tweak(tweak, dry_run) {
            Ok(msg) => {
                state.mark_done(&task_id);
                state.save(&paths.work_dir, dry_run);
                update_task(&mut records, &task_id, TaskStatus::Success, msg);
                tweaks_applied_now.push(task_id.clone());
            }
            Err(e) => update_task(&mut records, &task_id, TaskStatus::Failed, e),
        }
    }

    // 3. Check network & bootstrap WinGet if needed
    let mut winget_exe = None;
    // Only prepare WinGet when a WinGet install will actually run now (e.g. not when a retry only
    // repeats a local installer while offline).
    let winget_needed_now = records
        .iter()
        .any(|r| task_needs_winget(&r.id, config) && should_run(&r.id, &state));
    if records.iter().any(|r| r.id == "bootstrap_winget") && !winget_needed_now {
        if !retrying {
            update_task(
                &mut records,
                "bootstrap_winget",
                TaskStatus::Skipped,
                "Not needed (no WinGet installs pending).".into(),
            );
        }
    } else if records.iter().any(|r| r.id == "bootstrap_winget") {
        if !dry_run && !winget::check_internet() {
            let _ = tx.send(AgentEvent::NeedNetwork {
                message: "No active internet connection detected. Please connect to Wi-Fi or Ethernet and click 'Retry Failed' (local installers will still run).".into(),
            });
            update_task(
                &mut records,
                "bootstrap_winget",
                TaskStatus::Failed,
                "No internet connection detected.".into(),
            );
        } else {
            update_task(
                &mut records,
                "bootstrap_winget",
                TaskStatus::Running,
                "Checking and registering WinGet...".into(),
            );
            let offline_source = if paths.work_dir.join("offline").is_dir() {
                Some(paths.work_dir.as_path())
            } else {
                paths.usb_bootstick_dir.as_deref()
            };
            match winget::ensure_winget_ready(offline_source, dry_run) {
                Ok(exe) => {
                    winget_exe = Some(exe.clone());
                    update_task(
                        &mut records,
                        "bootstrap_winget",
                        TaskStatus::Success,
                        format!("WinGet ready ({}).", exe.display()),
                    );
                }
                Err(e) => {
                    update_task(&mut records, "bootstrap_winget", TaskStatus::Failed, e);
                }
            }
        }
    }

    // 4. Install selected catalog software via WinGet
    for sw in &catalogs.software {
        let task_id = format!("sw_{}", sw.id);
        if !records.iter().any(|r| r.id == task_id) {
            continue;
        }
        if !should_run(&task_id, &state) {
            if !retrying {
                update_task(&mut records, &task_id, TaskStatus::Skipped, "Already installed.".into());
            }
            continue;
        }
        let Some(ref exe) = winget_exe else {
            update_task(
                &mut records,
                &task_id,
                TaskStatus::Failed,
                "Skipped because WinGet or internet was unavailable.".into(),
            );
            continue;
        };
        update_task(
            &mut records,
            &task_id,
            TaskStatus::Running,
            format!("Installing {} via WinGet...", sw.winget_id),
        );
        let outcome = winget::install_winget_package(
            exe,
            &sw.winget_id,
            &sw.name,
            sw.source.as_deref(),
            sw.requires_non_elevated,
            dry_run,
        );
        if outcome.restart_recommended {
            // Kept on the record so a later "Retry Failed" report still shows the restart notice
            if let Some(r) = records.iter_mut().find(|r| r.id == task_id) {
                r.restart_recommended = true;
            }
        }
        if outcome.success {
            state.mark_done(&task_id);
            state.save(&paths.work_dir, dry_run);
            update_task(&mut records, &task_id, TaskStatus::Success, outcome.message);
        } else {
            update_task(&mut records, &task_id, TaskStatus::Failed, outcome.message);
        }
    }

    // 5. Install custom software (WinGet ID, local USB installer, or URL)
    for custom in &config.custom_software {
        let task_id = format!("custom_{}", custom.id);
        if !records.iter().any(|r| r.id == task_id) {
            continue;
        }
        if !should_run(&task_id, &state) {
            if !retrying {
                update_task(&mut records, &task_id, TaskStatus::Skipped, "Already installed.".into());
            }
            continue;
        }
        update_task(
            &mut records,
            &task_id,
            TaskStatus::Running,
            format!("Installing '{}'...", custom.name),
        );
        match custom_apps::install_custom_app(
            custom,
            winget_exe.as_deref(),
            &paths.work_dir,
            paths.usb_bootstick_dir.as_deref(),
            dry_run,
        ) {
            Ok(msg) => {
                state.mark_done(&task_id);
                state.save(&paths.work_dir, dry_run);
                update_task(&mut records, &task_id, TaskStatus::Success, msg);
            }
            Err(e) => update_task(&mut records, &task_id, TaskStatus::Failed, e),
        }
    }

    // Restart Explorer only if user tweaks were applied in THIS run (taskbar/context menu/extensions)
    if !dry_run && !tweaks_applied_now.is_empty() {
        let _ = hidden_command("powershell.exe")
            .args(["-NoProfile", "-Command", RESTART_EXPLORER_SCRIPT])
            .output();
    }

    state.first_logon_completed = records.iter().all(|r| r.status != TaskStatus::Failed);
    state.save(&paths.work_dir, dry_run);

    // Staged drivers/installers/offline bundles can take several GB. Once everything succeeded they
    // are no longer needed; after a failure they stay so "Retry Failed" can still use them.
    if state.first_logon_completed && !dry_run {
        let freed = cleanup_staged_payload(&paths.work_dir);
        if freed > 0 {
            let _ = tx.send(AgentEvent::Log(format!(
                "Removed staged setup files from {} ({:.1} MB freed).",
                paths.work_dir.display(),
                freed as f64 / (1024.0 * 1024.0)
            )));
        }
    }

    let report_path = finalize_and_write_report(
        config,
        &records,
        &paths.work_dir,
        paths.usb_bootstick_dir.as_deref(),
        records.iter().any(|r| r.restart_recommended),
        dry_run,
    );
    let _ = tx.send(AgentEvent::Finished { report_path });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msa_task_runs_elevated_in_the_administrators_session_not_as_system() {
        let s = MSA_FIRST_LOGON_TASK_SCRIPT;
        assert!(s.contains("-GroupId 'S-1-5-32-544'"));
        assert!(s.contains("-RunLevel Highest"));
        assert!(s.contains("-AtLogOn"));
        assert!(s.contains("'BootstickPostInstall'"));
        assert!(s.contains("--phase first-logon"));
        // Must never fall back to an implicit SYSTEM principal
        assert!(!s.to_ascii_lowercase().contains("schtasks"));
        assert!(!s.contains("-UserId"));
    }

    /// Runs first-logon in dry-run mode and returns the final task list plus all updated task IDs.
    fn run_and_collect(
        paths: &AgentPaths,
        cfg: &SetupConfig,
        catalogs: &CatalogBundle,
        retry_from: Option<&[TaskRecord]>,
    ) -> (Vec<TaskRecord>, Vec<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        run_first_logon(paths, cfg, catalogs, true, retry_from, &tx);
        drop(tx);
        let mut records = retry_from.map(|r| r.to_vec()).unwrap_or_default();
        let mut updated = Vec::new();
        for ev in rx {
            match ev {
                AgentEvent::InitTasks(list) => records = list,
                AgentEvent::TaskUpdated { id, status, detail } => {
                    if let Some(r) = records.iter_mut().find(|r| r.id == id) {
                        r.status = status;
                        r.detail = detail;
                    }
                    updated.push(id);
                }
                _ => {}
            }
        }
        (records, updated)
    }

    #[test]
    fn retry_keeps_previous_successes_and_skips_unneeded_winget_bootstrap() {
        use bootstick_core::model::software::{CustomSoftwareItem, CustomSoftwareSource};

        let work = std::env::temp_dir().join(format!("bootstick_retry_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        let paths = AgentPaths {
            config_path: work.join("bootstick-config.json"),
            usb_bootstick_dir: None,
            work_dir: work.clone(),
        };

        let catalogs = CatalogBundle::load().unwrap();
        let target = bootstick_core::model::os::TargetOs::Windows11;
        let mut cfg = SetupConfig::default_recommended(&catalogs, target);
        let sw = catalogs.software_for_os(target)[0].clone();
        cfg.selected_software_ids = vec![sw.id.clone()];
        cfg.custom_software.push(CustomSoftwareItem {
            id: "tool".into(),
            name: "Local Tool".into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: "tool.exe".into(),
                staged_filename: "tool.exe".into(),
            },
            silent_args: "/S".into(),
            interactive_fallback: false,
        });

        // First run: everything succeeds in dry-run
        let (mut records, _) = run_and_collect(&paths, &cfg, &catalogs, None);
        let sw_task = format!("sw_{}", sw.id);
        assert_eq!(
            records.iter().find(|r| r.id == sw_task).unwrap().status,
            TaskStatus::Success
        );

        // Pretend only the local installer failed and the WinGet app asked for a restart, then retry
        records
            .iter_mut()
            .find(|r| r.id == "custom_tool")
            .unwrap()
            .status = TaskStatus::Failed;
        records
            .iter_mut()
            .find(|r| r.id == sw_task)
            .unwrap()
            .restart_recommended = true;
        let (after_retry, updated) = run_and_collect(&paths, &cfg, &catalogs, Some(&records));

        // Only the failed task was touched; WinGet bootstrap was not re-run for a local installer
        assert!(updated.iter().all(|id| id == "custom_tool"), "updated: {updated:?}");
        assert!(!updated.is_empty());
        let status_of = |id: &str| after_retry.iter().find(|r| r.id == id).unwrap().status;
        assert_eq!(status_of("custom_tool"), TaskStatus::Success);
        assert_eq!(status_of(&sw_task), TaskStatus::Success);
        assert_eq!(status_of("bootstrap_winget"), TaskStatus::Success);

        // The rewritten report keeps the earlier success instead of "SKIPPED"
        let report = std::fs::read_to_string(work.join("Setup_Report_DryRun.txt")).unwrap();
        assert!(!report.contains("[SKIPPED]"), "{report}");
        // ...and still carries the restart notice from the first run
        assert!(report.contains("recommend restarting"), "{report}");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn pnputil_reboot_and_nothing_to_do_count_as_success() {
        assert!(pnputil_install_succeeded(Some(0)));
        assert!(pnputil_install_succeeded(Some(3010)));
        assert!(pnputil_install_succeeded(Some(259)));
        assert!(!pnputil_install_succeeded(Some(1)));
        assert!(!pnputil_install_succeeded(Some(-536870353)));
        assert!(!pnputil_install_succeeded(None));
    }

    fn sample_hw(board: &str) -> bootstick_core::model::hardware::HardwareProfile {
        serde_json::from_value(serde_json::json!({
            "detected_at": "2026-12-09T12:00:00Z",
            "hostname": "PC",
            "current_os_name": "Windows",
            "cpu": { "name": "CPU", "manufacturer": "Vendor", "physical_cores": 4,
                     "logical_cores": 8, "architecture": "x86_64" },
            "gpus": [],
            "total_memory_gb": 16.0,
            "motherboard": { "manufacturer": "ASUSTeK", "product": board,
                             "bios_vendor": "AMI", "bios_version": "1" },
            "firmware": { "mode": "uefi", "secure_boot_enabled": true },
            "tpm": { "present": true, "version": "2.0", "note": null },
            "storage_devices": [],
            "storage_controllers": [],
            "network_adapters": [],
            "is_laptop": false,
            "win11_compatibility": { "is_compatible": true, "uefi_ok": true,
                "secure_boot_enabled": true, "tpm2_ok": true, "ram_ok": true, "warnings": [] },
            "recommendations": []
        }))
        .expect("sample hardware profile must deserialize")
    }

    #[test]
    fn staged_drivers_are_skipped_when_the_pc_cannot_be_verified() {
        let hw = sample_hw("BOARD-A");
        let id_a = sample_hw("BOARD-A").pc_identity();
        let id_b = sample_hw("BOARD-B").pc_identity();
        // Unknown on either side -> never install foreign drivers
        assert!(!staged_drivers_match_this_pc(None, None));
        assert!(!staged_drivers_match_this_pc(Some(&hw), None));
        assert!(!staged_drivers_match_this_pc(None, Some(&id_a)));
        // Verified same PC -> install; different board -> skip
        assert!(staged_drivers_match_this_pc(Some(&hw), Some(&id_a)));
        assert!(!staged_drivers_match_this_pc(Some(&hw), Some(&id_b)));
    }

    #[test]
    fn cleanup_removes_only_staged_payload_folders() {
        let work = std::env::temp_dir().join(format!("bootstick_cleanup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        for dir in ["drivers/nv_disp", "installers", "offline"] {
            std::fs::create_dir_all(work.join(dir)).unwrap();
        }
        std::fs::write(work.join("drivers/nv_disp/a.inf"), vec![0u8; 1000]).unwrap();
        std::fs::write(work.join("installers/setup.exe"), vec![0u8; 500]).unwrap();
        std::fs::write(work.join("bootstick-agent.exe"), "agent").unwrap();
        std::fs::write(work.join("Undo_Bootstick_Tweaks.ps1"), "undo").unwrap();

        assert_eq!(cleanup_staged_payload(&work), 1500);
        assert!(!work.join("drivers").exists());
        assert!(!work.join("installers").exists());
        assert!(!work.join("offline").exists());
        // Agent and undo script must survive
        assert!(work.join("bootstick-agent.exe").is_file());
        assert!(work.join("Undo_Bootstick_Tweaks.ps1").is_file());

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn explorer_restart_script_does_not_open_an_extra_window() {
        // Windows restarts the shell itself; only start Explorer if it did not come back
        assert!(RESTART_EXPLORER_SCRIPT.contains("if (-not (Get-Process -Name explorer"));
    }
}
