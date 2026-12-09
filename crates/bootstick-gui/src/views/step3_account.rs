use eframe::egui::{self, Color32};

use bootstick_core::model::config::DiskGuideAction;
use bootstick_core::model::os::{TargetOs, ValidationSeverity};
use bootstick_core::model::windows::{
    generic_key_for_edition_id, AccountMode, LOCALE_PRESETS,
};

use crate::app::BootstickApp;
use crate::theme::{self, CYAN, DANGER, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARNING};
use crate::widgets;

pub fn render(app: &mut BootstickApp, ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("How do you want to sign in to Windows?")
            .size(18.0)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(6.0);

    let is_local = matches!(app.config.windows.account_mode, AccountMode::LocalAccount { .. });
    ui.columns(2, |cols| {
        let (r_local, _) = widgets::selectable_glow_card(
            &mut cols[0],
            "acc_local_card",
            is_local,
            96.0,
            true,
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Local Account (No Microsoft Account)")
                            .size(16.0)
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
                    .size(12.5)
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
        }

        let (r_msa, _) = widgets::selectable_glow_card(
            &mut cols[1],
            "acc_msa_card",
            !is_local,
            96.0,
            true,
            |ui| {
                ui.label(
                    egui::RichText::new("Microsoft Account")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(
                        "Sign in with your Microsoft account as usual during Windows Setup. Automated app installation starts right after login.",
                    )
                    .size(12.5)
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
                                .hint_text("e.g. Alex")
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
                        ui.add_enabled(
                            !*require_password_change_at_next_login,
                            egui::TextEdit::singleline(password)
                                .password(!app.ui.show_password)
                                .hint_text(if *require_password_change_at_next_login {
                                    "will be chosen at next sign-in"
                                } else {
                                    "leave empty = no password"
                                })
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
                            .color(CYAN),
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
                    .hint_text("e.g. MY-PC")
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

    // Smart inline 1-click fix ONLY if hardware scan detected a concrete Win11 issue (e.g. Secure Boot off)
    if app.config.windows.target_os == TargetOs::Windows11 {
        if let Some(ref hw) = app.config.hardware_profile {
            let sb_off = hw.win11_compatibility.secure_boot_enabled == Some(false);
            let tpm_off = hw.win11_compatibility.tpm2_ok == Some(false);
            if sb_off || tpm_off {
                ui.add_space(12.0);
                theme::banner_frame(Color32::from_rgb(45, 36, 18), WARNING).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new("Notice from your PC hardware scan:")
                            .strong()
                            .color(WARNING),
                    );
                    if sb_off {
                        ui.checkbox(
                            &mut app.config.windows.bypass_secure_boot_check,
                            "Secure Boot is currently off in BIOS -> Automatically bypass Secure Boot check during Setup (recommended if you don't want to change BIOS)",
                        );
                    }
                    if tpm_off {
                        ui.checkbox(
                            &mut app.config.windows.bypass_tpm_check,
                            "TPM 2.0 not detected -> Bypass TPM check during Setup",
                        );
                    }
                });
            }
        }
    }

    // Guide-only target drive planner (NEVER auto-wipes; writes clear GB + model steps into Reinstall_Guide.html)
    if !app.config.disk_install_plan.is_empty() {
        ui.add_space(12.0);
        render_disk_install_plan_card(app, ui);
    }

    // Live Validation Errors (only errors, keep warnings clean)
    let errors: Vec<_> = app
        .config
        .validate()
        .into_iter()
        .filter(|i| i.severity == ValidationSeverity::Error)
        .collect();
    if !errors.is_empty() {
        ui.add_space(10.0);
        theme::banner_frame(Color32::from_rgb(65, 22, 26), DANGER).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for err in errors {
                ui.label(egui::RichText::new(format!("! {}", err.message)).color(DANGER));
            }
        });
    }

    ui.add_space(12.0);

    // Collapsible Advanced Settings (hidden by default so everyday users aren't overwhelmed!)
    theme::subtle_card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if ui
            .small_button(if app.ui.show_advanced_account {
                "Hide Advanced Options ^"
            } else {
                "Advanced Options (Edition, Hardware Bypass, Timezone) v"
            })
            .clicked()
        {
            app.ui.show_advanced_account = !app.ui.show_advanced_account;
        }

        if app.ui.show_advanced_account {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            if let Some(ref iso) = app.media.iso_inspection {
                if !iso.editions.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label("Windows Edition:");
                        let sel_text = match app.config.windows.image_index {
                            None => "Automatic (OEM key / choose in Setup)".to_string(),
                            Some(idx) => iso
                                .editions
                                .iter()
                                .find(|e| e.index == idx)
                                .map(|e| format!("{}: {}", e.index, e.name))
                                .unwrap_or_else(|| format!("Index {idx}")),
                        };
                        egui::ComboBox::from_id_salt("adv_edition_combo")
                            .selected_text(sel_text)
                            .width(290.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        app.config.windows.image_index.is_none(),
                                        "Automatic (OEM key / choose in Setup)",
                                    )
                                    .clicked()
                                {
                                    app.config.windows.image_index = None;
                                    app.config.windows.edition_id = None;
                                    app.config.windows.generic_product_key = None;
                                }
                                for ed in &iso.editions {
                                    if ui
                                        .selectable_label(
                                            app.config.windows.image_index == Some(ed.index),
                                            format!("{}: {}", ed.index, ed.name),
                                        )
                                        .clicked()
                                    {
                                        app.config.windows.image_index = Some(ed.index);
                                        app.config.windows.edition_id = (!ed.edition_id.is_empty())
                                            .then(|| ed.edition_id.clone());
                                        app.config.windows.generic_product_key =
                                            generic_key_for_edition_id(&ed.edition_id)
                                                .map(String::from);
                                    }
                                }
                            });
                    });
                    if app.config.windows.generic_product_key.is_some() {
                        ui.label(
                            egui::RichText::new(
                                "Generic install key & sources\\ei.cfg active — the Product Key screen will be skipped (Windows activates normally with your license later).",
                            )
                            .small()
                            .color(SUCCESS),
                        );
                    }
                }
            }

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
                    "Skip Wi-Fi prompt during Setup",
                );
            }

            if app.config.windows.target_os == TargetOs::Windows11 {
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
            } else {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.small_button("Optional: Select Offline WinGet .msixbundle...").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("MSIX Bundle", &["msixbundle"])
                            .pick_file()
                        {
                            app.config.offline_appinstaller_path =
                                Some(p.to_string_lossy().to_string());
                        }
                    }
                    if app.config.offline_appinstaller_path.is_some()
                        && ui.small_button("Remove").clicked()
                    {
                        app.config.offline_appinstaller_path = None;
                    }
                });
            }
        }
    });
}

