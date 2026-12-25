//! Lazy GPU texture cache for embedded software catalog icons with luminance-based
//! light backing for dark silhouettes and crisp vector/monogram fallbacks.

use crate::theme::{rgb, rnd, stroke};
use eframe::egui::{self, pos2, Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;

/// Lazily decodes embedded ~1 KB app PNG icons into GPU textures and provides crisp
/// custom-painted vector/monogram fallbacks for apps without an embedded PNG.
#[derive(Default)]
pub struct IconCache {
    textures: HashMap<String, Option<(TextureHandle, bool)>>,
}

impl IconCache {
    /// Renders the catalog app icon (embedded PNG texture or painted fallback) at `size × size`.
    pub fn show_app_icon(&mut self, ui: &mut egui::Ui, id: &str, name: &str, size: f32) {
        if let Some((tex, light_bg)) = self.get_or_load(ui.ctx(), id) {
            if *light_bg {
                // Dark silhouettes (like GOG Galaxy or 7-Zip) get a subtle frosted light pill
                // so they stay crisp and instantly recognizable on our dark midnight cards.
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    rnd(4.0),
                    Color32::from_rgba_unmultiplied(226, 234, 246, 230),
                );
                egui::Image::new((tex.id(), Vec2::splat(size - 3.0)))
                    .rounding(rnd(2.5))
                    .paint_at(ui, rect.shrink(1.5));
            } else {
                ui.add(egui::Image::new((tex.id(), Vec2::splat(size))).rounding(rnd(3.0)));
            }
            return;
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        paint_fallback_icon(ui.painter(), rect, id, name);
    }

    fn get_or_load(&mut self, ctx: &egui::Context, id: &str) -> Option<&(TextureHandle, bool)> {
        if !self.textures.contains_key(id) {
            let loaded = embedded_icon_bytes(id).and_then(|bytes| {
                let img = image::load_from_memory(bytes).ok()?.to_rgba8();
                let ((w, h), raw) = (img.dimensions(), img.as_raw());
                // Measure average perceived luminance of visible pixels so very dark icons
                // automatically receive a clean light backing on our dark cards.
                let (sum, vis) = raw.as_chunks::<4>().0.iter().filter(|p| p[3] > 60).fold(
                    (0.0, 0u64),
                    |(s, n), p| {
                        (
                            s + 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64,
                            n + 1,
                        )
                    },
                );
                let tex = ctx.load_texture(
                    format!("app_icon_{id}"),
                    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], raw),
                    TextureOptions::LINEAR,
                );
                Some((tex, vis > 0 && sum / (vis as f64) < 72.0))
            });
            self.textures.insert(id.into(), loaded);
        }
        self.textures.get(id).and_then(Option::as_ref)
    }
}

macro_rules! embedded_icons {
    ($id:expr => $($name:literal),+ $(,)?) => {
        match $id { $($name => Some(include_bytes!(concat!("../../../assets/icons/", $name, ".png"))),)+ _ => None }
    };
}

fn embedded_icon_bytes(id: &str) -> Option<&'static [u8]> {
    embedded_icons!(id =>
        "firefox", "brave", "chrome", "vivaldi", "zen-browser", "tor-browser",
        "steam", "battlenet", "epic-games", "gog-galaxy", "ea-app", "ubisoft-connect",
        "discord", "whatsapp", "telegram", "signal", "thunderbird", "zoom",
        "7zip", "winrar", "pdf24", "revo-uninstaller", "powertoys", "everything", "notepadpp", "sharex",
        "wiztree", "localsend",
        "bitwarden", "keepassxc", "proton-vpn",
        "vlc", "obs", "paintnet", "gimp", "audacity", "handbrake", "blender",
        "libreoffice", "onlyoffice", "adobe-reader", "obsidian",
        "vcredist-x64", "hwinfo", "cpuz", "crystaldiskinfo", "msi-afterburner",
        "vscode", "git", "python3", "nodejs-lts",
    )
}

