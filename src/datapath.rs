//! Batched packet forwarding between the TUN device, QUIC datagrams, and
//! parallel ordered bulk QUIC stream lanes.
//!
//! - TUN reader: one route-snapshot load per batch; TCP traffic (including raw
//!   Linux `IFF_VNET_HDR` GSO super-packets) is striped across parallel bulk
//!   QUIC stream lanes with monotonic sequence numbers, while UDP/ICMP/group
//!   and fallback traffic uses `send_many_datagrams`.
//! - Peer RX: datagrams (`read_many_datagrams`) + per-lane bulk stream readers,
//!   both enforcing strict source/destination anti-spoofing. Hubs relay spoke
//!   datagrams to other spokes and federation pipes; spokes accept packets
//!   their hub relays from routed sources.
//! - Pipe RX: Hub-to-Hub federation datagrams, accepted only from the remote
//!   hub's subnet into the local subnet (one hop, never transitive).
//! - TUN writer: single owner of the device's write half, reordering bulk
//!   frames per peer session and delivering `Vnet` frames directly without
//!   software GSO/GRO splitting or reassembly.

use std::{
    net::Ipv4Addr,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

use bytes::{Buf, Bytes, BytesMut};
use ipnet::Ipv4Net;
use iroh::endpoint::{Connection, RecvStream, SendDatagramError, SendStream, VarInt};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::{
    config::TopologyRole,
    federation::{FederationTable, PipeHandle},
    firewall::{FirewallHandle, RxFlowCache, TxFlowCache},
    packet::{
        FRAG_MAGIC, IP_PROTO_IGMP, IP_PROTO_TCP, IP_PROTO_UDP, ReassemblyTable, VNET_HDR_LEN,
        fragment_packet, ipv4_proto, is_mesh_group_dst, is_raw_ipv4, is_routable_multicast,
        parse_ipv4_addrs, parse_vnet_ipv4_addrs, rewrite_ipv4_dst, split_vnet_to_ip,
        validate_vnet_ipv4,
    },
    routing::{PeerCounters, PeerHandle, PeerRegistry, RouteTarget},
    tun::{TunFrame, TunReader, TunWriter},
};
pub const BATCH_SIZE: usize = 64;
pub const SLAB_CAPACITY: usize = 2 * 1024 * 1024;
pub const TUN_WRITER_CHANNEL_CAP: usize = 2048;
pub const BULK_LANE_CHANNEL_CAP: usize = 12;
pub const MAX_BULK_FRAME_LEN: usize = VNET_HDR_LEN + 65535 + 16;

const BULK_FLAG_VNET: u32 = 0x8000_0000;
const BULK_LEN_MASK: u32 = 0x00FF_FFFF;
const BULK_HDR_LEN: usize = 12;
const BULK_WRITE_COALESCE_BYTES: usize = 128 * 1024;
const BULK_RX_SLAB_BYTES: usize = BULK_HDR_LEN + MAX_BULK_FRAME_LEN;
const BULK_TX_WAIT_TIMEOUT: Duration = Duration::from_millis(2);
const REORDER_WINDOW: usize = 4096;
const REORDER_MASK: usize = REORDER_WINDOW - 1;
const REORDER_GAP_TICK: Duration = Duration::from_millis(50);

/// A single datagram fits inline without making the channel slots larger
/// than a sequenced bulk frame. Bursts use one contiguous allocation.
pub type PacketBatch = SmallVec<[TunFrame; 1]>;

/// Batch of sequenced bulk frames parsed from one `read_many_chunks` call.
pub type BulkBatch = Vec<(u64, TunFrame)>;

/// Messages delivered from peer RX tasks to the single TUN writer task.
#[derive(Debug)]
pub enum TunMsg {
    /// Unordered datagram batch (written immediately).
    Direct(PacketBatch),
    /// Single sequenced bulk-lane frame (zero heap alloc for 1-frame bursts).
    Bulk {
        peer_session: usize,
        seq: u64,
        frame: TunFrame,
    },
    /// Batch of sequenced bulk-lane frames from one stream read.
    BulkBatch {
        peer_session: usize,
        frames: BulkBatch,
    },
    /// Firewall-dropped sequenced bulk frame (advances reorder window without stalling).
    BulkDrop { peer_session: usize, seq: u64 },
    /// Primary session closed; flush and drop its reorder state.
    BulkClosed { peer_session: usize },
}

/// Errors after which the TUN device is unusable (as opposed to per-packet).
fn is_fatal_tun_error(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    if matches!(e.kind(), BrokenPipe | NotConnected | UnexpectedEof) {
        return true;
    }
    match e.raw_os_error() {
        // Linux: EBADF (9), ENODEV (19), EBADFD (77).
        Some(9 | 19 | 77) if cfg!(target_os = "linux") => true,
        // macOS and *BSD: ENXIO (6), EBADF (9), ENODEV (19).
        Some(6 | 9 | 19)
            if cfg!(any(
                target_os = "macos",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly",
            )) =>
        {
            true
        }
        // Windows: ERROR_INVALID_HANDLE (6), ERROR_GEN_FAILURE (31), ERROR_DEVICE_NOT_CONNECTED (1167).
        Some(6 | 31 | 1167) if cfg!(target_os = "windows") => true,
        _ => false,
    }
}

/// Fallback when the connection does not report a max datagram size.
const DEFAULT_MAX_DATAGRAM: usize = 1200;
const WARN_INTERVAL: Duration = Duration::from_secs(10);
/// Token-bucket budget for outbound LAN broadcast/multicast fan-out (packets).
const GROUP_BURST: f64 = 64.0;
const GROUP_RATE_PER_SEC: f64 = 64.0;

struct GroupLimiter {
    tokens: f64,
    last: Instant,
}

impl GroupLimiter {
    fn new() -> Self {
        Self {
            tokens: GROUP_BURST,
            last: Instant::now(),
        }
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * GROUP_RATE_PER_SEC).min(GROUP_BURST);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Reads frames from the OS and forwards them to the owning peer (via parallel
/// bulk lanes for TCP or QUIC datagrams for UDP/ICMP/fallback), to a hub that
/// relays them (datagrams only), or into a Hub-to-Hub federation pipe.
pub async fn run_tun_reader<R: TunReader>(
    mut reader: R,
    registry: Arc<PeerRegistry>,
    federation: Arc<FederationTable>,
    firewall: Arc<FirewallHandle>,
    max_dgram_override: Option<usize>,
    lan_discovery: bool,
    cancel: CancellationToken,
) {
    let local_ip = registry.local_ip();
    let subnet = registry.subnet();
    let mut batch: Vec<TunFrame> = Vec::with_capacity(BATCH_SIZE * 2);
    let mut slab = BytesMut::with_capacity(SLAB_CAPACITY);
    let mut send_buf: Vec<Bytes> = Vec::with_capacity(BATCH_SIZE * 2);
    let mut scratch: Vec<Bytes> = Vec::with_capacity(BATCH_SIZE * 2);
    let mut group_pkts: Vec<Bytes> = Vec::with_capacity(8);
    let mut group_limiter = GroupLimiter::new();
    let mut tx_flow_cache = TxFlowCache::default();
    let tx = TxCtx {
        registry: &registry,
        max_dgram_override,
    };
    let mut last_warn: Option<Instant> = None;
    let mut consecutive_errors = 0u32;
    loop {
        batch.clear();
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = reader.recv_batch(&mut batch, &mut slab) => r,
        };
        if let Err(e) = res {
            if is_fatal_tun_error(&e) {
                warn!("TUN device gone, stopping reader: {e}");
                break;
            }
            if last_warn.is_none_or(|t: Instant| t.elapsed() > WARN_INTERVAL) {
                warn!("TUN read failed (continuing): {e}");
                last_warn = Some(Instant::now());
            }
            consecutive_errors += 1;
            if consecutive_errors > 16 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            continue;
        }
        consecutive_errors = 0;
        let snapshot = registry.routes().load();
        let fed_snap = federation.snapshot();
        let fw_enabled = firewall.is_enabled();
        let mut current: Option<&Arc<PeerHandle>> = None;
        // Idle clock: touch each peer once per run of packets, not per packet.
        let mut touched = 0usize;
        let mut bulk_peer: Option<&Arc<PeerHandle>> = None;
        let mut bulk_pool: Option<Arc<crate::routing::BulkTxPool>> = None;
        let mut bulk_pkts: u64 = 0;
        let mut bulk_bytes: u64 = 0;
        let flush_bulk_counters =
            |bp: &mut Option<&Arc<PeerHandle>>, pkts: &mut u64, bytes: &mut u64| {
                if *pkts > 0
                    && let Some(p) = *bp
                {
                    PeerCounters::add(&p.counters.tx_packets, *pkts);
                    PeerCounters::add(&p.counters.tx_bytes, *bytes);
                    *pkts = 0;
                    *bytes = 0;
                }
            };

        for frame in batch.drain(..) {
            let addrs = match &frame {
                TunFrame::Ip(b) => parse_ipv4_addrs(b),
                TunFrame::Vnet(b) => parse_vnet_ipv4_addrs(b),
            };
            let Some((src, dst)) = addrs else {
                continue;
            };
            if src != local_ip || dst == local_ip {
                continue;
            }
            let proto = ipv4_proto(frame.ip_slice());
            if is_mesh_group_dst(dst, subnet) {
                if !lan_discovery || proto == Some(IP_PROTO_IGMP) {
                    continue;
                }
                if !group_limiter.allow() {
                    continue;
                }
                if let Some(cur) = current.take() {
                    tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
                }
                group_pkts.clear();
                match frame {
                    TunFrame::Ip(b) => group_pkts.push(b),
                    TunFrame::Vnet(b) => split_vnet_to_ip(&b, &mut group_pkts),
                }
                for pkt in &group_pkts {
                    tx.fanout_group_packet(snapshot.all_peers(), pkt, &mut send_buf, &mut scratch);
                }
                continue;
            }
            let peer = match snapshot.lookup_target(dst) {
                Some(RouteTarget::Direct(peer)) => {
                    touch_once(peer, &mut touched);
                    peer
                }
                Some(RouteTarget::ViaHub(hub)) => {
                    // Relayed packets always travel as datagrams: a hub's bulk
                    // lanes only accept traffic addressed to the hub itself.
                    touch_once(hub, &mut touched);
                    if fw_enabled {
                        hub.conntrack.record_outbound(
                            Arc::as_ptr(hub) as usize,
                            frame.ip_slice(),
                            &mut tx_flow_cache,
                        );
                    }
                    if let Some(cur) = current
                        && !Arc::ptr_eq(cur, hub)
                    {
                        tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
                    }
                    current = Some(hub);
                    push_for_datagram(frame, &mut send_buf);
                    continue;
                }
                None => {
                    if let Some(pipe) = fed_snap.lookup(dst) {
                        if let Some(cur) = current.take() {
                            tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
                        }
                        group_pkts.clear();
                        push_for_datagram(frame, &mut group_pkts);
                        for pkt in &group_pkts {
                            if pipe.admit_packet(pkt) {
                                if fw_enabled {
                                    pipe.inbound_conntrack.record_outbound(
                                        Arc::as_ptr(pipe) as usize,
                                        pkt,
                                        &mut tx_flow_cache,
                                    );
                                }
                                pipe.send_packet(pkt, max_dgram_override);
                            }
                        }
                    }
                    continue;
                }
            };
            if fw_enabled {
                peer.conntrack.record_outbound(
                    Arc::as_ptr(peer) as usize,
                    frame.ip_slice(),
                    &mut tx_flow_cache,
                );
            }
            // Fast path: TCP frames over negotiated parallel bulk stream lanes.
            if proto == Some(IP_PROTO_TCP) {
                if bulk_peer.is_none_or(|bp| !Arc::ptr_eq(bp, peer)) {
                    flush_bulk_counters(&mut bulk_peer, &mut bulk_pkts, &mut bulk_bytes);
                    bulk_peer = Some(peer);
                    bulk_pool = peer
                        .active_conn()
                        .as_ref()
                        .and_then(|a| a.bulk_pool().as_ref().map(Arc::clone));
                }
                if let Some(pool) = bulk_pool.as_ref()
                    && pool.is_usable()
                {
                    let can_send_direct = matches!(frame, TunFrame::Ip(_)) || pool.vnet_hdr;
                    if can_send_direct {
                        let ip_len = frame.ip_len() as u64;
                        match pool.enqueue_wait(frame, BULK_TX_WAIT_TIMEOUT).await {
                            Ok(()) => {
                                bulk_pkts += 1;
                                bulk_bytes += ip_len;
                                continue;
                            }
                            Err((_, false)) => {
                                PeerCounters::add(&peer.counters.tx_dropped, 1);
                                continue;
                            }
                            Err((returned, true)) => {
                                bulk_pool = None;
                                if let Some(cur) = current
                                    && !Arc::ptr_eq(cur, peer)
                                {
                                    tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
                                }
                                current = Some(peer);
                                push_for_datagram(returned, &mut send_buf);
                                continue;
                            }
                        }
                    } else if let TunFrame::Vnet(raw) = frame {
                        group_pkts.clear();
                        split_vnet_to_ip(&raw, &mut group_pkts);
                        let mut fell_back = false;
                        for pkt in group_pkts.drain(..) {
                            if fell_back {
                                send_buf.push(pkt);
                                continue;
                            }
                            let ip_len = pkt.len() as u64;
                            match pool
                                .enqueue_wait(TunFrame::Ip(pkt), BULK_TX_WAIT_TIMEOUT)
                                .await
                            {
                                Ok(()) => {
                                    bulk_pkts += 1;
                                    bulk_bytes += ip_len;
                                }
                                Err((_, false)) => {
                                    PeerCounters::add(&peer.counters.tx_dropped, 1);
                                }
                                Err((returned, true)) => {
                                    fell_back = true;
                                    if let Some(cur) = current
                                        && !Arc::ptr_eq(cur, peer)
                                    {
                                        tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
                                    }
                                    current = Some(peer);
                                    push_for_datagram(returned, &mut send_buf);
                                }
                            }
                        }
                        if fell_back {
                            bulk_pool = None;
                        }
                        continue;
                    }
                }
            }

            if let Some(cur) = current
                && !Arc::ptr_eq(cur, peer)
            {
                tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
            }
            current = Some(peer);
            push_for_datagram(frame, &mut send_buf);
        }
        flush_bulk_counters(&mut bulk_peer, &mut bulk_pkts, &mut bulk_bytes);
        if let Some(cur) = current {
            tx.flush_peer_batch(cur, &mut send_buf, &mut scratch);
        }
    }
    debug!("TUN reader stopped");
}

#[inline]
fn push_for_datagram(frame: TunFrame, out: &mut Vec<Bytes>) {
    match frame {
        TunFrame::Ip(b) => out.push(b),
        TunFrame::Vnet(b) => split_vnet_to_ip(&b, out),
    }
}

/// Marks traffic on `peer` unless it was the last peer marked in this batch:
/// the idle clock has 1 s resolution, so one clock read per run suffices.
#[inline]
fn touch_once(peer: &Arc<PeerHandle>, touched: &mut usize) {
    let ptr = Arc::as_ptr(peer) as usize;
    if *touched != ptr {
        *touched = ptr;
        peer.touch_traffic();
    }
}

struct TxCtx<'a> {
    registry: &'a PeerRegistry,
    max_dgram_override: Option<usize>,
}

enum SendFailure {
    TooLarge,
    Lost,
    Other,
}

fn send_all(conn: &Connection, datagrams: &[Bytes]) -> Result<(), SendFailure> {
    let mut off = 0;
    while off < datagrams.len() {
        match conn.send_many_datagrams(&datagrams[off..]) {
            Ok(0) => return Err(SendFailure::Other),
            Ok(n) => off += n,
            Err(SendDatagramError::TooLarge) => return Err(SendFailure::TooLarge),
            Err(SendDatagramError::ConnectionLost(_)) => return Err(SendFailure::Lost),
            Err(_) => return Err(SendFailure::Other),
        }
    }
    Ok(())
}

/// Sends one IPv4 packet relayed by this node (hub forwarding) to `peer` as
/// QUIC datagram(s), fragmenting when it exceeds the current max datagram size.
/// A disconnected peer is woken on demand and the packet is dropped.
fn send_single_datagram(peer: &PeerHandle, pkt: &Bytes, max_dgram_override: Option<usize>) {
    let c = &peer.counters;
    let guard = peer.active_conn();
    let Some(active) = guard.as_ref() else {
        peer.signal_demand();
        PeerCounters::add(&c.tx_dropped, 1);
        return;
    };
    let conn = &active.conn;
    let mut frags: Vec<Bytes> = Vec::new();
    // A TooLarge race (PMTU shrank between check and send) gets one retry.
    for _ in 0..2 {
        let max = conn.max_datagram_size().unwrap_or(DEFAULT_MAX_DATAGRAM);
        let max = max_dgram_override.map_or(max, |o| o.min(max));
        let fragmented = pkt.len() > max;
        let datagrams: &[Bytes] = if fragmented {
            frags.clear();
            if fragment_packet(pkt, max, peer.next_frag_id(), &mut frags).is_err() {
                PeerCounters::add(&c.frag_dropped, 1);
                PeerCounters::add(&c.tx_dropped, 1);
                return;
            }
            &frags
        } else {
            std::slice::from_ref(pkt)
        };
        match send_all(conn, datagrams) {
            Ok(()) => {
                PeerCounters::add(&c.tx_packets, 1);
                PeerCounters::add(&c.tx_bytes, pkt.len() as u64);
                if fragmented {
                    PeerCounters::add(&c.frag_tx, 1);
                }
                return;
            }
            Err(SendFailure::TooLarge) => continue,
            Err(SendFailure::Lost) => {
                peer.signal_demand();
                break;
            }
            Err(SendFailure::Other) => break,
        }
    }
    PeerCounters::add(&c.tx_dropped, 1);
}

impl TxCtx<'_> {
    fn max_datagram(&self, conn: &Connection) -> usize {
        let max = conn.max_datagram_size().unwrap_or(DEFAULT_MAX_DATAGRAM);
        self.max_dgram_override.map_or(max, |o| o.min(max))
    }

    /// Sends `pkts` to `peer`, fragmenting packets that exceed the current max
    /// datagram size. Always leaves `pkts` empty.
    fn flush_peer_batch(&self, peer: &PeerHandle, pkts: &mut Vec<Bytes>, scratch: &mut Vec<Bytes>) {
        if pkts.is_empty() {
            return;
        }
        let c = &peer.counters;
        let guard = peer.active_conn();
        let Some(active) = guard.as_ref() else {
            PeerCounters::add(&c.tx_dropped, pkts.len() as u64);
            peer.signal_demand();
            pkts.clear();
            return;
        };
        let conn = &active.conn;
        let mut result = Err(SendFailure::TooLarge);
        let (mut sent_pkts, mut sent_bytes, mut frags, mut frag_drops) = (0u64, 0u64, 0u64, 0u64);
        // A TooLarge race (PMTU shrank between check and send) gets one retry
        // with a fresh limit.
        for _ in 0..2 {
            let max = self.max_datagram(conn);
            (sent_pkts, sent_bytes, frags, frag_drops) = (0, 0, 0, 0);
            let datagrams: &[Bytes] = if pkts.iter().all(|p| p.len() <= max) {
                sent_pkts = pkts.len() as u64;
                sent_bytes = pkts.iter().map(|p| p.len() as u64).sum();
                pkts
            } else {
                scratch.clear();
                for p in pkts.iter() {
                    let ok = p.len() <= max && {
                        scratch.push(p.clone());
                        true
                    };
                    let ok = ok
                        || fragment_packet(p, max, peer.next_frag_id(), scratch)
                            .map(|()| frags += 1)
                            .is_ok();
                    if ok {
                        sent_pkts += 1;
                        sent_bytes += p.len() as u64;
                    } else {
                        frag_drops += 1;
                    }
                }
                scratch
            };
            if datagrams.is_empty() {
                result = Ok(());
                break;
            }
            result = send_all(conn, datagrams);
            if !matches!(result, Err(SendFailure::TooLarge)) {
                break;
            }
        }
        scratch.clear();
        PeerCounters::add(&c.frag_dropped, frag_drops);
        PeerCounters::add(&c.tx_dropped, frag_drops);
        match result {
            Ok(()) => {
                PeerCounters::add(&c.tx_packets, sent_pkts);
                PeerCounters::add(&c.tx_bytes, sent_bytes);
                PeerCounters::add(&c.frag_tx, frags);
            }
            Err(SendFailure::Lost) => {
                PeerCounters::add(&c.tx_dropped, sent_pkts);
                self.registry
                    .clear_connection(&peer.endpoint_id, active.stable_id);
                peer.signal_demand();
            }
            Err(_) => PeerCounters::add(&c.tx_dropped, sent_pkts),
        }
        pkts.clear();
    }

    /// Sends one LAN broadcast/multicast packet to every currently connected peer.
    /// Never wakes/dials offline peers.
    fn fanout_group_packet(
        &self,
        peers: &[Arc<PeerHandle>],
        pkt: &Bytes,
        send_buf: &mut Vec<Bytes>,
        scratch: &mut Vec<Bytes>,
    ) {
        for peer in peers {
            if peer.active_conn().is_none() {
                continue;
            }
            send_buf.push(pkt.clone());
            self.flush_peer_batch(peer, send_buf, scratch);
        }
    }
}

