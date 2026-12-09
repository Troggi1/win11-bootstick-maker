use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;

use crate::locator::AgentPaths;
use crate::report::{TaskRecord, TaskStatus};
use crate::tasks::{run_first_logon, AgentEvent};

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

        egui::TopBottomPanel::top("agent_header").show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading(
                    egui::RichText::new("Bootstick — Automatic PC Setup")
                        .size(20.0)
                        .strong(),
                );
                if self.dry_run {
                    ui.label(
                        egui::RichText::new("[DRY-RUN]")
                            .color(egui::Color32::YELLOW)
                            .strong(),
                    );
                }
            });
            ui.label(format!(
                "Target OS: {}  |  Computer Name: {}",
                self.config.windows.target_os.display_name(),
                self.config.windows.computer_name
            ));
            ui.add_space(6.0);
            let progress = completed as f32 / total as f32;
            ui.add(
                egui::ProgressBar::new(progress)
                    .show_percentage()
                    .animate(self.running)
                    .text(if self.running {
                        format!("Setting up your PC... ({completed}/{total})")
                    } else if failed_ids.is_empty() {
                        "Setup completed successfully!".into()
                    } else {
                        format!(
                            "Completed with {} notice(s)/error(s) ({completed}/{total})",
                            failed_ids.len()
                        )
                    }),
            );
            ui.add_space(8.0);
        });

        egui::TopBottomPanel::bottom("agent_footer").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.show_logs, "Show log");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.running {
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if let Some(ref report) = self.report_path {
                            if ui.button("Open Setup Report").clicked() {
                                let _ = open::that(report);
                            }
                        }
                        if !failed_ids.is_empty()
                            && ui.button("Retry Failed").clicked()
                        {
                            self.start_worker(Some(self.tasks.clone()));
                        }
                    } else {
                        ui.spinner();
                        ui.label("Please do not unplug the USB drive yet...");
                    }
                });
            });
            ui.add_space(6.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(ref warn) = self.network_warning {
                egui::Frame::group(ui.style())
                    .fill(egui::Color32::from_rgb(70, 48, 18))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!("Network Notice: {warn}"))
                                .color(egui::Color32::from_rgb(255, 220, 140)),
                        );
                    });
                ui.add_space(6.0);
            }

            egui::ScrollArea::vertical()
                .id_salt("tasks_scroll")
                .max_height(if self.show_logs { 260.0 } else { 420.0 })
                .show(ui, |ui| {
                    for task in &self.tasks {
                        ui.horizontal(|ui| {
                            let (badge, color) = match task.status {
                                TaskStatus::Success => ("[OK]", egui::Color32::from_rgb(80, 210, 120)),
                                TaskStatus::Skipped => ("[SKIPPED]", egui::Color32::GRAY),
                                TaskStatus::Running => ("[RUNNING]", egui::Color32::from_rgb(90, 175, 255)),
                                TaskStatus::Failed => ("[FAILED]", egui::Color32::from_rgb(245, 95, 95)),
                                TaskStatus::Pending => ("[PENDING]", egui::Color32::DARK_GRAY),
                            };
                            ui.label(egui::RichText::new(badge).color(color).strong().monospace());
                            ui.label(egui::RichText::new(&task.label).strong());
                            ui.label(
                                egui::RichText::new(format!("({})", task.category))
                                    .small()
                                    .color(egui::Color32::GRAY),
                            );
                        });
                        ui.label(
                            egui::RichText::new(format!("    {}", task.detail))
                                .small()
                                .color(egui::Color32::LIGHT_GRAY),
                        );
                        ui.separator();
                    }
                });

            if self.show_logs {
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Log:").strong());
                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.label(egui::RichText::new(line).monospace().small());
                        }
                    });
            }
        });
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
            .with_inner_size([740.0, 560.0])
            .with_min_inner_size([560.0, 420.0])
            .with_title("Bootstick — Automatic PC Setup"),
        ..Default::default()
    };

    eframe::run_native(
        "Bootstick Automatic Setup",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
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
