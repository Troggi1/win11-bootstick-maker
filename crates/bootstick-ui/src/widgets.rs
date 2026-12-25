//! Custom Windows 11 Fluent vector icons, selectable cards, buttons, badges,
//! accordion toggles, InfoBar strips, and progress bars painted with `egui::Painter`.

use eframe::egui::{
    self, pos2, vec2, Color32, CursorIcon, FontId, Pos2, Rect, Response, Rounding, Sense, Shape,
    Stroke, Vec2,
};

use crate::theme::{
    rgb, right_aligned, rnd, rt, rtb, stroke, ACCENT, ACCENT_HOVER, ACCENT_TEXT, BG_SURFACE,
    CARD_BG, CARD_BG_HOVER, CARD_BG_SELECTED, CARD_BORDER, TEXT_MUTED, TEXT_PRIMARY,
};

/// Sidebar navigation icon kinds painted by [`paint_nav_icon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIconKind {
    StartMedia,
    Drivers,
    Apps,
    Account,
    Bloatware,
    Privacy,
    Tweaks,
    Create,
}

/// Action icons used in the Target Drive selector cards ([`drive_action_button`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveActionIcon {
    Windows,
    StopHand,
    Trash,
}

fn hand(ui: &egui::Ui, hovered: bool) {
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

fn paint_tile_grid(
    p: &egui::Painter,
    rect: Rect,
    gap: f32,
    r: f32,
    cols: [Color32; 4],
    filled: bool,
) {
    let (tw, th, rr) = (
        (rect.width() - gap) * 0.5,
        (rect.height() - gap) * 0.5,
        rnd(r),
    );
    for (i, (ix, iy)) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .into_iter()
        .enumerate()
    {
        let tile = Rect::from_min_size(
            pos2(rect.left() + ix * (tw + gap), rect.top() + iy * (th + gap)),
            vec2(tw, th),
        );
        if filled {
            p.rect_filled(tile, rr, cols[i]);
        } else {
            p.rect_stroke(tile, rr, stroke(1.5, cols[i]));
        }
    }
}

fn paint_chevron(p: &egui::Painter, c: Pos2, open: bool, s: Stroke) {
    let (tip, arm) = if open {
        (c.y - 2.5, c.y + 2.0)
    } else {
        (c.y + 2.5, c.y - 2.0)
    };
    p.line_segment([pos2(c.x - 4.5, arm), pos2(c.x, tip)], s);
    p.line_segment([pos2(c.x, tip), pos2(c.x + 4.5, arm)], s);
}

/// Arrow of a drop-down list. egui's own one points up when the list opens upwards.
pub fn combo_icon(
    ui: &egui::Ui,
    rect: Rect,
    _: &egui::style::WidgetVisuals,
    open: bool,
    _: egui::AboveOrBelow,
) {
    paint_chevron(ui.painter(), rect.center(), open, stroke(1.6, TEXT_PRIMARY));
}

/// Password box with an eye inside that shows or hides the text.
pub fn password_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    show: &mut bool,
    enabled: bool,
) {
    const EYE: f32 = 34.0;
    let edit = crate::theme::styled_text_edit(text, hint, width - (EYE - 10.0))
        .margin(egui::Margin {
            right: EYE,
            left: 10.0,
            top: 7.0,
            bottom: 7.0,
        })
        .password(!*show);
    // Only the part with the text, without its margins
    let inner = ui.add_enabled(enabled, edit).rect;
    if !enabled {
        return;
    }
    let rect = Rect::from_min_max(
        inner.right_top() - vec2(0.0, 7.0),
        inner.right_bottom() + vec2(EYE, 7.0),
    );
    let label = if *show {
        "Hide password"
    } else {
        "Show password"
    };
    let resp = ui
        .interact(rect, ui.make_persistent_id("password_eye"), Sense::click())
        .on_hover_text(label);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    hand(ui, resp.hovered());
    if resp.clicked() {
        *show = !*show;
    }
    let col = if resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_MUTED
    };
    paint_eye(ui.painter(), rect.center(), !*show, stroke(1.4, col));
}

