//! Top-level GUI application state, background worker dispatch, USB hotplug polling,
//! UAC elevation handover, profile load/save, and sidebar/footer layout.

use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, FontId, Rect, Rounding, Sense, Vec2};

use bootstick_core::catalog::{detect_installed_catalog_apps, CatalogBundle};
use bootstick_core::guide::{generate_guide, GeneratedGuide};
use bootstick_core::hardware::detect_hardware;
use bootstick_core::model::config::{
    DiskGuideAction, DiskInstallPlanEntry, DriverExportMode, SetupConfig, TargetScope,
};
use bootstick_core::model::hardware::{DriverCategory, HardwareProfile};
use bootstick_core::model::tweaks::{TweakPreset, TweakSection};
use bootstick_core::model::windows::{AccountMode, WindowsSettings};
use bootstick_core::system::{
    detect_current_windows_edition_id, is_elevated, logical_drives_mask, relaunch_elevated,
};
use bootstick_core::usb::silent::AutoplaySuppressor;
use bootstick_core::usb::{
    build_bootstick, cleanup_stale_dism_staging_dirs, find_edition_by_id, format_duration_compact,
    format_transfer_speed, inspect_windows_iso, list_usb_drives, BuildProgress, BuildSummary,
    BuildTarget, IsoEdition, IsoInspection, RemainingTime, TransferEstimate, TransferRateEstimator,
    UsbDriveInfo,
};

use crate::icons::IconCache;
use crate::theme::{
    self, rgb, rnd, rt, rtb, stroke, Tone, ACCENT, BG_SIDEBAR, BG_SURFACE, CARD_BG_HOVER,
    CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::views;
use crate::widgets::{self, NavIconKind};

/// File name of the temporary profile handed to the elevated instance by `relaunch_as_admin`.
const HANDOVER_FILE: &str = "bootstick_elevate_session.json";

/// Sidebar navigation tabs for the Bootstick Maker workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavSection {
    StartMedia,
    AccountRegion,
    PcDrives,
    Apps,
    PrivacyTweaks,
    CreateGuide,
}

impl NavSection {
    const THIS_PC: [Self; 6] = [
        Self::StartMedia,
        Self::AccountRegion,
        Self::PcDrives,
        Self::Apps,
        Self::PrivacyTweaks,
        Self::CreateGuide,
    ];
    /// "Bootstick for another Computer": no PC & Drivers page (nothing from this PC is used).
    const OTHER_PC: [Self; 5] = [
        Self::StartMedia,
        Self::AccountRegion,
        Self::Apps,
        Self::PrivacyTweaks,
        Self::CreateGuide,
    ];

    pub fn visible_for(s: TargetScope) -> &'static [Self] {
        match s {
            TargetScope::ThisPc => &Self::THIS_PC,
            TargetScope::AnotherPc => &Self::OTHER_PC,
        }
    }
    pub fn index_for(self, s: TargetScope) -> usize {
        Self::visible_for(s)
            .iter()
            .position(|&x| x == self)
            .unwrap_or(0)
    }
    pub fn meta(self) -> (&'static str, NavIconKind) {
        use NavIconKind as I;
        use NavSection::*;
        match self {
            StartMedia => ("USB & ISO", I::StartMedia),
            PcDrives => ("PC & Drivers", I::Drivers),
            Apps => ("Apps & Programs", I::Apps),
            AccountRegion => ("Account & Settings", I::Account),
            PrivacyTweaks => ("Privacy & Tweaks", I::Privacy),
            CreateGuide => ("Create & Guide", I::Create),
        }
    }
    pub fn step(self, s: TargetScope, d: isize) -> Option<Self> {
        let list = Self::visible_for(s);
        usize::try_from(list.iter().position(|&x| x == self)? as isize + d)
            .ok()
            .and_then(|i| list.get(i).copied())
    }
}

/// Simple 3-level choice for everyday users on Bloatware & Privacy/System tuning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimplePresetMode {
    None,
    #[default]
    Recommended,
    Custom,
}

/// Active tab inside the "Add Custom App" form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CustomAppTab {
    #[default]
    Winget,
    LocalFile,
    DirectUrl,
}

/// Messages sent from background worker threads back to the UI thread.
pub enum BgEvent {
    UsbDrives(Result<Vec<UsbDriveInfo>, String>),
    Hardware(Box<Result<HardwareProfile, String>>),
    /// Carries the scan generation so a slower scan from before a profile load cannot overwrite it.
    InstalledApps(u64, Vec<String>),
    /// Carries the request generation so a slower, outdated ISO inspection cannot win.
    IsoInspected(u64, Result<IsoInspection, String>),
    BuildProgress(BuildProgress),
    BuildFinished(Box<Result<BuildSummary, String>>),
}

pub struct CustomAppForm {
    pub open: bool,
    pub tab: CustomAppTab,
    pub name: String,
    pub winget_input: String,
    pub local_path: String,
    pub url: String,
    pub silent_args: String,
    pub interactive_fallback: bool,
    pub error: Option<String>,
    pub success_msg: Option<String>,
}

impl Default for CustomAppForm {
    fn default() -> Self {
        Self {
            open: false,
            tab: CustomAppTab::Winget,
            name: String::new(),
            winget_input: String::new(),
            local_path: String::new(),
            url: String::new(),
            silent_args: String::new(),
            interactive_fallback: true,
            error: None,
            success_msg: None,
        }
    }
}

/// Fingerprint of the currently selected USB disk so swapping Stick A for Stick B on the same
/// Windows `disk_number` always invalidates the wipe confirmation (even for identical models).
type DriveFingerprint = (u32, String, String, String, u64);
fn drive_fp(d: &UsbDriveInfo) -> DriveFingerprint {
    (
        d.disk_number,
        d.friendly_name.clone(),
        d.serial_number.clone(),
        d.unique_id.clone(),
        d.size_bytes,
    )
}

/// ISO & USB drive discovery state (Step 1 + Step 5).
pub struct MediaState {
    pub iso_path: Option<PathBuf>,
    pub iso_inspection: Option<IsoInspection>,
    pub iso_loading: bool,
    /// Incremented per ISO selection; only the newest inspection result is applied.
    pub iso_request_id: u64,
    pub iso_error: Option<String>,
    pub usb_drives: Vec<UsbDriveInfo>,
    pub selected_usb_disk: Option<u32>,
    selected_usb_fp: Option<DriveFingerprint>,
    pub usb_scanning: bool,
    /// Set when the last scan failed, so the UI does not claim that no drive is plugged in.
    pub usb_error: Option<String>,
    last_drive_mask: u32,
    last_mask_check: Instant,
}

