use eframe::egui::{self, Color32};

use bootstick_core::model::config::{DiskGuideAction, TargetScope};

use crate::app::BootstickApp;
use crate::theme::{self, ACCENT, ACCENT_TEXT, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets::{self, DriveActionIcon};

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "PC & Drives",
        "Review your PC's hardware compatibility and choose which internal drive to install Windows 11 onto in your Reinstall Guide.",
    );

    if app.config.target_scope == TargetScope::AnotherPc {
        theme::banner_frame(Color32::from_rgb(24, 34, 52), ACCENT_TEXT).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Hardware & Drive Guide Skipped ('Bootstick for another Computer' Mode)")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(
                            "This PC's hardware scan and drive sizes will not be included in the stick or guide because you selected 'Bootstick for another Computer' in Start & Media.",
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

    // 1. Hardware & Compatibility Overview Card
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Detected PC Hardware")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.hw.scanning {
                    ui.spinner();
                } else if ui.small_button("Rescan").clicked() {
                    app.trigger_hardware_scan();
                }
            });
        });
        ui.add_space(8.0);

        if app.hw.scanning && app.config.hardware_profile.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new("Scanning hardware components...").color(TEXT_MUTED));
            });
            return;
        }

        let Some(hw) = app.config.hardware_profile.clone() else {
            ui.label(
                egui::RichText::new("No hardware scan available yet. Click Rescan above.")
                    .color(TEXT_MUTED),
            );
            return;
        };

        let gpu_text = hw
            .gpus
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join(" + ");
        let board_text = format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product);

        ui.horizontal_wrapped(|ui| {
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
            if let Some(ref ed) = app.host_edition_id {
                widgets::hw_chip(ui, "Edition", ed);
            }
        });

        ui.add_space(10.0);

        // BIOS Boot Menu Key hint
        let hotkey_text = match app
            .catalogs
            .find_bios_hotkey(&hw.motherboard.manufacturer, &hw.motherboard.bios_vendor)
        {
            Some(entry) => format!(
                "Boot Menu Key ({} {}): {}  ·  BIOS/UEFI: {}",
                entry.display_name, hw.motherboard.product, entry.boot_menu_key, entry.bios_key
            ),
            None => "Typical Boot Menu keys: F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), F9 (HP)."
                .to_string(),
        };
        ui.label(
            egui::RichText::new(hotkey_text)
                .size(12.5)
                .color(ACCENT_TEXT),
        );

        // Windows 11 Compatibility inline quick-fix if needed
        let sb_off = hw.win11_compatibility.secure_boot_enabled == Some(false);
        let tpm_off = hw.win11_compatibility.tpm2_ok == Some(false);
        if sb_off || tpm_off {
            ui.add_space(10.0);
            theme::banner_frame(Color32::from_rgb(45, 35, 18), WARNING).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let heading = match (sb_off, tpm_off) {
                    (true, true) => "Secure Boot is turned off and TPM 2.0 was not detected on this PC",
                    (true, false) => "Secure Boot is turned off on this PC",
                    (false, true) => "TPM 2.0 was not detected on this PC",
                    (false, false) => unreachable!(),
                };
                ui.label(egui::RichText::new(heading).strong().color(WARNING));
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new("Windows 11 normally requires this BIOS setting.")
                        .size(12.0)
                        .color(Color32::from_rgb(235, 224, 200)),
                );
                ui.label(
                    egui::RichText::new(
                        "Change the setting in your BIOS, or check the option below to skip the check automatically during Windows Setup:",
                    )
                    .size(12.0)
                    .color(Color32::from_rgb(235, 224, 200)),
                );
                ui.add_space(5.0);
                if sb_off {
                    ui.checkbox(
                        &mut app.config.windows.bypass_secure_boot_check,
                        "Skip the Secure Boot check during Windows 11 Setup",
                    );
                }
                if tpm_off {
                    ui.checkbox(
                        &mut app.config.windows.bypass_tpm_check,
                        "Skip the TPM 2.0 check during Windows 11 Setup",
                    );
                }
            });
        } else {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("Windows 11 hardware check: UEFI, TPM 2.0, Secure Boot, and RAM are ready.")
                    .small()
                    .color(SUCCESS),
            );
        }
    });

    ui.add_space(14.0);

    // 2. Prominent Guide-Only Target Drive Plan
    render_disk_install_plan_card(app, ui);
}