fn paint_eye(p: &egui::Painter, c: Pos2, crossed: bool, s: Stroke) {
    let lid = |up: f32| {
        (0..=12)
            .map(|i| {
                let x = i as f32 / 6.0 - 1.0;
                pos2(c.x + x * 8.0, c.y + up * 5.2 * (1.0 - x * x))
            })
            .collect::<Vec<_>>()
    };
    p.add(Shape::line(lid(-1.0), s));
    p.add(Shape::line(lid(1.0), s));
    p.circle_stroke(c, 2.3, s);
    if crossed {
        p.line_segment([pos2(c.x - 6.0, c.y + 6.0), pos2(c.x + 6.0, c.y - 6.0)], s);
    }
}

/// Paints a crisp 16x16 vector icon for the left navigation sidebar using `egui::Painter`.
pub fn paint_nav_icon(p: &egui::Painter, rect: Rect, kind: NavIconKind, active: bool) {
    let col = if active { ACCENT_TEXT } else { TEXT_MUTED };
    let (s, c, r) = (stroke(1.5, col), rect.center(), rect.shrink(1.5));
    match kind {
        NavIconKind::StartMedia => {
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - 3.0, r.top()), pos2(c.x + 3.0, r.top() + 4.0)),
                rnd(1.0),
                s,
            );
            let body =
                Rect::from_min_max(pos2(c.x - 4.5, r.top() + 4.0), pos2(c.x + 4.5, r.bottom()));
            p.rect_stroke(body, rnd(2.0), s);
            p.circle_filled(pos2(c.x, body.center().y), 1.2, col);
        }
        NavIconKind::Drivers => {
            let core = Rect::from_center_size(c, Vec2::splat(7.5));
            p.rect_stroke(core, rnd(1.5), s);
            for d in [-2.0_f32, 2.0_f32] {
                for seg in [
                    [pos2(c.x + d, core.top()), pos2(c.x + d, r.top())],
                    [pos2(c.x + d, core.bottom()), pos2(c.x + d, r.bottom())],
                    [pos2(core.left(), c.y + d), pos2(r.left(), c.y + d)],
                    [pos2(core.right(), c.y + d), pos2(r.right(), c.y + d)],
                ] {
                    p.line_segment(seg, s);
                }
            }
        }
        NavIconKind::Apps => paint_tile_grid(p, r, 2.5, 1.5, [col; 4], false),
        NavIconKind::Account => {
            p.circle_stroke(pos2(c.x, r.top() + 4.0), 2.8, s);
            p.rect_stroke(
                Rect::from_min_max(
                    pos2(r.left() + 1.0, r.top() + 8.5),
                    pos2(r.right() - 1.0, r.bottom()),
                ),
                Rounding {
                    nw: 4.5,
                    ne: 4.5,
                    sw: 1.5,
                    se: 1.5,
                },
                s,
            );
        }
        NavIconKind::Privacy => {
            p.add(Shape::closed_line(
                vec![
                    pos2(c.x, r.top()),
                    pos2(r.right() - 1.0, r.top() + 2.5),
                    pos2(r.right() - 1.5, c.y + 1.5),
                    pos2(c.x, r.bottom()),
                    pos2(r.left() + 1.5, c.y + 1.5),
                    pos2(r.left() + 1.0, r.top() + 2.5),
                ],
                s,
            ));
        }
        NavIconKind::Bloatware => paint_trash_icon(p, rect.shrink(0.5), col),
        NavIconKind::Tweaks => {
            for (dy, dx) in [(-4.5, 2.5), (0.0, -3.0), (4.5, 1.0)] {
                let y = c.y + dy;
                p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], s);
                p.circle_filled(pos2(c.x + dx, y), 2.3, col);
            }
        }
        NavIconKind::Create => {
            p.circle_stroke(c, r.width() * 0.46, s);
            let (a, b, d) = (
                pos2(c.x - 3.0, c.y + 0.3),
                pos2(c.x - 0.7, c.y + 2.6),
                pos2(c.x + 3.4, c.y - 2.3),
            );
            p.line_segment([a, b], s);
            p.line_segment([b, d], s);
        }
    }
}

