use eframe::egui::{self, Color32, Pos2, Rounding, Stroke, Vec2};

use bootstick_core::model::config::TargetScope;
use bootstick_core::model::windows::{
    generic_key_for_edition_id, keyboard_layout_label, KEYBOARD_LAYOUTS,
};

use crate::app::BootstickApp;
use crate::theme::{
    self, ACCENT, ACCENT_TEXT, CARD_BG, CARD_BG_SELECTED, CARD_BORDER, DANGER, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Start & Media",
        "Choose which PC this Windows 11 bootstick is for, select your USB drive, and load your official Windows 11 ISO.",
    );

    // --- 1. Target PC Mode (Windows 11 x64 UEFI) ---
    ui.label(
        egui::RichText::new("Target PC")
            .size(14.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let is_this_pc = app.config.target_scope == TargetScope::ThisPc;
    ui.columns(2, |cols| {
        let (resp_this, _) = widgets::selectable_card(
            &mut cols[0],
            "scope_card_this_pc",
            is_this_pc,
            88.0,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(34.0, 34.0), egui::Sense::hover());
                    widgets::paint_win11_logo(ui.painter(), logo_rect);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Bootstick for this Computer")
                                .size(15.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(
                                "Backs up your drivers, matches your Windows 11 edition, and builds a personal drive guide.",
                            )
                            .size(12.0)
                            .color(TEXT_MUTED),
                        );
                    });
                });
            },
        );
        if resp_this.clicked() {
            app.set_target_scope(TargetScope::ThisPc);
        }

        let (resp_other, _) = widgets::selectable_card(
            &mut cols[1],
            "scope_card_other_pc",
            !is_this_pc,
            88.0,
            true,
            |ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Bootstick for another Computer")
                            .size(15.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("Clean generic Windows 11 installer.")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                });
            },
        );
        if resp_other.clicked() {
            app.set_target_scope(TargetScope::AnotherPc);
        }
    });

    ui.add_space(16.0);

    // --- 2. Select USB Drive ---
    ui.label(
        egui::RichText::new("USB Flash Drive")
            .size(14.5)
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
                let card_w = (ui.available_width() - 108.0).max(320.0);
                ui.allocate_ui(Vec2::new(card_w, 66.0), |ui| {
                    let (resp, _) = widgets::selectable_card(
                        ui,
                        ("usb_card", drive.disk_number),
                        selected,
                        64.0,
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
                        app.select_usb_drive(drive);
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
                "Warning: The selected USB drive will be completely formatted when creating the stick (all data on it will be erased).",
            )
            .size(12.0)
            .color(DANGER),
        );
    }

    ui.add_space(16.0);

    // --- 3. Select Windows 11 ISO & Edition ---
    ui.label(
        egui::RichText::new("Windows 11 ISO & Edition")
            .size(14.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let iso_ready = app.media.iso_inspection.is_some();
    let iso_frame = egui::Frame::none()
        .fill(if iso_ready { CARD_BG_SELECTED } else { CARD_BG })
        .stroke(if iso_ready {
            Stroke::new(1.5_f32, ACCENT)
        } else {
            Stroke::new(1.0_f32, CARD_BORDER)
        })
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(16.0));

    let iso_resp = iso_frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                if app.media.iso_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Inspecting Windows 11 ISO file...");
                    });
                } else if let Some(ref info) = app.media.iso_inspection {
                    let size_gb = info.iso_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    let fname = info
                        .iso_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Windows11.iso");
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
                        format!("UEFI-compatible 64-bit Windows 11 ISO detected{lang_hint}")
                    } else {
                        format!("{} Windows 11 editions available{lang_hint}", info.editions.len())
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
                        egui::RichText::new("No Windows 11 ISO selected yet")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Download the official Windows 11 ISO for free directly from Microsoft and select it here.",
                        )
                        .small()
                        .color(TEXT_MUTED),
                    );
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Leave room for the top-right selection checkmark badge
                ui.add_space(26.0);
                if widgets::secondary_button(ui, "Select ISO...", true).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Select Official Windows 11 ISO")
                        .add_filter("ISO Image", &["iso"])
                        .pick_file()
                    {
                        app.trigger_iso_inspection(path);
                    }
                }
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Download from Microsoft")
                                .color(ACCENT_TEXT)
                                .size(12.5),
                        )
                        .fill(Color32::TRANSPARENT),
                    )
                    .clicked()
                {
                    let _ = open::that(app.config.windows.target_os.official_download_url());
                }
            });
        });

        // Prominent Windows 11 Edition Picker directly under the ISO (skips Setup's edition prompt)
        if let Some(iso) = app.media.iso_inspection.clone() {
            if !iso.editions.is_empty() {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Windows 11 Edition:")
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    let sel_text = match app.config.windows.image_index {
                        None => "Automatic (BIOS license key / choose in Setup)".to_string(),
                        Some(idx) => iso
                            .editions
                            .iter()
                            .find(|e| e.index == idx)
                            .map(|e| e.name.clone())
                            .unwrap_or_else(|| format!("Edition Index {idx}")),
                    };

                    egui::ComboBox::from_id_salt("step1_edition_combo")
                        .selected_text(sel_text)
                        .width(310.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    app.config.windows.image_index.is_none(),
                                    "Automatic (BIOS license key / choose in Setup)",
                                )
                                .clicked()
                            {
                                app.config.windows.image_index = None;
                                app.config.windows.edition_id = None;
                                app.config.windows.generic_product_key = None;
                            }
                            for ed in &iso.editions {
                                let is_host_match = app
                                    .host_edition_id
                                    .as_deref()
                                    .is_some_and(|h| !h.is_empty() && ed.edition_id.eq_ignore_ascii_case(h));
                                let label = if is_host_match {
                                    format!("{} (This PC)", ed.name)
                                } else {
                                    ed.name.clone()
                                };
                                if ui
                                    .selectable_label(
                                        app.config.windows.image_index == Some(ed.index),
                                        label,
                                    )
                                    .clicked()
                                {
                                    app.config.windows.image_index = Some(ed.index);
                                    app.config.windows.edition_id = (!ed.edition_id.is_empty())
                                        .then(|| ed.edition_id.clone());
                                    app.config.windows.generic_product_key =
                                        generic_key_for_edition_id(&ed.edition_id)
                                            .map(String::from);
                                }
                            }
                        });
                });

                ui.add_space(4.0);
                if app.config.windows.image_index.is_some() {
                    let host_matches_selected = app
                        .host_edition_id
                        .as_deref()
                        .zip(app.config.windows.edition_id.as_deref())
                        .is_some_and(|(h, sel)| h.eq_ignore_ascii_case(sel));
                    let msg = if host_matches_selected && is_this_pc {
                        "Matched to your current PC's edition — Windows Setup will select it automatically without pausing (your license reactivates normally)."
                    } else if app.config.windows.generic_product_key.is_some() {
                        "Pre-selected via sources\\ei.cfg & generic install key — Windows Setup skips the edition/key prompt (your own license activates Windows later)."
                    } else {
                        "Pre-selected in autounattend.xml — Windows Setup will install this edition automatically."
                    };
                    ui.label(egui::RichText::new(msg).small().color(SUCCESS));
                } else {
                    ui.label(
                        egui::RichText::new(
                            "Uses the target PC's built-in BIOS license key automatically, or lets you pick the edition during Windows Setup.",
                        )
                        .small()
                        .color(TEXT_MUTED),
                    );
                }
            }

            ui.add_space(10.0);
            render_language_and_keyboard(app, ui, is_this_pc);
        }
    });

    let iso_rect = iso_resp.response.rect;
    widgets::paint_check_badge(
        ui.painter(),
        Pos2::new(iso_rect.right() - 18.0, iso_rect.top() + 18.0),
        9.0,
        iso_ready,
    );

    if let Some((is_warning, notice)) = app
        .media
        .iso_inspection
        .as_ref()
        .and_then(|info| info.bootloader_cert.as_ref())
        .and_then(|cert| cert.user_notice(is_this_pc))
    {
        ui.add_space(8.0);
        if is_warning {
            theme::banner_frame(Color32::from_rgb(48, 36, 18), WARNING).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(notice)
                        .small()
                        .color(Color32::from_rgb(255, 224, 150)),
                );
            });
        } else {
            ui.label(egui::RichText::new(notice).small().color(TEXT_MUTED));
        }
    }
}

