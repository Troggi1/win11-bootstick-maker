//! Orchestration of the `specialize` and `first-logon` post-install task pipelines,
//! state persistence, scheduled-task resume hooks, staged payload cleanup, and live UI events.

pub mod bloatware;
pub mod custom_apps;
pub mod registry;
pub mod windows_update;
pub mod winget;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::hardware::pnp_check::{query_problem_devices, ProblemDevice};
use bootstick_core::model::config::{SetupConfig, TargetScope};
use bootstick_core::model::hardware::{HardwareProfile, PcIdentity};
use bootstick_core::model::software::{
    CustomSoftwareItem, CustomSoftwareSource, SoftwareCatalogItem,
};
use bootstick_core::model::tweaks::{BloatwareCatalogItem, TweakCatalogItem, TweakPhase};
use bootstick_core::model::windows::AccountMode;
use bootstick_core::system::{
    clear_readonly_recursive, dir_size_bytes, hidden_command, ps, run_with_timeout, KeepAwake,
};

use crate::locator::AgentPaths;
use crate::report::{
    auto_retry_note, clear_autologon_credentials, decide_auto_retry, finalize_and_write_report,
    scrub_cached_unattend_files, AutoRetry, TaskRecord, TaskStatus,
};
use crate::state::AgentState;

/// Live progress events streamed from [`run_first_logon`] to the GUI or console runner.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    InitTasks(Vec<TaskRecord>),
    TaskUpdated {
        id: String,
        status: TaskStatus,
        detail: String,
        restart_recommended: bool,
    },
    Log(String),
    NeedNetwork {
        message: String,
    },
    Finished {
        report_path: Option<PathBuf>,
    },
}

/// Unified result returned by individual post-install task runners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskOutcome {
    pub success: bool,
    pub message: String,
    pub restart_recommended: bool,
    /// True when the failure looks like a missing internet connection ("Retry Failed" helps).
    pub needs_network: bool,
}

impl TaskOutcome {
    pub fn ok(m: impl Into<String>) -> Self {
        Self {
            success: true,
            message: m.into(),
            restart_recommended: false,
            needs_network: false,
        }
    }
    pub fn ok_restart(m: impl Into<String>) -> Self {
        Self {
            success: true,
            message: m.into(),
            restart_recommended: true,
            needs_network: false,
        }
    }
    pub fn err(m: impl Into<String>) -> Self {
        Self {
            success: false,
            message: m.into(),
            restart_recommended: false,
            needs_network: false,
        }
    }
}

/// Applies a status/detail update to the matching [`TaskRecord`] while preserving any prior
/// `restart_recommended` flag across retries.
pub fn apply_task_update(
    recs: &mut [TaskRecord],
    id: &str,
    status: TaskStatus,
    detail: String,
    restart: bool,
) {
    if let Some(r) = recs.iter_mut().find(|r| r.id == id) {
        r.status = status;
        r.detail = detail;
        r.restart_recommended |= restart;
    }
}

/// Registers the one-time First-Logon task for Microsoft Account mode.
///
/// `specialize` runs as SYSTEM, so a plain `schtasks /Create` (without a principal) would make the
/// task run as SYSTEM in invisible session 0: no agent window, HKCU tweaks in the SYSTEM hive,
/// no per-user WinGet. A group principal (`BUILTIN\Administrators`, language-independent SID
/// `S-1-5-32-544`) runs the task elevated inside the session of whichever administrator logs on —
/// the first Microsoft account created during OOBE is always a member.
const MSA_FIRST_LOGON_TASK_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\n\
$a = New-ScheduledTaskAction -Execute 'C:\\ProgramData\\Bootstick\\bootstick-agent.exe' -Argument '--phase first-logon'\n\
$t = New-ScheduledTaskTrigger -AtLogOn\n\
$p = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-544' -RunLevel Highest\n\
$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)\n\
Register-ScheduledTask -TaskName 'BootstickPostInstall' -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null";

/// Registers an elevated one-time resume Scheduled Task (`BootstickPostInstall`) for LocalAccount
/// mode so if an installer forces a reboot mid-way through `first-logon`, the resumed run starts
/// elevated (`-RunLevel Highest`) in this user's interactive session with zero UAC prompt.
/// Removed automatically by `finalize_and_write_report` once setup finishes.
const LOCAL_RESUME_TASK_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'\n\
$a = New-ScheduledTaskAction -Execute $env:BOOTSTICK_AGENT_EXE -Argument '--phase first-logon'\n\
$t = New-ScheduledTaskTrigger -AtLogOn -User $env:BOOTSTICK_RESUME_USER\n\
$p = New-ScheduledTaskPrincipal -UserId $env:BOOTSTICK_RESUME_USER -LogonType Interactive -RunLevel Highest\n\
$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)\n\
Register-ScheduledTask -TaskName 'BootstickPostInstall' -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null";

/// Kills Explorer and lets Windows restart the shell itself (`AutoRestartShell`). Only if no
/// Explorer comes back is it started manually — an unconditional `Start-Process explorer.exe`
/// right after `Stop-Process` opens an extra File Explorer window.
const RESTART_EXPLORER_SCRIPT: &str = "Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 3; if (-not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }";

