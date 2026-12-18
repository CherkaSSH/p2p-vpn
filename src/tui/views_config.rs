//! Invite, Static Peers, Server Config / Network Setup, and Settings / Systemd Service views.

use p2p_vpn::config::{DEFAULT_SUBNET, DEFAULT_TUN_NAME};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Cell, Padding, Paragraph, Row, Table, Wrap},
};

use crate::ui::{
    i18n::{Lang, fill, tr},
    logic::short_id,
    theme::{self, Accent, ThemeChoice},
};

use super::{
    state::{SetupSubTab, TuiApp, decode_join_preview},
    style::{TuiPalette, legible, rgb},
    views_overview::draw_page_header,
};

// ---------------------------------------------------------------------------
// Invite Tab
// ---------------------------------------------------------------------------

pub(super) fn draw_invite(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let fm = &tr().forms;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(2), Constraint::Min(10)])
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        fm.invite_title,
        fm.invite_subtitle,
        vec![pal.secondary_btn(format!("[r] {}", tr().app.refresh))],
        pal,
    );

    if app.invite_loading && app.invite.is_none() {
        let block = pal.card_block("");
        let inner = block.inner(chunks[1]);
        f.render_widget(block, chunks[1]);
        f.render_widget(
            Paragraph::new(Span::styled(
                fm.generating_token,
                Style::default().fg(pal.text_muted),
            ))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    if let Some(err) = &app.invite_error {
        let bg = pal.tint_bg(pal.raw.red);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(pal.red).bg(bg))
            .style(Style::default().bg(bg).fg(pal.text_primary))
            .padding(Padding::horizontal(1));
        let inner = block.inner(chunks[1]);
        f.render_widget(block, chunks[1]);
        f.render_widget(
            Paragraph::new(Span::styled(err.clone(), Style::default().fg(pal.red)))
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    }

    let Some(inv) = &app.invite else {
        let block = pal.card_block("");
        let inner = block.inner(chunks[1]);
        f.render_widget(block, chunks[1]);
        f.render_widget(
            Paragraph::new(Span::styled(
                fm.click_refresh,
                Style::default().fg(pal.text_muted),
            ))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    };

    let uri = &inv.token;
    let t = &tr().tui;
    let join_cmd = format!("p2p-vpn join {uri}");
    let (badge_txt, badge_tone) = if inv.live {
        (fm.live_from_daemon, pal.raw.green)
    } else {
        (fm.offline_from_disk, pal.raw.amber)
    };
    let subnet_str = inv
        .payload
        .subnet()
        .map_or_else(|_| "-".into(), |s| s.to_string());

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Min(11), Constraint::Length(8)])
        .split(chunks[1]);

    // Token & URI card
    let token_title = Line::from(vec![
        Span::styled(
            format!(" {} ", inv.payload.network_name),
            Style::default()
                .fg(pal.text_strong)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("· {subnet_str}  "),
            Style::default().fg(pal.text_muted),
        ),
        pal.pill(badge_txt, badge_tone),
        Span::raw(" "),
    ]);
    let tblock = pal.card_block(token_title);
    let tinner = tblock.inner(sections[0]);
    f.render_widget(tblock, sections[0]);

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{}  ", t.kicker_link),
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::BOLD),
            ),
            pal.primary_btn(format!("[c] {}", t.copy_link)),
            Span::raw(" "),
            pal.secondary_btn(format!("[k] {}", t.copy_raw)),
            Span::raw(" "),
            pal.secondary_btn(format!("[j] {}", t.copy_cli)),
        ]),
        Line::from(Span::styled(
            uri.clone(),
            Style::default().bg(pal.bg_input).fg(pal.accent),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            fm.kicker_cli_join,
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("$ {join_cmd}"),
            Style::default().bg(pal.bg_input).fg(pal.text_primary),
        )),
    ];
    if !inv.live {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("! {}", fm.offline_note),
            Style::default().fg(legible(pal.raw.amber, &pal.raw)),
        )));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), tinner);

    // Bootstraps card
    let btitle = Line::from(vec![Span::styled(
        format!(
            " {} ",
            fm.bootstrap_count
                .fmt(inv.payload.bootstrap_peers.len() as u64)
        ),
        Style::default()
            .fg(pal.text_muted)
            .add_modifier(Modifier::BOLD),
    )]);
    let bblock = pal.card_block(btitle);
    let binner = bblock.inner(sections[1]);
    f.render_widget(bblock, sections[1]);

    let brows: Vec<Row> = inv
        .payload
        .bootstrap_peers
        .iter()
        .map(|bp| {
            let ip = std::net::Ipv4Addr::from(bp.virtual_ip).to_string();
            let id = hex::encode(bp.endpoint_id);
            Row::new(vec![
                Cell::from(bp.hostname.clone()).style(
                    Style::default()
                        .fg(pal.text_primary)
                        .add_modifier(Modifier::BOLD),
                ),
                Cell::from(ip).style(Style::default().fg(legible(pal.raw.sky, &pal.raw))),
                Cell::from(short_id(&id)).style(Style::default().fg(pal.text_muted)),
                Cell::from(format!(
                    "{} addr · {} relay",
                    bp.direct_addrs.len(),
                    bp.relay_urls.len()
                ))
                .style(Style::default().fg(pal.text_secondary)),
            ])
        })
        .collect();
    f.render_widget(
        Table::new(
            brows,
            [
                Constraint::Min(14),
                Constraint::Length(15),
                Constraint::Length(17),
                Constraint::Length(20),
            ],
        )
        .column_spacing(1),
        binner,
    );
}

