//! Styled, self-contained HTML version of the reinstall guide: numbered step cards with line
//! icons, key caps for hotkeys, and drawn (language-neutral) illustrations of the boot menu,
//! the drive list in Windows Setup, and the finished Bootstick window. Prints cleanly.

use super::{escape_html, GuideKeys, GuideSection, GuideStepKind};
use crate::model::config::{DiskGuideAction, SetupConfig, TargetScope};
use std::fmt::Write;

const CSS: &str = ":root{--b:#2563eb;--g:#16a34a;--r:#dc2626;--a:#b45309;--ink:#0f172a;--m:#5b6474;--l:#e3e8f0}*{box-sizing:border-box}body{margin:0;background:#f4f6fb;color:var(--ink);font-family:'Segoe UI',system-ui,sans-serif;line-height:1.55}.wrap{max-width:860px;margin:0 auto;padding:28px 20px 40px}.hero{background:linear-gradient(135deg,#1d4ed8,#2563eb 55%,#3b82f6);color:#fff;border-radius:18px;padding:26px 28px;box-shadow:0 10px 30px rgba(37,99,235,.25)}.ht{display:flex;gap:16px;align-items:center}.hl{width:54px;height:54px;flex:none;background:rgba(255,255,255,.16);border-radius:14px;display:flex;align-items:center;justify-content:center}.ey{font-size:12px;letter-spacing:.12em;text-transform:uppercase;opacity:.85;font-weight:600}h1{margin:2px 0;font-size:25px;line-height:1.25}.hero p{margin:0;opacity:.9;font-size:14px}.keys{display:flex;flex-wrap:wrap;gap:10px;margin-top:18px}.kc{background:rgba(255,255,255,.14);border:1px solid rgba(255,255,255,.28);border-radius:12px;padding:9px 14px;font-size:14px}.kc b{display:block;font-size:11px;letter-spacing:.08em;text-transform:uppercase;opacity:.8;font-weight:600;margin-bottom:2px}.kc kbd{background:#fff;color:#1d4ed8}kbd{display:inline-block;min-width:26px;padding:1px 8px;margin:0 2px;border-radius:6px;border:1px solid #c7d2e3;border-bottom-width:3px;background:#fff;color:#1e293b;font:600 13px 'Segoe UI',system-ui,sans-serif;text-align:center}.step{display:flex;gap:18px;background:#fff;border:1px solid var(--l);border-radius:16px;padding:22px 24px;margin-top:18px;box-shadow:0 2px 8px rgba(15,23,42,.04);page-break-inside:avoid}.num{flex:none;width:40px;height:40px;border-radius:50%;color:#fff;font-weight:700;font-size:18px;display:flex;align-items:center;justify-content:center}.k0 .num{background:#7c3aed}.k1 .num{background:var(--b)}.k2 .num{background:#ea580c}.k3 .num{background:var(--g)}.body{flex:1;min-width:0}.hd{display:flex;align-items:center;gap:10px}.hd svg{flex:none}h2{margin:0;font-size:19px}ol.s{margin:12px 0 0;padding:0;list-style:none;counter-reset:s}ol.s li{counter-increment:s;position:relative;padding:6px 0 6px 34px;font-size:14.5px}ol.s li::before{content:counter(s);position:absolute;left:0;top:7px;width:22px;height:22px;border-radius:50%;background:#eef2f7;color:#475569;font-size:12px;font-weight:700;display:flex;align-items:center;justify-content:center}.tag{display:inline-block;font-size:11.5px;font-weight:700;letter-spacing:.04em;border-radius:999px;padding:1px 9px;margin-right:6px;vertical-align:1px}.tag.i{background:#ecfdf3;color:var(--g);border:1px solid #bbe7c9}.tag.k{background:#f1f5f9;color:#475569;border:1px solid #d8e0ea}.tag.w{background:#fef2f2;color:var(--r);border:1px solid #f6c9c9}.tag.t{background:#fff7e6;color:var(--a);border:1px solid #f3dcae}figure{margin:16px 0 0}figure svg{width:100%;height:auto;display:block;max-width:600px}figcaption{font-size:12px;color:var(--m);margin-top:6px}footer{text-align:center;color:var(--m);font-size:12px;margin-top:26px}#pv{position:fixed;right:18px;bottom:18px;z-index:9;border:0;border-radius:999px;padding:12px 20px;background:#0f172a;color:#fff;font:600 14px 'Segoe UI',system-ui,sans-serif;cursor:pointer;box-shadow:0 6px 20px rgba(15,23,42,.3)}@media (max-width:700px){#pv{display:none}}@media screen{.photo{overflow:hidden;background:#fff}.photo .wrap{max-width:none;margin:0;padding:10px;transform-origin:0 0}.photo .hero{padding:12px 18px;border-radius:12px;box-shadow:none;display:flex;justify-content:space-between;align-items:center;gap:16px}.photo .hero p,.photo .ey,.photo .k0 figure,.photo .k3 figure,.photo figcaption,.photo footer{display:none}.photo .keys{margin:0;flex-wrap:nowrap}.photo h1{font-size:21px}.photo main{columns:2;column-gap:10px;margin-top:10px}.photo .step{break-inside:avoid;margin:0 0 10px;padding:12px 14px;gap:12px;border-radius:12px;box-shadow:none}.photo ol.s{margin-top:4px}.photo ol.s li{padding:3px 0 3px 30px;line-height:1.4}.photo ol.s li::before{top:3px}.photo figure{margin-top:8px}.photo figure svg{max-width:400px}.photo #pv{opacity:.25;padding:6px 12px;right:8px;bottom:8px}.photo #pv:hover{opacity:1}}@media print{#pv{display:none}.wrap{width:auto!important;transform:none!important}body{background:#fff}.wrap{padding:0}.hero,.step{box-shadow:none}.hero,.num,.tag,kbd,figure svg{-webkit-print-color-adjust:exact;print-color-adjust:exact}}";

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
        let (cls, icon, svg, cap) = match sec.kind {
            GuideStepKind::Backup => (
                "k0",
                svg_icon(
                    26,
                    "#7c3aed",
                    r##"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9.5 13.5 12 16l2.5-2.5"/>"##,
                ),
                ILLUS_BACKUP.to_string(),
                "Your files go to a USB drive or the cloud first.",
            ),
            GuideStepKind::Boot => (
                "k1",
                svg_icon(
                    26,
                    "#2563eb",
                    r##"<path d="M12 3v9M6.3 7.5a8 8 0 1 0 11.4 0"/>"##,
                ),
                ILLUS_BOOT_MENU.to_string(),
                "It may look different on your PC.",
            ),
            GuideStepKind::Drives => (
                "k2",
                svg_icon(
                    26,
                    "#ea580c",
                    r##"<rect x="3" y="6" width="18" height="12" rx="2.5"/><path d="M7 12h7"/><circle cx="17" cy="12" r="1.2" fill="#ea580c"/>"##,
                ),
                illus_drives(config),
                "Your drives in Windows Setup.",
            ),
            GuideStepKind::Finish => (
                "k3",
                svg_icon(
                    26,
                    "#16a34a",
                    r##"<circle cx="12" cy="12" r="9"/><path d="m8 12.5 2.7 2.7L16.5 9.5"/>"##,
                ),
                illus_finish(),
                "The Bootstick window when everything is done.",
            ),
        };
        let _ = write!(out, "<section class=\"step {cls}\"><div class=\"num\">{}</div><div class=\"body\"><div class=\"hd\">{icon}<h2>{}</h2></div><ol class=\"s\">", n + 1, escape_html(&sec.title));
        for step in &sec.steps {
            let _ = write!(out, "<li>{}</li>", step_html(step));
        }
        let _ = writeln!(
            out,
            "</ol><figure>{svg}<figcaption>{}</figcaption></figure></div></section>",
            escape_html(cap)
        );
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