/// Writes coalesced bulk frames to one QUIC unidirectional stream lane using
/// zero-copy `write_all_chunks` (only the 12-byte frame headers are packed).
pub async fn run_bulk_lane_tx(
    mut send: SendStream,
    mut rx: mpsc::Receiver<(u64, TunFrame)>,
    peer: Arc<PeerHandle>,
    primary_stable_id: usize,
    lane_conn: Connection,
    cancel: CancellationToken,
) {
    let mut hdr_slab = BytesMut::with_capacity(64 * BULK_HDR_LEN);
    let mut chunks: Vec<Bytes> = Vec::with_capacity(32);
    loop {
        let first = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            item = rx.recv() => match item {
                Some(v) => v,
                None => break,
            },
        };
        chunks.clear();
        let mut queued_bytes = push_bulk_chunks(&mut hdr_slab, &mut chunks, first.0, first.1);
        while queued_bytes < BULK_WRITE_COALESCE_BYTES && chunks.len() < 64 {
            match rx.try_recv() {
                Ok((seq, frame)) => {
                    queued_bytes += push_bulk_chunks(&mut hdr_slab, &mut chunks, seq, frame);
                }
                Err(_) => break,
            }
        }
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = send.write_all_chunks(&mut chunks) => r,
        };
        if let Err(e) = res {
            debug!(peer = %peer.endpoint_id.fmt_short(), "bulk lane TX ended: {e}");
            if let Some(active) = peer.active_conn().as_ref()
                && active.stable_id == primary_stable_id
                && let Some(pool) = active.bulk_pool().as_ref()
            {
                pool.mark_broken();
            }
            break;
        }
    }
    let _ = send.finish();
    if lane_conn.close_reason().is_none() {
        lane_conn.close(VarInt::from_u32(0), b"bulk lane closed");
    }
}

