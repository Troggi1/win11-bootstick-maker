//! One question for all drivers of this PC; single ones can be chosen in a list below.

use crate::app::BootstickApp;
use crate::theme::{
    self, right_aligned, rt, rtb, small, Tone, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING,
};
use crate::{views, widgets};
use bootstick_core::model::hardware::HardwareProfile;
use eframe::egui::{self, RichText};

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui, hw: &HardwareProfile) {
    let total = hw.recommended_drivers.len();
    let was_open = app.ui.show_drivers;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Install all drivers for this PC?");
            if total > 0 {
                right_aligned(ui, |ui| {
                    let label = if app.ui.show_drivers {
                        "Hide Drivers"
                    } else {
                        "Choose Drivers"
                    };
                    widgets::expand_button(ui, "driver_list", label, &mut app.ui.show_drivers);
                });
            }
        });
        ui.add_space(4.0);
        if total == 0 {
            small(
                ui,
                "Windows already has everything your PC needs.",
                TEXT_MUTED,
            );
            return;
        }
        let ids = &mut app.config.selected_driver_ids;
        let picked = (hw.recommended_drivers.iter())
            .filter(|d| ids.contains(&d.id))
            .count();
        let mut all = picked == total;
        let text = rt("Yes, install them by themselves", 14.0, TEXT_PRIMARY);
        if theme::checkbox(ui, &mut all, text).changed() {
            for d in &hw.recommended_drivers {
                views::toggle_id(ids, &d.id, all);
            }
        }
        let note = match picked {
            0 => "No drivers come along. Windows looks for them online.".into(),
            n if n == total => {
                "They are copied from this PC, so your devices work right after the installation."
                    .into()
            }
            n => format!("{n} of {total} drivers selected."),
        };
        theme::muted(ui, note);

        if !hw.missing_drivers.is_empty() {
            ui.add_space(8.0);
            render_missing_drivers(ui, hw);
        }
        if !app.ui.show_drivers {
            return;
        }
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            for (i, d) in hw.recommended_drivers.iter().enumerate() {
                let mut on = ids.contains(&d.id);
                let name = if d.driver_name.is_empty() {
                    &d.component_label
                } else {
                    &d.driver_name
                };
                let about = format!(
                    "{}\n{}\n{}",
                    d.category.label(),
                    d.component_label,
                    d.reason
                );
                let ui = &mut cols[i % 2];
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                if theme::checkbox(ui, &mut on, rt(name, 13.5, TEXT_PRIMARY))
                    .on_hover_text(about)
                    .changed()
                {
                    views::toggle_id(ids, &d.id, on);
                }
            }
        });
    });
    if app.ui.show_drivers && !was_open {
        // The list opens below the visible part.
        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
    }
}

fn render_missing_drivers(ui: &mut egui::Ui, hw: &HardwareProfile) {
    theme::banner(ui, Tone::Warning, |ui| {
        let title = match hw.missing_drivers.len() {
            1 => "1 device has a driver problem".into(),
            n => format!("{n} devices have a driver problem"),
        };
        ui.label(rtb(title, 13.5, WARNING));
        for m in &hw.missing_drivers {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&m.name).strong().color(TEXT_PRIMARY));
                small(ui, format!("({})", m.status_hint), TEXT_MUTED);
                if let Some(ref url) = m.download_url {
                    if ui.small_button("Download").on_hover_text(url).clicked() {
                        let _ = open::that(url);
                    }
                }
                if let Some(url) =
                    bootstick_core::hardware::pnp_check::update_catalog_url_for(&m.pnp_device_id)
                {
                    if ui
                        .small_button("Search Microsoft")
                        .on_hover_text(&url)
                        .clicked()
                    {
                        let _ = open::that(&url);
                    }
                }
            })
            .response
            .on_hover_text(&m.recommended_action);
        }
    });
}

/// Shown at the hardware when nothing is wrong.
pub fn all_working(ui: &mut egui::Ui, hw: &HardwareProfile) {
    if hw.missing_drivers.is_empty() {
        small(ui, "✔ All your devices work", SUCCESS);
    }
}
