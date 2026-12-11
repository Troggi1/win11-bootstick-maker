use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Stroke, Vec2};

use bootstick_core::catalog::{detect_installed_catalog_apps, CatalogBundle};
use bootstick_core::guide::{generate_guide, GeneratedGuide};
use bootstick_core::hardware::detect_hardware;
use bootstick_core::model::config::{
    DiskGuideAction, DriverExportMode, SetupConfig, TargetScope,
};
use bootstick_core::model::hardware::{DriverCategory, HardwareProfile};
use bootstick_core::model::tweaks::TweakPreset;
use bootstick_core::model::windows::{generic_key_for_edition_id, AccountMode, WindowsSettings};
use bootstick_core::system::{
    detect_current_windows_edition_id, is_elevated, logical_drives_mask, relaunch_elevated,
};
use bootstick_core::usb::silent::AutoplaySuppressor;
use bootstick_core::usb::{
    build_bootstick, cleanup_stale_dism_staging_dirs, find_edition_by_id,
    format_duration_compact, format_transfer_estimate, inspect_windows_iso, list_usb_drives,
    BuildProgress, BuildSummary, BuildTarget, IsoEdition, IsoInspection, TransferEstimate,
    TransferRateEstimator, UsbDriveInfo,
};

use crate::icons::IconCache;
use crate::theme::{
    self, ACCENT, BG_SIDEBAR, BG_SURFACE, CARD_BG_HOVER, CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED,
    TEXT_PRIMARY, WARNING,
};
use crate::views;
use crate::widgets::{self, NavIconKind};

/// File name of the temporary profile handed to the elevated instance by `relaunch_as_admin`.
const ELEVATION_HANDOVER_FILE: &str = "bootstick_elevate_session.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    StartMedia,
    PcDrives,
    Drivers,
    Apps,
    AccountRegion,
    PrivacyTweaks,
    CreateGuide,
}

impl NavSection {
    pub const ALL_THIS_PC: [NavSection; 7] = [
        NavSection::StartMedia,
        NavSection::PcDrives,
        NavSection::Drivers,
        NavSection::Apps,
        NavSection::AccountRegion,
        NavSection::PrivacyTweaks,
        NavSection::CreateGuide,
    ];

    pub const ALL_ANOTHER_PC: [NavSection; 5] = [
        NavSection::StartMedia,
        NavSection::Apps,
        NavSection::AccountRegion,
        NavSection::PrivacyTweaks,
        NavSection::CreateGuide,
    ];

    pub fn visible_for(scope: TargetScope) -> &'static [NavSection] {
        match scope {
            TargetScope::ThisPc => &Self::ALL_THIS_PC,
            TargetScope::AnotherPc => &Self::ALL_ANOTHER_PC,
        }
    }

    pub fn index_for(self, scope: TargetScope) -> usize {
        Self::visible_for(scope)
            .iter()
            .position(|&s| s == self)
            .unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            NavSection::StartMedia => "Start & Media",
            NavSection::PcDrives => "PC & Drives",
            NavSection::Drivers => "Drivers",
            NavSection::Apps => "Apps",
            NavSection::AccountRegion => "Account & Region",
            NavSection::PrivacyTweaks => "Privacy & Tweaks",
            NavSection::CreateGuide => "Create & Guide",
        }
    }

    pub fn icon(self) -> NavIconKind {
        match self {
            NavSection::StartMedia => NavIconKind::StartMedia,
            NavSection::PcDrives => NavIconKind::PcDrives,
            NavSection::Drivers => NavIconKind::Drivers,
            NavSection::Apps => NavIconKind::Apps,
            NavSection::AccountRegion => NavIconKind::Account,
            NavSection::PrivacyTweaks => NavIconKind::Privacy,
            NavSection::CreateGuide => NavIconKind::Create,
        }
    }

    pub fn prev_for(self, scope: TargetScope) -> Option<NavSection> {
        let list = Self::visible_for(scope);
        let i = list.iter().position(|&s| s == self)?;
        if i > 0 { Some(list[i - 1]) } else { None }
    }

    pub fn next_for(self, scope: TargetScope) -> Option<NavSection> {
        let list = Self::visible_for(scope);
        let i = list.iter().position(|&s| s == self)?;
        if i + 1 < list.len() {
            Some(list[i + 1])
        } else {
            None
        }
    }
}

/// Simple 3-level choice for everyday users on Bloatware & Privacy/System tuning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimplePresetMode {
    None,
    Recommended,
    Custom,
}

pub enum BgEvent {
    UsbDrives(Result<Vec<UsbDriveInfo>, String>),
    Hardware(Box<Result<HardwareProfile, String>>),
    InstalledApps(Vec<String>),
    /// Carries the request generation so a slower, outdated inspection cannot win.
    IsoInspected(u64, Result<IsoInspection, String>),
    BuildProgress(BuildProgress),
    BuildFinished(Box<Result<BuildSummary, String>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomAppTab {
    Winget,
    LocalFile,
    DirectUrl,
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
/// Windows `disk_number` ALWAYS invalidates the wipe confirmation (even for identical models!).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDriveIdentity {
    pub disk_number: u32,
    pub friendly_name: String,
    pub serial_number: String,
    pub unique_id: String,
    pub size_bytes: u64,
}

impl UsbDriveIdentity {
    pub fn from_drive(d: &UsbDriveInfo) -> Self {
        Self {
            disk_number: d.disk_number,
            friendly_name: d.friendly_name.clone(),
            serial_number: d.serial_number.clone(),
            unique_id: d.unique_id.clone(),
            size_bytes: d.size_bytes,
        }
    }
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
    pub selected_usb_identity: Option<UsbDriveIdentity>,
    pub usb_scanning: bool,
    pub last_drive_mask: u32,
    pub last_mask_check: Instant,
    pub known_usb_count: usize,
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
            selected_usb_identity: None,
            usb_scanning: false,
            last_drive_mask: logical_drives_mask(),
            last_mask_check: Instant::now(),
            known_usb_count: 0,
        }
    }

    pub fn selected_usb(&self) -> Option<&UsbDriveInfo> {
        let num = self.selected_usb_disk?;
        self.usb_drives.iter().find(|d| d.disk_number == num)
    }