// ---------------------------------------------------------------------------
// Static Peers Tab
// ---------------------------------------------------------------------------

pub(super) fn draw_static_peers(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let fm = &tr().forms;
    let pending = app
        .status
        .as_ref()
        .map(|s| s.security.pending_peers.as_slice())
        .unwrap_or(&[]);
    let pending_h = if pending.is_empty() {
        0
    } else {
        (pending.len() as u16 + 3).min(7)
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints(if pending_h > 0 {
            vec![
                Constraint::Length(2),
                Constraint::Length(pending_h),
                Constraint::Min(8),
            ]
        } else {
            vec![Constraint::Length(2), Constraint::Min(10)]
        })
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        fm.peers_title,
        fm.peers_subtitle,
        vec![
            pal.primary_btn(format!("[a] {}", fm.kicker_add_peer)),
            Span::raw(" "),
            pal.secondary_btn(format!("[e] {}", fm.edit)),
            Span::raw(" "),
            pal.danger_btn(format!("[d] {}", fm.remove)),
        ],
        pal,
    );

    let list_chunk = if pending_h > 0 {
        let sec = &tr().security;
        let ptitle = format!(
            "{} ({})  [y] {}  [x] {}",
            sec.pending_kicker,
            pending.len(),
            sec.accept,
            sec.deny
        );
        let pblock = pal.kpi_block(&ptitle, pal.raw.amber);
        let pinner = pblock.inner(chunks[1]);
        f.render_widget(pblock, chunks[1]);
        let lines: Vec<Line> = pending
            .iter()
            .map(|req| {
                let name = if req.hostname.is_empty() {
                    short_id(&req.endpoint_id)
                } else {
                    req.hostname.clone()
                };
                Line::from(vec![
                    Span::styled("● ", Style::default().fg(pal.amber)),
                    Span::styled(
                        name,
                        Style::default()
                            .fg(pal.text_strong)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw("  "),
                    Span::styled(
                        req.ip.to_string(),
                        Style::default().fg(legible(pal.raw.sky, &pal.raw)),
                    ),
                    Span::raw("  "),
                    Span::styled(
                        short_id(&req.endpoint_id),
                        Style::default().fg(pal.text_muted),
                    ),
                ])
            })
            .collect();
        f.render_widget(Paragraph::new(lines), pinner);
        chunks[2]
    } else {
        chunks[1]
    };

    let Some(cfg) = &app.local_config else {
        let block = pal.card_block("");
        let inner = block.inner(list_chunk);
        f.render_widget(block, list_chunk);
        f.render_widget(
            Paragraph::new(Span::styled(
                fm.peers_need_config,
                Style::default().fg(pal.text_muted),
            ))
            .alignment(Alignment::Center),
            inner,
        );
        return;
    };

    let block = pal.card_block(Line::from(vec![
        Span::styled(
            format!(" {} ", fm.kicker_configured.to_uppercase()),
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        ),
        pal.badge(cfg.peers.len().to_string(), false),
        Span::raw(" "),
    ]));
    let inner = block.inner(list_chunk);
    f.render_widget(block, list_chunk);

    if cfg.peers.is_empty() {
        f.render_widget(
            Paragraph::new(vec![
                Line::raw(""),
                Line::from(Span::styled(
                    fm.no_static_peers,
                    Style::default().fg(pal.text_muted),
                )),
                Line::raw(""),
                Line::from(pal.primary_btn(format!("[a] {}", fm.kicker_add_peer))),
            ])
            .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let sel = app.static_peer_idx.min(cfg.peers.len().saturating_sub(1));
    let rows: Vec<Row> = cfg
        .peers
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let selected = i == sel;
            let name = p
                .hostname
                .clone()
                .unwrap_or_else(|| short_id(&p.endpoint_id));
            let ip =
                p.ip.map_or_else(|| tr().tui.auto.into(), |ip| ip.to_string());
            let endpoints = fill(fm.peer_paths, &[&p.direct_addrs.len(), &p.relay_urls.len()]);
            Row::new(vec![
                Cell::from(Line::from(vec![
                    Span::styled(
                        if selected { "▸ " } else { "  " },
                        Style::default().fg(pal.accent),
                    ),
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
                ])),
                Cell::from(ip).style(Style::default().fg(legible(pal.raw.sky, &pal.raw))),
                Cell::from(short_id(&p.endpoint_id)).style(Style::default().fg(pal.text_muted)),
                Cell::from(endpoints).style(Style::default().fg(pal.text_secondary)),
            ])
            .style(Style::default().bg(if selected {
                pal.bg_card_active
            } else {
                pal.bg_card
            }))
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Min(18),
            Constraint::Length(15),
            Constraint::Length(17),
            Constraint::Length(20),
        ],
    )
    .header(Row::new(
        [
            tr().tui.col_name,
            tr().peers.col_ip,
            tr().peers.inspector_endpoint_id,
            tr().tui.col_endpoints,
        ]
        .into_iter()
        .map(|h| {
            Cell::from(h).style(
                Style::default()
                    .fg(pal.text_muted)
                    .add_modifier(Modifier::BOLD),
            )
        }),
    ))
    .column_spacing(1);
    f.render_widget(table, inner);
}

// ---------------------------------------------------------------------------
// Server Config & Network Setup Tab
// ---------------------------------------------------------------------------

pub(super) fn draw_setup(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let fm = &tr().forms;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Min(10),
        ])
        .split(area);

    let t = &tr().tui;
    let mut hdr_actions = vec![pal.primary_btn(format!("[Ctrl+S] {}", t.k_save))];
    if app.service_status.installed {
        hdr_actions.push(Span::raw(" "));
        hdr_actions.push(pal.secondary_btn(format!("[Ctrl+R] {}", t.save_restart)));
    }
    draw_page_header(
        f,
        chunks[0],
        t.setup_title,
        &app.config_path.display().to_string(),
        hdr_actions,
        pal,
    );

    // Sub-tab switcher: Server Config | Create Network | Join Network
    let sub_block = pal.card_block("");
    let sub_inner = sub_block.inner(chunks[1]);
    f.render_widget(sub_block, chunks[1]);
    let pill = |sub: SetupSubTab, label: &str| {
        if app.setup_sub == sub {
            pal.primary_btn(label)
        } else {
            pal.secondary_btn(label)
        }
    };
    let mut sub_spans = vec![
        pill(SetupSubTab::ServerConfig, t.server_config),
        Span::raw(" "),
        pill(SetupSubTab::Init, fm.tab_create),
        Span::raw(" "),
        pill(SetupSubTab::Join, fm.tab_join),
        Span::styled(
            format!("   [Tab / ←→] {}", t.switch),
            Style::default().fg(pal.text_muted),
        ),
    ];
    if app.setup_sub == SetupSubTab::ServerConfig && app.server_dirty {
        sub_spans.push(Span::raw("   "));
        sub_spans.push(pal.pill(format!("● {}", t.unsaved), pal.raw.amber));
    }
    f.render_widget(Paragraph::new(Line::from(sub_spans)), sub_inner);

    match app.setup_sub {
        SetupSubTab::ServerConfig => draw_server_config_form(f, chunks[2], app, pal),
        SetupSubTab::Init => draw_init_form(f, chunks[2], app, pal),
        SetupSubTab::Join => draw_join_form(f, chunks[2], app, pal),
    }
}

