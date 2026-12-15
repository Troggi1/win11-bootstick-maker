//! Step 4 ("Privacy & Tweaks"): 3-level Bloatware & Privacy preset cards,
//! per-item customization lists, and always-visible "Extras & Quality of Life" toggles.

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{
    self, right_aligned, rt, rtb, small, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::{views, widgets};
use bootstick_core::model::tweaks::{RiskLevel, TweakCatalogItem, TweakPreset};
use eframe::egui::{self, Color32, RichText};
use std::collections::BTreeSet;

/// Renders the "Privacy & Tweaks" setup step.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use SimplePresetMode::*;
    theme::page_header(ui, "Privacy & Tweaks", "Remove preinstalled bloatware, apply reversible privacy policies, and pick personal Windows 11 quality-of-life extras.");

    theme::section_title(ui, "Remove Preinstalled Apps (Bloatware)");
    if let Some(mode) = preset_cards_row(ui, app.ui.bloat_mode, [
        ("bloat_none", None, "No Changes", "Everything stays like a standard default Windows 11 installation."),
        ("bloat_rec", Recommended, "Recommended Cleanup", "Removes apps widely considered unnecessary (Bing News, Clipchamp, Solitaire, promo hubs)."),
        ("bloat_max", Custom, "Full Customization", "Pick individually which preinstalled Windows apps should be uninstalled."),
    ]) {
        if mode == Custom && app.ui.bloat_mode == None { app.apply_bloat_mode(Recommended); }
        app.apply_bloat_mode(mode);
    }
    if app.ui.bloat_mode == Custom {
        ui.add_space(10.0);
        render_custom_bloatware_list(app, ui);
    }

    ui.add_space(18.0);
    theme::section_title(ui, "Change Privacy Settings");
    if let Some(mode) = preset_cards_row(ui, app.ui.privacy_mode, [
        ("priv_none", None, "No Changes", "All telemetry, search, Edge, and security policies stay at Windows defaults."),
        ("priv_rec", Recommended, "Recommended Privacy", "Keeps Start search local (no Bing), minimizes telemetry, blocks Recall, Copilot, ads, Edge popups & auto-BitLocker."),
        ("priv_max", Custom, "Full Customization", "Choose every privacy, telemetry, Edge, and system security policy individually."),
    ]) {
        if mode == Custom && app.ui.privacy_mode == None { app.apply_privacy_mode(Recommended); }
        app.apply_privacy_mode(mode);
    }
    if app.ui.privacy_mode == Custom {
        ui.add_space(10.0);
        render_custom_privacy_tweaks_list(app, ui);
    }

    ui.add_space(20.0);
    render_extras_section(app, ui);
}

fn preset_cards_row(
    ui: &mut egui::Ui,
    cur: SimplePresetMode,
    cards: [(&str, SimplePresetMode, &str, &str); 3],
) -> Option<SimplePresetMode> {
    let mut clicked = None;
    ui.columns(3, |cols| {
        for (col, (id, mode, title, desc)) in cols.iter_mut().zip(cards) {
            let (resp, _) = widgets::selectable_card(col, id, cur == mode, 102.0, |ui| {
                ui.label(rtb(title, 14.5, TEXT_PRIMARY));
                ui.add_space(3.0);
                theme::muted(ui, desc);
            });
            if resp.clicked() {
                clicked = Some(mode);
            }
        }
    });
    clicked
}

fn tweak_checkbox(ui: &mut egui::Ui, item: &TweakCatalogItem, ids: &mut BTreeSet<String>) {
    let mut on = ids.contains(&item.id);
    let col = if on { Color32::WHITE } else { TEXT_PRIMARY };
    if ui
        .checkbox(&mut on, rt(&item.name, 13.5, col))
        .on_hover_text(&item.description)
        .changed()
    {
        views::toggle_id(ids, &item.id, on);
    }
}

fn apply_group_preset(items: &[&TweakCatalogItem], ids: &mut BTreeSet<String>, rec: bool) {
    for t in items {
        views::toggle_id(ids, &t.id, rec && t.has_preset(TweakPreset::Recommended));
    }
}

