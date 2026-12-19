//! KPI cards and offline summary cards.

use super::*;

/// Fixed-size surface card with a short accent bar on its top edge.
///
/// `add_contents` receives the inner content width. Cards in one row share the same
/// outer `height`, so their top and bottom edges line up exactly.
fn fixed_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    accent: Color32,
    add_contents: impl FnOnce(&mut egui::Ui, f32),
) {
    ui.allocate_ui_with_layout(Vec2::new(width, height), Layout::top_down(Align::LEFT), |ui| {
        ui.set_max_width(width);
        let card = show_surface_card(ui, Margin::same(16), |ui| {
            let inner_w = (width - 32.0).max(80.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.set_min_height((height - 32.0).max(40.0));
            add_contents(ui, inner_w);
        });
        if pal().flat {
            return;
        }
        let r = card.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_size(Pos2::new(r.left() + 16.0, r.top()), Vec2::new(28.0, 2.0)),
            CornerRadius::same(1),
            accent,
        );
    });
}

/// Kicker on the left, a single-line (truncated) detail label on the right.
fn card_header(ui: &mut egui::Ui, kicker: &str, detail: RichText) -> egui::Response {
    ui.horizontal(|ui| {
        card_kicker(ui, kicker);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(detail).truncate())
        })
        .inner
    })
    .inner
}

