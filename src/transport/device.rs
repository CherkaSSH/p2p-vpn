//! Device I/O is abstract. The traces count successful reads and attempted
//! writes, not successful delivery by a network stack or a NIC.
use super::buffer::{Buffer, Slab};
use super::frame::Frame;
use core::future::Future;
#[cfg(verus_keep_ghost)]
use vstd::future::{FutureAdditionalSpecFns, FutureSpec};
use vstd::prelude::*;

verus! {

pub const BATCH_SIZE: usize = 64;
pub const MAX_BATCH_BYTES: usize = 512 * 1024;
pub const SLAB_CAPACITY: usize = 2 * 1024 * 1024;

/// The kernel fills a reusable read buffer. Copy only the initialized prefix,
/// without exposing spare bytes from this or a previous read.
#[inline]
pub fn read_prefix<B: Buffer, S: Slab<B>>(slab: &mut S, buf: &[u8], n: usize) -> (r: Option<B>)
    ensures
        r.is_some() == (n <= buf.len() && old(slab).data().len() + n <= isize::MAX),
        r matches Some(b) ==> b.data() == buf@.take(n as int) && final(slab).data().len() == 0,
        r.is_none() ==> *final(slab) == *old(slab),
{
    let start = slab.bytes().len();
    if n > buf.len() || n > isize::MAX as usize || start > isize::MAX as usize - n {
        return None;
    }
    slab.append(&buf[..n]);
    let b = slab.take_after(start);
    assert(b.data() =~= buf@.take(n as int));
    Some(b)
}

/// GRO requires a fresh, zeroed virtio header before each plain IP packet.
pub fn gro_payload<B: Buffer>(buf: &mut Vec<u8>, packet: &Frame<B>) -> (ok: bool)
    ensures
        ok == (packet.ip().len() + 10 <= isize::MAX),
        ok ==> final(buf)@ == Seq::<u8>::new(10, |i: int| 0u8) + packet.ip(),
        !ok ==> *final(buf) == *old(buf),
{
    let bytes = packet.ip_slice();
    if bytes.len() > isize::MAX as usize - super::ipv4::VNET_HDR_LEN { return false; }
    buf.clear();
    let prefix = [0u8; super::ipv4::VNET_HDR_LEN];
    buf.extend_from_slice(&prefix);
    assert(buf@ =~= Seq::<u8>::new(10, |i: int| 0u8));
    buf.extend_from_slice(bytes);
    assert(buf@ =~= Seq::<u8>::new(10, |i: int| 0u8) + packet.ip());
    true
}

pub trait Source<B: Buffer> {
    spec fn reads(&self) -> Seq<B>;

    fn try_read(&mut self) -> (r: Option<B>)
        ensures final(self).reads() == match r {
            Some(b) => old(self).reads().push(b),
            None => old(self).reads(),
        };
}

pub open spec fn wrapped<B>(b: B, vnet: bool) -> Frame<B> {
    if vnet { Frame::Vnet(b) } else { Frame::Ip(b) }
}

#[inline]
fn wrap<B>(b: B, vnet: bool) -> (f: Frame<B>)
    ensures f == wrapped(b, vnet),
{
    if vnet { Frame::Vnet(b) } else { Frame::Ip(b) }
}

pub open spec fn appended<B>(first: B, rest: Seq<B>, vnet: bool) -> Seq<Frame<B>> {
    seq![wrapped(first, vnet)] + rest.map_values(|b| wrapped(b, vnet))
}

/// After one blocking read, drain without waiting. An error during the drain
/// cannot discard frames that have already been read.
pub fn recv_batch<B: Buffer, S: Source<B>>(
    first: B, source: &mut S, out: &mut Vec<Frame<B>>, vnet: bool,
) -> (count: usize)
    ensures
        1 <= count <= BATCH_SIZE,
        final(source).reads().len() == old(source).reads().len() + count - 1,
        final(out)@.len() == old(out)@.len() + count,
        final(out)@ == old(out)@ + appended(first,
            final(source).reads().skip(old(source).reads().len() as int), vnet),
{
    let mut bytes = first.bytes().len();
    out.push(wrap(first, vnet));
    let mut n = 1usize;
    let ghost start = old(source).reads().len() as int;
    assert(out@ =~= old(out)@ + appended(first, source.reads().skip(start), vnet));
    while n < BATCH_SIZE && bytes < MAX_BATCH_BYTES
        invariant
            1 <= n <= BATCH_SIZE,
            start == old(source).reads().len(),
            source.reads().len() == start + n - 1,
            out@.len() == old(out)@.len() + n,
            out@ == old(out)@ + appended(first, source.reads().skip(start), vnet),
        decreases BATCH_SIZE - n,
    {
        let Some(next) = source.try_read() else { break; };
        bytes = bytes.saturating_add(next.bytes().len());
        out.push(wrap(next, vnet));
        n += 1;
        assert(out@ =~= old(out)@ + appended(first, source.reads().skip(start), vnet));
    }
    n
}

/// The device handle moves into the future and back, so no boxed future or
/// allocation is needed for an individual write.
pub trait Sink<'a, B: Buffer + 'a, D, E> {
    type Write: Future<Output = (D, Result<(), E>)>;

    spec fn attempts(&self, dev: &D) -> Seq<Frame<B>>;
    spec fn errors(&self, dev: &D) -> Seq<E>;

    fn submit(&self, dev: D, frames: &'a [Frame<B>], gro: bool) -> (w: Self::Write)
        requires
            if gro { frames.len() > 0 && forall|i: int| 0 <= i < frames.len() ==> frames@[i] is Ip }
            else { frames.len() == 1 },
        ensures
            w.obeys_future_laws(),
            w.awaited() ==> self.attempts(&w@.0) == self.attempts(&dev) + frames@,
            w.awaited() ==> self.errors(&w@.0) == reported(self.errors(&dev), w@.1);
}

pub open spec fn reported<E>(errors: Seq<E>, r: Result<(), E>) -> Seq<E> {
    match r { Ok(()) => errors, Err(e) => errors.push(e) }
}

pub open spec fn outcome<E>(start: int, errors: Seq<E>, r: Result<(), E>) -> bool {
    match r {
        Ok(()) => errors.len() == start,
        Err(e) => errors.len() > start && errors.last() == e,
    }
}

/// An offloaded write must stop before the next virtio header. The next
/// frame is written exactly once even if the previous write failed.
pub async fn write_batch<'a, B: Buffer + 'a, D, E, S: Sink<'a, B, D, E>>(
    sink: S, dev: D, packets: &'a [Frame<B>], offload: bool,
) -> (r: (D, Result<(), E>))
    ensures
        sink.attempts(&r.0) == sink.attempts(&dev) + packets@,
        outcome(sink.errors(&dev).len() as int, sink.errors(&r.0), r.1),
{
    let mut handle = dev;
    let mut result = Ok(());
    let mut i = 0usize;
    assert(sink.attempts(&handle) =~= sink.attempts(&dev) + packets@.take(0));
    while i < packets.len()
        invariant
            i <= packets.len(),
            sink.attempts(&handle) == sink.attempts(&dev) + packets@.take(i as int),
            outcome(sink.errors(&dev).len() as int, sink.errors(&handle), result),
        decreases packets.len() - i,
    {
        let mut end = i + 1;
        let submitted = if offload && matches!(packets[i], Frame::Ip(_)) {
            while end < packets.len() && matches!(packets[end], Frame::Ip(_))
                invariant
                    i < end <= packets.len(),
                    forall|j: int| i <= j < end ==> packets@[j] is Ip,
                decreases packets.len() - end,
            {
                end += 1;
            }
            let run = &packets[i..end];
            assert forall|j: int| 0 <= j < run.len() implies run@[j] is Ip by {
                assert(packets@[i + j] is Ip);
            }
            sink.submit(handle, run, true)
        } else {
            sink.submit(handle, &packets[i..end], false)
        };
        let (next, op) = submitted.await;
        handle = next;
        if let Err(e) = op {
            result = Err(e);
        }
        assert(sink.attempts(&handle) =~= sink.attempts(&dev) + packets@.take(end as int));
        i = end;
    }
    assert(packets@.take(i as int) =~= packets@);
    (handle, result)
}

} // verus!
