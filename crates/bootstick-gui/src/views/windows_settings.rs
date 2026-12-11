//! "Windows Edition & Language" card on the Account & Settings page: edition, display language,
//! keyboard layout, and region format/timezone in one aligned block.

use eframe::egui;

use bootstick_core::model::config::TargetScope;
use bootstick_core::model::windows::{
    generic_key_for_edition_id, keyboard_layout_label, KEYBOARD_LAYOUTS,
};

use crate::app::BootstickApp;
use crate::theme::{self, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};

const LABEL_W: f32 = 170.0;
const COMBO_W: f32 = 320.0;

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

pub fn render_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            egui::RichText::new("Windows Edition & Language")
                .size(15.5)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(10.0);

        render_edition_row(app, ui);
        ui.add_space(8.0);
        render_language_row(app, ui);
        ui.add_space(8.0);
        render_keyboard_row(app, ui);
        ui.add_space(8.0);
        render_region_row(app, ui);

        ui.add_space(8.0);
        let hint = if app.config.target_scope == TargetScope::ThisPc {
            "Pre-filled from this PC's settings."
        } else {
            "Pre-filled from this PC's settings — adjust them for the target PC if needed."
        };
        ui.label(egui::RichText::new(hint).small().color(TEXT_MUTED));
    });
}

fn row_label(ui: &mut egui::Ui, text: &str) {
    ui.add_sized(
        [LABEL_W, 26.0],
        egui::Label::new(
            egui::RichText::new(text)
                .size(13.5)
                .strong()
                .color(TEXT_PRIMARY),
        ),
    );
}

fn render_edition_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let iso = app.media.iso_inspection.clone();
    let is_this_pc = app.config.target_scope == TargetScope::ThisPc;

    ui.horizontal(|ui| {
        row_label(ui, "Windows 11 Edition");
        let Some(iso) = iso.as_ref().filter(|i| !i.editions.is_empty()) else {
            ui.label(
                egui::RichText::new("Select a Windows 11 ISO under USB & ISO first.")
                    .size(12.5)
                    .color(TEXT_MUTED),
            );
            return;
        };

        let sel_text = match app.config.windows.image_index {
            None => "Automatic (BIOS license key / choose in Setup)".to_string(),
            Some(idx) => iso
                .editions
                .iter()
                .find(|e| e.index == idx)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("Edition Index {idx}")),
        };

        egui::ComboBox::from_id_salt("account_edition_combo")
            .selected_text(sel_text)
            .width(COMBO_W)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(
                        app.config.windows.image_index.is_none(),
                        "Automatic (BIOS license key / choose in Setup)",
                    )
                    .clicked()
                {
                    app.config.windows.image_index = None;
                    app.config.windows.edition_id = None;
                    app.config.windows.generic_product_key = None;
                }
                for ed in &iso.editions {
                    let is_host_match = app
                        .host_edition_id
                        .as_deref()
                        .is_some_and(|h| !h.is_empty() && ed.edition_id.eq_ignore_ascii_case(h));
                    let label = if is_host_match {
                        format!("{} (This PC)", ed.name)
                    } else {
                        ed.name.clone()
                    };
                    if ui
                        .selectable_label(app.config.windows.image_index == Some(ed.index), label)
                        .clicked()
                    {
                        app.config.windows.image_index = Some(ed.index);
                        app.config.windows.edition_id =
                            (!ed.edition_id.is_empty()).then(|| ed.edition_id.clone());
                        app.config.windows.generic_product_key =
                            generic_key_for_edition_id(&ed.edition_id).map(String::from);
                    }
                }
            });
    });

    if app.media.iso_inspection.is_none() {
        return;
    }
    let host_matches_selected = app
        .host_edition_id
        .as_deref()
        .zip(app.config.windows.edition_id.as_deref())
        .is_some_and(|(h, sel)| h.eq_ignore_ascii_case(sel));
    let (msg, color) = if app.config.windows.image_index.is_none() {
        (
            "Uses the PC's built-in license key automatically, or lets you pick the edition during Setup.",
            TEXT_MUTED,
        )
    } else if host_matches_selected && is_this_pc {
        (
            "Matches this PC's edition — Setup selects it automatically and your license reactivates.",
            SUCCESS,
        )
    } else {
        (
            "Setup installs this edition automatically (your own license activates Windows later).",
            SUCCESS,
        )
    };
    indented_hint(ui, msg, color);
}

fn render_language_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let langs = app.config.windows.iso_languages.clone();
    ui.horizontal(|ui| {
        row_label(ui, "Windows Language");
        if langs.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "{} (matched once an ISO is selected)",
                    language_display_name(&app.config.windows.ui_language)
                ))
                .size(12.5)
                .color(TEXT_MUTED),
            );
            return;
        }
        egui::ComboBox::from_id_salt("account_ui_language_combo")
            .selected_text(language_display_name(&app.config.windows.ui_language))
            .width(COMBO_W)
            .show_ui(ui, |ui| {
                for lang in &langs {
                    if ui
                        .selectable_label(
                            app.config.windows.ui_language.eq_ignore_ascii_case(lang),
                            language_display_name(lang),
                        )
                        .clicked()
                    {
                        app.config.windows.ui_language = lang.clone();
                    }
                }
            });
    });
    if langs.len() == 1 {
        indented_hint(
            ui,
            "This ISO contains only this language. For another language, download the ISO in that language.",
            TEXT_MUTED,
        );
    }
}

fn render_keyboard_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        row_label(ui, "Keyboard Layout");
        let current = app.config.windows.input_locale.clone();
        let current_label = keyboard_layout_label(&current)
            .map(String::from)
            .unwrap_or_else(|| format!("Custom ({current})"));
        egui::ComboBox::from_id_salt("account_keyboard_combo")
            .selected_text(current_label)
            .width(COMBO_W)
            .height(320.0)
            .show_ui(ui, |ui| {
                for (label, id) in KEYBOARD_LAYOUTS {
                    if ui
                        .selectable_label(current.eq_ignore_ascii_case(id), *label)
                        .clicked()
                    {
                        app.config.windows.input_locale = (*id).to_string();
                    }
                }
            });
    });
}

fn render_region_row(app: &mut BootstickApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        row_label(ui, "Region Format");
        let current = app.config.windows.user_locale.clone();
        let current_label = REGION_FORMATS
            .iter()
            .find(|(_, tag, _)| tag.eq_ignore_ascii_case(&current))
            .map(|(name, tag, _)| format!("{name} · {tag}"))
            .unwrap_or_else(|| format!("Custom · {current}"));
        egui::ComboBox::from_id_salt("account_region_combo")
            .selected_text(current_label)
            .width(COMBO_W)
            .height(320.0)
            .show_ui(ui, |ui| {
                for (name, tag, tz) in REGION_FORMATS {
                    if ui
                        .selectable_label(current.eq_ignore_ascii_case(tag), format!("{name} · {tag}"))
                        .clicked()
                    {
                        app.config.windows.user_locale = (*tag).to_string();
                        app.config.windows.timezone = (*tz).to_string();
                    }
                }
            });
    });
    indented_hint(
        ui,
        &format!(
            "Date, number and currency format · Timezone: {} (changeable under Advanced Options)",
            app.config.windows.timezone
        ),
        TEXT_MUTED,
    );
}

fn indented_hint(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
        ui.label(egui::RichText::new(text).small().color(color));
    });
}

/// `"de-DE"` → `"German (Germany) · de-DE"`; unknown tags are shown as-is.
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
        .map(|(t, name)| format!("{name} · {t}"))
        .unwrap_or_else(|| tag.to_string())
}