fn draw_server_config_form(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let t = &tr().tui;
    let fm = &tr().forms;
    let Some(cfg) = &app.local_config else {
        let block = pal.card_block(format!(" {} ", t.server_config));
        let inner = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(vec![
                Line::raw(""),
                Line::from(Span::styled(
                    t.no_config,
                    Style::default().fg(pal.text_secondary),
                )),
            ])
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    };

    let pub_id = cfg
        .secret_key()
        .map(|sk| short_id(&sk.public().to_string()))
        .unwrap_or_else(|_| "-".into());
    let title = Line::from(vec![
        Span::styled(
            format!(" {} ", cfg.network.name),
            Style::default()
                .fg(pal.text_strong)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("· {} · ID {pub_id} [c] ", cfg.network.subnet),
            Style::default().fg(pal.text_muted),
        ),
    ]);
    let block = pal.card_block(title);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let sf = &app.server_form;
    let fields: [(&str, FieldKind<'_>, &str); 11] = [
        (
            fm.device_hostname,
            FieldKind::Text(&sf.hostname),
            t.h_hostname,
        ),
        (t.f_ip, FieldKind::Text(&sf.ip), t.h_ip),
        (fm.tun_label, FieldKind::Text(&sf.tun), ""),
        (fm.mtu_label, FieldKind::Text(&sf.mtu), t.h_mtu),
        (t.f_offload, FieldKind::Bool(sf.offload), t.h_offload),
        (t.f_lan, FieldKind::Bool(sf.lan_discovery), t.h_lan),
        (t.f_port, FieldKind::Text(&sf.bind_port), t.h_port),
        (t.f_mdns, FieldKind::Bool(sf.mdns), t.h_mdns),
        (t.f_pkarr, FieldKind::Bool(sf.pkarr_dns), t.h_pkarr),
        (
            t.f_disable_relays,
            FieldKind::Bool(sf.disable_relays),
            t.h_disable_relays,
        ),
        (
            fm.custom_relays_label,
            FieldKind::Text(&sf.relays),
            fm.custom_relays_hint,
        ),
    ];
    draw_form_rows(
        f,
        inner,
        &fields,
        app.server_field,
        app.form_editing,
        app.setup_error.as_deref(),
        pal,
    );
}

fn draw_init_form(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let fm = &tr().forms;
    let t = &tr().tui;
    let block = pal.card_block(format!(" {} ", fm.tab_create));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let inf = &app.init_form;
    let fields: [(&str, FieldKind<'_>, &str); 9] = [
        (
            fm.network_name_label,
            FieldKind::Text(&inf.name),
            fm.network_name_hint,
        ),
        (
            fm.subnet_label,
            FieldKind::Text(&inf.subnet),
            DEFAULT_SUBNET,
        ),
        (
            fm.device_hostname,
            FieldKind::Text(&inf.hostname),
            fm.hostname_auto_hint,
        ),
        (fm.vip_optional, FieldKind::Text(&inf.ip), fm.ip_auto_hint),
        (fm.tun_label, FieldKind::Text(&inf.tun), DEFAULT_TUN_NAME),
        (fm.mtu_label, FieldKind::Text(&inf.mtu), "1280"),
        (
            fm.custom_relays_label,
            FieldKind::Text(&inf.relays),
            fm.custom_relays_hint,
        ),
        (fm.enable_mdns, FieldKind::Bool(inf.mdns), t.h_mdns),
        (t.overwrite, FieldKind::Bool(inf.force), t.h_overwrite),
    ];
    draw_form_rows(
        f,
        inner,
        &fields,
        app.init_field,
        app.form_editing,
        app.setup_error.as_deref(),
        pal,
    );
}

fn draw_join_form(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let fm = &tr().forms;
    let t = &tr().tui;
    let block = pal.card_block(format!(" {} ", fm.tab_join));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(9), Constraint::Length(3)])
        .split(inner);

    let jf = &app.join_form;
    let fields: [(&str, FieldKind<'_>, &str); 6] = [
        (
            fm.invite_token_label,
            FieldKind::Text(&jf.token),
            fm.paste_token_hint,
        ),
        (
            fm.device_hostname,
            FieldKind::Text(&jf.hostname),
            fm.hostname_auto_hint,
        ),
        (fm.vip_optional, FieldKind::Text(&jf.ip), fm.ip_auto_hint),
        (fm.tun_label, FieldKind::Text(&jf.tun), DEFAULT_TUN_NAME),
        (fm.mtu_label, FieldKind::Text(&jf.mtu), "1280"),
        (t.overwrite, FieldKind::Bool(jf.force), t.h_overwrite),
    ];
    draw_form_rows(
        f,
        split[0],
        &fields,
        app.join_field,
        app.form_editing,
        app.setup_error.as_deref(),
        pal,
    );

    // Live invite decode preview
    if let Some(preview) = decode_join_preview(&jf.token) {
        let line = match preview {
            Ok(p) => {
                let sub = p.subnet().map_or_else(|_| "-".into(), |s| s.to_string());
                Line::from(vec![
                    pal.pill(format!("✓ {}", t.invite_valid), pal.raw.green),
                    Span::styled(
                        format!(
                            "  {} · {} · {}",
                            p.network_name,
                            sub,
                            fm.bootstrap_count.fmt(p.bootstrap_peers.len() as u64)
                        ),
                        Style::default().fg(pal.text_primary),
                    ),
                ])
            }
            Err(e) => Line::from(vec![
                pal.pill(format!("! {}", t.invite_invalid), pal.raw.red),
                Span::styled(format!("  {e}"), Style::default().fg(pal.red)),
            ]),
        };
        f.render_widget(Paragraph::new(line).wrap(Wrap { trim: true }), split[1]);
    }
}

/// Lays chips out left to right with a 2-column indent, starting a new line
/// when the next chip would not fit, so no chip is ever split across lines.
fn pack_chips(chips: Vec<Vec<Span<'_>>>, width: u16) -> Vec<Line<'_>> {
    const INDENT: usize = 2;
    let width = usize::from(width);
    let mut lines = Vec::new();
    let mut cur: Vec<Span> = vec![Span::raw("  ")];
    let mut used = INDENT;
    for chip in chips {
        let w: usize = chip.iter().map(Span::width).sum();
        if used > INDENT && used + 1 + w > width {
            lines.push(Line::from(std::mem::replace(
                &mut cur,
                vec![Span::raw("  ")],
            )));
            used = INDENT;
        }
        if used > INDENT {
            cur.push(Span::raw(" "));
            used += 1;
        }
        used += w;
        cur.extend(chip);
    }
    lines.push(Line::from(cur));
    lines
}

enum FieldKind<'a> {
    Text(&'a str),
    Bool(bool),
}

fn draw_form_rows(
    f: &mut Frame<'_>,
    area: Rect,
    fields: &[(&str, FieldKind<'_>, &str)],
    selected: usize,
    editing: bool,
    error: Option<&str>,
    pal: &TuiPalette,
) {
    let err_h = if error.is_some() { 2 } else { 0 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(err_h)])
        .split(area);
    // Hints get their own column only when there is room; otherwise empty values show them inline.
    let show_hints = chunks[0].width >= 78;
    let label_w = fields
        .iter()
        .map(|(label, _, _)| Span::raw(*label).width())
        .max()
        .unwrap_or(0)
        .min(if show_hints { 28 } else { 26 }) as u16
        + 2;
    // Value column: widest current value plus room for the edit cursor, within sane bounds.
    let value_w = fields
        .iter()
        .map(|(_, kind, _)| match kind {
            FieldKind::Text(v) => Span::raw(*v).width() + 3,
            FieldKind::Bool(_) => 8,
        })
        .max()
        .unwrap_or(0)
        .clamp(16, 40) as u16;

    let rows: Vec<Row> = fields
        .iter()
        .enumerate()
        .map(|(i, (label, kind, hint))| {
            let is_sel = i == selected;
            let is_edit = is_sel && editing;
            let marker = if is_edit {
                "✎ "
            } else if is_sel {
                "▸ "
            } else {
                "  "
            };
            let val_cell = match kind {
                FieldKind::Text(v) => {
                    let display = if is_edit {
                        format!(" {v}▏ ")
                    } else if v.is_empty() && !show_hints {
                        format!(" {hint} ")
                    } else {
                        format!(" {v} ")
                    };
                    let style = if is_edit {
                        Style::default()
                            .bg(pal.bg_input)
                            .fg(pal.text_strong)
                            .add_modifier(Modifier::BOLD)
                    } else if v.is_empty() {
                        Style::default().bg(pal.bg_input).fg(pal.text_muted)
                    } else {
                        Style::default().bg(pal.bg_input).fg(pal.text_primary)
                    };
                    Cell::from(display).style(style)
                }
                FieldKind::Bool(b) => {
                    if *b {
                        Cell::from(pal.pill(
                            format!("● {}", tr().dashboard.on.to_uppercase()),
                            pal.raw.green,
                        ))
                    } else {
                        Cell::from(pal.pill(
                            format!("○ {}", tr().dashboard.off.to_uppercase()),
                            pal.raw.text_muted,
                        ))
                    }
                }
            };
            Row::new(vec![
                Cell::from(Line::from(vec![
                    Span::styled(marker, Style::default().fg(pal.accent)),
                    Span::styled(
                        *label,
                        Style::default()
                            .fg(if is_sel {
                                pal.text_strong
                            } else {
                                pal.text_secondary
                            })
                            .add_modifier(if is_sel {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ])),
                val_cell,
                // A placeholder that merely repeats the current value adds nothing.
                Cell::from(match kind {
                    FieldKind::Text(v) if v.trim() == *hint => "",
                    _ => *hint,
                })
                .style(Style::default().fg(pal.text_muted)),
            ])
            .style(Style::default().bg(if is_sel {
                pal.bg_card_active
            } else {
                pal.bg_card
            }))
        })
        .collect();

    let widths = if show_hints {
        vec![
            Constraint::Length(label_w),
            Constraint::Length(value_w),
            Constraint::Fill(1),
        ]
    } else {
        vec![
            Constraint::Length(label_w),
            Constraint::Min(18),
            Constraint::Length(0),
        ]
    };

    f.render_widget(Table::new(rows, widths).column_spacing(1), chunks[0]);

    if let Some(err) = error {
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("● ", Style::default().fg(pal.red)),
                Span::styled(err, Style::default().fg(pal.red)),
            ]))
            .wrap(Wrap { trim: true }),
            chunks[1],
        );
    }
}

// ---------------------------------------------------------------------------
// Settings & Systemd Service Tab
// ---------------------------------------------------------------------------

pub(super) fn draw_settings(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let s = &tr().settings;
    // Below this height the diagnostics card is dropped and the other cards tighten
    // (diagnostics stay reachable via `c`).
    let compact = area.height < 32;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints(if compact {
            [
                Constraint::Length(2),
                Constraint::Length(4), // Systemd service: status + actions
                Constraint::Min(6),    // Appearance & Language
                Constraint::Length(0),
            ]
        } else {
            [
                Constraint::Length(2),
                Constraint::Length(7), // Systemd service card
                Constraint::Min(10),   // Appearance & Language
                Constraint::Length(7), // Diagnostics
            ]
        })
        .split(area);

    draw_page_header(
        f,
        chunks[0],
        s.title,
        s.subtitle,
        vec![
            pal.secondary_btn(format!("[0] {}", s.reset_defaults)),
            Span::raw(" "),
            pal.primary_btn(format!("[c] {}", s.copy_diagnostics)),
        ],
        pal,
    );

    // 1. Systemd Service Card
    let svc = &app.service_status;
    let svc_tone = if svc.active {
        pal.raw.green
    } else if svc.installed {
        pal.raw.amber
    } else {
        pal.raw.text_muted
    };
    let svc_block = pal.kpi_block(s.service_label, svc_tone);
    let svc_inner = svc_block.inner(chunks[1]);
    f.render_widget(svc_block, chunks[1]);

    let status_pill = if !svc.systemd_available {
        pal.pill(s.service_unavailable, pal.raw.text_muted)
    } else if svc.active {
        pal.pill(format!("● {}", s.service_active), pal.raw.green)
    } else if svc.installed {
        pal.pill(format!("● {}", s.service_stopped), pal.raw.amber)
    } else {
        pal.pill(s.service_not_installed, pal.raw.text_muted)
    };
    let mut svc_actions = Vec::new();
    if svc.systemd_available {
        if !svc.installed {
            svc_actions.push(pal.primary_btn(format!("[i] {}", s.service_install)));
        } else {
            if svc.active {
                svc_actions.push(pal.secondary_btn(format!("[s] {}", s.service_stop)));
            } else {
                svc_actions.push(pal.primary_btn(format!("[s] {}", s.service_start)));
            }
            svc_actions.push(Span::raw(" "));
            svc_actions.push(pal.secondary_btn(format!("[R] {}", s.service_restart)));
            svc_actions.push(Span::raw(" "));
            svc_actions.push(pal.danger_btn(format!("[u] {}", s.service_uninstall)));
        }
    }
    let status_line = Line::from(vec![
        status_pill,
        Span::styled(
            if app.service_busy {
                format!("  {}", s.service_working)
            } else {
                String::new()
            },
            Style::default().fg(pal.amber),
        ),
    ]);
    let svc_lines = if compact {
        vec![status_line, Line::from(svc_actions)]
    } else {
        vec![
            status_line,
            Line::from(Span::styled(
                s.service_desc,
                Style::default().fg(pal.text_secondary),
            )),
            Line::raw(""),
            Line::from(svc_actions),
        ]
    };
    f.render_widget(
        Paragraph::new(svc_lines).wrap(Wrap { trim: true }),
        svc_inner,
    );

    // 2. Appearance + Language + Notifications card
    let app_block = pal.card_block(format!(
        " {} · {}  [{}] ",
        s.appearance.to_uppercase(),
        s.language.to_uppercase(),
        tr().tui.nav_hint
    ));
    let app_inner = app_block.inner(chunks[2]);
    f.render_widget(app_block, chunks[2]);

    let theme_chips: Vec<Vec<Span>> = ThemeChoice::ALL
        .iter()
        .map(|&tc| {
            let preview = theme::palette(tc, app.settings.accent, true);
            let selected = tc == app.settings.theme;
            vec![
                Span::styled("█", Style::default().fg(rgb(preview.bg_card))),
                Span::styled("█", Style::default().fg(rgb(preview.accent))),
                Span::styled(
                    format!(" {} ", theme_label(tc)),
                    if selected {
                        Style::default()
                            .bg(pal.accent)
                            .fg(pal.on_accent)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().bg(pal.bg_raised).fg(pal.text_secondary)
                    },
                ),
            ]
        })
        .collect();

    let accent_chips: Vec<Vec<Span>> = Accent::ALL
        .iter()
        .map(|&ac| {
            let selected = ac == app.settings.accent;
            let dot = ac.color(pal.dark).unwrap_or(pal.raw.accent);
            vec![Span::styled(
                format!(" ● {} ", accent_label(ac)),
                if selected {
                    Style::default()
                        .bg(pal.bg_card_active)
                        .fg(rgb(dot))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().bg(pal.bg_raised).fg(rgb(dot))
                },
            )]
        })
        .collect();

    let lang_chips: Vec<Vec<Span>> = Lang::ALL
        .iter()
        .map(|&l| {
            vec![if l == app.settings.lang {
                pal.primary_btn(l.native_name())
            } else {
                pal.secondary_btn(l.native_name())
            }]
        })
        .collect();

    let row_marker = |idx: usize| {
        if app.settings_row == idx {
            Span::styled(
                "▸ ",
                Style::default().fg(pal.accent).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::raw("  ")
        }
    };

    let heading = |idx: usize, text: String| {
        Line::from(vec![
            row_marker(idx),
            Span::styled(
                text,
                Style::default()
                    .fg(if app.settings_row == idx {
                        pal.text_strong
                    } else {
                        pal.text_secondary
                    })
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    };
    let width = app_inner.width;
    let mut pref_lines = vec![heading(0, s.theme.into())];
    pref_lines.extend(pack_chips(theme_chips, width));
    if !compact {
        pref_lines.push(Line::raw(""));
    }
    pref_lines.push(heading(1, s.accent.into()));
    pref_lines.extend(pack_chips(accent_chips, width));
    if !compact {
        pref_lines.push(Line::raw(""));
    }
    pref_lines.push(heading(2, s.language.into()));
    pref_lines.extend(pack_chips(lang_chips, width));
    if !compact {
        pref_lines.push(Line::raw(""));
    }
    let mut notify = heading(3, format!("{}  ", s.notify_peers));
    notify.spans.push(if app.settings.notify_peer_events {
        pal.pill(
            format!("● {}", tr().dashboard.on.to_uppercase()),
            pal.raw.green,
        )
    } else {
        pal.pill(
            format!("○ {}", tr().dashboard.off.to_uppercase()),
            pal.raw.text_muted,
        )
    });
    pref_lines.push(notify);
    let sec = &tr().security;
    let fw = app.effective_firewall();
    let approval_on = app.effective_require_approval();
    pref_lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            format!("{}: ", sec.kicker),
            Style::default()
                .fg(pal.text_secondary)
                .add_modifier(Modifier::BOLD),
        ),
        pal.pill(
            format!(
                "[A] {}: {}",
                sec.accept,
                if approval_on { "ON" } else { "OFF" }
            ),
            if approval_on {
                pal.raw.amber
            } else {
                pal.raw.text_muted
            },
        ),
        Span::raw(" "),
        pal.pill(
            format!(
                "[F] FW: {} ({}, {}r) [P/M/w/D]",
                if fw.enabled { "ON" } else { "OFF" },
                fw.default_policy,
                fw.rules.len()
            ),
            if fw.enabled {
                pal.raw.green
            } else {
                pal.raw.text_muted
            },
        ),
    ]));
    let fed = &tr().federation;
    if let Some(topo) = app.local_config.as_ref().map(|c| &c.topology) {
        let on_off = |b: bool| if b { "ON" } else { "OFF" };
        let mut spans = vec![
            Span::raw("  "),
            Span::styled(
                format!("{}: ", fed.role_label),
                Style::default()
                    .fg(pal.text_secondary)
                    .add_modifier(Modifier::BOLD),
            ),
            pal.pill(format!("[T] {}", topo.role), pal.raw.accent),
            Span::raw(" "),
            pal.pill(
                format!("[L] lazy: {}", on_off(topo.lazy_connect)),
                if topo.lazy_connect {
                    pal.raw.green
                } else {
                    pal.raw.text_muted
                },
            ),
        ];
        if topo.role == p2p_vpn::config::TopologyRole::Hub {
            spans.push(Span::raw(" "));
            spans.push(pal.pill(
                format!("[S] fwd: {}", on_off(topo.forward_between_spokes)),
                if topo.forward_between_spokes {
                    pal.raw.green
                } else {
                    pal.raw.text_muted
                },
            ));
        }
        pref_lines.push(Line::from(spans));
    }
    if let Some(st) = app
        .status
        .as_ref()
        .filter(|s| s.topology.role == p2p_vpn::config::TopologyRole::Hub)
    {
        let fs = &st.federation;
        let mut spans = vec![
            Span::raw("  "),
            Span::styled(
                format!("{}: ", fed.pipes_kicker),
                Style::default()
                    .fg(pal.text_secondary)
                    .add_modifier(Modifier::BOLD),
            ),
            pal.secondary_btn(format!("[H] {}", fed.copy_hub_token)),
        ];
        for pipe in &fs.pipes {
            let (state, color) = match pipe.state {
                p2p_vpn::federation::PipeState::Merged => (fed.state_merged, pal.raw.green),
                p2p_vpn::federation::PipeState::Draining => (fed.state_draining, pal.raw.amber),
            };
            spans.push(Span::raw(" "));
            spans.push(pal.pill(
                format!("{} {} ({state})", pipe.network_name, pipe.remote_subnet),
                color,
            ));
        }
        if !fs.pipes.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(pal.secondary_btn(format!("[U] {}", fed.unmerge_btn)));
        }
        if !fs.pending_merges.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(pal.pill(
                format!(
                    "[Y/X] {} {}",
                    fed.pending_merges_kicker,
                    fs.pending_merges.len()
                ),
                pal.raw.amber,
            ));
        }
        pref_lines.push(Line::from(spans));
    }
    if !compact && !fw.rules.is_empty() {
        let summary: Vec<String> = fw
            .rules
            .iter()
            .take(4)
            .map(|r| format!("{} {}:{}", r.action, r.proto, r.port_display()))
            .collect();
        pref_lines.push(Line::from(vec![
            Span::raw("    "),
            Span::styled(summary.join(" · "), Style::default().fg(pal.text_muted)),
        ]));
    }
    if app.settings_row == 4 {
        pref_lines.push(Line::from(vec![
            row_marker(4),
            pal.primary_btn(format!("[Enter / c] {}", s.copy_diagnostics)),
        ]));
    }
    f.render_widget(
        Paragraph::new(pref_lines).wrap(Wrap { trim: false }),
        app_inner,
    );
    if compact {
        return;
    }
    // 3. Diagnostics & Paths card
    let diag_block = pal.card_block(format!(" {} ", s.diagnostics.to_uppercase()));
    let diag_inner = diag_block.inner(chunks[3]);
    f.render_widget(diag_block, chunks[3]);

    let ui_toml = app
        .settings_path
        .as_ref()
        .map_or_else(|| s.settings_unsaved.into(), |p| p.display().to_string());
    let daemon_state = if app.status.is_some() {
        pal.pill(format!("● {}", s.daemon_running), pal.raw.green)
    } else {
        pal.pill(s.daemon_stopped, pal.raw.text_muted)
    };
    let diag_lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{}: ", s.version),
                Style::default().fg(pal.text_muted),
            ),
            Span::styled(
                env!("CARGO_PKG_VERSION"),
                Style::default().fg(pal.text_primary),
            ),
            if let Some(info) = &app.update_info {
                if info.update_available {
                    Span::styled(
                        format!(" (v{} available)", info.latest_version),
                        Style::default().fg(pal.accent),
                    )
                } else {
                    Span::styled(" (up to date)", Style::default().fg(pal.green))
                }
            } else {
                Span::raw("")
            },
            Span::raw("    "),
            Span::styled(
                format!("{}: ", s.daemon),
                Style::default().fg(pal.text_muted),
            ),
            daemon_state,
        ]),
        Line::from(vec![
            Span::styled(
                format!("{}: ", s.config_path),
                Style::default().fg(pal.text_muted),
            ),
            Span::styled(
                app.config_path.display().to_string(),
                Style::default().fg(pal.text_secondary),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{}: ", s.socket_path),
                Style::default().fg(pal.text_muted),
            ),
            Span::styled(
                app.last_sock.display().to_string(),
                Style::default().fg(pal.text_secondary),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{}: ", s.settings_path),
                Style::default().fg(pal.text_muted),
            ),
            Span::styled(ui_toml, Style::default().fg(pal.text_secondary)),
        ]),
    ];
    f.render_widget(Paragraph::new(diag_lines), diag_inner);
}

fn theme_label(tc: ThemeChoice) -> &'static str {
    let s = &tr().settings;
    match tc {
        ThemeChoice::System => s.theme_system,
        ThemeChoice::Obsidian => s.theme_obsidian,
        ThemeChoice::Nord => s.theme_nord,
        ThemeChoice::Mocha => s.theme_mocha,
        ThemeChoice::HighContrast => s.theme_high_contrast,
        ThemeChoice::Daylight => s.theme_daylight,
        ThemeChoice::Latte => s.theme_latte,
    }
}

fn accent_label(ac: Accent) -> &'static str {
    let s = &tr().settings;
    match ac {
        Accent::Auto => s.accent_auto,
        Accent::Blue => s.accent_blue,
        Accent::Violet => s.accent_violet,
        Accent::Green => s.accent_green,
        Accent::Orange => s.accent_orange,
        Accent::Pink => s.accent_pink,
        Accent::Teal => s.accent_teal,
    }
}