fn render_disk_install_plan_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let system_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|hw| hw.current_system_disk_index());
    let faster_hint_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|hw| hw.faster_alternative_disk_index());

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Target Drive Plan (for Your Reinstall Guide)")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                egui::RichText::new("Guide only — Bootstick never wipes disks automatically")
                    .small()
                    .color(TEXT_MUTED),
            );
        });
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(
                "Pick which internal drive you want to install Windows 11 onto and which drives to leave untouched. Your personal Reinstall Guide lists exact GB sizes (never volatile Setup disk numbers).",
            )
            .size(12.5)
            .color(TEXT_MUTED),
        );

        if app.config.disk_install_plan.is_empty() {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("No internal drives detected yet (waiting for hardware scan).")
                    .small()
                    .color(TEXT_MUTED),
            );
            return;
        }

        let has_selected_target = app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::InstallWindows);
        if system_idx.is_none() && !has_selected_target {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(
                    "Current Windows drive could not be auto-detected — no target was pre-selected. Please choose your Windows drive manually below.",
                )
                .small()
                .color(WARNING),
            );
        }

        ui.add_space(10.0);

        let mut newly_selected_windows_idx: Option<usize> = None;
        let plan_len = app.config.disk_install_plan.len();
        for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
            let is_system = system_idx == Some(idx);
            let is_faster_hint = faster_hint_idx == Some(idx);

            theme::subtle_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(&entry.model)
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "~{} GB ({})",
                            entry.size_gb,
                            entry.bus_kind.label()
                        ))
                        .small()
                        .color(TEXT_MUTED),
                    );
                    if is_system {
                        ui.label(
                            egui::RichText::new("Current Windows drive · Recommended")
                                .small()
                                .strong()
                                .color(SUCCESS),
                        );
                    } else if is_faster_hint {
                        ui.label(
                            egui::RichText::new("Faster drive — may contain your data")
                                .small()
                                .strong()
                                .color(WARNING),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let is_install = entry.action == DiskGuideAction::InstallWindows;
                    if widgets::drive_action_button(
                        ui,
                        DriveActionIcon::Windows,
                        "Install Windows here",
                        is_install,
                        ACCENT,
                        ACCENT_TEXT,
                    )
                    .clicked()
                    {
                        newly_selected_windows_idx = Some(idx);
                    }

                    let is_keep = entry.action == DiskGuideAction::KeepUntouched;
                    if widgets::drive_action_button(
                        ui,
                        DriveActionIcon::StopHand,
                        "Keep untouched",
                        is_keep,
                        ACCENT,
                        ACCENT_TEXT,
                    )
                    .clicked()
                    {
                        entry.action = DiskGuideAction::KeepUntouched;
                    }

                    let is_wipe = entry.action == DiskGuideAction::WipeAlso;
                    if widgets::drive_action_button(
                        ui,
                        DriveActionIcon::Trash,
                        "Wipe this Drive",
                        is_wipe,
                        Color32::from_rgb(185, 48, 58),
                        DANGER,
                    )
                    .clicked()
                    {
                        entry.action = DiskGuideAction::WipeAlso;
                    }
                });
            });
            if idx + 1 < plan_len {
                ui.add_space(6.0);
            }
        }

        // Keep at most one drive marked as the Windows install target
        if let Some(chosen) = newly_selected_windows_idx {
            for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
                if idx == chosen {
                    entry.action = DiskGuideAction::InstallWindows;
                } else if entry.action == DiskGuideAction::InstallWindows {
                    entry.action = DiskGuideAction::KeepUntouched;
                }
            }
        }

        let has_equal_sizes = app.config.disk_install_plan.iter().enumerate().any(|(i, a)| {
            app.config
                .disk_install_plan
                .iter()
                .skip(i + 1)
                .any(|b| a.size_gb.abs_diff(b.size_gb) <= 2)
        });
        if has_equal_sizes {
            ui.add_space(8.0);
            theme::banner_frame(Color32::from_rgb(48, 36, 18), WARNING).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(
                        "Notice: Two or more drives have nearly identical sizes (GB). Windows Setup does not show model names — unplug secondary drives before setup or check existing partitions carefully.",
                    )
                    .small()
                    .color(WARNING),
                );
            });
        }

        let has_wipe_also = app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::WipeAlso);
        if has_wipe_also {
            ui.add_space(8.0);
            theme::banner_frame(Color32::from_rgb(56, 22, 26), DANGER).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(
                        "Warning: You marked secondary drive(s) as 'Wipe this Drive'. Make sure you have a complete backup before erasing them during Windows Setup!",
                    )
                    .small()
                    .strong()
                    .color(DANGER),
                );
            });
        }
    });
}