impl MediaState {
    fn new() -> Self {
        Self {
            iso_path: None,
            iso_inspection: None,
            iso_loading: false,
            iso_request_id: 0,
            iso_error: None,
            usb_drives: Vec::new(),
            selected_usb_disk: None,
            selected_usb_fp: None,
            usb_scanning: false,
            usb_error: None,
            last_drive_mask: logical_drives_mask(),
            last_mask_check: Instant::now(),
        }
    }
    pub fn selected_usb(&self) -> Option<&UsbDriveInfo> {
        self.usb_drives
            .iter()
            .find(|d| Some(d.disk_number) == self.selected_usb_disk)
    }
    /// Updates the scanned drive list and returns `true` when the previously selected physical USB
    /// drive disappeared or changed identity (even if Windows reused the exact same `disk_number`).
    pub fn apply_usb_scan(&mut self, drives: Vec<UsbDriveInfo>) -> bool {
        self.usb_drives = drives;
        let mut changed = false;
        if let Some(sel) = self.selected_usb_disk {
            let fp = self
                .usb_drives
                .iter()
                .find(|d| d.disk_number == sel)
                .map(drive_fp);
            // Same disk_number reused by a different physical stick -> invalidate confirmation.
            if fp != self.selected_usb_fp {
                if fp.is_none() {
                    self.selected_usb_disk = None;
                }
                self.selected_usb_fp = fp;
                changed = true;
            }
        }
        if self.selected_usb_disk.is_none() {
            if let Some(f) = self.usb_drives.first() {
                (self.selected_usb_disk, self.selected_usb_fp, changed) =
                    (Some(f.disk_number), Some(drive_fp(f)), true);
            }
        }
        changed
    }
}

/// Build execution, wipe confirmation, live transfer ETA, and progress state.
#[derive(Default)]
pub struct BuildState {
    pub confirm_wipe: bool,
    pub confirm_wipe_text: String,
    pub show_advanced: bool,
    pub show_guide_preview: bool,
    pub show_xml_preview: bool,
    pub building: bool,
    pub cancel: Arc<AtomicBool>,
    pub progress: f32,
    pub stage: String,
    pub started_at: Option<Instant>,
    pub speed_estimator: TransferRateEstimator,
    pub transfer_estimate: Option<TransferEstimate>,
    /// Time left for the whole stick, not just the current step.
    pub remaining: RemainingTime,
    pub logs: Vec<String>,
    pub show_logs: bool,
    pub error: Option<String>,
    pub summary: Option<BuildSummary>,
    /// Modal shown when the user clicks the window close button while writing to USB.
    pub show_close_confirm: bool,
    /// Set once the user confirms "Cancel Build & Close"; closes cleanly after worker exit.
    pub close_after_cancel: bool,
    /// Triggers `ViewportCommand::Close` on the next `update()` tick after clean worker shutdown.
    pub pending_viewport_close: bool,
}

