//! Outbound TUN routing. All references held across a lane reservation are
//! pinned to one immutable route snapshot. No hub relay uses a bulk lane.
use super::buffer::Buffer;
use super::device::BATCH_SIZE;
use super::frame::{Frame, validate_vnet_ipv4};
use super::ipv4::*;
#[cfg(verus_keep_ghost)]
use super::offload::split_result;
use super::offload::split_vnet_to_ip;
use super::route::Target;
use super::task::{Stop, new_error_count};
use core::future::Future;
#[cfg(verus_keep_ghost)]
use vstd::future::{FutureAdditionalSpecFns, FutureSpec};
use vstd::prelude::*;

verus! {

/// One second of credit at 64 packets per second, in nanoseconds. Retaining
/// the remainder prevents rounding errors across many short intervals.
pub const BURST: u64 = 1_000_000_000;
pub const COST: u64 = 15_625_000;

pub struct GroupLimiter {
    credit: u64,
    last: u128,
}

impl GroupLimiter {
    pub closed spec fn balance(self) -> int { self.credit as int }
    pub closed spec fn stamp(self) -> int { self.last as int }
    pub open spec fn refilled(self, now: int) -> int {
        let delta = if now > self.stamp() { now - self.stamp() } else { 0 };
        if self.balance() + delta < BURST { self.balance() + delta } else { BURST as int }
    }

    pub fn new() -> (b: Self)
        ensures b.balance() == 64 * COST, b.stamp() == 0,
    {
        Self { credit: BURST, last: 0 }
    }

    pub fn allow(&mut self, now: u128) -> (ok: bool)
        ensures
            final(self).stamp() == if now < old(self).stamp() { old(self).stamp() } else { now as int },
            0 <= final(self).balance() <= BURST,
            ok == (old(self).refilled(now as int) >= COST),
            final(self).balance() + (if ok { COST as int } else { 0 }) == old(self).refilled(now as int),
    {
        let elapsed = now.saturating_sub(self.last);
        if now > self.last { self.last = now; }
        if elapsed >= BURST as u128 || self.credit >= BURST - elapsed as u64 {
            self.credit = BURST;
        } else {
            self.credit += elapsed as u64;
        }
        if self.credit < COST { return false; }
        self.credit -= COST;
        true
    }
}

#[derive(Clone, Copy)]
pub struct Local {
    pub address: u32,
    pub broadcast: u32,
    pub discovery: bool,
    pub cap: Option<usize>,
}

pub enum Path {
    Drop,
    Group,
    Unicast { dst: u32, tcp: bool, gso: bool },
}

pub open spec fn local_gso<B: Buffer>(f: Frame<B>) -> bool {
    f is Vnet && f.data().len() >= VNET_HDR_LEN && f.data()[1] != 0
}

pub open spec fn eligible<B: Buffer>(f: Frame<B>, local: Local) -> bool {
    let ip = f.ip();
    &&& f.data().len() <= MAX_BULK_FRAME_LEN
    &&& well_formed(ip, local_gso(f))
    &&& address(ip, 12) == local.address
    &&& address(ip, 16) != local.address
}

#[inline]
pub fn classify<B: Buffer>(f: &Frame<B>, local: Local) -> (r: Path)
    ensures ({
        let s = f.ip();
        let group = mesh_group(address(s, 16) as u32, local.broadcast);
        let flood = group && local.discovery && s[9] != 2;
        &&& (r is Drop) == (!eligible(*f, local) || (group && !flood))
        &&& (r is Group) == (eligible(*f, local) && flood)
        &&& (r is Unicast) == (eligible(*f, local) && !group)
        &&& r matches Path::Unicast { dst, tcp, gso } ==> {
            &&& dst == address(s, 16)
            &&& tcp == (s[9] == 6)
            &&& gso == local_gso(*f)
        }
    }),
{
    let (n, gso) = match f {
        Frame::Ip(b) => (b.bytes().len(), false),
        Frame::Vnet(b) => {
            let data = b.bytes();
            if data.len() < VNET_HDR_LEN { return Path::Drop; }
            (data.len(), data[1] != VIRTIO_NET_HDR_GSO_NONE)
        },
    };
    if n > MAX_BULK_FRAME_LEN { return Path::Drop; }
    let Some(ip) = inspect(f.ip_slice(), gso) else { return Path::Drop; };
    if ip.src != local.address || ip.dst == local.address { return Path::Drop; }
    if is_group(ip.dst, local.broadcast) {
        if local.discovery && ip.proto != IP_PROTO_IGMP { Path::Group } else { Path::Drop }
    } else {
        Path::Unicast { dst: ip.dst, tcp: ip.proto == IP_PROTO_TCP, gso }
    }
}

pub open spec fn converted<B: Buffer>(f: Frame<B>, before: Seq<B>, out: Seq<B>) -> bool {
    match f {
        Frame::Ip(b) => out == before.push(b),
        Frame::Vnet(b) => split_result(b.data(), before, out),
    }
}

#[inline]
fn push_for_datagram<B: Buffer>(frame: Frame<B>, out: &mut Vec<B>)
    ensures converted(frame, old(out)@, final(out)@),
{
    match frame {
        Frame::Ip(b) => out.push(b),
        Frame::Vnet(b) => split_vnet_to_ip(&b, out),
    }
}

pub trait Peer<B: Buffer> {
    type Pool;
    type Cache;

    spec fn identity(&self) -> usize;
    fn tag(&self) -> (t: usize)
        ensures t == self.identity();
    fn touch(&self);
    fn record(&self, pkt: &[u8], gso: bool, cache: &mut Self::Cache);
    fn pool(&self) -> Option<Self::Pool>;
    fn usable(pool: &Self::Pool) -> bool;
    fn offload(pool: &Self::Pool) -> bool;
    fn credit(&self, packets: u64, bytes: u64, lost: u64);
}

pub trait Pipe<B: Buffer, C> {
    fn admit(&self, pkt: &B) -> bool;
    fn record(&self, pkt: &B, cache: &mut C);
    fn send(&self, pkt: &B, cap: Option<usize>);
}

pub trait Routes<B: Buffer, P: Peer<B>> {
    type Pipe: Pipe<B, P::Cache>;
    fn target(&self, dst: u32) -> Option<Target<'_, P>>;
    fn pipe(&self, dst: u32) -> Option<&Self::Pipe>;
    fn all(&self) -> &[P];
    fn now(&self) -> u128;
    fn filtering(&self) -> bool;
}

/// The trace distinguishes unicast sends from discovery sends. Discovery
/// must neither reuse buffered unicast data nor dial disconnected peers.
pub trait Sender<B: Buffer, P: Peer<B>> {
    spec fn attempts(&self) -> Seq<(usize, bool, Seq<B>, Option<usize>)>;

    fn send(&mut self, peer: &P, pkts: &[B], scratch: &mut Vec<B>, cap: Option<usize>, group: bool)
        requires pkts.len() > 0, group ==> pkts.len() == 1,
        ensures final(self).attempts() == old(self).attempts().push((peer.identity(), group, pkts@, cap));
}

/// A timed-out or broken enqueue must give the original frame back. The
/// production implementation is `lane::enqueue_wait` with a Tokio timeout.
pub trait Enqueue<B, P> {
    type Pending: Future<Output = (P, Result<(), (Frame<B>, bool)>)> + Send;

    fn start(&self, pool: P, frame: Frame<B>) -> (w: Self::Pending)
        ensures
            w.obeys_future_laws(),
            w.awaited() ==> w@.0 == pool,
            w.awaited() ==> (w@.1 matches Err((f, _)) ==> f == frame);
}

#[inline]
fn touch_once<B: Buffer, P: Peer<B>>(peer: &P, previous: &mut Option<usize>)
    ensures *final(previous) == Some(peer.identity()),
{
    let tag = peer.tag();
    if *previous != Some(tag) {
        peer.touch();
        *previous = Some(tag);
    }
}

/// The owner tag changes only after the previous run has been flushed.
struct Pending<'a, B, P, S> {
    sender: S,
    owner: Option<&'a P>,
    packets: Vec<B>,
    scratch: Vec<B>,
    cap: Option<usize>,
}

