//! Interactive dark-mode progress window for `bootstick-agent --phase first-logon`,
//! rendered with `eframe`/`wgpu` (DX12) and automatically fitted above the taskbar on low-res screens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{
    self, pos2, vec2, Color32, FontData, FontDefinitions, FontFamily, Pos2, Rect, RichText,
    Rounding, Stroke, Vec2, Visuals,
};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::render_usb_icon_rgba;

use crate::locator::AgentPaths;
use crate::report::{TaskRecord, TaskStatus};
use crate::tasks::{apply_task_update, run_first_logon, AgentEvent};

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
fn rt(t: impl Into<String>, sz: f32, col: Color32) -> RichText {
    RichText::new(t).size(sz).color(col)
}

const BG_HEADER: Color32 = rgb(17, 21, 29);
const BG_CANVAS: Color32 = rgb(25, 31, 42);
const BG_ROW: Color32 = rgb(33, 41, 56);
const BORDER_SUBTLE: Color32 = rgb(44, 54, 72);
const ACCENT: Color32 = rgb(59, 130, 246);
const TEXT_PRIMARY: Color32 = rgb(241, 245, 249);
const TEXT_MUTED: Color32 = rgb(148, 163, 184);
const SUCCESS: Color32 = rgb(52, 211, 153);
const WARNING: Color32 = rgb(245, 158, 11);
const DANGER: Color32 = rgb(239, 68, 68);
/// Height reserved for the Windows taskbar (48 px at 100 % plus a little room).
const TASKBAR_RESERVE: f32 = 56.0;
const MIN_INNER: Vec2 = vec2(560.0, 420.0);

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

fn frame_box(fill: Color32, border: Color32, r: f32, px: f32, py: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(r))
        .inner_margin(egui::Margin::symmetric(px, py))
}

/// Live progress window shown during `first-logon` with task statuses, log viewer,
/// close protection while running, and "Retry Failed" / "Open Setup Report" actions.
pub struct AgentGuiApp {
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
    tasks: Vec<TaskRecord>,
    logs: Vec<String>,
    rx: Option<Receiver<AgentEvent>>,
    running: bool,
    /// Set by "Stop Setup"; the worker finishes the current step and then stops.
    cancel: Arc<AtomicBool>,
    worker_crashed: bool,
    close_blocked_notice: bool,
    network_warning: Option<String>,
    report_path: Option<PathBuf>,
    show_logs: bool,
    /// Set once the window was checked against the monitor (first frame with monitor info).
    window_fitted: bool,
}

