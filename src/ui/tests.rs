use super::*;
use p2p_vpn::routing::CounterSnapshot;

fn sample_status(peers: Vec<(&str, u64, u64)>) -> DaemonStatus {
    DaemonStatus {
        network_name: "test".into(),
        endpoint_id: "a".repeat(64),
        hostname: "node1".into(),
        local_ip: Ipv4Addr::new(10, 100, 0, 1),
        subnet: DEFAULT_SUBNET.parse().unwrap(),
        tun: None,
        home_relays: vec![],
        bound_sockets: vec![],
        direct_addrs: vec![],
        peers: peers
            .into_iter()
            .map(|(id, tx, rx)| PeerStatus {
                endpoint_id: id.into(),
                hostname: id.into(),
                ip: Some(Ipv4Addr::new(10, 100, 0, 2)),
                state: "connected".into(),
                path: Some("direct".into()),
                rtt_ms: Some(1.5),
                connected_secs: Some(10),
                last_seen_ms: 1000,
                counters: CounterSnapshot {
                    tx_bytes: tx,
                    rx_bytes: rx,
                    ..Default::default()
                },
            })
            .collect(),
        security: p2p_vpn::mesh::SecurityStatus::default(),
        topology: Default::default(),
        federation: Default::default(),
        config_mismatch: None,
    }
}

#[test]
fn throughput_tracker_computes_rates_and_caps_history() {
    let mut t = ThroughputTracker::default();
    let t0 = Instant::now();
    t.record(t0, &sample_status(vec![("p1", 1000, 2000)]));
    assert_eq!(t.total_rate, PeerRate::default());
    assert!(t.history.is_empty());

    let t1 = t0 + Duration::from_secs(2);
    t.record(t1, &sample_status(vec![("p1", 3000, 10000)]));
    assert_eq!(t.history.len(), 1);
    assert!((t.total_rate.tx_bps - 1000.0).abs() < 1e-6);
    assert!((t.total_rate.rx_bps - 4000.0).abs() < 1e-6);
    assert!((t.rate_for("p1").rx_bps - 4000.0).abs() < 1e-6);

    let t2 = t1 + Duration::from_secs(1);
    t.record(t2, &sample_status(vec![("p1", 100, 100)]));
    assert_eq!(t.total_rate.tx_bps, 0.0);
    assert_eq!(t.total_rate.rx_bps, 0.0);

    for i in 1..=(HISTORY_LEN + 20) {
        t.record(
            t2 + Duration::from_secs(i as u64),
            &sample_status(vec![("p1", (i as u64) * 100, (i as u64) * 200)]),
        );
    }
    assert_eq!(t.history.len(), HISTORY_LEN);
}

#[test]
fn formatting_and_list_parsing() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(1536), "1.5 KiB");
    assert_eq!(format_rate(0.0), "0 B/s");
    assert_eq!(format_rate(2048.0), "2.0 KiB/s");
    assert_eq!(format_duration(45), "45s");
    assert_eq!(format_duration(125), "2m 05s");
    assert_eq!(format_duration(3665), "1h 01m");
    assert_eq!(format_duration(90_000), "1d 1h");
    assert_eq!(format_age(0, 50_000), "-");
    assert_eq!(format_age(48_000, 50_000), "just now");
    assert_eq!(format_age(20_000, 50_000), "30s ago");
    assert_eq!(
        parse_list(" https://a.example , \n https://b.example, "),
        vec!["https://a.example", "https://b.example"]
    );
}

