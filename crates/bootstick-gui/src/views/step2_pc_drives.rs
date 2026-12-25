//! Step "PC & Drivers": a scan button first, then what was found, where Windows goes (for the
//! guide) and the drivers.

use crate::app::{BootstickApp, PcScan, PC_SCAN_TIME};
use crate::theme::{
    self, rgb, right_aligned, rt, rtb, small, Tone, ACCENT, ACCENT_TEXT, DANGER, DANGER_TEXT,
    SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::views::step2_software::drivers;
use crate::widgets::{self, DriveActionIcon};
use bootstick_core::model::config::DiskGuideAction;
use bootstick_core::model::hardware::HardwareProfile;
use eframe::egui::{self, vec2, RichText, Sense};
use std::time::{Duration, Instant};

/// Renders the "PC & Drivers" step (shown only in "Bootstick for this Computer" mode).
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "PC & Drivers",
        "Where Windows goes, and which drivers to bring along.",
    );
    let found = match app.ui.pc_scan {
        PcScan::Done => app.config.hardware_profile.clone(),
        _ => None,
    };
    let Some(hw) = found else {
        render_scan(app, ui);
        return;
    };
    render_hardware(app, ui, &hw);
    ui.add_space(10.0);
    render_disk_install_plan_card(app, ui, &hw);
    ui.add_space(10.0);
    drivers::render(app, ui, &hw);
}

/// The button, or the animation after it was clicked.
fn render_scan(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let since = match app.ui.pc_scan {
        PcScan::Running(t) => Some(t),
        _ => None,
    };
    ui.vertical_centered(|ui| {
        ui.add_space((ui.ctx().screen_rect().height() * 0.5 - 250.0).max(20.0));
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 112.0), Sense::hover());
        // Up and down, a little slower at both ends
        let line = since.map(|t| 0.5 - 0.5 * (t.elapsed().as_secs_f32() * 3.6).cos());
        widgets::paint_monitor(ui.painter(), r, line);
        ui.add_space(20.0);
        match since {
            Some(t) => scan_progress(ui, t),
            None => {
                ui.label(rtb("What is inside your PC?", 17.0, TEXT_PRIMARY));
                ui.add_space(2.0);
                ui.label(rt(
                    "Finds your drives and the drivers you need.",
                    13.0,
                    TEXT_MUTED,
                ));
                ui.add_space(16.0);
                if widgets::primary_button(ui, "Scan Computer Hardware", true).clicked() {
                    app.start_pc_scan(false);
                }
                if let Some(ref e) = app.hw_error {
                    ui.add_space(12.0);
                    ui.label(rt(
                        format!("That did not work. Please try again. ({e})"),
                        12.5,
                        DANGER_TEXT,
                    ));
                }
            }
        }
    });
}

fn scan_progress(ui: &mut egui::Ui, since: Instant) {
    const STEPS: [&str; 4] = [
        "Looking at the processor...",
        "Looking at the graphics card...",
        "Looking for your drives...",
        "Looking for drivers...",
    ];
    // Slow PCs need longer than the animation: the bar waits almost at the end.
    let part = since.elapsed().as_secs_f32() / PC_SCAN_TIME.as_secs_f32();
    let step = ((part * STEPS.len() as f32) as usize).min(STEPS.len() - 1);
    ui.label(rtb("Scanning your PC", 17.0, TEXT_PRIMARY));
    ui.add_space(2.0);
    ui.label(rt(STEPS[step], 13.0, TEXT_MUTED));
    ui.add_space(16.0);
    widgets::progress_bar_large(ui, 240.0, 8.0, part.min(0.96));
    ui.ctx().request_repaint_after(Duration::from_millis(16));
}