    /// Updates the scanned drive list and returns `true` when the previously selected physical USB
    /// drive disappeared or changed identity (even if Windows reused the exact same `disk_number`).
    pub fn apply_usb_scan(&mut self, drives: Vec<UsbDriveInfo>) -> bool {
        self.known_usb_count = drives.len();
        self.usb_drives = drives;

        let mut selection_changed = false;
        if let Some(sel) = self.selected_usb_disk {
            let matched = self.usb_drives.iter().find(|d| d.disk_number == sel);
            let new_identity = matched.map(UsbDriveIdentity::from_drive);
            if new_identity.is_none() {
                self.selected_usb_disk = None;
                self.selected_usb_identity = None;
                selection_changed = true;
            } else if new_identity != self.selected_usb_identity {
                // Same disk_number reused by a different physical stick -> invalidate confirmation!
                self.selected_usb_identity = new_identity;
                selection_changed = true;
            }
        }
        if self.selected_usb_disk.is_none() {
            if let Some(first) = self.usb_drives.first() {
                self.selected_usb_disk = Some(first.disk_number);
                self.selected_usb_identity = Some(UsbDriveIdentity::from_drive(first));
                selection_changed = true;
            }
        }
        selection_changed
    }
}

/// Hardware & driver detection state.
pub struct HardwareState {
    pub scanning: bool,
    pub error: Option<String>,
    pub auto_triggered: bool,
    pub drivers_initialized: bool,
}

/// Build execution, confirmation, live transfer ETA, and progress state.
pub struct BuildState {
    pub confirm_wipe: bool,
    pub confirm_wipe_text: String,
    pub show_advanced: bool,
    pub show_guide_preview: bool,
    pub building: bool,
    pub cancel: Arc<AtomicBool>,
    pub progress: f32,
    pub stage: String,
    pub started_at: Option<Instant>,
    pub eta_estimator: TransferRateEstimator,
    pub transfer_estimate: Option<TransferEstimate>,
    pub logs: Vec<String>,
    pub show_logs: bool,
    pub error: Option<String>,
    pub summary: Option<BuildSummary>,
    pub xml_preview: Option<String>,
    /// Modal shown when the user clicks the window X button while writing to USB.
    pub show_close_confirm: bool,
    /// Set once the user confirms "Cancel Build & Close"; closes the viewport cleanly after worker exit.
    pub close_after_cancel: bool,
    /// Triggers `ViewportCommand::Close` on the next `update()` tick after clean worker shutdown.
    pub pending_viewport_close: bool,
}

impl BuildState {
    fn new() -> Self {
        Self {
            confirm_wipe: false,
            confirm_wipe_text: String::new(),
            show_advanced: false,
            show_guide_preview: false,
            building: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: 0.0,
            stage: String::new(),
            started_at: None,
            eta_estimator: TransferRateEstimator::default(),
            transfer_estimate: None,
            logs: Vec::new(),
            show_logs: false,
            error: None,
            summary: None,
            xml_preview: None,
            show_close_confirm: false,
            close_after_cancel: false,
            pending_viewport_close: false,
        }
    }

    pub fn reset_confirmation(&mut self) {
        self.confirm_wipe = false;
        self.confirm_wipe_text.clear();
    }

    /// `"Elapsed 1m 05s"` once the build has run for at least a second.
    pub fn elapsed_label(&self) -> Option<String> {
        let elapsed = self.started_at?.elapsed().as_secs();
        (elapsed >= 1).then(|| format!("Elapsed {}", format_duration_compact(elapsed)))
    }

    /// Formats the live progress subtitle (average `MB/s` + ETA during transfers, or elapsed time).
    pub fn timing_subtitle(&self) -> Option<String> {
        let elapsed = self.started_at?.elapsed().as_secs();
        let elapsed_str = format_duration_compact(elapsed);
        if let Some(ref est) = self.transfer_estimate {
            Some(format!(
                "{}  ·  Elapsed {elapsed_str}",
                format_transfer_estimate(est)
            ))
        } else if elapsed >= 1 {
            Some(format!("Elapsed {elapsed_str}"))
        } else {
            None
        }
    }
}

/// View toggles, forms, banners, and elevation modal state.
pub struct UiState {
    pub admin_prompt_dismissed: bool,
    pub admin_relaunch_error: Option<String>,
    pub custom_form: CustomAppForm,
    pub app_search: String,
    pub installed_scan_running: bool,
    pub installed_scan_msg: Option<String>,
    pub show_password: bool,
    pub show_advanced_account: bool,
    pub bloat_mode: SimplePresetMode,
    pub privacy_mode: SimplePresetMode,
    pub status_banner: Option<(String, bool)>,
}

pub struct BootstickApp {
    pub catalogs: CatalogBundle,
    pub config: SetupConfig,
    /// Canonical Windows `EditionID` detected on the creator PC (e.g. `"Professional"`, `"Core"`),
    /// used to pre-select the matching ISO edition in "Reinstall This PC" mode.
    pub host_edition_id: Option<String>,
    pub section: NavSection,
    pub elevated: bool,
    pub media: MediaState,
    pub hw: HardwareState,
    pub build: BuildState,
    pub ui: UiState,
    pub icon_cache: IconCache,
    pub tx: mpsc::Sender<BgEvent>,
    pub rx: Receiver<BgEvent>,
}