/// Deletes staged payload folders (`drivers`, `installers`, `offline`) under `work_dir` after
/// clearing read-only attributes, returning the number of bytes freed. The agent binary, config,
/// state, report, and undo script stay intact.
fn cleanup_staged_payload(work_dir: &Path) -> u64 {
    ["drivers", "installers", "offline"]
        .iter()
        .map(|n| work_dir.join(n))
        .filter(|d| d.is_dir())
        .map(|d| {
            let sz = dir_size_bytes(&d);
            clear_readonly_recursive(&d);
            if std::fs::remove_dir_all(&d).is_ok() {
                sz
            } else {
                0
            }
        })
        .sum()
}

/// True for tasks that can only run through WinGet (catalog apps and custom WinGet packages).
fn task_needs_winget(id: &str, cfg: &SetupConfig) -> bool {
    id.starts_with("sw_")
        || cfg.custom_software.iter().any(|c| {
            id == format!("custom_{}", c.id)
                && matches!(c.source, CustomSoftwareSource::WingetId { .. })
        })
}

/// `pnputil /add-driver … /install` reports several success variants besides `0`:
/// `3010` (`ERROR_SUCCESS_REBOOT_REQUIRED`, common for GPU/chipset drivers) and
/// `259` (`ERROR_NO_MORE_ITEMS`, nothing left to install or already up to date).
fn pnputil_install_succeeded(code: Option<i32>) -> bool {
    matches!(code, Some(0 | 3010 | 259))
}

/// Backed-up drivers come from the PC that created the stick. Install them only when this PC is
/// provably the same one (SMBIOS UUID or motherboard match); without a saved profile or verified
/// identity we cannot know, so skip them safely.
fn staged_drivers_match_this_pc(saved: Option<&HardwareProfile>, cur: Option<&PcIdentity>) -> bool {
    matches!((saved, cur), (Some(hw), Some(id)) if hw.matches_pc_identity(id))
}

/// Runs the `specialize` phase (SYSTEM context, headless, before user profile creation):
/// machine-wide HKLM tweaks, provisioned bloatware removal, same-PC staged driver installation,
/// and Microsoft Account logon task registration.
pub fn run_specialize(
    paths: &AgentPaths,
    cfg: &SetupConfig,
    cat: &CatalogBundle,
    dry_run: bool,
) -> Result<(), String> {
    let mut state = AgentState::load(&paths.work_dir);
    let mut log = vec![format!(
        "=== Bootstick Agent: specialize phase (dry_run={dry_run}) ==="
    )];

    for t in cat.tweaks.iter().filter(|t| {
        t.phase == TweakPhase::Specialize
            && !t.actions.is_empty()
            && cfg.enabled_tweak_ids.contains(&t.id)
    }) {
        let tid = format!("spec_tweak_{}", t.id);
        if !state.is_done(&tid) {
            match registry::apply_tweak(t, dry_run) {
                Ok(m) => {
                    log.push(format!("[OK] {m}"));
                    state.mark_done(tid);
                }
                Err(e) => log.push(format!("[ERROR] Tweak '{}': {e}", t.name)),
            }
        }
    }

    let bloat: Vec<_> = cat
        .bloatware
        .iter()
        .filter(|i| {
            cfg.remove_bloatware_ids.contains(&i.id)
                && !state.is_done(&format!("spec_bloat_{}", i.id))
        })
        .collect();
    if !bloat.is_empty() {
        for (id, res) in bloatware::remove_provisioned_bloatware_batch(&bloat, dry_run) {
            match res {
                Ok(m) => {
                    log.push(format!("[OK] {m}"));
                    state.mark_done(format!("spec_bloat_{id}"));
                }
                Err(e) => log.push(format!("[WARN] Bloatware '{id}': {e}")),
            }
        }
    }

    let drv = paths.work_dir.join("drivers");
    if drv.is_dir() && !state.is_done("spec_drivers") {
        let cur = bootstick_core::hardware::detect_pc_identity();
        if !staged_drivers_match_this_pc(cfg.hardware_profile.as_ref(), Some(&cur)) {
            log.push("[INFO] Target PC differs from source PC (or could not be verified) — backed-up PC drivers were safely skipped.".into());
            state.mark_done("spec_drivers");
        } else if dry_run {
            log.push(
                "[OK] [Dry-Run] Backed-up device drivers (GPU/Chipset/Audio) installed.".into(),
            );
        } else {
            let mut cmd = hidden_command("pnputil.exe");
            cmd.args([
                "/add-driver",
                &drv.join("*.inf").to_string_lossy(),
                "/subdirs",
                "/install",
            ]);
            let out = run_with_timeout(cmd, Duration::from_secs(15 * 60), None);
            if out.timed_out {
                log.push("[WARN] pnputil driver install timed out after 15 minutes.".into());
            } else if pnputil_install_succeeded(out.exit_code) {
                log.push(format!(
                    "[OK] Backed-up device drivers (GPU/Chipset/Audio) installed{}.",
                    if out.exit_code == Some(3010) {
                        " (restart required to finish)"
                    } else {
                        ""
                    }
                ));
                state.mark_done("spec_drivers");
            } else {
                log.push(format!(
                    "[WARN] pnputil driver install exited with {:?}: {}",
                    out.exit_code,
                    out.combined_output()
                ));
            }
        }
    }

    if matches!(cfg.windows.account_mode, AccountMode::MicrosoftAccount) && !dry_run {
        match ps::run(MSA_FIRST_LOGON_TASK_SCRIPT, ps::NO_ENV) {
            Ok(_) => log
                .push("[OK] Registered one-time First-Logon task (Microsoft Account mode).".into()),
            Err(e) => log.push(format!("[WARN] Scheduled Task registration failed: {e}")),
        }
    }

    state.specialize_completed = true;
    state.save(&paths.work_dir, dry_run);
    if dry_run {
        for l in log {
            println!("{l}");
        }
    } else {
        crate::write_work_log(&paths.work_dir, "specialize.log", &log.join("\n"), false);
    }
    Ok(())
}