#[test]
fn init_join_and_static_peer_roundtrip() {
    let dir = std::env::temp_dir().join(format!(
        "p2pvpn-ui-test-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    let cfg_a = dir.join("a.toml");
    let cfg_b = dir.join("b.toml");

    let init_form = InitForm {
        name: "mesh-ui".into(),
        subnet: "10.200.0.0/16".into(),
        hostname: "alpha".into(),
        ..Default::default()
    };
    let (a, inv) = apply_init(&cfg_a, &init_form).unwrap();
    assert_eq!(a.network.name, "mesh-ui");
    assert!(!inv.live);
    assert!(apply_init(&cfg_a, &init_form).is_err());

    let join_form = JoinForm {
        token: inv.token.clone(),
        hostname: "beta".into(),
        ..Default::default()
    };
    let b = apply_join(&cfg_b, &join_form).unwrap();
    assert_eq!(b.network.name, "mesh-ui");
    assert_ne!(b.interface.ip, a.interface.ip);
    assert_eq!(b.peers.len(), 1);

    let peer_id = b.secret_key().unwrap().public().to_string();
    let peer_form = PeerForm {
        endpoint_id: peer_id.clone(),
        name: "beta".into(),
        ip: b.interface.ip.to_string(),
        relays: String::new(),
        direct_addrs: "127.0.0.1:4242".into(),
    };
    let updated = apply_upsert_peer(&cfg_a, &peer_form).unwrap();
    assert_eq!(updated.peers.len(), 1);
    assert_eq!(updated.peers[0].hostname.as_deref(), Some("beta"));

    let self_form = PeerForm {
        endpoint_id: a.secret_key().unwrap().public().to_string(),
        ..Default::default()
    };
    assert!(apply_upsert_peer(&cfg_a, &self_form).is_err());

    let cleared = remove_static_peer(&cfg_a, &peer_id).unwrap();
    assert!(cleared.peers.is_empty());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn daemon_up_command_formats_flags() {
    assert_eq!(
        daemon_up_command(Path::new("/home/u/.config/p2p-vpn/config.toml"), true, None),
        "sudo p2p-vpn up"
    );
    assert_eq!(
        daemon_up_command(
            Path::new("/tmp/my cfg.toml"),
            false,
            Some(Path::new("/tmp/vpn.sock"))
        ),
        "sudo p2p-vpn up --config '/tmp/my cfg.toml' --control-sock /tmp/vpn.sock"
    );
}

fn collect_text_boxes(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Text(ts) => {
            let r = ts.visual_bounding_rect().intersect(clip);
            if r.width() > 0.5 && r.height() > 0.5 {
                let txt = ts.galley.text().trim().to_string();
                if !txt.is_empty() {
                    out.push((txt, r));
                }
            }
        }
        egui::Shape::Vec(v) => {
            for s in v {
                collect_text_boxes(s, clip, out);
            }
        }
        _ => {}
    }
}

fn collect_card_rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
    match shape {
        egui::Shape::Rect(rs) if rs.fill == pal().bg_card && rs.rect.width() > 140.0 => {
            out.push(rs.rect);
        }
        egui::Shape::Vec(v) => {
            for s in v {
                collect_card_rects(s, out);
            }
        }
        _ => {}
    }
}

fn audit_frame(
    ctx: &egui::Context,
    app: &mut VpnApp,
    width: f32,
    height: f32,
    label: &str,
) -> Vec<Rect> {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height))),
        ..Default::default()
    };
    // Run 2 frames so egui layout sizes settle (exact same behavior as live rendering).
    let mut out1 = ctx.run_ui(raw.clone(), |ui| app.render(ui));
    out1.textures_delta.clear();
    let mut out = ctx.run_ui(raw, |ui| app.render(ui));
    out.textures_delta.clear();

    let mut boxes = Vec::new();
    let mut cards = Vec::new();
    for cs in &out.shapes {
        collect_text_boxes(&cs.shape, cs.clip_rect, &mut boxes);
        collect_card_rects(&cs.shape, &mut cards);
    }
    assert!(!boxes.is_empty(), "{label}: rendered no text");
    if label == "narrow_unconfigured" {
        for action in [tr().dashboard.create_network, tr().dashboard.join_invite] {
            assert!(
                out.shapes.iter().any(|cs| {
                    matches!(&cs.shape, egui::Shape::Text(text)
                        if text.galley.text() == action
                            && cs.clip_rect.contains_rect(text.visual_bounding_rect()))
                }),
                "{label} ({width}x{height}): missing setup action {action}"
            );
        }
    }

    for (txt, r) in &boxes {
        assert!(
            r.right() <= width + 2.0,
            "{label} ({width}x{height}): text {txt:?} overflows right edge ({:.1} > {width})",
            r.right()
        );
    }

    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let inter = boxes[i].1.intersect(boxes[j].1);
            if inter.width() > 3.0 && inter.height() > 3.0 {
                panic!(
                    "{label} ({width}x{height}): overlapping text {:?} ({:?}) and {:?} ({:?})",
                    boxes[i].0, boxes[i].1, boxes[j].0, boxes[j].1
                );
            }
        }
    }
    cards
}

fn audit_pipe(
    seed: u8,
    name: &str,
    state: p2p_vpn::federation::PipeState,
    drain_dropped: u64,
) -> p2p_vpn::federation::PipeStatus {
    p2p_vpn::federation::PipeStatus {
        endpoint_id: SecretKey::from_bytes(&[seed; 32]).public().to_string(),
        network_name: name.into(),
        hostname: format!("{name}-hub"),
        hub_ip: Ipv4Addr::new(10, 200, 0, 1),
        remote_subnet: "10.200.0.0/16".parse().unwrap(),
        state,
        active_flows: 42,
        path: Some("direct".into()),
        rtt_ms: Some(18.0),
        connected_secs: 3600,
        drain_elapsed_secs: None,
        tx_packets: 0,
        rx_packets: 0,
        tx_bytes: 0,
        rx_bytes: 0,
        drain_dropped,
    }
}

