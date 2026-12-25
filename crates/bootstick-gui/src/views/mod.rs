//! Wizard step views and shared UI validation/selection helpers.

pub mod step1_start;
pub mod step2_pc_drives;
pub mod step2_software;
pub mod step3_account;
pub mod step4_tuning;
pub mod step5_create;
pub mod windows_settings;

use crate::theme::{self, Tone, DANGER};
use bootstick_core::model::{config::SetupConfig, os::ValidationSeverity};
use eframe::egui;
use std::collections::BTreeSet;

/// Validates `config`, renders a danger banner listing any error-level issues, and returns
/// `true` when there are no blocking errors.
pub fn render_validation_errors(ui: &mut egui::Ui, config: &SetupConfig) -> bool {
    let errors: Vec<_> = config
        .validate()
        .into_iter()
        .filter(|i| i.severity == ValidationSeverity::Error)
        .collect();
    if errors.is_empty() {
        return true;
    }
    theme::banner(ui, Tone::Danger, |ui| {
        for err in &errors {
            ui.label(egui::RichText::new(format!("! {}", err.message)).color(DANGER));
        }
    });
    false
}

/// Whether `config` has no blocking errors.
pub fn is_valid(config: &SetupConfig) -> bool {
    (config.validate().iter()).all(|i| i.severity != ValidationSeverity::Error)
}

/// Returns the error message for one `field` of `config`, to be shown right at its input box.
pub fn field_error(config: &SetupConfig, field: &str) -> Option<String> {
    config
        .validate()
        .into_iter()
        .find(|i| i.severity == ValidationSeverity::Error && i.field == field)
        .map(|i| i.message)
}

/// Inserts or removes `id` in `set` according to `enabled`.
pub fn toggle_id(set: &mut BTreeSet<String>, id: &str, enabled: bool) {
    if enabled {
        set.insert(id.into());
    } else {
        set.remove(id);
    }
}
