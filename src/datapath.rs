//! Runtime adapters for the data plane. `transport` owns the six task loops,
//! wire formats, ordering, filtering, and packet decisions. These adapters
//! supply the live snapshots, cancellation-aware I/O, clocks, and counters.

use std::{
    future::Future,
    net::Ipv4Addr,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

use arc_swap::Guard;
use bytes::{Bytes, BytesMut};
use ipnet::Ipv4Net;
use iroh::endpoint::{Connection, RecvStream, SendDatagramError, SendStream, VarInt};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

pub use crate::transport::{
    device::{BATCH_SIZE, SLAB_CAPACITY},
    ipv4::MAX_BULK_FRAME_LEN,
};
use crate::{
    config::TopologyRole,
    federation::{FederationSnapshot, FederationTable, PipeHandle},
    firewall::{CompiledFirewall, FirewallHandle, RxFlowCache, TxFlowCache},
    routing::{BulkTxPool, PeerCounters, PeerHandle, PeerRegistry, RouteSnapshot},
    transport::{
        bulk, egress, ingress,
        reorder::ReorderBuf,
        route::Target,
        send::{self, Recovery, Report, SendFailure},
        task::{self, Read, Stop},
        writer::{self, Event},
    },
    tun::{TunFrame, TunReader, TunWriter},
};

pub const TUN_WRITER_CHANNEL_CAP: usize = 2048;
pub const BULK_LANE_CHANNEL_CAP: usize = 12;
const BULK_TX_WAIT_TIMEOUT: Duration = Duration::from_millis(2);
const REORDER_GAP_TICK: Duration = Duration::from_millis(50);
const WARN_INTERVAL: Duration = Duration::from_secs(10);

/// One packet fits inline. Bursts use a single allocation.
pub type PacketBatch = SmallVec<[TunFrame; 1]>;
pub type BulkBatch = Vec<(u64, TunFrame)>;
pub type TunMsg = writer::Message<TunFrame, PacketBatch>;

// An async function's concrete future type is unnameable. This adapter lets
// the verified drivers call it without boxing or allocating per packet.
impl<I, O, W: Future<Output = O> + Send, F: Fn(I) -> W> task::Io<I, O> for F {
    type Pending = W;

    #[inline]
    fn start(&self, input: I) -> W {
        self(input)
    }
}

struct QuicPort<'a, F> {
    conn: &'a Connection,
    next_id: F,
}

impl<F: Fn() -> u16> send::DatagramPort<Bytes> for QuicPort<'_, F> {
    fn max_size(&self) -> Option<usize> {
        self.conn.max_datagram_size()
    }

    fn next_id(&self) -> u16 {
        (self.next_id)()
    }

    fn submit(&mut self, data: &[Bytes]) -> Result<usize, SendFailure> {
        self.conn
            .send_many_datagrams(data)
            .map_err(|error| match error {
                SendDatagramError::TooLarge => SendFailure::TooLarge,
                SendDatagramError::ConnectionLost(_) => SendFailure::Lost,
                _ => SendFailure::Other,
            })
    }
}

pub(crate) fn send_packets(
    conn: &Connection,
    pkts: &[Bytes],
    cap: Option<usize>,
    scratch: &mut Vec<Bytes>,
    next_id: impl Fn() -> u16,
) -> Report {
    send::send_packets(&mut QuicPort { conn, next_id }, pkts, cap, scratch)
}

struct PeerSender<'a>(&'a PeerRegistry);