/// Turns a step into HTML: highlighted label pills for drive actions and tips, key caps for keys.
fn step_html(step: &str) -> String {
    for (lbl, cls) in [
        ("INSTALL HERE", "i"),
        ("DO NOT TOUCH", "k"),
        ("WIPE", "w"),
        ("Tip", "t"),
    ] {
        // Matches prefixes like "INSTALL HERE (~3726 GB): ..." or "Tip: ..."
        if let Some((head, tail)) = step.strip_prefix(lbl).and_then(|r| r.split_once(':')) {
            return format!(
                "<span class=\"tag {cls}\">{}{}</span>{}",
                escape_html(lbl),
                escape_html(head),
                keycaps(tail.trim_start())
            );
        }
    }
    keycaps(step)
}

// ---------------------------------------------------------------- illustrations

const ILLUS_BACKUP: &str = r##"<svg viewBox="0 0 600 150" font-family="Segoe UI,sans-serif"><rect width="600" height="150" rx="14" fill="#f6f3ff"/><g transform="translate(60,32)"><path d="M0 14a8 8 0 0 1 8-8h26l10 10h46a8 8 0 0 1 8 8v52a8 8 0 0 1-8 8H8a8 8 0 0 1-8-8z" fill="#c4b5fd"/><text x="49" y="108" text-anchor="middle" font-size="13" fill="#4c1d95">Your files</text></g><path d="M190 75h170" fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-dasharray="2 9"/><path d="M352 64l14 11-14 11" fill="none" stroke="#7c3aed" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/><g transform="translate(400,40)"><rect width="64" height="76" rx="10" fill="#7c3aed"/><rect x="12" y="12" width="40" height="8" rx="4" fill="#ddd6fe"/><circle cx="32" cy="52" r="8" fill="#ddd6fe"/><text x="32" y="100" text-anchor="middle" font-size="13" fill="#4c1d95">External drive</text></g><g transform="translate(500,46)"><path d="M18 54h46a16 16 0 0 0 0-32 22 22 0 0 0-42-6 16 16 0 0 0-4 38z" fill="#ddd6fe" stroke="#7c3aed" stroke-width="2.5"/><text x="40" y="94" text-anchor="middle" font-size="13" fill="#4c1d95">or cloud</text></g></svg>"##;
const ILLUS_BOOT_MENU: &str = r##"<svg viewBox="0 0 600 230" font-family="Consolas,Segoe UI,monospace"><rect width="600" height="230" rx="14" fill="#0b1220"/><text x="34" y="44" font-size="15" fill="#cbd5e1">Please select boot device:</text><rect x="30" y="62" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/><text x="46" y="84" font-size="15" fill="#94a3b8">Windows Boot Manager (Your SSD)</text><rect x="30" y="104" width="540" height="34" rx="6" fill="#2563eb"/><text x="46" y="126" font-size="15" fill="#fff" font-weight="bold">UEFI: Your USB Stick</text><path d="M548 114l-12 7 12 7z" fill="#fff"/><rect x="30" y="146" width="540" height="34" rx="6" fill="none" stroke="#1e293b"/><text x="46" y="168" font-size="15" fill="#94a3b8">Enter Setup</text><text x="34" y="210" font-size="13" fill="#64748b">↑ ↓ to move · Enter to select</text></svg>"##;

