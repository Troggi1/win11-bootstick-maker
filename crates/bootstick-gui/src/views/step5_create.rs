//! Step 5 ("Create & Guide"): configuration summary tiles, wipe confirmation & build trigger,
//! live transfer/ETA progress card, advanced dry-run/XML preview, and personal Reinstall Guide view.

use eframe::egui::{self, vec2, RichText};

use bootstick_core::guide::GeneratedGuide;
use bootstick_core::model::{config::TargetScope, windows::AccountMode};
use bootstick_core::unattend::generate_autounattend_xml;
use bootstick_core::usb::{
    format_transfer_remaining, format_transfer_speed, validate_usb_target, BuildTarget,
    MIN_USB_SIZE_BYTES,
};

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{
    self, rgb, right_aligned, rnd, rt, rtb, small, stroke, Tone, ACCENT_TEXT, DANGER, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::{views, widgets};

const KO_FI_URL: &str = "https://ko-fi.com/troggi1";

/// Renders the "Create & Guide" review/build step, or the generated Reinstall Guide once built
/// or while previewing.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    if app.build.summary.is_some() || app.build.show_guide_preview {
        render_guide_view(app, ui);
        return;
    }
    theme::page_header_with_actions(
        ui, "Create & Guide",
        "Review your configuration, format the USB drive, and generate your personal reinstall guide.",
        |ui| if widgets::secondary_button(ui, "Preview Reinstall Guide", !app.build.building).clicked() { app.build.show_guide_preview = true; },
    );
    render_summary_tiles(app, ui);
    ui.add_space(12.0);
    let valid = views::render_validation_errors(ui, &app.config);
    if !valid {
        ui.add_space(10.0);
    }
    render_action_card(app, ui, ctx, valid);
    if app.build.building || !app.build.logs.is_empty() || app.build.error.is_some() {
        ui.add_space(12.0);
        render_progress_card(app, ui);
    }
    ui.add_space(12.0);
    render_advanced_card(app, ui, valid);
    ui.add_space(12.0);
    render_support_card(ui);
}

