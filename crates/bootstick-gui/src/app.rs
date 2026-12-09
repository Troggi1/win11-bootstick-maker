use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CursorIcon, Rounding, Stroke, Vec2};

use bootstick_core::catalog::{detect_installed_catalog_apps, CatalogBundle};
use bootstick_core::guide::{generate_guide, GeneratedGuide};
use bootstick_core::hardware::detect_hardware;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::hardware::HardwareProfile;
use bootstick_core::model::os::TargetOs;
use bootstick_core::system::{is_elevated, logical_drives_mask, relaunch_elevated};
use bootstick_core::usb::{
    build_bootstick, inspect_windows_iso, list_usb_drives, BuildProgress, BuildSummary,
    BuildTarget, IsoInspection, UsbDriveInfo,
};
use bootstick_core::usb::silent::AutoplaySuppressor;

use crate::icons::IconCache;
use crate::theme::{self, BG_SURFACE, CARD_BORDER, CYAN, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::views;
use crate::widgets;

/// File name of the temporary profile handed to the elevated instance by `relaunch_as_admin`.
const ELEVATION_HANDOVER_FILE: &str = "bootstick_elevate_session.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    Start,
    Software,
    Account,
    Tuning,
    Create,
}

impl WizardStep {
    pub const ALL: [WizardStep; 5] = [
        WizardStep::Start,
        WizardStep::Software,
        WizardStep::Account,
        WizardStep::Tuning,
        WizardStep::Create,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }

    pub fn short_title(self) -> &'static str {
        match self {
            WizardStep::Start => "1. Start",
            WizardStep::Software => "2. Apps & Drivers",
            WizardStep::Account => "3. Account & PC",
            WizardStep::Tuning => "4. Privacy & Extras",
            WizardStep::Create => "5. Create",
        }
    }

    pub fn prev(self) -> Option<WizardStep> {
        let i = self.index();
        if i > 0 { Some(Self::ALL[i - 1]) } else { None }
    }

    pub fn next(self) -> Option<WizardStep> {
        let i = self.index();
        if i + 1 < Self::ALL.len() { Some(Self::ALL[i + 1]) } else { None }
    }
}

/// Simple 3-level choice for 0815 users on Bloatware & Privacy/System tuning.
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

pub struct BootstickApp {
    pub catalogs: CatalogBundle,
    pub config: SetupConfig,
    pub step: WizardStep,
    pub elevated: bool,
    pub admin_prompt_dismissed: bool,
    pub admin_relaunch_error: Option<String>,

    // Source & USB state
    pub iso_path: Option<PathBuf>,
    pub iso_inspection: Option<IsoInspection>,
    pub iso_loading: bool,
    /// Incremented per ISO selection; only the newest inspection result is applied.
    pub iso_request_id: u64,
    pub iso_error: Option<String>,
    pub usb_drives: Vec<UsbDriveInfo>,
    pub selected_usb_disk: Option<u32>,
    pub usb_scanning: bool,
    pub last_drive_mask: u32,
    pub last_mask_check: Instant,
    pub known_usb_count: usize,

    // Hardware state
    pub hw_scanning: bool,
    pub hw_error: Option<String>,
    pub hw_auto_triggered: bool,
    pub drivers_initialized: bool,

    // Software UI state
    pub custom_form: CustomAppForm,
    pub icon_cache: IconCache,
    pub installed_scan_running: bool,
    pub installed_scan_msg: Option<String>,
    pub step2_show_drivers: bool,

    // Account UI state
    pub show_password: bool,
    pub show_advanced_account: bool,

    // Tuning 3-mode state
    pub bloat_mode: SimplePresetMode,
    pub privacy_mode: SimplePresetMode,

    // Build & Guide state
    pub confirm_wipe: bool,
    pub confirm_wipe_text: String,
    pub show_advanced_build: bool,
    pub show_guide_preview: bool,
    pub building: bool,
    pub cancel_build: Arc<AtomicBool>,
    pub build_progress: f32,
    pub build_stage: String,
    pub build_logs: Vec<String>,
    pub show_build_logs: bool,
    pub build_error: Option<String>,
    pub build_summary: Option<BuildSummary>,
    pub xml_preview: Option<String>,
    pub preview_guide: Option<GeneratedGuide>,