#[test]
fn headless_layout_audit_all_views_narrow_and_wide() {
    let ctx = egui::Context::default();
    let p = theme::palette(theme::ThemeChoice::Obsidian, theme::Accent::Auto, true);
    theme::set_current(p);
    configure_fonts(&ctx, false);
    theme::apply(&ctx, &p);

    let (tx_cmd, _rx_cmd) = tokio_mpsc::unbounded_channel();
    let (_tx_ev, rx_ev) = std_mpsc::channel();

    let sk_a = SecretKey::from_bytes(&[11u8; 32]);
    let sk_b = SecretKey::from_bytes(&[22u8; 32]);
    let mut cfg = Config::new_network(
        "office-mesh",
        DEFAULT_SUBNET.parse().unwrap(),
        &sk_a,
        [7u8; 32],
        NewConfigOpts {
            hostname: "workstation".into(),
            ..Default::default()
        },
    )
    .unwrap();
    cfg.topology.role = p2p_vpn::config::TopologyRole::Hub;
    cfg.topology.forward_between_spokes = true;
    cfg.upsert_peer(StaticPeerConfig {
        endpoint_id: sk_b.public().to_string(),
        ip: Some(Ipv4Addr::new(10, 100, 1, 5)),
        hostname: Some("home-nas".into()),
        relay_urls: vec![],
        direct_addrs: vec!["192.168.1.10:51820".parse().unwrap()],
    });
    let payload = offline_invite(&cfg, &[]).unwrap();
    let token = payload.encode().unwrap();
    let inv = InviteResult {
        token: token.clone(),
        payload,
        live: true,
    };

    let mut status = DaemonStatus {
        network_name: "office-mesh".into(),
        endpoint_id: sk_a.public().to_string(),
        hostname: "workstation".into(),
        local_ip: Ipv4Addr::new(10, 100, 4, 12),
        subnet: DEFAULT_SUBNET.parse().unwrap(),
        tun: Some(p2p_vpn::tun::TunInfo {
            name: "p2pvpn0".into(),
            mtu: 1280,
            offload: true,
        }),
        home_relays: vec![p2p_vpn::mesh::RelayStatusInfo {
            url: "https://euw1-1.relay.n0.iroh-canary.iroh.link./".into(),
            connected: true,
        }],
        bound_sockets: vec!["0.0.0.0:51820".parse().unwrap()],
        direct_addrs: vec!["192.168.1.42:51820".parse().unwrap()],
        peers: vec![
            PeerStatus {
                endpoint_id: sk_b.public().to_string(),
                hostname: "home-nas".into(),
                ip: Some(Ipv4Addr::new(10, 100, 1, 5)),
                state: "connected".into(),
                path: Some("direct".into()),
                rtt_ms: Some(12.4),
                connected_secs: Some(14_820),
                last_seen_ms: unix_ms(),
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
                path: Some("relay".into()),
                rtt_ms: Some(48.7),
                connected_secs: Some(412),
                last_seen_ms: unix_ms(),
                counters: CounterSnapshot {
                    tx_bytes: 2_100_000,
                    rx_bytes: 5_400_000,
                    tx_dropped: 2,
                    ..Default::default()
                },
            },
            PeerStatus {
                endpoint_id: SecretKey::from_bytes(&[44u8; 32]).public().to_string(),
                hostname: "thinkpad-x1".into(),
                ip: Some(Ipv4Addr::new(10, 100, 2, 19)),
                state: "connecting".into(),
                path: None,
                rtt_ms: None,
                connected_secs: None,
                last_seen_ms: unix_ms().saturating_sub(95_000),
                counters: CounterSnapshot::default(),
            },
        ],
        security: p2p_vpn::mesh::SecurityStatus {
            require_approval: true,
            pending_peers: vec![p2p_vpn::mesh::PendingPeerStatus {
                endpoint_id: SecretKey::from_bytes(&[55u8; 32]).public().to_string(),
                hostname: "guest-laptop".into(),
                ip: Ipv4Addr::new(10, 100, 9, 42),
                remote_addr: Some("192.168.1.99:41641".into()),
                requested_at_ms: unix_ms(),
                last_seen_ms: unix_ms(),
            }],
            approved_peers: vec![],
            denied_peers: vec![],
            firewall: p2p_vpn::firewall::FirewallConfig {
                enabled: true,
                default_policy: p2p_vpn::firewall::FirewallAction::Deny,
                allow_icmp: true,
                rules: vec![p2p_vpn::firewall::FirewallRule {
                    action: p2p_vpn::firewall::FirewallAction::Allow,
                    proto: p2p_vpn::firewall::FirewallProto::Tcp,
                    port_start: 22,
                    port_end: 22,
                    peer: None,
                    comment: "SSH".into(),
                }],
            },
        },
        topology: p2p_vpn::mesh::TopologyStatus {
            role: p2p_vpn::config::TopologyRole::Hub,
            lazy_connect: true,
            idle_disconnect_secs: 300,
            forward_between_spokes: true,
            hubs: vec![],
            remote_subnets: vec!["10.200.0.0/16".parse().unwrap()],
            exchange_links: vec![],
        },
        federation: p2p_vpn::federation::FederationStatus {
            pipes: vec![
                audit_pipe(
                    66,
                    "partner-hq-network",
                    p2p_vpn::federation::PipeState::Merged,
                    0,
                ),
                audit_pipe(
                    77,
                    "branch-office",
                    p2p_vpn::federation::PipeState::Draining,
                    12,
                ),
            ],
            pending_merges: vec![p2p_vpn::federation::PendingMergeStatus {
                endpoint_id: SecretKey::from_bytes(&[88u8; 32]).public().to_string(),
                network_name: "remote-datacenter-mesh".into(),
                hostname: "dc-hub-frankfurt-01".into(),
                hub_ip: Ipv4Addr::new(10, 210, 0, 1),
                remote_subnet: "10.210.0.0/16".parse().unwrap(),
                remote_addr: Some("203.0.113.7:51820".into()),
                requested_at_ms: unix_ms(),
            }],
        },
        config_mismatch: None,
    };

    let mut tracker = ThroughputTracker::default();
    let t0 = Instant::now();
    tracker.record(t0, &status);
    for step in 1..=8u64 {
        status.peers[0].counters.tx_bytes += 45_000;
        status.peers[0].counters.rx_bytes += 150_000;
        tracker.record(t0 + Duration::from_secs(step), &status);
    }

    let mut app = VpnApp {
        config_path: PathBuf::from("/tmp/nonexistent-audit/config.toml"),
        is_default_config: false,
        explicit_sock: Some(PathBuf::from("/tmp/nonexistent-audit/daemon.sock")),
        last_sock: PathBuf::from("/tmp/nonexistent-audit/daemon.sock"),
        meshes: profiles::MeshPicker::default(),
        tx_cmd,
        rx_ev,
        cancel: CancellationToken::new(),
        tab: Tab::Dashboard,
        setup_mode: SetupMode::Init,
        peer_view: PeerViewMode::List,
        status: Some(status.clone()),
        last_error: None,
        tracker,
        selected_peer: None,
        peer_filter: String::new(),
        local_config: Some(cfg.clone()),
        local_config_err: None,
        persisted_peers: Vec::new(),
        invite: Some(inv),
        invite_loading: false,
        invite_error: None,
        invite_gen: 0,
        init_form: InitForm::default(),
        join_form: JoinForm {
            token,
            ..Default::default()
        },
        peer_form: PeerForm::default(),
        firewall_form: security::FirewallRuleForm::default(),
        toast: None,
        settings: UiSettings {
            lang: i18n::Lang::En,
            theme: theme::ThemeChoice::Obsidian,
            accent: theme::Accent::Auto,
            connection_effects: true,
            zoom: 1.0,
            notify_peer_events: true,
            close_to_tray: true,
            check_updates: true,
        },
        settings_path: None,
        applied: None,
        activity: ActivityLog::default(),
        show_shortcuts: false,
        tray_rx: None,
        desktop: None,
        tray_handle: None,
        uri_sock_bound: Arc::new(AtomicBool::new(false)),
        last_tray_state: None,
        window_state: WindowLifecycle::Visible,
        pending_copy_invite: false,
        merge_token_input: String::new(),
        service_status: ServiceStatus {
            systemd_available: true,
            installed: false,
            active: false,
            enabled: false,
            tray_autostart: false,
            uri_handler_installed: true,
        },
        service_busy: false,
        privilege_prompt: None,
        update_info: None,
        update_checking: false,
        update_error: None,
        update_dismissed: false,
    };

    for &(w, h) in &[
        (680.0, 900.0),
        (1040.0, 680.0),
        (1120.0, 740.0),
        (1600.0, 1000.0),
    ] {
        app.tab = Tab::Dashboard;
        app.status = Some(status.clone());
        app.peer_view = PeerViewMode::List;
        app.selected_peer = None;
        audit_frame(&ctx, &mut app, w, h, "overview_online_list");
        // Pending approvals and the peer list can push the metrics below the
        // viewport. Audit the entire scroll content as well as the visible page.
        let cards = audit_frame(&ctx, &mut app, w, 1800.0, "overview_full_list");
        // Verify side-by-side KPI cards share identical top and bottom Y edges.
        let kpi_row: Vec<Rect> = cards
            .iter()
            .copied()
            .filter(|r| r.left() > SIDEBAR_WIDTH && (r.height() - 138.0).abs() <= 2.0)
            .collect();
        assert!(kpi_row.len() >= 2, "expected KPI row cards on {w}x{h}");
        for c in &kpi_row[1..] {
            assert!(
                (c.top() - kpi_row[0].top()).abs() <= 0.5
                    && (c.bottom() - kpi_row[0].bottom()).abs() <= 0.5,
                "KPI cards misaligned on {w}x{h}: {:?} vs {:?}",
                kpi_row[0],
                c
            );
        }

        app.selected_peer = Some(sk_b.public().to_string());
        audit_frame(&ctx, &mut app, w, h, "overview_online_inspector");

        app.peer_view = PeerViewMode::Topology;
        audit_frame(&ctx, &mut app, w, h, "overview_online_topology_3peers");

        // Also audit 0-peer and 5-peer topology layouts.
        let mut empty_st = status.clone();
        empty_st.peers.clear();
        app.status = Some(empty_st);
        app.selected_peer = None;
        audit_frame(&ctx, &mut app, w, h, "overview_online_topology_0peers");

        let mut five_st = status.clone();
        for extra in 0..2u8 {
            five_st.peers.push(PeerStatus {
                endpoint_id: SecretKey::from_bytes(&[55u8 + extra; 32])
                    .public()
                    .to_string(),
                hostname: format!("edge-{extra}"),
                ip: Some(Ipv4Addr::new(10, 100, 9, 10 + extra)),
                state: "connected".into(),
                path: Some(if extra == 0 { "direct" } else { "relay" }.into()),
                rtt_ms: Some(22.0 + extra as f64 * 15.0),
                connected_secs: Some(600),
                last_seen_ms: unix_ms(),
                counters: CounterSnapshot::default(),
            });
        }
        five_st.topology.role = p2p_vpn::config::TopologyRole::Mesh;
        five_st.topology.exchange_links = vec![[0, 1], [1, 2], [2, 4], [3, 4]];
        app.status = Some(five_st);
        audit_frame(&ctx, &mut app, w, h, "overview_online_topology_5peers");

        // Floating toast stays within viewport bounds.
        app.status = Some(status.clone());
        app.peer_view = PeerViewMode::List;
        app.notify_ok("Copied virtual IP");
        audit_frame(&ctx, &mut app, w, h, "overview_with_toast");
        app.toast = None;
        app.status = None;
        app.local_config = Some(cfg.clone());
        audit_frame(&ctx, &mut app, w, h, "overview_offline");

        app.local_config = None;
        audit_frame(&ctx, &mut app, w, h, "overview_unconfigured");

        app.local_config = Some(cfg.clone());
        app.status = Some(status.clone());
        app.tab = Tab::Invite;
        audit_frame(&ctx, &mut app, w, h, "invite_tab");

        app.tab = Tab::Peers;
        audit_frame(&ctx, &mut app, w, h, "static_peers_tab");

        app.tab = Tab::Setup;
        app.setup_mode = SetupMode::Init;
        audit_frame(&ctx, &mut app, w, h, "setup_init_tab");

        app.setup_mode = SetupMode::Join;
        audit_frame(&ctx, &mut app, w, h, "setup_join_tab");

        app.tab = Tab::Activity;
        app.activity.on_status(None, &status, unix_ms());
        audit_frame(&ctx, &mut app, w, h, "activity_tab");

        app.tab = Tab::Settings;
        audit_frame(&ctx, &mut app, w, h, "settings_tab");

        // Foreground shortcuts modal intentionally overlays the dimmed canvas; verify it renders cleanly.
        app.tab = Tab::Dashboard;
        app.show_shortcuts = true;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.render(ui));
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
        app.show_shortcuts = false;
    }

    // Check localized layouts across light, dark and Business themes.
    for (label, theme_choice, lang) in [
        ("daylight_ru", theme::ThemeChoice::Daylight, i18n::Lang::Ru),
        ("nord_de", theme::ThemeChoice::Nord, i18n::Lang::De),
        ("latte_zh", theme::ThemeChoice::Latte, i18n::Lang::Zh),
        ("sakura_uk", theme::ThemeChoice::Sakura, i18n::Lang::Uk),
        ("nightwave_fr", theme::ThemeChoice::Nightwave, i18n::Lang::Fr),
        ("evergreen_es", theme::ThemeChoice::Evergreen, i18n::Lang::Es),
        ("business_en", theme::ThemeChoice::Business, i18n::Lang::En),
    ] {
        app.settings.theme = theme_choice;
        app.settings.lang = lang;
        app.status = Some(status.clone());
        app.peer_view = PeerViewMode::List;
        for tab in [
            Tab::Dashboard,
            Tab::Invite,
            Tab::Peers,
            Tab::Setup,
            Tab::Activity,
            Tab::Settings,
        ] {
            app.tab = tab;
            audit_frame(&ctx, &mut app, 1040.0, 720.0, &format!("{label}_{tab:?}"));
        }
    }

    // Verify narrow / zoomed viewports (e.g. 720x540 min window & 540x700 high-zoom logical size).
    app.settings.theme = theme::ThemeChoice::Obsidian;
    app.settings.lang = i18n::Lang::En;
    for &(w, h) in &[(450.0, 312.5), (540.0, 700.0), (720.0, 500.0), (720.0, 540.0)] {
        app.tab = Tab::Dashboard;
        app.status = None;
        app.local_config = None;
        audit_frame(&ctx, &mut app, w, h, "narrow_unconfigured");

        app.tab = Tab::Invite;
        audit_frame(&ctx, &mut app, w, h, "narrow_invite_unconfigured");

        app.local_config = Some(cfg.clone());
        app.tab = Tab::Dashboard;
        audit_frame(&ctx, &mut app, w, h, "narrow_offline");

        app.status = Some(status.clone());
        app.tab = Tab::Dashboard;
        app.peer_view = PeerViewMode::List;
        audit_frame(&ctx, &mut app, w, h, "narrow_online_list");
        app.peer_view = PeerViewMode::Topology;
        app.selected_peer = Some(sk_b.public().to_string());
        audit_frame(&ctx, &mut app, w, h, "narrow_topology_inspector");
        app.selected_peer = None;
        app.tab = Tab::Peers;
        audit_frame(&ctx, &mut app, w, h, "narrow_static_peers");
        app.tab = Tab::Invite;
        audit_frame(&ctx, &mut app, w, h, "narrow_invite");

        app.tab = Tab::Setup;
        app.setup_mode = SetupMode::Init;
        audit_frame(&ctx, &mut app, w, h, "narrow_setup_init");
        app.setup_mode = SetupMode::Join;
        audit_frame(&ctx, &mut app, w, h, "narrow_setup_join");

        app.tab = Tab::Settings;
        audit_frame(&ctx, &mut app, w, h, "narrow_settings");
        app.tab = Tab::Activity;
        audit_frame(&ctx, &mut app, w, h, "narrow_activity");
    }

    // Include the whole peer table, not just the first screen of the dashboard.
    app.tab = Tab::Dashboard;
    for width in [450.0, 670.0, 720.0, 810.0] {
        audit_frame(&ctx, &mut app, width, 1800.0, "peer_table");
    }

    // Verify the privilege escalation modal renders cleanly in both normal and error states.
    app.tab = Tab::Settings;
    app.privilege_prompt = Some(PrivilegePrompt {
        action: ServiceAction::Install,
        config_path: app.config_path.clone(),
        sock: app.last_sock.clone(),
        command_preview: "sudo p2p-vpn service install --config /tmp/config.toml --control-sock /run/p2p-vpn.sock".into(),
        password: String::new(),
        show_password: false,
        focus_requested: false,
        error: Some("sudo: 1 incorrect password attempt".into()),
        busy: false,
    });
    for &(w, h) in &[(540.0, 700.0), (1040.0, 720.0)] {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.render(ui));
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
    app.privilege_prompt = None;
    i18n::set_lang(i18n::Lang::En);
}

