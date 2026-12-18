//! One ring per peer session. A sequence is retired once delivered, skipped,
//! or passed over by a timeout or flush. The first observation wins.
use vstd::prelude::*;

verus! {

pub const WINDOW: u64 = 4096;
pub const HALF_RANGE: u64 = 0x8000_0000_0000_0000;

// None is a hole. Some(None) records a skip and Some(Some(t)) owns a frame.
type Slot<T> = Option<Option<T>>;

struct Ring<T> {
    slots: Vec<Slot<T>>,
    len: usize,
}

/// The cursor and ring are private. Public operations need no preconditions.
pub struct ReorderBuf<T> {
    ring: Ring<T>,
    next: u64,
    ticks: u8,
}

enum Drain {
    Ready,
    Expired,
    Closing,
}

pub open spec fn occupied<T>(s: Seq<Slot<T>>) -> int
    decreases s.len(),
{
    if s.len() == 0 { 0 }
    else { (if s[0].is_some() { 1int } else { 0int }) + occupied(s.skip(1)) }
}

pub open spec fn holes<T>(s: Seq<Slot<T>>, lo: int, hi: int) -> bool {
    forall|i: int| lo <= i < hi ==> s[i].is_none()
}

pub open spec fn present<T>(s: Seq<Slot<T>>, lo: int, hi: int) -> bool {
    forall|i: int| lo <= i < hi ==> s[i].is_some()
}

/// Append just the frames from the first n positions, in serial order.
pub open spec fn deliver<T>(s: Seq<Slot<T>>, n: int, out: Seq<T>) -> Seq<T>
    recommends 0 <= n <= s.len(),
    decreases n,
{
    if n <= 0 { out } else {
        let prefix = deliver(s, n - 1, out);
        match s[n - 1] {
            Some(Some(frame)) => prefix.push(frame),
            _ => prefix,
        }
    }
}

pub open spec fn shifted<T>(s: Seq<Slot<T>>, n: int) -> Seq<Slot<T>> {
    Seq::new(s.len(), |i: int| if i + n < s.len() { s[i + n] } else { None })
}

pub proof fn count_bounds<T>(s: Seq<Slot<T>>)
    ensures
        0 <= occupied(s) <= s.len(),
        occupied(s) == 0 <==> holes(s, 0, s.len() as int),
    decreases s.len(),
{
    if s.len() > 0 {
        let tail = s.skip(1);
        count_bounds(tail);
        assert forall|i: int| 0 <= i < tail.len() && holes(s, 0, s.len() as int)
            implies tail[i].is_none() by { assert(s[i + 1].is_none()); }
        if occupied(s) == 0 {
            assert forall|i: int| 0 <= i < s.len() implies s[i].is_none() by {
                if i > 0 { assert(tail[i - 1].is_none()); }
            }
        }
    }
}

proof fn count_update<T>(s: Seq<Slot<T>>, i: int, item: Slot<T>)
    requires 0 <= i < s.len(),
    ensures
        occupied(s.update(i, item)) == occupied(s)
            + (if item.is_some() { 1int } else { 0int })
            - (if s[i].is_some() { 1int } else { 0int }),
    decreases s.len(),
{
    let tail = s.skip(1);
    if i == 0 {
        assert(s.update(i, item).skip(1) =~= tail);
    } else {
        count_update(tail, i - 1, item);
        assert(s.update(i, item).skip(1) =~= tail.update(i - 1, item));
    }
}

// Moving an empty prefix to the end does not change the live count.
proof fn count_shift<T>(s: Seq<Slot<T>>, t: Seq<Slot<T>>, n: int)
    requires
        0 <= n <= s.len(), s.len() - n <= t.len(),
        holes(s, 0, n), holes(t, s.len() - n, t.len() as int),
        forall|i: int| 0 <= i < s.len() - n ==> t[i] == s[i + n],
    ensures occupied(s) == occupied(t),
    decreases s.len(),
{
    if s.len() == 0 {
        count_bounds(t);
    } else if n > 0 {
        assert forall|i: int| 0 <= i < n - 1 implies s.skip(1)[i].is_none() by {
            assert(s[i + 1].is_none());
        }
        count_shift(s.skip(1), t, n - 1);
    } else {
        assert forall|i: int| s.len() - 1 <= i < t.len() - 1 implies t.skip(1)[i].is_none() by {
            assert(t[i + 1].is_none());
        }
        count_shift(s.skip(1), t.skip(1), 0);
    }
}

spec fn slot(seq: int) -> int {
    seq % (WINDOW as int)
}

#[inline]
fn index(base: u64, d: u64) -> (i: usize)
    ensures i == slot(base + d), i < WINDOW,
    no_unwind
{
    // WINDOW divides 2^64, so wrapping does not change the physical slot.
    (base.wrapping_add(d) % WINDOW) as usize
}

impl<T> Ring<T> {
    spec fn window(&self, base: u64) -> Seq<Slot<T>> {
        Seq::new(WINDOW as nat, |d: int| self.slots@[slot(base + d)])
    }

    spec fn valid(&self, base: u64) -> bool {
        &&& self.slots.len() == WINDOW
        &&& self.len == occupied(self.window(base))
    }

    /// Exchange an empty slot and a pending item in either direction. The
    /// caller sees the slot and occupancy change together, even on unwind.
    #[inline]
    fn exchange(&mut self, base: u64, d: u64, mut item: Slot<T>) -> (prior: Slot<T>)
        requires
            old(self).valid(base), d < WINDOW,
            old(self).window(base)[d as int].is_some() != item.is_some(),
        ensures
            final(self).valid(base),
            final(self).window(base) == old(self).window(base).update(d as int, item),
            prior == old(self).window(base)[d as int],
            final(self).len == if item.is_some() { old(self).len + 1 } else { old(self).len - 1 },
        no_unwind
    {
        let ghost before = self.window(base);
        let i = index(base, d);
        let ghost value = item;
        core::mem::swap(&mut self.slots[i], &mut item);
        proof {
            assert(self.window(base) =~= before.update(d as int, value)) by {
                assert forall|j: int| 0 <= j < WINDOW && j != d
                    implies #[trigger] slot(base + j) != i by { }
            }
            count_update(before, d as int, value);
            count_bounds(self.window(base));
        }
        if item.is_none() {
            self.len += 1;
        } else {
            self.len -= 1;
        }
        item
    }

    proof fn rotate(&self, from: u64, to: u64, n: int)
        requires
            self.valid(from), 0 <= n <= WINDOW,
            slot(to as int) == slot(from + n),
            holes(self.window(from), 0, n),
        ensures
            self.valid(to),
            self.window(to) == shifted(self.window(from), n),
    {
        let s = self.window(from);
        let t = self.window(to);
        assert forall|i: int| 0 <= i < WINDOW implies #[trigger] t[i] == shifted(s, n)[i] by {
            if i + n < WINDOW {
                assert(slot(to + i) == slot(from + (i + n)));
            } else {
                assert(s[i + n - WINDOW].is_none());
                assert(slot(to + i) == slot(from + (i + n - WINDOW)));
            }
        }
        assert(t =~= shifted(s, n));
        count_shift(s, t, n);
    }
}