impl<'a, B: Buffer, P: Peer<B>, S: Sender<B, P>> Pending<'a, B, P, S> {
    spec fn valid(&self) -> bool {
        self.owner.is_some() || self.packets.len() == 0
    }

    spec fn same(&self, p: &P) -> bool {
        self.owner matches Some(q) && p.identity() == q.identity()
    }

    spec fn flushed(&self) -> Seq<(usize, bool, Seq<B>, Option<usize>)> {
        match self.owner {
            Some(p) if self.packets.len() > 0 =>
                self.sender.attempts().push((p.identity(), false, self.packets@, self.cap)),
            _ => self.sender.attempts(),
        }
    }

    fn flush(&mut self)
        requires old(self).valid(),
        ensures
            final(self).owner.is_none(), final(self).packets.len() == 0, final(self).cap == old(self).cap,
            final(self).sender.attempts() == old(self).flushed(),
    {
        if let Some(peer) = self.owner {
            if !self.packets.is_empty() {
                self.sender.send(peer, &self.packets, &mut self.scratch, self.cap, false);
                self.packets.clear();
            }
        }
        self.owner = None;
    }

    #[inline]
    fn queue(&mut self, peer: &'a P, frame: Frame<B>)
        requires old(self).valid(),
        ensures
            final(self).valid(), final(self).same(peer), final(self).cap == old(self).cap,
            final(self).sender.attempts() == if old(self).same(peer) {
                old(self).sender.attempts()
            } else { old(self).flushed() },
            converted(frame, if old(self).same(peer) { old(self).packets@ } else { Seq::empty() },
                final(self).packets@),
    {
        if let Some(prev) = self.owner {
            if prev.tag() != peer.tag() { self.flush(); }
        }
        self.owner = Some(peer);
        assert(!old(self).same(peer) ==> self.packets@ =~= Seq::<B>::empty());
        push_for_datagram(frame, &mut self.packets);
    }
}

struct Bulk<'a, P, L> {
    owner: Option<&'a P>,
    lanes: Option<L>,
    packets: u64,
    bytes: u64,
    lost: u64,
}

