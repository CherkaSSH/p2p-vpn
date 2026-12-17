//! Aligned peer rows and the inline peer inspector.

use super::*;

const STACKED_WIDTH: f32 = 540.0;

pub(super) fn peer_cols(left: f32, width: f32) -> PeerCols {
    let compact = width < 660.0;
    if width < STACKED_WIDTH {
        PeerCols {
            compact: true,
            peer_x: left + 16.0,
            ip_x: left + 20.0,
            path_x: left + 148.0,
            rtt_x: left + 218.0,
            rate_x: left + width - 28.0,
            total_x: 0.0,
            uptime_x: 0.0,
        }
    } else if compact {
        PeerCols {
            compact: true,
            peer_x: left + 16.0,
            ip_x: left + width * 0.28,
            path_x: left + width * 0.49,
            rtt_x: left + width * 0.61,
            rate_x: left + width - 28.0,
            total_x: 0.0,
            uptime_x: 0.0,
        }
    } else {
        PeerCols {
            compact: false,
            peer_x: left + 16.0,
            ip_x: left + width * 0.24,
            path_x: left + width * 0.39,
            rtt_x: left + width * 0.49,
            rate_x: left + width * 0.60,
            total_x: left + width * 0.77,
            uptime_x: left + width * 0.88,
        }
    }
}

/// Status color text drawn over a pale tint of itself: on light themes the raw hue is too
/// faint, so pull it toward the strongest text color for contrast.
pub(super) fn legible(c: Color32) -> Color32 {
    if pal().dark {
        c
    } else {
        theme::mix(c, pal().text_strong, 0.3)
    }
}

fn state_color(state: &str) -> Color32 {
    match state {
        "connected" => pal().green,
        "connecting" | "dialing" => pal().amber,
        _ => pal().text_muted,
    }
}

fn state_label(state: &str) -> &str {
    match state {
        "connecting" | "dialing" => tr().peers.state_connecting,
        other => i18n::peer_state(other),
    }
}

pub(super) fn paint_peer_table_header(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let c = peer_cols(rect.left(), rect.width());
    let t = &tr().peers;
    let font = FontId::new(10.0, FontFamily::Name(FONT_SEMIBOLD.into()));
    let cy = rect.center().y;
    // Each label is clipped to its own column so long translations can never bleed over.
    let col = |x0: f32, x1: f32, align: Align2, label: &str| {
        let x = if align == Align2::RIGHT_CENTER { x1 } else { x0 };
        ui.painter_at(Rect::from_x_y_ranges(x0..=x1, rect.y_range())).text(
            Pos2::new(x, cy),
            align,
            label,
            font.clone(),
            pal().text_muted,
        );
    };
    if width < STACKED_WIDTH {
        col(c.peer_x, c.rate_x - 108.0, Align2::LEFT_CENTER, t.col_peer);
        col(c.rate_x - 100.0, c.rate_x, Align2::RIGHT_CENTER, t.col_rate);
        return;
    }
    col(c.peer_x, c.ip_x - 8.0, Align2::LEFT_CENTER, t.col_peer);
    col(c.ip_x, c.path_x - 6.0, Align2::LEFT_CENTER, t.col_ip);
    col(c.path_x, c.rtt_x - 6.0, Align2::LEFT_CENTER, t.col_path);
    if c.compact {
        col(c.rtt_x, c.rate_x - 64.0, Align2::LEFT_CENTER, t.col_rtt);
        col(c.rate_x - 60.0, c.rate_x, Align2::RIGHT_CENTER, t.col_rate);
    } else {
        col(c.rtt_x, c.rate_x - 6.0, Align2::LEFT_CENTER, t.col_rtt);
        col(c.rate_x, c.total_x - 6.0, Align2::LEFT_CENTER, t.col_rate);
        col(c.total_x, c.uptime_x - 6.0, Align2::LEFT_CENTER, t.col_total);
        col(c.uptime_x, rect.right() - 24.0, Align2::LEFT_CENTER, t.col_uptime);
    }
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, pal().border_hairline),
    );
}

