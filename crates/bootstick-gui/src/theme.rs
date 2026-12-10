use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Visuals};

/// Calm, disciplined Windows 11 Fluent / desktop dark palette.
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(17, 21, 29); // #11151d
pub const BG_DEEP: Color32 = Color32::from_rgb(25, 31, 42); // #191f2a (main canvas)
pub const BG_SURFACE: Color32 = Color32::from_rgb(21, 26, 36); // #151a24 (footer / subtle surface)
pub const CARD_BG: Color32 = Color32::from_rgb(33, 41, 56); // #212938 (section panel)
pub const CARD_BG_HOVER: Color32 = Color32::from_rgb(39, 49, 68); // #273144
pub const CARD_BG_SELECTED: Color32 = Color32::from_rgb(29, 45, 70); // #1d2d46
pub const CARD_BORDER: Color32 = Color32::from_rgb(44, 54, 72); // #2c3648 (1px hairline)

/// Single primary Royal Blue brand accent.
pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246); // #3b82f6
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(79, 146, 250); // #4f92fa
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(147, 197, 253); // #93c5fd

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249); // #f1f5f9
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184); // #94a3b8

/// Semantic colors reserved strictly for real status indicators and warnings.
pub const SUCCESS: Color32 = Color32::from_rgb(52, 211, 153); // #34d399
pub const WARNING: Color32 = Color32::from_rgb(245, 158, 11); // #f59e0b
pub const DANGER: Color32 = Color32::from_rgb(239, 68, 68); // #ef4444

/// Loads native Windows system fonts (`Segoe UI` + `Consolas`) with graceful fallback to egui's
/// bundled defaults so text looks crisp and indistinguishable from a native Windows 11 app.
fn load_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut loaded_any = false;

    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".into(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe_ui".into());
        }
        loaded_any = true;
    }

    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".into(), FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, "consolas".into());
        }
        loaded_any = true;
    }

    if loaded_any {
        ctx.set_fonts(fonts);
    }
}

pub fn apply_theme(ctx: &egui::Context) {
    load_windows_fonts(ctx);

    let mut visuals = Visuals::dark();
    visuals.window_fill = BG_DEEP;
    visuals.panel_fill = BG_DEEP;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.extreme_bg_color = BG_SIDEBAR;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(59, 130, 246, 70);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.window_rounding = Rounding::same(8.0);
    visuals.menu_rounding = Rounding::same(6.0);

    let r = Rounding::same(6.0);
    visuals.widgets.noninteractive.rounding = r;
    visuals.widgets.inactive.rounding = r;
    visuals.widgets.hovered.rounding = r;
    visuals.widgets.active.rounding = r;

    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 47, 64);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 47, 64);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(56, 68, 92));
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(47, 58, 79);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(47, 58, 79);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(88, 112, 150));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.active.bg_fill = CARD_BG_SELECTED;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);

    // Lock theme to Dark so Windows Light Mode never overrides our Fluent dark palette.
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 26.0;
    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(16.0))
}

pub fn subtle_card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::same(12.0))
}

pub fn banner_frame(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
}

/// Consistent calm page header used across all 7 workspace sections.
pub fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(
        egui::RichText::new(title)
            .size(22.0)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(subtitle)
            .size(13.0)
            .color(TEXT_MUTED),
    );
    ui.add_space(14.0);
}
