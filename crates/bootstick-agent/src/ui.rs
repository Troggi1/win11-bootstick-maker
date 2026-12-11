use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, Pos2, Rect, Rounding, Stroke, Vec2,
    Visuals,
};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;

use crate::locator::AgentPaths;
use crate::report::{TaskRecord, TaskStatus};
use crate::tasks::{run_first_logon, AgentEvent};

const BG_HEADER: Color32 = Color32::from_rgb(17, 21, 29); // #11151d
const BG_CANVAS: Color32 = Color32::from_rgb(25, 31, 42); // #191f2a
const BG_ROW: Color32 = Color32::from_rgb(33, 41, 56); // #212938
const BORDER_SUBTLE: Color32 = Color32::from_rgb(44, 54, 72); // #2c3648
const ACCENT: Color32 = Color32::from_rgb(59, 130, 246); // #3b82f6
const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);
const SUCCESS: Color32 = Color32::from_rgb(52, 211, 153);
const WARNING: Color32 = Color32::from_rgb(245, 158, 11);
const DANGER: Color32 = Color32::from_rgb(239, 68, 68);

pub struct AgentGuiApp {
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    tasks: Vec<TaskRecord>,
    logs: Vec<String>,
    rx: Option<Receiver<AgentEvent>>,
    running: bool,
    network_warning: Option<String>,
    report_path: Option<PathBuf>,
    show_logs: bool,
    /// Set once the window was checked against the monitor (first frame with monitor info).
    window_fitted: bool,
}

/// Height reserved for the Windows taskbar (48 px at 100 % plus a little room).
const TASKBAR_RESERVE: f32 = 56.0;
const SCREEN_MARGIN: f32 = 8.0;
const MIN_INNER_SIZE: Vec2 = Vec2::new(560.0, 420.0);

/// If the window does not fit into the monitor's work area (e.g. 1024x768 on the Microsoft Basic
/// Display Adapter before GPU drivers, where the bottom buttons ended up behind the taskbar),
/// returns a smaller inner size and a centered top-left position that keep it fully visible.
fn fit_window_to_work_area(outer: Rect, inner_size: Vec2, monitor: Vec2) -> Option<(Vec2, Pos2)> {
    let work = Vec2::new(monitor.x, monitor.y - TASKBAR_RESERVE);
    if outer.max.x <= work.x && outer.max.y <= work.y && outer.min.x >= 0.0 && outer.min.y >= 0.0 {
        return None;
    }
    let chrome = (outer.size() - inner_size).max(Vec2::ZERO);
    let max_inner = Vec2::new(
        (work.x - chrome.x - 2.0 * SCREEN_MARGIN).max(MIN_INNER_SIZE.x),
        (work.y - chrome.y - 2.0 * SCREEN_MARGIN).max(MIN_INNER_SIZE.y),
    );
    let new_inner = inner_size.min(max_inner);
    let new_outer = new_inner + chrome;
    let pos = Pos2::new(
        ((work.x - new_outer.x) / 2.0).max(0.0),
        ((work.y - new_outer.y) / 2.0).max(0.0),
    );
    Some((new_inner, pos))
}

impl AgentGuiApp {
    pub fn new(
        paths: AgentPaths,
        config: SetupConfig,
        catalogs: CatalogBundle,
        dry_run: bool,
        initial_log: Option<String>,
    ) -> Self {
        let mut logs = Vec::new();
        if let Some(line) = initial_log {
            logs.push(line);
        }
        let mut app = Self {
            paths,
            config,
            catalogs,
            dry_run,
            tasks: Vec::new(),
            logs,
            rx: None,
            running: false,
            network_warning: None,
            report_path: None,
            show_logs: false,
            window_fitted: false,
        };
        app.start_worker(None);
        app
    }

    fn start_worker(&mut self, retry_from: Option<Vec<TaskRecord>>) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.running = true;
        self.network_warning = None;