/// Draws a clean square checkmark indicator in the top-right corner of selectable cards.
pub fn paint_check_badge(p: &egui::Painter, c: Pos2, r: f32, active: bool) {
    let square = Rect::from_center_size(c, Vec2::splat(r * 1.8));
    if active {
        p.rect_filled(square, rnd(3.5), ACCENT);
        let s = stroke(1.8, Color32::WHITE);
        let (a, b, d) = (
            pos2(c.x - r * 0.42, c.y + r * 0.04),
            pos2(c.x - r * 0.10, c.y + r * 0.36),
            pos2(c.x + r * 0.44, c.y - r * 0.28),
        );
        p.line_segment([a, b], s);
        p.line_segment([b, d], s);
    } else {
        p.rect_stroke(square, rnd(3.5), stroke(1.2, CARD_BORDER));
    }
}

/// Draws a stylized Windows 11 logo (4 crisp rounded blue tiles).
pub fn paint_win11_logo(p: &egui::Painter, rect: Rect) {
    paint_tile_grid(
        p,
        rect,
        rect.width() * 0.08,
        2.0,
        [
            rgb(96, 165, 250),
            rgb(76, 150, 248),
            rgb(59, 130, 246),
            rgb(47, 114, 230),
        ],
        true,
    );
}

/// Draws a clean stylized USB flash drive icon (used in sidebar brand and USB drive cards).
pub fn paint_usb_icon(p: &egui::Painter, rect: Rect, active: bool) {
    let (cx, bw, bh) = (rect.center().x, rect.width() * 0.50, rect.height() * 0.56);
    let (cw, ch) = (bw * 0.68, rect.height() * 0.24);
    let conn = Rect::from_min_size(
        pos2(cx - cw * 0.5, rect.top() + rect.height() * 0.08),
        vec2(cw, ch),
    );
    p.rect_filled(conn, rnd(1.5), rgb(195, 208, 224));
    for side in [-0.24_f32, 0.24_f32] {
        p.rect_filled(
            Rect::from_center_size(
                pos2(cx + cw * side, conn.center().y),
                vec2(cw * 0.18, ch * 0.42),
            ),
            rnd(0.8),
            rgb(35, 46, 64),
        );
    }
    let body = Rect::from_min_size(pos2(cx - bw * 0.5, conn.bottom() - 1.0), vec2(bw, bh));
    let (fill, border, led) = if active {
        (rgb(37, 74, 130), ACCENT, ACCENT_TEXT)
    } else {
        (rgb(42, 53, 72), rgb(90, 108, 136), TEXT_MUTED)
    };
    p.rect(body, rnd(4.0), fill, stroke(1.3, border));
    p.circle_filled(pos2(cx, body.center().y), bw * 0.14, led);
}

/// Draws a calm, native-style Windows UAC shield icon (compact blue/slate quadrants, no alarm styling).
pub fn paint_admin_shield_icon(p: &egui::Painter, rect: Rect) {
    let (c, w, h) = (rect.center(), rect.width(), rect.height());
    p.add(Shape::convex_polygon(
        vec![
            pos2(c.x, rect.top() + h * 0.08),
            pos2(rect.right() - w * 0.12, rect.top() + h * 0.22),
            pos2(rect.right() - w * 0.14, c.y + h * 0.08),
            pos2(c.x, rect.bottom() - h * 0.08),
            pos2(rect.left() + w * 0.14, c.y + h * 0.08),
            pos2(rect.left() + w * 0.12, rect.top() + h * 0.22),
        ],
        rgb(33, 52, 84),
        stroke(1.5, ACCENT_TEXT),
    ));
    let s = stroke(1.1, Color32::from_rgba_unmultiplied(147, 197, 253, 140));
    p.line_segment(
        [
            pos2(c.x, rect.top() + h * 0.16),
            pos2(c.x, rect.bottom() - h * 0.16),
        ],
        s,
    );
    p.line_segment(
        [
            pos2(rect.left() + w * 0.20, c.y - h * 0.02),
            pos2(rect.right() - w * 0.20, c.y - h * 0.02),
        ],
        s,
    );
}

