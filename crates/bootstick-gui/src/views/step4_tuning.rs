//! Steps "Bloatware", "Privacy" and "Tweaks": plain lists with the recommended choice already
//! selected. Everything applies right away, there is nothing to confirm.

use crate::app::BootstickApp;
use crate::theme::{self, right_aligned, rt, TEXT_PRIMARY};
use crate::{views, widgets};
use bootstick_core::model::tweaks::{TweakCatalogItem, TweakPreset, TweakSection};
use eframe::egui;
use std::collections::BTreeSet;

pub fn render_bloatware(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Bloatware",
        "Junk that comes with Windows. The usual junk is already selected.",
    );
    render_apps_to_remove(app, ui);
    ui.add_space(12.0);
    render_settings(app, ui, "Stop ads and unwanted apps", TweakSection::Bloat);
}

pub fn render_privacy(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Privacy",
        "Less tracking. The best choice is already selected.",
    );
    render_settings(app, ui, "Privacy settings", TweakSection::Privacy);
}

pub fn render_tweaks(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Tweaks",
        "Set Windows up your way. The most useful ones are already selected.",
    );
    render_settings(app, ui, "Your Windows", TweakSection::Extras);
}

fn tweak_checkbox(ui: &mut egui::Ui, item: &TweakCatalogItem, ids: &mut BTreeSet<String>) {
    let mut on = ids.contains(&item.id);
    if theme::checkbox(ui, &mut on, rt(&item.name, 13.5, TEXT_PRIMARY))
        .on_hover_text(&item.description)
        .changed()
    {
        views::toggle_id(ids, &item.id, on);
    }
}

/// Card with a title, the three buttons and a list. Returns the button that was clicked.
fn list_card(ui: &mut egui::Ui, title: &str, list: impl FnOnce(&mut egui::Ui)) -> Option<Pick> {
    theme::card(ui, |ui| {
        let pick = ui
            .horizontal(|ui| {
                theme::card_title(ui, title);
                right_aligned(ui, pick_buttons)
            })
            .inner;
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        list(ui);
        pick
    })
}

/// One card with all settings of a section. Hovering a setting explains it.
fn render_settings(app: &mut BootstickApp, ui: &mut egui::Ui, title: &str, section: TweakSection) {
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let groups = catalogs.tweak_groups(section);
    let ids = &mut config.enabled_tweak_ids;
    let pick = list_card(ui, title, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        if let [(_, items)] = groups.as_slice() {
            // The most useful ones come first: fill row by row so they are on top. Below the apps
            // three columns save space, so nobody has to scroll to find this card.
            let n = if section == TweakSection::Bloat { 3 } else { 2 };
            ui.columns(n, |cols| {
                for (i, t) in items.iter().enumerate() {
                    tweak_checkbox(&mut cols[i % n], t, ids);
                }
            });
            return;
        }
        ui.columns(2, |cols| {
            for (i, (group, items)) in groups.iter().enumerate() {
                let col = &mut cols[i % 2];
                theme::group_title(col, group);
                for t in items {
                    tweak_checkbox(col, t, ids);
                }
                col.add_space(6.0);
            }
        });
    });
    if let Some(pick) = pick {
        for t in groups.iter().flat_map(|(_, items)| items) {
            let on = pick.selects(t.has_preset(TweakPreset::Recommended));
            views::toggle_id(ids, &t.id, on);
        }
    }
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

fn render_apps_to_remove(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let BootstickApp {
        catalogs, config, ..
    } = app;
    let items = &catalogs.bloatware;
    let ids = &mut config.remove_bloatware_ids;
    let pick = list_card(ui, "Apps to remove", |ui| {
        ui.columns(3, |cols| {
            for col in cols.iter_mut() {
                col.spacing_mut().item_spacing.y = 2.0;
            }
            for (i, item) in items.iter().enumerate() {
                let removed = ids.contains(&item.id);
                if widgets::remove_row(&mut cols[i % 3], &item.name, removed)
                    .on_hover_text(&item.description)
                    .clicked()
                {
                    views::toggle_id(ids, &item.id, !removed);
                }
            }
        });
    });
    if let Some(pick) = pick {
        for b in items {
            views::toggle_id(ids, &b.id, pick.selects(b.default_remove));
        }
    }
}
