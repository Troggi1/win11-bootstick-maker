//! Setup window on the new PC (`eframe`/`wgpu` on DX12): shows what is being installed right now,
//! what comes next, and later lets the user add apps or change settings ("Bootstick Setup" on the
//! stick).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, RichText, Sense, Vec2};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::tweaks::{TweakPhase, TweakSection};
use bootstick_core::system::{hidden_command, open_uri, render_usb_icon_rgba};
use bootstick_ui::icons::IconCache;
use bootstick_ui::theme::{
    self, rgb, rnd, rt, rtb, stroke, ACCENT, ACCENT_HOVER, ACCENT_TEXT, BG_DEEP, BG_SIDEBAR,
    CARD_BG, CARD_BG_HOVER, CARD_BG_SELECTED, CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED,
    TEXT_PRIMARY, WARNING,
};
use bootstick_ui::widgets::{
    donate_card, paint_check_badge, primary_button, secondary_button, DONATE_URL,
};

use crate::leave;
use crate::locator::AgentPaths;
use crate::report::{TaskRecord, TaskStatus};
use crate::state::AgentState;
use crate::tasks::{
    apply_task_update, desktop, finish_without_the_rest, records_from_state, registry,
    run_first_logon, AgentEvent, RunControl,
};

/// Height reserved for the Windows taskbar (48 px at 100 % plus a little room).
const TASKBAR_RESERVE: f32 = 56.0;
const MIN_INNER: Vec2 = vec2(560.0, 420.0);
/// How long after the first sign-in Windows can still open the Start menu by itself.
const START_MENU_WATCH: Duration = Duration::from_secs(60);
/// How long each step takes in a dry run, so the window can be looked at.
const DRY_RUN_PACE: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Copy)]
struct StartMenuWatch {
    until: Instant,
    /// Time of the next look.
    next: Instant,
    /// It was open at least once.
    seen: bool,
}

/// Why the window was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    /// First sign-in on the new Windows: starts right away.
    Setup,
    /// Opened again later: waits for the user.
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Apps,
    Settings,
}

/// If the window does not fit into the monitor's work area (e.g. 1024x768 on the Microsoft Basic
/// Display Adapter before GPU drivers, where the bottom buttons ended up behind the taskbar),
/// returns a smaller inner size and a centered top-left position that keep it fully visible.
fn fit_window_to_work_area(outer: Rect, inner: Vec2, mon: Vec2) -> Option<(Vec2, Pos2)> {
    let work = vec2(mon.x, mon.y - TASKBAR_RESERVE);
    if outer.max.x <= work.x && outer.max.y <= work.y && outer.min.x >= 0.0 && outer.min.y >= 0.0 {
        return None;
    }
    let chrome = (outer.size() - inner).max(Vec2::ZERO);
    let new_inner = inner.min(vec2(
        (work.x - chrome.x - 16.0).max(MIN_INNER.x),
        (work.y - chrome.y - 16.0).max(MIN_INNER.y),
    ));
    let new_outer = new_inner + chrome;
    Some((
        new_inner,
        pos2(
            ((work.x - new_outer.x) * 0.5).max(0.0),
            ((work.y - new_outer.y) * 0.5).max(0.0),
        ),
    ))
}

// ---------------------------------------------------------------------------------------------
// What the user sees: one row per app, one per group of small steps
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowState {
    Waiting,
    Running,
    Done,
    Failed,
    NoInternet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Cleanup,
    Settings,
    Drivers,
    Finish,
    App,
}

#[derive(Debug, Clone)]
struct Row {
    /// Catalog ID for apps (selects the icon), otherwise the group.
    id: String,
    kind: RowKind,
    title: String,
    note: String,
    /// Full details for the tooltip.
    hover: String,
    state: RowState,
    /// 0..=1, so groups move the progress bar step by step.
    fraction: f32,
}

/// Which row a task belongs to; `None` for preparations nobody needs to see.
fn row_of(task: &TaskRecord) -> Option<(RowKind, &str)> {
    let id = task.id.as_str();
    match id {
        "bootstrap_winget" | "create_restore_point" => None,
        // Only worth a row if it went wrong.
        "require_password_change" => {
            (task.status == TaskStatus::Failed).then_some((RowKind::Settings, "settings"))
        }
        "windows_update_drivers" => Some((RowKind::Drivers, "drivers")),
        "finish_touches" => Some((RowKind::Finish, "finish")),
        _ if id.starts_with("bloat_") => Some((RowKind::Cleanup, "cleanup")),
        _ if id.starts_with("tweak_") => Some((RowKind::Settings, "settings")),
        _ => Some((RowKind::App, id.strip_prefix("sw_").unwrap_or(id))),
    }
}

/// Groups the technical task list into the rows of the window. The numbers in the header count
/// exactly these rows.
fn build_rows(tasks: &[TaskRecord], running: bool) -> Vec<Row> {
    let mut groups: Vec<(RowKind, &str, Vec<&TaskRecord>)> = Vec::new();
    for t in tasks {
        let Some((kind, id)) = row_of(t) else {
            continue;
        };
        match groups.iter_mut().find(|g| g.0 == kind && g.1 == id) {
            Some(g) => g.2.push(t),
            None => groups.push((kind, id, vec![t])),
        }
    }
    groups
        .into_iter()
        .map(|(kind, id, items)| make_row(kind, id, &items, running))
        .collect()
}

fn make_row(kind: RowKind, id: &str, items: &[&TaskRecord], running: bool) -> Row {
    let count = |f: &dyn Fn(TaskStatus) -> bool| items.iter().filter(|t| f(t.status)).count();
    let total = items.len();
    let done = count(&TaskStatus::is_done);
    let pending = count(&|s| s == TaskStatus::Pending);
    let offline = count(&|s| s == TaskStatus::NoInternet);
    let failed = count(&|s| s == TaskStatus::Failed);
    let state = if count(&|s| s == TaskStatus::Running) > 0
        || (running && pending > 0 && pending < total)
    {
        RowState::Running
    } else if pending > 0 {
        RowState::Waiting
    } else if failed > 0 {
        RowState::Failed
    } else if offline > 0 {
        RowState::NoInternet
    } else {
        RowState::Done
    };
    let title = match kind {
        RowKind::Cleanup => "Preinstalled apps".into(),
        RowKind::Settings => "Your settings".into(),
        RowKind::Drivers => "Drivers".into(),
        RowKind::Finish => "Taskbar and desktop".into(),
        RowKind::App => items[0].label.clone(),
    };
    let note = match (state, kind) {
        (RowState::Waiting, _) => "Waiting".into(),
        (RowState::NoInternet, _) => "Needs internet".into(),
        (RowState::Running, RowKind::Cleanup) => "Removing...".into(),
        (RowState::Running, RowKind::Settings) => format!("{done} of {total}"),
        (RowState::Running, RowKind::Drivers) => "Searching...".into(),
        (RowState::Running, RowKind::Finish) => "Tidying up...".into(),
        (RowState::Running, RowKind::App) => "Installing...".into(),
        (RowState::Done, RowKind::Cleanup) => format!("{total} removed"),
        (RowState::Done, RowKind::Settings) => format!("{total} applied"),
        (RowState::Done, RowKind::Drivers) => "Up to date".into(),
        (RowState::Done, RowKind::Finish) => "Tidy".into(),
        (RowState::Done, RowKind::App) => "Installed".into(),
        (RowState::Failed, RowKind::Cleanup) => format!("{failed} could not be removed"),
        (RowState::Failed, RowKind::Settings) => format!("{failed} did not work"),
        (RowState::Failed, RowKind::Drivers) => "Did not work".into(),
        (RowState::Failed, RowKind::Finish) => items[0].detail.clone(),
        (RowState::Failed, RowKind::App) => "Did not install".into(),
    };
    let hover = items
        .iter()
        .filter(|t| total == 1 || !t.status.is_done())
        .take(12)
        .map(|t| format!("{}: {}", t.label, t.detail))
        .collect::<Vec<_>>()
        .join("\n");
    Row {
        id: id.into(),
        kind,
        title,
        note,
        hover,
        state,
        fraction: done as f32 / total as f32,
    }
}

// ---------------------------------------------------------------------------------------------
// "Next Steps" after the setup
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NextAction {
    /// Settings page or another `ms-…:` address.
    Uri(String),
    /// Shortcut, started like a click in the Start menu (without admin rights).
    Shortcut(PathBuf),
}

#[derive(Debug, Clone)]
struct NextStep {
    title: String,
    text: String,
    buttons: Vec<(String, NextAction)>,
}

