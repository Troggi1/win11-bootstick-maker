//! "Windows Edition & Language" card on the Account & Settings page: edition, display language,
//! keyboard layout, and region format/timezone in one aligned block.

use crate::app::BootstickApp;
use crate::theme::{self, right_aligned, rt, small, DANGER_TEXT, TEXT_MUTED, TEXT_PRIMARY};
use crate::views::field_error;
use crate::widgets;
use bootstick_core::model::windows::{keyboard_layout_label, KEYBOARD_LAYOUTS};
use eframe::egui;

const LABEL_W: f32 = 72.0;
/// Region formats (date, number, currency) with the matching default timezone.
const REGION_FORMATS: &[(&str, &str, &str)] = &[
    ("Switzerland (German)", "de-CH", "W. Europe Standard Time"),
    ("Switzerland (French)", "fr-CH", "W. Europe Standard Time"),
    ("Switzerland (Italian)", "it-CH", "W. Europe Standard Time"),
    ("Germany", "de-DE", "W. Europe Standard Time"),
    ("Austria", "de-AT", "W. Europe Standard Time"),
    ("France", "fr-FR", "Romance Standard Time"),
    ("Italy", "it-IT", "W. Europe Standard Time"),
    ("Netherlands", "nl-NL", "W. Europe Standard Time"),
    ("Spain", "es-ES", "Romance Standard Time"),
    ("United Kingdom", "en-GB", "GMT Standard Time"),
    ("United States", "en-US", "Eastern Standard Time"),
];

/// Renders the aligned Windows 11 Edition, Language, Keyboard Layout, and Region Format card.
pub fn render_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::card_title(ui, "Windows");
            if app.config.windows.iso_languages.len() == 1 {
                right_aligned(ui, |ui| {
                    theme::muted(
                        ui,
                        "Need another language? Download Windows in that language.",
                    );
                });
            }
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            render_edition_row(app, &mut cols[0]);
            cols[0].add_space(6.0);
            render_language_row(app, &mut cols[0]);
            render_keyboard_row(app, &mut cols[1]);
            cols[1].add_space(6.0);
            render_region_row(app, &mut cols[1]);
        });
    });
}

fn row_label(ui: &mut egui::Ui, text: &str) {
    theme::row_label(ui, text, LABEL_W, 26.0, TEXT_PRIMARY);
}

fn indented_hint(ui: &mut egui::Ui, text: &str, col: egui::Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
        small(ui, text, col);
    });
}

fn combo_row(
    ui: &mut egui::Ui,
    label: &str,
    id: &str,
    sel: String,
    max_h: Option<f32>,
    error: Option<String>,
    items: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        row_label(ui, label);
        let mut cb = egui::ComboBox::from_id_salt(id)
            .selected_text(sel)
            .icon(widgets::combo_icon)
            .width(ui.available_width().min(320.0));
        if let Some(h) = max_h {
            cb = cb.height(h);
        }
        theme::mark_error(ui, error.is_some(), |ui| cb.show_ui(ui, items));
    });
    if let Some(e) = error {
        indented_hint(ui, &e, DANGER_TEXT);
    }
}

fn render_edition_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let iso = app.media.iso_inspection.clone();
    let Some(iso) = iso.as_ref().filter(|i| !i.editions.is_empty()) else {
        ui.horizontal(|ui| {
            row_label(ui, "Edition");
            let msg = if app.media.iso_inspection.is_some() {
                "Automatic"
            } else {
                "Select your Windows file first (USB & ISO)."
            };
            ui.label(rt(msg, 12.5, TEXT_MUTED));
        });
        return;
    };
    let w = &mut app.config.windows;
    let sel = w
        .image_index
        .map(|idx| {
            iso.editions
                .iter()
                .find(|e| e.index == idx)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("Edition Index {idx}"))
        })
        .unwrap_or_else(|| "Automatic".into());
    combo_row(
        ui,
        "Edition",
        "account_edition_combo",
        sel,
        None,
        None,
        |ui| {
            if ui
                .selectable_label(w.image_index.is_none(), "Automatic")
                .clicked()
            {
                w.clear_edition();
            }
            for ed in &iso.editions {
                let is_host = app
                    .host_edition_id
                    .as_deref()
                    .is_some_and(|h| !h.is_empty() && ed.edition_id.eq_ignore_ascii_case(h));
                let lbl = if is_host {
                    format!("{} (This PC)", ed.name)
                } else {
                    ed.name.clone()
                };
                if ui
                    .selectable_label(w.image_index == Some(ed.index), lbl)
                    .clicked()
                {
                    w.set_edition(ed.index, &ed.edition_id);
                }
            }
        },
    );
}

