//! TUI shell layout: GUI-matched left navigation rail, responsive top bar, bottom key-hint bar,
//! modal overlays (Shortcuts, Sudo password, Peer editor, Delete confirm), and floating toasts.

use p2p_vpn::service::ServiceAction;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap},
};

use crate::ui::{
    Tab,
    i18n::{fill, tr},
};

use super::{
    state::{SetupSubTab, TuiApp},
    style::{TuiPalette, centered_rect, legible, mix},
    views_config::{draw_invite, draw_settings, draw_setup, draw_static_peers},
    views_overview::{draw_activity, draw_overview},
};

const SIDEBAR_COLS: u16 = 25;
const NARROW_THRESHOLD: u16 = 88;

pub(super) fn draw(f: &mut Frame<'_>, app: &TuiApp) {
    app.sync_theme_and_lang();
    let pal = app.palette();
    let area = f.area();

    // Paint canvas background across the entire viewport.
    f.render_widget(Block::default().style(pal.base_style()), area);

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(10), Constraint::Length(1)])
        .split(area);

    let body = outer[0];
    let footer_bar = outer[1];

    if body.width >= NARROW_THRESHOLD {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(SIDEBAR_COLS), Constraint::Min(40)])
            .split(body);
        draw_sidebar(f, cols[0], app, &pal);
        let main_pad = Rect {
            x: cols[1].x.saturating_add(1),
            y: cols[1].y.saturating_add(1),
            width: cols[1].width.saturating_sub(2),
            height: cols[1].height.saturating_sub(1),
        };
        draw_active_tab(f, main_pad, app, &pal);
    } else {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(2), Constraint::Min(8)])
            .split(body);
        draw_top_nav(f, rows[0], app, &pal);
        let main_pad = Rect {
            x: rows[1].x.saturating_add(1),
            y: rows[1].y,
            width: rows[1].width.saturating_sub(2),
            height: rows[1].height,
        };
        draw_active_tab(f, main_pad, app, &pal);
    }

    draw_footer_hints(f, footer_bar, app, &pal);

    // Overlays (painted on top, in priority order)
    if app.show_shortcuts {
        draw_shortcuts_modal(f, area, &pal);
    }
    if app.fw_editor.is_some() {
        draw_fw_editor_modal(f, area, app, &pal);
    }
    if app.peer_editor.is_some() {
        draw_peer_editor_modal(f, area, app, &pal);
    }
    if app.confirm_delete.is_some() {
        draw_confirm_delete_modal(f, area, app, &pal);
    }
    if app.sudo_prompt.is_some() {
        draw_sudo_modal(f, area, app, &pal);
    }
    if let Some(toast) = &app.toast {
        draw_toast(f, area, &toast.message, toast.is_error, &pal);
    }
}

fn draw_active_tab(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    match app.tab {
        Tab::Dashboard => draw_overview(f, area, app, pal),
        Tab::Invite => draw_invite(f, area, app, pal),
        Tab::Peers => draw_static_peers(f, area, app, pal),
        Tab::Setup => draw_setup(f, area, app, pal),
        Tab::Activity => draw_activity(f, area, app, pal),
        Tab::Settings => draw_settings(f, area, app, pal),
    }
}