        let paths = self.paths.clone();
        let config = self.config.clone();
        let catalogs = self.catalogs.clone();
        let dry_run = self.dry_run;

        std::thread::spawn(move || {
            run_first_logon(
                &paths,
                &config,
                &catalogs,
                dry_run,
                retry_from.as_deref(),
                &tx,
            );
        });
    }

    fn poll_events(&mut self) {
        let mut finished = false;
        if let Some(ref rx) = self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    AgentEvent::InitTasks(list) => self.tasks = list,
                    AgentEvent::TaskUpdated { id, status, detail } => {
                        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
                            t.status = status;
                            t.detail = detail;
                        }
                    }
                    AgentEvent::Log(line) => self.logs.push(line),
                    AgentEvent::NeedNetwork { message } => self.network_warning = Some(message),
                    AgentEvent::Finished { report_path } => {
                        self.report_path = report_path;
                        finished = true;
                    }
                }
            }
        }
        if finished {
            self.running = false;
            self.rx = None;
        }
    }
}

impl eframe::App for AgentGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        if !self.window_fitted {
            let (monitor, outer, inner) = ctx.input(|i| {
                let vp = i.viewport();
                (vp.monitor_size, vp.outer_rect, vp.inner_rect)
            });
            if let (Some(monitor), Some(outer), Some(inner)) = (monitor, outer, inner) {
                self.window_fitted = true;
                if let Some((size, pos)) = fit_window_to_work_area(outer, inner.size(), monitor) {
                    if size != inner.size() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                }
            }
        }
        if self.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }

        let total = self.tasks.len().max(1);
        let completed = self
            .tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    TaskStatus::Success | TaskStatus::Skipped | TaskStatus::Failed
                )
            })
            .count();
        let failed_ids: Vec<String> = self
            .tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .map(|t| t.id.clone())
            .collect();

        egui::TopBottomPanel::top("agent_header")
            .frame(
                egui::Frame::none()
                    .fill(BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Bootstick — Automatic PC Setup")
                            .size(19.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    if self.dry_run {
                        ui.label(
                            egui::RichText::new("[DRY-RUN]")
                                .size(12.5)
                                .color(WARNING)
                                .strong(),
                        );
                    }
                });
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{}  ·  PC: {}",
                        self.config.windows.target_os.display_name(),
                        self.config.windows.computer_name
                    ))
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(10.0);

                let progress = completed as f32 / total as f32;
                let bar_text = if self.running {
                    format!("Setting up your PC... ({completed}/{total})")
                } else if failed_ids.is_empty() {
                    "Setup completed successfully!".into()
                } else {
                    format!(
                        "Completed with {} notice(s)/error(s) ({completed}/{total})",
                        failed_ids.len()
                    )
                };
                ui.add(
                    egui::ProgressBar::new(progress)
                        .fill(if !self.running && failed_ids.is_empty() {
                            Color32::from_rgb(34, 154, 112)
                        } else {
                            ACCENT
                        })
                        .rounding(Rounding::same(5.0))
                        .desired_height(22.0)
                        .animate(self.running)
                        .text(egui::RichText::new(bar_text).color(Color32::WHITE).strong()),
                );
            });

        egui::TopBottomPanel::bottom("agent_footer")
            .frame(
                egui::Frame::none()
                    .fill(BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(20.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.show_logs, "Show log");

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.running {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Close")
                                            .color(Color32::WHITE)
                                            .strong(),
                                    )
                                    .fill(ACCENT)
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(82.0, 30.0)),
                                )
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if let Some(ref report) = self.report_path {
                                if ui
                                    .add(
                                        egui::Button::new("Open Setup Report")
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(130.0, 30.0)),
                                    )
                                    .clicked()
                                {
                                    let _ = open::that(report);
                                }
                            }
                            if !failed_ids.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new("Retry Failed")
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(100.0, 30.0)),
                                    )
                                    .clicked()
                            {
                                self.start_worker(Some(self.tasks.clone()));
                            }
                        } else {
                            ui.spinner();
                            ui.label(
                                egui::RichText::new("Please do not unplug the USB drive yet...")
                                    .size(12.5)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_CANVAS)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
                if let Some(ref warn) = self.network_warning {
                    egui::Frame::none()
                        .fill(Color32::from_rgb(52, 38, 16))
                        .stroke(Stroke::new(1.0_f32, WARNING))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                egui::RichText::new(format!("Network Notice: {warn}"))
                                    .color(Color32::from_rgb(255, 224, 150)),
                            );
                        });
                    ui.add_space(10.0);
                }

                egui::ScrollArea::vertical()
                    .id_salt("tasks_scroll")
                    .max_height(if self.show_logs { 250.0 } else { 420.0 })
                    .show(ui, |ui| {
                        for task in &self.tasks {
                            egui::Frame::none()
                                .fill(BG_ROW)
                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(Rounding::same(6.0))
                                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (badge, color) = match task.status {
                                            TaskStatus::Success => ("[OK]", SUCCESS),
                                            TaskStatus::Skipped => ("[SKIPPED]", TEXT_MUTED),
                                            TaskStatus::Running => (
                                                "[RUNNING]",
                                                Color32::from_rgb(147, 197, 253),
                                            ),
                                            TaskStatus::Failed => ("[FAILED]", DANGER),
                                            TaskStatus::Pending => (
                                                "[PENDING]",
                                                Color32::from_rgb(100, 116, 139),
                                            ),
                                        };
                                        ui.label(
                                            egui::RichText::new(badge)
                                                .color(color)
                                                .strong()
                                                .monospace()
                                                .size(12.0),
                                        );
                                        ui.label(
                                            egui::RichText::new(&task.label)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            egui::RichText::new(&task.category)
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                    });
                                    if !task.detail.is_empty() {
                                        ui.label(
                                            egui::RichText::new(&task.detail)
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                });
                            ui.add_space(5.0);
                        }
                    });

                if self.show_logs {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Details / Log")
                            .size(12.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);
                    egui::Frame::none()
                        .fill(BG_HEADER)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(8.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("log_scroll")
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for line in &self.logs {
                                        ui.label(
                                            egui::RichText::new(line)
                                                .monospace()
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                });
                        });
                }
            });
    }
}

