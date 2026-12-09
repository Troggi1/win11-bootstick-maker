use eframe::egui::{self, Color32};

use bootstick_core::model::tweaks::RiskLevel;

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{self, CYAN, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    // =========================================================================
    // 1. Preinstalled Apps (Bloatware) — 3 simple cards
    // =========================================================================
    ui.label(
        egui::RichText::new("Preinstalled Windows Apps (Bloatware)")
            .size(18.0)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.label(
        egui::RichText::new(
            "Choose with one click how cleanly Windows should be stripped of preinstalled promotional and unwanted apps.",
        )
        .size(12.5)
        .color(TEXT_MUTED),
    );
    ui.add_space(8.0);

    ui.columns(3, |cols| {
        let (r_none, _) = widgets::selectable_glow_card(
            &mut cols[0],
            "bloat_none",
            app.bloat_mode == SimplePresetMode::None,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("No Changes")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Everything stays exactly like a standard default Windows installation.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_none.clicked() {
            app.apply_bloat_mode(SimplePresetMode::None);
        }

        let (r_rec, _) = widgets::selectable_glow_card(
            &mut cols[1],
            "bloat_rec",
            app.bloat_mode == SimplePresetMode::Recommended,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Recommended Cleanup")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Removes apps widely considered unnecessary (e.g. Bing News, Clipchamp, Solitaire, promo hubs).",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_rec.clicked() {
            app.apply_bloat_mode(SimplePresetMode::Recommended);
        }

        let (r_max, _) = widgets::selectable_glow_card(
            &mut cols[2],
            "bloat_max",
            app.bloat_mode == SimplePresetMode::Custom,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Full Customization")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Pick individually which preinstalled Windows apps should be uninstalled.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_max.clicked() {
            if app.bloat_mode == SimplePresetMode::None {
                app.apply_bloat_mode(SimplePresetMode::Recommended);
            }
            app.apply_bloat_mode(SimplePresetMode::Custom);
        }
    });

    if app.bloat_mode == SimplePresetMode::Custom {
        ui.add_space(10.0);
        render_custom_bloatware_list(app, ui);
    }

    ui.add_space(20.0);

    // =========================================================================
    // 2. Privacy & Security Tweaks — 3 simple cards
    // =========================================================================
    ui.label(
        egui::RichText::new("Privacy & Security")
            .size(18.0)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.label(
        egui::RichText::new(
            "Reduce telemetry, ads, Bing search, Copilot, and BIOS bloatware (all changes are reversible via an automatic Undo script & Restore Point).",
        )
        .size(12.5)
        .color(TEXT_MUTED),
    );
    ui.add_space(8.0);

    ui.columns(3, |cols| {
        let (r_none, _) = widgets::selectable_glow_card(
            &mut cols[0],
            "priv_none",
            app.privacy_mode == SimplePresetMode::None,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("No Changes")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "All telemetry, search, Edge, and security policies stay at Windows defaults.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_none.clicked() {
            app.apply_privacy_mode(SimplePresetMode::None);
        }

        let (r_rec, _) = widgets::selectable_glow_card(
            &mut cols[1],
            "priv_rec",
            app.privacy_mode == SimplePresetMode::Recommended,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Recommended Privacy")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Minimizes telemetry, blocks BIOS bloat (WPBT), ads, Bing, Copilot, Edge popups & auto-BitLocker.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_rec.clicked() {
            app.apply_privacy_mode(SimplePresetMode::Recommended);
        }

        let (r_max, _) = widgets::selectable_glow_card(
            &mut cols[2],
            "priv_max",
            app.privacy_mode == SimplePresetMode::Custom,
            112.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Full Customization")
                        .size(15.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Choose every privacy, telemetry, Edge, and system security policy individually.",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_max.clicked() {
            if app.privacy_mode == SimplePresetMode::None {
                app.apply_privacy_mode(SimplePresetMode::Recommended);
            }
            app.apply_privacy_mode(SimplePresetMode::Custom);
        }
    });

    if app.privacy_mode == SimplePresetMode::Custom {
        ui.add_space(10.0);
        render_custom_privacy_tweaks_list(app, ui);
    }

    ui.add_space(20.0);

    // =========================================================================
    // 3. Extras & Community Favorites (always visible, personal taste!)
    // =========================================================================
    render_extras_section(app, ui);
}

fn render_extras_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let target_os = app.config.windows.target_os;
    let extras: Vec<_> = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| t.category == "Extras" && t.os.matches(target_os))
        .cloned()
        .collect();

    let active_extras = extras
        .iter()
        .filter(|t| app.config.enabled_tweak_ids.contains(&t.id))
        .count();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Extras & Quality of Life (Community Favorites)")
                        .size(16.5)
                        .strong()
                        .color(CYAN),
                );
                ui.label(
                    egui::RichText::new(
                        "Popular Windows look-and-feel, taskbar, File Explorer, and gaming comfort tweaks — pick any you like (hover for details).",
                    )
                    .size(12.5)
                    .color(TEXT_MUTED),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    for ex in &extras {
                        app.config.enabled_tweak_ids.retain(|id| id != &ex.id);
                    }
                }
                if ui.small_button("Recommended").clicked() {
                    for ex in &extras {
                        let is_rec = ex.presets.iter().any(|p| p == "recommended");
                        if is_rec {
                            if !app.config.enabled_tweak_ids.contains(&ex.id) {
                                app.config.enabled_tweak_ids.push(ex.id.clone());
                            }
                        } else {
                            app.config.enabled_tweak_ids.retain(|id| id != &ex.id);
                        }
                    }
                }
                widgets::status_pill(
                    ui,
                    &format!("{active_extras}/{} active", extras.len()),
                    CYAN,
                    Color32::from_rgba_unmultiplied(56, 189, 248, 24),
                    Color32::from_rgba_unmultiplied(56, 189, 248, 120),
                    26.0,
                );
            });
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let mid = extras.len().div_ceil(2);
        let (left, right) = extras.split_at(mid);
        ui.columns(2, |cols| {
            for (col_idx, slice) in [left, right].into_iter().enumerate() {
                for item in slice {
                    let mut enabled = app.config.enabled_tweak_ids.contains(&item.id);
                    let label_color = if enabled { Color32::WHITE } else { TEXT_PRIMARY };
                    let resp = cols[col_idx]
                        .checkbox(
                            &mut enabled,
                            egui::RichText::new(&item.name)
                                .size(13.5)
                                .color(label_color),
                        )
                        .on_hover_text(&item.description);
                    if resp.changed() {
                        if enabled {
                            if !app.config.enabled_tweak_ids.contains(&item.id) {
                                app.config.enabled_tweak_ids.push(item.id.clone());
                            }
                        } else {
                            app.config.enabled_tweak_ids.retain(|id| id != &item.id);
                        }
                    }
                }
            }
        });
    });
}

