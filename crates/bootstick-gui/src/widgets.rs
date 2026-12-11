use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Response, Rounding, Sense, Shape, Stroke, Vec2};

use crate::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_TEXT, BG_SURFACE, CARD_BG, CARD_BG_HOVER, CARD_BG_SELECTED,
    CARD_BORDER, TEXT_MUTED, TEXT_PRIMARY,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIconKind {
    StartMedia,
    PcDrives,
    Drivers,
    Apps,
    Account,
    Privacy,
    Create,
}

/// Paints a crisp 16x16 vector icon for the left navigation sidebar using `egui::Painter`.
pub fn paint_nav_icon(painter: &egui::Painter, rect: Rect, kind: NavIconKind, active: bool) {
    let col = if active { ACCENT_TEXT } else { TEXT_MUTED };
    let stroke = Stroke::new(1.5_f32, col);
    let c = rect.center();
    let r = rect.shrink(1.5);

    match kind {
        NavIconKind::StartMedia => {
            // Compact USB stick silhouette
            let cap = Rect::from_min_max(
                Pos2::new(c.x - 3.0, r.top()),
                Pos2::new(c.x + 3.0, r.top() + 4.0),
            );
            let body = Rect::from_min_max(
                Pos2::new(c.x - 4.5, r.top() + 4.0),
                Pos2::new(c.x + 4.5, r.bottom()),
            );
            painter.rect_stroke(cap, Rounding::same(1.0), stroke);
            painter.rect_stroke(body, Rounding::same(2.0), stroke);
            painter.circle_filled(Pos2::new(c.x, body.center().y), 1.2, col);
        }
        NavIconKind::PcDrives => {
            // Internal SSD / Drive icon
            let box_r = Rect::from_min_max(
                Pos2::new(r.left(), c.y - 4.5),
                Pos2::new(r.right(), c.y + 4.5),
            );
            painter.rect_stroke(box_r, Rounding::same(2.0), stroke);
            painter.line_segment(
                [
                    Pos2::new(box_r.left() + 3.0, c.y),
                    Pos2::new(box_r.right() - 5.5, c.y),
                ],
                stroke,
            );
            painter.circle_filled(Pos2::new(box_r.right() - 3.0, c.y), 1.2, col);
        }
        NavIconKind::Drivers => {
            // Hardware microchip icon (square + side pins)
            let core = Rect::from_center_size(c, Vec2::splat(7.5));
            painter.rect_stroke(core, Rounding::same(1.5), stroke);
            for offset in [-2.0_f32, 2.0_f32] {
                painter.line_segment(
                    [Pos2::new(c.x + offset, core.top()), Pos2::new(c.x + offset, r.top())],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(c.x + offset, core.bottom()),
                        Pos2::new(c.x + offset, r.bottom()),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [Pos2::new(core.left(), c.y + offset), Pos2::new(r.left(), c.y + offset)],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(core.right(), c.y + offset),
                        Pos2::new(r.right(), c.y + offset),
                    ],
                    stroke,
                );
            }
        }
        NavIconKind::Apps => {
            // 2x2 rounded app grid
            let g = 2.5;
            let sz = (r.width() - g) * 0.5;
            for (ix, iy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let tile = Rect::from_min_size(
                    Pos2::new(r.left() + ix * (sz + g), r.top() + iy * (sz + g)),
                    Vec2::splat(sz),
                );
                painter.rect_stroke(tile, Rounding::same(1.5), stroke);
            }
        }
        NavIconKind::Account => {
            // User head + shoulders arc
            painter.circle_stroke(Pos2::new(c.x, r.top() + 4.0), 2.8, stroke);
            let shoulders = Rect::from_min_max(
                Pos2::new(r.left() + 1.0, r.top() + 8.5),
                Pos2::new(r.right() - 1.0, r.bottom()),
            );
            painter.rect_stroke(
                shoulders,
                Rounding {
                    nw: 4.5,
                    ne: 4.5,
                    sw: 1.5,
                    se: 1.5,
                },
                stroke,
            );
        }
        NavIconKind::Privacy => {
            // Crisp shield outline
            let pts = vec![
                Pos2::new(c.x, r.top()),
                Pos2::new(r.right() - 1.0, r.top() + 2.5),
                Pos2::new(r.right() - 1.5, c.y + 1.5),
                Pos2::new(c.x, r.bottom()),
                Pos2::new(r.left() + 1.5, c.y + 1.5),
                Pos2::new(r.left() + 1.0, r.top() + 2.5),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        NavIconKind::Create => {
            // Circle with crisp checkmark / launch symbol
            painter.circle_stroke(c, r.width() * 0.46, stroke);
            let p1 = Pos2::new(c.x - 3.0, c.y + 0.3);
            let p2 = Pos2::new(c.x - 0.7, c.y + 2.6);
            let p3 = Pos2::new(c.x + 3.4, c.y - 2.3);
            painter.line_segment([p1, p2], stroke);
            painter.line_segment([p2, p3], stroke);
        }
    }
}

/// Draws a clean circular checkmark indicator in the top-right corner of selectable cards.
pub fn paint_check_badge(painter: &egui::Painter, center: Pos2, radius: f32, active: bool) {
    if active {
        painter.circle_filled(center, radius, ACCENT);
        let p1 = Pos2::new(center.x - radius * 0.42, center.y + radius * 0.04);
        let p2 = Pos2::new(center.x - radius * 0.10, center.y + radius * 0.36);
        let p3 = Pos2::new(center.x + radius * 0.44, center.y - radius * 0.28);
        painter.line_segment([p1, p2], Stroke::new(1.8_f32, Color32::WHITE));
        painter.line_segment([p2, p3], Stroke::new(1.8_f32, Color32::WHITE));
    } else {
        painter.circle_stroke(center, radius, Stroke::new(1.2_f32, CARD_BORDER));
    }
}

/// Draws a stylized Windows 11 logo (4 crisp rounded blue tiles).
pub fn paint_win11_logo(painter: &egui::Painter, rect: Rect) {
    let gap = rect.width() * 0.08;
    let tile_w = (rect.width() - gap) * 0.5;
    let tile_h = (rect.height() - gap) * 0.5;
    let r = Rounding::same(2.0);

    let colors = [
        Color32::from_rgb(96, 165, 250),
        Color32::from_rgb(76, 150, 248),
        Color32::from_rgb(59, 130, 246),
        Color32::from_rgb(47, 114, 230),
    ];

    let positions = [
        (0.0, 0.0),
        (tile_w + gap, 0.0),
        (0.0, tile_h + gap),
        (tile_w + gap, tile_h + gap),
    ];

    for ((dx, dy), col) in positions.into_iter().zip(colors) {
        let tile = Rect::from_min_size(
            Pos2::new(rect.left() + dx, rect.top() + dy),
            Vec2::new(tile_w, tile_h),
        );
        painter.rect_filled(tile, r, col);
    }
}

/// Draws a clean stylized USB flash drive icon (used in sidebar brand and USB drive cards).
pub fn paint_usb_icon(painter: &egui::Painter, rect: Rect, active: bool) {
    let cx = rect.center().x;
    let body_w = rect.width() * 0.50;
    let body_h = rect.height() * 0.56;
    let conn_w = body_w * 0.68;
    let conn_h = rect.height() * 0.24;

    let conn_rect = Rect::from_min_size(
        Pos2::new(cx - conn_w * 0.5, rect.top() + rect.height() * 0.08),
        Vec2::new(conn_w, conn_h),
    );
    painter.rect_filled(conn_rect, Rounding::same(1.5), Color32::from_rgb(195, 208, 224));
    let pin_w = conn_w * 0.18;
    let pin_h = conn_h * 0.42;
    for side in [-0.24_f32, 0.24_f32] {
        let pr = Rect::from_center_size(
            Pos2::new(cx + conn_w * side, conn_rect.center().y),
            Vec2::new(pin_w, pin_h),
        );
        painter.rect_filled(pr, Rounding::same(0.8), Color32::from_rgb(35, 46, 64));
    }

    let body_rect = Rect::from_min_size(
        Pos2::new(cx - body_w * 0.5, conn_rect.bottom() - 1.0),
        Vec2::new(body_w, body_h),
    );
    let body_fill = if active {
        Color32::from_rgb(37, 74, 130)
    } else {
        Color32::from_rgb(42, 53, 72)
    };
    let body_stroke = if active { ACCENT } else { Color32::from_rgb(90, 108, 136) };
    painter.rect_filled(body_rect, Rounding::same(4.0), body_fill);
    painter.rect_stroke(body_rect, Rounding::same(4.0), Stroke::new(1.3_f32, body_stroke));

    let led_center = Pos2::new(cx, body_rect.center().y);
    painter.circle_filled(
        led_center,
        body_w * 0.14,
        if active { ACCENT_TEXT } else { TEXT_MUTED },
    );
}

/// Calm, native-feeling selectable card with subtle Royal Blue border & checkmark when active.
pub fn selectable_card<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    selected: bool,
    min_height: f32,
    show_check: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> (Response, R) {
    let avail_w = ui.available_width();
    let id = ui.make_persistent_id(id_salt);
    let prev_rect = ui.ctx().data(|d| d.get_temp::<Rect>(id));
    let hovered = prev_rect
        .and_then(|r| ui.ctx().pointer_hover_pos().map(|p| r.contains(p)))
        .unwrap_or(false);

    let bg = if selected {
        CARD_BG_SELECTED
    } else if hovered {
        CARD_BG_HOVER
    } else {
        CARD_BG
    };

    let frame_resp = egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_min_width((avail_w - 28.0).max(120.0));
            ui.set_min_height((min_height - 28.0).max(36.0));
            add_contents(ui)
        });

    let rect = frame_resp.response.rect;
    ui.ctx().data_mut(|d| d.insert_temp(id, rect));

    let interact = ui.interact(rect, id.with("click"), Sense::click());
    if interact.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    let stroke = if selected {
        Stroke::new(1.5_f32, ACCENT)
    } else if interact.hovered() {
        Stroke::new(1.0_f32, Color32::from_rgb(76, 94, 126))
    } else {
        Stroke::new(1.0_f32, CARD_BORDER)
    };
    painter.rect_stroke(rect, Rounding::same(8.0), stroke);

    if show_check {
        let badge_center = Pos2::new(rect.right() - 18.0, rect.top() + 18.0);
        paint_check_badge(painter, badge_center, 9.0, selected);
    }

    (interact, frame_resp.inner)
}

