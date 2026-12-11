//! Styled, self-contained HTML version of the reinstall guide: numbered step cards with line
//! icons, key caps for hotkeys, and drawn (language-neutral) illustrations of the boot menu,
//! the drive list in Windows Setup, and the finished Bootstick window. Prints cleanly.

use super::{escape_html, GuideKeys, GuideSection, GuideStepKind};
use crate::model::config::{DiskGuideAction, SetupConfig, TargetScope};

const CSS: &str = r#"
  :root { --blue:#2563eb; --blue-soft:#eff5ff; --green:#16a34a; --green-soft:#ecfdf3; --red:#dc2626; --red-soft:#fef2f2;
          --amber:#b45309; --amber-soft:#fff7e6; --ink:#0f172a; --muted:#5b6474; --line:#e3e8f0; --bg:#f4f6fb; }
  * { box-sizing: border-box; }
  body { margin:0; background:var(--bg); color:var(--ink); font-family:'Segoe UI', system-ui, sans-serif; line-height:1.55; }
  .wrap { max-width:860px; margin:0 auto; padding:28px 20px 40px; }
  .hero { background:linear-gradient(135deg,#1d4ed8 0%,#2563eb 55%,#3b82f6 100%); color:#fff; border-radius:18px; padding:26px 28px; box-shadow:0 10px 30px rgba(37,99,235,.25); }
  .hero-top { display:flex; gap:16px; align-items:center; }
  .hero-logo { width:54px; height:54px; flex:none; background:rgba(255,255,255,.16); border-radius:14px; display:flex; align-items:center; justify-content:center; }
  .eyebrow { font-size:12px; letter-spacing:.12em; text-transform:uppercase; opacity:.85; font-weight:600; }
  h1 { margin:2px 0 2px; font-size:25px; line-height:1.25; }
  .hero p { margin:0; opacity:.9; font-size:14px; }
  .keys { display:flex; flex-wrap:wrap; gap:10px; margin-top:18px; }
  .keychip { background:rgba(255,255,255,.14); border:1px solid rgba(255,255,255,.28); border-radius:12px; padding:9px 14px; font-size:14px; }
  .keychip b { display:block; font-size:11px; letter-spacing:.08em; text-transform:uppercase; opacity:.8; font-weight:600; margin-bottom:2px; }
  .keychip kbd { background:#fff; color:#1d4ed8; }
  kbd { display:inline-block; min-width:26px; padding:1px 8px; margin:0 2px; border-radius:6px; border:1px solid #c7d2e3; border-bottom-width:3px;
        background:#fff; color:#1e293b; font:600 13px 'Segoe UI', system-ui, sans-serif; text-align:center; }
  .step { display:flex; gap:18px; background:#fff; border:1px solid var(--line); border-radius:16px; padding:22px 24px; margin-top:18px; box-shadow:0 2px 8px rgba(15,23,42,.04); page-break-inside:avoid; }
  .num { flex:none; width:40px; height:40px; border-radius:50%; color:#fff; font-weight:700; font-size:18px; display:flex; align-items:center; justify-content:center; }
  .k-backup .num { background:#7c3aed; } .k-boot .num { background:var(--blue); } .k-drives .num { background:#ea580c; } .k-finish .num { background:var(--green); }
  .body { flex:1; min-width:0; }
  .head { display:flex; align-items:center; gap:10px; }
  .head svg { flex:none; }
  h2 { margin:0; font-size:19px; }
  ol.steps { margin:12px 0 0; padding:0; list-style:none; counter-reset:s; }
  ol.steps li { counter-increment:s; position:relative; padding:6px 0 6px 34px; font-size:14.5px; }
  ol.steps li::before { content:counter(s); position:absolute; left:0; top:7px; width:22px; height:22px; border-radius:50%; background:#eef2f7; color:#475569; font-size:12px; font-weight:700; display:flex; align-items:center; justify-content:center; }
  .tag { display:inline-block; font-size:11.5px; font-weight:700; letter-spacing:.04em; border-radius:999px; padding:1px 9px; margin-right:6px; vertical-align:1px; }
  .tag.install { background:var(--green-soft); color:var(--green); border:1px solid #bbe7c9; }
  .tag.keep { background:#f1f5f9; color:#475569; border:1px solid #d8e0ea; }
  .tag.wipe { background:var(--red-soft); color:var(--red); border:1px solid #f6c9c9; }
  .tag.tip { background:var(--amber-soft); color:var(--amber); border:1px solid #f3dcae; }
  figure { margin:16px 0 0; }
  figure svg { width:100%; height:auto; display:block; max-width:600px; }
  figcaption { font-size:12px; color:var(--muted); margin-top:6px; }
  footer { text-align:center; color:var(--muted); font-size:12px; margin-top:26px; }
  @media print {
    body { background:#fff; }
    .wrap { padding:0; }
    .hero { box-shadow:none; -webkit-print-color-adjust:exact; print-color-adjust:exact; }
    .step { box-shadow:none; }
    .num, .tag, kbd, figure svg { -webkit-print-color-adjust:exact; print-color-adjust:exact; }
  }
"#;

pub(super) fn render(title: &str, keys: &GuideKeys, sections: &[GuideSection], config: &SetupConfig) -> String {
    let mut out = String::with_capacity(24 * 1024);
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str(&format!("<title>{}</title>\n<style>{CSS}</style>\n</head>\n<body>\n<div class=\"wrap\">\n", escape_html(title)));

    // Hero header with key caps
    out.push_str("<header class=\"hero\"><div class=\"hero-top\"><div class=\"hero-logo\">");
    out.push_str(ICON_USB_WHITE);
    out.push_str("</div><div><div class=\"eyebrow\">Bootstick Maker</div>");
    out.push_str(&format!("<h1>{}</h1>", escape_html(title)));
    out.push_str(&format!(
        "<p>{} simple steps · about 30–60 minutes · keep this page handy (phone or printout)</p>",
        sections.len()
    ));
    out.push_str("</div></div><div class=\"keys\">");
    out.push_str(&format!(
        "<div class=\"keychip\"><b>Boot Menu</b>{}</div>",
        keycaps(&keys.boot_menu)
    ));
    if let Some(bios) = &keys.bios {
        out.push_str(&format!("<div class=\"keychip\"><b>BIOS / UEFI</b>{}</div>", keycaps(bios)));
    }
    out.push_str("</div></header>\n");

    for (n, sec) in sections.iter().enumerate() {
        let (class, icon) = match sec.kind {
            GuideStepKind::Backup => ("k-backup", ICON_BACKUP),
            GuideStepKind::Boot => ("k-boot", ICON_BOOT),
            GuideStepKind::Drives => ("k-drives", ICON_DRIVE),
            GuideStepKind::Finish => ("k-finish", ICON_DONE),
        };
        out.push_str(&format!(
            "<section class=\"step {class}\"><div class=\"num\">{}</div><div class=\"body\"><div class=\"head\">{icon}<h2>{}</h2></div><ol class=\"steps\">",
            n + 1,
            escape_html(&sec.title)
        ));
        for step in &sec.steps {
            out.push_str(&format!("<li>{}</li>", step_html(step)));
        }
        out.push_str("</ol>");
        let (svg, caption) = match sec.kind {
            GuideStepKind::Backup => (illus_backup(), "Your files go to a USB drive or the cloud first."),
            GuideStepKind::Boot => (illus_boot_menu(), "Example Boot Menu — the look differs per PC, the 'UEFI:' entry is what counts."),
            GuideStepKind::Drives => (illus_drives(config), "Drawn example of the drive list in Windows Setup with your drive sizes."),
            GuideStepKind::Finish => (illus_finish(), "The Bootstick window when everything is done."),
        };
        out.push_str(&format!(
            "<figure>{svg}<figcaption>{}</figcaption></figure></div></section>\n",
            escape_html(caption)
        ));
    }

    out.push_str("<footer>Created with Bootstick Maker · Illustrations are simplified drawings</footer>\n</div>\n</body>\n</html>");
    out
}

/// Escapes text and wraps hotkey words (F1–F12, Esc, Del, Enter) in `<kbd>`.
fn keycaps(text: &str) -> String {
    let mut out = String::new();
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let core: String = word.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let lead: String = word.chars().take_while(|c| !c.is_ascii_alphanumeric()).collect();
        let trail: String = word
            .chars()
            .rev()
            .take_while(|c| !c.is_ascii_alphanumeric())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if is_hotkey(&core) && lead.len() + core.len() + trail.len() == word.len() {
            out.push_str(&escape_html(&lead));
            out.push_str(&format!("<kbd>{}</kbd>", escape_html(&core)));
            out.push_str(&escape_html(&trail));
        } else {
            out.push_str(&escape_html(word));
        }
    }
    out
}

fn is_hotkey(word: &str) -> bool {
    let upper = word.to_ascii_uppercase();
    matches!(upper.as_str(), "ESC" | "DEL" | "ENTER")
        || (upper.starts_with('F')
            && upper[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)))
}

/// Turns a step into HTML: highlighted label pills for drive actions and tips, key caps for keys.
fn step_html(step: &str) -> String {
    const LABELS: [(&str, &str); 4] = [
        ("INSTALL HERE", "install"),
        ("DO NOT TOUCH", "keep"),
        ("WIPE", "wipe"),
        ("Tip", "tip"),
    ];
    for (label, class) in LABELS {
        if let Some(rest) = step.strip_prefix(label) {
            // "INSTALL HERE (~3726 GB): ..." / "Tip: ..."
            if let Some((head, tail)) = rest.split_once(':') {
                return format!(
                    "<span class=\"tag {class}\">{}{}</span>{}",
                    escape_html(label),
                    escape_html(head),
                    keycaps(tail.trim_start())
                );
            }
        }
    }
    keycaps(step)
}

// ---------------------------------------------------------------- icons (24px line icons)

const ICON_USB_WHITE: &str = r##"<svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="7" y="9" width="10" height="13" rx="2"/><path d="M9 9V3h6v6"/><path d="M11 5h.01M13 5h.01"/><circle cx="12" cy="15.5" r="1.6" fill="#fff"/></svg>"##;
const ICON_BACKUP: &str = r##"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#7c3aed" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 10v6M9.5 13.5 12 16l2.5-2.5"/></svg>"##;
const ICON_BOOT: &str = r##"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#2563eb" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v9"/><path d="M6.3 7.5a8 8 0 1 0 11.4 0"/></svg>"##;
const ICON_DRIVE: &str = r##"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#ea580c" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="6" width="18" height="12" rx="2.5"/><path d="M7 12h7"/><circle cx="17" cy="12" r="1.2" fill="#ea580c"/></svg>"##;
const ICON_DONE: &str = r##"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="#16a34a" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="m8 12.5 2.7 2.7L16.5 9.5"/></svg>"##;

// ---------------------------------------------------------------- illustrations

fn illus_backup() -> String {
    r##"<svg viewBox="0 0 600 150" font-family="Segoe UI, sans-serif">
  <rect x="0" y="0" width="600" height="150" rx="14" fill="#f6f3ff"/>
  <g transform="translate(60,32)">
    <path d="M0 14a8 8 0 0 1 8-8h26l10 10h46a8 8 0 0 1 8 8v52a8 8 0 0 1-8 8H8a8 8 0 0 1-8-8z" fill="#c4b5fd"/>
    <text x="49" y="108" text-anchor="middle" font-size="13" fill="#4c1d95">Your files</text>
  </g>
  <g fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-dasharray="2 9"><path d="M190 75h170"/></g>
  <path d="M352 64l14 11-14 11" fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>
  <g transform="translate(400,40)">
    <rect x="0" y="0" width="64" height="76" rx="10" fill="#7c3aed"/>
    <rect x="12" y="12" width="40" height="8" rx="4" fill="#ddd6fe"/>
    <circle cx="32" cy="52" r="8" fill="#ddd6fe"/>
    <text x="32" y="100" text-anchor="middle" font-size="13" fill="#4c1d95">External drive</text>
  </g>
  <g transform="translate(500,46)">
    <path d="M18 54h46a16 16 0 0 0 0-32 22 22 0 0 0-42-6 16 16 0 0 0-4 38z" fill="#ddd6fe" stroke="#7c3aed" stroke-width="2.5"/>
    <text x="40" y="94" text-anchor="middle" font-size="13" fill="#4c1d95">or cloud</text>
  </g>
</svg>"##
        .to_string()
}

fn illus_boot_menu() -> String {
    r##"<svg viewBox="0 0 600 230" font-family="Consolas, Segoe UI, monospace">
  <rect x="0" y="0" width="600" height="230" rx="14" fill="#0b1220"/>
  <text x="34" y="44" font-size="15" fill="#cbd5e1">Please select boot device:</text>
  <rect x="30" y="62" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/>
  <text x="46" y="84" font-size="15" fill="#94a3b8">Windows Boot Manager (Your SSD)</text>
  <rect x="30" y="104" width="540" height="34" rx="6" fill="#2563eb"/>
  <text x="46" y="126" font-size="15" fill="#ffffff" font-weight="bold">UEFI: Your USB Stick</text>
  <path d="M548 114l-12 7 12 7z" fill="#ffffff"/>
  <rect x="30" y="146" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/>
  <text x="46" y="168" font-size="15" fill="#94a3b8">Enter Setup</text>
  <text x="34" y="210" font-size="13" fill="#64748b">↑ ↓ to move · Enter to select</text>
</svg>"##
        .to_string()
}

fn illus_drives(config: &SetupConfig) -> String {
    // (size label, badge text, badge kind)
    let rows: Vec<(String, &str, &str)> = if config.target_scope == TargetScope::ThisPc
        && !config.disk_install_plan.is_empty()
    {
        config
            .disk_install_plan
            .iter()
            .map(|d| {
                let (badge, kind) = match d.action {
                    DiskGuideAction::InstallWindows => ("INSTALL HERE", "install"),
                    DiskGuideAction::KeepUntouched => ("DO NOT TOUCH", "keep"),
                    DiskGuideAction::WipeAlso => ("WIPE", "wipe"),
                };
                (format!("~{} GB", d.size_gb), badge, kind)
            })
            .collect()
    } else {
        vec![
            ("Your Windows drive".to_string(), "INSTALL HERE", "install"),
            ("Other data drive".to_string(), "DO NOT TOUCH", "keep"),
        ]
    };

    let row_h = 46.0;
    let top = 92.0;
    let height = top + rows.len() as f64 * (row_h + 8.0) + 70.0;
    let mut svg = format!(
        r##"<svg viewBox="0 0 600 {height}" font-family="Segoe UI, sans-serif">
  <rect x="0.5" y="0.5" width="599" height="{h1}" rx="14" fill="#ffffff" stroke="#d8e0ea"/>
  <rect x="0.5" y="0.5" width="599" height="36" rx="14" fill="#eef2f7"/>
  <rect x="0.5" y="22" width="599" height="15" fill="#eef2f7"/>
  <text x="20" y="24" font-size="13" fill="#475569">Windows 11 Setup</text>
  <text x="20" y="70" font-size="18" fill="#1d4ed8">Where do you want to install Windows?</text>
"##,
        h1 = height - 1.0
    );
    for (i, (size, badge, kind)) in rows.iter().enumerate() {
        let y = top + i as f64 * (row_h + 8.0);
        let (fill, stroke, badge_fill, badge_text) = match *kind {
            "install" => ("#ecfdf3", "#16a34a", "#16a34a", "#ffffff"),
            "wipe" => ("#fef2f2", "#dc2626", "#dc2626", "#ffffff"),
            _ => ("#f8fafc", "#d8e0ea", "#e2e8f0", "#475569"),
        };
        let label = if *kind == "install" || *kind == "wipe" {
            "Unallocated Space"
        } else {
            "Partition (keep)"
        };
        svg.push_str(&format!(
            r##"  <rect x="20" y="{y}" width="560" height="{row_h}" rx="9" fill="{fill}" stroke="{stroke}" stroke-width="{sw}"/>
  <rect x="34" y="{iy}" width="26" height="18" rx="4" fill="none" stroke="#64748b" stroke-width="1.6"/>
  <text x="72" y="{ty}" font-size="14" fill="#0f172a">Drive · {label}</text>
  <text x="330" y="{ty}" font-size="14" fill="#0f172a" font-weight="bold">{size}</text>
  <rect x="438" y="{by}" width="128" height="24" rx="12" fill="{badge_fill}"/>
  <text x="502" y="{bty}" font-size="11.5" fill="{badge_text}" text-anchor="middle" font-weight="bold">{badge}</text>
"##,
            sw = if *kind == "keep" { 1.0 } else { 2.0 },
            iy = y + 14.0,
            ty = y + 28.0,
            by = y + 11.0,
            bty = y + 27.0,
            size = escape_html(size),
        ));
    }
    let btn_y = height - 52.0;
    svg.push_str(&format!(
        r##"  <rect x="470" y="{btn_y}" width="110" height="34" rx="6" fill="#2563eb"/>
  <text x="525" y="{t}" font-size="14" fill="#ffffff" text-anchor="middle">Next</text>
  <text x="20" y="{t}" font-size="12.5" fill="#64748b">Delete partitions → select "Unallocated Space" → Next</text>
</svg>"##,
        t = btn_y + 22.0
    ));
    svg
}

fn illus_finish() -> String {
    let mut svg = String::from(
        r##"<svg viewBox="0 0 600 272" font-family="Segoe UI, sans-serif">
  <rect x="0" y="0" width="600" height="272" rx="14" fill="#111827"/>
  <text x="26" y="40" font-size="17" fill="#f1f5f9" font-weight="bold">Bootstick — Automatic PC Setup</text>
  <rect x="26" y="56" width="548" height="12" rx="6" fill="#16a34a"/>
"##,
    );
    let rows = [
        "Restore point & undo script",
        "Drivers",
        "Your apps",
        "Privacy & tweaks",
    ];
    for (i, row) in rows.iter().enumerate() {
        let y = 86 + i * 36;
        svg.push_str(&format!(
            r##"  <rect x="26" y="{y}" width="548" height="28" rx="6" fill="#1f2937"/>
  <text x="40" y="{t}" font-size="13" fill="#4ade80" font-family="Consolas, monospace">[OK]</text>
  <text x="88" y="{t}" font-size="13.5" fill="#e5e7eb">{row}</text>
"##,
            t = y + 19,
        ));
    }
    svg.push_str(
        r##"  <circle cx="40" cy="248" r="9" fill="#16a34a"/>
  <path d="m35.5 248 3 3 6-6" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
  <text x="58" y="253" font-size="14" fill="#4ade80" font-weight="bold">Setup completed — you can unplug the USB stick</text>
</svg>"##,
    );
    svg
}