#[inline]
fn push_bulk_chunks(
    hdr_slab: &mut BytesMut,
    chunks: &mut Vec<Bytes>,
    seq: u64,
    frame: TunFrame,
) -> usize {
    let (flag, payload): (u32, Bytes) = match frame {
        TunFrame::Ip(b) => (0, b),
        TunFrame::Vnet(b) => (BULK_FLAG_VNET, b),
    };
    let len = payload.len();
    let meta = flag | ((len as u32) & BULK_LEN_MASK);
    if hdr_slab.capacity() - hdr_slab.len() < BULK_HDR_LEN {
        *hdr_slab = BytesMut::with_capacity(64 * BULK_HDR_LEN);
    }
    hdr_slab.extend_from_slice(&seq.to_le_bytes());
    hdr_slab.extend_from_slice(&meta.to_le_bytes());
    chunks.push(hdr_slab.split().freeze());
    chunks.push(payload);
    BULK_HDR_LEN + len
}

/// Consume one frame, or save an incomplete header/payload for the next chunk.
/// A contiguous frame keeps the original QUIC allocation.
fn next_bulk_frame(
    pending: &mut BytesMut,
    chunk: &mut Bytes,
    rest: &mut impl Iterator<Item = Bytes>,
    allow_vnet: bool,
) -> Result<Option<(u64, bool, Bytes)>, ()> {
    let header = if pending.is_empty() && chunk.len() >= BULK_HDR_LEN {
        &chunk[..BULK_HDR_LEN]
    } else {
        if pending.len() < BULK_HDR_LEN {
            let n = (BULK_HDR_LEN - pending.len()).min(chunk.len());
            pending.extend_from_slice(&chunk[..n]);
            chunk.advance(n);
            if pending.len() < BULK_HDR_LEN {
                return Ok(None);
            }
        }
        &pending[..BULK_HDR_LEN]
    };
    let seq = u64::from_le_bytes(header[..8].try_into().unwrap());
    let meta = u32::from_le_bytes(header[8..12].try_into().unwrap());
    let is_vnet = meta & BULK_FLAG_VNET != 0;
    let len = (meta & BULK_LEN_MASK) as usize;
    if len == 0 || len > MAX_BULK_FRAME_LEN || (is_vnet && !allow_vnet) {
        return Err(());
    }

    let total = BULK_HDR_LEN + len;
    if pending.is_empty() && chunk.len() >= total {
        chunk.advance(BULK_HDR_LEN);
        return Ok(Some((seq, is_vnet, chunk.split_to(len))));
    }

    // Only copy bytes belonging to this frame, even when the chunk also
    // contains the next frame(s). Reuse spare slab space across frames.
    if pending.capacity() < total {
        pending.reserve(BULK_RX_SLAB_BYTES - pending.len());
    }
    // Large GSO frames span dozens of chunks. Decode the header only once.
    while chunk.len() < total - pending.len() {
        pending.extend_from_slice(chunk);
        let Some(next) = rest.next() else {
            chunk.clear();
            return Ok(None);
        };
        *chunk = next;
    }
    let n = total - pending.len();
    pending.extend_from_slice(&chunk[..n]);
    chunk.advance(n);
    pending.advance(BULK_HDR_LEN);
    Ok(Some((seq, is_vnet, pending.split().freeze())))
}

