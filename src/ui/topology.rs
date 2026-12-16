//! Interactive radial mesh topology graph.

use super::*;

/// Interactive radial mesh topology graph (click any peer node to inspect it).
pub(super) fn paint_mesh_topology(
    ui: &mut egui::Ui,
    s: &DaemonStatus,
    tracker: &ThroughputTracker,
    selected_peer: Option<&str>,
    height: f32,
) -> Option<String> {
    let desired = Vec2::new(ui.available_width().max(200.0), height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let p = ui.painter_at(rect);

    // Recessed canvas + subtle technical dot grid
    p.rect_filled(rect, CornerRadius::same(8), pal().bg_input);
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, pal().border_hairline),
        StrokeKind::Inside,
    );
    let dot_col = theme::mix(pal().grid, pal().border_strong, 0.45);
    let mut gx = rect.left() + 18.0;
    while gx < rect.right() - 10.0 {
        let mut gy = rect.top() + 18.0;
        while gy < rect.bottom() - 10.0 {
            p.circle_filled(Pos2::new(gx, gy), 1.0, dot_col);
            gy += 20.0;
        }
        gx += 20.0;
    }

    let center = rect.center();
    let rx = (rect.width() * 0.34).clamp(90.0, 220.0);
    let ry = (rect.height() * 0.29).clamp(52.0, 76.0);
    let mut clicked_peer = None;

    if s.peers.is_empty() {
        p.text(
            Pos2::new(center.x, center.y + 74.0),
            Align2::CENTER_CENTER,
            tr().peers.topo_waiting,
            FontId::proportional(12.0),
            pal().text_muted,
        );
    }

    // Precompute peer node coordinates on a balanced ellipse
    let n = s.peers.len();
    let positions: Vec<Pos2> = (0..n)
        .map(|i| {
            let angle = if n == 1 {
                0.0_f32
            } else if n == 2 {
                if i == 0 { std::f32::consts::PI } else { 0.0 }
            } else {
                -std::f32::consts::FRAC_PI_2
                    + (i as f32 / n as f32) * std::f32::consts::TAU
                    + 0.35
            };
            Pos2::new(center.x + rx * angle.cos(), center.y + ry * angle.sin())
        })
        .collect();

    // Draw edges first (behind nodes)
    for (peer, &pos) in s.peers.iter().zip(&positions) {
        let is_direct = peer.path.as_deref().is_some_and(|pa| pa.starts_with("direct"));
        let is_relay = peer.path.as_deref().is_some_and(|pa| !pa.starts_with("direct"));
        let is_connected = peer.state == "connected";
        let pr = tracker.rate_for(&peer.endpoint_id);
        let active_traffic = (pr.tx_bps + pr.rx_bps) > 100.0;

        if is_connected && is_direct {
            // Soft glow + crisp direct emerald edge
            if active_traffic {
                p.line_segment([center, pos], Stroke::new(5.0, theme::alpha(pal().green, 26)));
            }
            p.line_segment([center, pos], Stroke::new(1.8, theme::alpha(pal().green, 190)));
            if let Some(rtt) = peer.rtt_ms {
                let pill_pos = center.lerp(pos, 0.58);
                paint_edge_pill(&p, pill_pos, &fill(tr().peers.rtt_ms, &[&format!("{rtt:.0}")]), pal().green);
            }
        } else if is_connected && is_relay {
            // Curved quadratic Bezier arc oriented away from the center label
            let mid = center.lerp(pos, 0.5);
            let dir = pos - center;
            let mut perp = Vec2::new(-dir.y, dir.x).normalized() * 26.0;
            if pos.y >= center.y && perp.y > 0.0 {
                perp = -perp;
            }
            let ctrl = mid + perp;
            let curve: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let t = k as f32 / 16.0;
                    let inv = 1.0 - t;
                    Pos2::new(
                        inv * inv * center.x + 2.0 * inv * t * ctrl.x + t * t * pos.x,
                        inv * inv * center.y + 2.0 * inv * t * ctrl.y + t * t * pos.y,
                    )
                })
                .collect();
            p.add(egui::Shape::line(curve, Stroke::new(1.6, theme::alpha(pal().amber, 170))));
            let t = 0.60_f32;
            let inv = 1.0 - t;
            let pill_pos = Pos2::new(
                inv * inv * center.x + 2.0 * inv * t * ctrl.x + t * t * pos.x,
                inv * inv * center.y + 2.0 * inv * t * ctrl.y + t * t * pos.y,
            );
            let lbl = peer.rtt_ms.map_or_else(
                || tr().peers.topo_relay_short.to_owned(),
                |r| fill(tr().peers.topo_relay_rtt, &[&format!("{r:.0}")]),
            );
            paint_edge_pill(&p, pill_pos, &lbl, pal().amber);
        } else {
            // Dashed muted line for connecting/idle peer
            let segs = 10;
            for k in (0..segs).step_by(2) {
                let t0 = k as f32 / segs as f32;
                let t1 = ((k + 1) as f32 / segs as f32).min(1.0);
                let a = center.lerp(pos, t0);
                let b = center.lerp(pos, t1);
                p.line_segment([a, b], Stroke::new(1.2, theme::alpha(pal().text_muted, 110)));
            }
        }
    }

    // Draw center local node
    p.circle_filled(center, 28.0, theme::alpha(pal().accent, 22));
    p.circle_filled(center, 18.0, theme::mix(pal().bg_card, pal().accent, 0.12));
    p.circle_stroke(center, 18.0, Stroke::new(1.8, pal().accent));
    p.circle_filled(center, 5.0, pal().sky);
    p.text(
        Pos2::new(center.x, center.y + 28.0),
        Align2::CENTER_TOP,
        &s.hostname,
        FontId::new(11.5, FontFamily::Name(FONT_SEMIBOLD.into())),
        pal().text_strong,
    );
    p.text(
        Pos2::new(center.x, center.y + 42.0),
        Align2::CENTER_TOP,
        s.local_ip.to_string(),
        FontId::monospace(10.0),
        legible(pal().sky),
    );

    // Draw interactive peer nodes
    for (peer, &pos) in s.peers.iter().zip(&positions) {
        let is_selected = selected_peer == Some(peer.endpoint_id.as_str());
        let hit = Rect::from_center_size(pos, Vec2::splat(44.0));
        let resp = ui.interact(
            hit,
            ui.scope_id().with(("topo_node", &peer.endpoint_id)),
            Sense::click(),
        );
        let hovered = resp.hovered();
        let ring_col = match peer.state.as_str() {
            "connected" if peer.path.as_deref().is_some_and(|pa| pa.starts_with("direct")) => {
                pal().green
            }
            "connected" => pal().amber,
            "connecting" | "dialing" => pal().amber,
            _ => pal().text_muted,
        };

        if is_selected || hovered {
            p.circle_filled(pos, 22.0, theme::alpha(ring_col, 36));
        }
        p.circle_filled(pos, 14.0, pal().bg_card);
        if !is_selected && !hovered {
            p.circle_stroke(pos, 15.5, Stroke::new(1.0, theme::alpha(pal().border_strong, 120)));
        }
        p.circle_stroke(
            pos,
            14.0,
            Stroke::new(if is_selected { 2.2 } else { 1.5 }, ring_col),
        );
        p.circle_filled(pos, 4.0, ring_col);

        let label_y = if pos.y < center.y - 10.0 {
            pos.y - 22.0
        } else {
            pos.y + 22.0
        };
        let name = if peer.hostname.is_empty() {
            short_id(&peer.endpoint_id)
        } else {
            peer.hostname.clone()
        };
        p.text(
            Pos2::new(pos.x, label_y),
            Align2::CENTER_CENTER,
            name,
            FontId::new(11.5, FontFamily::Name(FONT_SEMIBOLD.into())),
            if is_selected {
                pal().text_strong
            } else {
                pal().text_primary
            },
        );
        if let Some(ip) = peer.ip {
            let ip_y = if pos.y < center.y - 10.0 {
                label_y - 13.0
            } else {
                label_y + 13.0
            };
            p.text(
                Pos2::new(pos.x, ip_y),
                Align2::CENTER_CENTER,
                ip.to_string(),
                FontId::monospace(10.0),
                pal().text_muted,
            );
        }

        if resp.on_hover_text(tr().peers.click_to_inspect).clicked() {
            clicked_peer = Some(peer.endpoint_id.clone());
        }
    }

    paint_topology_legend(&p, rect);

    clicked_peer
}