/// Calm, native-feeling selectable card with subtle Royal Blue border & checkmark when active.
pub fn selectable_card<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    selected: bool,
    min_h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (Response, R) {
    let (avail_w, id) = (ui.available_width(), ui.make_persistent_id(id_salt));
    let hovered = ui
        .ctx()
        .data(|d| d.get_temp::<Rect>(id))
        .is_some_and(|r| ui.rect_contains_pointer(r));
    let bg = if selected {
        CARD_BG_SELECTED
    } else if hovered {
        CARD_BG_HOVER
    } else {
        CARD_BG
    };
    let frame = egui::Frame::none()
        .fill(bg)
        .rounding(rnd(8.0))
        .inner_margin(egui::Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_min_width((avail_w - 28.0).max(120.0));
            ui.set_min_height((min_h - 28.0).max(36.0));
            // Plain left alignment: inside `ui.columns` text would otherwise be stretched to full width.
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), add)
                .inner
        });
    let rect = frame.response.rect;
    ui.ctx().data_mut(|d| d.insert_temp(id, rect));
    let interact = ui.interact(rect, id.with("click"), Sense::click());
    hand(ui, interact.hovered());
    let st = if selected {
        stroke(1.5, ACCENT)
    } else if interact.hovered() {
        stroke(1.0, rgb(76, 94, 126))
    } else {
        stroke(1.0, CARD_BORDER)
    };
    ui.painter().rect_stroke(rect, rnd(8.0), st);
    paint_check_badge(
        ui.painter(),
        pos2(rect.right() - 18.0, rect.top() + 18.0),
        9.0,
        selected,
    );
    (interact, frame.inner)
}

/// Clean Fluent primary Royal Blue action button (solid fill, no neon glow).
pub fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    filled_button(
        ui,
        label,
        enabled,
        [ACCENT, ACCENT_HOVER, rgb(47, 114, 230)],
    )
}

/// Button in one solid color: normal, hovered and pressed.
fn filled_button(ui: &mut egui::Ui, label: &str, enabled: bool, fills: [Color32; 3]) -> Response {
    let [normal, hovered, pressed] = fills;
    let col = if enabled {
        Color32::WHITE
    } else {
        rgb(122, 134, 152)
    };
    let g = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(13.5), col);
    let (rect, resp) = ui.allocate_exact_size(
        vec2((g.size().x + 32.0).max(112.0), 34.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    hand(ui, enabled && resp.hovered());
    let (fill, st) = if !enabled {
        (rgb(38, 46, 62), stroke(1.0, CARD_BORDER))
    } else if resp.is_pointer_button_down_on() {
        (pressed, Stroke::NONE)
    } else {
        (if resp.hovered() { hovered } else { normal }, Stroke::NONE)
    };
    ui.painter().rect(rect, rnd(6.0), fill, st);
    ui.painter().galley(rect.center() - g.size() * 0.5, g, col);
    resp
}

/// Clean flat secondary button matching Windows 11 dark controls.
pub fn secondary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(13.0))
        .fill(rgb(38, 47, 64))
        .stroke(stroke(1.0, rgb(58, 71, 96)))
        .rounding(rnd(6.0))
        .min_size(vec2(88.0, 34.0));
    let resp = ui.add_enabled(enabled, btn);
    hand(ui, enabled && resp.hovered());
    resp
}

/// Compact fixed-height status badge pill.
pub fn status_pill(
    ui: &mut egui::Ui,
    text: &str,
    col: Color32,
    fill: Color32,
    border: Color32,
    h: f32,
) {
    let g = ui
        .painter()
        .layout_no_wrap(text.into(), FontId::proportional(11.5), col);
    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 18.0, h), Sense::hover());
    ui.painter().rect(
        rect,
        rnd(h * 0.5),
        fill,
        if border == Color32::TRANSPARENT {
            Stroke::NONE
        } else {
            stroke(1.0, border)
        },
    );
    ui.painter().galley(rect.center() - g.size() * 0.5, g, col);
}

