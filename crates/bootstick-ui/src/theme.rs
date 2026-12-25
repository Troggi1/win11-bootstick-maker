//! Windows 11 Fluent dark color palette, typography helpers, framed surface containers,
//! and global `egui` style initialization.

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, RichText, Rounding, Stroke, Visuals,
};

pub const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
pub const fn stroke(w: f32, c: Color32) -> Stroke {
    Stroke { width: w, color: c }
}
pub fn rnd(r: f32) -> Rounding {
    Rounding::same(r)
}

/// Calm, disciplined Windows 11 Fluent / desktop dark palette.
pub const BG_SIDEBAR: Color32 = rgb(17, 21, 29);
pub const BG_DEEP: Color32 = rgb(25, 31, 42);
pub const BG_SURFACE: Color32 = rgb(21, 26, 36);
pub const CARD_BG: Color32 = rgb(33, 41, 56);
pub const CARD_BG_HOVER: Color32 = rgb(39, 49, 68);
pub const CARD_BG_SELECTED: Color32 = rgb(29, 45, 70);
pub const CARD_BORDER: Color32 = rgb(44, 54, 72);
/// Single primary Royal Blue brand accent.
pub const ACCENT: Color32 = rgb(59, 130, 246);
pub const ACCENT_HOVER: Color32 = rgb(79, 146, 250);
pub const ACCENT_TEXT: Color32 = rgb(147, 197, 253);
pub const TEXT_PRIMARY: Color32 = rgb(241, 245, 249);
pub const TEXT_MUTED: Color32 = rgb(148, 163, 184);
/// Name of something that is not selected: easy to read, but calmer than the selected ones.
pub const TEXT_OFF: Color32 = rgb(166, 178, 197);
/// Semantic colors reserved strictly for real status indicators and warnings.
pub const SUCCESS: Color32 = rgb(52, 211, 153);
pub const WARNING: Color32 = rgb(245, 158, 11);
pub const DANGER: Color32 = rgb(239, 68, 68);
/// Lighter red that stays readable as small text.
pub const DANGER_TEXT: Color32 = rgb(252, 129, 129);

/// Calm text inside notices; only their bar and title are colored.
const NOTICE_TEXT: Color32 = rgb(214, 222, 234);

/// Semantic banner tone controlling background fill, border, and foreground text color.
#[derive(Clone, Copy)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Danger,
}

impl Tone {
    pub fn colors(self) -> (Color32, Color32, Color32) {
        match self {
            Self::Info => (rgb(24, 34, 52), ACCENT_TEXT, rgb(219, 234, 254)),
            Self::Success => (rgb(18, 46, 36), SUCCESS, NOTICE_TEXT),
            Self::Warning => (rgb(48, 36, 18), WARNING, NOTICE_TEXT),
            Self::Danger => (rgb(56, 22, 26), DANGER, NOTICE_TEXT),
        }
    }
}

pub fn rt(text: impl Into<String>, size: f32, col: Color32) -> RichText {
    RichText::new(text).size(size).color(col)
}
pub fn rtb(text: impl Into<String>, size: f32, col: Color32) -> RichText {
    rt(text, size, col).strong()
}
pub fn small(ui: &mut egui::Ui, text: impl Into<String>, col: Color32) {
    ui.label(RichText::new(text).small().color(col));
}
pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(rt(text, 12.0, TEXT_MUTED));
}
pub fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(rtb(text, 14.5, TEXT_PRIMARY));
    ui.add_space(6.0);
}
pub fn card_title(ui: &mut egui::Ui, text: &str) {
    ui.label(rtb(text, 15.0, TEXT_PRIMARY));
}
/// Title of a group inside a card, with a thin line up to the right edge.
pub fn group_title(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.label(rtb(text, 14.5, TEXT_PRIMARY));
        let (r, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter()
            .hline(r.x_range(), r.center().y, stroke(1.0, CARD_BORDER));
    });
}
/// Left-aligned label with a fixed width, for "label  value" rows.
pub fn row_label(ui: &mut egui::Ui, text: &str, width: f32, height: f32, col: Color32) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.label(rt(text, 13.0, col));
        },
    );
}
pub fn right_aligned<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add)
        .inner
}

