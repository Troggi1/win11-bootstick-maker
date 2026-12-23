//! Step 4 ("Privacy & Tweaks"): the three sections "Bloat" and "Privacy" (preset cards
//! plus own choice) and the always visible "Extras".

use crate::app::{BootstickApp, SimplePresetMode};
use crate::theme::{self, right_aligned, rt, rtb, TEXT_PRIMARY};
use crate::{views, widgets};
use bootstick_core::model::tweaks::{TweakCatalogItem, TweakPreset, TweakSection};
use eframe::egui::{self, Color32};
use std::collections::BTreeSet;

/// Renders the "Privacy & Tweaks" setup step.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use SimplePresetMode::*;
    theme::page_header(
        ui,
        "Privacy & Tweaks",
        "Remove junk, stop tracking and set Windows up your way.",
    );

    theme::section_title(ui, "Bloat");
    let (row, clicked) = preset_cards_row(
        ui,
        app.ui.bloat_mode,
        [
            ("bloat_none", None, "Windows stays as it is."),
            (
                "bloat_rec",
                Recommended,
                "Removes junk like Copilot, News and Solitaire, and keeps ads away.",
            ),
            ("bloat_max", Custom, "Pick what goes and what stays."),
        ],
    );
    if let Some(mode) = clicked {
        app.ui.bloat_open = mode == Custom && !app.ui.bloat_open;
        if mode == Custom && app.ui.bloat_mode == None {
            app.apply_bloat_mode(Recommended);
        }
        app.apply_bloat_mode(mode);
    }
    if app.ui.bloat_open {
        ui.add_space(10.0);
        render_custom_bloatware_list(app, ui);
        ui.add_space(10.0);
        if render_settings(app, ui, "Keep the junk away", TweakSection::Bloat) {
            app.ui.bloat_open = false;
            ui.scroll_to_rect(row, Some(egui::Align::Center));
        }
    }

    ui.add_space(18.0);
    theme::section_title(ui, "Privacy");
    let (row, clicked) = preset_cards_row(
        ui,
        app.ui.privacy_mode,
        [
            ("priv_none", None, "Nothing is changed."),
            (
                "priv_rec",
                Recommended,
                "Less tracking, no Recall, and no web results in Start.",
            ),
            ("priv_max", Custom, "Pick every setting."),
        ],
    );
    if let Some(mode) = clicked {
        app.ui.privacy_open = mode == Custom && !app.ui.privacy_open;
        if mode == Custom && app.ui.privacy_mode == None {
            app.apply_privacy_mode(Recommended);
        }
        app.apply_privacy_mode(mode);
    }
    if app.ui.privacy_open {
        ui.add_space(10.0);
        if render_settings(app, ui, "Privacy settings", TweakSection::Privacy) {
            app.ui.privacy_open = false;
            ui.scroll_to_rect(row, Some(egui::Align::Center));
        }
    }

    ui.add_space(18.0);
    theme::section_title(ui, "Extras");
    render_settings(app, ui, "Set Windows up your way", TweakSection::Extras);
}

fn preset_title(mode: SimplePresetMode) -> &'static str {
    match mode {
        SimplePresetMode::None => "Windows Default Settings",
        SimplePresetMode::Recommended => "Recommended Settings",
        SimplePresetMode::Custom => "Advanced Settings",
    }
}

/// The three choices of a section. Returns where they are and which one was clicked.
fn preset_cards_row(
    ui: &mut egui::Ui,
    cur: SimplePresetMode,
    cards: [(&str, SimplePresetMode, &str); 3],
) -> (egui::Rect, Option<SimplePresetMode>) {
    let (mut row, mut clicked) = (egui::Rect::NOTHING, None);
    ui.columns(3, |cols| {
        for (col, (id, mode, desc)) in cols.iter_mut().zip(cards) {
            let (resp, _) = widgets::selectable_card(col, id, cur == mode, 102.0, |ui| {
                ui.label(rtb(preset_title(mode), 14.5, TEXT_PRIMARY));
                ui.add_space(3.0);
                theme::muted(ui, desc);
            });
            row = row.union(resp.rect);
            if resp.clicked() {
                clicked = Some(mode);
            }
        }
    });
    (row, clicked)
}

fn tweak_checkbox(ui: &mut egui::Ui, item: &TweakCatalogItem, ids: &mut BTreeSet<String>) {
    let mut on = ids.contains(&item.id);
    let col = if on { Color32::WHITE } else { TEXT_PRIMARY };
    if theme::checkbox(ui, &mut on, rt(&item.name, 13.5, col))
        .on_hover_text(&item.description)
        .changed()
    {
        views::toggle_id(ids, &item.id, on);
    }
}

/// One card with all settings of a section. Hovering a setting explains it. All but the always
/// visible Extras end with "Apply"; returns true when it was clicked.
fn render_settings(
    app: &mut BootstickApp,
    ui: &mut egui::Ui,
    title: &str,
    section: TweakSection,
) -> bool {
    let mut apply = false;
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let groups = catalogs.tweak_groups(section);
    let ids = &mut config.enabled_tweak_ids;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, title);
            right_aligned(ui, |ui| {
                let none = ui.small_button("None").clicked();
                let rec = ui.small_button("Recommended").clicked();
                if none || rec {
                    for t in groups.iter().flat_map(|(_, items)| items) {
                        let on = rec && t.has_preset(TweakPreset::Recommended);
                        views::toggle_id(ids, &t.id, on);
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            if let [(_, items)] = groups.as_slice() {
                // The most useful ones come first: fill row by row so they are on top.
                for (i, t) in items.iter().enumerate() {
                    tweak_checkbox(&mut cols[i % 2], t, ids);
                }
                return;
            }
            for (i, (group, items)) in groups.iter().enumerate() {
                let col = &mut cols[i % 2];
                col.label(rtb(*group, 13.5, TEXT_PRIMARY));
                col.add_space(2.0);
                for t in items {
                    tweak_checkbox(col, t, ids);
                }
                col.add_space(10.0);
            }
        });
        if section != TweakSection::Extras {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                right_aligned(ui, |ui| {
                    apply = widgets::primary_button(ui, "Apply", true).clicked();
                });
            });
        }
    });
    apply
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
        ui.columns(2, |cols| {
            for col in cols.iter_mut() {
                col.spacing_mut().item_spacing.y = 4.0;
            }
            for (i, item) in items.iter().enumerate() {
                let removed = config.remove_bloatware_ids.contains(&item.id);
                if widgets::remove_row(&mut cols[i % 2], &item.name, removed)
                    .on_hover_text(&item.description)
                    .clicked()
                {
                    views::toggle_id(&mut config.remove_bloatware_ids, &item.id, !removed);
                }
            }
        });
    });
}