fn illus_drives(cfg: &SetupConfig) -> String {
    // (size label, badge text, badge kind: 0 = install, 1 = keep, 2 = wipe)
    let rows: Vec<(String, &str, u8)> = if cfg.target_scope == TargetScope::ThisPc
        && !cfg.disk_install_plan.is_empty()
    {
        cfg.disk_install_plan
            .iter()
            .map(|d| match d.action {
                DiskGuideAction::InstallWindows => {
                    (format!("~{} GB", d.size_gb), "INSTALL HERE", 0)
                }
                DiskGuideAction::KeepUntouched => (format!("~{} GB", d.size_gb), "DO NOT TOUCH", 1),
                DiskGuideAction::WipeAlso => (format!("~{} GB", d.size_gb), "WIPE", 2),
            })
            .collect()
    } else {
        vec![
            ("Your Windows drive".into(), "INSTALL HERE", 0),
            ("Other data drive".into(), "DO NOT TOUCH", 1),
        ]
    };

    let h = 162.0 + rows.len() as f64 * 54.0;
    let mut svg = format!(
        r##"<svg viewBox="0 0 600 {h}" font-family="Segoe UI,sans-serif"><rect x=".5" y=".5" width="599" height="{}" rx="14" fill="#fff" stroke="#d8e0ea"/><rect x=".5" y=".5" width="599" height="36" rx="14" fill="#eef2f7"/><rect x=".5" y="22" width="599" height="15" fill="#eef2f7"/><text x="20" y="24" font-size="13" fill="#475569">Windows 11 Setup</text><text x="20" y="70" font-size="18" fill="#1d4ed8">Where do you want to install Windows?</text>"##,
        h - 1.0
    );
    for (i, (sz, badge, k)) in rows.iter().enumerate() {
        let y = 92.0 + i as f64 * 54.0;
        let (fill, st, bf, bt, lbl, sw) = match k {
            0 => (
                "#ecfdf3",
                "#16a34a",
                "#16a34a",
                "#fff",
                "Unallocated Space",
                2,
            ),
            2 => (
                "#fef2f2",
                "#dc2626",
                "#dc2626",
                "#fff",
                "Unallocated Space",
                2,
            ),
            _ => (
                "#f8fafc",
                "#d8e0ea",
                "#e2e8f0",
                "#475569",
                "Partition (keep)",
                1,
            ),
        };
        let _ = write!(
            svg,
            r##"<rect x="20" y="{y}" width="560" height="46" rx="9" fill="{fill}" stroke="{st}" stroke-width="{sw}"/><rect x="34" y="{}" width="26" height="18" rx="4" fill="none" stroke="#64748b" stroke-width="1.6"/><text x="72" y="{}" font-size="14" fill="#0f172a">Drive · {lbl}</text><text x="426" y="{}" font-size="14" fill="#0f172a" text-anchor="end" font-weight="bold">{}</text><rect x="438" y="{}" width="128" height="24" rx="12" fill="{bf}"/><text x="502" y="{}" font-size="11.5" fill="{bt}" text-anchor="middle" font-weight="bold">{badge}</text>"##,
            y + 14.0,
            y + 28.0,
            y + 28.0,
            escape_html(sz),
            y + 11.0,
            y + 27.0
        );
    }
    let by = h - 52.0;
    let _ = write!(
        svg,
        r##"<rect x="470" y="{by}" width="110" height="34" rx="6" fill="#2563eb"/><text x="525" y="{t}" font-size="14" fill="#fff" text-anchor="middle">Next</text><text x="20" y="{t}" font-size="12.5" fill="#64748b">Delete partitions → select "Unallocated Space" → Next</text></svg>"##,
        t = by + 22.0
    );
    svg
}