fn render_summary_tiles(app: &BootstickApp, ui: &mut egui::Ui) {
    use SimplePresetMode::*;
    let cfg = &app.config;
    let account = match &cfg.windows.account_mode {
        AccountMode::LocalAccount { username, .. } => format!("Local Account '{username}'"),
        AccountMode::MicrosoftAccount => "Microsoft Account".into(),
    };
    let bloat = match app.ui.bloat_mode {
        None => "No Changes".into(),
        Recommended => format!(
            "Recommended ({} apps removed)",
            cfg.remove_bloatware_ids.len()
        ),
        Custom => format!("Custom ({} apps removed)", cfg.remove_bloatware_ids.len()),
    };
    let (mut priv_n, mut extra_n) = (0usize, 0usize);
    for t in app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| cfg.enabled_tweak_ids.contains(&t.id))
    {
        if t.is_extra() {
            extra_n += 1;
        } else {
            priv_n += 1;
        }
    }
    let priv_lbl = match (app.ui.privacy_mode, extra_n) {
        (None, 0) => "Windows Default".into(),
        (None, e) => format!("Windows Default (+{e} extras)"),
        (m, 0) => format!(
            "{} ({priv_n} tweaks)",
            if m == Recommended {
                "Recommended"
            } else {
                "Custom"
            }
        ),
        (m, e) => format!(
            "{} ({priv_n} privacy, {e} extras)",
            if m == Recommended {
                "Recommended"
            } else {
                "Custom"
            }
        ),
    };
    let iso_lbl = app
        .media
        .iso_inspection
        .as_ref()
        .and_then(|i| i.iso_path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("Not selected yet (Step 1)");
    let usb_lbl = app
        .selected_usb()
        .map(|d| d.display_label())
        .unwrap_or_else(|| "No USB drive selected (Step 1)".into());
    let scope_lbl = if cfg.target_scope == TargetScope::ThisPc {
        "Bootstick for this Computer"
    } else {
        "Bootstick for another Computer"
    };
    let ed_lbl = cfg
        .windows
        .image_index
        .map(|idx| {
            app.media
                .iso_inspection
                .as_ref()
                .and_then(|iso| iso.editions.iter().find(|e| e.index == idx))
                .map(|e| e.name.clone())
                .or_else(|| cfg.windows.edition_id.clone())
                .unwrap_or_else(|| format!("Edition Index {idx}"))
        })
        .unwrap_or_else(|| "Automatic (BIOS key / choose in Setup)".into());

    ui.columns(2, |cols| {
        theme::card(&mut cols[0], |ui| {
            ui.label(rtb("System & Media", 14.0, TEXT_PRIMARY));
            ui.add_space(4.0);
            ui.label(format!(
                "OS: {} ({scope_lbl})",
                cfg.windows.target_os.display_name()
            ));
            ui.label(format!("Edition: {ed_lbl}"));
            ui.label(format!("ISO: {iso_lbl}"));
            ui.label(RichText::new(format!("Drive: {usb_lbl}")).strong());
        });
        theme::card(&mut cols[1], |ui| {
            ui.label(rtb("Configuration", 14.0, TEXT_PRIMARY));
            ui.add_space(4.0);
            let drv = if cfg.target_scope == TargetScope::AnotherPc {
                "Disabled (Another PC)".into()
            } else {
                format!("{} selected", cfg.selected_driver_ids.len())
            };
            ui.label(format!(
                "Apps: {} selected  |  Drivers: {drv}",
                cfg.selected_app_count()
            ));
            ui.label(format!(
                "Account: {account}  |  PC: {}",
                cfg.windows.computer_name
            ));
            ui.label(format!("Bloatware: {bloat}  |  Privacy: {priv_lbl}"));
            if cfg.target_scope == TargetScope::ThisPc {
                if let Some(t) = cfg.target_install_drive() {
                    small(
                        ui,
                        format!(
                            "Guide target: ~{} GB ({}, {})",
                            t.size_gb,
                            t.model,
                            t.bus_kind.label()
                        ),
                        TEXT_MUTED,
                    );
                }
            }
        });
    });
}