/// Typed task plan built once for the `first-logon` phase (single source of truth for both
/// UI task records and task execution).
#[derive(Debug, Clone)]
enum FirstLogonTask {
    /// Runs FIRST in `first-logon`, immediately after `clear_autologon_credentials()` and
    /// `scrub_cached_unattend_files()`. Doing this upfront ensures an admin account is never left
    /// without a password if setup is aborted or the PC reboots early.
    RequirePasswordChange(String),
    CreateRestorePoint,
    RemoveBloatware(BloatwareCatalogItem),
    ApplyTweak(TweakCatalogItem),
    /// Searches Windows Update for missing device drivers (all non-optional offers on "another
    /// Computer", only Code 28 devices on "this Computer") before app installs so tools like the
    /// NVIDIA App already see their GPU driver.
    WindowsUpdateDrivers,
    BootstrapWinget,
    InstallCatalogApp(SoftwareCatalogItem),
    InstallCustomApp(CustomSoftwareItem),
}

impl FirstLogonTask {
    fn id(&self) -> String {
        match self {
            Self::RequirePasswordChange(_) => "require_password_change".into(),
            Self::CreateRestorePoint => "create_restore_point".into(),
            Self::RemoveBloatware(i) => format!("bloat_{}", i.id),
            Self::ApplyTweak(t) => format!("tweak_{}", t.id),
            Self::WindowsUpdateDrivers => "windows_update_drivers".into(),
            Self::BootstrapWinget => "bootstrap_winget".into(),
            Self::InstallCatalogApp(s) => format!("sw_{}", s.id),
            Self::InstallCustomApp(c) => format!("custom_{}", c.id),
        }
    }
    fn to_record(&self) -> TaskRecord {
        let (label, cat, detail) = match self {
            Self::RequirePasswordChange(u) => (
                format!("Prompt '{u}' to set password at next sign-in"),
                "Security",
                "Waiting...".into(),
            ),
            Self::CreateRestorePoint => (
                "Create System Restore Point & Undo Script".into(),
                "Safety",
                "Waiting...".into(),
            ),
            Self::RemoveBloatware(i) => (i.name.clone(), "Bloatware", "Waiting...".into()),
            Self::ApplyTweak(t) => (t.name.clone(), t.category.as_str(), "Waiting...".into()),
            Self::WindowsUpdateDrivers => (
                "Install missing drivers via Windows Update".into(),
                "Drivers",
                "Waiting...".into(),
            ),
            Self::BootstrapWinget => (
                "Check & prepare WinGet package manager".into(),
                "System",
                "Waiting...".into(),
            ),
            Self::InstallCatalogApp(s) => (
                s.name.clone(),
                "Software",
                format!("WinGet: {}", s.winget_id),
            ),
            Self::InstallCustomApp(c) => (c.name.clone(), "Custom Software", c.source_label()),
        };
        TaskRecord {
            id: self.id(),
            label,
            category: cat.into(),
            status: TaskStatus::Pending,
            restart_recommended: false,
            detail,
        }
    }
}

