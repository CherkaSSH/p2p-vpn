//! Per-peer return traffic and bidirectional federation drain state. The map
//! adapter is called with the corresponding mutex held throughout a transition.
use super::flow::*;
use super::ipv4::*;
use vstd::prelude::*;

verus! {

pub const MAX_CONNTRACK_PER_PEER: usize = 4096;
pub const MAX_PIPE_FLOWS: usize = 16384;
pub const TCP_CLOSING_GRACE_MS: u64 = 1500;
pub const STATE_MERGED: u8 = 0;
pub const STATE_DRAINING: u8 = 1;
pub const STATE_CLOSED: u8 = 2;

/// The map interface keeps the choice of hasher outside the packet policy.
pub trait Table<K: Copy, V: Copy> {
    spec fn entries(&self) -> Map<K, V>;

    fn size(&self) -> (n: usize)
        ensures n == self.entries().len();

    fn lookup(&self, k: K) -> (v: Option<V>)
        ensures v == self.entries().get(k);

    fn put(&mut self, k: K, v: V)
        ensures final(self).entries() == old(self).entries().insert(k, v);

    fn remove_key(&mut self, k: K)
        ensures final(self).entries() == old(self).entries().remove(k);

    fn retain_if<F: Fn(K, V) -> bool>(&mut self, f: F)
        requires forall|k: K, v: V| call_requires(f, (k, v)),
        ensures
            final(self).entries().len() <= old(self).entries().len(),
            forall|k: K| #[trigger] final(self).entries().contains_key(k) ==> {
                &&& old(self).entries().contains_key(k)
                &&& final(self).entries()[k] == old(self).entries()[k]
            },
            forall|k: K| old(self).entries().contains_key(k) ==>
                call_ensures(f, (k, old(self).entries()[k]), #[trigger] final(self).entries().contains_key(k));
}

pub trait PeerTable: Table<FlowKey, u64> {
    fn oldest(&self) -> (key: Option<FlowKey>)
        ensures match key {
            None => self.entries().len() == 0,
            Some(k) => self.entries().contains_key(k) && forall|p: FlowKey|
                #[trigger] self.entries().contains_key(p) ==> self.entries()[k] <= self.entries()[p],
        };
}

pub open spec fn ttl(proto: u8) -> int {
    if proto == 6 { 120000 } else if proto == 17 { 30000 } else { 15000 }
}

#[inline]
fn ttl_ms(proto: u8) -> (ms: u64)
    ensures ms == ttl(proto),
{
    match proto { IP_PROTO_TCP => 120_000, IP_PROTO_UDP => 30_000, _ => 15_000 }
}

#[derive(Default, Clone, Copy)]
pub struct FlowCache {
    peer: usize,
    key: Option<FlowKey>,
    seen: u64,
}

impl FlowCache {
    pub closed spec fn fresh(&self, peer: usize, k: FlowKey, now: u64) -> bool {
        self.peer == peer && self.key == Some(k) && self.seen <= now < self.seen + 1000
    }

    #[inline]
    pub fn hit(&self, peer: usize, k: FlowKey, now: u64) -> (ok: bool)
        ensures ok == self.fresh(peer, k, now),
    {
        if self.peer != peer || now < self.seen || now - self.seen >= 1000 { return false; }
        let Some(old) = self.key else { return false; };
        old.proto == k.proto && old.local_port == k.local_port && old.remote_port == k.remote_port
            && old.remote_ip == k.remote_ip
    }

    #[inline]
    pub fn remember(&mut self, peer: usize, key: FlowKey, now: u64)
        ensures final(self).fresh(peer, key, now),
    {
        *self = Self { peer, key: Some(key), seen: now };
    }
}

#[inline]
pub fn outbound(peer: usize, pkt: &[u8], gso: bool, cache: &FlowCache, now: u64) -> (r: Option<FlowKey>)
    ensures r == match decode(pkt@, gso) {
        None => None,
        Some(l4) => match flow_key(l4, address(pkt@, 16) as u32, false) {
            Some(k) if !cache.fresh(peer, k, now) => Some(k),
            _ => None,
        },
    },
{
    let l4 = parse_l4(pkt, gso)?;
    let key = tracking_key(l4, be32(pkt, 16), false)?;
    if cache.hit(peer, key, now) { None } else { Some(key) }
}

/// When the table is full, evict expired entries before displacing one oldest
/// entry. Existing keys refresh in place, even at capacity.
pub fn record_outbound<M: PeerTable>(map: &mut M, key: FlowKey, now: u64)
    requires old(map).entries().len() <= MAX_CONNTRACK_PER_PEER,
    ensures
        final(map).entries().len() <= MAX_CONNTRACK_PER_PEER,
        final(map).entries().get(key) == Some(now),
        forall|k: FlowKey| k != key && #[trigger] final(map).entries().contains_key(k)
            ==> final(map).entries().get(k) == old(map).entries().get(k),
        old(map).entries().len() < MAX_CONNTRACK_PER_PEER || old(map).entries().contains_key(key)
            ==> final(map).entries() == old(map).entries().insert(key, now),
{
    if map.size() >= MAX_CONNTRACK_PER_PEER && map.lookup(key).is_none() {
        map.retain_if(|k: FlowKey, t: u64| -> (keep: bool)
            ensures keep == (now < t + ttl(k.proto))
        { now.saturating_sub(t) < ttl_ms(k.proto) });
        if map.size() >= MAX_CONNTRACK_PER_PEER {
            if let Some(oldest) = map.oldest() { map.remove_key(oldest); }
        }
    }
    map.put(key, now);
}

pub fn matches_inbound<M: PeerTable>(map: &mut M, key: FlowKey, now: u64) -> (ok: bool)
    ensures
        ok == (old(map).entries().get(key) matches Some(t) && now <= t + ttl(key.proto)),
        final(map).entries() == if ok { old(map).entries().insert(key, now) }
            else { old(map).entries().remove(key) },
        final(map).entries().len() <= old(map).entries().len(),
{
    let Some(t) = map.lookup(key) else {
        assert(map.entries().remove(key) =~= map.entries());
        return false;
    };
    if now.saturating_sub(t) > ttl_ms(key.proto) {
        map.remove_key(key);
        return false;
    }
    map.put(key, now);
    true
}

#[derive(Clone, Copy, Debug)]
pub struct PipeEntry {
    last: u64,
    closing: Option<u64>,
}

impl PipeEntry {
    pub closed spec fn live(self, now: u64, idle: u64) -> bool {
        &&& now <= self.last + idle
        &&& self.closing matches Some(t) ==> now <= t + TCP_CLOSING_GRACE_MS
    }

    #[inline]
    fn active(&self, now: u64, idle: u64) -> (r: bool)
        ensures r == self.live(now, idle),
    {
        if now.saturating_sub(self.last) > idle { return false; }
        match self.closing {
            Some(t) => now.saturating_sub(t) <= TCP_CLOSING_GRACE_MS,
            None => true,
        }
    }
}

pub closed spec fn updated(prev: Option<PipeEntry>, flags: TcpFlowFlags, now: u64) -> PipeEntry {
    let prior = match prev { Some(entry) => entry.closing, None => None };
    let closing = if flags.is_bare_syn { None }
        else if prior.is_some() { prior }
        else if flags.is_closing { Some(now) }
        else { None };
    PipeEntry { last: now, closing }
}

#[inline]
fn refresh(prev: Option<PipeEntry>, flags: TcpFlowFlags, now: u64) -> (entry: PipeEntry)
    ensures entry == updated(prev, flags, now),
{
    let mut closing = match prev { None => None, Some(old) => old.closing };
    if flags.is_bare_syn { closing = None; }
    else if flags.is_closing && closing.is_none() { closing = Some(now); }
    PipeEntry { last: now, closing }
}

pub fn record_merged<M: Table<PipeFlowKey, PipeEntry>>(
    map: &mut M, key: PipeFlowKey, flags: TcpFlowFlags, now: u64,
)
    requires old(map).entries().len() <= MAX_PIPE_FLOWS,
    ensures
        final(map).entries().len() <= MAX_PIPE_FLOWS,
        forall|k: PipeFlowKey| k != key && #[trigger] final(map).entries().contains_key(k)
            ==> final(map).entries().get(k) == old(map).entries().get(k),
        final(map).entries().get(key) == Some(updated(old(map).entries().get(key), flags, now)) ||
            (old(map).entries().len() == MAX_PIPE_FLOWS && final(map).entries().len() == MAX_PIPE_FLOWS
                && !old(map).entries().contains_key(key) && !final(map).entries().contains_key(key)),
        old(map).entries().len() < MAX_PIPE_FLOWS || old(map).entries().contains_key(key)
            ==> final(map).entries() == old(map).entries().insert(key, updated(old(map).entries().get(key), flags, now)),
{
    let prev = map.lookup(key);
    if prev.is_none() && map.size() >= MAX_PIPE_FLOWS {
        map.retain_if(|_k: PipeFlowKey, e: PipeEntry| -> (keep: bool)
            ensures keep == (now <= e.last + 120000)
        { now.saturating_sub(e.last) <= 120_000 });
        if map.size() >= MAX_PIPE_FLOWS { return; }
    }
    map.put(key, refresh(prev, flags, now));
}

pub fn check_draining<M: Table<PipeFlowKey, PipeEntry>>(
    map: &mut M, key: PipeFlowKey, flags: TcpFlowFlags, now: u64, idle: u64,
) -> (ok: bool)
    ensures
        ok == (!flags.is_bare_syn && (old(map).entries().get(key) matches Some(e) && e.live(now, idle))),
        final(map).entries().len() <= old(map).entries().len(),
        final(map).entries() == if ok {
            old(map).entries().insert(key, updated(old(map).entries().get(key), flags, now))
        } else if flags.is_bare_syn { old(map).entries() } else { old(map).entries().remove(key) },
{
    if flags.is_bare_syn { return false; }
    let Some(entry) = map.lookup(key) else {
        assert(map.entries().remove(key) =~= map.entries());
        return false;
    };
    if !entry.active(now, idle) {
        map.remove_key(key);
        return false;
    }
    map.put(key, refresh(Some(entry), flags, now));
    true
}

pub fn prune<M: Table<PipeFlowKey, PipeEntry>>(map: &mut M, now: u64, idle: u64) -> (n: usize)
    ensures
        n == final(map).entries().len() <= old(map).entries().len(),
        forall|k: PipeFlowKey| #[trigger] final(map).entries().get(k) == match old(map).entries().get(k) {
            Some(e) if e.live(now, idle) => Some(e),
            _ => None,
        },
{
    map.retain_if(|_k: PipeFlowKey, e: PipeEntry| -> (keep: bool)
        ensures keep == e.live(now, idle)
    { e.active(now, idle) });
    map.size()
}