impl<'a, P, L> Bulk<'a, P, L> {
    fn flush<B: Buffer>(&mut self) where P: Peer<B, Pool = L>
        ensures
            final(self).packets == 0 && final(self).bytes == 0 && final(self).lost == 0,
            final(self).owner == old(self).owner, final(self).lanes == old(self).lanes,
    {
        if self.packets != 0 || self.lost != 0 {
            if let Some(p) = self.owner { p.credit(self.packets, self.bytes, self.lost); }
        }
        self.packets = 0;
        self.bytes = 0;
        self.lost = 0;
    }

    fn select<B: Buffer>(&mut self, peer: &'a P) where P: Peer<B, Pool = L>
        ensures
            final(self).owner matches Some(p) && p.identity() == peer.identity(),
            !(old(self).owner matches Some(q) && q.identity() == peer.identity()) ==>
                final(self).packets == 0 && final(self).bytes == 0 && final(self).lost == 0,
    {
        if let Some(prev) = self.owner {
            if prev.tag() == peer.tag() { return; }
        }
        self.flush::<B>();
        self.owner = Some(peer);
        self.lanes = peer.pool();
    }

    /// Only a broken pool may fall back to datagrams. A timeout is a drop,
    /// and a successful reservation consumes the frame exactly once.
    async fn enqueue<B: Buffer, E: Enqueue<B, L>>(&mut self, f: Frame<B>, submit: &E)
        -> (fallback: Option<Frame<B>>)
        ensures
            final(self).owner == old(self).owner,
            fallback matches Some(returned) ==> {
                &&& returned == f && final(self).lanes.is_none()
                &&& final(self).packets == old(self).packets && final(self).lost == old(self).lost
                &&& final(self).bytes == old(self).bytes
            },
            fallback.is_none() ==> {
                &&& final(self).lanes == old(self).lanes && old(self).lanes.is_some()
                &&& (final(self).packets == old(self).packets.saturating_add(1)
                    && final(self).bytes == old(self).bytes.saturating_add(f.ip().len() as u64)
                    && final(self).lost == old(self).lost)
                    || (final(self).packets == old(self).packets && final(self).bytes == old(self).bytes
                        && final(self).lost == old(self).lost.saturating_add(1))
            },
    {
        let Some(pool) = self.lanes.take() else { return Some(f); };
        let len = f.ip_len() as u64;
        let (pool, result) = submit.start(pool, f).await;
        match result {
            Err((frame, true)) => return Some(frame),
            Err((_, false)) => self.lost = self.lost.saturating_add(1),
            Ok(()) => {
                self.packets = self.packets.saturating_add(1);
                self.bytes = self.bytes.saturating_add(len);
            },
        }
        self.lanes = Some(pool);
        None
    }
}

fn fanout_group_packet<B: Buffer, P: Peer<B>, S: Sender<B, P>>(
    sender: &mut S, peers: &[P], one: &[B], scratch: &mut Vec<B>, cap: Option<usize>,
)
    requires one.len() == 1,
    ensures
        final(sender).attempts() == old(sender).attempts()
            + peers@.map_values(|p: P| (p.identity(), true, one@, cap)),
{
    let ghost requests = peers@.map_values(|p: P| (p.identity(), true, one@, cap));
    let mut i = 0usize;
    assert(sender.attempts() =~= old(sender).attempts() + requests.take(0));
    while i < peers.len()
        invariant
            i <= peers.len(),
            one.len() == 1,
            requests == peers@.map_values(|p: P| (p.identity(), true, one@, cap)),
            sender.attempts() == old(sender).attempts() + requests.take(i as int),
        decreases peers.len() - i,
    {
        sender.send(&peers[i], one, scratch, cap, true);
        i += 1;
        assert(sender.attempts() =~= old(sender).attempts() + requests.take(i as int));
    }
    assert(requests.take(i as int) =~= requests);
}

/// Reads are recycled on both success and transient failure. The runtime
/// handles cancellation, logging and the requested backoff before the read.
pub enum Input<D, B, V> {
    Closed,
    Retry(D, Vec<Frame<B>>),
    Batch(D, Vec<Frame<B>>, V),
}

#[verifier::exec_allows_no_decreases_clause]
pub async fn run_tun_reader<B: Buffer, P: Peer<B>, V: Routes<B, P>, D,
    R: Fn((D, Vec<Frame<B>>, bool)) -> Fut, Fut: Future<Output = Input<D, B, V>> + Send,
    E: Enqueue<B, P::Pool>, S: Sender<B, P>>(
    local: Local, mut reader: D, mut cache: P::Cache, wait: R, submit: E, mut sender: S,
) -> (exit: Stop)
    requires forall|input: (D, Vec<Frame<B>>, bool)| call_requires(wait, (input,)),
    ensures exit is Input,
{
    let mut batch = Vec::with_capacity(BATCH_SIZE * 2);
    let mut packets = Vec::with_capacity(BATCH_SIZE * 2);
    let mut scratch = Vec::with_capacity(BATCH_SIZE * 2);
    let mut split = Vec::with_capacity(8);
    let mut errors = 0u32;
    let mut limiter = GroupLimiter::new();
    loop
        invariant
            packets.len() == 0,
            limiter.balance() <= BURST,
            forall|input: (D, Vec<Frame<B>>, bool)| call_requires(wait, (input,)),
    {
        batch.clear();
        let routes = match wait((reader, batch, errors > 16)).await {
            Input::Closed => return Stop::Input,
            Input::Retry(r, b) => {
                reader = r;
                batch = b;
                errors = new_error_count(errors);
                continue;
            },
            Input::Batch(r, b, routes) => {
                reader = r;
                batch = b;
                errors = 0;
                routes
            },
        };
        let mut pending = Pending { sender, owner: None, packets, scratch, cap: local.cap };
        let mut bulk = Bulk { owner: None, lanes: None, packets: 0, bytes: 0, lost: 0 };
        let mut touched = None;
        let mut i = 0usize;
        while i < batch.len()
            invariant
                i <= batch.len(), pending.valid(), pending.cap == local.cap,
                limiter.balance() <= BURST,
            decreases batch.len() - i,
        {
            let frame = batch[i].take();
            i += 1;
            let (dst, tcp, gso) = match classify(&frame, local) {
                Path::Drop => continue,
                Path::Group => {
                    if !limiter.allow(routes.now()) { continue; }
                    pending.flush();
                    split.clear();
                    push_for_datagram(frame, &mut split);
                    let mut j = 0usize;
                    while j < split.len()
                        invariant j <= split.len(),
                        decreases split.len() - j,
                    {
                        fanout_group_packet(&mut pending.sender, routes.all(), &split[j..j + 1],
                            &mut pending.scratch, local.cap);
                        j += 1;
                    }
                    continue;
                },
                Path::Unicast { dst, tcp, gso } => (dst, tcp, gso),
            };
            let (peer, direct) = match routes.target(dst) {
                Some(Target::ViaHub(hub)) => (hub, false),
                Some(Target::Direct(p)) => (p, true),
                None => {
                    if let Some(pipe) = routes.pipe(dst) {
                        pending.flush();
                        split.clear();
                        push_for_datagram(frame, &mut split);
                        for pkt in &split {
                            if pipe.admit(pkt) {
                                if routes.filtering() { pipe.record(pkt, &mut cache); }
                                pipe.send(pkt, local.cap);
                            }
                        }
                    }
                    continue;
                },
            };
            touch_once(peer, &mut touched);
            if routes.filtering() { peer.record(frame.ip_slice(), gso, &mut cache); }
            if !tcp || !direct {
                pending.queue(peer, frame);
                continue;
            }
            bulk.select::<B>(peer);
            let Some(pool) = &bulk.lanes else { pending.queue(peer, frame); continue; };
            if !P::usable(pool) { pending.queue(peer, frame); continue; }
            let passthrough = match &frame {
                Frame::Ip(_) => true,
                Frame::Vnet(raw) => P::offload(pool) && validate_vnet_ipv4(raw.bytes()).is_some(),
            };
            if passthrough {
                if let Some(returned) = bulk.enqueue(frame, &submit).await { pending.queue(peer, returned); }
            } else {
                split.clear();
                push_for_datagram(frame, &mut split);
                let mut j = 0usize;
                while j < split.len()
                    invariant j <= split.len(), pending.valid(), pending.cap == local.cap,
                    decreases split.len() - j,
                {
                    let n = split[j].bytes().len();
                    let part = Frame::Ip(split[j].split_prefix(n));
                    if let Some(returned) = bulk.enqueue(part, &submit).await { pending.queue(peer, returned); }
                    j += 1;
                }
            }
        }
        bulk.flush::<B>();
        pending.flush();
        packets = pending.packets;
        scratch = pending.scratch;
        sender = pending.sender;
    }
}

} // verus!
