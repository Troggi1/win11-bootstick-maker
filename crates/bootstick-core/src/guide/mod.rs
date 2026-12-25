//! Personal reinstall guide (plain text for the stick, styled HTML with icons and drawn
//! illustrations for printing). Only calm, click-by-click steps — no separate warning block.

mod html;

use crate::catalog::CatalogBundle;
use crate::model::{
    config::{DiskGuideAction, SetupConfig, TargetScope},
    windows::AccountMode,
};
use crate::usb::discovery::UsbDriveInfo;
use std::fmt::Write;

/// What a guide section is about; drives the icon and illustration in the HTML guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideStepKind {
    Backup,
    Boot,
    Drives,
    Finish,
}

/// One step: a short bold lead (may be empty) and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideStep {
    pub lead: String,
    pub text: String,
}

impl std::fmt::Display for GuideStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.lead.is_empty() {
            f.write_str(&self.text)
        } else {
            write!(f, "{} {}", self.lead, self.text)
        }
    }
}

fn step(lead: impl Into<String>, text: impl Into<String>) -> GuideStep {
    GuideStep {
        lead: lead.into(),
        text: text.into(),
    }
}

/// Picture next to a [`GuideHelp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpIcon {
    Repeat,
    Clock,
    Power,
    Window,
    Wifi,
}

/// What to do if something does not go as planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuideHelp {
    pub icon: HelpIcon,
    pub problem: &'static str,
    pub fix: &'static str,
}

pub const HELP_TITLE: &str = "If something stops";

const HELP: [GuideHelp; 5] = [
    GuideHelp {
        icon: HelpIcon::Repeat,
        problem: "Setup starts from the beginning?",
        fix: "Restart, open the Boot Menu like in step 2 and choose 'Windows Boot Manager'.",
    },
    GuideHelp {
        icon: HelpIcon::Clock,
        problem: "Black screen or stuck?",
        fix: "Wait 30 minutes, this is often normal. Then hold the power button to turn the PC off, and turn it on again.",
    },
    GuideHelp {
        icon: HelpIcon::Power,
        problem: "PC turned off or shows an error?",
        fix: "Turn it on again. If Windows does not continue by itself, start again at step 2.",
    },
    GuideHelp {
        icon: HelpIcon::Window,
        problem: "Bootstick window is gone?",
        fix: "Restart the PC, it continues where it stopped. If not, open 'Bootstick Setup' in the Start menu.",
    },
    GuideHelp {
        icon: HelpIcon::Wifi,
        problem: "No internet or an app failed?",
        fix: "Connect to the internet and click 'Try again' in the Bootstick window.",
    },
];

/// A numbered step section in the generated reinstall guide.
#[derive(Debug, Clone)]
pub struct GuideSection {
    /// Title without number (numbers are added when rendering).
    pub title: String,
    pub kind: GuideStepKind,
    /// What must not go wrong here; shown above the steps.
    pub warning: Option<String>,
    pub steps: Vec<GuideStep>,
    /// Shown below the steps.
    pub tip: Option<String>,
    /// Shown below the steps under [`HELP_TITLE`].
    pub help: Vec<GuideHelp>,
}

/// Complete generated reinstall guide in structured, plain-text, and self-contained HTML forms.
#[derive(Debug, Clone)]
pub struct GeneratedGuide {
    pub title: String,
    pub detected_boot_key_hint: String,
    pub sections: Vec<GuideSection>,
    pub plain_text: String,
    pub html: String,
}

impl GeneratedGuide {
    /// The HTML guide opened directly in its one-screen view, to be photographed with a phone.
    pub fn photo_html(&self) -> String {
        self.html.replacen("<body>", "<body class=\"photo\">", 1)
    }
}

/// Key facts shown as "key caps" in the HTML header.
#[derive(Debug, Clone)]
pub(crate) struct GuideKeys {
    pub boot_menu: String,
    pub bios: Option<String>,
}

/// What the entry of the stick looks like in the boot menu.
#[derive(Debug, Clone)]
pub(crate) struct BootEntry {
    /// Name of the stick, if it reports one.
    pub stick: Option<String>,
    /// Size of its partition as in Windows Setup; empty if unknown.
    pub stick_size: String,
    /// The whole line as in the boot menu of this PC maker.
    pub line: String,
    /// The line of the installed Windows.
    pub windows: &'static str,
}

