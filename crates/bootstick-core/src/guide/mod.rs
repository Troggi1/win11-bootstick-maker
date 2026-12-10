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
    pub sections: Vec<GuideSection>,
    pub plain_text: String,
    pub html: String,
}

/// Builds a clear, personalized English step-by-step guide tailored to the user's detected
/// hardware (motherboard boot-menu key) and chosen Windows/software/privacy settings.
pub fn generate_guide(config: &SetupConfig, catalogs: &CatalogBundle) -> GeneratedGuide {
    let os_name = config.windows.target_os.short_name();

    // One hotkey lookup for both the long hint and the short key (omitted for AnotherPc sticks)
    let hotkey = (config.target_scope == TargetScope::ThisPc)
        .then(|| {
            config.hardware_profile.as_ref().map(|hw| {
                (
                    hw,
                    catalogs.find_bios_hotkey(
                        &hw.motherboard.manufacturer,
                        &hw.motherboard.bios_vendor,
                    ),
                )
            })
        })
        .flatten();
    let (boot_key_hint, boot_key_short) = match hotkey {
        Some((hw, Some(entry))) => (
            format!(
                "Detected Motherboard ({} {}): Boot Menu Key = {} | BIOS/UEFI = {}",
                entry.display_name, hw.motherboard.product, entry.boot_menu_key, entry.bios_key
            ),
            entry.boot_menu_key.clone(),
        ),
        Some((hw, None)) => (
            format!(
                "Motherboard ({} {}): Typical Boot Menu keys are F8, F11, F12, or Esc.",
                hw.motherboard.manufacturer, hw.motherboard.product
            ),
            "F8 / F11 / F12".to_string(),
        ),
        None => (
            "Typical Boot Menu keys are F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), or F9 (HP)."
                .to_string(),
            "F8 / F11 / F12".to_string(),
        ),
    };

    let selected_apps: Vec<String> = catalogs
        .software
        .iter()
        .filter(|s| config.selected_software_ids.contains(&s.id))
        .map(|s| s.name.clone())
        .chain(config.custom_software.iter().map(|c| c.name.clone()))
        .collect();

    let account_step = match &config.windows.account_mode {
        AccountMode::LocalAccount { username, .. } => format!(
            "Windows automatically creates your local account '{}' (no Microsoft login needed) and launches the Bootstick setup window on the Desktop.",
            username
        ),
        AccountMode::MicrosoftAccount => "Sign in with your Microsoft account during Windows Setup — as soon as the Desktop appears, the Bootstick setup window launches automatically.".into(),
    };

    let apps_summary = if selected_apps.is_empty() {
        "your backed-up drivers, cleanup, and tweaks".to_string()
    } else {
        format!(
            "your backed-up drivers, tweaks, and {} selected app(s) ({})",
            selected_apps.len(),
            selected_apps.join(", ")
        )
    };

    let mut finish_steps = vec![
        format!("Leave the USB drive plugged in until Windows reaches the Desktop. {account_step}"),
        format!("Wait while Bootstick installs {apps_summary} automatically."),
        "When it says Done, unplug the USB drive. A summary (Setup_Report.txt) is saved on your Desktop, and all tweaks can be reversed anytime via Undo_Bootstick_Tweaks.ps1.".into(),
    ];
    if matches!(
        &config.windows.account_mode,
        AccountMode::LocalAccount {
            require_password_change_at_next_login: true,
            ..
        }
    ) {
        finish_steps.push(
            "No password was stored on the USB drive. Once automated setup finishes, Windows will prompt you to choose your personal password at the next sign-in.".into(),
        );
    } else if matches!(
        &config.windows.account_mode,
        AccountMode::LocalAccount { password, .. } if !password.is_empty()
    ) {
        finish_steps.push(
            "For your security, the account password is erased from the USB drive after setup. To install another PC with a password, create the stick again in Bootstick Maker (otherwise the new account would have no password).".into(),
        );
    }

    let sections = vec![
        GuideSection {
            title: "1. Back Up Important Files".into(),
            steps: vec![
                "Copy personal files (Documents, Photos, Desktop, Downloads) to an external drive or cloud storage.".into(),
                "Make sure you have access to your password manager and 2FA codes. (Your Windows license reactivates automatically.)".into(),
            ],
        },
        GuideSection {
            title: "2. Boot from This USB Drive".into(),
            steps: vec![
                format!(
                    "Leave the USB drive plugged in, restart your PC, and repeatedly press {} to open the Boot Menu.",
                    boot_key_short
                ),
                "No timing needed: in Windows you can also open Settings > System > Recovery > Advanced startup > Restart now > Use a device.".into(),
                "Select your USB drive entry starting with 'UEFI:'.".into(),
            ],
        },
        GuideSection {
            title: format!("3. Choose Your {os_name} Drive"),
            steps: build_drive_selection_steps(config, os_name),
        },
        GuideSection {
            title: "4. Let Bootstick Finish Automatically".into(),
            steps: finish_steps,
        },
    ];

    let title = format!("Automated {os_name} Reinstall Guide");
    let plain_text = render_plain_text(&title, &boot_key_hint, &sections);
    let html = render_html(&title, &boot_key_hint, &sections, config);

    GeneratedGuide {
        title,
        detected_boot_key_hint: boot_key_hint,
        sections,
        plain_text,
        html,
    }
}