impl AgentGuiApp {
    pub fn new(
        paths: AgentPaths,
        config: SetupConfig,
        catalogs: CatalogBundle,
        dry_run: bool,
        init_log: Option<String>,
    ) -> Self {
        let mut app = Self {
            paths,
            config,
            catalogs,
            dry_run,
            tasks: Vec::new(),
            logs: init_log.into_iter().collect(),
            rx: None,
            running: false,
            cancel: Arc::default(),
            worker_crashed: false,
            close_blocked_notice: false,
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
        (
            self.running,
            self.worker_crashed,
            self.close_blocked_notice,
            self.network_warning,
        ) = (true, false, false, None);
        let (p, c, cat, dry) = (
            self.paths.clone(),
            self.config.clone(),
            self.catalogs.clone(),
            self.dry_run,
        );
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            run_first_logon(&p, &c, &cat, dry, retry_from.as_deref(), &cancel, &tx)
        });
    }

    fn poll_events(&mut self) {
        let mut done = false;
        if let Some(ref rx) = self.rx {
            loop {
                match rx.try_recv() {
                    Ok(AgentEvent::InitTasks(l)) => self.tasks = l,
                    Ok(AgentEvent::TaskUpdated {
                        id,
                        status,
                        detail,
                        restart_recommended,
                    }) => {
                        apply_task_update(&mut self.tasks, &id, status, detail, restart_recommended)
                    }
                    Ok(AgentEvent::Log(l)) => self.logs.push(l),
                    Ok(AgentEvent::NeedNetwork { message }) => self.network_warning = Some(message),
                    Ok(AgentEvent::Finished { report_path }) => {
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
            self.running = false;
            self.close_blocked_notice = false;
            self.rx = None;
        }
    }
}

impl eframe::App for AgentGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        if !self.window_fitted {
            if let (Some(mon), Some(out), Some(inn)) = ctx.input(|i| {
                (
                    i.viewport().monitor_size,
                    i.viewport().outer_rect,
                    i.viewport().inner_rect,
                )
            }) {
                self.window_fitted = true;
                if let Some((sz, pos)) = fit_window_to_work_area(out, inn.size(), mon) {
                    if sz != inn.size() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                }
            }
        }
        if self.running {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_blocked_notice = true;
            }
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
        let unfinished = self
            .tasks
            .iter()
            .filter(|t| !matches!(t.status, TaskStatus::Success | TaskStatus::Skipped))
            .count();
        let stopping = self.cancel.load(Ordering::Relaxed);
        let all_ok = !self.running && !self.worker_crashed && unfinished == 0;

        egui::TopBottomPanel::top("agent_header")
            .frame(frame_box(BG_HEADER, BORDER_SUBTLE, 0.0, 20.0, 14.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(rt("Bootstick — Automatic PC Setup", 19.0, TEXT_PRIMARY).strong());
                    if self.dry_run {
                        ui.label(rt("[DRY-RUN]", 12.5, WARNING).strong());
                    }
                });
                ui.add_space(2.0);
                ui.label(rt(
                    format!(
                        "{}  ·  PC: {}",
                        self.config.windows.target_os.display_name(),
                        self.config.windows.computer_name
                    ),
                    12.5,
                    TEXT_MUTED,
                ));
                ui.add_space(10.0);
                let txt = if self.running && stopping {
                    "Stopping after the current step...".into()
                } else if self.running {
                    format!("Setting up your PC... ({completed}/{total})")
                } else if self.worker_crashed {
                    "Setup stopped unexpectedly — see log for details".into()
                } else if unfinished == 0 {
                    "Setup completed successfully!".into()
                } else if stopping {
                    format!("Setup stopped — {unfinished} step(s) not completed")
                } else {
                    format!("Completed with {unfinished} notice(s)/error(s) ({completed}/{total})")
                };
                ui.add(
                    egui::ProgressBar::new(completed as f32 / total as f32)
                        .fill(if all_ok {
                            rgb(34, 154, 112)
                        } else if self.worker_crashed {
                            DANGER
                        } else {
                            ACCENT
                        })
                        .rounding(Rounding::same(5.0))
                        .desired_height(22.0)
                        .animate(self.running)
                        .text(RichText::new(txt).color(Color32::WHITE).strong()),
                );
            });

        egui::TopBottomPanel::bottom("agent_footer")
            .frame(frame_box(BG_HEADER, BORDER_SUBTLE, 0.0, 20.0, 10.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.show_logs, "Show log");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn = |l: &str, w: f32| {
                            egui::Button::new(l)
                                .rounding(Rounding::same(6.0))
                                .min_size(vec2(w, 30.0))
                        };
                        if !self.running {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Close").color(Color32::WHITE).strong(),
                                    )
                                    .fill(ACCENT)
                                    .rounding(Rounding::same(6.0))
                                    .min_size(vec2(82.0, 30.0)),
                                )
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if let Some(ref rep) = self.report_path {
                                if ui.add(btn("Open Setup Report", 130.0)).clicked() {
                                    let _ = open::that(rep);
                                }
                            }
                            let retry_label = if stopping {
                                "Continue Setup"
                            } else {
                                "Retry Failed"
                            };
                            if (unfinished > 0 || self.worker_crashed)
                                && ui.add(btn(retry_label, 100.0)).clicked()
                            {
                                self.start_worker(
                                    (!self.tasks.is_empty()).then(|| self.tasks.clone()),
                                );
                            }
                        } else {
                            let stop = ui.add_enabled(!stopping, btn("Stop Setup", 90.0));
                            if stop
                                .on_hover_text("Finishes the current step, then stops. Steps that are already done stay in place.")
                                .clicked()
                            {
                                self.cancel.store(true, Ordering::Relaxed);
                            }
                            ui.spinner();
                            let (msg, col) = if stopping {
                                (
                                    "Finishing the current step so no app is left half-installed...",
                                    WARNING,
                                )
                            } else if self.close_blocked_notice {
                                (
                                    "Setup is still running — click 'Stop Setup' to end it early.",
                                    WARNING,
                                )
                            } else {
                                ("Please do not unplug the USB drive yet...", TEXT_MUTED)
                            };
                            ui.label(rt(msg, 12.5, col));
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
                if let Some(ref w) = self.network_warning {
                    frame_box(rgb(52, 38, 16), WARNING, 6.0, 12.0, 8.0).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("Network Notice: {w}")).color(rgb(255, 224, 150)),
                        );
                    });
                    ui.add_space(10.0);
                }
                let avail = ui.available_height();
                let tasks_h = if self.show_logs {
                    (avail * 0.55).max(100.0)
                } else {
                    avail.max(120.0)
                };
                egui::ScrollArea::vertical()
                    .id_salt("tasks_scroll")
                    .max_height(tasks_h)
                    .show(ui, |ui| {
                        for t in &self.tasks {
                            frame_box(BG_ROW, BORDER_SUBTLE, 6.0, 12.0, 8.0).show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (badge, col) = match t.status {
                                        TaskStatus::Success => ("[OK]", SUCCESS),
                                        TaskStatus::Skipped => ("[SKIPPED]", TEXT_MUTED),
                                        TaskStatus::Running => ("[RUNNING]", rgb(147, 197, 253)),
                                        TaskStatus::Failed => ("[FAILED]", DANGER),
                                        TaskStatus::Pending => ("[PENDING]", rgb(100, 116, 139)),
                                    };
                                    ui.label(rt(badge, 12.0, col).strong().monospace());
                                    ui.label(RichText::new(&t.label).strong().color(TEXT_PRIMARY));
                                    ui.label(RichText::new(&t.category).small().color(TEXT_MUTED));
                                });
                                if !t.detail.is_empty() {
                                    ui.label(RichText::new(&t.detail).small().color(TEXT_MUTED));
                                }
                            });
                            ui.add_space(5.0);
                        }
                    });
                if self.show_logs {
                    ui.add_space(8.0);
                    ui.label(rt("Details / Log", 12.5, TEXT_PRIMARY).strong());
                    ui.add_space(4.0);
                    frame_box(BG_HEADER, BORDER_SUBTLE, 6.0, 8.0, 8.0).show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("log_scroll")
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for line in &self.logs {
                                    ui.label(
                                        RichText::new(line).monospace().small().color(TEXT_MUTED),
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
    let mut loaded = false;
    for (p, k, fam) in [
        (
            r"C:\Windows\Fonts\segoeui.ttf",
            "segoe_ui",
            FontFamily::Proportional,
        ),
        (
            r"C:\Windows\Fonts\consola.ttf",
            "consolas",
            FontFamily::Monospace,
        ),
    ] {
        if let Ok(b) = std::fs::read(p) {
            fonts
                .font_data
                .insert(k.into(), FontData::from_owned(b).into());
            if let Some(f) = fonts.families.get_mut(&fam) {
                f.insert(0, k.into());
            }
            loaded = true;
        }
    }
    if loaded {
        ctx.set_fonts(fonts);
    }
    let mut v = Visuals::dark();
    (
        v.window_fill,
        v.panel_fill,
        v.faint_bg_color,
        v.extreme_bg_color,
        v.override_text_color,
    ) = (BG_CANVAS, BG_CANVAS, BG_ROW, BG_HEADER, Some(TEXT_PRIMARY));
    (v.widgets.inactive.bg_fill, v.widgets.inactive.bg_stroke) =
        (rgb(38, 47, 64), Stroke::new(1.0_f32, rgb(56, 68, 92)));
    (v.widgets.hovered.bg_fill, v.widgets.hovered.bg_stroke) =
        (rgb(47, 58, 79), Stroke::new(1.0_f32, ACCENT));
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
}

fn build_agent_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: render_usb_icon_rgba(
            256,
            [
                [17, 21, 29, 255],
                [59, 130, 246, 255],
                [203, 213, 225, 255],
                [33, 41, 56, 255],
                [37, 74, 130, 255],
                [147, 197, 253, 255],
            ],
        ),
        width: 256,
        height: 256,
    }
}

/// Launches the native `eframe` progress window using `wgpu` on DX12 (which works reliably
/// on both hardware GPUs and Microsoft Basic Display Adapter / WARP before drivers install).
pub fn launch_agent_ui(
    paths: AgentPaths,
    config: SetupConfig,
    catalogs: CatalogBundle,
    dry_run: bool,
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
            let line = cc.wgpu_render_state.as_ref().map(|rs| {
                let i = rs.adapter.get_info();
                format!(
                    "GUI renderer: wgpu {:?} — '{}' ({:?})",
                    i.backend, i.name, i.device_type
                )
            });
            if let Some(ref l) = line {
                crate::write_work_log(&paths.work_dir, "agent_gui.log", &format!("{l}\n"), dry_run);
            }
            Ok(Box::new(AgentGuiApp::new(
                paths, config, catalogs, dry_run, line,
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
}
