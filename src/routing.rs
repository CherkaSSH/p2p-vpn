//! Lock-free data-plane routing and the control-plane peer registry.
//!
//! The hot path only touches [`RouteSnapshot`] (behind `ArcSwap`) and per-peer
//! `ArcSwapOption<ActiveConn>`; neither takes a lock. The registry's `RwLock`
//! is a std lock that is never held across an `.await`.

use arc_swap::{ArcSwap, ArcSwapOption, Guard};
use ipnet::Ipv4Net;
use iroh::{
    EndpointAddr, EndpointId, RelayUrl, TransportAddr,
    endpoint::{Connection, Side, VarInt},
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::{
    config::{PersistedPeer, is_assignable},
    firewall::PeerConntrack,
    protocol::PeerRecord,
    transport::{lane, route, task},
    tun::TunFrame,
};

fn monotonic_ms() -> u64 {
    static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
    EPOCH.elapsed().as_millis() as u64 + 1
}

#[derive(Default, Debug)]
pub struct PeerCounters {
    pub tx_bytes: AtomicU64,
    pub tx_packets: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub rx_packets: AtomicU64,
    pub tx_dropped: AtomicU64,
    pub rx_dropped: AtomicU64,
    pub spoofed_drops: AtomicU64,
    pub firewall_drops: AtomicU64,
    pub frag_tx: AtomicU64,
    pub frag_rx: AtomicU64,
    pub frag_dropped: AtomicU64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CounterSnapshot {
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub tx_dropped: u64,
    pub rx_dropped: u64,
    pub spoofed_drops: u64,
    #[serde(default)]
    pub firewall_drops: u64,
    pub frag_tx: u64,
    pub frag_rx: u64,
    pub frag_dropped: u64,
}

impl PeerCounters {
    #[inline]
    pub fn add(counter: &AtomicU64, n: u64) {
        counter.fetch_add(n, Relaxed);
    }

    pub fn snapshot(&self) -> CounterSnapshot {
        CounterSnapshot {
            tx_bytes: self.tx_bytes.load(Relaxed),
            tx_packets: self.tx_packets.load(Relaxed),
            rx_bytes: self.rx_bytes.load(Relaxed),
            rx_packets: self.rx_packets.load(Relaxed),
            tx_dropped: self.tx_dropped.load(Relaxed),
            rx_dropped: self.rx_dropped.load(Relaxed),
            spoofed_drops: self.spoofed_drops.load(Relaxed),
            firewall_drops: self.firewall_drops.load(Relaxed),
            frag_tx: self.frag_tx.load(Relaxed),
            frag_rx: self.frag_rx.load(Relaxed),
            frag_dropped: self.frag_dropped.load(Relaxed),
        }
    }
}

/// Parallel QUIC stream lanes for ordered high-throughput bulk (TCP) traffic.
#[derive(Debug)]
pub struct BulkTxPool {
    pub lanes: Vec<mpsc::Sender<(u64, TunFrame)>>,
    pub next_seq: AtomicU64,
    pub vnet_hdr: bool,
    pub broken: AtomicBool,
    pub cancel: CancellationToken,
}

impl BulkTxPool {
    #[inline]
    pub fn is_usable(&self) -> bool {
        lane::usable(self.lanes.len(), self.broken.load(Relaxed))
    }

    pub fn mark_broken(&self) {
        if !self.broken.swap(true, Relaxed) {
            self.cancel.cancel();
        }
    }

    /// Non-blocking enqueue onto the lane with the most free queue space.
    /// `next_seq` is only incremented when a slot is guaranteed available.
    #[inline]
    pub fn try_enqueue(&self, frame: TunFrame) -> Result<(), TunFrame> {
        lane::try_enqueue(&mut LanePool(self), frame)
    }

    /// The frame is returned unchanged on error. A broken pool permits
    /// datagram fallback, while a timeout drops the frame without a gap.
    pub async fn enqueue_wait(
        &self,
        frame: TunFrame,
        timeout: Duration,
    ) -> Result<(), (TunFrame, bool)> {
        let wait = |index: usize| reserve_lane(&self.lanes[index], timeout);
        lane::enqueue_wait(&mut LanePool(self), frame, wait).await
    }
}

async fn reserve_lane(
    lane: &mpsc::Sender<(u64, TunFrame)>,
    timeout: Duration,
) -> lane::Reserve<mpsc::Permit<'_, (u64, TunFrame)>> {
    match tokio::time::timeout(timeout, lane.reserve()).await {
        Ok(Ok(permit)) => lane::Reserve::Ready(permit),
        Ok(Err(_)) => lane::Reserve::Closed,
        Err(_) => lane::Reserve::Full,
    }
}

struct LanePool<'a>(&'a BulkTxPool);

impl<'a> lane::Pool<TunFrame> for LanePool<'a> {
    type Permit = mpsc::Permit<'a, (u64, TunFrame)>;

    fn len(&self) -> usize {
        self.0.lanes.len()
    }

    fn broken(&self) -> bool {
        self.0.broken.load(Relaxed)
    }

    fn mark_broken(&self) {
        self.0.mark_broken();
    }

    fn head(&self) -> u64 {
        self.0.next_seq.load(Relaxed)
    }

    fn capacity(&mut self, index: usize) -> usize {
        self.0.lanes[index].capacity()
    }

    fn reserve(&self, index: usize) -> lane::Reserve<Self::Permit> {
        match self.0.lanes[index].try_reserve() {
            Ok(permit) => lane::Reserve::Ready(permit),
            Err(mpsc::error::TrySendError::Full(_)) => lane::Reserve::Full,
            Err(mpsc::error::TrySendError::Closed(_)) => lane::Reserve::Closed,
        }
    }

    fn commit(&mut self, permit: Self::Permit, frame: TunFrame) {
        let seq = self.0.next_seq.fetch_add(1, Relaxed);
        permit.send((seq, frame));
    }
}

#[derive(Default, Debug)]
struct ServerLaneCollector {
    expected: usize,
    vnet_hdr: bool,
    published: bool,
    lanes: Vec<tokio::sync::mpsc::Sender<(u64, crate::tun::TunFrame)>>,
}

/// The authenticated connection currently carrying a peer's traffic.
#[derive(Debug)]
pub struct ActiveConn {
    pub conn: Connection,
    pub stable_id: usize,
    pub virtual_ip: Ipv4Addr,
    pub connected_at: Instant,
    /// The peer's process-start sequence (Hello `timestamp_ms`).
    pub peer_seq: u64,
    /// TLS keying material exported from this primary connection (binds bulk lanes).
    pub primary_ekm: [u8; 32],
    /// Parallel bulk data lanes, populated once negotiated and dialed/accepted.
    pub bulk: ArcSwapOption<BulkTxPool>,
    /// Cancels all bulk lanes belonging to this primary connection.
    pub bulk_cancel: CancellationToken,
    /// Last peer exchange received on this connection, for the local topology view only.
    pub(crate) advertised: Mutex<Vec<[u8; 32]>>,
    server_lanes: Mutex<ServerLaneCollector>,
}