impl NextAction {
    fn run(&self) {
        match self {
            Self::Uri(u) => {
                open_uri(u);
            }
            // Explorer starts it with the user's normal rights.
            Self::Shortcut(p) => {
                let _ = hidden_command("explorer.exe").arg(p).spawn();
            }
        }
    }
}

/// Things only the user can do. `ran`: the tasks of this run.
fn build_next_steps(
    cfg: &SetupConfig,
    cat: &CatalogBundle,
    tasks: &[TaskRecord],
    ran: &BTreeSet<String>,
    needs_activation: bool,
) -> Vec<NextStep> {
    let installed = |id: &str| {
        let task = format!("sw_{id}");
        ran.contains(&task) && tasks.iter().any(|t| t.id == task && t.status.is_done())
    };
    // Only after the installation of Windows, not each time an app is added later.
    let first_setup = tasks
        .iter()
        .any(|t| t.id == "windows_update_drivers" && t.status.is_done() && ran.contains(&t.id));
    let mut steps = Vec::new();
    let browsers: Vec<_> = desktop::chosen_browsers(cfg, cat)
        .into_iter()
        // The Tor Browser is portable and cannot be the default.
        .filter(|b| installed(&b.id) && b.id != "tor-browser")
        .collect();
    if let [first, rest @ ..] = browsers.as_slice() {
        steps.push(NextStep {
            title: if rest.is_empty() {
                format!("Make {} your default browser", first.name)
            } else {
                "Pick your default browser".into()
            },
            text: "Windows only lets you do this yourself. Click the button at the top.".into(),
            buttons: browsers
                .iter()
                .map(|b| {
                    let label = if rest.is_empty() { "Open" } else { &b.name };
                    (
                        label.into(),
                        NextAction::Uri(desktop::default_browser_page(&b.id)),
                    )
                })
                .collect(),
        });
    }
    let pages: Vec<_> = cat
        .software
        .iter()
        .filter(|s| first_setup && cfg.selected_software_ids.contains(&s.id))
        .filter_map(|s| {
            Some((
                s.name.as_str(),
                s.next_step_title.as_ref(),
                s.download_page.as_ref()?,
            ))
        })
        .collect();
    for (name, title, page) in pages {
        steps.push(NextStep {
            title: title.cloned().unwrap_or_else(|| format!("Download {name}")),
            text: "It is only available on the maker's website.".into(),
            buttons: vec![("Open".into(), NextAction::Uri(page.clone()))],
        });
    }
    for app in cat.software.iter().filter(|s| installed(&s.id)) {
        if let Some(text) = &app.next_step {
            steps.push(NextStep {
                title: app
                    .next_step_title
                    .clone()
                    .unwrap_or_else(|| format!("Open {} once", app.name)),
                text: text.clone(),
                buttons: desktop::find_shortcut(&app.name.to_lowercase())
                    .map(|p| ("Open".into(), NextAction::Shortcut(p)))
                    .into_iter()
                    .collect(),
            });
        }
    }
    for tweak in cat.tweaks.iter().filter(|w| {
        let task = format!("tweak_{}", w.id);
        tasks.iter().any(|t| {
            t.id == task
                && t.status == TaskStatus::Skipped
                && t.detail == registry::LOCKED_BY_WINDOWS
        })
    }) {
        let widgets = tweak.id == "disable-widgets";
        steps.push(NextStep {
            title: tweak.name.clone(),
            text: if widgets {
                "Windows only lets you do this yourself. Turn off \"Widgets\" there.".into()
            } else {
                registry::LOCKED_BY_WINDOWS.into()
            },
            buttons: vec![(
                "Open".into(),
                NextAction::Uri(
                    if widgets {
                        TASKBAR_PAGE
                    } else {
                        "ms-settings:"
                    }
                    .into(),
                ),
            )],
        });
    }
    if tasks.iter().any(|t| {
        t.status.is_done()
            && ran.contains(&t.id)
            && (t.id.starts_with("sw_") || t.id.starts_with("custom_"))
    }) {
        steps.push(NextStep {
            title: "Choose what starts with Windows".into(),
            text: "Turn off apps you don't need right after signing in.".into(),
            buttons: vec![("Open".into(), NextAction::Uri(STARTUP_APPS_PAGE.into()))],
        });
    }
    if first_setup {
        if needs_activation {
            steps.push(NextStep {
                title: "Activate Windows".into(),
                text: "Windows could not do it by itself yet. Start the troubleshooter there."
                    .into(),
                buttons: vec![("Open".into(), NextAction::Uri(ACTIVATION_PAGE.into()))],
            });
        }
        steps.push(NextStep {
            title: "Install Windows updates".into(),
            text: "Gets you the newest fixes and makes your PC safer.".into(),
            buttons: vec![("Open".into(), NextAction::Uri(WINDOWS_UPDATE_PAGE.into()))],
        });
    }
    if tasks
        .iter()
        .any(|t| t.restart_recommended && ran.contains(&t.id))
    {
        steps.push(NextStep {
            title: "Restart your PC when you're ready".into(),
            text: "Some apps or drivers finish with the next restart.".into(),
            buttons: Vec::new(),
        });
    }
    steps
}

/// Opens Windows Update and searches right away.
const WINDOWS_UPDATE_PAGE: &str = "ms-settings:windowsupdate-action";
const ACTIVATION_PAGE: &str = "ms-settings:activation";
const TASKBAR_PAGE: &str = "ms-settings:taskbar";
const STARTUP_APPS_PAGE: &str = "ms-settings:startupapps";
/// Opens the Wi-Fi list at the taskbar.
const WIFI_PAGE: &str = "ms-availablenetworks:";

// ---------------------------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------------------------

/// Setup window; see the module docs.
pub struct AgentGuiApp {
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    page: Page,
    tasks: Vec<TaskRecord>,
    logs: Vec<String>,
    rx: Option<Receiver<AgentEvent>>,
    running: bool,
    /// At least one run ended in this window.
    finished: bool,
    ctl: Arc<RunControl>,
    offline: bool,
    worker_crashed: bool,
    /// Settings that are still on although they should be off; "Try again" repeats them.
    turn_off_failed: BTreeSet<String>,
    close_blocked: bool,
    report_path: Option<PathBuf>,
    show_logs: bool,
    /// Tasks that were still open when the current run started.
    ran: BTreeSet<String>,
    next_steps: Vec<NextStep>,
    /// Ask for a donation once everything is done; not when the window is opened again later.
    ask_donation: bool,
    /// The setup of this PC is saved on the stick, so it can be changed from there.
    on_stick: bool,
    icons: IconCache,
    /// Drawn by the CPU (no graphics driver yet): fewer frames, so the installs are not slowed down.
    software_rendering: bool,
    /// Pause per step in a dry run.
    pace: Duration,
    /// Row the list scrolled to last.
    followed: String,
    // "Add apps" and "Settings"
    search: String,
    picked_apps: BTreeSet<String>,
    wanted_tweaks: BTreeSet<String>,
    wanted_removals: BTreeSet<String>,
    /// Set once the window was checked against the monitor (first frame with monitor info).
    window_fitted: bool,
    /// Closes the Start menu if Windows opens it.
    start_menu_watch: Option<StartMenuWatch>,
    title_bar_check: Option<Instant>,
}

impl AgentGuiApp {
    pub fn new(
        paths: AgentPaths,
        config: SetupConfig,
        catalogs: CatalogBundle,
        dry_run: bool,
        mode: StartMode,
    ) -> Self {
        let mut app = Self {
            page: Page::Overview,
            tasks: Vec::new(),
            logs: Vec::new(),
            rx: None,
            running: false,
            finished: false,
            ctl: Arc::default(),
            offline: false,
            worker_crashed: false,
            turn_off_failed: BTreeSet::new(),
            close_blocked: false,
            report_path: None,
            show_logs: false,
            ran: BTreeSet::new(),
            next_steps: Vec::new(),
            ask_donation: mode == StartMode::Setup,
            on_stick: false,
            icons: IconCache::default(),
            software_rendering: false,
            pace: DRY_RUN_PACE,
            followed: String::new(),
            search: String::new(),
            picked_apps: BTreeSet::new(),
            wanted_tweaks: config.enabled_tweak_ids.iter().cloned().collect(),
            wanted_removals: config.remove_bloatware_ids.iter().cloned().collect(),
            window_fitted: false,
            title_bar_check: None,
            start_menu_watch: (mode == StartMode::Setup && !dry_run).then(|| StartMenuWatch {
                until: Instant::now() + START_MENU_WATCH,
                next: Instant::now(),
                seen: false,
            }),
            paths,
            config,
            catalogs,
            dry_run,
        };
        match mode {
            StartMode::Setup => app.start_worker(None, BTreeSet::new()),
            StartMode::Manage => {
                let state = AgentState::load(&app.paths.work_dir);
                app.tasks = records_from_state(&app.config, &app.catalogs, &state, &[]);
                let report = app.paths.work_dir.join(leave::REPORT);
                app.report_path = report.is_file().then_some(report);
                app.on_stick = !app.paths.on_this_pc();
            }
        }
        app
    }

