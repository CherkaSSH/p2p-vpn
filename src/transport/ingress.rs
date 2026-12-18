//! Ingress policy is expressed over authenticated addresses and the current
//! route snapshot. A hub advertisement can authorize local delivery only.
use super::buffer::Buffer;
use super::fragment::{FRAG_MAGIC, ReassemblyTable};
use super::ipv4::*;
use super::offload::rewrite_ipv4_dst;
#[cfg(verus_keep_ghost)]
use super::offload::rewritten;
use super::route::Subnet;
use super::task::{Io, Read, Stop};
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy)]
pub struct PeerPolicy {
    pub peer: u32,
    pub local: u32,
    pub subnet: Subnet,
    pub discovery: bool,
    pub hub: bool,
    pub peer_is_hub: bool,
    pub relay: bool,
}

#[derive(Clone, Copy)]
pub struct PipePolicy {
    pub local: u32,
    pub subnet: Subnet,
    pub remote: Subnet,
}

/// The RX queue is inline for a single packet and contiguous for a burst.
pub trait Batch<B: Buffer>: Sized {
    spec fn packets(&self) -> Seq<Seq<u8>>;

    fn empty(capacity: usize) -> (q: Self)
        ensures q.packets().len() == 0;

    fn push_ip(&mut self, p: B)
        ensures final(self).packets() == old(self).packets().push(p.data());
}

/// Per-packet traces distinguish a forwarding request from confirmed delivery.
#[cfg(verus_keep_ghost)]
pub ghost enum Effect {
    Filter(u32, Seq<u8>, bool),
    Admit(Seq<u8>, bool),
    Spoke(u32, Seq<u8>),
    Pipe(u32, Seq<u8>),
}

/// Effects are relative to the calling connection and this batch's snapshot.
/// The counters, route cache and TUN channel live in the adapter.
pub trait Inbound<B: Buffer> {
    type Queue: Batch<B>;
    type Reader;

    spec fn events(&self) -> Seq<Effect>;
    fn now(&self) -> u128;

    fn check(&mut self, source: u32, packet: &[u8]) -> (ok: bool)
        ensures final(self).events() == old(self).events().push(Effect::Filter(source, packet@, ok));

    fn relay_spoke(&mut self, dst: u32, packet: &B) -> bool
        requires well_formed(packet.data(), false), address(packet.data(), 16) == dst,
        ensures final(self).events() == old(self).events().push(Effect::Spoke(dst, packet.data()));

    fn publish(self, out: Self::Queue, stats: Counts) -> Option<Self::Reader> where Self: Sized;
}

pub trait PeerPort<B: Buffer>: Inbound<B> {
    spec fn authorized(&self, src: u32) -> bool;
    fn hub_source(&self, src: u32) -> (ok: bool)
        ensures ok == self.authorized(src);
    fn relay_pipe(&mut self, dst: u32, packet: &B) -> Relay
        requires well_formed(packet.data(), false), address(packet.data(), 16) == dst,
        ensures final(self).events() == old(self).events().push(Effect::Pipe(dst, packet.data()));
}

pub trait PipePort<B: Buffer>: Inbound<B> {
    fn admit(&mut self, packet: &B) -> (ok: bool)
        ensures final(self).events() == old(self).events().push(Effect::Admit(packet.data(), ok));
}

pub enum Relay { Sent, Denied, NoRoute }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Path {
    Local,
    Broadcast,
    Multicast,
    Spoke,
    Pipe,
    Isolated,
    Spoofed,
}

pub open spec fn trusted(p: PeerPolicy, ip: Ipv4, routed: bool) -> bool {
    ip.src == p.peer || (p.peer_is_hub && routed && ip.src != p.local)
}

pub open spec fn group_allowed(p: PeerPolicy, ip: Ipv4) -> bool {
    &&& p.discovery && ip.src == p.peer && ip.proto != 2
    &&& mesh_group(ip.dst, p.subnet.last) && ip.dst != p.local
}