impl egress::Sender<Bytes, Arc<PeerHandle>> for PeerSender<'_> {
    fn send(
        &mut self,
        peer: &Arc<PeerHandle>,
        pkts: &[Bytes],
        scratch: &mut Vec<Bytes>,
        cap: Option<usize>,
        group: bool,
    ) {
        let c = &peer.counters;
        let active = peer.active_conn();
        let mut port = active.as_ref().map(|a| QuicPort {
            conn: &a.conn,
            next_id: || peer.next_frag_id(),
        });
        let result = send::send_peer(&mut port, group, pkts, cap, scratch);
        let stats = result.sent.stats;
        if stats.packets != 0 {
            PeerCounters::add(&c.tx_packets, stats.packets);
            PeerCounters::add(&c.tx_bytes, stats.bytes);
        }
        if stats.fragmented != 0 {
            PeerCounters::add(&c.frag_tx, stats.fragmented);
        }
        if stats.rejected != 0 {
            PeerCounters::add(&c.frag_dropped, stats.rejected);
        }
        if result.dropped != 0 {
            PeerCounters::add(&c.tx_dropped, result.dropped);
        }
        match result.recovery {
            Recovery::None => {}
            Recovery::Wake => peer.signal_demand(),
            Recovery::Lost => {
                if let Some(conn) = active.as_ref() {
                    self.0.clear_connection(&peer.endpoint_id, conn.stable_id);
                }
                peer.signal_demand();
            }
        }
    }
}

impl egress::Peer<Bytes> for Arc<PeerHandle> {
    type Pool = Arc<BulkTxPool>;
    type Cache = TxFlowCache;

    fn tag(&self) -> usize {
        Arc::as_ptr(self).addr()
    }

    fn touch(&self) {
        self.touch_traffic();
    }

    fn record(&self, pkt: &[u8], gso: bool, cache: &mut TxFlowCache) {
        self.conntrack.record_frame(self.tag(), pkt, gso, cache);
    }

    fn pool(&self) -> Option<Self::Pool> {
        self.active_conn().as_ref()?.bulk_pool().as_ref().cloned()
    }

    fn usable(pool: &Self::Pool) -> bool {
        pool.is_usable()
    }

    fn offload(pool: &Self::Pool) -> bool {
        pool.vnet_hdr
    }

    fn credit(&self, packets: u64, bytes: u64, lost: u64) {
        PeerCounters::add(&self.counters.tx_packets, packets);
        PeerCounters::add(&self.counters.tx_bytes, bytes);
        if lost != 0 {
            PeerCounters::add(&self.counters.tx_dropped, lost);
        }
    }
}

impl egress::Pipe<Bytes, TxFlowCache> for Arc<PipeHandle> {
    fn admit(&self, pkt: &Bytes) -> bool {
        self.admit_packet(pkt)
    }

    fn record(&self, pkt: &Bytes, cache: &mut TxFlowCache) {
        self.inbound_conntrack
            .record_outbound(Arc::as_ptr(self).addr(), pkt, cache);
    }

    fn send(&self, pkt: &Bytes, cap: Option<usize>) {
        self.send_packet(pkt, cap);
    }
}

struct TxView {
    routes: Guard<Arc<RouteSnapshot>>,
    federation: Guard<Arc<FederationSnapshot>>,
    filtering: bool,
    epoch: Instant,
}

impl egress::Routes<Bytes, Arc<PeerHandle>> for TxView {
    type Pipe = Arc<PipeHandle>;

    fn target(&self, dst: u32) -> Option<Target<'_, Arc<PeerHandle>>> {
        self.routes.target(dst)
    }

    fn pipe(&self, dst: u32) -> Option<&Self::Pipe> {
        self.federation.lookup(dst.into())
    }

    fn all(&self) -> &[Arc<PeerHandle>] {
        self.routes.all_peers()
    }

    fn now(&self) -> u128 {
        self.epoch.elapsed().as_nanos()
    }

    fn filtering(&self) -> bool {
        self.filtering
    }
}

type Enqueued = (Arc<BulkTxPool>, Result<(), (TunFrame, bool)>);

impl<W, F> egress::Enqueue<Bytes, Arc<BulkTxPool>> for F
where
    W: Future<Output = Enqueued> + Send,
    F: Fn(Arc<BulkTxPool>, TunFrame) -> W,
{
    type Pending = W;

    fn start(&self, pool: Arc<BulkTxPool>, frame: TunFrame) -> W {
        self(pool, frame)
    }
}

async fn enqueue(pool: Arc<BulkTxPool>, frame: TunFrame) -> Enqueued {
    let result = pool.enqueue_wait(frame, BULK_TX_WAIT_TIMEOUT).await;
    (pool, result)
}