fn build_drive_selection_steps(config: &SetupConfig, os_name: &str) -> Vec<String> {
    if config.target_scope == TargetScope::AnotherPc || config.disk_install_plan.is_empty() {
        return vec![
            "Windows Setup fills in language and basic settings automatically, then pauses safely at the drive list.".into(),
            "Delete the old partitions on your Windows SSD ONLY (do not touch other data drives!), select 'Unallocated Space', and click Next.".into(),
        ];
    }

    let mut steps = vec![
        "Windows Setup fills in language and basic settings automatically, then pauses safely at the drive list (Bootstick NEVER wipes drives automatically).".into(),
    ];

    let source_pc_label = config.hardware_profile.as_ref().map(|hw| {
        let board = format!("{} {}", hw.motherboard.manufacturer, hw.motherboard.product)
            .trim()
            .to_string();
        if board.is_empty() || board.eq_ignore_ascii_case("unknown") {
            hw.hostname.clone()
        } else {
            format!("{} ({board})", hw.hostname)
        }
    });
    let pc_note = match source_pc_label {
        Some(ref label) if !label.trim().is_empty() => format!(
            "IMPORTANT — SAME PC ONLY: The drive sizes below were recorded on '{label}'. If you are installing {os_name} on a DIFFERENT PC, ignore this drive list and carefully verify the drives on that target PC!"
        ),
        _ => format!(
            "IMPORTANT — SAME PC ONLY: The drive sizes below apply only to the PC where this USB stick was created. If you are installing {os_name} on a different PC, ignore this list!"
        ),
    };
    steps.push(pc_note);

    steps.push(
        "Do NOT rely on disk numbers ('Drive 0', 'Drive 1') in Windows Setup — Windows Setup can number disks differently than Windows. Always identify each drive by its total size in GB!".into(),
    );

    // Windows 11 24H2+ Setup shows only drive sizes, not model names. Warn loudly if two or more
    // drives have identical/near-identical GB sizes so the user cannot accidentally erase the wrong one.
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
        steps.push(format!(
            "WARNING — EQUAL-SIZED DRIVES ({}): Multiple drives have the same size, and Windows Setup does NOT show model names! Before starting Setup, unplug secondary drives if possible, or verify each drive carefully by its existing partitions before deleting anything.",
            size_list.join(", ")
        ));
    }

    if let Some(target) = config
        .disk_install_plan
        .iter()
        .find(|d| d.action == DiskGuideAction::InstallWindows)
    {
        steps.push(format!(
            "INSTALL {os_name} HERE: Look for the drive with ~{} GB total size ({}, {}). Delete all existing partitions on that ~{} GB drive until it shows 'Unallocated Space', select it, and click Next.",
            target.size_gb,
            target.model,
            target.bus_kind.label(),
            target.size_gb,
        ));
    } else {
        steps.push(format!(
            "Select the drive where you want to install {os_name}, delete its old partitions until it shows 'Unallocated Space', and click Next."
        ));
    }

    for keep in config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::KeepUntouched)
    {
        steps.push(format!(
            "DO NOT TOUCH: Leave the ~{} GB drive ({}, {}) completely untouched — do not delete or format its partitions.",
            keep.size_gb,
            keep.model,
            keep.bus_kind.label(),
        ));
    }

    for wipe in config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::WipeAlso)
    {
        steps.push(format!(
            "WIPE THIS DRIVE (you marked this drive to erase): Look for the ~{} GB drive ({}, {}) and delete its partitions ONLY after verifying your backup is complete.",
            wipe.size_gb,
            wipe.model,
            wipe.bus_kind.label(),
        ));
    }

    steps
}

