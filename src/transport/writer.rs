//! One owner for the TUN write half and one reorder window per primary session.
use super::device::BATCH_SIZE;
use super::reorder::ReorderBuf;
#[cfg(verus_keep_ghost)]
use super::reorder::{WINDOW, holes, occupied};
use super::task::{Io, Stop};
use vstd::prelude::*;

verus! {

#[derive(Debug)]
pub enum Message<T, Q> {
    Direct(Q),
    Bulk { peer_session: usize, seq: u64, frame: T },
    BulkBatch { peer_session: usize, frames: Vec<(u64, T)> },
    BulkDrop { peer_session: usize, seq: u64 },
    BulkClosed { peer_session: usize },
}

pub trait Direct<T> {
    spec fn frames(&self) -> Seq<T>;

    fn append_to(self, out: &mut Vec<T>) where Self: Sized
        ensures final(out)@ == old(out)@ + self.frames();
}

pub open spec fn fresh<T>(r: &ReorderBuf<T>) -> bool {
    r.base() == 0 && r.age() == 0 && r.window().len() == WINDOW && holes(r.window(), 0, WINDOW as int)
}

pub open spec fn opened<T>(before: Map<usize, ReorderBuf<T>>, id: usize, ring: &ReorderBuf<T>) -> bool {
    match before.get(id) { Some(r) => r == *ring, None => fresh(ring) }
}

pub trait Sessions<T> {
    spec fn rings(&self) -> Map<usize, ReorderBuf<T>>;

    fn get_or_open(&mut self, id: usize) -> (r: &mut ReorderBuf<T>)
        ensures
            opened(old(self).rings(), id, &*r),
            final(self).rings() == old(self).rings().insert(id, *final(r));

    fn remove(&mut self, id: usize) -> (r: Option<ReorderBuf<T>>)
        ensures r == old(self).rings().get(id), final(self).rings() == old(self).rings().remove(id);

    fn has_buffered(&self) -> (any: bool)
        ensures any == (exists|id: usize| self.rings().contains_key(id)
            && occupied(#[trigger] self.rings()[id].window()) > 0);

    /// Calls ReorderBuf::on_stale_tick once per session, in map iteration order.
    fn tick_all(&mut self, out: &mut Vec<T>)
        ensures
            final(self).rings().dom() == old(self).rings().dom(),
            old(out)@.is_prefix_of(final(out)@);
}

/// A batch is equivalent to processing each frame separately in input order.
pub open spec fn trace<T>(steps: Seq<(ReorderBuf<T>, Seq<T>)>, batch: Seq<(u64, T)>, n: int) -> bool {
    &&& 0 <= n <= batch.len()
    &&& steps.len() == n + 1
    &&& forall|j: int| 0 <= j < n ==> (#[trigger] steps[j]).0.observed(
        batch[j].0, Some(batch[j].1), &steps[j + 1].0, steps[j].1, steps[j + 1].1)
}

pub open spec fn applied<T>(initial: ReorderBuf<T>, batch: Seq<(u64, T)>,
    after: ReorderBuf<T>, before: Seq<T>, out: Seq<T>) -> bool {
    exists|steps: Seq<(ReorderBuf<T>, Seq<T>)>| {
        &&& #[trigger] trace(steps, batch, batch.len() as int)
        &&& steps[0] == (initial, before) && steps.last() == (after, out)
    }
}

fn apply_batch<T>(ring: &mut ReorderBuf<T>, frames: Vec<(u64, T)>, out: &mut Vec<T>)
    ensures applied(*old(ring), frames@, *final(ring), old(out)@, final(out)@),
{
    let ghost mut steps = seq![(*ring, out@)];
    for item in it: frames
        invariant
            it.seq() == frames@,
            trace(steps, frames@, it.index()),
            steps[0] == (*old(ring), old(out)@),
            steps.last() == (*ring, out@),
    {
        ring.push(item.0, item.1, out);
        proof {
            let prev = steps;
            steps = prev.push((*ring, out@));
            assert forall|j: int| 0 <= j <= it.index() implies (#[trigger] steps[j]).0.observed(
                frames@[j].0, Some(frames@[j].1), &steps[j + 1].0, steps[j].1, steps[j + 1].1) by {
                assert(steps[j] == prev[j]);
            }
        }
    }
    assert(trace(steps, frames@, frames.len() as int));
}

pub open spec fn dispatched<T, Q: Direct<T>>(msg: Message<T, Q>,
    rings: Map<usize, ReorderBuf<T>>, next: Map<usize, ReorderBuf<T>>, prior: Seq<T>, out: Seq<T>,
) -> bool {
    match msg {
        Message::Direct(q) => next == rings && out == prior + q.frames(),
        Message::BulkClosed { peer_session: id } => {
            &&& next == rings.remove(id)
            &&& match rings.get(id) {
                None => out == prior,
                Some(r) => exists|a: ReorderBuf<T>| #[trigger] r.flushed(&a, prior, out),
            }
        },
        Message::Bulk { peer_session: id, seq, frame } => {
            &&& next.contains_key(id) && next == rings.insert(id, next[id])
            &&& exists|r: ReorderBuf<T>| #[trigger] opened(rings, id, &r)
                && r.observed(seq, Some(frame), &next[id], prior, out)
        },
        Message::BulkDrop { peer_session: id, seq } => {
            &&& next.contains_key(id) && next == rings.insert(id, next[id])
            &&& exists|r: ReorderBuf<T>| #[trigger] opened(rings, id, &r)
                && r.observed(seq, None, &next[id], prior, out)
        },
        Message::BulkBatch { peer_session: id, frames } => {
            &&& next.contains_key(id) && next == rings.insert(id, next[id])
            &&& exists|r: ReorderBuf<T>| #[trigger] opened(rings, id, &r)
                && applied(r, frames@, next[id], prior, out)
        },
    }
}

/// In particular a skip can be the first message for its session.
pub fn handle_msg<T, Q: Direct<T>, S: Sessions<T>>(
    msg: Message<T, Q>, rings: &mut S, out: &mut Vec<T>,
)
    ensures dispatched(msg, old(rings).rings(), final(rings).rings(), old(out)@, final(out)@),
{
    match msg {
        Message::Direct(b) => b.append_to(out),
        Message::Bulk { peer_session, seq, frame } => {
            let ring = rings.get_or_open(peer_session);
            ring.push(seq, frame, out);
        },
        Message::BulkBatch { peer_session, frames } => {
            let ring = rings.get_or_open(peer_session);
            apply_batch(ring, frames, out);
        },
        Message::BulkDrop { peer_session, seq } => {
            let ring = rings.get_or_open(peer_session);
            ring.skip(seq, out);
        },
        Message::BulkClosed { peer_session } => {
            if let Some(mut ring) = rings.remove(peer_session) {
                ring.drain_all(out);
            }
        },
    }
}

pub enum Event<T, Q> { Message(Message<T, Q>), Tick, Closed }

pub trait Queue<T, Q> {
    fn try_receive(&mut self) -> Option<Message<T, Q>>;
}

/// A timer is armed only while a gap exists. Drain at most one extra batch
/// per turn, so traffic consisting entirely of skips cannot starve the tick.
#[verifier::exec_allows_no_decreases_clause]
pub async fn run_tun_writer<T, Q: Direct<T>, S: Sessions<T>, R: Queue<T, Q>, W,
    Wait: Io<(R, bool, bool), (R, Event<T, Q>)>, Write: Io<(W, Vec<T>), Option<(W, Vec<T>)>>>(
    mut rings: S, mut rx: R, mut writer: W, wait: Wait, write: Write,
) -> (exit: Stop)
    ensures exit is Input || exit is Output,
{
    let mut combined = Vec::with_capacity(BATCH_SIZE * 2);
    let mut armed = false;
    loop
        invariant combined.len() == 0,
    {
        let buffered = rings.has_buffered();
        let (mut queue, event) = wait.start((rx, buffered, buffered && !armed)).await;
        armed = buffered;
        let tick = match event {
            Event::Closed => return Stop::Input,
            Event::Tick => true,
            Event::Message(msg) => { handle_msg(msg, &mut rings, &mut combined); false },
        };
        let mut budget = BATCH_SIZE - 1;
        while combined.len() < BATCH_SIZE && budget > 0
            decreases budget,
        {
            let Some(msg) = queue.try_receive() else { break; };
            handle_msg(msg, &mut rings, &mut combined);
            budget -= 1;
        }
        rx = queue;
        if tick && buffered { rings.tick_all(&mut combined); }
        if combined.len() != 0 {
            let Some((w, mut recycled)) = write.start((writer, combined)).await else {
                return Stop::Output;
            };
            writer = w;
            recycled.clear();
            combined = recycled;
        }
    }
}

} // verus!