fn render_extras_section(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let extras: Vec<_> = catalogs.tweaks.iter().filter(|t| t.is_extra()).collect();
    let active = extras
        .iter()
        .filter(|t| config.enabled_tweak_ids.contains(&t.id))
        .count();
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Extras & Quality of Life");
            right_aligned(ui, |ui| {
                if ui.small_button("None").clicked() {
                    apply_group_preset(&extras, &mut config.enabled_tweak_ids, false);
                }
                if ui.small_button("Recommended").clicked() {
                    apply_group_preset(&extras, &mut config.enabled_tweak_ids, true);
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            theme::muted(ui, "Popular look-and-feel, taskbar, File Explorer, and gaming tweaks — sorted by popularity (hover for details).");
            right_aligned(ui, |ui| ui.label(rt(format!("{active}/{} active", extras.len()), 12.5, TEXT_MUTED)));
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let (l, r) = extras.split_at(extras.len().div_ceil(2));
        ui.columns(2, |cols| {
            for (c, s) in cols.iter_mut().zip([l, r]) {
                for t in s {
                    tweak_checkbox(c, t, &mut config.enabled_tweak_ids);
                }
            }
        });
    });
}

fn render_custom_bloatware_list(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let items = &catalogs.bloatware;
    theme::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "Custom Bloatware Selection ({} marked for removal)",
                    config.remove_bloatware_ids.len()
                ))
                .strong()
                .color(TEXT_PRIMARY),
            );
            right_aligned(ui, |ui| {
                if ui.small_button("None").clicked() {
                    config.remove_bloatware_ids.clear();
                }
                if ui.small_button("All Safe").clicked() {
                    config.remove_bloatware_ids = items
                        .iter()
                        .filter(|b| b.risk == RiskLevel::Safe)
                        .map(|b| b.id.clone())
                        .collect();
                }
                if ui.small_button("Recommended").clicked() {
                    config.remove_bloatware_ids = items
                        .iter()
                        .filter(|b| b.default_remove)
                        .map(|b| b.id.clone())
                        .collect();
                }
            });
        });
        small(ui, "Safety Guarantee: Microsoft Store, WinGet, Windows Security, Photos, Notepad, and Calculator are protected and will never be removed.", SUCCESS);
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let (l, r) = items.split_at(items.len().div_ceil(2));
        ui.columns(2, |cols| {
            for (col, slice) in cols.iter_mut().zip([l, r]) {
                for item in slice {
                    let mut checked = config.remove_bloatware_ids.contains(&item.id);
                    let txt_col = if checked {
                        Color32::WHITE
                    } else {
                        TEXT_PRIMARY
                    };
                    col.horizontal(|ui| {
                        if ui
                            .checkbox(&mut checked, rt(&item.name, 13.5, txt_col))
                            .on_hover_text(&item.description)
                            .changed()
                        {
                            views::toggle_id(&mut config.remove_bloatware_ids, &item.id, checked);
                        }
                        if item.risk == RiskLevel::Caution {
                            small(ui, "Caution", WARNING);
                        }
                    });
                }
            }
        });
    });
}

fn render_custom_privacy_tweaks_list(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let cats: Vec<_> = catalogs
        .tweak_categories()
        .into_iter()
        .filter(|c| !c.eq_ignore_ascii_case("Extras"))
        .collect();
    let priv_tweaks: Vec<_> = catalogs.tweaks.iter().filter(|t| !t.is_extra()).collect();
    let active = priv_tweaks
        .iter()
        .filter(|t| config.enabled_tweak_ids.contains(&t.id))
        .count();
    theme::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "Custom Privacy & Security Policies ({active} active)"
                ))
                .strong()
                .color(TEXT_PRIMARY),
            );
            right_aligned(ui, |ui| {
                if ui.small_button("None").clicked() {
                    apply_group_preset(&priv_tweaks, &mut config.enabled_tweak_ids, false);
                }
                if ui.small_button("Recommended").clicked() {
                    apply_group_preset(&priv_tweaks, &mut config.enabled_tweak_ids, true);
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let (l, r) = cats.split_at(cats.len().div_ceil(2));
        ui.columns(2, |cols| {
            for (col, slice) in cols.iter_mut().zip([l, r]) {
                for cat in slice {
                    col.label(RichText::new(cat).strong().color(TEXT_PRIMARY));
                    for item in catalogs.tweaks.iter().filter(|t| &t.category == cat) {
                        tweak_checkbox(col, item, &mut config.enabled_tweak_ids);
                    }
                    col.add_space(8.0);
                }
            }
        });
    });
}