impl BuildState {
    pub fn reset_confirmation(&mut self) {
        self.confirm_wipe = false;
        self.confirm_wipe_text.clear();
    }
    pub fn reset_run(&mut self) {
        *self = Self {
            cancel: self.cancel.clone(),
            show_advanced: self.show_advanced,
            show_xml_preview: self.show_xml_preview,
            ..Default::default()
        };
    }
    /// Returns `"Elapsed 1m 05s"` once the build has run for at least a second.
    pub fn elapsed_label(&self) -> Option<String> {
        let s = self.started_at?.elapsed().as_secs();
        (s >= 1).then(|| format!("Elapsed {}", format_duration_compact(s)))
    }
    fn secs_running(&self) -> f64 {
        self.started_at.map_or(0.0, |t| t.elapsed().as_secs_f64())
    }
    /// Time left for the whole stick, e.g. `"About 5 min left"`.
    pub fn remaining_label(&self) -> String {
        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return "Just a moment...".into();
        }
        self.remaining.label(self.secs_running())
    }
    /// Average speed of the current step (while copying) and elapsed time.
    pub fn details_label(&self) -> String {
        [
            self.transfer_estimate.as_ref().map(format_transfer_speed),
            self.elapsed_label(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ")
    }
}

/// View toggles, forms, banners, and elevation modal state.
#[derive(Default)]
pub struct UiState {
    pub loaded_initial_profile: bool,
    pub admin_prompt_dismissed: bool,
    pub admin_relaunch_error: Option<String>,
    pub custom_form: CustomAppForm,
    pub app_search: String,
    pub installed_scan_running: bool,
    pub installed_scan_id: u64,
    pub installed_scan_msg: Option<String>,
    pub show_password: bool,
    pub show_advanced_account: bool,
    /// Name of this PC's Wi-Fi network that can go onto the stick; looked up once.
    pub wifi_name: Option<Option<String>>,
    pub bloat_mode: SimplePresetMode,
    pub privacy_mode: SimplePresetMode,
    /// The lists below "Custom Settings"; "Apply" closes them.
    pub bloat_open: bool,
    pub privacy_open: bool,
    pub status_banner: Option<(String, bool)>,
}

/// Main `eframe::App` state for the Bootstick Maker desktop wizard.
pub struct BootstickApp {
    pub catalogs: CatalogBundle,
    pub config: SetupConfig,
    /// Canonical Windows `EditionID` detected on the creator PC (e.g. `"Professional"`, `"Core"`),
    /// used to pre-select the matching ISO edition in "Bootstick for this Computer" mode.
    pub host_edition_id: Option<String>,
    pub section: NavSection,
    pub elevated: bool,
    pub media: MediaState,
    pub hw_scanning: bool,
    hw_drivers_initialized: bool,
    pub build: BuildState,
    pub ui: UiState,
    pub icon_cache: IconCache,
    tx: mpsc::Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

fn spawn_bg<F, P>(tx: mpsc::Sender<BgEvent>, work: F, on_panic: P)
where
    F: FnOnce(&mpsc::Sender<BgEvent>) -> BgEvent + Send + 'static,
    P: FnOnce() -> BgEvent + Send + 'static,
{
    std::thread::spawn(move || {
        let _ =
            tx.send(catch_unwind(AssertUnwindSafe(|| work(&tx))).unwrap_or_else(|_| on_panic()));
    });
}

impl BootstickApp {
    /// Creates the application state, recovering any crashed AutoPlay suppression or stale DISM
    /// staging directories and launching initial USB + hardware scans.
    ///
    /// When `consume_profile` is `true` and `initial_profile` points to [`HANDOVER_FILE`], it is
    /// the temporary elevation handover file written by [`Self::relaunch_as_admin`] (which may
    /// contain the account password) and is deleted immediately after reading.
    pub fn new(initial_profile: Option<PathBuf>, consume_profile: bool) -> Self {
        AutoplaySuppressor::recover_if_crashed();
        cleanup_stale_dism_staging_dirs();
        let catalogs = CatalogBundle::load().expect("Failed to load embedded catalogs");

        let is_handover = consume_profile
            && initial_profile
                .as_deref()
                .and_then(|p| p.file_name())
                .is_some_and(|n| n == HANDOVER_FILE);
        let mut warnings = catalogs.warnings.clone();
        let loaded =
            initial_profile
                .as_deref()
                .and_then(|p| match SetupConfig::load_from_file(p) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        warnings.push(format!("Failed to load profile '{}': {e}", p.display()));
                        None
                    }
                });
        let _ = std::fs::remove_file(if is_handover {
            initial_profile.unwrap_or_else(Self::handover_path)
        } else {
            Self::handover_path()
        });

        let loaded_custom = loaded.is_some();
        let mut config = loaded
            .map(|c| {
                if is_handover {
                    c
                } else {
                    c.with_local_hardware(None)
                }
            })
            .unwrap_or_else(|| {
                let mut c = SetupConfig::default_recommended(&catalogs);
                c.windows.apply_system_defaults(
                        &bootstick_core::system::detect_system_locale_defaults(),
                    );
                c
            });
        config.update_old_selection();
        prune_unknown_ids(&mut config, &catalogs);
        let (bloat_mode, privacy_mode) = if loaded_custom {
            infer_preset_modes(&config, &catalogs)
        } else {
            (SimplePresetMode::Recommended, SimplePresetMode::Recommended)
        };
        let hw_drivers_initialized = loaded_custom && !config.legacy_driver_selection;
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            catalogs,
            config,
            host_edition_id: detect_current_windows_edition_id(),
            section: NavSection::StartMedia,
            elevated: is_elevated(),
            media: MediaState::new(),
            hw_scanning: false,
            hw_drivers_initialized,
            build: BuildState::default(),
            ui: UiState {
                loaded_initial_profile: loaded_custom,
                bloat_mode,
                privacy_mode,
                status_banner: (!warnings.is_empty()).then(|| (warnings.join(" "), true)),
                ..Default::default()
            },
            icon_cache: IconCache::default(),
            tx,
            rx,
        };
        app.trigger_usb_scan();
        app.trigger_hardware_scan();
        app
    }

    pub fn set_section(&mut self, sec: NavSection) {
        if self.section == sec {
            return;
        }
        self.section = sec;
        if sec == NavSection::CreateGuide && !self.build.building {
            self.build.reset_confirmation();
            self.trigger_usb_scan();
        }
    }

    pub fn set_target_scope(&mut self, scope: TargetScope) {
        if self.config.target_scope == scope {
            return;
        }
        self.config.target_scope = scope;
        // Another PC may belong to someone else or stand somewhere else: ask before handing out
        // the Wi-Fi password.
        self.config.windows.bring_wifi = scope == TargetScope::ThisPc;
        match scope {
            TargetScope::ThisPc => {
                if self.config.windows.image_index.is_none() {
                    self.apply_default_edition_for_iso();
                }
            }
            TargetScope::AnotherPc => {
                // Do not carry THIS PC's edition onto an unknown target PC by default.
                self.config.windows.clear_edition();
                if self.section == NavSection::PcDrives {
                    self.section = NavSection::StartMedia;
                }
            }
        }
    }

    /// Pre-selects the ISO edition matching the host PC's `EditionID` when `TargetScope::ThisPc`
    /// is active (so Windows Setup skips the manual edition screen).
    pub fn apply_default_edition_for_iso(&mut self) {
        if self.config.target_scope != TargetScope::ThisPc {
            return;
        }
        if let (Some(ref h), Some(ref iso)) = (&self.host_edition_id, &self.media.iso_inspection) {
            if let Some(m) = find_edition_by_id(&iso.editions, h) {
                self.config.windows.set_edition(m.index, &m.edition_id);
            }
        }
    }

    pub fn apply_bloat_mode(&mut self, mode: SimplePresetMode) {
        let old = std::mem::replace(&mut self.ui.bloat_mode, mode);
        self.apply_section(TweakSection::Bloat, old, mode);
    }

    pub fn apply_privacy_mode(&mut self, mode: SimplePresetMode) {
        let old = std::mem::replace(&mut self.ui.privacy_mode, mode);
        self.apply_section(TweakSection::Privacy, old, mode);
    }

    /// Opening the own choice again keeps what was selected there.
    fn apply_section(&mut self, s: TweakSection, old: SimplePresetMode, new: SimplePresetMode) {
        if (old, new) != (SimplePresetMode::Custom, SimplePresetMode::Custom) {
            apply_preset(&mut self.config, &self.catalogs, s, new);
        }
    }

    pub fn trigger_usb_scan(&mut self) {
        if self.media.usb_scanning {
            return;
        }
        (self.media.usb_scanning, self.media.last_drive_mask) = (true, logical_drives_mask());
        spawn_bg(
            self.tx.clone(),
            |_| BgEvent::UsbDrives(list_usb_drives().map_err(|e| e.to_string())),
            || BgEvent::UsbDrives(Err("USB scan panicked.".into())),
        );
    }

    pub fn trigger_hardware_scan(&mut self) {
        if self.hw_scanning {
            return;
        }
        self.hw_scanning = true;
        spawn_bg(
            self.tx.clone(),
            |_| BgEvent::Hardware(Box::new(detect_hardware().map_err(|e| e.to_string()))),
            || BgEvent::Hardware(Box::new(Err("Hardware scan panicked.".into()))),
        );
    }

    pub fn trigger_installed_apps_scan(&mut self) {
        if self.ui.installed_scan_running {
            return;
        }
        self.ui.installed_scan_running = true;
        self.ui.installed_scan_id += 1;
        self.ui.installed_scan_msg = None;
        let (id, cat) = (self.ui.installed_scan_id, self.catalogs.clone());
        spawn_bg(
            self.tx.clone(),
            move |_| BgEvent::InstalledApps(id, detect_installed_catalog_apps(&cat)),
            move || BgEvent::InstalledApps(id, Vec::new()),
        );
    }

    pub fn trigger_iso_inspection(&mut self, path: PathBuf) {
        let m = &mut self.media;
        // Edition index, ei.cfg edition, generic key, and ISO languages belong to the previous ISO.
        if m.iso_path.as_deref().is_some_and(|p| p != path.as_path()) {
            self.config.windows.clear_edition();
            self.config.windows.iso_languages.clear();
        }
        m.iso_request_id += 1;
        let id = m.iso_request_id;
        (m.iso_path, m.iso_loading, m.iso_error, m.iso_inspection) =
            (Some(path.clone()), true, None, None);
        spawn_bg(
            self.tx.clone(),
            move |_| {
                BgEvent::IsoInspected(id, inspect_windows_iso(&path).map_err(|e| e.to_string()))
            },
            move || BgEvent::IsoInspected(id, Err("ISO inspection panicked.".into())),
        );
    }

    pub fn start_build(&mut self, target: BuildTarget) {
        let b = &mut self.build;
        if b.building {
            return;
        }
        b.reset_run();
        b.building = true;
        b.cancel.store(false, Ordering::Relaxed);
        (b.stage, b.started_at) = ("Starting...".into(), Some(Instant::now()));
        let (cfg, cat, cancel) = (self.config.clone(), self.catalogs.clone(), b.cancel.clone());
        spawn_bg(
            self.tx.clone(),
            move |tx| {
                BgEvent::BuildFinished(Box::new(
                    build_bootstick(&cfg, &cat, &target, &cancel, |p| {
                        let _ = tx.send(BgEvent::BuildProgress(p));
                    })
                    .map_err(|e| e.to_string()),
                ))
            },
            || {
                BgEvent::BuildFinished(Box::new(Err(
                    "Internal error: build worker panicked.".into()
                )))
            },
        );
    }

    pub fn request_cancel_build(&self) {
        self.build.cancel.store(true, Ordering::Relaxed);
    }
    pub fn select_usb_drive(&mut self, d: &UsbDriveInfo) {
        (self.media.selected_usb_disk, self.media.selected_usb_fp) =
            (Some(d.disk_number), Some(drive_fp(d)));
        self.build.reset_confirmation();
    }
    pub fn selected_usb(&self) -> Option<&UsbDriveInfo> {
        self.media.selected_usb()
    }
    pub fn preview_guide(&self) -> GeneratedGuide {
        generate_guide(&self.config, &self.catalogs)
    }

    fn poll_background(&mut self) {
        use BgEvent::*;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UsbDrives(res) => {
                    self.media.usb_scanning = false;
                    // After a failed scan the old list may be wrong, so nothing stays selected.
                    let (drives, error) = match res {
                        Ok(d) => (d, None),
                        Err(e) => (Vec::new(), Some(e)),
                    };
                    self.media.usb_error = error;
                    if self.media.apply_usb_scan(drives) {
                        self.build.reset_confirmation();
                    }
                    if !self.media.usb_drives.is_empty() && self.config.hardware_profile.is_none() {
                        self.trigger_hardware_scan();
                    }
                }
                Hardware(res) => {
                    self.hw_scanning = false;
                    if let Ok(hw) = *res {
                        if !self.hw_drivers_initialized {
                            self.config.selected_driver_ids = default_driver_ids(
                                &hw,
                                self.config.driver_export,
                                self.config.legacy_driver_selection,
                            );
                            self.config.legacy_driver_selection = false;
                            self.hw_drivers_initialized = true;
                            // Secure Boot switched off is common and harmless for installing
                            // Windows 11; skip Setup's check as a quiet safety net.
                            if hw.win11_compatibility.secure_boot_enabled == Some(false) {
                                self.config.windows.bypass_secure_boot_check = true;
                            }
                        }
                        self.config.disk_install_plan =
                            reconcile_disk_install_plan(&self.config.disk_install_plan, &hw);
                        self.config.hardware_profile = Some(hw);
                        prune_unknown_ids(&mut self.config, &self.catalogs);
                    }
                }
                InstalledApps(id, _) if id != self.ui.installed_scan_id => {
                    self.ui.installed_scan_running = false
                }
                InstalledApps(_, found) => {
                    self.ui.installed_scan_running = false;
                    let n = found.len();
                    self.config.selected_software_ids.extend(found);
                    self.ui.installed_scan_msg = Some(if n == 0 {
                        "No matching apps found on this PC.".into()
                    } else {
                        format!("Found and selected {n} of your apps.")
                    });
                }
                IsoInspected(id, _) if id != self.media.iso_request_id => {}
                IsoInspected(_, res) => {
                    self.media.iso_loading = false;
                    match res {
                        Ok(info) => {
                            self.config
                                .windows
                                .sync_ui_language_with_iso(&info.available_languages);
                            reconcile_profile_edition_with_iso(
                                &mut self.config.windows,
                                &info.editions,
                            );
                            self.media.iso_inspection = Some(info);
                            if self.config.windows.image_index.is_none() {
                                self.apply_default_edition_for_iso();
                            }
                        }
                        Err(e) => {
                            (
                                self.media.iso_error,
                                self.media.iso_inspection,
                                self.media.iso_path,
                            ) = (Some(e), None, None);
                        }
                    }
                }
                BuildProgress(p) => {
                    let b = &mut self.build;
                    (b.progress, b.stage) = (p.fraction, p.stage);
                    let now = b.secs_running();
                    b.remaining.update(now, p.fraction);
                    if !p.log_line.is_empty() {
                        b.logs.push(p.log_line);
                    }
                    if let Some(tp) = p.transfer {
                        b.transfer_estimate = b.speed_estimator.update(now, tp);
                    } else {
                        b.speed_estimator.reset();
                        b.transfer_estimate = None;
                    }
                }
                BuildFinished(res) => {
                    let b = &mut self.build;
                    (b.building, b.show_close_confirm, b.transfer_estimate) = (false, false, None);
                    // Show the result, also when the guide was open in the meantime.
                    b.show_guide_preview = false;
                    if std::mem::take(&mut b.close_after_cancel) {
                        b.pending_viewport_close = true;
                    }
                    match *res {
                        Ok(s) => {
                            let usb = !s.is_dry_run;
                            (b.progress, b.stage, b.summary) = (1.0, "Done!".into(), Some(s));
                            if usb {
                                b.reset_confirmation();
                                self.trigger_usb_scan();
                            }
                        }
                        Err(e) => {
                            (b.error, b.show_logs) = (Some(e), true);
                        }
                    }
                }
            }
        }
        // Silent Win32 bitmask check (~1 microsecond): detect live USB plug/unplug automatically.
        if !self.build.building
            && !self.media.usb_scanning
            && self.media.last_mask_check.elapsed() >= Duration::from_millis(800)
        {
            self.media.last_mask_check = Instant::now();
            let mask = logical_drives_mask();
            if mask != self.media.last_drive_mask {
                self.media.last_drive_mask = mask;
                self.trigger_usb_scan();
            }
        }
    }

    pub fn save_profile_dialog(&mut self) {
        let Some(p) = rfd::FileDialog::new()
            .set_title("Save Bootstick Profile")
            .add_filter("Bootstick Profile", &["json"])
            .set_file_name("my-bootstick-profile.json")
            .save_file()
        else {
            return;
        };
        self.ui.status_banner = Some(match self.config.save_redacted_to_file(&p) {
            Ok(_) => ("Profile saved (without your password).".into(), false),
            Err(e) => (format!("Failed to save profile: {e}"), true),
        });
    }

    pub fn load_profile_dialog(&mut self) {
        let Some(p) = rfd::FileDialog::new()
            .set_title("Load Bootstick Profile")
            .add_filter("Bootstick Profile", &["json"])
            .pick_file()
        else {
            return;
        };
        match SetupConfig::load_from_file(&p) {
            Ok(raw) => {
                let mut cfg = raw.with_local_hardware(self.config.hardware_profile.take());
                if let Some(ref iso) = self.media.iso_inspection {
                    cfg.windows
                        .sync_ui_language_with_iso(&iso.available_languages);
                    reconcile_profile_edition_with_iso(&mut cfg.windows, &iso.editions);
                }
                self.hw_drivers_initialized = !cfg.legacy_driver_selection;
                if cfg.legacy_driver_selection {
                    if let Some(ref hw) = cfg.hardware_profile {
                        cfg.selected_driver_ids = default_driver_ids(hw, cfg.driver_export, true);
                        cfg.legacy_driver_selection = false;
                        self.hw_drivers_initialized = true;
                    }
                }
                cfg.update_old_selection();
                prune_unknown_ids(&mut cfg, &self.catalogs);
                let needs_scan = cfg.hardware_profile.is_none();
                let u = &mut self.ui;
                (u.bloat_mode, u.privacy_mode) = infer_preset_modes(&cfg, &self.catalogs);
                u.installed_scan_id += 1;
                u.installed_scan_msg = None;
                self.build.reset_run();
                self.config = cfg;
                if self.config.target_scope == TargetScope::AnotherPc
                    && self.section == NavSection::PcDrives
                {
                    self.section = NavSection::StartMedia;
                }
                if needs_scan {
                    self.trigger_hardware_scan();
                }
                self.ui.status_banner = Some(("Profile loaded.".into(), false));
            }
            Err(e) => self.ui.status_banner = Some((format!("Failed to load profile: {e}"), true)),
        }
    }

    fn handover_path() -> PathBuf {
        std::env::temp_dir().join(HANDOVER_FILE)
    }
    fn set_admin_err(&mut self, msg: String) {
        self.ui.admin_relaunch_error = Some(msg.clone());
        self.ui.status_banner = Some((msg, true));
    }

    pub fn relaunch_as_admin(&mut self, ctx: &egui::Context) {
        let skip = !self.ui.admin_prompt_dismissed
            && self.section == NavSection::StartMedia
            && !self.ui.loaded_initial_profile
            && self.media.iso_path.is_none();
        let mut handover = None;
        let args = if skip {
            Vec::new()
        } else {
            let tmp = Self::handover_path();
            if let Err(e) = self.config.save_to_file(&tmp) {
                let _ = std::fs::remove_file(&tmp);
                self.set_admin_err(format!("Could not hand over your settings to the Administrator window ({e}). Restart as Administrator was cancelled."));
                return;
            }
            handover = Some(tmp.clone());
            vec![
                "--profile".into(),
                tmp.to_string_lossy().into_owned(),
                "--consume-profile".into(),
            ]
        };
        match relaunch_elevated(&args) {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                if let Some(ref p) = handover {
                    let _ = std::fs::remove_file(p);
                }
                self.set_admin_err(e.to_string());
            }
        }
    }

    fn render_close_modal(&mut self, ctx: &egui::Context) {
        render_modal(ctx, "close_build", |ui| {
            ui.label(rtb("Your stick is not finished", 16.5, WARNING));
            ui.add_space(10.0);
            if self.build.close_after_cancel {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(rt("Stopping and cleaning up...", 13.0, rgb(206, 214, 228)));
                });
            } else {
                ui.label(rt(
                    "If you close now, the stick won't work.",
                    13.0,
                    rgb(206, 214, 228),
                ));
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(12.0);
                theme::right_aligned(ui, |ui| {
                    if widgets::primary_button(ui, "Keep Going", true).clicked() {
                        self.build.show_close_confirm = false;
                    }
                    ui.add_space(8.0);
                    if widgets::secondary_button(ui, "Stop and Close", true).clicked() {
                        self.build.close_after_cancel = true;
                        self.request_cancel_build();
                    }
                });
            }
        });
    }

    fn render_admin_modal(&mut self, ctx: &egui::Context) {
        render_modal(ctx, "admin_required", |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                widgets::paint_admin_shield_icon(ui.painter(), r);
                ui.add_space(6.0);
                ui.label(rtb("Admin rights needed", 16.5, TEXT_PRIMARY));
            });
            ui.add_space(10.0);
            ui.label(rt(
                "Bootstick Maker needs them to create your USB stick and copy your drivers.",
                13.0,
                rgb(206, 214, 228),
            ));
            ui.add_space(6.0);
            theme::muted(ui, "Nothing is changed until you click Create Bootstick.");
            if let Some(err) = self.ui.admin_relaunch_error.clone() {
                ui.add_space(10.0);
                widgets::accent_strip(ui, rgb(44, 24, 28), rgb(84, 44, 50), DANGER, |ui| {
                    theme::small(ui, err, rgb(248, 206, 206))
                });
            }
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(12.0);
            let id = ui.make_persistent_id("admin_modal_btn_row_w");
            let prev_w = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(360.0);
            let w = ui
                .horizontal(|ui| {
                    ui.add_space(((ui.available_width() - prev_w) * 0.5).max(0.0));
                    let x0 = ui.cursor().left();
                    if widgets::secondary_button(ui, "Not Now", true).clicked() {
                        self.ui.admin_prompt_dismissed = true;
                    }
                    ui.add_space(10.0);
                    if widgets::primary_button(ui, "Restart as Admin", true).clicked() {
                        self.ui.admin_relaunch_error = None;
                        self.relaunch_as_admin(ctx);
                    }
                    ui.cursor().left() - x0
                })
                .inner;
            ui.ctx().data_mut(|d| d.insert_temp(id, w));
        });
    }

    /// Concise live status line displayed beneath each navigation tab in the sidebar.
    fn nav_subtitle(&self, sec: NavSection) -> String {
        use NavSection::*;
        match sec {
            StartMedia => match (
                self.media.iso_inspection.is_some(),
                self.selected_usb()
                    .map(|d| format!("{:.0} GB USB", d.size_gb())),
            ) {
                (true, Some(u)) => format!("ISO ready · {u}"),
                (true, None) => "ISO ready · No USB".into(),
                (false, Some(u)) => format!("No ISO · {u}"),
                (false, None) => "Pick ISO & USB".into(),
            },
            PcDrives => {
                let d = self.config.hardware_profile.as_ref().map(|h| {
                    format!(
                        "{}/{} drivers",
                        self.config.selected_driver_ids.len(),
                        h.recommended_drivers.len()
                    )
                });
                let t = self
                    .config
                    .target_install_drive()
                    .map(|x| format!("~{} GB", x.size_gb));
                match (t, d) {
                    (Some(t), Some(d)) => format!("{t} · {d}"),
                    (None, Some(d)) => format!("Pick drive · {d}"),
                    (Some(t), None) => t,
                    (None, None) if self.hw_scanning => "Scanning...".into(),
                    _ => "Not scanned".into(),
                }
            }
            Apps => match self.config.selected_app_count() {
                0 => "None selected".into(),
                n => format!("{n} selected"),
            },
            AccountRegion => match &self.config.windows.account_mode {
                AccountMode::LocalAccount { username, .. } => format!("Local '{username}'"),
                AccountMode::MicrosoftAccount => "Microsoft Account".into(),
            },
            PrivacyTweaks => format!(
                "{} removed · {} settings",
                self.config.remove_bloatware_ids.len(),
                self.config.enabled_tweak_ids.len()
            ),
            CreateGuide => {
                if self.build.building {
                    format!("Creating {:.0}%", self.build.progress * 100.0)
                } else if self.build.summary.is_some() {
                    "Ready".into()
                } else {
                    "Last step".into()
                }
            }
        }
    }

    fn render_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav_sidebar")
            .resizable(false)
            .exact_width(220.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_SIDEBAR)
                    .stroke(stroke(1.0, CARD_BORDER))
                    .inner_margin(egui::Margin {
                        left: 12.0,
                        right: 12.0,
                        top: 16.0,
                        bottom: 14.0,
                    }),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    widgets::paint_usb_icon(ui.painter(), r, true);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(rtb("Bootstick Maker", 15.5, TEXT_PRIMARY));
                        ui.label(rt(
                            format!("Windows 11 · v{}", env!("CARGO_PKG_VERSION")),
                            11.0,
                            TEXT_MUTED,
                        ));
                    });
                });
                ui.add_space(16.0);
                for &sec in NavSection::visible_for(self.config.target_scope) {
                    let (active, (title, icon)) = (self.section == sec, sec.meta());
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(ui.available_width(), 46.0),
                        if self.build.building {
                            Sense::hover()
                        } else {
                            Sense::click()
                        },
                    );
                    if !self.build.building && resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let p = ui.painter();
                    if active {
                        p.rect_filled(rect, rnd(6.0), rgb(29, 39, 56));
                        p.rect_filled(
                            Rect::from_min_max(
                                pos2(rect.left() + 1.0, rect.top() + 8.0),
                                pos2(rect.left() + 4.0, rect.bottom() - 8.0),
                            ),
                            rnd(1.5),
                            ACCENT,
                        );
                    } else if !self.build.building && resp.hovered() {
                        p.rect_filled(rect, rnd(6.0), CARD_BG_HOVER);
                    }
                    widgets::paint_nav_icon(
                        p,
                        Rect::from_center_size(
                            pos2(rect.left() + 22.0, rect.center().y),
                            Vec2::splat(16.0),
                        ),
                        icon,
                        active,
                    );
                    let tc = if active { Color32::WHITE } else { TEXT_PRIMARY };
                    let (tg, sg) = (
                        p.layout_no_wrap(title.into(), FontId::proportional(13.0), tc),
                        p.layout_no_wrap(
                            self.nav_subtitle(sec),
                            FontId::proportional(11.0),
                            TEXT_MUTED,
                        ),
                    );
                    let ty = rect.center().y - (tg.size().y + sg.size().y + 1.0) * 0.5;
                    p.galley(pos2(rect.left() + 40.0, ty), tg, tc);
                    p.galley(pos2(rect.left() + 40.0, ty + 16.0), sg, TEXT_MUTED);
                    if !self.build.building && resp.clicked() {
                        self.set_section(sec);
                    }
                    ui.add_space(3.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if self.elevated {
                        ui.horizontal(|ui| {
                            let (d, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(d.center(), 3.8, SUCCESS);
                            ui.label(rt("Admin", 11.5, TEXT_MUTED));
                        });
                    } else {
                        let btn = egui::Button::new(rtb("Restart as Admin", 12.0, WARNING))
                            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 22))
                            .stroke(stroke(1.0, WARNING))
                            .rounding(rnd(6.0))
                            .min_size(vec2(ui.available_width(), 30.0));
                        if ui
                            .add_enabled(!self.build.building, btn)
                            .on_hover_text("Needed to create the stick.")
                            .clicked()
                        {
                            self.relaunch_as_admin(ctx);
                        }
                    }
                    ui.add_enabled_ui(!self.build.building, |ui| {
                        ui.menu_button(rt("Profiles", 12.5, TEXT_PRIMARY), |ui| {
                            if ui.button("Load Profile...").clicked() {
                                self.load_profile_dialog();
                                ui.close_menu();
                            }
                            if ui.button("Save Profile...").clicked() {
                                self.save_profile_dialog();
                                ui.close_menu();
                            }
                        });
                    });
                    ui.separator();
                });
            });
    }
}

