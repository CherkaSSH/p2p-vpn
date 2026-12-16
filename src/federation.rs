//! Hub-to-Hub federation: `dpvnhub:` peer tokens, the federation control
//! wire protocol, per-pipe bidirectional conntrack (used to gracefully drain
//! flows on `unmerge`), [`PipeHandle`] and the lock-free [`FederationTable`].
//!
//! The data plane only touches [`FederationSnapshot`] (behind `ArcSwap`) and
//! the atomics of each [`PipeHandle`]; the table's `RwLock` is a std lock that
//! is never held across an `.await`.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicU8, AtomicU16, AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

use arc_swap::ArcSwap;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use ipnet::Ipv4Net;
use iroh::{
    EndpointAddr, EndpointId, RelayUrl, TransportAddr,
    endpoint::{Connection, RecvStream, SendDatagramError, SendStream},
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    VpnError,
    config::{MAX_PREFIX, MIN_PREFIX, is_assignable},
    firewall::{L4Packet, PeerConntrack, parse_ipv4_l4},
    packet::{fragment_packet, parse_ipv4_addrs},
};

pub const FEDERATION_ALPN: &[u8] = b"p2p-vpn/fed/1";
pub const HUB_TOKEN_PREFIX: &str = "dpvnhub:";
pub const HUB_TOKEN_VERSION: u8 = 1;
pub const FED_PROTOCOL_VERSION: u8 = 1;
pub const MAX_PENDING_MERGES: usize = 16;
pub const DEFAULT_DRAIN_IDLE_SECS: u64 = 15;
pub const DEFAULT_DRAIN_MAX_SECS: u64 = 300;
/// Grace period after a FIN/RST during which the closing handshake may finish.
pub const TCP_CLOSING_GRACE_MS: u64 = 1_500;
const MAX_PIPE_FLOWS: usize = 16_384;
const MAX_FED_FRAME_LEN: usize = 64 * 1024;
const DEFAULT_MAX_DATAGRAM: usize = 1200;
/// Flows idle longer than this are evicted when the table is full.
const FULL_TABLE_IDLE_MS: u64 = 120_000;
/// Upper bound on accepted hub token length.
const MAX_HUB_TOKEN_LEN: usize = 64 * 1024;

const TCP_FLAG_FIN: u8 = 0x01;
const TCP_FLAG_SYN: u8 = 0x02;
const TCP_FLAG_RST: u8 = 0x04;
const TCP_FLAG_ACK: u8 = 0x10;

const STATE_MERGED: u8 = 0;
const STATE_DRAINING: u8 = 1;
const STATE_CLOSED: u8 = 2;

fn monotonic_ms() -> u64 {
    static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
    EPOCH.elapsed().as_millis() as u64 + 1
}

/// `true` if the two subnets share any address.
pub fn subnets_overlap(a: Ipv4Net, b: Ipv4Net) -> bool {
    a.contains(&b.network()) || b.contains(&a.network())
}

fn check_subnet(addr: [u8; 4], prefix: u8) -> Result<Ipv4Net, VpnError> {
    if !(MIN_PREFIX..=MAX_PREFIX).contains(&prefix) {
        return Err(VpnError::Invite(format!("invalid subnet prefix /{prefix}")));
    }
    let net =
        Ipv4Net::new(Ipv4Addr::from(addr), prefix).map_err(|e| VpnError::Invite(e.to_string()))?;
    if net.trunc() != net {
        return Err(VpnError::Invite(format!("subnet {net} has host bits set")));
    }
    Ok(net)
}

// ---------------------------------------------------------------------------
// Hub peer token
// ---------------------------------------------------------------------------

/// Identity card a hub shares with another hub operator to request a merge.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HubPeerToken {
    pub version: u8,
    pub endpoint_id: [u8; 32],
    pub network_name: String,
    pub hostname: String,
    pub hub_ip: [u8; 4],
    pub subnet_addr: [u8; 4],
    pub subnet_prefix: u8,
    pub relay_urls: Vec<String>,
    pub direct_addrs: Vec<SocketAddr>,
}

impl HubPeerToken {
    pub fn subnet(&self) -> Result<Ipv4Net, VpnError> {
        check_subnet(self.subnet_addr, self.subnet_prefix)
    }

    pub fn endpoint_id(&self) -> Result<EndpointId, VpnError> {
        EndpointId::from_bytes(&self.endpoint_id)
            .map_err(|e| VpnError::Invite(format!("invalid hub endpoint id: {e}")))
    }

    pub fn hub_ip(&self) -> Ipv4Addr {
        Ipv4Addr::from(self.hub_ip)
    }

