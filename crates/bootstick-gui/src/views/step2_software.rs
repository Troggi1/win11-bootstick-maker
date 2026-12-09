use eframe::egui::{self, Color32, Rounding, Stroke, Vec2};

use bootstick_core::catalog::suggest_silent_args;
use bootstick_core::model::hardware::GpuVendor;
use bootstick_core::model::software::{CustomSoftwareItem, CustomSoftwareSource};

use crate::app::{BootstickApp, CustomAppTab};
use crate::theme::{self, CARD_BORDER, CYAN, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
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

    // Clean top header row: title on left, action buttons and crisp pill on right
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

            if !app.step2_show_drivers {
                let custom_label = if app.custom_form.open {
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
                    app.custom_form.open = !app.custom_form.open;
                    app.custom_form.error = None;
                    app.custom_form.success_msg = None;
                }

                ui.add_space(6.0);

                if app.installed_scan_running {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Scanning PC...").small().color(TEXT_MUTED));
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

    // Clean segmented sub-tab switcher so Drivers are 1 click away (no endless scrolling!)
    ui.horizontal(|ui| {
        let apps_tab = ui.add(
            egui::Button::new(
                egui::RichText::new(format!("Apps ({total_selected} selected)"))
                    .size(13.0)
                    .strong()
                    .color(if !app.step2_show_drivers { Color32::WHITE } else { TEXT_MUTED }),
            )
            .fill(if !app.step2_show_drivers {
                Color32::from_rgba_unmultiplied(56, 189, 248, 32)
            } else {
                Color32::from_rgb(24, 32, 48)
            })
            .stroke(Stroke::new(
                if !app.step2_show_drivers { 1.3_f32 } else { 1.0_f32 },
                if !app.step2_show_drivers { CYAN } else { CARD_BORDER },
            ))
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(155.0, 32.0)),
        );
        if apps_tab.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if apps_tab.clicked() {
            app.step2_show_drivers = false;
        }

        let drv_label = if missing_drv_count > 0 {
            format!("PC Drivers ({sel_drv}/{total_drv} active · {missing_drv_count} missing!)")
        } else {
            format!("PC Drivers ({sel_drv}/{total_drv} active)")
        };
        let drv_tab = ui.add(
            egui::Button::new(
                egui::RichText::new(drv_label)
                    .size(13.0)
                    .strong()
                    .color(if app.step2_show_drivers {
                        Color32::WHITE
                    } else if missing_drv_count > 0 {
                        WARNING
                    } else {
                        TEXT_MUTED
                    }),
            )
            .fill(if app.step2_show_drivers {
                Color32::from_rgba_unmultiplied(56, 189, 248, 32)
            } else {
                Color32::from_rgb(24, 32, 48)
            })
            .stroke(Stroke::new(
                if app.step2_show_drivers { 1.3_f32 } else { 1.0_f32 },
                if app.step2_show_drivers {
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
            app.step2_show_drivers = true;
        }
    });

    if app.step2_show_drivers {
        ui.add_space(12.0);
        render_detected_drivers_section(app, ui);
        return;
    }

    if let Some(ref msg) = app.installed_scan_msg.clone() {
        ui.add_space(10.0);
        theme::banner_frame(Color32::from_rgb(18, 48, 36), SUCCESS).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(msg).size(12.5).color(Color32::from_rgb(190, 255, 220)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("x").clicked() {
                        app.installed_scan_msg = None;
                    }
                });
            });
        });
    }

    // Collapsible Add App panel (supports winget.run command paste, local .exe/.msi, or HTTPS URL)
    if app.custom_form.open || !app.config.custom_software.is_empty() {
        ui.add_space(10.0);
        render_custom_software_panel(app, ui);
    }

    ui.add_space(12.0);

    // 3-Column Categorized App Grid
    let target_os = app.config.windows.target_os;
    let has_nvidia = app
        .config
        .hardware_profile
        .as_ref()
        .map(|hw| hw.has_gpu_vendor(GpuVendor::Nvidia))
        .unwrap_or(false);

    let categories = app.catalogs.software_categories(target_os);
    let mut visible_groups: Vec<(String, Vec<bootstick_core::model::software::SoftwareCatalogItem>)> =
        Vec::new();

    for cat in categories {
        let items: Vec<_> = app
            .catalogs
            .software
            .iter()
            .filter(|s| s.os.matches(target_os) && s.category == cat)
            .cloned()
            .collect();
        if !items.is_empty() {
            visible_groups.push((cat, items));
        }
    }

    // Distribute category cards cleanly across 3 balanced columns
    let num_cols = 3usize;
    let mut col_buckets: [Vec<(String, Vec<bootstick_core::model::software::SoftwareCatalogItem>)>; 3] =
        [Vec::new(), Vec::new(), Vec::new()];
    let mut col_heights = [0usize; 3];

    for group in visible_groups {
        let weight = group.1.len() + 2;
        let min_col = (0..num_cols)
            .min_by_key(|&i| col_heights[i])
            .unwrap_or(0);
        col_heights[min_col] += weight;
        col_buckets[min_col].push(group);
    }

    ui.columns(3, |cols| {
        for (col_idx, bucket) in col_buckets.iter().enumerate() {
            for (cat_name, items) in bucket {
                let selected_in_cat = items
                    .iter()
                    .filter(|s| app.config.selected_software_ids.contains(&s.id))
                    .count();

                theme::card_frame().show(&mut cols[col_idx], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(cat_name)
                                .size(14.5)
                                .strong()
                                .color(CYAN),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let all_selected = selected_in_cat == items.len();
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(if all_selected { "None" } else { "All" })
                                            .small()
                                            .color(TEXT_MUTED),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .clicked()
                            {
                                if all_selected {
                                    for item in items {
                                        app.config
                                            .selected_software_ids
                                            .retain(|id| id != &item.id);
                                    }
                                } else {
                                    for item in items {
                                        if !app.config.selected_software_ids.contains(&item.id) {
                                            app.config.selected_software_ids.push(item.id.clone());
                                        }
                                    }
                                }
                            }
                            if selected_in_cat > 0 {
                                ui.label(
                                    egui::RichText::new(format!("{selected_in_cat}/{}", items.len()))
                                        .small()
                                        .color(SUCCESS),
                                );
                            }
                        });
                    });

                    ui.add_space(2.0);
                    ui.separator();
                    ui.add_space(4.0);

                    for item in items {
                        let mut checked = app.config.selected_software_ids.contains(&item.id);
                        let label_color = if checked { Color32::WHITE } else { TEXT_PRIMARY };
                        let hw_match = has_nvidia
                            && item.hardware_tags.iter().any(|t| t == "gpu_nvidia");
                        let hover_text = format!(
                            "{}\nWinGet ID: {}",
                            item.description, item.winget_id
                        );

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let cb_resp = ui
                                .checkbox(&mut checked, "")
                                .on_hover_text(&hover_text);

                            app.icon_cache.show_app_icon(ui, &item.id, &item.name, 18.0);

                            let lbl_resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.name)
                                            .size(13.5)
                                            .color(label_color),
                                    )
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_text(&hover_text);

                            if lbl_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }

                            let toggled = if lbl_resp.clicked() {
                                checked = !checked;
                                true
                            } else {
                                cb_resp.changed()
                            };

                            if toggled {
                                if checked {
                                    if !app.config.selected_software_ids.contains(&item.id) {
                                        app.config.selected_software_ids.push(item.id.clone());
                                    }
                                } else {
                                    app.config.selected_software_ids.retain(|id| id != &item.id);
                                }
                            }

                            if hw_match {
                                ui.label(
                                    egui::RichText::new("Recommended")
                                        .small()
                                        .strong()
                                        .color(SUCCESS),
                                );
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
                cols[col_idx].add_space(10.0);
            }
        }
    });

    // Bottom shortcut to review PC drivers right after picking apps
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "PC Drivers: {sel_drv}/{total_drv} matching drivers auto-selected for this PC."
            ))
            .size(12.5)
            .color(TEXT_MUTED),
        );
        if ui.small_button("Review PC Drivers ->").clicked() {
            app.step2_show_drivers = true;
        }
    });
}

