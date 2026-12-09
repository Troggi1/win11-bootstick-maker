use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Response, Rounding, Sense, Shape, Stroke, Vec2};

use crate::theme::{BLUE, CARD_BG, CARD_BG_HOVER, CARD_BG_SELECTED, CARD_BORDER, CYAN, TEXT_PRIMARY};

/// Paints a soft multi-layer cyan-blue glow border around a rounded rectangle.
pub fn paint_glow_border(painter: &egui::Painter, rect: Rect, rounding: f32) {
    let layers = [
        (4.5_f32, Color32::from_rgba_unmultiplied(56, 189, 248, 16)),
        (2.5_f32, Color32::from_rgba_unmultiplied(56, 189, 248, 34)),
        (1.0_f32, Color32::from_rgba_unmultiplied(59, 130, 246, 70)),
    ];
    for (expand, col) in layers {
        painter.rect_stroke(
            rect.expand(expand),
            Rounding::same(rounding + expand * 0.5),
            Stroke::new(2.0_f32, col),
        );
    }
    painter.rect_stroke(
        rect,
        Rounding::same(rounding),
        Stroke::new(1.7_f32, CYAN),
    );
}

/// Draws a sleek circular checkmark badge (like the top-right badge in the mockup).
pub fn paint_check_badge(painter: &egui::Painter, center: Pos2, radius: f32, active: bool) {
    if active {
        painter.circle_filled(
            center,
            radius,
            Color32::from_rgba_unmultiplied(56, 189, 248, 36),
        );
        painter.circle_stroke(center, radius, Stroke::new(1.6_f32, CYAN));
        let p1 = Pos2::new(center.x - radius * 0.42, center.y + radius * 0.04);
        let p2 = Pos2::new(center.x - radius * 0.10, center.y + radius * 0.36);
        let p3 = Pos2::new(center.x + radius * 0.46, center.y - radius * 0.30);
        painter.line_segment([p1, p2], Stroke::new(1.8_f32, CYAN));
        painter.line_segment([p2, p3], Stroke::new(1.8_f32, CYAN));
    } else {
        painter.circle_stroke(center, radius, Stroke::new(1.2_f32, CARD_BORDER));
    }
}

