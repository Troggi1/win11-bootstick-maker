use eframe::egui::{self, Color32};

use bootstick_core::model::config::TargetScope;

use crate::app::BootstickApp;
use crate::theme::{self, ACCENT_TEXT, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render_detected_drivers_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    if app.config.target_scope == TargetScope::AnotherPc {
        theme::banner_frame(Color32::from_rgb(24, 34, 52), ACCENT_TEXT).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Local Driver Export Disabled ('Bootstick for another Computer' Mode)")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Drivers from this PC will not be exported onto the USB drive because you selected 'Bootstick for another Computer'.",
                        )
                        .size(12.5)
                        .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::secondary_button(ui, "Switch to 'Bootstick for this Computer'", true).clicked() {
                        app.set_target_scope(TargetScope::ThisPc);
                    }
                });
            });
        });
        return;
    }

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        // Row 1: Title + Select/Deselect buttons (clean, zero overlap)
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Detected PC Components & Recommended Drivers")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if let Some(ref hw) = app.config.hardware_profile {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
        // Row 2: Full-width subtitle
        ui.label(
            egui::RichText::new(
                "Boot-critical Network & Storage drivers go into $WinPEDriver$; Graphics, Chipset & Audio drivers install automatically during setup.",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        if app.hw.scanning && app.config.hardware_profile.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new("Detecting hardware components...").color(TEXT_MUTED),
                );
            });
            return;
        }

        let Some(hw) = app.config.hardware_profile.clone() else {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("No hardware scan has been run yet.").color(TEXT_MUTED),
                );
                if ui.small_button("Scan Hardware Now").clicked() {
                    app.trigger_hardware_scan();
                }
            });
            return;
        };

        ui.horizontal_wrapped(|ui| {
            let gpu_text = hw
                .gpus
                .iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>()
                .join(" + ");
            let board_text = format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product);
            widgets::hw_chip(ui, "CPU", &hw.cpu.name);
            widgets::hw_chip(
                ui,
                "GPU",
                if gpu_text.is_empty() {
                    "Standard"
                } else {
                    &gpu_text
                },
            );
            widgets::hw_chip(ui, "Board", board_text.trim());
            widgets::hw_chip(ui, "RAM", &format!("{:.0} GB", hw.total_memory_gb));
        });
        ui.add_space(10.0);

        if !hw.missing_drivers.is_empty() {
            theme::banner_frame(Color32::from_rgb(52, 38, 16), WARNING).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(format!(
                        "! Missing / Problem Drivers Detected on This PC ({})",
                        hw.missing_drivers.len()
                    ))
                    .strong()
                    .color(WARNING),
                );
                ui.add_space(4.0);
                for missing in &hw.missing_drivers {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(&missing.name)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(format!("— {}", missing.status_hint))
                                .small()
                                .color(Color32::from_rgb(255, 224, 150)),
                        );
                        if let Some(ref url) = missing.download_url {
                            if ui
                                .small_button("Download Driver")
                                .on_hover_text(url)
                                .clicked()
                            {
                                let _ = open::that(url);
                            }
                        }
                        if let Some(catalog_url) =
                            bootstick_core::hardware::pnp_check::update_catalog_url_for(
                                &missing.pnp_device_id,
                            )
                        {
                            if ui
                                .small_button("Search Update Catalog")
                                .on_hover_text(&catalog_url)
                                .clicked()
                            {
                                let _ = open::that(&catalog_url);
                            }
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "   Recommendation: {}",
                            missing.recommended_action
                        ))
                        .small()
                        .color(TEXT_MUTED),
                    );
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}/{} active",
                            app.config.selected_driver_ids.len(),
                            hw.recommended_drivers.len()
                        ))
                        .size(12.5)
                        .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(4.0);
        } else {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(
                        "Device Manager Check: All detected hardware devices currently have working drivers (no missing drivers found).",
                    )
                    .small()
                    .color(SUCCESS),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}/{} active",
                            app.config.selected_driver_ids.len(),
                            hw.recommended_drivers.len()
                        ))
                        .size(12.5)
                        .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(6.0);
        }

        for drv in &hw.recommended_drivers {
            let mut checked = app.config.selected_driver_ids.contains(&drv.id);
            let title_col = if checked { Color32::WHITE } else { TEXT_PRIMARY };

            theme::subtle_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let resp = ui
                        .checkbox(
                            &mut checked,
                            egui::RichText::new(&drv.driver_name)
                                .size(14.0)
                                .strong()
                                .color(title_col),
                        )
                        .on_hover_text(&drv.reason);

                    if resp.changed() {
                        if checked {
                            app.config.selected_driver_ids.insert(drv.id.clone());
                        } else {
                            app.config.selected_driver_ids.remove(&drv.id);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        widgets::status_pill(
                            ui,
                            drv.category.label(),
                            ACCENT_TEXT,
                            Color32::from_rgba_unmultiplied(59, 130, 246, 28),
                            Color32::TRANSPARENT,
                            22.0,
                        );
                    });
                });
                ui.label(
                    egui::RichText::new(format!("      Detected: {}", drv.component_label))
                        .small()
                        .color(SUCCESS),
                );
                ui.label(
                    egui::RichText::new(format!("      {}", drv.reason))
                        .small()
                        .color(TEXT_MUTED),
                );
            });
            ui.add_space(5.0);
        }
    });
}