pub(super) fn paint_peer_row(
    ui: &mut egui::Ui,
    width: f32,
    peer: &PeerStatus,
    rate: PeerRate,
    selected: bool,
) -> PeerRowAction {
    let t = &tr().peers;
    let stacked = width < STACKED_WIDTH;
    let row_h = if stacked { 78.0 } else { 50.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();

    if selected {
        p.rect_filled(rect, CornerRadius::ZERO, pal().bg_card_active);
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
            CornerRadius::ZERO,
            pal().accent,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::ZERO, pal().bg_card_hover);
    }

    p.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, pal().border_hairline),
    );

    let cols = peer_cols(rect.left(), rect.width());
    let cy = rect.top() + 25.0;

    // Col 0: Status dot + Hostname + short endpoint ID
    let state_col = state_color(&peer.state);
    let dot_pos = Pos2::new(cols.peer_x + 4.0, cy);
    if peer.state == "connected" {
        p.circle_filled(dot_pos, 6.0, theme::alpha(state_col, 40));
    }
    p.circle_filled(dot_pos, 3.4, state_col);

    let name = if peer.hostname.is_empty() {
        short_id(&peer.endpoint_id)
    } else {
        peer.hostname.clone()
    };
    let peer_clip = Rect::from_min_max(
        Pos2::new(cols.peer_x + 14.0, rect.top()),
        Pos2::new(
            if stacked {
                cols.rate_x - 108.0
            } else {
                cols.ip_x - 8.0
            },
            rect.bottom(),
        ),
    );
    let p_peer = ui.painter_at(peer_clip);
    p_peer.text(
        Pos2::new(cols.peer_x + 15.0, cy - 7.5),
        Align2::LEFT_CENTER,
        name,
        FontId::new(13.0, FontFamily::Name(FONT_SEMIBOLD.into())),
        if selected {
            pal().text_strong
        } else {
            pal().text_primary
        },
    );
    p_peer.text(
        Pos2::new(cols.peer_x + 15.0, cy + 8.5),
        Align2::LEFT_CENTER,
        short_id(&peer.endpoint_id),
        FontId::monospace(10.5),
        pal().text_muted,
    );

    // Put the address, path and latency together below the identity and rates.
    let identity_y = cy;
    let cy = if stacked {
        rect.bottom() - 19.0
    } else {
        identity_y
    };
    // Col 1: Virtual IP (clickable pill)
    let mut ip_clicked = false;
    if let Some(ip) = peer.ip {
        let ip_w = (cols.path_x - cols.ip_x - 8.0).clamp(76.0, 122.0);
        let ip_rect = Rect::from_min_size(Pos2::new(cols.ip_x - 4.0, cy - 11.0), Vec2::new(ip_w, 22.0));
        let ip_resp = ui.interact(
            ip_rect,
            ui.scope_id().with(("peer_ip", &peer.endpoint_id)),
            Sense::click(),
        );
        p.rect_filled(
            ip_rect,
            CornerRadius::same(5),
            theme::alpha(pal().sky, if ip_resp.hovered() { 40 } else { 18 }),
        );
        ui.painter_at(ip_rect).text(
            Pos2::new(ip_rect.left() + 6.0, cy),
            Align2::LEFT_CENTER,
            ip.to_string(),
            FontId::monospace(11.5),
            legible(pal().sky),
        );
        if ip_resp.on_hover_text(format!("{ip} · {}", t.click_to_copy_ip)).clicked() {
            ip_clicked = true;
        }
    } else {
        p.text(
            Pos2::new(cols.ip_x, cy),
            Align2::LEFT_CENTER,
            "-",
            FontId::monospace(12.0),
            pal().text_muted,
        );
    }

    // Col 2: Path badge, sized to its (localized) label
    match peer.path.as_deref() {
        Some(path) => {
            let (label, col) = if path.starts_with("direct") {
                (t.path_direct_short, pal().green)
            } else {
                (t.path_relay_short, pal().amber)
            };
            let ink = legible(col);
            let galley = p.layout_no_wrap(
                label.to_owned(),
                FontId::new(10.5, FontFamily::Name(FONT_SEMIBOLD.into())),
                ink,
            );
            let badge_w = (galley.size().x + 16.0).max(50.0);
            let badge_rect = Rect::from_min_size(Pos2::new(cols.path_x, cy - 10.0), Vec2::new(badge_w, 20.0));
            p.rect_filled(badge_rect, CornerRadius::same(10), theme::alpha(col, 24));
            p.rect_stroke(
                badge_rect,
                CornerRadius::same(10),
                Stroke::new(1.0, theme::alpha(col, 90)),
                StrokeKind::Inside,
            );
            p.galley(badge_rect.center() - galley.size() * 0.5, galley, ink);
        }
        None => {
            p.text(
                Pos2::new(cols.path_x, cy),
                Align2::LEFT_CENTER,
                "-",
                FontId::proportional(12.0),
                pal().text_muted,
            );
        }
    }

    // Col 3: Latency
    let (rtt_str, rtt_col) = match peer.rtt_ms {
        Some(ms) => {
            let col = if ms < 35.0 {
                legible(pal().green)
            } else if ms < 100.0 {
                pal().text_primary
            } else {
                legible(pal().amber)
            };
            (fill(t.rtt_ms, &[&format!("{ms:.1}")]), col)
        }
        None => ("-".into(), pal().text_muted),
    };
    p.text(
        Pos2::new(cols.rtt_x, cy),
        Align2::LEFT_CENTER,
        rtt_str,
        FontId::monospace(11.5),
        rtt_col,
    );

    let cy = identity_y;
    // Col 4: Rate TX / RX stacked (right-aligned in compact mode for a crisp edge)
    let tx_txt = fill(t.rate_tx, &[&format_rate(rate.tx_bps)]);
    let rx_txt = fill(t.rate_rx, &[&format_rate(rate.rx_bps)]);
    if cols.compact {
        p.text(
            Pos2::new(cols.rate_x, cy - 7.0),
            Align2::RIGHT_CENTER,
            tx_txt,
            FontId::monospace(10.5),
            legible(pal().violet),
        );
        p.text(
            Pos2::new(cols.rate_x, cy + 8.0),
            Align2::RIGHT_CENTER,
            rx_txt,
            FontId::monospace(10.5),
            legible(pal().sky),
        );
    } else {
        let p_rate = ui.painter_at(Rect::from_min_max(
            Pos2::new(cols.rate_x, rect.top()),
            Pos2::new(cols.total_x - 6.0, rect.bottom()),
        ));
        p_rate.text(
            Pos2::new(cols.rate_x, cy - 7.0),
            Align2::LEFT_CENTER,
            tx_txt,
            FontId::monospace(10.5),
            legible(pal().violet),
        );
        p_rate.text(
            Pos2::new(cols.rate_x, cy + 8.0),
            Align2::LEFT_CENTER,
            rx_txt,
            FontId::monospace(10.5),
            legible(pal().sky),
        );

        let c = &peer.counters;
        let drops = c.tx_dropped + c.rx_dropped + c.spoofed_drops;
        let p_total = ui.painter_at(Rect::from_min_max(
            Pos2::new(cols.total_x, rect.top()),
            Pos2::new(cols.uptime_x - 6.0, rect.bottom()),
        ));
        p_total.text(
            Pos2::new(cols.total_x, cy - 7.0),
            Align2::LEFT_CENTER,
            format_bytes(c.tx_bytes + c.rx_bytes),
            FontId::monospace(11.5),
            pal().text_secondary,
        );
        p_total.text(
            Pos2::new(cols.total_x, cy + 8.0),
            Align2::LEFT_CENTER,
            t.drops_count.fmt(drops),
            FontId::monospace(10.5),
            if drops > 0 {
                legible(pal().red)
            } else {
                pal().text_muted
            },
        );

        p.text(
            Pos2::new(cols.uptime_x, cy),
            Align2::LEFT_CENTER,
            peer.connected_secs.map_or("-".into(), format_duration),
            FontId::monospace(11.5),
            pal().text_muted,
        );
    }

    // Crisp vector expand chevron at far right
    let chev_x = rect.right() - 14.0;
    let chev_col = if selected {
        pal().accent
    } else if hovered {
        pal().text_secondary
    } else {
        theme::mix(pal().text_muted, pal().bg_card, 0.35)
    };
    let chev_stroke = Stroke::new(1.4, chev_col);
    if selected {
        p.line_segment(
            [Pos2::new(chev_x - 3.2, cy - 1.5), Pos2::new(chev_x, cy + 2.0)],
            chev_stroke,
        );
        p.line_segment(
            [Pos2::new(chev_x, cy + 2.0), Pos2::new(chev_x + 3.2, cy - 1.5)],
            chev_stroke,
        );
    } else {
        p.line_segment(
            [Pos2::new(chev_x - 1.5, cy - 3.2), Pos2::new(chev_x + 2.0, cy)],
            chev_stroke,
        );
        p.line_segment(
            [Pos2::new(chev_x + 2.0, cy), Pos2::new(chev_x - 1.5, cy + 3.2)],
            chev_stroke,
        );
    }

    if ip_clicked {
        PeerRowAction::CopyIp(peer.ip.map_or_else(String::new, |ip| ip.to_string()))
    } else if resp.clicked() {
        PeerRowAction::ToggleSelect
    } else {
        PeerRowAction::None
    }
}