fn fatal_tun_error(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, NotConnected, UnexpectedEof};
    use task::Platform;
    let platform = if cfg!(target_os = "linux") {
        Platform::Linux
    } else if cfg!(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    )) {
        Platform::Bsd
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Other
    };
    task::fatal(
        platform,
        matches!(e.kind(), BrokenPipe | NotConnected | UnexpectedEof),
        e.raw_os_error(),
    )
}

struct TunInput<'a, R> {
    reader: R,
    slab: BytesMut,
    registry: &'a PeerRegistry,
    federation: &'a FederationTable,
    firewall: &'a FirewallHandle,
    cancel: &'a CancellationToken,
    epoch: Instant,
    last_warn: Option<Instant>,
}

async fn read_tun<'a, R: TunReader>(
    (mut io, mut batch, delay): (TunInput<'a, R>, Vec<TunFrame>, bool),
) -> egress::Input<TunInput<'a, R>, Bytes, TxView> {
    if delay {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let result = tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return egress::Input::Closed,
        r = io.reader.recv_batch(&mut batch, &mut io.slab) => r,
    };
    if let Err(e) = result {
        if fatal_tun_error(&e) {
            warn!("TUN device gone, stopping reader: {e}");
            return egress::Input::Closed;
        }
        if io.last_warn.is_none_or(|t| t.elapsed() > WARN_INTERVAL) {
            warn!("TUN read failed (continuing): {e}");
            io.last_warn = Some(Instant::now());
        }
        return egress::Input::Retry(io, batch);
    }
    let view = TxView {
        routes: io.registry.routes().load(),
        federation: io.federation.snapshot(),
        filtering: io.firewall.is_enabled(),
        epoch: io.epoch,
    };
    egress::Input::Batch(io, batch, view)
}

/// Route one TUN reader's frames until the device closes or the node stops.
pub async fn run_tun_reader<R: TunReader>(
    reader: R,
    registry: Arc<PeerRegistry>,
    federation: Arc<FederationTable>,
    firewall: Arc<FirewallHandle>,
    max_dgram_override: Option<usize>,
    lan_discovery: bool,
    cancel: CancellationToken,
) {
    let local = egress::Local {
        address: registry.local_ip().into(),
        broadcast: registry.subnet().broadcast().into(),
        discovery: lan_discovery,
        cap: max_dgram_override,
    };
    let io = TunInput {
        reader,
        slab: BytesMut::with_capacity(SLAB_CAPACITY),
        registry: &registry,
        federation: &federation,
        firewall: &firewall,
        cancel: &cancel,
        epoch: Instant::now(),
        last_warn: None,
    };
    egress::run_tun_reader::<Bytes, Arc<PeerHandle>, _, _, _, _, _, _>(
        local,
        io,
        TxFlowCache::default(),
        read_tun,
        enqueue,
        PeerSender(&registry),
    )
    .await;
    debug!("TUN reader stopped");
}

struct LaneQueue<'a> {
    rx: mpsc::Receiver<(u64, TunFrame)>,
    cancel: &'a CancellationToken,
}

impl bulk::Transmit<Bytes> for LaneQueue<'_> {
    fn try_receive(&mut self) -> Option<(u64, TunFrame)> {
        self.rx.try_recv().ok()
    }
}

async fn first_frame(mut q: LaneQueue<'_>) -> Option<(LaneQueue<'_>, (u64, TunFrame))> {
    let item = tokio::select! {
        biased;
        _ = q.cancel.cancelled() => return None,
        item = q.rx.recv() => item?,
    };
    Some((q, item))
}

struct LaneWriter<'a> {
    stream: &'a mut SendStream,
    cancel: &'a CancellationToken,
}

async fn write_chunks(
    (io, mut chunks): (LaneWriter<'_>, Vec<Bytes>),
) -> bulk::Written<LaneWriter<'_>, Bytes> {
    tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return bulk::Written::Cancelled,
        res = io.stream.write_all_chunks(&mut chunks) => if let Err(e) = res {
            debug!("bulk lane TX ended: {e}");
            return bulk::Written::Failed;
        },
    }
    bulk::Written::Complete(io, chunks)
}

