//! Step 4 ("Privacy & Tweaks"): the sections for bloatware and privacy (preset cards plus own
//! choice) and the always visible extras.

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

    theme::section_title(ui, TweakSection::Bloat.title());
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
        app.apply_bloat_mode(mode);
    }
    if app.ui.bloat_open {
        ui.add_space(10.0);
        let apply_apps = render_custom_bloatware_list(app, ui);
        ui.add_space(10.0);
        let apply = render_settings(app, ui, "Keep the junk away", TweakSection::Bloat);
        if apply_apps || apply {
            app.ui.bloat_open = false;
            ui.scroll_to_rect(row, Some(egui::Align::Center));
        }
    }

    ui.add_space(18.0);
    theme::section_title(ui, TweakSection::Privacy.title());
    let (row, clicked) = preset_cards_row(
        ui,
        app.ui.privacy_mode,
        [
            ("priv_none", None, "Nothing is changed."),
            (
                "priv_rec",
                Recommended,
                "Less tracking, no personalized ads and no Recall.",
            ),
            ("priv_max", Custom, "Pick every setting."),
        ],
    );
    if let Some(mode) = clicked {
        app.ui.privacy_open = mode == Custom && !app.ui.privacy_open;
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
    theme::section_title(ui, TweakSection::Extras.title());
    render_settings(app, ui, "Set Windows up your way", TweakSection::Extras);
}

fn preset_title(mode: SimplePresetMode) -> &'static str {
    match mode {
        SimplePresetMode::None => "Windows Default Settings",
        SimplePresetMode::Recommended => "Recommended Settings",
        SimplePresetMode::Custom => "Custom Settings",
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
                if let Some(pick) = pick_buttons(ui) {
                    for t in groups.iter().flat_map(|(_, items)| items) {
                        let on = pick.selects(t.has_preset(TweakPreset::Recommended));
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
            apply = apply_button(ui);
        }
    });
    apply
}

/// The buttons at the top right of every list.
#[derive(Clone, Copy)]
enum Pick {
    Recommended,
    All,
    Nothing,
}

impl Pick {
    fn selects(self, recommended: bool) -> bool {
        match self {
            Self::Recommended => recommended,
            Self::All => true,
            Self::Nothing => false,
        }
    }
}

/// Shown from right to left, see `right_aligned`.
fn pick_buttons(ui: &mut egui::Ui) -> Option<Pick> {
    [
        ("Select None", Pick::Nothing),
        ("Select All", Pick::All),
        ("Recommended", Pick::Recommended),
    ]
    .into_iter()
    .filter(|(label, _)| ui.small_button(*label).clicked())
    .map(|(_, pick)| pick)
    .last()
}

/// Bottom right of a card; closes the lists of its section.
fn apply_button(ui: &mut egui::Ui) -> bool {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let mut clicked = false;
        right_aligned(ui, |ui| {
            clicked = widgets::primary_button(ui, "Apply", true).clicked();
        });
        clicked
    })
    .inner
}

/// The list of apps to remove. Returns true when "Apply" was clicked.
fn render_custom_bloatware_list(app: &mut BootstickApp, ui: &mut egui::Ui) -> bool {
    let mut apply = false;
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let items = &catalogs.bloatware;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Select Apps that will be removed");
            right_aligned(ui, |ui| {
                if let Some(pick) = pick_buttons(ui) {
                    config.remove_bloatware_ids = items
                        .iter()
                        .filter(|b| pick.selects(b.default_remove))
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
        apply = apply_button(ui);
    });
    apply
}