/// Clean Fluent primary Royal Blue action button (solid fill, no neon glow).
pub fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let font_id = egui::FontId::proportional(13.5);
    let text_col = if enabled {
        Color32::WHITE
    } else {
        Color32::from_rgb(122, 134, 152)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id, text_col);
    let desired = Vec2::new((galley.size().x + 32.0).max(112.0), 34.0);
    let (rect, resp) = ui.allocate_exact_size(
        desired,
        if enabled { Sense::click() } else { Sense::hover() },
    );

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    let rounding = Rounding::same(6.0);
    if enabled {
        let fill = if resp.is_pointer_button_down_on() {
            Color32::from_rgb(47, 114, 230)
        } else if resp.hovered() {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        painter.rect_filled(rect, rounding, fill);
    } else {
        painter.rect_filled(rect, rounding, Color32::from_rgb(38, 46, 62));
        painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, CARD_BORDER));
    }

    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, text_col);
    resp
}

/// Clean flat secondary button matching Windows 11 dark controls.
pub fn secondary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(13.0))
        .fill(Color32::from_rgb(38, 47, 64))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(58, 71, 96)))
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(88.0, 34.0));
    let resp = ui.add_enabled(enabled, btn);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// Compact fixed-height status badge pill.
pub fn status_pill(
    ui: &mut egui::Ui,
    text: &str,
    text_color: Color32,
    fill: Color32,
    border: Color32,
    height: f32,
) {
    let font_id = egui::FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id, text_color);
    let desired = Vec2::new(galley.size().x + 18.0, height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();
    let rounding = Rounding::same(height * 0.5);
    painter.rect_filled(rect, rounding, fill);
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, border));
    }
    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, text_color);
}

