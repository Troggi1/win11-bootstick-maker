use eframe::egui::{self, Color32, Vec2};

use bootstick_core::model::os::TargetOs;

use crate::app::BootstickApp;
use crate::theme::{self, CYAN, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    // --- 1. Betriebssystem auswählen (exact mockup aesthetic!) ---
    ui.label(
        egui::RichText::new("Select Operating System")
            .size(17.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let is_win11 = app.config.windows.target_os == TargetOs::Windows11;
    ui.columns(2, |cols| {
        let (resp11, _) = widgets::selectable_glow_card(
            &mut cols[0],
            "os_card_win11",
            is_win11,
            96.0,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), egui::Sense::hover());
                    widgets::paint_win11_logo(ui.painter(), logo_rect);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("Windows 11")
                                .size(19.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new("Latest Features & Security (64-Bit)")
                                .size(12.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            },
        );
        if resp11.clicked() {
            app.set_target_os(TargetOs::Windows11);
        }

        let (resp10, _) = widgets::selectable_glow_card(
            &mut cols[1],
            "os_card_win10",
            !is_win11,
            96.0,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(42.0, 42.0), egui::Sense::hover());
                    widgets::paint_win10_logo(ui.painter(), logo_rect);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("Windows 10")
                                .size(19.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new("Stable & Proven (64-Bit)")
                                .size(12.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            },
        );
        if resp10.clicked() {
            app.set_target_os(TargetOs::Windows10);
        }
    });

    if !is_win11 {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "Note: Mainstream support for Windows 10 Home/Pro ended in October 2025 (only ESU/LTSC continue receiving regular updates).",
            )
            .small()
            .color(WARNING),
        );
    }

    ui.add_space(16.0);

    // --- 2. Select USB Drive ---
    ui.label(
        egui::RichText::new("Select USB Drive")
            .size(17.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let drives = app.media.usb_drives.clone();
    if drives.is_empty() {
        ui.horizontal(|ui| {
            let card_w = (ui.available_width() - 125.0).max(300.0);
            ui.allocate_ui(Vec2::new(card_w, 72.0), |ui| {
                theme::banner_frame(Color32::from_rgb(42, 34, 20), WARNING).show(ui, |ui| {
                    ui.set_min_width(card_w - 28.0);
                    ui.label(
                        egui::RichText::new(
                            "No USB drive detected — please plug in a USB flash drive (16 GB+ recommended).",
                        )
                        .color(Color32::from_rgb(255, 224, 150)),
                    );
                });
            });
            ui.add_space(8.0);
            if app.media.usb_scanning {
                ui.spinner();
            } else if widgets::secondary_button(ui, "Scan", true).clicked() {
                app.trigger_usb_scan();
            }
        });
    } else {
        for (idx, drive) in drives.iter().enumerate() {
            let selected = app.media.selected_usb_disk == Some(drive.disk_number);
            let size_ok = drive.size_bytes >= bootstick_core::usb::MIN_USB_SIZE_BYTES;
            let letters = if drive.drive_letters.is_empty() {
                format!("Disk {}", drive.disk_number)
            } else {
                drive.drive_letters.join(", ")
            };

            ui.horizontal(|ui| {
                let card_w = (ui.available_width() - 120.0).max(320.0);
                ui.allocate_ui(Vec2::new(card_w, 72.0), |ui| {
                    let (resp, _) = widgets::selectable_glow_card(
                        ui,
                        ("usb_card", drive.disk_number),
                        selected,
                        68.0,
                        true,
                        |ui| {
                            ui.horizontal(|ui| {
                                let (usb_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(36.0, 36.0),
                                    egui::Sense::hover(),
                                );
                                widgets::paint_usb_icon(ui.painter(), usb_rect, selected);
                                ui.add_space(6.0);

                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} ({}) – {:.1} GB",
                                                drive.friendly_name,
                                                letters,
                                                drive.size_gb()
                                            ))
                                            .size(15.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                        );
                                        if !size_ok {
                                            ui.label(
                                                egui::RichText::new("Too small (min. 8 GB)")
                                                    .small()
                                                    .strong()
                                                    .color(DANGER),
                                            );
                                        } else if drive.looks_like_external_drive() {
                                            ui.label(
                                                egui::RichText::new("! External / Fixed Drive?")
                                                    .small()
                                                    .strong()
                                                    .color(WARNING),
                                            );
                                        }
                                    });
                                    let sub = if !size_ok {
                                        "Minimum 8 GB USB flash drive required (16 GB+ recommended)"
                                    } else {
                                        "Ready to format · UEFI bootable · ~6.5 GB needed for Windows Setup"
                                    };
                                    ui.label(
                                        egui::RichText::new(sub)
                                            .size(12.0)
                                            .color(if size_ok { TEXT_MUTED } else { DANGER }),
                                    );
                                });
                            });
                        },
                    );
                    if resp.clicked() {
                        app.media.selected_usb_disk = Some(drive.disk_number);
                        app.build.reset_confirmation();
                        if app.config.hardware_profile.is_none() {
                            app.trigger_hardware_scan();
                        }
                    }
                });

                if idx == 0 {
                    ui.add_space(6.0);
                    if app.media.usb_scanning {
                        ui.spinner();
                    } else if widgets::secondary_button(ui, "Scan", true).clicked() {
                        app.trigger_usb_scan();
                    }
                }
            });
            ui.add_space(6.0);
        }

        ui.label(
            egui::RichText::new(
                "! Warning: The selected USB drive will be completely formatted when creating the stick (all data on it will be erased)!",
            )
            .size(12.5)
            .color(DANGER),
        );
    }

    ui.add_space(14.0);

    // --- 3. Select Windows ISO File ---
    ui.label(
        egui::RichText::new("Select Windows ISO File")
            .size(17.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                if app.media.iso_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Inspecting Windows ISO file...");
                    });
                } else if let Some(ref info) = app.media.iso_inspection {
                    let size_gb = info.iso_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    let fname = info
                        .iso_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Windows.iso");
                    ui.label(
                        egui::RichText::new(format!("Ready: {} ({:.2} GB)", fname, size_gb))
                            .size(14.5)
                            .strong()
                            .color(SUCCESS),
                    );
                    let lang_hint = if info.available_languages.is_empty() {
                        String::new()
                    } else {
                        format!(" · Language: {}", info.available_languages.join(", "))
                    };
                    let edition_hint = if info.editions.is_empty() {
                        format!("UEFI-compatible 64-bit Windows ISO detected{lang_hint}")
                    } else {
                        format!(
                            "{} editions detected (e.g. {}){lang_hint}",
                            info.editions.len(),
                            info.editions
                                .iter()
                                .take(2)
                                .map(|e| e.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    ui.label(
                        egui::RichText::new(edition_hint)
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                } else if let Some(ref err) = app.media.iso_error {
                    ui.label(egui::RichText::new(format!("Invalid ISO: {err}")).color(DANGER));
                } else {
                    ui.label(
                        egui::RichText::new("No Windows ISO selected yet")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Download the official ISO for free directly from Microsoft and select it here.",
                        )
                        .small()
                        .color(TEXT_MUTED),
                    );
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::secondary_button(ui, "Select ISO...", true).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Select Official Windows ISO")
                        .add_filter("ISO Image", &["iso"])
                        .pick_file()
                    {
                        app.trigger_iso_inspection(path);
                    }
                }
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Download from Microsoft").color(CYAN).size(13.0),
                        )
                        .fill(Color32::TRANSPARENT),
                    )
                    .clicked()
                {
                    let _ = open::that(app.config.windows.target_os.official_download_url());
                }
            });
        });
    });

    if let Some((is_warning, notice)) = app
        .media
        .iso_inspection
        .as_ref()
        .and_then(|info| info.bootloader_cert.as_ref())
        .and_then(|cert| cert.user_notice())
    {
        ui.add_space(8.0);
        let (bg, border, text_color) = if is_warning {
            (
                Color32::from_rgb(48, 36, 18),
                WARNING,
                Color32::from_rgb(255, 224, 150),
            )
        } else {
            (
                Color32::from_rgb(18, 36, 56),
                CYAN,
                Color32::from_rgb(185, 228, 255),
            )
        };
        theme::banner_frame(bg, border).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(notice).small().color(text_color));
        });
    }
}
