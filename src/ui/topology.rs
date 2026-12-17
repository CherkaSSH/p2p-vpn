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
    let n = s.peers.len();
    let rows = n.div_ceil(2);
    let height = height.max(60.0 + rows as f32 * 88.0);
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

    let mut center = rect.center() - Vec2::new(0.0, 6.0);
    let rx = (rect.width() * 0.35).min(330.0);
    if n == 1 {
        center.x -= rx * 0.68;
    }
    let label_width = (rect.width() * 0.28).min(176.0);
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

    // Two arcs keep neighboring labels a full row apart, even in a dense mesh.
    // Only draw links the local daemon can actually observe.
    let position = |i: usize| {
        if n == 1 {
            return center + Vec2::new(rx * 1.36, 0.0);
        }
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let count = if i % 2 == 0 { rows } else { n / 2 };
        let offset = (i / 2) as f32 - (count - 1) as f32 * 0.5;
        let y = offset * ((height - 124.0) / count.saturating_sub(1).max(1) as f32);
        let x = rx * (1.0 - 0.12 * (y / (height * 0.5)).powi(2));
        center + Vec2::new(side * x, y)
    };
    // Arc the discovery web around the direct paths. In a dense mesh,
    // selecting a node isolates its reported neighbors.
    let mut has_exchange = false;
    for &[a, b] in &s.topology.exchange_links {
        let (Some(left), Some(right)) = (s.peers.get(a), s.peers.get(b)) else {
            continue;
        };
        let focused =
            selected_peer.is_some_and(|id| id == left.endpoint_id || id == right.endpoint_id);
        if selected_peer.is_some() && !focused {
            continue;
        }
        has_exchange = true;
        let (start, end) = (position(a), position(b));
        let mid = start.lerp(end, 0.5);
        let bend = if a % 2 == b % 2 {
            Vec2::new((mid.x - center.x).signum() * (rx * 0.55).min(110.0), 0.0)
        } else {
            let sign = if mid.y > center.y || (mid.y == center.y && start.y > end.y) {
                1.0
            } else {
                -1.0
            };
            Vec2::new(
                0.0,
                sign * if (mid.y - center.y).abs() < 24.0 {
                    94.0
                } else {
                    42.0
                },
            )
        };
        let ink = theme::alpha(
            pal().violet,
            if focused {
                190
            } else if n > 8 {
                38
            } else {
                104
            },
        );
        p.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
            [start, mid + bend, end],
            false,
            Color32::TRANSPARENT,
            Stroke::new(1.2, ink),
        ));
    }
    let show_rtt = n == 1 || (rx >= 128.0 && rows <= 3);
    for (i, peer) in s.peers.iter().enumerate() {
        let pos = position(i);
        let is_direct = peer
            .path
            .as_deref()
            .is_some_and(|pa| pa.starts_with("direct"));
        let is_relay = peer
            .path
            .as_deref()
            .is_some_and(|pa| !pa.starts_with("direct"));
        let is_connected = peer.state == "connected";
        let pr = tracker.rate_for(&peer.endpoint_id);
        let active_traffic = (pr.tx_bps + pr.rx_bps) > 100.0;

        if is_connected && is_direct {
            // Soft glow + crisp direct emerald edge
            if active_traffic {
                p.line_segment(
                    [center, pos],
                    Stroke::new(5.0, theme::alpha(pal().green, 26)),
                );
            }
            p.line_segment(
                [center, pos],
                Stroke::new(1.8, theme::alpha(pal().green, 190)),
            );
            if show_rtt && let Some(rtt) = peer.rtt_ms {
                let pill_pos = center.lerp(pos, 0.58);
                paint_edge_pill(
                    &p,
                    pill_pos,
                    &fill(tr().peers.rtt_ms, &[&format!("{rtt:.0}")]),
                    pal().green,
                );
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
            p.add(egui::Shape::line(
                curve,
                Stroke::new(1.6, theme::alpha(pal().amber, 170)),
            ));
            if !show_rtt {
                continue;
            }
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
                p.line_segment(
                    [a, b],
                    Stroke::new(1.2, theme::alpha(pal().text_muted, 110)),
                );
            }
        }
    }

    // Draw center local node
    p.circle_filled(center, 28.0, theme::alpha(pal().accent, 22));
    p.circle_filled(center, 18.0, theme::mix(pal().bg_card, pal().accent, 0.12));
    p.circle_stroke(center, 18.0, Stroke::new(1.8, pal().accent));
    p.circle_filled(center, 5.0, pal().sky);
    node_name(
        &p,
        center + Vec2::new(0.0, 35.0),
        &s.hostname,
        label_width,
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
    for (i, peer) in s.peers.iter().enumerate() {
        let pos = position(i);
        let is_selected = selected_peer == Some(peer.endpoint_id.as_str());
        let hit = Rect::from_center_size(pos + Vec2::new(0.0, 14.0), Vec2::new(label_width, 72.0));
        let resp = ui.interact(
            hit,
            ui.scope_id().with(("topo_node", &peer.endpoint_id)),
            Sense::click(),
        );
        let hovered = resp.hovered() || resp.has_focus();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &peer.hostname));
        let ring_col = match peer.state.as_str() {
            "connected"
                if peer
                    .path
                    .as_deref()
                    .is_some_and(|pa| pa.starts_with("direct")) =>
            {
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
            p.circle_stroke(
                pos,
                15.5,
                Stroke::new(1.0, theme::alpha(pal().border_strong, 120)),
            );
        }
        p.circle_stroke(
            pos,
            14.0,
            Stroke::new(if is_selected { 2.2 } else { 1.5 }, ring_col),
        );
        p.circle_filled(pos, 4.0, ring_col);

        let name = if peer.hostname.is_empty() {
            short_id(&peer.endpoint_id)
        } else {
            peer.hostname.clone()
        };
        let ink = if is_selected {
            pal().text_strong
        } else {
            pal().text_primary
        };
        node_name(&p, pos + Vec2::new(0.0, 27.0), &name, label_width, ink);
        if let Some(ip) = peer.ip {
            p.text(
                pos + Vec2::new(0.0, 41.0),
                Align2::CENTER_CENTER,
                ip.to_string(),
                FontId::monospace(10.0),
                pal().text_muted,
            );
        }

        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.label(name);
                if let Some(rtt) = peer.rtt_ms {
                    ui.label(fill(tr().peers.rtt_ms, &[&format!("{rtt:.1}")]));
                }
                ui.label(tr().peers.click_to_inspect);
            })
            .clicked()
        {
            clicked_peer = Some(peer.endpoint_id.clone());
        }
    }

    paint_topology_legend(&p, rect, has_exchange);

    clicked_peer
}

