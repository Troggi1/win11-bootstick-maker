use eframe::egui::{self, Color32, Rounding, Stroke, Vec2};

use bootstick_core::catalog::suggest_silent_args;
use bootstick_core::model::software::{
    friendly_name_from_winget_id, parse_winget_input, CustomSoftwareItem, CustomSoftwareSource,
};

use crate::app::{BootstickApp, CustomAppTab};
use crate::theme::{self, ACCENT_TEXT, CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::widgets;

pub fn render_custom_software_panel(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        if app.ui.custom_form.open {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Add Apps")
                        .strong()
                        .size(14.5)
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(12.0);
                ui.selectable_value(
                    &mut app.ui.custom_form.tab,
                    CustomAppTab::Winget,
                    "WinGet / winget.run",
                );
                ui.selectable_value(
                    &mut app.ui.custom_form.tab,
                    CustomAppTab::LocalFile,
                    "Local .exe / .msi File",
                );
                ui.selectable_value(
                    &mut app.ui.custom_form.tab,
                    CustomAppTab::DirectUrl,
                    "HTTPS Download URL",
                );
            });

            ui.add_space(8.0);

            match app.ui.custom_form.tab {
                CustomAppTab::Winget => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Find apps on winget.run, copy the generated command list, and paste it below:",
                            )
                            .color(TEXT_MUTED),
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Open winget.run")
                                        .color(ACCENT_TEXT)
                                        .strong(),
                                )
                                .fill(Color32::from_rgba_unmultiplied(59, 130, 246, 22))
                                .stroke(Stroke::new(1.0_f32, ACCENT_TEXT))
                                .rounding(Rounding::same(6.0)),
                            )
                            .clicked()
                        {
                            let _ = open::that("https://winget.run/");
                        }
                    });

                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut app.ui.custom_form.winget_input)
                            .hint_text(
                                "Paste winget.run command(s) or WinGet IDs here, e.g.:\nwinget install -e --id Discord.Discord;winget install -e --id Valve.Steam",
                            )
                            .desired_rows(3)
                            .desired_width(ui.available_width()),
                    );

                    let parsed = parse_winget_input(&app.ui.custom_form.winget_input);
                    if !parsed.is_empty() {
                        ui.add_space(4.0);
                        let preview = parsed
                            .iter()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let suffix = if parsed.len() > 6 {
                            format!(" (+{} more)", parsed.len() - 6)
                        } else {
                            String::new()
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "Detected {} app(s): {preview}{suffix}",
                                parsed.len()
                            ))
                            .small()
                            .color(SUCCESS),
                        );
                    }
                }
                CustomAppTab::LocalFile => {
                    egui::Grid::new("custom_sw_local_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.ui.custom_form.name)
                                    .hint_text("e.g. My App")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("File:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.ui.custom_form.local_path)
                                        .hint_text("Path to .exe or .msi")
                                        .desired_width(220.0),
                                );
                                if ui.button("Browse...").clicked() {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .add_filter("Windows Installer", &["exe", "msi"])
                                        .pick_file()
                                    {
                                        if app.ui.custom_form.name.trim().is_empty() {
                                            if let Some(stem) =
                                                path.file_stem().and_then(|s| s.to_str())
                                            {
                                                app.ui.custom_form.name = stem.to_string();
                                            }
                                        }
                                        app.ui.custom_form.silent_args = suggest_silent_args(&path);
                                        app.ui.custom_form.local_path =
                                            path.to_string_lossy().to_string();
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label("Silent Args:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.ui.custom_form.silent_args)
                                    .hint_text("optional, e.g. /S or /qn")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        });
                }
                CustomAppTab::DirectUrl => {
                    egui::Grid::new("custom_sw_url_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.ui.custom_form.name)
                                    .hint_text("e.g. My App")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("HTTPS URL:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.ui.custom_form.url)
                                    .hint_text("https://...")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("Silent Args:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.ui.custom_form.silent_args)
                                    .hint_text("optional, e.g. /S")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        });
                }
            }

            if app.ui.custom_form.tab != CustomAppTab::Winget {
                ui.add_space(4.0);
                ui.checkbox(
                    &mut app.ui.custom_form.interactive_fallback,
                    "Open installer visibly if silent installation fails",
                );
            }

            if let Some(ref err) = app.ui.custom_form.error {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(err).color(DANGER).small());
            }
            if let Some(ref ok) = app.ui.custom_form.success_msg {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(ok).color(SUCCESS).small());
            }

            ui.add_space(6.0);
            let add_btn_label = if app.ui.custom_form.tab == CustomAppTab::Winget {
                "Add App(s)"
            } else {
                "Add App"
            };
            if widgets::secondary_button(ui, add_btn_label, true).clicked() {
                add_custom_software(app);
            }
        }

        if !app.config.custom_software.is_empty() {
            if app.ui.custom_form.open {
                ui.add_space(8.0);
                ui.separator();
            }
            ui.label(egui::RichText::new("Custom Apps:").strong().color(SUCCESS));
            let mut remove_idx = None;
            ui.horizontal_wrapped(|ui| {
                for (idx, custom) in app.config.custom_software.iter().enumerate() {
                    egui::Frame::none()
                        .fill(Color32::from_rgb(28, 42, 62))
                        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&custom.name).strong());
                                ui.label(
                                    egui::RichText::new(format!("({})", custom.source_label()))
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                if ui
                                    .add(egui::Button::new("x").min_size(Vec2::new(20.0, 20.0)))
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                }
            });
            if let Some(idx) = remove_idx {
                app.config.custom_software.remove(idx);
            }
        }
    });
}