    pub fn endpoint_addr(&self) -> Result<EndpointAddr, VpnError> {
        let id = self.endpoint_id()?;
        let relays = self
            .relay_urls
            .iter()
            .filter_map(|u| u.parse::<RelayUrl>().ok())
            .map(TransportAddr::Relay);
        let ips = self.direct_addrs.iter().copied().map(TransportAddr::Ip);
        Ok(EndpointAddr::from_parts(id, relays.chain(ips)))
    }

    pub fn encode(&self) -> Result<String, VpnError> {
        let bytes = postcard::to_stdvec(self).map_err(|e| VpnError::Invite(e.to_string()))?;
        Ok(format!(
            "{HUB_TOKEN_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(bytes)
        ))
    }

    pub fn decode(token: &str) -> Result<Self, VpnError> {
        let token = token.trim();
        if token.len() > MAX_HUB_TOKEN_LEN {
            return Err(VpnError::Invite("hub token too long".into()));
        }
        let body = strip_hub_prefix(token).ok_or_else(|| {
            VpnError::Invite(format!("hub token must start with {HUB_TOKEN_PREFIX:?}"))
        })?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| VpnError::Invite(format!("bad base64: {e}")))?;
        let tok: HubPeerToken = postcard::from_bytes(&bytes)
            .map_err(|e| VpnError::Invite(format!("bad hub token: {e}")))?;
        if tok.version != HUB_TOKEN_VERSION {
            return Err(VpnError::Invite(format!(
                "unsupported hub token version {}",
                tok.version
            )));
        }
        let subnet = tok.subnet()?;
        tok.endpoint_id()?;
        if !is_assignable(tok.hub_ip(), subnet) {
            return Err(VpnError::Invite(format!(
                "hub ip {} is not a host address of {subnet}",
                tok.hub_ip()
            )));
        }
        Ok(tok)
    }
}

/// Strips `dpvnhub:` (case-insensitive, with optional `//` and trailing `/`).
fn strip_hub_prefix(token: &str) -> Option<&str> {
    let n = HUB_TOKEN_PREFIX.len();
    let bytes = token.as_bytes();
    if bytes.len() < n || !bytes[..n].eq_ignore_ascii_case(HUB_TOKEN_PREFIX.as_bytes()) {
        return None;
    }
    let rest = &token[n..];
    Some(
        rest.strip_prefix("//")
            .unwrap_or(rest)
            .trim_end_matches('/'),
    )
}

// ---------------------------------------------------------------------------
// Federation control protocol
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum FedMsg {
    MergeRequest {
        version: u8,
        network_name: String,
        hostname: String,
        hub_ip: [u8; 4],
        subnet_addr: [u8; 4],
        subnet_prefix: u8,
    },
    MergeAccepted {
        version: u8,
        network_name: String,
        hostname: String,
        hub_ip: [u8; 4],
        subnet_addr: [u8; 4],
        subnet_prefix: u8,
    },
    MergeRejected {
        reason: String,
    },
    Unmerge {
        force: bool,
    },
    Close {
        reason: String,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
}

pub async fn write_fed_msg(send: &mut SendStream, msg: &FedMsg) -> Result<(), VpnError> {
    let payload = postcard::to_stdvec(msg).map_err(|e| VpnError::Protocol(e.to_string()))?;
    if payload.len() > MAX_FED_FRAME_LEN {
        return Err(VpnError::Protocol(format!(
            "federation frame of {} bytes exceeds limit",
            payload.len()
        )));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    send.write_all(&frame)
        .await
        .map_err(|e| VpnError::Protocol(format!("federation write: {e}")))
}

pub async fn read_fed_msg(recv: &mut RecvStream) -> Result<FedMsg, VpnError> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| VpnError::Protocol(format!("federation read: {e}")))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FED_FRAME_LEN {
        return Err(VpnError::Protocol(format!(
            "invalid federation frame length {len}"
        )));
    }
    let mut payload = vec![0u8; len];
    recv.read_exact(&mut payload)
        .await
        .map_err(|e| VpnError::Protocol(format!("federation read: {e}")))?;
    postcard::from_bytes(&payload)
        .map_err(|e| VpnError::Protocol(format!("federation decode: {e}")))
}

