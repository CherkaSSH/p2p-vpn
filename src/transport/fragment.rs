//! QUIC datagram fragmentation. The wire header is magic, big-endian message
//! ID, zero-based fragment index and fragment count, followed by a nonempty payload.
use super::buffer::Buffer;
use super::ipv4::be16;
#[cfg(verus_keep_ghost)]
use super::ipv4::word;
use vstd::prelude::*;

verus! {

pub const FRAG_MAGIC: u8 = 0xF1;
pub const FRAG_HDR_LEN: usize = 5;
pub const MAX_FRAGS: usize = 8;
pub const MAX_REASSEMBLED_PACKET_LEN: usize = 9216;
pub const REASSEMBLY_CAPACITY: usize = 64;
pub const REASSEMBLY_TTL_NS: u128 = 2_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FragmentError {
    DatagramTooSmall,
    Empty,
    PacketTooLarge,
    TooMany(usize),
    Fits,
}

#[derive(Clone, Copy)]
struct Header {
    id: u16,
    index: u8,
    count: u8,
}

pub open spec fn valid(d: Seq<u8>) -> bool {
    &&& FRAG_HDR_LEN < d.len() <= FRAG_HDR_LEN + MAX_REASSEMBLED_PACKET_LEN
    &&& d[0] == FRAG_MAGIC
    &&& 2 <= d[4] <= MAX_FRAGS
    &&& d[3] < d[4]
}

spec fn header(d: Seq<u8>) -> Header
    recommends valid(d),
{
    Header { id: word(d[1], d[2]) as u16, index: d[3], count: d[4] }
}

#[inline]
fn decode(d: &[u8]) -> (h: Option<Header>)
    ensures h == if valid(d@) { Some(header(d@)) } else { None },
{
    if d.len() <= FRAG_HDR_LEN || d.len() > FRAG_HDR_LEN + MAX_REASSEMBLED_PACKET_LEN
        || d[0] != FRAG_MAGIC || d[4] < 2 || d[4] > MAX_FRAGS as u8 || d[3] >= d[4]
    {
        return None;
    }
    Some(Header { id: be16(d[1], d[2]), index: d[3], count: d[4] })
}

pub open spec fn rejection(n: int, max: int) -> Option<FragmentError>
    recommends 0 <= n <= usize::MAX,
{
    if max <= FRAG_HDR_LEN {
        Some(FragmentError::DatagramTooSmall)
    } else if n == 0 {
        Some(FragmentError::Empty)
    } else if n > MAX_REASSEMBLED_PACKET_LEN {
        Some(FragmentError::PacketTooLarge)
    } else {
        let count = (n - 1) / (max - FRAG_HDR_LEN) + 1;
        if count > MAX_FRAGS { Some(FragmentError::TooMany(count as usize)) }
        else if count < 2 { Some(FragmentError::Fits) }
        else { None }
    }
}

pub open spec fn piece_count(n: int, max: int) -> int {
    if n <= max { 1 }
    else if rejection(n, max).is_some() { 0 }
    else { (n - 1) / (max - FRAG_HDR_LEN) + 1 }
}

#[inline]
pub fn fragments_needed(n: usize, max: usize) -> (r: Result<usize, FragmentError>)
    ensures
        r.err() == rejection(n as int, max as int),
        r matches Ok(count) ==> {
            &&& 2 <= count <= MAX_FRAGS
            &&& layout(n as int, max - FRAG_HDR_LEN, count as int)
            &&& count == (n - 1) / (max - FRAG_HDR_LEN) + 1
        },
{
    if max <= FRAG_HDR_LEN { return Err(FragmentError::DatagramTooSmall); }
    if n == 0 { return Err(FragmentError::Empty); }
    if n > MAX_REASSEMBLED_PACKET_LEN { return Err(FragmentError::PacketTooLarge); }
    let width = max - FRAG_HDR_LEN;
    proof { vstd::arithmetic::div_mod::lemma_div_basics_5(n as int - 1, width as int); }
    let count = (n - 1) / width + 1;
    if count > MAX_FRAGS { return Err(FragmentError::TooMany(count)); }
    if count < 2 { return Err(FragmentError::Fits); }
    proof {
        let w = width as int;
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(n - 1, w);
        vstd::arithmetic::div_mod::lemma_mod_bound(n - 1, w);
        vstd::arithmetic::mul::lemma_mul_inequality(1, count - 1, w);
        assert(layout(n as int, w, count as int)) by (nonlinear_arith)
            requires (count - 1) * w == n - 1 - (n - 1) % w,
                0 <= (n - 1) % w < w, w <= (count - 1) * w,
                n <= MAX_REASSEMBLED_PACKET_LEN, 2 <= count <= MAX_FRAGS;
    }
    Ok(count)
}

pub open spec fn layout(n: int, width: int, count: int) -> bool {
    &&& 0 < width < n <= MAX_REASSEMBLED_PACKET_LEN
    &&& 2 <= count <= MAX_FRAGS
    &&& (count - 1) * width < n <= count * width
}

/// The same cut points describe the sender's slices and the receiver's prefixes.
pub open spec fn cut(n: int, width: int, i: int) -> int {
    if i * width < n { i * width } else { n }
}

pub open spec fn chunk(pkt: Seq<u8>, width: int, i: int) -> Seq<u8> {
    pkt.subrange(cut(pkt.len() as int, width, i), cut(pkt.len() as int, width, i + 1))
}

pub open spec fn frame(
    pkt: Seq<u8>, width: int, id: u16, count: int, i: int, d: Seq<u8>,
) -> bool {
    &&& valid(d)
    &&& d.len() <= width + FRAG_HDR_LEN
    &&& word(d[1], d[2]) == id
    &&& d[3] == i
    &&& d[4] == count
    &&& d.skip(FRAG_HDR_LEN as int) == chunk(pkt, width, i)
}

pub open spec fn partition<B: Buffer>(pkt: Seq<u8>, max: int, id: u16, frames: Seq<B>) -> bool {
    let width = max - FRAG_HDR_LEN;
    &&& layout(pkt.len() as int, width, frames.len() as int)
    &&& forall|i: int| 0 <= i < frames.len() ==>
        frame(pkt, width, id, frames.len() as int, i, #[trigger] frames[i].data())
}

proof fn cut_step(n: int, width: int, count: int, i: int)
    requires layout(n, width, count), 0 <= i < count,
    ensures
        0 <= cut(n, width, i) < cut(n, width, i + 1) <= n,
        cut(n, width, i + 1) == if cut(n, width, i) + width < n {
            cut(n, width, i) + width
        } else { n },
{
    vstd::arithmetic::mul::lemma_mul_inequality(0, i, width);
    vstd::arithmetic::mul::lemma_mul_inequality(i, count - 1, width);
    assert((i + 1) * width == i * width + width) by (nonlinear_arith);
}

spec fn offset(n: int, width: int, i: int) -> int {
    cut(n, width, i) + FRAG_HDR_LEN * i
}

#[inline]
fn append(dst: &mut Vec<u8>, src: &[u8])
    requires old(dst)@.len() + src.len() <= isize::MAX,
    ensures final(dst)@ == old(dst)@ + src@,
{
    dst.extend_from_slice(src);
    assert(dst@ =~= old(dst)@ + src@);
}

fn encode<B: Buffer>(pkt: &[u8], width: usize, id: u16, count: usize) -> (slab: B)
    requires layout(pkt.len() as int, width as int, count as int),
    ensures
        slab.data().len() == pkt.len() + count * FRAG_HDR_LEN,
        forall|j: int| 0 <= j < count ==> frame(pkt@, width as int, id, count as int, j,
            #[trigger] slab.data().subrange(offset(pkt.len() as int, width as int, j),
                offset(pkt.len() as int, width as int, j + 1))),
{
    let mut buf = Vec::with_capacity(pkt.len() + count * FRAG_HDR_LEN);
    let hi = (id / 256) as u8;
    let lo = (id % 256) as u8;
    let mut i = 0usize;
    let mut start = 0usize;
    let ghost n = pkt.len() as int;
    let ghost w = width as int;
    while i < count
        invariant
            n == pkt.len(), w == width,
            word(hi, lo) == id,
            layout(n, w, count as int),
            i <= count,
            start == cut(n, w, i as int),
            buf@.len() == offset(n, w, i as int),
            forall|j: int| 0 <= j < i ==> frame(pkt@, w, id, count as int, j,
                #[trigger] buf@.subrange(offset(n, w, j), offset(n, w, j + 1))),
        decreases count - i,
    {
        proof { cut_step(n, w, count as int, i as int); }
        let end = if start + width < pkt.len() { start + width } else { pkt.len() };
        let head = [FRAG_MAGIC, hi, lo, i as u8, count as u8];
        let ghost prior = buf@;
        append(&mut buf, &head);
        append(&mut buf, &pkt[start..end]);
        assert forall|j: int| 0 <= j <= i implies frame(pkt@, w, id, count as int, j,
            #[trigger] buf@.subrange(offset(n, w, j), offset(n, w, j + 1))) by {
            let d = buf@.subrange(offset(n, w, j), offset(n, w, j + 1));
            if j < i {
                let prev = prior.subrange(offset(n, w, j), offset(n, w, j + 1));
                assert(frame(pkt@, w, id, count as int, j, prev));
                cut_step(n, w, count as int, j);
                vstd::arithmetic::mul::lemma_mul_inequality(j + 1, i as int, w);
                assert(d =~= prev);
            } else {
                assert(d =~= head@ + chunk(pkt@, w, j));
                assert(d.skip(FRAG_HDR_LEN as int) =~= chunk(pkt@, w, j));
            }
        }
        start = end;
        i += 1;
    }
    B::from_vec(buf)
}

/// Append all fragments as shared slices of a single allocation. Errors leave `out` untouched.
pub fn fragment_packet<B: Buffer>(
    pkt: &[u8], max_datagram_size: usize, msg_id: u16, out: &mut Vec<B>,
) -> (r: Result<(), FragmentError>)
    ensures
        r.err() == rejection(pkt.len() as int, max_datagram_size as int),
        r.is_err() ==> final(out)@ == old(out)@,
        r.is_ok() ==> {
            &&& old(out)@.len() <= final(out)@.len()
            &&& final(out)@.len() == old(out)@.len()
                + ((pkt.len() - 1) / (max_datagram_size - FRAG_HDR_LEN) + 1)
            &&& final(out)@.take(old(out)@.len() as int) == old(out)@
            &&& partition(pkt@, max_datagram_size as int, msg_id,
                    final(out)@.skip(old(out)@.len() as int))
        },
{
    let count = fragments_needed(pkt.len(), max_datagram_size)?;
    let width = max_datagram_size - FRAG_HDR_LEN;
    let ghost n = pkt.len() as int;
    let ghost w = width as int;
    let slab = encode::<B>(pkt, width, msg_id, count);
    let size = slab.bytes().len();
    out.reserve(count);
    let ghost base = old(out)@.len() as int;
    let mut i = 0usize;
    let mut start = 0usize;
    while i < count
        invariant
            n == pkt.len(), w == max_datagram_size - FRAG_HDR_LEN,
            base == old(out)@.len(),
            layout(n, w, count as int),
            size == slab.data().len() == n + count * FRAG_HDR_LEN,
            forall|j: int| 0 <= j < count ==> frame(pkt@, w, msg_id, count as int, j,
                #[trigger] slab.data().subrange(offset(n, w, j), offset(n, w, j + 1))),
            i <= count,
            start == offset(n, w, i as int),
            out@.len() == base + i,
            out@.take(base) == old(out)@,
            forall|j: int| 0 <= j < i ==>
                frame(pkt@, w, msg_id, count as int, j, #[trigger] out@[base + j].data()),
        decreases count - i,
    {
        proof { cut_step(n, w, count as int, i as int); }
        let next = start + max_datagram_size;
        let end = if next < size { next } else { size };
        proof {
            if i + 1 < count { cut_step(n, w, count as int, i + 1); }
            assert(end == offset(n, w, i + 1));
            assert(frame(pkt@, w, msg_id, count as int, i as int,
                slab.data().subrange(offset(n, w, i as int), offset(n, w, i + 1))));
        }
        out.push(slab.shared(start, end));
        assert(out@.take(base) =~= old(out)@);
        start = end;
        i += 1;
    }
    let ghost frames = out@.skip(base);
    assert forall|j: int| 0 <= j < frames.len() implies
        frame(pkt@, w, msg_id, count as int, j, #[trigger] frames[j].data()) by {
        assert(frames[j] == out@[base + j]);
    }
    Ok(())
}

/// Payload slots in wire order. An empty sequence denotes a missing fragment:
/// zero-byte payloads cannot pass the wire decoder.
#[cfg(verus_keep_ghost)]
pub ghost struct Pending {
    pub created: u128,
    pub parts: Seq<Seq<u8>>,
}

pub open spec fn complete(parts: Seq<Seq<u8>>) -> bool {
    forall|i: int| 0 <= i < parts.len() ==> #[trigger] parts[i].len() > 0
}

pub open spec fn joined(parts: Seq<Seq<u8>>, end: nat) -> Seq<u8>
    recommends end <= parts.len(),
    decreases end,
{
    if end == 0 { Seq::empty() } else { joined(parts, (end - 1) as nat) + parts[end - 1] }
}

proof fn prefix_bound(parts: Seq<Seq<u8>>, i: nat, end: nat)
    requires i <= end <= parts.len(),
    ensures joined(parts, i).len() <= joined(parts, end).len(),
    decreases end - i,
{
    if i < end { prefix_bound(parts, i, (end - 1) as nat); }
}

proof fn added_len(parts: Seq<Seq<u8>>, i: int, payload: Seq<u8>, end: nat)
    requires 0 <= i < parts.len(), parts[i].len() == 0, end <= parts.len(),
    ensures joined(parts.update(i, payload), end).len() ==
        joined(parts, end).len() + if i < end { payload.len() } else { 0nat },
    decreases end,
{
    if end > 0 { added_len(parts, i, payload, (end - 1) as nat); }
}

pub open spec fn expired(created: u128, now: u128) -> bool {
    now > created + REASSEMBLY_TTL_NS
}

#[inline]
fn past_ttl(created: u128, now: u128) -> (stale: bool)
    ensures stale == expired(created, now),
{
    now > created && now - created > REASSEMBLY_TTL_NS
}

pub open spec fn initial(now: u128, count: u8, index: u8, body: Seq<u8>) -> Pending {
    Pending {
        created: now,
        parts: Seq::new(count as nat, |i: int| if i == index { body } else { Seq::empty() }),
    }
}

/// A duplicate never overwrites a payload or refreshes the deadline. Exceeding
/// the aggregate limit discards the whole partial packet, not just the new part.
pub open spec fn store(p: Pending, i: int, body: Seq<u8>) -> (Option<Pending>, Option<Seq<u8>>)
    recommends 0 <= i < p.parts.len(),
{
    let next = p.parts.update(i, body);
    let bytes = joined(next, next.len());
    if p.parts[i].len() > 0 { (Some(p), None) }
    else if bytes.len() > MAX_REASSEMBLED_PACKET_LEN { (None, None) }
    else if complete(next) { (None, Some(bytes)) }
    else { (Some(Pending { created: p.created, parts: next }), None) }
}

pub open spec fn delivery(before: Option<Pending>, d: Seq<u8>, now: u128)
    -> (Option<Pending>, Option<Seq<u8>>)
    recommends valid(d),
{
    let payload = d.skip(FRAG_HDR_LEN as int);
    match before {
        Some(p) if p.parts.len() == d[4] && !expired(p.created, now) =>
            store(p, d[3] as int, payload),
        _ => (Some(initial(now, d[4], d[3], payload)), None),
    }
}

struct Entry<B: Buffer> {
    created: u128,
    total: usize,
    id: u16,
    count: u8,
    parts: [Option<B>; MAX_FRAGS],
}

enum Action<B: Buffer> {
    Keep,
    Discard,
    Packet(B),
}

spec fn payload<B: Buffer>(part: Option<B>) -> Seq<u8> {
    match part { Some(b) => b.data(), None => Seq::empty() }
}

impl<B: Buffer> Entry<B> {
    spec fn pending(&self) -> Pending {
        Pending {
            created: self.created,
            parts: Seq::new(self.count as nat, |i: int| payload(self.parts@[i])),
        }
    }

    spec fn consistent(&self) -> bool {
        let p = self.pending().parts;
        &&& 2 <= self.count <= MAX_FRAGS
        &&& self.total == joined(p, p.len()).len() <= MAX_REASSEMBLED_PACKET_LEN
        &&& forall|j: int| 0 <= j < self.count ==>
            #[trigger] self.parts@[j].is_some() == (p[j].len() > 0)
    }

    spec fn wf(&self) -> bool {
        self.consistent() && !complete(self.pending().parts)
    }

    fn first(h: Header, d: &B, now: u128) -> (entry: Self)
        requires valid(d.data()), h == header(d.data()),
        ensures
            entry.id == h.id, entry.wf(),
            entry.pending() == initial(now, h.count, h.index, d.data().skip(FRAG_HDR_LEN as int)),
    {
        let len = d.bytes().len();
        let mut parts = [None, None, None, None, None, None, None, None];
        parts[h.index as usize] = Some(d.shared(FRAG_HDR_LEN, len));
        let entry = Entry { created: now, total: len - FRAG_HDR_LEN, id: h.id, count: h.count, parts };
        proof {
            let body = d.data().skip(FRAG_HDR_LEN as int);
            let empty = Seq::new(h.count as nat, |_: int| Seq::<u8>::empty());
            let p = entry.pending().parts;
            assert(p =~= initial(now, h.count, h.index, body).parts);
            assert(p =~= empty.update(h.index as int, body));
            empty_len(empty, h.count as nat);
            added_len(empty, h.index as int, body, h.count as nat);
            let missing = if h.index == 0 { 1int } else { 0int };
            assert(p[missing].len() == 0);
        }
        entry
    }

    fn full(&self) -> (yes: bool)
        requires self.consistent(),
        ensures yes == complete(self.pending().parts),
    {
        let mut i = 0usize;
        while i < self.count as usize
            invariant
                self.consistent(),
                i <= self.count,
                forall|j: int| 0 <= j < i ==> #[trigger] self.pending().parts[j].len() > 0,
            decreases self.count - i,
        {
            if self.parts[i].is_none() {
                assert(self.pending().parts[i as int].len() == 0);
                return false;
            }
            i += 1;
        }
        true
    }

    fn assemble(&self) -> (packet: B)
        requires self.consistent(), complete(self.pending().parts),
        ensures
            packet.data() == joined(self.pending().parts, self.count as nat),
            packet.data().len() == self.total,
    {
        let mut out = Vec::with_capacity(self.total);
        let mut i = 0usize;
        while i < self.count as usize
            invariant
                self.consistent(), complete(self.pending().parts),
                i <= self.count,
                out@ == joined(self.pending().parts, i as nat),
            decreases self.count - i,
        {
            proof {
                assert(self.pending().parts[i as int].len() > 0);
                prefix_bound(self.pending().parts, (i + 1) as nat, self.count as nat);
            }
            let part = self.parts[i].as_ref().unwrap();
            append(&mut out, part.bytes());
            i += 1;
        }
        B::from_vec(out)
    }

    fn accept(&mut self, h: Header, d: &B) -> (a: Action<B>)
        requires
            old(self).wf(), valid(d.data()), h == header(d.data()),
            old(self).id == h.id, old(self).count == h.count,
        ensures final(self).id == h.id, ({
            let step = store(old(self).pending(), h.index as int, d.data().skip(FRAG_HDR_LEN as int));
            match a {
                Action::Keep => final(self).wf()
                    && step == (Some(final(self).pending()), None),
                Action::Discard => step == (None, None),
                Action::Packet(b) => step == (None, Some(b.data())),
            }
        }),
    {
        let i = h.index as usize;
        if self.parts[i].is_some() { return Action::Keep; }
        let len = d.bytes().len();
        let total = self.total + (len - FRAG_HDR_LEN);
        let ghost prior = self.pending().parts;
        let ghost body = d.data().skip(FRAG_HDR_LEN as int);
        proof { added_len(prior, i as int, body, prior.len()); }
        if total > MAX_REASSEMBLED_PACKET_LEN { return Action::Discard; }
        self.parts[i] = Some(d.shared(FRAG_HDR_LEN, len));
        self.total = total;
        assert(self.pending().parts =~= prior.update(i as int, body));
        if self.full() { Action::Packet(self.assemble()) } else { Action::Keep }
    }
}

proof fn empty_len(empty: Seq<Seq<u8>>, n: nat)
    requires n <= empty.len(), forall|i: int| 0 <= i < n ==> #[trigger] empty[i].len() == 0,
    ensures joined(empty, n).len() == 0,
    decreases n,
{
    if n > 0 { empty_len(empty, (n - 1) as nat); }
}

/// Per-connection table. The usual one-packet case is one ID comparison.
/// The vector is bounded and preallocated. `index` exists only in proofs.
pub struct ReassemblyTable<B: Buffer> {
    entries: Vec<Entry<B>>,
    #[cfg_attr(not(verus_keep_ghost), allow(dead_code))] // Read only by the proofs.
    index: Ghost<Map<u16, int>>,
}

pub open spec fn returned<B: Buffer>(packet: Option<B>) -> Option<Seq<u8>> {
    match packet { Some(b) => Some(b.data()), None => None }
}

impl<B: Buffer> ReassemblyTable<B> {
    pub closed spec fn size(&self) -> nat {
        self.entries@.len()
    }

    pub closed spec fn pending(&self, id: u16) -> Option<Pending> {
        if self.index@.contains_key(id) {
            Some(self.entries@[self.index@[id]].pending())
        } else { None }
    }

    spec fn indexed(&self) -> bool {
        &&& self.size() <= REASSEMBLY_CAPACITY
        &&& forall|i: int| 0 <= i < self.size() ==> {
            let id = #[trigger] self.entries@[i].id;
            &&& self.index@.contains_key(id)
            &&& self.index@[id] == i
        }
        &&& forall|id: u16| #[trigger] self.index@.contains_key(id) ==> {
            &&& 0 <= self.index@[id] < self.size()
            &&& self.entries@[self.index@[id]].id == id
        }
    }

    pub closed spec fn wf(&self) -> bool {
        &&& self.indexed()
        &&& forall|i: int| 0 <= i < self.size() ==> #[trigger] self.entries@[i].wf()
    }

    pub open spec fn stale(&self, id: u16, now: u128) -> bool {
        self.pending(id) matches Some(p) && expired(p.created, now)
    }

    pub open spec fn oldest(&self, id: u16) -> bool {
        self.pending(id) matches Some(v) && forall|k: u16|
            #[trigger] self.pending(k) matches Some(p) ==> v.created <= p.created
    }

    /// Only a new ID at capacity triggers collection. Remove every expired
    /// entry, or exactly one oldest live entry when there are no expired IDs.
    pub open spec fn evicted(&self, after: &Self, now: u128, except: Option<u16>) -> bool {
        if exists|id: u16| #[trigger] self.stale(id, now) {
            forall|id: u16| except != Some(id) ==> #[trigger] after.pending(id) ==
                if self.stale(id, now) { None } else { self.pending(id) }
        } else {
            exists|victim: u16| {
                &&& #[trigger] self.oldest(victim)
                &&& after.pending(victim).is_none()
                &&& forall|id: u16| except != Some(id) && id != victim ==>
                    #[trigger] after.pending(id) == self.pending(id)
            }
        }
    }

    pub open spec fn transition(&self, after: &Self, d: Seq<u8>, now: u128, r: Option<B>) -> bool {
        if !valid(d) {
            *after == *self && r.is_none()
        } else {
            let id = word(d[1], d[2]) as u16;
            &&& delivery(self.pending(id), d, now) == (after.pending(id), returned(r))
            &&& if self.size() == REASSEMBLY_CAPACITY && self.pending(id).is_none() {
                self.evicted(after, now, Some(id))
            } else {
                forall|k: u16| k != id ==> #[trigger] after.pending(k) == self.pending(k)
            }
        }
    }

    pub fn new() -> (t: Self)
        ensures t.wf(), t.size() == 0, forall|id: u16| #[trigger] t.pending(id).is_none(),
    {
        Self { entries: Vec::with_capacity(REASSEMBLY_CAPACITY), index: Ghost(Map::empty()) }
    }

    pub fn len(&self) -> (n: usize)
        ensures n == self.size(), self.wf() ==> n <= REASSEMBLY_CAPACITY,
    {
        self.entries.len()
    }

    pub fn is_empty(&self) -> (empty: bool)
        ensures empty == (self.size() == 0),
    {
        self.entries.is_empty()
    }

    fn find(&self, id: u16) -> (result: Option<usize>)
        requires self.wf(),
        ensures
            result.is_some() == self.index@.contains_key(id),
            result matches Some(i) ==> i == self.index@[id] && i < self.size()
                && self.entries@[i as int].id == id && self.entries@[i as int].wf(),
    {
        let mut i = 0usize;
        while i < self.entries.len()
            invariant
                self.wf(), i <= self.size(),
                forall|j: int| 0 <= j < i ==> #[trigger] self.entries@[j].id != id,
            decreases self.size() - i,
        {
            if self.entries[i].id == id { return Some(i); }
            i += 1;
        }
        None
    }

    fn remove_at(&mut self, i: usize)
        requires
            old(self).indexed(), i < old(self).size(),
            forall|j: int| 0 <= j < old(self).size() && j != i ==>
                #[trigger] old(self).entries@[j].wf(),
        ensures
            final(self).wf(), final(self).size() + 1 == old(self).size(),
            final(self).pending(old(self).entries@[i as int].id).is_none(),
            forall|id: u16| id != old(self).entries@[i as int].id ==>
                #[trigger] final(self).pending(id) == old(self).pending(id),
            forall|j: int| 0 <= j < i ==>
                #[trigger] final(self).entries@[j] == old(self).entries@[j],
    {
        let ghost id = self.entries@[i as int].id;
        self.entries.swap_remove(i);
        proof {
            let reduced = self.index@.remove(id);
            if i < self.size() {
                self.index = Ghost(reduced.insert(self.entries@[i as int].id, i as int));
            } else {
                self.index = Ghost(reduced);
            }
            assert forall|k: u16| k != id implies
                #[trigger] self.pending(k) == old(self).pending(k) by {
                if old(self).index@.contains_key(k) {
                    let j = old(self).index@[k];
                    assert(old(self).entries@[j].id == k);
                    assert(self.entries@[self.index@[k]] == old(self).entries@[j]);
                }
            }
        }
    }

    fn make_room(&mut self, now: u128)
        requires old(self).wf(), old(self).size() == REASSEMBLY_CAPACITY,
        ensures
            final(self).wf(), final(self).size() < REASSEMBLY_CAPACITY,
            old(self).evicted(final(self), now, None),
            forall|id: u16| old(self).pending(id).is_none() ==>
                #[trigger] final(self).pending(id).is_none(),
    {
        let mut i = 0usize;
        let mut oldest = 0usize;
        while i < self.entries.len()
            invariant
                old(self).wf(), old(self).size() == REASSEMBLY_CAPACITY,
                self.wf(), i <= self.size(),
                i > 0 ==> oldest < i,
                forall|j: int| 0 <= j < i ==> {
                    &&& !expired(#[trigger] self.entries@[j].created, now)
                    &&& self.entries@[oldest as int].created <= self.entries@[j].created
                },
                self.size() == REASSEMBLY_CAPACITY ==> *self == *old(self),
                self.size() < REASSEMBLY_CAPACITY ==>
                    exists|id: u16| #[trigger] old(self).stale(id, now),
                forall|id: u16| #[trigger] self.pending(id) == old(self).pending(id)
                    || self.pending(id).is_none() && old(self).stale(id, now),
            decreases self.size() - i,
        {
            if past_ttl(self.entries[i].created, now) {
                let ghost id = self.entries@[i as int].id;
                assert(self.pending(id) == Some(self.entries@[i as int].pending()));
                assert(old(self).stale(id, now));
                self.remove_at(i);
            } else {
                if i == 0 || self.entries[i].created < self.entries[oldest].created {
                    oldest = i;
                }
                i += 1;
            }
        }
        assert forall|id: u16| !#[trigger] self.stale(id, now) by {
            if self.index@.contains_key(id) {
                assert(!expired(self.entries@[self.index@[id]].created, now));
            }
        }
        if self.entries.len() == REASSEMBLY_CAPACITY {
            let ghost victim = self.entries@[oldest as int].id;
            assert(old(self).oldest(victim));
            self.remove_at(oldest);
        }
    }

    /// Accept a fragment. A count change or an expired ID starts a fresh packet.
    /// Payload slices are shared until the final copy into the contiguous packet.
    pub fn insert(&mut self, datagram: &B, now_ns: u128) -> (result: Option<B>)
        requires old(self).wf(),
        ensures
            final(self).wf(), final(self).size() <= REASSEMBLY_CAPACITY,
            old(self).transition(final(self), datagram.data(), now_ns, result),
    {
        let h = match decode(datagram.bytes()) {
            Some(h) => h,
            None => return None,
        };
        if let Some(i) = self.find(h.id) {
            let entry = &mut self.entries[i];
            if entry.count != h.count || past_ttl(entry.created, now_ns) {
                *entry = Entry::first(h, datagram, now_ns);
                return None;
            }
            let action = entry.accept(h, datagram);
            match action {
                Action::Keep => None,
                Action::Discard => {
                    self.remove_at(i);
                    None
                }
                Action::Packet(b) => {
                    self.remove_at(i);
                    Some(b)
                }
            }
        } else {
            if self.entries.len() == REASSEMBLY_CAPACITY { self.make_room(now_ns); }
            assert(self.pending(h.id).is_none());
            let ghost prior = *self;
            self.entries.push(Entry::first(h, datagram, now_ns));
            proof {
                self.index = Ghost(self.index@.insert(h.id, prior.size() as int));
                assert forall|k: u16| k != h.id implies
                    #[trigger] self.pending(k) == prior.pending(k) by {};
                if old(self).size() == REASSEMBLY_CAPACITY
                    && !(exists|id: u16| #[trigger] old(self).stale(id, now_ns)) {
                    let v = choose|v: u16| #[trigger] old(self).oldest(v)
                        && prior.pending(v).is_none() && (forall|k: u16| k != v ==>
                            #[trigger] prior.pending(k) == old(self).pending(k));
                    assert(old(self).oldest(v));
                    assert(v != h.id);
                    assert(self.pending(v).is_none());
                }
            }
            None
        }
    }
}

// Round trip: connect the sender's partition to a trace of calls to insert.
// Duplicates are allowed. The trace stops on the first arrival that closes
// the last gap, before any subsequent reuse of the same ID.

pub open spec fn seen(order: Seq<int>, end: nat, i: int) -> bool {
    exists|k: int| 0 <= k < end && #[trigger] order[k] == i
}

pub open spec fn arrivals(order: Seq<int>, times: Seq<u128>, count: int) -> bool {
    &&& order.len() > 0
    &&& times.len() == order.len()
    &&& forall|k: int| 0 <= k < order.len() ==> {
        &&& 0 <= #[trigger] order[k] < count
        &&& !expired(times[0], times[k])
    }
    &&& forall|i: int| 0 <= i < count ==> #[trigger] seen(order, order.len(), i)
    &&& !seen(order, (order.len() - 1) as nat, order.last())
}

spec fn collected(pkt: Seq<u8>, width: int, count: nat, order: Seq<int>, end: nat)
    -> Seq<Seq<u8>>
{
    Seq::new(count, |i: int|
        if seen(order, end, i) { chunk(pkt, width, i) } else { Seq::empty() })
}

/// A subset of the transmitted chunks can never overflow the receiver's limit.
/// A complete subset of the first `end` slots spells exactly the packet prefix.
proof fn prefix_bytes(pkt: Seq<u8>, width: int, parts: Seq<Seq<u8>>, end: nat)
    requires
        layout(pkt.len() as int, width, parts.len() as int),
        end <= parts.len(),
        forall|j: int| 0 <= j < parts.len() ==>
            #[trigger] parts[j].len() == 0 || parts[j] == chunk(pkt, width, j),
    ensures
        joined(parts, end).len() <= cut(pkt.len() as int, width, end as int),
        complete(parts) ==> joined(parts, end) == pkt.take(cut(pkt.len() as int, width, end as int)),
    decreases end,
{
    let n = pkt.len() as int;
    if end == 0 {
        assert(cut(n, width, end as int) == 0);
        assert(pkt.take(0) =~= Seq::<u8>::empty());
        assert(joined(parts, end) == pkt.take(0));
    } else {
        let i = end - 1;
        prefix_bytes(pkt, width, parts, i as nat);
        cut_step(n, width, parts.len() as int, i);
        if complete(parts) {
            assert(parts[i].len() > 0);
            assert(parts[i] == chunk(pkt, width, i));
            assert(joined(parts, i as nat) == pkt.take(cut(n, width, i)));
            assert(joined(parts, end) == joined(parts, i as nat) + parts[i]);
            assert(pkt.take(cut(n, width, i)) + chunk(pkt, width, i)
                =~= pkt.take(cut(n, width, i + 1)));
            assert(joined(parts, end) == pkt.take(cut(n, width, end as int)));
        }
    }
}

proof fn arrival_step(
    pkt: Seq<u8>, width: int, id: u16, count: nat, order: Seq<int>, times: Seq<u128>,
    k: nat, d: Seq<u8>,
)
    requires
        layout(pkt.len() as int, width, count as int), arrivals(order, times, count as int),
        k < order.len(), frame(pkt, width, id, count as int, order[k as int], d),
    ensures
        delivery(if k == 0 { None } else {
            Some(Pending { created: times[0], parts: collected(pkt, width, count, order, k) })
        }, d, times[k as int]) == if k + 1 == order.len() {
            (None, Some(pkt))
        } else {
            (Some(Pending { created: times[0], parts: collected(pkt, width, count, order, k + 1) }), None)
        },
{
    let i = order[k as int];
    let body = d.skip(FRAG_HDR_LEN as int);
    let prior = collected(pkt, width, count, order, k);
    let next = collected(pkt, width, count, order, k + 1);
    assert forall|j: int| 0 <= j < count implies
        #[trigger] seen(order, k + 1, j) == (seen(order, k, j) || i == j) by {
        if seen(order, k + 1, j) {
            let at = choose|at: int| 0 <= at < k + 1 && #[trigger] order[at] == j;
            if at < k { assert(seen(order, k, j)); }
        } else if seen(order, k, j) {
            let at = choose|at: int| 0 <= at < k && #[trigger] order[at] == j;
            assert(order[at] == j);
        }
    }
    assert(next =~= prior.update(i, body));
    if k + 1 == order.len() {
        assert(!seen(order, k, i));
        assert forall|j: int| 0 <= j < count implies #[trigger] next[j].len() > 0 by {
            assert(seen(order, order.len(), j));
            cut_step(pkt.len() as int, width, count as int, j);
        }
        assert(k > 0) by {
            if k == 0 {
                let other = if i == 0 { 1int } else { 0int };
                assert(seen(order, k + 1, other));
            }
        }
        assert(pkt.take(pkt.len() as int) =~= pkt);
    } else {
        let last = order.last();
        assert(!seen(order, k + 1, last)) by {
            if seen(order, k + 1, last) {
                let at = choose|at: int| 0 <= at < k + 1 && #[trigger] order[at] == last;
                assert(order[at] == last);
            }
        }
        assert(next[last].len() == 0);
    }
    prefix_bytes(pkt, width, next, count);
    if k == 0 {
        assert(next =~= initial(times[0], d[4], d[3], body).parts);
    } else if prior[i].len() > 0 {
        assert(next =~= prior);
    }
}

