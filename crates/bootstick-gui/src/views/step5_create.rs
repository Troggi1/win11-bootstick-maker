use eframe::egui::{self, Color32};

use bootstick_core::model::config::{DiskGuideAction, TargetScope};
use bootstick_core::model::os::ValidationSeverity;
use bootstick_core::model::windows::AccountMode;
use bootstick_core::unattend::generate_autounattend_xml;
use bootstick_core::usb::{
    format_transfer_remaining, format_transfer_speed, validate_usb_target, BuildTarget,
    MIN_USB_SIZE_BYTES,
};

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{self, ACCENT_TEXT, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    // If build succeeded (or user toggled guide preview), show the clean personalized guide!
    if app.build.summary.is_some() || app.build.show_guide_preview {
        render_guide_view(app, ui);
        return;
    }

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new("Create & Guide")
                    .size(22.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(
                    "Review your configuration, format the USB drive, and generate your personal reinstall guide.",
                )
                .size(13.0)
                .color(TEXT_MUTED),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::secondary_button(ui, "Preview Reinstall Guide", true).clicked() {
                app.build.show_guide_preview = true;
            }
        });
    });
    ui.add_space(12.0);

    // 2x2 Clean Summary Tiles
    let account_label = match &app.config.windows.account_mode {
        AccountMode::LocalAccount { username, .. } => format!("Local Account '{}'", username),
        AccountMode::MicrosoftAccount => "Microsoft Account".into(),
    };
    let bloat_label = match app.ui.bloat_mode {
        SimplePresetMode::None => "No Changes".into(),
        SimplePresetMode::Recommended => format!(
            "Recommended ({} apps removed)",
            app.config.remove_bloatware_ids.len()
        ),
        SimplePresetMode::Custom => format!(
            "Custom ({} apps removed)",
            app.config.remove_bloatware_ids.len()
        ),
    };
    let privacy_count = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| !t.is_extra() && app.config.enabled_tweak_ids.contains(&t.id))
        .count();
    let extras_count = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| t.is_extra() && app.config.enabled_tweak_ids.contains(&t.id))
        .count();
    let priv_label = match app.ui.privacy_mode {
        SimplePresetMode::None => {
            if extras_count > 0 {
                format!("Windows Default (+{extras_count} extras)")
            } else {
                "Windows Default".into()
            }
        }
        SimplePresetMode::Recommended => {
            if extras_count > 0 {
                format!("Recommended ({privacy_count} privacy, {extras_count} extras)")
            } else {
                format!("Recommended ({privacy_count} tweaks)")
            }
        }
        SimplePresetMode::Custom => {
            if extras_count > 0 {
                format!("Custom ({privacy_count} privacy, {extras_count} extras)")
            } else {
                format!("Custom ({privacy_count} tweaks)")
            }
        }
    };
    let iso_label = app
        .media
        .iso_path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("Not selected yet (Step 1)")
        .to_string();
    let usb_label = app
        .selected_usb()
        .map(|d| d.display_label())
        .unwrap_or_else(|| "No USB drive selected (Step 1)".into());

    ui.columns(2, |cols| {
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                egui::RichText::new("System & Media")
                    .size(14.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            let scope_label = match app.config.target_scope {
                TargetScope::ThisPc => "Bootstick for this Computer",
                TargetScope::AnotherPc => "Bootstick for another Computer",
            };
            let edition_label = app
                .config
                .windows
                .image_index
                .and_then(|idx| {
                    app.media
                        .iso_inspection
                        .as_ref()
                        .and_then(|iso| iso.editions.iter().find(|e| e.index == idx))
                        .map(|e| e.name.as_str())
                })
                .unwrap_or("Automatic (BIOS key / choose in Setup)");
            ui.label(format!(
                "OS: {} ({scope_label})",
                app.config.windows.target_os.display_name()
            ));
            ui.label(format!("Edition: {edition_label}"));
            ui.label(format!("ISO: {iso_label}"));
            ui.label(egui::RichText::new(format!("Drive: {usb_label}")).strong());
        });

        theme::card_frame().show(&mut cols[1], |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                egui::RichText::new("Configuration")
                    .size(14.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            let drv_summary = if app.config.target_scope == TargetScope::AnotherPc {
                "Disabled (Another PC)".to_string()
            } else {
                format!("{} selected", app.config.selected_driver_ids.len())
            };
            ui.label(format!(
                "Apps: {} selected  |  Drivers: {drv_summary}",
                app.config.selected_software_ids.len() + app.config.custom_software.len()
            ));
            ui.label(format!(
                "Account: {account_label}  |  PC: {}",
                app.config.windows.computer_name
            ));
            ui.label(format!("Bloatware: {bloat_label}  |  Privacy: {priv_label}"));
            if app.config.target_scope == TargetScope::ThisPc {
                if let Some(target) = app
                    .config
                    .disk_install_plan
                    .iter()
                    .find(|d| d.action == DiskGuideAction::InstallWindows)
                {
                    ui.label(
                        egui::RichText::new(format!(
                            "Guide target: ~{} GB ({}, {})",
                            target.size_gb,
                            target.model,
                            target.bus_kind.label()
                        ))
                        .small()
                        .color(TEXT_MUTED),
                    );
                }
            }
        });
    });

    ui.add_space(12.0);

    // Validation Errors
    let errors: Vec<_> = app
        .config
        .validate()
        .into_iter()
        .filter(|i| i.severity == ValidationSeverity::Error)
        .collect();
    if !errors.is_empty() {
        theme::banner_frame(Color32::from_rgb(65, 22, 26), DANGER).show(ui, |ui| {
            for err in &errors {
                ui.label(egui::RichText::new(format!("! {}", err.message)).color(DANGER));
            }
        });
        ui.add_space(10.0);
    }

    // Main Create Action Card
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let selected_drive = app.selected_usb().cloned();
        let usb_valid = selected_drive
            .as_ref()
            .map(|d| validate_usb_target(d, MIN_USB_SIZE_BYTES).is_ok())
            .unwrap_or(false);
        let iso_ready = app.media.iso_inspection.is_some();

        if !app.elevated {
            theme::banner_frame(Color32::from_rgb(48, 36, 18), WARNING).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(
                            "Administrator privileges are required to format the USB drive.",
                        )
                        .color(WARNING),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Restart as Admin").clicked() {
                            app.relaunch_as_admin(ctx);
                        }
                    });
                });
            });
            ui.add_space(10.0);
        }

        let needs_yes_confirm = selected_drive
            .as_ref()
            .is_some_and(|d| d.looks_like_external_drive());
        let yes_confirmed =
            !needs_yes_confirm || app.build.confirm_wipe_text.trim().eq_ignore_ascii_case("YES");

        if let Some(ref drive) = selected_drive {
            if needs_yes_confirm {
                theme::banner_frame(Color32::from_rgb(56, 38, 16), WARNING).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(format!(
                            "Warning: '{}' ({:.0} GB{}) looks like an external hard drive or SSD! Please double-check that you really want to erase this drive.",
                            drive.friendly_name,
                            drive.size_gb(),
                            if !drive.media_type.is_empty() {
                                format!(", {}", drive.media_type)
                            } else {
                                String::new()
                            }
                        ))
                        .color(WARNING)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Type YES to confirm erasing this external drive:")
                                .color(Color32::from_rgb(255, 224, 150))
                                .strong(),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut app.build.confirm_wipe_text)
                                .hint_text("YES")
                                .desired_width(90.0),
                        );
                    });
                });
                ui.add_space(6.0);
            }
            let confirm_text = if app.build.confirm_wipe {
                format!(
                    "I confirm that all current data on '{}' ({:.1} GB) will be deleted. — Confirmed",
                    drive.friendly_name,
                    drive.size_gb()
                )
            } else {
                format!(
                    "I confirm that all current data on '{}' ({:.1} GB) will be deleted.",
                    drive.friendly_name,
                    drive.size_gb()
                )
            };
            let confirm_color = if app.build.confirm_wipe {
                SUCCESS
            } else {
                DANGER
            };
            ui.checkbox(
                &mut app.build.confirm_wipe,
                egui::RichText::new(confirm_text)
                    .size(13.5)
                    .color(confirm_color),
            );
            ui.add_space(10.0);
        }

        let can_real_build = !app.build.building
            && errors.is_empty()
            && app.elevated
            && usb_valid
            && iso_ready
            && app.build.confirm_wipe
            && yes_confirmed;

        ui.horizontal(|ui| {
            if widgets::primary_button(ui, "Create Bootstick", can_real_build).clicked() {
                if let (Some(drive), Some(iso)) =
                    (selected_drive.clone(), app.media.iso_path.clone())
                {
                    app.start_build(BuildTarget::UsbStick {
                        drive,
                        iso_path: iso,
                    });
                }
            }

            if app.build.building {
                ui.add_space(8.0);
                if widgets::secondary_button(ui, "Cancel", true).clicked() {
                    app.request_cancel_build();
                }
            }

            if !can_real_build && !app.build.building {
                let mut missing = Vec::new();
                if !iso_ready {
                    missing.push("Windows ISO (Step 1)");
                }
                if !usb_valid {
                    missing.push("USB drive >= 8 GB (Step 1)");
                }
                if !app.elevated {
                    missing.push("Administrator privileges");
                }
                if selected_drive.is_some() && !app.build.confirm_wipe {
                    missing.push("Erase confirmation above");
                }
                if !yes_confirmed {
                    missing.push("Type YES for external drive");
                }
                if !missing.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!("Missing: {}", missing.join(", ")))
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
            }
        });

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(
                "Note: Creation runs completely silently in the background (no popups) and takes roughly 5–15 minutes depending on USB speed. Please keep this window open and do not unplug the drive until 'Done' appears.",
            )
            .small()
            .color(TEXT_MUTED),
        );
    });

    // Progress card: title, stage + big percentage, thick bar, average speed / ETA, details toggle
    if app.build.building || !app.build.logs.is_empty() || app.build.error.is_some() {
        ui.add_space(12.0);
        theme::card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let (title, title_color) = if app.build.error.is_some() {
                ("Creating Bootstick failed", DANGER)
            } else if app.build.building {
                ("Creating Bootstick", TEXT_PRIMARY)
            } else {
                ("Bootstick created", SUCCESS)
            };
            ui.label(
                egui::RichText::new(title)
                    .size(20.0)
                    .strong()
                    .color(title_color),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(&app.build.stage)
                        .size(15.5)
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{:.0}%", app.build.progress * 100.0))
                            .size(18.0)
                            .strong()
                            .color(ACCENT_TEXT),
                    );
                });
            });
            ui.add_space(6.0);
            widgets::progress_bar_large(ui, ui.available_width(), 12.0, app.build.progress);
            ui.add_space(8.0);

            if app.build.building {
                const UNPLUG_WARNING: &str =
                    "Do not unplug the USB drive until done - this will take a few minutes";
                // Narrow windows: put the warning on its own line instead of overlapping the stats
                let wide = ui.available_width() >= 780.0;
                ui.horizontal(|ui| {
                    if let Some(ref est) = app.build.transfer_estimate {
                        ui.label(
                            egui::RichText::new(format_transfer_speed(est))
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(14.0);
                        ui.label(
                            egui::RichText::new(format_transfer_remaining(est))
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                    } else if let Some(elapsed) = app.build.elapsed_label() {
                        ui.label(egui::RichText::new(elapsed).size(13.0).color(TEXT_MUTED));
                    }
                    if wide {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(UNPLUG_WARNING)
                                    .size(13.0)
                                    .color(WARNING),
                            );
                        });
                    }
                });
                if !wide {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(UNPLUG_WARNING)
                            .size(13.0)
                            .color(WARNING),
                    );
                }
                ui.add_space(8.0);
            }

            widgets::details_toggle_button(ui, "step5_build_details", &mut app.build.show_logs);

            if let Some(ref err) = app.build.error {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("[ERROR] {err}")).color(DANGER).strong());
            }

            if app.build.show_logs {
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .id_salt("step5_build_logs")
                    .max_height(170.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &app.build.logs {
                            ui.label(
                                egui::RichText::new(line)
                                    .monospace()
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
            }
        });
    }

    ui.add_space(12.0);

    // Collapsible Advanced / Test Options (keeps main screen clean!)
    theme::subtle_card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        widgets::accordion_header(
            ui,
            "create_advanced_accordion",
            "Advanced Options (Verification, XML Preview, Dry-Run Test)",
            &mut app.build.show_advanced,
        );

        if app.build.show_advanced {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.checkbox(
                &mut app.config.verify_after_copy,
                "Verify written files after copying (unbuffered SHA-256 — detects faulty/counterfeit USB drives, slower)",
            );

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !app.build.building && errors.is_empty(),
                        egui::Button::new("Dry-Run Test to Folder (No USB)"),
                    )
                    .clicked()
                {
                    if let Some(folder) = rfd::FileDialog::new()
                        .set_title("Select Output Folder for Safe Dry-Run")
                        .pick_folder()
                    {
                        app.start_build(BuildTarget::DryRunFolder {
                            output_dir: folder,
                            iso_path: app.media.iso_path.clone(),
                        });
                    }
                }
                if ui.button("Preview autounattend.xml").clicked() {
                    match generate_autounattend_xml(&app.config) {
                        Ok(xml) => app.build.xml_preview = Some(xml),
                        Err(e) => app.build.error = Some(e.to_string()),
                    }
                }
            });

            if let Some(ref xml) = app.build.xml_preview.clone() {
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("adv_xml_preview")
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(xml).monospace().small());
                    });
            }
        }
    });

    ui.add_space(12.0);
    render_support_card(ui);
}