// ---------------------------------------------------------------------------
// Status types
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PipeState {
    Merged,
    Draining,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PipeStatus {
    pub endpoint_id: String,
    pub network_name: String,
    pub hostname: String,
    pub hub_ip: Ipv4Addr,
    pub remote_subnet: Ipv4Net,
    pub state: PipeState,
    pub active_flows: usize,
    pub path: Option<String>,
    pub rtt_ms: Option<f64>,
    pub connected_secs: u64,
    pub drain_elapsed_secs: Option<u64>,
    pub tx_packets: u64,
    pub rx_packets: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub drain_dropped: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PendingMergeStatus {
    pub endpoint_id: String,
    pub network_name: String,
    pub hostname: String,
    pub hub_ip: Ipv4Addr,
    pub remote_subnet: Ipv4Net,
    pub remote_addr: Option<String>,
    pub requested_at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FederationStatus {
    pub pipes: Vec<PipeStatus>,
    pub pending_merges: Vec<PendingMergeStatus>,
}

// ---------------------------------------------------------------------------
// Bidirectional pipe conntrack
// ---------------------------------------------------------------------------

/// Direction-independent flow key: both directions of a flow hash identically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipeFlowKey {
    lo_ip: u32,
    lo_port: u16,
    hi_ip: u32,
    hi_port: u16,
    proto: u8,
}

/// TCP flag summary relevant to drain decisions (all `false` for non-TCP).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcpFlowFlags {
    /// SYN without ACK: a brand-new connection attempt.
    pub is_bare_syn: bool,
    /// FIN or RST: the connection is closing.
    pub is_closing: bool,
}

#[inline]
fn ordered(a: (u32, u16), b: (u32, u16)) -> ((u32, u16), (u32, u16)) {
    if a <= b { (a, b) } else { (b, a) }
}

/// Parses the canonical bidirectional flow key of an IPv4 packet.
#[inline]
pub fn parse_pipe_flow(pkt: &[u8]) -> Option<(PipeFlowKey, TcpFlowFlags)> {
    let (src, dst) = parse_ipv4_addrs(pkt)?;
    let (src, dst) = (u32::from(src), u32::from(dst));
    let mut flags = TcpFlowFlags::default();
    let (proto, a, b) = match parse_ipv4_l4(pkt)? {
        L4Packet::Tcp {
            src_port,
            dst_port,
            flags: f,
        } => {
            flags.is_bare_syn = (f & TCP_FLAG_SYN) != 0 && (f & TCP_FLAG_ACK) == 0;
            flags.is_closing = (f & (TCP_FLAG_FIN | TCP_FLAG_RST)) != 0;
            (
                crate::packet::IP_PROTO_TCP,
                (src, src_port),
                (dst, dst_port),
            )
        }
        L4Packet::Udp { src_port, dst_port } => (
            crate::packet::IP_PROTO_UDP,
            (src, src_port),
            (dst, dst_port),
        ),
        L4Packet::Icmp {
            icmp_type: _,
            echo_id,
        } => {
            let (lo, hi) = if src <= dst { (src, dst) } else { (dst, src) };
            let key = PipeFlowKey {
                lo_ip: lo,
                lo_port: echo_id,
                hi_ip: hi,
                hi_port: 0,
                proto: crate::firewall::IP_PROTO_ICMP,
            };
            return Some((key, flags));
        }
        L4Packet::Other(proto) => (proto, (src, 0), (dst, 0)),
        L4Packet::NonInitialFragment => return None,
    };
    let ((lo_ip, lo_port), (hi_ip, hi_port)) = ordered(a, b);
    Some((
        PipeFlowKey {
            lo_ip,
            lo_port,
            hi_ip,
            hi_port,
            proto,
        },
        flags,
    ))
}

#[derive(Clone, Copy, Debug)]
struct PipeFlowEntry {
    last_seen_ms: u64,
    closing_at_ms: Option<u64>,
}

impl PipeFlowEntry {
    #[inline]
    fn expired(&self, now: u64, idle_ms: u64) -> bool {
        now.saturating_sub(self.last_seen_ms) > idle_ms
            || self
                .closing_at_ms
                .is_some_and(|c| now.saturating_sub(c) > TCP_CLOSING_GRACE_MS)
    }
}

/// Flows seen on a merged pipe; while draining only these may continue.
#[derive(Debug, Default)]
pub struct PipeConntrack {
    flows: Mutex<FxHashMap<PipeFlowKey, PipeFlowEntry>>,
}

impl PipeConntrack {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FxHashMap<PipeFlowKey, PipeFlowEntry>> {
        self.flows.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a packet crossing a merged pipe (either direction).
    pub fn record_merged(&self, pkt: &[u8]) {
        self.record_merged_at(pkt, monotonic_ms());
    }

    fn record_merged_at(&self, pkt: &[u8], now: u64) {
        let Some((key, flags)) = parse_pipe_flow(pkt) else {
            return;
        };
        let mut map = self.lock();
        if map.len() >= MAX_PIPE_FLOWS && !map.contains_key(&key) {
            map.retain(|_, e| now.saturating_sub(e.last_seen_ms) <= FULL_TABLE_IDLE_MS);
            if map.len() >= MAX_PIPE_FLOWS {
                return;
            }
        }
        let e = map.entry(key).or_insert(PipeFlowEntry {
            last_seen_ms: now,
            closing_at_ms: None,
        });
        e.last_seen_ms = now;
        if flags.is_bare_syn {
            e.closing_at_ms = None;
        } else if flags.is_closing {
            e.closing_at_ms.get_or_insert(now);
        }
    }

    /// While draining: `true` if `pkt` belongs to a flow established before the
    /// drain started that is neither idle for `idle_ms` nor past its close grace.
    pub fn check_draining(&self, pkt: &[u8], idle_ms: u64) -> bool {
        self.check_draining_at(pkt, idle_ms, monotonic_ms())
    }

    fn check_draining_at(&self, pkt: &[u8], idle_ms: u64, now: u64) -> bool {
        let Some((key, flags)) = parse_pipe_flow(pkt) else {
            return false;
        };
        if flags.is_bare_syn {
            return false;
        }
        let mut map = self.lock();
        let Some(e) = map.get_mut(&key) else {
            return false;
        };
        if e.expired(now, idle_ms) {
            map.remove(&key);
            return false;
        }
        e.last_seen_ms = now;
        if flags.is_closing {
            e.closing_at_ms.get_or_insert(now);
        }
        true
    }

    /// Drops idle/closed flows; returns how many remain.
    pub fn prune(&self, idle_ms: u64) -> usize {
        self.prune_at(idle_ms, monotonic_ms())
    }

    fn prune_at(&self, idle_ms: u64, now: u64) -> usize {
        let mut map = self.lock();
        map.retain(|_, e| !e.expired(now, idle_ms));
        map.len()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }
}

// ---------------------------------------------------------------------------
// Pipe handle
// ---------------------------------------------------------------------------

#[derive(Default, Debug)]
pub struct PipeCounters {
    pub tx_packets: AtomicU64,
    pub rx_packets: AtomicU64,
    pub tx_bytes: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub tx_dropped: AtomicU64,
    pub drain_dropped: AtomicU64,
    pub spoofed_drops: AtomicU64,
}

/// One live Hub-to-Hub federation pipe.
#[derive(Debug)]
pub struct PipeHandle {
    pub remote_hub_id: EndpointId,
    pub remote_hub_id_lower: String,
    pub network_name: String,
    pub hostname: String,
    pub hub_ip: Ipv4Addr,
    pub remote_subnet: Ipv4Net,
    pub conn: Connection,
    pub connected_at: Instant,
    state: AtomicU8,
    drain_started_ms: AtomicU64,
    pub drain_idle_ms: u64,
    pub drain_max_ms: u64,
    pub conntrack: PipeConntrack,
    /// Outbound flows of the hub's own traffic through the pipe, so return
    /// traffic passes an enabled inbound firewall.
    pub inbound_conntrack: PeerConntrack,
    pub counters: PipeCounters,
    next_frag_id: AtomicU16,
    pub cancel: CancellationToken,
    pub ctrl_tx: mpsc::UnboundedSender<FedMsg>,
}

impl PipeHandle {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        remote_hub_id: EndpointId,
        network_name: String,
        hostname: String,
        hub_ip: Ipv4Addr,
        remote_subnet: Ipv4Net,
        conn: Connection,
        drain_idle_ms: u64,
        drain_max_ms: u64,
        cancel: CancellationToken,
        ctrl_tx: mpsc::UnboundedSender<FedMsg>,
    ) -> Self {
        Self {
            remote_hub_id,
            remote_hub_id_lower: remote_hub_id.to_string().to_ascii_lowercase(),
            network_name,
            hostname,
            hub_ip,
            remote_subnet,
            conn,
            connected_at: Instant::now(),
            state: AtomicU8::new(STATE_MERGED),
            drain_started_ms: AtomicU64::new(0),
            drain_idle_ms,
            drain_max_ms,
            conntrack: PipeConntrack::new(),
            inbound_conntrack: PeerConntrack::new(),
            counters: PipeCounters::default(),
            next_frag_id: AtomicU16::new(rand::random()),
            cancel,
            ctrl_tx,
        }
    }

    pub fn pipe_state(&self) -> Option<PipeState> {
        match self.state.load(Relaxed) {
            STATE_MERGED => Some(PipeState::Merged),
            STATE_DRAINING => Some(PipeState::Draining),
            _ => None,
        }
    }

    #[inline]
    pub fn is_draining(&self) -> bool {
        self.state.load(Relaxed) == STATE_DRAINING
    }

    #[inline]
    pub fn is_closed(&self) -> bool {
        self.state.load(Relaxed) == STATE_CLOSED
    }

    /// Moves a merged pipe into draining; `false` if it was not merged.
    pub fn start_draining(&self) -> bool {
        let ok = self
            .state
            .compare_exchange(STATE_MERGED, STATE_DRAINING, Relaxed, Relaxed)
            .is_ok();
        if ok {
            self.drain_started_ms.store(monotonic_ms(), Relaxed);
        }
        ok
    }

    pub fn drain_elapsed_ms(&self) -> Option<u64> {
        if !self.is_draining() {
            return None;
        }
        // 0 = the transition is being published right now: no time elapsed yet.
        let started = self.drain_started_ms.load(Relaxed);
        Some(if started == 0 {
            0
        } else {
            monotonic_ms().saturating_sub(started)
        })
    }

    pub fn mark_closed(&self) {
        self.state.store(STATE_CLOSED, Relaxed);
        self.cancel.cancel();
    }

    /// Data-plane admission for a packet crossing this pipe (either direction).
    /// Merged: always admitted (and tracked). Draining: only established,
    /// non-expired flows, within `drain_max_ms`. Closed: never.
    #[inline]
    pub fn admit_packet(&self, pkt: &[u8]) -> bool {
        match self.state.load(Relaxed) {
            STATE_MERGED => {
                self.conntrack.record_merged(pkt);
                true
            }
            STATE_DRAINING => {
                let within_max = self
                    .drain_elapsed_ms()
                    .is_some_and(|e| e <= self.drain_max_ms);
                let ok = within_max && self.conntrack.check_draining(pkt, self.drain_idle_ms);
                if !ok {
                    self.counters.drain_dropped.fetch_add(1, Relaxed);
                }
                ok
            }
            _ => false,
        }
    }

    #[inline]
    pub fn next_frag_id(&self) -> u16 {
        self.next_frag_id.fetch_add(1, Relaxed)
    }

    /// Sends one IPv4 packet over the pipe, fragmenting when it exceeds the
    /// current max datagram size. Returns `false` (counted as dropped) on failure.
    pub fn send_packet(&self, pkt: &Bytes, max_dgram_override: Option<usize>) -> bool {
        let c = &self.counters;
        let mut frags = Vec::new();
        for _ in 0..2 {
            let max = self
                .conn
                .max_datagram_size()
                .unwrap_or(DEFAULT_MAX_DATAGRAM);
            let max = max_dgram_override.map_or(max, |o| o.min(max));
            let single;
            let datagrams: &[Bytes] = if pkt.len() <= max {
                single = [pkt.clone()];
                &single
            } else {
                frags.clear();
                if fragment_packet(pkt, max, self.next_frag_id(), &mut frags).is_err() {
                    break;
                }
                &frags
            };
            match send_all(&self.conn, datagrams) {
                Ok(()) => {
                    c.tx_packets.fetch_add(1, Relaxed);
                    c.tx_bytes.fetch_add(pkt.len() as u64, Relaxed);
                    return true;
                }
                // PMTU shrank between the size check and the send: retry once.
                Err(SendDatagramError::TooLarge) => continue,
                Err(_) => break,
            }
        }
        c.tx_dropped.fetch_add(1, Relaxed);
        false
    }

    pub fn status(&self) -> PipeStatus {
        let (path, rtt_ms) = if self.conn.close_reason().is_none() {
            let paths = self.conn.paths();
            paths
                .iter()
                .find(|p| p.is_selected())
                .map(|p| {
                    let desc = match p.remote_addr() {
                        TransportAddr::Ip(addr) => format!("direct {addr}"),
                        TransportAddr::Relay(url) => format!("relay {url}"),
                        other => format!("other {other}"),
                    };
                    (Some(desc), Some(p.rtt().as_secs_f64() * 1000.0))
                })
                .unwrap_or((None, None))
        } else {
            (None, None)
        };
        let c = &self.counters;
        PipeStatus {
            endpoint_id: self.remote_hub_id.to_string(),
            network_name: self.network_name.clone(),
            hostname: self.hostname.clone(),
            hub_ip: self.hub_ip,
            remote_subnet: self.remote_subnet,
            state: self.pipe_state().unwrap_or(PipeState::Draining),
            active_flows: self.conntrack.len(),
            path,
            rtt_ms,
            connected_secs: self.connected_at.elapsed().as_secs(),
            drain_elapsed_secs: self.drain_elapsed_ms().map(|ms| ms / 1000),
            tx_packets: c.tx_packets.load(Relaxed),
            rx_packets: c.rx_packets.load(Relaxed),
            tx_bytes: c.tx_bytes.load(Relaxed),
            rx_bytes: c.rx_bytes.load(Relaxed),
            drain_dropped: c.drain_dropped.load(Relaxed),
        }
    }
}

fn send_all(conn: &Connection, datagrams: &[Bytes]) -> Result<(), SendDatagramError> {
    let mut off = 0;
    while off < datagrams.len() {
        match conn.send_many_datagrams(&datagrams[off..])? {
            0 => return Err(SendDatagramError::TooLarge),
            n => off += n,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Federation table
// ---------------------------------------------------------------------------

/// Immutable view of all pipes, swapped atomically on change.
#[derive(Default, Debug)]
pub struct FederationSnapshot {
    pipes: Vec<Arc<PipeHandle>>,
}

impl FederationSnapshot {
    /// Pipe whose remote subnet contains `dst` (closed pipes are skipped).
    #[inline]
    pub fn lookup(&self, dst: Ipv4Addr) -> Option<&Arc<PipeHandle>> {
        self.pipes
            .iter()
            .find(|p| !p.is_closed() && p.remote_subnet.contains(&dst))
    }

    pub fn subnets(&self) -> Vec<Ipv4Net> {
        self.pipes.iter().map(|p| p.remote_subnet).collect()
    }

    #[inline]
    pub fn pipes(&self) -> &[Arc<PipeHandle>] {
        &self.pipes
    }
}

/// First subnet among `existing` (or `local_subnet`) overlapping `candidate`.
fn find_overlap(
    candidate: Ipv4Net,
    local_subnet: Ipv4Net,
    existing: impl IntoIterator<Item = Ipv4Net>,
) -> Option<Ipv4Net> {
    if subnets_overlap(candidate, local_subnet) {
        return Some(local_subnet);
    }
    existing
        .into_iter()
        .find(|net| subnets_overlap(candidate, *net))
}

/// Control-plane registry of federation pipes keyed by remote hub id.
#[derive(Debug)]
pub struct FederationTable {
    inner: RwLock<HashMap<EndpointId, Arc<PipeHandle>>>,
    snapshot: ArcSwap<FederationSnapshot>,
    subnet_tx: watch::Sender<u64>,
}

impl Default for FederationTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FederationTable {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(HashMap::new()),
            snapshot: ArcSwap::from_pointee(FederationSnapshot::default()),
            subnet_tx: watch::Sender::new(0),
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<EndpointId, Arc<PipeHandle>>> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<EndpointId, Arc<PipeHandle>>> {
        self.inner.write().unwrap_or_else(|e| e.into_inner())
    }

    #[inline]
    pub fn snapshot(&self) -> arc_swap::Guard<Arc<FederationSnapshot>> {
        self.snapshot.load()
    }

    /// Returns the subnet (local or of another pipe) that `candidate` overlaps.
    pub fn has_overlap(
        &self,
        candidate: Ipv4Net,
        local_subnet: Ipv4Net,
        ignore_hub: Option<EndpointId>,
    ) -> Option<Ipv4Net> {
        let map = self.read();
        Self::overlap_locked(&map, candidate, local_subnet, ignore_hub)
    }

    fn overlap_locked(
        map: &HashMap<EndpointId, Arc<PipeHandle>>,
        candidate: Ipv4Net,
        local_subnet: Ipv4Net,
        ignore_hub: Option<EndpointId>,
    ) -> Option<Ipv4Net> {
        find_overlap(
            candidate,
            local_subnet,
            map.values()
                .filter(|p| !p.is_closed() && Some(p.remote_hub_id) != ignore_hub)
                .map(|p| p.remote_subnet),
        )
    }

    fn rebuild(&self, map: &HashMap<EndpointId, Arc<PipeHandle>>) {
        let mut pipes: Vec<_> = map.values().cloned().collect();
        pipes.sort_by_key(|p| (p.remote_subnet, p.remote_hub_id));
        self.snapshot.store(Arc::new(FederationSnapshot { pipes }));
        self.subnet_tx.send_modify(|g| *g = g.wrapping_add(1));
    }

    /// Installs `pipe`, replacing any pipe to the same hub (returned).
    pub fn insert(
        &self,
        pipe: Arc<PipeHandle>,
        local_subnet: Ipv4Net,
    ) -> Result<Option<Arc<PipeHandle>>, VpnError> {
        let mut map = self.write();
        if let Some(net) = Self::overlap_locked(
            &map,
            pipe.remote_subnet,
            local_subnet,
            Some(pipe.remote_hub_id),
        ) {
            return Err(VpnError::Protocol(format!(
                "remote subnet {} overlaps {net}",
                pipe.remote_subnet
            )));
        }
        let old = map.insert(pipe.remote_hub_id, pipe);
        self.rebuild(&map);
        Ok(old)
    }

    pub fn remove(&self, id: &EndpointId) -> Option<Arc<PipeHandle>> {
        let mut map = self.write();
        let old = map.remove(id)?;
        self.rebuild(&map);
        Some(old)
    }

    /// Removes `pipe` only if it is still the installed pipe for its hub.
    pub fn remove_if_same(&self, pipe: &Arc<PipeHandle>) -> bool {
        let mut map = self.write();
        if !map
            .get(&pipe.remote_hub_id)
            .is_some_and(|p| Arc::ptr_eq(p, pipe))
        {
            return false;
        }
        map.remove(&pipe.remote_hub_id);
        self.rebuild(&map);
        true
    }

    pub fn get(&self, id: &EndpointId) -> Option<Arc<PipeHandle>> {
        self.read().get(id).cloned()
    }

    pub fn list(&self) -> Vec<Arc<PipeHandle>> {
        self.snapshot.load().pipes.clone()
    }

    pub fn subnets(&self) -> Vec<Ipv4Net> {
        self.snapshot.load().subnets()
    }

    pub fn subscribe_subnets(&self) -> watch::Receiver<u64> {
        self.subnet_tx.subscribe()
    }

    pub fn statuses(&self) -> Vec<PipeStatus> {
        self.snapshot
            .load()
            .pipes
            .iter()
            .map(|p| p.status())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    fn net(s: &str) -> Ipv4Net {
        s.parse().unwrap()
    }

    fn token() -> HubPeerToken {
        HubPeerToken {
            version: HUB_TOKEN_VERSION,
            endpoint_id: *SecretKey::from_bytes(&[3u8; 32]).public().as_bytes(),
            network_name: "east".into(),
            hostname: "hub-east".into(),
            hub_ip: [10, 120, 0, 1],
            subnet_addr: [10, 120, 0, 0],
            subnet_prefix: 20,
            relay_urls: vec!["https://relay.example.com./".into()],
            direct_addrs: vec!["192.0.2.1:4242".parse().unwrap()],
        }
    }

    fn tcp(src: [u8; 4], sp: u16, dst: [u8; 4], dp: u16, flags: u8) -> Vec<u8> {
        let mut p = vec![0u8; 40];
        p[0] = 0x45;
        p[2..4].copy_from_slice(&40u16.to_be_bytes());
        p[8] = 64;
        p[9] = crate::packet::IP_PROTO_TCP;
        p[12..16].copy_from_slice(&src);
        p[16..20].copy_from_slice(&dst);
        p[20..22].copy_from_slice(&sp.to_be_bytes());
        p[22..24].copy_from_slice(&dp.to_be_bytes());
        p[32] = 0x50;
        p[33] = flags;
        p
    }

    const A: [u8; 4] = [10, 100, 0, 5];
    const B: [u8; 4] = [10, 120, 0, 9];

    #[test]
    fn hub_token_roundtrip_and_validation() {
        let t = token();
        let s = t.encode().unwrap();
        assert!(s.starts_with(HUB_TOKEN_PREFIX));
        assert_eq!(HubPeerToken::decode(&s).unwrap(), t);
        let body = s.strip_prefix(HUB_TOKEN_PREFIX).unwrap();
        assert_eq!(
            HubPeerToken::decode(&format!(" dpvnhub://{body}/\n")).unwrap(),
            t
        );
        assert_eq!(t.subnet().unwrap(), net("10.120.0.0/20"));
        assert_eq!(t.endpoint_addr().unwrap().id, t.endpoint_id().unwrap());

        assert!(HubPeerToken::decode(&format!("dpvn:{body}")).is_err());
        assert!(HubPeerToken::decode("dpvnhub:!!!").is_err());
        let mut bad = token();
        bad.version = 9;
        assert!(HubPeerToken::decode(&bad.encode().unwrap()).is_err());
        let mut bad = token();
        bad.subnet_addr = [10, 120, 0, 1];
        assert!(HubPeerToken::decode(&bad.encode().unwrap()).is_err());
        let mut bad = token();
        bad.subnet_prefix = 31;
        assert!(HubPeerToken::decode(&bad.encode().unwrap()).is_err());
        let mut bad = token();
        bad.hub_ip = [10, 120, 0, 0];
        assert!(HubPeerToken::decode(&bad.encode().unwrap()).is_err());
        let mut bad = token();
        bad.hub_ip = [10, 121, 0, 1];
        assert!(HubPeerToken::decode(&bad.encode().unwrap()).is_err());
    }

    #[test]
    fn fed_msg_postcard_roundtrip() {
        let m = FedMsg::MergeRequest {
            version: FED_PROTOCOL_VERSION,
            network_name: "n".into(),
            hostname: "h".into(),
            hub_ip: [10, 1, 0, 1],
            subnet_addr: [10, 1, 0, 0],
            subnet_prefix: 16,
        };
        let b = postcard::to_stdvec(&m).unwrap();
        assert_eq!(postcard::from_bytes::<FedMsg>(&b).unwrap(), m);
    }

    #[test]
    fn overlap_detection() {
        assert!(subnets_overlap(net("10.0.0.0/8"), net("10.120.0.0/20")));
        assert!(subnets_overlap(net("10.120.0.0/20"), net("10.0.0.0/8")));
        assert!(subnets_overlap(net("10.1.0.0/16"), net("10.1.0.0/16")));
        assert!(!subnets_overlap(
            net("10.120.0.0/20"),
            net("10.120.16.0/20")
        ));
        assert!(!subnets_overlap(net("10.100.0.0/16"), net("10.101.0.0/16")));

        let local = net(DEFAULT_LOCAL);
        let pipes = [net("10.120.0.0/20"), net("10.130.0.0/20")];
        assert_eq!(
            find_overlap(net("10.100.4.0/24"), local, pipes),
            Some(local)
        );
        assert_eq!(
            find_overlap(net("10.130.8.0/22"), local, pipes),
            Some(net("10.130.0.0/20"))
        );
        assert_eq!(find_overlap(net("10.140.0.0/20"), local, pipes), None);

        let table = FederationTable::new();
        assert_eq!(
            table.has_overlap(net("10.100.0.0/24"), local, None),
            Some(local)
        );
        assert_eq!(table.has_overlap(net("10.140.0.0/20"), local, None), None);
        assert!(
            table
                .snapshot()
                .lookup(Ipv4Addr::new(10, 140, 0, 1))
                .is_none()
        );
    }

    const DEFAULT_LOCAL: &str = "10.100.0.0/16";

    #[test]
    fn pipe_flow_key_is_bidirectional() {
        let (k1, f1) = parse_pipe_flow(&tcp(A, 40000, B, 22, TCP_FLAG_SYN)).unwrap();
        let (k2, f2) = parse_pipe_flow(&tcp(B, 22, A, 40000, TCP_FLAG_SYN | TCP_FLAG_ACK)).unwrap();
        assert_eq!(k1, k2);
        assert!(f1.is_bare_syn && !f2.is_bare_syn);
        let u1 = crate::packet::build_ipv4_udp_ports(A.into(), B.into(), 5000, 53, b"x", false);
        let u2 = crate::packet::build_ipv4_udp_ports(B.into(), A.into(), 53, 5000, b"y", false);
        assert_eq!(
            parse_pipe_flow(&u1).unwrap().0,
            parse_pipe_flow(&u2).unwrap().0
        );
        assert_ne!(parse_pipe_flow(&u1).unwrap().0, k1);
    }

    #[test]
    fn conntrack_drain_semantics() {
        let ct = PipeConntrack::new();
        let est = tcp(A, 40000, B, 22, TCP_FLAG_ACK);
        let reply = tcp(B, 22, A, 40000, TCP_FLAG_ACK);
        ct.record_merged_at(&tcp(A, 40000, B, 22, TCP_FLAG_SYN), 1_000);
        ct.record_merged_at(&reply, 1_010);
        assert_eq!(ct.len(), 1);

        // Established flow continues in both directions while draining.
        assert!(ct.check_draining_at(&est, 15_000, 2_000));
        assert!(ct.check_draining_at(&reply, 15_000, 3_000));
        // New flows and bare SYNs are refused.
        assert!(!ct.check_draining_at(&tcp(A, 40001, B, 22, TCP_FLAG_ACK), 15_000, 3_000));
        assert!(!ct.check_draining_at(&tcp(A, 40000, B, 22, TCP_FLAG_SYN), 15_000, 3_000));

        // FIN starts the close grace; packets within grace pass, after it they fail.
        assert!(ct.check_draining_at(
            &tcp(A, 40000, B, 22, TCP_FLAG_FIN | TCP_FLAG_ACK),
            15_000,
            4_000
        ));
        assert!(ct.check_draining_at(&reply, 15_000, 4_000 + TCP_CLOSING_GRACE_MS));
        assert!(!ct.check_draining_at(&reply, 15_000, 4_001 + TCP_CLOSING_GRACE_MS));
        assert!(ct.is_empty());

        // Idle expiry.
        let u1 = crate::packet::build_ipv4_udp_ports(A.into(), B.into(), 5000, 53, b"x", false);
        ct.record_merged_at(&u1, 10_000);
        assert_eq!(ct.prune_at(15_000, 20_000), 1);
        assert!(ct.check_draining_at(&u1, 15_000, 24_000));
        assert!(!ct.check_draining_at(&u1, 15_000, 39_001));
        assert!(ct.is_empty());

        // RST with prune.
        ct.record_merged_at(&est, 50_000);
        ct.record_merged_at(&tcp(B, 22, A, 40000, TCP_FLAG_RST), 50_100);
        assert_eq!(ct.prune_at(15_000, 50_100 + TCP_CLOSING_GRACE_MS), 1);
        assert_eq!(ct.prune_at(15_000, 50_101 + TCP_CLOSING_GRACE_MS), 0);

        // A fresh SYN on a merged pipe resets a stale closing mark.
        ct.record_merged_at(&tcp(A, 40000, B, 22, TCP_FLAG_FIN), 60_000);
        ct.record_merged_at(&tcp(A, 40000, B, 22, TCP_FLAG_SYN), 60_010);
        assert_eq!(ct.prune_at(15_000, 70_000), 1);
    }
}