/// Reads sequenced frames from one bulk QUIC unidirectional stream lane using
/// batched `read_many_chunks` and forwards validated frames to the TUN writer.
#[allow(clippy::too_many_arguments)]
pub async fn run_bulk_lane_rx(
    mut recv: RecvStream,
    peer: Arc<PeerHandle>,
    peer_ip: Ipv4Addr,
    policy: RxPolicy,
    tun_tx: mpsc::Sender<TunMsg>,
    peer_session: usize,
    lane_conn: Connection,
    cancel: CancellationToken,
) {
    let c = &peer.counters;
    let mut chunk_bufs = vec![Bytes::new(); BATCH_SIZE];
    let mut pending = BytesMut::new();
    let mut batch: BulkBatch = Vec::with_capacity(16);
    let mut dropped_seqs: Vec<u64> = Vec::new();
    let mut rx_flow_cache = RxFlowCache::default();
    'outer: loop {
        let n = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = recv.read_many_chunks(&mut chunk_bufs) => match r {
                Ok(Some(n)) => n,
                Ok(None) | Err(_) => break,
            },
        };
        batch.clear();
        dropped_seqs.clear();
        let fw = policy.firewall.load();
        let mut rx_pkts = 0u64;
        let mut rx_bytes = 0u64;
        let mut chunks = chunk_bufs[..n].iter_mut().map(std::mem::take);
        while let Some(mut chunk) = chunks.next() {
            while !chunk.is_empty() {
                let (seq, is_vnet, payload) = match next_bulk_frame(
                    &mut pending,
                    &mut chunk,
                    &mut chunks,
                    policy.tun_vnet_hdr,
                ) {
                    Ok(Some(frame)) => frame,
                    Ok(None) => break,
                    Err(()) => {
                        PeerCounters::add(&c.spoofed_drops, 1);
                        break 'outer;
                    }
                };
                let valid = if is_vnet {
                    validate_vnet_ipv4(&payload)
                } else {
                    parse_ipv4_addrs(&payload)
                };
                match valid {
                    Some((src, dst)) if src == peer_ip && dst == policy.local_ip => {}
                    _ => {
                        PeerCounters::add(&c.spoofed_drops, 1);
                        break 'outer;
                    }
                }
                if fw.enabled {
                    let ip_slice = if is_vnet {
                        &payload[VNET_HDR_LEN..]
                    } else {
                        &payload[..]
                    };
                    if !fw.allow_inbound(
                        &peer.endpoint_id_lower,
                        peer_ip,
                        ip_slice,
                        &peer.conntrack,
                        &mut rx_flow_cache,
                    ) {
                        PeerCounters::add(&c.firewall_drops, 1);
                        dropped_seqs.push(seq);
                        continue;
                    }
                }
                let frame = if is_vnet {
                    TunFrame::Vnet(payload)
                } else {
                    TunFrame::Ip(payload)
                };
                rx_pkts += 1;
                rx_bytes += frame.ip_len() as u64;
                batch.push((seq, frame));
            }
        }
        for seq in dropped_seqs.drain(..) {
            let send_res = tokio::select! {
                biased;
                _ = cancel.cancelled() => break 'outer,
                r = tun_tx.send(TunMsg::BulkDrop { peer_session, seq }) => r,
            };
            if send_res.is_err() {
                break 'outer;
            }
        }
        if batch.is_empty() {
            continue;
        }
        // Active bulk transfers keep a lazy connection from idling out.
        peer.touch_traffic();
        PeerCounters::add(&c.rx_packets, rx_pkts);
        PeerCounters::add(&c.rx_bytes, rx_bytes);
        let msg = if batch.len() == 1 {
            let (seq, frame) = batch.pop().unwrap();
            TunMsg::Bulk {
                peer_session,
                seq,
                frame,
            }
        } else {
            TunMsg::BulkBatch {
                peer_session,
                frames: std::mem::replace(&mut batch, Vec::with_capacity(16)),
            }
        };
        let send_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = tun_tx.send(msg) => r,
        };
        if send_res.is_err() {
            break;
        }
    }
    if lane_conn.close_reason().is_none() {
        lane_conn.close(VarInt::from_u32(0), b"bulk rx closed");
    }
}