/// Compact key-value hardware spec chip (e.g. `CPU` | `AMD Ryzen 7 7800X3D`).
pub fn hw_chip(ui: &mut egui::Ui, key: &str, value: &str) {
    let key_font = egui::FontId::proportional(11.5);
    let val_font = egui::FontId::proportional(12.0);
    let key_galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), key_font, TEXT_MUTED);
    let val_galley = ui
        .painter()
        .layout_no_wrap(value.to_string(), val_font, TEXT_PRIMARY);

    let height = 26.0;
    let width = key_galley.size().x + val_galley.size().x + 24.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(6.0), BG_SURFACE);
    painter.rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, CARD_BORDER));

    let ky = rect.center().y - key_galley.size().y * 0.5;
    let vy = rect.center().y - val_galley.size().y * 0.5;
    let kx = rect.left() + 9.0;
    let vx = kx + key_galley.size().x + 6.0;
    painter.galley(Pos2::new(kx, ky), key_galley, TEXT_MUTED);
    painter.galley(Pos2::new(vx, vy), val_galley, TEXT_PRIMARY);
}

/// Full-width clickable accordion header bar with title on the left and a painted chevron on the right.
pub fn accordion_header(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    open: &mut bool,
) {
    let desired = Vec2::new(ui.available_width().max(120.0), 30.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let id = ui.make_persistent_id(id_salt);
    let resp = ui.interact(rect, id, Sense::click());

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *open = !*open;
    }

    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, Rounding::same(6.0), CARD_BG_HOVER);
    }

    let title_col = if resp.hovered() || *open {
        Color32::WHITE
    } else {
        TEXT_PRIMARY
    };
    let galley = painter.layout_no_wrap(
        title.to_string(),
        egui::FontId::proportional(13.5),
        title_col,
    );
    painter.galley(
        Pos2::new(rect.left() + 6.0, rect.center().y - galley.size().y * 0.5),
        galley,
        title_col,
    );

    // Crisp Windows-style chevron on the far right
    let cx = rect.right() - 14.0;
    let cy = rect.center().y;
    let chev_col = if resp.hovered() { TEXT_PRIMARY } else { TEXT_MUTED };
    let chev_stroke = Stroke::new(1.7_f32, chev_col);
    if *open {
        let p1 = Pos2::new(cx - 4.5, cy + 2.0);
        let p2 = Pos2::new(cx, cy - 2.5);
        let p3 = Pos2::new(cx + 4.5, cy + 2.0);
        painter.line_segment([p1, p2], chev_stroke);
        painter.line_segment([p2, p3], chev_stroke);
    } else {
        let p1 = Pos2::new(cx - 4.5, cy - 2.0);
        let p2 = Pos2::new(cx, cy + 2.5);
        let p3 = Pos2::new(cx + 4.5, cy - 2.0);
        painter.line_segment([p1, p2], chev_stroke);
        painter.line_segment([p2, p3], chev_stroke);
    }
}