impl eframe::App for BootstickApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background();
        if std::mem::take(&mut self.build.pending_viewport_close) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.build.building {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.build.show_close_confirm = true;
        }
        let busy = self.build.building
            || self.media.usb_scanning
            || self.hw_scanning
            || self.media.iso_loading
            || self.ui.installed_scan_running;
        ctx.request_repaint_after(Duration::from_millis(if busy { 120 } else { 800 }));
        self.render_sidebar(ctx);

        egui::TopBottomPanel::bottom("footer_panel")
            .frame(theme::box_frame(BG_SURFACE, CARD_BORDER, 0.0, 24.0, 10.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let status = if self.build.building {
                        format!(
                            "{:.0}%  ·  {}",
                            self.build.progress * 100.0,
                            self.build.remaining_label()
                        )
                    } else if self.section == NavSection::CreateGuide
                        && self.build.summary.is_some()
                    {
                        "Your stick is ready".into()
                    } else {
                        format!(
                            "Step {} of {}",
                            self.section.index_for(self.config.target_scope) + 1,
                            NavSection::visible_for(self.config.target_scope).len()
                        )
                    };
                    ui.label(rt(status, 12.5, TEXT_MUTED));
                    theme::right_aligned(ui, |ui| {
                        if let Some(next) = self.section.step(self.config.target_scope, 1) {
                            if widgets::primary_button(ui, "Next", !self.build.building).clicked() {
                                self.set_section(next);
                            }
                        }
                        if let Some(prev) = self.section.step(self.config.target_scope, -1) {
                            ui.add_space(6.0);
                            if widgets::secondary_button(ui, "Back", !self.build.building).clicked()
                            {
                                self.set_section(prev);
                            }
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(28.0, 20.0)),
            )
            .show(ctx, |ui| {
                use NavSection::*;
                if let Some((msg, is_err)) = self.ui.status_banner.clone() {
                    if theme::dismissible_banner(
                        ui,
                        &msg,
                        if is_err { Tone::Danger } else { Tone::Success },
                    ) {
                        self.ui.status_banner = None;
                    }
                    ui.add_space(10.0);
                }
                egui::ScrollArea::vertical()
                    .id_salt(("nav_scroll", self.section))
                    .show(ui, |ui| match self.section {
                        StartMedia => views::step1_start::render(self, ui),
                        PcDrives => views::step2_pc_drives::render(self, ui),
                        Apps => views::step2_software::render_apps(self, ui),
                        AccountRegion => views::step3_account::render(self, ui),
                        PrivacyTweaks => views::step4_tuning::render(self, ui),
                        CreateGuide => views::step5_create::render(self, ui, ctx),
                    });
            });

        if self.build.show_close_confirm && self.build.building {
            self.render_close_modal(ctx);
        } else if !self.elevated && !self.ui.admin_prompt_dismissed {
            self.render_admin_modal(ctx);
        }
    }
}

fn render_modal(ctx: &egui::Context, id: &str, body: impl FnOnce(&mut egui::Ui)) {
    let s = ctx.screen_rect();
    // One layer below the dialog: a click raises an area above others of the same order, so the
    // backdrop would otherwise cover the dialog and block it.
    egui::Area::new(egui::Id::new((id, "bg")))
        .order(egui::Order::Middle)
        .fixed_pos(s.min)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(s.size(), Sense::click());
            ui.painter().rect_filled(
                r,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(10, 13, 19, 185),
            );
        });
    egui::Area::new(egui::Id::new((id, "dlg")))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            theme::box_frame(rgb(31, 37, 48), rgb(62, 74, 96), 8.0, 24.0, 20.0)
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 8.0),
                    blur: 24.0,
                    spread: 2.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                })
                .show(ui, |ui| {
                    ui.set_max_width(450.0);
                    ui.set_min_width(430.0);
                    body(ui);
                });
        });
}