fn draw_sidebar(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let a = &tr().app;
    let sidebar_block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(Style::default().fg(pal.border_hairline).bg(pal.bg_sidebar))
        .style(Style::default().bg(pal.bg_sidebar).fg(pal.text_primary))
        .padding(Padding::new(1, 1, 1, 0));
    let inner = sidebar_block.inner(area);
    f.render_widget(sidebar_block, area);

    let show_node_card = inner.height >= 22;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),                                  // Brand
            Constraint::Length(4),                                  // Status card
            Constraint::Min(9),                                     // Nav items
            Constraint::Length(if show_node_card { 5 } else { 0 }), // Local identity card
            Constraint::Length(2),                                  // Footer
        ])
        .split(inner);

    // 1. Brand header
    let online = app.status.is_some();
    let emblem_col = if online { pal.green } else { pal.accent };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(" ▲ ", Style::default().fg(emblem_col).add_modifier(Modifier::BOLD)),
                Span::styled(
                    "p2p-vpn",
                    Style::default()
                        .fg(pal.text_strong)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" TUI", Style::default().fg(pal.text_muted)),
            ]),
            Line::from(Span::styled(
                format!("   {}", a.tagline),
                Style::default().fg(pal.text_muted),
            )),
        ]),
        chunks[0],
    );

    // 2. Daemon status card
    let status_tone = if online { pal.raw.green } else { pal.raw.amber };
    let status_bg = mix(pal.raw.bg_sidebar, status_tone, if pal.dark { 0.14 } else { 0.10 });
    let status_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(legible(status_tone, &pal.raw)).bg(status_bg))
        .style(Style::default().bg(status_bg))
        .padding(Padding::horizontal(1));
    let s_inner = status_block.inner(chunks[1]);
    f.render_widget(status_block, chunks[1]);

    let net_name = app
        .status
        .as_ref()
        .map(|s| s.network_name.as_str())
        .or_else(|| app.local_config.as_ref().map(|c| c.network.name.as_str()))
        .unwrap_or(a.status_unconfigured);
    let status_label = if online {
        tr().common.state_connected
    } else {
        a.status_offline
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled("● ", Style::default().fg(legible(status_tone, &pal.raw))),
                Span::styled(
                    status_label,
                    Style::default()
                        .fg(legible(status_tone, &pal.raw))
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(Span::styled(
                net_name,
                Style::default().fg(pal.text_secondary),
            )),
        ]),
        s_inner,
    );

    // 3. Navigation items
    let connected_peers = app
        .status
        .as_ref()
        .map(|s| s.peers.iter().filter(|p| p.state == "connected").count());
    let static_peers = app.local_config.as_ref().map(|c| c.peers.len()).filter(|&n| n > 0);
    let unread = app.activity.unread();

    let items: [(Tab, &str, &str, Option<String>, &str); 6] = [
        (
            Tab::Dashboard,
            "⊞",
            a.nav_overview,
            connected_peers.map(|n| n.to_string()),
            "1",
        ),
        (Tab::Invite, "⚷", a.nav_invite, None, "2"),
        (
            Tab::Peers,
            "◈",
            a.nav_peers,
            static_peers.map(|n| n.to_string()),
            "3",
        ),
        (Tab::Setup, "⚙", a.nav_setup, None, "4"),
        (
            Tab::Activity,
            "∿",
            a.nav_activity,
            (unread > 0).then(|| if unread > 99 { "99+".into() } else { unread.to_string() }),
            "5",
        ),
        (Tab::Settings, "☼", a.nav_settings, None, "6"),
    ];

    let mut nav_lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            a.workspace.to_uppercase(),
            Style::default()
                .fg(pal.text_muted)
                .add_modifier(Modifier::BOLD),
        )),
    ];

    let row_w = chunks[2].width as usize;
    for (tab, icon, label, badge, key) in items {
        let sel = app.tab == tab;
        let row_bg = if sel {
            mix(pal.raw.bg_sidebar, pal.raw.accent, if pal.dark { 0.18 } else { 0.12 })
        } else {
            pal.bg_sidebar
        };
        let fg = if sel {
            pal.text_strong
        } else {
            pal.text_secondary
        };
        let icon_fg = if sel { pal.accent } else { pal.text_muted };
        let bar = if sel {
            Span::styled("┃", Style::default().fg(pal.accent).bg(row_bg))
        } else {
            Span::styled(" ", Style::default().bg(row_bg))
        };

        let right_txt = badge.unwrap_or_else(|| key.into());
        let max_lbl = row_w.saturating_sub(right_txt.len() + 6);
        let trunc_lbl: String = label.chars().take(max_lbl).collect();
        let pad_len = row_w
            .saturating_sub(1 + 3 + trunc_lbl.chars().count() + right_txt.len() + 2);
        let right_span = if sel {
            Span::styled(
                format!(" {right_txt} "),
                Style::default()
                    .bg(mix(pal.raw.bg_sidebar, pal.raw.accent, if pal.dark { 0.34 } else { 0.22 }))
                    .fg(legible(pal.raw.accent, &pal.raw)),
            )
        } else {
            Span::styled(
                format!(" {right_txt} "),
                Style::default().bg(row_bg).fg(pal.text_muted),
            )
        };
        nav_lines.push(Line::from(vec![
            bar,
            Span::styled(format!(" {icon} "), Style::default().fg(icon_fg).bg(row_bg)),
            Span::styled(
                trunc_lbl,
                Style::default()
                    .fg(fg)
                    .bg(row_bg)
                    .add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() }),
            ),
            Span::styled(" ".repeat(pad_len), Style::default().bg(row_bg)),
            right_span,
        ]));
    }
    f.render_widget(Paragraph::new(nav_lines), chunks[2]);

    // 4. Local identity card
    if show_node_card {
        let node_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(pal.border_hairline).bg(pal.bg_card))
            .style(pal.card_style())
            .padding(Padding::horizontal(1));
        let n_inner = node_block.inner(chunks[3]);
        f.render_widget(node_block, chunks[3]);

        let (host, ip_str) = if let Some(s) = &app.status {
            (
                s.hostname.clone(),
                format!("{}/{}", s.local_ip, s.subnet.prefix_len()),
            )
        } else if let Some(c) = &app.local_config {
            (
                c.network.hostname.clone(),
                format!("{}/{}", c.interface.ip, c.network.subnet.prefix_len()),
            )
        } else {
            (a.status_unconfigured.into(), "-".into())
        };
        f.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    host,
                    Style::default()
                        .fg(pal.text_primary)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    ip_str,
                    Style::default().fg(legible(pal.raw.sky, &pal.raw)),
                )),
            ]),
            n_inner,
        );
    }

    // 5. Compact config/socket footer
    let cfg_name = app
        .config_path
        .file_name()
        .map_or_else(|| "config.toml".into(), |n| n.to_string_lossy().into_owned());
    let sock_name = app
        .last_sock
        .file_name()
        .map_or_else(|| "p2p-vpn.sock".into(), |n| n.to_string_lossy().into_owned());
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                format!("{}: {cfg_name}", a.path_config),
                Style::default().fg(pal.text_muted),
            )),
            Line::from(vec![
                Span::styled(
                    format!("{}: {sock_name} ", a.path_socket),
                    Style::default().fg(pal.text_muted),
                ),
                pal.keycap("?"),
            ]),
        ]),
        chunks[4],
    );
}

