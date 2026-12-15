//! Detected PC driver backup selector and missing-driver Device Manager warnings.

use crate::app::BootstickApp;
use crate::theme::{
    self, right_aligned, rt, rtb, small, Tone, ACCENT_TEXT, SUCCESS, TEXT_MUTED, TEXT_PRIMARY,
    WARNING,
};
use crate::{views, widgets};
use eframe::egui::{self, Color32, RichText};

/// Renders the detected PC driver backup list and any missing-driver alerts.
pub fn render_detected_drivers_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Drivers to Back Up");
            if let Some(ref hw) = app.config.hardware_profile {
                right_aligned(ui, |ui| {
                    if ui.small_button("Deselect All").clicked() {
                        app.config.selected_driver_ids.clear();
                    }
                    if ui.small_button("Select All").clicked() {
                        app.config.selected_driver_ids = hw
                            .recommended_drivers
                            .iter()
                            .map(|d| d.id.clone())
                            .collect();
                    }
                });
            }
        });
        ui.add_space(2.0);
        theme::muted(ui, "Boot-critical Network & Storage drivers go into $WinPEDriver$; Graphics, Chipset & Audio drivers install automatically during setup.");
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        if app.hw_scanning && app.config.hardware_profile.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Detecting hardware components...").color(TEXT_MUTED));
            });
            return;
        }
        let Some(hw) = app.config.hardware_profile.clone() else {
            ui.horizontal(|ui| {
                ui.label(RichText::new("No hardware scan has been run yet.").color(TEXT_MUTED));
                if ui.small_button("Scan Hardware Now").clicked() {
                    app.trigger_hardware_scan();
                }
            });
            return;
        };

        let active = format!(
            "{}/{} active",
            app.config.selected_driver_ids.len(),
            hw.recommended_drivers.len()
        );
        if !hw.missing_drivers.is_empty() {
            theme::banner(ui, Tone::Warning, |ui| {
                ui.label(
                    RichText::new(format!(
                        "! Missing / Problem Drivers Detected on This PC ({})",
                        hw.missing_drivers.len()
                    ))
                    .strong()
                    .color(WARNING),
                );
                ui.add_space(4.0);
                for m in &hw.missing_drivers {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&m.name).strong().color(Color32::WHITE));
                        small(ui, format!("— {}", m.status_hint), Tone::Warning.colors().2);
                        if let Some(ref url) = m.download_url {
                            if ui
                                .small_button("Download Driver")
                                .on_hover_text(url)
                                .clicked()
                            {
                                let _ = open::that(url);
                            }
                        }
                        if let Some(url) =
                            bootstick_core::hardware::pnp_check::update_catalog_url_for(
                                &m.pnp_device_id,
                            )
                        {
                            if ui
                                .small_button("Search Update Catalog")
                                .on_hover_text(&url)
                                .clicked()
                            {
                                let _ = open::that(&url);
                            }
                        }
                    });
                    small(
                        ui,
                        format!("   Recommendation: {}", m.recommended_action),
                        TEXT_MUTED,
                    );
                }
            });
            ui.add_space(8.0);
            right_aligned(ui, |ui| ui.label(rt(&active, 12.5, TEXT_MUTED)));
            ui.add_space(4.0);
        } else {
            ui.horizontal(|ui| {
                small(ui, "Device Manager Check: All detected hardware devices currently have working drivers (no missing drivers found).", SUCCESS);
                right_aligned(ui, |ui| ui.label(rt(&active, 12.5, TEXT_MUTED)));
            });
            ui.add_space(6.0);
        }

        for drv in &hw.recommended_drivers {
            let mut checked = app.config.selected_driver_ids.contains(&drv.id);
            let col = if checked {
                Color32::WHITE
            } else {
                TEXT_PRIMARY
            };
            theme::subtle_card(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut checked, rtb(&drv.driver_name, 14.0, col))
                        .on_hover_text(&drv.reason)
                        .changed()
                    {
                        views::toggle_id(&mut app.config.selected_driver_ids, &drv.id, checked);
                    }
                    right_aligned(ui, |ui| {
                        widgets::status_pill(
                            ui,
                            drv.category.label(),
                            ACCENT_TEXT,
                            Color32::from_rgba_unmultiplied(59, 130, 246, 28),
                            Color32::TRANSPARENT,
                            22.0,
                        )
                    });
                });
                small(
                    ui,
                    format!("      Detected: {}", drv.component_label),
                    SUCCESS,
                );
                small(ui, format!("      {}", drv.reason), TEXT_MUTED);
            });
            ui.add_space(5.0);
        }
    });
}
