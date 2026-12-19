//! Terminal UI (`ratatui`/`crossterm`) for headless server configuration and live monitoring.
//!
//! Shares palettes ([`crate::ui::theme`]), 7-language string tables ([`crate::ui::i18n`]),
//! persisted preferences (`ui.toml`), and config/IPC logic with the desktop GUI.

use std::{
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc as std_mpsc,
    time::Duration,
};

use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use crossterm::{
    event::{self, Event, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use p2p_vpn::{
    config::default_config_path,
    service::{self, ServiceAction},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::sync::mpsc as tokio_mpsc;
use tokio_util::sync::CancellationToken;

use crate::ui::{
    POLL_INTERVAL, WorkerCmd, WorkerEvent,
    worker::{fetch_invite, poll_status},
};

mod render;
mod state;
mod style;
mod views_config;
mod views_overview;

use state::TuiApp;

/// Launches the terminal UI on the current TTY; background IPC polling runs on `rt`.
pub fn run(
    rt: tokio::runtime::Handle,
    config_path: Option<PathBuf>,
    control_sock: Option<PathBuf>,
) -> Result<()> {
    let is_default_config = config_path.is_none();
    let resolved_config = config_path.unwrap_or_else(default_config_path);

    let (tx_cmd, rx_cmd) = tokio_mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = std_mpsc::channel();
    let cancel = CancellationToken::new();

    spawn_tui_worker(
        &rt,
        control_sock.clone(),
        rx_cmd,
        tx_ev,
        cancel.clone(),
    );

    let mut app = TuiApp::new(
        resolved_config,
        is_default_config,
        control_sock,
        tx_cmd,
        rx_ev,
    );

    let _guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let res = run_event_loop(&mut terminal, &mut app);
    cancel.cancel();
    res
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut TuiApp,
) -> Result<()> {
    while !app.should_quit {
        app.drain_events();
        if let Some(text) = app.pending_clipboard.take() {
            copy_to_clipboard(&text);
        }
        terminal.draw(|f| render::draw(f, app))?;

        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            app.handle_key(key);
        }
    }
    Ok(())
}

/// Restores raw mode and leaves the alternate screen on drop or panic.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
            prev_hook(info);
        }));
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

/// Copies text via OSC 52 (works over SSH!) plus a non-blocking local clipboard helper.
fn copy_to_clipboard(text: &str) {
    let encoded = STANDARD.encode(text.as_bytes());
    let osc52 = format!("\x1b]52;c;{encoded}\x07");
    let _ = io::stdout().write_all(osc52.as_bytes());
    let _ = io::stdout().flush();

    let payload = text.to_owned();
    // Run local clipboard tools off the TUI event loop so a stalled display server
    // can never freeze the terminal, and only stop once a tool actually succeeds.
    std::thread::spawn(move || {
        let mut candidates: Vec<(&str, &[&str])> = Vec::new();
        if cfg!(target_os = "macos") {
            candidates.push(("pbcopy", &[]));
        } else {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                candidates.push(("wl-copy", &[]));
            }
            if std::env::var_os("DISPLAY").is_some() {
                candidates.push(("xclip", &["-selection", "clipboard"]));
                candidates.push(("xsel", &["--clipboard", "--input"]));
            }
        }
        for (bin, args) in candidates {
            if let Ok(mut child) = Command::new(bin)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(payload.as_bytes());
                }
                if child.wait().is_ok_and(|st| st.success()) {
                    break;
                }
            }
        }
    });
}