fn render_guide_view(app: &mut BootstickApp, ui: &mut egui::Ui) {
    if let Some(ref summary) = app.build.summary.clone() {
        theme::banner_frame(Color32::from_rgb(16, 52, 38), SUCCESS).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(if summary.is_dry_run {
                            "Dry-Run Completed Successfully!"
                        } else {
                            "Your Bootable USB Drive Is Ready!"
                        })
                        .size(17.0)
                        .strong()
                        .color(SUCCESS),
                    );
                    if let Some(ref desktop) = summary.desktop_guide_path {
                        ui.label(
                            egui::RichText::new(format!(
                                "Guide saved to your Desktop: {}",
                                desktop.display()
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Create Another Stick").clicked() {
                        app.build.summary = None;
                        app.build.show_guide_preview = false;
                        app.build.reset_confirmation();
                    }
                });
            });
            for w in &summary.warnings {
                ui.label(egui::RichText::new(format!("Notice: {w}")).small().color(WARNING));
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Reinstall Guide (Preview)")
                    .size(18.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::secondary_button(ui, "Back to Create", true).clicked() {
                    app.build.show_guide_preview = false;
                }
            });
        });
    }

    ui.add_space(10.0);
    let guide = app.current_guide();

    // Guide Title + Boot Key summary card
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            egui::RichText::new(&guide.title)
                .size(16.5)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        widgets::accent_strip(
            ui,
            Color32::from_rgb(20, 34, 54),
            Color32::from_rgb(40, 62, 92),
            ACCENT_TEXT,
            |ui| {
                ui.set_min_width(ui.available_width());
                for line in guide.detected_boot_key_hint.lines() {
                    ui.label(
                        egui::RichText::new(line)
                            .size(13.0)
                            .strong()
                            .color(Color32::from_rgb(219, 234, 254)),
                    );
                }
            },
        );
    });

    if !guide.notes.is_empty() {
        ui.add_space(10.0);
        widgets::accent_strip(
            ui,
            Color32::from_rgb(38, 31, 20),
            Color32::from_rgb(84, 65, 34),
            WARNING,
            |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new("Important Notes")
                        .size(13.0)
                        .strong()
                        .color(WARNING),
                );
                ui.add_space(3.0);
                for note in &guide.notes {
                    ui.label(
                        egui::RichText::new(format!("• {note}"))
                            .size(12.5)
                            .color(Color32::from_rgb(232, 222, 200)),
                    );
                }
            },
        );
    }

    ui.add_space(10.0);

    ui.horizontal(|ui| {
        if let Some(ref summary) = app.build.summary {
            if widgets::primary_button(ui, "Open / Print Guide", true).clicked() {
                let _ = open::that(&summary.html_guide_path);
            }
            if widgets::secondary_button(ui, "Open USB Folder", true).clicked() {
                let _ = open::that(&summary.data_root);
            }
        }
        if widgets::secondary_button(ui, "Save as HTML", true).clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("HTML Document", &["html"])
                .set_file_name("Reinstall_Guide.html")
                .save_file()
            {
                if std::fs::write(&path, &guide.html).is_ok() {
                    let _ = open::that(&path);
                }
            }
        }
    });

    ui.add_space(12.0);

    for section in &guide.sections {
        theme::card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                egui::RichText::new(&section.title)
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            for (idx, step) in section.steps.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{}.", idx + 1))
                            .size(13.5)
                            .strong()
                            .color(SUCCESS),
                    );
                    ui.label(
                        egui::RichText::new(step)
                            .size(13.5)
                            .color(TEXT_PRIMARY),
                    );
                });
                ui.add_space(3.0);
            }
        });
        ui.add_space(10.0);
    }

    if app.build.summary.is_some() {
        render_support_card(ui);
    }
}

