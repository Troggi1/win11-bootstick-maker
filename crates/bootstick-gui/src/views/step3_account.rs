//! Step 3 ("Account & Settings"): Local vs. Microsoft Account selection, computer name,
//! Windows Edition & Language card, and collapsible advanced OOBE/bypass options.

use crate::app::BootstickApp;
use crate::theme::{self, rtb, ACCENT_TEXT, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::{views, widgets};
use bootstick_core::model::windows::AccountMode;
use bootstick_core::system::wifi;
use eframe::egui::{self, RichText};

/// Renders the "Account & Settings" setup step.
pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Account & Settings",
        "How you sign in, and what your PC is called.",
    );

    theme::section_title(ui, "Account");
    let is_local = matches!(
        app.config.windows.account_mode,
        AccountMode::LocalAccount { .. }
    );
    ui.columns(2, |cols| {
        let (r_local, _) =
            widgets::selectable_card(&mut cols[0], "acc_local_card", is_local, 90.0, |ui| {
                ui.horizontal(|ui| {
                    ui.label(rtb("Local Account", 15.0, TEXT_PRIMARY));
                    ui.label(RichText::new("Recommended").small().strong().color(SUCCESS));
                });
                ui.add_space(2.0);
                theme::muted(
                    ui,
                    "No Microsoft account needed. Everything runs by itself.",
                );
            });
        if r_local.clicked() && !is_local {
            app.config.windows.account_mode = AccountMode::LocalAccount {
                username: "User".into(),
                display_name: "User".into(),
                password: String::new(),
                require_password_change_at_next_login: false,
            };
            // Setup cannot get past the network page offline -> skip it again for local accounts.
            app.config.windows.hide_wireless_setup = true;
        }
        let (r_msa, _) =
            widgets::selectable_card(&mut cols[1], "acc_msa_card", !is_local, 90.0, |ui| {
                ui.label(rtb("Microsoft Account", 15.0, TEXT_PRIMARY));
                ui.add_space(2.0);
                theme::muted(
                    ui,
                    "You sign in during setup. Your apps install right after.",
                );
            });
        if r_msa.clicked() && is_local {
            app.config.windows.account_mode = AccountMode::MicrosoftAccount;
            app.config.windows.hide_wireless_setup = false;
        }
    });

    ui.add_space(14.0);
    let user_error = views::field_error(&app.config, "username");
    let pc_error = views::field_error(&app.config, "computer_name");
    theme::card(ui, |ui| {
        ui.columns(2, |cols| {
            let fw = (cols[0].available_width() - 18.0).clamp(220.0, 360.0);
            match &mut app.config.windows.account_mode {
                AccountMode::LocalAccount {
                    username,
                    display_name,
                    password,
                    require_password_change_at_next_login: req_chg,
                } => {
                    cols[0].label(RichText::new("Username").size(13.0).strong());
                    cols[0].add_space(2.0);
                    if theme::validated_text_edit(
                        &mut cols[0],
                        theme::styled_text_edit(username, "e.g. Alex", fw),
                        user_error.as_deref(),
                    )
                    .changed()
                    {
                        *display_name = username.clone();
                    }
                    cols[0].add_space(10.0);
                    cols[0].label(RichText::new("Password (optional)").size(13.0).strong());
                    cols[0].add_space(2.0);
                    cols[0].horizontal(|ui| {
                        let hint = if *req_chg {
                            "you choose it later"
                        } else {
                            "empty = no password"
                        };
                        ui.add_enabled(
                            !*req_chg,
                            theme::styled_text_edit(password, hint, (fw - 72.0).max(150.0))
                                .password(!app.ui.show_password),
                        );
                        ui.add_enabled_ui(!*req_chg, |ui| {
                            theme::checkbox(ui, &mut app.ui.show_password, "Show");
                        });
                    });
                    cols[0].add_space(4.0);
                    if theme::checkbox(
                        &mut cols[0],
                        req_chg,
                        "Choose it when Windows starts instead",
                    )
                    .changed()
                        && *req_chg
                    {
                        password.clear();
                    }
                }
                AccountMode::MicrosoftAccount => {
                    cols[0].label(
                        RichText::new("Microsoft Account Sign-In")
                            .strong()
                            .color(ACCENT_TEXT),
                    );
                    cols[0].label(
                        RichText::new("You enter your email and password during setup.")
                            .color(TEXT_MUTED),
                    );
                }
            }
            cols[1].label(RichText::new("PC Name").size(13.0).strong());
            cols[1].add_space(2.0);
            theme::validated_text_edit(
                &mut cols[1],
                theme::styled_text_edit(&mut app.config.windows.computer_name, "e.g. MY-PC", fw),
                pc_error.as_deref(),
            );
        });
    });

    render_wifi_option(app, ui);

    ui.add_space(14.0);
    super::windows_settings::render_card(app, ui);
    ui.add_space(14.0);

    let timezone_error = views::field_error(&app.config, "timezone");
    if timezone_error.is_some() {
        // Never hide the box that needs fixing.
        app.ui.show_advanced_account = true;
    }
    theme::subtle_card(ui, |ui| {
        widgets::accordion_header(
            ui,
            "account_advanced_accordion",
            "More options",
            &mut app.ui.show_advanced_account,
        );
        if !app.ui.show_advanced_account {
            return;
        }
        let brings_wifi = app.config.brings_wifi() && matches!(app.ui.wifi_name, Some(Some(_)));
        let w = &mut app.config.windows;
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Time zone");
            theme::validated_text_edit(
                ui,
                egui::TextEdit::singleline(&mut w.timezone)
                    .margin(egui::Margin::symmetric(8.0, 5.0))
                    .desired_width(240.0),
                timezone_error.as_deref(),
            );
            if ui.small_button("Same as This PC").clicked() {
                let d = bootstick_core::system::detect_system_locale_defaults();
                (w.user_locale, w.input_locale, w.timezone) =
                    (d.user_locale, d.input_locale, d.timezone);
                if w.iso_languages.is_empty()
                    || w.iso_languages
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case(&d.ui_language))
                {
                    w.ui_language = d.ui_language;
                }
            }
        });
        theme::checkbox(
            ui,
            &mut w.skip_privacy_questions,
            "Skip the privacy questions",
        );
        if matches!(w.account_mode, AccountMode::LocalAccount { .. }) {
            theme::checkbox(
                ui,
                &mut w.hide_wireless_setup,
                "Skip the Wi-Fi page (recommended)",
            );
        }
        let has_password = matches!(&w.account_mode, AccountMode::LocalAccount { password, require_password_change_at_next_login: false, .. } if !password.is_empty());
        if has_password || brings_wifi {
            theme::checkbox(
                ui,
                &mut w.erase_usb_password_after_setup,
                "Erase passwords from the stick after setup",
            );
        }
        ui.add_space(6.0);
        ui.label(rtb("For older PCs: skip these checks", 13.0, TEXT_PRIMARY));
        ui.horizontal_wrapped(|ui| {
            theme::checkbox(ui, &mut w.bypass_tpm_check, "TPM 2.0");
            theme::checkbox(ui, &mut w.bypass_secure_boot_check, "Secure Boot");
            theme::checkbox(ui, &mut w.bypass_ram_check, "RAM");
            theme::checkbox(ui, &mut w.bypass_cpu_check, "CPU");
        });
    });
}

/// Offers to take this PC's Wi-Fi along. A Microsoft account needs Windows' own Wi-Fi page anyway.
fn render_wifi_option(app: &mut BootstickApp, ui: &mut egui::Ui) {
    if !matches!(
        app.config.windows.account_mode,
        AccountMode::LocalAccount { .. }
    ) {
        return;
    }
    let name = app
        .ui
        .wifi_name
        .get_or_insert_with(|| wifi::current_network(false).map(|n| n.name))
        .clone();
    let Some(name) = name else {
        return;
    };
    ui.add_space(14.0);
    theme::card(ui, |ui| {
        theme::checkbox(
            ui,
            &mut app.config.windows.bring_wifi,
            rtb(
                format!("Connect to my Wi-Fi by itself ({name})"),
                14.0,
                TEXT_PRIMARY,
            ),
        );
        ui.horizontal(|ui| {
            ui.add_space(26.0);
            theme::muted(
                ui,
                "Your apps then install without a click. The Wi-Fi password is saved on the stick, so keep it safe.",
            );
        });
    });
}
