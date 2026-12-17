//! Multi-node tests over real iroh endpoints on loopback with in-memory TUNs.
//! No root, relays or internet required.

use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use bytes::Bytes;
use iroh::{EndpointId, SecretKey, endpoint::Side};
use p2p_vpn::{
    config::{Config, DEFAULT_SUBNET, NewConfigOpts},
    invite::InvitePayload,
    mesh::{MeshHandle, MeshNode, MeshRuntimeOpts},
    packet::{
        IP_PROTO_IGMP, MINECRAFT_LAN_MULTICAST, build_ipv4_udp, build_ipv4_udp_ports,
        parse_ipv4_addrs,
    },
    tun::{ChannelTun, ChannelTunHandle},
};
const WAIT: Duration = Duration::from_secs(20);

struct Node {
    mesh: MeshHandle,
    tun: ChannelTunHandle,
}

impl Node {
    fn id(&self) -> EndpointId {
        self.mesh.endpoint_id()
    }

    fn ip(&self) -> Ipv4Addr {
        self.mesh.local_ip()
    }

    fn connected_to(&self, other: &Node) -> bool {
        self.mesh
            .registry()
            .peer(&other.id())
            .is_some_and(|h| h.is_connected())
    }
}

fn offline(mut cfg: Config) -> Config {
    cfg.discovery.mdns = false;
    cfg.discovery.pkarr_dns = false;
    cfg.discovery.disable_relays = true;
    cfg
}

fn opts(hostname: &str) -> NewConfigOpts {
    NewConfigOpts {
        hostname: hostname.into(),
        ..Default::default()
    }
}

fn first_config(network_secret: [u8; 32], hostname: &str) -> Config {
    offline(
        Config::new_network(
            "test",
            DEFAULT_SUBNET.parse().unwrap(),
            &SecretKey::generate(),
            network_secret,
            opts(hostname),
        )
        .unwrap(),
    )
}

fn join_config(invite: &str, hostname: &str) -> Config {
    let payload = InvitePayload::decode(invite).unwrap();
    offline(Config::from_invite(&payload, &SecretKey::generate(), opts(hostname)).unwrap())
}

async fn start(cfg: Config, mut rt: MeshRuntimeOpts) -> Node {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    rt.bind_loopback = true;
    let (reader, writer, tun) = ChannelTun::new(4096);
    let mesh = MeshNode::start(cfg, None, reader, writer, rt)
        .await
        .unwrap();
    Node { mesh, tun }
}

async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Sends `count` packets `from -> to` and asserts byte-exact delivery.
async fn assert_delivery(from: &Node, to: &mut Node, size: usize, count: usize) {
    let mut sent = Vec::new();
    for i in 0..count {
        let payload: Vec<u8> = (0..size - 28).map(|j| (i * 31 + j) as u8).collect();
        let pkt = Bytes::from(build_ipv4_udp(from.ip(), to.ip(), &payload));
        from.tun.tx_in.send(pkt.clone()).await.unwrap();
        sent.push(pkt);
    }
    let mut got = Vec::new();
    while got.len() < count {
        let p = tokio::time::timeout(Duration::from_secs(5), to.tun.rx_out.recv())
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "{} -> {}: only {}/{count} packets delivered",
                    from.ip(),
                    to.ip(),
                    got.len()
                )
            })
            .unwrap();
        got.push(p);
    }
    got.sort();
    sent.sort();
    assert_eq!(got, sent, "{} -> {} payload mismatch", from.ip(), to.ip());
}

async fn expect_silence(node: &mut Node, d: Duration) {
    if let Ok(Some(p)) = tokio::time::timeout(d, node.tun.rx_out.recv()).await {
        panic!("unexpected packet delivered to {}: {p:?}", node.ip());
    }
}

