//! Overview (KPI cards, Braille 60s throughput chart, peer table + inline inspector,
//! radial mesh topology, offline/unconfigured states) and Activity timeline views.

use p2p_vpn::{mesh::DaemonStatus, unix_ms};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        Axis, Block, BorderType, Borders, Cell, Chart, Dataset, GraphType, Padding, Paragraph, Row,
        Table, Wrap,
        canvas::{Canvas, Line as CanvasLine},
    },
};

use crate::ui::{
    HISTORY_LEN,
    activity::ActivityFilter,
    i18n::{self, fill, tr},
    logic::{
        daemon_up_command, format_age, format_bytes, format_duration, format_rate, short_id,
        short_relay_host,
    },
};

use super::{
    state::{PeerView, TuiApp},
    style::{TuiPalette, legible, rgb},
};

pub(super) fn draw_overview(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    if let Some(status) = &app.status {
        draw_online_overview(f, area, app, status, pal);
    } else if let Some(cfg) = &app.local_config {
        draw_offline_overview(f, area, app, cfg, pal);
    } else {
        draw_unconfigured_overview(f, area, app, pal);
    }
}

fn draw_online_overview(
    f: &mut Frame<'_>,
    area: Rect,
    app: &TuiApp,
    s: &DaemonStatus,
    pal: &TuiPalette,
) {
    let d = &tr().dashboard;
    let tun_desc = s
        .tun
        .as_ref()
        .map(|t| format!("{} (MTU {})", t.name, t.mtu))
        .unwrap_or_else(|| "-".into());
    let lazy = if s.topology.lazy_connect { "+lazy" } else { "" };
    let mut subtitle = format!(
        "{} · {} · {tun_desc} · {}{lazy}",
        s.network_name, s.subnet, s.topology.role
    );
    if !s.topology.remote_subnets.is_empty() {
        let nets: Vec<String> = s
            .topology
            .remote_subnets
            .iter()
            .map(ToString::to_string)
            .collect();
        subtitle.push_str(&format!(
            " · {}: {}",
            tr().federation.remote_subnets_label,
            nets.join(", ")
        ));
    }
    if !s.federation.pending_merges.is_empty() {
        subtitle.push_str(&format!(
            " · [Y/X] {} {}",
            tr().federation.pending_merges_kicker,
            s.federation.pending_merges.len()
        ));
    }

    let show_chart = area.height >= 26;
    let mut constraints = vec![
        Constraint::Length(2), // Header
        Constraint::Length(6), // KPI cards row
    ];
    if show_chart {
        constraints.push(Constraint::Length(8)); // 60s Braille chart
    }
    constraints.push(Constraint::Min(10)); // Peers / Topology

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints(constraints)
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        d.title,
        &subtitle,
        vec![
            pal.secondary_btn(format!("[r] {}", tr().app.refresh)),
            Span::raw(" "),
            pal.primary_btn(format!("[2] {}", d.share_invite)),
        ],
        pal,
    );

    draw_kpi_row(f, chunks[1], app, s, pal);

    let peers_area = if show_chart {
        draw_throughput_chart(f, chunks[2], app, pal);
        chunks[3]
    } else {
        chunks[2]
    };

    draw_peers_card(f, peers_area, app, s, pal);
}

