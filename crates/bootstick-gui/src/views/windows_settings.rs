//! "Windows Edition & Language" card on the Account & Settings page: edition, display language,
//! keyboard layout, and region format/timezone in one aligned block.

use crate::app::BootstickApp;
use crate::theme::{self, rt, rtb, small, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use bootstick_core::model::{
    config::TargetScope,
    windows::{keyboard_layout_label, KEYBOARD_LAYOUTS},
};
use eframe::egui;

const LABEL_W: f32 = 170.0;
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
        ui.label(rtb("Windows Edition & Language", 15.5, TEXT_PRIMARY));
        ui.add_space(10.0);
        render_edition_row(app, ui);
        ui.add_space(8.0);
        render_language_row(app, ui);
        ui.add_space(8.0);
        render_keyboard_row(app, ui);
        ui.add_space(8.0);
        render_region_row(app, ui);
        ui.add_space(8.0);
        small(
            ui,
            if app.config.target_scope == TargetScope::ThisPc {
                "Pre-filled from this PC's settings."
            } else {
                "Pre-filled from this PC's settings — adjust them for the target PC if needed."
            },
            TEXT_MUTED,
        );
    });
}

fn row_label(ui: &mut egui::Ui, text: &str) {
    ui.add_sized(
        [LABEL_W, 26.0],
        egui::Label::new(rtb(text, 13.5, TEXT_PRIMARY)),
    );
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
    items: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        row_label(ui, label);
        let mut cb = egui::ComboBox::from_id_salt(id)
            .selected_text(sel)
            .width(320.0);
        if let Some(h) = max_h {
            cb = cb.height(h);
        }
        cb.show_ui(ui, items);
    });
}

fn render_edition_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let iso = app.media.iso_inspection.clone();
    let Some(iso) = iso.as_ref().filter(|i| !i.editions.is_empty()) else {
        ui.horizontal(|ui| {
            row_label(ui, "Windows 11 Edition");
            let msg = if app.media.iso_inspection.is_some() {
                "Could not list editions from this ISO (Windows Setup will use Automatic)."
            } else {
                "Select a Windows 11 ISO under USB & ISO first."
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
        .unwrap_or_else(|| "Automatic (BIOS license key / choose in Setup)".into());
    combo_row(
        ui,
        "Windows 11 Edition",
        "account_edition_combo",
        sel,
        None,
        |ui| {
            if ui
                .selectable_label(
                    w.image_index.is_none(),
                    "Automatic (BIOS license key / choose in Setup)",
                )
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
    let host_match = app
        .host_edition_id
        .as_deref()
        .zip(w.edition_id.as_deref())
        .is_some_and(|(h, s)| h.eq_ignore_ascii_case(s));
    let (msg, col) = if w.image_index.is_none() {
        ("Uses the PC's built-in license key automatically, or lets you pick the edition during Setup.", TEXT_MUTED)
    } else if host_match && app.config.target_scope == TargetScope::ThisPc {
        ("Matches this PC's edition — Setup selects it automatically and your license reactivates.", SUCCESS)
    } else {
        (
            "Setup installs this edition automatically (your own license activates Windows later).",
            SUCCESS,
        )
    };
    indented_hint(ui, msg, col);
}

fn render_language_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let w = &mut app.config.windows;
    let langs = w.iso_languages.clone();
    if langs.is_empty() {
        ui.horizontal(|ui| {
            row_label(ui, "Windows Language");
            let suffix = if app.media.iso_inspection.is_some() {
                "(ISO languages could not be detected)"
            } else {
                "(matched once an ISO is selected)"
            };
            ui.label(rt(
                format!("{} {suffix}", language_display_name(&w.ui_language)),
                12.5,
                TEXT_MUTED,
            ));
        });
        return;
    }
    combo_row(
        ui,
        "Windows Language",
        "account_ui_language_combo",
        language_display_name(&w.ui_language),
        None,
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
    if langs.len() == 1 {
        indented_hint(ui, "This ISO contains only this language. For another language, download the ISO in that language.", TEXT_MUTED);
    }
}

fn render_keyboard_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let w = &mut app.config.windows;
    let cur = w.input_locale.clone();
    let lbl = keyboard_layout_label(&cur)
        .map(String::from)
        .unwrap_or_else(|| format!("Custom ({cur})"));
    combo_row(
        ui,
        "Keyboard Layout",
        "account_keyboard_combo",
        lbl,
        Some(320.0),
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
    let w = &mut app.config.windows;
    let cur = w.user_locale.clone();
    let lbl = REGION_FORMATS
        .iter()
        .find(|(_, t, _)| t.eq_ignore_ascii_case(&cur))
        .map(|(n, t, _)| format!("{n} · {t}"))
        .unwrap_or_else(|| format!("Custom · {cur}"));
    combo_row(
        ui,
        "Region Format",
        "account_region_combo",
        lbl,
        Some(320.0),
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
    indented_hint(
        ui,
        &format!(
            "Date, number and currency format · Timezone: {} (changeable under Advanced Options)",
            w.timezone
        ),
        TEXT_MUTED,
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