impl ActiveConn {
    pub fn bulk_pool(&self) -> Guard<Option<Arc<BulkTxPool>>> {
        self.bulk.load()
    }

    pub fn install_bulk_pool(
        &self,
        lanes: Vec<tokio::sync::mpsc::Sender<(u64, crate::tun::TunFrame)>>,
        vnet_hdr: bool,
    ) {
        if lanes.is_empty() {
            return;
        }
        self.bulk.store(Some(Arc::new(BulkTxPool {
            lanes,
            next_seq: AtomicU64::new(0),
            vnet_hdr,
            broken: AtomicBool::new(false),
            cancel: self.bulk_cancel.clone(),
        })));
    }

    pub fn configure_server_bulk(&self, expected: usize, vnet_hdr: bool) -> bool {
        let mut c = self.server_lanes.lock().unwrap_or_else(|e| e.into_inner());
        c.expected = expected;
        c.vnet_hdr = vnet_hdr;
        if lane::publish(c.published, c.lanes.len(), expected, false) {
            c.published = true;
            let lanes = std::mem::take(&mut c.lanes);
            drop(c);
            self.install_bulk_pool(lanes, vnet_hdr);
            return true;
        }
        false
    }

    pub fn add_server_lane(
        &self,
        tx: tokio::sync::mpsc::Sender<(u64, crate::tun::TunFrame)>,
    ) -> bool {
        let mut c = self.server_lanes.lock().unwrap_or_else(|e| e.into_inner());
        if c.published {
            return false;
        }
        c.lanes.push(tx);
        if lane::publish(c.published, c.lanes.len(), c.expected, false) {
            c.published = true;
            let vnet_hdr = c.vnet_hdr;
            let lanes = std::mem::take(&mut c.lanes);
            drop(c);
            self.install_bulk_pool(lanes, vnet_hdr);
            return true;
        }
        false
    }

    pub fn flush_server_bulk(&self) -> bool {
        let mut c = self.server_lanes.lock().unwrap_or_else(|e| e.into_inner());
        if !lane::publish(c.published, c.lanes.len(), c.expected, true) {
            return false;
        }
        c.published = true;
        let vnet_hdr = c.vnet_hdr;
        let lanes = std::mem::take(&mut c.lanes);
        drop(c);
        self.install_bulk_pool(lanes, vnet_hdr);
        true
    }
}
/// Per-peer state shared between the data plane and the control plane.
#[derive(Debug)]
pub struct PeerHandle {
    pub endpoint_id: EndpointId,
    /// Lowercase string form of `endpoint_id`, precomputed for allocation-free firewall matching.
    pub endpoint_id_lower: String,
    pub active: ArcSwapOption<ActiveConn>,
    pub counters: PeerCounters,
    pub conntrack: PeerConntrack,
    next_frag_id: AtomicU16,
    last_demand_ms: AtomicU64,
    /// Last time data-plane traffic crossed this peer (for lazy idle disconnect).
    last_traffic_ms: AtomicU64,
    /// Remote lazy peer closed with `idle timeout`: park eager supervisor until
    /// real outbound traffic (`signal_demand`) or peer reconnect.
    idle_parked: AtomicBool,
    /// Wakes this peer's supervisor (demand, PEX/mDNS news, connection loss).
    pub demand_notify: Notify,
}

impl PeerHandle {
    pub fn new(endpoint_id: EndpointId) -> Self {
        Self {
            endpoint_id,
            endpoint_id_lower: endpoint_id.to_string().to_ascii_lowercase(),
            active: ArcSwapOption::empty(),
            counters: PeerCounters::default(),
            conntrack: PeerConntrack::new(),
            next_frag_id: AtomicU16::new(rand::random()),
            last_demand_ms: AtomicU64::new(0),
            last_traffic_ms: AtomicU64::new(monotonic_ms()),
            idle_parked: AtomicBool::new(false),
            demand_notify: Notify::new(),
        }
    }
    #[inline]
    pub fn active_conn(&self) -> Guard<Option<Arc<ActiveConn>>> {
        self.active.load()
    }

    /// `true` if an active connection exists and has not been closed.
    pub fn is_connected(&self) -> bool {
        self.active
            .load()
            .as_ref()
            .is_some_and(|a| a.conn.close_reason().is_none())
    }

    #[inline]
    pub fn next_frag_id(&self) -> u16 {
        self.next_frag_id.fetch_add(1, Relaxed)
    }

    /// Outbound traffic for a disconnected peer: wake the dialer, at most once
    /// every two seconds.
    pub fn signal_demand(&self) {
        let unparked = self.idle_parked.swap(false, Relaxed);
        let now = monotonic_ms();
        let last = self.last_demand_ms.load(Relaxed);
        if !task::wake(unparked, now, last) {
            return;
        }
        if unparked
            || self
                .last_demand_ms
                .compare_exchange(last, now, Relaxed, Relaxed)
                .is_ok()
        {
            self.last_demand_ms.store(now, Relaxed);
            self.demand_notify.notify_one();
        }
    }

    /// `true` while a non-lazy node is parked after a remote lazy peer closed for idleness.
    pub fn is_idle_parked(&self) -> bool {
        self.idle_parked.load(Relaxed)
    }

    /// Marks/clears the remote-idle parked state.
    pub fn set_idle_parked(&self, parked: bool) {
        self.idle_parked.store(parked, Relaxed);
    }
    /// Unconditionally wakes the supervisor.
    pub fn wake(&self) {
        self.demand_notify.notify_one();
    }

    /// Marks data-plane activity. Stores at most once per second, so the hot
    /// path is a relaxed load almost always (no cache-line ping-pong).
    #[inline]
    pub fn touch_traffic(&self) {
        let now = monotonic_ms();
        if task::refresh_clock(now, self.last_traffic_ms.load(Relaxed)) {
            self.last_traffic_ms.store(now, Relaxed);
        }
    }

    /// Restarts the idle clock (e.g. when a fresh connection is installed).
    pub fn reset_traffic_clock(&self) {
        self.last_traffic_ms.store(monotonic_ms(), Relaxed);
        self.idle_parked.store(false, Relaxed);
    }

    /// Milliseconds since the last data-plane traffic (1 s resolution).
    pub fn idle_ms(&self) -> u64 {
        monotonic_ms().saturating_sub(self.last_traffic_ms.load(Relaxed))
    }
}

impl From<Ipv4Net> for route::Subnet {
    fn from(net: Ipv4Net) -> Self {
        Self {
            first: net.network().into(),
            last: net.broadcast().into(),
        }
    }
}

impl route::Peer for Arc<PeerHandle> {
    fn endpoint(&self) -> &[u8; 32] {
        self.endpoint_id.as_bytes()
    }
}

