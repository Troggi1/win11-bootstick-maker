//! Personal reinstall guide (plain text for the stick, styled HTML with icons and drawn
//! illustrations for printing). Only calm, click-by-click steps — no separate warning block.

mod html;

use crate::catalog::CatalogBundle;
use crate::model::config::{DiskGuideAction, SetupConfig, TargetScope};
use crate::model::windows::AccountMode;

/// What a guide section is about; drives the icon and illustration in the HTML guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideStepKind {
    Backup,
    Boot,
    Drives,
    Finish,
}

#[derive(Debug, Clone)]
pub struct GuideSection {
    /// Title without number (numbers are added when rendering).
    pub title: String,
    pub kind: GuideStepKind,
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

/// Key facts shown as "key caps" in the HTML header.
#[derive(Debug, Clone)]
pub(crate) struct GuideKeys {
    pub boot_menu: String,
    pub bios: Option<String>,
}

/// Builds a concise, friendly click-by-click English installation guide.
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
        Some(ref name) => format!("Your {os_name} Reinstall Guide for {name}"),
        None if is_this_pc => format!("Your {os_name} Reinstall Guide"),
        None => format!("{os_name} Installation Guide"),
    };

    // One hotkey lookup for both the header summary and the boot step (omitted for AnotherPc sticks)
    let hotkey = is_this_pc
        .then(|| {
            config.hardware_profile.as_ref().and_then(|hw| {
                catalogs.find_bios_hotkey(&hw.motherboard.manufacturer, &hw.motherboard.bios_vendor)
            })
        })
        .flatten();

    let keys = match hotkey {
        Some(entry) => GuideKeys {
            boot_menu: entry.boot_menu_key.clone(),
            bios: Some(entry.bios_key.clone()),
        },
        None => GuideKeys {
            boot_menu: "F8 / F11 / F12".into(),
            bios: None,
        },
    };
    let boot_key_hint = match &keys.bios {
        Some(bios) => format!(
            "Your Boot Menu Key = {}\nYour BIOS Key = {bios}",
            keys.boot_menu
        ),
        None => "Typical Boot Menu Keys = F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), F9 (HP)"
            .to_string(),
    };

    let sections = vec![
        GuideSection {
            title: "Back Up Important Files".into(),
            kind: GuideStepKind::Backup,
            steps: vec![
                "Copy personal files (Documents, Photos, Desktop, Downloads) to an external drive or cloud storage.".into(),
                "Keep your password manager and 2FA codes ready. Your Windows license reactivates automatically.".into(),
            ],
        },
        GuideSection {
            title: "Start the PC from the USB Stick".into(),
            kind: GuideStepKind::Boot,
            steps: vec![
                "Leave the USB stick plugged in and restart the PC.".into(),
                format!(
                    "While the PC starts, press {} repeatedly until the Boot Menu appears.",
                    keys.boot_menu
                ),
                "Choose the entry that starts with 'UEFI:' and your USB stick's name, then press Enter.".into(),
                "No Boot Menu? In Windows go to Settings > System > Recovery > Advanced startup > Restart now > Use a device.".into(),
            ],
        },
        GuideSection {
            title: format!("Choose the Drive for {os_name}"),
            kind: GuideStepKind::Drives,
            steps: build_drive_selection_steps(config),
        },
        GuideSection {
            title: "Lean Back — Setup Runs by Itself".into(),
            kind: GuideStepKind::Finish,
            steps: build_finish_steps(config),
        },
    ];

    let plain_text = render_plain_text(&title, &boot_key_hint, &sections);
    let html = html::render(&title, &keys, &sections, config);

    GeneratedGuide {
        title,
        detected_boot_key_hint: boot_key_hint,
        sections,
        plain_text,
        html,
    }
}

fn build_drive_selection_steps(config: &SetupConfig) -> Vec<String> {
    let mut steps = vec!["Windows Setup pauses at a list of drives. It shows numbers, not names — recognise your drives by their size in GB.".to_string()];

    if config.target_scope == TargetScope::AnotherPc || config.disk_install_plan.is_empty() {
        steps.push("Delete the old partitions on your Windows drive only (leave other data drives alone), select 'Unallocated Space', and click Next.".into());
        return steps;
    }

    if let Some(target) = config
        .disk_install_plan
        .iter()
        .find(|d| d.action == DiskGuideAction::InstallWindows)
    {
        steps.push(format!(
            "INSTALL HERE (~{gb} GB): Delete every partition on the ~{gb} GB drive until it shows 'Unallocated Space', select it, and click Next.",
            gb = target.size_gb,
        ));
    } else {
        steps.push("Pick the drive for Windows, delete its old partitions until it shows 'Unallocated Space', and click Next.".into());
    }

    for wipe in config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::WipeAlso)
    {
        steps.push(format!(
            "WIPE (~{gb} GB): Also delete all partitions on the ~{gb} GB drive (only if your backup is done).",
            gb = wipe.size_gb,
        ));
    }

    let keep_sizes: Vec<String> = config
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::KeepUntouched)
        .map(|d| format!("~{} GB", d.size_gb))
        .collect();
    match keep_sizes.len() {
        0 => {}
        1 => steps.push(format!("DO NOT TOUCH: Leave the {} drive as it is.", keep_sizes[0])),
        _ => steps.push(format!(
            "DO NOT TOUCH: Leave these drives as they are: {}.",
            keep_sizes.join(", ")
        )),
    }

    let has_equal_sizes = config.disk_install_plan.iter().enumerate().any(|(i, a)| {
        config
            .disk_install_plan
            .iter()
            .skip(i + 1)
            .any(|b| a.size_gb.abs_diff(b.size_gb) <= 2)
    });
    if has_equal_sizes {
        steps.push("Tip: Two of your drives have almost the same size. Unplug the one you keep before installing, then nothing can be mixed up.".into());
    }

    steps
}