pub open spec fn peer_path(p: PeerPolicy, ip: Ipv4, routed: bool) -> Path {
    if ip.dst == p.local && trusted(p, ip, routed) { Path::Local }
    else if group_allowed(p, ip) {
        if ip.proto == 17 && ip.dst == 0xffffffff { Path::Broadcast }
        else if ip.proto == 17 && multicast(ip.dst) && ip.dst >= 0xe0000100 { Path::Multicast }
        else { Path::Local }
    } else if p.hub && ip.src == p.peer && ip.dst != p.local && !mesh_group(ip.dst, p.subnet.last) {
        if !p.subnet.covers(ip.dst) { Path::Pipe }
        else if !p.relay { Path::Isolated }
        else if ip.dst != p.peer { Path::Spoke }
        else { Path::Spoofed }
    } else { Path::Spoofed }
}

#[inline]
fn classify_peer<B: Buffer, P: PeerPort<B>>(io: &P, p: PeerPolicy, ip: Ipv4) -> (r: Path)
    ensures
        r == peer_path(p, ip, io.authorized(ip.src)),
        r is Local ==> (ip.dst == p.local && trusted(p, ip, io.authorized(ip.src))) || group_allowed(p, ip),
        r is Broadcast || r is Multicast ==> group_allowed(p, ip) && ip.proto == IP_PROTO_UDP,
        r is Spoke ==> p.hub && p.relay && ip.src == p.peer && p.subnet.covers(ip.dst)
            && ip.dst != p.peer && ip.dst != p.local,
        r is Pipe ==> p.hub && ip.src == p.peer && !p.subnet.covers(ip.dst) && ip.dst != p.local,
{
    if ip.dst == p.local {
        if ip.src == p.peer || (p.peer_is_hub && ip.src != p.local && io.hub_source(ip.src)) {
            return Path::Local;
        }
        return Path::Spoofed;
    }
    if ip.src != p.peer { return Path::Spoofed; }
    if is_group(ip.dst, p.subnet.last) {
        if !p.discovery || ip.proto == IP_PROTO_IGMP { return Path::Spoofed; }
        if ip.proto == IP_PROTO_UDP {
            if ip.dst == u32::MAX { return Path::Broadcast; }
            if routable_multicast(ip.dst) { return Path::Multicast; }
        }
        return Path::Local;
    }
    if !p.hub { return Path::Spoofed; }
    if !p.subnet.contains(ip.dst) { return Path::Pipe; }
    if !p.relay { return Path::Isolated; }
    if ip.dst == p.peer { Path::Spoofed } else { Path::Spoke }
}

#[inline]
fn classify_pipe(p: PipePolicy, ip: Ipv4) -> (r: Path)
    ensures
        (r is Spoofed) == (!p.remote.covers(ip.src) || !p.subnet.covers(ip.dst)),
        (r is Local) == (p.remote.covers(ip.src) && p.subnet.covers(ip.dst) && ip.dst == p.local),
        (r is Spoke) == (p.remote.covers(ip.src) && p.subnet.covers(ip.dst) && ip.dst != p.local),
        !(r is Pipe),
{
    if !p.remote.contains(ip.src) || !p.subnet.contains(ip.dst) { Path::Spoofed }
    else if ip.dst == p.local { Path::Local }
    else { Path::Spoke }
}

pub struct Counts {
    pub packets: u64,
    pub bytes: u64,
    pub fragments: u64,
    pub spoofed: u64,
    pub denied: u64,
}

impl Counts {
    fn new() -> (s: Self)
        ensures s.packets == 0, s.bytes == 0, s.spoofed == 0, s.denied == 0, s.fragments == 0,
    {
        Self { packets: 0, bytes: 0, fragments: 0, spoofed: 0, denied: 0 }
    }

    fn credit(&mut self, len: usize)
        ensures
            final(self).packets == old(self).packets.saturating_add(1),
            final(self).bytes == old(self).bytes.saturating_add(len as u64),
            final(self).fragments == old(self).fragments,
            final(self).spoofed == old(self).spoofed, final(self).denied == old(self).denied,
    {
        self.packets = self.packets.saturating_add(1);
        self.bytes = self.bytes.saturating_add(len as u64);
    }
}

