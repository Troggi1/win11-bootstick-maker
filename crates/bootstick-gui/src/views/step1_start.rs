//! Step 1 ("USB & ISO"): target PC scope selection, USB flash drive picker, and Windows 11 ISO inspection.

use crate::app::BootstickApp;
use crate::theme::{
    self, right_aligned, rt, rtb, small, Tone, ACCENT_TEXT, DANGER, DANGER_TEXT, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::widgets;
use bootstick_core::model::config::TargetScope;
use eframe::egui::{self, pos2, Color32, Rect, Vec2};

/// Renders the "USB & ISO" setup step.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "USB & ISO",
        "Pick your PC, your USB stick and the Windows file.",
    );

    // 1. Target PC mode (Windows 11 x64 UEFI)
    theme::section_title(ui, "Which PC is it for?");
    let is_this_pc = app.config.target_scope == TargetScope::ThisPc;
    ui.columns(2, |cols| {
        let (r_this, _) =
            widgets::selectable_card(&mut cols[0], "scope_card_this_pc", is_this_pc, 88.0, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::hover());
                    widgets::paint_win11_logo(ui.painter(), r);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(rtb("This PC", 15.5, TEXT_PRIMARY));
                        ui.add_space(2.0);
                        theme::muted(
                            ui,
                            "Brings your drivers along and makes a guide for your PC.",
                        );
                    });
                });
            });
        if r_this.clicked() {
            app.set_target_scope(TargetScope::ThisPc);
        }

        let (r_other, _) = widgets::selectable_card(
            &mut cols[1],
            "scope_card_other_pc",
            !is_this_pc,
            88.0,
            |ui| {
                ui.label(rtb("Another PC", 15.5, TEXT_PRIMARY));
                ui.add_space(2.0);
                theme::muted(ui, "Works on any Windows 11 PC.");
            },
        );
        if r_other.clicked() {
            app.set_target_scope(TargetScope::AnotherPc);
        }
    });

    // 2. Select USB flash drive
    ui.add_space(16.0);
    theme::section_title(ui, "USB stick");
    let drives = app.media.usb_drives.clone();
    if drives.is_empty() {
        let (title, text) = match &app.media.usb_error {
            // PowerShell errors span many lines; the first one names the problem.
            Some(e) => (
                "Could not read your USB sticks",
                format!(
                    "Click Scan to try again. ({})",
                    e.lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(160)
                        .collect::<String>()
                ),
            ),
            None => (
                "No USB stick found yet",
                "Plug one in and it shows up here. 16 GB or more is best.".into(),
            ),
        };
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                widgets::paint_usb_icon(ui.painter(), r, false);
                ui.add_space(6.0);
                let w = (ui.available_width() - 110.0).max(200.0);
                ui.vertical(|ui| {
                    ui.set_max_width(w);
                    ui.label(rtb(title, 14.5, TEXT_PRIMARY));
                    small(ui, text, TEXT_MUTED);
                });
                right_aligned(ui, |ui| scan_button(app, ui));
            });
        });
    } else {
        for (idx, drive) in drives.iter().enumerate() {
            let sel = app.media.selected_usb_disk == Some(drive.disk_number);
            let ok = drive.size_bytes >= bootstick_core::usb::MIN_USB_SIZE_BYTES;
            let letters = if drive.drive_letters.is_empty() {
                format!("Disk {}", drive.disk_number)
            } else {
                drive.drive_letters.join(", ")
            };
            let (resp, _) =
                widgets::selectable_card(ui, ("usb_card", drive.disk_number), sel, 64.0, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                        widgets::paint_usb_icon(ui.painter(), r, sel);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(rtb(
                                    format!(
                                        "{} ({letters}) – {:.1} GB",
                                        drive.friendly_name,
                                        drive.size_gb()
                                    ),
                                    15.0,
                                    TEXT_PRIMARY,
                                ));
                                if !ok {
                                    ui.label(
                                        egui::RichText::new("Too small (min. 8 GB)")
                                            .small()
                                            .strong()
                                            .color(DANGER),
                                    );
                                } else if drive.looks_like_external_drive() {
                                    ui.label(
                                        egui::RichText::new("Is this an external hard drive?")
                                            .small()
                                            .strong()
                                            .color(WARNING),
                                    );
                                }
                            });
                            if ok {
                                ui.label(rt("Everything on it will be erased", 12.0, TEXT_MUTED));
                            }
                        });
                    });
                });
            if resp.clicked() {
                app.select_usb_drive(drive);
                if app.config.hardware_profile.is_none() {
                    app.trigger_hardware_scan();
                }
            }
            if idx == 0 {
                // On top of the card, left of its check mark
                let r = resp.rect;
                let at = Rect::from_min_max(
                    pos2(r.right() - 140.0, r.top()),
                    pos2(r.right() - 40.0, r.bottom()),
                );
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                let mut over = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(layout));
                scan_button(app, &mut over);
            }
            ui.add_space(6.0);
        }
    }

    // 3. Select Windows 11 ISO & edition
    ui.add_space(16.0);
    theme::section_title(ui, "Windows 11 file (ISO)");
    let iso_ready = app.media.iso_inspection.is_some();
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let m = &app.media;
                if m.iso_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking the file...");
                    });
                } else if let Some(ref info) = m.iso_inspection {
                    let gb = info.iso_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    let fname = info
                        .iso_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Windows11.iso");
                    ui.horizontal(|ui| {
                        ui.label(rtb(format!("{fname} ({gb:.1} GB)"), 14.5, TEXT_PRIMARY));
                        let fill = Tone::Success.colors().0;
                        widgets::status_pill(ui, "Ready", SUCCESS, fill, fill, 20.0);
                    });
                    let lang = if info.available_languages.is_empty() {
                        "Windows 11".into()
                    } else {
                        format!("Windows 11 · {}", info.available_languages.join(", "))
                    };
                    theme::muted(ui, lang);
                } else if let Some(ref err) = m.iso_error {
                    ui.label(
                        egui::RichText::new(format!("This file does not work: {err}"))
                            .color(DANGER),
                    );
                } else {
                    ui.label(rtb("No file selected yet", 14.5, TEXT_PRIMARY));
                    small(
                        ui,
                        "Download it for free from Microsoft, then select it here.",
                        TEXT_MUTED,
                    );
                }
            });
            right_aligned(ui, |ui| {
                if widgets::secondary_button(ui, "Select File...", true).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .set_title("Select Official Windows 11 ISO")
                        .add_filter("ISO Image", &["iso"])
                        .pick_file()
                    {
                        app.trigger_iso_inspection(p);
                    }
                }
                if ui
                    .add(
                        egui::Button::new(rt("Download from Microsoft", 12.5, ACCENT_TEXT))
                            .fill(Color32::TRANSPARENT)
                            .min_size(egui::vec2(0.0, 34.0)),
                    )
                    .clicked()
                {
                    let _ = open::that(app.config.windows.target_os.official_download_url());
                }
            });
        });
        if !iso_ready && !app.media.iso_loading {
            ui.add_space(4.0);
            ui.label(rt(
                    "Careful: you need the \"Disk Image (ISO)\" at the bottom of Microsoft's page, not the \"Download Now\" buttons above it.",
                    12.5,
                    DANGER_TEXT,
                ));
        }
    });

    if let Some((warn, notice)) = app
        .media
        .iso_inspection
        .as_ref()
        .and_then(|i| i.bootloader_cert.as_ref())
        .and_then(|c| c.user_notice(is_this_pc))
    {
        ui.add_space(8.0);
        if warn {
            theme::banner(ui, Tone::Warning, |ui| {
                small(ui, notice, Tone::Warning.colors().2)
            });
        } else {
            small(ui, notice, TEXT_MUTED);
        }
    }
}

fn scan_button(app: &mut BootstickApp, ui: &mut egui::Ui) {
    if app.media.usb_scanning {
        ui.spinner();
    } else if widgets::secondary_button(ui, "Scan", true).clicked() {
        app.trigger_usb_scan();
    }
}