/// Drain a lane using coalesced, zero-copy QUIC writes.
pub async fn run_bulk_lane_tx(
    mut send: SendStream,
    rx: mpsc::Receiver<(u64, TunFrame)>,
    peer: Arc<PeerHandle>,
    primary_stable_id: usize,
    lane_conn: Connection,
    cancel: CancellationToken,
) {
    let exit = bulk::run_bulk_lane_tx(
        LaneQueue {
            rx,
            cancel: &cancel,
        },
        LaneWriter {
            stream: &mut send,
            cancel: &cancel,
        },
        BytesMut::new(),
        first_frame,
        write_chunks,
    )
    .await;
    if matches!(exit, Stop::Failed | Stop::Invalid)
        && let Some(active) = peer.active_conn().as_ref()
        && active.stable_id == primary_stable_id
        && let Some(pool) = active.bulk_pool().as_ref()
    {
        pool.mark_broken();
    }
    let _ = send.finish();
    if lane_conn.close_reason().is_none() {
        lane_conn.close(VarInt::from_u32(0), b"bulk lane closed");
    }
}

/// One authenticated peer or federation pipe and the receiving node's settings.
#[derive(Clone)]
pub struct RxPolicy {
    pub local_ip: Ipv4Addr,
    pub subnet: Ipv4Net,
    pub lan_discovery: bool,
    pub tun_vnet_hdr: bool,
    pub firewall: Arc<FirewallHandle>,
    pub role: TopologyRole,
    pub forward_between_spokes: bool,
    pub peer_is_hub: bool,
    pub registry: Arc<PeerRegistry>,
    pub federation: Arc<FederationTable>,
    pub max_dgram_override: Option<usize>,
}

struct LaneReader<'a> {
    recv: RecvStream,
    peer: &'a PeerHandle,
    source: u32,
    firewall: &'a FirewallHandle,
    snapshot: Option<Guard<Arc<CompiledFirewall>>>,
    cache: RxFlowCache,
    tx: &'a mpsc::Sender<TunMsg>,
    cancel: &'a CancellationToken,
}

impl bulk::Receive for LaneReader<'_> {
    fn allowed(&mut self, ip: &[u8], gso: bool) -> bool {
        let fw = self.snapshot.get_or_insert_with(|| self.firewall.load());
        fw.allow_frame(
            &self.peer.endpoint_id_lower,
            self.source,
            ip,
            gso,
            &self.peer.conntrack,
            &mut self.cache,
        )
    }

    fn denied(&mut self) {
        PeerCounters::add(&self.peer.counters.firewall_drops, 1);
    }

    fn credit(&mut self, packets: usize, bytes: u64) {
        self.peer.touch_traffic();
        PeerCounters::add(&self.peer.counters.rx_packets, packets as u64);
        PeerCounters::add(&self.peer.counters.rx_bytes, bytes);
    }
}

async fn read_chunks(
    (mut io, mut buffers): (LaneReader<'_>, Vec<Bytes>),
) -> bulk::Received<LaneReader<'_>, Bytes> {
    io.snapshot = None;
    let filled = tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return bulk::Received::Cancelled,
        r = io.recv.read_many_chunks(&mut buffers) => match r {
            Ok(Some(n)) => n,
            Ok(None) => return bulk::Received::Eof,
            Err(_) => return bulk::Received::Cancelled,
        },
    };
    bulk::Received::Batch(io, Read { buffers, filled })
}