/// A drain can refresh or remove an existing flow, never add a new one.
pub fn admit_packet<M: Table<PipeFlowKey, PipeEntry>>(
    map: &mut M, state: u8, elapsed: u64, maximum: u64, idle: u64, now: u64, pkt: &[u8],
) -> (ok: bool)
    requires old(map).entries().len() <= MAX_PIPE_FLOWS,
    ensures
        final(map).entries().len() <= MAX_PIPE_FLOWS,
        state == STATE_MERGED ==> ok,
        state != STATE_MERGED ==> {
            &&& final(map).entries().dom().subset_of(old(map).entries().dom())
            &&& ok == (state == STATE_DRAINING && elapsed <= maximum &&
                (decode(pkt@, false) matches Some(l4) &&
                    (pipe_key(address(pkt@, 12) as u32, address(pkt@, 16) as u32, l4) matches Some((k, f)) &&
                        !f.is_bare_syn && (old(map).entries().get(k) matches Some(e) && e.live(now, idle)))))
        },
        state != STATE_MERGED && (state != STATE_DRAINING || elapsed > maximum) ==> *final(map) == *old(map),
{
    if state != STATE_MERGED && (state != STATE_DRAINING || elapsed > maximum) { return false; }
    let Some((key, flags)) = parse_pipe_flow(pkt) else { return state == STATE_MERGED; };
    if state == STATE_MERGED {
        record_merged(map, key, flags, now);
        true
    } else {
        check_draining(map, key, flags, now, idle)
    }
}

} // verus!