pub open spec fn local_output(s: Seq<u8>, before: Seq<Seq<u8>>, path: Path, local: u32) -> Seq<Seq<u8>> {
    let dst = seq![(local / 16777216) as u8, (local / 65536 % 256) as u8,
        (local / 256 % 256) as u8, (local % 256) as u8];
    let uni = rewritten(s.take(word(s[2], s[3])), header_len(s), dst);
    match path {
        Path::Broadcast => before.push(uni),
        Path::Multicast => before.push(s).push(uni),
        _ => before.push(s),
    }
}

/// Projection of the observable firewall decisions onto the local TUN.
/// A permitted UDP discovery packet may need a local-address copy. Relay,
/// admission and denial events never add a local packet.
pub open spec fn approved(events: Seq<Effect>, start: int, local: u32) -> Seq<Seq<u8>>
    recommends 0 <= start <= events.len(),
    decreases events.len(),
{
    if events.len() <= start || events.len() == 0 { Seq::empty() } else {
        let prior = approved(events.drop_last(), start, local);
        match events.last() {
            Effect::Filter(src, s, true) if well_formed(s, false) && src == address(s, 12) => {
                let dst = address(s, 16) as u32;
                let path = if s[9] != 17 || dst == local { Path::Local }
                    else if dst == u32::MAX { Path::Broadcast }
                    else if 0xe0000100 <= dst < 0xf0000000 { Path::Multicast }
                    else { Path::Local };
                local_output(s, prior, path, local)
            },
            _ => prior,
        }
    }
}

proof fn peer_approved(p: PeerPolicy, s: Seq<u8>, routed: bool, events: Seq<Effect>,
    next: Seq<Effect>, prior: Seq<Seq<u8>>, out: Seq<Seq<u8>>, start: int)
    requires
        peer_step(p, s, routed, events, next, prior, out),
        0 <= start <= events.len(), prior == approved(events, start, p.local),
    ensures
        start <= next.len(), out == approved(next, start, p.local),
{
    if events != next {
        assert(next.drop_last() =~= events);
        assert(next.len() == events.len() + 1);
        assert(packet(s).src == address(s, 12));
    }
}

proof fn pipe_approved(p: PipePolicy, s: Seq<u8>, events: Seq<Effect>,
    next: Seq<Effect>, prior: Seq<Seq<u8>>, out: Seq<Seq<u8>>, start: int)
    requires
        pipe_step(p, s, events, next, prior, out),
        0 <= start <= events.len(), prior == approved(events, start, p.local),
    ensures
        start <= next.len(), out == approved(next, start, p.local),
{
    if events != next {
        if next.len() == events.len() + 2 {
            let admitted = events.push(Effect::Admit(s, true));
            assert(next.drop_last() =~= admitted);
            assert(admitted.drop_last() =~= events);
            assert(approved(admitted, start, p.local) == prior);
        } else {
            assert(next.drop_last() =~= events);
        }
    }
}

/// Separate native multicast delivery from the unicast copy. A limited
/// broadcast produces only the rewritten copy on a point-to-point TUN.
fn queue_local<B: Buffer, Q: Batch<B>>(q: &mut Q, stats: &mut Counts, path: Path, local: u32, pkt: B)
    requires well_formed(pkt.data(), false), path is Local || path is Broadcast || path is Multicast,
    ensures final(q).packets() == local_output(pkt.data(), old(q).packets(), path, local),
{
    if matches!(path, Path::Local) {
        stats.credit(pkt.bytes().len());
        q.push_ip(pkt);
    } else {
        let dst = [(local / 16777216) as u8, (local / 65536 % 256) as u8,
            (local / 256 % 256) as u8, (local % 256) as u8];
        let unicast = rewrite_ipv4_dst::<B>(pkt.bytes(), dst).unwrap();
        if matches!(path, Path::Multicast) {
            stats.credit(pkt.bytes().len());
            q.push_ip(pkt);
        }
        stats.credit(unicast.bytes().len());
        q.push_ip(unicast);
    }
}