fn render_detected_drivers_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Detected PC Components & Recommended Drivers")
                        .size(16.5)
                        .strong()
                        .color(CYAN),
                );
                ui.label(
                    egui::RichText::new(
                        "All matching drivers for your detected hardware are selected by default. You can uncheck individual drivers or deselect all (e.g., if creating this USB stick for another PC).",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(ref hw) = app.config.hardware_profile {
                    let total_drv = hw.recommended_drivers.len();
                    let sel_drv = app.config.selected_driver_ids.len();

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

                    widgets::status_pill(
                        ui,
                        &format!("{sel_drv}/{total_drv} active"),
                        SUCCESS,
                        Color32::from_rgba_unmultiplied(52, 211, 153, 24),
                        Color32::from_rgba_unmultiplied(52, 211, 153, 120),
                        26.0,
                    );
                }
            });
        });

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);

        if app.hw_scanning && app.config.hardware_profile.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new("Detecting hardware components...").color(TEXT_MUTED));
            });
            return;
        }

        let Some(hw) = app.config.hardware_profile.clone() else {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("No hardware scan has been run yet.").color(TEXT_MUTED));
                if ui.small_button("Scan Hardware Now").clicked() {
                    app.trigger_hardware_scan();
                }
            });
            return;
        };

        // Clean detected hardware overview chips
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
                if gpu_text.is_empty() { "Standard" } else { &gpu_text },
            );
            widgets::hw_chip(ui, "Board", board_text.trim());
            widgets::hw_chip(ui, "RAM", &format!("{:.0} GB", hw.total_memory_gb));
        });
        ui.add_space(10.0);

        // Missing or problem hardware drivers detected in Windows Device Manager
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
                                .small_button("Download Driver ->")
                                .on_hover_text(url)
                                .clicked()
                            {
                                let _ = open::that(url);
                            }
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!("   Recommendation: {}", missing.recommended_action))
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
            });
            ui.add_space(8.0);
        } else {
            ui.label(
                egui::RichText::new(
                    "Device Manager Check: All detected hardware devices currently have working drivers (no missing drivers found).",
                )
                .small()
                .color(SUCCESS),
            );
            ui.add_space(6.0);
        }

        // Recommended drivers list with individual checkboxes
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
                            if !app.config.selected_driver_ids.contains(&drv.id) {
                                app.config.selected_driver_ids.push(drv.id.clone());
                            }
                        } else {
                            app.config.selected_driver_ids.retain(|id| id != &drv.id);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        widgets::status_pill(
                            ui,
                            drv.category.label(),
                            CYAN,
                            Color32::from_rgba_unmultiplied(56, 189, 248, 20),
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

fn render_custom_software_panel(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        if app.custom_form.open {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Add Custom App(s)")
                        .strong()
                        .size(15.0)
                        .color(CYAN),
                );
                ui.add_space(12.0);
                ui.selectable_value(
                    &mut app.custom_form.tab,
                    CustomAppTab::Winget,
                    "WinGet / winget.run",
                );
                ui.selectable_value(
                    &mut app.custom_form.tab,
                    CustomAppTab::LocalFile,
                    "Local .exe / .msi File",
                );
                ui.selectable_value(
                    &mut app.custom_form.tab,
                    CustomAppTab::DirectUrl,
                    "HTTPS Download URL",
                );
            });

            ui.add_space(8.0);

            match app.custom_form.tab {
                CustomAppTab::Winget => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Find apps on winget.run, copy the generated command list, and paste it below:",
                            )
                            .color(TEXT_MUTED),
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Open winget.run ->").color(CYAN).strong(),
                                )
                                .fill(Color32::from_rgba_unmultiplied(56, 189, 248, 22))
                                .stroke(Stroke::new(1.0_f32, CYAN))
                                .rounding(Rounding::same(8.0)),
                            )
                            .clicked()
                        {
                            let _ = open::that("https://winget.run/");
                        }
                    });

                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut app.custom_form.winget_input)
                            .hint_text(
                                "Paste winget.run command(s) or WinGet IDs here, e.g.:\nwinget install -e --id Discord.Discord;winget install -e --id Valve.Steam",
                            )
                            .desired_rows(3)
                            .desired_width(ui.available_width()),
                    );

                    let parsed = parse_winget_input(&app.custom_form.winget_input);
                    if !parsed.is_empty() {
                        ui.add_space(4.0);
                        let preview = parsed
                            .iter()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let suffix = if parsed.len() > 6 {
                            format!(" (+{} more)", parsed.len() - 6)
                        } else {
                            String::new()
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "Detected {} app(s): {preview}{suffix}",
                                parsed.len()
                            ))
                            .small()
                            .color(SUCCESS),
                        );
                    }
                }
                CustomAppTab::LocalFile => {
                    egui::Grid::new("custom_sw_local_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.custom_form.name)
                                    .hint_text("e.g. My App")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("File:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.custom_form.local_path)
                                        .hint_text("Path to .exe or .msi")
                                        .desired_width(220.0),
                                );
                                if ui.button("Browse...").clicked() {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .add_filter("Windows Installer", &["exe", "msi"])
                                        .pick_file()
                                    {
                                        if app.custom_form.name.trim().is_empty() {
                                            if let Some(stem) =
                                                path.file_stem().and_then(|s| s.to_str())
                                            {
                                                app.custom_form.name = stem.to_string();
                                            }
                                        }
                                        app.custom_form.silent_args = suggest_silent_args(&path);
                                        app.custom_form.local_path =
                                            path.to_string_lossy().to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label("Silent Args:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.custom_form.silent_args)
                                    .hint_text("optional, e.g. /S or /qn")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        });
                }
                CustomAppTab::DirectUrl => {
                    egui::Grid::new("custom_sw_url_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.custom_form.name)
                                    .hint_text("e.g. My App")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("HTTPS URL:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.custom_form.url)
                                    .hint_text("https://...")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("Silent Args:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.custom_form.silent_args)
                                    .hint_text("optional, e.g. /S")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        });
                }
            }

            if app.custom_form.tab != CustomAppTab::Winget {
                ui.add_space(4.0);
                ui.checkbox(
                    &mut app.custom_form.interactive_fallback,
                    "Open installer visibly if silent installation fails",
                );
            }

            if let Some(ref err) = app.custom_form.error {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(err).color(DANGER).small());
            }
            if let Some(ref ok) = app.custom_form.success_msg {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(ok).color(SUCCESS).small());
            }

            ui.add_space(6.0);
            let add_btn_label = if app.custom_form.tab == CustomAppTab::Winget {
                "Add App(s)"
            } else {
                "Add App"
            };
            if widgets::secondary_button(ui, add_btn_label, true).clicked() {
                add_custom_software(app);
            }
        }

        if !app.config.custom_software.is_empty() {
            if app.custom_form.open {
                ui.add_space(8.0);
                ui.separator();
            }
            ui.label(egui::RichText::new("Custom Apps:").strong().color(SUCCESS));
            let mut remove_idx = None;
            ui.horizontal_wrapped(|ui| {
                for (idx, custom) in app.config.custom_software.iter().enumerate() {
                    egui::Frame::none()
                        .fill(Color32::from_rgb(28, 42, 62))
                        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&custom.name).strong());
                                ui.label(
                                    egui::RichText::new(format!("({})", custom.source_label()))
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                if ui
                                    .add(
                                        egui::Button::new("x")
                                            .min_size(Vec2::new(20.0, 20.0)),
                                    )
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                }
            });
            if let Some(idx) = remove_idx {
                app.config.custom_software.remove(idx);
            }
        }
    });
}

