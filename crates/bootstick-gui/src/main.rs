#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod icons;
mod theme;
mod views;
mod widgets;

use std::path::PathBuf;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut initial_profile: Option<PathBuf> = None;
    let mut consume_profile = false;
    while let Some(arg) = args.next() {
        if arg == "--profile" {
            if let Some(p) = args.next() {
                initial_profile = Some(PathBuf::from(p));
            }
        } else if arg == "--consume-profile" {
            consume_profile = true;
        }
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: build_wgpu_options(),
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1060.0, 740.0])
            .with_min_inner_size([860.0, 620.0])
            .with_title("Bootstick Maker — Automated Windows Setup")
            .with_icon(build_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Bootstick Maker",
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            Ok(Box::new(app::BootstickApp::new(initial_profile, consume_profile)))
        }),
    )
}

/// Configures wgpu to use DirectX 12 exclusively (never falling back to Windows' legacy OpenGL 1.1
/// software renderer) with `PowerPreference::None` so Windows' built-in WARP software adapter
/// ("Microsoft Basic Render Driver") remains eligible on PCs/VMs without GPU drivers.
fn build_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{wgpu, WgpuConfiguration, WgpuSetup};
    let mut cfg = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew {
        supported_backends,
        power_preference,
        ..
    } = &mut cfg.wgpu_setup
    {
        *supported_backends = wgpu::Backends::DX12;
        *power_preference = wgpu::PowerPreference::None;
    }
    cfg
}

/// Procedurally generates a crisp 32x32 RGBA USB Bootstick icon for the Windows title bar & taskbar.
fn build_window_icon() -> egui::IconData {
    let w = 32u32;
    let h = 32u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    let set_px = |buf: &mut [u8], x: u32, y: u32, col: [u8; 4]| {
        if x < w && y < h {
            let i = ((y * w + x) * 4) as usize;
            buf[i..i + 4].copy_from_slice(&col);
        }
    };

    // Rounded dark-navy badge background with cyan border
    let bg = [18, 30, 50, 255];
    let border = [56, 189, 248, 255];
    for y in 0..h {
        for x in 0..w {
            let dx = if x < 5 { 5 - x } else { x.saturating_sub(26) };
            let dy = if y < 5 { 5 - y } else { y.saturating_sub(26) };
            let dist2 = dx * dx + dy * dy;
            if dist2 <= 25 {
                let is_edge = x == 0 || y == 0 || x == 31 || y == 31 || dist2 >= 18;
                set_px(&mut rgba, x, y, if is_edge { border } else { bg });
            }
        }
    }

    // Metallic USB plug top (x: 11..21, y: 4..11)
    let metal = [205, 220, 238, 255];
    let pin = [35, 48, 68, 255];
    for y in 4..11 {
        for x in 11..21 {
            let is_pin = (y == 6 || y == 7) && ((x == 13 || x == 14) || (x == 17 || x == 18));
            set_px(&mut rgba, x, y, if is_pin { pin } else { metal });
        }
    }

    // USB body (x: 8..24, y: 11..27) with glowing cyan outline & LED dot
    let body = [30, 82, 134, 255];
    let led = [125, 228, 255, 255];
    for y in 11..27 {
        for x in 8..24 {
            let corner = (y == 11 || y == 26) && (x == 8 || x == 23);
            if corner {
                continue;
            }
            let edge = x == 8 || x == 23 || y == 11 || y == 26;
            let in_led = (14..=17).contains(&x) && (17..=20).contains(&y);
            let col = if in_led {
                led
            } else if edge {
                border
            } else {
                body
            };
            set_px(&mut rgba, x, y, col);
        }
    }

    egui::IconData {
        rgba,
        width: w,
        height: h,
    }
}