fn rec_bloat_ids(c: &CatalogBundle) -> BTreeSet<String> {
    c.bloatware
        .iter()
        .filter(|b| b.default_remove)
        .map(|b| b.id.clone())
        .collect()
}

/// Ids of all settings in `section` that are recommended or (`enabled`) switched on.
fn section_ids(
    c: &CatalogBundle,
    section: TweakSection,
    enabled: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    c.tweaks
        .iter()
        .filter(|t| t.section() == section)
        .filter(|t| match enabled {
            Some(ids) => ids.contains(&t.id),
            None => t.has_preset(TweakPreset::Recommended),
        })
        .map(|t| t.id.clone())
        .collect()
}

/// Sets everything in one section; the other sections stay as they are. The own choice
/// (`Custom`) starts with nothing selected.
fn apply_preset(
    cfg: &mut SetupConfig,
    cat: &CatalogBundle,
    section: TweakSection,
    mode: SimplePresetMode,
) {
    let rec = mode == SimplePresetMode::Recommended;
    for t in cat.tweaks.iter().filter(|t| t.section() == section) {
        let on = rec && t.has_preset(TweakPreset::Recommended);
        crate::views::toggle_id(&mut cfg.enabled_tweak_ids, &t.id, on);
    }
    if section == TweakSection::Bloat {
        cfg.remove_bloatware_ids = if rec {
            rec_bloat_ids(cat)
        } else {
            BTreeSet::new()
        };
    }
}