impl<T> ReorderBuf<T> {
    /// Offset d denotes the serial base + d, modulo 2^64, not a physical index.
    pub closed spec fn window(&self) -> Seq<Slot<T>> { self.ring.window(self.next) }
    pub closed spec fn base(&self) -> u64 { self.next }
    pub closed spec fn age(&self) -> u8 { self.ticks }

    #[verifier::type_invariant]
    spec fn valid(&self) -> bool {
        &&& self.ring.valid(self.next)
        &&& self.window()[0].is_none()
        &&& self.ticks < 3
        &&& self.ring.len == 0 ==> self.ticks == 0
    }

    pub fn new() -> (b: Self)
        ensures
            b.base() == 0, b.age() == 0,
            b.window().len() == WINDOW, holes(b.window(), 0, WINDOW as int),
            occupied(b.window()) == 0,
    {
        let mut slots: Vec<Slot<T>> = Vec::with_capacity(WINDOW as usize);
        while slots.len() < WINDOW as usize
            invariant slots.len() <= WINDOW, holes(slots@, 0, slots.len() as int),
            decreases WINDOW - slots.len(),
        {
            slots.push(None);
        }
        let ring = Ring { slots, len: 0 };
        proof {
            assert(ring.window(0) =~= ring.slots@);
            count_bounds(ring.window(0));
        }
        ReorderBuf { ring, next: 0, ticks: 0 }
    }

    /// Count both frames and recorded skips.
    #[inline]
    pub fn buffered(&self) -> (n: usize)
        ensures n == occupied(self.window()), n < WINDOW,
    {
        proof {
            use_type_invariant(self);
            count_bounds(self.window().skip(1));
        }
        self.ring.len
    }

