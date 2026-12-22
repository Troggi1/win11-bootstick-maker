//! Software & driver views: curated WinGet catalog grid, installed-app detection,
//! custom software form, and detected PC driver backup list.

mod apps;
mod custom_form;
mod drivers;

use crate::app::BootstickApp;
use crate::theme::{self, right_aligned, rt, small, Tone, SUCCESS, TEXT_MUTED};
use crate::widgets;
use eframe::egui;

/// Driver backup section, shown at the bottom of the PC & Drivers page.
pub fn render_drivers_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    drivers::render_detected_drivers_section(app, ui);
}

/// Dedicated Apps tab (curated WinGet catalog + search + installed app detection + custom apps).
pub fn render_apps(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let total = app.config.selected_app_count();
    theme::page_header_with_actions(
        ui,
        "Apps & Programs",
        "Pick your apps. They install by themselves after Windows.",
        |ui| {
            if app.ui.installed_scan_running {
                ui.horizontal(|ui| {
                    small(ui, "Looking for your apps...", TEXT_MUTED);
                    ui.spinner();
                });
            } else if widgets::primary_button(ui, "Find My Apps", true)
                .on_hover_text("Selects the apps you already have on this PC.")
                .clicked()
            {
                app.trigger_installed_apps_scan();
            }
        },
    );

    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        ui.add(
            theme::styled_text_edit(&mut app.ui.app_search, "Search apps...", 260.0)
                .margin(egui::Margin::symmetric(10.0, 6.0)),
        );
        if !app.ui.app_search.is_empty() && ui.small_button("Clear").clicked() {
            app.ui.app_search.clear();
        }
        if !app.ui.custom_form.open
            && widgets::secondary_button(ui, "+ Add Another App", true).clicked()
        {
            app.ui.custom_form.open = true;
            app.ui.custom_form.error = None;
            app.ui.custom_form.success_msg = None;
        }
        right_aligned(ui, |ui| {
            if total > 0 && ui.small_button("Clear All").clicked() {
                app.config.selected_software_ids.clear();
                app.config.custom_software.clear();
                app.ui.installed_scan_id += 1;
                app.ui.installed_scan_msg = None;
            }
            ui.label(rt(
                format!("{total} selected"),
                12.5,
                if total > 0 { SUCCESS } else { TEXT_MUTED },
            ));
        });
    });

    if let Some(ref msg) = app.ui.installed_scan_msg.clone() {
        ui.add_space(8.0);
        if theme::dismissible_banner(ui, msg, Tone::Success) {
            app.ui.installed_scan_msg = None;
        }
    }
    ui.add_space(10.0);
    if app.ui.custom_form.open || !app.config.custom_software.is_empty() {
        custom_form::render_custom_software_panel(app, ui);
        ui.add_space(10.0);
    }
    apps::render_catalog_grid(app, ui);
}