fn add_custom_software(app: &mut BootstickApp) {
    app.ui.custom_form.error = None;
    app.ui.custom_form.success_msg = None;

    if app.ui.custom_form.tab == CustomAppTab::Winget {
        let pkg_ids = parse_winget_input(&app.ui.custom_form.winget_input);
        if pkg_ids.is_empty() {
            app.ui.custom_form.error = Some(
                "Please paste at least one winget.run command or valid WinGet ID.".into(),
            );
            return;
        }

        let mut added_count = 0usize;
        let mut matched_catalog = 0usize;
        let base_ts = chrono::Utc::now().timestamp_millis();

        for (offset, pkg_id) in pkg_ids.into_iter().enumerate() {
            if let Some(cat_item) = app
                .catalogs
                .software
                .iter()
                .find(|s| s.winget_id.eq_ignore_ascii_case(&pkg_id))
            {
                if app
                    .config
                    .selected_software_ids
                    .insert(cat_item.id.clone())
                {
                    matched_catalog += 1;
                }
                continue;
            }

            let already_custom = app.config.custom_software.iter().any(|c| match &c.source {
                CustomSoftwareSource::WingetId { package_id } => {
                    package_id.eq_ignore_ascii_case(&pkg_id)
                }
                _ => false,
            });
            if already_custom {
                continue;
            }

            let name = friendly_name_from_winget_id(&pkg_id);
            app.config.custom_software.push(CustomSoftwareItem {
                id: format!("custom_{}_{}", base_ts, offset),
                name,
                source: CustomSoftwareSource::WingetId { package_id: pkg_id },
                silent_args: String::new(),
                interactive_fallback: false,
            });
            added_count += 1;
        }

        let total_new = added_count + matched_catalog;
        app.ui.custom_form.winget_input.clear();
        app.ui.custom_form.success_msg = Some(if total_new == 0 {
            "All pasted apps were already selected.".into()
        } else if matched_catalog > 0 && added_count > 0 {
            format!(
                "Added {added_count} custom app(s) and selected {matched_catalog} existing catalog app(s)."
            )
        } else if matched_catalog > 0 {
            format!("Selected {matched_catalog} app(s) from the catalog.")
        } else {
            format!("Added {added_count} custom WinGet app(s).")
        });
        return;
    }

    let name = app.ui.custom_form.name.trim().to_string();
    if name.is_empty() {
        app.ui.custom_form.error = Some("Please enter an app name.".into());
        return;
    }

    let id = format!("custom_{}", chrono::Utc::now().timestamp_millis());
    let source = match app.ui.custom_form.tab {
        CustomAppTab::Winget => unreachable!(),
        CustomAppTab::LocalFile => {
            let path = std::path::PathBuf::from(app.ui.custom_form.local_path.trim());
            if !path.is_file() {
                app.ui.custom_form.error = Some("The selected file does not exist.".into());
                return;
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("installer.exe")
                .to_string();
            CustomSoftwareSource::LocalInstaller {
                source_path: path,
                staged_filename: fname,
            }
        }
        CustomAppTab::DirectUrl => {
            let url = app.ui.custom_form.url.trim().to_string();
            if !url.starts_with("https://") {
                app.ui.custom_form.error =
                    Some("For security reasons, URLs must start with https://.".into());
                return;
            }
            let fname = filename_from_url(&url);
            CustomSoftwareSource::DirectUrl {
                url,
                filename: fname,
                sha256: None,
            }
        }
    };

    app.config.custom_software.push(CustomSoftwareItem {
        id,
        name,
        source,
        silent_args: app.ui.custom_form.silent_args.trim().to_string(),
        interactive_fallback: app.ui.custom_form.interactive_fallback,
    });
    app.ui.custom_form.name.clear();
    app.ui.custom_form.local_path.clear();
    app.ui.custom_form.url.clear();
    app.ui.custom_form.silent_args.clear();
    app.ui.custom_form.success_msg = Some("Custom app added.".into());
}

/// Extracts a clean installer filename from an HTTPS download URL, stripping query strings (`?...`)
/// and URL fragments (`#...`) first so links like `https://example.com/app.msi?token=123` keep
/// their `.msi` extension instead of falling back to `setup.exe`.
fn filename_from_url(url: &str) -> String {
    let path_part = url.split(['?', '#']).next().unwrap_or("");
    path_part
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && s.contains('.'))
        .unwrap_or("setup.exe")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::filename_from_url;

    #[test]
    fn extracts_msi_and_exe_filenames_with_query_strings() {
        assert_eq!(
            filename_from_url("https://example.com/dl/app.msi?token=abc&sig=1"),
            "app.msi"
        );
        assert_eq!(
            filename_from_url("https://example.com/setup.exe#latest"),
            "setup.exe"
        );
        assert_eq!(
            filename_from_url("https://example.com/download?id=42"),
            "setup.exe"
        );
    }
}
