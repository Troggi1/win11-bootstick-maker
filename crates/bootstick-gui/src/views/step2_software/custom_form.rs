//! "Add Apps" panel supporting pasted `winget.run` commands/IDs, local `.exe`/`.msi` installers,
//! and direct HTTPS installer URLs with upfront URL and silent-argument validation.

use crate::app::{BootstickApp, CustomAppTab};
use crate::theme::{
    self, rgb, rt, rtb, small, ACCENT, CARD_BORDER, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets;
use bootstick_core::catalog::suggest_silent_args;
use bootstick_core::model::software::{
    friendly_name_from_winget_id, parse_winget_input, CustomSoftwareItem, CustomSoftwareSource,
};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::path::PathBuf;

const SILENT_SWITCH_MISSING: &str = "Enter a switch or allow the installer to be shown.";

/// Renders the "Add another app" form (when open) and the list of already added apps.
pub fn render_custom_software_panel(app: &mut BootstickApp, ui: &mut egui::Ui) {
    if app.ui.custom_form.open {
        theme::card(ui, |ui| render_form(app, ui));
    }
    if app.config.custom_software.is_empty() {
        return;
    }
    if app.ui.custom_form.open {
        ui.add_space(10.0);
    }
    let mut rm = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(rtb("Added by you", 13.0, TEXT_PRIMARY));
        for (i, c) in app.config.custom_software.iter().enumerate() {
            theme::box_frame(rgb(28, 42, 62), CARD_BORDER, 8.0, 10.0, 5.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&c.name).strong())
                        .on_hover_text(c.source_label());
                    if ui
                        .add(egui::Button::new("×").min_size(Vec2::splat(20.0)))
                        .on_hover_text("Remove")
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

fn render_form(app: &mut BootstickApp, ui: &mut egui::Ui) {
    use CustomAppTab::*;
    let f = &mut app.ui.custom_form;
    ui.horizontal(|ui| {
        theme::card_title(ui, "Add another app");
        theme::right_aligned(ui, |ui| {
            if ui
                .add(egui::Button::new(rt("×", 17.0, TEXT_PRIMARY)).min_size(Vec2::splat(28.0)))
                .on_hover_text("Close")
                .clicked()
            {
                f.open = false;
            }
        });
    });
    ui.add_space(8.0);
    let prev = f.tab;
    ui.columns(3, |cols| {
        for (col, (tab, title, desc)) in cols.iter_mut().zip([
            (Winget, "Find online", "Thousands of free apps"),
            (LocalFile, "File on this PC", "An .exe or .msi you have"),
            (DirectUrl, "Download link", "A link to an installer"),
        ]) {
            let (resp, _) = widgets::selectable_card(col, title, f.tab == tab, 62.0, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(rtb(title, 13.5, TEXT_PRIMARY));
                theme::muted(ui, desc);
            });
            if resp.clicked() {
                f.tab = tab;
            }
        }
    });
    if f.tab != prev {
        f.name.clear();
        f.silent_args.clear();
        f.local_path.clear();
        f.url.clear();
        f.interactive_fallback = true;
        f.error = None;
        f.success_msg = None;
    }
    ui.add_space(12.0);

    let width = ui.available_width().min(520.0);
    let url_error =
        f.tab == DirectUrl && f.error.is_some() && validate_https_url(f.url.trim()).is_err();
    let silent_error =
        f.tab != Winget && f.error.as_deref() == Some(SILENT_SWITCH_MISSING) && !url_error;
    let ready = match f.tab {
        Winget => {
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                step_label(ui, "1", "Find your app and copy its command");
                if widgets::secondary_button(ui, "Open winget.run", true).clicked() {
                    let _ = open::that("https://winget.run/");
                }
            });
            ui.add_space(4.0);
            step_label(ui, "2", "Paste it here");
            let no_match =
                !f.winget_input.trim().is_empty() && parse_winget_input(&f.winget_input).is_empty();
            theme::validated_text_edit(
                ui,
                theme::styled_text_edit(
                    &mut f.winget_input,
                    "winget install -e --id Valve.Steam",
                    width,
                ),
                no_match.then_some("This is not a winget command. Copy it from winget.run."),
            );
            let found: Vec<_> = parse_winget_input(&f.winget_input)
                .iter()
                .map(|id| friendly_name_from_winget_id(id))
                .collect();
            if !found.is_empty() {
                small(ui, format!("Found: {}", found.join(", ")), SUCCESS);
            }
            !found.is_empty()
        }
        LocalFile => {
            ui.horizontal(|ui| {
                if widgets::secondary_button(ui, "Choose File...", true).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Windows Installer", &["exe", "msi"])
                        .pick_file()
                    {
                        f.name = file_stem(&p.to_string_lossy());
                        f.silent_args = suggest_silent_args(&p);
                        f.local_path = p.to_string_lossy().into_owned();
                        f.error = None;
                        f.success_msg = None;
                    }
                }
                let file = PathBuf::from(&f.local_path);
                if let Some(n) = file.file_name() {
                    ui.label(rt(n.to_string_lossy(), 13.0, SUCCESS))
                        .on_hover_text(&f.local_path);
                }
            });
            !f.local_path.is_empty()
        }
        DirectUrl => {
            // Only after "Add", so the box is not red while the link is still being typed.
            let error = f.error.as_deref().filter(|_| url_error);
            if theme::validated_text_edit(
                ui,
                theme::styled_text_edit(&mut f.url, "https://example.com/setup.exe", width),
                error,
            )
            .changed()
            {
                f.error = None;
            }
            !f.url.trim().is_empty()
        }
    };
    if f.tab != Winget && ready {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(theme::styled_text_edit(&mut f.name, "Optional", 220.0));
        });
        egui::CollapsingHeader::new(rt("More options", 12.5, TEXT_MUTED))
            .id_salt("custom_app_more")
            .open(silent_error.then_some(true))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Silent install switch");
                    let edit = theme::styled_text_edit(&mut f.silent_args, "e.g. /S", 180.0);
                    let error = f.error.as_deref().filter(|_| silent_error);
                    if theme::validated_text_edit(ui, edit, error).changed() {
                        f.error = None;
                    }
                });
                if theme::checkbox(
                    ui,
                    &mut f.interactive_fallback,
                    "Show the installer if it can't run silently",
                )
                .changed()
                {
                    f.error = None;
                }
            });
    }
    if let Some(e) = f.error.as_ref().filter(|_| !url_error && !silent_error) {
        small(ui, e, DANGER);
    }
    if let Some(ref ok) = f.success_msg {
        small(ui, ok, SUCCESS);
    }
    ui.add_space(6.0);
    if widgets::primary_button(ui, "Add", ready).clicked() {
        add_custom_software(app);
    }
}

