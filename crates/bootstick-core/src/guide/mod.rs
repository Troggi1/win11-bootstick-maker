use crate::catalog::CatalogBundle;
use crate::model::config::{DiskGuideAction, SetupConfig, TargetScope};
use crate::model::windows::AccountMode;

#[derive(Debug, Clone)]
pub struct GuideSection {
    pub title: String,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct GeneratedGuide {
    pub title: String,
    pub detected_boot_key_hint: String,
    /// Important context & safety notes shown separately beneath the title (never mixed into steps).
    pub notes: Vec<String>,
    pub sections: Vec<GuideSection>,
    pub plain_text: String,
    pub html: String,
}

/// Builds a concise, click-by-click English installation guide with any important notices
/// separated cleanly below the title so the numbered steps only show what to click.
pub fn generate_guide(config: &SetupConfig, catalogs: &CatalogBundle) -> GeneratedGuide {
    let os_name = config.windows.target_os.short_name();
    let is_this_pc = config.target_scope == TargetScope::ThisPc;

    let host_label = is_this_pc
        .then(|| {
            config
                .hardware_profile
                .as_ref()
                .map(|hw| hw.hostname.trim().to_string())
                .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("unknown"))
        })
        .flatten();

    let title = match host_label {
        Some(ref name) => format!("Personal {os_name} Installation Guide for {name}"),
        None if is_this_pc => format!("Personal {os_name} Installation Guide"),
        None => format!("{os_name} Installation Guide"),
    };

    // One hotkey lookup for both the header summary and Step 2 (omitted for AnotherPc sticks)
    let hotkey = is_this_pc
        .then(|| {
            config.hardware_profile.as_ref().and_then(|hw| {
                catalogs.find_bios_hotkey(
                    &hw.motherboard.manufacturer,
                    &hw.motherboard.bios_vendor,
                )
            })
        })
        .flatten();

    let (boot_key_hint, boot_key_short) = match hotkey {
        Some(entry) => (
            format!(
                "Your Boot Menu Key = {}\nYour BIOS Key = {}",
                entry.boot_menu_key, entry.bios_key
            ),
            entry.boot_menu_key.clone(),
        ),
        None => (
            "Typical Boot Menu Keys = F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), F9 (HP)"
                .to_string(),
            "F8 / F11 / F12".to_string(),
        ),
    };

    let notes = build_important_notes(config, host_label.as_deref());

    let account_step = match &config.windows.account_mode {
        AccountMode::LocalAccount { .. } => {
            "Leave the USB drive plugged in. Windows will restart, sign in automatically, and open the Bootstick setup window."
                .to_string()
        }
        AccountMode::MicrosoftAccount => {
            "Leave the USB drive plugged in. Sign in with your Microsoft account when prompted — the Bootstick setup window opens right after."
                .to_string()
        }
    };

    let sections = vec![
        GuideSection {
            title: "1. Back Up Important Files".into(),
            steps: vec![
                "Copy personal files (Documents, Photos, Desktop, Downloads) to an external drive or cloud storage.".into(),
                "Keep your password manager and 2FA codes ready. Your Windows license reactivates automatically.".into(),
            ],
        },
        GuideSection {
            title: "2. Boot from This USB Drive".into(),
            steps: vec![
                format!(
                    "Leave the USB drive plugged in. Restart your PC and repeatedly press {boot_key_short} to open the Boot Menu — or in Windows, go to Settings > System > Recovery > Advanced startup > Restart now > Use a device."
                ),
                "Select your USB drive entry starting with 'UEFI:'.".into(),
            ],
        },
        GuideSection {
            title: format!("3. Choose Your {os_name} Drive"),
            steps: build_drive_selection_steps(config, os_name),
        },
        GuideSection {
            title: "4. Wait for Automatic Setup to Finish".into(),
            steps: vec![
                account_step,
                "Wait until Bootstick shows Done, then unplug the USB drive.".into(),
                "A summary (Setup_Report.txt) is saved on your Desktop. You can undo tweaks anytime via Undo_Bootstick_Tweaks.ps1.".into(),
            ],
        },
    ];

    let plain_text = render_plain_text(&title, &boot_key_hint, &notes, &sections);
    let html = render_html(&title, &boot_key_hint, &notes, &sections);

