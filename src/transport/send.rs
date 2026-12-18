//! A QUIC batch may accept only a prefix. Never resubmit that prefix after
//! a path-MTU change, and count a packet only after its last datagram.
use super::buffer::Buffer;
use super::fragment::{fragment_packet, fragments_needed};
#[cfg(verus_keep_ghost)]
use super::fragment::{partition, piece_count, rejection};
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SendFailure { TooLarge, Lost, Other }

/// The log is the sequence accepted by this sender, not a delivery guarantee.
pub trait DatagramPort<B: Buffer> {
    spec fn accepted(&self) -> Seq<B>;

    fn max_size(&self) -> Option<usize>;
    fn next_id(&self) -> u16;

    fn submit(&mut self, data: &[B]) -> (r: Result<usize, SendFailure>)
        requires data.len() > 0,
        ensures match r {
            Ok(n) => n <= data.len() && final(self).accepted() == old(self).accepted() + data@.take(n as int),
            Err(_) => final(self).accepted() == old(self).accepted(),
        };
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub packets: u64,
    pub bytes: u64,
    pub fragmented: u64,
    pub rejected: u64,
}

pub open spec fn zero() -> Stats {
    Stats { packets: 0, bytes: 0, fragmented: 0, rejected: 0 }
}

pub open spec fn credit(s: Stats, len: int, pieces: int, accepted: bool) -> Stats {
    if pieces == 0 {
        Stats { rejected: (s.rejected + 1) as u64, ..s }
    } else if accepted {
        Stats {
            packets: (s.packets + 1) as u64,
            bytes: if s.bytes + len > u64::MAX { u64::MAX } else { (s.bytes + len) as u64 },
            fragmented: if pieces > 1 { (s.fragmented + 1) as u64 } else { s.fragmented },
            rejected: s.rejected,
        }
    } else { s }
}

impl Stats {
    #[inline]
    fn new() -> (s: Self)
        ensures s == zero(),
    {
        Self { packets: 0, bytes: 0, fragmented: 0, rejected: 0 }
    }

    pub open spec fn bounded(self, n: int) -> bool {
        self.fragmented <= self.packets && self.packets + self.rejected <= n
    }

    #[inline]
    fn record(&mut self, len: usize, pieces: usize, accepted: bool)
        requires old(self).bounded(u64::MAX - 1),
        ensures
            *final(self) == credit(*old(self), len as int, pieces as int, accepted),
            final(self).bounded(old(self).packets + old(self).rejected + 1),
            pieces == 0 || accepted ==>
                final(self).packets + final(self).rejected == old(self).packets + old(self).rejected + 1,
    {
        if pieces == 0 {
            self.rejected += 1;
        } else if accepted {
            self.packets += 1;
            self.bytes = self.bytes.saturating_add(len as u64);
            if pieces > 1 { self.fragmented += 1; }
        }
    }
}

/// Number of datagrams representing the first `n` input packets. A rejected
/// input occupies no positions. All the offsets are mathematical integers.
pub open spec fn offset<B: Buffer>(pkts: Seq<B>, n: int, max: int) -> int
    recommends 0 <= n <= pkts.len(),
    decreases n,
{
    if n <= 0 { 0 }
    else { offset(pkts, n - 1, max) + piece_count(pkts[n - 1].data().len() as int, max) }
}

pub open spec fn tally<B: Buffer>(pkts: Seq<B>, n: int, max: int, accepted: Option<usize>) -> Stats
    recommends 0 <= n <= pkts.len(),
    decreases n,
{
    if n <= 0 { zero() } else {
        let len = pkts[n - 1].data().len() as int;
        let sent = match accepted { None => true, Some(end) => offset(pkts, n, max) <= end };
        credit(tally(pkts, n - 1, max, accepted), len, piece_count(len, max), sent)
    }
}

pub open spec fn single<B: Buffer>(p: B, max: int, wire: Seq<B>) -> bool {
    if p.data().len() <= max {
        wire.len() == 1 && wire[0].data() == p.data()
    } else if rejection(p.data().len() as int, max).is_some() {
        wire.len() == 0
    } else {
        exists|id: u16| #[trigger] partition(p.data(), max, id, wire)
    }
}

pub open spec fn packed<B: Buffer>(pkts: Seq<B>, n: int, max: int, wire: Seq<B>) -> bool
    recommends 0 <= n <= pkts.len(),
    decreases n,
{
    &&& wire.len() == offset(pkts, n, max)
    &&& if n <= 0 { wire.len() == 0 } else {
        let prev = offset(pkts, n - 1, max);
        &&& 0 <= prev <= wire.len()
        &&& packed(pkts, n - 1, max, wire.take(prev))
        &&& single(pkts[n - 1], max, wire.skip(prev))
    }
}