fn infer_preset_modes(
    cfg: &SetupConfig,
    cat: &CatalogBundle,
) -> (SimplePresetMode, SimplePresetMode) {
    use SimplePresetMode::*;
    let on = |s| section_ids(cat, s, Some(&cfg.enabled_tweak_ids));
    let rec = |s| section_ids(cat, s, Option::None);
    let (bloat, privacy) = (on(TweakSection::Bloat), on(TweakSection::Privacy));
    (
        if cfg.remove_bloatware_ids.is_empty() && bloat.is_empty() {
            None
        } else if cfg.remove_bloatware_ids == rec_bloat_ids(cat)
            && bloat == rec(TweakSection::Bloat)
        {
            Recommended
        } else {
            Custom
        },
        if privacy.is_empty() {
            None
        } else if privacy == rec(TweakSection::Privacy) {
            Recommended
        } else {
            Custom
        },
    )
}

/// Removes stale software, bloatware, tweak, and driver IDs that no longer exist in the current
/// catalogs or detected hardware profile.
fn prune_unknown_ids(cfg: &mut SetupConfig, cat: &CatalogBundle) {
    cfg.selected_software_ids
        .retain(|id| cat.software.iter().any(|s| &s.id == id));
    cfg.remove_bloatware_ids
        .retain(|id| cat.bloatware.iter().any(|b| &b.id == id));
    cfg.enabled_tweak_ids
        .retain(|id| cat.tweaks.iter().any(|t| &t.id == id));
    if let Some(ref hw) = cfg.hardware_profile {
        cfg.selected_driver_ids
            .retain(|id| hw.recommended_drivers.iter().any(|d| &d.id == id));
    }
}