fn chevron_toggle(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    open: &mut bool,
    full_width: bool,
) {
    let g_col = if full_width && *open {
        Color32::WHITE
    } else {
        TEXT_PRIMARY
    };
    let g = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(13.5), g_col);
    let pad_x = if full_width { 6.0 } else { 12.0 };
    let w = if full_width {
        ui.available_width().max(120.0)
    } else {
        g.size().x + pad_x * 2.0 + 18.0
    };
    let (rect, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    hand(ui, resp.hovered());
    if resp.clicked() {
        *open = !*open;
    }
    let p = ui.painter();
    if full_width {
        if resp.hovered() {
            p.rect_filled(rect, rnd(6.0), CARD_BG_HOVER);
        }
    } else {
        p.rect(
            rect,
            rnd(6.0),
            if resp.hovered() {
                CARD_BG_HOVER
            } else {
                CARD_BG
            },
            stroke(1.0, CARD_BORDER),
        );
    }
    let col = if full_width && resp.hovered() {
        Color32::WHITE
    } else {
        g_col
    };
    let g = if col == g_col {
        g
    } else {
        p.layout_no_wrap(label.into(), FontId::proportional(13.5), col)
    };
    p.galley(
        pos2(rect.left() + pad_x, rect.center().y - g.size().y * 0.5),
        g,
        col,
    );
    paint_chevron(
        p,
        pos2(
            if full_width {
                rect.right() - 14.0
            } else {
                rect.right() - pad_x - 5.0
            },
            rect.center().y,
        ),
        *open,
        stroke(
            1.6,
            if !full_width || resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            },
        ),
    );
}

/// Full-width clickable accordion header bar with title on the left and a painted chevron on the right.
pub fn accordion_header(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    open: &mut bool,
) {
    chevron_toggle(ui, id_salt, title, open, true);
}

/// Framed "Show Details" / "Hide Details" toggle button with a painted chevron.
pub fn details_toggle_button(ui: &mut egui::Ui, id_salt: impl std::hash::Hash, open: &mut bool) {
    chevron_toggle(
        ui,
        id_salt,
        if *open {
            "Hide Details"
        } else {
            "Show Details"
        },
        open,
        false,
    );
}

/// Framed button with a chevron that opens and closes a list.
pub fn expand_button(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    open: &mut bool,
) {
    chevron_toggle(ui, id_salt, label, open, false);
}

/// Compact inline alert strip with a crisp 3 px left accent bar (native Windows InfoBar style).
pub fn accent_strip<R>(
    ui: &mut egui::Ui,
    bg: Color32,
    border: Color32,
    bar: Color32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let resp = egui::Frame::none()
        .fill(bg)
        .stroke(stroke(1.0, border))
        .rounding(rnd(6.0))
        .inner_margin(egui::Margin {
            left: 14.0,
            right: 12.0,
            top: 8.0,
            bottom: 8.0,
        })
        .show(ui, add);
    let r = resp.response.rect;
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(r.left() + 1.0, r.top() + 5.0),
            pos2(r.left() + 4.0, r.bottom() - 5.0),
        ),
        rnd(1.5),
        bar,
    );
    resp.inner
}

/// Paints a small trash bin.
pub fn paint_trash_icon(p: &egui::Painter, r: Rect, col: Color32) {
    let (s, cx) = (stroke(1.3, col), r.center().x);
    p.line_segment(
        [pos2(cx - 2.0, r.top() + 1.5), pos2(cx + 2.0, r.top() + 1.5)],
        s,
    );
    p.line_segment(
        [
            pos2(r.left() + 1.5, r.top() + 3.4),
            pos2(r.right() - 1.5, r.top() + 3.4),
        ],
        s,
    );
    let bin = Rect::from_min_max(
        pos2(r.left() + 2.6, r.top() + 3.6),
        pos2(r.right() - 2.6, r.bottom() - 1.2),
    );
    p.rect_stroke(
        bin,
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 1.8,
            se: 1.8,
        },
        s,
    );
    for dx in [-1.6_f32, 1.6_f32] {
        p.line_segment(
            [
                pos2(cx + dx, bin.top() + 2.0),
                pos2(cx + dx, bin.bottom() - 2.0),
            ],
            stroke(1.1, col),
        );
    }
}

