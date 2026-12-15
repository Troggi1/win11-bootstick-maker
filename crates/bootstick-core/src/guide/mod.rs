mod html;

use crate::catalog::CatalogBundle;
use crate::model::{
    config::{DiskGuideAction, SetupConfig, TargetScope},
    windows::AccountMode,
};
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideStepKind {
    Backup,
    Boot,
    Drives,
    Finish,
}

#[derive(Debug, Clone)]
pub struct GuideSection {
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

#[derive(Debug, Clone)]
pub(crate) struct GuideKeys {
    pub boot_menu: String,
    pub bios: Option<String>,
}

pub fn generate_guide(cfg: &SetupConfig, cat: &CatalogBundle) -> GeneratedGuide {
    let (os, this_pc) = (
        cfg.windows.target_os.short_name(),
        cfg.target_scope == TargetScope::ThisPc,
    );
    let hw = this_pc.then_some(cfg.hardware_profile.as_ref()).flatten();
    let title = match hw
        .map(|h| h.hostname.trim())
        .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case("unknown"))
    {
        Some(name) => format!("Your {os} Reinstall Guide for {name}"),
        None if this_pc => format!("Your {os} Reinstall Guide"),
        None => format!("{os} Installation Guide"),
    };
    let keys = match hw
        .and_then(|h| cat.find_bios_hotkey(&h.motherboard.manufacturer, &h.motherboard.bios_vendor))
    {
        Some(e) => GuideKeys {
            boot_menu: e.boot_menu_key.clone(),
            bios: Some(e.bios_key.clone()),
        },
        None => GuideKeys {
            boot_menu: "F8 / F11 / F12".into(),
            bios: None,
        },
    };
    let hint = match &keys.bios {
        Some(b) => format!("Your Boot Menu Key = {}\nYour BIOS Key = {b}", keys.boot_menu),
        None => "Typical Boot Menu Keys = F8 (ASUS), F11 (MSI/ASRock), F12 (Gigabyte/Dell/Lenovo), F9 (HP)".into(),
    };
    use GuideStepKind::*;
    let sec = |t: String, kind, steps| GuideSection {
        title: t,
        kind,
        steps,
    };
    let sections = vec![
        sec("Back Up Important Files".into(), Backup, vec![
            "Copy personal files (Documents, Photos, Desktop, Downloads) to an external drive or cloud storage.".into(),
            "Keep your password manager and 2FA codes ready. Your Windows license reactivates automatically.".into(),
        ]),
        sec("Start the PC from the USB Stick".into(), Boot, vec![
            "Leave the USB stick plugged in and restart the PC.".into(),
            format!("While the PC starts, press {} repeatedly until the Boot Menu appears.", keys.boot_menu),
            "Choose the entry that starts with 'UEFI:' and your USB stick's name, then press Enter.".into(),
            "No Boot Menu? In Windows go to Settings > System > Recovery > Advanced startup > Restart now > Use a device.".into(),
        ]),
        sec(format!("Choose the Drive for {os}"), Drives, build_drive_steps(cfg)),
        sec("Lean Back — Setup Runs by Itself".into(), Finish, build_finish_steps(cfg)),
    ];
    let plain_text = render_plain_text(&title, &hint, &sections);
    let html = html::render(&title, &keys, &sections, cfg);
    GeneratedGuide {
        title,
        detected_boot_key_hint: hint,
        sections,
        plain_text,
        html,
    }
}

fn build_drive_steps(cfg: &SetupConfig) -> Vec<String> {
    let mut steps = vec!["Windows Setup pauses at a list of drives. It shows numbers, not names — recognise your drives by their size in GB.".into()];
    if cfg.target_scope == TargetScope::AnotherPc || cfg.disk_install_plan.is_empty() {
        steps.push("Delete the old partitions on your Windows drive only (leave other data drives alone), select 'Unallocated Space', and click Next.".into());
        return steps;
    }
    if let Some(t) = cfg.target_install_drive() {
        steps.push(format!("INSTALL HERE (~{gb} GB): Delete every partition on the ~{gb} GB drive until it shows 'Unallocated Space', select it, and click Next.", gb = t.size_gb));
    } else {
        steps.push("Pick the drive for Windows, delete its old partitions until it shows 'Unallocated Space', and click Next.".into());
    }
    for w in cfg
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::WipeAlso)
    {
        steps.push(format!("WIPE (~{gb} GB): Also delete all partitions on the ~{gb} GB drive (only if your backup is done).", gb = w.size_gb));
    }
    let keep: Vec<_> = cfg
        .disk_install_plan
        .iter()
        .filter(|d| d.action == DiskGuideAction::KeepUntouched)
        .map(|d| format!("~{} GB", d.size_gb))
        .collect();
    if keep.len() == 1 {
        steps.push(format!(
            "DO NOT TOUCH: Leave the {} drive as it is.",
            keep[0]
        ));
    } else if !keep.is_empty() {
        steps.push(format!(
            "DO NOT TOUCH: Leave these drives as they are: {}.",
            keep.join(", ")
        ));
    }
    if cfg.has_similar_sized_drives() {
        steps.push("Tip: Two of your drives have almost the same size. Unplug the one you keep before installing, then nothing can be mixed up.".into());
    }
    steps
}