    /// Starts the setup, or continues `retry_from`. `turn_off`: settings to put back first.
    fn start_worker(&mut self, retry_from: Option<Vec<TaskRecord>>, turn_off: BTreeSet<String>) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        (self.running, self.finished) = (true, false);
        (self.worker_crashed, self.close_blocked, self.offline) = (false, false, false);
        self.next_steps.clear();
        self.ran = retry_from.as_deref().map(open_ids).unwrap_or_default();
        if let Some(r) = &retry_from {
            self.tasks = r.clone();
        }
        self.ctl = Arc::new(RunControl {
            can_wait: true,
            dry_run_pace: self.pace,
            ..Default::default()
        });
        let (p, c, cat, dry, ctl) = (
            self.paths.clone(),
            self.config.clone(),
            self.catalogs.clone(),
            self.dry_run,
            self.ctl.clone(),
        );
        std::thread::spawn(move || {
            if !turn_off.is_empty() {
                let msg = match registry::turn_off_tweaks(&turn_off, &c, &cat, dry) {
                    Ok(()) => format!("Turned off: {}", join(&turn_off)),
                    Err(e) => {
                        let msg = format!("[ERROR] Could not turn off {}: {e}", join(&turn_off));
                        let _ = tx.send(AgentEvent::TurnOffFailed(turn_off));
                        msg
                    }
                };
                let _ = tx.send(AgentEvent::Log(msg));
            }
            run_first_logon(&p, &c, &cat, dry, retry_from.as_deref(), &ctl, &tx)
        });
    }

    fn try_again(&mut self) {
        let known = (!self.tasks.is_empty()).then(|| self.tasks.clone());
        let turn_off = std::mem::take(&mut self.turn_off_failed);
        self.start_worker(known, turn_off);
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        let mut done = false;
        if let Some(ref rx) = self.rx {
            loop {
                match rx.try_recv() {
                    Ok(AgentEvent::InitTasks(l)) => {
                        self.ran = open_ids(&l);
                        self.tasks = l;
                    }
                    Ok(AgentEvent::TaskUpdated {
                        id,
                        status,
                        detail,
                        restart_recommended,
                    }) => {
                        // Done in an earlier run (e.g. before a restart)
                        if status == TaskStatus::Skipped {
                            self.ran.remove(&id);
                        }
                        apply_task_update(&mut self.tasks, &id, status, detail, restart_recommended)
                    }
                    Ok(AgentEvent::Log(l)) => self.logs.push(l),
                    Ok(AgentEvent::TurnOffFailed(ids)) => self.turn_off_failed = ids,
                    Ok(AgentEvent::Offline(o)) => {
                        self.offline = o;
                        if o {
                            attention(ctx);
                        }
                    }
                    Ok(AgentEvent::Finished { report_path }) => {
                        theme::dark_title_bar(ctx);
                        self.report_path = report_path;
                        done = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.worker_crashed = true;
                        self.show_logs = true;
                        self.logs
                            .push("[ERROR] Setup worker stopped unexpectedly.".into());
                        done = true;
                        break;
                    }
                }
            }
        }
        if done {
            (self.running, self.finished, self.offline) = (false, true, false);
            self.close_blocked = false;
            self.rx = None;
            let state = AgentState::load(&self.paths.work_dir);
            self.next_steps = build_next_steps(
                &self.config,
                &self.catalogs,
                &self.tasks,
                &self.ran,
                state.windows_active == Some(false),
            );
            self.on_stick = !self.paths.on_this_pc()
                || leave::report_on_stick(self.paths.usb_bootstick_dir.as_deref()).is_some();
            attention(ctx);
        }
    }

    fn all_done(&self) -> bool {
        !self.worker_crashed
            && self.turn_off_failed.is_empty()
            && self.tasks.iter().all(|t| t.status.is_done())
    }

    /// Number of changes waiting on "Settings".
    fn settings_changes(&self) -> usize {
        let on: BTreeSet<_> = self.config.enabled_tweak_ids.iter().cloned().collect();
        self.wanted_tweaks.symmetric_difference(&on).count()
            + self
                .wanted_removals
                .iter()
                .filter(|id| !self.config.remove_bloatware_ids.contains(*id))
                .count()
    }

    /// Runs everything picked on "Add apps" and "Settings".
    fn apply_changes(&mut self) {
        let before: BTreeSet<String> = self.config.enabled_tweak_ids.iter().cloned().collect();
        let on: BTreeSet<_> = self.wanted_tweaks.difference(&before).cloned().collect();
        let off: BTreeSet<_> = before.difference(&self.wanted_tweaks).cloned().collect();
        let mut state = AgentState::load(&self.paths.work_dir);
        for id in on.iter().chain(&off) {
            for prefix in ["tweak_", "spec_tweak_"] {
                state.completed_tasks.remove(&format!("{prefix}{id}"));
            }
            state.added_tweaks.remove(id);
        }
        state.added_tweaks.extend(
            self.catalogs
                .tweaks
                .iter()
                .filter(|t| t.phase == TweakPhase::Specialize && on.contains(&t.id))
                .map(|t| t.id.clone()),
        );
        let removals_added = self.settings_changes() > on.len() + off.len();
        self.config.enabled_tweak_ids = self.wanted_tweaks.iter().cloned().collect();
        self.config
            .remove_bloatware_ids
            .extend(self.wanted_removals.iter().cloned());
        self.config
            .selected_software_ids
            .extend(std::mem::take(&mut self.picked_apps));

        if !self.dry_run {
            state.save(&self.paths.work_dir, false);
            let file = self.paths.work_dir.join("bootstick-config.json");
            if let Err(e) = self.config.save_redacted_to_file(&file) {
                self.logs
                    .push(format!("[WARN] Could not save the changes: {e}"));
            }
        }
        let known: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| {
                t.id.strip_prefix("tweak_")
                    .is_none_or(|id| !on.contains(id))
            })
            .cloned()
            .collect();
        let mut tasks = records_from_state(&self.config, &self.catalogs, &state, &known);
        if !on.is_empty() || removals_added {
            // New restore point, and an undo script that knows the new settings.
            if let Some(t) = tasks.iter_mut().find(|t| t.id == "create_restore_point") {
                t.status = TaskStatus::Pending;
            }
        }
        self.page = Page::Overview;
        self.start_worker(Some(tasks), off);
    }

    /// Removes the chosen preinstalled apps once more, e.g. after a big Windows update brought
    /// them back. Nothing else runs again.
    fn clean_up_again(&mut self) {
        let mut state = AgentState::load(&self.paths.work_dir);
        state.completed_tasks.retain(|id| !is_removal(id));
        state.save(&self.paths.work_dir, self.dry_run);
        for t in self.tasks.iter_mut().filter(|t| is_removal(&t.id)) {
            (t.status, t.detail) = (TaskStatus::Pending, "Waiting...".into());
        }
        self.page = Page::Overview;
        self.start_worker(Some(self.tasks.clone()), BTreeSet::new());
    }
}

fn is_removal(task_id: &str) -> bool {
    task_id.starts_with("bloat_")
}

fn open_ids(tasks: &[TaskRecord]) -> BTreeSet<String> {
    tasks
        .iter()
        .filter(|t| !t.status.is_done())
        .map(|t| t.id.clone())
        .collect()
}

fn join(ids: &BTreeSet<String>) -> String {
    ids.iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Lets the taskbar button blink if the window is not in front.
fn attention(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
        egui::UserAttentionType::Informational,
    ));
}

/// Text next to the buttons at the bottom; shortened if the window is too narrow for it.
fn footer_note(ui: &mut egui::Ui, text: &str, col: Color32) {
    ui.add(egui::Label::new(rt(text, 12.5, col)).truncate());
}

/// Orange arrow in front of "Next Steps", so it is not overlooked below "Your PC is ready".
fn arrow_right(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let (from, tip) = (rect.left_center(), rect.right_center() - vec2(1.0, 0.0));
    let line = stroke(2.2, WARNING);
    let p = ui.painter();
    p.line_segment([from, tip], line);
    for y in [-5.5, 5.5] {
        p.line_segment([tip + vec2(-5.5, y), tip], line);
    }
}

/// Big area at the top: what is happening right now.
struct Hero<'a> {
    title: String,
    text: String,
    picture: Picture<'a>,
}