fn receive<B: Buffer, P: Inbound<B>>(table: &mut ReassemblyTable<B>, d: &mut B,
    io: &P, clock: &mut Option<u128>, stats: &mut Counts) -> (result: Option<B>)
    requires old(table).wf(),
    ensures
        final(table).wf(),
        final(d).data().len() == 0,
        if version4(old(d).data()) {
            &&& *final(table) == *old(table)
            &&& result matches Some(pkt) && pkt.data() == old(d).data()
        } else {
            old(table).transition(final(table), old(d).data(), match *final(clock) {
                Some(t) => t, None => 0u128,
            }, result)
        },
{
    let n = d.bytes().len();
    let data = d.split_prefix(n);
    assert(data.data() =~= old(d).data());
    let raw = data.bytes();
    if is_raw_ipv4(raw) { return Some(data); }
    if raw.len() == 0 || raw[0] != FRAG_MAGIC { return None; }
    let now = match *clock {
        Some(t) => t,
        None => {
            let t = io.now();
            *clock = Some(t);
            t
        },
    };
    let pkt = table.insert(&data, now);
    if pkt.is_some() { stats.fragments = stats.fragments.saturating_add(1); }
    pkt
}

pub open spec fn packet(s: Seq<u8>) -> Ipv4
    recommends well_formed(s, false),
{
    Ipv4 {
        src: address(s, 12) as u32, dst: address(s, 16) as u32, proto: s[9],
        ihl: header_len(s) as usize, len: word(s[2], s[3]) as usize,
    }
}

/// A packet has exactly one disposition. The trace names the actual source
/// supplied to the firewall and the exact bytes supplied to a relay.
pub open spec fn peer_step(
    p: PeerPolicy, s: Seq<u8>, routed: bool, events: Seq<Effect>, next: Seq<Effect>,
    before: Seq<Seq<u8>>, out: Seq<Seq<u8>>,
) -> bool {
    if !well_formed(s, false) { next == events && out == before } else {
        let ip = packet(s);
        let path = peer_path(p, ip, routed);
        match path {
            Path::Local | Path::Broadcast | Path::Multicast => {
                ||| next == events.push(Effect::Filter(ip.src, s, false)) && out == before
                ||| next == events.push(Effect::Filter(ip.src, s, true))
                    && out == local_output(s, before, path, p.local)
            },
            Path::Spoke => next == events.push(Effect::Spoke(ip.dst, s)) && out == before,
            Path::Pipe => next == events.push(Effect::Pipe(ip.dst, s)) && out == before,
            Path::Isolated | Path::Spoofed => next == events && out == before,
        }
    }
}

fn peer_packet<B: Buffer, P: PeerPort<B>>(
    io: &mut P, policy: PeerPolicy, pkt: B, out: &mut P::Queue, stats: &mut Counts,
)
    ensures
        peer_step(policy, pkt.data(), old(io).authorized(address(pkt.data(), 12) as u32),
            old(io).events(), final(io).events(), old(out).packets(), final(out).packets()),
        old(out).packets().is_prefix_of(final(out).packets()),
        final(out).packets().len() <= old(out).packets().len() + 2,
        final(out).packets() != old(out).packets() ==> {
            let s = pkt.data();
            let src = address(s, 12) as u32;
            let dst = address(s, 16) as u32;
            &&& well_formed(s, false)
            &&& final(io).events() == old(io).events().push(Effect::Filter(src, s, true))
            &&& src == policy.peer || (policy.peer_is_hub && old(io).authorized(src) && src != policy.local)
            &&& dst == policy.local || (policy.discovery && src == policy.peer && s[9] != 2
                && mesh_group(dst, policy.subnet.last))
        },
{
    let Some(ip) = inspect(pkt.bytes(), false) else {
        stats.spoofed = stats.spoofed.saturating_add(1);
        return;
    };
    assert(ip == packet(pkt.data()));
    let path = classify_peer::<B, P>(io, policy, ip);
    match path {
        Path::Local | Path::Broadcast | Path::Multicast => {
            if io.check(ip.src, pkt.bytes()) {
                queue_local(out, stats, path, policy.local, pkt);
            } else {
                stats.denied = stats.denied.saturating_add(1);
            }
        },
        Path::Spoke => {
            assert(policy.relay && policy.hub && ip.src == policy.peer && policy.subnet.covers(ip.dst));
            if io.relay_spoke(ip.dst, &pkt) { stats.credit(pkt.bytes().len()); }
            else { stats.spoofed = stats.spoofed.saturating_add(1); }
        },
        Path::Pipe => {
            assert(policy.hub && ip.src == policy.peer && !policy.subnet.covers(ip.dst));
            match io.relay_pipe(ip.dst, &pkt) {
                Relay::Sent => stats.credit(pkt.bytes().len()),
                Relay::Denied => (),
                Relay::NoRoute => stats.spoofed = stats.spoofed.saturating_add(1),
            }
        },
        Path::Isolated => stats.denied = stats.denied.saturating_add(1),
        Path::Spoofed => stats.spoofed = stats.spoofed.saturating_add(1),
    }
}

