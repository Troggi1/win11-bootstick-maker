//! Styled, self-contained HTML version of the reinstall guide: numbered step cards with line
//! icons, key caps for hotkeys, and drawn (language-neutral) illustrations of the boot menu,
//! the drive list in Windows Setup, and the finished Bootstick window. Prints cleanly.

use super::{
    escape_html, BootEntry, GuideKeys, GuideSection, GuideStep, GuideStepKind, HelpIcon, HELP_TITLE,
};
use crate::model::config::{DiskGuideAction, SetupConfig, TargetScope};
use std::fmt::Write;

const CSS: &str = ":root{--b:#2563eb;--g:#16a34a;--r:#dc2626;--a:#b45309;--ink:#0f172a;--m:#5b6474;--l:#e3e8f0}*{box-sizing:border-box}body{margin:0;background:#f4f6fb;color:var(--ink);font-family:'Segoe UI',system-ui,sans-serif;line-height:1.55}.wrap{max-width:860px;margin:0 auto;padding:28px 20px 40px}.hero{background:linear-gradient(135deg,#1d4ed8,#2563eb 55%,#3b82f6);color:#fff;border-radius:18px;padding:26px 28px;box-shadow:0 10px 30px rgba(37,99,235,.25)}.ht{display:flex;gap:16px;align-items:center}.hl{width:54px;height:54px;flex:none;background:rgba(255,255,255,.16);border-radius:14px;display:flex;align-items:center;justify-content:center}.ey{font-size:12px;letter-spacing:.12em;text-transform:uppercase;opacity:.85;font-weight:600}h1{margin:2px 0;font-size:25px;line-height:1.25}.hero p{margin:0;opacity:.9;font-size:14px}.keys{display:flex;flex-wrap:wrap;gap:10px;margin-top:18px}.kc{background:rgba(255,255,255,.14);border:1px solid rgba(255,255,255,.28);border-radius:12px;padding:9px 14px;font-size:14px}.kc b{display:block;font-size:11px;letter-spacing:.08em;text-transform:uppercase;opacity:.8;font-weight:600;margin-bottom:2px}.kc kbd{background:#fff;color:#1d4ed8}kbd{display:inline-block;min-width:26px;padding:1px 8px;margin:0 2px;border-radius:6px;border:1px solid #c7d2e3;border-bottom-width:3px;background:#fff;color:#1e293b;font:600 13px 'Segoe UI',system-ui,sans-serif;text-align:center}.step{display:flex;gap:18px;background:#fff;border:1px solid var(--l);border-radius:16px;padding:22px 24px;margin-top:18px;box-shadow:0 2px 8px rgba(15,23,42,.04);page-break-inside:avoid}.num{flex:none;width:40px;height:40px;border-radius:50%;color:#fff;font-weight:700;font-size:18px;display:flex;align-items:center;justify-content:center}.k0 .num{background:#7c3aed}.k1 .num{background:var(--b)}.k2 .num{background:#ea580c}.k3 .num{background:var(--g)}.body{flex:1;min-width:0}.hd{display:flex;align-items:center;gap:10px}.hd svg{flex:none}h2{margin:0;font-size:19px}ol.s{margin:12px 0 0;padding:0;list-style:none;counter-reset:s}ol.s li{counter-increment:s;position:relative;padding:6px 0 6px 34px;font-size:14.5px}ol.s li::before{content:counter(s);position:absolute;left:0;top:7px;width:22px;height:22px;border-radius:50%;background:#eef2f7;color:#475569;font-size:12px;font-weight:700;display:flex;align-items:center;justify-content:center}.warn{display:flex;gap:10px;align-items:center;margin-top:12px;padding:9px 14px;border-radius:10px;background:#c2410c;color:#fff;font-size:14.5px;font-weight:600}.warn svg{flex:none}.one{margin:12px 0 0;font-size:14.5px}.tip{margin:14px 0 0;padding:10px 14px;border-radius:10px;background:#fff7e6;font-size:14px}.help{margin-top:18px}.help h3{margin:0 0 8px;font-size:15px}.hg{display:grid;grid-template-columns:1fr 1fr;gap:10px}.hc{display:flex;gap:11px;padding:11px 13px;border:1px solid var(--l);border-radius:12px;background:#f8fafc;font-size:13.5px;line-height:1.45}.hc:last-child:nth-child(odd){grid-column:1/-1}.hc i{flex:none;width:32px;height:32px;border-radius:9px;background:#fff1e0;display:flex;align-items:center;justify-content:center}.hc b{display:block}.hc span{color:#475569}figure{margin:16px 0 0}figure svg{width:100%;height:auto;display:block;max-width:600px}figcaption{font-size:12px;color:var(--m);margin-top:6px}footer{text-align:center;color:var(--m);font-size:12px;margin-top:26px}#pv{position:fixed;right:18px;bottom:18px;z-index:9;border:0;border-radius:999px;padding:12px 20px;background:#0f172a;color:#fff;font:600 14px 'Segoe UI',system-ui,sans-serif;cursor:pointer;box-shadow:0 6px 20px rgba(15,23,42,.3)}@media (max-width:700px){#pv{display:none}.hg{grid-template-columns:1fr}}@media screen{.photo{overflow:hidden;background:#fff}.photo .wrap{max-width:none;margin:0;padding:10px;transform-origin:0 0}.photo .hero{padding:12px 18px;border-radius:12px;box-shadow:none;display:flex;justify-content:space-between;align-items:center;gap:16px}.photo .hero p,.photo .ey,.photo .k0 figure,.photo figcaption,.photo footer{display:none}.photo .keys{margin:0;flex-wrap:nowrap}.photo h1{font-size:21px}.photo main{columns:2;column-gap:10px;margin-top:10px}.photo .step{break-inside:avoid;margin:0 0 10px;padding:12px 14px;gap:12px;border-radius:12px;box-shadow:none}.photo ol.s{margin-top:4px}.photo ol.s li{padding:3px 0 3px 30px;line-height:1.4}.photo ol.s li::before{top:3px}.photo .warn{margin-top:6px;padding:6px 12px}.photo .one{margin-top:6px}.photo .tip{margin-top:6px;padding:6px 12px}.photo .help{margin-top:9px}.photo .help h3{margin-bottom:6px}.photo .hg{gap:7px}.photo .hc{padding:8px 10px;line-height:1.38}.photo figure{margin-top:8px}.photo figure svg{max-width:400px}.photo .k2 .body{display:grid;grid-template-columns:minmax(0,1fr) 47%;grid-template-rows:auto auto auto 1fr;column-gap:14px}.photo .k2 .hd,.photo .k2 .warn{grid-column:1/-1}.photo .k2 .tip{align-self:start}.photo .k2 figure{grid-column:2;grid-row:3/span 2}.photo .k2 figure svg{max-width:none}.photo #pv{opacity:.25;padding:6px 12px;right:8px;bottom:8px}.photo #pv:hover{opacity:1}}@media print{#pv{display:none}.wrap{width:auto!important;transform:none!important}body{background:#fff}.wrap{padding:0}.hero,.step{box-shadow:none}.hero,.num,.warn,.tip,.hc,.hc i,kbd,figure svg{-webkit-print-color-adjust:exact;print-color-adjust:exact}}";