enum Picture<'a> {
    Row(&'a Row),
    /// Something without its own picture is running.
    Busy,
    Wifi,
    Mark(RowState),
    Logo,
}

impl AgentGuiApp {
    fn hero<'a>(&self, rows: &'a [Row]) -> Hero<'a> {
        let hero = |title: &str, text: &str, picture| Hero {
            title: title.into(),
            text: text.into(),
            picture,
        };
        let done = rows.iter().filter(|r| r.state == RowState::Done).count();
        let open = rows.len() - done;
        if self.running {
            if self.ctl.cancel.load(Ordering::Relaxed) {
                return hero(
                    "Stopping...",
                    "The current step is finished first, so nothing is left half done.",
                    Picture::Busy,
                );
            }
            if self.offline {
                return hero(
                    "No internet yet",
                    "Connect to Wi-Fi or plug in a cable. The setup then goes on by itself.",
                    Picture::Wifi,
                );
            }
            let Some(row) = rows.iter().find(|r| r.state == RowState::Running) else {
                let title = if !rows.is_empty() && self.all_done() {
                    "Almost done"
                } else {
                    "Getting ready"
                };
                return hero(title, "This only takes a moment.", Picture::Busy);
            };
            let (title, text) = match row.kind {
                RowKind::Cleanup => (
                    "Removing preinstalled apps".to_string(),
                    "Making room for the apps you picked.",
                ),
                RowKind::Settings => (
                    "Applying your settings".into(),
                    "Privacy, Explorer and everything else you picked.",
                ),
                RowKind::Drivers => (
                    "Looking for drivers".into(),
                    "Windows Update can take a few minutes here.",
                ),
                RowKind::Finish => (
                    "Final touches".into(),
                    "Tidying the taskbar and the desktop.",
                ),
                RowKind::App => (
                    format!("Installing {}", row.title),
                    "Downloads and installs in the background.",
                ),
            };
            return hero(&title, text, Picture::Row(row));
        }
        if self.worker_crashed {
            return hero(
                "The setup stopped unexpectedly",
                "Nothing is lost. Click \"Try again\" to continue where it stopped.",
                Picture::Mark(RowState::Failed),
            );
        }
        if open == 0 && !self.turn_off_failed.is_empty() {
            return hero(
                "Some settings are still on",
                "They could not be turned off. Click \"Try again\".",
                Picture::Mark(RowState::Failed),
            );
        }
        if open == 0 && self.finished {
            return hero(
                "Your PC is ready",
                if self.paths.on_this_pc() {
                    "Everything is installed. You can unplug the USB stick."
                } else {
                    "Everything is installed. Close this window before you unplug the stick."
                },
                Picture::Mark(RowState::Done),
            );
        }
        if open == 0 {
            return hero(
                "Everything is set up",
                "Add more apps or change settings whenever you like.",
                Picture::Logo,
            );
        }
        let offline = rows.iter().any(|r| r.state == RowState::NoInternet);
        let stopped = rows.iter().any(|r| r.state == RowState::Waiting);
        Hero {
            title: if stopped {
                "Setup is not finished yet".into()
            } else if open == 1 {
                "One thing is still missing".into()
            } else {
                format!("{open} things are still missing")
            },
            text: if offline {
                "Connect to the internet and click \"Try again\".".into()
            } else if stopped {
                "Continue whenever you like. What is done stays done.".into()
            } else {
                "Often a second try is enough.".into()
            },
            picture: Picture::Mark(if offline {
                RowState::NoInternet
            } else {
                RowState::Failed
            }),
        }
    }

    fn show_header(&mut self, ui: &mut egui::Ui, rows: &[Row]) {
        if !self.running {
            ui.horizontal(|ui| {
                for (page, name) in [
                    (Page::Overview, "Overview"),
                    (Page::Apps, "Add apps"),
                    (Page::Settings, "Settings"),
                ] {
                    if tab(ui, name, self.page == page) {
                        self.page = page;
                    }
                }
            });
            if self.page != Page::Overview {
                return;
            }
            ui.add_space(12.0);
        }
        let hero = self.hero(rows);
        let t = ui.input(|i| i.time) as f32;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(76.0), Sense::hover());
            self.paint_picture(ui, rect, &hero.picture, t);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(rtb(hero.title, 21.0, TEXT_PRIMARY));
                    if self.dry_run {
                        ui.label(rtb("DRY RUN", 11.0, WARNING));
                    }
                });
                ui.add_space(1.0);
                ui.label(rt(hero.text, 13.5, TEXT_MUTED));
                if self.running && self.offline {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Choose Wi-Fi", true).clicked() {
                            open_uri(WIFI_PAGE);
                        }
                        if secondary_button(ui, "Continue without internet", true).clicked() {
                            self.ctl.go_offline.store(true, Ordering::Relaxed);
                        }
                    });
                }
            });
        });
        ui.add_space(12.0);

        let done = rows.iter().filter(|r| r.state == RowState::Done).count();
        let frac = if rows.is_empty() {
            0.0
        } else {
            rows.iter().map(|r| r.fraction).sum::<f32>() / rows.len() as f32
        };
        let frac = ui
            .ctx()
            .animate_value_with_time(ui.id().with("progress"), frac, 0.5);
        ui.horizontal(|ui| {
            let label = format!("{done} of {} done", rows.len());
            let w = (ui.available_width() - 100.0).max(120.0);
            let (rect, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
            let bar = Rect::from_center_size(rect.center(), vec2(w, 7.0));
            let p = ui.painter();
            p.rect_filled(bar, rnd(3.5), CARD_BORDER);
            let all = done == rows.len() && !rows.is_empty();
            let fill = Rect::from_min_size(bar.min, vec2(bar.width() * frac, bar.height()));
            p.rect_filled(fill, rnd(3.5), if all { SUCCESS } else { ACCENT });
            if self.running && !self.offline && fill.width() > 40.0 {
                // A soft light running through the bar
                let x = fill.min.x + (t * 0.45).fract() * (fill.width() + 80.0) - 40.0;
                let shine = Rect::from_center_size(pos2(x, fill.center().y), vec2(60.0, 7.0));
                p.with_clip_rect(fill)
                    .rect_filled(shine, rnd(3.5), ACCENT_HOVER);
            }
            theme::right_aligned(ui, |ui| ui.label(rt(label, 13.0, TEXT_PRIMARY)));
        });
    }

    fn paint_picture(&mut self, ui: &mut egui::Ui, rect: Rect, pic: &Picture<'_>, t: f32) {
        let (c, r) = (rect.center(), rect.width() * 0.5 - 3.0);
        let p = ui.painter().clone();
        p.circle_filled(c, r, CARD_BG);
        match pic {
            Picture::Mark(state) => {
                let col = state_color(*state);
                p.circle_stroke(c, r, stroke(3.5, col));
                paint_symbol(&p, c, r * 0.5, *state, col, 4.5);
            }
            Picture::Logo => {
                p.circle_stroke(c, r, stroke(3.5, CARD_BORDER));
                bootstick_ui::widgets::paint_usb_icon(
                    &p,
                    Rect::from_center_size(c, Vec2::splat(34.0)),
                    true,
                );
            }
            Picture::Wifi => {
                p.circle_stroke(c, r, stroke(3.5, CARD_BORDER));
                paint_wifi(&p, c, r * 0.62, t);
            }
            Picture::Busy => {
                paint_comet(&p, c, r, t, 3.5);
                for i in 0..3 {
                    let a = (t * 2.2 - i as f32 * 0.6).sin() * 0.5 + 0.5;
                    p.circle_filled(
                        pos2(c.x + (i as f32 - 1.0) * 13.0, c.y),
                        3.6,
                        TEXT_MUTED.gamma_multiply(0.35 + 0.65 * a),
                    );
                }
            }
            Picture::Row(row) => {
                paint_comet(&p, c, r, t, 3.5);
                // Gentle breathing, so the picture feels alive
                let size = 38.0 * (1.0 + 0.035 * (t * 2.4).sin());
                self.paint_row_icon(ui, Rect::from_center_size(c, Vec2::splat(size)), row);
            }
        }
    }

    fn paint_row_icon(&mut self, ui: &mut egui::Ui, rect: Rect, row: &Row) {
        if row.kind == RowKind::App {
            self.paint_app_icon(ui, rect, &row.id, &row.title);
        } else {
            paint_group_icon(ui.painter(), rect, row.kind);
        }
    }

    fn paint_app_icon(&mut self, ui: &mut egui::Ui, rect: Rect, id: &str, name: &str) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        self.icons.show_app_icon(&mut child, id, name, rect.width());
    }

    fn show_overview(&mut self, ui: &mut egui::Ui, rows: &[Row]) {
        let show_steps = !self.running && !self.next_steps.is_empty();
        // What is missing comes before what is next.
        let steps_first = self.all_done();
        if show_steps && steps_first {
            self.show_next_steps(ui);
            ui.add_space(12.0);
        }
        if self.ask_donation && self.finished && !self.running && self.all_done() {
            if donate_card(ui) {
                open_uri(DONATE_URL);
            }
            ui.add_space(12.0);
        }
        let t = ui.input(|i| i.time) as f32;
        let current = rows.iter().find(|r| r.state == RowState::Running);
        let follow = current.is_some_and(|r| r.id != self.followed);
        // The running step can be outside the visible part, so the list scrolls there by itself.
        let reveal = rows
            .iter()
            .position(|r| r.state == RowState::Running)
            .filter(|_| follow);
        grid(ui, rows.len(), reveal, |ui, i, rect| {
            let row = &rows[i];
            let resp = ui.interact(rect, ui.id().with(("row", i)), Sense::hover());
            self.paint_row(ui, rect, row, t);
            if !row.hover.is_empty() {
                resp.on_hover_text(&row.hover);
            }
        });
        if let Some(r) = current.filter(|_| follow) {
            self.followed = r.id.clone();
        }
        if show_steps && !steps_first {
            ui.add_space(12.0);
            self.show_next_steps(ui);
        }
    }

    fn paint_row(&mut self, ui: &mut egui::Ui, rect: Rect, row: &Row, t: f32) {
        let p = ui.painter().clone();
        let active = row.state == RowState::Running;
        let border = if active {
            let pulse = 0.6 + 0.4 * (t * 3.0).sin();
            ACCENT.gamma_multiply(0.45 + 0.55 * pulse.max(0.0))
        } else {
            CARD_BORDER
        };
        let fill = if active { CARD_BG_SELECTED } else { CARD_BG };
        p.rect(rect, rnd(8.0), fill, stroke(1.0, border));
        let icon =
            Rect::from_center_size(pos2(rect.min.x + 27.0, rect.center().y), Vec2::splat(26.0));
        self.paint_row_icon(ui, icon, row);
        let note_color = match row.state {
            RowState::Failed | RowState::NoInternet => state_color(row.state),
            RowState::Running => ACCENT_TEXT,
            _ => TEXT_MUTED,
        };
        let title_color = if row.state == RowState::Waiting {
            TEXT_MUTED
        } else {
            TEXT_PRIMARY
        };
        two_lines(
            &p,
            rect,
            50.0,
            40.0,
            (&row.title, title_color),
            (&row.note, note_color),
        );
        let mark = pos2(rect.max.x - 23.0, rect.center().y);
        match row.state {
            RowState::Running => paint_comet(&p, mark, 8.5, t, 2.2),
            RowState::Waiting => {
                p.circle_stroke(mark, 8.0, stroke(1.5, CARD_BORDER.gamma_multiply(1.6)));
            }
            s => {
                let col = state_color(s);
                p.circle_filled(mark, 9.5, col.gamma_multiply(0.18));
                paint_symbol(&p, mark, 5.0, s, col, 2.0);
            }
        }
    }

    fn show_next_steps(&mut self, ui: &mut egui::Ui) {
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                arrow_right(ui);
                ui.label(rtb("Next Steps", 15.0, WARNING));
            });
            for (i, step) in self.next_steps.iter().enumerate() {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 11.0, CARD_BG_SELECTED);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        i + 1,
                        egui::FontId::proportional(12.5),
                        ACCENT_TEXT,
                    );
                    ui.add_space(4.0);
                    // Long texts wrap instead of running under the buttons.
                    let buttons: f32 = step
                        .buttons
                        .iter()
                        .map(|(label, _)| {
                            let font = egui::FontId::proportional(14.0);
                            let text =
                                ui.painter()
                                    .layout_no_wrap(label.clone(), font, TEXT_PRIMARY);
                            (text.size().x + 48.0).max(110.0)
                        })
                        .sum();
                    let width = (ui.available_width() - buttons - 12.0).max(160.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(width);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(rtb(&step.title, 14.0, TEXT_PRIMARY));
                        ui.label(rt(&step.text, 12.5, TEXT_MUTED));
                    });
                    theme::right_aligned(ui, |ui| {
                        for (label, action) in step.buttons.iter().rev() {
                            if secondary_button(ui, label, true).clicked() {
                                action.run();
                            }
                        }
                    });
                });
            }
        });
    }

    fn show_apps(&mut self, ui: &mut egui::Ui) {
        ui.add(theme::styled_text_edit(
            &mut self.search,
            "Search apps",
            300.0,
        ));
        ui.add_space(8.0);
        let search = self.search.trim().to_lowercase();
        let mut categories: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, s) in self.catalogs.software.iter().enumerate() {
            if !search.is_empty()
                && !s.name.to_lowercase().contains(&search)
                && !s.description.to_lowercase().contains(&search)
            {
                continue;
            }
            match categories.iter_mut().find(|(c, _)| *c == s.category) {
                Some((_, l)) => l.push(i),
                None => categories.push((s.category.clone(), vec![i])),
            }
        }
        if categories.is_empty() {
            theme::muted(ui, "Nothing found.");
        }
        for (category, apps) in categories {
            theme::section_title(ui, &category);
            grid(ui, apps.len(), None, |ui, i, rect| {
                let app = &self.catalogs.software[apps[i]];
                let (id, name, desc) = (app.id.clone(), app.name.clone(), app.description.clone());
                let task = format!("sw_{id}");
                let known = self.tasks.iter().find(|t| t.id == task).map(|t| t.status);
                let picked = self.picked_apps.contains(&id);
                let resp = ui
                    .interact(rect, ui.id().with(("app", &id)), Sense::click())
                    .on_hover_text(&desc);
                let (fill, border) = if picked {
                    (CARD_BG_SELECTED, ACCENT)
                } else if resp.hovered() && known.is_none() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    (CARD_BG_HOVER, CARD_BORDER)
                } else {
                    (CARD_BG, CARD_BORDER)
                };
                let p = ui.painter().clone();
                p.rect(rect, rnd(8.0), fill, stroke(1.0, border));
                let icon = Rect::from_center_size(
                    pos2(rect.min.x + 27.0, rect.center().y),
                    Vec2::splat(26.0),
                );
                self.paint_app_icon(ui, icon, &id, &name);
                let (note, col) = match known {
                    Some(s) if s.is_done() => ("Installed", SUCCESS),
                    Some(_) => ("Not installed yet", WARNING),
                    None => (desc.as_str(), TEXT_MUTED),
                };
                two_lines(&p, rect, 50.0, 40.0, (&name, TEXT_PRIMARY), (note, col));
                if known.is_none() {
                    paint_check_badge(&p, pos2(rect.max.x - 23.0, rect.center().y), 9.0, picked);
                    if resp.clicked() {
                        if let Some(page) = &self.catalogs.software[apps[i]].download_page {
                            open_uri(page);
                        } else if !self.picked_apps.remove(&id) {
                            self.picked_apps.insert(id);
                        }
                    }
                }
            });
            ui.add_space(12.0);
        }
    }

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        theme::section_title(ui, TweakSection::Bloat.title());
        self.show_removals(ui);
        ui.add_space(8.0);
        self.show_setting_group(ui, TweakSection::Bloat);
        for section in [TweakSection::Privacy, TweakSection::Extras] {
            theme::section_title(ui, section.title());
            self.show_setting_group(ui, section);
        }
    }

    fn show_setting_group(&mut self, ui: &mut egui::Ui, section: TweakSection) {
        for (group, items) in self.catalogs.tweak_groups(section) {
            theme::card(ui, |ui| {
                if !group.is_empty() {
                    theme::card_title(ui, group);
                    ui.add_space(6.0);
                }
                // Settings without registry values only matter while Windows is being installed.
                for t in items.iter().filter(|t| !t.actions.is_empty()) {
                    let mut on = self.wanted_tweaks.contains(&t.id);
                    if setting_row(ui, &mut on, true, &t.name, &t.description) {
                        if on {
                            self.wanted_tweaks.insert(t.id.clone());
                        } else {
                            self.wanted_tweaks.remove(&t.id);
                        }
                    }
                }
            });
            ui.add_space(8.0);
        }
        ui.add_space(4.0);
    }

    fn show_removals(&mut self, ui: &mut egui::Ui) {
        let mut clean = false;
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::card_title(ui, "Remove preinstalled apps");
                if !self.config.remove_bloatware_ids.is_empty() {
                    theme::right_aligned(ui, |ui| {
                        clean = secondary_button(ui, "Clean up again", true)
                            .on_hover_text(
                                "A big Windows update can bring removed apps back. This removes all apps marked \"Removed\" once more.",
                            )
                            .clicked();
                    });
                }
            });
            ui.add_space(6.0);
            for b in &self.catalogs.bloatware {
                let removed = self.config.remove_bloatware_ids.contains(&b.id);
                let mut on = removed || self.wanted_removals.contains(&b.id);
                let text = if removed {
                    "Removed. You can get it back in the Microsoft Store."
                } else {
                    &b.description
                };
                if setting_row(ui, &mut on, !removed, &b.name, text) {
                    if on {
                        self.wanted_removals.insert(b.id.clone());
                    } else {
                        self.wanted_removals.remove(&b.id);
                    }
                }
            }
        });
        if clean {
            self.clean_up_again();
        }
    }

    fn show_footer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let size = vec2(ui.available_width(), 34.0);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_min_size(size);
            if self.page == Page::Overview {
                theme::checkbox(ui, &mut self.show_logs, "Show details");
                if let Some(rep) = self.report_path.clone().filter(|_| !self.running) {
                    ui.add_space(6.0);
                    if secondary_button(ui, "Open report", true).clicked() {
                        let _ = open::that(rep);
                    }
                }
            }
            theme::right_aligned(ui, |ui| {
                if self.running {
                    let stopping = self.ctl.cancel.load(Ordering::Relaxed);
                    if secondary_button(ui, "Stop", !stopping)
                        .on_hover_text(format!(
                            "Finishes the current step, then stops. Continue anytime: \"{}\" {}.",
                            desktop::START_MENU_NAME,
                            if self.paths.on_this_pc() && !self.on_stick {
                                "in the Start menu"
                            } else {
                                "on the stick"
                            }
                        ))
                        .clicked()
                    {
                        self.ctl.cancel.store(true, Ordering::Relaxed);
                    }
                    ui.add_space(6.0);
                    let (msg, col) = if self.close_blocked && !stopping {
                        ("Still working. Click \"Stop\" to end it early.", WARNING)
                    } else {
                        (
                            "You can already use your PC. Please leave the USB stick plugged in.",
                            TEXT_MUTED,
                        )
                    };
                    footer_note(ui, msg, col);
                    return;
                }
                match self.page {
                    Page::Overview => {
                        let open = !self.all_done();
                        if open {
                            let label = if self
                                .tasks
                                .iter()
                                .any(|t| t.status == TaskStatus::Pending)
                            {
                                "Continue"
                            } else {
                                "Try again"
                            };
                            if primary_button(ui, label, true).clicked() {
                                self.try_again();
                            }
                            if secondary_button(ui, "Close", true).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if self.paths.on_this_pc()
                                && self.finished
                                && secondary_button(ui, "Skip and finish", true)
                                    .on_hover_text("Leaves out what is missing. You can add it later from the stick.")
                                    .clicked()
                            {
                                finish_without_the_rest(&self.paths);
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        } else if primary_button(ui, "Close", true).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if self.finished && !open && self.on_stick {
                            ui.add_space(6.0);
                            let text = format!(
                                "Add apps later: open \"{}\" on the stick",
                                desktop::START_MENU_NAME
                            );
                            footer_note(ui, &text, TEXT_MUTED);
                        }
                    }
                    Page::Apps => {
                        let n = self.picked_apps.len();
                        let label = match n {
                            0 => "Install".into(),
                            1 => "Install 1 app".into(),
                            n => format!("Install {n} apps"),
                        };
                        if primary_button(ui, &label, n > 0).clicked() {
                            self.apply_changes();
                        }
                    }
                    Page::Settings => {
                        let n = self.settings_changes();
                        let label = match n {
                            0 => "Apply".into(),
                            1 => "Apply 1 change".into(),
                            n => format!("Apply {n} changes"),
                        };
                        if primary_button(ui, &label, n > 0).clicked() {
                            self.apply_changes();
                        }
                    }
                }
            });
        });
    }

    fn fit_window(&mut self, ctx: &egui::Context) {
        if self.window_fitted {
            return;
        }
        let info = ctx.input(|i| {
            let v = i.viewport();
            (v.monitor_size, v.outer_rect, v.inner_rect)
        });
        if let (Some(mon), Some(out), Some(inn)) = info {
            self.window_fitted = true;
            if let Some((sz, pos)) = fit_window_to_work_area(out, inn.size(), mon) {
                if sz != inn.size() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
            }
        }
    }
}