fn spawn_tui_worker(
    rt: &tokio::runtime::Handle,
    explicit_sock: Option<PathBuf>,
    mut rx_cmd: tokio_mpsc::UnboundedReceiver<WorkerCmd>,
    tx_ev: std_mpsc::Sender<WorkerEvent>,
    cancel: CancellationToken,
) {
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(POLL_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = ticker.tick() => {
                    let ev = poll_status(explicit_sock.as_deref()).await;
                    if tx_ev.send(ev).is_err() {
                        break;
                    }
                }
                cmd = rx_cmd.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        WorkerCmd::RefreshStatus => {
                            let ev = poll_status(explicit_sock.as_deref()).await;
                            if tx_ev.send(ev).is_err() {
                                break;
                            }
                        }
                        WorkerCmd::FetchInvite { config_path, generation } => {
                            let ev = WorkerEvent::Invite {
                                generation,
                                result: fetch_invite(explicit_sock.as_deref(), &config_path).await,
                            };
                            if tx_ev.send(ev).is_err() {
                                break;
                            }
                        }
                        WorkerCmd::RefreshService => {
                            let tx = tx_ev.clone();
                            tokio::spawn(async move {
                                let st = tokio::task::spawn_blocking(service::probe_status)
                                    .await
                                    .unwrap_or_default();
                                let _ = tx.send(WorkerEvent::ServiceStatus(st));
                            });
                        }
                        WorkerCmd::RunServiceAction {
                            action,
                            config_path,
                            sock,
                            elevation,
                        } => {
                            let tx = tx_ev.clone();
                            let explicit_sock = explicit_sock.clone();
                            tokio::spawn(async move {
                                let res = tokio::task::spawn_blocking(move || {
                                    service::run_service_action_with(
                                        action,
                                        &config_path,
                                        &sock,
                                        elevation,
                                    )?;
                                    if matches!(action, ServiceAction::Install) {
                                        let _ = service::ensure_desktop_integration();
                                    }
                                    Ok::<_, service::ElevationError>(service::probe_status())
                                })
                                .await
                                .map_err(|e| service::ElevationError::Failed(e.to_string()))
                                .and_then(|r| r);
                                let _ = tx.send(WorkerEvent::ServiceActionDone {
                                    action,
                                    result: res,
                                });
                                let ev = poll_status(explicit_sock.as_deref()).await;
                                let _ = tx.send(ev);
                            });
                        }
                        WorkerCmd::SendSecurityIpc { req, toast } => {
                            let tx = tx_ev.clone();
                            let explicit_sock = explicit_sock.clone();
                            tokio::spawn(async move {
                                let sock = crate::ui::worker::resolve_sock(explicit_sock.as_deref());
                                let result = match p2p_vpn::ipc::request(&sock, &req).await {
                                    Ok(p2p_vpn::ipc::IpcResponse::Ok { status }) => Ok(status),
                                    Ok(p2p_vpn::ipc::IpcResponse::Error { message }) => Err(message),
                                    Ok(_) => Err("unexpected daemon response".into()),
                                    Err(e) => Err(e.to_string()),
                                };
                                let _ = tx.send(WorkerEvent::SecurityIpcDone { toast, result });
                            });
                        }
                        WorkerCmd::FetchHubToken => {
                            let tx = tx_ev.clone();
                            let explicit_sock = explicit_sock.clone();
                            tokio::spawn(async move {
                                let sock = crate::ui::worker::resolve_sock(explicit_sock.as_deref());
                                let res = match p2p_vpn::ipc::request(&sock, &p2p_vpn::ipc::IpcRequest::HubToken).await {
                                    Ok(p2p_vpn::ipc::IpcResponse::HubToken { token }) => Ok(token),
                                    Ok(p2p_vpn::ipc::IpcResponse::Error { message }) => Err(message),
                                    Ok(_) => Err("unexpected daemon response".into()),
                                    Err(e) => Err(e.to_string()),
                                };
                                let _ = tx.send(WorkerEvent::HubToken(res));
                            });
                        }
                        WorkerCmd::CheckUpdate => {
                            let tx = tx_ev.clone();
                            tokio::spawn(async move {
                                let res = p2p_vpn::update::check_for_update()
                                    .await
                                    .map_err(|e| format!("{e:#}"));
                                let _ = tx.send(WorkerEvent::UpdateChecked(res));
                            });
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::time::Instant;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use iroh::SecretKey;
    use p2p_vpn::{
        config::{Config, DEFAULT_SUBNET, NewConfigOpts, StaticPeerConfig},
        mesh::{DaemonStatus, PeerStatus, RelayStatusInfo, offline_invite},
        routing::CounterSnapshot,
        service::ServiceStatus,
        tun::TunInfo,
        unix_ms,
    };
    use ratatui::backend::TestBackend;

    use crate::ui::{
        InviteResult, Tab,
        activity::ActivityKind,
        i18n::{self, Lang},
        logic::{ServerConfigForm, apply_server_config},
        theme::{Accent, ThemeChoice},
    };
    use state::{PeerView, SetupSubTab, SudoPrompt};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn sample_app() -> (TuiApp, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "p2pvpn-tui-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cfg_path = dir.join("config.toml");
        let sk_a = SecretKey::from_bytes(&[11u8; 32]);
        let sk_b = SecretKey::from_bytes(&[22u8; 32]);
        let mut cfg = Config::new_network(
            "prod-mesh",
            DEFAULT_SUBNET.parse().unwrap(),
            &sk_a,
            [7u8; 32],
            NewConfigOpts {
                hostname: "eu-server-1".into(),
                ..Default::default()
            },
        )
        .unwrap();
        cfg.discovery.bind_port = Some(51820);
        cfg.upsert_peer(StaticPeerConfig {
            endpoint_id: sk_b.public().to_string(),
            ip: Some(Ipv4Addr::new(10, 100, 1, 5)),
            hostname: Some("home-nas".into()),
            relay_urls: vec![],
            direct_addrs: vec!["192.168.1.10:51820".parse().unwrap()],
        });
        cfg.save(&cfg_path).unwrap();

        let payload = offline_invite(&cfg, &[]).unwrap();
        let token = payload.encode().unwrap();

        let now = unix_ms();
        let mut status = DaemonStatus {
            network_name: "prod-mesh".into(),
            endpoint_id: sk_a.public().to_string(),
            hostname: "eu-server-1".into(),
            local_ip: cfg.interface.ip,
            subnet: DEFAULT_SUBNET.parse().unwrap(),
            tun: Some(TunInfo {
                name: "p2pvpn0".into(),
                mtu: 1280,
                offload: true,
            }),
            home_relays: vec![RelayStatusInfo {
                url: "https://euw1-1.relay.n0.iroh.link./".into(),
                connected: true,
            }],
            bound_sockets: vec!["0.0.0.0:51820".parse().unwrap()],
            direct_addrs: vec!["203.0.113.10:51820".parse().unwrap()],
            peers: vec![
                PeerStatus {
                    endpoint_id: sk_b.public().to_string(),
                    hostname: "home-nas".into(),
                    ip: Some(Ipv4Addr::new(10, 100, 1, 5)),
                    state: "connected".into(),
                    path: Some("direct 192.168.1.10:51820".into()),
                    rtt_ms: Some(12.4),
                    connected_secs: Some(7420),
                    last_seen_ms: now,
                    counters: CounterSnapshot {
                        tx_bytes: 14_200_000,
                        tx_packets: 18_200,
                        rx_bytes: 88_400_000,
                        rx_packets: 92_100,
                        ..Default::default()
                    },
                },
                PeerStatus {
                    endpoint_id: SecretKey::from_bytes(&[33u8; 32]).public().to_string(),
                    hostname: "build-runner".into(),
                    ip: Some(Ipv4Addr::new(10, 100, 8, 91)),
                    state: "connected".into(),
                    path: Some("relay https://euw1-1.relay.n0.iroh.link/".into()),
                    rtt_ms: Some(48.7),
                    connected_secs: Some(412),
                    last_seen_ms: now,
                    counters: CounterSnapshot {
                        tx_bytes: 2_100_000,
                        tx_packets: 3_100,
                        rx_bytes: 5_400_000,
                        rx_packets: 6_200,
                        tx_dropped: 2,
                        ..Default::default()
                    },
                },
            ],
            security: p2p_vpn::mesh::SecurityStatus::default(),
            topology: Default::default(),
            federation: Default::default(),
            config_mismatch: None,
        };

        let (tx_cmd, _rx_cmd) = tokio_mpsc::unbounded_channel();
        let (_tx_ev, rx_ev) = std_mpsc::channel();
        let mut app = TuiApp::new(
            cfg_path.clone(),
            false,
            Some(PathBuf::from("/run/p2p-vpn.sock")),
            tx_cmd,
            rx_ev,
        );
        app.settings_path = None;
        app.settings.lang = Lang::En;
        app.settings.theme = ThemeChoice::Obsidian;
        app.settings.accent = Accent::Auto;

        let t0 = Instant::now();
        app.tracker.record(t0, &status);
        for step in 1..=20u64 {
            status.peers[0].counters.rx_bytes += 120_000;
            status.peers[0].counters.tx_bytes += 40_000;
            app.tracker.record(t0 + Duration::from_secs(step), &status);
        }
        app.status = Some(status);
        app.invite = Some(InviteResult {
            token,
            payload,
            live: true,
        });
        app.service_status = ServiceStatus {
            systemd_available: true,
            installed: true,
            active: true,
            enabled: true,
            ..Default::default()
        };
        app.activity.push_event(
            now.saturating_sub(120_000),
            ActivityKind::DaemonOnline {
                network: "prod-mesh".into(),
                connected_peers: 2,
            },
        );
        app.activity.push_event(
            now.saturating_sub(30_000),
            ActivityKind::PeerPathChanged {
                hostname: "home-nas".into(),
                to_direct: true,
            },
        );
        (app, dir)
    }

    fn buffer_text(term: &Terminal<TestBackend>) -> String {
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_all_tabs_modals_themes_and_sizes_without_panic() {
        let (mut app, dir) = sample_app();
        for &(w, h) in &[(120u16, 36u16), (80, 24)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();

            for (theme, lang) in [
                (ThemeChoice::Obsidian, Lang::En),
                (ThemeChoice::Daylight, Lang::Ru),
                (ThemeChoice::Latte, Lang::Zh),
                (ThemeChoice::Evergreen, Lang::Es),
                (ThemeChoice::Nightwave, Lang::Fr),
                (ThemeChoice::Sakura, Lang::Uk),
                (ThemeChoice::Business, Lang::En),
            ] {
                app.settings.theme = theme;
                app.settings.lang = lang;

                for tab in [
                    Tab::Dashboard,
                    Tab::Invite,
                    Tab::Peers,
                    Tab::Setup,
                    Tab::Activity,
                    Tab::Settings,
                ] {
                    app.select_tab(tab);
                    term.draw(|f| render::draw(f, &app)).unwrap();
                }

                // Dashboard inspector + topology
                app.select_tab(Tab::Dashboard);
                app.inspector_open = true;
                term.draw(|f| render::draw(f, &app)).unwrap();
                app.peer_view = PeerView::Topology;
                term.draw(|f| render::draw(f, &app)).unwrap();
                app.peer_view = PeerView::List;
                app.inspector_open = false;

                // Setup sub-tabs
                app.select_tab(Tab::Setup);
                for sub in [SetupSubTab::ServerConfig, SetupSubTab::Init, SetupSubTab::Join] {
                    app.setup_sub = sub;
                    term.draw(|f| render::draw(f, &app)).unwrap();
                }
            }

            // Cycling through the gallery must not push preferences offscreen at 80x24.
            app.select_tab(Tab::Settings);
            app.settings.theme = ThemeChoice::System;
            app.settings_row = 0;
            for _ in ThemeChoice::ALL {
                app.handle_key(key(KeyCode::Left));
                term.draw(|f| render::draw(f, &app)).unwrap();
                let rendered = buffer_text(&term);
                assert!(rendered.contains(app.settings.theme.label()), "{rendered}");
                assert!(rendered.contains(i18n::tr().settings.notify_peers), "{rendered}");
            }

            // Overlays: shortcuts + sudo modal + toast
            app.settings.lang = Lang::En;
            app.settings.theme = ThemeChoice::Obsidian;
            app.show_shortcuts = true;
            term.draw(|f| render::draw(f, &app)).unwrap();
            app.show_shortcuts = false;

            app.sudo_prompt = Some(SudoPrompt {
                action: ServiceAction::Restart,
                config_path: app.config_path.clone(),
                sock: app.last_sock.clone(),
                command_preview: "sudo systemctl restart p2p-vpn.service".into(),
                password: "secret".into(),
                show_password: false,
                error: Some("sudo: incorrect password".into()),
                busy: false,
            });
            app.notify_ok("Saved config.toml");
            term.draw(|f| render::draw(f, &app)).unwrap();
            let rendered = buffer_text(&term);
            assert!(rendered.contains("sudo systemctl restart p2p-vpn.service"));
            assert!(!rendered.contains("secret"));
            app.sudo_prompt = None;
            app.toast = None;
        }
        i18n::set_lang(Lang::En);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn server_config_form_roundtrips_and_validates() {
        let (mut app, dir) = sample_app();
        app.select_tab(Tab::Setup);
        assert_eq!(app.setup_sub, SetupSubTab::ServerConfig);
        assert_eq!(app.server_form.hostname, "eu-server-1");
        assert_eq!(app.server_form.bind_port, "51820");

        // Edit bind port, MTU, offload, and relays via apply_server_config
        let mut form = ServerConfigForm::from_config(app.local_config.as_ref().unwrap());
        form.hostname = "edge-fra-01".into();
        form.mtu = "1400".into();
        form.bind_port = "41641".into();
        form.offload = false;
        form.disable_relays = true;
        form.relays = "https://relay.example.com".into();

        let saved = apply_server_config(&app.config_path, &form).unwrap();
        assert_eq!(saved.network.hostname, "edge-fra-01");
        assert_eq!(saved.interface.mtu, 1400);
        assert!(!saved.interface.offload);
        assert_eq!(saved.discovery.bind_port, Some(41641));
        assert!(saved.discovery.disable_relays);
        assert_eq!(saved.discovery.relays, vec!["https://relay.example.com"]);

        // Reject out-of-subnet IP
        form.ip = "192.168.99.5".into();
        assert!(apply_server_config(&app.config_path, &form).is_err());

        // Keyboard navigation smoke check: switch tabs, open help, toggle inspector, quit
        app.handle_key(key(KeyCode::Char('1')));
        assert_eq!(app.tab, Tab::Dashboard);
        app.handle_key(key(KeyCode::Enter));
        assert!(app.inspector_open);
        app.handle_key(key(KeyCode::Char('?')));
        assert!(app.show_shortcuts);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.show_shortcuts);
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.should_quit);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tui_state_machine_invariants_protect_peer_id_and_drop_stale_invites() {
        let (mut app, dir) = sample_app();

        // 1. Editing an existing peer must not allow Backspace to mutate its endpoint_id (field 0).
        let orig_id = app.local_config.as_ref().unwrap().peers[0]
            .endpoint_id
            .clone();
        app.select_tab(Tab::Peers);
        app.handle_key(key(KeyCode::Char('e')));
        assert!(app.peer_editor.is_some());
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.peer_editor.as_ref().unwrap().field, 0);
        app.handle_key(key(KeyCode::Backspace));
        assert_eq!(app.peer_editor.as_ref().unwrap().form.endpoint_id, orig_id);
        app.handle_key(key(KeyCode::Esc));
        assert!(app.peer_editor.is_none());

        // 2. Stale invite responses from an older generation are dropped.
        let (tx_cmd, mut rx_cmd) = tokio_mpsc::unbounded_channel();
        let (tx_ev, rx_ev) = std_mpsc::channel();
        app.tx_cmd = tx_cmd;
        app.rx_ev = rx_ev;
        app.request_invite();
        let old_gen = app.invite_gen;
        assert!(matches!(
            rx_cmd.try_recv(),
            Ok(WorkerCmd::FetchInvite { generation, .. }) if generation == old_gen
        ));
        app.invalidate_invite();
        let payload =
            p2p_vpn::mesh::offline_invite(app.local_config.as_ref().unwrap(), &[]).unwrap();
        let _ = tx_ev.send(WorkerEvent::Invite {
            generation: old_gen,
            result: Ok(InviteResult {
                token: "stale-tui-invite".into(),
                payload,
                live: false,
            }),
        });
        app.drain_events();
        assert!(app.invite.is_none());

        // 3. Settings 'i'/'s' must not trigger service install when unconfigured.
        app.local_config = None;
        app.service_status.systemd_available = true;
        app.service_status.installed = false;
        app.select_tab(Tab::Settings);
        app.handle_key(key(KeyCode::Char('i')));
        app.handle_key(key(KeyCode::Char('s')));
        assert!(app.sudo_prompt.is_none());
        assert!(!app.service_busy);

        let _ = std::fs::remove_dir_all(dir);
    }
}