async fn publish_bulk((io, msg): (LaneReader<'_>, TunMsg)) -> Option<LaneReader<'_>> {
    tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return None,
        r = io.tx.send(msg) => r.ok()?,
    }
    Some(io)
}

/// Read an authenticated lane with its own negotiated VNET capability.
#[allow(clippy::too_many_arguments)]
pub async fn run_bulk_lane_rx(
    recv: RecvStream,
    peer: Arc<PeerHandle>,
    peer_ip: Ipv4Addr,
    policy: RxPolicy,
    tun_tx: mpsc::Sender<TunMsg>,
    peer_session: usize,
    lane_conn: Connection,
    cancel: CancellationToken,
) {
    let io = LaneReader {
        recv,
        peer: &peer,
        source: peer_ip.into(),
        firewall: &policy.firewall,
        snapshot: None,
        cache: RxFlowCache::default(),
        tx: &tun_tx,
        cancel: &cancel,
    };
    let lane = bulk::Lane {
        peer: peer_ip.into(),
        local: policy.local_ip.into(),
        session: peer_session,
        allow_vnet: policy.tun_vnet_hdr,
    };
    let exit = bulk::run_bulk_lane_rx(
        lane,
        io,
        vec![Bytes::new(); BATCH_SIZE],
        BytesMut::new(),
        read_chunks,
        publish_bulk,
    )
    .await;
    if matches!(exit, Stop::Invalid) {
        PeerCounters::add(&peer.counters.spoofed_drops, 1);
    }
    if lane_conn.close_reason().is_none() {
        lane_conn.close(VarInt::from_u32(0), b"bulk rx closed");
    }
}

impl writer::Direct<TunFrame> for PacketBatch {
    fn append_to(self, out: &mut Vec<TunFrame>) {
        out.extend(self);
    }
}

impl writer::Sessions<TunFrame> for FxHashMap<usize, ReorderBuf<TunFrame>> {
    fn get_or_open(&mut self, id: usize) -> &mut ReorderBuf<TunFrame> {
        self.entry(id).or_insert_with(ReorderBuf::new)
    }

    fn remove(&mut self, id: usize) -> Option<ReorderBuf<TunFrame>> {
        self.remove(&id)
    }

    fn has_buffered(&self) -> bool {
        self.values().any(|r| r.buffered() != 0)
    }

    fn tick_all(&mut self, out: &mut Vec<TunFrame>) {
        for ring in self.values_mut() {
            ring.on_stale_tick(out);
        }
    }
}

struct TunQueue<'a> {
    rx: mpsc::Receiver<TunMsg>,
    tick: tokio::time::Interval,
    cancel: &'a CancellationToken,
}

impl writer::Queue<TunFrame, PacketBatch> for TunQueue<'_> {
    fn try_receive(&mut self) -> Option<TunMsg> {
        self.rx.try_recv().ok()
    }
}

async fn writer_event(
    (mut q, armed, reset): (TunQueue<'_>, bool, bool),
) -> (TunQueue<'_>, Event<TunFrame, PacketBatch>) {
    if reset {
        q.tick.reset();
    }
    let event = tokio::select! {
        biased;
        _ = q.cancel.cancelled() => Event::Closed,
        _ = q.tick.tick(), if armed => Event::Tick,
        msg = q.rx.recv() => msg.map_or(Event::Closed, Event::Message),
    };
    (q, event)
}

struct TunOutput<'a, W> {
    writer: W,
    cancel: &'a CancellationToken,
    last_warn: Option<Instant>,
}

async fn write_tun<W: TunWriter>(
    (mut io, frames): (TunOutput<'_, W>, Vec<TunFrame>),
) -> Option<(TunOutput<'_, W>, Vec<TunFrame>)> {
    let result = tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return None,
        r = io.writer.write_batch(&frames) => r,
    };
    if let Err(e) = result {
        if fatal_tun_error(&e) {
            warn!("TUN writer closed: {e}");
            return None;
        }
        if io.last_warn.is_none_or(|t| t.elapsed() > WARN_INTERVAL) {
            warn!("TUN write failed: {e}");
            io.last_warn = Some(Instant::now());
        }
    }
    Some((io, frames))
}

/// Single owner of the TUN write half.
pub async fn run_tun_writer<W: TunWriter>(
    writer: W,
    rx: mpsc::Receiver<TunMsg>,
    cancel: CancellationToken,
) {
    let mut tick = tokio::time::interval(REORDER_GAP_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    writer::run_tun_writer(
        FxHashMap::default(),
        TunQueue {
            rx,
            tick,
            cancel: &cancel,
        },
        TunOutput {
            writer,
            cancel: &cancel,
            last_warn: None,
        },
        writer_event,
        write_tun,
    )
    .await;
    debug!("TUN writer stopped");
}

impl ingress::Batch<Bytes> for PacketBatch {
    fn empty(capacity: usize) -> Self {
        Self::with_capacity(capacity)
    }

    fn push_ip(&mut self, p: Bytes) {
        self.push(TunFrame::Ip(p));
    }
}

struct DatagramReader<'a, T> {
    source: &'a T,
    conn: &'a Connection,
    policy: &'a RxPolicy,
    tx: &'a mpsc::Sender<TunMsg>,
    cancel: &'a CancellationToken,
    cache: RxFlowCache,
    epoch: Instant,
}

