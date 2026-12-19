//! Reusable widgets and vector primitives.

use super::*;

/// `c` blended toward the palette's "light" end (near-white on dark themes, the card fill on light).
fn lift(c: Color32, t: f32) -> Color32 {
    let p = pal();
    theme::mix(c, if p.dark { p.text_strong } else { p.bg_card }, t)
}

/// `c` blended toward the palette's "deep" end (the canvas on dark themes, the strongest text on light).
fn sink(c: Color32, t: f32) -> Color32 {
    let p = pal();
    theme::mix(c, if p.dark { p.bg_canvas } else { p.text_strong }, t)
}

/// Paints `text` left-aligned at `pos`, elided with `…` beyond `max_width`.
fn paint_truncated(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(0.0));
    let galley = painter.layout_job(job);
    let top_left = Pos2::new(pos.x, pos.y - galley.size().y * 0.5);
    painter.galley(top_left, galley, color);
}

pub(super) fn button_feedback(ui: &egui::Ui, resp: &egui::Response, label: &str) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if resp.has_focus() {
        ui.painter().rect_stroke(
            resp.rect.expand(1.0),
            CornerRadius::same(7),
            Stroke::new(1.5, pal().accent),
            StrokeKind::Outside,
        );
    }
}

pub(super) fn nav_item(
    ui: &mut egui::Ui,
    icon: NavIcon,
    label: &str,
    badge: Option<&str>,
    shortcut: Option<&str>,
    selected: bool,
) -> bool {
    let p = pal();
    let desired = Vec2::new(ui.available_width(), 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();

    let bg = if selected {
        theme::alpha(p.accent, if p.dark { 36 } else { 28 })
    } else if hovered {
        // `highlight` is premultiplied (and transparent on light palettes); tint with the
        // strongest text color instead so hover reads on every theme.
        theme::alpha(p.text_strong, if p.dark { 12 } else { 14 })
    } else {
        Color32::TRANSPARENT
    };

    let painter = ui.painter();
    painter.rect_filled(rect, p.corners(7), bg);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    button_feedback(ui, &resp, label);

    let fg = if selected {
        p.text_strong
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_color = if selected { p.accent } else { fg };

    if rect.width() < 60.0 {
        paint_nav_icon(painter, rect.center(), icon, icon_color);
        if badge.is_some_and(|b| b != "0") {
            painter.circle_filled(rect.right_top() + Vec2::new(-6.0, 6.0), 3.0, p.accent);
        }
        return resp
            .on_hover_ui(|ui| {
                ui.horizontal(|ui| {
                    ui.label(label);
                    if let Some(b) = badge {
                        ui.label(b);
                    }
                    if let Some(k) = shortcut {
                        keycap(ui, k, false);
                    }
                });
            })
            .clicked();
    }

    let icon_center = Pos2::new(rect.left() + 20.0, rect.center().y);
    paint_nav_icon(painter, icon_center, icon, icon_color);

    // Space reserved on the right for the badge pill or shortcut keycap.
    let mut trailing = 8.0;
    if let Some(b) = badge {
        let pill_w = (b.chars().count() as f32 * 7.0 + 12.0).max(20.0);
        let pill_rect = Rect::from_center_size(
            Pos2::new(rect.right() - pill_w * 0.5 - 8.0, rect.center().y),
            Vec2::new(pill_w, 18.0),
        );
        painter.rect_filled(
            pill_rect,
            CornerRadius::same(9),
            if selected {
                theme::alpha(p.accent, if p.dark { 55 } else { 36 })
            } else {
                p.bg_raised
            },
        );
        painter.text(
            pill_rect.center(),
            Align2::CENTER_CENTER,
            b,
            FontId::monospace(10.5),
            if selected { p.accent } else { p.text_muted },
        );
        trailing = pill_w + 14.0;
    } else if let Some(key) = shortcut
        && (hovered || selected)
    {
        let key_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 16.0, rect.center().y),
            Vec2::new(16.0, 16.0),
        );
        painter.rect_stroke(
            key_rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.border_strong),
            StrokeKind::Inside,
        );
        painter.text(
            key_rect.center(),
            Align2::CENTER_CENTER,
            key,
            FontId::monospace(9.5),
            p.text_muted,
        );
        trailing = 30.0;
    }

    let text_x = rect.left() + 36.0;
    paint_truncated(
        painter,
        Pos2::new(text_x, rect.center().y),
        label,
        if selected {
            FontId::new(13.0, FontFamily::Name(FONT_SEMIBOLD.into()))
        } else {
            FontId::proportional(13.0)
        },
        fg,
        rect.right() - trailing - text_x - 4.0,
    );

    resp.clicked()
}