/// Parses one or more WinGet commands (e.g. pasted directly from `https://winget.run/` like
/// `winget install -e --id Discord.Discord;winget install -e --id Valve.Steam`) or plain
/// WinGet package IDs separated by `;`, `&&`, commas, or newlines.
pub fn parse_winget_input(input: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let normalized = input.replace("&&", ";").replace(['\r', '\n'], ";");

    for raw_segment in normalized.split(';') {
        let seg = raw_segment.trim();
        if seg.is_empty() {
            continue;
        }

        let tokens: Vec<&str> = seg.split_whitespace().collect();
        let mut extracted: Option<String> = None;

        // 1. Check for `--id <PKG>` or `-i <PKG>` (or `--id=<PKG>`)
        for (idx, tok) in tokens.iter().enumerate() {
            if tok.eq_ignore_ascii_case("--id") || tok.eq_ignore_ascii_case("-i") {
                if let Some(next) = tokens.get(idx + 1) {
                    let clean = next.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                    if !clean.is_empty() && !clean.starts_with('-') {
                        extracted = Some(clean.to_string());
                        break;
                    }
                }
            } else if let Some(rest) = tok
                .strip_prefix("--id=")
                .or_else(|| tok.strip_prefix("--ID="))
            {
                let clean = rest.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                if !clean.is_empty() {
                    extracted = Some(clean.to_string());
                    break;
                }
            }
        }

        // 2. Fallback: handle `winget install <PKG>` without `--id`, or bare IDs separated by commas/spaces
        if extracted.is_none() {
            let is_winget_cmd = tokens
                .first()
                .map(|t| t.eq_ignore_ascii_case("winget") || t.eq_ignore_ascii_case("winget.exe"))
                .unwrap_or(false);

            if is_winget_cmd {
                let mut skip_next = false;
                for tok in tokens.iter().skip(1) {
                    if skip_next {
                        skip_next = false;
                        continue;
                    }
                    if tok.eq_ignore_ascii_case("install") || tok.eq_ignore_ascii_case("add") {
                        continue;
                    }
                    if tok.starts_with('-') {
                        if matches!(
                            tok.to_ascii_lowercase().as_str(),
                            "-s" | "--source" | "-v" | "--version" | "--scope" | "-l" | "--location"
                        ) {
                            skip_next = true;
                        }
                        continue;
                    }
                    let clean = tok.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                    if !clean.is_empty() {
                        extracted = Some(clean.to_string());
                        break;
                    }
                }
            } else {
                // Plain list of IDs (comma or space separated)
                for part in seg.split([',', ' ', '\t']) {
                    let clean = part.trim_matches(|c| c == '"' || c == '\'');
                    if !clean.is_empty()
                        && !clean.starts_with('-')
                        && !ids.iter().any(|existing| existing.eq_ignore_ascii_case(clean))
                    {
                        ids.push(clean.to_string());
                    }
                }
                continue;
            }
        }

        if let Some(pkg) = extracted {
            if !ids.iter().any(|existing| existing.eq_ignore_ascii_case(&pkg)) {
                ids.push(pkg);
            }
        }
    }

    ids
}