fn render_disk_install_plan_card(app: &mut BootstickApp, ui: &mut egui::Ui) {
    let system_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|hw| hw.current_system_disk_index());
    let faster_hint_idx = app
        .config
        .hardware_profile
        .as_ref()
        .and_then(|hw| hw.faster_alternative_disk_index());

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Target Drive Plan (for Your Reinstall Guide)")
                    .size(15.0)
                    .strong()
                    .color(CYAN),
            );
            ui.label(
                egui::RichText::new("— Guide only, never auto-wipes")
                    .small()
                    .color(TEXT_MUTED),
            );
        });
        ui.label(
            egui::RichText::new(
                "Pick which internal drive you plan to install Windows onto and which drives to keep untouched. Your personal Reinstall Guide will list exact GB sizes (never volatile Setup disk numbers) — valid for reinstalling THIS PC only.",
            )
            .small()
            .color(TEXT_MUTED),
        );

        let has_selected_target = app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::InstallWindows);
        if system_idx.is_none() && !has_selected_target {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "Current Windows drive could not be auto-detected — no target was pre-selected. Please choose your Windows drive manually below.",
                )
                .small()
                .color(WARNING),
            );
        }

        ui.add_space(8.0);

        let mut newly_selected_windows_idx: Option<usize> = None;
        let plan_len = app.config.disk_install_plan.len();
        for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
            let is_system = system_idx == Some(idx);
            let is_faster_hint = faster_hint_idx == Some(idx);

            theme::subtle_card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&entry.model).strong().color(TEXT_PRIMARY));
                    ui.label(
                        egui::RichText::new(format!(
                            "~{} GB ({})",
                            entry.size_gb,
                            entry.bus_kind.label()
                        ))
                        .small()
                        .color(TEXT_MUTED),
                    );
                    if is_system {
                        ui.label(
                            egui::RichText::new("(Current Windows drive — Recommended)")
                                .small()
                                .strong()
                                .color(SUCCESS),
                        );
                    } else if is_faster_hint {
                        ui.label(
                            egui::RichText::new("(Faster drive — may contain your data!)")
                                .small()
                                .strong()
                                .color(WARNING),
                        );
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let is_install = entry.action == DiskGuideAction::InstallWindows;
                    if ui
                        .selectable_label(
                            is_install,
                            egui::RichText::new("Install Windows here").color(if is_install {
                                SUCCESS
                            } else {
                                TEXT_PRIMARY
                            }),
                        )
                        .clicked()
                    {
                        newly_selected_windows_idx = Some(idx);
                    }

                    let is_keep = entry.action == DiskGuideAction::KeepUntouched;
                    if ui
                        .selectable_label(is_keep, "Keep untouched")
                        .clicked()
                    {
                        entry.action = DiskGuideAction::KeepUntouched;
                    }

                    let is_wipe = entry.action == DiskGuideAction::WipeAlso;
                    if ui
                        .selectable_label(
                            is_wipe,
                            egui::RichText::new("Also wipe").color(if is_wipe {
                                DANGER
                            } else {
                                TEXT_MUTED
                            }),
                        )
                        .clicked()
                    {
                        entry.action = DiskGuideAction::WipeAlso;
                    }
                });
            });
            if idx + 1 < plan_len {
                ui.add_space(6.0);
            }
        }

        // Keep at most one drive marked as the Windows install target
        if let Some(chosen) = newly_selected_windows_idx {
            for (idx, entry) in app.config.disk_install_plan.iter_mut().enumerate() {
                if idx == chosen {
                    entry.action = DiskGuideAction::InstallWindows;
                } else if entry.action == DiskGuideAction::InstallWindows {
                    entry.action = DiskGuideAction::KeepUntouched;
                }
            }
        }

        let has_equal_sizes = app.config.disk_install_plan.iter().enumerate().any(|(i, a)| {
            app.config
                .disk_install_plan
                .iter()
                .skip(i + 1)
                .any(|b| a.size_gb.abs_diff(b.size_gb) <= 2)
        });
        if has_equal_sizes {
            ui.add_space(8.0);
            theme::banner_frame(Color32::from_rgb(48, 36, 18), WARNING).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(
                        "Notice: Two or more drives have nearly identical sizes (GB). Windows Setup does not show model names — unplug secondary drives before setup or check existing partitions carefully.",
                    )
                    .small()
                    .color(WARNING),
                );
            });
        }

        let has_wipe_also = app
            .config
            .disk_install_plan
            .iter()
            .any(|d| d.action == DiskGuideAction::WipeAlso);
        if has_wipe_also {
            ui.add_space(8.0);
            theme::banner_frame(Color32::from_rgb(65, 22, 26), DANGER).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new(
                        "Warning: You marked secondary drive(s) as 'Also wipe'. Make sure you have a complete backup before erasing them during Windows Setup!",
                    )
                    .small()
                    .strong()
                    .color(DANGER),
                );
            });
        }
    });
}