/// Common path: pass the input slice directly to QUIC, with no refcount churn.
#[inline]
fn unfragmented<B: Buffer>(pkts: &[B], max: usize) -> (r: Option<Stats>)
    ensures
        r.is_some() == (forall|i: int| 0 <= i < pkts.len() ==> #[trigger] pkts@[i].data().len() <= max),
        r matches Some(stats) ==> {
            &&& packed(pkts@, pkts.len() as int, max as int, pkts@)
            &&& stats == tally(pkts@, pkts.len() as int, max as int, None)
            &&& stats.packets == pkts.len() && stats.rejected == 0 && stats.fragmented == 0
        },
{
    let mut i = 0usize;
    let mut stats = Stats::new();
    assert(pkts@.take(0) =~= Seq::<B>::empty());
    while i < pkts.len()
        invariant
            i <= pkts.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] pkts@[j].data().len() <= max,
            packed(pkts@, i as int, max as int, pkts@.take(i as int)),
            stats == tally(pkts@, i as int, max as int, None),
            stats.packets == i, stats.rejected == 0, stats.fragmented == 0,
        decreases pkts.len() - i,
    {
        let n = pkts[i].bytes().len();
        if n > max { return None; }
        stats.record(n, 1, true);
        assert(pkts@.take(i + 1).take(i as int) =~= pkts@.take(i as int));
        assert(single(pkts@[i as int], max as int, pkts@.take(i + 1).skip(i as int)));
        i += 1;
    }
    assert(pkts@ =~= pkts@.take(i as int));
    Some(stats)
}

fn prepare<B: Buffer, P: DatagramPort<B>>(port: &P, pkts: &[B], max: usize, scratch: &mut Vec<B>)
    -> (stats: Stats)
    ensures
        packed(pkts@, pkts.len() as int, max as int, final(scratch)@),
        stats == tally(pkts@, pkts.len() as int, max as int, None),
        stats.bounded(pkts.len() as int), stats.packets + stats.rejected == pkts.len(),
{
    scratch.clear();
    let mut stats = Stats::new();
    let mut i = 0usize;
    while i < pkts.len()
        invariant
            i <= pkts.len(),
            packed(pkts@, i as int, max as int, scratch@),
            stats == tally(pkts@, i as int, max as int, None),
            stats.bounded(i as int), stats.packets + stats.rejected == i,
        decreases pkts.len() - i,
    {
        let p = &pkts[i];
        let n = p.bytes().len();
        let start = scratch.len();
        let ghost prior = scratch@;
        if n <= max {
            scratch.push(p.shared(0, n));
            assert(scratch@.last().data() =~= p.data());
            assert(scratch@.take(start as int) =~= prior);
        } else {
            let id = port.next_id();
            if fragment_packet(p.bytes(), max, id, scratch).is_ok() {
                assert(partition(p.data(), max as int, id, scratch@.skip(start as int)));
            } else {
                assert(scratch@.take(start as int) =~= prior);
            }
        }
        assert(single(*p, max as int, scratch@.skip(start as int)));
        let pieces = scratch.len() - start;
        assert(pieces == piece_count(n as int, max as int));
        stats.record(n, pieces, true);
        i += 1;
    }
    stats
}

/// Recount only on a partial failure. No per-packet side table on the fast path.
fn partial<B: Buffer>(pkts: &[B], max: usize, accepted: usize) -> (stats: Stats)
    ensures
        stats == tally(pkts@, pkts.len() as int, max as int, Some(accepted)),
        stats.bounded(pkts.len() as int),
{
    let mut stats = Stats::new();
    let mut i = 0usize;
    let mut offset_so_far = 0u128;
    while i < pkts.len()
        invariant
            i <= pkts.len(),
            offset_so_far == offset(pkts@, i as int, max as int), offset_so_far <= 8 * i,
            stats == tally(pkts@, i as int, max as int, Some(accepted)), stats.bounded(i as int),
        decreases pkts.len() - i,
    {
        let len = pkts[i].bytes().len();
        let pieces = if len <= max { 1 } else {
            match fragments_needed(len, max) { Ok(c) => c, Err(_) => 0 }
        };
        assert(pieces == piece_count(len as int, max as int));
        offset_so_far += pieces as u128;
        stats.record(len, pieces, offset_so_far <= accepted as u128);
        i += 1;
    }
    stats
}

fn send_all<B: Buffer, P: DatagramPort<B>>(port: &mut P, data: &[B])
    -> (r: (usize, Option<SendFailure>))
    ensures
        r.0 <= data.len(), r.1.is_none() == (r.0 == data.len()),
        final(port).accepted() == old(port).accepted() + data@.take(r.0 as int),
{
    let mut off = 0usize;
    assert(port.accepted() =~= old(port).accepted() + data@.take(0));
    while off < data.len()
        invariant
            off <= data.len(),
            port.accepted() == old(port).accepted() + data@.take(off as int),
        decreases data.len() - off,
    {
        match port.submit(&data[off..]) {
            Ok(0) => {
                assert(port.accepted() =~= old(port).accepted() + data@.take(off as int));
                return (off, Some(SendFailure::Other));
            },
            Ok(n) => {
                off += n;
                assert(port.accepted() =~= old(port).accepted() + data@.take(off as int));
            },
            Err(e) => return (off, Some(e)),
        }
    }
    (off, None)
}