fn boot_entry(stick: Option<&UsbDriveInfo>, is_hp: bool) -> BootEntry {
    let name = stick.and_then(UsbDriveInfo::boot_name);
    let shown = name.map_or("Your USB Stick".to_string(), |n| {
        let version = stick.map_or("", |s| s.firmware_version.trim());
        format!("{n} {version}").trim_end().into()
    });
    let (line, windows) = if is_hp {
        (
            format!("USB Hard Drive(UEFI) - {shown}"),
            "OS Boot Manager(UEFI) - Windows Boot Manager",
        )
    } else {
        (format!("UEFI: {shown}"), "Windows Boot Manager (Your SSD)")
    };
    BootEntry {
        stick: name.map(String::from),
        // The partition is never bigger than 31000 MB.
        stick_size: stick.map_or(String::new(), |s| {
            format!("~{} GB", (s.size_bytes >> 30).min(30))
        }),
        line,
        windows,
    }
}

/// Builds a concise, friendly click-by-click English installation guide. `stick`: the USB stick it
/// is written to, if known.
pub fn generate_guide(
    cfg: &SetupConfig,
    cat: &CatalogBundle,
    stick: Option<&UsbDriveInfo>,
) -> GeneratedGuide {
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
    // One hotkey lookup for both the header summary and the boot step (omitted for AnotherPc sticks).
    let maker = hw.and_then(|h| {
        cat.find_bios_hotkey(&h.motherboard.manufacturer, &h.motherboard.bios_vendor)
    });
    let boot = boot_entry(stick, maker.is_some_and(|m| m.display_name == "HP"));
    let keys = match maker {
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
        warning: None,
        steps,
        tip: None,
        help: Vec::new(),
    };
    let sections = vec![
        sec("Back Up Important Files".into(), Backup, vec![
            step("", "Copy your personal files (Documents, Photos, Desktop, Downloads) to an external drive or the cloud."),
            step("Important:", "Make sure you can open your password manager and 2FA codes on another device, for example your phone."),
            step("", "Your Windows license comes back by itself."),
        ]),
        sec("Start the PC from the USB Stick".into(), Boot, vec![
            step("", "Leave the USB stick plugged in and restart the PC."),
            step("", format!("While the PC starts, press {} repeatedly until the Boot Menu appears.", keys.boot_menu)),
            step("Select your USB stick:", match &boot.stick {
                Some(name) => format!("Choose the entry with '{name}' and press Enter. If it is there twice, take the one with 'UEFI'."),
                None => "Choose the entry with 'UEFI' and the name of your USB stick (or just 'USB') and press Enter.".into(),
            }),
            step("No Boot Menu?", "In Windows go to Settings > System > Recovery > Advanced startup > Restart now > Use a device."),
        ]),
        drive_section(cfg, os, &boot.stick_size),
        finish_section(cfg),
    ];
    let plain_text = render_plain_text(&title, &hint, &sections);
    let html = html::render(&title, &keys, &boot, &sections, cfg);
    GeneratedGuide {
        title,
        detected_boot_key_hint: hint,
        sections,
        plain_text,
        html,
    }
}

fn drive_section(cfg: &SetupConfig, os: &str, stick_size: &str) -> GuideSection {
    let plan = &cfg.disk_install_plan;
    let known = cfg.target_scope == TargetScope::ThisPc && !plan.is_empty();
    let target = cfg.target_install_drive().filter(|_| known);
    let sizes = |action| -> Vec<String> {
        plan.iter()
            .filter(|d| known && d.action == action)
            .map(|d| format!("~{} GB", d.size_gb))
            .collect()
    };

    let size = if stick_size.is_empty() {
        String::new()
    } else {
        format!(" ({stick_size})")
    };
    let mut warning =
        format!("Do not touch 'WIN_SETUP'{size}. This is your USB stick, leave it alone.");
    match sizes(DiskGuideAction::KeepUntouched).as_slice() {
        [] if known => {}
        [] => warning.push_str(" Also leave drives with your own files alone."),
        [one] => {
            let _ = write!(warning, " Also leave the {one} drive alone.");
        }
        many => {
            let _ = write!(
                warning,
                " Also leave these drives alone: {}.",
                many.join(", ")
            );
        }
    }

    let find = match target {
        Some(t) if plan.len() == 1 => {
            format!(
                "It has about {} GB and is usually called 'Disk 0'.",
                t.size_gb
            )
        }
        Some(t) => format!(
            "It has about {} GB. Remember its number, for example 'Disk 0'.",
            t.size_gb
        ),
        None => "You recognize it by its size. Remember its number, for example 'Disk 0'.".into(),
    };
    let mut steps = vec![
        step("Find your drive:", find),
        step("Delete all rows of this drive:", "Click a row with the same disk number, then 'Delete Partition'. Repeat until all of them are gone, also the small ones."),
    ];
    let wipe = sizes(DiskGuideAction::WipeAlso);
    if !wipe.is_empty() {
        steps.push(step(
            format!("Also empty {}:", wipe.join(" and ")),
            "Delete all rows there too, but only if your backup is done.",
        ));
    }
    let left = target.map_or(String::new(), |t| format!(" (about {} GB)", t.size_gb));
    steps.push(step(
        "Now only one row is left:",
        format!("Your drive shows 'Unallocated Space'{left}."),
    ));
    steps.push(step(
        "Select this row and click 'Next'.",
        "Windows installs itself now.",
    ));

    let tip = (known && cfg.has_similar_sized_drives()).then(|| "Two of your drives have almost the same size. Unplug the one you keep before installing, then nothing can be mixed up.".into());
    GuideSection {
        title: format!("Choose the Drive for {os}"),
        kind: GuideStepKind::Drives,
        warning: Some(warning),
        steps,
        tip,
        help: Vec::new(),
    }
}