/// Draws a stylized Windows 11 logo (4 crisp rounded cyan-blue tiles).
pub fn paint_win11_logo(painter: &egui::Painter, rect: Rect) {
    let gap = rect.width() * 0.08;
    let tile_w = (rect.width() - gap) * 0.5;
    let tile_h = (rect.height() - gap) * 0.5;
    let r = Rounding::same(2.5);

    let colors = [
        Color32::from_rgb(76, 194, 255),
        Color32::from_rgb(56, 178, 248),
        Color32::from_rgb(46, 158, 238),
        Color32::from_rgb(38, 138, 224),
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

/// Draws a stylized Windows 10 perspective logo (4 angled blue panes).
pub fn paint_win10_logo(painter: &egui::Painter, rect: Rect) {
    let col = Color32::from_rgb(45, 168, 240);
    let x0 = rect.left();
    let x1 = rect.left() + rect.width() * 0.44;
    let x2 = rect.left() + rect.width() * 0.50;
    let x3 = rect.right();

    let y_top_l = rect.top() + rect.height() * 0.14;
    let y_top_m = rect.top() + rect.height() * 0.07;
    let y_top_r = rect.top();

    let y_mid_t = rect.center().y - rect.height() * 0.04;
    let y_mid_b = rect.center().y + rect.height() * 0.04;

    let y_bot_l = rect.bottom() - rect.height() * 0.14;
    let y_bot_m = rect.bottom() - rect.height() * 0.07;
    let y_bot_r = rect.bottom();

    let quads = [
        vec![
            Pos2::new(x0, y_top_l),
            Pos2::new(x1, y_top_m),
            Pos2::new(x1, y_mid_t),
            Pos2::new(x0, y_mid_t),
        ],
        vec![
            Pos2::new(x2, y_top_m - rect.height() * 0.01),
            Pos2::new(x3, y_top_r),
            Pos2::new(x3, y_mid_t),
            Pos2::new(x2, y_mid_t),
        ],
        vec![
            Pos2::new(x0, y_mid_b),
            Pos2::new(x1, y_mid_b),
            Pos2::new(x1, y_bot_m),
            Pos2::new(x0, y_bot_l),
        ],
        vec![
            Pos2::new(x2, y_mid_b),
            Pos2::new(x3, y_mid_b),
            Pos2::new(x3, y_bot_r),
            Pos2::new(x2, y_bot_m + rect.height() * 0.01),
        ],
    ];

    for pts in quads {
        painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    }
}

/// Draws a sleek stylized USB flash drive icon (used in header and USB stick cards).
pub fn paint_usb_icon(painter: &egui::Painter, rect: Rect, glowing: bool) {
    let cx = rect.center().x;
    let body_w = rect.width() * 0.50;
    let body_h = rect.height() * 0.56;
    let conn_w = body_w * 0.68;
    let conn_h = rect.height() * 0.24;

    // Metallic connector top
    let conn_rect = Rect::from_min_size(
        Pos2::new(cx - conn_w * 0.5, rect.top() + rect.height() * 0.08),
        Vec2::new(conn_w, conn_h),
    );
    painter.rect_filled(conn_rect, Rounding::same(2.0), Color32::from_rgb(195, 210, 228));
    // Two tiny dark pins inside connector
    let pin_w = conn_w * 0.18;
    let pin_h = conn_h * 0.42;
    for side in [-0.24_f32, 0.24_f32] {
        let pr = Rect::from_center_size(
            Pos2::new(cx + conn_w * side, conn_rect.center().y),
            Vec2::new(pin_w, pin_h),
        );
        painter.rect_filled(pr, Rounding::same(1.0), Color32::from_rgb(35, 48, 68));
    }

    // Main USB body
    let body_rect = Rect::from_min_size(
        Pos2::new(cx - body_w * 0.5, conn_rect.bottom() - 1.0),
        Vec2::new(body_w, body_h),
    );
    let body_fill = if glowing {
        Color32::from_rgb(30, 80, 130)
    } else {
        Color32::from_rgb(38, 52, 74)
    };
    let body_stroke = if glowing { CYAN } else { Color32::from_rgb(90, 115, 148) };
    painter.rect_filled(body_rect, Rounding::same(4.5), body_fill);
    painter.rect_stroke(body_rect, Rounding::same(4.5), Stroke::new(1.4_f32, body_stroke));

    // Tiny glowing cyan LED indicator dot on body
    let led_center = Pos2::new(cx, body_rect.center().y);
    painter.circle_filled(led_center, body_w * 0.14, CYAN);
}

/// Draws a sleek glowing blue-to-cyan capacity bar (matching the mockup's USB bar).
pub fn usb_capacity_bar(ui: &mut egui::Ui, width: f32, fill_fraction: f32) {
    let height = 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(80.0), height), Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, Rounding::same(4.0), Color32::from_rgb(33, 45, 68));

    let fill_w = (rect.width() * fill_fraction.clamp(0.08, 1.0)).max(12.0);
    let segments = 16;
    let seg_w = fill_w / segments as f32;
    for i in 0..segments {
        let t = i as f32 / (segments - 1) as f32;
        let r = (BLUE.r() as f32 * (1.0 - t) + CYAN.r() as f32 * t) as u8;
        let g = (BLUE.g() as f32 * (1.0 - t) + CYAN.g() as f32 * t) as u8;
        let b = (BLUE.b() as f32 * (1.0 - t) + CYAN.b() as f32 * t) as u8;
        let x0 = rect.left() + i as f32 * seg_w;
        let seg = Rect::from_min_size(Pos2::new(x0, rect.top()), Vec2::new(seg_w + 0.8, height));
        let rounding = if i == 0 {
            Rounding { nw: 4.0, sw: 4.0, ne: 0.0, se: 0.0 }
        } else if i == segments - 1 {
            Rounding { nw: 0.0, sw: 0.0, ne: 4.0, se: 4.0 }
        } else {
            Rounding::ZERO
        };
        painter.rect_filled(seg, rounding, Color32::from_rgb(r, g, b));
    }
}

/// Interactive rounded card with cyan glow + top-right circular checkmark when selected.
pub fn selectable_glow_card<R>(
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
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::same(16.0))
        .show(ui, |ui| {
            ui.set_min_width((avail_w - 32.0).max(120.0));
            ui.set_min_height((min_height - 32.0).max(40.0));
            add_contents(ui)
        });

    let rect = frame_resp.response.rect;
    ui.ctx().data_mut(|d| d.insert_temp(id, rect));

    let interact = ui.interact(rect, id.with("click"), Sense::click());
    if interact.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    if selected {
        paint_glow_border(painter, rect, 12.0);
    } else {
        let stroke_col = if interact.hovered() {
            Color32::from_rgb(72, 110, 160)
        } else {
            CARD_BORDER
        };
        painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.1_f32, stroke_col));
    }

    if show_check {
        let badge_center = Pos2::new(rect.right() - 20.0, rect.top() + 20.0);
        paint_check_badge(painter, badge_center, 10.0, selected);
    }

    (interact, frame_resp.inner)
}

