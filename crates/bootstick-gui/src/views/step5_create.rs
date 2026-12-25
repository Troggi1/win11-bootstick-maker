//! Step 5 ("Create & Guide"): configuration summary tiles, wipe confirmation & build trigger,
//! live transfer/ETA progress card, advanced dry-run/XML preview, and personal Reinstall Guide view.

use eframe::egui::{self, RichText};

use bootstick_core::guide::{GeneratedGuide, HELP_TITLE};
use bootstick_core::model::{config::TargetScope, windows::AccountMode};
use bootstick_core::unattend::generate_autounattend_xml;
use bootstick_core::usb::{validate_usb_target, BuildTarget, MIN_USB_SIZE_BYTES};

use crate::app::BootstickApp;
use crate::theme::{
    self, rgb, right_aligned, rt, rtb, small, Tone, ACCENT_TEXT, DANGER, DANGER_TEXT, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::{views, widgets};

/// Renders the "Create & Guide" review/build step, or the generated Reinstall Guide once built
/// or while previewing.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    if app.build.summary.is_some() || app.build.show_guide_preview {
        render_guide_view(app, ui);
        return;
    }
    if app.build.building {
        render_building_page(app, ui);
        return;
    }
    theme::page_header_with_actions(
        ui,
        "Create & Guide",
        "Check everything, then create your stick.",
        |ui| {
            if widgets::secondary_button(ui, "Show Guide", true).clicked() {
                app.build.show_guide_preview = true;
            }
        },
    );
    if app.build.error.is_some() {
        render_progress_card(app, ui);
        ui.add_space(12.0);
    }
    render_summary_tiles(app, ui);
    ui.add_space(12.0);
    let valid = views::render_validation_errors(ui, &app.config);
    if !valid {
        ui.add_space(10.0);
    }
    render_action_card(app, ui, ctx);
    ui.add_space(12.0);
    render_advanced_card(app, ui, valid);
}

/// Only what matters while the stick is being created, so nobody has to scroll.
fn render_building_page(app: &mut BootstickApp, ui: &mut egui::Ui) {
    // The page was scrolled down to the button that started this.
    if app
        .build
        .started_at
        .is_some_and(|t| t.elapsed().as_millis() < 500)
    {
        ui.scroll_to_cursor(Some(egui::Align::TOP));
    }
    theme::page_header(
        ui,
        "Creating your stick",
        "You can keep using your PC. Just don't unplug the stick.",
    );
    render_progress_card(app, ui);
    ui.add_space(12.0);
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(rtb("While you wait", 14.5, TEXT_PRIMARY));
                ui.add_space(2.0);
                theme::muted(
                    ui,
                    "Check out your personal guide: how to set up your PC, step by step.",
                );
            });
            right_aligned(ui, |ui| {
                if widgets::primary_button(ui, "Show My Guide", true).clicked() {
                    app.build.show_guide_preview = true;
                }
            });
        });
    });
    ui.add_space(12.0);
    if widgets::donate_card(ui) {
        let _ = open::that(widgets::DONATE_URL);
    }
    ui.add_space(12.0);
    render_summary_tiles(app, ui);
}

fn render_summary_tiles(app: &BootstickApp, ui: &mut egui::Ui) {
    let cfg = &app.config;
    let account = match &cfg.windows.account_mode {
        AccountMode::LocalAccount { username, .. } => format!("{username} (local)"),
        AccountMode::MicrosoftAccount => "Microsoft Account".into(),
    };
    let iso_lbl = app
        .media
        .iso_inspection
        .as_ref()
        .and_then(|i| i.iso_path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("Not selected yet");
    let usb_lbl = app
        .selected_usb()
        .map(|d| d.display_label())
        .unwrap_or_else(|| "Not selected yet".into());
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
        .unwrap_or_else(|| "Automatic".into());

    let mut right = vec![
        ("Account", account),
        ("PC name", cfg.windows.computer_name.clone()),
        ("Apps", cfg.selected_app_count().to_string()),
    ];
    if cfg.target_scope == TargetScope::ThisPc {
        right.push(("Drivers", cfg.selected_driver_ids.len().to_string()));
    }
    right.push(("Apps removed", cfg.remove_bloatware_ids.len().to_string()));
    right.push(("Settings changed", cfg.enabled_tweak_ids.len().to_string()));
    let mut left = vec![
        ("USB stick", usb_lbl),
        ("Windows file", iso_lbl.to_string()),
        ("Edition", ed_lbl),
    ];
    if cfg.target_scope == TargetScope::ThisPc {
        if let Some(t) = cfg.target_install_drive() {
            left.push(("Windows drive", format!("{} (~{} GB)", t.model, t.size_gb)));
        }
    }
    // The left card has the long names, so it gets more room. Empty rows keep both equally high.
    let lines = left.len().max(right.len());
    left.resize(lines, ("", String::new()));
    right.resize(lines, ("", String::new()));
    let width = ui.available_width() - ui.spacing().item_spacing.x;
    ui.horizontal_top(|ui| {
        for (part, title, rows) in [(0.6, "Your stick", left), (0.4, "Your Windows", right)] {
            let size = egui::vec2((width * part).floor(), 0.0);
            let layout = egui::Layout::top_down(egui::Align::LEFT);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                ui.set_width(size.x);
                theme::card(ui, |ui| {
                    theme::card_title(ui, title);
                    ui.add_space(4.0);
                    for (label, value) in rows {
                        ui.horizontal(|ui| {
                            theme::row_label(ui, label, 112.0, 18.0, TEXT_MUTED);
                            ui.add(egui::Label::new(rt(value, 13.0, TEXT_PRIMARY)).truncate());
                        });
                    }
                });
            });
        }
    });
}