    GeneratedGuide {
        title,
        detected_boot_key_hint: boot_key_hint,
        notes,
        sections,
        plain_text,
        html,
    }
}

fn build_important_notes(config: &SetupConfig, host_label: Option<&str>) -> Vec<String> {
    let mut notes = Vec::new();

    if config.target_scope == TargetScope::ThisPc && !config.disk_install_plan.is_empty() {
        let same_pc = match host_label {
            Some(name) => format!(
                "Same PC only: The drive sizes in Step 3 were recorded on '{name}'. If you install on another PC, ignore those sizes and verify carefully."
            ),
            None => "Same PC only: The drive sizes in Step 3 apply only to the PC where this stick was created. If you install on another PC, ignore those sizes.".into(),
        };
        notes.push(same_pc);
        notes.push(
            "Do not rely on disk numbers ('Drive 0', 'Drive 1') in Windows Setup — match each drive by its total size in GB.".into(),
        );

        let mut ambiguous_sizes: Vec<u64> = Vec::new();
        for (i, a) in config.disk_install_plan.iter().enumerate() {
            for b in config.disk_install_plan.iter().skip(i + 1) {
                if a.size_gb.abs_diff(b.size_gb) <= 2 && !ambiguous_sizes.contains(&a.size_gb) {
                    ambiguous_sizes.push(a.size_gb);
                }
            }
        }
        if !ambiguous_sizes.is_empty() {
            let size_list: Vec<String> = ambiguous_sizes
                .iter()
                .map(|gb| format!("~{gb} GB"))
                .collect();
            notes.push(format!(
                "Equal-sized drives ({}): Windows Setup does not show drive model names. Unplug secondary drives before setup or check existing partitions carefully.",
                size_list.join(", ")
            ));
        }
    }

    if matches!(
        &config.windows.account_mode,
        AccountMode::LocalAccount {
            require_password_change_at_next_login: true,
            ..
        }
    ) {
        notes.push(
            "Password: No password was stored on the USB drive — Windows will ask you to choose one at the next sign-in.".into(),
        );
    } else if matches!(
        &config.windows.account_mode,
        AccountMode::LocalAccount { password, .. } if !password.is_empty()
    ) {
        if config.windows.erase_usb_password_after_setup {
            notes.push(
                "Security: Your account password is erased from the USB drive after setup. Create the stick again if you want to reuse it with a password.".into(),
            );
        } else {
            notes.push(
                "Security: Your account password is stored in plain text in autounattend.xml on this USB drive. Keep the stick in a safe place (copies on the installed PC are removed automatically).".into(),
            );
        }
    }

    notes
}

fn build_drive_selection_steps(config: &SetupConfig, os_name: &str) -> Vec<String> {
    if config.target_scope == TargetScope::AnotherPc || config.disk_install_plan.is_empty() {
        return vec![
            "Wait until Windows Setup pauses at the drive list.".into(),
            "Delete the old partitions on your Windows drive only (do not touch other data drives), select 'Unallocated Space', and click Next.".into(),
        ];
    }

    let mut steps = vec!["Wait until Windows Setup pauses at the drive list.".into()];

    if let Some(target) = config
        .disk_install_plan
        .iter()
        .find(|d| d.action == DiskGuideAction::InstallWindows)
    {
        steps.push(format!(
            "INSTALL {os_name} HERE (~{} GB): Delete all existing partitions on the ~{} GB drive until it shows 'Unallocated Space', select it, and click Next.",
            target.size_gb, target.size_gb,
        ));
    } else {
        steps.push(format!(
            "Select the drive where you want to install {os_name}, delete its old partitions until it shows 'Unallocated Space', and click Next."
        ));
    }

    for wipe in config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::WipeAlso)
    {
        steps.push(format!(
            "WIPE THIS DRIVE (~{} GB): Delete all partitions on the ~{} GB drive (only after verifying your backup).",
            wipe.size_gb, wipe.size_gb,
        ));
    }

    let keep_sizes: Vec<String> = config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::KeepUntouched)
        .map(|d| format!("~{} GB", d.size_gb))
        .collect();
    if keep_sizes.len() == 1 {
        steps.push(format!(
            "DO NOT TOUCH: Leave the {} drive untouched.",
            keep_sizes[0]
        ));
    } else if keep_sizes.len() > 1 {
        steps.push(format!(
            "DO NOT TOUCH: Leave these drives untouched: {}.",
            keep_sizes.join(", ")
        ));
    }

    steps
}

