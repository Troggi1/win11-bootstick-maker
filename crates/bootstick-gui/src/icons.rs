use std::collections::HashMap;

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Rounding, Stroke, TextureHandle, TextureOptions, Vec2};

struct LoadedIcon {
    texture: TextureHandle,
    needs_light_backing: bool,
}

/// Lazily decodes embedded ~1 KB app PNG icons into GPU textures and provides crisp
/// custom-painted vector fallbacks for apps without an embedded PNG (Spotify, Opera GX, NVIDIA App, FanControl).
#[derive(Default)]
pub struct IconCache {
    textures: HashMap<String, Option<LoadedIcon>>,
}

impl IconCache {
    pub fn show_app_icon(&mut self, ui: &mut egui::Ui, app_id: &str, app_name: &str, size: f32) {
        if let Some(loaded) = self.get_or_load(ui.ctx(), app_id) {
            let tex_id = loaded.texture.id();
            let needs_backing = loaded.needs_light_backing;
            if needs_backing {
                // Dark silhouettes (like GOG Galaxy or 7-Zip) get a subtle frosted light pill
                // so they stay crisp and instantly recognizable on our dark midnight cards.
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    Rounding::same(4.0),
                    Color32::from_rgba_unmultiplied(226, 234, 246, 230),
                );
                egui::Image::new((tex_id, Vec2::splat(size - 3.0)))
                    .rounding(Rounding::same(2.5))
                    .paint_at(ui, rect.shrink(1.5));
            } else {
                ui.add(
                    egui::Image::new((tex_id, Vec2::splat(size)))
                        .rounding(Rounding::same(3.0)),
                );
            }
            return;
        }

        // Crisp custom vector fallback so every single app has a recognizable icon
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        paint_fallback_icon(ui.painter(), rect, app_id, app_name);
    }

    fn get_or_load(&mut self, ctx: &egui::Context, app_id: &str) -> Option<&LoadedIcon> {
        if !self.textures.contains_key(app_id) {
            let loaded = embedded_icon_bytes(app_id).and_then(|bytes| {
                let img = image::load_from_memory(bytes).ok()?.to_rgba8();
                let (w, h) = img.dimensions();
                let raw = img.as_raw();

                // Measure average perceived luminance of visible pixels so very dark icons
                // automatically receive a clean light backing on our dark cards.
                let mut lum_sum = 0.0f64;
                let mut visible_px = 0u64;
                for px in raw.as_chunks::<4>().0 {
                    if px[3] > 60 {
                        lum_sum += 0.299 * px[0] as f64
                            + 0.587 * px[1] as f64
                            + 0.114 * px[2] as f64;
                        visible_px += 1;
                    }
                }
                let avg_lum = if visible_px > 0 {
                    lum_sum / visible_px as f64
                } else {
                    128.0
                };

                let color_img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], raw);
                let texture = ctx.load_texture(
                    format!("app_icon_{app_id}"),
                    color_img,
                    TextureOptions::LINEAR,
                );
                Some(LoadedIcon {
                    texture,
                    needs_light_backing: avg_lum < 72.0,
                })
            });
            self.textures.insert(app_id.to_string(), loaded);
        }
        self.textures.get(app_id).and_then(|opt| opt.as_ref())
    }
}