/// External hard drives look like sticks, so erasing one needs a typed YES.
fn needs_yes(app: &BootstickApp) -> bool {
    app.selected_usb()
        .is_some_and(|d| d.looks_like_external_drive())
}

/// What has to be done before the stick can be created.
fn still_needed(app: &BootstickApp) -> Vec<&'static str> {
    let (b, m) = (&app.build, &app.media);
    let drive = app.selected_usb();
    let usb_valid = drive.is_some_and(|d| validate_usb_target(d, MIN_USB_SIZE_BYTES).is_ok());
    let said_yes = b.confirm_wipe_text.trim().eq_ignore_ascii_case("YES");
    [
        (!views::is_valid(&app.config), "fix the problem shown above"),
        (m.usb_scanning, "checking USB sticks"),
        (m.iso_inspection.is_none(), "Windows file"),
        (!usb_valid, "USB stick (8 GB or more)"),
        (!app.elevated, "admin rights"),
        (needs_yes(app) && !said_yes, "type YES above"),
        (drive.is_some() && !b.confirm_wipe, "tick the box above"),
    ]
    .into_iter()
    .filter_map(|(missing, what)| missing.then_some(what))
    .collect()
}

/// "Create Bootstick" at the bottom right, where the other steps have "Next".
pub fn render_create_button(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let b = &app.build;
    if b.building || b.summary.is_some() || b.show_guide_preview {
        return;
    }
    let missing = still_needed(app);
    let mut button = widgets::primary_button(ui, "Create Bootstick", missing.is_empty());
    if !missing.is_empty() {
        button = button.on_hover_text(format!("Still needed: {}", missing.join(", ")));
    }
    if !button.clicked() || !missing.is_empty() {
        return;
    }
    let iso = app.media.iso_inspection.as_ref();
    if let (Some(drive), Some(iso_path)) =
        (app.selected_usb().cloned(), iso.map(|i| i.iso_path.clone()))
    {
        app.start_build(BuildTarget::UsbStick { drive, iso_path });
    }
}

fn render_action_card(app: &mut BootstickApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    theme::card(ui, |ui| {
        if !app.elevated {
            theme::banner(ui, Tone::Warning, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Creating a stick needs admin rights.").color(WARNING));
                    right_aligned(ui, |ui| {
                        if ui.button("Restart as Admin").clicked() {
                            app.relaunch_as_admin(ctx);
                        }
                    });
                });
            });
            ui.add_space(10.0);
        }
        if let Some(d) = app.selected_usb().cloned() {
            if needs_yes(app) {
                theme::banner(ui, Tone::Warning, |ui| {
                    let media = if d.media_type.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", d.media_type)
                    };
                    let text = format!(
                        "'{}' ({:.0} GB{media}) looks like an external hard drive. Do you really want to erase it?",
                        d.friendly_name,
                        d.size_gb()
                    );
                    ui.label(RichText::new(text).color(WARNING).strong());
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let col = Tone::Warning.colors().2;
                        ui.label(RichText::new("Type YES to erase it:").color(col).strong());
                        ui.add(
                            egui::TextEdit::singleline(&mut app.build.confirm_wipe_text)
                                .hint_text("YES")
                                .desired_width(90.0),
                        );
                    });
                });
                ui.add_space(6.0);
            }
            let text = format!(
                "I accept that everything on '{}' ({:.1} GB) will be deleted",
                d.friendly_name,
                d.size_gb()
            );
            let accept = &mut app.build.confirm_wipe;
            theme::checkbox_with(ui, accept, RichText::new(text).size(14.0), DANGER_TEXT);
            ui.add_space(4.0);
        }
        let missing = still_needed(app);
        let status = if missing.is_empty() {
            "All set. This takes about 5–15 minutes, and you can keep using your PC.".into()
        } else {
            format!("Still needed: {}", missing.join(", "))
        };
        ui.label(rt(status, 12.5, TEXT_MUTED));
    });
}