/// Where a destination is routed.
#[derive(Clone, Copy, Debug)]
pub enum RouteTarget<'a> {
    /// The peer owns the destination address.
    Direct(&'a Arc<PeerHandle>),
    /// A hub forwards to the destination (federated subnet or another spoke).
    ViaHub(&'a Arc<PeerHandle>),
}

/// Immutable `virtual IP -> peer` map swapped atomically on change.
#[derive(Default, Debug)]
pub struct RouteSnapshot {
    by_ip: FxHashMap<u32, Arc<PeerHandle>>,
    peers: Vec<Arc<PeerHandle>>,
    local_subnet: route::Subnet,
    /// Remote federated subnets and the hub that routes them, sorted.
    remote_subnets: Vec<(route::Subnet, Arc<PeerHandle>)>,
    /// Hub that forwards between spokes of the local subnet (spoke role).
    hub_fallback: Option<Arc<PeerHandle>>,
}

impl RouteSnapshot {
    #[inline]
    pub fn lookup(&self, dst: Ipv4Addr) -> Option<&Arc<PeerHandle>> {
        self.lookup_target(dst).map(|t| match t {
            RouteTarget::Direct(p) | RouteTarget::ViaHub(p) => p,
        })
    }

    /// Direct peer first, then a hub advertising a remote subnet containing
    /// `dst`, then the spoke-forwarding hub for other addresses of the local subnet.
    #[inline]
    pub fn lookup_target(&self, dst: Ipv4Addr) -> Option<RouteTarget<'_>> {
        self.target(dst.into()).map(|t| match t {
            route::Target::Direct(p) => RouteTarget::Direct(p),
            route::Target::ViaHub(p) => RouteTarget::ViaHub(p),
        })
    }

    #[inline]
    pub(crate) fn target(&self, dst: u32) -> Option<route::Target<'_, Arc<PeerHandle>>> {
        route::lookup_target(
            dst,
            self.by_ip.get(&dst),
            &self.remote_subnets,
            self.local_subnet,
            self.hub_fallback.as_ref(),
        )
    }

    /// Is this hub authorized to relay traffic for `src`?
    pub fn is_valid_hub_routed_src(&self, src: Ipv4Addr, hub_id: &EndpointId) -> bool {
        route::valid_hub_source(
            src.into(),
            hub_id.as_bytes(),
            &self.remote_subnets,
            self.local_subnet,
            self.hub_fallback.as_ref(),
        )
    }

    /// All peers with an assigned virtual IP (used for LAN broadcast/multicast fan-out).
    #[inline]
    pub fn all_peers(&self) -> &[Arc<PeerHandle>] {
        &self.peers
    }

    pub fn len(&self) -> usize {
        self.by_ip.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_ip.is_empty()
    }
}

/// Mutable, non-hot-path knowledge about a peer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerInfo {
    pub virtual_ip: Option<Ipv4Addr>,
    pub hostname: String,
    pub relay_urls: Vec<String>,
    pub direct_addrs: Vec<SocketAddr>,
    pub last_seen_ms: u64,
    pub seq: u64,
}

impl PeerInfo {
    pub fn endpoint_addr(&self, id: EndpointId) -> EndpointAddr {
        let relays = self
            .relay_urls
            .iter()
            .filter_map(|u| u.parse::<RelayUrl>().ok())
            .map(TransportAddr::Relay);
        let ips = self.direct_addrs.iter().copied().map(TransportAddr::Ip);
        EndpointAddr::from_parts(id, relays.chain(ips))
    }
}

