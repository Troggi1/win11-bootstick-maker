use eframe::egui::{self, Color32, Rounding, Stroke, Visuals};

pub const BG_DEEP: Color32 = Color32::from_rgb(14, 19, 29);
pub const BG_SURFACE: Color32 = Color32::from_rgb(20, 27, 41);
pub const CARD_BG: Color32 = Color32::from_rgb(25, 34, 51);
pub const CARD_BG_HOVER: Color32 = Color32::from_rgb(31, 43, 64);
pub const CARD_BG_SELECTED: Color32 = Color32::from_rgb(23, 42, 68);
pub const CARD_BORDER: Color32 = Color32::from_rgb(43, 56, 80);

pub const CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const BLUE: Color32 = Color32::from_rgb(59, 130, 246);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(142, 157, 181);

pub const SUCCESS: Color32 = Color32::from_rgb(52, 211, 153);
pub const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.window_fill = BG_DEEP;
    visuals.panel_fill = BG_DEEP;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.extreme_bg_color = Color32::from_rgb(11, 15, 23);
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 65);
    visuals.selection.stroke = Stroke::new(1.0_f32, CYAN);

    let r = Rounding::same(8.0);
    visuals.widgets.noninteractive.rounding = r;
    visuals.widgets.inactive.rounding = r;
    visuals.widgets.hovered.rounding = r;
    visuals.widgets.active.rounding = r;

    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD_BORDER);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(31, 41, 61);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(31, 41, 61);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, CARD_BORDER);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(41, 55, 82);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(41, 55, 82);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CYAN);

    visuals.widgets.active.bg_fill = Color32::from_rgb(34, 65, 102);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, CYAN);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.interact_size.y = 26.0;
    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::same(16.0))
}

pub fn subtle_card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
}

pub fn banner_frame(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
}