/// Fixed-ring reorder buffer for one peer's striped bulk lanes.
/// Uses tick counting instead of per-frame `Instant::now()` / timer allocations.
enum ReorderSlot {
    Empty,
    Frame(TunFrame),
    Skipped,
}

struct ReorderBuf {
    next_seq: u64,
    slots: Vec<ReorderSlot>,
    buffered: usize,
    /// Number of `REORDER_GAP_TICK` ticks elapsed without `next_seq` advancing.
    stale_ticks: u8,
}

impl ReorderBuf {
    fn new() -> Self {
        let mut slots = Vec::with_capacity(REORDER_WINDOW);
        for _ in 0..REORDER_WINDOW {
            slots.push(ReorderSlot::Empty);
        }
        Self {
            next_seq: 0,
            slots,
            buffered: 0,
            stale_ticks: 0,
        }
    }

    fn push(&mut self, seq: u64, frame: TunFrame, out: &mut Vec<TunFrame>) {
        if seq == self.next_seq {
            out.push(frame);
            self.next_seq = self.next_seq.wrapping_add(1);
            self.stale_ticks = 0;
            self.drain_ready(out);
            return;
        }
        if seq < self.next_seq {
            out.push(frame);
            return;
        }
        let dist = (seq - self.next_seq) as usize;
        if dist >= REORDER_WINDOW {
            self.drain_all(out);
            out.push(frame);
            self.next_seq = seq.wrapping_add(1);
            return;
        }
        let idx = (seq as usize) & REORDER_MASK;
        if matches!(self.slots[idx], ReorderSlot::Empty) {
            self.buffered += 1;
        }
        self.slots[idx] = ReorderSlot::Frame(frame);
    }

    fn skip(&mut self, seq: u64, out: &mut Vec<TunFrame>) {
        if seq == self.next_seq {
            self.next_seq = self.next_seq.wrapping_add(1);
            self.stale_ticks = 0;
            self.drain_ready(out);
            return;
        }
        if seq < self.next_seq {
            return;
        }
        let dist = (seq - self.next_seq) as usize;
        if dist >= REORDER_WINDOW {
            self.drain_all(out);
            self.next_seq = seq.wrapping_add(1);
            return;
        }
        let idx = (seq as usize) & REORDER_MASK;
        if matches!(self.slots[idx], ReorderSlot::Empty) {
            self.buffered += 1;
        }
        self.slots[idx] = ReorderSlot::Skipped;
    }

