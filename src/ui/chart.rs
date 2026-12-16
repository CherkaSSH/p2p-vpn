//! Smooth gradient area chart.

use super::*;

pub(super) fn paint_area_chart(ui: &mut egui::Ui, history: &VecDeque<PeerRate>, height: f32) {
    let desired = Vec2::new(ui.available_width().max(160.0), height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(8), pal().bg_input);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, pal().border_hairline),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(12.0, 11.0));
    let grid_stroke = Stroke::new(1.0, pal().grid);

    for frac in [0.0_f32, 0.5, 1.0] {
        let y = inner.bottom() - frac * inner.height();
        painter.line_segment(
            [Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)],
            grid_stroke,
        );
    }

    if history.len() < 2 {
        painter.text(
            inner.center(),
            Align2::CENTER_CENTER,
            tr().peers.chart_collecting,
            FontId::proportional(11.5),
            pal().text_muted,
        );
        return;
    }

    let max_val = history
        .iter()
        .map(|r| r.tx_bps.max(r.rx_bps))
        .fold(1024.0_f64, f64::max)
        * 1.15;

    let slots = history.len().clamp(8, HISTORY_LEN);
    let step_x = inner.width() / (slots.saturating_sub(1).max(1) as f32);
    let offset = slots.saturating_sub(history.len());

    let to_pos = |idx: usize, val: f64| -> Pos2 {
        let x = inner.left() + ((offset + idx) as f32) * step_x;
        let norm = (val / max_val).clamp(0.0, 1.0) as f32;
        let y = inner.bottom() - norm * inner.height();
        Pos2::new(x, y)
    };

    let rx_raw: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, r)| to_pos(i, r.rx_bps))
        .collect();
    let tx_raw: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, r)| to_pos(i, r.tx_bps))
        .collect();

    let rx_smooth = smooth_spline(&rx_raw, inner.top(), inner.bottom());
    let tx_smooth = smooth_spline(&tx_raw, inner.top(), inner.bottom());

    paint_filled_area(&painter, &rx_smooth, inner.bottom(), pal().sky, 56);
    paint_filled_area(&painter, &tx_smooth, inner.bottom(), pal().violet, 40);

    painter.add(egui::Shape::line(rx_smooth, Stroke::new(1.9, pal().sky)));
    painter.add(egui::Shape::line(tx_smooth, Stroke::new(1.9, pal().violet)));

    // Subtle glowing live endpoint dots on the latest sample
    for (last, col) in [(rx_raw.last(), pal().sky), (tx_raw.last(), pal().violet)] {
        if let Some(&pt) = last {
            painter.circle_filled(pt, 5.5, theme::alpha(col, 55));
            painter.circle_filled(pt, 2.7, col);
        }
    }

    // Interactive hover crosshair + floating tooltip pill
    if let Some(pointer) = resp.hover_pos()
        && inner.contains(pointer)
    {
        let rel = ((pointer.x - inner.left()) / step_x).round() as isize - offset as isize;
        if rel >= 0 && (rel as usize) < history.len() {
            let idx = rel as usize;
            let x = rx_raw[idx].x;
            painter.line_segment(
                [Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())],
                Stroke::new(1.0, theme::alpha(pal().text_secondary, 95)),
            );
            painter.circle_filled(rx_raw[idx], 3.5, pal().sky);
            painter.circle_filled(tx_raw[idx], 3.5, pal().violet);

            let sample = history[idx];
            let tip = fill(
                tr().peers.chart_tooltip,
                &[&format_rate(sample.rx_bps), &format_rate(sample.tx_bps)],
            );
            let galley =
                painter.layout_no_wrap(tip, FontId::monospace(10.5), pal().text_primary);
            let tip_w = galley.size().x + 14.0;
            let tip_h = galley.size().y + 8.0;
            let tip_x = (x - tip_w * 0.5)
                .min(inner.right() - tip_w)
                .max(inner.left());
            let tip_rect = Rect::from_min_size(Pos2::new(tip_x, inner.top()), Vec2::new(tip_w, tip_h));
            painter.rect_filled(
                tip_rect.translate(Vec2::new(0.0, 2.0)).expand(1.0),
                CornerRadius::same(6),
                pal().shadow,
            );
            painter.rect_filled(tip_rect, CornerRadius::same(5), pal().bg_card);
            painter.rect_stroke(
                tip_rect,
                CornerRadius::same(5),
                Stroke::new(1.0, pal().border_strong),
                StrokeKind::Inside,
            );
            painter.galley(
                Pos2::new(tip_rect.left() + 7.0, tip_rect.top() + 4.0),
                galley,
                pal().text_primary,
            );
        }
    }
}

/// Catmull-Rom smooth curve interpolation clamped within `[min_y, max_y]`.
pub(super) fn smooth_spline(pts: &[Pos2], min_y: f32, max_y: f32) -> Vec<Pos2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let steps = 6usize;
    let mut out = Vec::with_capacity((pts.len() - 1) * steps + 1);
    for i in 0..(pts.len() - 1) {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 < pts.len() { pts[i + 2] } else { pts[pts.len() - 1] };

        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(Pos2::new(x, y.clamp(min_y, max_y)));
        }
    }
    if let Some(&last) = pts.last() {
        out.push(last);
    }
    out
}

pub(super) fn paint_filled_area(
    painter: &egui::Painter,
    pts: &[Pos2],
    baseline_y: f32,
    color: Color32,
    top_alpha: u8,
) {
    if pts.len() < 2 {
        return;
    }
    let top = theme::alpha(color, top_alpha);
    let bottom = theme::alpha(color, 2);

    let mut mesh = Mesh::default();
    for pair in pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let b0 = Pos2::new(p0.x, baseline_y);
        let b1 = Pos2::new(p1.x, baseline_y);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(p0, top);
        mesh.colored_vertex(p1, top);
        mesh.colored_vertex(b1, bottom);
        mesh.colored_vertex(b0, bottom);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}