/// Clickable list row: an empty checkbox = stays, a red trash bin and a crossed-out name = will be
/// removed.
pub fn remove_row(ui: &mut egui::Ui, name: &str, removed: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    hand(ui, resp.hovered());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, removed, name)
    });
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, rnd(6.0), CARD_BG_HOVER);
    }
    let bin = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(22.0));
    if removed {
        p.rect_filled(bin, rnd(5.0), rgb(185, 48, 58));
        paint_trash_icon(p, bin.shrink(4.0), Color32::WHITE);
    } else {
        // Same look as `theme::checkbox`
        let v = ui.style().interact(&resp);
        let square = Rect::from_center_size(bin.center(), Vec2::splat(16.0));
        p.rect(square, rnd(2.5), v.bg_fill, v.bg_stroke);
    }
    let col = if removed { TEXT_MUTED } else { TEXT_PRIMARY };
    let g = p.layout_no_wrap(name.into(), FontId::proportional(13.5), col);
    let pos = pos2(bin.right() + 10.0, rect.center().y - g.size().y * 0.5);
    let w = g.size().x;
    p.galley(pos, g, col);
    if removed {
        p.line_segment(
            [
                pos2(pos.x, rect.center().y + 1.0),
                pos2(pos.x + w, rect.center().y + 1.0),
            ],
            stroke(1.0, col),
        );
    }
    resp
}

/// Outlined option button with crisp vector icon and white text for the Target Drive actions.
pub fn drive_action_button(
    ui: &mut egui::Ui,
    icon: DriveActionIcon,
    label: &str,
    selected: bool,
    active_fill: Color32,
    active_border: Color32,
) -> Response {
    let g = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(13.0), Color32::WHITE);
    let (sz, gap, px) = (14.0, 7.0, 11.0);
    let (rect, resp) =
        ui.allocate_exact_size(vec2(px * 2.0 + sz + gap + g.size().x, 30.0), Sense::click());
    hand(ui, resp.hovered());
    let (fill, st) = if selected {
        (active_fill, stroke(1.2, active_border))
    } else if resp.hovered() {
        (rgb(44, 55, 76), stroke(1.0, rgb(92, 112, 148)))
    } else {
        (rgb(33, 41, 56), stroke(1.0, rgb(66, 80, 108)))
    };
    let p = ui.painter();
    p.rect(rect, rnd(6.0), fill, st);
    let ir = Rect::from_min_size(
        pos2(rect.left() + px, rect.center().y - sz * 0.5),
        Vec2::splat(sz),
    );
    let cx = ir.center().x;
    match icon {
        DriveActionIcon::Windows => paint_tile_grid(
            p,
            ir.shrink(1.0),
            1.6,
            1.0,
            [if selected {
                Color32::WHITE
            } else {
                ACCENT_TEXT
            }; 4],
            true,
        ),
        DriveActionIcon::StopHand => {
            let col = if selected {
                Color32::WHITE
            } else {
                rgb(206, 214, 228)
            };
            let (s, pt) = (stroke(1.6, col), ir.top() + 6.4);
            let palm = Rect::from_min_max(pos2(cx - 3.6, pt), pos2(cx + 3.8, ir.bottom() - 1.2));
            p.rect_filled(
                palm,
                Rounding {
                    nw: 1.5,
                    ne: 1.5,
                    sw: 3.2,
                    se: 3.2,
                },
                col,
            );
            for (dx, dy) in [(-2.8, 2.2), (-0.9, 1.2), (1.0, 1.8), (2.9, 3.2)] {
                p.line_segment([pos2(cx + dx, pt + 0.6), pos2(cx + dx, ir.top() + dy)], s);
            }
            p.line_segment(
                [
                    pos2(cx - 3.2, palm.center().y + 1.2),
                    pos2(ir.left() + 1.0, pt + 0.6),
                ],
                s,
            );
        }
        DriveActionIcon::Trash => {
            let col = if selected {
                Color32::WHITE
            } else {
                rgb(248, 130, 136)
            };
            paint_trash_icon(p, ir, col);
        }
    }
    p.galley(
        pos2(ir.right() + gap, rect.center().y - g.size().y * 0.5),
        g,
        Color32::WHITE,
    );
    resp
}