fn draw_kpi_row(f: &mut Frame<'_>, area: Rect, app: &TuiApp, s: &DaemonStatus, pal: &TuiPalette) {
    let d = &tr().dashboard;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(area);

    // 1. THIS DEVICE
    let dev_block = pal.kpi_block(d.this_device, pal.raw.accent);
    let dev_inner = dev_block.inner(cols[0]);
    f.render_widget(dev_block, cols[0]);
    let dev_lines = vec![
        Line::from(vec![
            Span::styled(
                s.local_ip.to_string(),
                Style::default()
                    .fg(pal.text_strong)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  [c]", Style::default().fg(pal.text_muted)),
        ]),
        Line::from(Span::styled(
            s.hostname.clone(),
            Style::default().fg(pal.text_secondary),
        )),
        Line::from(Span::styled(
            short_id(&s.endpoint_id),
            Style::default().fg(pal.text_muted),
        )),
    ];
    f.render_widget(Paragraph::new(dev_lines), dev_inner);

    // 2. MESH HEALTH
    let connected = s.peers.iter().filter(|p| p.state == "connected").count();
    let direct_cnt = s
        .peers
        .iter()
        .filter(|p| {
            p.state == "connected" && p.path.as_deref().is_some_and(|pa| pa.starts_with("direct"))
        })
        .count();
    let health_tone = if connected > 0 {
        pal.raw.green
    } else if !s.peers.is_empty() {
        pal.raw.amber
    } else {
        pal.raw.text_muted
    };
    let health_block = pal.kpi_block(d.mesh_health, health_tone);
    let health_inner = health_block.inner(cols[1]);
    f.render_widget(health_block, cols[1]);
    let peer_total_str = d.peers_online.fmt(s.peers.len() as u64);
    let relay_line = if let Some(r) = s.home_relays.first() {
        let tone = if r.connected {
            pal.raw.green
        } else {
            pal.raw.amber
        };
        Line::from(pal.pill(format!("● {}", short_relay_host(&r.url)), tone))
    } else {
        Line::from(Span::styled(
            d.no_home_relay,
            Style::default().fg(pal.text_muted),
        ))
    };
    let health_lines = vec![
        Line::from(vec![
            Span::styled(
                connected.to_string(),
                Style::default()
                    .fg(legible(health_tone, &pal.raw))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {peer_total_str}"),
                Style::default().fg(pal.text_secondary),
            ),
        ]),
        Line::from(Span::styled(
            d.direct.fmt(direct_cnt as u64),
            Style::default().fg(pal.text_muted),
        )),
        relay_line,
    ];
    f.render_widget(Paragraph::new(health_lines), health_inner);

    // 3. LIVE BANDWIDTH
    let total_rx: u64 = s.peers.iter().map(|p| p.counters.rx_bytes).sum();
    let total_tx: u64 = s.peers.iter().map(|p| p.counters.tx_bytes).sum();
    let bw_block = pal.kpi_block(d.live_bandwidth, pal.raw.sky);
    let bw_inner = bw_block.inner(cols[2]);
    f.render_widget(bw_block, cols[2]);
    let bw_lines = vec![
        Line::from(vec![
            Span::styled("● ", Style::default().fg(pal.sky)),
            Span::styled(format!("{} ", d.rx), Style::default().fg(pal.text_muted)),
            Span::styled(
                format_rate(app.tracker.total_rate.rx_bps),
                Style::default()
                    .fg(pal.text_strong)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}", format_bytes(total_rx)),
                Style::default().fg(pal.text_muted),
            ),
        ]),
        Line::from(vec![
            Span::styled("● ", Style::default().fg(pal.violet)),
            Span::styled(format!("{} ", d.tx), Style::default().fg(pal.text_muted)),
            Span::styled(
                format_rate(app.tracker.total_rate.tx_bps),
                Style::default()
                    .fg(pal.text_strong)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}", format_bytes(total_tx)),
                Style::default().fg(pal.text_muted),
            ),
        ]),
        Line::from(Span::styled(
            format!("{} UDP", s.bound_sockets.len()),
            Style::default().fg(pal.text_muted),
        )),
    ];
    f.render_widget(Paragraph::new(bw_lines), bw_inner);
}