/// Reconciles an existing disk install plan with freshly detected hardware, preserving user
/// selections by matching `(model, size_gb)` and ensuring at most one disk is marked
/// `InstallWindows`.
fn reconcile_disk_install_plan(
    existing: &[DiskInstallPlanEntry],
    hw: &HardwareProfile,
) -> Vec<DiskInstallPlanEntry> {
    let mut plan = SetupConfig::default_disk_install_plan(hw);
    if existing.is_empty() {
        return plan;
    }
    let (mut used, mut has_win) = (vec![false; existing.len()], false);
    for e in &mut plan {
        if let Some((i, p)) = existing
            .iter()
            .enumerate()
            .find(|(i, x)| !used[*i] && x.model == e.model && x.size_gb == e.size_gb)
        {
            used[i] = true;
            has_win |= p.action == DiskGuideAction::InstallWindows;
            e.action = p.action;
        }
    }
    if has_win {
        let mut kept = false;
        for e in &mut plan {
            if e.action == DiskGuideAction::InstallWindows {
                if kept {
                    e.action = DiskGuideAction::KeepUntouched;
                } else {
                    kept = true;
                }
            }
        }
    }
    plan
}

/// Computes the initial `selected_driver_ids` from detected hardware (for fresh runs or legacy v1
/// profiles that stored `DriverExportMode` instead of per-driver IDs).
fn default_driver_ids(
    hw: &HardwareProfile,
    mode: DriverExportMode,
    legacy: bool,
) -> BTreeSet<String> {
    if !legacy {
        return hw
            .recommended_drivers
            .iter()
            .filter(|d| d.default_selected)
            .map(|d| d.id.clone())
            .collect();
    }
    match mode {
        DriverExportMode::None => BTreeSet::new(),
        DriverExportMode::NetworkAndStorage => hw
            .recommended_drivers
            .iter()
            .filter(|d| {
                matches!(
                    d.category,
                    DriverCategory::Network | DriverCategory::Storage
                )
            })
            .map(|d| d.id.clone())
            .collect(),
        DriverExportMode::AllThirdParty => hw
            .recommended_drivers
            .iter()
            .map(|d| d.id.clone())
            .collect(),
    }
}

