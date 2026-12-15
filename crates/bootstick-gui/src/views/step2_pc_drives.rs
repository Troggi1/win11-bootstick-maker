//! Step 2 ("PC & Drivers"): target drive plan for the Reinstall Guide, hardware & Windows 11
//! compatibility overview, and driver backup selection.

use crate::app::BootstickApp;
use crate::theme::{
    self, rgb, right_aligned, rt, rtb, small, Tone, ACCENT, ACCENT_TEXT, DANGER, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::widgets::{self, DriveActionIcon};
use bootstick_core::model::config::DiskGuideAction;
use eframe::egui::{self, RichText};

/// Renders the "PC & Drivers" step (shown only in "Bootstick for this Computer" mode).
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(ui, "PC & Drivers", "Choose the drive for Windows 11, check this PC's hardware, and pick which drivers to back up onto the stick.");
    // 1. Drive plan for the Reinstall Guide
    render_disk_install_plan_card(app, ui);
    ui.add_space(14.0);

    // 2. Hardware & Windows 11 compatibility overview
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Detected PC Hardware");
            right_aligned(ui, |ui| {
                if app.hw_scanning {
                    ui.spinner();
                } else if ui.small_button("Rescan").clicked() {
                    app.trigger_hardware_scan();
                }
            });
        });
        ui.add_space(8.0);

        if app.hw_scanning && app.config.hardware_profile.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Scanning hardware components...").color(TEXT_MUTED));
            });
            return;
        }
        let Some(hw) = app.config.hardware_profile.clone() else {
            ui.label(
                RichText::new("No hardware scan available yet. Click Rescan above.")
                    .color(TEXT_MUTED),
            );
            return;
        };

        let gpu = hw
            .gpus
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join(" + ");
        let board = format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product);
        ui.horizontal_wrapped(|ui| {
            widgets::hw_chip(ui, "CPU", &hw.cpu.name);
            widgets::hw_chip(ui, "GPU", if gpu.is_empty() { "Standard" } else { &gpu });
            widgets::hw_chip(ui, "Board", board.trim());
            widgets::hw_chip(ui, "RAM", &format!("{:.0} GB", hw.total_memory_gb));
            if let Some(ref ed) = app.host_edition_id {
                widgets::hw_chip(ui, "Edition", ed);
            }
        });
        ui.add_space(10.0);

        let hotkey = match app.catalogs.find_bios_hotkey(&hw.motherboard.manufacturer, &hw.motherboard.bios_vendor) {
            Some(e) => format!("Boot Menu Key ({} {}): {}  ·  BIOS/UEFI: {}", e.display_name, hw.motherboard.product, e.boot_menu_key, e.bios_key),
            None => "Typical Boot Menu keys: F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), F9 (HP).".into(),
        };
        ui.label(rt(hotkey, 12.5, ACCENT_TEXT));

        // Windows 11 compatibility: Secure Boot switched off is common (many self-built PCs ship
        // that way) and does not block Windows 11 Setup; only missing UEFI/TPM 2.0/RAM needs action.
        let c = &hw.win11_compatibility;
        ui.add_space(6.0);
        if c.uefi_ok && c.ram_ok && c.tpm2_ok == Some(true) {
            small(ui, "✔ Ready for Windows 11 (UEFI, TPM 2.0, RAM)", SUCCESS);
        } else {
            if !c.uefi_ok {
                theme::banner(ui, Tone::Danger, |ui| {
                    ui.label(
                        RichText::new("Legacy BIOS detected — UEFI mode required")
                            .strong()
                            .color(DANGER),
                    );
                    ui.label(rt("Bootstick Maker creates UEFI-only Windows 11 media. Enable UEFI boot in BIOS before installing Windows 11.", 12.0, Tone::Danger.colors().2));
                });
                ui.add_space(4.0);
            }
            if !c.ram_ok {
                theme::banner(ui, Tone::Warning, |ui| {
                    ui.label(
                        RichText::new("Less than 4 GB RAM detected")
                            .strong()
                            .color(WARNING),
                    );
                    ui.label(rt("Windows 11 Setup requires at least 4 GB of RAM unless the check is bypassed:", 12.0, Tone::Warning.colors().2));
                    ui.checkbox(
                        &mut app.config.windows.bypass_ram_check,
                        "Skip the RAM check during Windows 11 Setup",
                    );
                });
                ui.add_space(4.0);
            }
            if c.tpm2_ok != Some(true) {
                let (title, body) = if c.tpm2_ok == Some(false) {
                    ("TPM 2.0 was not detected on this PC", "Windows 11 Setup normally requires TPM 2.0. Turn it on in the BIOS (often called fTPM or PTT), or let Bootstick skip the check:")
                } else {
                    ("TPM 2.0 status could not be verified", "Run Bootstick Maker as Administrator to verify TPM 2.0, or enable the bypass below if your PC lacks TPM 2.0:")
                };
                theme::banner(ui, Tone::Warning, |ui| {
                    ui.label(RichText::new(title).strong().color(WARNING));
                    ui.label(rt(body, 12.0, Tone::Warning.colors().2));
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut app.config.windows.bypass_tpm_check,
                        "Skip the TPM 2.0 check during Windows 11 Setup",
                    );
                });
            }
        }
        if c.secure_boot_enabled == Some(false) {
            ui.add_space(2.0);
            small(ui, "ℹ Secure Boot is switched off in this PC's BIOS. That is common and Windows 11 installs fine. Turning it on is optional — some games' anti-cheat (e.g. Valorant) need it.", TEXT_MUTED);
        }
    });

    ui.add_space(14.0);
    crate::views::step2_software::render_drivers_section(app, ui);
}