pub(super) enum PeerInspectorAction {
    None,
    CopyId(String),
    RemovePeer(String),
}

pub(super) fn paint_peer_inspector(
    ui: &mut egui::Ui,
    p: &PeerStatus,
    now_ms: u64,
) -> PeerInspectorAction {
    let mut action = PeerInspectorAction::None;
    let c = &p.counters;
    let t = &tr().peers;

    Frame::new()
        .fill(pal().bg_input)
        .stroke(Stroke::new(1.0, pal().border_hairline))
        .inner_margin(Margin::symmetric(20, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                card_kicker(ui, t.inspector_endpoint_id);
                status_pill(ui, legible(state_color(&p.state)), state_label(&p.state));
                if secondary_button(ui, t.copy_id).clicked() {
                    action = PeerInspectorAction::CopyId(p.endpoint_id.clone());
                }
                let remove = danger_ghost_button(ui, tr().forms.remove);
                egui::Popup::menu(&remove)
                    .id(remove.id.with(&p.endpoint_id))
                    .width(268.0)
                    .show(|ui| {
                        let label = format!("{} ({})", p.hostname, short_id(&p.endpoint_id));
                        ui.label(fill(tr().app.remove_peer, &[&label]));
                        ui.horizontal_wrapped(|ui| {
                            if secondary_button(ui, tr().app.priv_cancel).clicked() {
                                ui.close();
                            }
                            if danger_ghost_button(ui, tr().forms.remove).clicked() {
                                action = PeerInspectorAction::RemovePeer(p.endpoint_id.clone());
                                ui.close();
                            }
                        });
                    });
            });
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(mono_text(&p.endpoint_id, 11.5).color(pal().text_secondary)).wrap(),
            );
            if c.tx_bytes.saturating_add(c.rx_bytes) > 0 {
                ui.add_space(10.0);
                paint_traffic_split(ui, c.tx_bytes, c.rx_bytes);
            }
            ui.add_space(10.0);
            let drops = c.tx_dropped + c.rx_dropped + c.spoofed_drops;
            let tx_val = fill(t.bytes_pkts, &[&format_bytes(c.tx_bytes), &c.tx_packets]);
            let rx_val = fill(t.bytes_pkts, &[&format_bytes(c.rx_bytes), &c.rx_packets]);
            let frag_val = fill(t.fragments_fmt, &[&c.frag_tx, &c.frag_rx, &c.frag_dropped]);
            let seen_val = format_age(p.last_seen_ms, now_ms);
            let count = 4 + usize::from(drops > 0);
            let gap = Vec2::new(8.0, 6.0);
            let (cols, col_w) = metric_grid_layout(ui.available_width(), count, 165.0, gap.x);
            let mut idx = 0usize;
            while idx < count {
                if idx > 0 {
                    ui.add_space(gap.y);
                }
                let row_end = (idx + cols).min(count);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = gap;
                    for slot in idx..row_end {
                        ui.allocate_ui(Vec2::new(col_w, 0.0), |ui| {
                            let adjusted = if drops > 0 { slot } else { slot + 1 };
                            match adjusted {
                                0 => drops_pill(ui, c, drops),
                                1 => metric_pill(ui, t.metric_tx, &tx_val),
                                2 => metric_pill(ui, t.metric_rx, &rx_val),
                                3 => metric_pill(ui, t.metric_fragments, &frag_val),
                                _ => metric_pill(ui, t.metric_last_seen, &seen_val),
                            }
                        });
                    }
                });
                idx = row_end;
            }
        });

    action
}