fn render_language_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let error = field_error(&app.config, "ui_language");
    let w = &mut app.config.windows;
    let langs = w.iso_languages.clone();
    if langs.is_empty() {
        ui.horizontal(|ui| {
            row_label(ui, "Language");
            ui.label(rt(language_display_name(&w.ui_language), 12.5, TEXT_MUTED));
        });
        return;
    }
    combo_row(
        ui,
        "Language",
        "account_ui_language_combo",
        language_display_name(&w.ui_language),
        None,
        error,
        |ui| {
            for lang in &langs {
                if ui
                    .selectable_label(
                        w.ui_language.eq_ignore_ascii_case(lang),
                        language_display_name(lang),
                    )
                    .clicked()
                {
                    w.ui_language = lang.clone();
                }
            }
        },
    );
}

fn render_keyboard_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let error = field_error(&app.config, "input_locale");
    let w = &mut app.config.windows;
    let cur = w.input_locale.clone();
    let lbl = keyboard_layout_label(&cur)
        .map(String::from)
        .unwrap_or_else(|| format!("Custom ({cur})"));
    combo_row(
        ui,
        "Keyboard",
        "account_keyboard_combo",
        lbl,
        Some(320.0),
        error,
        |ui| {
            for &(name, id) in KEYBOARD_LAYOUTS {
                if ui
                    .selectable_label(cur.eq_ignore_ascii_case(id), name)
                    .clicked()
                {
                    w.input_locale = id.into();
                }
            }
        },
    );
}

fn render_region_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let error = field_error(&app.config, "user_locale");
    let w = &mut app.config.windows;
    let cur = w.user_locale.clone();
    let lbl = REGION_FORMATS
        .iter()
        .find(|(_, t, _)| t.eq_ignore_ascii_case(&cur))
        .map(|(n, t, _)| format!("{n} · {t}"))
        .unwrap_or_else(|| format!("Custom · {cur}"));
    combo_row(
        ui,
        "Region",
        "account_region_combo",
        lbl,
        Some(320.0),
        error,
        |ui| {
            for &(name, tag, tz) in REGION_FORMATS {
                if ui
                    .selectable_label(cur.eq_ignore_ascii_case(tag), format!("{name} · {tag}"))
                    .clicked()
                {
                    (w.user_locale, w.timezone) = (tag.into(), tz.into());
                }
            }
        },
    );
}

/// Maps BCP-47 tags like `"de-DE"` to `"German (Germany) · de-DE"`; unknown tags are shown as-is.
fn language_display_name(tag: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("de-DE", "German (Germany)"),
        ("de-CH", "German (Switzerland)"),
        ("en-US", "English (United States)"),
        ("en-GB", "English (United Kingdom)"),
        ("fr-FR", "French (France)"),
        ("fr-CA", "French (Canada)"),
        ("it-IT", "Italian"),
        ("es-ES", "Spanish (Spain)"),
        ("es-MX", "Spanish (Mexico)"),
        ("pt-PT", "Portuguese (Portugal)"),
        ("pt-BR", "Portuguese (Brazil)"),
        ("nl-NL", "Dutch"),
        ("sv-SE", "Swedish"),
        ("da-DK", "Danish"),
        ("nb-NO", "Norwegian"),
        ("fi-FI", "Finnish"),
        ("pl-PL", "Polish"),
        ("cs-CZ", "Czech"),
        ("tr-TR", "Turkish"),
    ];
    NAMES
        .iter()
        .find(|(t, _)| t.eq_ignore_ascii_case(tag.trim()))
        .map(|(t, n)| format!("{n} · {t}"))
        .unwrap_or_else(|| tag.into())
}