fn build_first_logon_plan(cfg: &SetupConfig, cat: &CatalogBundle) -> Vec<FirstLogonTask> {
    use FirstLogonTask::*;
    let mut plan = Vec::new();
    if let AccountMode::LocalAccount {
        username,
        require_password_change_at_next_login: true,
        ..
    } = &cfg.windows.account_mode
    {
        if !username.trim().is_empty() {
            plan.push(RequirePasswordChange(username.trim().into()));
        }
    }
    if cat.has_undoable_tweaks(&cfg.enabled_tweak_ids) || !cfg.remove_bloatware_ids.is_empty() {
        plan.push(CreateRestorePoint);
    }
    plan.extend(
        cat.bloatware
            .iter()
            .filter(|i| cfg.remove_bloatware_ids.contains(&i.id))
            .cloned()
            .map(RemoveBloatware),
    );
    plan.extend(
        cat.tweaks
            .iter()
            .filter(|t| {
                t.phase == TweakPhase::FirstLogon
                    && !t.actions.is_empty()
                    && cfg.enabled_tweak_ids.contains(&t.id)
            })
            .cloned()
            .map(ApplyTweak),
    );
    plan.push(WindowsUpdateDrivers);
    let sel: Vec<_> = cat
        .software
        .iter()
        .filter(|s| cfg.selected_software_ids.contains(&s.id))
        .collect();
    if !sel.is_empty()
        || cfg
            .custom_software
            .iter()
            .any(|c| matches!(c.source, CustomSoftwareSource::WingetId { .. }))
    {
        plan.push(BootstrapWinget);
    }
    plan.extend(sel.into_iter().cloned().map(InstallCatalogApp));
    plan.extend(cfg.custom_software.iter().cloned().map(InstallCustomApp));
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
        retry: Option<&[TaskRecord]>,
        dry_run: bool,
        tx: &'a Sender<AgentEvent>,
    ) -> Self {
        let (state, retrying) = (AgentState::load(&paths.work_dir), retry.is_some());
        let records = retry
            .map(|p| p.to_vec())
            .unwrap_or_else(|| plan.iter().map(FirstLogonTask::to_record).collect());
        let retry_ids = records
            .iter()
            .filter(|r| retrying && !matches!(r.status, TaskStatus::Success | TaskStatus::Skipped))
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
    fn log(&self, msg: impl Into<String>) {
        let _ = self.tx.send(AgentEvent::Log(msg.into()));
    }
    fn has_record(&self, id: &str) -> bool {
        self.records.iter().any(|r| r.id == id)
    }
    fn should_run(&self, id: &str) -> bool {
        if self.retrying {
            self.retry_ids.iter().any(|f| f == id)
        } else {
            !self.state.is_done(id)
        }
    }
    fn prepare(&mut self, id: &str, skip: &str) -> bool {
        if !self.has_record(id) {
            return false;
        }
        if !self.should_run(id) {
            if !self.retrying {
                self.set(id, TaskStatus::Skipped, skip);
            }
            return false;
        }
        true
    }
    fn set(&mut self, id: &str, st: TaskStatus, detail: impl Into<String>) {
        self.update(id, st, detail.into(), false);
    }
    fn update(&mut self, id: &str, status: TaskStatus, detail: String, restart: bool) {
        apply_task_update(&mut self.records, id, status, detail.clone(), restart);
        let _ = self.tx.send(AgentEvent::TaskUpdated {
            id: id.into(),
            status,
            detail: detail.clone(),
            restart_recommended: restart,
        });
        self.log(format!("[{status:?}] {id}: {detail}"));
    }
    fn mark_done(&mut self, id: &str, st: TaskStatus, detail: impl Into<String>, restart: bool) {
        self.state.mark_done(id);
        self.state.save(&self.paths.work_dir, self.dry_run);
        self.update(id, st, detail.into(), restart);
    }
    fn finish(&mut self, id: &str, out: TaskOutcome) -> bool {
        if out.success {
            self.mark_done(
                id,
                TaskStatus::Success,
                out.message,
                out.restart_recommended,
            );
            true
        } else {
            if out.needs_network {
                let _ = self.tx.send(AgentEvent::NeedNetwork {
                    message: out.message.clone(),
                });
            }
            self.update(id, TaskStatus::Failed, out.message, out.restart_recommended);
            false
        }
    }
    fn run_res(
        &mut self,
        id: &str,
        skip: &str,
        running: impl Into<String>,
        f: impl FnOnce() -> Result<String, String>,
    ) -> bool {
        if !self.prepare(id, skip) {
            return false;
        }
        self.set(id, TaskStatus::Running, running);
        self.finish(
            id,
            f().map(TaskOutcome::ok).unwrap_or_else(TaskOutcome::err),
        )
    }
}