fn apply_agent_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut loaded_any = false;
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".into(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe_ui".into());
        }
        loaded_any = true;
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".into(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, "consolas".into());
        }
        loaded_any = true;
    }
    if loaded_any {
        ctx.set_fonts(fonts);
    }

    let mut visuals = Visuals::dark();
    visuals.window_fill = BG_CANVAS;
    visuals.panel_fill = BG_CANVAS;
    visuals.faint_bg_color = BG_ROW;
    visuals.extreme_bg_color = BG_HEADER;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 47, 64);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(56, 68, 92));
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(47, 58, 79);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    // Lock theme to Dark so a fresh Windows 11 Light Mode session never switches the agent to light.
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals);
}

fn build_agent_window_icon() -> egui::IconData {
    let w = 32u32;
    let h = 32u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    let set_px = |buf: &mut [u8], x: u32, y: u32, col: [u8; 4]| {
        if x < w && y < h {
            let i = ((y * w + x) * 4) as usize;
            buf[i..i + 4].copy_from_slice(&col);
        }
    };

    let bg = [17, 21, 29, 255];
    let border = [59, 130, 246, 255];
    for y in 0..h {
        for x in 0..w {
            let dx = if x < 5 { 5 - x } else { x.saturating_sub(26) };
            let dy = if y < 5 { 5 - y } else { y.saturating_sub(26) };
            let dist2 = dx * dx + dy * dy;
            if dist2 <= 25 {
                let is_edge = x == 0 || y == 0 || x == 31 || y == 31 || dist2 >= 18;
                set_px(&mut rgba, x, y, if is_edge { border } else { bg });
            }
        }
    }

    let metal = [203, 213, 225, 255];
    let pin = [33, 41, 56, 255];
    for y in 4..11 {
        for x in 11..21 {
            let is_pin = (y == 6 || y == 7) && ((x == 13 || x == 14) || (x == 17 || x == 18));
            set_px(&mut rgba, x, y, if is_pin { pin } else { metal });
        }
    }

    let body = [37, 74, 130, 255];
    let led = [147, 197, 253, 255];
    for y in 11..27 {
        for x in 8..24 {
            if (y == 11 || y == 26) && (x == 8 || x == 23) {
                continue;
            }
            let edge = x == 8 || x == 23 || y == 11 || y == 26;
            let in_led = (14..=17).contains(&x) && (17..=20).contains(&y);
            let col = if in_led {
                led
            } else if edge {
                border
            } else {
                body
            };
            set_px(&mut rgba, x, y, col);
        }
    }

    egui::IconData {
        rgba,
        width: w,
        height: h,
    }
}