impl AgentGuiApp {
    /// Windows opens the Start menu by itself at the first sign-in, on top of this window. It is
    /// closed only once, so the user can open it at any time.
    fn close_first_start_menu(&mut self) {
        let now = Instant::now();
        let Some(w) = self.start_menu_watch.as_mut().filter(|w| now >= w.next) else {
            return;
        };
        w.next = now + Duration::from_millis(700);
        let open = desktop::start_menu_is_open();
        if open {
            // While it is still opening, it ignores the key. Then the next round tries again.
            w.seen = true;
            desktop::press_escape();
        }
        if now > w.until || (w.seen && !open) {
            self.start_menu_watch = None;
        }
    }
}

impl eframe::App for AgentGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);
        self.fit_window(ctx);
        self.close_first_start_menu();
        if self.running {
            // Windows repaints the title bar when its design changes.
            let now = Instant::now();
            if self.title_bar_check.is_none_or(|t| now >= t) {
                theme::dark_title_bar(ctx);
                self.title_bar_check = Some(now + Duration::from_secs(1));
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_blocked = true;
            }
            let ms = if self.software_rendering { 125 } else { 33 };
            ctx.request_repaint_after(Duration::from_millis(ms));
        }
        let rows = build_rows(&self.tasks, self.running);
        if self.running {
            self.page = Page::Overview;
        }

        let bar = |py: f32| theme::box_frame(BG_SIDEBAR, CARD_BORDER, 0.0, 22.0, py);
        egui::TopBottomPanel::top("agent_header")
            .frame(bar(16.0))
            .show(ctx, |ui| self.show_header(ui, &rows));
        egui::TopBottomPanel::bottom("agent_footer")
            .frame(bar(10.0))
            .show(ctx, |ui| self.show_footer(ui, ctx));
        if self.show_logs && self.page == Page::Overview {
            egui::TopBottomPanel::bottom("agent_log")
                .resizable(true)
                .default_height(170.0)
                .frame(theme::box_frame(BG_SIDEBAR, CARD_BORDER, 0.0, 22.0, 10.0))
                .show(ctx, |ui| {
                    egui::ScrollArea::both()
                        .auto_shrink(false)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.logs {
                                ui.label(RichText::new(line).monospace().small().color(TEXT_MUTED));
                            }
                        });
                });
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(22.0, 14.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("page", self.page as u8))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        // Room for the scroll bar, so it never covers anything on the right
                        ui.set_max_width(ui.available_width() - 10.0);
                        match self.page {
                            Page::Overview => self.show_overview(ui, &rows),
                            Page::Apps => self.show_apps(ui),
                            Page::Settings => self.show_settings(ui),
                        }
                    });
            });
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------------------------

