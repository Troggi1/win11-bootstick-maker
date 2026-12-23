//! Desktop GUI entry point for Bootstick Maker (`BootstickMaker.exe`), built with `eframe`/`wgpu` (DX12).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod views;

pub(crate) use bootstick_ui::{icons, theme, widgets};

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let (mut args, mut profile, mut consume) = (std::env::args().skip(1), None, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--profile" => profile = args.next().map(PathBuf::from),
            "--consume-profile" => consume = true,
            _ => {}
        }
    }

    // Configure wgpu to use DirectX 12 exclusively (never falling back to Windows' legacy OpenGL 1.1
    // software renderer) with `PowerPreference::None` so Windows' built-in WARP software adapter
    // ("Microsoft Basic Render Driver") remains eligible on PCs/VMs without GPU drivers.
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew {
        supported_backends,
        power_preference,
        ..
    } = &mut wgpu_options.wgpu_setup
    {
        *supported_backends = eframe::egui_wgpu::wgpu::Backends::DX12;
        *power_preference = eframe::egui_wgpu::wgpu::PowerPreference::None;
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([900.0, 620.0])
            .with_title("Bootstick Maker — Windows 11 Setup")
            .with_icon(build_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Bootstick Maker",
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            Ok(Box::new(app::BootstickApp::new(profile, consume)))
        }),
    )
}

/// Colors of the USB stick icon: `[bg, border, metal, pin, body, led]`.
const ICON_COLORS: [[u8; 4]; 6] = [
    [18, 30, 50, 255],
    [56, 189, 248, 255],
    [205, 220, 238, 255],
    [35, 48, 68, 255],
    [30, 82, 134, 255],
    [125, 228, 255, 255],
];

/// Draws the window icon in 256x256 so Windows can scale it down cleanly for title bar & taskbar.
fn build_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: bootstick_core::system::render_usb_icon_rgba(256, ICON_COLORS),
        width: 256,
        height: 256,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICO_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/icons/bootstick.ico"
    );

    /// Builds the `.ico` for the exe files; every size is drawn separately so small ones stay crisp.
    fn build_ico() -> Vec<u8> {
        let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
        let (mut dir, mut data) = (vec![0u8, 0, 1, 0, sizes.len() as u8, 0], Vec::new());
        for size in sizes {
            let mut png = std::io::Cursor::new(Vec::new());
            let rgba = bootstick_core::system::render_usb_icon_rgba(size, ICON_COLORS);
            image::RgbaImage::from_raw(size, size, rgba)
                .unwrap()
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let png = png.into_inner();
            // Width/height 0 means 256; then palette, reserved, planes, bits per pixel.
            let side = (size % 256) as u8;
            dir.extend([side, side, 0, 0, 1, 0, 32, 0]);
            dir.extend((png.len() as u32).to_le_bytes());
            dir.extend(((6 + sizes.len() * 16 + data.len()) as u32).to_le_bytes());
            data.extend(png);
        }
        dir.extend(data);
        dir
    }

    /// After changing the icon: `cargo test -p bootstick-gui -- --ignored write_ico`
    #[test]
    #[ignore = "rewrites assets/icons/bootstick.ico"]
    fn write_ico() {
        std::fs::write(ICO_PATH, build_ico()).unwrap();
    }

    #[test]
    fn exe_icon_has_all_sizes() {
        let ico = std::fs::read(ICO_PATH).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 10, 0]);
        let sides: Vec<u8> = ico[6..166].chunks(16).map(|e| e[0]).collect();
        assert_eq!(sides, [16, 20, 24, 32, 40, 48, 64, 96, 128, 0]);
    }
}
