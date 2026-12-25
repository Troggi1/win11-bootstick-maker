//! Balanced 3-column software catalog grid with live search, per-category Select All/None,
//! and hardware-aware recommendation badges.

use crate::app::BootstickApp;
use crate::theme::{self, right_aligned, rt, rtb, small, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::views;
use bootstick_core::model::{
    config::TargetScope, hardware::GpuVendor, software::SoftwareCatalogItem,
};
use eframe::egui::{self, Color32, Stroke};

/// Renders the searchable 3-column catalog grid of WinGet software packages.
pub fn render_catalog_grid(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let BootstickApp {
        catalogs,
        config,
        icon_cache,
        ui: ui_state,
        ..
    } = app;
    let has_nvidia = config.target_scope == TargetScope::ThisPc
        && config
            .hardware_profile
            .as_ref()
            .is_some_and(|hw| hw.has_gpu_vendor(GpuVendor::Nvidia));

    let q = ui_state.app_search.trim().to_ascii_lowercase();
    let groups: Vec<(String, Vec<&SoftwareCatalogItem>)> = catalogs
        .software_categories()
        .into_iter()
        .filter_map(|cat| {
            let cat_hit = !q.is_empty() && cat.to_ascii_lowercase().contains(&q);
            let items: Vec<_> = catalogs
                .software
                .iter()
                .filter(|s| {
                    s.category == cat
                        && (q.is_empty()
                            || cat_hit
                            || [s.name.as_str(), &s.description, &s.winget_id]
                                .iter()
                                .any(|f| f.to_ascii_lowercase().contains(&q)))
                })
                .collect();
            (!items.is_empty()).then_some((cat, items))
        })
        .collect();

    if groups.is_empty() {
        ui.label(
            egui::RichText::new(format!(
                "No app found for '{}'.",
                ui_state.app_search.trim()
            ))
            .color(TEXT_MUTED),
        );
        return;
    }

    let (mut buckets, mut heights): ([Vec<_>; 3], [usize; 3]) = (Default::default(), [0; 3]);
    for g in groups {
        let col = (0..3).min_by_key(|&i| heights[i]).unwrap_or(0);
        heights[col] += g.1.len() + 2;
        buckets[col].push(g);
    }

    ui.columns(3, |cols| {
        for (col, bucket) in cols.iter_mut().zip(&buckets) {
            for (cat, items) in bucket {
                let sel_n = items
                    .iter()
                    .filter(|s| config.selected_software_ids.contains(&s.id))
                    .count();
                theme::card(col, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(rtb(cat, 14.0, TEXT_PRIMARY));
                        right_aligned(ui, |ui| {
                            let all = sel_n == items.len();
                            let btn = egui::Button::new(
                                egui::RichText::new(if all { "None" } else { "All" })
                                    .small()
                                    .color(TEXT_MUTED),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE);
                            if ui.add(btn).clicked() {
                                for it in items {
                                    views::toggle_id(
                                        &mut config.selected_software_ids,
                                        &it.id,
                                        !all,
                                    );
                                }
                            }
                            if sel_n > 0 {
                                small(ui, format!("{sel_n}/{}", items.len()), SUCCESS);
                            }
                        });
                    });
                    ui.add_space(2.0);
                    ui.separator();
                    ui.add_space(4.0);

                    for item in items {
                        let mut checked = config.selected_software_ids.contains(&item.id);
                        let hover = item.description.as_str();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let cb = theme::checkbox(ui, &mut checked, "").on_hover_text(hover);
                            icon_cache.show_app_icon(ui, &item.id, &item.name, 18.0);
                            let lbl = ui
                                .add(
                                    egui::Label::new(rt(
                                        &item.name,
                                        13.5,
                                        if checked {
                                            TEXT_PRIMARY
                                        } else {
                                            theme::TEXT_OFF
                                        },
                                    ))
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_text(hover);
                            if lbl.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if lbl.clicked() {
                                checked = !checked;
                                views::toggle_id(
                                    &mut config.selected_software_ids,
                                    &item.id,
                                    checked,
                                );
                            } else if cb.changed() {
                                views::toggle_id(
                                    &mut config.selected_software_ids,
                                    &item.id,
                                    checked,
                                );
                            }
                            if has_nvidia && item.hardware_tags.iter().any(|t| t == "gpu_nvidia") {
                                ui.label(
                                    egui::RichText::new("Recommended")
                                        .small()
                                        .strong()
                                        .color(SUCCESS),
                                );
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
                col.add_space(10.0);
            }
        }
    });
}