fn draw_throughput_chart(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let d = &tr().dashboard;
    let history = &app.tracker.history;
    let peak = history
        .iter()
        .fold(0.0_f64, |acc, r| acc.max(r.rx_bps).max(r.tx_bps));
    let y_max = (peak * 1.15).max(1024.0);

    let title = Line::from(vec![
        Span::styled(
            format!(" {} ", d.throughput.to_uppercase()),
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{}  ", fill(d.peak, &[&format_rate(peak)])),
            Style::default().fg(pal.text_secondary),
        ),
        Span::styled("● ", Style::default().fg(pal.sky)),
        Span::styled(
            format!("{} ", d.rx),
            Style::default().fg(pal.text_secondary),
        ),
        Span::styled("● ", Style::default().fg(pal.violet)),
        Span::styled(
            format!("{} ", d.tx),
            Style::default().fg(pal.text_secondary),
        ),
    ]);

    let block = pal.card_block(title);
    if history.len() < 2 {
        let inner = block.inner(area);
        f.render_widget(block, area);
        let msg = Paragraph::new(Span::styled(
            tr().peers.chart_collecting,
            Style::default().fg(pal.text_muted),
        ))
        .alignment(Alignment::Center);
        f.render_widget(msg, inner);
        return;
    }

    let offset = HISTORY_LEN.saturating_sub(history.len());
    let rx_pts: Vec<(f64, f64)> = history
        .iter()
        .enumerate()
        .map(|(i, r)| ((offset + i) as f64, r.rx_bps))
        .collect();
    let tx_pts: Vec<(f64, f64)> = history
        .iter()
        .enumerate()
        .map(|(i, r)| ((offset + i) as f64, r.tx_bps))
        .collect();

    let datasets = vec![
        Dataset::default()
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(pal.sky))
            .data(&rx_pts),
        Dataset::default()
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(pal.violet))
            .data(&tx_pts),
    ];

    let chart = Chart::new(datasets)
        .block(block)
        .style(pal.card_style())
        .x_axis(
            Axis::default()
                .bounds([0.0, (HISTORY_LEN - 1) as f64])
                .style(Style::default().fg(pal.grid)),
        )
        .y_axis(
            Axis::default()
                .bounds([0.0, y_max])
                .style(Style::default().fg(pal.grid))
                .labels(vec![
                    Span::styled("0", Style::default().fg(pal.text_muted)),
                    Span::styled(format_rate(y_max), Style::default().fg(pal.text_muted)),
                ]),
        );
    f.render_widget(chart, area);
}