struct DatagramBatch<'a, T> {
    io: DatagramReader<'a, T>,
    firewall: Guard<Arc<CompiledFirewall>>,
    routes: Option<Guard<Arc<RouteSnapshot>>>,
    federation: Option<Guard<Arc<FederationSnapshot>>>,
}

async fn read_datagrams<'a, T: Sync>(
    (io, mut buffers): (DatagramReader<'a, T>, Vec<Bytes>),
) -> Option<(DatagramBatch<'a, T>, Read<Bytes>)> {
    let filled = tokio::select! {
        biased;
        _ = io.cancel.cancelled() => return None,
        r = io.conn.read_many_datagrams(&mut buffers) => r.ok()?,
    };
    let policy = io.policy;
    let hub = policy.role == TopologyRole::Hub;
    let batch = DatagramBatch {
        io,
        firewall: policy.firewall.load(),
        routes: (hub || policy.peer_is_hub).then(|| policy.registry.routes().load()),
        federation: hub.then(|| policy.federation.snapshot()),
    };
    Some((batch, Read { buffers, filled }))
}

impl<T> DatagramBatch<'_, T> {
    fn relay(&self, dst: u32, packet: &Bytes, source: Option<&PeerHandle>) -> bool {
        let Some(Target::Direct(target)) = self.routes.as_ref().and_then(|r| r.target(dst)) else {
            return false;
        };
        if source.is_some_and(|p| std::ptr::eq(p, target.as_ref())) {
            return false;
        }
        target.touch_traffic();
        egress::Sender::send(
            &mut PeerSender(&self.io.policy.registry),
            target,
            std::slice::from_ref(packet),
            &mut Vec::new(),
            self.io.policy.max_dgram_override,
            false,
        );
        true
    }

    fn publish_local(&self, out: PacketBatch, peer: Option<&PeerHandle>) -> bool {
        if out.is_empty() {
            return true;
        }
        match self.io.tx.try_send(TunMsg::Direct(out)) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Closed(_)) => false,
            Err(mpsc::error::TrySendError::Full(msg)) => {
                if let (Some(p), TunMsg::Direct(batch)) = (peer, msg) {
                    PeerCounters::add(&p.counters.rx_dropped, batch.len() as u64);
                }
                true
            }
        }
    }
}

impl<'a> ingress::Inbound<Bytes> for DatagramBatch<'a, PeerHandle> {
    type Queue = PacketBatch;
    type Reader = DatagramReader<'a, PeerHandle>;

    fn now(&self) -> u128 {
        self.io.epoch.elapsed().as_nanos()
    }

    fn check(&mut self, source: u32, packet: &[u8]) -> bool {
        let peer = self.io.source;
        self.firewall.allow_frame(
            &peer.endpoint_id_lower,
            source,
            packet,
            false,
            &peer.conntrack,
            &mut self.io.cache,
        )
    }

    fn relay_spoke(&mut self, dst: u32, packet: &Bytes) -> bool {
        self.relay(dst, packet, Some(self.io.source))
    }

    fn publish(self, out: PacketBatch, stats: ingress::Counts) -> Option<Self::Reader> {
        let peer = self.io.source;
        let c = &peer.counters;
        if stats.packets != 0 {
            peer.touch_traffic();
            PeerCounters::add(&c.rx_packets, stats.packets);
            PeerCounters::add(&c.rx_bytes, stats.bytes);
        }
        if stats.fragments != 0 {
            PeerCounters::add(&c.frag_rx, stats.fragments);
        }
        if stats.spoofed != 0 {
            PeerCounters::add(&c.spoofed_drops, stats.spoofed);
        }
        if stats.denied != 0 {
            PeerCounters::add(&c.firewall_drops, stats.denied);
        }
        self.publish_local(out, Some(peer)).then_some(self.io)
    }
}