fn render_plain_text(title: &str, boot_hint: &str, sections: &[GuideSection]) -> String {
    let mut out = String::new();
    out.push_str("====================================================================\n");
    out.push_str(&format!("  {title}\n"));
    out.push_str("====================================================================\n");
    out.push_str(&format!("{boot_hint}\n\n"));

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
    sections: &[GuideSection],
    config: &SetupConfig,
) -> String {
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
  .container {{ max-width: 860px; margin: 0 auto; }}
  header {{ background: linear-gradient(135deg, #1b2838, #142030); border: 1px solid #2b3c52; border-radius: 12px; padding: 24px; margin-bottom: 20px; }}
  h1 {{ margin: 0 0 8px 0; font-size: 24px; color: #7cc4ff; }}
  .meta {{ color: #9fb3c8; font-size: 14px; }}
  .boot-box {{ margin-top: 12px; background: #102a43; border-left: 4px solid #38bdf8; padding: 10px 14px; border-radius: 6px; font-size: 14px; }}
  .card {{ background: #161d27; border: 1px solid #273244; border-radius: 10px; padding: 20px 24px; margin-bottom: 16px; }}
  h2 {{ margin-top: 0; font-size: 18px; color: #93c5fd; }}
  ol {{ padding-left: 20px; margin-bottom: 0; }}
  li {{ margin-bottom: 8px; }}
  @media print {{
    body {{ background: #fff; color: #111; padding: 12px; }}
    header, .card {{ background: #fff; border: 1px solid #ccc; }}
    h1, h2 {{ color: #0b4f8a; }}
    .boot-box {{ background: #f0f7ff; color: #111; }}
  }}
</style>
</head>
<body>
<div class="container">
  <header>
    <h1>{title}</h1>
    <div class="meta">Target OS: {os} &middot; Computer Name: {pc} &middot; Bloatware Removed: {bloat} &middot; Tweaks: {tweaks}</div>
    <div class="boot-box">{boot_hint}</div>
  </header>
  {cards}
</div>
</body>
</html>"#,
        title = escape_html(title),
        os = escape_html(config.windows.target_os.display_name()),
        pc = escape_html(&config.windows.computer_name),
        bloat = config.remove_bloatware_ids.len(),
        tweaks = config.enabled_tweak_ids.len(),
        boot_hint = escape_html(boot_hint),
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
        let hint = "password is erased from the USB drive";

        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: "Secret".into(),
            require_password_change_at_next_login: false,
        };
        assert!(generate_guide(&cfg, &catalogs).plain_text.contains(hint));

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
    fn disk_install_plan_uses_gb_and_model_with_foreign_pc_warning() {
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
        let text = &guide.plain_text;
        assert!(text.contains("SAME PC ONLY"));
        assert!(text.contains("Do NOT rely on disk numbers"));
        assert!(text.contains("~3726 GB"));
        assert!(text.contains("Samsung SSD 990 PRO 4TB"));
        assert!(text.contains("NVMe SSD"));
        assert!(text.contains("DO NOT TOUCH"));
        assert!(text.contains("~465 GB"));
        assert!(text.contains("WIPE THIS DRIVE"));
        assert!(text.contains("~931 GB"));
        assert!(!text.contains("EQUAL-SIZED DRIVES"));

        // Two drives of identical GB size must trigger an explicit disambiguation warning
        cfg.disk_install_plan.push(DiskInstallPlanEntry {
            model: "Crucial MX500 500GB".into(),
            size_gb: 465,
            bus_kind: StorageBusKind::SataSsd,
            action: DiskGuideAction::KeepUntouched,
        });
        let ambig_guide = generate_guide(&cfg, &catalogs);
        assert!(ambig_guide.plain_text.contains("EQUAL-SIZED DRIVES"));
        assert!(ambig_guide.plain_text.contains("unplug secondary drives"));
    }
}