fn draw_peers_card(
    f: &mut Frame<'_>,
    area: Rect,
    app: &TuiApp,
    s: &DaemonStatus,
    pal: &TuiPalette,
) {
    let d = &tr().dashboard;
    let filtered = app.filtered_live_peers();
    let view_pills = match app.peer_view {
        PeerView::List => vec![
            pal.primary_btn(d.view_list),
            Span::raw(" "),
            pal.secondary_btn(format!("[t] {}", d.view_topology)),
        ],
        PeerView::Topology => vec![
            pal.secondary_btn(format!("[t] {}", d.view_list)),
            Span::raw(" "),
            pal.primary_btn(d.view_topology),
        ],
    };

    let mut title_spans = vec![
        Span::styled(
            format!(" {} ", d.mesh_peers.to_uppercase()),
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        ),
        pal.badge(s.peers.len().to_string(), false),
        Span::raw("  "),
    ];
    if app.peer_filter_editing || !app.peer_filter.is_empty() {
        let cursor = if app.peer_filter_editing { "▏" } else { "" };
        let style = if app.peer_filter_editing {
            Style::default().bg(pal.bg_input).fg(pal.accent)
        } else {
            Style::default().bg(pal.bg_input).fg(pal.text_primary)
        };
        title_spans.push(Span::styled(
            format!(" / {}{cursor} ", app.peer_filter),
            style,
        ));
        title_spans.push(Span::raw("  "));
    }
    title_spans.extend(view_pills);
    title_spans.push(Span::raw(" "));

    let block = pal.card_block(Line::from(title_spans));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.peer_view == PeerView::Topology {
        draw_topology_canvas(f, inner, s, pal);
        return;
    }

    if s.peers.is_empty() {
        let msg = Paragraph::new(vec![
            Line::raw(""),
            Line::from(Span::styled(
                d.no_peers,
                Style::default().fg(pal.text_muted),
            )),
        ])
        .wrap(Wrap { trim: true })
        .alignment(Alignment::Center);
        f.render_widget(msg, inner);
        return;
    }

    if filtered.is_empty() {
        let msg = Paragraph::new(Span::styled(
            d.no_match,
            Style::default().fg(pal.text_muted),
        ))
        .alignment(Alignment::Center);
        f.render_widget(msg, inner);
        return;
    }

    let sel_idx = app.selected_peer_idx.min(filtered.len().saturating_sub(1));
    let show_inspector = app.inspector_open && inner.height >= 10;
    let (table_area, inspector_area) = if show_inspector {
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(4), Constraint::Length(6)])
            .split(inner);
        (split[0], Some(split[1]))
    } else {
        (inner, None)
    };

    let p_str = &tr().peers;
    let compact = table_area.width < 72;
    let header_cells: Vec<Cell> = if compact {
        vec![p_str.col_peer, p_str.col_ip, p_str.col_path, p_str.col_rtt]
    } else {
        vec![
            p_str.col_peer,
            p_str.col_ip,
            p_str.col_path,
            p_str.col_rtt,
            p_str.col_rate,
            p_str.col_total,
            p_str.col_uptime,
        ]
    }
    .into_iter()
    .map(|h| {
        Cell::from(h.to_uppercase()).style(
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        )
    })
    .collect();

    let rows: Vec<Row> = filtered
        .iter()
        .enumerate()
        .map(|(row_i, &peer_i)| {
            let peer = &s.peers[peer_i];
            let selected = row_i == sel_idx;
            let rate = app.tracker.rate_for(&peer.endpoint_id);
            let dot_col = match peer.state.as_str() {
                "connected" => pal.green,
                "connecting" => pal.amber,
                _ => pal.text_muted,
            };
            let name = if peer.hostname.is_empty() {
                short_id(&peer.endpoint_id)
            } else {
                peer.hostname.clone()
            };
            let marker = if selected && app.inspector_open {
                "▾ "
            } else if selected {
                "▸ "
            } else {
                "  "
            };
            let peer_cell = Cell::from(Line::from(vec![
                Span::styled(marker, Style::default().fg(pal.accent)),
                Span::styled("● ", Style::default().fg(dot_col)),
                Span::styled(
                    name,
                    Style::default()
                        .fg(if selected {
                            pal.text_strong
                        } else {
                            pal.text_primary
                        })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ]));
            let ip_cell = Cell::from(peer.ip.map_or_else(|| "-".into(), |ip| ip.to_string()))
                .style(Style::default().fg(legible(pal.raw.sky, &pal.raw)));

            let path_cell = match peer.path.as_deref() {
                Some(pa) if pa.starts_with("direct") => {
                    Cell::from(pal.pill(p_str.path_direct_short, pal.raw.green))
                }
                Some(_) => Cell::from(pal.pill(p_str.path_relay_short, pal.raw.amber)),
                None => Cell::from("-").style(Style::default().fg(pal.text_muted)),
            };
            let rtt_cell = match peer.rtt_ms {
                Some(ms) => {
                    let tone = if ms < 40.0 {
                        pal.raw.green
                    } else if ms < 120.0 {
                        pal.raw.amber
                    } else {
                        pal.raw.red
                    };
                    Cell::from(fill(p_str.rtt_ms, &[&format!("{ms:.1}")]))
                        .style(Style::default().fg(legible(tone, &pal.raw)))
                }
                None => Cell::from("-").style(Style::default().fg(pal.text_muted)),
            };

            let mut cells = vec![peer_cell, ip_cell, path_cell, rtt_cell];
            if !compact {
                let rate_str = format!(
                    "↑{} ↓{}",
                    format_rate(rate.tx_bps),
                    format_rate(rate.rx_bps)
                );
                let total_str = format_bytes(peer.counters.tx_bytes + peer.counters.rx_bytes);
                let uptime_str = peer
                    .connected_secs
                    .map_or_else(|| "-".into(), format_duration);
                cells.push(Cell::from(rate_str).style(Style::default().fg(pal.text_secondary)));
                cells.push(Cell::from(total_str).style(Style::default().fg(pal.text_primary)));
                cells.push(Cell::from(uptime_str).style(Style::default().fg(pal.text_muted)));
            }
            let bg = if selected {
                pal.bg_card_active
            } else {
                pal.bg_card
            };
            Row::new(cells).style(Style::default().bg(bg))
        })
        .collect();

    let widths: Vec<Constraint> = if compact {
        vec![
            Constraint::Min(16),
            Constraint::Length(14),
            Constraint::Length(10),
            Constraint::Length(9),
        ]
    } else {
        vec![
            Constraint::Min(18),
            Constraint::Length(14),
            Constraint::Length(10),
            Constraint::Length(9),
            Constraint::Length(22),
            Constraint::Length(11),
            Constraint::Length(11),
        ]
    };

    let table = Table::new(rows, widths)
        .header(Row::new(header_cells).bottom_margin(0))
        .column_spacing(1);
    f.render_widget(table, table_area);

    if let Some(ins_area) = inspector_area {
        let peer = &s.peers[filtered[sel_idx]];
        draw_peer_inspector(f, ins_area, peer, pal);
    }
}