/// Lays out `n` equal tiles in two or three columns.
fn grid(
    ui: &mut egui::Ui,
    n: usize,
    reveal: Option<usize>,
    mut add: impl FnMut(&mut egui::Ui, usize, Rect),
) {
    const GAP: f32 = 8.0;
    const HEIGHT: f32 = 52.0;
    let width = ui.available_width();
    let cols = ((width / 260.0) as usize).clamp(1, 3);
    let w = (width - GAP * (cols - 1) as f32) / cols as f32;
    let rows = n.div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(
        vec2(width, (rows as f32 * (HEIGHT + GAP) - GAP).max(0.0)),
        Sense::hover(),
    );
    for i in 0..n {
        let min = area.min
            + vec2(
                (i % cols) as f32 * (w + GAP),
                (i / cols) as f32 * (HEIGHT + GAP),
            );
        let rect = Rect::from_min_size(min, vec2(w, HEIGHT));
        if reveal == Some(i) {
            ui.scroll_to_rect(rect.expand(30.0), None);
        }
        if ui.is_rect_visible(rect) {
            add(ui, i, rect);
        }
    }
}

/// Title and note inside a tile, cut off with "…" before `right`.
fn two_lines(
    p: &egui::Painter,
    rect: Rect,
    left: f32,
    right: f32,
    title: (&str, Color32),
    note: (&str, Color32),
) {
    let width = rect.width() - left - right;
    let line = |text: &str, size: f32, col: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.into(),
            egui::FontId::proportional(size),
            col,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        p.layout_job(job)
    };
    let (a, b) = (line(title.0, 14.0, title.1), line(note.0, 12.0, note.1));
    let h = a.size().y + b.size().y + 1.0;
    let top = pos2(rect.min.x + left, rect.center().y - h * 0.5);
    let below = pos2(top.x, top.y + a.size().y + 1.0);
    p.galley(top, a, title.1);
    p.galley(below, b, note.1);
}

