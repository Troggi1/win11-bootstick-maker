//! Step 4 ("Privacy & Tweaks"): 3-level Bloatware & Privacy preset cards,
//! per-item customization lists, and always-visible "Extras" toggles.

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{self, right_aligned, rt, rtb, TEXT_PRIMARY};
use crate::{views, widgets};
use bootstick_core::model::tweaks::{TweakCatalogItem, TweakPreset};
use eframe::egui::{self, Color32, RichText};
use std::collections::BTreeSet;

/// Renders the "Privacy & Tweaks" setup step.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use SimplePresetMode::*;
    theme::page_header(
        ui,
        "Privacy & Tweaks",
        "Remove junk, stop tracking and set Windows up your way.",
    );

    theme::section_title(ui, "Preinstalled Apps");
    if let Some(mode) = preset_cards_row(
        ui,
        app.ui.bloat_mode,
        [
            (
                "bloat_none",
                None,
                "Keep Everything",
                "Windows stays as it is.",
            ),
            (
                "bloat_rec",
                Recommended,
                "Clean Up",
                "Removes the usual junk like News, Solitaire and Clipchamp.",
            ),
            (
                "bloat_max",
                Custom,
                "Choose Myself",
                "Pick what goes and what stays.",
            ),
        ],
    ) {
        if mode == Custom && app.ui.bloat_mode == None {
            app.apply_bloat_mode(Recommended);
        }
        app.apply_bloat_mode(mode);
    }
    if app.ui.bloat_mode == Custom {
        ui.add_space(10.0);
        render_custom_bloatware_list(app, ui);
    }

    ui.add_space(18.0);
    theme::section_title(ui, "Privacy");
    if let Some(mode) = preset_cards_row(
        ui,
        app.ui.privacy_mode,
        [
            ("priv_none", None, "Windows Default", "Nothing is changed."),
            (
                "priv_rec",
                Recommended,
                "More Private",
                "Less tracking, no ads, no Copilot or Recall.",
            ),
            ("priv_max", Custom, "Choose Myself", "Pick every setting."),
        ],
    ) {
        if mode == Custom && app.ui.privacy_mode == None {
            app.apply_privacy_mode(Recommended);
        }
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
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Extras");
            right_aligned(ui, |ui| {
                if ui.small_button("None").clicked() {
                    apply_group_preset(&extras, &mut config.enabled_tweak_ids, false);
                }
                if ui.small_button("Recommended").clicked() {
                    apply_group_preset(&extras, &mut config.enabled_tweak_ids, true);
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        // The catalog lists the most popular extras first: fill row by row so they are on top.
        ui.columns(2, |cols| {
            for (i, t) in extras.iter().enumerate() {
                tweak_checkbox(&mut cols[i % 2], t, &mut config.enabled_tweak_ids);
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
        ui.horizontal(|ui| {
            theme::card_title(
                ui,
                &match config.remove_bloatware_ids.len() {
                    0 => "All apps stay".to_string(),
                    1 => "1 app will be removed".to_string(),
                    n => format!("{n} apps will be removed"),
                },
            );
            right_aligned(ui, |ui| {
                if ui.small_button("Keep All").clicked() {
                    config.remove_bloatware_ids.clear();
                }
                if ui.small_button("Remove All").clicked() {
                    config.remove_bloatware_ids = items.iter().map(|b| b.id.clone()).collect();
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
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let (l, r) = items.split_at(items.len().div_ceil(2));
        ui.columns(2, |cols| {
            for (col, slice) in cols.iter_mut().zip([l, r]) {
                col.spacing_mut().item_spacing.y = 4.0;
                for item in slice {
                    let removed = config.remove_bloatware_ids.contains(&item.id);
                    if widgets::remove_row(col, &item.name, removed)
                        .on_hover_text(&item.description)
                        .clicked()
                    {
                        views::toggle_id(&mut config.remove_bloatware_ids, &item.id, !removed);
                    }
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
    theme::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            theme::card_title(ui, "Privacy settings");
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