/// Toggles the one-screen photo view and scales the whole guide to the largest size that still
/// fits the window (`z` = zoom; a larger zoom means a narrower and therefore taller layout).
const PHOTO_JS: &str = "(function(){var b=document.body,w=document.querySelector('.wrap'),p=document.getElementById('pv');function fit(){var on=b.classList.contains('photo');p.textContent=on?'Close':'Photo for my phone';w.style.width=w.style.transform='';if(!on)return;scrollTo(0,0);var W=document.documentElement.clientWidth,H=innerHeight,lo=.2,hi=4;function set(z){w.style.width=W/z+'px';w.style.transform='scale('+z+')'}for(var i=0;i<16;i++){var z=(lo+hi)/2;set(z);if(w.offsetHeight*z<=H&&w.scrollWidth<=w.offsetWidth)lo=z;else hi=z}set(lo)}p.onclick=function(){b.classList.toggle('photo');fit()};addEventListener('keydown',function(e){if(e.key=='Escape'){b.classList.remove('photo');fit()}});addEventListener('resize',fit);fit()})()";

/// Renders a 24x24 viewBox stroke icon SVG at the given pixel size and color.
fn svg_icon(sz: u8, col: &str, body: &str) -> String {
    format!(
        r##"<svg width="{sz}" height="{sz}" viewBox="0 0 24 24" fill="none" stroke="{col}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
    )
}