/// Compact top-left key for the three edge styles.
fn paint_topology_legend(p: &egui::Painter, rect: Rect) {
    let t = &tr().peers;
    let y = rect.top() + 14.0;
    let mut x = rect.left() + 12.0;
    let muted = theme::alpha(pal().text_muted, 160);
    for (label, col, dashed) in [
        (t.topo_legend_direct, pal().green, false),
        (t.topo_legend_relay, pal().amber, false),
        (t.topo_legend_idle, muted, true),
    ] {
        if dashed {
            for k in 0..3 {
                let x0 = x + k as f32 * 4.5;
                p.line_segment([Pos2::new(x0, y), Pos2::new(x0 + 2.5, y)], Stroke::new(1.4, col));
            }
        } else {
            p.line_segment([Pos2::new(x, y), Pos2::new(x + 12.0, y)], Stroke::new(1.8, col));
        }
        let galley = p.layout_no_wrap(label.to_owned(), FontId::proportional(10.0), pal().text_secondary);
        let w = galley.size().x;
        p.galley(Pos2::new(x + 16.0, y - galley.size().y * 0.5), galley, pal().text_secondary);
        x += 16.0 + w + 12.0;
    }
}

pub(super) fn paint_edge_pill(painter: &egui::Painter, center: Pos2, text: &str, color: Color32) {
    let ink = legible(color);
    let galley = painter.layout_no_wrap(text.to_string(), FontId::monospace(9.5), ink);
    let rect = Rect::from_center_size(
        center,
        Vec2::new(galley.size().x + 10.0, galley.size().y + 5.0),
    );
    painter.rect_filled(rect, CornerRadius::same(8), pal().bg_card);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, theme::alpha(color, if pal().dark { 100 } else { 170 })),
        StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(rect.left() + 5.0, rect.top() + 2.5),
        galley,
        ink,
    );
}