fn render_custom_bloatware_list(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let target_os = app.config.windows.target_os;
    let items: Vec<_> = app
        .catalogs
        .bloatware
        .iter()
        .filter(|b| b.os.matches(target_os))
        .cloned()
        .collect();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Custom Bloatware Selection ({} marked for removal)",
                    app.config.remove_bloatware_ids.len()
                ))
                .strong()
                .color(CYAN),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    app.config.remove_bloatware_ids.clear();
                }
                if ui.small_button("All Safe").clicked() {
                    app.config.remove_bloatware_ids = items
                        .iter()
                        .filter(|b| b.risk == RiskLevel::Safe)
                        .map(|b| b.id.clone())
                        .collect();
                }
                if ui.small_button("Recommended").clicked() {
                    app.config.remove_bloatware_ids = items
                        .iter()
                        .filter(|b| b.default_remove)
                        .map(|b| b.id.clone())
                        .collect();
                }
            });
        });

        ui.label(
            egui::RichText::new(
                "Safety Guarantee: Microsoft Store, WinGet, Windows Security, Photos, Notepad, and Calculator are protected and will never be removed.",
            )
            .small()
            .color(SUCCESS),
        );
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let mid = items.len().div_ceil(2);
        let (left, right) = items.split_at(mid);
        ui.columns(2, |cols| {
            for (col_idx, slice) in [left, right].into_iter().enumerate() {
                for item in slice {
                    let mut checked = app.config.remove_bloatware_ids.contains(&item.id);
                    let label_color = if checked { Color32::WHITE } else { TEXT_PRIMARY };
                    cols[col_idx].horizontal(|ui| {
                        let resp = ui
                            .checkbox(
                                &mut checked,
                                egui::RichText::new(&item.name)
                                    .size(13.5)
                                    .color(label_color),
                            )
                            .on_hover_text(&item.description);
                        if resp.changed() {
                            if checked {
                                if !app.config.remove_bloatware_ids.contains(&item.id) {
                                    app.config.remove_bloatware_ids.push(item.id.clone());
                                }
                            } else {
                                app.config.remove_bloatware_ids.retain(|id| id != &item.id);
                            }
                        }
                        if item.risk == RiskLevel::Caution {
                            ui.label(egui::RichText::new("Caution").small().color(WARNING));
                        }
                    });
                }
            }
        });
    });
}