/// Reconciles a loaded profile's edition selection against the currently inspected ISO so a stale
/// `image_index` from a different ISO can never silently install the wrong Windows 11 edition.
fn reconcile_profile_edition_with_iso(w: &mut WindowsSettings, eds: &[IsoEdition]) {
    if let Some(ed) = (!eds.is_empty())
        .then(|| {
            w.edition_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .flatten()
    {
        if let Some(m) = find_edition_by_id(eds, ed) {
            w.set_edition(m.index, &m.edition_id);
        } else {
            w.clear_edition();
        }
    } else if eds.is_empty() || w.image_index.is_some() {
        w.clear_edition();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_usb(disk_number: u32, serial: &str) -> UsbDriveInfo {
        UsbDriveInfo {
            disk_number,
            friendly_name: "Wilk USB DISK 3.0".into(),
            serial_number: serial.into(),
            unique_id: format!("uid-{serial}"),
            size_bytes: 62_000_000_000,
            drive_letters: vec!["D:".into()],
            bus_type: "USB".into(),
            media_type: "Removable".into(),
            is_system_or_boot: false,
            is_removable: true,
        }
    }

    #[test]
    fn usb_swap_reusing_same_disk_number_invalidates_confirmation() {
        let mut m = MediaState::new();
        let (a, b) = (sample_usb(2, "SN-AAA"), sample_usb(2, "SN-BBB"));
        assert!(m.apply_usb_scan(vec![a.clone()]));
        // Same physical stick on rescan -> confirmation stays valid
        assert!(!m.apply_usb_scan(vec![a]));
        // A failed scan clears the list -> nothing stays selected, confirmation reset
        assert!(m.apply_usb_scan(Vec::new()));
        assert!(m.selected_usb().is_none());
        assert!(m.apply_usb_scan(vec![sample_usb(2, "SN-AAA")]));
        // Even an identical-model stick with a different serial on the same disk_number -> reset
        assert!(m.apply_usb_scan(vec![b]));
        assert_eq!(
            m.selected_usb_fp.as_ref().map(|i| i.2.as_str()),
            Some("SN-BBB")
        );
    }

    #[test]
    fn reconcile_profile_edition_remaps_or_clears_stale_image_index() {
        let ed = |index, name: &str, edition_id: &str| {
            let mut e = IsoEdition::default();
            e.index = index;
            e.name = name.into();
            e.edition_id = edition_id.into();
            e
        };
        let eds = vec![
            ed(1, "Windows 11 Home", "Core"),
            ed(4, "Windows 11 Pro", "Professional"),
        ];

        // Profile had Pro at index 6 from another ISO -> remaps cleanly to index 4
        let mut w = WindowsSettings {
            image_index: Some(6),
            edition_id: Some("Professional".into()),
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w, &eds);
        assert_eq!(
            (w.image_index, w.edition_id.as_deref()),
            (Some(4), Some("Professional"))
        );

        // Profile had an unknown edition -> cleared to Automatic
        let mut w2 = WindowsSettings {
            image_index: Some(9),
            edition_id: Some("Enterprise".into()),
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w2, &eds);
        assert_eq!((w2.image_index, w2.edition_id), (None, None));

        // Profile had a bare index without edition_id -> cleared to Automatic
        let mut w3 = WindowsSettings {
            image_index: Some(3),
            edition_id: None,
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w3, &eds);
        assert_eq!(w3.image_index, None);

        // Empty edition list from ISO -> clears edition selection
        let mut w4 = WindowsSettings {
            image_index: Some(4),
            edition_id: Some("Professional".into()),
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w4, &[]);
        assert_eq!((w4.image_index, w4.edition_id), (None, None));
    }

    #[test]
    fn infer_preset_modes_matches_recommended_default() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        assert_eq!(
            infer_preset_modes(&cfg, &cat),
            (SimplePresetMode::Recommended, SimplePresetMode::Recommended)
        );
    }

    #[test]
    fn presets_only_touch_their_own_section() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.enabled_tweak_ids.remove("no-start-settings-ads");
        assert_eq!(
            infer_preset_modes(&cfg, &cat),
            (SimplePresetMode::Custom, SimplePresetMode::Recommended)
        );
        cfg.enabled_tweak_ids.remove("dark-mode");
        cfg.enabled_tweak_ids.remove("no-cloud-search");
        assert_eq!(
            infer_preset_modes(&cfg, &cat),
            (SimplePresetMode::Custom, SimplePresetMode::Custom)
        );
    }

    #[test]
    fn custom_settings_start_empty() {
        let cat = CatalogBundle::load().unwrap();
        let rec = SetupConfig::default_recommended(&cat);
        let mut cfg = rec.clone();
        apply_preset(
            &mut cfg,
            &cat,
            TweakSection::Bloat,
            SimplePresetMode::Custom,
        );
        assert!(cfg.remove_bloatware_ids.is_empty());
        let on = |c: &SetupConfig, s| section_ids(&cat, s, Some(&c.enabled_tweak_ids));
        assert!(on(&cfg, TweakSection::Bloat).is_empty());
        for s in [TweakSection::Privacy, TweakSection::Extras] {
            assert_eq!(on(&cfg, s), on(&rec, s));
        }
        apply_preset(
            &mut cfg,
            &cat,
            TweakSection::Privacy,
            SimplePresetMode::Custom,
        );
        assert!(on(&cfg, TweakSection::Privacy).is_empty());

        for s in [TweakSection::Bloat, TweakSection::Privacy] {
            apply_preset(&mut cfg, &cat, s, SimplePresetMode::Recommended);
        }
        assert_eq!(cfg.enabled_tweak_ids, rec.enabled_tweak_ids);
        assert_eq!(cfg.remove_bloatware_ids, rec.remove_bloatware_ids);
    }

    #[test]
    fn classic_menu_and_no_mouse_acceleration_are_on_by_default() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        for id in ["classic-context-menu", "disable-mouse-accel"] {
            assert!(cfg.enabled_tweak_ids.contains(id), "{id}");
        }
    }

    #[test]
    fn field_errors_point_to_the_wrong_box() {
        use crate::views::field_error;
        let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
        cfg.windows.computer_name = "MY-PC".into();
        assert_eq!(field_error(&cfg, "computer_name"), None);
        cfg.windows.computer_name = "Test Test".into();
        assert!(field_error(&cfg, "computer_name").is_some());
        assert_eq!(field_error(&cfg, "username"), None);
    }

    #[test]
    fn prune_unknown_ids_removes_stale_catalog_entries() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.selected_software_ids.insert("unknown-app".into());
        cfg.remove_bloatware_ids.insert("unknown-bloat".into());
        cfg.enabled_tweak_ids.insert("unknown-tweak".into());
        prune_unknown_ids(&mut cfg, &cat);
        assert!(!cfg.selected_software_ids.contains("unknown-app"));
        assert!(!cfg.remove_bloatware_ids.contains("unknown-bloat"));
        assert!(!cfg.enabled_tweak_ids.contains("unknown-tweak"));
    }
}