fn friendly_name_from_winget_id(pkg_id: &str) -> String {
    let tail = pkg_id.rsplit('.').next().unwrap_or(pkg_id).trim();
    if tail.is_empty() {
        pkg_id.to_string()
    } else {
        tail.to_string()
    }
}

fn add_custom_software(app: &mut BootstickApp) {
    app.custom_form.error = None;
    app.custom_form.success_msg = None;

    if app.custom_form.tab == CustomAppTab::Winget {
        let pkg_ids = parse_winget_input(&app.custom_form.winget_input);
        if pkg_ids.is_empty() {
            app.custom_form.error = Some(
                "Please paste at least one winget.run command or valid WinGet ID.".into(),
            );
            return;
        }

        let target_os = app.config.windows.target_os;
        let mut added_count = 0usize;
        let mut matched_catalog = 0usize;
        let base_ts = chrono::Utc::now().timestamp_millis();

        for (offset, pkg_id) in pkg_ids.into_iter().enumerate() {
            // If this WinGet ID already exists in our built-in catalog, select it there instead of duplicating!
            if let Some(cat_item) = app.catalogs.software.iter().find(|s| {
                s.os.matches(target_os) && s.winget_id.eq_ignore_ascii_case(&pkg_id)
            }) {
                if !app.config.selected_software_ids.contains(&cat_item.id) {
                    app.config.selected_software_ids.push(cat_item.id.clone());
                    matched_catalog += 1;
                }
                continue;
            }

            // Skip if already present in custom_software
            let already_custom = app.config.custom_software.iter().any(|c| match &c.source {
                CustomSoftwareSource::WingetId { package_id } => {
                    package_id.eq_ignore_ascii_case(&pkg_id)
                }
                _ => false,
            });
            if already_custom {
                continue;
            }

            let name = friendly_name_from_winget_id(&pkg_id);
            app.config.custom_software.push(CustomSoftwareItem {
                id: format!("custom_{}_{}", base_ts, offset),
                name,
                source: CustomSoftwareSource::WingetId { package_id: pkg_id },
                silent_args: String::new(),
                interactive_fallback: false,
            });
            added_count += 1;
        }

        let total_new = added_count + matched_catalog;
        app.custom_form.winget_input.clear();
        app.custom_form.success_msg = Some(if total_new == 0 {
            "All pasted apps were already selected.".into()
        } else if matched_catalog > 0 && added_count > 0 {
            format!(
                "Added {added_count} custom app(s) and selected {matched_catalog} existing catalog app(s)."
            )
        } else if matched_catalog > 0 {
            format!("Selected {matched_catalog} app(s) from the catalog.")
        } else {
            format!("Added {added_count} custom WinGet app(s).")
        });
        return;
    }

    let name = app.custom_form.name.trim().to_string();
    if name.is_empty() {
        app.custom_form.error = Some("Please enter an app name.".into());
        return;
    }

    let id = format!("custom_{}", chrono::Utc::now().timestamp_millis());
    let source = match app.custom_form.tab {
        CustomAppTab::Winget => unreachable!(),
        CustomAppTab::LocalFile => {
            let path = std::path::PathBuf::from(app.custom_form.local_path.trim());
            if !path.is_file() {
                app.custom_form.error = Some("The selected file does not exist.".into());
                return;
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("installer.exe")
                .to_string();
            CustomSoftwareSource::LocalInstaller {
                source_path: path,
                staged_filename: fname,
            }
        }
        CustomAppTab::DirectUrl => {
            let url = app.custom_form.url.trim().to_string();
            if !url.starts_with("https://") {
                app.custom_form.error =
                    Some("For security reasons, URLs must start with https://.".into());
                return;
            }
            let fname = url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty() && !s.contains('?'))
                .unwrap_or("setup.exe")
                .to_string();
            CustomSoftwareSource::DirectUrl {
                url,
                filename: fname,
                sha256: None,
            }
        }
    };

    app.config.custom_software.push(CustomSoftwareItem {
        id,
        name,
        source,
        silent_args: app.custom_form.silent_args.trim().to_string(),
        interactive_fallback: app.custom_form.interactive_fallback,
    });
    app.custom_form.name.clear();
    app.custom_form.local_path.clear();
    app.custom_form.url.clear();
    app.custom_form.silent_args.clear();
    app.custom_form.success_msg = Some("Custom app added.".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_winget_run_semicolon_command_list() {
        let raw = "winget install -e --id Discord.Discord;winget install -e --id Valve.Steam";
        assert_eq!(
            parse_winget_input(raw),
            vec!["Discord.Discord".to_string(), "Valve.Steam".to_string()]
        );
    }

    #[test]
    fn parses_multiline_quoted_and_bare_winget_ids() {
        let raw = r#"
            winget install --exact --id "Obsidian.Obsidian" --source winget
            winget install -e --id=Mozilla.Firefox && winget install -e --id Discord.Discord
            7zip.7zip, VideoLAN.VLC
        "#;
        assert_eq!(
            parse_winget_input(raw),
            vec![
                "Obsidian.Obsidian".to_string(),
                "Mozilla.Firefox".to_string(),
                "Discord.Discord".to_string(),
                "7zip.7zip".to_string(),
                "VideoLAN.VLC".to_string(),
            ]
        );
    }
}