impl ingress::PeerPort<Bytes> for DatagramBatch<'_, PeerHandle> {
    fn hub_source(&self, src: u32) -> bool {
        self.routes
            .as_ref()
            .is_some_and(|r| r.is_valid_hub_routed_src(src.into(), &self.io.source.endpoint_id))
    }

    fn relay_pipe(&mut self, dst: u32, packet: &Bytes) -> ingress::Relay {
        let Some(pipe) = self.federation.as_ref().and_then(|f| f.lookup(dst.into())) else {
            return ingress::Relay::NoRoute;
        };
        if !pipe.admit_packet(packet) {
            return ingress::Relay::Denied;
        }
        pipe.send_packet(packet, self.io.policy.max_dgram_override);
        ingress::Relay::Sent
    }
}

/// Receive authenticated peer datagrams, including allowed hub relays.
pub async fn run_peer_rx(
    conn: Connection,
    peer: Arc<PeerHandle>,
    peer_ip: Ipv4Addr,
    policy: RxPolicy,
    tun_tx: mpsc::Sender<TunMsg>,
    cancel: CancellationToken,
) {
    let rules = ingress::PeerPolicy {
        peer: peer_ip.into(),
        local: policy.local_ip.into(),
        subnet: policy.subnet.into(),
        discovery: policy.lan_discovery,
        hub: policy.role == TopologyRole::Hub,
        peer_is_hub: policy.peer_is_hub,
        relay: policy.forward_between_spokes,
    };
    let reader = DatagramReader {
        source: peer.as_ref(),
        conn: &conn,
        policy: &policy,
        tx: &tun_tx,
        cancel: &cancel,
        cache: RxFlowCache::default(),
        epoch: Instant::now(),
    };
    ingress::run_peer_rx::<Bytes, DatagramBatch<'_, PeerHandle>, _>(
        reader,
        vec![Bytes::new(); BATCH_SIZE],
        read_datagrams,
        rules,
    )
    .await;
    debug!(peer = %peer.endpoint_id.fmt_short(), "peer RX stopped");
}

impl<'a> ingress::Inbound<Bytes> for DatagramBatch<'a, PipeHandle> {
    type Queue = PacketBatch;
    type Reader = DatagramReader<'a, PipeHandle>;

    fn now(&self) -> u128 {
        self.io.epoch.elapsed().as_nanos()
    }

    fn check(&mut self, source: u32, packet: &[u8]) -> bool {
        let pipe = self.io.source;
        self.firewall.allow_frame(
            &pipe.remote_hub_id_lower,
            source,
            packet,
            false,
            &pipe.inbound_conntrack,
            &mut self.io.cache,
        )
    }

    fn relay_spoke(&mut self, dst: u32, packet: &Bytes) -> bool {
        self.relay(dst, packet, None)
    }

    fn publish(self, out: PacketBatch, stats: ingress::Counts) -> Option<Self::Reader> {
        let c = &self.io.source.counters;
        if stats.spoofed != 0 {
            c.spoofed_drops.fetch_add(stats.spoofed, Relaxed);
        }
        if stats.packets != 0 {
            c.rx_packets.fetch_add(stats.packets, Relaxed);
            c.rx_bytes.fetch_add(stats.bytes, Relaxed);
        }
        self.publish_local(out, None).then_some(self.io)
    }
}

impl ingress::PipePort<Bytes> for DatagramBatch<'_, PipeHandle> {
    fn admit(&mut self, packet: &Bytes) -> bool {
        self.io.source.admit_packet(packet)
    }
}