impl BootstickApp {
    /// `consume_profile`: the profile is the temporary hand-over file written by
    /// [`Self::relaunch_as_admin`] (it may contain the plaintext account password) and is deleted
    /// right after reading.
    pub fn new(initial_profile: Option<PathBuf>, consume_profile: bool) -> Self {
        AutoplaySuppressor::recover_if_crashed();
        cleanup_stale_dism_staging_dirs();
        let catalogs = CatalogBundle::load().expect("Failed to load embedded catalogs");
        let loaded = initial_profile
            .as_deref()
            .and_then(|p| SetupConfig::load_from_file(p).ok());
        let loaded_custom = loaded.is_some();
        let is_handover = consume_profile
            && initial_profile
                .as_deref()
                .and_then(|p| p.file_name())
                .is_some_and(|n| n == ELEVATION_HANDOVER_FILE);
        if is_handover {
            if let Some(ref p) = initial_profile {
                let _ = std::fs::remove_file(p);
            }
        } else {
            let _ = std::fs::remove_file(Self::elevation_handover_path());
        }

        let config = loaded
            .map(|cfg| {
                if is_handover {
                    cfg
                } else {
                    cfg.with_local_hardware(None)
                }
            })
            .unwrap_or_else(|| {
                let mut cfg = SetupConfig::default_recommended(&catalogs);
                cfg.windows
                    .apply_system_defaults(&bootstick_core::system::detect_system_locale_defaults());
                cfg
            });

        let (bloat_mode, privacy_mode) = if loaded_custom {
            let has_privacy = config.enabled_tweak_ids.iter().any(|id| {
                catalogs
                    .tweaks
                    .iter()
                    .find(|t| &t.id == id)
                    .is_some_and(|t| !t.is_extra())
            });
            (
                if config.remove_bloatware_ids.is_empty() {
                    SimplePresetMode::None
                } else {
                    SimplePresetMode::Custom
                },
                if !has_privacy {
                    SimplePresetMode::None
                } else {
                    SimplePresetMode::Custom
                },
            )
        } else {
            (SimplePresetMode::Recommended, SimplePresetMode::Recommended)
        };

        let status_banner = if !catalogs.warnings.is_empty() {
            Some((catalogs.warnings.join(" "), true))
        } else {
            None
        };

        let (tx, rx) = mpsc::channel();
        let host_edition_id = detect_current_windows_edition_id();
        let drivers_initialized = loaded_custom && !config.legacy_driver_selection;
        let mut app = Self {
            catalogs,
            config,
            host_edition_id,
            section: NavSection::StartMedia,
            elevated: is_elevated(),
            media: MediaState::new(),
            hw: HardwareState {
                scanning: false,
                error: None,
                auto_triggered: false,
                drivers_initialized,
            },
            build: BuildState::new(),
            ui: UiState {
                admin_prompt_dismissed: false,
                admin_relaunch_error: None,
                custom_form: CustomAppForm::default(),
                app_search: String::new(),
                installed_scan_running: false,
                installed_scan_msg: None,
                show_password: false,
                show_advanced_account: false,
                bloat_mode,
                privacy_mode,
                status_banner,
            },
            icon_cache: IconCache::default(),
            tx,
            rx,
        };

        app.trigger_usb_scan();
        app.trigger_hardware_scan();
        app
    }

    pub fn set_target_scope(&mut self, scope: TargetScope) {
        if self.config.target_scope == scope {
            return;
        }
        self.config.target_scope = scope;
        match scope {
            TargetScope::ThisPc => {
                if self.config.windows.image_index.is_none() {
                    self.apply_default_edition_for_iso();
                }
            }
            TargetScope::AnotherPc => {
                // Do not carry THIS PC's edition onto an unknown target PC by default.
                self.config.windows.image_index = None;
                self.config.windows.edition_id = None;
                self.config.windows.generic_product_key = None;
                if matches!(self.section, NavSection::PcDrives | NavSection::Drivers) {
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
        let Some(ref host_ed) = self.host_edition_id else {
            return;
        };
        let Some(ref iso) = self.media.iso_inspection else {
            return;
        };
        if let Some(matched) = find_edition_by_id(&iso.editions, host_ed) {
            self.config.windows.image_index = Some(matched.index);
            self.config.windows.edition_id =
                (!matched.edition_id.is_empty()).then(|| matched.edition_id.clone());
            self.config.windows.generic_product_key =
                generic_key_for_edition_id(&matched.edition_id).map(String::from);
        }
    }

    pub fn apply_bloat_mode(&mut self, mode: SimplePresetMode) {
        self.ui.bloat_mode = mode;
        match mode {
            SimplePresetMode::None => self.config.remove_bloatware_ids.clear(),
            SimplePresetMode::Recommended => {
                self.config.remove_bloatware_ids = self
                    .catalogs
                    .bloatware
                    .iter()
                    .filter(|b| b.default_remove)
                    .map(|b| b.id.clone())
                    .collect();
            }
            SimplePresetMode::Custom => {
                self.config.remove_bloatware_ids.retain(|id| {
                    self.catalogs.bloatware.iter().any(|b| &b.id == id)
                });
            }
        }
    }

    pub fn apply_privacy_mode(&mut self, mode: SimplePresetMode) {
        self.ui.privacy_mode = mode;
        let kept_extras: BTreeSet<String> = self
            .config
            .enabled_tweak_ids
            .iter()
            .filter(|id| {
                self.catalogs
                    .tweaks
                    .iter()
                    .find(|t| &t.id == *id)
                    .is_some_and(|t| t.is_extra())
            })
            .cloned()
            .collect();

        match mode {
            SimplePresetMode::None => {
                self.config.enabled_tweak_ids = kept_extras;
            }
            SimplePresetMode::Recommended => {
                let mut ids: BTreeSet<String> = self
                    .catalogs
                    .tweaks
                    .iter()
                    .filter(|t| !t.is_extra() && t.has_preset(TweakPreset::Recommended))
                    .map(|t| t.id.clone())
                    .collect();
                ids.extend(kept_extras);
                self.config.enabled_tweak_ids = ids;
            }
            SimplePresetMode::Custom => {
                self.config.enabled_tweak_ids.retain(|id| {
                    self.catalogs.tweaks.iter().any(|t| &t.id == id)
                });
            }
        }
    }

    pub fn trigger_usb_scan(&mut self) {
        if self.media.usb_scanning {
            return;
        }
        self.media.usb_scanning = true;
        self.media.last_drive_mask = logical_drives_mask();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = list_usb_drives().map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::UsbDrives(res));
        });
    }