/// Renders the complete self-contained HTML reinstall guide with inline CSS and SVG drawings.
pub(super) fn render(
    title: &str,
    keys: &GuideKeys,
    boot: &BootEntry,
    sections: &[GuideSection],
    config: &SetupConfig,
) -> String {
    let mut out = String::with_capacity(16 * 1024);
    let et = escape_html(title);
    let usb = svg_icon(
        30,
        "#fff",
        r##"<rect x="7" y="9" width="10" height="13" rx="2"/><path d="M9 9V3h6v6M11 5h.01M13 5h.01"/><circle cx="12" cy="15.5" r="1.6" fill="#fff"/>"##,
    );
    // Hero header with key caps
    let _ = write!(out, "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{et}</title><style>{CSS}</style></head><body><div class=\"wrap\"><header class=\"hero\"><div class=\"ht\"><div class=\"hl\">{usb}</div><div><div class=\"ey\">Bootstick Maker</div><h1>{et}</h1><p>{} simple steps · about 30–60 minutes</p></div></div><div class=\"keys\"><div class=\"kc\"><b>Boot Menu</b>{}</div>", sections.len(), keycaps(&keys.boot_menu));
    if let Some(bios) = &keys.bios {
        let _ = write!(
            out,
            "<div class=\"kc\"><b>BIOS / UEFI</b>{}</div>",
            keycaps(bios)
        );
    }
    out.push_str("</div></header>\n<main>");

    for (n, sec) in sections.iter().enumerate() {
        let (cls, icon, picture) = match sec.kind {
            GuideStepKind::Backup => (
                "k0",
                svg_icon(
                    26,
                    "#7c3aed",
                    r##"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9.5 13.5 12 16l2.5-2.5"/>"##,
                ),
                Some((
                    ILLUS_BACKUP.to_string(),
                    "Your files go to a USB drive or the cloud first.",
                )),
            ),
            GuideStepKind::Boot => (
                "k1",
                svg_icon(
                    26,
                    "#2563eb",
                    r##"<path d="M12 3v9M6.3 7.5a8 8 0 1 0 11.4 0"/>"##,
                ),
                Some((illus_boot_menu(boot), "It may look different on your PC.")),
            ),
            GuideStepKind::Drives => (
                "k2",
                svg_icon(
                    26,
                    "#ea580c",
                    r##"<rect x="3" y="6" width="18" height="12" rx="2.5"/><path d="M7 12h7"/><circle cx="17" cy="12" r="1.2" fill="#ea580c"/>"##,
                ),
                Some((
                    illus_drives(config, &boot.stick_size),
                    "Your drives in Windows Setup. The numbers can be different on your PC.",
                )),
            ),
            GuideStepKind::Finish => (
                "k3",
                svg_icon(
                    26,
                    "#16a34a",
                    r##"<circle cx="12" cy="12" r="9"/><path d="m8 12.5 2.7 2.7L16.5 9.5"/>"##,
                ),
                None,
            ),
        };
        let _ = write!(out, "<section class=\"step {cls}\"><div class=\"num\">{}</div><div class=\"body\"><div class=\"hd\">{icon}<h2>{}</h2></div>", n + 1, escape_html(&sec.title));
        if let Some(w) = &sec.warning {
            let sign = svg_icon(
                22,
                "#fff",
                r##"<path d="M12 3.5 2.5 20h19zM12 10v4.5M12 17.2v.1"/>"##,
            );
            let _ = write!(
                out,
                "<div class=\"warn\">{sign}<span>{}</span></div>",
                escape_html(w)
            );
        }
        if let [only] = sec.steps.as_slice() {
            let _ = write!(out, "<p class=\"one\">{}</p>", step_html(only));
        } else {
            out.push_str("<ol class=\"s\">");
            for step in &sec.steps {
                let _ = write!(out, "<li>{}</li>", step_html(step));
            }
            out.push_str("</ol>");
        }
        if let Some(tip) = &sec.tip {
            let _ = write!(
                out,
                "<div class=\"tip\"><b>Tip:</b> {}</div>",
                escape_html(tip)
            );
        }
        if !sec.help.is_empty() {
            let _ = write!(
                out,
                "<div class=\"help\"><h3>{HELP_TITLE}</h3><div class=\"hg\">"
            );
            for h in &sec.help {
                let _ = write!(
                    out,
                    "<div class=\"hc\"><i>{}</i><div><b>{}</b><span>{}</span></div></div>",
                    help_icon(h.icon),
                    escape_html(h.problem),
                    escape_html(h.fix)
                );
            }
            out.push_str("</div></div>");
        }
        if let Some((svg, cap)) = picture {
            let _ = write!(
                out,
                "<figure>{svg}<figcaption>{}</figcaption></figure>",
                escape_html(cap)
            );
        }
        out.push_str("</div></section>\n");
    }
    let _ = write!(out, "</main><footer>Created with Bootstick Maker</footer></div><button id=\"pv\" type=\"button\">Photo for my phone</button><script>{PHOTO_JS}</script></body></html>");
    out
}

