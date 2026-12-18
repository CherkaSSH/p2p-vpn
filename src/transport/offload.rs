//! IPv4 destination rewriting and Linux virtio checksum and segmentation offload.
use super::buffer::Buffer;
use super::checksum::*;
use super::ipv4::*;
use vstd::prelude::*;

verus! {

#[inline]
fn append(dst: &mut Vec<u8>, src: &[u8])
    requires old(dst).len() + src.len() <= isize::MAX,
    ensures final(dst)@ == old(dst)@ + src@,
{
    dst.extend_from_slice(src);
    assert(dst@ =~= old(dst)@ + src@);
}

pub open spec fn udp_packet(
    src: Seq<u8>, dst: Seq<u8>, sport: u16, dport: u16, payload: Seq<u8>, with_checksum: bool,
) -> Seq<u8> {
    let prefix = seq![0x45u8, 0, 0, 0, 0, 0, 0x40, 0, 64, IP_PROTO_UDP, 0, 0];
    let ports = seq![0u8, 0, 0, 0, 0, 0, 0, 0];
    let header = write16(prefix, 2, 28 + payload.len() as int) + src + dst;
    let ports = write16(write16(ports, 0, sport as int), 2, dport as int);
    let udp = write16(ports, 4, 8 + payload.len() as int);
    let packet = ip_checked(header + udp + payload, 20);
    if with_checksum { transport_checked(packet, 20, IP_PROTO_UDP) } else { packet }
}

/// Returns an empty vector if the datagram cannot fit in IPv4.
pub fn build_ipv4_udp_ports(
    src: [u8; 4], dst: [u8; 4], sport: u16, dport: u16, payload: &[u8], with_udp_checksum: bool,
) -> (p: Vec<u8>)
    ensures
        payload.len() > 65507 ==> p.len() == 0,
        payload.len() <= 65507 ==> {
            &&& p@ == udp_packet(src@, dst@, sport, dport, payload@, with_udp_checksum)
            &&& p.len() == 28 + payload.len()
            &&& checksum(sum(p@.take(20))) == 0
            &&& with_udp_checksum ==> checksum(transport_sum(p@, 20, IP_PROTO_UDP)) == 0
            &&& with_udp_checksum == (read16(p@, 26) != 0)
        },
{
    if payload.len() > 65507 { return Vec::new(); }
    let mut p = Vec::with_capacity(28 + payload.len());
    let mut prefix = [0x45u8, 0, 0, 0, 0, 0, 0x40, 0, 64, IP_PROTO_UDP, 0, 0];
    assert(prefix@ =~= seq![0x45u8, 0, 0, 0, 0, 0, 0x40, 0, 64, IP_PROTO_UDP, 0, 0]);
    put16(&mut prefix, 2, (28 + payload.len()) as u16);
    let mut udp = [0u8; 8];
    assert(udp@ =~= seq![0u8, 0, 0, 0, 0, 0, 0, 0]);
    put16(&mut udp, 0, sport);
    put16(&mut udp, 2, dport);
    put16(&mut udp, 4, (8 + payload.len()) as u16);
    append(&mut p, &prefix);
    append(&mut p, &src);
    append(&mut p, &dst);
    append(&mut p, &udp);
    append(&mut p, payload);
    set_ipv4_checksum(p.as_mut_slice(), 20);
    assert(read16(p@, 26) == 0);
    if with_udp_checksum {
        set_transport_checksum(p.as_mut_slice(), 20, IP_PROTO_UDP);
    }
    assert(p@ == udp_packet(src@, dst@, sport, dport, payload@, with_udp_checksum));
    p
}

pub open spec fn replace_dst(s: Seq<u8>, dst: Seq<u8>) -> Seq<u8>
    recommends s.len() >= 20, dst.len() == 4,
{
    s.update(16, dst[0]).update(17, dst[1]).update(18, dst[2]).update(19, dst[3])
}

/// RFC 1624, equation 3, with both destination words replaced at once.
pub open spec fn corrected_udp(s: Seq<u8>, h: int, dst: Seq<u8>) -> int
    recommends 20 <= h, h + 8 <= s.len(), dst.len() == 4,
{
    let n = 65535 - read16(s, h + 6) + (65535 - read16(s, 16)) + (65535 - read16(s, 18))
        + read16(dst, 0) + read16(dst, 2);
    wire_value(checksum(n), true)
}

// Only the fragment at offset zero carries the UDP checksum. A zero value
// disables UDP checksumming and must not be changed, even on that fragment.
pub open spec fn update_udp(s: Seq<u8>, h: int) -> bool {
    s[9] == IP_PROTO_UDP && read16(s, 6) % 8192 == 0
        && h + 8 <= s.len() && read16(s, h + 6) != 0
}

pub open spec fn rewritten(s: Seq<u8>, h: int, dst: Seq<u8>) -> Seq<u8> {
    let ip = ip_checked(replace_dst(s, dst), h);
    if update_udp(s, h) { write16(ip, h + 6, corrected_udp(s, h, dst)) } else { ip }
}

proof fn nonnegative_pairs(s: Seq<u8>, n: int)
    requires 0 <= n, n * 2 <= s.len(),
    ensures pair_sum(s, n) >= 0,
    decreases n,
{
    if n > 0 { nonnegative_pairs(s, n - 1); }
}

proof fn correction_valid(old_sum: int, new_sum: int, old_field: int, new_field: int, delta: int)
    requires
        checksum(old_sum) == 0, new_sum > 0,
        new_field == wire_value(checksum(3 * 65535 - old_field + delta), true),
        new_sum == old_sum - old_field + new_field + delta,
    ensures checksum(new_sum) == 0,
{
    assert(old_sum % 65535 == 0);
    assert((3 * 65535 - old_field + delta + new_field) % 65535 == 0);
    assert(new_sum % 65535 == 0);
}

// A valid checksum on a complete UDP packet remains valid without reading
// the payload at run time. The same address correction works on a first fragment.
proof fn udp_preserved(a: Seq<u8>, b: Seq<u8>, h: int, dst: Seq<u8>)
    requires
        20 <= h, h + 8 <= a.len(), dst.len() == 4,
        update_udp(a, h), b == rewritten(a, h, dst),
        checksum(transport_sum(a, h, IP_PROTO_UDP)) == 0,
    ensures checksum(transport_sum(b, h, IP_PROTO_UDP)) == 0,
{
    let src = a.skip(h);
    let out = b.skip(h);
    assert forall|j: int| 0 <= j < src.len() && !(6 <= j < 8) implies src[j] == out[j] by {
        assert(src[j] == a[h + j]);
        assert(out[j] == b[h + j]);
    }
    sum_delta(src, out, 6);
    nonnegative_pairs(out, out.len() as int / 2);
    assert(sum(out) >= 0);
    assert(read16(out, 6) == corrected_udp(a, h, dst));
    assert(pseudo_header(b, h, IP_PROTO_UDP) == pseudo_header(a, h, IP_PROTO_UDP)
        - read16(a, 16) - read16(a, 18) + read16(dst, 0) + read16(dst, 2));
    correction_valid(transport_sum(a, h, IP_PROTO_UDP), transport_sum(b, h, IP_PROTO_UDP),
        read16(src, 6), read16(out, 6), read16(dst, 0) + read16(dst, 2) - read16(a, 16) - read16(a, 18));
}

/// Copies only the declared IPv4 packet, discarding any trailing padding.
pub fn rewrite_ipv4_dst<B: Buffer>(pkt: &[u8], new_dst: [u8; 4]) -> (result: Option<B>)
    ensures
        result.is_some() == well_formed(pkt@, false),
        result matches Some(b) ==> {
            let h = header_len(pkt@);
            let s = pkt@.take(read16(pkt@, 2));
            &&& b.data() == rewritten(s, h, new_dst@)
            &&& b.data().len() == s.len()
            &&& b.data().subrange(16, 20) == new_dst@
            &&& checksum(sum(b.data().take(h))) == 0
            &&& update_udp(s, h) ==> read16(b.data(), h + 6) != 0
            &&& update_udp(s, h) && checksum(transport_sum(s, h, IP_PROTO_UDP)) == 0
                ==> checksum(transport_sum(b.data(), h, IP_PROTO_UDP)) == 0
        },
{
    let ip = inspect(pkt, false)?;
    let h = ip.ihl;
    let s = &pkt[..ip.len];
    let mut out = vstd::slice::slice_to_vec(s);
    out[16] = new_dst[0];
    out[17] = new_dst[1];
    out[18] = new_dst[2];
    out[19] = new_dst[3];
    set_ipv4_checksum(out.as_mut_slice(), h);
    let ghost header = out@.take(h as int);
    if ip.proto == IP_PROTO_UDP && be16(s[6], s[7]) % 8192 == 0 && h + 8 <= s.len() {
        let old_csum = be16(s[h + 6], s[h + 7]);
        if old_csum != 0 {
            let n = (65535 - old_csum) as u32 + (65535 - be16(s[16], s[17])) as u32
                + (65535 - be16(s[18], s[19])) as u32 + be16(new_dst[0], new_dst[1]) as u32
                + be16(new_dst[2], new_dst[3]) as u32;
            let c = wire_checksum(fold_checksum(n), true);
            put16(out.as_mut_slice(), h + 6, c);
            proof {
                if checksum(transport_sum(s@, h as int, IP_PROTO_UDP)) == 0 {
                    udp_preserved(s@, out@, h as int, new_dst@);
                }
            }
        }
    }
    assert(out@.take(h as int) =~= header);
    assert(out@.subrange(16, 20) =~= new_dst@);
    Some(B::from_vec(out))
}

/// GSO payload and slab offsets share the same segment index. The final
/// boundary is the actual payload end, not the next multiple of the MSS.
#[derive(Clone, Copy)]
pub struct Gso {
    pub ihl: usize,
    pub header: usize,
    pub size: usize,
    pub payload: usize,
    pub count: usize,
    pub proto: u8,
}

impl Gso {
    pub open spec fn valid(self) -> bool {
        &&& 20 <= self.ihl <= 60
        &&& if self.proto == IP_PROTO_TCP {
            self.ihl + 20 <= self.header <= self.ihl + 60
        } else {
            self.proto == IP_PROTO_UDP && self.header == self.ihl + 8
        }
        &&& 0 < self.payload <= MAX_BULK_FRAME_LEN
        &&& 0 < self.size <= 65535
        &&& self.header + (if self.payload < self.size { self.payload } else { self.size }) <= 65535
        &&& 0 < self.count <= self.payload
        &&& (self.count - 1) * self.size < self.payload <= self.count * self.size
    }

    pub open spec fn boundary(self, i: int) -> int {
        if i == self.count { self.payload as int } else { i * self.size }
    }

    pub open spec fn offset(self, i: int) -> int {
        i * self.header + self.boundary(i)
    }

    proof fn bounds(self, i: int)
        requires self.valid(), 0 <= i < self.count,
        ensures
            self.boundary(0) == 0,
            self.boundary(self.count as int) == self.payload,
            0 <= self.boundary(i) < self.boundary(i + 1) <= self.payload,
            self.boundary(i) == i * self.size,
            self.boundary(i + 1) - self.boundary(i) <= self.size,
            self.header + self.boundary(i + 1) - self.boundary(i) <= 65535,
            self.offset(i + 1) == self.offset(i) + self.header + self.boundary(i + 1) - self.boundary(i),
            0 <= self.offset(i) < self.offset(i + 1) <= self.offset(self.count as int) <= isize::MAX,
    {
        use vstd::arithmetic::mul::{lemma_mul_inequality, lemma_mul_upper_bound};
        let m = self.size as int;
        let h = self.header as int;
        let n = self.count as int;
        lemma_mul_inequality(0, i, m);
        lemma_mul_inequality(i, n - 1, m);
        if i + 1 < n { lemma_mul_inequality(i + 1, n - 1, m); }
        assert((i + 1) * m == i * m + m) by (nonlinear_arith);
        lemma_mul_inequality(0, i, h);
        lemma_mul_inequality(i + 1, n, h);
        assert((i + 1) * h == i * h + h) by (nonlinear_arith);
        lemma_mul_upper_bound(n, MAX_BULK_FRAME_LEN as int, h, 120);
    }

    #[inline]
    fn end(&self, n: usize) -> (e: usize)
        requires self.valid(), 1 <= n <= self.count,
        ensures e == self.boundary(n as int),
    {
        proof { self.bounds(n - 1); }
        if n == self.count { self.payload } else { n * self.size }
    }
}

pub open spec fn plan(s: Seq<u8>, kind: u8, size: usize) -> Option<Gso>
    recommends well_formed(s, true), s.len() <= MAX_BULK_FRAME_LEN, size <= 65535,
{
    let h = header_len(s);
    let tcp = kind == VIRTIO_NET_HDR_GSO_TCPV4 && s[9] == IP_PROTO_TCP;
    let udp = kind == VIRTIO_NET_HDR_GSO_UDP_L4 && s[9] == IP_PROTO_UDP;
    if size == 0 || !udp && (!tcp || s.len() < h + 20) {
        None
    } else {
        let header = h + if tcp { 4 * (s[h + 12] as int / 16) } else { 8 };
        let payload = s.len() - header;
        if (tcp && header < h + 20) || payload <= 0
            || header + (if payload < size { payload } else { size as int }) > 65535 {
            None
        } else {
            Some(Gso {
                ihl: h as usize, header: header as usize, proto: s[9], size,
                payload: payload as usize, count: ((payload - 1) / (size as int) + 1) as usize,
            })
        }
    }
}

fn gso_plan(pkt: &[u8], ip: Ipv4, kind: u8, size: usize) -> (p: Option<Gso>)
    requires describes(ip, pkt@, true), pkt.len() <= MAX_BULK_FRAME_LEN, size <= 65535,
    ensures
        p == plan(pkt@, kind, size),
        p matches Some(g) ==> g.valid() && pkt.len() == g.header + g.payload && g.proto == pkt@[9],
{
    let h = ip.ihl;
    let header = if kind == VIRTIO_NET_HDR_GSO_TCPV4 && ip.proto == IP_PROTO_TCP {
        if pkt.len() < h + 20 { return None; }
        let tcp = (pkt[h + 12] as usize / 16) * 4;
        if tcp < 20 { return None; }
        h + tcp
    } else if kind == VIRTIO_NET_HDR_GSO_UDP_L4 && ip.proto == IP_PROTO_UDP {
        h + 8
    } else {
        return None;
    };
    if size == 0 || pkt.len() <= header { return None; }
    let payload = pkt.len() - header;
    let first = if payload < size { payload } else { size };
    if header + first > 65535 { return None; }
    let count = segment_count(payload, size);
    Some(Gso { ihl: h, header, proto: ip.proto, size, payload, count })
}

#[inline]
fn segment_count(payload: usize, size: usize) -> (count: usize)
    requires payload > 0, size > 0,
    ensures
        count == (payload - 1) / (size as int) + 1,
        0 < count <= payload,
        (count - 1) * size < payload <= count * size,
{
    proof {
        use vstd::arithmetic::div_mod::*;
        lemma_div_nonincreasing(payload - 1, size as int);
        lemma_fundamental_div_mod(payload - 1, size as int);
        lemma_mod_bound(payload - 1, size as int);
    }
    let count = (payload - 1) / size + 1;
    assert((count - 1) * size == size * (count - 1)) by (nonlinear_arith);
    assert((count - 1) * size + size == count * size) by (nonlinear_arith);
    count
}

pub open spec fn tcp_fields(s: Seq<u8>, h: int, offset: int, last: bool) -> Seq<u8> {
    let seqno = (address(s, h + 4) + offset) % 4294967296;
    let hi = write16(s, h + 4, seqno / 65536);
    let lo = write16(hi, h + 6, seqno % 65536);
    if last { lo } else { lo.update(h + 13, s[h + 13] & 0xf6u8) }
}

pub open spec fn segment_bytes(raw: Seq<u8>, g: Gso, i: int) -> Seq<u8> {
    let h = g.ihl as int;
    let sized = write16(raw, 2, raw.len() as int);
    let numbered = write16(sized, 4, (read16(raw, 4) + i) % 65536);
    let ip = ip_checked(numbered, h);
    let header = if g.proto == IP_PROTO_TCP {
        tcp_fields(ip, h, g.boundary(i), i + 1 == g.count)
    } else {
        write16(ip, h + 4, raw.len() - h)
    };
    transport_checked(header, h, g.proto)
}

/// The output contains precisely the input payload interval, and both
/// checksums verify over the bytes actually emitted, including IP options.
#[verifier::opaque]
pub open spec fn finalized(raw: Seq<u8>, out: Seq<u8>, g: Gso, i: int) -> bool {
    let h = g.ihl as int;
    &&& out == segment_bytes(raw, g, i)
    &&& out.len() == raw.len() <= 65535
    &&& out.skip(g.header as int) == raw.skip(g.header as int)
    &&& read16(out, 2) == raw.len()
    &&& read16(out, 4) == (read16(raw, 4) + i) % 65536
    &&& if g.proto == IP_PROTO_TCP {
        &&& address(out, h + 4) == (address(raw, h + 4) + g.boundary(i)) % 4294967296
        &&& out[h + 13] == if i + 1 == g.count { raw[h + 13] } else { raw[h + 13] & 0xf6u8 }
    } else {
        &&& read16(out, h + 4) == raw.len() - h
        &&& read16(out, h + 6) != 0
    }
    &&& checksum(sum(out.take(h))) == 0
    &&& checksum(transport_sum(out, h, g.proto)) == 0
}

fn finish_segment(seg: &mut [u8], g: Gso, i: usize, offset: usize)
    requires
        g.valid(), i < g.count, offset == g.boundary(i as int),
        g.header <= old(seg).len() <= 65535,
    ensures finalized(old(seg)@, final(seg)@, g, i as int),
{
    proof {
        g.bounds(i as int);
        reveal(finalized);
    }
    let h = g.ihl;
    let len = seg.len();
    let id = (be16(seg[4], seg[5]) as usize + i) % 65536;
    put16(seg, 2, len as u16);
    put16(seg, 4, id as u16);
    set_ipv4_checksum(seg, h);
    let ghost header = seg@.take(h as int);
    if g.proto == IP_PROTO_TCP {
        let seqno = (be32(seg, h + 4) as u64 + offset as u64) % 4294967296;
        put16(seg, h + 4, (seqno / 65536) as u16);
        put16(seg, h + 6, (seqno % 65536) as u16);
        if i + 1 < g.count {
            // Clear FIN and PSH except on the final segment.
            seg[h + 13] = seg[h + 13] & 0xf6;
        }
    } else {
        put16(seg, h + 4, (len - h) as u16);
    }
    assert(seg@.take(h as int) =~= header);
    set_transport_checksum(seg, h, g.proto);
    assert(seg@.skip(g.header as int) =~= old(seg)@.skip(g.header as int));
}

impl Gso {
    /// Copy the headers once per segment. Adjacent payload intervals meet
    /// exactly at `boundary`, including a short final segment.
    pub open spec fn raw(self, s: Seq<u8>, i: int) -> Seq<u8> {
        s.take(self.header as int) + s.subrange(
            self.header + self.boundary(i), self.header + self.boundary(i + 1),
        )
    }

    pub open spec fn stored(self, slab: Seq<u8>, i: int) -> Seq<u8> {
        slab.subrange(self.offset(i), self.offset(i + 1))
    }

    pub open spec fn interval(self, s: Seq<u8>, j: int, bytes: Seq<u8>) -> bool {
        let h = self.header as int;
        let start = self.boundary(j);
        let end = self.boundary(j + 1);
        &&& 0 <= start < end <= self.payload
        &&& start == j * self.size
        &&& end - start <= self.size
        &&& bytes.len() == h + end - start
        &&& bytes.skip(h) == s.subrange(h + start, h + end)
    }

    pub open spec fn partition<B: Buffer>(self, s: Seq<u8>, base: int, out: Seq<B>) -> bool {
        &&& self.boundary(0) == 0
        &&& self.header + self.boundary(self.count as int) == s.len()
        &&& forall|j: int| 0 <= j < self.count ==>
            self.interval(s, j, #[trigger] out[base + j].data())
    }

    proof fn payload_partition<B: Buffer>(self, s: Seq<u8>, prior: Seq<B>, out: Seq<B>)
        requires
            self.valid(), s.len() == self.header + self.payload,
            self.emitted(s, prior, out, self.count as int),
        ensures self.partition(s, prior.len() as int, out),
    {
        self.bounds(0);
        let h = self.header as int;
        let base = prior.len() as int;
        assert forall|j: int| 0 <= j < self.count implies
            self.interval(s, j, #[trigger] out[base + j].data()) by {
            self.bounds(j);
            reveal(finalized);
            let raw = self.raw(s, j);
            assert(finalized(raw, out[prior.len() + j].data(), self, j));
            assert(raw.skip(h) =~= s.subrange(h + self.boundary(j), h + self.boundary(j + 1)));
        }
    }

    pub open spec fn emitted<B: Buffer>(self, s: Seq<u8>, prior: Seq<B>, out: Seq<B>, n: int) -> bool {
        &&& out.len() == prior.len() + n
        &&& out.take(prior.len() as int) == prior
        &&& forall|j: int| 0 <= j < n ==>
            finalized(self.raw(s, j), #[trigger] out[prior.len() + j].data(), self, j)
    }
}

fn append_segment(slab: &mut Vec<u8>, pkt: &[u8], g: Gso, i: usize, start: usize)
    -> (end: usize)
    requires
        g.valid(), pkt.len() == g.header + g.payload,
        i < g.count, start == g.boundary(i as int),
        old(slab).len() == g.offset(i as int),
    ensures
        end == g.boundary(i + 1),
        final(slab).len() == g.offset(i + 1),
        final(slab)@.take(old(slab).len() as int) == old(slab)@,
        finalized(g.raw(pkt@, i as int), g.stored(final(slab)@, i as int), g, i as int),
{
    proof { g.bounds(i as int); }
    let end = g.end(i + 1);
    let pos = slab.len();
    append(slab, &pkt[..g.header]);
    append(slab, &pkt[g.header + start..g.header + end]);
    assert(slab@.skip(pos as int) =~= g.raw(pkt@, i as int));
    assert(slab@.take(pos as int) =~= old(slab)@);
    finish_segment(&mut slab.as_mut_slice()[pos..], g, i, start);
    end
}

proof fn stored_prefix(g: Gso, prior: Seq<u8>, slab: Seq<u8>, j: int, i: int)
    requires
        g.valid(), 0 <= j < i < g.count,
        prior.len() == g.offset(i), prior.len() <= slab.len(),
        slab.take(prior.len() as int) == prior,
    ensures g.stored(slab, j) == g.stored(prior, j),
{
    g.bounds(j);
    vstd::arithmetic::mul::lemma_mul_inequality(j + 1, i, g.header as int);
    vstd::arithmetic::mul::lemma_mul_inequality(j + 1, i, g.size as int);
    assert(g.offset(j + 1) <= prior.len());
    assert(g.stored(slab, j) =~= g.stored(prior, j));
}

fn build_slab<B: Buffer>(pkt: &[u8], g: Gso) -> (frozen: B)
    requires g.valid(), pkt.len() == g.header + g.payload,
    ensures
        frozen.data().len() == g.offset(g.count as int),
        forall|j: int| 0 <= j < g.count ==>
            finalized(g.raw(pkt@, j), #[trigger] g.stored(frozen.data(), j), g, j),
{
    proof { g.bounds(0); }
    let mut slab = Vec::with_capacity(g.count * g.header + g.payload);
    let mut i = 0usize;
    let mut start = 0usize;
    while i < g.count
        invariant
            g.valid(), pkt.len() == g.header + g.payload,
            i <= g.count, start == g.boundary(i as int),
            slab.len() == g.offset(i as int),
            forall|j: int| 0 <= j < i ==>
                finalized(g.raw(pkt@, j), #[trigger] g.stored(slab@, j), g, j),
        decreases g.count - i,
    {
        let ghost prior = slab@;
        proof { g.bounds(i as int); }
        start = append_segment(&mut slab, pkt, g, i, start);
        assert forall|j: int| 0 <= j < i + 1 implies
            finalized(g.raw(pkt@, j), #[trigger] g.stored(slab@, j), g, j) by {
            if j < i {
                stored_prefix(g, prior, slab@, j, i as int);
            }
        }
        i += 1;
    }
    B::from_vec(slab)
}

fn segment<B: Buffer>(pkt: &[u8], g: Gso, out: &mut Vec<B>)
    requires g.valid(), pkt.len() == g.header + g.payload,
    ensures g.emitted(pkt@, old(out)@, final(out)@, g.count as int),
{
    let frozen: B = build_slab(pkt, g);
    out.reserve(g.count);
    let mut i = 0usize;
    let mut pos = 0usize;
    assert(out@.take(old(out).len() as int) =~= old(out)@);
    while i < g.count
        invariant
            g.valid(), pkt.len() == g.header + g.payload,
            i <= g.count, pos == g.offset(i as int),
            frozen.data().len() == g.offset(g.count as int),
            forall|j: int| 0 <= j < g.count ==>
                finalized(g.raw(pkt@, j), #[trigger] g.stored(frozen.data(), j), g, j),
            g.emitted(pkt@, old(out)@, out@, i as int),
        decreases g.count - i,
    {
        proof { g.bounds(i as int); }
        let end = (i + 1) * g.header + g.end(i + 1);
        let b = frozen.shared(pos, end);
        assert(b.data() == g.stored(frozen.data(), i as int));
        out.push(b);
        assert(out@.take(old(out).len() as int) =~= old(out)@);
        pos = end;
        i += 1;
    }
}

/// The kernel places the folded pseudo-header sum in the checksum field.
/// The completion sum includes that seed, not a zeroed word.
pub open spec fn partial_checked(s: Seq<u8>, start: int, pos: int, out: Seq<u8>) -> bool {
    let seed = read16(s, pos);
    let udp = s[9] == IP_PROTO_UDP;
    &&& out == write16(s, pos, wire_value(checksum(sum(s.skip(start))), udp))
    &&& udp ==> read16(out, pos) != 0
    &&& checksum(sum(out.skip(start)) + seed) == 0
    &&& seed % 65535 == pseudo_header(s, start, s[9]) % 65535
        ==> checksum(transport_sum(out, start, s[9])) == 0
}

proof fn partial_sum(n: int, c: int, udp: bool, seed: int, payload: int, pseudo: int)
    requires
        n >= 0, c == wire_value(checksum(n), udp),
        payload >= 0, pseudo > 0, payload + seed == n + c,
    ensures
        checksum(payload + seed) == 0,
        seed % 65535 == pseudo % 65535 ==> checksum(payload + pseudo) == 0,
{
    assert((payload + seed) % 65535 == 0);
    if seed % 65535 == pseudo % 65535 {
        assert((payload + pseudo) % 65535 == 0);
    }
}

fn complete_partial<B: Buffer>(pkt: &[u8], start: usize, pos: usize) -> (b: B)
    requires 20 <= start <= pos, (pos - start) % 2 == 0, pos + 2 <= pkt.len() <= 65535,
    ensures partial_checked(pkt@, start as int, pos as int, b.data()),
{
    let n = internet_checksum_sum(&pkt[start..]);
    let c = wire_checksum(fold_checksum(n), pkt[9] == IP_PROTO_UDP);
    let mut out = vstd::slice::slice_to_vec(pkt);
    put16(out.as_mut_slice(), pos, c);
    proof {
        let h = start as int;
        let a = pkt@.skip(h);
        let b = out@.skip(h);
        let seed = read16(pkt@, pos as int);
        sum_delta(a, b, pos - h);
        assert(sum(b) + seed == n + c);
        nonnegative_pairs(b, b.len() as int / 2);
        assert(sum(b) >= 0);
        assert(pseudo_header(out@, h, pkt@[9]) == pseudo_header(pkt@, h, pkt@[9]));
        partial_sum(n as int, c as int, pkt@[9] == IP_PROTO_UDP, seed, sum(b),
            pseudo_header(pkt@, h, pkt@[9]));
    }
    B::from_vec(out)
}

/// A successful split appends exactly the indicated packets in order.
/// Invalid metadata and unrepresentable segment lengths append nothing.
pub open spec fn split_result<B: Buffer>(frame: Seq<u8>, prior: Seq<B>, out: Seq<B>) -> bool {
    if frame.len() < VNET_HDR_LEN || frame.len() > MAX_BULK_FRAME_LEN {
        out == prior
    } else {
        let kind = frame[1];
        let gso = kind != VIRTIO_NET_HDR_GSO_NONE;
        let s = frame.skip(VNET_HDR_LEN as int);
        if !well_formed(s, gso) {
            out == prior
        } else if gso {
            match plan(s, kind, word(frame[5], frame[4]) as usize) {
                None => out == prior,
                Some(g) => g.valid() && g.emitted(s, prior, out, g.count as int)
                    && g.partition(s, prior.len() as int, out),
            }
        } else {
            let one = out.len() == prior.len() + 1 && out.take(prior.len() as int) == prior;
            let start = word(frame[7], frame[6]);
            let offset = word(frame[9], frame[8]);
            let len = read16(s, 2);
            if frame[0] % 2 == 0 {
                one && out.last().data() == s
            } else if start < header_len(s) || offset % 2 != 0 || start + offset + 2 > len {
                out == prior
            } else {
                one && partial_checked(s.take(len), start, start + offset, out.last().data())
            }
        }
    }
}

/// Splits a local Linux virtio frame. Plain packets share the input buffer.
/// All segments of one GSO packet share a single newly allocated slab.
pub fn split_vnet_to_ip<B: Buffer>(frame: &B, out: &mut Vec<B>)
    ensures split_result(frame.data(), old(out)@, final(out)@),
{
    let bytes = frame.bytes();
    if bytes.len() < VNET_HDR_LEN || bytes.len() > MAX_BULK_FRAME_LEN { return; }
    let kind = bytes[1];
    let gso = kind != VIRTIO_NET_HDR_GSO_NONE;
    let pkt = &bytes[VNET_HDR_LEN..];
    let Some(ip) = inspect(pkt, gso) else { return; };
    if gso {
        let size = be16(bytes[5], bytes[4]) as usize;
        if let Some(g) = gso_plan(pkt, ip, kind, size) {
            segment(pkt, g, out);
            proof { g.payload_partition(pkt@, old(out)@, out@); }
        }
        return;
    }
    if bytes[0] % 2 == 0 {
        out.push(frame.shared(VNET_HDR_LEN, bytes.len()));
    } else {
        let start = be16(bytes[7], bytes[6]) as usize;
        let offset = be16(bytes[9], bytes[8]) as usize;
        if start < ip.ihl || offset % 2 != 0 || start + offset + 2 > ip.len { return; }
        out.push(complete_partial(&pkt[..ip.len], start, start + offset));
    }
    assert(out@.take(old(out).len() as int) =~= old(out)@);
}

} // verus!
