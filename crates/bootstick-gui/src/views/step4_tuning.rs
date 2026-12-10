use eframe::egui::{self, Color32};

use bootstick_core::model::tweaks::{RiskLevel, TweakPreset};

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{self, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Privacy & Tweaks",
        "Remove preinstalled bloatware, apply reversible privacy policies, and pick personal Windows 11 quality-of-life extras.",
    );

    // =========================================================================
    // 1. Preinstalled Apps (Bloatware) — 3 simple cards
    // =========================================================================
    ui.label(
        egui::RichText::new("Remove Preinstalled Apps (Bloatware)")
            .size(14.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    ui.columns(3, |cols| {
        let (r_none, _) = widgets::selectable_card(
            &mut cols[0],
            "bloat_none",
            app.ui.bloat_mode == SimplePresetMode::None,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("No Changes")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "Everything stays like a standard default Windows 11 installation.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_none.clicked() {
            app.apply_bloat_mode(SimplePresetMode::None);
        }

        let (r_rec, _) = widgets::selectable_card(
            &mut cols[1],
            "bloat_rec",
            app.ui.bloat_mode == SimplePresetMode::Recommended,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Recommended Cleanup")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "Removes apps widely considered unnecessary (Bing News, Clipchamp, Solitaire, promo hubs).",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_rec.clicked() {
            app.apply_bloat_mode(SimplePresetMode::Recommended);
        }

        let (r_max, _) = widgets::selectable_card(
            &mut cols[2],
            "bloat_max",
            app.ui.bloat_mode == SimplePresetMode::Custom,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Full Customization")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "Pick individually which preinstalled Windows apps should be uninstalled.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_max.clicked() {
            if app.ui.bloat_mode == SimplePresetMode::None {
                app.apply_bloat_mode(SimplePresetMode::Recommended);
            }
            app.apply_bloat_mode(SimplePresetMode::Custom);
        }
    });

    if app.ui.bloat_mode == SimplePresetMode::Custom {
        ui.add_space(10.0);
        render_custom_bloatware_list(app, ui);
    }

    ui.add_space(18.0);

    // =========================================================================
    // 2. Privacy & Security Tweaks — 3 simple cards
    // =========================================================================
    ui.label(
        egui::RichText::new("Change Privacy Settings")
            .size(14.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    ui.columns(3, |cols| {
        let (r_none, _) = widgets::selectable_card(
            &mut cols[0],
            "priv_none",
            app.ui.privacy_mode == SimplePresetMode::None,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("No Changes")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "All telemetry, search, Edge, and security policies stay at Windows defaults.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_none.clicked() {
            app.apply_privacy_mode(SimplePresetMode::None);
        }

        let (r_rec, _) = widgets::selectable_card(
            &mut cols[1],
            "priv_rec",
            app.ui.privacy_mode == SimplePresetMode::Recommended,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Recommended Privacy")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "Keeps Start search local (no Bing), minimizes telemetry, blocks Recall, Copilot, ads, Edge popups & auto-BitLocker.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_rec.clicked() {
            app.apply_privacy_mode(SimplePresetMode::Recommended);
        }

        let (r_max, _) = widgets::selectable_card(
            &mut cols[2],
            "priv_max",
            app.ui.privacy_mode == SimplePresetMode::Custom,
            102.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Full Customization")
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(
                        "Choose every privacy, telemetry, Edge, and system security policy individually.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_max.clicked() {
            if app.ui.privacy_mode == SimplePresetMode::None {
                app.apply_privacy_mode(SimplePresetMode::Recommended);
            }
            app.apply_privacy_mode(SimplePresetMode::Custom);
        }
    });

    if app.ui.privacy_mode == SimplePresetMode::Custom {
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
    let extras: Vec<_> = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| t.is_extra())
        .cloned()
        .collect();

    let active_extras = extras
        .iter()
        .filter(|t| app.config.enabled_tweak_ids.contains(&t.id))
        .count();

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        // Row 1: Title + Preset buttons (clean, zero overlap)
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Extras & Quality of Life")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    for ex in &extras {
                        app.config.enabled_tweak_ids.remove(&ex.id);
                    }
                }
                if ui.small_button("Recommended").clicked() {
                    for ex in &extras {
                        if ex.has_preset(TweakPreset::Recommended) {
                            app.config.enabled_tweak_ids.insert(ex.id.clone());
                        } else {
                            app.config.enabled_tweak_ids.remove(&ex.id);
                        }
                    }
                }
            });
        });
        ui.add_space(2.0);
        // Row 2: Subtitle on left + subtle muted count on right
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(
                    "Popular look-and-feel, taskbar, File Explorer, and gaming tweaks — sorted by popularity (hover for details).",
                )
                .size(12.0)
                .color(TEXT_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{active_extras}/{} active", extras.len()))
                        .size(12.5)
                        .color(TEXT_MUTED),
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
                            app.config.enabled_tweak_ids.insert(item.id.clone());
                        } else {
                            app.config.enabled_tweak_ids.remove(&item.id);
                        }
                    }
                }
            }
        });
    });
}

fn render_custom_bloatware_list(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let items = app.catalogs.bloatware.clone();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Custom Bloatware Selection ({} marked for removal)",
                    app.config.remove_bloatware_ids.len()
                ))
                .strong()
                .color(TEXT_PRIMARY),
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
                                app.config.remove_bloatware_ids.insert(item.id.clone());
                            } else {
                                app.config.remove_bloatware_ids.remove(&item.id);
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
    let categories: Vec<String> = app
        .catalogs
        .tweak_categories()
        .into_iter()
        .filter(|c| c != "Extras")
        .collect();

    let privacy_tweaks: Vec<_> = app
        .catalogs
        .tweaks
        .iter()
        .filter(|t| !t.is_extra())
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
                .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("None").clicked() {
                    for t in &privacy_tweaks {
                        app.config.enabled_tweak_ids.remove(&t.id);
                    }
                }
                if ui.small_button("Recommended").clicked() {
                    for t in &privacy_tweaks {
                        if t.has_preset(TweakPreset::Recommended) {
                            app.config.enabled_tweak_ids.insert(t.id.clone());
                        } else {
                            app.config.enabled_tweak_ids.remove(&t.id);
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
                    cols[col_idx].label(egui::RichText::new(cat).strong().color(TEXT_PRIMARY));
                    let items: Vec<_> = app
                        .catalogs
                        .tweaks
                        .iter()
                        .filter(|t| &t.category == cat)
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
                                app.config.enabled_tweak_ids.insert(item.id.clone());
                            } else {
                                app.config.enabled_tweak_ids.remove(&item.id);
                            }
                        }
                    }
                    cols[col_idx].add_space(8.0);
                }
            }
        });
    });
}