fn render_disk_install_plan_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let sys_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|h| h.current_system_disk_index());
    let fast_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|h| h.faster_alternative_disk_index());
    theme::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            theme::card_title(ui, "Target Drive Plan (for Your Reinstall Guide)");
            small(
                ui,
                "Guide only — Bootstick never wipes disks automatically",
                TEXT_MUTED,
            );
        });
        ui.add_space(2.0);
        ui.label(rt("Pick which internal drive you want to install Windows 11 onto and which drives to leave untouched. Your personal Reinstall Guide lists exact GB sizes (never volatile Setup disk numbers).", 12.5, TEXT_MUTED));

        if app.config.disk_install_plan.is_empty() {
            ui.add_space(8.0);
            small(
                ui,
                "No internal drives detected yet (waiting for hardware scan).",
                TEXT_MUTED,
            );
            return;
        }
        if sys_idx.is_none() && app.config.target_install_drive().is_none() {
            ui.add_space(8.0);
            small(ui, "Current Windows drive could not be auto-detected — no target was pre-selected. Please choose your Windows drive manually below.", WARNING);
        }
        ui.add_space(10.0);

        let actions = [
            (
                DiskGuideAction::InstallWindows,
                DriveActionIcon::Windows,
                "Install Windows here",
                ACCENT,
                ACCENT_TEXT,
            ),
            (
                DiskGuideAction::KeepUntouched,
                DriveActionIcon::StopHand,
                "Keep untouched",
                ACCENT,
                ACCENT_TEXT,
            ),
            (
                DiskGuideAction::WipeAlso,
                DriveActionIcon::Trash,
                "Wipe this Drive",
                rgb(185, 48, 58),
                DANGER,
            ),
        ];
        let (mut new_win, n) = (None, app.config.disk_install_plan.len());
        for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
            theme::subtle_card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(rtb(&entry.model, 13.5, TEXT_PRIMARY));
                    small(
                        ui,
                        format!("~{} GB ({})", entry.size_gb, entry.bus_kind.label()),
                        TEXT_MUTED,
                    );
                    if sys_idx == Some(idx) {
                        ui.label(
                            RichText::new("Current Windows drive · Recommended")
                                .small()
                                .strong()
                                .color(SUCCESS),
                        );
                    } else if fast_idx == Some(idx) {
                        ui.label(
                            RichText::new("Faster drive — may contain your data")
                                .small()
                                .strong()
                                .color(WARNING),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (act, icon, lbl, fill, border) in actions {
                        if widgets::drive_action_button(
                            ui,
                            icon,
                            lbl,
                            entry.action == act,
                            fill,
                            border,
                        )
                        .clicked()
                        {
                            if act == DiskGuideAction::InstallWindows {
                                new_win = Some(idx);
                            } else {
                                entry.action = act;
                            }
                        }
                    }
                });
            });
            if idx + 1 < n {
                ui.add_space(6.0);
            }
        }
        // Keep at most one drive marked as the Windows install target.
        if let Some(chosen) = new_win {
            for (idx, e) in app.config.disk_install_plan.iter_mut().enumerate() {
                if idx == chosen {
                    e.action = DiskGuideAction::InstallWindows;
                } else if e.action == DiskGuideAction::InstallWindows {
                    e.action = DiskGuideAction::KeepUntouched;
                }
            }
        }
        if app.config.has_similar_sized_drives() {
            ui.add_space(8.0);
            theme::banner(ui, Tone::Warning, |ui| {
                small(ui, "Notice: Two or more drives have nearly identical sizes (GB). Windows Setup does not show model names — unplug secondary drives before setup or check existing partitions carefully.", WARNING)
            });
        }
        if app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::WipeAlso)
        {
            ui.add_space(8.0);
            theme::banner(ui, Tone::Danger, |ui| {
                ui.label(RichText::new("Warning: You marked secondary drive(s) as 'Wipe this Drive'. Make sure you have a complete backup before erasing them during Windows Setup!").small().strong().color(DANGER))
            });
        }
    });
}