fn setting_row(ui: &mut egui::Ui, on: &mut bool, enabled: bool, name: &str, text: &str) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        changed = theme::checkbox(ui, on, rt(name, 14.0, TEXT_PRIMARY)).changed();
    });
    ui.add_space(-4.0);
    egui::Frame::none()
        .inner_margin(egui::Margin {
            left: 20.0,
            ..Default::default()
        })
        .show(ui, |ui| {
            ui.add(egui::Label::new(rt(text, 12.0, TEXT_MUTED)).wrap());
        });
    ui.add_space(5.0);
    changed
}

fn tab(ui: &mut egui::Ui, name: &str, active: bool) -> bool {
    let col = if active { TEXT_PRIMARY } else { TEXT_MUTED };
    let g = ui
        .painter()
        .layout_no_wrap(name.into(), egui::FontId::proportional(13.5), col);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(24.0, 14.0), Sense::click());
    if active || resp.hovered() {
        let fill = if active { CARD_BG_SELECTED } else { CARD_BG };
        ui.painter().rect_filled(rect, rnd(6.0), fill);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().galley(rect.center() - g.size() * 0.5, g, col);
    resp.clicked()
}

fn state_color(s: RowState) -> Color32 {
    match s {
        RowState::Done => SUCCESS,
        RowState::Failed => DANGER,
        RowState::NoInternet => WARNING,
        RowState::Running => ACCENT,
        RowState::Waiting => TEXT_MUTED,
    }
}

/// Check mark for "done", exclamation mark otherwise.
fn paint_symbol(p: &egui::Painter, c: Pos2, r: f32, s: RowState, col: Color32, w: f32) {
    if s == RowState::Done {
        p.add(egui::Shape::line(
            vec![
                pos2(c.x - r * 0.85, c.y + r * 0.05),
                pos2(c.x - r * 0.2, c.y + r * 0.7),
                pos2(c.x + r * 0.9, c.y - r * 0.6),
            ],
            stroke(w, col),
        ));
    } else {
        p.line_segment(
            [pos2(c.x, c.y - r), pos2(c.x, c.y + r * 0.25)],
            stroke(w, col),
        );
        p.circle_filled(pos2(c.x, c.y + r * 0.85), w * 0.62, col);
    }
}

/// Rotating ring with a fading tail.
fn paint_comet(p: &egui::Painter, c: Pos2, r: f32, t: f32, w: f32) {
    p.circle_stroke(c, r, stroke(w, CARD_BORDER));
    const PARTS: usize = 28;
    const LENGTH: f32 = 4.0;
    let head = t * 3.6;
    let at = |i: usize| {
        let a = head - LENGTH * (1.0 - i as f32 / PARTS as f32);
        pos2(c.x + a.cos() * r, c.y + a.sin() * r)
    };
    for i in 0..PARTS {
        let alpha = ((i + 1) as f32 / PARTS as f32).powi(2);
        p.line_segment([at(i), at(i + 1)], stroke(w, ACCENT.gamma_multiply(alpha)));
    }
    p.circle_filled(at(PARTS), w * 0.5, ACCENT);
}

/// Wi-Fi symbol whose waves light up one after the other.
fn paint_wifi(p: &egui::Painter, c: Pos2, r: f32, t: f32) {
    let base = pos2(c.x, c.y + r * 0.55);
    let lit = (t * 1.8) as i32 % 4;
    let col = |i: i32| {
        if i <= lit {
            WARNING
        } else {
            WARNING.gamma_multiply(0.25)
        }
    };
    p.circle_filled(base, 3.6, col(0));
    for i in 1..=3 {
        let radius = r * 0.42 * i as f32;
        let points = (0..=16)
            .map(|k| {
                let a = -std::f32::consts::FRAC_PI_2 + (k as f32 / 16.0 - 0.5) * 1.6;
                pos2(base.x + a.cos() * radius, base.y + a.sin() * radius)
            })
            .collect();
        p.add(egui::Shape::line(points, stroke(3.2, col(i))));
    }
}

/// Simple line icons for the rows that are not apps.
fn paint_group_icon(p: &egui::Painter, rect: Rect, kind: RowKind) {
    let k = rect.width() / 26.0;
    let c = rect.center();
    let at = |x: f32, y: f32| pos2(c.x + x * k, c.y + y * k);
    let s = stroke(1.8 * k, ACCENT_TEXT);
    match kind {
        RowKind::Cleanup => {
            bootstick_ui::widgets::paint_trash_icon(p, rect.shrink(3.0 * k), ACCENT_TEXT);
        }
        RowKind::Settings => {
            for (y, x) in [(-6.0, 3.5), (0.0, -4.0), (6.0, 1.0)] {
                p.line_segment([at(-9.0, y), at(9.0, y)], s);
                p.circle_filled(at(x, y), 3.0 * k, ACCENT_TEXT);
            }
        }
        RowKind::Drivers => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(12.0 * k)),
                rnd(2.0 * k),
                s,
            );
            for o in [-3.0, 3.0] {
                p.line_segment([at(o, -10.0), at(o, -6.0)], s);
                p.line_segment([at(o, 6.0), at(o, 10.0)], s);
                p.line_segment([at(-10.0, o), at(-6.0, o)], s);
                p.line_segment([at(6.0, o), at(10.0, o)], s);
            }
        }
        RowKind::Finish | RowKind::App => {
            p.rect_stroke(
                Rect::from_center_size(at(0.0, -1.0), vec2(20.0 * k, 14.0 * k)),
                rnd(2.0 * k),
                s,
            );
            p.line_segment([at(-9.0, 2.5), at(9.0, 2.5)], s);
            p.line_segment([at(-4.0, 9.0), at(4.0, 9.0)], s);
        }
    }
}

fn build_agent_window_icon() -> egui::IconData {
    let c = |c: Color32| c.to_array();
    egui::IconData {
        rgba: render_usb_icon_rgba(
            256,
            [
                c(BG_SIDEBAR),
                c(ACCENT),
                c(rgb(203, 213, 225)),
                c(CARD_BG),
                c(rgb(37, 74, 130)),
                c(ACCENT_TEXT),
            ],
        ),
        width: 256,
        height: 256,
    }
}

/// Window title; also used to find an open window when Bootstick is started a second time.
pub const WINDOW_TITLE: &str = "Bootstick Setup";