#[derive(Debug)]
pub struct PeerEntry {
    pub handle: Arc<PeerHandle>,
    pub info: PeerInfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateSource {
    /// The peer itself, during an authenticated handshake (Hello).
    Authoritative,
    /// The peer describing itself in PEX over its live, authenticated
    /// connection: may refresh addresses/hostname, never the virtual IP.
    SelfUpdate,
    /// Second-hand: config, persisted state, PEX about third parties, mDNS.
    Gossip,
}

/// Upper bound on second-hand peer entries (authenticated peers always fit).
pub const MAX_KNOWN_PEERS: usize = 1024;

#[derive(Debug)]
pub enum RegisterOutcome {
    Added(Arc<PeerHandle>),
    Updated(Arc<PeerHandle>),
    Unchanged(Arc<PeerHandle>),
    /// Older than what we already know (or nothing to update).
    Stale,
    /// The record describes this node.
    IsLocal,
    /// IP outside the subnet, or network/broadcast address.
    InvalidIp,
    /// Too many known peers to accept second-hand knowledge.
    RegistryFull,
    ConflictsWithLocal {
        winner_id: EndpointId,
    },
    ConflictsWithPeer {
        winner_id: EndpointId,
    },
}

impl RegisterOutcome {
    pub fn handle(&self) -> Option<&Arc<PeerHandle>> {
        match self {
            Self::Added(h) | Self::Updated(h) | Self::Unchanged(h) => Some(h),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Replaced,
    RejectedDuplicate,
    NotRegistered,
}

/// What to do with a freshly authenticated connection given the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallDecision {
    Install,
    /// Install the new connection and close the old one with this code/reason.
    Replace(u32, &'static [u8]),
    /// Close the new connection.
    Reject(u32, &'static [u8]),
}

/// The connection initiated by the smaller endpoint id is canonical.
pub fn is_canonical(local_id: &EndpointId, peer_id: &EndpointId, side: Side) -> bool {
    (local_id < peer_id) == side.is_client()
}

/// Connection deduplication; both sides reach the same verdict.
/// `old` is `(side, is_closed, peer_seq)` of the currently active connection.
///
/// A strictly newer peer sequence means the peer restarted: its new
/// connection wins whatever its direction (the old one is half-open).
/// Otherwise the connection dialed by the smaller endpoint id wins.
pub fn decide_install(
    local_id: &EndpointId,
    peer_id: &EndpointId,
    new_side: Side,
    new_seq: u64,
    old: Option<(Side, bool, u64)>,
) -> InstallDecision {
    let Some((old_side, old_closed, old_seq)) = old else {
        return InstallDecision::Install;
    };
    if old_closed {
        return InstallDecision::Install;
    }
    if new_seq > old_seq {
        return InstallDecision::Replace(3, b"peer restarted");
    }
    if new_seq < old_seq {
        return InstallDecision::Reject(2, b"stale session");
    }
    let new_canon = is_canonical(local_id, peer_id, new_side);
    let old_canon = is_canonical(local_id, peer_id, old_side);
    match (new_canon, old_canon) {
        (true, false) => InstallDecision::Replace(2, b"superseded"),
        (false, true) => InstallDecision::Reject(2, b"duplicate"),
        // Same direction: reconnected before the old one timed out.
        _ => InstallDecision::Replace(3, b"reconnected"),
    }
}

#[derive(Default)]
struct RegistryInner {
    peers: HashMap<EndpointId, PeerEntry>,
    /// Per-hub advertised routes: `(remote federated subnets, forwards between spokes)`.
    hub_routes: HashMap<EndpointId, (Vec<Ipv4Net>, bool)>,
}

/// Control-plane registry of every known peer.
pub struct PeerRegistry {
    local_id: EndpointId,
    local_ip: Ipv4Addr,
    subnet: Ipv4Net,
    routes: Arc<ArcSwap<RouteSnapshot>>,
    inner: RwLock<RegistryInner>,
    /// Bumped whenever peer knowledge changes, to trigger PEX pushes.
    pex_gen: watch::Sender<u64>,
    state_dirty: AtomicBool,
}

impl PeerRegistry {
    pub fn new(local_id: EndpointId, local_ip: Ipv4Addr, subnet: Ipv4Net) -> Self {
        Self {
            local_id,
            local_ip,
            subnet,
            routes: Arc::new(ArcSwap::from_pointee(RouteSnapshot::default())),
            inner: RwLock::new(RegistryInner::default()),
            pex_gen: watch::Sender::new(0),
            state_dirty: AtomicBool::new(false),
        }
    }

    pub fn local_id(&self) -> EndpointId {
        self.local_id
    }

    pub fn local_ip(&self) -> Ipv4Addr {
        self.local_ip
    }

    pub fn subnet(&self) -> Ipv4Net {
        self.subnet
    }

    pub fn routes(&self) -> &Arc<ArcSwap<RouteSnapshot>> {
        &self.routes
    }

    pub fn subscribe_pex(&self) -> watch::Receiver<u64> {
        self.pex_gen.subscribe()
    }

    /// Returns and clears the "needs persisting" flag.
    pub fn take_dirty(&self) -> bool {
        self.state_dirty.swap(false, Relaxed)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, RegistryInner> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, RegistryInner> {
        self.inner.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn contains(&self, id: &EndpointId) -> bool {
        self.read().peers.contains_key(id)
    }

    pub fn peer(&self, id: &EndpointId) -> Option<Arc<PeerHandle>> {
        self.read().peers.get(id).map(|e| e.handle.clone())
    }

    pub fn peer_info(&self, id: &EndpointId) -> Option<PeerInfo> {
        self.read().peers.get(id).map(|e| e.info.clone())
    }

    pub fn peer_ids(&self) -> Vec<EndpointId> {
        self.read().peers.keys().copied().collect()
    }

    /// Snapshot of all peers, sorted by virtual IP.
    pub fn entries(&self) -> Vec<(EndpointId, PeerInfo, Arc<PeerHandle>)> {
        let mut v: Vec<_> = self
            .read()
            .peers
            .iter()
            .map(|(id, e)| (*id, e.info.clone(), e.handle.clone()))
            .collect();
        v.sort_by_key(|(id, info, _)| (info.virtual_ip, *id));
        v
    }

    pub fn dial_addr(&self, id: &EndpointId) -> Option<EndpointAddr> {
        self.read().peers.get(id).map(|e| e.info.endpoint_addr(*id))
    }

    fn rebuild_routes(&self, inner: &RegistryInner) {
        let mut by_ip = FxHashMap::with_capacity_and_hasher(inner.peers.len(), Default::default());
        let mut peers = Vec::with_capacity(inner.peers.len());
        for e in inner.peers.values() {
            if let Some(ip) = e.info.virtual_ip {
                by_ip.insert(u32::from(ip), e.handle.clone());
                peers.push(e.handle.clone());
            }
        }
        let mut remote_subnets: Vec<(Ipv4Net, Arc<PeerHandle>)> = inner
            .hub_routes
            .iter()
            .filter_map(|(id, (nets, _))| Some((nets, &inner.peers.get(id)?.handle)))
            .flat_map(|(nets, h)| nets.iter().map(move |n| (*n, h.clone())))
            .collect();
        remote_subnets.sort_by_key(|(net, h)| (*net, h.endpoint_id));
        let mut forwarders: Vec<&Arc<PeerHandle>> = inner
            .hub_routes
            .iter()
            .filter(|(_, (_, fwd))| *fwd)
            .filter_map(|(id, _)| inner.peers.get(id).map(|e| &e.handle))
            .collect();
        forwarders.sort_by_key(|h| h.endpoint_id);
        let hub_fallback = forwarders
            .iter()
            .find(|h| h.is_connected())
            .or_else(|| forwarders.first())
            .map(|h| Arc::clone(h));
        self.routes.store(Arc::new(RouteSnapshot {
            by_ip,
            peers,
            local_subnet: self.subnet.into(),
            remote_subnets: remote_subnets
                .into_iter()
                .map(|(net, peer)| (net.into(), peer))
                .collect(),
            hub_fallback,
        }));
    }

    /// Records the routes a hub advertised via `RouteUpdate`.
    pub fn set_hub_routes(
        &self,
        hub_id: EndpointId,
        remote_subnets: Vec<Ipv4Net>,
        hub_forwards_spokes: bool,
    ) {
        let mut inner = self.write();
        inner
            .hub_routes
            .insert(hub_id, (remote_subnets, hub_forwards_spokes));
        self.rebuild_routes(&inner);
    }

    /// Forgets a hub's advertised routes.
    pub fn clear_hub_routes(&self, hub_id: &EndpointId) {
        let mut inner = self.write();
        if inner.hub_routes.remove(hub_id).is_some() {
            self.rebuild_routes(&inner);
        }
    }

    /// Deduplicated, sorted remote subnets advertised by known hubs.
    pub fn advertised_remote_subnets(&self) -> Vec<Ipv4Net> {
        let inner = self.read();
        let mut out: Vec<Ipv4Net> = inner
            .hub_routes
            .iter()
            .filter(|(id, _)| inner.peers.contains_key(*id))
            .flat_map(|(_, (nets, _))| nets.iter().copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn changed(&self) {
        self.state_dirty.store(true, Relaxed);
        self.bump_pex();
    }

    /// Triggers a PEX push on every connection.
    pub fn bump_pex(&self) {
        self.pex_gen.send_modify(|g| *g = g.wrapping_add(1));
    }

    /// Adds or updates a peer. Virtual-IP collisions: a live (connected)
    /// holder always keeps its address; only an authenticated handshake may
    /// take an address from an offline holder; gossip never evicts anyone.
    pub fn register_or_update_peer(
        &self,
        peer_id: EndpointId,
        info: PeerInfo,
        source: UpdateSource,
    ) -> RegisterOutcome {
        let mut inner = self.write();
        let (outcome, routes_changed) = self.register_locked(&mut inner, peer_id, info, source);
        self.finish_update(inner, &outcome, routes_changed);
        outcome
    }

    fn finish_update(
        &self,
        inner: std::sync::RwLockWriteGuard<'_, RegistryInner>,
        outcome: &RegisterOutcome,
        routes_changed: bool,
    ) {
        if routes_changed {
            self.rebuild_routes(&inner);
        }
        drop(inner);
        if routes_changed
            || matches!(
                outcome,
                RegisterOutcome::Added(_) | RegisterOutcome::Updated(_)
            )
        {
            self.changed();
        }
    }

    fn register_locked(
        &self,
        inner: &mut RegistryInner,
        peer_id: EndpointId,
        mut info: PeerInfo,
        source: UpdateSource,
    ) -> (RegisterOutcome, bool) {
        if peer_id == self.local_id {
            return (RegisterOutcome::IsLocal, false);
        }
        match (inner.peers.get(&peer_id), source) {
            (Some(existing), UpdateSource::Gossip) => {
                if existing.handle.is_connected() {
                    // The peer speaks for itself over the live connection.
                    return (RegisterOutcome::Unchanged(existing.handle.clone()), false);
                }
                if (info.seq, info.last_seen_ms) <= (existing.info.seq, existing.info.last_seen_ms)
                {
                    return (RegisterOutcome::Stale, false);
                }
                if info.virtual_ip.is_none() {
                    info.virtual_ip = existing.info.virtual_ip;
                }
            }
            (Some(existing), UpdateSource::SelfUpdate) => {
                info.virtual_ip = existing.info.virtual_ip;
                info.seq = existing.info.seq;
            }
            (None, UpdateSource::SelfUpdate) => return (RegisterOutcome::Stale, false),
            (None, UpdateSource::Gossip) if inner.peers.len() >= MAX_KNOWN_PEERS => {
                return (RegisterOutcome::RegistryFull, false);
            }
            _ => {}
        }
        if let Some(ip) = info.virtual_ip {
            if !is_assignable(ip, self.subnet) {
                return (RegisterOutcome::InvalidIp, false);
            }
            if ip == self.local_ip {
                let winner_id = self.local_id.min(peer_id);
                return (RegisterOutcome::ConflictsWithLocal { winner_id }, false);
            }
        }

        let mut routes_changed = false;
        if let Some(ip) = info.virtual_ip
            && source != UpdateSource::SelfUpdate
        {
            let holder = inner
                .peers
                .iter()
                .find(|(id, e)| **id != peer_id && e.info.virtual_ip == Some(ip))
                .map(|(id, e)| (*id, e.handle.is_connected()));
            if let Some((other_id, other_live)) = holder {
                if source != UpdateSource::Authoritative || other_live {
                    return (
                        RegisterOutcome::ConflictsWithPeer {
                            winner_id: other_id,
                        },
                        false,
                    );
                }
                warn!(%ip, new = %peer_id.fmt_short(), old = %other_id.fmt_short(), "virtual IP taken over from offline peer");
                if let Some(loser) = inner.peers.get_mut(&other_id) {
                    loser.info.virtual_ip = None;
                }
                routes_changed = true;
            }
        }

        let firsthand = source != UpdateSource::Gossip;
        let now = crate::unix_ms();
        let outcome = match inner.peers.get_mut(&peer_id) {
            Some(entry) => {
                let old = entry.info.clone();
                let e = &mut entry.info;
                if firsthand {
                    e.last_seen_ms = now;
                    e.seq = e.seq.max(info.seq);
                } else {
                    e.last_seen_ms = e.last_seen_ms.max(info.last_seen_ms);
                    e.seq = info.seq;
                }
                if info.virtual_ip.is_some() {
                    routes_changed |= e.virtual_ip != info.virtual_ip;
                    e.virtual_ip = info.virtual_ip;
                }
                if !info.hostname.is_empty() {
                    e.hostname = info.hostname;
                }
                // Empty lists usually mean "not discovered yet", not "gone".
                if !info.relay_urls.is_empty() {
                    e.relay_urls = info.relay_urls;
                }
                if !info.direct_addrs.is_empty() {
                    e.direct_addrs = info.direct_addrs;
                }
                let material = old.virtual_ip != e.virtual_ip
                    || old.hostname != e.hostname
                    || old.relay_urls != e.relay_urls
                    || old.direct_addrs != e.direct_addrs;
                if material {
                    RegisterOutcome::Updated(entry.handle.clone())
                } else {
                    RegisterOutcome::Unchanged(entry.handle.clone())
                }
            }
            None => {
                if firsthand {
                    info.last_seen_ms = now;
                }
                routes_changed |= info.virtual_ip.is_some();
                let handle = Arc::new(PeerHandle::new(peer_id));
                inner.peers.insert(
                    peer_id,
                    PeerEntry {
                        handle: handle.clone(),
                        info,
                    },
                );
                RegisterOutcome::Added(handle)
            }
        };
        (outcome, routes_changed)
    }

    /// Registers an authenticated peer and installs its connection in one
    /// step. A connection that loses deduplication leaves no trace in the
    /// registry or routes. `Err` carries a registration rejection (e.g. IP conflict).
    pub fn register_and_install(
        &self,
        peer_id: EndpointId,
        info: PeerInfo,
        conn: Connection,
        primary_ekm: [u8; 32],
        bulk_cancel: CancellationToken,
    ) -> Result<(Arc<PeerHandle>, InstallOutcome), RegisterOutcome> {
        let mut inner = self.write();
        if let Some(entry) = inner.peers.get(&peer_id) {
            let decision = self.decide_for(&entry.handle, &peer_id, &conn, info.seq);
            if let InstallDecision::Reject(code, reason) = decision {
                conn.close(VarInt::from_u32(code), reason);
                return Ok((entry.handle.clone(), InstallOutcome::RejectedDuplicate));
            }
        }
        let peer_seq = info.seq;
        let Some(peer_ip) = info.virtual_ip else {
            return Err(RegisterOutcome::InvalidIp);
        };
        let (outcome, routes_changed) =
            self.register_locked(&mut inner, peer_id, info, UpdateSource::Authoritative);
        let handle = match &outcome {
            RegisterOutcome::Added(h)
            | RegisterOutcome::Updated(h)
            | RegisterOutcome::Unchanged(h) => h.clone(),
            _ => {
                self.finish_update(inner, &outcome, routes_changed);
                return Err(outcome);
            }
        };
        let installed = self.install_locked(
            &inner,
            peer_id,
            peer_ip,
            peer_seq,
            conn,
            primary_ekm,
            bulk_cancel,
        );
        if matches!(installed, InstallOutcome::Installed | InstallOutcome::Replaced) {
            handle.reset_traffic_clock();
        }
        self.finish_update(inner, &outcome, routes_changed);
        Ok((handle, installed))
    }

    fn decide_for(
        &self,
        handle: &PeerHandle,
        peer_id: &EndpointId,
        conn: &Connection,
        peer_seq: u64,
    ) -> InstallDecision {
        let current = handle.active.load();
        let old = current
            .as_ref()
            .map(|a| (a.conn.side(), a.conn.close_reason().is_some(), a.peer_seq));
        decide_install(&self.local_id, peer_id, conn.side(), peer_seq, old)
    }

    /// Installs an authenticated connection, deduplicating simultaneous dials.
    pub fn install_connection(
        &self,
        peer_id: EndpointId,
        peer_ip: Ipv4Addr,
        peer_seq: u64,
        conn: Connection,
    ) -> InstallOutcome {
        let inner = self.write();
        self.install_locked(
            &inner,
            peer_id,
            peer_ip,
            peer_seq,
            conn,
            [0u8; 32],
            CancellationToken::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn install_locked(
        &self,
        inner: &RegistryInner,
        peer_id: EndpointId,
        peer_ip: Ipv4Addr,
        peer_seq: u64,
        conn: Connection,
        primary_ekm: [u8; 32],
        bulk_cancel: CancellationToken,
    ) -> InstallOutcome {
        let Some(entry) = inner.peers.get(&peer_id) else {
            return InstallOutcome::NotRegistered;
        };
        let handle = &entry.handle;
        let decision = self.decide_for(handle, &peer_id, &conn, peer_seq);
        let new_active = || {
            Arc::new(ActiveConn {
                stable_id: conn.stable_id(),
                conn: conn.clone(),
                virtual_ip: peer_ip,
                connected_at: Instant::now(),
                peer_seq,
                primary_ekm,
                bulk: ArcSwapOption::empty(),
                bulk_cancel: bulk_cancel.clone(),
                advertised: Mutex::new(Vec::new()),
                server_lanes: Mutex::new(ServerLaneCollector::default()),
            })
        };
        match decision {
            InstallDecision::Install => {
                handle.active.store(Some(new_active()));
                InstallOutcome::Installed
            }
            InstallDecision::Replace(code, reason) => {
                if let Some(old) = handle.active.swap(Some(new_active())) {
                    info!(peer = %peer_id.fmt_short(), reason = %String::from_utf8_lossy(reason), "replacing connection");
                    old.bulk_cancel.cancel();
                    old.conn.close(VarInt::from_u32(code), reason);
                }
                InstallOutcome::Replaced
            }
            InstallDecision::Reject(code, reason) => {
                conn.close(VarInt::from_u32(code), reason);
                InstallOutcome::RejectedDuplicate
            }
        }
    }

    /// Forgets a peer that was never authenticated (no virtual IP), e.g. an
    /// expired mDNS announcement. Returns the evicted handle so the caller can
    /// wake its supervisor to exit immediately.
    pub fn remove_unverified(&self, peer_id: &EndpointId) -> Option<Arc<PeerHandle>> {
        let mut inner = self.write();
        let removable = inner
            .peers
            .get(peer_id)
            .is_some_and(|e| e.info.virtual_ip.is_none() && !e.handle.is_connected());
        if removable {
            inner.peers.remove(peer_id).map(|e| e.handle)
        } else {
            None
        }
    }

    /// Unconditionally removes a peer, closing its active connection, cancelling bulk
    /// lanes, clearing conntrack, and rebuilding the route snapshot. Returns the evicted
    /// handle so the caller can wake its supervisor to exit immediately.
    pub fn remove_peer(
        &self,
        peer_id: &EndpointId,
        reason: &'static [u8],
    ) -> Option<Arc<PeerHandle>> {
        let mut inner = self.write();
        let entry = inner.peers.remove(peer_id)?;
        let had_routes = inner.hub_routes.remove(peer_id).is_some();
        let had_ip = entry.info.virtual_ip.is_some() || had_routes;
        if let Some(old) = entry.handle.active.swap(None) {
            old.bulk_cancel.cancel();
            old.conn.close(VarInt::from_u32(5), reason);
        }
        entry.handle.conntrack.clear();
        if had_ip {
            self.rebuild_routes(&inner);
        }
        drop(inner);
        self.changed();
        Some(entry.handle)
    }

    /// Clears the active connection only if it is still `stable_id`, so a
    /// closing connection never clears its replacement.
    pub fn clear_connection(&self, peer_id: &EndpointId, stable_id: usize) -> bool {
        let inner = self.write();
        let Some(entry) = inner.peers.get(peer_id) else {
            return false;
        };
        let matches = entry
            .handle
            .active
            .load()
            .as_ref()
            .is_some_and(|a| a.stable_id == stable_id);
        if matches && let Some(old) = entry.handle.active.swap(None) {
            old.bulk_cancel.cancel();
        }
        matches
    }

    /// PEX records for every peer seen within `max_age_ms` (or connected).
    pub fn pex_records(&self, max: usize, max_age_ms: u64) -> Vec<PeerRecord> {
        let now = crate::unix_ms();
        self.read()
            .peers
            .iter()
            .filter_map(|(id, e)| {
                let ip = e.info.virtual_ip?;
                let connected = e.handle.is_connected();
                if !connected && now.saturating_sub(e.info.last_seen_ms) > max_age_ms {
                    return None;
                }
                Some(PeerRecord {
                    endpoint_id: *id.as_bytes(),
                    virtual_ip: ip.octets(),
                    hostname: e.info.hostname.clone(),
                    relay_urls: e.info.relay_urls.clone(),
                    direct_addrs: e.info.direct_addrs.clone(),
                    last_seen_ms: if connected { now } else { e.info.last_seen_ms },
                    seq: e.info.seq,
                })
            })
            .take(max)
            .collect()
    }

    pub fn persisted_peers(&self) -> Vec<PersistedPeer> {
        let mut v: Vec<_> = self
            .read()
            .peers
            .iter()
            .filter_map(|(id, e)| {
                Some(PersistedPeer {
                    endpoint_id: id.to_string(),
                    virtual_ip: e.info.virtual_ip?,
                    hostname: e.info.hostname.clone(),
                    relay_urls: e.info.relay_urls.clone(),
                    direct_addrs: e.info.direct_addrs.clone(),
                    last_seen_ms: if e.handle.is_connected() {
                        crate::unix_ms()
                    } else {
                        e.info.last_seen_ms
                    },
                })
            })
            .collect();
        v.sort_by(|a, b| a.endpoint_id.cmp(&b.endpoint_id));
        v
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    fn id(b: u8) -> EndpointId {
        SecretKey::from_bytes(&[b; 32]).public()
    }

    fn sorted_ids() -> (EndpointId, EndpointId) {
        let (a, b) = (id(1), id(2));
        if a < b { (a, b) } else { (b, a) }
    }

    fn info(ip: [u8; 4], seq: u64) -> PeerInfo {
        PeerInfo {
            virtual_ip: Some(Ipv4Addr::from(ip)),
            hostname: "h".into(),
            seq,
            last_seen_ms: seq,
            ..Default::default()
        }
    }

    #[test]
    fn dedup_tie_breaker_is_symmetric() {
        let (small, big) = sorted_ids();
        // On the small side the canonical connection is the one it dialed (Client).
        assert!(is_canonical(&small, &big, Side::Client));
        assert!(!is_canonical(&small, &big, Side::Server));
        // On the big side the canonical connection is the one it accepted.
        assert!(is_canonical(&big, &small, Side::Server));

        for (local, peer) in [(small, big), (big, small)] {
            let canon = if local < peer {
                Side::Client
            } else {
                Side::Server
            };
            let other = if canon == Side::Client {
                Side::Server
            } else {
                Side::Client
            };
            assert_eq!(
                decide_install(&local, &peer, other, 1, None),
                InstallDecision::Install
            );
            assert_eq!(
                decide_install(&local, &peer, other, 1, Some((canon, true, 1))),
                InstallDecision::Install
            );
            assert!(matches!(
                decide_install(&local, &peer, canon, 1, Some((other, false, 1))),
                InstallDecision::Replace(2, _)
            ));
            assert!(matches!(
                decide_install(&local, &peer, other, 1, Some((canon, false, 1))),
                InstallDecision::Reject(2, _)
            ));
            assert!(matches!(
                decide_install(&local, &peer, canon, 1, Some((canon, false, 1))),
                InstallDecision::Replace(3, _)
            ));
            // A restarted peer (newer session) wins even on the non-canonical
            // direction: the old connection is half-open.
            assert!(matches!(
                decide_install(&local, &peer, other, 2, Some((canon, false, 1))),
                InstallDecision::Replace(3, _)
            ));
            assert!(matches!(
                decide_install(&local, &peer, canon, 1, Some((other, false, 2))),
                InstallDecision::Reject(2, _)
            ));
        }
    }

    #[test]
    fn ip_conflict_rules() {
        let local = id(9);
        let reg = PeerRegistry::new(
            local,
            Ipv4Addr::new(10, 0, 0, 1),
            "10.0.0.0/24".parse().unwrap(),
        );
        let (small, big) = sorted_ids();
        let ip5 = Ipv4Addr::new(10, 0, 0, 5);

        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 5], 1), UpdateSource::Gossip),
            RegisterOutcome::Added(_)
        ));
        assert!(reg.routes().load().lookup(ip5).is_some());
        // Gossip never evicts an existing holder, whatever the ids.
        match reg.register_or_update_peer(small, info([10, 0, 0, 5], 1), UpdateSource::Gossip) {
            RegisterOutcome::ConflictsWithPeer { winner_id } => assert_eq!(winner_id, big),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(reg.routes().load().lookup(ip5).unwrap().endpoint_id, big);
        // An authenticated peer may take the address from an offline holder.
        assert!(matches!(
            reg.register_or_update_peer(small, info([10, 0, 0, 5], 1), UpdateSource::Authoritative),
            RegisterOutcome::Added(_)
        ));
        let routes = reg.routes().load();
        assert_eq!(routes.lookup(ip5).unwrap().endpoint_id, small);
        assert_eq!(routes.len(), 1);
        assert_eq!(reg.peer_info(&big).unwrap().virtual_ip, None);
        // A self-update cannot change the virtual IP.
        reg.register_or_update_peer(small, info([10, 0, 0, 9], 1), UpdateSource::SelfUpdate);
        assert_eq!(reg.peer_info(&small).unwrap().virtual_ip, Some(ip5));
        // Unverified (IP-less) entries can be forgotten; verified ones cannot.
        assert!(reg.remove_unverified(&big).is_some());
        assert!(reg.remove_unverified(&small).is_none());

        // Local address is never assignable to a peer.
        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 1], 3), UpdateSource::Gossip),
            RegisterOutcome::ConflictsWithLocal { .. }
        ));
        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 255], 3), UpdateSource::Gossip),
            RegisterOutcome::InvalidIp
        ));
        assert!(matches!(
            reg.register_or_update_peer(local, info([10, 0, 0, 7], 3), UpdateSource::Gossip),
            RegisterOutcome::IsLocal
        ));
        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 7], 3), UpdateSource::Gossip),
            RegisterOutcome::Added(_)
        ));
        // Stale gossip is ignored; newer gossip moves an offline peer's route.
        assert!(reg.take_dirty());
        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 6], 0), UpdateSource::Gossip),
            RegisterOutcome::Stale
        ));
        assert!(
            !reg.take_dirty(),
            "stale gossip must not trigger persistence"
        );
        assert!(matches!(
            reg.register_or_update_peer(big, info([10, 0, 0, 6], 5), UpdateSource::Gossip),
            RegisterOutcome::Updated(_)
        ));
        let routes = reg.routes().load();
        assert!(routes.lookup(Ipv4Addr::new(10, 0, 0, 7)).is_none());
        assert!(routes.lookup(Ipv4Addr::new(10, 0, 0, 6)).is_some());
        assert!(reg.take_dirty());
        assert!(!reg.take_dirty());
    }

    #[tokio::test]
    async fn reservations_never_spend_a_sequence_on_timeout_or_close() {
        let (tx, mut rx) = mpsc::channel(1);
        let pool = BulkTxPool {
            lanes: vec![tx],
            next_seq: AtomicU64::new(u64::MAX),
            vnet_hdr: false,
            broken: AtomicBool::new(false),
            cancel: CancellationToken::new(),
        };
        let frame = || TunFrame::Ip(bytes::Bytes::from_static(b"packet"));
        pool.try_enqueue(frame()).unwrap();
        let (returned, broken) = pool
            .enqueue_wait(frame(), Duration::ZERO)
            .await
            .unwrap_err();
        assert!(!broken);
        assert_eq!(returned.ip_slice(), b"packet");
        assert_eq!(rx.recv().await.unwrap().0, u64::MAX);
        pool.try_enqueue(returned).unwrap();
        assert_eq!(rx.recv().await.unwrap().0, 0);
        drop(rx);
        let (_, broken) = pool
            .enqueue_wait(frame(), Duration::ZERO)
            .await
            .unwrap_err();
        assert!(broken);
        assert_eq!(pool.next_seq.load(Relaxed), 1);
    }

    #[test]
    fn demand_signal_is_rate_limited() {
        let h = PeerHandle::new(id(3));
        h.signal_demand();
        let first = h.last_demand_ms.load(Relaxed);
        assert_ne!(first, 0);
        h.signal_demand();
        assert_eq!(h.last_demand_ms.load(Relaxed), first);
    }

    async fn endpoint() -> iroh::Endpoint {
        iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .alpns(vec![b"test".to_vec()])
            .bind()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn clear_connection_ignores_stale_stable_id() {
        let (ea, eb) = (endpoint().await, endpoint().await);
        let b_addr = EndpointAddr::from_parts(
            eb.id(),
            eb.bound_sockets().into_iter().map(TransportAddr::Ip),
        );
        let accept = tokio::spawn({
            let eb = eb.clone();
            async move { eb.accept().await.unwrap().await.unwrap() }
        });
        let c1 = ea.connect(b_addr.clone(), b"test").await.unwrap();
        let _s1 = accept.await.unwrap();
        let accept = tokio::spawn({
            let eb = eb.clone();
            async move { eb.accept().await.unwrap().await.unwrap() }
        });
        let c2 = ea.connect(b_addr, b"test").await.unwrap();
        let _s2 = accept.await.unwrap();
        assert_ne!(c1.stable_id(), c2.stable_id());

        let reg = PeerRegistry::new(
            ea.id(),
            Ipv4Addr::new(10, 0, 0, 1),
            "10.0.0.0/24".parse().unwrap(),
        );
        reg.register_or_update_peer(eb.id(), info([10, 0, 0, 2], 1), UpdateSource::Authoritative);
        let ip = Ipv4Addr::new(10, 0, 0, 2);
        assert_eq!(
            reg.install_connection(eb.id(), ip, 1, c1.clone()),
            InstallOutcome::Installed
        );
        // Same direction again: the newer connection replaces the old one.
        assert_eq!(
            reg.install_connection(eb.id(), ip, 1, c2.clone()),
            InstallOutcome::Replaced
        );
        assert!(c1.close_reason().is_some());
        // The old connection's cleanup must not clear its replacement.
        assert!(!reg.clear_connection(&eb.id(), c1.stable_id()));
        assert!(reg.peer(&eb.id()).unwrap().is_connected());
        assert!(reg.clear_connection(&eb.id(), c2.stable_id()));
        assert!(reg.peer(&eb.id()).unwrap().active_conn().is_none());
        ea.close().await;
        eb.close().await;
    }

    #[test]
    fn remove_unverified_returns_evicted_handle_and_preserves_verified_peer() {
        let local = id(1);
        let peer_a = id(2);
        let peer_b = id(3);
        let reg = PeerRegistry::new(local, Ipv4Addr::new(10, 0, 0, 1), "10.0.0.0/24".parse().unwrap());

        // Unverified mDNS-discovered peer (no virtual_ip, no active connection).
        let unverified = PeerInfo {
            virtual_ip: None,
            hostname: String::new(),
            relay_urls: vec![],
            direct_addrs: vec![],
            last_seen_ms: 0,
            seq: 0,
        };
        let h_a = reg
            .register_or_update_peer(peer_a, unverified, UpdateSource::Gossip)
            .handle()
            .cloned()
            .unwrap();
        let evicted = reg.remove_unverified(&peer_a).expect("unverified peer evicted");
        assert!(Arc::ptr_eq(&h_a, &evicted));
        assert!(reg.peer(&peer_a).is_none());

        // Verified peer (has virtual_ip) must never be evicted by remove_unverified.
        reg.register_or_update_peer(peer_b, info([10, 0, 0, 3], 1), UpdateSource::Authoritative);
        assert!(reg.remove_unverified(&peer_b).is_none());
        assert!(reg.peer(&peer_b).is_some());
    }

    #[test]
    fn hub_routes_lookup_and_source_validation() {
        let reg = PeerRegistry::new(
            id(9),
            Ipv4Addr::new(10, 0, 0, 1),
            "10.0.0.0/24".parse().unwrap(),
        );
        let (hub, other) = (id(1), id(2));
        reg.register_or_update_peer(hub, info([10, 0, 0, 2], 1), UpdateSource::Authoritative);
        reg.register_or_update_peer(other, info([10, 0, 0, 3], 1), UpdateSource::Authoritative);
        let remote: Ipv4Net = "10.120.0.0/20".parse().unwrap();
        let (hub_ip, remote_ip, spoke_ip) = (
            Ipv4Addr::new(10, 0, 0, 2),
            Ipv4Addr::new(10, 120, 3, 4),
            Ipv4Addr::new(10, 0, 0, 77),
        );

        // Without hub routes only direct peers resolve.
        let r = reg.routes().load();
        assert!(matches!(r.lookup_target(hub_ip), Some(RouteTarget::Direct(p)) if p.endpoint_id == hub));
        assert!(r.lookup_target(remote_ip).is_none());
        assert!(r.lookup_target(spoke_ip).is_none());
        assert!(!r.is_valid_hub_routed_src(remote_ip, &hub));

        // Routes for an unknown hub are ignored until it registers.
        reg.set_hub_routes(id(7), vec!["10.130.0.0/20".parse().unwrap()], true);
        assert!(reg.advertised_remote_subnets().is_empty());
        assert!(reg.routes().load().lookup(spoke_ip).is_none());
        reg.clear_hub_routes(&id(7));

        reg.set_hub_routes(hub, vec![remote, remote], true);
        assert_eq!(reg.advertised_remote_subnets(), vec![remote]);
        let r = reg.routes().load();
        assert!(matches!(r.lookup_target(other_ip()), Some(RouteTarget::Direct(p)) if p.endpoint_id == other));
        assert!(matches!(r.lookup_target(remote_ip), Some(RouteTarget::ViaHub(p)) if p.endpoint_id == hub));
        assert!(matches!(r.lookup_target(spoke_ip), Some(RouteTarget::ViaHub(p)) if p.endpoint_id == hub));
        assert_eq!(r.lookup(remote_ip).unwrap().endpoint_id, hub);
        assert!(r.lookup_target(Ipv4Addr::new(192, 168, 1, 1)).is_none());
        assert!(r.is_valid_hub_routed_src(remote_ip, &hub));
        assert!(r.is_valid_hub_routed_src(spoke_ip, &hub));
        assert!(!r.is_valid_hub_routed_src(remote_ip, &other));
        assert!(!r.is_valid_hub_routed_src(Ipv4Addr::new(192, 168, 1, 1), &hub));

        // A hub that does not forward between spokes only routes remote subnets.
        reg.set_hub_routes(hub, vec![remote], false);
        let r = reg.routes().load();
        assert!(matches!(r.lookup_target(remote_ip), Some(RouteTarget::ViaHub(_))));
        assert!(r.lookup_target(spoke_ip).is_none());
        assert!(!r.is_valid_hub_routed_src(spoke_ip, &hub));

        reg.clear_hub_routes(&hub);
        assert!(reg.advertised_remote_subnets().is_empty());
        let r = reg.routes().load();
        assert!(r.lookup_target(remote_ip).is_none());
        assert!(!r.is_valid_hub_routed_src(remote_ip, &hub));

        // Removing the hub peer drops its routes too.
        reg.set_hub_routes(hub, vec![remote], true);
        reg.remove_peer(&hub, b"test");
        assert!(reg.advertised_remote_subnets().is_empty());
        assert!(reg.routes().load().lookup_target(remote_ip).is_none());
    }

    fn other_ip() -> Ipv4Addr {
        Ipv4Addr::new(10, 0, 0, 3)
    }

    #[test]
    fn traffic_clock() {
        let h = PeerHandle::new(id(3));
        h.touch_traffic();
        assert!(h.idle_ms() < 1_000);
        h.reset_traffic_clock();
        assert!(h.idle_ms() < 1_000);
    }
}