fn draw_peer_inspector(
    f: &mut Frame<'_>,
    area: Rect,
    peer: &p2p_vpn::mesh::PeerStatus,
    pal: &TuiPalette,
) {
    let p_str = &tr().peers;
    let state_tone = match peer.state.as_str() {
        "connected" => pal.raw.green,
        "connecting" => pal.raw.amber,
        _ => pal.raw.text_muted,
    };
    let title = Line::from(vec![
        Span::styled(
            format!(" {} ", p_str.inspector_endpoint_id.to_uppercase()),
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        ),
        pal.pill(format!("● {}", i18n::peer_state(&peer.state)), state_tone),
        Span::styled(
            format!("  [c] {} ", p_str.copy_id),
            Style::default().fg(pal.text_muted),
        ),
    ]);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.accent).bg(pal.bg_card_active))
        .style(Style::default().bg(pal.bg_card_active).fg(pal.text_primary))
        .padding(Padding::horizontal(1))
        .title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let tx = peer.counters.tx_bytes;
    let rx = peer.counters.rx_bytes;
    let total = tx.saturating_add(rx);
    let bar_w = inner.width.saturating_sub(24).clamp(10, 44) as usize;
    let tx_cols = if total > 0 {
        ((tx as f64 / total as f64) * bar_w as f64).round() as usize
    } else {
        0
    };
    let rx_cols = bar_w.saturating_sub(tx_cols);
    let tx_pct = tx.saturating_mul(100).checked_div(total).unwrap_or(0);
    let rx_pct = if total > 0 { 100 - tx_pct } else { 0 };

    let drops = peer
        .counters
        .tx_dropped
        .saturating_add(peer.counters.rx_dropped)
        .saturating_add(peer.counters.spoofed_drops);
    let mut metrics = vec![
        Span::styled(
            format!(
                "TX {} ({} pkt)  ",
                format_bytes(tx),
                peer.counters.tx_packets
            ),
            Style::default().fg(pal.violet),
        ),
        Span::styled(
            format!(
                "RX {} ({} pkt)  ",
                format_bytes(rx),
                peer.counters.rx_packets
            ),
            Style::default().fg(pal.sky),
        ),
        Span::styled(
            format!(
                "{}: {}  ",
                p_str.metric_last_seen,
                format_age(peer.last_seen_ms, unix_ms())
            ),
            Style::default().fg(pal.text_secondary),
        ),
    ];
    if drops > 0 {
        metrics.push(pal.pill(p_str.drops_count.fmt(drops), pal.raw.amber));
    }

    let lines = vec![
        Line::from(Span::styled(
            peer.endpoint_id.clone(),
            Style::default().fg(pal.text_primary),
        )),
        Line::from(vec![
            Span::styled("━".repeat(tx_cols), Style::default().fg(pal.violet)),
            Span::styled("━".repeat(rx_cols), Style::default().fg(pal.sky)),
            Span::styled(
                format!("  TX {tx_pct}% · RX {rx_pct}%"),
                Style::default().fg(pal.text_muted),
            ),
        ]),
        Line::from(metrics),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_topology_canvas(f: &mut Frame<'_>, area: Rect, s: &DaemonStatus, pal: &TuiPalette) {
    let p_str = &tr().peers;
    let legend = Line::from(vec![
        Span::styled("━ ", Style::default().fg(pal.green)),
        Span::styled(
            format!("{}  ", p_str.path_direct_short),
            Style::default().fg(pal.text_secondary),
        ),
        Span::styled("━ ", Style::default().fg(pal.amber)),
        Span::styled(
            format!("{}  ", p_str.path_relay_short),
            Style::default().fg(pal.text_secondary),
        ),
        Span::styled("┄ ", Style::default().fg(pal.text_muted)),
        Span::styled(p_str.topo_legend_idle, Style::default().fg(pal.text_muted)),
    ]);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(6)])
        .split(area);
    f.render_widget(Paragraph::new(legend), chunks[0]);

    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .background_color(pal.bg_card)
        .x_bounds([-100.0, 100.0])
        .y_bounds([-60.0, 60.0])
        .paint(|ctx| {
            let n = s.peers.len();
            for (i, peer) in s.peers.iter().enumerate() {
                let ang = (i as f64) * std::f64::consts::TAU / (n.max(1) as f64)
                    - std::f64::consts::FRAC_PI_4;
                let px = ang.cos() * 68.0;
                let py = ang.sin() * 40.0;
                let connected = peer.state == "connected";
                let direct = peer
                    .path
                    .as_deref()
                    .is_some_and(|pa| pa.starts_with("direct"));
                let color = if connected && direct {
                    pal.green
                } else if connected {
                    pal.amber
                } else {
                    pal.text_muted
                };
                ctx.draw(&CanvasLine {
                    x1: 0.0,
                    y1: 0.0,
                    x2: px,
                    y2: py,
                    color,
                });
                let name = if peer.hostname.is_empty() {
                    short_id(&peer.endpoint_id)
                } else {
                    peer.hostname.clone()
                };
                let rtt_tag = peer
                    .rtt_ms
                    .map(|ms| format!(" {ms:.0}ms"))
                    .unwrap_or_default();
                ctx.print(
                    px - 10.0,
                    py,
                    Span::styled(
                        format!("● {name}{rtt_tag}"),
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                );
            }
            ctx.print(
                -10.0,
                0.0,
                Span::styled(
                    format!("◉ {} ({})", s.hostname, s.local_ip),
                    Style::default().fg(pal.accent).add_modifier(Modifier::BOLD),
                ),
            );
        });
    f.render_widget(canvas, chunks[1]);
}