pub(super) fn paint_nav_icon(painter: &egui::Painter, c: Pos2, icon: NavIcon, color: Color32) {
    let s = Stroke::new(1.4, color);
    match icon {
        NavIcon::Overview => {
            let sz = Vec2::splat(4.6);
            let r1 = Rect::from_min_size(Pos2::new(c.x - 5.8, c.y - 5.8), sz);
            let r2 = Rect::from_min_size(Pos2::new(c.x + 1.2, c.y - 5.8), sz);
            let r3 = Rect::from_min_size(Pos2::new(c.x - 5.8, c.y + 1.2), sz);
            let r4 = Rect::from_min_size(Pos2::new(c.x + 1.2, c.y + 1.2), sz);
            for r in [r1, r2, r3, r4] {
                painter.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Inside);
            }
        }
        NavIcon::Invite => {
            // Link / key-circle + stem
            painter.circle_stroke(Pos2::new(c.x - 2.5, c.y), 3.3, s);
            painter.line_segment(
                [Pos2::new(c.x + 1.0, c.y), Pos2::new(c.x + 6.5, c.y)],
                s,
            );
            painter.line_segment(
                [Pos2::new(c.x + 4.5, c.y), Pos2::new(c.x + 4.5, c.y + 2.8)],
                s,
            );
        }
        NavIcon::Peers => {
            let p1 = Pos2::new(c.x, c.y - 4.8);
            let p2 = Pos2::new(c.x - 4.8, c.y + 3.8);
            let p3 = Pos2::new(c.x + 4.8, c.y + 3.8);
            painter.line_segment([p1, p2], Stroke::new(1.1, color));
            painter.line_segment([p1, p3], Stroke::new(1.1, color));
            painter.line_segment([p2, p3], Stroke::new(1.1, color));
            for p in [p1, p2, p3] {
                painter.circle_filled(p, 2.0, color);
            }
        }
        NavIcon::Setup => {
            for (dy, knob_x) in [(-4.0, -2.0), (0.0, 2.5), (4.0, -1.0)] {
                painter.line_segment(
                    [Pos2::new(c.x - 6.0, c.y + dy), Pos2::new(c.x + 6.0, c.y + dy)],
                    Stroke::new(1.2, color),
                );
                painter.circle_filled(Pos2::new(c.x + knob_x, c.y + dy), 1.9, color);
            }
        }
        NavIcon::Activity => {
            let pts = [
                Pos2::new(c.x - 6.2, c.y + 0.5),
                Pos2::new(c.x - 3.2, c.y + 0.5),
                Pos2::new(c.x - 1.4, c.y - 4.6),
                Pos2::new(c.x + 1.4, c.y + 4.4),
                Pos2::new(c.x + 3.3, c.y + 0.5),
                Pos2::new(c.x + 6.2, c.y + 0.5),
            ];
            painter.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.4, color)));
        }
        NavIcon::Settings => {
            painter.circle_stroke(c, 2.5, Stroke::new(1.35, color));
            for i in 0..6 {
                let ang = (i as f32) * std::f32::consts::TAU / 6.0;
                let dir = Vec2::new(ang.cos(), ang.sin());
                painter.line_segment([c + dir * 4.0, c + dir * 6.0], Stroke::new(1.6, color));
            }
        }
    }
}

