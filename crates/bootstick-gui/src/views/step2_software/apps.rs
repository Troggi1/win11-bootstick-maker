use eframe::egui::{self, Color32, Stroke};

use bootstick_core::model::hardware::GpuVendor;
use bootstick_core::model::software::SoftwareCatalogItem;

use crate::app::BootstickApp;
use crate::theme::{self, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};

pub fn render_catalog_grid(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let has_nvidia = app.config.target_scope == bootstick_core::model::config::TargetScope::ThisPc
        && app
            .config
            .hardware_profile
            .as_ref()
            .is_some_and(|hw| hw.has_gpu_vendor(GpuVendor::Nvidia));

    let query = app.ui.app_search.trim().to_ascii_lowercase();
    let categories = app.catalogs.software_categories();
    let mut visible_groups: Vec<(String, Vec<SoftwareCatalogItem>)> = Vec::new();

    for cat in categories {
        let cat_matches = !query.is_empty() && cat.to_ascii_lowercase().contains(&query);
        let items: Vec<_> = app
            .catalogs
            .software
            .iter()
            .filter(|s| {
                s.category == cat
                    && (query.is_empty()
                        || cat_matches
                        || s.name.to_ascii_lowercase().contains(&query)
                        || s.description.to_ascii_lowercase().contains(&query)
                        || s.winget_id.to_ascii_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        if !items.is_empty() {
            visible_groups.push((cat, items));
        }
    }

    if visible_groups.is_empty() {
        ui.label(
            egui::RichText::new(format!("No catalog apps match '{}'.", app.ui.app_search.trim()))
                .color(TEXT_MUTED),
        );
        return;
    }

    let num_cols = 3usize;
    let mut col_buckets: [Vec<(String, Vec<SoftwareCatalogItem>)>; 3] =
        [Vec::new(), Vec::new(), Vec::new()];
    let mut col_heights = [0usize; 3];

    for group in visible_groups {
        let weight = group.1.len() + 2;
        let min_col = (0..num_cols).min_by_key(|&i| col_heights[i]).unwrap_or(0);
        col_heights[min_col] += weight;
        col_buckets[min_col].push(group);
    }

    ui.columns(3, |cols| {
        for (col_idx, bucket) in col_buckets.iter().enumerate() {
            for (cat_name, items) in bucket {
                let selected_in_cat = items
                    .iter()
                    .filter(|s| app.config.selected_software_ids.contains(&s.id))
                    .count();

                theme::card_frame().show(&mut cols[col_idx], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(cat_name)
                                .size(14.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let all_selected = selected_in_cat == items.len();
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(if all_selected { "None" } else { "All" })
                                            .small()
                                            .color(TEXT_MUTED),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .clicked()
                            {
                                if all_selected {
                                    for item in items {
                                        app.config.selected_software_ids.remove(&item.id);
                                    }
                                } else {
                                    for item in items {
                                        app.config.selected_software_ids.insert(item.id.clone());
                                    }
                                }
                            }
                            if selected_in_cat > 0 {
                                ui.label(
                                    egui::RichText::new(format!("{selected_in_cat}/{}", items.len()))
                                        .small()
                                        .color(SUCCESS),
                                );
                            }
                        });
                    });

                    ui.add_space(2.0);
                    ui.separator();
                    ui.add_space(4.0);

                    for item in items {
                        let mut checked = app.config.selected_software_ids.contains(&item.id);
                        let label_color = if checked { Color32::WHITE } else { TEXT_PRIMARY };
                        let hw_match = has_nvidia
                            && item.hardware_tags.iter().any(|t| t == "gpu_nvidia");
                        let hover_text =
                            format!("{}\nWinGet ID: {}", item.description, item.winget_id);

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let cb_resp = ui.checkbox(&mut checked, "").on_hover_text(&hover_text);

                            app.icon_cache.show_app_icon(ui, &item.id, &item.name, 18.0);

                            let lbl_resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.name)
                                            .size(13.5)
                                            .color(label_color),
                                    )
                                    .sense(egui::Sense::click()),
                                )
                                .on_hover_text(&hover_text);

                            if lbl_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }

                            let toggled = if lbl_resp.clicked() {
                                checked = !checked;
                                true
                            } else {
                                cb_resp.changed()
                            };

                            if toggled {
                                if checked {
                                    app.config.selected_software_ids.insert(item.id.clone());
                                } else {
                                    app.config.selected_software_ids.remove(&item.id);
                                }
                            }

                            if hw_match {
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
                cols[col_idx].add_space(10.0);
            }
        }
    });
}
