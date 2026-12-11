use eframe::egui::{self, Color32};

use bootstick_core::model::os::ValidationSeverity;
use bootstick_core::model::windows::{AccountMode, LOCALE_PRESETS};

use crate::app::BootstickApp;
use crate::theme::{self, ACCENT_TEXT, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    theme::page_header(
        ui,
        "Account & Region",
        "Choose how you sign in to Windows 11, name your PC, and configure keyboard, region, and timezone.",
    );

    ui.label(
        egui::RichText::new("Sign-In Account")
            .size(14.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let is_local = matches!(app.config.windows.account_mode, AccountMode::LocalAccount { .. });
    ui.columns(2, |cols| {
        let (r_local, _) = widgets::selectable_card(
            &mut cols[0],
            "acc_local_card",
            is_local,
            90.0,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Local Account (No Microsoft Account)")
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        egui::RichText::new("Recommended")
                            .small()
                            .strong()
                            .color(SUCCESS),
                    );
                });
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(
                        "Automatically creates a local Administrator account with no cloud login required. Everything sets up hands-free.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_local.clicked() && !is_local {
            app.config.windows.account_mode = AccountMode::LocalAccount {
                username: "User".into(),
                display_name: "User".into(),
                password: String::new(),
                require_password_change_at_next_login: false,
            };
            // Setup cannot get past the network page offline -> skip it again for local accounts
            app.config.windows.hide_wireless_setup = true;
        }

        let (r_msa, _) = widgets::selectable_card(
            &mut cols[1],
            "acc_msa_card",
            !is_local,
            90.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Microsoft Account")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(
                        "Sign in with your Microsoft account as usual during Windows Setup. Automated app installation starts right after login.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            },
        );
        if r_msa.clicked() && is_local {
            app.config.windows.account_mode = AccountMode::MicrosoftAccount;
            app.config.windows.hide_wireless_setup = false;
        }
    });

    ui.add_space(14.0);

    // Essential fields in one clean card with consistent 2x2 alignment & comfortable input heights
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            egui::RichText::new("Basic Settings for Your New PC")
                .size(15.5)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(10.0);

        ui.columns(2, |cols| {
            let field_w = (cols[0].available_width() - 18.0).clamp(220.0, 360.0);

            // Left column: Account details
            match &mut app.config.windows.account_mode {
                AccountMode::LocalAccount {
                    username,
                    display_name,
                    password,
                    require_password_change_at_next_login,
                } => {
                    cols[0].label(egui::RichText::new("Username").size(13.0).strong());
                    cols[0].add_space(2.0);
                    if cols[0]
                        .add(
                            egui::TextEdit::singleline(username)
                                .hint_text(
                                    egui::RichText::new("e.g. Alex").italics().color(TEXT_MUTED),
                                )
                                .margin(egui::Margin::symmetric(10.0, 7.0))
                                .desired_width(field_w),
                        )
                        .changed()
                    {
                        *display_name = username.clone();
                    }

                    cols[0].add_space(10.0);
                    cols[0].label(egui::RichText::new("Password (optional)").size(13.0).strong());
                    cols[0].add_space(2.0);
                    cols[0].horizontal(|ui| {
                        let pw_hint = if *require_password_change_at_next_login {
                            "will be chosen at next sign-in"
                        } else {
                            "leave empty = no password"
                        };
                        ui.add_enabled(
                            !*require_password_change_at_next_login,
                            egui::TextEdit::singleline(password)
                                .password(!app.ui.show_password)
                                .hint_text(egui::RichText::new(pw_hint).italics().color(TEXT_MUTED))
                                .margin(egui::Margin::symmetric(10.0, 7.0))
                                .desired_width((field_w - 72.0).max(150.0)),
                        );
                        ui.add_enabled(
                            !*require_password_change_at_next_login,
                            egui::Checkbox::new(&mut app.ui.show_password, "Show"),
                        );
                    });
                    cols[0].add_space(4.0);
                    if cols[0]
                        .checkbox(
                            require_password_change_at_next_login,
                            "Set password at next Windows sign-in instead (no password stored on USB)",
                        )
                        .changed()
                        && *require_password_change_at_next_login
                    {
                        password.clear();
                    }
                }
                AccountMode::MicrosoftAccount => {
                    cols[0].label(
                        egui::RichText::new("Microsoft Account Sign-In")
                            .strong()
                            .color(ACCENT_TEXT),
                    );
                    cols[0].label(
                        egui::RichText::new(
                            "You will enter your email, password, and PIN securely during Windows Setup.",
                        )
                        .color(TEXT_MUTED),
                    );
                }
            }

            // Right column: PC name + Language
            cols[1].label(egui::RichText::new("PC Name").size(13.0).strong());
            cols[1].add_space(2.0);
            cols[1].add(
                egui::TextEdit::singleline(&mut app.config.windows.computer_name)
                    .hint_text(egui::RichText::new("e.g. MY-PC").italics().color(TEXT_MUTED))
                    .margin(egui::Margin::symmetric(10.0, 7.0))
                    .desired_width(field_w),
            );

            cols[1].add_space(10.0);
            cols[1].label(
                egui::RichText::new("Region, Keyboard & Timezone")
                    .size(13.0)
                    .strong(),
            );
            cols[1].add_space(2.0);
            let matched_preset = LOCALE_PRESETS.iter().find(|p| {
                p.user_locale.eq_ignore_ascii_case(&app.config.windows.user_locale)
                    && p.input_locale.eq_ignore_ascii_case(&app.config.windows.input_locale)
            });
            let current_label = matched_preset
                .map(|p| p.label.to_string())
                .unwrap_or_else(|| {
                    format!(
                        "Current PC / Custom ({}, {})",
                        app.config.windows.user_locale, app.config.windows.input_locale
                    )
                });

            egui::ComboBox::from_id_salt("simple_locale_combo")
                .selected_text(&current_label)
                .width(field_w)
                .height(300.0)
                .show_ui(&mut cols[1], |ui| {
                    for preset in LOCALE_PRESETS {
                        if ui
                            .selectable_label(
                                matched_preset.is_some_and(|m| m.label == preset.label),
                                preset.label,
                            )
                            .clicked()
                        {
                            // Keep UI language compatible with the selected ISO; Region & Keyboard stay freely selectable.
                            if app.config.windows.iso_languages.is_empty()
                                || app
                                    .config
                                    .windows
                                    .iso_languages
                                    .iter()
                                    .any(|l| l.eq_ignore_ascii_case(preset.ui_language))
                            {
                                app.config.windows.ui_language = preset.ui_language.into();
                            }
                            app.config.windows.user_locale = preset.user_locale.into();
                            app.config.windows.input_locale = preset.input_locale.into();
                            app.config.windows.timezone = preset.timezone.into();
                        }
                    }
                });

            // Display language (automatically matched to the selected Windows ISO)
            cols[1].add_space(6.0);
            if app.config.windows.iso_languages.len() > 1 {
                cols[1].horizontal(|ui| {
                    ui.label(egui::RichText::new("ISO Display Language:").small().strong());
                    egui::ComboBox::from_id_salt("iso_ui_lang_combo")
                        .selected_text(&app.config.windows.ui_language)
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            let langs = app.config.windows.iso_languages.clone();
                            for lang in langs {
                                if ui
                                    .selectable_label(
                                        app.config.windows.ui_language.eq_ignore_ascii_case(&lang),
                                        &lang,
                                    )
                                    .clicked()
                                {
                                    app.config.windows.ui_language = lang;
                                }
                            }
                        });
                });
            } else if let Some(iso_lang) = app.config.windows.iso_languages.first() {
                let ui_lang = app.config.windows.ui_language.clone();
                if ui_lang.eq_ignore_ascii_case(iso_lang) {
                    cols[1].label(
                        egui::RichText::new(format!(
                            "Windows display language: {ui_lang} (matched to ISO)"
                        ))
                        .small()
                        .color(SUCCESS),
                    );
                } else {
                    cols[1].horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "Display language '{ui_lang}' does not match ISO ({iso_lang})"
                            ))
                            .small()
                            .color(WARNING),
                        );
                        if ui.small_button(format!("Use {iso_lang}")).clicked() {
                            app.config.windows.ui_language = iso_lang.clone();
                        }
                    });
                }
            } else {
                cols[1].label(
                    egui::RichText::new(format!(
                        "Display language: {} (auto-matched once ISO is selected)",
                        app.config.windows.ui_language
                    ))
                    .small()
                    .color(TEXT_MUTED),
                );
            }
        });
    });

    // Live Validation Errors (only errors, keep warnings clean)
    let errors: Vec<_> = app
        .config
        .validate()
        .into_iter()
        .filter(|i| i.severity == ValidationSeverity::Error)
        .collect();
    if !errors.is_empty() {
        ui.add_space(10.0);
        theme::banner_frame(Color32::from_rgb(56, 22, 26), DANGER).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for err in errors {
                ui.label(egui::RichText::new(err.message).color(DANGER));
            }
        });
    }

    ui.add_space(12.0);

    // Collapsible Advanced Settings
    theme::subtle_card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        widgets::accordion_header(
            ui,
            "account_advanced_accordion",
            "Advanced Options (Hardware Bypass, Timezone, OOBE)",
            &mut app.ui.show_advanced_account,
        );

        if app.ui.show_advanced_account {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label("Timezone:");
                ui.add(
                    egui::TextEdit::singleline(&mut app.config.windows.timezone)
                        .margin(egui::Margin::symmetric(8.0, 5.0))
                        .desired_width(240.0),
                );
                if ui.small_button("Use This PC's Defaults").clicked() {
                    let defaults = bootstick_core::system::detect_system_locale_defaults();
                    app.config.windows.user_locale = defaults.user_locale;
                    app.config.windows.input_locale = defaults.input_locale;
                    app.config.windows.timezone = defaults.timezone;
                    if app.config.windows.iso_languages.is_empty()
                        || app
                            .config
                            .windows
                            .iso_languages
                            .iter()
                            .any(|l| l.eq_ignore_ascii_case(&defaults.ui_language))
                    {
                        app.config.windows.ui_language = defaults.ui_language;
                    }
                }
            });

            ui.checkbox(
                &mut app.config.windows.skip_privacy_questions,
                "Skip privacy questions during first startup (OOBE)",
            );
            if matches!(app.config.windows.account_mode, AccountMode::LocalAccount { .. }) {
                ui.checkbox(
                    &mut app.config.windows.hide_wireless_setup,
                    "Skip network/Wi-Fi page during Setup (recommended: Setup cannot continue offline otherwise)",
                );
            }
            let stores_password = matches!(
                &app.config.windows.account_mode,
                AccountMode::LocalAccount {
                    password,
                    require_password_change_at_next_login: false,
                    ..
                } if !password.is_empty()
            );
            if stores_password {
                ui.checkbox(
                    &mut app.config.windows.erase_usb_password_after_setup,
                    "Erase the password from the USB drive after setup (the stick can then no longer set this password)",
                );
            }

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Windows 11 Hardware Bypasses")
                    .size(13.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut app.config.windows.bypass_tpm_check, "Bypass TPM 2.0");
                ui.checkbox(
                    &mut app.config.windows.bypass_secure_boot_check,
                    "Bypass Secure Boot",
                );
                ui.checkbox(&mut app.config.windows.bypass_ram_check, "Bypass RAM");
                ui.checkbox(&mut app.config.windows.bypass_cpu_check, "Bypass CPU");
            });
        }
    });
}