/// Slim upload/download proportion bar with percentage + byte captions underneath.
fn paint_traffic_split(ui: &mut egui::Ui, tx: u64, rx: u64) {
    let t = &tr().peers;
    let frac = (tx as f64 / (tx as f64 + rx as f64)) as f32;
    let tx_pct = (frac * 100.0).round() as u32;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), pal().bg_raised);
    let bar = rect.shrink(1.0);
    let split_x = bar.left() + bar.width() * frac;
    let round = |on: bool| u8::from(on) * 2;
    if tx > 0 {
        painter.rect_filled(
            Rect::from_min_max(bar.min, Pos2::new(split_x, bar.bottom())),
            CornerRadius {
                nw: 2,
                sw: 2,
                ne: round(rx == 0),
                se: round(rx == 0),
            },
            pal().violet,
        );
    }
    if rx > 0 {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(split_x, bar.top()), bar.max),
            CornerRadius {
                nw: round(tx == 0),
                sw: round(tx == 0),
                ne: 2,
                se: 2,
            },
            pal().sky,
        );
    }
    if tx > 0 && rx > 0 {
        painter.line_segment(
            [Pos2::new(split_x, bar.top()), Pos2::new(split_x, bar.bottom())],
            Stroke::new(1.5, pal().bg_input),
        );
    }

    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(
            mono_text(fill(t.ratio_tx, &[&tx_pct, &format_bytes(tx)]), 10.5)
                .color(legible(pal().violet)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                mono_text(fill(t.ratio_rx, &[&(100 - tx_pct), &format_bytes(rx)]), 10.5)
                    .color(legible(pal().sky)),
            );
        });
    });
}