    // Status toast
    pub status_banner: Option<(String, bool)>,

    // Background channel
    pub tx: mpsc::Sender<BgEvent>,
    pub rx: Receiver<BgEvent>,
}

impl BootstickApp {
    /// `consume_profile`: the profile is the temporary hand-over file written by
    /// [`Self::relaunch_as_admin`] (it may contain the plaintext account password) and is deleted
    /// right after reading.
    pub fn new(initial_profile: Option<PathBuf>, consume_profile: bool) -> Self {
        // Restore AutoPlay registry if a previous build ever crashed unexpectedly
        AutoplaySuppressor::recover_if_crashed();
        let catalogs =
            CatalogBundle::load().expect("Failed to load embedded catalogs");
        let loaded = initial_profile
            .as_deref()
            .and_then(|p| SetupConfig::load_from_file(p).ok());
        // A failed load falls back to the defaults, which must behave like a fresh start
        let loaded_custom = loaded.is_some();
        // Only ever delete/trust our own hand-over file, never an arbitrary user profile passed via
        // CLI. Compared by file name: with "over-the-shoulder" UAC (other admin account) the
        // elevated process has a different %TEMP%, so a full-path comparison would never match.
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
            // Clean up a hand-over file left behind by an elevated instance that never started
            let _ = std::fs::remove_file(Self::elevation_handover_path());
        }
        // Only the hand-over file from our own elevation relaunch was created on THIS PC; any other
        // profile must not bring its hardware profile along (the hardware scan below fills it in).
        let config = loaded
            .map(|cfg| {
                if is_handover {
                    cfg
                } else {
                    cfg.with_local_hardware(None)
                }
            })
            .unwrap_or_else(|| {
                let mut cfg = SetupConfig::default_recommended(&catalogs, TargetOs::Windows11);
                cfg.windows
                    .apply_system_defaults(&bootstick_core::system::detect_system_locale_defaults());
                cfg
            });