fn build_finish_steps(config: &SetupConfig) -> Vec<String> {
    let mut steps = vec![match &config.windows.account_mode {
        AccountMode::LocalAccount { .. } => {
            "Leave the USB stick plugged in. Windows restarts a few times, signs in automatically, and opens the Bootstick window.".to_string()
        }
        AccountMode::MicrosoftAccount => {
            "Leave the USB stick plugged in. Sign in with your Microsoft account when asked — the Bootstick window opens right after.".to_string()
        }
    }];
    if matches!(
        &config.windows.account_mode,
        AccountMode::LocalAccount {
            require_password_change_at_next_login: true,
            ..
        }
    ) {
        steps.push("Windows asks you to choose your password at the first sign-in.".into());
    }
    steps.push("When Bootstick shows 'Setup completed', unplug the USB stick. Done!".into());
    steps.push("A summary (Setup_Report.txt) is on your Desktop. Tweaks can be undone anytime with Undo_Bootstick_Tweaks.ps1.".into());
    steps
}

fn render_plain_text(title: &str, boot_hint: &str, sections: &[GuideSection]) -> String {
    let mut out = String::new();
    out.push_str("====================================================================\n");
    out.push_str(&format!("  {title}\n"));
    out.push_str("====================================================================\n");
    out.push_str(&format!("{boot_hint}\n\n"));

    for (n, sec) in sections.iter().enumerate() {
        let heading = format!("{}. {}", n + 1, sec.title);
        out.push_str(&format!("{heading}\n"));
        out.push_str(&format!("{}\n", "-".repeat(heading.chars().count().min(68))));
        for (i, step) in sec.steps.iter().enumerate() {
            out.push_str(&format!("  {}. {step}\n", i + 1));
        }
        out.push('\n');
    }

    out
}

pub(crate) fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::config::DiskInstallPlanEntry;
    use crate::model::hardware::StorageBusKind;

    fn plan_entry(model: &str, size_gb: u64, action: DiskGuideAction) -> DiskInstallPlanEntry {
        DiskInstallPlanEntry {
            model: model.into(),
            size_gb,
            bus_kind: StorageBusKind::Nvme,
            action,
        }
    }

    #[test]
    fn generates_complete_english_guide() {
        let catalogs = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&catalogs);
        let guide = generate_guide(&cfg, &catalogs);
        assert_eq!(guide.sections.len(), 4);
        assert!(guide.plain_text.contains("1. Back Up Important Files"));
        assert!(guide.plain_text.contains("UEFI:"));
        assert!(guide.plain_text.contains("Setup_Report.txt"));
        assert!(guide.plain_text.contains("Undo_Bootstick_Tweaks.ps1"));
        assert!(guide.html.contains("<!DOCTYPE html>"));
        // Calm guide: no separate warning block anymore
        assert!(!guide.plain_text.contains("Important Notes"));
        assert!(!guide.html.contains("Important Notes"));
    }

    #[test]
    fn html_guide_has_icons_illustrations_and_print_styles() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.disk_install_plan = vec![
            plan_entry("Samsung SSD 990 PRO 4TB", 3726, DiskGuideAction::InstallWindows),
            plan_entry("Samsung SSD 850 EVO 500GB", 465, DiskGuideAction::KeepUntouched),
        ];
        let html = generate_guide(&cfg, &catalogs).html;
        assert!(html.matches("<svg").count() >= 7, "icons + illustrations expected");
        assert!(html.contains("@media print"));
        assert!(html.contains("UEFI:"));
        // Drive illustration shows the real sizes with clear labels
        assert!(html.contains("3726 GB"));
        assert!(html.contains("465 GB"));
        assert!(html.contains("INSTALL HERE"));
        assert!(html.contains("DO NOT TOUCH"));
        // Self-contained: no external resources
        assert!(!html.contains("http://") && !html.contains("https://"));
    }

    #[test]
    fn next_sign_in_password_is_explained_in_finish_steps() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };
        let finish = generate_guide(&cfg, &catalogs).sections[3].steps.join("\n");
        assert!(finish.contains("choose your password at the first sign-in"));

        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        let finish = generate_guide(&cfg, &catalogs).sections[3].steps.join("\n");
        assert!(!finish.contains("choose your password"));
    }

    #[test]
    fn drive_steps_use_gb_sizes_and_tip_for_equal_sizes() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&catalogs);
        cfg.disk_install_plan = vec![
            plan_entry("Samsung SSD 990 PRO 4TB", 3726, DiskGuideAction::InstallWindows),
            plan_entry("Samsung SSD 850 EVO 500GB", 465, DiskGuideAction::KeepUntouched),
            plan_entry("Old Scratch HDD", 931, DiskGuideAction::WipeAlso),
        ];

        let guide = generate_guide(&cfg, &catalogs);
        let drive_steps = guide.sections[2].steps.join("\n");
        assert!(drive_steps.contains("by their size in GB"));
        assert!(drive_steps.contains("~3726 GB"));
        assert!(drive_steps.contains("DO NOT TOUCH"));
        assert!(drive_steps.contains("~465 GB"));
        assert!(drive_steps.contains("WIPE"));
        assert!(drive_steps.contains("~931 GB"));
        assert!(!drive_steps.contains("Samsung SSD 990 PRO 4TB"));
        assert!(!drive_steps.contains("almost the same size"));

        cfg.disk_install_plan
            .push(plan_entry("Crucial MX500 500GB", 465, DiskGuideAction::KeepUntouched));
        let ambig = generate_guide(&cfg, &catalogs).sections[2].steps.join("\n");
        assert!(ambig.contains("almost the same size"));
        assert!(ambig.contains("Unplug the one you keep"));
    }
}