    pub fn trigger_hardware_scan(&mut self) {
        if self.hw.scanning {
            return;
        }
        self.hw.scanning = true;
        self.hw.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = detect_hardware().map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::Hardware(Box::new(res)));
        });
    }

    pub fn trigger_installed_apps_scan(&mut self) {
        if self.ui.installed_scan_running {
            return;
        }
        self.ui.installed_scan_running = true;
        self.ui.installed_scan_msg = None;
        let catalogs = self.catalogs.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let found = detect_installed_catalog_apps(&catalogs);
            let _ = tx.send(BgEvent::InstalledApps(found));
        });
    }

    pub fn trigger_iso_inspection(&mut self, path: PathBuf) {
        // Edition index, ei.cfg edition, generic key and ISO languages belong to the previous ISO
        if self.media.iso_path.as_deref() != Some(path.as_path()) {
            self.config.windows.image_index = None;
            self.config.windows.edition_id = None;
            self.config.windows.generic_product_key = None;
            self.config.windows.iso_languages.clear();
        }
        self.media.iso_request_id += 1;
        let request_id = self.media.iso_request_id;
        self.media.iso_path = Some(path.clone());
        self.media.iso_loading = true;
        self.media.iso_error = None;
        self.media.iso_inspection = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = inspect_windows_iso(&path).map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::IsoInspected(request_id, res));
        });
    }

    pub fn start_build(&mut self, target: BuildTarget) {
        if self.build.building {
            return;
        }
        self.build.building = true;
        self.build.cancel.store(false, Ordering::Relaxed);
        self.build.progress = 0.0;
        self.build.stage = "Starting...".into();
        self.build.started_at = Some(Instant::now());
        self.build.eta_estimator.reset();
        self.build.transfer_estimate = None;
        self.build.logs.clear();
        self.build.error = None;
        self.build.summary = None;
        self.build.show_guide_preview = false;

        let config = self.config.clone();
        let catalogs = self.catalogs.clone();
        let cancel = self.build.cancel.clone();
        let tx = self.tx.clone();

        std::thread::spawn(move || {
            let tx_prog = tx.clone();
            let res = build_bootstick(&config, &catalogs, &target, &cancel, |prog| {
                let _ = tx_prog.send(BgEvent::BuildProgress(prog));
            })
            .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::BuildFinished(Box::new(res)));
        });
    }

    pub fn request_cancel_build(&self) {
        self.build.cancel.store(true, Ordering::Relaxed);
    }

    pub fn select_usb_drive(&mut self, drive: &UsbDriveInfo) {
        self.media.selected_usb_disk = Some(drive.disk_number);
        self.media.selected_usb_identity = Some(UsbDriveIdentity::from_drive(drive));
        self.build.reset_confirmation();
    }

    pub fn selected_usb(&self) -> Option<&UsbDriveInfo> {
        self.media.selected_usb()
    }

    /// Computes the reinstall guide on-demand (or returns the generated guide from the completed
    /// build), avoiding manual cache invalidation across wizard steps.
    pub fn current_guide(&self) -> GeneratedGuide {
        if let Some(ref summary) = self.build.summary {
            summary.guide.clone()
        } else {
            generate_guide(&self.config, &self.catalogs)
        }
    }

    fn poll_background(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::UsbDrives(res) => {
                    self.media.usb_scanning = false;
                    if let Ok(drives) = res {
                        let prev_count = self.media.known_usb_count;
                        if self.media.apply_usb_scan(drives) {
                            self.build.reset_confirmation();
                        }

                        if !self.media.usb_drives.is_empty()
                            && (!self.hw.auto_triggered || self.media.usb_drives.len() > prev_count)
                        {
                            self.hw.auto_triggered = true;
                            if self.config.hardware_profile.is_none() {
                                self.trigger_hardware_scan();
                            }
                        }
                    }
                }
                BgEvent::Hardware(res) => {
                    self.hw.scanning = false;
                    match *res {
                        Ok(profile) => {
                            if !self.hw.drivers_initialized {
                                self.config.selected_driver_ids =
                                    default_driver_ids_for_mode(&profile, self.config.driver_export, self.config.legacy_driver_selection);
                                self.config.legacy_driver_selection = false;
                                self.hw.drivers_initialized = true;
                            }
                            if self.config.disk_install_plan.is_empty()
                                && !profile.storage_devices.is_empty()
                            {
                                self.config.disk_install_plan =
                                    SetupConfig::default_disk_install_plan(&profile);
                            }
                            self.config.hardware_profile = Some(profile);
                        }
                        Err(e) => self.hw.error = Some(e),
                    }
                }
                BgEvent::InstalledApps(found_ids) => {
                    self.ui.installed_scan_running = false;
                    let total_found = found_ids.len();
                    for id in found_ids {
                        self.config.selected_software_ids.insert(id);
                    }
                    self.ui.installed_scan_msg = Some(if total_found == 0 {
                        "No apps from our catalog were found installed on this PC.".into()
                    } else {
                        format!(
                            "Detected {total_found} installed app(s) on this PC and checked them automatically."
                        )
                    });
                }
                BgEvent::IsoInspected(request_id, _) if request_id != self.media.iso_request_id => {}
                BgEvent::IsoInspected(_, res) => {
                    self.media.iso_loading = false;
                    match res {
                        Ok(info) => {
                            self.config
                                .windows
                                .sync_ui_language_with_iso(&info.available_languages);
                            self.media.iso_inspection = Some(info);
                            if self.config.windows.image_index.is_none() {
                                self.apply_default_edition_for_iso();
                            }
                        }
                        Err(e) => {
                            self.media.iso_error = Some(e);
                            self.media.iso_inspection = None;
                        }
                    }
                }
                BgEvent::BuildProgress(prog) => {
                    self.build.progress = prog.fraction;
                    self.build.stage = prog.stage;
                    if !prog.log_line.is_empty() {
                        self.build.logs.push(prog.log_line);
                    }
                    if let Some(tp) = prog.transfer {
                        let now = self
                            .build
                            .started_at
                            .map(|t| t.elapsed().as_secs_f64())
                            .unwrap_or(0.0);
                        self.build.transfer_estimate = self.build.eta_estimator.update(now, tp);
                    } else {
                        self.build.eta_estimator.reset();
                        self.build.transfer_estimate = None;
                    }
                }
                BgEvent::BuildFinished(res) => {
                    self.build.building = false;
                    self.build.show_close_confirm = false;
                    self.build.transfer_estimate = None;
                    if self.build.close_after_cancel {
                        self.build.close_after_cancel = false;
                        self.build.pending_viewport_close = true;
                    }
                    match *res {
                        Ok(summary) => {
                            self.build.progress = 1.0;
                            self.build.stage = "Done!".into();
                            self.build.summary = Some(summary);
                        }
                        Err(e) => {
                            self.build.error = Some(e);
                            self.build.show_logs = true;
                        }
                    }
                }
            }
        }

        // Silent Win32 bitmask check (~1 microsecond): detect live USB plug/unplug on Start & Create
        if matches!(self.section, NavSection::StartMedia | NavSection::CreateGuide)
            && !self.build.building
            && !self.media.usb_scanning
            && self.media.last_mask_check.elapsed() >= Duration::from_millis(800)
        {
            self.media.last_mask_check = Instant::now();
            let current_mask = logical_drives_mask();
            if current_mask != self.media.last_drive_mask {
                self.media.last_drive_mask = current_mask;
                self.trigger_usb_scan();
            }
        }
    }

    pub fn save_profile_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Save Bootstick Profile")
            .add_filter("Bootstick Profile", &["json"])
            .set_file_name("my-bootstick-profile.json")
            .save_file()
        {
            match self.config.save_redacted_to_file(&path) {
                Ok(_) => {
                    self.ui.status_banner = Some((
                        format!("Profile saved securely (password redacted): {}", path.display()),
                        false,
                    ));
                }
                Err(e) => {
                    self.ui.status_banner = Some((format!("Failed to save profile: {e}"), true));
                }
            }
        }
    }

    pub fn load_profile_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Load Bootstick Profile")
            .add_filter("Bootstick Profile", &["json"])
            .pick_file()
        {
            match SetupConfig::load_from_file(&path) {
                Ok(cfg) => {
                    let mut cfg = cfg.with_local_hardware(self.config.hardware_profile.take());
                    if let Some(ref iso) = self.media.iso_inspection {
                        cfg.windows
                            .sync_ui_language_with_iso(&iso.available_languages);
                        reconcile_profile_edition_with_iso(&mut cfg.windows, &iso.editions);
                    }
                    if cfg.legacy_driver_selection {
                        if let Some(ref hw) = cfg.hardware_profile {
                            cfg.selected_driver_ids =
                                default_driver_ids_for_mode(hw, cfg.driver_export, true);
                            cfg.legacy_driver_selection = false;
                            self.hw.drivers_initialized = true;
                        } else {
                            self.hw.drivers_initialized = false;
                        }
                    } else {
                        self.hw.drivers_initialized = true;
                    }
                    let needs_scan = cfg.hardware_profile.is_none();
                    self.ui.bloat_mode = if cfg.remove_bloatware_ids.is_empty() {
                        SimplePresetMode::None
                    } else {
                        SimplePresetMode::Custom
                    };
                    let has_privacy = cfg.enabled_tweak_ids.iter().any(|id| {
                        self.catalogs
                            .tweaks
                            .iter()
                            .find(|t| &t.id == id)
                            .is_some_and(|t| !t.is_extra())
                    });
                    self.ui.privacy_mode = if !has_privacy {
                        SimplePresetMode::None
                    } else {
                        SimplePresetMode::Custom
                    };
                    self.config = cfg;
                    if self.config.target_scope == TargetScope::AnotherPc
                        && matches!(self.section, NavSection::PcDrives | NavSection::Drivers)
                    {
                        self.section = NavSection::StartMedia;
                    }
                    if needs_scan {
                        self.trigger_hardware_scan();
                    }
                    self.ui.status_banner = Some((
                        format!("Profile loaded: {}", path.display()),
                        false,
                    ));
                }
                Err(e) => {
                    self.ui.status_banner = Some((format!("Failed to load profile: {e}"), true));
                }
            }
        }
    }

    fn elevation_handover_path() -> PathBuf {
        std::env::temp_dir().join(ELEVATION_HANDOVER_FILE)
    }

    pub fn relaunch_as_admin(&mut self, ctx: &egui::Context) {
        let mut handover_file = None;
        let args = if !self.ui.admin_prompt_dismissed && self.section == NavSection::StartMedia {
            Vec::new()
        } else {
            let temp_profile = Self::elevation_handover_path();
            if let Err(e) = self.config.save_to_file(&temp_profile) {
                let _ = std::fs::remove_file(&temp_profile);
                let msg = format!(
                    "Could not hand over your settings to the Administrator window ({e}). Restart as Administrator was cancelled."
                );
                self.ui.admin_relaunch_error = Some(msg.clone());
                self.ui.status_banner = Some((msg, true));
                return;
            }
            handover_file = Some(temp_profile.clone());
            vec![
                "--profile".to_string(),
                temp_profile.to_string_lossy().to_string(),
                "--consume-profile".to_string(),
            ]
        };
        match relaunch_elevated(&args) {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                if let Some(ref p) = handover_file {
                    let _ = std::fs::remove_file(p);
                }
                let msg = e.to_string();
                self.ui.admin_relaunch_error = Some(msg.clone());
                self.ui.status_banner = Some((msg, true));
            }
        }
    }

    fn render_close_while_building_modal(&mut self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("close_build_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(10, 13, 19, 185),
                );
            });

        egui::Area::new(egui::Id::new("close_build_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let card = egui::Frame::none()
                    .fill(Color32::from_rgb(31, 37, 48))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(62, 74, 96)))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(24.0, 20.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 8.0),
                        blur: 24.0,
                        spread: 2.0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                    });

                card.show(ui, |ui| {
                    ui.set_max_width(450.0);
                    ui.set_min_width(430.0);

                    ui.label(
                        egui::RichText::new("USB Creation in Progress")
                            .size(16.5)
                            .strong()
                            .color(WARNING),
                    );
                    ui.add_space(10.0);
                    if self.build.close_after_cancel {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                egui::RichText::new(
                                    "Cancelling safely, dismounting ISO, and cleaning up temporary files...",
                                )
                                .size(13.0)
                                .color(Color32::from_rgb(206, 214, 228)),
                            );
                        });
                    } else {
                        ui.label(
                            egui::RichText::new(
                                "Bootstick Maker is currently writing to your USB drive. Closing now would leave the stick incomplete.",
                            )
                            .size(13.0)
                            .color(Color32::from_rgb(206, 214, 228)),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                "Click 'Cancel Build & Close' to stop cleanly, dismount the ISO, and remove temporary staging files.",
                            )
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(16.0);
                        ui.separator();
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if widgets::primary_button(ui, "Keep Building", true).clicked() {
                                    self.build.show_close_confirm = false;
                                }
                                ui.add_space(8.0);
                                if widgets::secondary_button(ui, "Cancel Build & Close", true)
                                    .clicked()
                                {
                                    self.build.close_after_cancel = true;
                                    self.request_cancel_build();
                                }
                            });
                        });
                    }
                });
            });
    }

    fn render_admin_required_modal(&mut self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("admin_required_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(10, 13, 19, 185),
                );
            });

        egui::Area::new(egui::Id::new("admin_required_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let card = egui::Frame::none()
                    .fill(Color32::from_rgb(31, 37, 48))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(62, 74, 96)))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(24.0, 20.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 8.0),
                        blur: 24.0,
                        spread: 2.0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                    });

                card.show(ui, |ui| {
                    ui.set_max_width(450.0);
                    ui.set_min_width(430.0);

                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::hover());
                        widgets::paint_admin_shield_icon(ui.painter(), icon_rect);
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new("Administrator Access Required")
                                .size(16.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                    });

                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(
                            "Bootstick Maker needs Administrator permissions to format the selected USB drive, mount your Windows 11 ISO, and back up your PC drivers.",
                        )
                        .size(13.0)
                        .color(Color32::from_rgb(206, 214, 228)),
                    );

                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "Windows will display its standard User Account Control (UAC) prompt. No files or drives are modified until you click Create Bootstick.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );

                    if let Some(err) = self.ui.admin_relaunch_error.clone() {
                        ui.add_space(10.0);
                        widgets::accent_strip(
                            ui,
                            Color32::from_rgb(44, 24, 28),
                            Color32::from_rgb(84, 44, 50),
                            DANGER,
                            |ui| {
                                ui.label(
                                    egui::RichText::new(err)
                                        .small()
                                        .color(Color32::from_rgb(248, 206, 206)),
                                );
                            },
                        );
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(12.0);

                    let row_id = ui.make_persistent_id("admin_modal_btn_row_w");
                    let prev_w = ui.ctx().data(|d| d.get_temp::<f32>(row_id)).unwrap_or(360.0);
                    let lead = ((ui.available_width() - prev_w) * 0.5).max(0.0);
                    let measured_w = ui
                        .horizontal(|ui| {
                            ui.add_space(lead);
                            let start_x = ui.cursor().left();
                            if widgets::secondary_button(ui, "Continue Without Admin", true)
                                .clicked()
                            {
                                self.ui.admin_prompt_dismissed = true;
                            }
                            ui.add_space(10.0);
                            if widgets::primary_button(ui, "Restart as Administrator", true)
                                .clicked()
                            {
                                self.ui.admin_relaunch_error = None;
                                self.relaunch_as_admin(ctx);
                            }
                            ui.cursor().left() - start_x
                        })
                        .inner;
                    ui.ctx().data_mut(|d| d.insert_temp(row_id, measured_w));
                });
            });
    }
    /// Concise live status line displayed beneath each navigation tab in the sidebar.
    fn nav_subtitle(&self, sec: NavSection) -> String {
        match sec {
            NavSection::StartMedia => {
                let iso_ok = self.media.iso_inspection.is_some();
                let usb_gb = self.selected_usb().map(|d| format!("{:.0} GB USB", d.size_gb()));
                match (iso_ok, usb_gb) {
                    (true, Some(u)) => format!("ISO ready · {u}"),
                    (true, None) => "ISO ready · No USB".into(),
                    (false, Some(u)) => format!("No ISO · {u}"),
                    (false, None) => "Pick ISO & USB".into(),
                }
            }
            NavSection::PcDrives => {
                if self.config.target_scope == TargetScope::AnotherPc {
                    "Skipped (Another PC)".into()
                } else if let Some(target) = self
                    .config
                    .disk_install_plan
                    .iter()
                    .find(|d| d.action == DiskGuideAction::InstallWindows)
                {
                    format!("Target ~{} GB", target.size_gb)
                } else if self.hw.scanning {
                    "Scanning...".into()
                } else {
                    "Choose drive guide".into()
                }
            }
            NavSection::Drivers => {
                if self.config.target_scope == TargetScope::AnotherPc {
                    "Off (Another PC)".into()
                } else if let Some(ref hw) = self.config.hardware_profile {
                    let sel = self.config.selected_driver_ids.len();
                    let tot = hw.recommended_drivers.len();
                    if !hw.missing_drivers.is_empty() {
                        format!("{sel}/{tot} · {} missing", hw.missing_drivers.len())
                    } else {
                        format!("{sel}/{tot} selected")
                    }
                } else if self.hw.scanning {
                    "Scanning...".into()
                } else {
                    "Not scanned".into()
                }
            }
            NavSection::Apps => {
                let n = self.config.selected_software_ids.len() + self.config.custom_software.len();
                if n == 0 {
                    "None selected".into()
                } else {
                    format!("{n} selected")
                }
            }
            NavSection::AccountRegion => match &self.config.windows.account_mode {
                AccountMode::LocalAccount { username, .. } => format!("Local '{username}'"),
                AccountMode::MicrosoftAccount => "Microsoft Account".into(),
            },
            NavSection::PrivacyTweaks => format!(
                "{} bloat · {} tweaks",
                self.config.remove_bloatware_ids.len(),
                self.config.enabled_tweak_ids.len()
            ),
            NavSection::CreateGuide => {
                if self.build.building {
                    format!("Building {:.0}%", self.build.progress * 100.0)
                } else if self.build.summary.is_some() {
                    "Ready · Guide saved".into()
                } else {
                    "Review & create".into()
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
                    .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                    .inner_margin(egui::Margin {
                        left: 12.0,
                        right: 12.0,
                        top: 16.0,
                        bottom: 14.0,
                    }),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::hover());
                    widgets::paint_usb_icon(ui.painter(), icon_rect, true);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            egui::RichText::new("Bootstick Maker")
                                .size(15.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new(format!("Windows 11 · v{}", env!("CARGO_PKG_VERSION")))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(16.0);

                let visible_sections = NavSection::visible_for(self.config.target_scope);
                for &sec in visible_sections {
                    let active = self.section == sec;
                    let subtitle = self.nav_subtitle(sec);
                    let row_h = 46.0;
                    let desired = Vec2::new(ui.available_width(), row_h);
                    let (rect, resp) = ui.allocate_exact_size(
                        desired,
                        if self.build.building {
                            Sense::hover()
                        } else {
                            Sense::click()
                        },
                    );
                    if !self.build.building && resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }

                    let painter = ui.painter();
                    if active {
                        painter.rect_filled(
                            rect,
                            Rounding::same(6.0),
                            Color32::from_rgb(29, 39, 56),
                        );
                        let bar = Rect::from_min_max(
                            Pos2::new(rect.left() + 1.0, rect.top() + 8.0),
                            Pos2::new(rect.left() + 4.0, rect.bottom() - 8.0),
                        );
                        painter.rect_filled(bar, Rounding::same(1.5), ACCENT);
                    } else if !self.build.building && resp.hovered() {
                        painter.rect_filled(rect, Rounding::same(6.0), CARD_BG_HOVER);
                    }

                    let icon_rect = Rect::from_center_size(
                        Pos2::new(rect.left() + 22.0, rect.center().y),
                        Vec2::splat(16.0),
                    );
                    widgets::paint_nav_icon(painter, icon_rect, sec.icon(), active);

                    let text_x = rect.left() + 40.0;
                    let title_galley = painter.layout_no_wrap(
                        sec.title().to_string(),
                        egui::FontId::proportional(13.0),
                        if active { Color32::WHITE } else { TEXT_PRIMARY },
                    );
                    let sub_galley = painter.layout_no_wrap(
                        subtitle,
                        egui::FontId::proportional(11.0),
                        TEXT_MUTED,
                    );
                    let total_h = title_galley.size().y + sub_galley.size().y + 1.0;
                    let top_y = rect.center().y - total_h * 0.5;
                    painter.galley(
                        Pos2::new(text_x, top_y),
                        title_galley,
                        if active { Color32::WHITE } else { TEXT_PRIMARY },
                    );
                    painter.galley(Pos2::new(text_x, top_y + 16.0), sub_galley, TEXT_MUTED);

                    if !self.build.building && resp.clicked() {
                        self.section = sec;
                    }
                    ui.add_space(3.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;

                    if self.elevated {
                        ui.horizontal(|ui| {
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 3.8, SUCCESS);
                            ui.label(
                                egui::RichText::new("Administrator active")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    } else if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Restart as Admin")
                                    .size(12.0)
                                    .strong()
                                    .color(WARNING),
                            )
                            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 22))
                            .stroke(Stroke::new(1.0_f32, WARNING))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(ui.available_width(), 30.0)),
                        )
                        .on_hover_text("Required to format the USB drive and export PC drivers.")
                        .clicked()
                    {
                        self.relaunch_as_admin(ctx);
                    }

                    ui.horizontal(|ui| {
                        ui.menu_button(
                            egui::RichText::new("Profiles").size(12.5).color(TEXT_PRIMARY),
                            |ui| {
                                if ui.button("Load Profile...").clicked() {
                                    self.load_profile_dialog();
                                    ui.close_menu();
                                }
                                if ui.button("Save Profile...").clicked() {
                                    self.save_profile_dialog();
                                    ui.close_menu();
                                }
                            },
                        );
                    });

                    ui.separator();
                });
            });
    }
}