fn embedded_icon_bytes(app_id: &str) -> Option<&'static [u8]> {
    Some(match app_id {
        "firefox" => include_bytes!("../../../assets/icons/firefox.png"),
        "brave" => include_bytes!("../../../assets/icons/brave.png"),
        "chrome" => include_bytes!("../../../assets/icons/chrome.png"),
        "vivaldi" => include_bytes!("../../../assets/icons/vivaldi.png"),
        "librewolf" => include_bytes!("../../../assets/icons/librewolf.png"),
        "mullvad-browser" => include_bytes!("../../../assets/icons/mullvad-browser.png"),
        "zen-browser" => include_bytes!("../../../assets/icons/zen-browser.png"),
        "tor-browser" => include_bytes!("../../../assets/icons/tor-browser.png"),
        "steam" => include_bytes!("../../../assets/icons/steam.png"),
        "battlenet" => include_bytes!("../../../assets/icons/battlenet.png"),
        "epic-games" => include_bytes!("../../../assets/icons/epic-games.png"),
        "gog-galaxy" => include_bytes!("../../../assets/icons/gog-galaxy.png"),
        "ea-app" => include_bytes!("../../../assets/icons/ea-app.png"),
        "ubisoft-connect" => include_bytes!("../../../assets/icons/ubisoft-connect.png"),
        "playnite" => include_bytes!("../../../assets/icons/playnite.png"),
        "discord" => include_bytes!("../../../assets/icons/discord.png"),
        "whatsapp" => include_bytes!("../../../assets/icons/whatsapp.png"),
        "telegram" => include_bytes!("../../../assets/icons/telegram.png"),
        "signal" => include_bytes!("../../../assets/icons/signal.png"),
        "thunderbird" => include_bytes!("../../../assets/icons/thunderbird.png"),
        "proton-mail" => include_bytes!("../../../assets/icons/proton-mail.png"),
        "zoom" => include_bytes!("../../../assets/icons/zoom.png"),
        "7zip" => include_bytes!("../../../assets/icons/7zip.png"),
        "winrar" => include_bytes!("../../../assets/icons/winrar.png"),
        "pdf24" => include_bytes!("../../../assets/icons/pdf24.png"),
        "revo-uninstaller" => include_bytes!("../../../assets/icons/revo-uninstaller.png"),
        "powertoys" => include_bytes!("../../../assets/icons/powertoys.png"),
        "everything" => include_bytes!("../../../assets/icons/everything.png"),
        "notepadpp" => include_bytes!("../../../assets/icons/notepadpp.png"),
        "sharex" => include_bytes!("../../../assets/icons/sharex.png"),
        "wiztree" => include_bytes!("../../../assets/icons/wiztree.png"),
        "localsend" => include_bytes!("../../../assets/icons/localsend.png"),
        "nextcloud-desktop" => include_bytes!("../../../assets/icons/nextcloud-desktop.png"),
        "syncthing" => include_bytes!("../../../assets/icons/syncthing.png"),
        "bitwarden" => include_bytes!("../../../assets/icons/bitwarden.png"),
        "keepassxc" => include_bytes!("../../../assets/icons/keepassxc.png"),
        "proton-pass" => include_bytes!("../../../assets/icons/proton-pass.png"),
        "proton-drive" => include_bytes!("../../../assets/icons/proton-drive.png"),
        "ente-auth" => include_bytes!("../../../assets/icons/ente-auth.png"),
        "proton-vpn" => include_bytes!("../../../assets/icons/proton-vpn.png"),
        "mullvad-vpn" => include_bytes!("../../../assets/icons/mullvad-vpn.png"),
        "wireguard" => include_bytes!("../../../assets/icons/wireguard.png"),
        "vlc" => include_bytes!("../../../assets/icons/vlc.png"),
        "obs" => include_bytes!("../../../assets/icons/obs.png"),
        "paintnet" => include_bytes!("../../../assets/icons/paintnet.png"),
        "gimp" => include_bytes!("../../../assets/icons/gimp.png"),
        "audacity" => include_bytes!("../../../assets/icons/audacity.png"),
        "handbrake" => include_bytes!("../../../assets/icons/handbrake.png"),
        "blender" => include_bytes!("../../../assets/icons/blender.png"),
        "libreoffice" => include_bytes!("../../../assets/icons/libreoffice.png"),
        "onlyoffice" => include_bytes!("../../../assets/icons/onlyoffice.png"),
        "sumatrapdf" => include_bytes!("../../../assets/icons/sumatrapdf.png"),
        "adobe-reader" => include_bytes!("../../../assets/icons/adobe-reader.png"),
        "obsidian" => include_bytes!("../../../assets/icons/obsidian.png"),
        "vcredist-x64" => include_bytes!("../../../assets/icons/vcredist-x64.png"),
        "hwinfo" => include_bytes!("../../../assets/icons/hwinfo.png"),
        "cpuz" => include_bytes!("../../../assets/icons/cpuz.png"),
        "crystaldiskinfo" => include_bytes!("../../../assets/icons/crystaldiskinfo.png"),
        "msi-afterburner" => include_bytes!("../../../assets/icons/msi-afterburner.png"),
        "vscode" => include_bytes!("../../../assets/icons/vscode.png"),
        "git" => include_bytes!("../../../assets/icons/git.png"),
        "windows-terminal" => include_bytes!("../../../assets/icons/windows-terminal.png"),
        "python3" => include_bytes!("../../../assets/icons/python3.png"),
        "nodejs-lts" => include_bytes!("../../../assets/icons/nodejs-lts.png"),
        _ => return None,
    })
}