fn draw_top_nav(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let a = &tr().app;
    let online = app.status.is_some();
    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Style::default().fg(pal.border_hairline).bg(pal.bg_sidebar))
        .style(Style::default().bg(pal.bg_sidebar))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let tabs = [
        (Tab::Dashboard, "1", a.nav_overview),
        (Tab::Invite, "2", a.nav_invite),
        (Tab::Peers, "3", a.nav_peers),
        (Tab::Setup, "4", a.nav_setup),
        (Tab::Activity, "5", a.nav_activity),
        (Tab::Settings, "6", a.nav_settings),
    ];
    let build = |full_inactive: bool| {
        let mut spans = vec![Span::styled(
            "▲ ",
            Style::default().fg(if online { pal.green } else { pal.amber }),
        )];
        for (tab, k, lbl) in tabs {
            if app.tab == tab {
                spans.push(pal.primary_btn(format!("{k} {lbl}")));
            } else if full_inactive {
                spans.push(Span::styled(
                    format!(" {k} {lbl} "),
                    Style::default().fg(pal.text_secondary),
                ));
            } else {
                spans.push(Span::styled(format!(" {k} "), Style::default().fg(pal.text_muted)));
            }
        }
        Line::from(spans)
    };
    let full = build(true);
    let line = if full.width() <= usize::from(inner.width) {
        full
    } else {
        build(false)
    };
    f.render_widget(Paragraph::new(line), inner);
}