pub fn box_frame(fill: Color32, border: Color32, r: f32, px: f32, py: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .stroke(stroke(1.0, border))
        .rounding(rnd(r))
        .inner_margin(egui::Margin::symmetric(px, py))
}

fn full_frame<R>(ui: &mut egui::Ui, f: egui::Frame, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    f.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui)
    })
    .inner
}

pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    full_frame(ui, box_frame(CARD_BG, CARD_BORDER, 8.0, 16.0, 16.0), add)
}
pub fn subtle_card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    full_frame(ui, box_frame(BG_SURFACE, CARD_BORDER, 6.0, 12.0, 12.0), add)
}
/// Notice that looks like the other cards; the bar on the left shows how important it is.
pub fn banner<R>(ui: &mut egui::Ui, tone: Tone, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut frame = box_frame(CARD_BG, CARD_BORDER, 8.0, 16.0, 11.0);
    frame.inner_margin.left = 20.0;
    let out = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui)
    });
    let r = out.response.rect;
    let bar = egui::Rect::from_min_max(
        r.left_top() + egui::vec2(7.0, 9.0),
        egui::pos2(r.left() + 10.0, r.bottom() - 9.0),
    );
    ui.painter().rect_filled(bar, rnd(1.5), tone.colors().1);
    out.inner
}

pub fn dismissible_banner(ui: &mut egui::Ui, msg: &str, tone: Tone) -> bool {
    let (_, _, txt) = tone.colors();
    banner(ui, tone, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(msg).color(txt));
            right_aligned(ui, |ui| ui.small_button("Dismiss").clicked())
        })
        .inner
    })
}

/// Consistent calm page header used across workspace sections.
pub fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(rtb(title, 22.0, TEXT_PRIMARY));
    ui.add_space(2.0);
    ui.label(rt(subtitle, 13.0, TEXT_MUTED));
    ui.add_space(14.0);
}

pub fn page_header_with_actions(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    actions: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(rtb(title, 22.0, TEXT_PRIMARY));
            ui.add_space(2.0);
            ui.label(rt(subtitle, 13.0, TEXT_MUTED));
        });
        right_aligned(ui, actions);
    });
    ui.add_space(12.0);
}

pub fn styled_text_edit<'a>(text: &'a mut String, hint: &str, width: f32) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text)
        .hint_text(RichText::new(hint).italics().color(TEXT_MUTED))
        .margin(egui::Margin::symmetric(10.0, 7.0))
        .desired_width(width)
}

/// Checkbox with a square box. The other widgets are rounded so much that a box this small would
/// look like a circle. What is on has a blue box and bright text, everything else steps back.
pub fn checkbox(
    ui: &mut egui::Ui,
    checked: &mut bool,
    text: impl Into<RichText>,
) -> egui::Response {
    checkbox_with(ui, checked, text, TEXT_OFF)
}

/// `checkbox` with its own text color while it is off.
pub fn checkbox_with(
    ui: &mut egui::Ui,
    checked: &mut bool,
    text: impl Into<RichText>,
    off: Color32,
) -> egui::Response {
    let on = *checked;
    let text = text.into().color(if on { TEXT_PRIMARY } else { off });
    with_visuals(
        ui,
        |v| {
            for w in [
                &mut v.widgets.noninteractive,
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
            ] {
                w.rounding = rnd(3.0);
                if on {
                    w.bg_fill = ACCENT;
                    w.bg_stroke = stroke(1.0, ACCENT);
                    w.fg_stroke = stroke(1.8, Color32::WHITE);
                }
            }
            if on {
                v.widgets.hovered.bg_fill = ACCENT_HOVER;
            }
        },
        |ui| {
            ui.spacing_mut().icon_spacing = 8.0;
            ui.checkbox(checked, text)
        },
    )
}