    #[inline]
    pub fn next_seq(&self) -> (seq: u64)
        ensures seq == self.base(),
    {
        self.next
    }

    pub open spec fn advanced(&self, after: &Self, out: Seq<T>, result: Seq<T>) -> bool {
        let n = after.base().wrapping_sub(self.base()) as int;
        &&& n <= WINDOW
        &&& after.age() == 0
        &&& after.window() == shifted(self.window(), n)
        &&& n == WINDOW || self.window()[n].is_none()
        &&& result == deliver(self.window(), n, out)
    }

    /// Skip one initial gap and consume the entire following contiguous run.
    pub open spec fn expired(&self, after: &Self, out: Seq<T>, result: Seq<T>) -> bool {
        let n = after.base().wrapping_sub(self.base()) as int;
        &&& self.advanced(after, out, result)
        &&& exists|first: int| 1 <= first < n && holes(self.window(), 0, first)
            && present(self.window(), first, n)
    }

    pub open spec fn flushed(&self, after: &Self, out: Seq<T>, result: Seq<T>) -> bool {
        let n = after.base().wrapping_sub(self.base()) as int;
        &&& self.advanced(after, out, result)
        &&& n == 0 || self.window()[n - 1].is_some()
        &&& holes(self.window(), n, WINDOW as int)
        &&& occupied(after.window()) == 0
        &&& result == deliver(self.window(), WINDOW as int, out)
    }

    pub open spec fn observed(
        &self, seq: u64, item: Option<T>, after: &Self, out: Seq<T>, result: Seq<T>,
    ) -> bool {
        let d = seq.wrapping_sub(self.base()) as int;
        let append = |xs: Seq<T>| match item { Some(t) => xs.push(t), None => xs };
        if d >= HALF_RANGE {
            after == self && result == out
        } else if d >= WINDOW {
            &&& after.base() == seq.wrapping_add(1)
            &&& after.age() == 0 && occupied(after.window()) == 0
            &&& after.window().len() == WINDOW && holes(after.window(), 0, WINDOW as int)
            &&& result == append(deliver(self.window(), WINDOW as int, out))
        } else if d == 0 {
            let n = after.base().wrapping_sub(self.base()) as int;
            &&& self.advanced(after, append(out), result)
            &&& 1 <= n && present(self.window(), 1, n)
        } else if self.window()[d].is_some() {
            after == self && result == out
        } else {
            &&& after.base() == self.base() && after.age() == self.age()
            &&& after.window() == self.window().update(d, Some(item))
            &&& result == out
        }
    }

    #[inline]
    pub fn push(&mut self, seq: u64, frame: T, out: &mut Vec<T>)
        ensures old(self).observed(seq, Some(frame), final(self), old(out)@, final(out)@),
    {
        self.observe(seq, Some(frame), out);
    }

    #[inline]
    pub fn skip(&mut self, seq: u64, out: &mut Vec<T>)
        ensures old(self).observed(seq, None, final(self), old(out)@, final(out)@),
    {
        self.observe(seq, None, out);
    }

    fn observe(&mut self, seq: u64, item: Option<T>, out: &mut Vec<T>)
        ensures old(self).observed(seq, item, final(self), old(out)@, final(out)@),
    {
        proof { use_type_invariant(&*self); }
        let d = seq.wrapping_sub(self.next_seq());
        if d == 0 {
            if let Some(frame) = item { out.push(frame); }
            self.drain(Drain::Ready, out);
        } else if d < WINDOW {
            if self.ring.slots[index(self.next, d)].is_none() {
                let _ = self.ring.exchange(self.next, d, Some(item));
            }
        } else if d < HALF_RANGE {
            self.drain_all(out);
            if let Some(frame) = item { out.push(frame); }
            self.reset_empty(seq.wrapping_add(1));
        }
    }

    #[inline]
    fn reset_empty(&mut self, next: u64)
        requires occupied(old(self).window()) == 0,
        ensures
            final(self).base() == next, final(self).age() == 0,
            final(self).window().len() == WINDOW, holes(final(self).window(), 0, WINDOW as int),
            occupied(final(self).window()) == 0,
    {
        proof {
            use_type_invariant(&*self);
            count_bounds(self.window());
            self.ring.rotate(self.next, next, slot(next - self.next));
            count_bounds(self.ring.window(next));
        }
        self.next = next;
    }

