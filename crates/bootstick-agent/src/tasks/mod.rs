pub mod bloatware;
pub mod custom_apps;
pub mod registry;
pub mod windows_update;
pub mod winget;

use std::path::PathBuf;
use std::sync::mpsc::Sender;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::hardware::pnp_check::{query_problem_devices, ProblemDevice};
use bootstick_core::model::config::{SetupConfig, TargetScope};
use bootstick_core::model::software::{CustomSoftwareItem, SoftwareCatalogItem};
use bootstick_core::model::tweaks::{BloatwareCatalogItem, TweakCatalogItem, TweakPhase};
use bootstick_core::model::windows::AccountMode;
use bootstick_core::system::{hidden_command, run_with_timeout};

use crate::locator::AgentPaths;
use crate::report::{
    clear_autologon_credentials, decide_auto_retry, finalize_and_write_report, AutoRetry,
    TaskRecord, TaskStatus,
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
        report_path: Option<PathBuf>,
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

    // 2. Remove Provisioned AppX bloatware in a single batched PowerShell call before user logon
    let pending_bloat: Vec<&BloatwareCatalogItem> = catalogs
        .bloatware
        .iter()
        .filter(|item| {
            config.remove_bloatware_ids.contains(&item.id)
                && !state.is_done(&format!("spec_bloat_{}", item.id))
        })
        .collect();

    if !pending_bloat.is_empty() {
        for (id, res) in bloatware::remove_provisioned_bloatware_batch(&pending_bloat, dry_run) {
            match res {
                Ok(msg) => {
                    log_lines.push(format!("[OK] {msg}"));
                    state.mark_done(format!("spec_bloat_{id}"));
                }
                Err(e) => log_lines.push(format!("[WARN] Bloatware '{id}': {e}")),
            }
        }
    }

    // 2.5 Install staged non-boot device drivers (GPU/Chipset/Audio) copied from \bootstick\drivers\
    // ONLY when running on the matching source PC (SMBIOS UUID or Motherboard match) so drivers
    // are never forced onto completely different hardware!
    let staged_drivers_dir = paths.work_dir.join("drivers");
    if staged_drivers_dir.is_dir() && !state.is_done("spec_drivers") {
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
                cmd.args([
                    "/add-driver",
                    &pattern.to_string_lossy(),
                    "/subdirs",
                    "/install",
                ]);
                let out = run_with_timeout(cmd, std::time::Duration::from_secs(15 * 60), None);
                if out.timed_out {
                    log_lines
                        .push("[WARN] pnputil driver install timed out after 15 minutes.".into());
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

/// Typed task plan built ONCE for the `first-logon` phase (single source of truth for both
/// UI task records and task execution).
#[derive(Debug, Clone)]
enum FirstLogonTask {
    /// Runs FIRST in `first-logon`, immediately after `clear_autologon_credentials()` (the
    /// one-time AutoLogon has already completed). Doing this upfront ensures an admin account
    /// is never left without a password if setup is aborted or the PC reboots early.
    RequirePasswordChange { username: String },
    CreateRestorePoint,
    RemoveBloatware(BloatwareCatalogItem),
    ApplyTweak(TweakCatalogItem),
    /// Searches Windows Update for missing device drivers (all offers on "another Computer",
    /// only Code 28 devices on "this Computer").
    WindowsUpdateDrivers,
    BootstrapWinget,
    InstallCatalogApp(SoftwareCatalogItem),
    InstallCustomApp(CustomSoftwareItem),
}

impl FirstLogonTask {
    fn id(&self) -> String {
        match self {
            Self::CreateRestorePoint => "create_restore_point".into(),
            Self::RemoveBloatware(item) => format!("bloat_{}", item.id),
            Self::ApplyTweak(tweak) => format!("tweak_{}", tweak.id),
            Self::WindowsUpdateDrivers => "windows_update_drivers".into(),
            Self::BootstrapWinget => "bootstrap_winget".into(),
            Self::InstallCatalogApp(sw) => format!("sw_{}", sw.id),
            Self::InstallCustomApp(custom) => format!("custom_{}", custom.id),
            Self::RequirePasswordChange { .. } => "require_password_change".into(),
        }
    }

    fn to_record(&self) -> TaskRecord {
        let (label, category, detail) = match self {
            Self::CreateRestorePoint => (
                "Create System Restore Point & Undo Script".into(),
                "Safety".into(),
                "Waiting...".into(),
            ),
            Self::RemoveBloatware(item) => {
                (item.name.clone(), "Bloatware".into(), "Waiting...".into())
            }
            Self::ApplyTweak(tweak) => {
                (tweak.name.clone(), tweak.category.clone(), "Waiting...".into())
            }
            Self::WindowsUpdateDrivers => (
                "Install missing drivers via Windows Update".into(),
                "Drivers".into(),
                "Waiting...".into(),
            ),
            Self::BootstrapWinget => (
                "Check & prepare WinGet package manager".into(),
                "System".into(),
                "Waiting...".into(),
            ),
            Self::InstallCatalogApp(sw) => (
                sw.name.clone(),
                "Software".into(),
                format!("WinGet: {}", sw.winget_id),
            ),
            Self::InstallCustomApp(custom) => (
                custom.name.clone(),
                "Custom Software".into(),
                custom.source_label(),
            ),
            Self::RequirePasswordChange { username } => (
                format!("Prompt '{username}' to set password at next sign-in"),
                "Security".into(),
                "Waiting...".into(),
            ),
        };
        TaskRecord {
            id: self.id(),
            label,
            category,
            status: TaskStatus::Pending,
            restart_recommended: false,
            detail,
        }
    }
}

fn build_first_logon_plan(config: &SetupConfig, catalogs: &CatalogBundle) -> Vec<FirstLogonTask> {
    let mut plan = Vec::new();

    if let AccountMode::LocalAccount {
        username,
        require_password_change_at_next_login: true,
        ..
    } = &config.windows.account_mode
    {
        let clean = username.trim();
        if !clean.is_empty() {
            plan.push(FirstLogonTask::RequirePasswordChange {
                username: clean.to_string(),
            });
        }
    }

    let has_agent_tweaks = catalogs
        .tweaks
        .iter()
        .any(|t| !t.actions.is_empty() && config.enabled_tweak_ids.contains(&t.id));
    if has_agent_tweaks || !config.remove_bloatware_ids.is_empty() {
        plan.push(FirstLogonTask::CreateRestorePoint);
    }

    for item in &catalogs.bloatware {
        if config.remove_bloatware_ids.contains(&item.id) {
            plan.push(FirstLogonTask::RemoveBloatware(item.clone()));
        }
    }

    for tweak in &catalogs.tweaks {
        if tweak.phase == TweakPhase::FirstLogon
            && !tweak.actions.is_empty()
            && config.enabled_tweak_ids.contains(&tweak.id)
        {
            plan.push(FirstLogonTask::ApplyTweak(tweak.clone()));
        }
    }

    // Before any app installs, so tools like the NVIDIA App already find their GPU driver
    plan.push(FirstLogonTask::WindowsUpdateDrivers);

    let needs_winget = !config.selected_software_ids.is_empty()
        || config.custom_software.iter().any(|c| {
            matches!(
                c.source,
                bootstick_core::model::software::CustomSoftwareSource::WingetId { .. }
            )
        });
    if needs_winget {
        plan.push(FirstLogonTask::BootstrapWinget);
    }

    for sw in &catalogs.software {
        if config.selected_software_ids.contains(&sw.id) {
            plan.push(FirstLogonTask::InstallCatalogApp(sw.clone()));
        }
    }

    for custom in &config.custom_software {
        plan.push(FirstLogonTask::InstallCustomApp(custom.clone()));
    }

    plan
}

/// Encapsulates state persistence, retry filtering, and live GUI event emission for `first-logon`.
struct TaskRunner<'a> {
    paths: &'a AgentPaths,
    state: AgentState,
    records: Vec<TaskRecord>,
    retrying: bool,
    retry_ids: Vec<String>,
    dry_run: bool,
    tx: &'a Sender<AgentEvent>,
}

impl<'a> TaskRunner<'a> {
    fn new(
        paths: &'a AgentPaths,
        plan: &[FirstLogonTask],
        retry_from: Option<&[TaskRecord]>,
        dry_run: bool,
        tx: &'a Sender<AgentEvent>,
    ) -> Self {
        let state = AgentState::load(&paths.work_dir);
        let retrying = retry_from.is_some();
        let records = match retry_from {
            Some(previous) => previous.to_vec(),
            None => plan.iter().map(FirstLogonTask::to_record).collect(),
        };
        let retry_ids = records
            .iter()
            .filter(|r| retrying && r.status == TaskStatus::Failed)
            .map(|r| r.id.clone())
            .collect();

        if !retrying {
            let _ = tx.send(AgentEvent::InitTasks(records.clone()));
        }

        Self {
            paths,
            state,
            records,
            retrying,
            retry_ids,
            dry_run,
            tx,
        }
    }

    fn has_record(&self, task_id: &str) -> bool {
        self.records.iter().any(|r| r.id == task_id)
    }

    fn should_run(&self, task_id: &str) -> bool {
        if self.retrying {
            self.retry_ids.iter().any(|f| f == task_id)
        } else {
            !self.state.is_done(task_id)
        }
    }

    fn update_task(&mut self, id: &str, status: TaskStatus, detail: String) {
        if let Some(r) = self.records.iter_mut().find(|r| r.id == id) {
            r.status = status;
            r.detail = detail.clone();
        }
        let _ = self.tx.send(AgentEvent::TaskUpdated {
            id: id.to_string(),
            status,
            detail: detail.clone(),
        });
        let _ = self
            .tx
            .send(AgentEvent::Log(format!("[{:?}] {id}: {detail}", status)));
    }

    fn mark_success(&mut self, id: &str, detail: String) {
        self.state.mark_done(id);
        self.state.save(&self.paths.work_dir, self.dry_run);
        self.update_task(id, TaskStatus::Success, detail);
    }

    fn mark_skipped_done(&mut self, id: &str, detail: String) {
        self.state.mark_done(id);
        self.state.save(&self.paths.work_dir, self.dry_run);
        self.update_task(id, TaskStatus::Skipped, detail);
    }

    /// Runs a single task if present and pending; automatically emits Skipped/Running/Success/Failed
    /// and persists `AgentState` atomically on completion. Returns `true` if it succeeded now.
    fn run_task<F>(&mut self, task_id: &str, skip_msg: &str, running_msg: String, f: F) -> bool
    where
        F: FnOnce() -> Result<String, String>,
    {
        if !self.has_record(task_id) {
            return false;
        }
        if !self.should_run(task_id) {
            if !self.retrying {
                self.update_task(task_id, TaskStatus::Skipped, skip_msg.into());
            }
            return false;
        }
        self.update_task(task_id, TaskStatus::Running, running_msg);
        match f() {
            Ok(msg) => {
                self.mark_success(task_id, msg);
                true
            }
            Err(e) => {
                self.update_task(task_id, TaskStatus::Failed, e);
                false
            }
        }
    }
}

/// Runs `net.exe user <username> /logonpasswordchg:yes` right at the start of `first-logon`
/// (immediately after `clear_autologon_credentials()`) so Windows prompts the user to choose a
/// password on their next sign-in, even if the remaining setup tasks are interrupted.
fn enforce_password_change_at_next_login(username: &str, dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok(format!(
            "[Dry-Run] Enabled password prompt at next sign-in for '{username}'."
        ));
    }
    let out = hidden_command("net.exe")
        .args(["user", username, "/logonpasswordchg:yes"])
        .output()
        .map_err(|e| format!("Failed to launch net.exe: {e}"))?;
    if out.status.success() {
        Ok(format!(
            "Account '{username}' will prompt to choose a password at the next sign-in."
        ))
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        Err(format!(
            "net user /logonpasswordchg:yes failed: {}",
            format!("{stdout} {stderr}").trim()
        ))
    }
}

/// Registers an elevated one-time resume Scheduled Task (`BootstickPostInstall`) for LocalAccount
/// mode so if an installer forces a reboot mid-way through `first-logon`, the resumed run starts
/// elevated (`-RunLevel Highest`) in this user's interactive session with zero UAC prompt.
/// Removed automatically by `finalize_and_write_report` once setup finishes.
const LOCAL_RESUME_TASK_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$action = New-ScheduledTaskAction -Execute $env:BOOTSTICK_AGENT_EXE -Argument '--phase first-logon'
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:BOOTSTICK_RESUME_USER
$principal = New-ScheduledTaskPrincipal -UserId $env:BOOTSTICK_RESUME_USER -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskName 'BootstickPostInstall' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
"#;

fn register_local_resume_task(work_dir: &std::path::Path, fallback_username: &str) {
    let resume_user = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_username.trim().to_string());
    if resume_user.is_empty() {
        return;
    }
    let agent_exe = work_dir.join("bootstick-agent.exe");
    let _ = hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            LOCAL_RESUME_TASK_SCRIPT,
        ])
        .env("BOOTSTICK_AGENT_EXE", &agent_exe)
        .env("BOOTSTICK_RESUME_USER", &resume_user)
        .output();
}