fn draw_footer_hints(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let t = &tr().tui;
    let mut hints: Vec<(&str, &str)> = Vec::with_capacity(8);
    // Always shown, right after whatever optional hints fit.
    let mut tail: Vec<(&str, &str)> = Vec::with_capacity(2);
    if app.is_typing() {
        hints.extend([
            ("Enter", t.k_apply),
            ("Tab", t.k_next_field),
            ("Ctrl+S", t.k_save),
        ]);
        tail.push(("Esc", t.k_done));
    } else {
        match app.tab {
            Tab::Dashboard => hints.extend([
                ("↑↓", t.k_select),
                ("Enter", t.k_inspect),
                ("t", tr().dashboard.view_topology),
                ("/", t.k_filter),
                ("c", tr().common.copy),
            ]),
            Tab::Invite => hints.extend([
                ("c", t.k_copy_link),
                ("k", t.k_copy_raw),
                ("j", t.k_copy_cli),
                ("r", tr().app.refresh),
            ]),
            Tab::Peers => hints.extend([
                ("↑↓", t.k_select),
                ("a", t.k_add),
                ("e", tr().forms.edit),
                ("d", t.k_delete),
                ("c", tr().peers.copy_id),
            ]),
            Tab::Setup => {
                hints.extend([
                    ("Tab", t.k_mode),
                    ("↑↓", t.k_field),
                    ("Enter/Space", t.k_edit_toggle),
                    ("Ctrl+S", t.k_save),
                ]);
                if app.setup_sub == SetupSubTab::ServerConfig && app.service_status.installed {
                    hints.push(("Ctrl+R", t.k_save_restart));
                }
            }
            Tab::Activity => hints.extend([
                ("←→", t.k_filter),
                ("/", t.k_search),
                ("c", tr().activity.copy_log),
                ("x", tr().activity.clear),
            ]),
            Tab::Settings => hints.extend([
                ("↑↓", t.k_row),
                ("←→", t.k_change),
                ("i/s/R", t.k_service),
                ("c", t.k_diag),
                ("T/L/S", tr().federation.role_label),
            ]),
        }
        tail.extend([("?", t.k_help), ("q", t.k_quit)]);
    }

    let item = |(k, desc): (&'static str, &'static str)| {
        [
            pal.keycap(k),
            Span::styled(format!(" {desc}  "), Style::default().fg(pal.text_muted)),
        ]
    };
    let width_of = |h: (&'static str, &'static str)| item(h).iter().map(Span::width).sum::<usize>();
    let mut budget = usize::from(area.width)
        .saturating_sub(1)
        .saturating_sub(tail.iter().map(|&h| width_of(h)).sum());
    let mut spans: Vec<Span<'_>> = vec![Span::raw(" ")];
    for h in hints {
        let w = width_of(h);
        if w > budget {
            break;
        }
        budget -= w;
        spans.extend(item(h));
    }
    for h in tail {
        spans.extend(item(h));
    }

    f.render_widget(
        Paragraph::new(Line::from(spans))
            .style(Style::default().bg(pal.bg_sidebar).fg(pal.text_muted)),
        area,
    );
}

// ---------------------------------------------------------------------------
// Modal Overlays & Toast
// ---------------------------------------------------------------------------