/// Glowing cyan-blue primary call-to-action button (matches the mockup's "Bootstick erstellen ->").
pub fn primary_glow_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let font_id = egui::FontId::proportional(14.5);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font_id,
        if enabled { Color32::WHITE } else { Color32::from_rgb(130, 142, 160) },
    );
    let desired = Vec2::new((galley.size().x + 36.0).max(150.0), 40.0);
    let (rect, resp) = ui.allocate_exact_size(
        desired,
        if enabled { Sense::click() } else { Sense::hover() },
    );

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    let rounding = Rounding::same(9.0);

    if enabled {
        // Subtle outer blue-cyan glow
        let glow_alpha = if resp.hovered() { 48 } else { 28 };
        painter.rect_filled(
            rect.expand(3.0),
            Rounding::same(11.0),
            Color32::from_rgba_unmultiplied(56, 189, 248, glow_alpha),
        );

        // Horizontal cyan-to-blue gradient
        let steps = 14;
        let sw = rect.width() / steps as f32;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let boost = if resp.hovered() { 16.0 } else { 0.0 };
            let r = (36.0 + t * 28.0 + boost).min(255.0) as u8;
            let g = (178.0 - t * 48.0 + boost).min(255.0) as u8;
            let b = (242.0 + t * 10.0).min(255.0) as u8;
            let seg = Rect::from_min_size(
                Pos2::new(rect.left() + i as f32 * sw, rect.top()),
                Vec2::new(sw + 1.0, rect.height()),
            );
            let seg_r = if i == 0 {
                Rounding { nw: 9.0, sw: 9.0, ne: 0.0, se: 0.0 }
            } else if i == steps - 1 {
                Rounding { nw: 0.0, sw: 0.0, ne: 9.0, se: 9.0 }
            } else {
                Rounding::ZERO
            };
            painter.rect_filled(seg, seg_r, Color32::from_rgb(r, g, b));
        }
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(186, 230, 253, 120)),
        );
    } else {
        painter.rect_filled(rect, rounding, Color32::from_rgb(35, 44, 62));
        painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, CARD_BORDER));
    }

    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, TEXT_PRIMARY);
    resp
}

/// Clean dark slate secondary button (matches "Abbrechen" / "Suchen" in the mockup).
pub fn secondary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(13.5))
        .fill(Color32::from_rgb(33, 44, 64))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 78, 108)))
        .rounding(Rounding::same(9.0))
        .min_size(Vec2::new(96.0, 38.0));
    let resp = ui.add_enabled(enabled, btn);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// Compact fixed-height status pill that never stretches vertically inside tall horizontal rows.
pub fn status_pill(
    ui: &mut egui::Ui,
    text: &str,
    text_color: Color32,
    fill: Color32,
    border: Color32,
    height: f32,
) {
    let font_id = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id, text_color);
    let desired = Vec2::new(galley.size().x + 22.0, height);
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

/// Compact key-value hardware badge (e.g. `CPU` | `AMD Ryzen 7 7800X3D`).
pub fn hw_chip(ui: &mut egui::Ui, key: &str, value: &str) {
    let key_font = egui::FontId::proportional(11.5);
    let val_font = egui::FontId::proportional(12.0);
    let key_galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), key_font, CYAN);
    let val_galley = ui
        .painter()
        .layout_no_wrap(value.to_string(), val_font, TEXT_PRIMARY);

    let height = 26.0;
    let width = key_galley.size().x + val_galley.size().x + 26.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(8.0), Color32::from_rgb(19, 27, 42));
    painter.rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, CARD_BORDER));

    let ky = rect.center().y - key_galley.size().y * 0.5;
    let vy = rect.center().y - val_galley.size().y * 0.5;
    let kx = rect.left() + 10.0;
    let vx = kx + key_galley.size().x + 7.0;
    painter.galley(Pos2::new(kx, ky), key_galley, CYAN);
    painter.galley(Pos2::new(vx, vy), val_galley, TEXT_PRIMARY);
}

/// Draws a crisp stylized Administrator shield icon with a soft amber/cyan glow.
pub fn paint_admin_shield_icon(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();

    // Soft circular amber halo behind the shield
    painter.circle_filled(
        c,
        w * 0.48,
        Color32::from_rgba_unmultiplied(251, 191, 36, 22),
    );
    painter.circle_stroke(
        c,
        w * 0.48,
        Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(251, 191, 36, 85)),
    );

    // Convex shield silhouette (5 points: top-center, top-right, mid-right, bottom-tip, mid-left, top-left)
    let pts = vec![
        Pos2::new(c.x, c.y - h * 0.32),
        Pos2::new(c.x + w * 0.25, c.y - h * 0.22),
        Pos2::new(c.x + w * 0.23, c.y + h * 0.06),
        Pos2::new(c.x, c.y + h * 0.32),
        Pos2::new(c.x - w * 0.23, c.y + h * 0.06),
        Pos2::new(c.x - w * 0.25, c.y - h * 0.22),
    ];
    painter.add(Shape::convex_polygon(
        pts,
        Color32::from_rgb(48, 38, 18),
        Stroke::new(2.0_f32, Color32::from_rgb(251, 191, 36)),
    ));

    // Crisp exclamation mark inside the shield
    let amber = Color32::from_rgb(253, 211, 77);
    painter.line_segment(
        [
            Pos2::new(c.x, c.y - h * 0.14),
            Pos2::new(c.x, c.y + h * 0.05),
        ],
        Stroke::new(3.0_f32, amber),
    );
    painter.circle_filled(Pos2::new(c.x, c.y + h * 0.16), 2.1, amber);
}