fn build_finish_steps(cfg: &SetupConfig) -> Vec<String> {
    let mut steps = vec![match &cfg.windows.account_mode {
        AccountMode::LocalAccount { .. } => "Leave the USB stick plugged in. Windows restarts a few times, signs in automatically, and opens the Bootstick window.".into(),
        AccountMode::MicrosoftAccount => "Leave the USB stick plugged in. Sign in with your Microsoft account when asked — the Bootstick window opens right after.".into(),
    }];
    if matches!(
        &cfg.windows.account_mode,
        AccountMode::LocalAccount {
            require_password_change_at_next_login: true,
            ..
        }
    ) {
        steps.push("Windows asks you to choose your password at the first sign-in.".into());
    }
    steps.push("When Bootstick shows 'Setup completed', unplug the USB stick. Done!".into());
    steps.push(if cfg.enabled_tweak_ids.is_empty() {
        "A summary (Setup_Report.txt) is on your Desktop.".into()
    } else {
        r"A summary (Setup_Report.txt) is on your Desktop. Tweaks can be undone anytime with C:\ProgramData\Bootstick\Undo_Bootstick_Tweaks.ps1.".into()
    });
    steps
}

fn render_plain_text(title: &str, hint: &str, sections: &[GuideSection]) -> String {
    let mut out = format!("====================================================================\n  {title}\n====================================================================\n{hint}\n\n");
    for (n, s) in sections.iter().enumerate() {
        let h = format!("{}. {}", n + 1, s.title);
        let _ = writeln!(out, "{h}\n{}", "-".repeat(h.chars().count().min(68)));
        for (i, step) in s.steps.iter().enumerate() {
            let _ = writeln!(out, "  {}. {step}", i + 1);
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
    use crate::model::{config::DiskInstallPlanEntry, hardware::StorageBusKind};

    #[test]
    fn generates_complete_guide_html_and_drive_instructions() {
        let plan = |m: &str, gb, a| DiskInstallPlanEntry {
            model: m.into(),
            size_gb: gb,
            bus_kind: StorageBusKind::Nvme,
            action: a,
        };
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.disk_install_plan = vec![
            plan(
                "Samsung SSD 990 PRO 4TB",
                3726,
                DiskGuideAction::InstallWindows,
            ),
            plan(
                "Samsung SSD 850 EVO 500GB",
                465,
                DiskGuideAction::KeepUntouched,
            ),
            plan("Old HDD", 931, DiskGuideAction::WipeAlso),
        ];
        let g = generate_guide(&cfg, &cat);
        assert_eq!(g.sections.len(), 4);
        for s in [
            "1. Back Up Important Files",
            "UEFI:",
            "Setup_Report.txt",
            "Undo_Bootstick_Tweaks.ps1",
        ] {
            assert!(g.plain_text.contains(s));
        }
        assert!(
            !g.plain_text.contains("Important Notes")
                && !g.html.contains("Important Notes")
                && g.html.contains("<!DOCTYPE html>")
                && g.html.matches("<svg").count() >= 7
                && g.html.contains("@media print")
                && !g.html.contains("http://")
                && !g.html.contains("https://")
        );
        for s in ["3726 GB", "465 GB", "INSTALL HERE", "DO NOT TOUCH"] {
            assert!(g.html.contains(s));
        }
        let d = g.sections[2].steps.join("\n");
        assert!(
            d.contains("~3726 GB")
                && d.contains("~465 GB")
                && d.contains("~931 GB")
                && !d.contains("Samsung SSD 990 PRO 4TB")
                && !d.contains("almost the same size")
        );
        cfg.disk_install_plan
            .push(plan("Crucial MX500", 465, DiskGuideAction::KeepUntouched));
        assert!(generate_guide(&cfg, &cat).sections[2]
            .steps
            .join("\n")
            .contains("almost the same size"));
        cfg.enabled_tweak_ids.clear();
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };
        let fin = generate_guide(&cfg, &cat).sections[3].steps.join("\n");
        assert!(
            fin.contains("choose your password at the first sign-in")
                && !fin.contains("Undo_Bootstick_Tweaks.ps1")
        );
        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        assert!(!generate_guide(&cfg, &cat).sections[3]
            .steps
            .join("\n")
            .contains("choose your password"));
    }
}