/// Subnet checks precede admission. No packet can touch the TUN or a spoke
/// after a failed drain check, including a rejected local firewall reply.
pub open spec fn pipe_step(
    p: PipePolicy, s: Seq<u8>, events: Seq<Effect>, next: Seq<Effect>,
    before: Seq<Seq<u8>>, out: Seq<Seq<u8>>,
) -> bool {
    if !well_formed(s, false) || !p.remote.covers(address(s, 12) as u32)
        || !p.subnet.covers(address(s, 16) as u32) {
        next == events && out == before
    } else {
        let ip = packet(s);
        let allowed = events.push(Effect::Admit(s, true));
        ||| next == events.push(Effect::Admit(s, false)) && out == before
        ||| if ip.dst == p.local {
            ||| next == allowed.push(Effect::Filter(ip.src, s, false)) && out == before
            ||| next == allowed.push(Effect::Filter(ip.src, s, true)) && out == before.push(s)
        } else {
            next == allowed.push(Effect::Spoke(ip.dst, s)) && out == before
        }
    }
}

fn pipe_packet<B: Buffer, P: PipePort<B>>(
    io: &mut P, policy: PipePolicy, pkt: B, out: &mut P::Queue, stats: &mut Counts,
)
    ensures
        pipe_step(policy, pkt.data(), old(io).events(), final(io).events(),
            old(out).packets(), final(out).packets()),
        final(out).packets() == old(out).packets() || {
            let s = pkt.data();
            &&& final(out).packets() == old(out).packets().push(s)
            &&& well_formed(s, false) && policy.remote.covers(address(s, 12) as u32)
            &&& address(s, 16) == policy.local && policy.subnet.covers(policy.local)
            &&& final(io).events().last() == Effect::Filter(address(s, 12) as u32, s, true)
        },
{
    let Some(ip) = inspect(pkt.bytes(), false) else {
        stats.spoofed = stats.spoofed.saturating_add(1);
        return;
    };
    assert(ip == packet(pkt.data()));
    let path = classify_pipe(policy, ip);
    if matches!(path, Path::Spoofed) {
        stats.spoofed = stats.spoofed.saturating_add(1);
        return;
    }
    assert(policy.remote.covers(ip.src) && policy.subnet.covers(ip.dst));
    if !io.admit(&pkt) { return; }
    stats.credit(pkt.bytes().len());
    if matches!(path, Path::Spoke) {
        assert(ip.dst != policy.local);
        io.relay_spoke(ip.dst, &pkt);
    } else if io.check(ip.src, pkt.bytes()) {
        out.push_ip(pkt);
    }
}

/// The witness is erased. The I/O boundary receives only packets
/// justified by this batch's decisions, in order, including any LAN copy.
#[inline]
fn handoff<B: Buffer, P: Inbound<B>>(io: P, out: P::Queue, stats: Counts, _witness: Ghost<(int, u32)>)
    -> Option<P::Reader>
    requires
        0 <= _witness@.0 <= io.events().len(),
        out.packets() == approved(io.events(), _witness@.0, _witness@.1),
{
    io.publish(out, stats)
}