fn render_action_card(
    app: &mut BootstickApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    config_valid: bool,
) {
    theme::card(ui, |ui| {
        let drive = app.selected_usb().cloned();
        let usb_valid = drive
            .as_ref()
            .is_some_and(|d| validate_usb_target(d, MIN_USB_SIZE_BYTES).is_ok());
        let iso_ready = app.media.iso_inspection.is_some();

        if !app.elevated {
            theme::banner(ui, Tone::Warning, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            "Administrator privileges are required to format the USB drive.",
                        )
                        .color(WARNING),
                    );
                    right_aligned(ui, |ui| {
                        if ui
                            .add_enabled(!app.build.building, egui::Button::new("Restart as Admin"))
                            .clicked()
                        {
                            app.relaunch_as_admin(ctx);
                        }
                    });
                });
            });
            ui.add_space(10.0);
        }

        let needs_yes = drive
            .as_ref()
            .is_some_and(|d| d.looks_like_external_drive());
        let yes_ok = !needs_yes
            || app
                .build
                .confirm_wipe_text
                .trim()
                .eq_ignore_ascii_case("YES");

        if let Some(ref d) = drive {
            ui.add_enabled_ui(!app.build.building, |ui| {
                if needs_yes {
                    theme::banner(ui, Tone::Warning, |ui| {
                        let media = if d.media_type.is_empty() { String::new() } else { format!(", {}", d.media_type) };
                        ui.label(RichText::new(format!("Warning: '{}' ({:.0} GB{media}) looks like an external hard drive or SSD! Please double-check that you really want to erase this drive.", d.friendly_name, d.size_gb())).color(WARNING).strong());
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Type YES to confirm erasing this external drive:").color(Tone::Warning.colors().2).strong());
                            ui.add(egui::TextEdit::singleline(&mut app.build.confirm_wipe_text).hint_text("YES").desired_width(90.0));
                        });
                    });
                    ui.add_space(6.0);
                }
                let text = format!("I confirm that all current data on '{}' ({:.1} GB) will be deleted.{}", d.friendly_name, d.size_gb(), if app.build.confirm_wipe { " — Confirmed" } else { "" });
                let col = if app.build.confirm_wipe { SUCCESS } else { DANGER };
                ui.checkbox(&mut app.build.confirm_wipe, rt(text, 13.5, col));
            });
            ui.add_space(10.0);
        }

        let (b, m) = (&mut app.build, &app.media);
        let can_build = !b.building
            && !m.usb_scanning
            && config_valid
            && app.elevated
            && usb_valid
            && iso_ready
            && b.confirm_wipe
            && yes_ok;
        let mut start_usb = false;
        ui.horizontal(|ui| {
            if widgets::primary_button(ui, "Create Bootstick", can_build).clicked() {
                start_usb = true;
            }
            if b.building {
                ui.add_space(8.0);
                if widgets::secondary_button(ui, "Cancel", true).clicked() {
                    b.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if !can_build {
                let missing: Vec<_> = [
                    (m.usb_scanning, "Scanning USB drives..."),
                    (!iso_ready, "Windows ISO (Step 1)"),
                    (!usb_valid, "USB drive >= 8 GB (Step 1)"),
                    (!app.elevated, "Administrator privileges"),
                    (
                        drive.is_some() && !b.confirm_wipe,
                        "Erase confirmation above",
                    ),
                    (!yes_ok, "Type YES for external drive"),
                ]
                .into_iter()
                .filter_map(|(cond, msg)| cond.then_some(msg))
                .collect();
                if !missing.is_empty() {
                    ui.add_space(8.0);
                    small(ui, format!("Missing: {}", missing.join(", ")), TEXT_MUTED);
                }
            }
        });
        if start_usb {
            if let (Some(d), Some(iso)) = (
                drive.clone(),
                app.media
                    .iso_inspection
                    .as_ref()
                    .map(|i| i.iso_path.clone()),
            ) {
                app.start_build(BuildTarget::UsbStick {
                    drive: d,
                    iso_path: iso,
                });
            }
        }
        ui.add_space(8.0);
        small(ui, "Note: Creation runs completely silently in the background (no popups) and takes roughly 5–15 minutes depending on USB speed. Please keep this window open and do not unplug the drive until 'Done' appears.", TEXT_MUTED);
    });
}

fn render_progress_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let b = &mut app.build;
    theme::card(ui, |ui| {
        let (title, col) = if b.error.is_some() {
            ("Creating Bootstick failed", DANGER)
        } else if b.building {
            ("Creating Bootstick", TEXT_PRIMARY)
        } else {
            ("Bootstick created", SUCCESS)
        };
        ui.label(rtb(title, 20.0, col));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(rt(&b.stage, 15.5, TEXT_PRIMARY));
            right_aligned(ui, |ui| {
                ui.label(rtb(
                    format!("{:.0}%", b.progress * 100.0),
                    18.0,
                    ACCENT_TEXT,
                ))
            });
        });
        ui.add_space(6.0);
        widgets::progress_bar_large(ui, ui.available_width(), 12.0, b.progress);
        ui.add_space(8.0);

        if b.building {
            const UNPLUG: &str =
                "Do not unplug the USB drive until done - this will take a few minutes";
            let wide = ui.available_width() >= 780.0;
            ui.horizontal(|ui| {
                if let Some(ref est) = b.transfer_estimate {
                    ui.label(rt(format_transfer_speed(est), 13.0, TEXT_MUTED));
                    ui.add_space(14.0);
                    ui.label(rt(format_transfer_remaining(est), 13.0, TEXT_MUTED));
                } else if let Some(el) = b.elapsed_label() {
                    ui.label(rt(el, 13.0, TEXT_MUTED));
                }
                if wide {
                    right_aligned(ui, |ui| ui.label(rt(UNPLUG, 13.0, WARNING)));
                }
            });
            // Narrow windows: put the warning on its own line instead of overlapping the stats.
            if !wide {
                ui.add_space(4.0);
                ui.label(rt(UNPLUG, 13.0, WARNING));
            }
            ui.add_space(8.0);
        }

        widgets::details_toggle_button(ui, "step5_build_details", &mut b.show_logs);
        if let Some(ref err) = b.error {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("[ERROR] {err}"))
                    .color(DANGER)
                    .strong(),
            );
        }
        if b.show_logs {
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("step5_build_logs")
                .max_height(170.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &b.logs {
                        ui.label(RichText::new(line).monospace().small().color(TEXT_MUTED));
                    }
                });
        }
    });
}