impl UiSettings {
    pub(super) fn start_connection_effect(&self, ctx: &egui::Context) {
        if self.connection_effects && self.theme.has_connection_effect() {
            let time = ctx.input(|i| i.time);
            ctx.data_mut(|d| d.insert_temp(Id::unique("connection_effect"), time));
            ctx.request_repaint();
        }
    }

    fn effect_progress(&self, ctx: &egui::Context) -> Option<f32> {
        if !self.connection_effects || !self.theme.has_connection_effect() {
            return None;
        }
        let id = Id::unique("connection_effect");
        let start = ctx.data(|d| d.get_temp::<f64>(id))?;
        let progress = ((ctx.input(|i| i.time) - start) / 0.75) as f32;
        if progress >= 1.0 {
            ctx.data_mut(|d| d.remove::<f64>(id));
            return None;
        }
        ctx.request_repaint();
        Some(progress)
    }
}

impl VpnApp {
    pub(super) fn sidebar_emblem(&self, ui: &mut egui::Ui) {
        let center = paint_brand_emblem(ui, 30.0, self.status.is_some());
        if !self.window_state.is_visible() {
            return;
        }
        let Some(t) = self.settings.effect_progress(ui.ctx()) else {
            return;
        };
        let petals = self.settings.theme == theme::ThemeChoice::Sakura;
        let p = pal();
        let size = (std::f32::consts::PI * t).sin();
        for (x, y, color) in [
            (-17.0, -13.0, p.accent),
            (14.0, -17.0, p.violet),
            (-11.0, 15.0, p.violet),
            (17.0, 9.0, p.accent),
        ] {
            let pos = center + Vec2::new(x, y + if petals { 12.0 * t - 6.0 } else { -5.0 * t });
            if petals {
                let axis = Vec2::angled(t * 3.0 + x) * (1.6 * size);
                ui.painter().line_segment([pos - axis, pos + axis], Stroke::new(4.0 * size, color));
            } else {
                for axis in [Vec2::X, Vec2::Y] {
                    let tip = axis * (4.0 * size);
                    ui.painter().line_segment([pos - tip, pos + tip], Stroke::new(1.6 * size, color));
                }
            }
        }
    }
}