impl eframe::App for BootstickApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background();

        if self.build.pending_viewport_close {
            self.build.pending_viewport_close = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| i.viewport().close_requested()) && self.build.building {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.build.show_close_confirm = true;
        }

        if self.build.building
            || self.media.usb_scanning
            || self.hw.scanning
            || self.media.iso_loading
            || self.ui.installed_scan_running
        {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else if matches!(self.section, NavSection::StartMedia | NavSection::CreateGuide) {
            ctx.request_repaint_after(Duration::from_millis(800));
        }

        self.render_sidebar(ctx);

        egui::TopBottomPanel::bottom("footer_panel")
            .frame(
                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                    .inner_margin(egui::Margin::symmetric(24.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let status_text = if self.build.building {
                        let base = format!(
                            "{} ({:.0}%)",
                            self.build.stage,
                            self.build.progress * 100.0
                        );
                        match self.build.timing_subtitle() {
                            Some(t) => format!("{base}  ·  {t}"),
                            None => base,
                        }
                    } else if self.section == NavSection::CreateGuide
                        && self.build.summary.is_some()
                    {
                        "Bootstick ready — reinstall guide generated".into()
                    } else {
                        let visible = NavSection::visible_for(self.config.target_scope);
                        let prog_count = self.config.selected_software_ids.len()
                            + self.config.custom_software.len();
                        if self.config.target_scope == TargetScope::AnotherPc {
                            format!(
                                "Step {} of {}  ·  {} Apps  ·  Generic Windows 11 stick",
                                self.section.index_for(self.config.target_scope) + 1,
                                visible.len(),
                                prog_count,
                            )
                        } else {
                            format!(
                                "Step {} of {}  ·  {} Apps  ·  {} Drivers",
                                self.section.index_for(self.config.target_scope) + 1,
                                visible.len(),
                                prog_count,
                                self.config.selected_driver_ids.len(),
                            )
                        }
                    };
                    ui.label(egui::RichText::new(status_text).size(12.5).color(TEXT_MUTED));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(next) = self.section.next_for(self.config.target_scope) {
                            if widgets::primary_button(ui, "Next", !self.build.building).clicked() {
                                self.section = next;
                            }
                        }

                        if let Some(prev) = self.section.prev_for(self.config.target_scope) {
                            ui.add_space(6.0);
                            if widgets::secondary_button(ui, "Back", !self.build.building).clicked()
                            {
                                self.section = prev;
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
                if let Some((msg, is_err)) = self.ui.status_banner.clone() {
                    let (bg, border, txt) = if is_err {
                        (
                            Color32::from_rgb(56, 22, 26),
                            DANGER,
                            Color32::from_rgb(255, 200, 200),
                        )
                    } else {
                        (
                            Color32::from_rgb(18, 46, 36),
                            SUCCESS,
                            Color32::from_rgb(190, 255, 220),
                        )
                    };
                    theme::banner_frame(bg, border).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(msg).color(txt));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        self.ui.status_banner = None;
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(10.0);
                }

                egui::ScrollArea::vertical()
                    .id_salt(("nav_scroll", self.section.index_for(self.config.target_scope)))
                    .show(ui, |ui| match self.section {
                        NavSection::StartMedia => views::step1_start::render(self, ui),
                        NavSection::PcDrives => views::step2_pc_drives::render(self, ui),
                        NavSection::Drivers => views::step2_software::render_drivers(self, ui),
                        NavSection::Apps => views::step2_software::render_apps(self, ui),
                        NavSection::AccountRegion => views::step3_account::render(self, ui),
                        NavSection::PrivacyTweaks => views::step4_tuning::render(self, ui),
                        NavSection::CreateGuide => views::step5_create::render(self, ui, ctx),
                    });
            });

        if self.build.show_close_confirm && self.build.building {
            self.render_close_while_building_modal(ctx);
        } else if !self.elevated && !self.ui.admin_prompt_dismissed {
            self.render_admin_required_modal(ctx);
        }
    }
}

/// Computes the initial `selected_driver_ids` from detected hardware (for fresh runs or legacy v1
/// profiles that stored `DriverExportMode` instead of per-driver IDs).
fn default_driver_ids_for_mode(
    hw: &HardwareProfile,
    mode: DriverExportMode,
    from_legacy: bool,
) -> BTreeSet<String> {
    if !from_legacy {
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
            .filter(|d| matches!(d.category, DriverCategory::Network | DriverCategory::Storage))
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
fn reconcile_profile_edition_with_iso(windows: &mut WindowsSettings, editions: &[IsoEdition]) {
    if editions.is_empty() {
        return;
    }
    if let Some(ed_id) = windows
        .edition_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(matched) = find_edition_by_id(editions, ed_id) {
            windows.image_index = Some(matched.index);
            windows.edition_id = Some(matched.edition_id.clone());
            windows.generic_product_key =
                generic_key_for_edition_id(&matched.edition_id).map(String::from);
        } else {
            windows.image_index = None;
            windows.edition_id = None;
            windows.generic_product_key = None;
        }
    } else if windows.image_index.is_some() {
        // An image_index without a canonical edition_id cannot be verified against a different ISO.
        windows.image_index = None;
        windows.generic_product_key = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_usb(disk_number: u32, name: &str, serial: &str, size_bytes: u64) -> UsbDriveInfo {
        UsbDriveInfo {
            disk_number,
            friendly_name: name.into(),
            serial_number: serial.into(),
            unique_id: format!("uid-{serial}"),
            size_bytes,
            drive_letters: vec!["D:".into()],
            bus_type: "USB".into(),
            media_type: "Removable".into(),
            is_system_or_boot: false,
            is_removable: true,
        }
    }

    #[test]
    fn usb_swap_reusing_same_disk_number_invalidates_confirmation() {
        let mut media = MediaState::new();
        let stick_a = sample_usb(2, "Wilk USB DISK 3.0", "SN-AAA", 62_000_000_000);
        let stick_b = sample_usb(2, "Wilk USB DISK 3.0", "SN-BBB", 62_000_000_000);

        assert!(media.apply_usb_scan(vec![stick_a.clone()]));
        assert_eq!(media.selected_usb_disk, Some(2));

        // Same physical stick on rescan -> confirmation stays valid
        assert!(!media.apply_usb_scan(vec![stick_a]));

        // Even an identical-model stick with a different serial on the same disk_number -> reset!
        assert!(media.apply_usb_scan(vec![stick_b]));
        assert_eq!(media.selected_usb_disk, Some(2));
        assert_eq!(
            media.selected_usb_identity.as_ref().map(|i| i.serial_number.as_str()),
            Some("SN-BBB")
        );
    }

    #[test]
    fn reconcile_profile_edition_remaps_or_clears_stale_image_index() {
        let iso_editions = vec![
            IsoEdition {
                index: 1,
                name: "Windows 11 Home".into(),
                edition_id: "Core".into(),
                architecture: Some("x64".into()),
                languages: vec!["de-DE".into()],
                version_major: Some(10),
                version_build: Some(26100),
            },
            IsoEdition {
                index: 4,
                name: "Windows 11 Pro".into(),
                edition_id: "Professional".into(),
                architecture: Some("x64".into()),
                languages: vec!["de-DE".into()],
                version_major: Some(10),
                version_build: Some(26100),
            },
        ];

        // Profile had Pro at index 6 from another ISO -> remaps cleanly to index 4
        let mut w = WindowsSettings {
            image_index: Some(6),
            edition_id: Some("Professional".into()),
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w, &iso_editions);
        assert_eq!(w.image_index, Some(4));
        assert_eq!(w.edition_id.as_deref(), Some("Professional"));

        // Profile had an unknown edition -> cleared to Automatic
        let mut w2 = WindowsSettings {
            image_index: Some(9),
            edition_id: Some("Enterprise".into()),
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w2, &iso_editions);
        assert_eq!(w2.image_index, None);
        assert_eq!(w2.edition_id, None);

        // Profile had a bare index without edition_id -> cleared to Automatic
        let mut w3 = WindowsSettings {
            image_index: Some(3),
            edition_id: None,
            ..Default::default()
        };
        reconcile_profile_edition_with_iso(&mut w3, &iso_editions);
        assert_eq!(w3.image_index, None);
    }
}