/// Windows Update driver step. "Bootstick for another Computer" installs every non-optional driver
/// offer; "Bootstick for this Computer" only runs when devices without a driver (Code 28) remain after
/// the backed-up drivers, and only installs offers for exactly those devices.
fn run_windows_update_driver_task(
    runner: &mut TaskRunner<'_>,
    tid: &str,
    config: &SetupConfig,
    dry_run: bool,
    tx: &Sender<AgentEvent>,
) {
    if !runner.has_record(tid) {
        return;
    }
    if !runner.should_run(tid) {
        if !runner.retrying {
            runner.update_task(tid, TaskStatus::Skipped, "Already completed.".into());
        }
        return;
    }

    let install_all = config.target_scope == TargetScope::AnotherPc;
    if dry_run {
        let scope = if install_all {
            "all recommended drivers"
        } else {
            "drivers for devices without a driver"
        };
        runner.mark_success(tid, format!("[Dry-Run] Windows Update searched for {scope}."));
        return;
    }

    let missing: Vec<ProblemDevice> = query_problem_devices()
        .into_iter()
        .filter(ProblemDevice::is_missing_driver)
        .collect();
    if !install_all && missing.is_empty() {
        runner.mark_skipped_done(
            tid,
            "All devices already have a driver — Windows Update not needed.".into(),
        );
        return;
    }

    if !winget::check_internet() {
        let _ = tx.send(AgentEvent::NeedNetwork {
            message: "No active internet connection detected. Please connect to Wi-Fi or Ethernet and click 'Retry Failed' to search Windows Update for drivers.".into(),
        });
        runner.update_task(
            tid,
            TaskStatus::Failed,
            "No internet connection — Windows Update could not be searched for drivers.".into(),
        );
        return;
    }

    runner.update_task(
        tid,
        TaskStatus::Running,
        format!(
            "Searching Windows Update for drivers ({} device(s) without driver; this can take several minutes)...",
            missing.len()
        ),
    );
    let ids = windows_update::missing_driver_ids(&missing);
    let outcome = windows_update::install_drivers_from_windows_update(install_all, &ids);
    windows_update::rescan_devices();

    if outcome.restart_recommended {
        if let Some(r) = runner.records.iter_mut().find(|r| r.id == tid) {
            r.restart_recommended = true;
        }
    }
    if outcome.success {
        runner.mark_success(tid, outcome.message);
    } else {
        if outcome.needs_network {
            let _ = tx.send(AgentEvent::NeedNetwork {
                message: outcome.message.clone(),
            });
        }
        runner.update_task(tid, TaskStatus::Failed, outcome.message);
    }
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
    let plan = build_first_logon_plan(config, catalogs);
    let mut runner = TaskRunner::new(paths, &plan, retry_from, dry_run, tx);
    let mut tweaks_applied_now: Vec<String> = Vec::new();

    // Clear Winlogon AutoAdminLogon & DefaultPassword immediately at start of first-logon
    // (never wait 20+ minutes until after software installation completes!)
    clear_autologon_credentials(dry_run);

    // Ensure an unexpected reboot mid-setup resumes ELEVATED via state.json in LocalAccount mode
    // (reuses the same 'BootstickPostInstall' Scheduled Task that finalize_and_write_report removes)
    if !dry_run {
        if let AccountMode::LocalAccount { username, .. } = &config.windows.account_mode {
            register_local_resume_task(&paths.work_dir, username);
        }
    }

    let _ = tx.send(AgentEvent::Log(format!(
        "Starting automated setup for {} (Dry-Run: {})...",
        config.windows.target_os.display_name(),
        dry_run
    )));

    // Pre-collect all pending user-level bloatware items so they run in ONE batched PowerShell call
    let mut pending_bloat: Vec<BloatwareCatalogItem> = Vec::new();
    let mut bloat_batch_executed = false;

    for task in &plan {
        if let FirstLogonTask::RemoveBloatware(item) = task {
            let tid = task.id();
            if runner.has_record(&tid) {
                if runner.should_run(&tid) {
                    pending_bloat.push(item.clone());
                } else if !runner.retrying {
                    runner.update_task(&tid, TaskStatus::Skipped, "Already completed.".into());
                }
            }
        }
    }

    let mut winget_exe: Option<PathBuf> = None;

    for task in &plan {
        let tid = task.id();
        match task {
            FirstLogonTask::CreateRestorePoint => {
                if runner.has_record(&tid) {
                    if !runner.should_run(&tid) {
                        if !runner.retrying {
                            runner.update_task(&tid, TaskStatus::Skipped, "Already completed.".into());
                        }
                    } else {
                        runner.update_task(
                            &tid,
                            TaskStatus::Running,
                            "Creating Windows System Restore Point & Undo script...".into(),
                        );
                        let undo_path =
                            registry::write_undo_script(&paths.work_dir, config, catalogs, dry_run);
                        let undo_note = undo_path
                            .map(|p| format!(" Undo script saved to {}.", p.display()))
                            .unwrap_or_default();
                        match registry::create_restore_point(dry_run) {
                            Ok(msg) => runner.mark_success(&tid, format!("{msg}{undo_note}")),
                            Err(e) => runner.mark_skipped_done(
                                &tid,
                                format!("Restore point skipped ({e}).{undo_note}"),
                            ),
                        }
                    }
                }
            }
            FirstLogonTask::RemoveBloatware(_) => {
                if !bloat_batch_executed && !pending_bloat.is_empty() {
                    bloat_batch_executed = true;
                    for item in &pending_bloat {
                        runner.update_task(
                            &format!("bloat_{}", item.id),
                            TaskStatus::Running,
                            "Removing (batched)...".into(),
                        );
                    }
                    let refs: Vec<&BloatwareCatalogItem> = pending_bloat.iter().collect();
                    for (item_id, res) in bloatware::remove_user_bloatware_batch(&refs, dry_run) {
                        let b_tid = format!("bloat_{item_id}");
                        match res {
                            Ok(msg) => runner.mark_success(&b_tid, msg),
                            Err(e) => runner.update_task(&b_tid, TaskStatus::Failed, e),
                        }
                    }
                }
            }
            FirstLogonTask::ApplyTweak(tweak) => {
                if runner.run_task(&tid, "Already completed.", "Applying...".into(), || {
                    registry::apply_tweak(tweak, dry_run)
                }) {
                    tweaks_applied_now.push(tid);
                }
            }
            FirstLogonTask::WindowsUpdateDrivers => {
                run_windows_update_driver_task(&mut runner, &tid, config, dry_run, tx);
            }
            FirstLogonTask::BootstrapWinget => {
                let winget_needed_now = runner
                    .records
                    .iter()
                    .any(|r| task_needs_winget(&r.id, config) && runner.should_run(&r.id));
                if runner.has_record(&tid) && !winget_needed_now {
                    if !runner.retrying {
                        runner.update_task(
                            &tid,
                            TaskStatus::Skipped,
                            "Not needed (no WinGet installs pending).".into(),
                        );
                    }
                } else if runner.has_record(&tid) {
                    if !dry_run && !winget::check_internet() {
                        let _ = tx.send(AgentEvent::NeedNetwork {
                            message: "No active internet connection detected. Please connect to Wi-Fi or Ethernet and click 'Retry Failed' (local installers will still run).".into(),
                        });
                        runner.update_task(
                            &tid,
                            TaskStatus::Failed,
                            "No internet connection detected.".into(),
                        );
                    } else {
                        runner.update_task(
                            &tid,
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
                                let detail = format!("WinGet ready ({}).", exe.display());
                                winget_exe = Some(exe);
                                runner.update_task(&tid, TaskStatus::Success, detail);
                            }
                            Err(e) => runner.update_task(&tid, TaskStatus::Failed, e),
                        }
                    }
                }
            }
            FirstLogonTask::InstallCatalogApp(sw) => {
                if !runner.has_record(&tid) {
                    continue;
                }
                if !runner.should_run(&tid) {
                    if !runner.retrying {
                        runner.update_task(&tid, TaskStatus::Skipped, "Already installed.".into());
                    }
                    continue;
                }
                let Some(ref exe) = winget_exe else {
                    runner.update_task(
                        &tid,
                        TaskStatus::Failed,
                        "Skipped because WinGet or internet was unavailable.".into(),
                    );
                    continue;
                };
                runner.update_task(
                    &tid,
                    TaskStatus::Running,
                    format!("Installing {} via WinGet...", sw.winget_id),
                );
                let outcome = winget::install_winget_package(
                    exe,
                    &sw.winget_id,
                    &sw.name,
                    sw.source.as_deref(),
                    sw.install_location.as_deref(),
                    sw.requires_non_elevated,
                    dry_run,
                );
                if outcome.restart_recommended {
                    if let Some(r) = runner.records.iter_mut().find(|r| r.id == tid) {
                        r.restart_recommended = true;
                    }
                }
                if outcome.success {
                    runner.mark_success(&tid, outcome.message);
                } else {
                    runner.update_task(&tid, TaskStatus::Failed, outcome.message);
                }
            }
            FirstLogonTask::InstallCustomApp(custom) => {
                let winget_ref = winget_exe.as_deref();
                runner.run_task(
                    &tid,
                    "Already installed.",
                    format!("Installing '{}'...", custom.name),
                    || {
                        custom_apps::install_custom_app(
                            custom,
                            winget_ref,
                            &paths.work_dir,
                            paths.usb_bootstick_dir.as_deref(),
                            dry_run,
                        )
                    },
                );
            }
            FirstLogonTask::RequirePasswordChange { username } => {
                runner.run_task(
                    &tid,
                    "Already configured.",
                    format!("Configuring password prompt for '{username}'..."),
                    || enforce_password_change_at_next_login(username, dry_run),
                );
            }
        }
    }

    // Restart Explorer only if user tweaks were applied in THIS run (taskbar/context menu/extensions)
    if !dry_run && !tweaks_applied_now.is_empty() {
        let _ = hidden_command("powershell.exe")
            .args(["-NoProfile", "-Command", RESTART_EXPLORER_SCRIPT])
            .output();
    }

    runner.state.first_logon_completed = runner
        .records
        .iter()
        .all(|r| r.status != TaskStatus::Failed);
    // Keep the resume task for failed steps (e.g. no internet yet) for a limited number of runs
    let auto_retry = if dry_run {
        AutoRetry::NotNeeded
    } else {
        let (failed_runs, retry) =
            decide_auto_retry(runner.state.failed_runs, !runner.state.first_logon_completed);
        runner.state.failed_runs = failed_runs;
        retry
    };
    runner.state.save(&paths.work_dir, dry_run);
    let retry_note = crate::report::auto_retry_note(auto_retry);
    if !retry_note.is_empty() {
        let _ = tx.send(AgentEvent::Log(retry_note.trim_end().to_string()));
    }

    // Staged drivers/installers/offline bundles can take several GB. Once everything succeeded they
    // are no longer needed; after a failure they stay so "Retry Failed" can still use them.
    if runner.state.first_logon_completed && !dry_run {
        let freed = cleanup_staged_payload(&paths.work_dir);
        if freed > 0 {
            let _ = tx.send(AgentEvent::Log(format!(
                "Removed staged setup files from {} ({:.1} MB freed).",
                paths.work_dir.display(),
                freed as f64 / (1024.0 * 1024.0)
            )));
        }
    }

    // Final Device Manager check: anything still without a working driver goes into the report
    let driver_check = if dry_run {
        None
    } else {
        let devices = query_problem_devices();
        let _ = tx.send(AgentEvent::Log(if devices.is_empty() {
            "Driver check: all detected devices have a working driver.".into()
        } else {
            format!(
                "Driver check: {} device(s) still need attention (see Setup_Report.txt).",
                devices.len()
            )
        }));
        Some(devices)
    };

    let report_path = finalize_and_write_report(
        config,
        &runner.records,
        &paths.work_dir,
        paths.usb_bootstick_dir.as_deref(),
        runner.records.iter().any(|r| r.restart_recommended),
        driver_check.as_deref(),
        auto_retry,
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
        assert!(!s.to_ascii_lowercase().contains("schtasks"));
        assert!(!s.contains("-UserId"));
    }

    #[test]
    fn windows_update_driver_step_runs_before_any_app_install() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.selected_software_ids = [catalogs.software[0].id.clone()].into_iter().collect();
        let ids: Vec<String> = build_first_logon_plan(&cfg, &catalogs)
            .iter()
            .map(FirstLogonTask::id)
            .collect();
        let wu = ids.iter().position(|id| id == "windows_update_drivers").unwrap();
        let winget = ids.iter().position(|id| id == "bootstrap_winget").unwrap();
        let first_app = ids.iter().position(|id| id.starts_with("sw_")).unwrap();
        assert!(wu < winget && wu < first_app);
    }

    #[test]
    fn local_resume_task_runs_elevated_for_target_user_without_runonce() {
        let s = LOCAL_RESUME_TASK_SCRIPT;
        assert!(s.contains("-Execute $env:BOOTSTICK_AGENT_EXE"));
        assert!(s.contains("--phase first-logon"));
        assert!(s.contains("-AtLogOn -User $env:BOOTSTICK_RESUME_USER"));
        assert!(s.contains("-UserId $env:BOOTSTICK_RESUME_USER"));
        assert!(s.contains("-LogonType Interactive"));
        assert!(s.contains("-RunLevel Highest"));
        assert!(s.contains("'BootstickPostInstall'"));
        assert!(!s.to_ascii_lowercase().contains("runonce"));
        assert!(!s.to_ascii_lowercase().contains("schtasks"));
    }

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
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        let sw = catalogs.software[0].clone();
        cfg.selected_software_ids = [sw.id.clone()].into_iter().collect();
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

        let (mut records, _) = run_and_collect(&paths, &cfg, &catalogs, None);
        let sw_task = format!("sw_{}", sw.id);
        assert_eq!(
            records.iter().find(|r| r.id == sw_task).unwrap().status,
            TaskStatus::Success
        );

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

        assert!(
            updated.iter().all(|id| id == "custom_tool"),
            "updated: {updated:?}"
        );
        assert!(!updated.is_empty());
        let status_of = |id: &str| after_retry.iter().find(|r| r.id == id).unwrap().status;
        assert_eq!(status_of("custom_tool"), TaskStatus::Success);
        assert_eq!(status_of(&sw_task), TaskStatus::Success);
        assert_eq!(status_of("bootstrap_winget"), TaskStatus::Success);

        let report = std::fs::read_to_string(work.join("Setup_Report_DryRun.txt")).unwrap();
        assert!(!report.contains("[SKIPPED]"), "{report}");
        assert!(report.contains("recommend restarting"), "{report}");

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn require_password_change_runs_first_in_first_logon() {
        let work =
            std::env::temp_dir().join(format!("bootstick_pwchg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        let paths = AgentPaths {
            config_path: work.join("bootstick-config.json"),
            usb_bootstick_dir: None,
            work_dir: work.clone(),
        };

        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };

        let (records, updated) = run_and_collect(&paths, &cfg, &catalogs, None);
        let first = records.first().expect("task list must not be empty");
        assert_eq!(first.id, "require_password_change");
        assert_eq!(first.status, TaskStatus::Success);
        assert_eq!(
            updated.first().map(String::as_str),
            Some("require_password_change"),
            "password-change flag must execute before restore point/bloatware/software tasks"
        );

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
        assert!(!staged_drivers_match_this_pc(None, None));
        assert!(!staged_drivers_match_this_pc(Some(&hw), None));
        assert!(!staged_drivers_match_this_pc(None, Some(&id_a)));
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
        assert!(work.join("bootstick-agent.exe").is_file());
        assert!(work.join("Undo_Bootstick_Tweaks.ps1").is_file());

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn explorer_restart_script_does_not_open_an_extra_window() {
        assert!(RESTART_EXPLORER_SCRIPT.contains("if (-not (Get-Process -Name explorer"));
    }
}