    fn drain_ready(&mut self, out: &mut Vec<TunFrame>) {
        while self.buffered > 0 {
            let idx = (self.next_seq as usize) & REORDER_MASK;
            match std::mem::replace(&mut self.slots[idx], ReorderSlot::Empty) {
                ReorderSlot::Empty => break,
                ReorderSlot::Frame(frame) => {
                    self.buffered -= 1;
                    out.push(frame);
                    self.next_seq = self.next_seq.wrapping_add(1);
                }
                ReorderSlot::Skipped => {
                    self.buffered -= 1;
                    self.next_seq = self.next_seq.wrapping_add(1);
                }
            }
        }
        self.stale_ticks = 0;
    }

    fn on_stale_tick(&mut self, out: &mut Vec<TunFrame>) {
        if self.buffered == 0 {
            self.stale_ticks = 0;
            return;
        }
        self.stale_ticks = self.stale_ticks.saturating_add(1);
        if self.stale_ticks < 3 {
            return;
        }
        let mut steps = 0;
        while self.buffered > 0 && steps < REORDER_WINDOW {
            let idx = (self.next_seq as usize) & REORDER_MASK;
            if !matches!(self.slots[idx], ReorderSlot::Empty) {
                self.drain_ready(out);
                return;
            }
            self.next_seq = self.next_seq.wrapping_add(1);
            steps += 1;
        }
        self.buffered = 0;
        self.stale_ticks = 0;
    }

    fn drain_all(&mut self, out: &mut Vec<TunFrame>) {
        if self.buffered == 0 {
            return;
        }
        let mut seq = self.next_seq;
        for _ in 0..REORDER_WINDOW {
            let idx = (seq as usize) & REORDER_MASK;
            match std::mem::replace(&mut self.slots[idx], ReorderSlot::Empty) {
                ReorderSlot::Frame(frame) => {
                    out.push(frame);
                    self.buffered = self.buffered.saturating_sub(1);
                    if self.buffered == 0 {
                        break;
                    }
                }
                ReorderSlot::Skipped => {
                    self.buffered = self.buffered.saturating_sub(1);
                    if self.buffered == 0 {
                        break;
                    }
                }
                ReorderSlot::Empty => {}
            }
            seq = seq.wrapping_add(1);
        }
        self.next_seq = seq.wrapping_add(1);
        self.buffered = 0;
        self.stale_ticks = 0;
    }
}

/// Single owner of the TUN write half; coalesces queued batches and reorders
/// bulk-lane frames per peer session.
pub async fn run_tun_writer<W: TunWriter>(
    mut writer: W,
    mut rx: mpsc::Receiver<TunMsg>,
    cancel: CancellationToken,
) {
    let mut combined: Vec<TunFrame> = Vec::with_capacity(BATCH_SIZE * 2);
    let mut reorders: FxHashMap<usize, ReorderBuf> = FxHashMap::default();
    let mut last_warn: Option<Instant> = None;
    let mut stale_tick = tokio::time::interval(REORDER_GAP_TICK);
    stale_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let handle_msg = |msg: TunMsg,
                      reorders: &mut FxHashMap<usize, ReorderBuf>,
                      combined: &mut Vec<TunFrame>| {
        match msg {
            TunMsg::Direct(b) => combined.extend(b),
            TunMsg::Bulk {
                peer_session,
                seq,
                frame,
            } => {
                reorders
                    .entry(peer_session)
                    .or_insert_with(ReorderBuf::new)
                    .push(seq, frame, combined);
            }
            TunMsg::BulkBatch {
                peer_session,
                frames,
            } => {
                let rb = reorders.entry(peer_session).or_insert_with(ReorderBuf::new);
                for (seq, frame) in frames {
                    rb.push(seq, frame, combined);
                }
            }
            TunMsg::BulkDrop { peer_session, seq } => {
                if let Some(rb) = reorders.get_mut(&peer_session) {
                    rb.skip(seq, combined);
                }
            }
            TunMsg::BulkClosed { peer_session } => {
                if let Some(mut buf) = reorders.remove(&peer_session) {
                    buf.drain_all(combined);
                }
            }
        }
    };

    let mut was_buffered = false;
    loop {
        let any_buffered = reorders.values().any(|r| r.buffered > 0);
        if any_buffered && !was_buffered {
            stale_tick.reset();
        }
        was_buffered = any_buffered;
        let ticked = if any_buffered {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                b = rx.recv() => match b {
                    Some(m) => {
                        handle_msg(m, &mut reorders, &mut combined);
                        false
                    }
                    None => break,
                },
                _ = stale_tick.tick() => true,
            }
        } else {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                b = rx.recv() => match b {
                    Some(m) => {
                        handle_msg(m, &mut reorders, &mut combined);
                        false
                    }
                    None => break,
                },
            }
        };

        while combined.len() < BATCH_SIZE {
            match rx.try_recv() {
                Ok(m) => handle_msg(m, &mut reorders, &mut combined),
                Err(_) => break,
            }
        }
        if ticked {
            for buf in reorders.values_mut() {
                buf.on_stale_tick(&mut combined);
            }
        }
        if combined.is_empty() {
            continue;
        }
        if let Err(e) = writer.write_batch(&combined).await {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                warn!("TUN writer closed: {e}");
                break;
            }
            if last_warn.is_none_or(|t| t.elapsed() > WARN_INTERVAL) {
                warn!("TUN write failed: {e}");
                last_warn = Some(Instant::now());
            }
        }
        combined.clear();
    }
    debug!("TUN writer stopped");
}

/// Per-node delivery rules for packets received from a peer or federation pipe.
#[derive(Clone)]
pub struct RxPolicy {
    pub local_ip: Ipv4Addr,
    pub subnet: Ipv4Net,
    pub lan_discovery: bool,
    pub tun_vnet_hdr: bool,
    pub firewall: Arc<FirewallHandle>,
    pub role: TopologyRole,
    /// Hub only: relay packets between spokes of the local subnet.
    pub forward_between_spokes: bool,
    /// Spoke only: the remote peer is one of our hubs, so it may relay packets
    /// sourced from the routes it advertised.
    pub peer_is_hub: bool,
    pub registry: Arc<PeerRegistry>,
    pub federation: Arc<FederationTable>,
    pub max_dgram_override: Option<usize>,
}