/// "AMD Radeon(TM) Graphics" -> "AMD Radeon Graphics"
fn short_name(name: &str) -> String {
    let mut s = name.to_string();
    for noise in [
        "(TM)",
        "(R)",
        "(C)",
        " COMPUTER INC.",
        " Co., Ltd.",
        " Processor",
    ] {
        s = s.replace(noise, "");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_hardware(app: &mut BootstickApp, ui: &mut egui::Ui, hw: &HardwareProfile) {
    let gpu = hw
        .gpus
        .iter()
        .map(|g| short_name(&g.name))
        .collect::<Vec<_>>()
        .join(" + ");
    let board = short_name(&format!(
        "{} {}",
        hw.motherboard.manufacturer, hw.motherboard.product
    ));
    let keys = match app
        .catalogs
        .find_bios_hotkey(&hw.motherboard.manufacturer, &hw.motherboard.bios_vendor)
    {
        Some(e) => format!("{}  (BIOS: {})", e.boot_menu_key, e.bios_key),
        None => "Usually F8, F9, F11 or F12".into(),
    };
    let specs = [
        ("Processor", short_name(&hw.cpu.name)),
        (
            "Graphics",
            if gpu.is_empty() {
                "Standard".into()
            } else {
                gpu
            },
        ),
        ("Mainboard", board),
        (
            "Memory", // Windows keeps a little for itself: 63.2 of 64 GB
            format!("{:.0} GB", hw.total_memory_gb.ceil()),
        ),
        ("Boot menu key", keys),
        (
            "Windows",
            match app.host_edition_id.as_deref() {
                Some("Professional") => "Pro".into(),
                Some("Core") => "Home".into(),
                Some(other) => other.into(),
                None => "Unknown".into(),
            },
        ),
    ];
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Your PC");
            right_aligned(ui, |ui| {
                if ui.small_button("Scan again").clicked() {
                    app.start_pc_scan(true);
                }
            });
        });
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            for col in cols.iter_mut() {
                col.spacing_mut().item_spacing.y = 3.0;
            }
            for (i, (label, value)) in specs.into_iter().enumerate() {
                cols[i % 2].horizontal(|ui| {
                    theme::row_label(ui, label, 100.0, 18.0, TEXT_MUTED);
                    ui.add(egui::Label::new(rt(value, 13.0, TEXT_PRIMARY)).truncate());
                });
            }
        });
        ui.add_space(4.0);

        // Windows 11 compatibility: Secure Boot switched off is common (many self-built PCs ship
        // that way) and does not block Windows 11 Setup; only missing UEFI/TPM 2.0/RAM needs action.
        let c = &hw.win11_compatibility;
        // Only an admin may ask the TPM, and creating the stick needs admin rights anyway.
        let tpm_later = c.tpm2_ok.is_none() && !app.elevated;
        ui.horizontal_wrapped(|ui| {
            if c.uefi_ok && c.ram_ok && c.tpm2_ok == Some(true) {
                small(ui, "✔ Ready for Windows 11", SUCCESS);
                ui.add_space(12.0);
            }
            drivers::all_working(ui, hw);
            if tpm_later {
                ui.add_space(12.0);
                small(
                    ui,
                    "The TPM is checked after a restart as admin.",
                    TEXT_MUTED,
                );
            }
            if c.secure_boot_enabled == Some(false) {
                ui.add_space(12.0);
                small(
                    ui,
                    "Secure Boot is off. Only some games like Valorant need it.",
                    TEXT_MUTED,
                );
            }
        });
        if !c.uefi_ok {
            ui.add_space(4.0);
            theme::banner(ui, Tone::Danger, |ui| {
                ui.label(RichText::new("UEFI is switched off").strong().color(DANGER));
                ui.label(rt(
                    "Turn on UEFI boot in the BIOS first, or the stick won't start.",
                    12.0,
                    Tone::Danger.colors().2,
                ));
            });
        }
        if !c.ram_ok {
            ui.add_space(4.0);
            theme::banner(ui, Tone::Warning, |ui| {
                ui.label(RichText::new("Less than 4 GB RAM").strong().color(WARNING));
                ui.label(rt(
                    "Windows 11 normally needs at least 4 GB.",
                    12.0,
                    Tone::Warning.colors().2,
                ));
                theme::checkbox(
                    ui,
                    &mut app.config.windows.bypass_ram_check,
                    "Install anyway",
                );
            });
        }
        if c.tpm2_ok != Some(true) && !tpm_later {
            let (title, body) = if c.tpm2_ok == Some(false) {
                (
                    "TPM 2.0 not found",
                    "Turn it on in the BIOS (often called fTPM or PTT), or skip the check.",
                )
            } else {
                (
                    "Could not check TPM 2.0",
                    "Restart Bootstick Maker as admin to check it, or skip the check.",
                )
            };
            ui.add_space(4.0);
            theme::banner(ui, Tone::Warning, |ui| {
                ui.label(RichText::new(title).strong().color(WARNING));
                ui.label(rt(body, 12.0, Tone::Warning.colors().2));
                ui.add_space(4.0);
                theme::checkbox(
                    ui,
                    &mut app.config.windows.bypass_tpm_check,
                    "Skip the TPM check",
                );
            });
        }
    });
}