fn render_advanced_card(app: &mut BootstickApp, ui: &mut egui::Ui, config_valid: bool) {
    theme::subtle_card(ui, |ui| {
        widgets::accordion_header(
            ui,
            "create_advanced_accordion",
            "Advanced Options (Verification, XML Preview, Dry-Run Test)",
            &mut app.build.show_advanced,
        );
        if !app.build.show_advanced {
            return;
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        ui.add_enabled(!app.build.building, egui::Checkbox::new(&mut app.config.verify_after_copy, "Verify written files after copying (unbuffered SHA-256 — detects faulty/counterfeit USB drives, slower)"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !app.build.building && config_valid,
                    egui::Button::new("Dry-Run Test to Folder (No USB)"),
                )
                .clicked()
            {
                if let Some(folder) = rfd::FileDialog::new()
                    .set_title("Select Output Folder for Safe Dry-Run")
                    .pick_folder()
                {
                    app.start_build(BuildTarget::DryRunFolder { output_dir: folder });
                }
            }
            if ui
                .button(if app.build.show_xml_preview {
                    "Hide autounattend.xml Preview"
                } else {
                    "Preview autounattend.xml"
                })
                .clicked()
            {
                app.build.show_xml_preview = !app.build.show_xml_preview;
            }
        });
        if app.build.show_xml_preview {
            ui.add_space(8.0);
            match generate_autounattend_xml(&app.config) {
                Ok(xml) => {
                    egui::ScrollArea::vertical()
                        .id_salt("adv_xml_preview")
                        .max_height(160.0)
                        .show(ui, |ui| ui.label(RichText::new(xml).monospace().small()));
                }
                Err(e) => small(ui, format!("Cannot generate XML: {e}"), DANGER),
            }
        }
    });
}