/// A monitor. While `scan` is set (0 to 1), a line of light moves over the screen.
pub fn paint_monitor(p: &egui::Painter, rect: Rect, scan: Option<f32>) {
    let screen = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 20.0));
    let cx = rect.center().x;
    let line = stroke(
        2.0,
        if scan.is_some() {
            ACCENT
        } else {
            rgb(90, 108, 136)
        },
    );
    p.rect(screen, rnd(9.0), BG_SURFACE, line);
    p.line_segment([pos2(cx, screen.bottom()), pos2(cx, rect.bottom())], line);
    p.line_segment(
        [
            pos2(cx - 24.0, rect.bottom()),
            pos2(cx + 24.0, rect.bottom()),
        ],
        line,
    );
    paint_win11_logo(
        p,
        Rect::from_center_size(screen.center(), Vec2::splat(34.0)),
    );
    if let Some(at) = scan {
        let inside = screen.shrink(4.0);
        let y = inside.top() + inside.height() * at.clamp(0.0, 1.0);
        let clip = p.with_clip_rect(inside);
        // Glow that fades out above and below the line
        let mut glow = egui::Mesh::default();
        for (dy, alpha) in [(-24.0, 0), (0.0, 90), (24.0, 0)] {
            let col = Color32::from_rgba_unmultiplied(147, 197, 253, alpha);
            glow.colored_vertex(pos2(inside.left(), y + dy), col);
            glow.colored_vertex(pos2(inside.right(), y + dy), col);
        }
        for i in [0, 2] {
            glow.add_triangle(i, i + 1, i + 2);
            glow.add_triangle(i + 1, i + 2, i + 3);
        }
        clip.add(Shape::mesh(glow));
        clip.line_segment(
            [pos2(inside.left(), y), pos2(inside.right(), y)],
            stroke(1.5, ACCENT_TEXT),
        );
    }
}

/// Where "Donate" leads.
pub const DONATE_URL: &str = "https://ko-fi.com/troggi1";

/// Card that asks for a small donation. Returns true when "Donate" was clicked.
pub fn donate_card(ui: &mut egui::Ui) -> bool {
    crate::theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            ui.painter()
                .circle_filled(r.center(), 19.0, CARD_BG_SELECTED);
            paint_heart(
                ui.painter(),
                Rect::from_center_size(r.center(), Vec2::splat(17.0)),
                ACCENT_TEXT,
            );
            ui.add_space(6.0);
            let w = (ui.available_width() - 124.0).max(160.0);
            ui.vertical(|ui| {
                ui.set_max_width(w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(rtb("Thanks for using Bootstick!", 14.5, TEXT_PRIMARY));
                ui.label(rt(
                    "It is free and made by one person. I'm happy about every small donation. Cheers, Troggi",
                    12.5,
                    TEXT_MUTED,
                ));
            });
            right_aligned(ui, |ui| {
                filled_button(ui, "Donate", true, [rgb(24, 138, 76), rgb(30, 156, 88), rgb(20, 120, 66)])
                    .on_hover_text("Opens Ko-fi. You don't need an account.")
                    .clicked()
            })
        })
        .inner
    })
}

fn paint_heart(p: &egui::Painter, rect: Rect, col: Color32) {
    // Two circles, and below them everything between the lines that touch them from the tip.
    let (c, w) = (rect.center(), rect.width());
    let (r, dx) = (w * 0.27, w * 0.235);
    let tip = pos2(c.x, c.y + w * 0.46);
    let right = vec2(dx, -w * 0.6);
    let (d, turn) = (right.length(), (r / right.length()).asin());
    let along = right / d * (d * d - r * r).sqrt();
    let touch = egui::emath::Rot2::from_angle(turn) * along;
    let flip = |v: Vec2| vec2(-v.x, v.y);
    p.add(Shape::convex_polygon(
        vec![
            tip,
            tip + flip(touch),
            tip + flip(right),
            tip + right,
            tip + touch,
        ],
        col,
        Stroke::NONE,
    ));
    for at in [flip(right), right] {
        p.circle_filled(tip + at, r, col);
    }
}

/// Thick, fully rounded progress bar used for the main build progress card.
pub fn progress_bar_large(ui: &mut egui::Ui, width: f32, height: f32, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width.max(80.0), height), Sense::hover());
    let r = rnd(height * 0.5);
    ui.painter().rect_filled(rect, r, rgb(36, 46, 64));
    let clamped = frac.clamp(0.0, 1.0);
    if clamped > 0.0 {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, vec2((rect.width() * clamped).max(height), height)),
            r,
            ACCENT,
        );
    }
}