fn node_name(p: &egui::Painter, center: Pos2, name: &str, width: f32, ink: Color32) {
    let font = FontId::new(11.5, FontFamily::Name(FONT_SEMIBOLD.into()));
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = p.layout_job(job);
    p.rect_filled(
        Rect::from_center_size(center, galley.size() + Vec2::new(6.0, 0.0)),
        2.0,
        pal().bg_input,
    );
    p.galley(center - galley.size() * 0.5, galley, ink);
}

fn paint_topology_legend(p: &egui::Painter, rect: Rect, has_exchange: bool) {
    let t = &tr().peers;
    let y = rect.top() + 14.0;
    let mut x = rect.left() + 12.0;
    let muted = theme::alpha(pal().text_muted, 160);
    for (label, col, dashed) in [
        (t.topo_legend_direct, pal().green, false),
        (t.topo_legend_relay, pal().amber, false),
        (t.topo_legend_idle, muted, true),
        ("PEX", pal().violet, false),
    ] {
        if label == "PEX" && !has_exchange {
            continue;
        }
        if dashed {
            for k in 0..3 {
                let x0 = x + k as f32 * 4.5;
                p.line_segment(
                    [Pos2::new(x0, y), Pos2::new(x0 + 2.5, y)],
                    Stroke::new(1.4, col),
                );
            }
        } else {
            p.line_segment(
                [Pos2::new(x, y), Pos2::new(x + 12.0, y)],
                Stroke::new(1.8, col),
            );
        }
        let galley = p.layout_no_wrap(
            label.to_owned(),
            FontId::proportional(10.0),
            pal().text_secondary,
        );
        let w = galley.size().x;
        p.galley(
            Pos2::new(x + 16.0, y - galley.size().y * 0.5),
            galley,
            pal().text_secondary,
        );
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
    painter.galley(Pos2::new(rect.left() + 5.0, rect.top() + 2.5), galley, ink);
}