/// Escapes text and wraps hotkey words (F1–F12, Esc, Del, Enter) in `<kbd>`.
fn keycaps(text: &str) -> String {
    text.split(' ')
        .map(|w| {
            if let (Some(s), Some(e)) = (
                w.find(|c: char| c.is_ascii_alphanumeric()),
                w.rfind(|c: char| c.is_ascii_alphanumeric()).map(|i| i + 1),
            ) {
                let core = &w[s..e];
                let u = core.to_ascii_uppercase();
                if core.chars().all(|c| c.is_ascii_alphanumeric())
                    && (matches!(u.as_str(), "ESC" | "DEL" | "ENTER")
                        || (u.starts_with('F')
                            && u[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n))))
                {
                    return format!(
                        "{}<kbd>{}</kbd>{}",
                        escape_html(&w[..s]),
                        escape_html(core),
                        escape_html(&w[e..])
                    );
                }
            }
            escape_html(w)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn help_icon(icon: HelpIcon) -> String {
    let body = match icon {
        HelpIcon::Repeat => r##"<path d="M20 11a8 8 0 1 0-2.3 6.2M20 4.5V11h-6.5"/>"##,
        HelpIcon::Clock => r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 7v5l3.2 2"/>"##,
        HelpIcon::Power => r##"<path d="M12 3v8M6.3 7a8 8 0 1 0 11.4 0"/>"##,
        HelpIcon::Window => {
            r##"<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M3 9.5h18M6.5 7.3h.01M9 7.3h.01"/>"##
        }
        HelpIcon::Wifi => {
            r##"<path d="M3 9.5a13 13 0 0 1 18 0M6.3 13a8.2 8.2 0 0 1 11.4 0M9.4 16.4a3.8 3.8 0 0 1 5.2 0M12 19.6h.01"/>"##
        }
    };
    svg_icon(20, "#c2410c", body)
}

/// Bold lead, then the text with key caps for keys.
fn step_html(step: &GuideStep) -> String {
    if step.lead.is_empty() {
        keycaps(&step.text)
    } else {
        format!("<b>{}</b> {}", escape_html(&step.lead), keycaps(&step.text))
    }
}

// ---------------------------------------------------------------- illustrations

const ILLUS_BACKUP: &str = r##"<svg viewBox="0 0 600 150" font-family="Segoe UI,sans-serif"><rect width="600" height="150" rx="14" fill="#f6f3ff"/><g transform="translate(60,32)"><path d="M0 14a8 8 0 0 1 8-8h26l10 10h46a8 8 0 0 1 8 8v52a8 8 0 0 1-8 8H8a8 8 0 0 1-8-8z" fill="#c4b5fd"/><text x="49" y="108" text-anchor="middle" font-size="13" fill="#4c1d95">Your files</text></g><path d="M190 75h170" fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-dasharray="2 9"/><path d="M352 64l14 11-14 11" fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/><g transform="translate(400,40)"><rect width="64" height="76" rx="10" fill="#7c3aed"/><rect x="12" y="12" width="40" height="8" rx="4" fill="#ddd6fe"/><circle cx="32" cy="52" r="8" fill="#ddd6fe"/><text x="32" y="100" text-anchor="middle" font-size="13" fill="#4c1d95">External drive</text></g><g transform="translate(500,46)"><path d="M18 54h46a16 16 0 0 0 0-32 22 22 0 0 0-42-6 16 16 0 0 0-4 38z" fill="#ddd6fe" stroke="#7c3aed" stroke-width="2.5"/><text x="40" y="94" text-anchor="middle" font-size="13" fill="#4c1d95">or cloud</text></g></svg>"##;
fn illus_boot_menu(boot: &BootEntry) -> String {
    // Long names get smaller letters, so that they stay inside the row.
    let size = (840 / boot.line.chars().count().max(1)).clamp(9, 15);
    format!(
        r##"<svg viewBox="0 0 600 230" font-family="Consolas,Segoe UI,monospace"><rect width="600" height="230" rx="14" fill="#0b1220"/><text x="34" y="44" font-size="15" fill="#cbd5e1">Please select boot device:</text><rect x="30" y="62" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/><text x="46" y="84" font-size="15" fill="#94a3b8">{}</text><rect x="30" y="104" width="540" height="34" rx="6" fill="#2563eb"/><text x="46" y="126" font-size="{size}" fill="#fff" font-weight="bold">{}</text><path d="M548 114l-12 7 12 7z" fill="#fff"/><rect x="30" y="146" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/><text x="46" y="168" font-size="15" fill="#94a3b8">Enter Setup</text><text x="34" y="210" font-size="13" fill="#64748b">↑ ↓ to move · Enter to select</text></svg>"##,
        escape_html(boot.windows),
        escape_html(&boot.line)
    )
}

/// Rows of the drive list as Windows Setup shows them: first with the old partitions, then the one
/// row that is left.
fn illus_drives(cfg: &SetupConfig, stick_size: &str) -> String {
    let mut plan: Vec<(DiskGuideAction, String)> = if cfg.target_scope == TargetScope::ThisPc {
        cfg.disk_install_plan
            .iter()
            .map(|d| (d.action, format!("~{} GB", d.size_gb)))
            .collect()
    } else {
        Vec::new()
    };
    if plan.is_empty() {
        plan = vec![
            (DiskGuideAction::InstallWindows, "your drive".into()),
            (DiskGuideAction::KeepUntouched, "other drive".into()),
        ];
    }

    let mut svg = String::new();
    let mut y = 0;
    let mut row = |y: i32, name: String, size: &str, badge: &str| {
        let (fill, line, badge_fill) = match badge {
            "WINDOWS GOES HERE" => ("#ecfdf3", "#16a34a", "#15803d"),
            "DELETE" => ("#fef2f2", "#f6c9c9", "#dc2626"),
            _ => ("#f8fafc", "#d8e0ea", "#475569"),
        };
        let _ = write!(
            svg,
            r##"<rect x="20" y="{y}" width="560" height="32" rx="7" fill="{fill}" stroke="{line}"/><text x="34" y="{t}" font-size="14" fill="#0f172a">{}</text><text x="418" y="{t}" font-size="14" fill="#0f172a" text-anchor="end" font-weight="bold">{}</text><rect x="430" y="{}" width="142" height="20" rx="10" fill="{badge_fill}"/><text x="501" y="{}" font-size="11.5" fill="#fff" text-anchor="middle" font-weight="bold">{badge}</text>"##,
            escape_html(&name),
            escape_html(size),
            y + 6,
            y + 20,
            t = y + 21,
        );
    };
    let mut result = None;
    let first = 86;
    for (n, (action, size)) in plan.iter().enumerate() {
        let part = |p: u8| format!("Disk {n} Partition {p}");
        let rows = match action {
            DiskGuideAction::InstallWindows => {
                result = Some((format!("Disk {n} Unallocated Space"), size));
                vec![
                    (part(1), "100 MB", "DELETE"),
                    (part(2), size.as_str(), "DELETE"),
                    (part(3), "900 MB", "DELETE"),
                ]
            }
            DiskGuideAction::KeepUntouched => vec![(part(1), size.as_str(), "DO NOT TOUCH")],
            DiskGuideAction::WipeAlso => vec![(part(1), size.as_str(), "DELETE")],
        };
        for (name, size, badge) in rows {
            row(first + y, name, size, badge);
            y += 37;
        }
    }
    let stick = format!("Disk {} Partition 1: WIN_SETUP", plan.len());
    row(first + y, stick, stick_size, "DO NOT TOUCH");
    y += 37;
    let after = first + y + 24;
    if let Some((name, size)) = result {
        row(after + 10, name, size, "WINDOWS GOES HERE");
    }
    let next = after + 56;
    let h = next + 46;
    format!(
        r##"<svg viewBox="0 0 600 {h}" font-family="Segoe UI,sans-serif"><rect x=".5" y=".5" width="599" height="{}" rx="14" fill="#fff" stroke="#d8e0ea"/><rect x=".5" y=".5" width="599" height="36" rx="14" fill="#eef2f7"/><rect x=".5" y="22" width="599" height="15" fill="#eef2f7"/><text x="20" y="24" font-size="13" fill="#475569">Windows 11 Setup</text><text x="20" y="68" font-size="15" fill="#1d4ed8" font-weight="bold">A. Click each red row, then "Delete Partition"</text>{svg}<text x="20" y="{after}" font-size="15" fill="#1d4ed8" font-weight="bold">B. Select the green row, then "Next"</text><rect x="470" y="{next}" width="110" height="32" rx="6" fill="#2563eb"/><text x="525" y="{}" font-size="14" fill="#fff" text-anchor="middle">Next</text></svg>"##,
        h - 1,
        next + 21,
    )
}