/// Small numbered circle followed by a short instruction.
fn step_label(ui: &mut egui::Ui, n: &str, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 10.0, ACCENT);
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            n,
            egui::FontId::proportional(12.0),
            Color32::WHITE,
        );
        ui.label(rt(text, 13.5, TEXT_PRIMARY));
    });
}

/// File name without folder and extension, used as the default app name.
fn file_stem(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn add_custom_software(app: &mut BootstickApp) {
    let f = &mut app.ui.custom_form;
    f.error = None;
    f.success_msg = None;

    if f.tab == CustomAppTab::Winget {
        let ids = parse_winget_input(&f.winget_input);
        if ids.is_empty() {
            f.error = Some("That is not a valid winget command.".into());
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
        f.success_msg = Some(match added + matched {
            0 => "Already on your list.".into(),
            1 => "App added.".into(),
            n => format!("{n} apps added."),
        });
        return;
    }

    let (source, is_msi) = match f.tab {
        CustomAppTab::Winget => unreachable!(),
        CustomAppTab::LocalFile => {
            let path = PathBuf::from(f.local_path.trim());
            if !path.is_file() {
                f.error = Some("This file no longer exists.".into());
                return;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let is_msi = ext.eq_ignore_ascii_case("msi");
            if !ext.eq_ignore_ascii_case("exe") && !is_msi {
                f.error = Some("Only .exe and .msi files work.".into());
                return;
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("installer.exe")
                .to_string();
            if app.config.custom_software.iter().any(|c| matches!(&c.source, CustomSoftwareSource::LocalInstaller { staged_filename, .. } if staged_filename.eq_ignore_ascii_case(&fname))) {
                f.error = Some(format!("'{fname}' is already on your list.")); return;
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
    let name = match f.name.trim() {
        "" => match &source {
            CustomSoftwareSource::LocalInstaller {
                staged_filename, ..
            } => file_stem(staged_filename),
            CustomSoftwareSource::DirectUrl { url, filename, .. } => {
                default_url_name(url, filename)
            }
            CustomSoftwareSource::WingetId { package_id } => package_id.clone(),
        },
        n => n.to_string(),
    };
    f.success_msg = Some(format!("{name} added."));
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
}

/// Ensures non-MSI installers have either explicit silent arguments or interactive fallback enabled,
/// matching the agent's unattended execution policy upfront before the user builds the stick.
fn validate_silent_args(
    is_msi: bool,
    silent_args: &str,
    interactive_fallback: bool,
) -> Result<(), &'static str> {
    if !is_msi && silent_args.trim().is_empty() && !interactive_fallback {
        return Err(SILENT_SWITCH_MISSING);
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
        return Err("The link must start with https://");
    };
    if url.chars().any(char::is_whitespace) {
        return Err("The link must not contain spaces.");
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || !host.contains('.') {
        return Err("This link is not complete.");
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

/// Default name for a download link: its file name, or the website if the link has no real one.
fn default_url_name(url: &str, filename: &str) -> String {
    let stem = file_stem(filename);
    if !stem.eq_ignore_ascii_case("setup") {
        return stem;
    }
    let host = strip_https(url)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        add_custom_software, default_url_name, filename_from_url, validate_https_url,
        validate_silent_args, BootstickApp, CustomAppTab,
    };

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
    fn names_unnamed_downloads_after_file_or_website() {
        for (url, name) in [
            ("https://example.com/dl/CoolApp.msi?x=1", "CoolApp"),
            ("https://www.example.com/setup.exe", "example.com"),
            ("https://example.com", "example.com"),
        ] {
            assert_eq!(default_url_name(url, &filename_from_url(url)), name);
        }
    }

    #[test]
    fn adds_catalog_apps_custom_apps_and_links() {
        let mut app = BootstickApp::new(None, false);
        app.config.selected_software_ids.clear();
        app.ui.custom_form.winget_input =
            "winget install -e --id Valve.Steam;winget install -e --id Foo.CoolApp".into();
        add_custom_software(&mut app);
        assert!(app.config.selected_software_ids.contains("steam"));
        assert_eq!(app.config.custom_software.len(), 1);

        app.ui.custom_form.tab = CustomAppTab::DirectUrl;
        app.ui.custom_form.url = "https://www.example.com/setup.exe".into();
        add_custom_software(&mut app);
        assert_eq!(app.ui.custom_form.error, None);
        assert_eq!(app.config.custom_software[1].name, "example.com");
        assert!(app.ui.custom_form.url.is_empty());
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
