//! Desktop GUI entry point for Bootstick Maker (`BootstickMaker.exe`), built with `eframe`/`wgpu` (DX12).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod icons;
mod theme;
mod views;
mod widgets;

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

/// Procedurally generates the 32x32 RGBA USB Bootstick icon for the Windows title bar & taskbar.
fn build_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: bootstick_core::system::render_usb_icon_rgba([
            [18, 30, 50, 255],
            [56, 189, 248, 255],
            [205, 220, 238, 255],
            [35, 48, 68, 255],
            [30, 82, 134, 255],
            [125, 228, 255, 255],
        ]),
        width: 32,
        height: 32,
    }
}