/// Launches the native `eframe` window using `wgpu` on DX12 (which works reliably
/// on both hardware GPUs and Microsoft Basic Display Adapter / WARP before drivers install).
pub fn launch_agent_ui(
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    mode: StartMode,
) -> Result<(), String> {
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew {
        supported_backends,
        power_preference,
        ..
    } = &mut wgpu_options.wgpu_setup
    {
        *supported_backends = eframe::egui_wgpu::wgpu::Backends::DX12;
        *power_preference = eframe::egui_wgpu::wgpu::PowerPreference::None;
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size(MIN_INNER)
            .with_title(WINDOW_TITLE)
            .with_icon(build_agent_window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            let mut app = AgentGuiApp::new(paths, config, catalogs, dry_run, mode);
            if let Some(rs) = &cc.wgpu_render_state {
                let i = rs.adapter.get_info();
                app.software_rendering = i.device_type == eframe::egui_wgpu::wgpu::DeviceType::Cpu;
                let line = format!(
                    "GUI renderer: wgpu {:?} — '{}' ({:?})",
                    i.backend, i.name, i.device_type
                );
                crate::write_work_log(
                    &app.paths.work_dir,
                    "agent_gui.log",
                    &format!("{line}\n"),
                    dry_run,
                );
                app.logs.push(line);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("Failed to launch GUI: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    fn task(id: &str, status: TaskStatus) -> TaskRecord {
        TaskRecord {
            id: id.into(),
            label: id.into(),
            category: String::new(),
            status,
            detail: String::new(),
            restart_recommended: false,
        }
    }

    #[test]
    fn moves_window_above_taskbar_on_1024x768() {
        // VM test: 760x580 inner + ~31 px title bar placed at y=131 -> bottom behind the taskbar
        let (sz, pos) = fit_window_to_work_area(
            rect(140.0, 131.0, 762.0, 612.0),
            Vec2::new(760.0, 580.0),
            Vec2::new(1024.0, 768.0),
        )
        .expect("window must be refitted");
        assert_eq!(sz, Vec2::new(760.0, 580.0));
        assert!(pos.y + 612.0 <= 768.0 - TASKBAR_RESERVE);
        assert!(pos.x >= 0.0 && pos.x + 762.0 <= 1024.0);
    }

    #[test]
    fn shrinks_window_on_tiny_screens_and_leaves_fitting_windows_alone() {
        let (sz, pos) = fit_window_to_work_area(
            rect(0.0, 0.0, 762.0, 612.0),
            Vec2::new(760.0, 580.0),
            Vec2::new(800.0, 600.0),
        )
        .expect("must shrink");
        assert!(sz.y + 32.0 <= 600.0 - TASKBAR_RESERVE);
        assert!(sz.x >= MIN_INNER.x && sz.y >= MIN_INNER.y);
        assert!(pos.y >= 0.0);

        // Already fully visible on a large monitor -> untouched
        assert!(fit_window_to_work_area(
            rect(400.0, 200.0, 762.0, 612.0),
            Vec2::new(760.0, 580.0),
            Vec2::new(1920.0, 1080.0)
        )
        .is_none());
    }

    #[test]
    fn progress_counts_only_what_is_really_done() {
        use TaskStatus::*;
        // First run without internet: only the offline steps worked.
        let tasks = [
            task("create_restore_point", Success),
            task("bloat_a", Success),
            task("bloat_b", Skipped),
            task("tweak_a", Success),
            task("windows_update_drivers", NoInternet),
            task("bootstrap_winget", NoInternet),
            task("sw_firefox", NoInternet),
            task("sw_steam", NoInternet),
        ];
        let rows = build_rows(&tasks, false);
        let states: Vec<_> = rows.iter().map(|r| (r.id.as_str(), r.state)).collect();
        assert_eq!(
            states,
            [
                ("cleanup", RowState::Done),
                ("settings", RowState::Done),
                ("drivers", RowState::NoInternet),
                ("firefox", RowState::NoInternet),
                ("steam", RowState::NoInternet),
            ]
        );
        let sum: f32 = rows.iter().map(|r| r.fraction).sum();
        assert_eq!(sum, 2.0, "failed steps must not fill the progress bar");
    }

    #[test]
    fn groups_run_until_every_part_is_finished() {
        use TaskStatus::*;
        let mut tasks = vec![
            task("tweak_a", Success),
            task("tweak_b", Pending),
            task("sw_vlc", Pending),
        ];
        let rows = build_rows(&tasks, true);
        assert_eq!(rows[0].state, RowState::Running);
        assert_eq!(rows[0].fraction, 0.5);
        assert_eq!(rows[1].state, RowState::Waiting);
        // Stopped: nothing is running anymore
        assert_eq!(build_rows(&tasks, false)[0].state, RowState::Waiting);

        tasks[1].status = Failed;
        let rows = build_rows(&tasks, true);
        assert_eq!(rows[0].state, RowState::Failed);
        assert_eq!(rows[0].note, "1 did not work");
        // A failed preparation is only shown if the user has to know about it
        assert!(row_of(&task("require_password_change", Success)).is_none());
        assert!(row_of(&task("require_password_change", Failed)).is_some());
    }

    #[test]
    fn next_steps_cover_browser_nvidia_and_startup_apps() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.selected_software_ids = ["firefox", "nvidia-app"].map(String::from).into();
        let mut tasks = vec![
            task("sw_firefox", TaskStatus::Success),
            task("sw_nvidia-app", TaskStatus::Success),
        ];
        let ran: BTreeSet<_> = tasks.iter().map(|t| t.id.clone()).collect();
        let steps = build_next_steps(&cfg, &cat, &tasks, &ran, false);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].title, "Make Mozilla Firefox your default browser");
        assert_eq!(steps[1].title, "Install your NVIDIA graphics driver");
        assert!(steps[1].text.contains("skip the sign-in"));
        assert!(steps[2].title.contains("starts with Windows"));

        // Nothing installed at all: nothing to choose for the next start either
        let failed: Vec<_> = tasks
            .iter()
            .map(|t| task(&t.id, TaskStatus::NoInternet))
            .collect();
        assert!(build_next_steps(&cfg, &cat, &failed, &ran, false).is_empty());

        // Windows updates are part of the first setup only
        let mut first = tasks.clone();
        first.push(task("windows_update_drivers", TaskStatus::Success));
        let mut ran_first = ran.clone();
        ran_first.insert("windows_update_drivers".into());
        // The updates come last because they need a restart.
        let steps = build_next_steps(&cfg, &cat, &first, &ran_first, false);
        assert!(steps[3].title.contains("Windows updates") && steps.len() == 4);
        let steps = build_next_steps(&cfg, &cat, &first, &ran_first, true);
        assert!(steps[3].title == "Activate Windows" && steps.len() == 5);
        assert_eq!(build_next_steps(&cfg, &cat, &first, &ran, true).len(), 3);

        // Apps that only their maker offers become a step, not a failed installation.
        cfg.selected_software_ids.insert("davinci-resolve".into());
        let steps = build_next_steps(&cfg, &cat, &first, &ran_first, false);
        assert!(steps.len() == 5 && steps[1].title == "Download DaVinci Resolve");
        assert!(records_from_state(&cfg, &cat, &AgentState::default(), &[])
            .iter()
            .all(|t| !t.id.contains("davinci")));
        cfg.selected_software_ids.remove("davinci-resolve");

        // Windows locked a setting: the user gets the way to it, not a failure.
        let mut locked = task("tweak_disable-widgets", TaskStatus::Skipped);
        assert!(build_next_steps(&cfg, &cat, &[locked.clone()], &ran, false).is_empty());
        locked.detail = registry::LOCKED_BY_WINDOWS.into();
        let steps = build_next_steps(&cfg, &cat, &[locked], &BTreeSet::new(), false);
        assert!(steps.len() == 1 && steps[0].title == "Hide widgets");

        // Not installed: no hint. Nothing new installed: no list at all.
        tasks[1].status = TaskStatus::Failed;
        assert_eq!(build_next_steps(&cfg, &cat, &tasks, &ran, false).len(), 2);
        assert!(build_next_steps(&cfg, &cat, &tasks, &BTreeSet::new(), false).is_empty());
    }

    #[test]
    fn apps_and_settings_can_be_changed_later() {
        let dir = std::env::temp_dir().join(format!("bootstick_manage_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.selected_software_ids = ["firefox".to_string()].into();
        cfg.enabled_tweak_ids = ["dark-mode", "show-file-extensions"]
            .map(String::from)
            .into();
        let paths = AgentPaths {
            config_path: dir.join("bootstick-config.json"),
            usb_bootstick_dir: None,
            work_dir: dir.clone(),
        };
        let mut app = AgentGuiApp::new(paths, cfg, cat, true, StartMode::Manage);
        assert!(!app.running, "opening the window must not start anything");
        for t in &mut app.tasks {
            t.status = TaskStatus::Success;
        }
        assert_eq!(app.settings_changes(), 0);

        app.pace = Duration::ZERO;
        app.picked_apps.insert("vlc".into());
        app.wanted_tweaks.remove("dark-mode");
        app.wanted_tweaks.insert("disable-fast-startup".into());
        assert_eq!(app.settings_changes(), 2);
        app.apply_changes();
        let ctx = egui::Context::default();
        let start = Instant::now();
        while app.running && start.elapsed() < Duration::from_secs(20) {
            app.poll_events(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.finished && app.all_done());
        let has = |id: &str| app.tasks.iter().any(|t| t.id == id);
        assert!(has("sw_vlc") && has("sw_firefox") && has("tweak_disable-fast-startup"));
        assert!(!has("tweak_dark-mode"), "a turned off setting must be gone");
        assert!(app.ran.contains("sw_vlc") && !app.ran.contains("sw_firefox"));
        assert!(app.config.selected_software_ids.contains("vlc"));
        assert_eq!(app.settings_changes(), 0);

        // "Clean up again" only runs the removals
        app.clean_up_again();
        let start = Instant::now();
        while app.running && start.elapsed() < Duration::from_secs(20) {
            app.poll_events(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.finished && app.all_done());

        // A setting that could not be turned off is not "everything is done".
        app.turn_off_failed.insert("dark-mode".into());
        assert!(!app.all_done());
        assert_eq!(app.hero(&[]).title, "Some settings are still on");
        app.turn_off_failed.clear();
        assert!(app.ran.contains("bloat_solitaire") && app.ran.iter().all(|id| is_removal(id)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