/// Runs `net.exe user <username> /logonpasswordchg:yes` right at the start of `first-logon`
/// so Windows prompts the user to choose a password on their next sign-in, even if the remaining
/// setup tasks are interrupted.
fn enforce_password_change_at_next_login(user: &str, dry_run: bool) -> Result<String, String> {
    if dry_run {
        return Ok(format!(
            "[Dry-Run] Enabled password prompt at next sign-in for '{user}'."
        ));
    }
    let o = hidden_command("net.exe")
        .args(["user", user, "/logonpasswordchg:yes"])
        .output()
        .map_err(|e| format!("Failed to launch net.exe: {e}"))?;
    if o.status.success() {
        Ok(format!(
            "Account '{user}' will prompt to choose a password at the next sign-in."
        ))
    } else {
        Err(format!(
            "net user /logonpasswordchg:yes failed: {} {}",
            String::from_utf8_lossy(&o.stdout).trim(),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

fn register_local_resume_task(work_dir: &Path, fallback: &str) {
    let user = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.trim().into());
    if !user.is_empty() {
        let exe = work_dir.join("bootstick-agent.exe");
        let _ = ps::command(
            LOCAL_RESUME_TASK_SCRIPT,
            &[
                ("BOOTSTICK_AGENT_EXE", exe.as_os_str()),
                ("BOOTSTICK_RESUME_USER", std::ffi::OsStr::new(&user)),
            ],
        )
        .output();
    }
}

/// Windows Update driver step. "Bootstick for another Computer" installs every non-optional driver
/// offer; "Bootstick for this Computer" only runs when devices without a driver (Code 28) remain
/// after the backed-up drivers, and only installs offers for those devices.
fn run_wu_task(r: &mut TaskRunner<'_>, tid: &str, cfg: &SetupConfig, dry_run: bool) {
    if !r.prepare(tid, "Already completed.") {
        return;
    }
    let all = cfg.target_scope == TargetScope::AnotherPc;
    if dry_run {
        r.mark_done(
            tid,
            TaskStatus::Success,
            format!(
                "[Dry-Run] Windows Update searched for {}.",
                if all {
                    "all recommended drivers"
                } else {
                    "drivers for devices without a driver"
                }
            ),
            false,
        );
        return;
    }
    let missing: Vec<ProblemDevice> = query_problem_devices()
        .into_iter()
        .filter(ProblemDevice::is_missing_driver)
        .collect();
    if !all && missing.is_empty() {
        r.mark_done(
            tid,
            TaskStatus::Skipped,
            "All devices already have a driver — Windows Update not needed.",
            false,
        );
        return;
    }
    if !winget::check_internet() {
        let _ = r.tx.send(AgentEvent::NeedNetwork { message: "No active internet connection detected. Please connect to Wi-Fi or Ethernet and click 'Retry Failed' to search Windows Update for drivers.".into() });
        r.set(
            tid,
            TaskStatus::Failed,
            "No internet connection — Windows Update could not be searched for drivers.",
        );
        return;
    }
    r.set(tid, TaskStatus::Running, format!("Searching Windows Update for drivers ({} device(s) without driver; this can take several minutes)...", missing.len()));
    let out = windows_update::install_drivers_from_windows_update(
        all,
        &windows_update::missing_driver_ids(&missing),
    );
    windows_update::rescan_devices();
    r.finish(tid, out);
}

/// Runs the `first-logon` phase and streams progress events to the GUI (or headless listener).
///
/// Immediately clears Winlogon `AutoAdminLogon`/`DefaultPassword` and scrubs cached Panther
/// `unattend*.xml` files at startup so plaintext credentials never linger during software installs.
///
/// `retry`: the task list of a previous run ("Retry Failed" or crash recovery). Every unfinished
/// task (`Failed`, `Pending`, or `Running`) runs again; previously completed tasks keep their
/// existing status so neither the UI nor the final report turns earlier successes into "Skipped".
pub fn run_first_logon(
    paths: &AgentPaths,
    cfg: &SetupConfig,
    cat: &CatalogBundle,
    dry_run: bool,
    retry: Option<&[TaskRecord]>,
    cancel: &AtomicBool,
    tx: &Sender<AgentEvent>,
) {
    use FirstLogonTask::*;
    use TaskStatus::*;
    // Downloads and installs can run for a long time without any user input.
    let _awake = (!dry_run).then(KeepAwake::activate);
    let plan = build_first_logon_plan(cfg, cat);
    let mut r = TaskRunner::new(paths, &plan, retry, dry_run, tx);
    let mut tweaks_applied = false;

    // Clear Winlogon AutoAdminLogon & DefaultPassword and scrub cached Panther unattend XMLs
    // immediately at startup (never wait 20+ minutes until software installation completes).
    clear_autologon_credentials(dry_run);
    scrub_cached_unattend_files(dry_run);
    // Ensure an unexpected reboot mid-setup resumes elevated via state.json in LocalAccount mode
    // (reuses the same 'BootstickPostInstall' Scheduled Task that finalize_and_write_report removes).
    if !dry_run {
        if let AccountMode::LocalAccount { username, .. } = &cfg.windows.account_mode {
            register_local_resume_task(&paths.work_dir, username);
        } else if retry.is_some() {
            // Stopping the setup removed the Microsoft-account logon task created in `specialize`.
            let _ = ps::run(MSA_FIRST_LOGON_TASK_SCRIPT, ps::NO_ENV);
        }
    }
    r.log(format!(
        "Starting automated setup for {} (Dry-Run: {dry_run})...",
        cfg.windows.target_os.display_name()
    ));

    let pending_bloat: Vec<_> = plan
        .iter()
        .filter_map(|t| match t {
            RemoveBloatware(i) if r.prepare(&t.id(), "Already completed.") => Some(i.clone()),
            _ => None,
        })
        .collect();
    let (mut bloat_ran, mut winget_exe) = (false, None::<PathBuf>);

    for task in &plan {
        // Only stop between steps: killing a running installer can leave an app half-installed or
        // remove the old version without installing the new one.
        if cancel.load(Ordering::Relaxed) {
            r.log("Setup stopped by the user; remaining steps were not run.");
            break;
        }
        let tid = task.id();
        match task {
            RequirePasswordChange(u) => {
                r.run_res(
                    &tid,
                    "Already configured.",
                    format!("Configuring password prompt for '{u}'..."),
                    || enforce_password_change_at_next_login(u, dry_run),
                );
            }
            CreateRestorePoint if r.prepare(&tid, "Already completed.") => {
                r.set(
                    &tid,
                    Running,
                    "Creating Windows System Restore Point & Undo script...",
                );
                let undo = registry::write_undo_script(&paths.work_dir, cfg, cat, dry_run)
                    .map(|p| format!(" Undo script saved to {}.", p.display()))
                    .unwrap_or_default();
                match registry::create_restore_point(dry_run) {
                    Ok(m) => r.mark_done(&tid, Success, format!("{m}{undo}"), false),
                    Err(e) => r.mark_done(
                        &tid,
                        Skipped,
                        format!("Restore point skipped ({e}).{undo}"),
                        false,
                    ),
                }
            }
            RemoveBloatware(_) if !bloat_ran && !pending_bloat.is_empty() => {
                bloat_ran = true;
                for i in &pending_bloat {
                    r.set(&format!("bloat_{}", i.id), Running, "Removing (batched)...");
                }
                let refs: Vec<_> = pending_bloat.iter().collect();
                for (id, res) in bloatware::remove_user_bloatware_batch(&refs, dry_run) {
                    r.finish(
                        &format!("bloat_{id}"),
                        res.map(TaskOutcome::ok).unwrap_or_else(TaskOutcome::err),
                    );
                }
            }
            ApplyTweak(t) => {
                tweaks_applied |= r.run_res(&tid, "Already completed.", "Applying...", || {
                    registry::apply_tweak(t, dry_run)
                });
            }
            WindowsUpdateDrivers => run_wu_task(&mut r, &tid, cfg, dry_run),
            BootstrapWinget if r.has_record(&tid) => {
                if !r
                    .records
                    .iter()
                    .any(|rec| task_needs_winget(&rec.id, cfg) && r.should_run(&rec.id))
                {
                    if !r.retrying {
                        r.set(&tid, Skipped, "Not needed (no WinGet installs pending).");
                    }
                } else if !dry_run && !winget::check_internet() {
                    let _ = tx.send(AgentEvent::NeedNetwork { message: "No active internet connection detected. Please connect to Wi-Fi or Ethernet and click 'Retry Failed' (local installers will still run).".into() });
                    r.set(&tid, Failed, "No internet connection detected.");
                } else {
                    r.set(&tid, Running, "Checking and registering WinGet...");
                    let off = paths
                        .work_dir
                        .join("offline")
                        .is_dir()
                        .then_some(paths.work_dir.as_path())
                        .or(paths.usb_bootstick_dir.as_deref());
                    match winget::ensure_winget_ready(off, dry_run) {
                        Ok(exe) => {
                            let msg = format!("WinGet ready ({}).", exe.display());
                            winget_exe = Some(exe);
                            r.set(&tid, Success, msg);
                        }
                        Err(e) => r.set(&tid, Failed, e),
                    }
                }
            }
            InstallCatalogApp(sw) if r.prepare(&tid, "Already installed.") => {
                let Some(ref exe) = winget_exe else {
                    r.set(
                        &tid,
                        Failed,
                        "Skipped because WinGet or internet was unavailable.",
                    );
                    continue;
                };
                r.set(
                    &tid,
                    Running,
                    format!("Installing {} via WinGet...", sw.winget_id),
                );
                let out = winget::install_winget_package(
                    exe,
                    &sw.winget_id,
                    &sw.name,
                    sw.source.as_deref(),
                    sw.install_location.as_deref(),
                    sw.requires_non_elevated,
                    dry_run,
                );
                r.finish(&tid, out);
            }
            InstallCustomApp(c) if r.prepare(&tid, "Already installed.") => {
                r.set(&tid, Running, format!("Installing '{}'...", c.name));
                let out = custom_apps::install_custom_app(
                    c,
                    winget_exe.as_deref(),
                    &paths.work_dir,
                    paths.usb_bootstick_dir.as_deref(),
                    dry_run,
                );
                r.finish(&tid, out);
            }
            _ => {}
        }
    }

    // Restart Explorer only if user tweaks were applied in THIS run (taskbar/context menu/extensions).
    if !dry_run && tweaks_applied {
        let _ = ps::command(RESTART_EXPLORER_SCRIPT, ps::NO_ENV).output();
    }

    r.state.first_logon_completed = r
        .records
        .iter()
        .all(|x| matches!(x.status, Success | Skipped));
    // Keep the resume task for unfinished steps (e.g. no internet yet) for a limited number of runs.
    let auto_retry = if cancel.load(Ordering::Relaxed) && !r.state.first_logon_completed {
        AutoRetry::Cancelled
    } else if dry_run {
        AutoRetry::NotNeeded
    } else {
        let (n, ret) = decide_auto_retry(
            r.state.failed_runs,
            !r.state.first_logon_completed,
            !r.retrying,
        );
        r.state.failed_runs = n;
        ret
    };
    r.state.save(&paths.work_dir, dry_run);
    let note = auto_retry_note(auto_retry);
    if !note.is_empty() {
        r.log(note.trim_end());
    }

    // Staged drivers/installers/offline bundles can take several GB. Once everything succeeded they
    // are no longer needed; after a failure they stay so "Retry Failed" can still use them.
    if r.state.first_logon_completed && !dry_run {
        let freed = cleanup_staged_payload(&paths.work_dir);
        if freed > 0 {
            r.log(format!(
                "Removed staged setup files from {} ({:.1} MB freed).",
                paths.work_dir.display(),
                freed as f64 / (1024.0 * 1024.0)
            ));
        }
    }

    // Final Device Manager check: anything still without a working driver goes into the report.
    let driver_check = (!dry_run).then(|| {
        let devs = query_problem_devices();
        r.log(if devs.is_empty() {
            "Driver check: all detected devices have a working driver.".into()
        } else {
            format!(
                "Driver check: {} device(s) still need attention (see Setup_Report.txt).",
                devs.len()
            )
        });
        devs
    });

    let report_path = finalize_and_write_report(
        cfg,
        &r.records,
        &paths.work_dir,
        paths.usb_bootstick_dir.as_deref(),
        r.records.iter().any(|x| x.restart_recommended),
        driver_check.as_deref(),
        auto_retry,
        dry_run,
    );
    let _ = tx.send(AgentEvent::Finished { report_path });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_work(tag: &str) -> (PathBuf, AgentPaths) {
        let w = std::env::temp_dir().join(format!("bootstick_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&w);
        std::fs::create_dir_all(&w).unwrap();
        (
            w.clone(),
            AgentPaths {
                config_path: w.join("bootstick-config.json"),
                usb_bootstick_dir: None,
                work_dir: w,
            },
        )
    }

    fn run_and_collect(
        p: &AgentPaths,
        cfg: &SetupConfig,
        cat: &CatalogBundle,
        retry: Option<&[TaskRecord]>,
    ) -> (Vec<TaskRecord>, Vec<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        run_first_logon(p, cfg, cat, true, retry, &AtomicBool::new(false), &tx);
        drop(tx);
        let (mut recs, mut upd) = (retry.map(|r| r.to_vec()).unwrap_or_default(), Vec::new());
        for ev in rx {
            match ev {
                AgentEvent::InitTasks(l) => recs = l,
                AgentEvent::TaskUpdated {
                    id,
                    status,
                    detail,
                    restart_recommended,
                } => {
                    apply_task_update(&mut recs, &id, status, detail, restart_recommended);
                    upd.push(id);
                }
                _ => {}
            }
        }
        (recs, upd)
    }

    #[test]
    fn stopping_runs_no_further_steps_and_continue_finishes_them() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let (work, paths) = temp_work("cancel");
        let (tx, rx) = std::sync::mpsc::channel();
        run_first_logon(&paths, &cfg, &cat, true, None, &AtomicBool::new(true), &tx);
        drop(tx);
        let (mut recs, mut updates, mut finished) = (Vec::new(), 0, false);
        for ev in rx {
            match ev {
                AgentEvent::InitTasks(l) => recs = l,
                AgentEvent::TaskUpdated { .. } => updates += 1,
                AgentEvent::Finished { .. } => finished = true,
                _ => {}
            }
        }
        assert!(finished && updates == 0 && !recs.is_empty());
        assert!(recs.iter().all(|r| r.status == TaskStatus::Pending));
        let report = std::fs::read_to_string(work.join("Setup_Report_DryRun.txt")).unwrap();
        assert!(report.contains("stopped by the user"), "{report}");

        let (resumed, _) = run_and_collect(&paths, &cfg, &cat, Some(&recs));
        assert!(resumed
            .iter()
            .all(|r| matches!(r.status, TaskStatus::Success | TaskStatus::Skipped)));
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn msa_task_runs_elevated_in_the_administrators_session_not_as_system() {
        for s in [
            "-GroupId 'S-1-5-32-544'",
            "-RunLevel Highest",
            "-AtLogOn",
            "'BootstickPostInstall'",
            "--phase first-logon",
        ] {
            assert!(MSA_FIRST_LOGON_TASK_SCRIPT.contains(s));
        }
        assert!(!MSA_FIRST_LOGON_TASK_SCRIPT
            .to_ascii_lowercase()
            .contains("schtasks"));
        assert!(!MSA_FIRST_LOGON_TASK_SCRIPT.contains("-UserId"));
    }

    #[test]
    fn local_resume_task_runs_elevated_for_target_user_without_runonce() {
        for s in [
            "-Execute $env:BOOTSTICK_AGENT_EXE",
            "--phase first-logon",
            "-AtLogOn -User $env:BOOTSTICK_RESUME_USER",
            "-UserId $env:BOOTSTICK_RESUME_USER",
            "-LogonType Interactive",
            "-RunLevel Highest",
            "'BootstickPostInstall'",
        ] {
            assert!(LOCAL_RESUME_TASK_SCRIPT.contains(s));
        }
        assert!(!LOCAL_RESUME_TASK_SCRIPT
            .to_ascii_lowercase()
            .contains("runonce"));
        assert!(!LOCAL_RESUME_TASK_SCRIPT
            .to_ascii_lowercase()
            .contains("schtasks"));
    }

    #[test]
    fn explorer_restart_script_does_not_open_an_extra_window() {
        assert!(RESTART_EXPLORER_SCRIPT.contains("if (-not (Get-Process -Name explorer"));
    }

    #[test]
    fn unmatched_software_ids_do_not_schedule_winget_bootstrap() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.selected_software_ids = ["nonexistent-id".into()].into_iter().collect();
        assert!(!build_first_logon_plan(&cfg, &cat)
            .iter()
            .any(|t| t.id() == "bootstrap_winget"));
    }

    #[test]
    fn windows_update_driver_step_runs_before_any_app_install() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.selected_software_ids = [cat.software[0].id.clone()].into_iter().collect();
        let ids: Vec<_> = build_first_logon_plan(&cfg, &cat)
            .iter()
            .map(FirstLogonTask::id)
            .collect();
        let wu = ids
            .iter()
            .position(|id| id == "windows_update_drivers")
            .unwrap();
        let winget = ids.iter().position(|id| id == "bootstrap_winget").unwrap();
        let first_app = ids.iter().position(|id| id.starts_with("sw_")).unwrap();
        assert!(wu < winget);
        assert!(wu < first_app);
    }

    #[test]
    fn require_password_change_runs_first_in_first_logon() {
        let (work, paths) = temp_work("pwchg");
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };

        let (recs, upd) = run_and_collect(&paths, &cfg, &cat, None);
        assert_eq!(recs[0].id, "require_password_change");
        assert_eq!(recs[0].status, TaskStatus::Success);
        assert_eq!(
            upd.first().map(String::as_str),
            Some("require_password_change"),
            "password-change flag must execute before restore point/bloatware/software tasks"
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn retry_keeps_previous_successes_and_skips_unneeded_winget_bootstrap() {
        let (work, paths) = temp_work("retry_keep");
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        let sw = cat.software[0].clone();
        cfg.selected_software_ids = [sw.id.clone()].into_iter().collect();
        cfg.custom_software.push(CustomSoftwareItem {
            id: "tool".into(),
            name: "Tool".into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: "tool.exe".into(),
                staged_filename: "tool.exe".into(),
            },
            silent_args: "/S".into(),
            interactive_fallback: false,
        });

        let (mut recs, _) = run_and_collect(&paths, &cfg, &cat, None);
        let sw_task = format!("sw_{}", sw.id);
        assert_eq!(
            recs.iter().find(|r| r.id == sw_task).unwrap().status,
            TaskStatus::Success
        );

        recs.iter_mut()
            .find(|r| r.id == "custom_tool")
            .unwrap()
            .status = TaskStatus::Failed;
        apply_task_update(&mut recs, &sw_task, TaskStatus::Success, "ok".into(), true);

        let (after, upd) = run_and_collect(&paths, &cfg, &cat, Some(&recs));
        assert!(!upd.is_empty());
        assert!(upd.iter().all(|id| id == "custom_tool"), "updated: {upd:?}");
        for id in ["custom_tool", &sw_task, "bootstrap_winget"] {
            assert_eq!(
                after.iter().find(|r| r.id == id).unwrap().status,
                TaskStatus::Success
            );
        }
        let report = std::fs::read_to_string(work.join("Setup_Report_DryRun.txt")).unwrap();
        assert!(!report.contains("[SKIPPED]"), "{report}");
        assert!(report.contains("recommend restarting"), "{report}");
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn retry_resumes_running_and_pending_tasks_after_crash() {
        let (work, paths) = temp_work("retry_crash");
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        let sw = cat.software[0].clone();
        cfg.selected_software_ids = [sw.id.clone()].into_iter().collect();
        cfg.custom_software.push(CustomSoftwareItem {
            id: "tool".into(),
            name: "Tool".into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: "tool.exe".into(),
                staged_filename: "tool.exe".into(),
            },
            silent_args: "/S".into(),
            interactive_fallback: false,
        });

        let (mut crashed, _) = run_and_collect(&paths, &cfg, &cat, None);
        let sw_task = format!("sw_{}", sw.id);
        // Crash recovery: "Retry Failed" must also execute tasks left Running or Pending.
        crashed.iter_mut().find(|r| r.id == sw_task).unwrap().status = TaskStatus::Running;
        crashed
            .iter_mut()
            .find(|r| r.id == "custom_tool")
            .unwrap()
            .status = TaskStatus::Pending;

        let (resumed, upd) = run_and_collect(&paths, &cfg, &cat, Some(&crashed));
        assert!(upd.contains(&sw_task));
        assert!(upd.contains(&"custom_tool".into()));
        assert!(resumed
            .iter()
            .all(|r| matches!(r.status, TaskStatus::Success | TaskStatus::Skipped)));
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn pnputil_reboot_and_nothing_to_do_count_as_success() {
        assert!(pnputil_install_succeeded(Some(0)));
        assert!(pnputil_install_succeeded(Some(3010)));
        assert!(pnputil_install_succeeded(Some(259)));
        assert!(!pnputil_install_succeeded(Some(1)));
        assert!(!pnputil_install_succeeded(Some(-536_870_353)));
        assert!(!pnputil_install_succeeded(None));
    }

    fn sample_hw(board: &str) -> HardwareProfile {
        serde_json::from_value(serde_json::json!({
            "detected_at": "2026-12-09T12:00:00Z",
            "hostname": "PC",
            "current_os_name": "Win",
            "cpu": {"name": "C", "manufacturer": "V", "physical_cores": 4, "logical_cores": 8, "architecture": "x86_64"},
            "gpus": [],
            "total_memory_gb": 16.0,
            "motherboard": {"manufacturer": "ASUSTeK", "product": board, "bios_vendor": "AMI", "bios_version": "1"},
            "firmware": {"mode": "uefi", "secure_boot_enabled": true},
            "tpm": {"present": true, "version": "2.0", "note": null},
            "storage_devices": [],
            "network_adapters": [],
            "win11_compatibility": {"is_compatible": true, "uefi_ok": true, "secure_boot_enabled": true, "tpm2_ok": true, "ram_ok": true, "warnings": []}
        }))
        .expect("sample hardware profile must deserialize")
    }

    #[test]
    fn staged_drivers_are_skipped_when_the_pc_cannot_be_verified() {
        let hw = sample_hw("A");
        let id_a = sample_hw("A").pc_identity();
        let id_b = sample_hw("B").pc_identity();
        assert!(!staged_drivers_match_this_pc(None, None));
        assert!(!staged_drivers_match_this_pc(Some(&hw), None));
        assert!(!staged_drivers_match_this_pc(None, Some(&id_a)));
        assert!(staged_drivers_match_this_pc(Some(&hw), Some(&id_a)));
        assert!(!staged_drivers_match_this_pc(Some(&hw), Some(&id_b)));
    }

    #[test]
    fn cleanup_removes_only_staged_payload_folders_including_readonly() {
        let (cw, _) = temp_work("cleanup");
        for d in ["drivers/nv", "installers", "offline"] {
            std::fs::create_dir_all(cw.join(d)).unwrap();
        }
        let inf = cw.join("drivers/nv/a.inf");
        std::fs::write(&inf, vec![0u8; 1000]).unwrap();
        let mut perms = std::fs::metadata(&inf).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&inf, perms).unwrap();
        std::fs::write(cw.join("installers/s.exe"), vec![0u8; 500]).unwrap();
        std::fs::write(cw.join("bootstick-agent.exe"), "agent").unwrap();
        std::fs::write(cw.join("Undo_Bootstick_Tweaks.ps1"), "# undo").unwrap();

        assert_eq!(cleanup_staged_payload(&cw), 1500);
        assert!(!cw.join("drivers").exists());
        assert!(!cw.join("installers").exists());
        assert!(!cw.join("offline").exists());
        assert!(cw.join("bootstick-agent.exe").is_file());
        assert!(cw.join("Undo_Bootstick_Tweaks.ps1").is_file());
        let _ = std::fs::remove_dir_all(&cw);
    }
}