fn illus_finish() -> String {
    let mut svg = String::from(
        r##"<svg viewBox="0 0 600 272" font-family="Segoe UI,sans-serif"><rect width="600" height="272" rx="14" fill="#111827"/><text x="26" y="40" font-size="17" fill="#f1f5f9" font-weight="bold">Bootstick — Automatic PC Setup</text><rect x="26" y="56" width="548" height="12" rx="6" fill="#16a34a"/>"##,
    );
    for (i, row) in [
        "Restore point & undo script",
        "Drivers",
        "Your apps",
        "Privacy & tweaks",
    ]
    .iter()
    .enumerate()
    {
        let y = 86 + i * 36;
        let _ = write!(
            svg,
            r##"<rect x="26" y="{y}" width="548" height="28" rx="6" fill="#1f2937"/><text x="40" y="{t}" font-size="13" fill="#4ade80" font-family="Consolas,monospace">[OK]</text><text x="88" y="{t}" font-size="13.5" fill="#e5e7eb">{row}</text>"##,
            t = y + 19
        );
    }
    svg.push_str(r##"<circle cx="40" cy="248" r="9" fill="#16a34a"/><path d="m35.5 248 3 3 6-6" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><text x="58" y="253" font-size="14" fill="#4ade80" font-weight="bold">Your PC is ready — you can unplug the USB stick</text></svg>"##);
    svg
}