/// Receives datagrams from one peer connection and queues valid packets for
/// the TUN writer. A hub also relays spoke packets to other spokes and into
/// federation pipes.
pub async fn run_peer_rx(
    conn: Connection,
    peer: Arc<PeerHandle>,
    peer_ip: Ipv4Addr,
    policy: RxPolicy,
    tun_tx: mpsc::Sender<TunMsg>,
    cancel: CancellationToken,
) {
    let RxPolicy {
        local_ip,
        subnet,
        lan_discovery,
        firewall,
        role,
        forward_between_spokes,
        peer_is_hub,
        registry,
        federation,
        max_dgram_override,
        ..
    } = policy;
    let is_hub = role == TopologyRole::Hub;
    let c = &peer.counters;
    let mut dgrams = vec![Bytes::new(); BATCH_SIZE];
    let mut reassembly = ReassemblyTable::new();
    let mut rx_flow_cache = RxFlowCache::default();
    loop {
        let n = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            r = conn.read_many_datagrams(&mut dgrams) => match r {
                Ok(n) => n,
                Err(_) => break,
            },
        };
        let fw = firewall.load();
        // Route/federation views are only needed for hub-relayed delivery and
        // hub forwarding; plain mesh peers never pay for them.
        let routes = (peer_is_hub || is_hub).then(|| registry.routes().load());
        let fed = is_hub.then(|| federation.snapshot());
        let mut out = PacketBatch::with_capacity(n);
        let mut bytes = 0usize;
        let mut forwarded = false;
        let mut now: Option<Instant> = None;
        for slot in &mut dgrams[..n] {
            let d = std::mem::take(slot);
            let pkt = if is_raw_ipv4(&d) {
                d
            } else if d.first() == Some(&FRAG_MAGIC) {
                match reassembly.insert(&d, *now.get_or_insert_with(Instant::now)) {
                    Some(p) => {
                        PeerCounters::add(&c.frag_rx, 1);
                        p
                    }
                    None => continue,
                }
            } else {
                continue;
            };
            match parse_ipv4_addrs(&pkt) {
                Some((src, dst))
                    if dst == local_ip
                        && (src == peer_ip
                            || (peer_is_hub
                                && routes.as_ref().is_some_and(|r| {
                                    r.is_valid_hub_routed_src(src, &peer.endpoint_id)
                                }))) =>
                {
                    // Rules see the real source so IP-scoped rules also apply
                    // to packets a hub relays.
                    if fw.enabled
                        && !fw.allow_inbound(
                            &peer.endpoint_id_lower,
                            src,
                            &pkt,
                            &peer.conntrack,
                            &mut rx_flow_cache,
                        )
                    {
                        PeerCounters::add(&c.firewall_drops, 1);
                        continue;
                    }
                    bytes += pkt.len();
                    out.push(TunFrame::Ip(pkt));
                }
                Some((src, dst))
                    if is_hub
                        && src == peer_ip
                        && dst != local_ip
                        && !is_mesh_group_dst(dst, subnet) =>
                {
                    let in_subnet = subnet.contains(&dst);
                    if forward_between_spokes
                        && in_subnet
                        && let Some(RouteTarget::Direct(target)) =
                            routes.as_ref().and_then(|r| r.lookup_target(dst))
                        && !Arc::ptr_eq(target, &peer)
                    {
                        target.touch_traffic();
                        send_single_datagram(target, &pkt, max_dgram_override);
                        PeerCounters::add(&c.rx_packets, 1);
                        PeerCounters::add(&c.rx_bytes, pkt.len() as u64);
                        forwarded = true;
                        continue;
                    }
                    if let Some(pipe) = fed.as_ref().and_then(|f| f.lookup(dst)) {
                        if pipe.admit_packet(&pkt) {
                            pipe.send_packet(&pkt, max_dgram_override);
                            PeerCounters::add(&c.rx_packets, 1);
                            PeerCounters::add(&c.rx_bytes, pkt.len() as u64);
                            forwarded = true;
                        }
                        continue;
                    }
                    // Spoke isolation blocks the relay; anything else has no route.
                    if in_subnet && !forward_between_spokes {
                        PeerCounters::add(&c.firewall_drops, 1);
                    } else {
                        PeerCounters::add(&c.spoofed_drops, 1);
                    }
                }
                Some((src, dst))
                    if lan_discovery
                        && src == peer_ip
                        && is_mesh_group_dst(dst, subnet)
                        && ipv4_proto(&pkt) != Some(IP_PROTO_IGMP) =>
                {
                    if fw.enabled
                        && !fw.allow_inbound(
                            &peer.endpoint_id_lower,
                            peer_ip,
                            &pkt,
                            &peer.conntrack,
                            &mut rx_flow_cache,
                        )
                    {
                        PeerCounters::add(&c.firewall_drops, 1);
                        continue;
                    }
                    let is_udp = ipv4_proto(&pkt) == Some(IP_PROTO_UDP);
                    if dst.is_broadcast() && is_udp {
                        // L3 POINTOPOINT TUN interfaces commonly drop inbound 255.255.255.255;
                        // rewriting dst -> local_ip delivers it to wildcard 0.0.0.0:<port> sockets.
                        let delivered = rewrite_ipv4_dst(&pkt, local_ip).unwrap_or(pkt);
                        bytes += delivered.len();
                        out.push(TunFrame::Ip(delivered));
                    } else if is_routable_multicast(dst) && is_udp {
                        // Deliver native multicast (for sockets joined on the TUN) AND a unicast
                        // copy to local_ip so wildcard MulticastSockets (e.g. Minecraft Java
                        // 224.0.2.60:4445 opened before the VPN connected) still discover peers.
                        bytes += pkt.len();
                        if let Some(uni) = rewrite_ipv4_dst(&pkt, local_ip) {
                            bytes += uni.len();
                            out.push(TunFrame::Ip(pkt));
                            out.push(TunFrame::Ip(uni));
                        } else {
                            out.push(TunFrame::Ip(pkt));
                        }
                    } else {
                        bytes += pkt.len();
                        out.push(TunFrame::Ip(pkt));
                    }
                }
                _ => {
                    PeerCounters::add(&c.spoofed_drops, 1);
                    continue;
                }
            }
        }
        if !out.is_empty() || forwarded {
            peer.touch_traffic();
        }
        if out.is_empty() {
            continue;
        }
        PeerCounters::add(&c.rx_packets, out.len() as u64);
        PeerCounters::add(&c.rx_bytes, bytes as u64);
        match tun_tx.try_send(TunMsg::Direct(out)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(TunMsg::Direct(v))) => {
                PeerCounters::add(&c.rx_dropped, v.len() as u64)
            }
            Err(mpsc::error::TrySendError::Full(_)) => {}
            Err(mpsc::error::TrySendError::Closed(_)) => break,
        }
    }
    debug!(peer = %peer.endpoint_id.fmt_short(), "peer RX stopped");
}