pub(super) fn render_device_kpi(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    s: &DaemonStatus,
    copy_req: &mut Option<(String, &'static str)>,
) {
    let d = &tr().dashboard;
    let what_ip = tr().common.what_virtual_ip;
    fixed_card(ui, width, height, pal().accent, |ui, _| {
        card_header(
            ui,
            d.this_device,
            body_text(&s.hostname, 12.0).color(pal().text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ip_clicked = ui
                .add(
                    egui::Label::new(mono_text(s.local_ip.to_string(), 19.0).color(pal().text_primary))
                        .sense(Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(d.click_copy_ip)
                .clicked();
            if icon_copy_button(ui, d.copy_ip) || ip_clicked {
                *copy_req = Some((s.local_ip.to_string(), what_ip));
            }
        });
        ui.add_space(6.0);
        // Same pill height as the MESH HEALTH relay pill.
        Frame::new()
            .fill(pal().bg_input)
            .stroke(Stroke::new(1.0, pal().border_hairline))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(8, 2))
            .show(ui, |ui| {
                if ui
                    .add(
                        egui::Label::new(
                            mono_text(short_id(&s.endpoint_id), 11.0).color(pal().text_secondary),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(fill(d.click_copy_id, &[&s.endpoint_id]))
                    .clicked()
                {
                    *copy_req = Some((s.endpoint_id.clone(), tr().common.what_endpoint_id));
                }
            });
    });
}

pub(super) fn render_health_kpi(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    s: &DaemonStatus,
    connected: usize,
) {
    let d = &tr().dashboard;
    let p = pal();
    let accent = if connected > 0 {
        p.green
    } else if s.peers.is_empty() {
        p.text_muted
    } else {
        p.amber
    };
    fixed_card(ui, width, height, accent, |ui, _| {
        let direct = s.peers.iter().filter(|peer| {
            peer.state == "connected" && peer.path.as_deref().is_some_and(|p| p.starts_with("direct"))
        });
        let count = direct.clone().count();
        let detail = body_text(d.direct.fmt(count as u64), 11.0).color(p.text_muted);
        let lbl = card_header(ui, d.mesh_health, detail);
        if count > 0 {
            lbl.on_hover_ui(|ui| {
                for peer in direct {
                    if let Some(ip) = peer.ip {
                        ui.label(format!("{}  {ip}", peer.hostname));
                    } else {
                        ui.label(&peer.hostname);
                    }
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                semibold(connected.to_string(), 20.5)
                    .color(if connected > 0 { p.green } else { p.text_strong }),
            );
            ui.add(
                egui::Label::new(
                    body_text(d.peers_online.fmt(s.peers.len() as u64), 12.5)
                        .color(p.text_secondary),
                )
                .truncate(),
            );
        });
        ui.add_space(6.0);
        if let Some(r) = s.home_relays.first() {
            let c = if r.connected { p.green } else { p.red };
            status_pill(ui, c, &short_relay_host(&r.url)).on_hover_text(&r.url);
        } else {
            ui.label(body_text(d.no_home_relay, 11.5).color(p.text_muted));
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_bandwidth_kpi(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    _s: &DaemonStatus,
    rate: PeerRate,
    total_rx: u64,
    total_tx: u64,
    wide_row: bool,
) {
    let d = &tr().dashboard;
    let p = pal();
    fixed_card(ui, width, height, p.sky, |ui, inner_w| {
        card_kicker(ui, d.live_bandwidth);
        ui.add_space(7.0);
        if wide_row {
            let half = (inner_w - 24.0) * 0.5;
            let column = |ui: &mut egui::Ui, dot: Color32, bps: f64, total: String| {
                ui.allocate_ui_with_layout(Vec2::new(half, 42.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        paint_legend_dot(ui, dot);
                        ui.label(mono_text(format_rate(bps), 16.5).color(p.text_primary));
                    });
                    ui.add(egui::Label::new(mono_text(total, 11.0).color(p.text_muted)).truncate());
                });
            };
            ui.horizontal(|ui| {
                column(ui, p.sky, rate.rx_bps, fill(d.received, &[&format_bytes(total_rx)]));
                // Hairline vertical divider
                let (div, _) = ui.allocate_exact_size(Vec2::new(1.0, 38.0), Sense::hover());
                ui.painter().line_segment(
                    [div.center_top(), div.center_bottom()],
                    Stroke::new(1.0, p.border_hairline),
                );
                ui.add_space(10.0);
                column(ui, p.violet, rate.tx_bps, fill(d.sent, &[&format_bytes(total_tx)]));
            });
        } else {
            let row = |ui: &mut egui::Ui, dot: Color32, label: &str, bps: f64, total: u64| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    paint_legend_dot(ui, dot);
                    ui.label(body_text(label, 11.0).color(p.text_muted));
                    ui.label(mono_text(format_rate(bps), 14.0).color(p.text_primary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(mono_text(format_bytes(total), 11.5).color(p.text_muted));
                    });
                });
            };
            row(ui, p.sky, d.rx, rate.rx_bps, total_rx);
            ui.add_space(6.0);
            row(ui, p.violet, d.tx, rate.tx_bps, total_tx);
        }
    });
}

pub(super) fn render_offline_identity_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    cfg: &Config,
    endpoint_id: &str,
    copy_req: &mut Option<(String, &'static str)>,
) {
    let d = &tr().dashboard;
    let c = &tr().common;
    fixed_card(ui, width, height, pal().accent, |ui, _| {
        card_header(
            ui,
            d.node_identity,
            semibold(&cfg.network.hostname, 12.5).color(pal().text_secondary),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(mono_text(cfg.interface.ip.to_string(), 19.0).color(pal().sky));
            if icon_copy_button(ui, d.copy_ip) {
                *copy_req = Some((cfg.interface.ip.to_string(), c.what_virtual_ip));
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(mono_text(short_id(endpoint_id), 12.0).color(pal().text_secondary))
                .on_hover_text(endpoint_id);
            if icon_copy_button(ui, d.copy_id) {
                *copy_req = Some((endpoint_id.to_string(), c.what_endpoint_id));
            }
        });
    });
}

pub(super) fn render_offline_interface_card(ui: &mut egui::Ui, width: f32, height: f32, cfg: &Config) {
    let d = &tr().dashboard;
    let p = pal();
    let on_off = |on: bool| if on { d.on } else { d.off };
    fixed_card(ui, width, height, p.violet, |ui, _| {
        card_kicker(ui, d.interface);
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                mono_text(
                    fill(
                        d.iface_line,
                        &[
                            &cfg.interface.name,
                            &cfg.interface.mtu,
                            &on_off(cfg.interface.offload),
                        ],
                    ),
                    13.0,
                )
                .color(p.text_primary),
            )
            .truncate(),
        );
        ui.add_space(10.0);
        let relays = if cfg.discovery.disable_relays {
            d.relays_off.to_owned()
        } else if cfg.discovery.relays.is_empty() {
            d.relays_default.to_owned()
        } else {
            d.relays_custom.fmt(cfg.discovery.relays.len() as u64)
        };
        ui.horizontal_wrapped(|ui| {
            let mdns = cfg.discovery.mdns;
            let pkarr = cfg.discovery.pkarr_dns;
            info_chip(
                ui,
                &fill(d.mdns, &[&on_off(mdns)]),
                if mdns { p.green } else { p.text_muted },
            );
            info_chip(
                ui,
                &fill(d.pkarr, &[&on_off(pkarr)]),
                if pkarr { p.accent } else { p.text_muted },
            );
            info_chip(ui, &relays, p.text_secondary);
        });
    });
}