/// Receive over one federation pipe. There is no pipe-to-pipe send capability.
pub async fn run_pipe_rx(pipe: Arc<PipeHandle>, policy: RxPolicy, tun_tx: mpsc::Sender<TunMsg>) {
    let rules = ingress::PipePolicy {
        local: policy.local_ip.into(),
        subnet: policy.subnet.into(),
        remote: pipe.remote_subnet.into(),
    };
    let reader = DatagramReader {
        source: pipe.as_ref(),
        conn: &pipe.conn,
        policy: &policy,
        tx: &tun_tx,
        cancel: &pipe.cancel,
        cache: RxFlowCache::default(),
        epoch: Instant::now(),
    };
    ingress::run_pipe_rx::<Bytes, DatagramBatch<'_, PipeHandle>, _>(
        reader,
        vec![Bytes::new(); BATCH_SIZE],
        read_datagrams,
        rules,
    )
    .await;
    debug!(hub = %pipe.remote_hub_id.fmt_short(), "pipe RX stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::stream::{BULK_FLAG_VNET, BULK_HDR_LEN, BulkPending, next_bulk_frame};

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
            let mut pending = BulkPending::new(BytesMut::new());
            let mut frames = Vec::new();
            for read in wire.chunks(width * 3) {
                for mut chunk in read.chunks(width).map(Bytes::copy_from_slice) {
                    while !chunk.is_empty() {
                        match next_bulk_frame(&mut pending, &mut chunk, true).unwrap() {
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
        for meta in [
            0,
            MAX_BULK_FRAME_LEN as u32 + 1,
            BULK_FLAG_VNET | 40,
            0x01000001,
        ] {
            let mut header = [0; BULK_HDR_LEN];
            header[8..].copy_from_slice(&meta.to_le_bytes());
            let mut pending = BulkPending::new(BytesMut::new());
            let mut chunk = Bytes::copy_from_slice(&header[..11]);
            assert_eq!(next_bulk_frame(&mut pending, &mut chunk, false), Ok(None));
            let mut tail = Bytes::copy_from_slice(&header[11..]);
            assert_eq!(next_bulk_frame(&mut pending, &mut tail, false), Err(()));
        }
    }

    #[test]
    fn reorder_buf_orders_and_drains_gaps() {
        let mut rb = ReorderBuf::new();
        let mut out = Vec::new();
        rb.push(2, TunFrame::Ip(Bytes::from_static(b"two")), &mut out);
        rb.push(1, TunFrame::Ip(Bytes::from_static(b"one")), &mut out);
        assert!(out.is_empty());
        assert_eq!(rb.buffered(), 2);

        rb.push(0, TunFrame::Ip(Bytes::from_static(b"zero")), &mut out);
        let got: Vec<&[u8]> = out.iter().map(|f| f.ip_slice()).collect();
        assert_eq!(got, vec![&b"zero"[..], &b"one"[..], &b"two"[..]]);
        assert_eq!(rb.buffered(), 0);
        assert_eq!(rb.next_seq(), 3);
    }

    #[test]
    fn skip_first_and_late_duplicate_cannot_deliver_a_retired_sequence() {
        let mut rings = FxHashMap::default();
        let mut out = Vec::new();
        let skip = TunMsg::BulkDrop {
            peer_session: 1,
            seq: 0,
        };
        writer::handle_msg(skip, &mut rings, &mut out);
        for (session, seq, byte) in [(1, 1, 11), (1, 0, 10), (1, 1, 12), (2, 0, 20)] {
            let frame = TunFrame::Ip(Bytes::from(vec![byte]));
            let msg = TunMsg::Bulk {
                peer_session: session,
                seq,
                frame,
            };
            writer::handle_msg(msg, &mut rings, &mut out);
        }
        assert_eq!(
            out.iter().map(|p| p.ip_slice()[0]).collect::<Vec<_>>(),
            [11, 20]
        );
    }

    #[test]
    fn far_ahead_flush_does_not_alias_an_in_window_slot() {
        let mut rb = ReorderBuf::new();
        let mut out = Vec::new();
        rb.push(2, 2, &mut out);
        rb.push(2, 42, &mut out);
        rb.skip(1, &mut out);
        rb.push((1u64 << 32) + 2, 9, &mut out);
        assert_eq!(out, [2, 9]);
        assert_eq!(rb.buffered(), 0);
        assert_eq!(rb.next_seq(), (1u64 << 32) + 3);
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
        assert_eq!(rb.next_seq(), 3);
    }
}