/// Windows display language (limited to the languages inside the ISO) and keyboard layout,
/// shown directly under the edition picker. Both start from this PC's settings.
fn render_language_and_keyboard(app: &mut BootstickApp, ui: &mut egui::Ui, is_this_pc: bool) {
    const LABEL_W: f32 = 150.0;
    const COMBO_W: f32 = 310.0;

    ui.horizontal(|ui| {
        ui.add_sized(
            [LABEL_W, 24.0],
            egui::Label::new(
                egui::RichText::new("Windows Language:")
                    .size(13.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            ),
        );
        let langs = app.config.windows.iso_languages.clone();
        egui::ComboBox::from_id_salt("step1_ui_language_combo")
            .selected_text(language_display_name(&app.config.windows.ui_language))
            .width(COMBO_W)
            .show_ui(ui, |ui| {
                for lang in &langs {
                    if ui
                        .selectable_label(
                            app.config.windows.ui_language.eq_ignore_ascii_case(lang),
                            language_display_name(lang),
                        )
                        .clicked()
                    {
                        app.config.windows.ui_language = lang.clone();
                    }
                }
            });
    });
    if app.config.windows.iso_languages.len() == 1 {
        ui.label(
            egui::RichText::new(
                "This ISO contains only this language. For another Windows language, download the ISO in that language.",
            )
            .small()
            .color(TEXT_MUTED),
        );
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_sized(
            [LABEL_W, 24.0],
            egui::Label::new(
                egui::RichText::new("Keyboard Layout:")
                    .size(13.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            ),
        );
        let current = app.config.windows.input_locale.clone();
        let current_label = keyboard_layout_label(&current)
            .map(String::from)
            .unwrap_or_else(|| format!("Custom ({current})"));
        egui::ComboBox::from_id_salt("step1_keyboard_combo")
            .selected_text(current_label)
            .width(COMBO_W)
            .height(320.0)
            .show_ui(ui, |ui| {
                for (label, id) in KEYBOARD_LAYOUTS {
                    if ui
                        .selectable_label(current.eq_ignore_ascii_case(id), *label)
                        .clicked()
                    {
                        app.config.windows.input_locale = (*id).to_string();
                    }
                }
            });
    });
    let hint = if is_this_pc {
        "Pre-filled from this PC's settings. Region format and timezone can be changed under Account & Region."
    } else {
        "Region format and timezone can be changed under Account & Region."
    };
    ui.label(egui::RichText::new(hint).small().color(TEXT_MUTED));
}

/// `"de-DE"` → `"German (Germany) · de-DE"`; unknown tags are shown as-is.
fn language_display_name(tag: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("de-DE", "German (Germany)"),
        ("de-CH", "German (Switzerland)"),
        ("en-US", "English (United States)"),
        ("en-GB", "English (United Kingdom)"),
        ("fr-FR", "French (France)"),
        ("fr-CA", "French (Canada)"),
        ("it-IT", "Italian"),
        ("es-ES", "Spanish (Spain)"),
        ("es-MX", "Spanish (Mexico)"),
        ("pt-PT", "Portuguese (Portugal)"),
        ("pt-BR", "Portuguese (Brazil)"),
        ("nl-NL", "Dutch"),
        ("sv-SE", "Swedish"),
        ("da-DK", "Danish"),
        ("nb-NO", "Norwegian"),
        ("fi-FI", "Finnish"),
        ("pl-PL", "Polish"),
        ("cs-CZ", "Czech"),
        ("tr-TR", "Turkish"),
    ];
    NAMES
        .iter()
        .find(|(t, _)| t.eq_ignore_ascii_case(tag.trim()))
        .map(|(t, name)| format!("{name} · {t}"))
        .unwrap_or_else(|| tag.to_string())
}