    pub fn on_stale_tick(&mut self, out: &mut Vec<T>)
        ensures
            if occupied(old(self).window()) == 0 {
                *final(self) == *old(self) && final(out)@ == old(out)@
            } else if old(self).age() < 2 {
                &&& final(self).age() == old(self).age() + 1
                &&& final(self).window() == old(self).window()
                &&& final(self).base() == old(self).base()
                &&& final(out)@ == old(out)@
            } else {
                old(self).expired(final(self), old(out)@, final(out)@)
            },
    {
        proof { use_type_invariant(&*self); }
        if self.ring.len == 0 { return; }
        if self.ticks < 2 {
            self.ticks += 1;
        } else {
            self.drain(Drain::Expired, out);
        }
    }

    pub fn drain_all(&mut self, out: &mut Vec<T>)
        ensures old(self).flushed(final(self), old(out)@, final(out)@),
    {
        proof { use_type_invariant(&*self); }
        if self.ring.len != 0 {
            self.drain(Drain::Closing, out);
        } else {
            proof {
                count_bounds(self.window());
                assert(self.window() =~= shifted(self.window(), 0));
                deliver_holes(self.window(), 0, WINDOW as int, out@);
            }
        }
    }

    // Keep the cursor fixed during the scan. Cleared slots stay behind the
    // scan position; moving the cursor once at the end exposes only holes.
    fn drain(&mut self, mode: Drain, out: &mut Vec<T>)
        requires mode is Ready || occupied(old(self).window()) > 0,
        ensures
            old(self).advanced(final(self), old(out)@, final(out)@),
            mode is Ready ==> {
                let n = final(self).base().wrapping_sub(old(self).base()) as int;
                1 <= n && present(old(self).window(), 1, n)
            },
            mode is Expired ==> old(self).expired(final(self), old(out)@, final(out)@),
            mode is Closing ==> old(self).flushed(final(self), old(out)@, final(out)@),
    {
        proof { use_type_invariant(&*self); }
        let ghost s = self.window();
        self.ticks = 0;
        let mut d = 1u64;
        let mut seeking = matches!(mode, Drain::Expired);
        let ghost mut first = 1int;
        assert(deliver(s, 0, old(out)@) == out@);
        while self.ring.len > 0
            invariant
                self.valid(), self.next == old(self).next, self.ticks == 0,
                s == old(self).window(), s.len() == WINDOW, s[0].is_none(),
                1 <= first <= d <= WINDOW,
                holes(self.window(), 0, d as int),
                forall|i: int| d <= i < WINDOW ==> self.window()[i] == #[trigger] s[i],
                out@ == deliver(s, d as int, old(out)@),
                mode is Ready ==> first == 1,
                seeking ==> mode is Expired && first == d && self.ring.len > 0,
                mode is Expired && !seeking ==> first < d,
                holes(s, 0, first),
                !(mode is Closing) ==> present(s, first, d as int),
                mode is Closing && self.ring.len == 0 ==> s[d - 1].is_some(),
            ensures
                self.ring.len == 0 || (!(mode is Closing) && d < WINDOW && s[d as int].is_none()),
                !seeking,
            decreases WINDOW - d,
        {
            proof { count_bounds(self.window()); }
            if self.ring.slots[index(self.next, d)].is_none() {
                if !seeking && !matches!(mode, Drain::Closing) { break; }
                proof { if seeking { first = d + 1; } }
            } else {
                seeking = false;
                if let Some(Some(frame)) = self.ring.exchange(self.next, d, None) {
                    out.push(frame);
                }
            }
            d += 1;
        }
        let next = self.next.wrapping_add(d);
        proof {
            count_bounds(self.window());
            self.ring.rotate(self.next, next, d as int);
            assert(self.ring.window(next) =~= shifted(s, d as int));
            if mode is Expired {
                assert(exists|start: int| 1 <= start < d && holes(s, 0, start)
                    && present(s, start, d as int)) by {
                    assert(holes(s, 0, first) && present(s, first, d as int));
                }
            }
            if mode is Closing {
                assert(holes(s, d as int, WINDOW as int));
                deliver_holes(s, d as int, WINDOW as int, old(out)@);
            }
        }
        self.next = next;
    }
}

proof fn deliver_holes<T>(s: Seq<Slot<T>>, lo: int, hi: int, out: Seq<T>)
    requires 0 <= lo <= hi <= s.len(), holes(s, lo, hi),
    ensures deliver(s, lo, out) == deliver(s, hi, out),
    decreases hi - lo,
{
    if lo < hi { deliver_holes(s, lo, hi - 1, out); }
}

} // verus!