async fn three_nodes() -> (Node, Node, Node) {
    let a = start(first_config(rand::random(), "alpha"), Default::default()).await;
    // Invite minted before anyone else joins: it lists only A.
    let invite = a.mesh.build_invite().unwrap();
    assert_eq!(
        InvitePayload::decode(&invite)
            .unwrap()
            .bootstrap_peers
            .len(),
        1
    );
    let b = start(join_config(&invite, "bravo"), Default::default()).await;
    let c = start(join_config(&invite, "charlie"), Default::default()).await;
    wait_until("full mesh", || {
        a.connected_to(&b)
            && a.connected_to(&c)
            && b.connected_to(&a)
            && b.connected_to(&c)
            && c.connected_to(&a)
            && c.connected_to(&b)
    })
    .await;
    (a, b, c)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_node_mesh_pex_and_packet_forwarding() {
    let (mut a, mut b, mut c) = three_nodes().await;
    assert_ne!(b.ip(), c.ip());
    for size in [64, 1200] {
        assert_delivery(&a, &mut b, size, 10).await;
        assert_delivery(&b, &mut a, size, 10).await;
        assert_delivery(&a, &mut c, size, 10).await;
        assert_delivery(&c, &mut a, size, 10).await;
        assert_delivery(&b, &mut c, size, 10).await;
        assert_delivery(&c, &mut b, size, 10).await;
    }
    // B learned C's hostname through gossip/handshake.
    let info = b.mesh.registry().peer_info(&c.id()).unwrap();
    assert_eq!(info.hostname, "charlie");
    assert_eq!(info.virtual_ip, Some(c.ip()));
    let status = a.mesh.status();
    assert_eq!(status.peers.len(), 2);
    assert!(status.peers.iter().all(|p| p.state == "connected"));
    assert!(
        status
            .peers
            .iter()
            .all(|p| p.path.as_deref().is_some_and(|s| s.starts_with("direct")))
    );
    // The local view can distinguish discovery between B and C from A's
    // direct paths to them, without synthesizing edges from peer count.
    wait_until("peer exchange between B and C", || {
        a.mesh.status().topology.exchange_links == [[0, 1]]
    })
    .await;
    // A live invite now carries the connected peers as extra bootstraps.
    let live = InvitePayload::decode(&a.mesh.build_invite().unwrap()).unwrap();
    assert_eq!(live.bootstrap_peers.len(), 3);
    for n in [a, b, c] {
        n.mesh.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejects_wrong_network_secret() {
    let mut a = start(first_config(rand::random(), "alpha"), Default::default()).await;
    let invite = InvitePayload::decode(&a.mesh.build_invite().unwrap()).unwrap();
    // D knows A's address and speaks A's ALPN, but holds a different secret.
    let mut d_cfg = first_config(rand::random(), "mallory");
    d_cfg.peers = invite
        .bootstrap_peers
        .iter()
        .map(|p| p.to_static_peer().unwrap())
        .collect();
    let rt = MeshRuntimeOpts {
        alpn_override: Some(a.mesh.alpn().to_vec()),
        ..Default::default()
    };
    let d = start(d_cfg, rt).await;
    // A direct dial reaches TLS but fails the PSK handshake.
    let err = d.mesh.connect_to(a.mesh.endpoint_addr()).await;
    assert!(err.is_err(), "handshake with wrong secret must fail");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!d.connected_to(&a));
    assert!(a.mesh.registry().peer(&d.id()).is_none());
    let pkt = build_ipv4_udp(d.ip(), a.ip(), b"hello");
    d.tun.tx_in.send(Bytes::from(pkt)).await.unwrap();
    expect_silence(&mut a, Duration::from_millis(500)).await;
    d.mesh.shutdown().await;
    a.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn drops_spoofed_source_ip() {
    let (a, b, mut c) = three_nodes().await;
    let b_to_c = b
        .mesh
        .registry()
        .peer(&c.id())
        .unwrap()
        .active_conn()
        .as_ref()
        .unwrap()
        .conn
        .clone();
    // B forges A's source address on its authenticated tunnel to C.
    let forged = build_ipv4_udp(a.ip(), c.ip(), b"forged");
    b_to_c.send_datagram(Bytes::from(forged)).unwrap();
    // B also targets an address that is not C.
    let misrouted = build_ipv4_udp(b.ip(), a.ip(), b"misrouted");
    b_to_c.send_datagram(Bytes::from(misrouted)).unwrap();
    let c_view_of_b = c.mesh.registry().peer(&b.id()).unwrap();
    wait_until("spoof drops", || {
        c_view_of_b.counters.snapshot().spoofed_drops >= 2
    })
    .await;
    expect_silence(&mut c, Duration::from_millis(300)).await;
    // Legitimate traffic on the same tunnel still flows.
    assert_delivery(&b, &mut c, 100, 3).await;
    for n in [a, b, c] {
        n.mesh.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fragments_and_reassembles_oversized_packets() {
    let rt = MeshRuntimeOpts {
        max_dgram_override: Some(512),
        ..Default::default()
    };
    let a = start(first_config(rand::random(), "alpha"), rt).await;
    let mut b = start(
        join_config(&a.mesh.build_invite().unwrap(), "bravo"),
        Default::default(),
    )
    .await;
    wait_until("connection", || a.connected_to(&b) && b.connected_to(&a)).await;
    assert_delivery(&a, &mut b, 1400, 20).await;
    let tx = a.mesh.registry().peer(&b.id()).unwrap().counters.snapshot();
    let rx = b.mesh.registry().peer(&a.id()).unwrap().counters.snapshot();
    assert!(tx.frag_tx >= 20, "frag_tx = {}", tx.frag_tx);
    assert!(rx.frag_rx >= 20, "frag_rx = {}", rx.frag_rx);
    assert_eq!(rx.rx_packets, 20);
    assert!(rx.rx_bytes >= 20 * 1400);
    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_dial_and_reconnect_recovery() {
    let secret: [u8; 32] = rand::random();
    let mut a = start(first_config(secret, "alpha"), Default::default()).await;
    let mut b_cfg = join_config(&a.mesh.build_invite().unwrap(), "bravo");
    b_cfg.peers.clear(); // B starts knowing nobody; both sides dial explicitly.
    let mut b = start(b_cfg, Default::default()).await;

    let (ra, rb) = tokio::join!(
        a.mesh.connect_to(b.mesh.endpoint_addr()),
        b.mesh.connect_to(a.mesh.endpoint_addr()),
    );
    // The losing (non-canonical) dial may be torn down mid-handshake.
    assert!(ra.is_ok() || rb.is_ok(), "both dials failed: {ra:?} {rb:?}");
    wait_until("connection", || a.connected_to(&b) && b.connected_to(&a)).await;

    let active = |n: &Node, peer: &Node| {
        n.mesh
            .registry()
            .peer(&peer.id())
            .unwrap()
            .active_conn()
            .as_ref()
            .map(|a| (a.stable_id, a.conn.side()))
    };
    // Converged on the connection initiated by the smaller id.
    let (small, big) = if a.id() < b.id() { (&a, &b) } else { (&b, &a) };
    wait_until("canonical connection", || {
        active(small, big).is_some_and(|(_, s)| s == Side::Client)
            && active(big, small).is_some_and(|(_, s)| s == Side::Server)
    })
    .await;
    let before = (active(&a, &b), active(&b, &a));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        before,
        (active(&a, &b), active(&b, &a)),
        "connection churned"
    );
    assert_delivery(&a, &mut b, 200, 5).await;

    // Kill the connection; supervisors must restore it.
    let old_id = before.0.unwrap().0;
    let conn = a
        .mesh
        .registry()
        .peer(&b.id())
        .unwrap()
        .active_conn()
        .as_ref()
        .unwrap()
        .conn
        .clone();
    conn.close(0u32.into(), b"test kill");
    wait_until("reconnect", || {
        active(&a, &b).is_some_and(|(id, _)| id != old_id)
            && a.connected_to(&b)
            && b.connected_to(&a)
    })
    .await;
    assert_delivery(&a, &mut b, 200, 5).await;
    assert_delivery(&b, &mut a, 200, 5).await;
    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn throughput_loopback_benchmark() {
    const N: usize = 5_000;
    const SIZE: usize = 1200;
    const WINDOW: u64 = 1024;
    let a = start(first_config(rand::random(), "alpha"), Default::default()).await;
    let b = start(
        join_config(&a.mesh.build_invite().unwrap(), "bravo"),
        Default::default(),
    )
    .await;
    wait_until("connection", || a.connected_to(&b) && b.connected_to(&a)).await;

    let received = Arc::new(AtomicU64::new(0));
    let Node { mesh: b_mesh, tun } = b;
    let mut rx_out = tun.rx_out;
    let counter = received.clone();
    let rx_task = tokio::spawn(async move {
        let mut last = Instant::now();
        while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(2), rx_out.recv()).await {
            counter.fetch_add(1, Ordering::Relaxed);
            last = Instant::now();
        }
        last
    });

    let payload = vec![0xabu8; SIZE - 28];
    let pkt = Bytes::from(build_ipv4_udp(a.ip(), b_mesh.local_ip(), &payload));
    let start_t = Instant::now();
    for sent in 0..N as u64 {
        // Window-based pacing; give up waiting quickly if packets were lost.
        let wait_start = Instant::now();
        while sent - received.load(Ordering::Relaxed) >= WINDOW
            && wait_start.elapsed() < Duration::from_millis(20)
        {
            tokio::time::sleep(Duration::from_micros(200)).await;
        }
        a.tun.tx_in.send(pkt.clone()).await.unwrap();
    }
    let last_rx = rx_task.await.unwrap();
    let got = received.load(Ordering::Relaxed);
    let secs = last_rx.duration_since(start_t).as_secs_f64().max(1e-6);
    let mbps = (got as f64 * SIZE as f64) / secs / 1e6;
    let kpps = got as f64 / secs / 1e3;
    println!(
        "throughput: {got}/{N} packets of {SIZE} B in {secs:.3}s = {mbps:.1} MB/s, {kpps:.1} kpps"
    );
    assert!(got as f64 >= N as f64 * 0.95, "delivered only {got}/{N}");
    a.mesh.shutdown().await;
    b_mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_discovery_forwards_minecraft_multicast_and_broadcasts() {
    let (a, mut b, mut c) = three_nodes().await;
    let subnet = a.mesh.registry().subnet();

    // 1. Minecraft Java Edition LAN announcement (224.0.2.60:4445) from A reaches B & C
    //    both as native multicast AND as a checksum-valid unicast copy to local_ip:4445.
    let mc_payload = b"[MOTD]Alice - Survival[/MOTD][AD]41234[/AD]";
    let mc_pkt = Bytes::from(build_ipv4_udp_ports(
        a.ip(),
        MINECRAFT_LAN_MULTICAST,
        52123,
        4445,
        mc_payload,
        true,
    ));
    a.tun.tx_in.send(mc_pkt.clone()).await.unwrap();

    for peer in [&mut b, &mut c] {
        let mut got = Vec::new();
        for _ in 0..2 {
            let p = tokio::time::timeout(Duration::from_secs(5), peer.tun.rx_out.recv())
                .await
                .expect("timed out waiting for Minecraft LAN beacon")
                .unwrap();
            got.push(p);
        }
        let expected_uni = Bytes::from(build_ipv4_udp_ports(
            a.ip(),
            peer.ip(),
            52123,
            4445,
            mc_payload,
            true,
        ));
        assert!(
            got.contains(&mc_pkt),
            "{}: missing native multicast packet",
            peer.ip()
        );
        assert!(
            got.contains(&expected_uni),
            "{}: missing unicast-rewritten Minecraft LAN copy",
            peer.ip()
        );
    }

    // 2. Subnet directed broadcast (e.g. 10.100.255.255) reaches B & C unchanged.
    let sub_bcast = Bytes::from(build_ipv4_udp_ports(
        a.ip(),
        subnet.broadcast(),
        34197,
        34197,
        b"factorio-lan",
        true,
    ));
    a.tun.tx_in.send(sub_bcast.clone()).await.unwrap();
    for peer in [&mut b, &mut c] {
        let p = tokio::time::timeout(Duration::from_secs(5), peer.tun.rx_out.recv())
            .await
            .expect("timed out waiting for subnet broadcast")
            .unwrap();
        assert_eq!(p, sub_bcast);
    }

    // 3. Limited broadcast (255.255.255.255, e.g. Bedrock / Terraria) arrives rewritten to local_ip.
    let lim_bcast = Bytes::from(build_ipv4_udp_ports(
        a.ip(),
        Ipv4Addr::BROADCAST,
        19132,
        19132,
        b"bedrock-ping",
        true,
    ));
    a.tun.tx_in.send(lim_bcast).await.unwrap();
    for peer in [&mut b, &mut c] {
        let p = tokio::time::timeout(Duration::from_secs(5), peer.tun.rx_out.recv())
            .await
            .expect("timed out waiting for limited broadcast")
            .unwrap();
        let expected = Bytes::from(build_ipv4_udp_ports(
            a.ip(),
            peer.ip(),
            19132,
            19132,
            b"bedrock-ping",
            true,
        ));
        assert_eq!(p, expected);
        assert_eq!(parse_ipv4_addrs(&p), Some((a.ip(), peer.ip())));
    }

    // 4. IGMP packets are never flooded across the mesh.
    let mut igmp = build_ipv4_udp(a.ip(), Ipv4Addr::new(224, 0, 0, 22), b"igmp");
    igmp[9] = IP_PROTO_IGMP;
    a.tun.tx_in.send(Bytes::from(igmp)).await.unwrap();
    expect_silence(&mut b, Duration::from_millis(250)).await;
    expect_silence(&mut c, Duration::from_millis(250)).await;

    // 5. Anti-spoofing still applies to multicast: B cannot forge A's src IP on 224.0.2.60.
    let b_to_c = b
        .mesh
        .registry()
        .peer(&c.id())
        .unwrap()
        .active_conn()
        .as_ref()
        .unwrap()
        .conn
        .clone();
    b_to_c.send_datagram(mc_pkt).unwrap();
    let c_view_of_b = c.mesh.registry().peer(&b.id()).unwrap();
    wait_until("multicast spoof drop", || {
        c_view_of_b.counters.snapshot().spoofed_drops >= 1
    })
    .await;
    expect_silence(&mut c, Duration::from_millis(250)).await;

    for n in [a, b, c] {
        n.mesh.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bulk_tcp_lanes_deliver_in_order_both_directions() {
    let a = start(first_config(rand::random(), "alpha"), Default::default()).await;
    let invite = a.mesh.build_invite().unwrap();
    let b = start(join_config(&invite, "bravo"), Default::default()).await;
    wait_until("bulk lanes active both sides", || {
        let a_ok = a
            .mesh
            .registry()
            .peer(&b.id())
            .and_then(|h| h.active_conn().as_ref().map(|ac| ac.bulk_pool().is_some()))
            == Some(true);
        let b_ok = b
            .mesh
            .registry()
            .peer(&a.id())
            .and_then(|h| h.active_conn().as_ref().map(|ac| ac.bulk_pool().is_some()))
            == Some(true);
        a_ok && b_ok
    })
    .await;

    async fn check_dir(sender: &Node, receiver: &mut Node) {
        let count = 256usize;
        let mut sent = Vec::with_capacity(count);
        for i in 0..count {
            let mut pkt = vec![0u8; 40 + 1200];
            pkt[0] = 0x45;
            pkt[2..4].copy_from_slice(&((40 + 1200) as u16).to_be_bytes());
            pkt[8] = 64;
            pkt[9] = p2p_vpn::packet::IP_PROTO_TCP;
            pkt[12..16].copy_from_slice(&sender.ip().octets());
            pkt[16..20].copy_from_slice(&receiver.ip().octets());
            pkt[24..28].copy_from_slice(&(i as u32).to_be_bytes());
            pkt[32] = 5 << 4;
            pkt[40..44].copy_from_slice(&(i as u32).to_be_bytes());
            let b_pkt = Bytes::from(pkt);
            sender.tun.tx_in.send(b_pkt.clone()).await.unwrap();
            sent.push(b_pkt);
        }
        let mut got = Vec::with_capacity(count);
        while got.len() < count {
            let p = tokio::time::timeout(Duration::from_secs(5), receiver.tun.rx_out.recv())
                .await
                .expect("timed out waiting for bulk TCP packet")
                .unwrap();
            got.push(p);
        }
        // Must arrive in EXACT sequence order despite multi-lane striping.
        assert_eq!(got, sent);
    }

    let (mut a, mut b) = (a, b);
    check_dir(&a, &mut b).await;
    check_dir(&b, &mut a).await;
    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_approval_holds_unapproved_peer_until_accepted_then_blocks_on_deny() {
    let mut a_cfg = first_config(rand::random(), "gatekeeper");
    a_cfg.security.require_approval = true;
    let mut a = start(a_cfg, Default::default()).await;
    let invite = a.mesh.build_invite().unwrap();
    let b = start(join_config(&invite, "visitor"), Default::default()).await;

    // B authenticates with the network secret, so A queues a pending request without connecting.
    wait_until("visitor appears in pending_peers", || {
        a.mesh
            .status()
            .security
            .pending_peers
            .iter()
            .any(|p| p.endpoint_id == b.id().to_string() && p.hostname == "visitor" && p.ip == b.ip())
    })
    .await;
    assert!(!a.connected_to(&b));
    assert!(!b.connected_to(&a));

    // User accepts B -> connection immediately establishes and packets flow.
    a.mesh.approve_peer(b.id()).unwrap();
    wait_until("a and b connected after approval", || {
        a.connected_to(&b) && b.connected_to(&a)
    })
    .await;
    assert!(a.mesh.status().security.pending_peers.is_empty());

    let pkt = Bytes::from(build_ipv4_udp(b.ip(), a.ip(), b"hello-approved"));
    b.tun.tx_in.send(pkt.clone()).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), a.tun.rx_out.recv())
        .await
        .expect("packet after approval")
        .unwrap();
    assert_eq!(got, pkt);

    // User denies/blocks B -> B is disconnected immediately and cannot re-enter pending queue.
    a.mesh.deny_peer(b.id()).unwrap();
    wait_until("a disconnects denied peer", || !a.connected_to(&b)).await;
    assert!(
        a.mesh
            .status()
            .security
            .denied_peers
            .contains(&b.id().to_string())
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!a.connected_to(&b));
    assert!(a.mesh.status().security.pending_peers.is_empty());

    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_firewall_filters_ports_statefully_and_reloads_live() {
    use p2p_vpn::firewall::{FirewallAction, FirewallConfig, FirewallProto, FirewallRule};

    let mut a = start(first_config(rand::random(), "server"), Default::default()).await;
    let invite = a.mesh.build_invite().unwrap();
    let mut b = start(join_config(&invite, "client"), Default::default()).await;
    wait_until("a and b connected", || a.connected_to(&b) && b.connected_to(&a)).await;

    // Enable inbound firewall live: default deny, allow UDP 25565 and TCP 22 only.
    a.mesh
        .set_firewall(FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Deny,
            allow_icmp: false,
            rules: vec![
                FirewallRule {
                    action: FirewallAction::Allow,
                    proto: FirewallProto::Udp,
                    port_start: 25565,
                    port_end: 25565,
                    peer: None,
                    comment: "Minecraft".into(),
                },
                FirewallRule {
                    action: FirewallAction::Allow,
                    proto: FirewallProto::Tcp,
                    port_start: 22,
                    port_end: 22,
                    peer: None,
                    comment: "SSH".into(),
                },
            ],
        })
        .unwrap();

    // 1. Blocked UDP port 8080 is dropped and increments firewall_drops.
    let blocked_udp = Bytes::from(build_ipv4_udp_ports(b.ip(), a.ip(), 40000, 8080, b"nope", true));
    b.tun.tx_in.send(blocked_udp).await.unwrap();
    let a_view_b = a.mesh.registry().peer(&b.id()).unwrap();
    wait_until("firewall_drops increments for blocked udp", || {
        a_view_b.counters.snapshot().firewall_drops >= 1
    })
    .await;
    expect_silence(&mut a, Duration::from_millis(200)).await;

    // 2. Allowed UDP port 25565 passes through.
    let allowed_udp = Bytes::from(build_ipv4_udp_ports(b.ip(), a.ip(), 40001, 25565, b"mc-ping", true));
    b.tun.tx_in.send(allowed_udp.clone()).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), a.tun.rx_out.recv())
        .await
        .expect("allowed UDP 25565")
        .unwrap();
    assert_eq!(got, allowed_udp);

    // 3. Stateful conntrack: A sends outbound UDP 50000 -> B:9999; B's reply 9999 -> A:50000 is allowed!
    let out_req = Bytes::from(build_ipv4_udp_ports(a.ip(), b.ip(), 50000, 9999, b"query", true));
    a.tun.tx_in.send(out_req.clone()).await.unwrap();
    let got_req = tokio::time::timeout(Duration::from_secs(5), b.tun.rx_out.recv())
        .await
        .expect("outbound request arrives at B")
        .unwrap();
    assert_eq!(got_req, out_req);

    let reply = Bytes::from(build_ipv4_udp_ports(b.ip(), a.ip(), 9999, 50000, b"reply", true));
    b.tun.tx_in.send(reply.clone()).await.unwrap();
    let got_reply = tokio::time::timeout(Duration::from_secs(5), a.tun.rx_out.recv())
        .await
        .expect("stateful UDP reply arrives at A")
        .unwrap();
    assert_eq!(got_reply, reply);

    // 4. Live reload: allow UDP 8080 -> traffic now passes without reconnect.
    let mut fw = a.mesh.firewall().config();
    fw.rules.push(FirewallRule {
        action: FirewallAction::Allow,
        proto: FirewallProto::Udp,
        port_start: 8080,
        port_end: 8080,
        peer: None,
        comment: "web".into(),
    });
    a.mesh.set_firewall(fw).unwrap();
    let now_allowed = Bytes::from(build_ipv4_udp_ports(b.ip(), a.ip(), 40002, 8080, b"ok-now", true));
    b.tun.tx_in.send(now_allowed.clone()).await.unwrap();
    let got2 = tokio::time::timeout(Duration::from_secs(5), a.tun.rx_out.recv())
        .await
        .expect("live-reloaded UDP 8080")
        .unwrap();
    assert_eq!(got2, now_allowed);

    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

// ---------------------------------------------------------------------------
// Topology: hub/spoke, lazy connect, hub federation
// ---------------------------------------------------------------------------

fn hub_config(subnet: &str, hostname: &str, forward_between_spokes: bool) -> Config {
    use p2p_vpn::config::TopologyRole;
    let mut cfg = offline(
        Config::new_network(
            hostname,
            subnet.parse().unwrap(),
            &SecretKey::generate(),
            rand::random(),
            opts(hostname),
        )
        .unwrap(),
    );
    cfg.topology.role = TopologyRole::Hub;
    cfg.topology.forward_between_spokes = forward_between_spokes;
    cfg.topology.drain_idle_secs = 2;
    cfg.topology.drain_max_secs = 30;
    cfg
}

/// Starts a hub plus two spokes joined from its hub-mode invite; waits for both spokes to connect.
async fn hub_and_spokes(subnet: &str, forward: bool) -> (Node, Node, Node) {
    use p2p_vpn::config::TopologyRole;
    let hub = start(hub_config(subnet, "hub", forward), Default::default()).await;
    let invite = hub.mesh.build_invite().unwrap();
    let payload = InvitePayload::decode(&invite).unwrap();
    assert!(payload.hub_mode);
    assert_eq!(payload.bootstrap_peers.len(), 1);
    let a_cfg = join_config(&invite, "spoke-a");
    let b_cfg = join_config(&invite, "spoke-b");
    for cfg in [&a_cfg, &b_cfg] {
        assert_eq!(cfg.topology.role, TopologyRole::Spoke);
        assert_eq!(cfg.topology.hubs, vec![hub.id().to_string()]);
    }
    let a = start(a_cfg, Default::default()).await;
    let b = start(b_cfg, Default::default()).await;
    wait_until("spokes connected to hub", || {
        a.connected_to(&hub) && b.connected_to(&hub) && hub.connected_to(&a) && hub.connected_to(&b)
    })
    .await;
    (hub, a, b)
}

fn assert_only_peer(node: &Node, only: &Node) {
    let peers = node.mesh.status().peers;
    assert_eq!(peers.len(), 1, "{} sees peers {peers:?}", node.ip());
    assert_eq!(peers[0].endpoint_id, only.id().to_string());
}

/// Sends a UDP packet `from:sport -> to:dport` and asserts byte-exact delivery within 5s.
async fn udp_roundtrip(from: &Node, to: &mut Node, sport: u16, dport: u16, tag: &[u8]) {
    let pkt = Bytes::from(build_ipv4_udp_ports(from.ip(), to.ip(), sport, dport, tag, true));
    from.tun.tx_in.send(pkt.clone()).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), to.tun.rx_out.recv())
        .await
        .unwrap_or_else(|_| panic!("{}:{sport} -> {}:{dport} not delivered", from.ip(), to.ip()))
        .unwrap();
    assert_eq!(got, pkt);
}

/// Minimal IPv4/TCP packet (20-byte header, no options, no payload) with the given flags.
fn build_ipv4_tcp_flags(src: Ipv4Addr, dst: Ipv4Addr, sport: u16, dport: u16, flags: u8) -> Vec<u8> {
    let mut p = vec![0x45, 0, 0, 40, 0, 0, 0x40, 0, 64, 6, 0, 0];
    p.extend_from_slice(&src.octets());
    p.extend_from_slice(&dst.octets());
    let mut sum: u32 = p[..20]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|w| u16::from_be_bytes(*w) as u32)
        .sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    p[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
    p.extend_from_slice(&sport.to_be_bytes());
    p.extend_from_slice(&dport.to_be_bytes());
    p.extend_from_slice(&1u32.to_be_bytes()); // seq
    p.extend_from_slice(&0u32.to_be_bytes()); // ack
    p.extend_from_slice(&[0x50, flags]); // data offset 5, flags
    p.extend_from_slice(&65535u16.to_be_bytes()); // window
    p.extend_from_slice(&[0, 0, 0, 0]); // checksum, urgent
    p
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_spoke_hides_real_ips_and_isolates_spokes() {
    let (mut hub, mut a, mut b) = hub_and_spokes("10.111.0.0/20", false).await;

    assert_delivery(&a, &mut hub, 200, 3).await;
    assert_delivery(&hub, &mut a, 200, 3).await;
    assert_delivery(&b, &mut hub, 200, 3).await;
    assert_delivery(&hub, &mut b, 200, 3).await;

    assert_only_peer(&a, &hub);
    assert_only_peer(&b, &hub);

    // Spoke-to-spoke forwarding disabled: neither B nor the hub's TUN sees it.
    let pkt = Bytes::from(build_ipv4_udp_ports(a.ip(), b.ip(), 40000, 9000, b"isolated", true));
    a.tun.tx_in.send(pkt).await.unwrap();
    expect_silence(&mut b, Duration::from_millis(200)).await;
    expect_silence(&mut hub, Duration::from_millis(50)).await;
    assert!(!a.connected_to(&b) && !b.connected_to(&a));

    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
    hub.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_spoke_forwarding_routes_without_leaking_real_ips() {
    let (hub, mut a, mut b) = hub_and_spokes("10.112.0.0/20", true).await;
    wait_until("spokes learn each other's routes via hub", || {
        a.mesh.registry().routes().load().lookup(b.ip()).is_some()
            && b.mesh.registry().routes().load().lookup(a.ip()).is_some()
    })
    .await;

    assert_delivery(&a, &mut b, 300, 5).await;
    assert_delivery(&b, &mut a, 300, 5).await;

    assert_only_peer(&a, &hub);
    assert_only_peer(&b, &hub);
    assert!(!a.connected_to(&b) && !b.connected_to(&a));

    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
    hub.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lazy_connect_dials_on_demand_and_disconnects_when_idle() {
    let mut b_cfg = first_config(rand::random(), "lazy-b");
    b_cfg.topology.lazy_connect = true;
    b_cfg.topology.idle_disconnect_secs = 2;
    let mut b = start(b_cfg, Default::default()).await;
    let invite = b.mesh.build_invite().unwrap();
    let mut a_cfg = join_config(&invite, "lazy-a");
    a_cfg.topology.lazy_connect = true;
    a_cfg.topology.idle_disconnect_secs = 2;
    let mut a = start(a_cfg, Default::default()).await;

    tokio::time::sleep(Duration::from_millis(750)).await;
    assert!(!a.connected_to(&b), "lazy node dialed eagerly");
    assert!(!b.connected_to(&a));

    for round in 0..2 {
        // The first packet only wakes the dialer and may be dropped: retry until one lands.
        let deadline = Instant::now() + Duration::from_secs(5);
        let pkt = Bytes::from(build_ipv4_udp_ports(a.ip(), b.ip(), 50000, 9000, b"wake", true));
        loop {
            a.tun.tx_in.send(pkt.clone()).await.unwrap();
            match tokio::time::timeout(Duration::from_millis(200), b.tun.rx_out.recv()).await {
                Ok(Some(got)) => {
                    assert_eq!(got, pkt);
                    break;
                }
                _ => assert!(Instant::now() < deadline, "round {round}: on-demand dial never delivered"),
            }
        }
        assert!(a.connected_to(&b));
        // Drain any duplicates of the wake packet still in flight.
        while tokio::time::timeout(Duration::from_millis(100), b.tun.rx_out.recv())
            .await
            .is_ok()
        {}
        assert_delivery(&a, &mut b, 200, 3).await;
        assert_delivery(&b, &mut a, 200, 3).await;

        let deadline = Instant::now() + Duration::from_secs(8);
        while a.connected_to(&b) {
            assert!(Instant::now() < deadline, "round {round}: idle connection never closed");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    a.mesh.shutdown().await;
    b.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_federation_merge_and_graceful_drain_unmerge() {
    use p2p_vpn::federation::PipeState;

    let hub1 = start(hub_config("10.121.0.0/20", "hub1", false), Default::default()).await;
    let inv1 = hub1.mesh.build_invite().unwrap();
    let mut a1 = start(join_config(&inv1, "a1"), Default::default()).await;
    let hub2 = start(hub_config("10.122.0.0/20", "hub2", false), Default::default()).await;
    let inv2 = hub2.mesh.build_invite().unwrap();
    let mut b1 = start(join_config(&inv2, "b1"), Default::default()).await;
    wait_until("spokes connected to their hubs", || {
        a1.connected_to(&hub1) && b1.connected_to(&hub2)
    })
    .await;

    let tok1 = hub1.mesh.hub_token().unwrap();
    hub2.mesh.merge_hub(&tok1).unwrap();
    wait_until("hub1 sees pending merge", || {
        hub1.mesh.status().federation.pending_merges.len() == 1
    })
    .await;
    assert!(hub1.mesh.status().federation.pipes.is_empty());

    hub1.mesh.accept_merge(hub2.id()).unwrap();
    let net1: ipnet::Ipv4Net = "10.121.0.0/20".parse().unwrap();
    let net2: ipnet::Ipv4Net = "10.122.0.0/20".parse().unwrap();
    let pipe_state = |h: &Node| {
        let p = h.mesh.status().federation.pipes;
        (p.len() == 1).then(|| p[0].state)
    };
    wait_until("pipes merged and remote subnets advertised", || {
        pipe_state(&hub1) == Some(PipeState::Merged)
            && pipe_state(&hub2) == Some(PipeState::Merged)
            && a1.mesh.status().topology.remote_subnets == vec![net2]
            && b1.mesh.status().topology.remote_subnets == vec![net1]
    })
    .await;

    udp_roundtrip(&a1, &mut b1, 50000, 9000, b"flow1-req").await;
    udp_roundtrip(&b1, &mut a1, 9000, 50000, b"flow1-rep").await;
    assert_only_peer(&a1, &hub1);
    assert_only_peer(&b1, &hub2);

    hub1.mesh.unmerge_hub(hub2.id(), false).unwrap();
    wait_until("both pipes draining", || {
        pipe_state(&hub1) == Some(PipeState::Draining)
            && pipe_state(&hub2) == Some(PipeState::Draining)
    })
    .await;

    // Existing flow keeps working in both directions while draining.
    let keep_until = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < keep_until {
        udp_roundtrip(&a1, &mut b1, 50000, 9000, b"keepalive-req").await;
        udp_roundtrip(&b1, &mut a1, 9000, 50000, b"keepalive-rep").await;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // New flows are refused.
    let new_udp = build_ipv4_udp_ports(a1.ip(), b1.ip(), 50001, 9001, b"new-flow", true);
    let syn = build_ipv4_tcp_flags(a1.ip(), b1.ip(), 50002, 80, 0x02);
    a1.tun.tx_in.send(Bytes::from(new_udp)).await.unwrap();
    a1.tun.tx_in.send(Bytes::from(syn)).await.unwrap();
    expect_silence(&mut b1, Duration::from_millis(250)).await;
    wait_until("hub1 counts drain drops", || {
        hub1.mesh
            .status()
            .federation
            .pipes
            .first()
            .is_some_and(|p| p.drain_dropped >= 2)
    })
    .await;

    // Flow goes idle -> pipe closes and spokes withdraw the remote routes.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let done = hub1.mesh.status().federation.pipes.is_empty()
            && hub2.mesh.status().federation.pipes.is_empty()
            && a1.mesh.status().topology.remote_subnets.is_empty()
            && b1.mesh.status().topology.remote_subnets.is_empty();
        if done {
            break;
        }
        assert!(Instant::now() < deadline, "drained pipe never closed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    a1.mesh.shutdown().await;
    b1.mesh.shutdown().await;
    hub1.mesh.shutdown().await;
    hub2.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_federation_rejects_overlapping_subnets_and_force_unmerge() {
    let mut hub1 = start(hub_config("10.130.0.0/20", "hub1", false), Default::default()).await;
    let hub2 = start(hub_config("10.130.0.0/20", "hub2", false), Default::default()).await;
    let tok1 = hub1.mesh.hub_token().unwrap();
    assert!(hub2.mesh.merge_hub(&tok1).is_err(), "overlapping subnets must be rejected");

    let mut hub3 = start(hub_config("10.131.0.0/20", "hub3", false), Default::default()).await;
    hub3.mesh.merge_hub(&tok1).unwrap();
    wait_until("hub1 sees hub3 pending", || {
        hub1.mesh
            .status()
            .federation
            .pending_merges
            .iter()
            .any(|p| p.endpoint_id == hub3.id().to_string())
    })
    .await;
    hub1.mesh.accept_merge(hub3.id()).unwrap();
    wait_until("hub1 and hub3 merged", || {
        hub1.mesh.status().federation.pipes.len() == 1
            && hub3.mesh.status().federation.pipes.len() == 1
    })
    .await;

    // Establish an active flow so a graceful unmerge would have to drain.
    udp_roundtrip(&hub1, &mut hub3, 50000, 9000, b"h1-h3").await;
    udp_roundtrip(&hub3, &mut hub1, 9000, 50000, b"h3-h1").await;

    hub1.mesh.unmerge_hub(hub3.id(), true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !(hub1.mesh.status().federation.pipes.is_empty()
        && hub3.mesh.status().federation.pipes.is_empty())
    {
        assert!(Instant::now() < deadline, "force unmerge did not close pipes immediately");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    hub1.mesh.shutdown().await;
    hub2.mesh.shutdown().await;
    hub3.mesh.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lazy_spoke_stays_idle_when_hub_is_eager() {
    // Eager hub (lazy_connect = false) + lazy spoke (idle_disconnect_secs = 2):
    // once the spoke closes for idleness, the hub must park instead of redialing.
    let mut hub = start(hub_config("10.132.0.0/20", "eager-hub", false), Default::default()).await;
    let invite = hub.mesh.build_invite().unwrap();
    let mut spoke_cfg = join_config(&invite, "lazy-spoke");
    spoke_cfg.topology.lazy_connect = true;
    spoke_cfg.topology.idle_disconnect_secs = 2;
    let mut spoke = start(spoke_cfg, Default::default()).await;

    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!spoke.connected_to(&hub), "lazy spoke must not dial eagerly on join");

    // Wake spoke -> hub on demand.
    let wake = Bytes::from(build_ipv4_udp_ports(spoke.ip(), hub.ip(), 45000, 9000, b"hi", true));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        spoke.tun.tx_in.send(wake.clone()).await.unwrap();
        if let Ok(Some(pkt)) =
            tokio::time::timeout(Duration::from_millis(200), hub.tun.rx_out.recv()).await
        {
            assert_eq!(pkt, wake);
            break;
        }
        assert!(Instant::now() < deadline, "lazy spoke failed to wake eager hub");
    }
    while hub.tun.rx_out.try_recv().is_ok() {}
    assert!(spoke.connected_to(&hub) && hub.connected_to(&spoke));

    // Go idle: spoke closes with code 6 and hub MUST NOT redial.
    wait_until("lazy spoke disconnects after idle", || !spoke.connected_to(&hub)).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        !spoke.connected_to(&hub) && !hub.connected_to(&spoke),
        "eager hub redialed an idle-parked lazy spoke"
    );

    // Hub sending outbound traffic to spoke MUST unpark and dial on demand!
    let hub_wake = Bytes::from(build_ipv4_udp_ports(hub.ip(), spoke.ip(), 9000, 45001, b"wake", true));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        hub.tun.tx_in.send(hub_wake.clone()).await.unwrap();
        if let Ok(Some(pkt)) =
            tokio::time::timeout(Duration::from_millis(200), spoke.tun.rx_out.recv()).await
        {
            assert_eq!(pkt, hub_wake);
            break;
        }
        assert!(Instant::now() < deadline, "eager hub failed to wake idle-parked spoke");
    }
    assert!(spoke.connected_to(&hub) && hub.connected_to(&spoke));

    spoke.mesh.shutdown().await;
    hub.mesh.shutdown().await;
}