fn draw_shortcuts_modal(f: &mut Frame<'_>, area: Rect, pal: &TuiPalette) {
    let a = &tr().app;
    let t = &tr().tui;
    let rows: [(&str, &str); 12] = [
        ("1..6", t.sc_switch_tab),
        ("r", a.sc_refresh),
        ("t", a.sc_toggle_view),
        ("↑↓ / j k", t.sc_navigate),
        ("Enter / Space", t.sc_enter),
        ("/", t.sc_filter),
        ("Ctrl+S", t.sc_save),
        ("Ctrl+R", t.sc_save_restart),
        ("a / e / d", t.sc_peers),
        ("c", t.sc_copy),
        ("? / F1", a.sc_help),
        ("q / Ctrl+C", t.sc_quit),
    ];
    let key_w = rows.iter().map(|(k, _)| pal.keycap(k).width()).max().unwrap_or(0);
    let desc_w = rows.iter().map(|(_, d)| Span::raw(*d).width()).max().unwrap_or(0);
    // Width: borders (2) + padding (4) + column gap (2). Height: rows + blank + close hint + 4.
    let popup = centered_rect(area, (key_w + desc_w + 8) as u16, rows.len() as u16 + 6);
    f.render_widget(Clear, popup);
    let block = pal.modal_block(Span::styled(
        format!(" {} ", a.shortcuts_title),
        Style::default()
            .fg(pal.text_strong)
            .add_modifier(Modifier::BOLD),
    ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let mut lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, desc)| {
            let cap = pal.keycap(k);
            let pad = " ".repeat(key_w - cap.width() + 2);
            Line::from(vec![
                cap,
                Span::raw(pad),
                Span::styled(desc, Style::default().fg(pal.text_secondary)),
            ])
        })
        .collect();
    lines.push(Line::raw(""));
    lines.push(
        Line::from(Span::styled(
            format!("[Esc] {}", tr().common.close),
            Style::default().fg(pal.text_muted),
        ))
        .alignment(Alignment::Right),
    );
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_peer_editor_modal(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let Some(ed) = &app.peer_editor else { return };
    let fm = &tr().forms;
    let popup = centered_rect(area, 68, 16);
    f.render_widget(Clear, popup);
    let title = fm.kicker_add_peer;
    let block = pal.modal_block(Span::styled(
        format!(" {title} "),
        Style::default()
            .fg(pal.text_strong)
            .add_modifier(Modifier::BOLD),
    ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let fields = [
        (fm.endpoint_id_label, &ed.form.endpoint_id, ed.editing_existing),
        (fm.hostname_optional, &ed.form.name, false),
        (fm.vip_optional, &ed.form.ip, false),
        (fm.direct_optional, &ed.form.direct_addrs, false),
        (fm.relays_optional, &ed.form.relays, false),
    ];

    let mut lines = Vec::new();
    for (i, (label, val, locked)) in fields.iter().enumerate() {
        let sel = i == ed.field;
        let cursor = if sel && !locked { "▏" } else { "" };
        lines.push(Line::from(vec![
            Span::styled(
                if sel { "▸ " } else { "  " },
                Style::default().fg(pal.accent),
            ),
            Span::styled(
                format!("{label:<18} "),
                Style::default()
                    .fg(if sel { pal.text_strong } else { pal.text_secondary })
                    .add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() }),
            ),
            Span::styled(
                format!(" {val}{cursor} "),
                Style::default()
                    .bg(pal.bg_input)
                    .fg(if *locked { pal.text_muted } else { pal.text_primary }),
            ),
        ]));
    }
    if let Some(err) = &ed.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("● {err}"),
            Style::default().fg(pal.red),
        )));
    }
    lines.push(Line::raw(""));
    let t = &tr().tui;
    lines.push(Line::from(vec![
        pal.primary_btn(format!("[Ctrl+S / Enter] {}", t.k_save)),
        Span::raw("   "),
        pal.secondary_btn(format!("[Tab] {}", t.next)),
        Span::raw("   "),
        pal.secondary_btn(format!("[Esc] {}", tr().app.priv_cancel)),
    ]));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_confirm_delete_modal(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let Some((_, label)) = &app.confirm_delete else {
        return;
    };
    let t = &tr().tui;
    let popup = centered_rect(area, 50, 9);
    f.render_widget(Clear, popup);
    let block = pal.modal_block(Span::styled(
        format!(" {} ", t.remove_title),
        Style::default().fg(pal.red).add_modifier(Modifier::BOLD),
    ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let lines = vec![
        Line::from(Span::styled(
            fill(t.remove_confirm, &[label]),
            Style::default().fg(pal.text_primary),
        )),
        Line::raw(""),
        Line::from(vec![
            pal.danger_btn(format!("[y / Enter] {}", tr().forms.remove)),
            Span::raw("   "),
            pal.secondary_btn(format!("[n / Esc] {}", tr().app.priv_cancel)),
        ]),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        inner,
    );
}

fn draw_sudo_modal(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let Some(pr) = &app.sudo_prompt else { return };
    let a = &tr().app;
    let popup = centered_rect(area, 64, 15);
    f.render_widget(Clear, popup);

    let action_title = match pr.action {
        ServiceAction::Install => a.priv_action_install,
        ServiceAction::Uninstall => a.priv_action_uninstall,
        ServiceAction::Start => a.priv_action_start,
        ServiceAction::Stop => a.priv_action_stop,
        ServiceAction::Restart => a.priv_action_restart,
    };

    let block = pal.modal_block(Span::styled(
        format!(" 🔒 {} ", a.priv_title),
        Style::default()
            .fg(pal.text_strong)
            .add_modifier(Modifier::BOLD),
    ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let pw_display = if pr.show_password {
        pr.password.clone()
    } else {
        "•".repeat(pr.password.chars().count())
    };
    let mut lines = vec![
        Line::from(Span::styled(
            action_title,
            Style::default()
                .fg(pal.text_secondary)
                .add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            format!("$ {}", pr.command_preview),
            Style::default().bg(pal.bg_input).fg(pal.text_primary),
        )),
        Line::raw(""),
        Line::from(vec![
            Span::styled(
                format!("{}: ", a.priv_password_label),
                Style::default()
                    .fg(pal.text_primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {pw_display}▏ "),
                Style::default().bg(pal.bg_input).fg(pal.text_strong),
            ),
        ]),
    ];
    if let Some(err) = &pr.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("● {err}"),
            Style::default().fg(pal.red),
        )));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        pal.primary_btn(if pr.busy {
            a.priv_working
        } else {
            a.priv_authenticate
        }),
        Span::raw(" [Enter]   "),
        pal.secondary_btn(format!("[Tab] {}", tr().tui.show_hide)),
        Span::raw("   "),
        pal.secondary_btn(format!("[Esc] {}", a.priv_cancel)),
    ]));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
}