/// Draws the input widgets in `add` with a red box if there is an error.
pub fn mark_error<R>(ui: &mut egui::Ui, error: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !error {
        return add(ui);
    }
    let (bg, border, _) = Tone::Danger.colors();
    with_visuals(
        ui,
        |v| {
            v.extreme_bg_color = bg;
            v.selection.stroke = stroke(1.5, border);
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.bg_stroke = stroke(1.5, border);
            }
        },
        add,
    )
}

/// Text field that turns red and shows the reason right below while `error` is set.
pub fn validated_text_edit(
    ui: &mut egui::Ui,
    edit: egui::TextEdit<'_>,
    error: Option<&str>,
) -> egui::Response {
    let resp = mark_error(ui, error.is_some(), |ui| ui.add(edit));
    if let Some(e) = error {
        ui.label(rt(e, 12.5, DANGER_TEXT));
    }
    if resp.changed() {
        // The error was checked before this edit: draw again right away with the new text.
        ui.ctx().request_repaint();
    }
    resp
}

/// Runs `add` with temporarily changed colors and shapes.
fn with_visuals<R>(
    ui: &mut egui::Ui,
    change: impl FnOnce(&mut Visuals),
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let old = ui.style().clone();
    change(ui.visuals_mut());
    let out = add(ui);
    ui.set_style(old);
    out
}

/// Both programs are always dark, so the title bar is too.
pub fn dark_title_bar(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
}

/// Loads native Windows system fonts (`Segoe UI` + `Consolas`) with graceful fallback and locks
/// `egui` into our Fluent dark palette so Windows Light Mode never overrides the styling.
pub fn apply_theme(ctx: &egui::Context) {
    dark_title_bar(ctx);
    let mut fonts = FontDefinitions::default();
    let mut loaded = false;
    for (path, name, fam) in [
        (
            r"C:\Windows\Fonts\segoeui.ttf",
            "segoe_ui",
            FontFamily::Proportional,
        ),
        (
            r"C:\Windows\Fonts\consola.ttf",
            "consolas",
            FontFamily::Monospace,
        ),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            if let Some(f) = fonts.families.get_mut(&fam) {
                f.insert(0, name.into());
            }
            loaded = true;
        }
    }
    if loaded {
        ctx.set_fonts(fonts);
    }

    let mut v = Visuals::dark();
    (
        v.window_fill,
        v.panel_fill,
        v.faint_bg_color,
        v.extreme_bg_color,
        v.override_text_color,
    ) = (BG_DEEP, BG_DEEP, BG_SURFACE, BG_SIDEBAR, Some(TEXT_PRIMARY));
    (
        v.selection.bg_fill,
        v.selection.stroke,
        v.window_rounding,
        v.menu_rounding,
    ) = (
        Color32::from_rgba_unmultiplied(59, 130, 246, 70),
        stroke(1.0, ACCENT),
        rnd(8.0),
        rnd(6.0),
    );

    let set_w = |w: &mut egui::style::WidgetVisuals,
                 bg: Color32,
                 weak: Option<Color32>,
                 bs: Stroke,
                 fg: Color32| {
        w.rounding = rnd(6.0);
        w.bg_fill = bg;
        if let Some(wb) = weak {
            w.weak_bg_fill = wb;
        }
        (w.bg_stroke, w.fg_stroke) = (bs, stroke(1.0, fg));
    };
    set_w(
        &mut v.widgets.noninteractive,
        CARD_BG,
        None,
        stroke(1.0, CARD_BORDER),
        TEXT_PRIMARY,
    );
    let (inact, hov) = (rgb(38, 47, 64), rgb(47, 58, 79));
    set_w(
        &mut v.widgets.inactive,
        inact,
        Some(inact),
        stroke(1.0, rgb(56, 68, 92)),
        TEXT_PRIMARY,
    );
    set_w(
        &mut v.widgets.hovered,
        hov,
        Some(hov),
        stroke(1.0, rgb(88, 112, 150)),
        Color32::WHITE,
    );
    set_w(
        &mut v.widgets.active,
        CARD_BG_SELECTED,
        None,
        stroke(1.2, ACCENT),
        Color32::WHITE,
    );

    v.widgets.open = v.widgets.hovered;

    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 26.0;
    // The default of 9 is too small to read comfortably.
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
    ctx.set_style(style);
}