fn paint_fallback_icon(painter: &egui::Painter, rect: Rect, app_id: &str, app_name: &str) {
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.46;

    match app_id {
        "spotify" => {
            // Iconic Spotify green circle with 3 crisp curved-look bars
            painter.circle_filled(center, r, Color32::from_rgb(30, 215, 96));
            let dark = Color32::from_rgb(16, 24, 20);
            for (dy, half_w) in [(-0.28, 0.56), (0.0, 0.46), (0.28, 0.36)] {
                let y = center.y + r * dy;
                painter.line_segment(
                    [
                        Pos2::new(center.x - r * half_w, y),
                        Pos2::new(center.x + r * half_w, y - r * 0.08),
                    ],
                    Stroke::new(1.7_f32, dark),
                );
            }
        }
        "operagx" => {
            // Opera GX crimson ring
            painter.circle_filled(center, r, Color32::from_rgb(24, 18, 32));
            painter.circle_stroke(center, r * 0.72, Stroke::new(2.8_f32, Color32::from_rgb(250, 30, 78)));
        }
        "nvidia-app" => {
            // NVIDIA bright green rounded badge with stylized N
            painter.rect_filled(rect.shrink(1.0), Rounding::same(4.0), Color32::from_rgb(118, 185, 0));
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                "NV",
                egui::FontId::proportional(rect.height() * 0.46),
                Color32::from_rgb(12, 20, 10),
            );
        }
        "fancontrol" => {
            // FanControl cyan rotor badge
            painter.circle_filled(center, r, Color32::from_rgb(20, 52, 74));
            painter.circle_stroke(center, r, Stroke::new(1.2_f32, Color32::from_rgb(56, 189, 248)));
            for angle in [0.0_f32, 2.094, 4.188] {
                let end = Pos2::new(
                    center.x + angle.cos() * r * 0.7,
                    center.y + angle.sin() * r * 0.7,
                );
                painter.line_segment([center, end], Stroke::new(2.0_f32, Color32::from_rgb(125, 224, 255)));
            }
            painter.circle_filled(center, r * 0.22, Color32::WHITE);
        }
        "claude-desktop" | "claude-code" | "codex-cli" | "antigravity" | "nanazip" | "malwarebytes" | "qbittorrent" => {
            // Neutral monogram badges (no brand artwork) so these apps stay distinguishable
            let (fill, label) = match app_id {
                "claude-desktop" => (Color32::from_rgb(196, 98, 64), "Cl"),
                "claude-code" => (Color32::from_rgb(196, 98, 64), "CC"),
                "codex-cli" => (Color32::from_rgb(40, 44, 52), "Cx"),
                "nanazip" => (Color32::from_rgb(214, 120, 40), "NZ"),
                "malwarebytes" => (Color32::from_rgb(30, 102, 214), "MB"),
                "qbittorrent" => (Color32::from_rgb(44, 116, 186), "qB"),
                _ => (Color32::from_rgb(52, 98, 196), "AG"),
            };
            painter.rect_filled(rect.shrink(1.0), Rounding::same(4.0), fill);
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(rect.height() * 0.42),
                Color32::WHITE,
            );
        }
        _ => {
            let initial = app_name
                .chars()
                .next()
                .unwrap_or('A')
                .to_ascii_uppercase()
                .to_string();
            painter.rect_filled(rect.shrink(1.0), Rounding::same(4.0), Color32::from_rgb(38, 62, 92));
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                initial,
                egui::FontId::proportional(rect.height() * 0.56),
                Color32::WHITE,
            );
        }
    }
}