/// Per-connection loop. The I/O wait can stop at any point, but it never
/// owns the reassembly table or the authenticated policy.
#[verifier::exec_allows_no_decreases_clause]
pub async fn run_peer_rx<B: Buffer, P: PeerPort<B>, R: Io<(P::Reader, Vec<B>), Option<(P, Read<B>)>>>(
    reader: P::Reader, buffers: Vec<B>, wait: R, policy: PeerPolicy,
) -> (exit: Stop)
    ensures exit is Input || exit is Invalid || exit is Output,
{
    let mut table = ReassemblyTable::new();
    let mut next = (reader, buffers);
    loop
        invariant table.wf(),
    {
        let Some((mut io, mut read)) = wait.start(next).await else { return Stop::Input; };
        if !read.valid() { return Stop::Invalid; }
        let mut stats = Counts::new();
        let mut clock = None;
        let mut out = P::Queue::empty(read.filled);
        let ghost start = io.events().len() as int;
        assert(out.packets() =~= approved(io.events(), start, policy.local));
        let mut i = 0usize;
        while i < read.filled
            invariant
                table.wf(), i <= read.filled <= read.buffers.len(),
                0 <= start <= io.events().len(),
                out.packets() == approved(io.events(), start, policy.local),
                out.packets().len() <= 2 * i,
            decreases read.filled - i,
        {
            if let Some(pkt) = receive(&mut table, &mut read.buffers[i], &io, &mut clock, &mut stats) {
                let ghost events = io.events();
                let ghost prior = out.packets();
                let ghost routed = io.authorized(address(pkt.data(), 12) as u32);
                peer_packet(&mut io, policy, pkt, &mut out, &mut stats);
                proof {
                    peer_approved(policy, pkt.data(), routed, events, io.events(),
                        prior, out.packets(), start);
                }
            }
            i += 1;
        }
        let Some(reader) = handoff::<B, P>(io, out, stats, Ghost((start, policy.local))) else {
            return Stop::Output;
        };
        next = (reader, read.buffers);
    }
}

/// A pipe has no operation for forwarding to another pipe.
#[verifier::exec_allows_no_decreases_clause]
pub async fn run_pipe_rx<B: Buffer, P: PipePort<B>, R: Io<(P::Reader, Vec<B>), Option<(P, Read<B>)>>>(
    reader: P::Reader, buffers: Vec<B>, wait: R, policy: PipePolicy,
) -> (exit: Stop)
    ensures exit is Input || exit is Invalid || exit is Output,
{
    let mut table = ReassemblyTable::new();
    let mut next = (reader, buffers);
    loop
        invariant table.wf(),
    {
        let Some((mut io, mut read)) = wait.start(next).await else { return Stop::Input; };
        if !read.valid() { return Stop::Invalid; }
        let mut stats = Counts::new();
        let mut clock = None;
        let mut out = P::Queue::empty(read.filled);
        let ghost start = io.events().len() as int;
        assert(out.packets() =~= approved(io.events(), start, policy.local));
        let mut i = 0usize;
        while i < read.filled
            invariant
                table.wf(), i <= read.filled <= read.buffers.len(),
                0 <= start <= io.events().len(),
                out.packets() == approved(io.events(), start, policy.local),
                out.packets().len() <= i,
            decreases read.filled - i,
        {
            if let Some(pkt) = receive(&mut table, &mut read.buffers[i], &io, &mut clock, &mut stats) {
                let ghost events = io.events();
                let ghost prior = out.packets();
                pipe_packet(&mut io, policy, pkt, &mut out, &mut stats);
                proof {
                    pipe_approved(policy, pkt.data(), events, io.events(), prior, out.packets(), start);
                }
            }
            i += 1;
        }
        let Some(reader) = handoff::<B, P>(io, out, stats, Ghost((start, policy.local))) else {
            return Stop::Output;
        };
        next = (reader, read.buffers);
    }
}

} // verus!