pub open spec fn insert_trace<B: Buffer>(
    frames: Seq<B>, order: Seq<int>, times: Seq<u128>,
    states: Seq<ReassemblyTable<B>>, results: Seq<Option<B>>,
) -> bool {
    &&& states.len() == order.len() + 1
    &&& results.len() == order.len()
    &&& forall|k: int| 0 <= k < order.len() ==> states[k].transition(
        &states[k + 1], frames[order[k]].data(), times[k], #[trigger] results[k])
}

proof fn trace_prefix<B: Buffer>(
    pkt: Seq<u8>, max: int, id: u16, frames: Seq<B>, order: Seq<int>, times: Seq<u128>,
    states: Seq<ReassemblyTable<B>>, results: Seq<Option<B>>, end: nat,
)
    requires
        partition(pkt, max, id, frames),
        arrivals(order, times, frames.len() as int),
        insert_trace(frames, order, times, states, results),
        states[0].pending(id).is_none(), end <= order.len(),
    ensures
        states[end as int].pending(id) == if end == 0 || end == order.len() {
            None
        } else {
            Some(Pending {
                created: times[0], parts: collected(pkt, max - FRAG_HDR_LEN, frames.len(), order, end),
            })
        },
        forall|k: int| 0 <= k < end ==> #[trigger] returned(results[k]) ==
            if k + 1 == order.len() { Some(pkt) } else { None },
    decreases end,
{
    if end > 0 {
        let k = end - 1;
        trace_prefix(pkt, max, id, frames, order, times, states, results, k as nat);
        let d = frames[order[k]].data();
        assert(states[k].transition(&states[end as int], d, times[k], results[k]));
        arrival_step(pkt, max - FRAG_HDR_LEN, id, frames.len(), order, times, k as nat, d);
        assert(returned(results[k]) == if end == order.len() { Some(pkt) } else { None });
    }
}

/// For any successful fragmentation, every order that covers the indices
/// within the TTL yields the original packet exactly once, on the last gap.
/// The initial table may contain other messages, even at full capacity.
pub proof fn roundtrip<B: Buffer>(
    pkt: Seq<u8>, max: int, id: u16, frames: Seq<B>, order: Seq<int>, times: Seq<u128>,
    states: Seq<ReassemblyTable<B>>, results: Seq<Option<B>>,
)
    requires
        partition(pkt, max, id, frames),
        arrivals(order, times, frames.len() as int),
        insert_trace(frames, order, times, states, results),
        states[0].pending(id).is_none(),
    ensures
        forall|k: int| 0 <= k < results.len() - 1 ==> #[trigger] results[k].is_none(),
        results.last() matches Some(b) && b.data() == pkt,
        states.last().pending(id).is_none(),
{
    trace_prefix(pkt, max, id, frames, order, times, states, results, order.len());
    assert forall|k: int| 0 <= k < results.len() - 1 implies #[trigger] results[k].is_none() by {
        assert(returned(results[k]).is_none());
    }
    assert(returned(results[results.len() - 1]) == Some(pkt));
}

} // verus!