fn render_custom_privacy_tweaks_list(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let target_os = app.config.windows.target_os;
    let categories: Vec<String> = app
        .catalogs
        .tweak_categories(target_os)
        .into_iter()
        .filter(|c| c != "Extras")
        .collect();

    let privacy_tweaks: Vec<_> = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| t.category != "Extras" && t.os.matches(target_os))
        .cloned()
        .collect();

    let active_privacy = privacy_tweaks
        .iter()
        .filter(|t| app.config.enabled_tweak_ids.contains(&t.id))
        .count();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Custom Privacy & Security Policies ({active_privacy} active)"
                ))
                .strong()
                .color(CYAN),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    for t in &privacy_tweaks {
                        app.config.enabled_tweak_ids.retain(|id| id != &t.id);
                    }
                }
                if ui.small_button("Recommended").clicked() {
                    for t in &privacy_tweaks {
                        let is_rec = t.presets.iter().any(|p| p == "recommended");
                        if is_rec {
                            if !app.config.enabled_tweak_ids.contains(&t.id) {
                                app.config.enabled_tweak_ids.push(t.id.clone());
                            }
                        } else {
                            app.config.enabled_tweak_ids.retain(|id| id != &t.id);
                        }
                    }
                }
            });
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let mid = categories.len().div_ceil(2);
        let (left_cats, right_cats) = categories.split_at(mid);

        ui.columns(2, |cols| {
            for (col_idx, cat_slice) in [left_cats, right_cats].into_iter().enumerate() {
                for cat in cat_slice {
                    cols[col_idx].label(egui::RichText::new(cat).strong().color(CYAN));
                    let items: Vec<_> = app
                        .catalogs
                        .tweaks
                        .iter()
                        .filter(|t| t.os.matches(target_os) && &t.category == cat)
                        .cloned()
                        .collect();

                    for item in items {
                        let mut enabled = app.config.enabled_tweak_ids.contains(&item.id);
                        let label_color = if enabled { Color32::WHITE } else { TEXT_PRIMARY };
                        let resp = cols[col_idx]
                            .checkbox(
                                &mut enabled,
                                egui::RichText::new(&item.name)
                                    .size(13.5)
                                    .color(label_color),
                            )
                            .on_hover_text(&item.description);
                        if resp.changed() {
                            if enabled {
                                if !app.config.enabled_tweak_ids.contains(&item.id) {
                                    app.config.enabled_tweak_ids.push(item.id.clone());
                                }
                            } else {
                                app.config.enabled_tweak_ids.retain(|id| id != &item.id);
                            }
                        }
                    }
                    cols[col_idx].add_space(8.0);
                }
            }
        });
    });
}