        let (bloat_mode, privacy_mode) = if loaded_custom {
            (
                if config.remove_bloatware_ids.is_empty() {
                    SimplePresetMode::None
                } else {
                    SimplePresetMode::Custom
                },
                if config.enabled_tweak_ids.is_empty() {
                    SimplePresetMode::None
                } else {
                    SimplePresetMode::Custom
                },
            )
        } else {
            (SimplePresetMode::Recommended, SimplePresetMode::Recommended)
        };

        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            catalogs,
            config,
            step: WizardStep::Start,
            elevated: is_elevated(),
            admin_prompt_dismissed: false,
            admin_relaunch_error: None,
            iso_path: None,
            iso_inspection: None,
            iso_loading: false,
            iso_request_id: 0,
            iso_error: None,
            usb_drives: Vec::new(),
            selected_usb_disk: None,
            usb_scanning: false,
            last_drive_mask: logical_drives_mask(),
            last_mask_check: Instant::now(),
            known_usb_count: 0,
            hw_scanning: false,
            hw_error: None,
            hw_auto_triggered: false,
            drivers_initialized: loaded_custom,
            custom_form: CustomAppForm::default(),
            icon_cache: IconCache::default(),
            installed_scan_running: false,
            installed_scan_msg: None,
            step2_show_drivers: false,
            show_password: false,
            show_advanced_account: false,
            bloat_mode,
            privacy_mode,
            confirm_wipe: false,
            confirm_wipe_text: String::new(),
            show_advanced_build: false,
            show_guide_preview: false,
            building: false,
            cancel_build: Arc::new(AtomicBool::new(false)),
            build_progress: 0.0,
            build_stage: String::new(),
            build_logs: Vec::new(),
            show_build_logs: false,
            build_error: None,
            build_summary: None,
            xml_preview: None,
            preview_guide: None,
            status_banner: None,
            tx,
            rx,
        };

        if !app.catalogs.warnings.is_empty() {
            app.status_banner = Some((app.catalogs.warnings.join(" "), true));
        }
        app.trigger_usb_scan();
        // Start hardware detection right away so the user sees their PC summary immediately
        app.trigger_hardware_scan();
        app
    }

    pub fn set_target_os(&mut self, target: TargetOs) {
        if self.config.windows.target_os == target {
            return;
        }
        self.config.windows.target_os = target;
        if target == TargetOs::Windows10 {
            self.config.windows.bypass_tpm_check = false;
            self.config.windows.bypass_secure_boot_check = false;
            self.config.windows.bypass_ram_check = false;
            self.config.windows.bypass_cpu_check = false;
        }
        // Re-apply active bloatware & privacy preset for the newly chosen Windows version
        self.apply_bloat_mode(self.bloat_mode);
        self.apply_privacy_mode(self.privacy_mode);
        self.preview_guide = None;
    }

    pub fn apply_bloat_mode(&mut self, mode: SimplePresetMode) {
        self.bloat_mode = mode;
        let target = self.config.windows.target_os;
        match mode {
            SimplePresetMode::None => self.config.remove_bloatware_ids.clear(),
            SimplePresetMode::Recommended => {
                self.config.remove_bloatware_ids = self
                    .catalogs
                    .bloatware
                    .iter()
                    .filter(|b| b.default_remove && b.os.matches(target))
                    .map(|b| b.id.clone())
                    .collect();
            }
            SimplePresetMode::Custom => {
                // Keep existing selection (or prefill recommended if coming from None so user has a good starting point)
                self.config.remove_bloatware_ids.retain(|id| {
                    self.catalogs
                        .bloatware
                        .iter()
                        .find(|b| &b.id == id)
                        .map(|b| b.os.matches(target))
                        .unwrap_or(false)
                });
            }
        }
        self.preview_guide = None;
    }

    pub fn apply_privacy_mode(&mut self, mode: SimplePresetMode) {
        self.privacy_mode = mode;
        let target = self.config.windows.target_os;
        // Preserve user's "Extras" toggles independently of the Privacy preset cards!
        let kept_extras: Vec<String> = self
            .config
            .enabled_tweak_ids
            .iter()
            .filter(|id| {
                self.catalogs
                    .tweaks
                    .iter()
                    .find(|t| &t.id == *id)
                    .map(|t| t.category == "Extras" && t.os.matches(target))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();

        match mode {
            SimplePresetMode::None => {
                self.config.enabled_tweak_ids = kept_extras;
            }
            SimplePresetMode::Recommended => {
                let mut ids: Vec<String> = self
                    .catalogs
                    .tweaks
                    .iter()
                    .filter(|t| {
                        t.category != "Extras"
                            && t.os.matches(target)
                            && t.presets.iter().any(|p| p == "recommended")
                    })
                    .map(|t| t.id.clone())
                    .collect();
                for ex in kept_extras {
                    if !ids.contains(&ex) {
                        ids.push(ex);
                    }
                }
                self.config.enabled_tweak_ids = ids;
            }
            SimplePresetMode::Custom => {
                self.config.enabled_tweak_ids.retain(|id| {
                    self.catalogs
                        .tweaks
                        .iter()
                        .find(|t| &t.id == id)
                        .map(|t| t.os.matches(target))
                        .unwrap_or(false)
                });
            }
        }
        self.preview_guide = None;
    }

    pub fn trigger_usb_scan(&mut self) {
        if self.usb_scanning {
            return;
        }
        self.usb_scanning = true;
        self.last_drive_mask = logical_drives_mask();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = list_usb_drives().map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::UsbDrives(res));
        });
    }

    pub fn trigger_hardware_scan(&mut self) {
        if self.hw_scanning {
            return;
        }
        self.hw_scanning = true;
        self.hw_error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = detect_hardware().map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::Hardware(Box::new(res)));
        });
    }

    pub fn trigger_installed_apps_scan(&mut self) {
        if self.installed_scan_running {
            return;
        }
        self.installed_scan_running = true;
        self.installed_scan_msg = None;
        let catalogs = self.catalogs.clone();
        let target_os = self.config.windows.target_os;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let found = detect_installed_catalog_apps(&catalogs, target_os);
            let _ = tx.send(BgEvent::InstalledApps(found));
        });
    }

    pub fn trigger_iso_inspection(&mut self, path: PathBuf) {
        // Edition index, ei.cfg edition, generic key and ISO languages belong to the previous ISO
        if self.iso_path.as_deref() != Some(path.as_path()) {
            self.config.windows.image_index = None;
            self.config.windows.edition_id = None;
            self.config.windows.generic_product_key = None;
            self.config.windows.iso_languages.clear();
        }
        self.iso_request_id += 1;
        let request_id = self.iso_request_id;
        self.iso_path = Some(path.clone());
        self.iso_loading = true;
        self.iso_error = None;
        self.iso_inspection = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = inspect_windows_iso(&path).map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::IsoInspected(request_id, res));
        });
    }

    pub fn start_build(&mut self, target: BuildTarget) {
        if self.building {
            return;
        }
        self.building = true;
        self.cancel_build.store(false, Ordering::Relaxed);
        self.build_progress = 0.0;
        self.build_stage = "Starting...".into();
        self.build_logs.clear();
        self.build_error = None;
        self.build_summary = None;
        self.show_guide_preview = false;

        let config = self.config.clone();
        let catalogs = self.catalogs.clone();
        let cancel = self.cancel_build.clone();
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
        self.cancel_build.store(true, Ordering::Relaxed);
    }

    pub fn selected_usb(&self) -> Option<&UsbDriveInfo> {
        let num = self.selected_usb_disk?;
        self.usb_drives.iter().find(|d| d.disk_number == num)
    }

    pub fn current_guide(&mut self) -> &GeneratedGuide {
        if let Some(ref summary) = self.build_summary {
            return &summary.guide;
        }
        if self.preview_guide.is_none() {
            self.preview_guide = Some(generate_guide(&self.config, &self.catalogs));
        }
        self.preview_guide.as_ref().unwrap()
    }

    fn poll_background(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::UsbDrives(res) => {
                    self.usb_scanning = false;
                    if let Ok(drives) = res {
                        let prev_count = self.known_usb_count;
                        self.known_usb_count = drives.len();
                        self.usb_drives = drives;

                        if let Some(sel) = self.selected_usb_disk {
                            if !self.usb_drives.iter().any(|d| d.disk_number == sel) {
                                self.selected_usb_disk = None;
                                self.confirm_wipe = false;
                                self.confirm_wipe_text.clear();
                            }
                        }
                        if self.selected_usb_disk.is_none() {
                            if let Some(first) = self.usb_drives.first() {
                                self.selected_usb_disk = Some(first.disk_number);
                            }
                        }

                        if !self.usb_drives.is_empty()
                            && (!self.hw_auto_triggered || self.usb_drives.len() > prev_count)
                        {
                            self.hw_auto_triggered = true;
                            if self.config.hardware_profile.is_none() {
                                self.trigger_hardware_scan();
                            }
                        }
                    }
                }
                BgEvent::Hardware(res) => {
                    self.hw_scanning = false;
                    match *res {
                        Ok(profile) => {
                            if !self.drivers_initialized {
                                self.config.selected_driver_ids = profile
                                    .recommended_drivers
                                    .iter()
                                    .filter(|d| d.default_selected)
                                    .map(|d| d.id.clone())
                                    .collect();
                                self.drivers_initialized = true;
                            }
                            self.config.hardware_profile = Some(profile);
                            self.preview_guide = None;
                        }
                        Err(e) => self.hw_error = Some(e),
                    }
                }
                BgEvent::InstalledApps(found_ids) => {
                    self.installed_scan_running = false;
                    let total_found = found_ids.len();
                    for id in found_ids {
                        if !self.config.selected_software_ids.contains(&id) {
                            self.config.selected_software_ids.push(id);
                        }
                    }
                    self.installed_scan_msg = Some(if total_found == 0 {
                        "No apps from our catalog were found installed on this PC.".into()
                    } else {
                        format!(
                            "Detected {total_found} installed app(s) on this PC and checked them automatically."
                        )
                    });
                }
                BgEvent::IsoInspected(request_id, _) if request_id != self.iso_request_id => {
                    // Outdated result of an earlier ISO selection: ignore
                }
                BgEvent::IsoInspected(_, res) => {
                    self.iso_loading = false;
                    match res {
                        Ok(info) => {
                            if let Some(detected) = info.detected_os {
                                self.set_target_os(detected);
                            }
                            self.config
                                .windows
                                .sync_ui_language_with_iso(&info.available_languages);
                            self.iso_inspection = Some(info);
                            self.preview_guide = None;
                        }
                        Err(e) => {
                            self.iso_error = Some(e);
                            self.iso_inspection = None;
                        }
                    }
                }
                BgEvent::BuildProgress(prog) => {
                    self.build_progress = prog.fraction;
                    self.build_stage = prog.stage;
                    self.build_logs.push(prog.log_line);
                }
                BgEvent::BuildFinished(res) => {
                    self.building = false;
                    match *res {
                        Ok(summary) => {
                            self.build_progress = 1.0;
                            self.build_stage = "Done!".into();
                            self.build_summary = Some(summary);
                        }
                        Err(e) => {
                            self.build_error = Some(e);
                            self.show_build_logs = true;
                        }
                    }
                }
            }
        }

        // Silent Win32 bitmask check (~1 microsecond): only run USB scan on real plug/unplug
        if self.step == WizardStep::Start
            && !self.building
            && !self.usb_scanning
            && self.last_mask_check.elapsed() >= Duration::from_millis(800)
        {
            self.last_mask_check = Instant::now();
            let current_mask = logical_drives_mask();
            if current_mask != self.last_drive_mask {
                self.last_drive_mask = current_mask;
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
                    self.status_banner = Some((
                        format!("Profile saved securely (password redacted): {}", path.display()),
                        false,
                    ));
                }
                Err(e) => {
                    self.status_banner = Some((format!("Failed to save profile: {e}"), true));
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
                    // Keep THIS PC's hardware scan; a profile saved elsewhere must not override it
                    let mut cfg = cfg.with_local_hardware(self.config.hardware_profile.take());
                    if let Some(ref iso) = self.iso_inspection {
                        cfg.windows
                            .sync_ui_language_with_iso(&iso.available_languages);
                    }
                    let needs_scan = cfg.hardware_profile.is_none();
                    self.bloat_mode = if cfg.remove_bloatware_ids.is_empty() {
                        SimplePresetMode::None
                    } else {
                        SimplePresetMode::Custom
                    };
                    self.privacy_mode = if cfg.enabled_tweak_ids.is_empty() {
                        SimplePresetMode::None
                    } else {
                        SimplePresetMode::Custom
                    };
                    self.config = cfg;
                    self.preview_guide = None;
                    if needs_scan {
                        self.trigger_hardware_scan();
                    }
                    self.status_banner = Some((
                        format!("Profile loaded: {}", path.display()),
                        false,
                    ));
                }
                Err(e) => {
                    self.status_banner = Some((format!("Failed to load profile: {e}"), true));
                }
            }
        }
    }

    fn elevation_handover_path() -> PathBuf {
        std::env::temp_dir().join(ELEVATION_HANDOVER_FILE)
    }

    pub fn relaunch_as_admin(&mut self, ctx: &egui::Context) {
        // If we are still on the initial Admin modal before any user edits, launch fresh
        // so the elevated window keeps Recommended presets & auto-initializes drivers cleanly.
        // The hand-over file keeps the password on purpose (otherwise the elevated window would
        // silently build a stick with a password-less account). It only lives until the elevated
        // instance has read it (`--consume-profile`) or the UAC prompt fails.
        let mut handover_file = None;
        let args = if !self.admin_prompt_dismissed && self.step == WizardStep::Start {
            Vec::new()
        } else {
            let temp_profile = Self::elevation_handover_path();
            if let Err(e) = self.config.save_to_file(&temp_profile) {
                // Without the hand-over file the elevated window would silently start with
                // defaults and drop all of the user's settings, so do not relaunch at all.
                let _ = std::fs::remove_file(&temp_profile);
                let msg = format!(
                    "Could not hand over your settings to the Administrator window ({e}). Restart as Administrator was cancelled."
                );
                self.admin_relaunch_error = Some(msg.clone());
                self.status_banner = Some((msg, true));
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
                self.admin_relaunch_error = Some(msg.clone());
                self.status_banner = Some((msg, true));
            }
        }
    }

    fn render_admin_required_modal(&mut self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();

        // Dimmed backdrop that blocks clicks to the underlying wizard
        egui::Area::new(egui::Id::new("admin_required_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(8, 12, 20, 205),
                );
            });

        // Centered modal card
        egui::Area::new(egui::Id::new("admin_required_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let card = egui::Frame::none()
                    .fill(theme::CARD_BG)
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(251, 191, 36, 175)))
                    .rounding(Rounding::same(16.0))
                    .inner_margin(egui::Margin::symmetric(32.0, 26.0))
                    .shadow(egui::epaint::Shadow {
                        offset: Vec2::new(0.0, 12.0),
                        blur: 32.0,
                        spread: 4.0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                    });

                card.show(ui, |ui| {
                    ui.set_max_width(440.0);
                    ui.set_min_width(420.0);

                    ui.vertical_centered(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::new(62.0, 62.0), egui::Sense::hover());
                        widgets::paint_admin_shield_icon(ui.painter(), icon_rect);

                        ui.add_space(12.0);
                        ui.label(
                            egui::RichText::new("Administrator Privileges Required")
                                .size(20.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );

                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "Bootstick Maker needs to run as Administrator to format and partition your USB drive, mount Windows ISOs, and export PC drivers.",
                            )
                            .size(13.5)
                            .color(TEXT_MUTED),
                        );

                        if let Some(err) = self.admin_relaunch_error.clone() {
                            ui.add_space(12.0);
                            theme::banner_frame(Color32::from_rgb(65, 22, 26), DANGER).show(
                                ui,
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(err)
                                            .small()
                                            .color(Color32::from_rgb(255, 195, 195)),
                                    );
                                },
                            );
                        }

                        ui.add_space(18.0);
                        if widgets::primary_glow_button(ui, "Restart as Administrator", true)
                            .clicked()
                        {
                            self.admin_relaunch_error = None;
                            self.relaunch_as_admin(ctx);
                        }

                        ui.add_space(10.0);
                        let dismiss = ui.add(
                            egui::Button::new(
                                egui::RichText::new("Continue in Preview Mode (cannot create USB)")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            )
                            .frame(false),
                        );
                        if dismiss.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if dismiss.clicked() {
                            self.admin_prompt_dismissed = true;
                        }
                    });
                });
            });
    }
}