fn draw_offline_overview(
    f: &mut Frame<'_>,
    area: Rect,
    app: &TuiApp,
    cfg: &p2p_vpn::config::Config,
    pal: &TuiPalette,
) {
    let d = &tr().dashboard;
    let subtitle = fill(d.offline_meta, &[&cfg.network.name, &cfg.network.subnet]);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(4),
            Constraint::Min(0),
        ])
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        d.title,
        &subtitle,
        vec![
            pal.secondary_btn(format!("[r] {}", tr().app.refresh)),
            Span::raw(" "),
            pal.primary_btn(format!("[4] {}", tr().app.nav_setup)),
        ],
        pal,
    );

    // Amber offline banner
    let up_cmd = daemon_up_command(
        &app.config_path,
        app.is_default_config,
        app.explicit_sock.as_deref(),
    );
    let banner_bg = pal.tint_bg(pal.raw.amber);
    let banner = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.amber).bg(banner_bg))
        .style(Style::default().bg(banner_bg).fg(pal.text_primary))
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            format!(" ● {} ", d.daemon_down),
            Style::default()
                .fg(legible(pal.raw.amber, &pal.raw))
                .add_modifier(Modifier::BOLD),
        ));
    let b_inner = banner.inner(chunks[1]);
    f.render_widget(banner, chunks[1]);
    let svc_hint = if app.service_status.systemd_available {
        let lbl = if app.service_status.installed {
            tr().settings.service_start
        } else {
            tr().settings.service_install
        };
        Line::from(vec![
            pal.primary_btn(format!("[s] {lbl}")),
            Span::raw("   "),
            Span::styled(
                format!("$ {up_cmd}"),
                Style::default().fg(pal.text_secondary),
            ),
        ])
    } else {
        Line::from(Span::styled(
            format!("$ {up_cmd}"),
            Style::default().fg(pal.text_primary),
        ))
    };
    let b_lines = vec![
        Line::from(Span::styled(
            d.daemon_hint,
            Style::default().fg(pal.text_secondary),
        )),
        Line::raw(""),
        svc_hint,
    ];
    f.render_widget(Paragraph::new(b_lines).wrap(Wrap { trim: true }), b_inner);

    // Two summary cards: Identity & Interface/Discovery
    let cards = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
        .split(chunks[2]);

    let id_block = pal.kpi_block(d.this_device, pal.raw.accent);
    let id_inner = id_block.inner(cards[0]);
    f.render_widget(id_block, cards[0]);
    let pub_id = cfg
        .secret_key()
        .map(|sk| short_id(&sk.public().to_string()))
        .unwrap_or_else(|_| "-".into());
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    cfg.interface.ip.to_string(),
                    Style::default()
                        .fg(pal.text_strong)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  /{}", cfg.network.subnet.prefix_len()),
                    Style::default().fg(pal.text_muted),
                ),
            ]),
            Line::from(Span::styled(
                cfg.network.hostname.clone(),
                Style::default().fg(pal.text_secondary),
            )),
            Line::from(Span::styled(pub_id, Style::default().fg(pal.text_muted))),
        ]),
        id_inner,
    );

    let if_block = pal.kpi_block(d.interface, pal.raw.violet);
    let if_inner = if_block.inner(cards[1]);
    f.render_widget(if_block, cards[1]);
    let t = &tr().tui;
    let on_off = |b: bool| if b { d.on } else { d.off };
    let port_str = cfg
        .discovery
        .bind_port
        .map_or_else(|| t.auto.into(), |p| p.to_string());
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                format!(
                    "{} · MTU {} · UDP {port_str}",
                    cfg.interface.name, cfg.interface.mtu
                ),
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(vec![
                pal.pill(
                    format!("offload {}", on_off(cfg.interface.offload)),
                    if cfg.interface.offload {
                        pal.raw.green
                    } else {
                        pal.raw.text_muted
                    },
                ),
                Span::raw(" "),
                pal.pill(
                    fill(d.mdns, &[&on_off(cfg.discovery.mdns)]),
                    if cfg.discovery.mdns {
                        pal.raw.sky
                    } else {
                        pal.raw.text_muted
                    },
                ),
            ]),
            Line::from(Span::styled(
                t.static_peers.fmt(cfg.peers.len() as u64),
                Style::default().fg(pal.text_muted),
            )),
        ]),
        if_inner,
    );

    // Quick hint card
    let hint_block = pal.card_block(format!(" {} ", app.config_path.display()));
    let hint_inner = hint_block.inner(chunks[3]);
    f.render_widget(hint_block, chunks[3]);
    let hint = |s: &str| Span::styled(format!(" {s}   "), Style::default().fg(pal.text_secondary));
    f.render_widget(
        Paragraph::new(Line::from(vec![
            pal.keycap("4"),
            hint(t.quick_server),
            pal.keycap("3"),
            hint(d.manage_static),
            pal.keycap("6"),
            hint(t.quick_settings),
        ]))
        .wrap(Wrap { trim: true }),
        hint_inner,
    );
}