/// Compact inline alert strip with a crisp 3 px left accent bar (native Windows InfoBar style).
pub fn accent_strip<R>(
    ui: &mut egui::Ui,
    bg: Color32,
    border: Color32,
    accent_bar: Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let resp = egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin {
            left: 14.0,
            right: 12.0,
            top: 8.0,
            bottom: 8.0,
        })
        .show(ui, add_contents);

    let r = resp.response.rect;
    let bar = Rect::from_min_max(
        Pos2::new(r.left() + 1.0, r.top() + 5.0),
        Pos2::new(r.left() + 4.0, r.bottom() - 5.0),
    );
    ui.painter().rect_filled(bar, Rounding::same(1.5), accent_bar);
    resp.inner
}

/// Draws a calm, native-style Windows UAC shield icon (compact blue/slate quadrants, no alarm styling).
pub fn paint_admin_shield_icon(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();

    let shield_pts = vec![
        Pos2::new(c.x, rect.top() + h * 0.08),
        Pos2::new(rect.right() - w * 0.12, rect.top() + h * 0.22),
        Pos2::new(rect.right() - w * 0.14, c.y + h * 0.08),
        Pos2::new(c.x, rect.bottom() - h * 0.08),
        Pos2::new(rect.left() + w * 0.14, c.y + h * 0.08),
        Pos2::new(rect.left() + w * 0.12, rect.top() + h * 0.22),
    ];

    painter.add(Shape::convex_polygon(
        shield_pts,
        Color32::from_rgb(33, 52, 84),
        Stroke::new(1.5_f32, ACCENT_TEXT),
    ));

    // Subtle interior quadrant cross evocative of the standard Windows UAC shield
    let inner_stroke = Stroke::new(1.1_f32, Color32::from_rgba_unmultiplied(147, 197, 253, 140));
    painter.line_segment(
        [Pos2::new(c.x, rect.top() + h * 0.16), Pos2::new(c.x, rect.bottom() - h * 0.16)],
        inner_stroke,
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() + w * 0.20, c.y - h * 0.02),
            Pos2::new(rect.right() - w * 0.20, c.y - h * 0.02),
        ],
        inner_stroke,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveActionIcon {
    Windows,
    StopHand,
    Trash,
}