const KO_FI_URL: &str = "https://ko-fi.com/troggi1";

fn render_support_card(ui: &mut egui::Ui) {
    let gold_border = Color32::from_rgb(138, 108, 52);
    let gold_title = Color32::from_rgb(234, 186, 86);
    let warm_text = Color32::from_rgb(186, 182, 174);

    egui::Frame::none()
        .fill(Color32::from_rgb(33, 32, 30))
        .stroke(egui::Stroke::new(1.0_f32, gold_border))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let text_w = (ui.available_width() - 120.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.label(
                            egui::RichText::new("Thanks for using Bootstick Maker!")
                                .size(13.5)
                                .strong()
                                .color(gold_title),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(
                                "I'm really glad you're using this tool and hope you enjoy it. If you'd like to support my work, you can leave a small donation on Ko-fi (no account or login required). — Cheers, Troggi",
                            )
                            .size(12.0)
                            .color(warm_text),
                        );
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    ui.vertical(|ui| {
                        ui.add_space(10.0);
                        let (btn_rect, resp) = ui
                            .allocate_exact_size(egui::Vec2::new(96.0, 32.0), egui::Sense::click());
                        let resp = resp.on_hover_text(KO_FI_URL);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let fill = if resp.is_pointer_button_down_on() {
                            Color32::from_rgb(76, 61, 32)
                        } else if resp.hovered() {
                            Color32::from_rgb(68, 55, 30)
                        } else {
                            Color32::from_rgb(56, 46, 26)
                        };
                        let painter = ui.painter();
                        painter.rect_filled(btn_rect, egui::Rounding::same(6.0), fill);
                        painter.rect_stroke(
                            btn_rect,
                            egui::Rounding::same(6.0),
                            egui::Stroke::new(1.0_f32, Color32::from_rgb(176, 134, 56)),
                        );
                        let text_col = Color32::from_rgb(248, 214, 130);
                        let galley = painter.layout_no_wrap(
                            "Donate".to_string(),
                            egui::FontId::proportional(13.0),
                            text_col,
                        );
                        painter.galley(
                            egui::Pos2::new(
                                btn_rect.center().x - galley.size().x * 0.5,
                                btn_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            text_col,
                        );
                        if resp.clicked() {
                            let _ = open::that(KO_FI_URL);
                        }
                    });
                });
            });
        });
}
