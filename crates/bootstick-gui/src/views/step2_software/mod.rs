mod apps;
mod custom_form;
mod drivers;

use eframe::egui::{self, Color32};

use crate::app::BootstickApp;
use crate::theme::{self, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::widgets;

/// Dedicated Drivers tab (shown in `Reinstall This PC` mode).
pub fn render_drivers(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Drivers",
        "Back up matching drivers from this PC so network, storage, graphics, and audio work right away after reinstalling Windows 11.",
    );
    drivers::render_detected_drivers_section(app, ui);
}

/// Dedicated Apps tab (curated WinGet catalog + search + installed app detection + custom apps).
pub fn render_apps(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let total_selected =
        app.config.selected_software_ids.len() + app.config.custom_software.len();

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new("Apps")
                    .size(22.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(
                    "Choose the apps that Bootstick should install automatically after Windows 11 starts.",
                )
                .size(13.0)
                .color(TEXT_MUTED),
            );
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let custom_label = if app.ui.custom_form.open {
                "Close Add Apps"
            } else {
                "+ Add Apps"
            };
            if widgets::secondary_button(ui, custom_label, true).clicked() {
                app.ui.custom_form.open = !app.ui.custom_form.open;
                app.ui.custom_form.error = None;
                app.ui.custom_form.success_msg = None;
            }

            ui.add_space(6.0);

            if app.ui.installed_scan_running {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Scanning PC...").small().color(TEXT_MUTED));
                    ui.spinner();
                });
            } else if widgets::primary_button(ui, "Detect Installed Apps", true)
                .on_hover_text(
                    "Checks which apps from this catalog are currently installed on your PC and checks them automatically.",
                )
                .clicked()
            {
                app.trigger_installed_apps_scan();
            }
        });
    });

    ui.add_space(12.0);

    // Search & quick summary toolbar
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.ui.app_search)
                .hint_text(
                    egui::RichText::new("Search apps or categories...")
                        .italics()
                        .color(TEXT_MUTED),
                )
                .margin(egui::Margin::symmetric(10.0, 6.0))
                .desired_width(260.0),
        );
        if !app.ui.app_search.is_empty() && ui.small_button("Clear").clicked() {
            app.ui.app_search.clear();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if total_selected > 0 && ui.small_button("Clear Selection").clicked() {
                app.config.selected_software_ids.clear();
                app.config.custom_software.clear();
            }
            ui.label(
                egui::RichText::new(format!("{total_selected} selected"))
                    .size(12.5)
                    .color(if total_selected > 0 { SUCCESS } else { TEXT_MUTED }),
            );
        });
    });

    if let Some(ref msg) = app.ui.installed_scan_msg.clone() {
        ui.add_space(8.0);
        theme::banner_frame(Color32::from_rgb(18, 46, 36), SUCCESS).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(msg)
                        .small()
                        .color(Color32::from_rgb(190, 255, 220)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Dismiss").clicked() {
                        app.ui.installed_scan_msg = None;
                    }
                });
            });
        });
    }

    ui.add_space(10.0);

    if app.ui.custom_form.open || !app.config.custom_software.is_empty() {
        custom_form::render_custom_software_panel(app, ui);
        ui.add_space(10.0);
    }

    apps::render_catalog_grid(app, ui);
}