fn finish_section(cfg: &SetupConfig) -> GuideSection {
    let mut steps = vec![step(
        "Leave the USB stick plugged in",
        "until you see 'Your PC is ready'. Windows restarts a few times.",
    )];
    match &cfg.windows.account_mode {
        AccountMode::MicrosoftAccount => {
            steps.push(step("", "Sign in with your Microsoft account when asked."));
        }
        AccountMode::LocalAccount {
            require_password_change_at_next_login: true,
            ..
        } => steps.push(step("", "Choose your password when Windows asks for it.")),
        AccountMode::LocalAccount { .. } => {}
    }
    GuideSection {
        title: "Lean Back, Setup Runs by Itself".into(),
        kind: GuideStepKind::Finish,
        warning: None,
        steps,
        tip: None,
        help: HELP.to_vec(),
    }
}

fn render_plain_text(title: &str, hint: &str, sections: &[GuideSection]) -> String {
    let mut out = format!("====================================================================\n  {title}\n====================================================================\n{hint}\n\n");
    for (n, s) in sections.iter().enumerate() {
        let h = format!("{}. {}", n + 1, s.title);
        let _ = writeln!(out, "{h}\n{}", "-".repeat(h.chars().count().min(68)));
        if let Some(w) = &s.warning {
            let _ = writeln!(out, "  !! {w}\n");
        }
        for (i, step) in s.steps.iter().enumerate() {
            let _ = writeln!(out, "  {}. {step}", i + 1);
        }
        if let Some(tip) = &s.tip {
            let _ = writeln!(out, "\n  Tip: {tip}");
        }
        if !s.help.is_empty() {
            let _ = writeln!(out, "\n  {HELP_TITLE}");
            for h in &s.help {
                let _ = writeln!(out, "  - {} {}", h.problem, h.fix);
            }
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
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let g = generate_guide(&cfg, &cat, None);
        assert_eq!(g.sections.len(), 4);
        for s in [
            "1. Back Up Important Files",
            "'UEFI'",
            "Do not touch 'WIN_SETUP'. This is your USB stick",
            "If something stops",
            "choose 'Windows Boot Manager'",
            "click 'Try again'",
        ] {
            assert!(g.plain_text.contains(s), "missing {s}");
        }
        assert!(g.html.contains("<!DOCTYPE html>"));
        // Calm guide: no separate warning block
        assert!(!g.plain_text.contains("Important Notes"));
        assert!(!g.html.contains("Important Notes"));
    }

    #[test]
    fn html_guide_has_icons_illustrations_and_print_styles() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.disk_install_plan = vec![
            plan_entry(
                "Samsung SSD 990 PRO 4TB",
                3726,
                DiskGuideAction::InstallWindows,
            ),
            plan_entry(
                "Samsung SSD 850 EVO 500GB",
                465,
                DiskGuideAction::KeepUntouched,
            ),
        ];
        let html = generate_guide(&cfg, &cat, None).html;
        assert!(
            html.matches("<svg").count() >= 7 + HELP.len(),
            "icons + illustrations expected"
        );
        assert!(html.contains("@media print"));
        // One-screen photo view: same page, opened with the `photo` class
        let g = generate_guide(&cfg, &cat, None);
        assert!(!g.html.contains("<body class=\"photo\">"));
        assert!(g.photo_html().contains("<body class=\"photo\">"));
        assert!(g.html.contains("id=\"pv\""));
        assert!(html.contains("UEFI:"));
        // Drive illustration shows the real sizes with clear labels
        for s in ["3726 GB", "465 GB", "WINDOWS GOES HERE", "DO NOT TOUCH"] {
            assert!(html.contains(s), "missing {s}");
        }
        // Self-contained: no external resources
        assert!(!html.contains("http://") && !html.contains("https://"));
    }

    #[test]
    fn drive_steps_use_gb_sizes_and_tip_for_equal_sizes() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.disk_install_plan = vec![
            plan_entry(
                "Samsung SSD 990 PRO 4TB",
                3726,
                DiskGuideAction::InstallWindows,
            ),
            plan_entry(
                "Samsung SSD 850 EVO 500GB",
                465,
                DiskGuideAction::KeepUntouched,
            ),
            plan_entry("Old HDD", 931, DiskGuideAction::WipeAlso),
        ];

        let d = generate_guide(&cfg, &cat, None).plain_text;
        for s in [
            "about 3726 GB. Remember its number",
            "also the small ones",
            "Also leave the ~465 GB drive alone",
            "Also empty ~931 GB:",
            "'Unallocated Space' (about 3726 GB)",
        ] {
            assert!(d.contains(s), "missing {s}");
        }
        assert!(!d.contains("Samsung SSD 990 PRO 4TB"));
        assert!(!d.contains("almost the same size"));

        // With a single drive, its number is no guesswork.
        let mut single = cfg.clone();
        single.disk_install_plan.truncate(1);
        let d = generate_guide(&single, &cat, None).plain_text;
        assert!(d.contains("usually called 'Disk 0'") && !d.contains("Also leave"));

        cfg.disk_install_plan.push(plan_entry(
            "Crucial MX500",
            465,
            DiskGuideAction::KeepUntouched,
        ));
        let ambig = generate_guide(&cfg, &cat, None).plain_text;
        assert!(ambig.contains("alone: ~465 GB, ~465 GB."));
        assert!(ambig.contains("almost the same size"));
        assert!(ambig.contains("Unplug the one you keep"));
    }

    #[test]
    fn next_sign_in_password_is_explained_in_finish_steps() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.windows.account_mode = AccountMode::LocalAccount {
            username: "Max".into(),
            display_name: "Max".into(),
            password: String::new(),
            require_password_change_at_next_login: true,
        };
        let fin = generate_guide(&cfg, &cat, None).plain_text;
        assert!(fin.contains("Choose your password when Windows asks"));

        cfg.windows.account_mode = AccountMode::MicrosoftAccount;
        let fin_msa = generate_guide(&cfg, &cat, None).plain_text;
        assert!(fin_msa.contains("Sign in with your Microsoft account"));
        assert!(!fin_msa.contains("Choose your password"));
    }

    #[test]
    fn boot_step_shows_the_name_of_the_stick() {
        let cat = CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let mut stick = UsbDriveInfo {
            disk_number: 1,
            friendly_name: "VendorC ProdurtCode".into(),
            serial_number: String::new(),
            unique_id: String::new(),
            size_bytes: 1 << 35,
            drive_letters: Vec::new(),
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable: true,
            media_type: String::new(),
            firmware_version: "3.20".into(),
        };
        // Exactly as photographed on an HP Omen
        assert_eq!(
            boot_entry(Some(&stick), true).line,
            "USB Hard Drive(UEFI) - VendorC ProdurtCode 3.20"
        );
        let g = generate_guide(&cfg, &cat, Some(&stick));
        assert!(g.plain_text.contains("'VendorC ProdurtCode'"));
        assert!(g.html.contains("UEFI: VendorC ProdurtCode 3.20"));

        stick.friendly_name = "USB Drive".into();
        let g = generate_guide(&cfg, &cat, Some(&stick));
        assert!(g.html.contains("UEFI: Your USB Stick"));
    }

    #[test]
    fn guide_is_english_for_every_windows_language() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.windows.ui_language = "de-DE".into();
        let g = generate_guide(&cfg, &cat, None);
        for s in ["Disk 0", "Delete Partition", "Unallocated Space", "Next"] {
            assert!(g.plain_text.contains(s) && g.html.contains(s), "{s}");
        }
        assert!(!g.html.contains("Daten"));
        cfg.windows.ui_language = "en-US".into();
        assert_eq!(g.html, generate_guide(&cfg, &cat, None).html);
    }
}
