//! "Add Apps" panel supporting pasted `winget.run` commands/IDs, local `.exe`/`.msi` installers,
//! and direct HTTPS installer URLs with upfront URL and silent-argument validation.

use crate::app::{BootstickApp, CustomAppTab};
use crate::theme::{
    self, rgb, rnd, rtb, small, stroke, ACCENT_TEXT, CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED,
    TEXT_PRIMARY,
};
use crate::widgets;
use bootstick_core::catalog::suggest_silent_args;
use bootstick_core::model::software::{
    friendly_name_from_winget_id, parse_winget_input, CustomSoftwareItem, CustomSoftwareSource,
};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::path::PathBuf;

/// Renders the collapsible "Add Apps" form and the chip list of already-added custom apps.
pub fn render_custom_software_panel(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use CustomAppTab::*;
    theme::card(ui, |ui| {
        if app.ui.custom_form.open {
            let f = &mut app.ui.custom_form;
            let prev = f.tab;
            ui.horizontal(|ui| {
                ui.label(rtb("Add Apps", 14.5, TEXT_PRIMARY));
                ui.add_space(12.0);
                for (tab, lbl) in [
                    (Winget, "WinGet / winget.run"),
                    (LocalFile, "Local .exe / .msi File"),
                    (DirectUrl, "HTTPS Download URL"),
                ] {
                    ui.selectable_value(&mut f.tab, tab, lbl);
                }
            });
            if f.tab != prev {
                f.error = None;
                f.success_msg = None;
            }
            ui.add_space(8.0);

            match f.tab {
                Winget => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Find apps on winget.run, copy the generated command list, and paste it below:").color(TEXT_MUTED));
                        let btn = egui::Button::new(RichText::new("Open winget.run").color(ACCENT_TEXT).strong())
                            .fill(Color32::from_rgba_unmultiplied(59, 130, 246, 22))
                            .stroke(stroke(1.0, ACCENT_TEXT)).rounding(rnd(6.0));
                        if ui.add(btn).clicked() { let _ = open::that("https://winget.run/"); }
                    });
                    ui.add_space(6.0);
                    ui.add(egui::TextEdit::multiline(&mut f.winget_input)
                        .hint_text("Paste winget.run command(s) or WinGet IDs here, e.g.:\nwinget install -e --id Discord.Discord;winget install -e --id Valve.Steam")
                        .desired_rows(3).desired_width(ui.available_width()));
                    let parsed = parse_winget_input(&f.winget_input);
                    if !parsed.is_empty() {
                        ui.add_space(4.0);
                        let preview = parsed
                            .iter()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let extra = if parsed.len() > 6 {
                            format!(" (+{} more)", parsed.len() - 6)
                        } else {
                            String::new()
                        };
                        small(
                            ui,
                            format!("Detected {} app(s): {preview}{extra}", parsed.len()),
                            SUCCESS,
                        );
                    }
                }
                LocalFile | DirectUrl => {
                    let is_local = f.tab == LocalFile;
                    egui::Grid::new(if is_local {
                        "custom_sw_local_grid"
                    } else {
                        "custom_sw_url_grid"
                    })
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Name:");
                        ui.add(
                            egui::TextEdit::singleline(&mut f.name)
                                .hint_text("e.g. My App")
                                .desired_width(290.0),
                        );
                        ui.end_row();
                        if is_local {
                            ui.label("File:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut f.local_path)
                                        .hint_text("Path to .exe or .msi")
                                        .desired_width(220.0),
                                );
                                if ui.button("Browse...").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("Windows Installer", &["exe", "msi"])
                                        .pick_file()
                                    {
                                        if f.name.trim().is_empty() {
                                            if let Some(s) = p.file_stem().and_then(|s| s.to_str())
                                            {
                                                f.name = s.into();
                                            }
                                        }
                                        f.silent_args = suggest_silent_args(&p);
                                        f.local_path = p.to_string_lossy().into_owned();
                                    }
                                }
                            });
                        } else {
                            ui.label("HTTPS URL:");
                            ui.add(
                                egui::TextEdit::singleline(&mut f.url)
                                    .hint_text("https://...")
                                    .desired_width(290.0),
                            );
                        }
                        ui.end_row();
                        ui.label("Silent Args:");
                        ui.add(
                            egui::TextEdit::singleline(&mut f.silent_args)
                                .hint_text("optional, e.g. /S or /qn")
                                .desired_width(290.0),
                        );
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut f.interactive_fallback,
                        "Open installer visibly if silent installation fails",
                    );
                }
            }
            if let Some(ref e) = f.error {
                ui.add_space(4.0);
                small(ui, e, DANGER);
            }
            if let Some(ref ok) = f.success_msg {
                ui.add_space(4.0);
                small(ui, ok, SUCCESS);
            }
            ui.add_space(6.0);
            let add_clicked = widgets::secondary_button(
                ui,
                if f.tab == Winget {
                    "Add App(s)"
                } else {
                    "Add App"
                },
                true,
            )
            .clicked();
            if add_clicked {
                add_custom_software(app);
            }
        }

        if !app.config.custom_software.is_empty() {
            if app.ui.custom_form.open {
                ui.add_space(8.0);
                ui.separator();
            }
            ui.label(RichText::new("Custom Apps:").strong().color(SUCCESS));
            let mut rm = None;
            ui.horizontal_wrapped(|ui| {
                for (i, c) in app.config.custom_software.iter().enumerate() {
                    theme::box_frame(rgb(28, 42, 62), CARD_BORDER, 8.0, 10.0, 5.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&c.name).strong());
                            small(ui, format!("({})", c.source_label()), TEXT_MUTED);
                            if ui
                                .add(egui::Button::new("x").min_size(Vec2::splat(20.0)))
                                .clicked()
                            {
                                rm = Some(i);
                            }
                        });
                    });
                }
            });
            if let Some(i) = rm {
                app.config.custom_software.remove(i);
            }
        }
    });
}