/// Outlined option button with crisp vector icon and white text for the 3 Target Drive actions.
pub fn drive_action_button(
    ui: &mut egui::Ui,
    icon: DriveActionIcon,
    label: &str,
    selected: bool,
    active_fill: Color32,
    active_border: Color32,
) -> Response {
    let text_col = Color32::WHITE;
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(13.0),
        text_col,
    );

    let icon_sz = 14.0;
    let gap = 7.0;
    let pad_x = 11.0;
    let width = pad_x + icon_sz + gap + galley.size().x + pad_x;
    let height = 30.0;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, stroke) = if selected {
        (active_fill, Stroke::new(1.2_f32, active_border))
    } else if resp.hovered() {
        (
            Color32::from_rgb(44, 55, 76),
            Stroke::new(1.0_f32, Color32::from_rgb(92, 112, 148)),
        )
    } else {
        (
            Color32::from_rgb(33, 41, 56),
            Stroke::new(1.0_f32, Color32::from_rgb(66, 80, 108)),
        )
    };

    let painter = ui.painter();
    let rounding = Rounding::same(6.0);
    painter.rect_filled(rect, rounding, fill);
    painter.rect_stroke(rect, rounding, stroke);

    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + pad_x, rect.center().y - icon_sz * 0.5),
        Vec2::splat(icon_sz),
    );
    paint_drive_action_icon(painter, icon_rect, icon, selected);

    let text_pos = Pos2::new(
        icon_rect.right() + gap,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, text_col);
    resp
}