fn draw_unconfigured_overview(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let d = &tr().dashboard;
    let block = pal.card_block(format!(" ▲ {} ", d.setup_title));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            d.setup_title,
            Style::default()
                .fg(pal.text_strong)
                .add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            d.setup_body,
            Style::default().fg(pal.text_secondary),
        )),
        Line::from(Span::styled(
            app.config_path.display().to_string(),
            Style::default().fg(pal.text_muted),
        )),
        Line::raw(""),
        Line::from(vec![
            pal.primary_btn(format!("[4] {}", d.create_network)),
            Span::raw("   "),
            pal.secondary_btn(format!("[6] {}", tr().app.nav_settings)),
        ]),
    ];
    if let Some(err) = &app.local_config_err {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            err.clone(),
            Style::default().fg(pal.red),
        )));
    }
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        inner,
    );
}

pub(super) fn draw_activity(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let a = &tr().activity;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Min(6),
        ])
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        a.title,
        a.subtitle,
        vec![
            pal.secondary_btn(format!("[c] {}", a.copy_log)),
            Span::raw(" "),
            pal.secondary_btn(format!("[x] {}", a.clear)),
        ],
        pal,
    );

    // Filter bar
    let fblock = pal.card_block("");
    let finner = fblock.inner(chunks[1]);
    f.render_widget(fblock, chunks[1]);
    let mut fspans = Vec::new();
    for flt in ActivityFilter::ALL {
        let count = app
            .activity
            .events
            .iter()
            .filter(|ev| flt.matches(ev.kind.category()))
            .count();
        let active = app.activity.filter == flt;
        if active {
            fspans.push(pal.primary_btn(format!("{} {count}", flt.label())));
        } else {
            fspans.push(pal.secondary_btn(format!("{} {count}", flt.label())));
        }
        fspans.push(Span::raw(" "));
    }
    let q_cursor = if app.activity_search_editing {
        "▏"
    } else {
        ""
    };
    let q_text = if app.activity.query.is_empty() && !app.activity_search_editing {
        format!("/ {}", a.search_hint)
    } else {
        format!("/ {}{q_cursor}", app.activity.query)
    };
    fspans.push(Span::styled(
        format!(" {q_text} "),
        Style::default()
            .bg(pal.bg_input)
            .fg(if app.activity_search_editing {
                pal.accent
            } else {
                pal.text_muted
            }),
    ));
    f.render_widget(Paragraph::new(Line::from(fspans)), finner);

    // Timeline feed
    let list_block = pal.card_block(Line::from(vec![Span::styled(
        format!(" {} ", a.events.fmt(app.activity.events.len() as u64)),
        Style::default().fg(pal.text_muted),
    )]));
    let linner = list_block.inner(chunks[2]);
    f.render_widget(list_block, chunks[2]);

    let q_lower = app.activity.query.trim().to_lowercase();
    let visible: Vec<_> = app
        .activity
        .events
        .iter()
        .filter(|ev| {
            app.activity.filter.matches(ev.kind.category())
                && (q_lower.is_empty() || ev.kind.matches_query(&q_lower))
        })
        .collect();

    if visible.is_empty() {
        let empty = if app.activity.events.is_empty() {
            a.empty_title
        } else {
            a.no_match_title
        };
        f.render_widget(
            Paragraph::new(vec![
                Line::raw(""),
                Line::from(Span::styled(empty, Style::default().fg(pal.text_muted))),
            ])
            .alignment(Alignment::Center),
            linner,
        );
        return;
    }

    let now = unix_ms();
    let rows: Vec<Row> = visible
        .iter()
        .skip(app.activity_scroll)
        .map(|ev| {
            let tone = ev.kind.color();
            let detail = ev.kind.detail().unwrap_or_default();
            Row::new(vec![
                Cell::from(Span::styled("●", Style::default().fg(rgb(tone)))),
                Cell::from(pal.pill(ev.kind.category().label(), tone)),
                Cell::from(Line::from(vec![
                    Span::styled(
                        ev.kind.title(),
                        Style::default()
                            .fg(pal.text_primary)
                            .add_modifier(Modifier::BOLD),
                    ),
                    if detail.is_empty() {
                        Span::raw("")
                    } else {
                        Span::styled(format!("  {detail}"), Style::default().fg(pal.text_muted))
                    },
                ])),
                Cell::from(format_age(ev.at_ms, now)).style(Style::default().fg(pal.text_muted)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(2),
            Constraint::Length(12),
            Constraint::Min(24),
            Constraint::Length(14),
        ],
    )
    .column_spacing(1);
    f.render_widget(table, linner);
}

pub(super) fn draw_page_header<'a>(
    f: &mut Frame<'_>,
    area: Rect,
    title: &'a str,
    subtitle: &str,
    actions: Vec<Span<'a>>,
    pal: &TuiPalette,
) {
    let actions = Line::from(actions);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);
    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(10),
            Constraint::Length(actions.width() as u16),
        ])
        .split(rows[0]);

    f.render_widget(
        Paragraph::new(Span::styled(
            title,
            Style::default()
                .fg(pal.text_strong)
                .add_modifier(Modifier::BOLD),
        )),
        top[0],
    );
    f.render_widget(Paragraph::new(actions), top[1]);
    f.render_widget(
        Paragraph::new(Span::styled(
            subtitle.to_owned(),
            Style::default().fg(pal.text_muted),
        )),
        rows[1],
    );
}