fn add_custom_software(app: &mut BootstickApp) {
    let f = &mut app.ui.custom_form;
    f.error = None;
    f.success_msg = None;

    if f.tab == CustomAppTab::Winget {
        let ids = parse_winget_input(&f.winget_input);
        if ids.is_empty() {
            f.error =
                Some("Please paste at least one winget.run command or valid WinGet ID.".into());
            return;
        }
        let (mut added, mut matched, ts) = (0usize, 0usize, chrono::Utc::now().timestamp_millis());
        for (i, pkg_id) in ids.into_iter().enumerate() {
            if let Some(cat) = app
                .catalogs
                .software
                .iter()
                .find(|s| s.winget_id.eq_ignore_ascii_case(&pkg_id))
            {
                if app.config.selected_software_ids.insert(cat.id.clone()) {
                    matched += 1;
                }
                continue;
            }
            if app.config.custom_software.iter().any(|c| matches!(&c.source, CustomSoftwareSource::WingetId { package_id } if package_id.eq_ignore_ascii_case(&pkg_id))) {
                continue;
            }
            app.config.custom_software.push(CustomSoftwareItem {
                id: format!("custom_{ts}_{i}"),
                name: friendly_name_from_winget_id(&pkg_id),
                source: CustomSoftwareSource::WingetId { package_id: pkg_id },
                silent_args: String::new(),
                interactive_fallback: false,
            });
            added += 1;
        }
        f.winget_input.clear();
        f.success_msg = Some(match (added, matched) {
            (0, 0) => "All pasted apps were already selected.".into(),
            (a, 0) => format!("Added {a} custom WinGet app(s)."),
            (0, m) => format!("Selected {m} app(s) from the catalog."),
            (a, m) => format!("Added {a} custom app(s) and selected {m} existing catalog app(s)."),
        });
        return;
    }

    let name = f.name.trim().to_string();
    if name.is_empty() {
        f.error = Some("Please enter an app name.".into());
        return;
    }
    let (source, is_msi) = match f.tab {
        CustomAppTab::Winget => unreachable!(),
        CustomAppTab::LocalFile => {
            let path = PathBuf::from(f.local_path.trim());
            if !path.is_file() {
                f.error = Some("The selected file does not exist.".into());
                return;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let is_msi = ext.eq_ignore_ascii_case("msi");
            if !ext.eq_ignore_ascii_case("exe") && !is_msi {
                f.error = Some("Only .exe and .msi installer files are supported.".into());
                return;
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("installer.exe")
                .to_string();
            if app.config.custom_software.iter().any(|c| matches!(&c.source, CustomSoftwareSource::LocalInstaller { staged_filename, .. } if staged_filename.eq_ignore_ascii_case(&fname))) {
                f.error = Some(format!("A local installer named '{fname}' is already added.")); return;
            }
            (
                CustomSoftwareSource::LocalInstaller {
                    source_path: path,
                    staged_filename: fname,
                },
                is_msi,
            )
        }
        CustomAppTab::DirectUrl => {
            let url = f.url.trim().to_string();
            if let Err(msg) = validate_https_url(&url) {
                f.error = Some(msg.into());
                return;
            }
            let filename = filename_from_url(&url);
            let is_msi = filename.to_ascii_lowercase().ends_with(".msi");
            (
                CustomSoftwareSource::DirectUrl {
                    url,
                    filename,
                    sha256: None,
                },
                is_msi,
            )
        }
    };
    if let Err(msg) = validate_silent_args(is_msi, &f.silent_args, f.interactive_fallback) {
        f.error = Some(msg.into());
        return;
    }
    app.config.custom_software.push(CustomSoftwareItem {
        id: format!("custom_{}", chrono::Utc::now().timestamp_millis()),
        name,
        source,
        silent_args: f.silent_args.trim().into(),
        interactive_fallback: f.interactive_fallback,
    });
    f.name.clear();
    f.local_path.clear();
    f.url.clear();
    f.silent_args.clear();
    f.success_msg = Some("Custom app added.".into());
}

/// Ensures non-MSI installers have either explicit silent arguments or interactive fallback enabled,
/// matching the agent's unattended execution policy upfront before the user builds the stick.
fn validate_silent_args(
    is_msi: bool,
    silent_args: &str,
    interactive_fallback: bool,
) -> Result<(), &'static str> {
    if !is_msi && silent_args.trim().is_empty() && !interactive_fallback {
        return Err("Enter silent arguments (e.g. /S) or enable 'Open installer visibly if silent installation fails'.");
    }
    Ok(())
}

/// Strips a case-insensitive `https://` prefix using byte indexing so non-ASCII URLs never panic.
fn strip_https(url: &str) -> Option<&str> {
    url.as_bytes()
        .get(..8)
        .filter(|b| b.eq_ignore_ascii_case(b"https://"))
        .map(|_| &url[8..])
}

/// Validates that a direct download URL uses `https://`, contains no whitespace, and has a host.
fn validate_https_url(url: &str) -> Result<(), &'static str> {
    let Some(rest) = strip_https(url) else {
        return Err("For security reasons, URLs must start with https://.");
    };
    if url.chars().any(char::is_whitespace) {
        return Err("URL must not contain spaces.");
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || !host.contains('.') {
        return Err("Please enter a complete https:// URL with a valid host.");
    }
    Ok(())
}

/// Extracts a clean installer filename from an HTTPS download URL, stripping scheme, host,
/// query strings (`?...`), and fragments (`#...`) so links like `https://example.com/app.msi?token=123`
/// keep their `.msi` extension and bare hosts like `https://example.com` fall back to `setup.exe`.
fn filename_from_url(url: &str) -> String {
    let rest = strip_https(url).unwrap_or(url);
    let path = rest
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .split_once('/')
        .map_or("", |(_, p)| p);
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && s.contains('.'))
        .unwrap_or("setup.exe")
        .into()
}