fn paint_drive_action_icon(
    painter: &egui::Painter,
    rect: Rect,
    icon: DriveActionIcon,
    selected: bool,
) {
    match icon {
        DriveActionIcon::Windows => {
            // Crisp 4-tile Windows 11 logo
            let r = rect.shrink(1.0);
            let gap = 1.6;
            let sz = (r.width() - gap) * 0.5;
            let col = if selected { Color32::WHITE } else { ACCENT_TEXT };
            for (ix, iy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let tile = Rect::from_min_size(
                    Pos2::new(r.left() + ix * (sz + gap), r.top() + iy * (sz + gap)),
                    Vec2::splat(sz),
                );
                painter.rect_filled(tile, Rounding::same(1.0), col);
            }
        }
        DriveActionIcon::StopHand => {
            // Crisp open stop-hand silhouette (palm + 4 fingers + angled thumb)
            let col = if selected {
                Color32::WHITE
            } else {
                Color32::from_rgb(206, 214, 228)
            };
            let finger_w = 1.6_f32;
            let stroke = Stroke::new(finger_w, col);
            let cx = rect.center().x;
            let palm_top = rect.top() + 6.4;
            let palm = Rect::from_min_max(
                Pos2::new(cx - 3.6, palm_top),
                Pos2::new(cx + 3.8, rect.bottom() - 1.2),
            );
            painter.rect_filled(
                palm,
                Rounding {
                    nw: 1.5,
                    ne: 1.5,
                    sw: 3.2,
                    se: 3.2,
                },
                col,
            );
            // Four upright fingers (index, middle, ring, pinky)
            let fingers: [(f32, f32); 4] = [
                (-2.8, rect.top() + 2.2),
                (-0.9, rect.top() + 1.2),
                (1.0, rect.top() + 1.8),
                (2.9, rect.top() + 3.2),
            ];
            for (dx, top_y) in fingers {
                painter.line_segment(
                    [Pos2::new(cx + dx, palm_top + 0.6), Pos2::new(cx + dx, top_y)],
                    stroke,
                );
            }
            // Angled open thumb on the left
            painter.line_segment(
                [
                    Pos2::new(cx - 3.2, palm.center().y + 1.2),
                    Pos2::new(rect.left() + 1.0, palm_top + 0.6),
                ],
                stroke,
            );
        }
        DriveActionIcon::Trash => {
            // Crisp trash can (handle + lid + bin + 2 vertical slats)
            let col = if selected {
                Color32::WHITE
            } else {
                Color32::from_rgb(248, 130, 136)
            };
            let stroke = Stroke::new(1.3_f32, col);
            let cx = rect.center().x;
            // Handle
            painter.line_segment(
                [Pos2::new(cx - 2.0, rect.top() + 1.5), Pos2::new(cx + 2.0, rect.top() + 1.5)],
                stroke,
            );
            // Lid bar
            painter.line_segment(
                [Pos2::new(rect.left() + 1.5, rect.top() + 3.4), Pos2::new(rect.right() - 1.5, rect.top() + 3.4)],
                stroke,
            );
            // Bin body
            let bin = Rect::from_min_max(
                Pos2::new(rect.left() + 2.6, rect.top() + 3.6),
                Pos2::new(rect.right() - 2.6, rect.bottom() - 1.2),
            );
            painter.rect_stroke(
                bin,
                Rounding {
                    nw: 0.0,
                    ne: 0.0,
                    sw: 1.8,
                    se: 1.8,
                },
                stroke,
            );
            // Two vertical slats inside bin
            let inner = Stroke::new(1.1_f32, col);
            for dx in [-1.6_f32, 1.6_f32] {
                painter.line_segment(
                    [Pos2::new(cx + dx, bin.top() + 2.0), Pos2::new(cx + dx, bin.bottom() - 2.0)],
                    inner,
                );
            }
        }
    }
}

/// Thick, fully rounded progress bar used for the main build progress card.
pub fn progress_bar_large(ui: &mut egui::Ui, width: f32, height: f32, fill_fraction: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(80.0), height), Sense::hover());
    let painter = ui.painter();
    let radius = Rounding::same(height * 0.5);

    painter.rect_filled(rect, radius, Color32::from_rgb(36, 46, 64));

    let clamped = fill_fraction.clamp(0.0, 1.0);
    if clamped > 0.0 {
        let fill_w = (rect.width() * clamped).max(height);
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, height));
        painter.rect_filled(fill_rect, radius, ACCENT);
    }
}

/// Framed "Show Details ⌄" / "Hide Details ⌃" toggle button with a painted chevron.
pub fn details_toggle_button(ui: &mut egui::Ui, id_salt: impl std::hash::Hash, open: &mut bool) {
    let label = if *open {
        "Hide Details"
    } else {
        "Show Details"
    };
    let font = egui::FontId::proportional(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, TEXT_PRIMARY);
    let pad_x = 12.0;
    let chevron_w = 18.0;
    let size = Vec2::new(galley.size().x + pad_x * 2.0 + chevron_w, 30.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *open = !*open;
    }

    let painter = ui.painter();
    let fill = if resp.hovered() {
        CARD_BG_HOVER
    } else {
        CARD_BG
    };
    painter.rect(
        rect,
        Rounding::same(6.0),
        fill,
        Stroke::new(1.0_f32, CARD_BORDER),
    );
    painter.galley(
        Pos2::new(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5),
        galley,
        TEXT_PRIMARY,
    );

    let cx = rect.right() - pad_x - 5.0;
    let cy = rect.center().y;
    let stroke = Stroke::new(1.6_f32, TEXT_PRIMARY);
    let (tip_y, arm_y) = if *open {
        (cy - 2.5, cy + 2.0)
    } else {
        (cy + 2.5, cy - 2.0)
    };
    painter.line_segment([Pos2::new(cx - 4.5, arm_y), Pos2::new(cx, tip_y)], stroke);
    painter.line_segment([Pos2::new(cx, tip_y), Pos2::new(cx + 4.5, arm_y)], stroke);
}