/// Live progress while creating the stick, or what went wrong.
fn render_progress_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use std::sync::atomic::Ordering;
    let b = &mut app.build;
    theme::card(ui, |ui| {
        let cancelling = b.building && b.cancel.load(Ordering::Relaxed);
        let (title, col) = match () {
            _ if b.error.is_some() => ("Creating the stick failed", DANGER),
            _ if cancelling => ("Cancelling...", TEXT_PRIMARY),
            _ => (b.stage.as_str(), TEXT_PRIMARY),
        };
        ui.horizontal(|ui| {
            ui.label(rtb(title, 17.0, col));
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
            ui.horizontal(|ui| {
                ui.label(rt(b.remaining_label(), 14.5, TEXT_PRIMARY));
                right_aligned(ui, |ui| ui.label(rt(b.details_label(), 13.0, TEXT_MUTED)));
            });
            ui.add_space(10.0);
        }

        ui.horizontal(|ui| {
            widgets::details_toggle_button(ui, "step5_build_details", &mut b.show_logs);
            if b.building {
                right_aligned(ui, |ui| {
                    if widgets::secondary_button(ui, "Cancel", !cancelling).clicked() {
                        b.cancel.store(true, Ordering::Relaxed);
                    }
                });
            }
        });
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
            "More options",
            &mut app.build.show_advanced,
        );
        if !app.build.show_advanced {
            return;
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        theme::checkbox(
            ui,
            &mut app.config.verify_after_copy,
            "Check the stick for errors afterwards (slower)",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(config_valid, egui::Button::new("Test Without a Stick..."))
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
                    "Hide Setup File"
                } else {
                    "Show Setup File"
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
                            "Test completed!"
                        } else {
                            "Your stick is ready!"
                        },
                        17.0,
                        SUCCESS,
                    ));
                    if s.desktop_guide_path.is_some() {
                        small(ui, "Your guide is on the desktop.", TEXT_MUTED);
                    }
                });
                right_aligned(ui, |ui| {
                    if ui.small_button("Create Another Stick").clicked() {
                        reset = true;
                    }
                });
            });
            for w in &s.warnings {
                small(ui, w, WARNING);
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.label(rtb("Your Guide", 18.0, TEXT_PRIMARY));
            right_aligned(ui, |ui| {
                let label = if app.build.building {
                    "Back to Progress"
                } else {
                    "Back"
                };
                if widgets::secondary_button(ui, label, true).clicked() {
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
        if widgets::primary_button(ui, "Photo for My Phone", true)
            .on_hover_text("No printer? Shows the whole guide on one screen.")
            .clicked()
        {
            let p = std::env::temp_dir().join("Bootstick_Guide_Photo.html");
            match std::fs::write(&p, guide.photo_html()) {
                Ok(_) => {
                    let _ = open::that(&p);
                }
                Err(e) => save_err = Some(format!("Could not open the guide: {e}")),
            }
        }
        if let Some(ref s) = app.build.summary {
            if widgets::secondary_button(ui, "Open or Print", true).clicked() {
                let _ = open::that(&s.html_guide_path);
            }
            if widgets::secondary_button(ui, "Open Stick", true).clicked() {
                let _ = open::that(&s.root);
            }
        }
        if widgets::secondary_button(ui, "Save...", true).clicked() {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("HTML Document", &["html"])
                .set_file_name("Reinstall_Guide.html")
                .save_file()
            {
                match std::fs::write(&p, &guide.html) {
                    Ok(_) => {
                        let _ = open::that(&p);
                    }
                    Err(e) => save_err = Some(format!("Could not save the guide: {e}")),
                }
            }
        }
    });

    ui.add_space(12.0);
    for (n, sec) in guide.sections.iter().enumerate() {
        theme::card(ui, |ui| {
            theme::card_title(ui, &format!("{}. {}", n + 1, sec.title));
            ui.add_space(6.0);
            if let Some(w) = &sec.warning {
                theme::banner(ui, Tone::Warning, |ui| {
                    ui.label(rt(w, 13.5, Tone::Warning.colors().2));
                });
                ui.add_space(6.0);
            }
            for (i, step) in sec.steps.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(rtb(format!("{}.", i + 1), 13.5, SUCCESS));
                    ui.label(rt(step.to_string(), 13.5, TEXT_PRIMARY));
                });
                ui.add_space(3.0);
            }
            if let Some(tip) = &sec.tip {
                ui.label(rt(format!("Tip: {tip}"), 13.0, TEXT_MUTED));
            }
            if !sec.help.is_empty() {
                ui.add_space(4.0);
                theme::group_title(ui, HELP_TITLE);
                for h in &sec.help {
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(rtb(h.problem, 13.5, TEXT_PRIMARY));
                    ui.label(rt(h.fix, 13.0, TEXT_MUTED));
                }
            }
        });
        ui.add_space(10.0);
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