/// Neutral monogram badges (no brand artwork) so apps without bundled PNGs stay distinguishable.
type Monogram = (&'static str, [u8; 3], &'static str, [u8; 3], f32);
const MONOGRAMS: &[Monogram] = &[
    ("nvidia-app", [118, 185, 0], "NV", [12, 20, 10], 0.46),
    ("claude-desktop", [196, 98, 64], "Cl", [255, 255, 255], 0.42),
    ("claude-code", [196, 98, 64], "CC", [255, 255, 255], 0.42),
    ("codex-cli", [40, 44, 52], "Cx", [255, 255, 255], 0.42),
    ("malwarebytes", [30, 102, 214], "MB", [255, 255, 255], 0.42),
    ("qbittorrent", [44, 116, 186], "qB", [255, 255, 255], 0.42),
    ("antigravity", [52, 98, 196], "AG", [255, 255, 255], 0.42),
    ("riot-client", [209, 54, 57], "R", [255, 255, 255], 0.56),
    ("minecraft", [82, 140, 62], "MC", [255, 255, 255], 0.42),
    ("teams", [80, 89, 201], "T", [255, 255, 255], 0.56),
    ("slack", [74, 21, 75], "S", [255, 255, 255], 0.56),
    ("davinci-resolve", [52, 60, 84], "DR", [255, 255, 255], 0.42),
    ("irfanview", [196, 40, 40], "IV", [255, 255, 255], 0.42),
    ("krita", [186, 72, 160], "Kr", [255, 255, 255], 0.42),
    ("inkscape", [70, 74, 82], "Ik", [255, 255, 255], 0.42),
    ("notion", [236, 236, 234], "N", [28, 30, 34], 0.56),
    ("anki", [38, 120, 190], "A", [255, 255, 255], 0.56),
    ("jdownloader", [226, 160, 32], "JD", [255, 255, 255], 0.42),
    ("google-drive", [30, 142, 84], "GD", [255, 255, 255], 0.42),
    ("dropbox", [0, 97, 255], "Db", [255, 255, 255], 0.42),
    ("filezilla", [190, 24, 24], "FZ", [255, 255, 255], 0.42),
    ("1password", [20, 110, 220], "1P", [255, 255, 255], 0.42),
    ("nordvpn", [62, 95, 255], "NV", [255, 255, 255], 0.42),
    ("amd-adrenalin", [200, 36, 40], "AMD", [255, 255, 255], 0.34),
    ("docker-desktop", [29, 99, 237], "Dk", [255, 255, 255], 0.42),
    ("postman", [240, 96, 48], "Pm", [255, 255, 255], 0.42),
    ("cursor", [44, 46, 52], "Cu", [255, 255, 255], 0.42),
    (
        "jetbrains-toolbox",
        [190, 40, 130],
        "JB",
        [255, 255, 255],
        0.42,
    ),
    ("chatgpt", [16, 140, 112], "GPT", [255, 255, 255], 0.34),
    ("ollama", [232, 232, 230], "Ol", [28, 30, 34], 0.42),
    ("lm-studio", [92, 72, 214], "LM", [255, 255, 255], 0.42),
];

fn paint_fallback_icon(p: &egui::Painter, rect: Rect, id: &str, name: &str) {
    let (c, r) = (rect.center(), rect.width().min(rect.height()) * 0.46);
    match id {
        "spotify" => {
            p.circle_filled(c, r, rgb(30, 215, 96));
            let s = stroke(1.7, rgb(16, 24, 20));
            for (dy, hw) in [(-0.28, 0.56), (0.0, 0.46), (0.28, 0.36)] {
                let y = c.y + r * dy;
                p.line_segment([pos2(c.x - r * hw, y), pos2(c.x + r * hw, y - r * 0.08)], s);
            }
        }
        "operagx" => {
            p.circle_filled(c, r, rgb(24, 18, 32));
            p.circle_stroke(c, r * 0.72, stroke(2.8, rgb(250, 30, 78)));
        }
        "fancontrol" => {
            p.circle_filled(c, r, rgb(20, 52, 74));
            p.circle_stroke(c, r, stroke(1.2, rgb(56, 189, 248)));
            for a in [0.0_f32, 2.094, 4.188] {
                p.line_segment(
                    [c, pos2(c.x + a.cos() * r * 0.7, c.y + a.sin() * r * 0.7)],
                    stroke(2.0, rgb(125, 224, 255)),
                );
            }
            p.circle_filled(c, r * 0.22, Color32::WHITE);
        }
        _ => {
            let (fill, label, fg, sc) = MONOGRAMS
                .iter()
                .find(|(k, ..)| *k == id)
                .map(|(_, b, l, f, s)| {
                    (
                        rgb(b[0], b[1], b[2]),
                        l.to_string(),
                        rgb(f[0], f[1], f[2]),
                        *s,
                    )
                })
                .unwrap_or_else(|| {
                    (
                        rgb(38, 62, 92),
                        name.chars()
                            .next()
                            .unwrap_or('A')
                            .to_ascii_uppercase()
                            .to_string(),
                        Color32::WHITE,
                        0.56,
                    )
                });
            p.rect_filled(rect.shrink(1.0), rnd(4.0), fill);
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(rect.height() * sc),
                fg,
            );
        }
    }
}