fn render_disk_install_plan_card(app: &mut BootstickApp, ui: &mut egui::Ui, hw: &HardwareProfile) {
    let sys_idx = hw.current_system_disk_index();
    let fast_idx = hw.faster_alternative_disk_index();
    theme::card(ui, |ui| {
        theme::card_title(ui, "Where should Windows go?");
        theme::muted(ui, "This is only for your guide, nothing is erased now. You pick the drive yourself during the installation.");
        if app.config.disk_install_plan.is_empty() {
            ui.add_space(8.0);
            small(ui, "No drives found.", TEXT_MUTED);
            return;
        }
        if sys_idx.is_none() && app.config.target_install_drive().is_none() {
            ui.add_space(4.0);
            small(ui, "Please choose your Windows drive.", WARNING);
        }
        ui.add_space(6.0);

        // From right to left
        let actions = [
            (
                DiskGuideAction::WipeAlso,
                DriveActionIcon::Trash,
                "Erase",
                rgb(185, 48, 58),
                DANGER,
            ),
            (
                DiskGuideAction::KeepUntouched,
                DriveActionIcon::StopHand,
                "Keep",
                // Calm, so only the drive for Windows is blue
                rgb(66, 80, 106),
                rgb(148, 163, 184),
            ),
            (
                DiskGuideAction::InstallWindows,
                DriveActionIcon::Windows,
                "Windows goes here",
                ACCENT,
                ACCENT_TEXT,
            ),
        ];
        let (mut new_win, n) = (None, app.config.disk_install_plan.len());
        for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
            let note = if sys_idx == Some(idx) {
                Some(("Windows is here now · Recommended", SUCCESS))
            } else if fast_idx == Some(idx) {
                Some(("Faster, but may contain your data", WARNING))
            } else {
                None
            };
            // Flat rows, so the drivers below are still visible without scrolling
            let frame = theme::box_frame(theme::BG_SURFACE, theme::CARD_BORDER, 6.0, 12.0, 7.0);
            frame.show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 340.0).max(140.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(w);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        ui.label(rtb(&entry.model, 13.5, TEXT_PRIMARY));
                        ui.horizontal(|ui| {
                            let size = format!("{} GB ({})", entry.size_gb, entry.bus_kind.label());
                            small(ui, size, TEXT_MUTED);
                            if let Some((text, col)) = note {
                                small(ui, text, col);
                            }
                        });
                    });
                    right_aligned(ui, |ui| {
                        for (act, icon, lbl, fill, border) in actions {
                            let on = entry.action == act;
                            if widgets::drive_action_button(ui, icon, lbl, on, fill, border)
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
            });
            if idx + 1 < n {
                ui.add_space(4.0);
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
            ui.add_space(6.0);
            theme::banner(ui, Tone::Warning, |ui| {
                small(ui, "Some drives are the same size and look alike during setup. Unplug the ones you want to keep first.", Tone::Warning.colors().2)
            });
        }
        if app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::WipeAlso)
        {
            ui.add_space(6.0);
            theme::banner(ui, Tone::Danger, |ui| {
                small(
                    ui,
                    "You marked another drive to be erased. Back up its files first!",
                    Tone::Danger.colors().2,
                )
            });
        }
    });
}