/// Warning pill shown only when the peer has dropped packets; red once drops reach 1% of traffic.
fn drops_pill(ui: &mut egui::Ui, c: &p2p_vpn::routing::CounterSnapshot, drops: u64) {
    let t = &tr().peers;
    let packets = c.tx_packets + c.rx_packets + drops;
    let col = if drops * 100 >= packets {
        pal().red
    } else {
        pal().amber
    };
    let ink = legible(col);
    Frame::new()
        .fill(theme::alpha(col, 22))
        .stroke(Stroke::new(1.0, theme::alpha(col, 90)))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 2.8, col);
                    ui.label(body_text(t.metric_drops, 10.5).color(ink));
                });
                ui.label(
                    mono_text(
                        fill(t.drops_detail, &[&c.tx_dropped, &c.rx_dropped, &c.spoofed_drops]),
                        13.0,
                    )
                    .color(ink),
                );
            });
        });
}

pub(super) fn paint_offline_peer_row(
    ui: &mut egui::Ui,
    name: &str,
    ip: Option<String>,
    endpoint_id: &str,
    source: &str,
    source_color: Color32,
    last_seen: &str,
) {
    paint_hairline_divider(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(semibold(name, 13.0).color(pal().text_primary));
                        if let Some(ip) = ip {
                            info_chip(ui, &ip, legible(pal().sky));
                        }
                    });
                    ui.label(mono_text(short_id(endpoint_id), 11.0).color(pal().text_muted))
                        .on_hover_text(endpoint_id);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(mono_text(last_seen, 11.5).color(pal().text_muted));
                    info_chip(ui, source, legible(source_color));
                });
            });
        });
}