#[cfg(test)]
mod tests {
    use super::{filename_from_url, validate_https_url, validate_silent_args};

    #[test]
    fn extracts_msi_and_exe_filenames_without_mistaking_host() {
        assert_eq!(
            filename_from_url("https://example.com/dl/app.msi?token=abc&sig=1"),
            "app.msi"
        );
        assert_eq!(
            filename_from_url("HTTPS://example.com/setup.exe#latest"),
            "setup.exe"
        );
        assert_eq!(
            filename_from_url("https://example.com/download?id=42"),
            "setup.exe"
        );
        assert_eq!(filename_from_url("https://example.com"), "setup.exe");
        assert_eq!(filename_from_url("www.schön.ch/app.exe"), "app.exe");
    }

    #[test]
    fn validates_https_urls_safely_including_utf8() {
        assert!(validate_https_url("https://example.com/app.exe").is_ok());
        assert!(validate_https_url("HTTPS://cdn.example.org/setup.msi").is_ok());
        assert!(validate_https_url("https://schön.ch/app.exe").is_ok());
        for bad in [
            "http://example.com/app.exe",
            "https://",
            "https://example.com/my app.exe",
            "www.schön.ch/app.exe",
        ] {
            assert!(validate_https_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn requires_silent_args_or_interactive_fallback_for_exe_installers() {
        assert!(validate_silent_args(false, "", false).is_err());
        assert!(validate_silent_args(false, "", true).is_ok());
        assert!(validate_silent_args(false, "/S", false).is_ok());
        assert!(validate_silent_args(true, "", false).is_ok());
    }
}