#[test]
fn window_lifecycle_and_invite_generation_invariants() {
    let ctx = egui::Context::default();
    let (tx_cmd, mut rx_cmd) = tokio_mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = std_mpsc::channel();
    let cancel = CancellationToken::new();

    let mut app = VpnApp {
        config_path: PathBuf::from("/tmp/nonexistent-state-test/config.toml"),
        is_default_config: false,
        explicit_sock: None,
        last_sock: PathBuf::from("/tmp/nonexistent-state-test/daemon.sock"),
        meshes: profiles::MeshPicker::default(),
        tx_cmd,
        rx_ev,
        cancel,
        tab: Tab::Dashboard,
        setup_mode: SetupMode::Init,
        peer_view: PeerViewMode::List,
        status: None,
        last_error: None,
        tracker: ThroughputTracker::default(),
        selected_peer: None,
        peer_filter: String::new(),
        local_config: None,
        local_config_err: None,
        persisted_peers: Vec::new(),
        invite: None,
        invite_loading: false,
        invite_error: None,
        invite_gen: 0,
        init_form: InitForm::default(),
        join_form: JoinForm::default(),
        peer_form: PeerForm::default(),
        firewall_form: security::FirewallRuleForm::default(),
        toast: None,
        settings: UiSettings::default(),
        settings_path: None,
        applied: None,
        activity: ActivityLog::default(),
        show_shortcuts: false,
        tray_rx: None,
        desktop: None,
        tray_handle: None,
        uri_sock_bound: Arc::new(AtomicBool::new(false)),
        last_tray_state: None,
        window_state: WindowLifecycle::Visible,
        pending_copy_invite: false,
        merge_token_input: String::new(),
        service_status: ServiceStatus::default(),
        service_busy: false,
        privilege_prompt: None,
        update_info: None,
        update_checking: false,
        update_error: None,
        update_dismissed: false,
    };

    // Removing a live static peer prunes just that peer and blocks reconnects.
    let dir = std::env::temp_dir().join(format!("mesh-removal-{}", rand::random::<u64>()));
    app.config_path = dir.join("config.toml");
    let (cfg, _) = apply_init(&app.config_path, &InitForm::default()).unwrap();
    let peer = SecretKey::from_bytes(&[29; 32]).public().to_string();
    let form = PeerForm { endpoint_id: peer.clone(), ..Default::default() };
    app.local_config = Some(apply_upsert_peer(&app.config_path, &form).unwrap());
    app.status = Some(sample_status(vec![(&peer, 1, 0)]));
    app.selected_peer = Some(peer.clone());
    app.remove_live_peer(peer.clone());
    assert!(matches!(rx_cmd.try_recv(), Ok(WorkerCmd::SendSecurityIpc {
        req: IpcRequest::DenyPeer { endpoint_id }, ..
    }) if endpoint_id == peer));
    assert!(app.selected_peer.is_none());
    let saved = Config::load(&app.config_path).unwrap();
    assert!(saved.peers.is_empty());
    assert_eq!(saved.interface.ip, cfg.interface.ip);
    std::fs::remove_dir_all(dir).unwrap();
    app.status = None;

    // An unavailable tray must never strand a window. Even when hidden,
    // a Settings command must restore both the window and the requested page.
    app.hide_window(&ctx);
    assert_eq!(app.window_state, WindowLifecycle::Visible);
    let (tx, rx) = std_mpsc::channel();
    app.tray_rx = Some(rx);
    app.window_state = WindowLifecycle::HiddenToTray;
    tx.send(tray::TrayCommand::OpenSettings).unwrap();
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        app.drain_tray_commands(ctx)
    });
    assert_eq!(app.tab, Tab::Settings);
    assert_eq!(app.window_state, WindowLifecycle::Visible);
    assert!(
        out.viewport_commands[&egui::ViewportId::ROOT]
            .contains(&egui::ViewportCommand::Visible(true))
    );

    // 1. Quitting is terminal: show_window/hide_window/can_hide_to_tray cannot escape it.
    app.request_quit(&ctx);
    assert_eq!(app.window_state, WindowLifecycle::Quitting);
    assert!(!app.can_hide_to_tray());
    app.show_window(&ctx);
    assert_eq!(app.window_state, WindowLifecycle::Quitting);
    app.hide_window(&ctx);
    assert_eq!(app.window_state, WindowLifecycle::Quitting);

    // 2. Stale invite responses from an older generation are discarded.
    let sk = SecretKey::from_bytes(&[7u8; 32]);
    let cfg = Config::new_network(
        "test-net",
        DEFAULT_SUBNET.parse().unwrap(),
        &sk,
        [8u8; 32],
        NewConfigOpts {
            hostname: "node-a".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let payload = offline_invite(&cfg, &[]).unwrap();
    app.local_config = Some(cfg);
    app.request_invite();
    let first_gen = app.invite_gen;
    assert!(app.invite_loading);
    assert!(matches!(
        rx_cmd.try_recv(),
        Ok(WorkerCmd::FetchInvite { generation, .. }) if generation == first_gen
    ));

    // Invalidate (e.g. config changed) before the old worker response arrives.
    app.invalidate_invite();
    let _ = tx_ev.send(WorkerEvent::Invite {
        generation: first_gen,
        result: Ok(InviteResult {
            token: "stale-token".into(),
            payload: payload.clone(),
            live: false,
        }),
    });
    app.drain_events(&ctx);
    assert!(app.invite.is_none());
    assert!(!app.invite_loading);

    // A matching-generation response is accepted.
    app.request_invite();
    let second_gen = app.invite_gen;
    let _ = tx_ev.send(WorkerEvent::Invite {
        generation: second_gen,
        result: Ok(InviteResult {
            token: "fresh-token".into(),
            payload,
            live: false,
        }),
    });
    app.drain_events(&ctx);
    assert_eq!(
        app.invite.as_ref().map(|i| i.token.as_str()),
        Some("fresh-token")
    );

    // A reply from the previous mesh must not change status or copy its secrets.
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    app.desktop = Some(Desktop { rt: rt.handle().clone(), initialized: true });
    app.meshes = profiles::MeshPicker::new(&app.config_path, false, Some(&app.last_sock));
    let old_config = app.config_path.clone();
    let old_socket = app.last_sock.clone();
    app.status = Some(sample_status(vec![("old", 4, 2)]));
    app.join_form.force = true;
    app.join_form.token = "private".into();
    app.pending_copy_invite = true;
    app.switch_profile(&ctx, Some("../invalid".into()));
    assert_eq!(app.config_path, old_config);
    let name = format!("ui-test-{}", rand::random::<u32>());
    app.switch_profile(&ctx, Some(name.clone()));
    assert_eq!(app.tab, Tab::Setup);
    assert_eq!(app.config_path, p2p_vpn::config::profile_config_path(&name).unwrap());
    assert_eq!(app.last_sock, p2p_vpn::config::profile_client_socket_path(&name).unwrap());
    assert_eq!(app.join_form.tun, p2p_vpn::config::profile_tun_name(&name));
    assert_eq!(app.init_form.tun, app.join_form.tun);
    assert_ne!(app.init_form.subnet, DEFAULT_SUBNET);
    assert!(app.join_form.token.is_empty() && !app.join_form.force);
    assert!(app.status.is_none() && app.invite.is_none() && !app.pending_copy_invite);
    assert!(tx_ev.send(WorkerEvent::HubToken(Ok("old".into()))).is_err());
    app.switch_profile(&ctx, None);
    assert_eq!(app.config_path, old_config);
    assert_eq!(app.last_sock, old_socket);

    // 3. Open privilege prompt blocks overlapping trigger_service_action calls.
    app.privilege_prompt = Some(PrivilegePrompt {
        action: ServiceAction::Start,
        config_path: app.config_path.clone(),
        sock: app.last_sock.clone(),
        command_preview: "sudo start".into(),
        password: String::new(),
        show_password: false,
        focus_requested: false,
        error: None,
        busy: false,
    });
    app.trigger_service_action(ServiceAction::Stop);
    assert_eq!(
        app.privilege_prompt.as_ref().map(|p| p.action),
        Some(ServiceAction::Start)
    );
    assert!(!app.service_busy);
}

#[test]
fn config_mismatch_and_identity_change_invalidate_invite() {
    let dir = std::env::temp_dir().join(format!("p2p-vpn-ui-mismatch-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg_path = dir.join("config.toml");

    let (tx_cmd, _rx_cmd) = tokio_mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = std_mpsc::channel();
    let mut app = VpnApp {
        config_path: cfg_path,
        is_default_config: false,
        explicit_sock: None,
        last_sock: PathBuf::from("/tmp/nonexistent/daemon.sock"),
        meshes: profiles::MeshPicker::default(),
        tx_cmd,
        rx_ev,
        cancel: CancellationToken::new(),
        tab: Tab::Dashboard,
        setup_mode: SetupMode::Init,
        peer_view: PeerViewMode::List,
        status: None,
        last_error: None,
        tracker: ThroughputTracker::default(),
        selected_peer: None,
        peer_filter: String::new(),
        local_config: None,
        local_config_err: None,
        persisted_peers: Vec::new(),
        invite: None,
        invite_loading: false,
        invite_error: None,
        invite_gen: 0,
        init_form: InitForm::default(),
        join_form: JoinForm::default(),
        peer_form: PeerForm::default(),
        firewall_form: security::FirewallRuleForm::default(),
        toast: None,
        settings: UiSettings::default(),
        settings_path: None,
        applied: None,
        activity: ActivityLog::default(),
        show_shortcuts: false,
        tray_rx: None,
        desktop: None,
        tray_handle: None,
        uri_sock_bound: Arc::new(AtomicBool::new(false)),
        last_tray_state: None,
        window_state: WindowLifecycle::Visible,
        pending_copy_invite: false,
        merge_token_input: String::new(),
        service_status: ServiceStatus::default(),
        service_busy: false,
        privilege_prompt: None,
        update_info: None,
        update_checking: false,
        update_error: None,
        update_dismissed: false,
    };

    let (cfg_a, inv_a) = apply_init(&app.config_path, &InitForm::default()).unwrap();
    let mut status_a = sample_status(vec![]);
    status_a.network_name = cfg_a.network.name.clone();
    status_a.endpoint_id = cfg_a.secret_key().unwrap().public().to_string();
    status_a.local_ip = cfg_a.interface.ip;
    status_a.subnet = cfg_a.network.subnet;

    app.local_config = Some(cfg_a);
    app.status = Some(status_a.clone());
    app.invite = Some(InviteResult {
        live: true,
        ..inv_a
    });
    assert!(app.config_mismatch().is_none());

    // Overwrite config on disk with a new network identity while daemon still runs old identity.
    let mut overwrite = InitForm::default();
    overwrite.force = true;
    let (cfg_b, _) = apply_init(&app.config_path, &overwrite).unwrap();
    app.local_config = Some(cfg_b.clone());
    let mismatch = app.config_mismatch().expect("expected mismatch");
    assert!(mismatch.contains("endpoint_id"));

    // Once daemon restarts and reports the new identity, cached live invite is invalidated.
    let mut status_b = status_a;
    status_b.endpoint_id = cfg_b.secret_key().unwrap().public().to_string();
    status_b.local_ip = cfg_b.interface.ip;
    status_b.subnet = cfg_b.network.subnet;
    tx_ev
        .send(WorkerEvent::Status {
            sock: app.last_sock.clone(),
            status: status_b,
            at: Instant::now(),
        })
        .unwrap();
    app.drain_events(&egui::Context::default());
    assert!(app.invite.is_none());
    assert!(app.config_mismatch().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