fn render_plain_text(
    title: &str,
    boot_hint: &str,
    notes: &[String],
    sections: &[GuideSection],
) -> String {
    let mut out = String::new();
    out.push_str("====================================================================\n");
    out.push_str(&format!("  {title}\n"));
    out.push_str("====================================================================\n");
    out.push_str(&format!("{boot_hint}\n\n"));

    if !notes.is_empty() {
        out.push_str("Important Notes\n");
        out.push_str("---------------\n");
        for note in notes {
            out.push_str(&format!("  - {note}\n"));
        }
        out.push('\n');
    }

    for sec in sections {
        out.push_str(&format!("{}\n", sec.title));
        out.push_str(&format!("{}\n", "-".repeat(sec.title.len().min(68))));
        for (i, step) in sec.steps.iter().enumerate() {
            out.push_str(&format!("  {}. {step}\n", i + 1));
        }
        out.push('\n');
    }

    out
}

fn render_html(
    title: &str,
    boot_hint: &str,
    notes: &[String],
    sections: &[GuideSection],
) -> String {
    let boot_html = boot_hint
        .lines()
        .map(escape_html)
        .collect::<Vec<_>>()
        .join("<br>");

    let notes_html = if notes.is_empty() {
        String::new()
    } else {
        let mut items = String::new();
        for note in notes {
            items.push_str(&format!("<li>{}</li>\n", escape_html(note)));
        }
        format!(
            "<section class=\"notes\"><h2>Important Notes</h2><ul>{items}</ul></section>\n"
        )
    };

    let mut cards = String::new();
    for sec in sections {
        let mut list = String::new();
        for step in &sec.steps {
            list.push_str(&format!("<li>{}</li>\n", escape_html(step)));
        }
        cards.push_str(&format!(
            "<section class=\"card\"><h2>{}</h2><ol>{}</ol></section>\n",
            escape_html(&sec.title),
            list
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
  body {{ font-family: 'Segoe UI', system-ui, sans-serif; background: #0f141c; color: #e6edf3; margin: 0; padding: 32px; line-height: 1.6; }}
  .container {{ max-width: 820px; margin: 0 auto; }}
  header {{ background: #161d27; border: 1px solid #273244; border-radius: 10px; padding: 22px 24px; margin-bottom: 16px; }}
  h1 {{ margin: 0 0 12px 0; font-size: 22px; color: #f1f5f9; }}
  .boot-box {{ background: #142236; border-left: 3px solid #3b82f6; padding: 10px 14px; border-radius: 6px; font-size: 14px; color: #dbeafe; }}
  .notes {{ background: #221c14; border: 1px solid #5a4320; border-left: 3px solid #f59e0b; border-radius: 8px; padding: 14px 20px; margin-bottom: 16px; }}
  .notes h2 {{ margin: 0 0 6px 0; font-size: 14px; color: #fbbf24; text-transform: uppercase; letter-spacing: 0.04em; }}
  .notes ul {{ margin: 0; padding-left: 18px; color: #e5dcc8; font-size: 13.5px; }}
  .notes li {{ margin-bottom: 4px; }}
  .card {{ background: #161d27; border: 1px solid #273244; border-radius: 10px; padding: 20px 24px; margin-bottom: 14px; }}
  h2 {{ margin-top: 0; font-size: 17px; color: #93c5fd; }}
  ol {{ padding-left: 20px; margin-bottom: 0; }}
  li {{ margin-bottom: 8px; }}
  @media print {{
    body {{ background: #fff; color: #111; padding: 12px; }}
    header, .card, .notes {{ background: #fff; border: 1px solid #ccc; }}
    h1, h2 {{ color: #0b4f8a; }}
    .boot-box {{ background: #f0f7ff; color: #111; }}
    .notes h2 {{ color: #8a5300; }}
    .notes ul {{ color: #222; }}
  }}
</style>
</head>
<body>
<div class="container">
  <header>
    <h1>{title}</h1>
    <div class="boot-box">{boot_html}</div>
  </header>
  {notes_html}{cards}
</div>
</body>
</html>"#,
        title = escape_html(title),
        boot_html = boot_html,
        notes_html = notes_html,
        cards = cards,
    )
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_complete_english_guide() {
        let catalogs = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&catalogs);
        let guide = generate_guide(&cfg, &catalogs);
        assert_eq!(guide.sections.len(), 4);
        assert!(guide.plain_text.contains("Back Up Important Files"));
        assert!(guide.plain_text.contains("UEFI:"));
        assert!(guide.plain_text.contains("Setup_Report.txt"));
        assert!(guide.plain_text.contains("Undo_Bootstick_Tweaks.ps1"));
        assert!(guide.html.contains("<!DOCTYPE html>"));
    }

    #[test]
    fn password_reuse_hint_only_for_local_account_with_password() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        let hint = "password is stored in plain text in autounattend.xml";

        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "Secret".into(),
            require_password_change_at_next_login: false,
        };
        assert!(generate_guide(&cfg, &catalogs).plain_text.contains(hint));

        // Opt-in: the agent erases the password from the stick after setup
        cfg.windows.erase_usb_password_after_setup = true;
        let erased = generate_guide(&cfg, &catalogs).plain_text;
        assert!(erased.contains("password is erased from the USB drive"));
        assert!(!erased.contains(hint));
        cfg.windows.erase_usb_password_after_setup = false;

        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: false,
        };
        assert!(!generate_guide(&cfg, &catalogs).plain_text.contains(hint));

        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };
        let next_login_guide = generate_guide(&cfg, &catalogs);
        assert!(!next_login_guide.plain_text.contains(hint));
        assert!(next_login_guide.plain_text.contains("next sign-in"));

        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        assert!(!generate_guide(&cfg, &catalogs).plain_text.contains(hint));
    }

    #[test]
    fn disk_install_plan_separates_notes_and_uses_concise_gb_steps() {
        use crate::model::config::DiskInstallPlanEntry;
        use crate::model::hardware::StorageBusKind;

        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.disk_install_plan = vec![
            DiskInstallPlanEntry {
                model: "Samsung SSD 990 PRO 4TB".into(),
                size_gb: 3726,
                bus_kind: StorageBusKind::Nvme,
                action: DiskGuideAction::InstallWindows,
            },
            DiskInstallPlanEntry {
                model: "Samsung SSD 850 EVO 500GB".into(),
                size_gb: 465,
                bus_kind: StorageBusKind::SataSsd,
                action: DiskGuideAction::KeepUntouched,
            },
            DiskInstallPlanEntry {
                model: "Old Scratch HDD".into(),
                size_gb: 931,
                bus_kind: StorageBusKind::Hdd,
                action: DiskGuideAction::WipeAlso,
            },
        ];

        let guide = generate_guide(&cfg, &catalogs);
        let notes_joined = guide.notes.join("\n");
        assert!(notes_joined.contains("Same PC only"));
        assert!(notes_joined.contains("Do not rely on disk numbers"));
        assert!(!notes_joined.contains("Equal-sized drives"));

        let drive_steps = guide.sections[2].steps.join("\n");
        assert!(drive_steps.contains("~3726 GB"));
        assert!(drive_steps.contains("DO NOT TOUCH"));
        assert!(drive_steps.contains("~465 GB"));
        assert!(drive_steps.contains("WIPE THIS DRIVE"));
        assert!(drive_steps.contains("~931 GB"));
        // Keep click-by-click steps free of raw hardware model clutter
        assert!(!drive_steps.contains("Samsung SSD 990 PRO 4TB"));

        // Two drives of identical GB size must trigger an explicit disambiguation note
        cfg.disk_install_plan.push(DiskInstallPlanEntry {
            model: "Crucial MX500 500GB".into(),
            size_gb: 465,
            bus_kind: StorageBusKind::SataSsd,
            action: DiskGuideAction::KeepUntouched,
        });
        let ambig_guide = generate_guide(&cfg, &catalogs);
        let ambig_notes = ambig_guide.notes.join("\n");
        assert!(ambig_notes.contains("Equal-sized drives"));
        assert!(ambig_notes.contains("Unplug secondary drives"));
    }
}
