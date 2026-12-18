//! Bulk-lane tasks. These loops own the parser and the framing slab; only
//! socket reads, queue reservations and writes suspend in the runtime.
use super::buffer::{Buffer, Slab};
#[cfg(verus_keep_ghost)]
use super::frame::vnet_ok;
use super::frame::{Frame, validate_vnet_ipv4};
use super::ipv4::*;
#[cfg(verus_keep_ghost)]
use super::stream::BULK_HDR_LEN;
use super::stream::{self, BulkPending};
use super::task::{Io, Read, Stop};
use super::writer::Message;
use vstd::prelude::*;

verus! {

pub trait Transmit<B: Buffer> {
    spec fn popped(&self) -> Seq<(u64, Frame<B>)>;

    fn try_receive(&mut self) -> (r: Option<(u64, Frame<B>)>)
        ensures final(self).popped() == match r {
            None => old(self).popped(), Some(item) => old(self).popped().push(item),
        };
}

pub open spec fn encoded<B: Buffer>(items: Seq<(u64, Frame<B>)>, wire: Seq<B>, bytes: int) -> bool
    decreases items.len(),
{
    if items.len() == 0 { wire.len() == 0 && bytes == 0 }
    else {
        let (seq, frame) = items.last();
        let len = frame.data().len();
        &&& wire.len() == items.len() * 2
        &&& 1 <= len <= MAX_BULK_FRAME_LEN
        &&& wire[wire.len() - 2].data() == stream::wire_header(seq, frame is Vnet, len as u32)
        &&& wire.last().data() == frame.data()
        &&& encoded(items.drop_last(), wire.take(wire.len() - 2), bytes - len - BULK_HDR_LEN)
    }
}

/// One wire write contains only complete frames, at most 32 of them.
fn coalesce<B: Buffer, S: Slab<B>, R: Transmit<B>>(
    first: (u64, Frame<B>), rx: &mut R, slab: &mut S, chunks: &mut Vec<B>,
) -> (ok: bool)
    requires old(slab).data().len() == 0,
    ensures
        final(slab).data().len() == 0,
        ok ==> 2 <= final(chunks).len() <= 64,
        ({
            let items = seq![first] + final(rx).popped().skip(old(rx).popped().len() as int);
            if ok {
                exists|n: int| 0 < n <= 131072 + BULK_HDR_LEN + MAX_BULK_FRAME_LEN &&
                    #[trigger] encoded(items, final(chunks)@, n)
            } else {
                items.last().1.data().len() == 0 || items.last().1.data().len() > MAX_BULK_FRAME_LEN
            }
        }),
{
    chunks.clear();
    let mut bytes = 0usize;
    let mut item = first;
    let ghost mut done = Seq::<(u64, Frame<B>)>::empty();
    let ghost base = old(rx).popped().len() as int;
    assert(done.push(item) =~= seq![first] + rx.popped().skip(base));
    loop
        invariant
            slab.data().len() == 0,
            base == old(rx).popped().len() <= rx.popped().len(),
            done.push(item) == seq![first] + rx.popped().skip(base),
            chunks.len() == done.len() * 2, chunks.len() < 64,
            bytes < 131072, encoded(done, chunks@, bytes as int),
        decreases 64 - chunks.len(),
    {
        let ghost prior = chunks@;
        let ghost sent = item;
        let (vnet, payload) = item.1.into_wire();
        let Some(n) = stream::push_bulk_chunks(slab, chunks, item.0, vnet, payload) else { return false; };
        bytes += n;
        proof {
            assert(chunks@.take(chunks.len() - 2) =~= prior);
            assert(done.push(sent).drop_last() =~= done);
            done = done.push(sent);
            assert(encoded(done, chunks@, bytes as int));
        }
        if !stream::can_coalesce(bytes, chunks.len()) { return true; }
        let Some(next) = rx.try_receive() else { return true; };
        item = next;
        assert(done.push(item) =~= seq![first] + rx.popped().skip(base));
    }
}

pub enum Written<W, B> { Complete(W, Vec<B>), Cancelled, Failed }

#[verifier::exec_allows_no_decreases_clause]
pub async fn run_bulk_lane_tx<B: Buffer, S: Slab<B>, R: Transmit<B>, W,
    Wait: Io<R, Option<(R, (u64, Frame<B>))>>, Write: Io<(W, Vec<B>), Written<W, B>>>(
    mut rx: R, mut writer: W, mut slab: S, wait: Wait, write: Write,
) -> (exit: Stop)
    requires slab.data().len() == 0,
    ensures !(exit is Output),
{
    let mut chunks = Vec::with_capacity(64);
    loop
        invariant slab.data().len() == 0,
    {
        let Some((mut queue, first)) = wait.start(rx).await else { return Stop::Input; };
        if !coalesce(first, &mut queue, &mut slab, &mut chunks) { return Stop::Invalid; }
        assert(2 <= chunks.len() <= 64);
        match write.start((writer, chunks)).await {
            Written::Cancelled => return Stop::Input,
            Written::Failed => return Stop::Failed,
            Written::Complete(w, recycled) => { writer = w; chunks = recycled; },
        }
        rx = queue;
    }
}

pub trait Receive {
    spec fn checks(&self) -> Seq<(Seq<u8>, bool, bool)>;

    fn allowed(&mut self, ip: &[u8], gso: bool) -> (ok: bool)
        requires well_formed(ip@, gso),
        ensures final(self).checks() == old(self).checks().push((ip@, gso, ok));

    fn denied(&mut self)
        ensures final(self).checks() == old(self).checks();
    fn credit(&mut self, packets: usize, bytes: u64)
        ensures final(self).checks() == old(self).checks();
}

pub open spec fn legitimate(s: Seq<u8>, vnet: bool, peer: u32, local: u32) -> bool {
    let ip = if vnet { s.skip(10) } else { s };
    &&& if vnet { vnet_ok(s) } else { well_formed(s, false) }
    &&& address(ip, 12) == peer && address(ip, 16) == local
}

/// Invalid input closes the lane. A denied but otherwise valid packet
/// advances only its own sequence number, never entering the output queue.
#[inline]
fn validate<B: Buffer, R: Receive>(io: &mut R, peer: u32, local: u32, vnet: bool, payload: B)
    -> (result: Result<Option<Frame<B>>, ()>)
    ensures
        result.is_ok() == legitimate(payload.data(), vnet, peer, local),
        match result {
            Err(()) => *final(io) == *old(io),
            Ok(value) => {
                let s = payload.data();
                let ip = if vnet { s.skip(10) } else { s };
                &&& final(io).checks() == old(io).checks().push((ip, vnet && s[1] == 1, value.is_some()))
                &&& value matches Some(f) ==> f.ip() == ip && f.data() == s && (f is Vnet) == vnet
            },
        },
{
    let data = payload.bytes();
    let meta = if vnet { validate_vnet_ipv4(data) } else { inspect(data, false) };
    let Some(ip) = meta else { return Err(()); };
    if ip.src != peer || ip.dst != local { return Err(()); }
    let gso = vnet && data[1] == VIRTIO_NET_HDR_GSO_TCPV4;
    let frame = if vnet { Frame::Vnet(payload) } else { Frame::Ip(payload) };
    if io.allowed(frame.ip_slice(), gso) { Ok(Some(frame)) } else { Ok(None) }
}

pub open spec fn frames_of<T, Q>(m: Message<T, Q>, session: usize, batch: Seq<(u64, T)>) -> bool {
    match m {
        Message::Bulk { peer_session, seq, frame } => session == peer_session && batch == seq![(seq, frame)],
        Message::BulkBatch { peer_session, frames } => session == peer_session && frames@ == batch,
        _ => false,
    }
}

fn make_message<T, Q>(session: usize, frames: &mut Vec<(u64, T)>) -> (m: Message<T, Q>)
    requires old(frames).len() > 0,
    ensures final(frames).len() == 0, frames_of(m, session, old(frames)@),
{
    if frames.len() == 1 {
        let (seq, frame) = frames.pop().unwrap();
        assert(old(frames)@ =~= seq![(seq, frame)]);
        Message::Bulk { peer_session: session, seq, frame }
    } else {
        let mut batch = Vec::with_capacity(16);
        core::mem::swap(frames, &mut batch);
        Message::BulkBatch { peer_session: session, frames: batch }
    }
}

pub struct Lane {
    pub peer: u32,
    pub local: u32,
    pub session: usize,
    pub allow_vnet: bool,
}

pub open spec fn deliverable<B: Buffer>(lane: Lane, batch: Seq<(u64, Frame<B>)>) -> bool {
    forall|j: int| 0 <= j < batch.len() ==> {
        let f = (#[trigger] batch[j]).1;
        &&& legitimate(f.data(), f is Vnet, lane.peer, lane.local)
        &&& f is Vnet ==> lane.allow_vnet
    }
}

/// Before a lane can send a batch, it must correspond one-for-one to the
/// contiguous run of positive checks immediately preceding this flush.
/// `end` excludes the negative check that may have triggered the flush.
pub open spec fn permitted<B: Buffer>(frames: Seq<(u64, Frame<B>)>,
    checks: Seq<(Seq<u8>, bool, bool)>, end: int) -> bool {
    &&& frames.len() <= end <= checks.len()
    &&& forall|j: int| 0 <= j < frames.len() ==> {
        let f = (#[trigger] frames[j]).1;
        &&& checks[end - frames.len() + j] == (f.ip(), f is Vnet && f.data()[1] == 1, true)
    }
}

proof fn permit_one<B: Buffer>(frames: Seq<(u64, Frame<B>)>, checks: Seq<(Seq<u8>, bool, bool)>,
    seq: u64, frame: Frame<B>)
    requires permitted(frames, checks, checks.len() as int),
    ensures permitted(frames.push((seq, frame)),
        checks.push((frame.ip(), frame is Vnet && frame.data()[1] == 1, true)), checks.len() as int + 1),
{
    let next = frames.push((seq, frame));
    let more = checks.push((frame.ip(), frame is Vnet && frame.data()[1] == 1, true));
    assert forall|i: int| 0 <= i < next.len() implies {
        let f = (#[trigger] next[i]).1;
        &&& more[more.len() - next.len() + i] == (f.ip(), f is Vnet && f.data()[1] == 1, true)
    } by {
        if i < frames.len() { assert(next[i] == frames[i]); }
    }
}

#[inline]
fn handoff<B: Buffer, D: Receive, Q>(lane: &Lane, port: &mut D, frames: &mut Vec<(u64, Frame<B>)>,
    bytes: u64, _end: Ghost<int>) -> (m: Message<Frame<B>, Q>)
    requires
        old(frames).len() > 0, deliverable(*lane, old(frames)@),
        permitted(old(frames)@, old(port).checks(), _end@),
    ensures
        final(frames).len() == 0,
        final(port).checks() == old(port).checks(),
        frames_of(m, lane.session, old(frames)@),
{
    port.credit(frames.len(), bytes);
    make_message(lane.session, frames)
}

pub enum Received<D, B> {
    Batch(D, Read<B>),
    Eof,
    Cancelled,
}

/// Flush a contiguous run before passing a skip to the writer. Thus a denied
/// frame cannot overtake earlier frames from the same lane, even at a gap.
#[verifier::exec_allows_no_decreases_clause]
pub async fn run_bulk_lane_rx<B: Buffer, S: Slab<B>, D: Receive, Q,
    Wait: Io<(D, Vec<B>), Received<D, B>>, Publish: Io<(D, Message<Frame<B>, Q>), Option<D>>>(
    lane: Lane, mut io: D, mut buffers: Vec<B>, slab: S, wait: Wait, publish: Publish,
) -> (exit: Stop)
    requires slab.data().len() == 0,
    ensures !(exit is Failed),
{
    let mut pending = BulkPending::new::<B>(slab);
    let mut frames = Vec::with_capacity(16);
    loop
        invariant pending.valid::<B>(), frames.len() == 0,
    {
        let (mut port, mut read) = match wait.start((io, buffers)).await {
            Received::Batch(d, r) => (d, r),
            Received::Cancelled => return Stop::Input,
            Received::Eof => {
                if pending.is_empty::<B>() { return Stop::Input; }
                return Stop::Invalid;
            },
        };
        if !read.valid() { return Stop::Invalid; }
        let mut bytes = 0u64;
        let mut i = 0usize;
        while i < read.filled
            invariant
                i <= read.filled <= read.buffers.len(), pending.valid::<B>(),
                deliverable(lane, frames@),
                permitted(frames@, port.checks(), port.checks().len() as int),
            decreases read.filled - i,
        {
            let chunk = &mut read.buffers[i];
            while chunk.bytes().len() != 0
                invariant
                    pending.valid::<B>(), deliverable(lane, frames@),
                    permitted(frames@, port.checks(), port.checks().len() as int),
                decreases pending.data::<B>().len() + chunk.data().len(),
            {
                let (seq, vnet, payload) = match stream::next_bulk_frame(&mut pending, chunk, lane.allow_vnet) {
                    Ok(Some(f)) => f,
                    Ok(None) => break,
                    Err(()) => return Stop::Invalid,
                };
                assert(vnet ==> lane.allow_vnet);
                let ghost prior = port.checks();
                match validate(&mut port, lane.peer, lane.local, vnet, payload) {
                    Err(()) => return Stop::Invalid,
                    Ok(Some(f)) => {
                        proof { permit_one(frames@, prior, seq, f); }
                        bytes = bytes.saturating_add(f.ip_len() as u64);
                        frames.push((seq, f));
                    },
                    Ok(None) => {
                        port.denied();
                        assert(port.checks().last().2 == false);
                        let skip = Message::BulkDrop { peer_session: lane.session, seq };
                        if !frames.is_empty() {
                            let message = handoff(&lane, &mut port, &mut frames, bytes,
                                Ghost(prior.len() as int));
                            let Some(p) = publish.start((port, message)).await else { return Stop::Output; };
                            port = p;
                            bytes = 0;
                        }
                        let Some(p) = publish.start((port, skip)).await else { return Stop::Output; };
                        port = p;
                    },
                }
            }
            i += 1;
        }
        if !frames.is_empty() {
            let ghost end = port.checks().len() as int;
            let message = handoff(&lane, &mut port, &mut frames, bytes, Ghost(end));
            let Some(p) = publish.start((port, message)).await else { return Stop::Output; };
            port = p;
        }
        io = port;
        buffers = read.buffers;
    }
}

} // verus!
