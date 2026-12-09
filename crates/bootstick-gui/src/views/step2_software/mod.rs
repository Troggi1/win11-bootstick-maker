mod apps;
mod custom_form;
mod drivers;

use eframe::egui::{self, Color32, Rounding, Stroke, Vec2};

use bootstick_core::model::config::TargetScope;

use crate::app::BootstickApp;
use crate::theme::{CARD_BORDER, CYAN, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let total_selected =
        app.config.selected_software_ids.len() + app.config.custom_software.len();
    let total_drv = app
        .config
        .hardware_profile
        .as_ref()
        .map(|h| h.recommended_drivers.len())
        .unwrap_or(0);
    let sel_drv = app.config.selected_driver_ids.len();
    let missing_drv_count = app
        .config
        .hardware_profile
        .as_ref()
        .map(|h| h.missing_drivers.len())
        .unwrap_or(0);

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new("Select Apps & Recommended Drivers")
                    .size(18.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                egui::RichText::new(
                    "Pick the apps you want pre-installed and review your detected PC hardware drivers.",
                )
                .size(12.5)
                .color(TEXT_MUTED),
            );
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::status_pill(
                ui,
                &format!("{total_selected} selected"),
                CYAN,
                Color32::from_rgba_unmultiplied(56, 189, 248, 28),
                CYAN,
                28.0,
            );

            ui.add_space(6.0);

            if !app.ui.step2_show_drivers {
                let custom_label = if app.ui.custom_form.open {
                    "Close Add App"
                } else {
                    "+ Add App"
                };
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new(custom_label).color(CYAN).strong())
                            .fill(Color32::from_rgba_unmultiplied(56, 189, 248, 20))
                            .stroke(Stroke::new(1.0_f32, CYAN))
                            .rounding(Rounding::same(14.0))
                            .min_size(Vec2::new(100.0, 28.0)),
                    )
                    .clicked()
                {
                    app.ui.custom_form.open = !app.ui.custom_form.open;
                    app.ui.custom_form.error = None;
                    app.ui.custom_form.success_msg = None;
                }

                ui.add_space(6.0);

                if app.ui.installed_scan_running {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Scanning PC...")
                                .small()
                                .color(TEXT_MUTED),
                        );
                        ui.spinner();
                    });
                } else if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Detect Installed Apps")
                                .color(SUCCESS)
                                .strong(),
                        )
                        .fill(Color32::from_rgba_unmultiplied(52, 211, 153, 20))
                        .stroke(Stroke::new(1.0_f32, SUCCESS))
                        .rounding(Rounding::same(14.0))
                        .min_size(Vec2::new(150.0, 28.0)),
                    )
                    .on_hover_text(
                        "Checks which apps from this list are currently installed on your PC and selects them automatically.",
                    )
                    .clicked()
                {
                    app.trigger_installed_apps_scan();
                }
            }
        });
    });

    ui.add_space(10.0);

    ui.horizontal(|ui| {
        let apps_tab = ui.add(
            egui::Button::new(
                egui::RichText::new(format!("Apps ({total_selected} selected)"))
                    .size(13.0)
                    .strong()
                    .color(if !app.ui.step2_show_drivers {
                        Color32::WHITE
                    } else {
                        TEXT_MUTED
                    }),
            )
            .fill(if !app.ui.step2_show_drivers {
                Color32::from_rgba_unmultiplied(56, 189, 248, 32)
            } else {
                Color32::from_rgb(24, 32, 48)
            })
            .stroke(Stroke::new(
                if !app.ui.step2_show_drivers {
                    1.3_f32
                } else {
                    1.0_f32
                },
                if !app.ui.step2_show_drivers {
                    CYAN
                } else {
                    CARD_BORDER
                },
            ))
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(155.0, 32.0)),
        );
        if apps_tab.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if apps_tab.clicked() {
            app.ui.step2_show_drivers = false;
        }

        let is_other_pc = app.config.target_scope == TargetScope::AnotherPc;
        let drv_label = if is_other_pc {
            "PC Drivers (off — Another PC)".to_string()
        } else if missing_drv_count > 0 {
            format!("PC Drivers ({sel_drv}/{total_drv} active · {missing_drv_count} missing!)")
        } else {
            format!("PC Drivers ({sel_drv}/{total_drv} active)")
        };
        let drv_tab = ui.add(
            egui::Button::new(
                egui::RichText::new(drv_label)
                    .size(13.0)
                    .strong()
                    .color(if app.ui.step2_show_drivers {
                        Color32::WHITE
                    } else if !is_other_pc && missing_drv_count > 0 {
                        WARNING
                    } else {
                        TEXT_MUTED
                    }),
            )
            .fill(if app.ui.step2_show_drivers {
                Color32::from_rgba_unmultiplied(56, 189, 248, 32)
            } else {
                Color32::from_rgb(24, 32, 48)
            })
            .stroke(Stroke::new(
                if app.ui.step2_show_drivers {
                    1.3_f32
                } else {
                    1.0_f32
                },
                if app.ui.step2_show_drivers {
                    CYAN
                } else if missing_drv_count > 0 {
                    WARNING
                } else {
                    CARD_BORDER
                },
            ))
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(175.0, 32.0)),
        );
        if drv_tab.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if drv_tab.clicked() {
            app.ui.step2_show_drivers = true;
        }
    });

    if app.ui.step2_show_drivers {
        ui.add_space(12.0);
        drivers::render_detected_drivers_section(app, ui);
        return;
    }

    if let Some(ref msg) = app.ui.installed_scan_msg.clone() {
        ui.add_space(10.0);
        theme::banner_frame(Color32::from_rgb(18, 48, 36), SUCCESS).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(msg)
                        .size(12.5)
                        .color(Color32::from_rgb(190, 255, 220)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("x").clicked() {
                        app.ui.installed_scan_msg = None;
                    }
                });
            });
        });
    }

    if app.ui.custom_form.open || !app.config.custom_software.is_empty() {
        ui.add_space(10.0);
        custom_form::render_custom_software_panel(app, ui);
    }

    ui.add_space(12.0);
    apps::render_catalog_grid(app, ui, sel_drv, total_drv);
}

use crate::theme;