fn build_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{wgpu, WgpuConfiguration, WgpuSetup};
    let mut cfg = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew {
        supported_backends,
        power_preference,
        ..
    } = &mut cfg.wgpu_setup
    {
        *supported_backends = wgpu::Backends::DX12;
        *power_preference = wgpu::PowerPreference::None;
    }
    cfg
}

pub fn launch_agent_ui(
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
) -> Result<(), String> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: build_wgpu_options(),
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 580.0])
            .with_min_inner_size([560.0, 420.0])
            .with_title("Bootstick — Automatic PC Setup")
            .with_icon(build_agent_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Bootstick Automatic Setup",
        options,
        Box::new(move |cc| {
            apply_agent_theme(&cc.egui_ctx);
            let adapter_line = cc.wgpu_render_state.as_ref().map(|rs| {
                let info = rs.adapter.get_info();
                format!(
                    "GUI renderer: wgpu {:?} — '{}' ({:?})",
                    info.backend, info.name, info.device_type
                )
            });
            if let Some(ref line) = adapter_line {
                if !dry_run {
                    let _ = std::fs::create_dir_all(&paths.work_dir);
                    let _ = std::fs::write(paths.work_dir.join("agent_gui.log"), format!("{line}\n"));
                }
            }
            Ok(Box::new(AgentGuiApp::new(
                paths,
                config,
                catalogs,
                dry_run,
                adapter_line,
            )))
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

    #[test]
    fn moves_window_above_taskbar_on_1024x768() {
        // VM test: 760x580 inner + ~31 px title bar placed at y=131 -> bottom behind the taskbar
        let outer = rect(140.0, 131.0, 762.0, 612.0);
        let (size, pos) =
            fit_window_to_work_area(outer, Vec2::new(760.0, 580.0), Vec2::new(1024.0, 768.0))
                .expect("window must be refitted");
        assert_eq!(size, Vec2::new(760.0, 580.0)); // still fits, only moved
        assert!(pos.y + 612.0 <= 768.0 - TASKBAR_RESERVE);
        assert!(pos.x >= 0.0 && pos.x + 762.0 <= 1024.0);
    }

    #[test]
    fn shrinks_window_on_tiny_screens_and_leaves_fitting_windows_alone() {
        let outer = rect(0.0, 0.0, 762.0, 612.0);
        let (size, pos) =
            fit_window_to_work_area(outer, Vec2::new(760.0, 580.0), Vec2::new(800.0, 600.0))
                .expect("must shrink");
        assert!(size.y + 32.0 <= 600.0 - TASKBAR_RESERVE);
        assert!(size.x >= MIN_INNER_SIZE.x && size.y >= MIN_INNER_SIZE.y);
        assert_eq!(pos.y, 0.0_f32.max(pos.y));

        // Already fully visible on a large monitor -> untouched
        assert!(fit_window_to_work_area(
            rect(400.0, 200.0, 762.0, 612.0),
            Vec2::new(760.0, 580.0),
            Vec2::new(1920.0, 1080.0)
        )
        .is_none());
    }
}