/// Receives datagrams from one Hub-to-Hub federation pipe. Packets for this hub
/// go to the TUN writer; packets for local spokes are relayed to them. Only the
/// remote hub's own subnet may source packets and only the local subnet may be
/// targeted, so federation never becomes transitive.
pub async fn run_pipe_rx(pipe: Arc<PipeHandle>, policy: RxPolicy, tun_tx: mpsc::Sender<TunMsg>) {
    let c = &pipe.counters;
    let mut dgrams = vec![Bytes::new(); BATCH_SIZE];
    let mut reassembly = ReassemblyTable::new();
    let mut rx_flow_cache = RxFlowCache::default();
    loop {
        let n = tokio::select! {
            biased;
            _ = pipe.cancel.cancelled() => break,
            r = pipe.conn.read_many_datagrams(&mut dgrams) => match r {
                Ok(n) => n,
                Err(_) => break,
            },
        };
        let fw = policy.firewall.load();
        let routes = policy.registry.routes().load();
        let mut out = PacketBatch::with_capacity(n);
        let (mut rx_pkts, mut rx_bytes, mut spoofed) = (0u64, 0u64, 0u64);
        let mut now: Option<Instant> = None;
        for slot in &mut dgrams[..n] {
            let d = std::mem::take(slot);
            let pkt = if is_raw_ipv4(&d) {
                d
            } else if d.first() == Some(&FRAG_MAGIC) {
                match reassembly.insert(&d, *now.get_or_insert_with(Instant::now)) {
                    Some(p) => p,
                    None => continue,
                }
            } else {
                continue;
            };
            let Some((src, dst)) = parse_ipv4_addrs(&pkt).filter(|(src, dst)| {
                pipe.remote_subnet.contains(src) && policy.subnet.contains(dst)
            }) else {
                spoofed += 1;
                continue;
            };
            // Merged: tracked. Draining: only established flows. Closed: never.
            if !pipe.admit_packet(&pkt) {
                continue;
            }
            rx_pkts += 1;
            rx_bytes += pkt.len() as u64;
            if dst == policy.local_ip {
                if fw.enabled
                    && !fw.allow_inbound(
                        &pipe.remote_hub_id_lower,
                        src,
                        &pkt,
                        &pipe.inbound_conntrack,
                        &mut rx_flow_cache,
                    )
                {
                    continue;
                }
                out.push(TunFrame::Ip(pkt));
            } else if let Some(RouteTarget::Direct(spoke)) = routes.lookup_target(dst) {
                spoke.touch_traffic();
                send_single_datagram(spoke, &pkt, policy.max_dgram_override);
            }
        }
        if spoofed > 0 {
            c.spoofed_drops.fetch_add(spoofed, Relaxed);
        }
        if rx_pkts > 0 {
            c.rx_packets.fetch_add(rx_pkts, Relaxed);
            c.rx_bytes.fetch_add(rx_bytes, Relaxed);
        }
        if out.is_empty() {
            continue;
        }
        if let Err(mpsc::error::TrySendError::Closed(_)) = tun_tx.try_send(TunMsg::Direct(out)) {
            break;
        }
    }
    debug!(hub = %pipe.remote_hub_id.fmt_short(), "pipe RX stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_stream_preserves_frames_across_chunk_boundaries() {
        let mut wire = Vec::new();
        let mut expected = Vec::new();
        for (seq, vnet, payload) in [
            (17u64, false, &b"first"[..]),
            (18, true, &b"second frame"[..]),
            (19, false, &b"third"[..]),
        ] {
            let flag = if vnet { BULK_FLAG_VNET } else { 0 };
            wire.extend_from_slice(&seq.to_le_bytes());
            wire.extend_from_slice(&(flag | payload.len() as u32).to_le_bytes());
            wire.extend_from_slice(payload);
            expected.push((seq, vnet, Bytes::copy_from_slice(payload)));
        }
        for width in 1..=wire.len() {
            let mut pending = BytesMut::new();
            let mut frames = Vec::new();
            for read in wire.chunks(width * 3) {
                let mut chunks = read.chunks(width).map(Bytes::copy_from_slice);
                while let Some(mut chunk) = chunks.next() {
                    while !chunk.is_empty() {
                        match next_bulk_frame(&mut pending, &mut chunk, &mut chunks, true).unwrap() {
                            Some(frame) => frames.push(frame),
                            None => assert!(chunk.is_empty()),
                        }
                    }
                }
            }
            assert_eq!(frames, expected, "chunk width {width}");
            assert!(pending.is_empty());
        }
    }

    #[test]
    fn bulk_stream_rejects_bad_headers_before_payload_arrives() {
        for meta in [0, MAX_BULK_FRAME_LEN as u32 + 1, BULK_FLAG_VNET | 40] {
            let mut header = [0; BULK_HDR_LEN];
            header[8..].copy_from_slice(&meta.to_le_bytes());
            let mut pending = BytesMut::new();
            let mut chunk = Bytes::copy_from_slice(&header[..11]);
            let mut rest = std::iter::empty();
            assert_eq!(
                next_bulk_frame(&mut pending, &mut chunk, &mut rest, false),
                Ok(None)
            );
            let mut tail = Bytes::copy_from_slice(&header[11..]);
            assert_eq!(
                next_bulk_frame(&mut pending, &mut tail, &mut rest, false),
                Err(())
            );
        }
    }

    #[test]
    fn reorder_buf_orders_and_drains_gaps() {
        let mut rb = ReorderBuf::new();
        let mut out = Vec::new();
        rb.push(2, TunFrame::Ip(Bytes::from_static(b"two")), &mut out);
        rb.push(1, TunFrame::Ip(Bytes::from_static(b"one")), &mut out);
        assert!(out.is_empty());
        assert_eq!(rb.buffered, 2);

        rb.push(0, TunFrame::Ip(Bytes::from_static(b"zero")), &mut out);
        let got: Vec<&[u8]> = out.iter().map(|f| f.ip_slice()).collect();
        assert_eq!(got, vec![&b"zero"[..], &b"one"[..], &b"two"[..]]);
        assert_eq!(rb.buffered, 0);
        assert_eq!(rb.next_seq, 3);
    }

    #[test]
    fn reorder_buf_stale_gap_advances() {
        let mut rb = ReorderBuf::new();
        let mut out = Vec::new();
        rb.push(1, TunFrame::Ip(Bytes::from_static(b"one")), &mut out);
        rb.push(2, TunFrame::Ip(Bytes::from_static(b"two")), &mut out);
        rb.on_stale_tick(&mut out);
        assert!(out.is_empty());
        rb.on_stale_tick(&mut out);
        assert!(out.is_empty());
        rb.on_stale_tick(&mut out);
        let got: Vec<&[u8]> = out.iter().map(|f| f.ip_slice()).collect();
        assert_eq!(got, vec![&b"one"[..], &b"two"[..]]);
        assert_eq!(rb.next_seq, 3);
    }
}