pub(super) fn paint_brand_emblem(ui: &mut egui::Ui, size: f32, online: bool) -> Pos2 {
    let accent = if online { pal().green } else { pal().accent };
    let id = Id::unique(("brand", accent));
    let texture = ui
        .ctx()
        .data(|data| data.get_temp::<egui::TextureHandle>(id));
    let texture = texture.unwrap_or_else(|| {
        let rgba = tray::render_tray_icon([accent.r(), accent.g(), accent.b()]);
        let image = egui::ColorImage::from_rgba_unmultiplied([64, 64], &rgba);
        let texture = ui
            .ctx()
            .load_texture("p2p-vpn", image, egui::TextureOptions::LINEAR);
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    rect.center()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_to_business_or_disabling_motion_stops_an_active_effect() {
        let ctx = egui::Context::default();
        let mut settings = UiSettings {
            theme: theme::ThemeChoice::Nightwave,
            ..Default::default()
        };
        let frame = |settings: &UiSettings, time| {
            let mut progress = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| progress = settings.effect_progress(ui.ctx()));
            output.textures_delta.clear();
            progress
        };
        assert_eq!(frame(&settings, 0.0), None);
        settings.start_connection_effect(&ctx);
        assert!(frame(&settings, 0.2).is_some());
        settings.theme = theme::ThemeChoice::Business;
        assert_eq!(frame(&settings, 0.3), None);
        settings.theme = theme::ThemeChoice::Sakura;
        settings.start_connection_effect(&ctx);
        settings.connection_effects = false;
        assert_eq!(frame(&settings, 0.4), None);
        settings.connection_effects = true;
        assert_eq!(frame(&settings, 1.5), None);
    }
}

/// Rounded badge with a vector padlock, used in the privilege escalation modal.
pub(super) fn paint_privilege_emblem(ui: &mut egui::Ui, tone: Color32) {
    let size = 36.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let dark = pal().dark;

    p.rect_filled(
        rect,
        CornerRadius::same(9),
        theme::alpha(tone, if dark { 28 } else { 22 }),
    );
    p.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.1, theme::alpha(tone, if dark { 115 } else { 145 })),
        StrokeKind::Inside,
    );

    let c = rect.center();
    let stroke = Stroke::new(1.5, tone);
    // Shackle arch
    let shackle_r = 3.8_f32;
    let shackle_cy = c.y - 3.0;
    let mut arch: Vec<Pos2> = Vec::with_capacity(11);
    arch.push(Pos2::new(c.x - shackle_r, c.y - 0.5));
    for i in 0..=8 {
        let a = std::f32::consts::PI + (i as f32 / 8.0) * std::f32::consts::PI;
        arch.push(Pos2::new(
            c.x + shackle_r * a.cos(),
            shackle_cy + shackle_r * a.sin(),
        ));
    }
    arch.push(Pos2::new(c.x + shackle_r, c.y - 0.5));
    p.add(egui::Shape::line(arch, stroke));

    // Lock body + keyhole dot
    let body = Rect::from_center_size(Pos2::new(c.x, c.y + 3.6), Vec2::new(12.4, 8.6));
    p.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
    p.circle_filled(Pos2::new(c.x, c.y + 3.6), 1.35, tone);
}

pub(super) fn paint_status_dot(ui: &mut egui::Ui, color: Color32, glow: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    let p = ui.painter();
    if glow {
        p.circle_filled(
            rect.center(),
            5.2,
            theme::alpha(color, if pal().dark { 55 } else { 45 }),
        );
    }
    p.circle_filled(rect.center(), 3.2, color);
}

pub(super) fn paint_legend_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

pub(super) fn icon_copy_button(ui: &mut egui::Ui, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    if hovered {
        p.rect_filled(rect, CornerRadius::same(5), pal().bg_card_hover);
    }
    let col = if hovered { pal().text_primary } else { pal().text_muted };
    let st = Stroke::new(1.2, col);
    let c = rect.center();
    // Back square
    let back = Rect::from_min_size(Pos2::new(c.x - 4.5, c.y - 4.5), Vec2::splat(6.5));
    let front = Rect::from_min_size(Pos2::new(c.x - 1.5, c.y - 1.5), Vec2::splat(6.5));
    p.rect_stroke(back, CornerRadius::same(1), st, StrokeKind::Inside);
    p.rect_filled(front, CornerRadius::same(1), if hovered { pal().bg_card_hover } else { pal().bg_card });
    p.rect_stroke(front, CornerRadius::same(1), st, StrokeKind::Inside);
    button_feedback(ui, &resp, tooltip);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

/// A keyboard-key chip. With `interactive`, it highlights on hover and senses clicks.
pub(super) fn keycap(ui: &mut egui::Ui, key: &str, interactive: bool) -> egui::Response {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(key.to_owned(), FontId::monospace(10.5), p.text_secondary);
    let size = Vec2::new((galley.size().x + 10.0).max(18.0), 18.0);
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hot = interactive && resp.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(4),
        if hot { p.bg_raised_hover } else { p.bg_raised },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, if hot { p.accent } else { p.border_strong }),
        StrokeKind::Inside,
    );
    // Key "depth": a slightly heavier bottom edge.
    painter.line_segment(
        [
            Pos2::new(rect.left() + 3.0, rect.bottom() - 0.5),
            Pos2::new(rect.right() - 3.0, rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, if hot { p.accent } else { p.border_strong }),
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        if hot { p.text_primary } else { p.text_secondary },
    );
    resp
}