fn render_guide_view(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let (mut reset, mut back, mut save_err) = (false, false, None);
    if let Some(ref s) = app.build.summary {
        theme::banner(ui, Tone::Success, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(rtb(
                        if s.is_dry_run {
                            "Dry-Run Completed Successfully!"
                        } else {
                            "Your Bootable USB Drive Is Ready!"
                        },
                        17.0,
                        SUCCESS,
                    ));
                    if let Some(ref d) = s.desktop_guide_path {
                        small(
                            ui,
                            format!("Guide saved to your Desktop: {}", d.display()),
                            TEXT_MUTED,
                        );
                    }
                });
                right_aligned(ui, |ui| {
                    if ui.small_button("Create Another Stick").clicked() {
                        reset = true;
                    }
                });
            });
            for w in &s.warnings {
                small(ui, format!("Notice: {w}"), WARNING);
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.label(rtb("Reinstall Guide (Preview)", 18.0, TEXT_PRIMARY));
            right_aligned(ui, |ui| {
                if widgets::secondary_button(ui, "Back to Create", true).clicked() {
                    back = true;
                }
            });
        });
    }

    ui.add_space(10.0);
    let preview: Option<GeneratedGuide> = app.build.summary.is_none().then(|| app.preview_guide());
    let guide = app
        .build
        .summary
        .as_ref()
        .map(|s| &s.guide)
        .unwrap_or_else(|| preview.as_ref().unwrap());

    theme::card(ui, |ui| {
        ui.label(rtb(&guide.title, 16.5, TEXT_PRIMARY));
        ui.add_space(6.0);
        widgets::accent_strip(ui, rgb(20, 34, 54), rgb(40, 62, 92), ACCENT_TEXT, |ui| {
            ui.set_min_width(ui.available_width());
            for line in guide.detected_boot_key_hint.lines() {
                ui.label(rtb(line, 13.0, Tone::Info.colors().2));
            }
        });
    });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if let Some(ref s) = app.build.summary {
            if widgets::primary_button(ui, "Open / Print Guide", true).clicked() {
                let _ = open::that(&s.html_guide_path);
            }
            if widgets::secondary_button(ui, "Open USB Folder", true).clicked() {
                let _ = open::that(&s.root);
            }
        }
        if widgets::secondary_button(ui, "Save as HTML", true).clicked() {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("HTML Document", &["html"])
                .set_file_name("Reinstall_Guide.html")
                .save_file()
            {
                match std::fs::write(&p, &guide.html) {
                    Ok(_) => {
                        let _ = open::that(&p);
                    }
                    Err(e) => save_err = Some(format!("Failed to save HTML guide: {e}")),
                }
            }
        }
    });

    ui.add_space(12.0);
    for (n, sec) in guide.sections.iter().enumerate() {
        theme::card(ui, |ui| {
            theme::card_title(ui, &format!("{}. {}", n + 1, sec.title));
            ui.add_space(6.0);
            for (i, step) in sec.steps.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(rtb(format!("{}.", i + 1), 13.5, SUCCESS));
                    ui.label(rt(step, 13.5, TEXT_PRIMARY));
                });
                ui.add_space(3.0);
            }
        });
        ui.add_space(10.0);
    }

    if app.build.summary.is_some() {
        render_support_card(ui);
    }
    if let Some(err) = save_err {
        app.ui.status_banner = Some((err, true));
    }
    if reset {
        app.build.reset_run();
    } else if back {
        app.build.show_guide_preview = false;
    }
}

fn render_support_card(ui: &mut egui::Ui) {
    theme::box_frame(rgb(33, 32, 30), rgb(138, 108, 52), 8.0, 14.0, 12.0).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            // Text column with a hard wrap width, button vertically centred in its own column.
            let tw = (ui.available_width() - 132.0).max(200.0);
            let th = ui.allocate_ui_with_layout(vec2(tw, 0.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_max_width(tw);
                ui.label(rtb("Thanks for using Bootstick Maker!", 13.5, rgb(234, 186, 86)));
                ui.add_space(2.0);
                ui.label(rt("I'm really glad you're using this tool and hope you enjoy it. If you'd like to support my work, you can leave a small donation on Ko-fi (no account or login required). — Cheers, Troggi", 12.0, rgb(186, 182, 174)));
            }).response.rect.height();
            ui.add_space((ui.available_width() - 104.0).max(0.0));
            ui.vertical(|ui| {
                ui.add_space(((th - 32.0) * 0.5).max(0.0));
                let btn = egui::Button::new(rt("Donate", 13.0, rgb(248, 214, 130)))
                    .fill(rgb(56, 46, 26)).stroke(stroke(1.0, rgb(176, 134, 56))).rounding(rnd(6.0)).min_size(vec2(104.0, 32.0));
                let resp = ui.add(btn).on_hover_text(KO_FI_URL);
                if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                if resp.clicked() { let _ = open::that(KO_FI_URL); }
            });
        });
    });
}