impl eframe::App for BootstickApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background();

        if self.building
            || self.usb_scanning
            || self.hw_scanning
            || self.iso_loading
            || self.installed_scan_running
        {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else if self.step == WizardStep::Start {
            ctx.request_repaint_after(Duration::from_millis(800));
        }

        // Top Header + Horizontal Stepper (clean mockup look, no sidebar!)
        egui::TopBottomPanel::top("header_panel")
            .frame(
                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .inner_margin(egui::Margin::symmetric(24.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Stylized USB logo
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::new(38.0, 38.0), egui::Sense::hover());
                    widgets::paint_usb_icon(ui.painter(), icon_rect, true);
                    ui.add_space(6.0);

                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Bootstick Maker")
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Create your automated Windows bootable USB drive in minutes",
                            )
                            .size(12.5)
                            .color(TEXT_MUTED),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(4.0);
                        ui.menu_button(
                            egui::RichText::new("Profile  v").size(13.0),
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

                        ui.add_space(6.0);
                        if self.elevated {
                            widgets::status_pill(
                                ui,
                                "Admin Active",
                                SUCCESS,
                                Color32::from_rgba_unmultiplied(52, 211, 153, 24),
                                Color32::from_rgba_unmultiplied(52, 211, 153, 120),
                                28.0,
                            );
                        } else if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Run as Admin")
                                        .small()
                                        .strong()
                                        .color(WARNING),
                                )
                                .fill(Color32::from_rgba_unmultiplied(251, 191, 36, 20))
                                .stroke(Stroke::new(1.0_f32, WARNING))
                                .rounding(Rounding::same(14.0))
                                .min_size(Vec2::new(104.0, 28.0)),
                            )
                            .on_hover_text("Required to format the USB drive and export PC drivers.")
                            .clicked()
                        {
                            self.relaunch_as_admin(ctx);
                        }
                    });
                });

                ui.add_space(12.0);

                // Clean 5-Step Progress Pill Bar
                ui.horizontal(|ui| {
                    let count = WizardStep::ALL.len() as f32;
                    let pill_w = ((ui.available_width() - (count - 1.0) * 8.0) / count).max(110.0);

                    for step in WizardStep::ALL {
                        let is_current = self.step == step;
                        let is_done = step.index() < self.step.index();

                        let fill = if is_current {
                            Color32::from_rgba_unmultiplied(56, 189, 248, 35)
                        } else if is_done {
                            Color32::from_rgba_unmultiplied(52, 211, 153, 18)
                        } else {
                            Color32::from_rgb(24, 32, 48)
                        };

                        let stroke = if is_current {
                            Stroke::new(1.4_f32, CYAN)
                        } else if is_done {
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(52, 211, 153, 95))
                        } else {
                            Stroke::new(1.0_f32, CARD_BORDER)
                        };

                        let text_col = if is_current {
                            Color32::WHITE
                        } else if is_done {
                            SUCCESS
                        } else {
                            TEXT_MUTED
                        };

                        let btn = egui::Button::new(
                            egui::RichText::new(step.short_title())
                                .size(13.0)
                                .strong()
                                .color(text_col),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(pill_w, 32.0));

                        let resp = ui.add_enabled(!self.building, btn);
                        if !self.building && resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.step = step;
                            self.preview_guide = None;
                        }
                    }
                });
            });

        // Clean Bottom Action Bar (matches mockup footer!)
        egui::TopBottomPanel::bottom("footer_panel")
            .frame(
                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                    .inner_margin(egui::Margin::symmetric(24.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Left compact live summary
                    let prog_count =
                        self.config.selected_software_ids.len() + self.config.custom_software.len();
                    let drv_count = self.config.selected_driver_ids.len();
                    let status_text = if self.building {
                        format!(
                            "Running in background (takes a few minutes): {} ({:.0}%)",
                            self.build_stage,
                            self.build_progress * 100.0
                        )
                    } else if self.step == WizardStep::Create && self.build_summary.is_some() {
                        "Bootstick ready — reinstall guide generated".into()
                    } else {
                        format!(
                            "{}  ·  {} Apps  ·  {} Drivers  ·  Step {} of 5",
                            self.config.windows.target_os.short_name(),
                            prog_count,
                            drv_count,
                            self.step.index() + 1
                        )
                    };
                    ui.label(egui::RichText::new(status_text).size(13.0).color(TEXT_MUTED));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(next) = self.step.next() {
                            if widgets::primary_glow_button(ui, "Next ->", !self.building).clicked()
                            {
                                self.step = next;
                                self.preview_guide = None;
                            }
                        }

                        if let Some(prev) = self.step.prev() {
                            ui.add_space(6.0);
                            if widgets::secondary_button(ui, "<- Back", !self.building).clicked()
                            {
                                self.step = prev;
                            }
                        }
                    });
                });
            });

        // Main Centered Content Area
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(28.0, 18.0)),
            )
            .show(ctx, |ui| {
                if let Some((msg, is_err)) = self.status_banner.clone() {
                    let (bg, border, txt) = if is_err {
                        (
                            Color32::from_rgb(65, 22, 26),
                            DANGER,
                            Color32::from_rgb(255, 195, 195),
                        )
                    } else {
                        (
                            Color32::from_rgb(18, 52, 38),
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
                                    if ui.small_button("x").clicked() {
                                        self.status_banner = None;
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(10.0);
                }

                egui::ScrollArea::vertical()
                    .id_salt(("wizard_scroll", self.step.index()))
                    .show(ui, |ui| match self.step {
                        WizardStep::Start => views::step1_start::render(self, ui),
                        WizardStep::Software => views::step2_software::render(self, ui),
                        WizardStep::Account => views::step3_account::render(self, ui),
                        WizardStep::Tuning => views::step4_tuning::render(self, ui),
                        WizardStep::Create => views::step5_create::render(self, ui, ctx),
                    });
            });

        // Prominent centered prompt when launched without Administrator privileges
        if !self.elevated && !self.admin_prompt_dismissed {
            self.render_admin_required_modal(ctx);
        }
    }
}