pub(super) fn surface_card() -> Frame {
    Frame::new()
        .fill(pal().bg_card)
        .stroke(Stroke::new(1.0, pal().border_hairline))
        .corner_radius(pal().corners(10))
        .inner_margin(Margin::same(16))
}

pub(super) fn show_surface_card<R>(
    ui: &mut egui::Ui,
    inner_margin: Margin,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let ir = surface_card().inner_margin(inner_margin).show(ui, add_contents);
    paint_card_bevel(ui.painter(), ir.response.rect);
    ir
}

pub(super) fn paint_card_bevel(painter: &egui::Painter, rect: Rect) {
    // Crisp 1px top specular highlight along the upper inner edge (dark palettes only).
    let hl = pal().highlight;
    let inset = 9.0;
    if hl.a() > 0 && rect.width() > inset * 2.0 {
        painter.line_segment(
            [
                Pos2::new(rect.left() + inset, rect.top() + 1.0),
                Pos2::new(rect.right() - inset, rect.top() + 1.0),
            ],
            Stroke::new(1.0, hl),
        );
    }
}

pub(super) fn paint_vertical_gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

pub(super) fn card_kicker(ui: &mut egui::Ui, text: &str) {
    ui.label(semibold(text, 10.5).color(pal().text_muted));
}

pub(super) fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let pl = pal();
    let font = FontId::new(12.5, FontFamily::Name(FONT_SEMIBOLD.into()));
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, pl.on_accent);
    let desired = Vec2::new((galley.size().x + 26.0).max(88.0), 31.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let p = ui.painter();
    let fill = if resp.is_pointer_button_down_on() {
        sink(pl.accent, 0.08)
    } else if resp.hovered() {
        lift(pl.accent, 0.08)
    } else {
        pl.accent
    };
    p.rect_filled(rect, pl.corners(7), fill);
    button_feedback(ui, &resp, label);
    p.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        pl.on_accent,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn refresh_button(ui: &mut egui::Ui) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(tr().app.refresh.to_owned(), font, pal().text_primary);
    let desired = Vec2::new(galley.size().x + 38.0, 31.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    button_feedback(ui, &resp, tr().app.refresh);
    let p = ui.painter();
    let fill = if resp.hovered() {
        pal().bg_raised_hover
    } else {
        pal().bg_raised
    };
    let border = if resp.hovered() {
        pal().border_strong
    } else {
        pal().border_hairline
    };
    p.rect_filled(rect, CornerRadius::same(7), fill);
    p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, border), StrokeKind::Inside);

    // Clockwise circular refresh arc + right-angle chevron aligned to top-right tip
    let ic = Pos2::new(rect.left() + 16.0, rect.center().y);
    let r = 5.2_f32;
    let col = if resp.hovered() { pal().text_primary } else { pal().text_secondary };
    let stroke = Stroke::new(1.4, col);
    let a_start = 0.22_f32;
    let a_end = std::f32::consts::TAU - std::f32::consts::FRAC_PI_4;
    let tip = Pos2::new(ic.x + r, ic.y - 0.42 * r);
    let mut arc_pts: Vec<Pos2> = (0..=18)
        .map(|i| {
            let a = a_start + (i as f32 / 18.0) * (a_end - a_start);
            Pos2::new(ic.x + r * a.cos(), ic.y + r * a.sin())
        })
        .collect();
    arc_pts.push(tip);
    p.add(egui::Shape::line(arc_pts, stroke));
    let arm = 3.0_f32;
    p.add(egui::Shape::line(
        vec![
            Pos2::new(tip.x, tip.y - arm),
            tip,
            Pos2::new(tip.x - arm, tip.y),
        ],
        stroke,
    ));

    p.galley(
        Pos2::new(rect.left() + 27.0, rect.center().y - galley.size().y * 0.5),
        galley,
        pal().text_primary,
    );
    resp
}