#[inline]
pub fn max_datagram(reported: Option<usize>, cap: Option<usize>) -> (m: usize)
    ensures ({
        let mtu = match reported { Some(n) => n, None => 1200usize };
        m == match cap { Some(n) if n < mtu => n, _ => mtu }
    }),
{
    let mtu = match reported { Some(n) => n, None => 1200 };
    match cap { Some(n) if n < mtu => n, _ => mtu }
}

pub struct Report {
    pub stats: Stats,
    pub error: Option<SendFailure>,
}

pub open spec fn transmission<B: Buffer>(pkts: Seq<B>, before: Seq<B>, after: Seq<B>,
    cap: Option<usize>, result: Report) -> bool {
    exists|wire: Seq<B>, max: int| {
        &&& 0 <= max <= usize::MAX
        &&& cap matches Some(limit) ==> max <= limit
        &&& #[trigger] packed(pkts, pkts.len() as int, max, wire)
        &&& 0 <= after.len() - before.len() <= wire.len() <= usize::MAX
        &&& after == before + wire.take(after.len() - before.len())
        &&& result.error.is_none() == (after.len() == before.len() + wire.len())
        &&& result.stats == tally(pkts, pkts.len() as int, max,
            if result.error.is_none() { None } else { Some((after.len() - before.len()) as usize) })
    }
}

/// Retry a stale MTU once, only if QUIC accepted nothing. This same path is
/// used for peer batches, a single relayed packet, and federation pipes.
pub fn send_packets<B: Buffer, P: DatagramPort<B>>(
    port: &mut P, pkts: &[B], cap: Option<usize>, scratch: &mut Vec<B>,
) -> (result: Report)
    ensures
        final(scratch)@.len() == 0,
        result.stats.bounded(pkts.len() as int),
        result.error.is_none() ==> result.stats.packets + result.stats.rejected == pkts.len(),
        transmission(pkts@, old(port).accepted(), final(port).accepted(), cap, result),
{
    let mut retry = true;
    loop
        invariant port.accepted() == old(port).accepted(),
        decreases if retry { 1int } else { 0int },
    {
        let max = max_datagram(port.max_size(), cap);
        let (data, ready) = match unfragmented(pkts, max) {
            Some(stats) => (pkts, stats),
            None => {
                let stats = prepare(port, pkts, max, scratch);
                (scratch.as_slice(), stats)
            },
        };
        let ghost wire = data@;
        let (sent, error) = send_all(port, data);
        scratch.clear();
        if retry && sent == 0 && matches!(error, Some(SendFailure::TooLarge)) {
            assert(port.accepted() =~= old(port).accepted());
            retry = false;
            continue;
        }
        let stats = if error.is_none() { ready } else { partial(pkts, max, sent) };
        let report = Report { stats, error };
        assert(packed(pkts@, pkts.len() as int, max as int, wire));
        assert(transmission(pkts@, old(port).accepted(), port.accepted(), cap, report));
        return report;
    }
}

/// Per-peer accounting and recovery actions. The caller pins the connection
/// for the full operation and applies `Lost` to that same stable ID.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Recovery { None, Wake, Lost }

pub struct PeerReport {
    pub sent: Report,
    pub dropped: u64,
    pub recovery: Recovery,
}

pub fn send_peer<B: Buffer, P: DatagramPort<B>>(
    port: &mut Option<P>, group: bool, pkts: &[B], cap: Option<usize>, scratch: &mut Vec<B>,
) -> (result: PeerReport)
    ensures
        final(scratch).len() == 0,
        result.sent.stats.bounded(pkts.len() as int),
        result.sent.stats.rejected <= result.dropped,
        group ==> result.recovery is None,
        result.sent.stats.packets + result.dropped ==
            if old(port).is_none() && group { 0int } else { pkts.len() as int },
        match *old(port) {
            None => {
                &&& final(port).is_none()
                &&& result.sent.stats == zero() && result.sent.error == Some(SendFailure::Lost)
                &&& (result.recovery is Wake) == !group
            },
            Some(p) => match *final(port) {
                None => false,
                Some(q) => {
                    &&& !(result.recovery is Wake)
                    &&& transmission(pkts@, p.accepted(), q.accepted(), cap, result.sent)
                    &&& (result.recovery is Lost) == (!group && result.sent.error == Some(SendFailure::Lost))
                },
            },
        },
{
    let Some(active) = port else {
        scratch.clear();
        return PeerReport {
            sent: Report { stats: Stats::new(), error: Some(SendFailure::Lost) },
            dropped: if group { 0 } else { pkts.len() as u64 },
            recovery: if group { Recovery::None } else { Recovery::Wake },
        };
    };
    let report = send_packets(active, pkts, cap, scratch);
    let recovery = if !group && matches!(report.error, Some(SendFailure::Lost)) {
        Recovery::Lost
    } else {
        Recovery::None
    };
    let dropped = pkts.len() as u64 - report.stats.packets;
    PeerReport { sent: report, dropped, recovery }
}

} // verus!