fn draw_toast(f: &mut Frame<'_>, area: Rect, msg: &str, is_error: bool, pal: &TuiPalette) {
    let tone = if is_error { pal.raw.red } else { pal.raw.green };
    let bg = pal.tint_bg(tone);
    let fg = legible(tone, &pal.raw);
    let w = (msg.chars().count() as u16 + 8).clamp(20, area.width.saturating_sub(4));
    let rect = Rect::new(
        area.x + area.width.saturating_sub(w + 2),
        area.y + area.height.saturating_sub(4),
        w,
        3,
    );
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(fg).bg(bg))
        .style(Style::default().bg(bg).fg(fg));
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" ● ", Style::default().fg(fg)),
            Span::styled(msg, Style::default().fg(pal.text_primary)),
        ])),
        inner,
    );
}

fn draw_fw_editor_modal(f: &mut Frame<'_>, area: Rect, app: &TuiApp, pal: &TuiPalette) {
    let Some(ed) = &app.fw_editor else {
        return;
    };
    let sec = &tr().security;
    let rect = centered_rect(area, 58, 15);
    f.render_widget(Clear, rect);
    let block = pal.modal_block(format!(" {} ", sec.add_rule));
    let inner = block.inner(rect);
    f.render_widget(block, rect);

    let row = |idx: usize, label: &str, val: &str| {
        let active = ed.field == idx;
        Line::from(vec![
            Span::styled(
                if active { "▸ " } else { "  " },
                Style::default().fg(pal.accent),
            ),
            Span::styled(
                format!("{label:<16} "),
                Style::default().fg(if active { pal.text_strong } else { pal.text_muted }),
            ),
            Span::styled(
                val.to_string(),
                Style::default()
                    .fg(if active { pal.text_strong } else { pal.text_primary })
                    .bg(if active { pal.bg_card_active } else { pal.bg_card }),
            ),
        ])
    };
    let mut lines = vec![
        row(0, sec.action, &format!("< {} >", ed.action)),
        row(1, sec.proto, &format!("< {} >", ed.proto)),
        row(2, sec.ports, if ed.ports.is_empty() { sec.ports_hint } else { &ed.ports }),
        row(3, sec.peer_filter, if ed.peer.is_empty() { sec.peer_hint } else { &ed.peer }),
        row(4, sec.note, if ed.comment.is_empty() { sec.note_hint } else { &ed.comment }),
        Line::raw(""),
        Line::from(Span::styled(
            "[Tab/↑↓] Field  [←→/Space] Toggle  [Enter] Save  [Esc] Cancel",
            Style::default().fg(pal.text_muted),
        )),
    ];
    if let Some(err) = &ed.error {
        lines.push(Line::from(Span::styled(
            err.as_str(),
            Style::default().fg(pal.red),
        )));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