pub(super) fn secondary_button_widget(label: &str) -> egui::Button<'_> {
    egui::Button::new(body_text(label, 12.5).color(pal().text_primary))
        .fill(pal().bg_raised)
        .stroke(Stroke::new(1.0, pal().border_hairline))
        .corner_radius(pal().corners(7))
        .min_size(Vec2::new(0.0, 31.0))
}

pub(super) fn secondary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(secondary_button_widget(label))
}
pub(super) fn danger_ghost_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let p = pal();
    ui.add(
        egui::Button::new(body_text(label, 12.0).color(p.red))
            .fill(theme::alpha(p.red, if p.dark { 18 } else { 14 }))
            .stroke(Stroke::new(
                1.0,
                theme::alpha(p.red, if p.dark { 60 } else { 80 }),
            ))
            .corner_radius(p.corners(7))
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

pub(super) fn segmented_tab(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let p = pal();
    let resp = ui.add(
        egui::Button::new(if active {
            semibold(label, 12.0).color(p.text_strong)
        } else {
            body_text(label, 12.0).color(p.text_secondary)
        })
        .fill(if !active {
            Color32::TRANSPARENT
        } else if p.dark {
            theme::mix(p.bg_raised_hover, p.accent, 0.14)
        } else {
            p.bg_card
        })
        .stroke(Stroke::new(
            1.0,
            if active {
                p.border_strong
            } else {
                Color32::TRANSPARENT
            },
        ))
        .corner_radius(CornerRadius::same(6)),
    );
    resp.clicked()
}

pub(super) fn status_pill(ui: &mut egui::Ui, color: Color32, text: &str) -> egui::Response {
    let dark = pal().dark;
    Frame::new()
        .fill(theme::alpha(color, if dark { 22 } else { 20 }))
        .stroke(Stroke::new(
            1.0,
            theme::alpha(color, if dark { 80 } else { 95 }),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 2.8, color);
                ui.label(body_text(text, 11.5).color(color));
            });
        })
        .response
}

pub(super) fn info_chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(theme::alpha(color, if pal().dark { 22 } else { 20 }))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(mono_text(text, 11.0).color(color));
        });
}

pub(super) fn count_badge(ui: &mut egui::Ui, count: usize) {
    Frame::new()
        .fill(pal().bg_raised_hover)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(mono_text(count.to_string(), 11.0).color(pal().text_secondary));
        });
}

/// Computes `(columns, column_width)` for a responsive row of metric cards so
/// cards wrap to a new row instead of collapsing into narrow vertical slivers.
pub(super) fn metric_grid_layout(
    avail_width: f32,
    item_count: usize,
    min_col_width: f32,
    gap_x: f32,
) -> (usize, f32) {
    let count = item_count.max(1);
    let cols = ((avail_width + gap_x) / (min_col_width + gap_x))
        .floor()
        .max(1.0) as usize;
    let cols = cols.min(count);
    let col_w = ((avail_width - gap_x * (cols.saturating_sub(1) as f32)) / cols as f32).max(1.0);
    (cols, col_w)
}

pub(super) fn metric_pill(ui: &mut egui::Ui, label: &str, value: &str) {
    Frame::new()
        .fill(pal().bg_input)
        .stroke(Stroke::new(1.0, pal().border_hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(body_text(label, 10.5).color(pal().text_muted));
                ui.label(mono_text(value, 13.0).color(pal().text_primary));
            });
        });
}

pub(super) fn labeled_input(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    hint: &str,
    monospace: bool,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(body_text(label, 12.0).color(pal().text_secondary));
        let mut edit = TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 7));
        if monospace {
            edit = edit.font(FontId::monospace(12.5));
        }
        ui.add(edit);
    });
}

pub(super) fn paint_hairline_divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0, pal().border_hairline),
    );
}
