//! Internet checksums for IPv4 and its TCP and UDP payloads.
#[cfg(verus_keep_ghost)]
use super::ipv4::word;
use super::ipv4::{IP_PROTO_UDP, be16};
use vstd::prelude::*;

verus! {

pub open spec fn read16(s: Seq<u8>, i: int) -> int
    recommends 0 <= i, i + 2 <= s.len(),
{
    word(s[i], s[i + 1])
}

pub open spec fn write16(s: Seq<u8>, i: int, n: int) -> Seq<u8>
    recommends 0 <= i, i + 2 <= s.len(), 0 <= n < 65536,
{
    s.update(i, (n / 256) as u8).update(i + 1, (n % 256) as u8)
}

#[inline]
pub fn put16(s: &mut [u8], i: usize, n: u16)
    requires i + 2 <= old(s).len(),
    ensures
        final(s)@ == write16(old(s)@, i as int, n as int),
        final(s).len() == old(s).len(),
        read16(final(s)@, i as int) == n,
{
    s[i] = (n / 256) as u8;
    s[i + 1] = (n % 256) as u8;
}

/// Sum of the first `pairs` complete network-order words, without carries folded.
pub open spec fn pair_sum(s: Seq<u8>, pairs: int) -> int
    recommends 0 <= pairs, 2 * pairs <= s.len(),
    decreases pairs,
{
    if pairs <= 0 { 0 }
    else { pair_sum(s, pairs - 1) + read16(s, 2 * pairs - 2) }
}

pub open spec fn sum(s: Seq<u8>) -> int {
    pair_sum(s, s.len() as int / 2) + if s.len() % 2 == 1 { 256 * s.last() } else { 0 }
}

#[inline]
pub fn internet_checksum_sum(data: &[u8]) -> (n: u32)
    requires data.len() <= 65535,
    ensures n == sum(data@), n <= 32768 * 65535,
{
    let mut total = 0u32;
    let mut i = 0usize;
    while i + 1 < data.len()
        invariant
            i <= data.len() <= 65535,
            i % 2 == 0,
            total == pair_sum(data@, i as int / 2),
            total <= (i / 2) * 65535,
        decreases data.len() - i,
    {
        total += be16(data[i], data[i + 1]) as u32;
        i += 2;
        assert(pair_sum(data@, i as int / 2) == total);
    }
    if i < data.len() {
        total += 256 * data[i] as u32;
    }
    total
}

/// End-around carry is reduction modulo 65535, with a positive multiple
/// represented by 0xffff rather than 0. The checksum complements this value.
pub open spec fn checksum(n: int) -> int {
    if n == 0 { 65535 } else { 65534 - (n - 1) % 65535 }
}

#[inline]
pub fn fold_checksum(sum: u32) -> (c: u16)
    ensures c == checksum(sum as int), (sum + c) % 65535 == 0,
{
    let once = sum % 65536 + sum / 65536;
    let twice = once % 65536 + once / 65536;
    assert(once <= 131070);
    assert(twice <= 65535);
    assert(sum == twice + (sum / 65536 + once / 65536) * 65535);
    assert(sum > 0 ==> twice > 0);
    65535 - twice as u16
}

pub open spec fn wire_value(c: int, udp: bool) -> int {
    if udp && c == 0 { 65535 } else { c }
}

#[inline]
pub fn wire_checksum(c: u16, udp: bool) -> (value: u16)
    ensures value == wire_value(c as int, udp), udp ==> value != 0,
{
    if udp && c == 0 { 65535 } else { c }
}

// Updating one aligned word changes the sum by precisely the word delta,
// including when the payload ends with an unpaired byte.
proof fn pair_delta(a: Seq<u8>, b: Seq<u8>, i: int, pairs: int)
    requires
        a.len() == b.len(),
        0 <= i, i % 2 == 0, i + 2 <= pairs * 2 <= a.len(),
        forall|j: int| 0 <= j < a.len() && !(i <= j < i + 2) ==> a[j] == b[j],
    ensures pair_sum(b, pairs) == pair_sum(a, pairs) - read16(a, i) + read16(b, i),
    decreases pairs,
{
    if i + 2 < pairs * 2 {
        pair_delta(a, b, i, pairs - 1);
        assert(read16(a, pairs * 2 - 2) == read16(b, pairs * 2 - 2));
    } else {
        equal_prefix(a, b, pairs - 1);
    }
}

proof fn equal_prefix(a: Seq<u8>, b: Seq<u8>, pairs: int)
    requires
        0 <= pairs, 2 * pairs <= a.len(), 2 * pairs <= b.len(),
        forall|j: int| 0 <= j < pairs * 2 ==> a[j] == b[j],
    ensures pair_sum(a, pairs) == pair_sum(b, pairs),
    decreases pairs,
{
    if pairs > 0 {
        equal_prefix(a, b, pairs - 1);
        assert(read16(a, pairs * 2 - 2) == read16(b, pairs * 2 - 2));
    }
}

pub proof fn sum_delta(a: Seq<u8>, b: Seq<u8>, i: int)
    requires
        a.len() == b.len(),
        0 <= i, i % 2 == 0, i + 2 <= a.len(),
        forall|j: int| 0 <= j < a.len() && !(i <= j < i + 2) ==> a[j] == b[j],
    ensures sum(b) == sum(a) - read16(a, i) + read16(b, i),
{
    pair_delta(a, b, i, a.len() as int / 2);
    if a.len() % 2 == 1 { assert(a.last() == b.last()); }
}

proof fn valid_checksum(a: Seq<u8>, b: Seq<u8>, i: int, extra: int, udp: bool)
    requires
        a.len() == b.len(),
        0 <= i, i % 2 == 0, i + 2 <= a.len(),
        forall|j: int| 0 <= j < a.len() && !(i <= j < i + 2) ==> a[j] == b[j],
        read16(a, i) == 0,
        0 <= extra + sum(a),
        read16(b, i) == wire_value(checksum(extra + sum(a)), udp),
    ensures checksum(extra + sum(b)) == 0,
{
    sum_delta(a, b, i);
}

pub open spec fn ip_checked(s: Seq<u8>, ihl: int) -> Seq<u8>
    recommends 20 <= ihl <= s.len(),
{
    let zero = write16(s, 10, 0);
    write16(zero, 10, checksum(sum(zero.take(ihl))))
}

pub fn set_ipv4_checksum(pkt: &mut [u8], ihl: usize)
    requires 20 <= ihl <= old(pkt).len(), ihl <= 60,
    ensures
        final(pkt)@ == ip_checked(old(pkt)@, ihl as int),
        final(pkt).len() == old(pkt).len(),
        checksum(sum(final(pkt)@.take(ihl as int))) == 0,
{
    put16(pkt, 10, 0);
    let ghost zero = pkt@.take(ihl as int);
    let n = internet_checksum_sum(&pkt[..ihl]);
    let c = fold_checksum(n);
    put16(pkt, 10, c);
    proof {
        valid_checksum(zero, pkt@.take(ihl as int), 10, 0, false);
    }
}

pub open spec fn pseudo_header(s: Seq<u8>, ihl: int, proto: u8) -> int
    recommends 20 <= ihl <= s.len(),
{
    read16(s, 12) + read16(s, 14) + read16(s, 16) + read16(s, 18)
        + proto + s.len() - ihl
}

pub open spec fn transport_sum(s: Seq<u8>, ihl: int, proto: u8) -> int
    recommends 20 <= ihl <= s.len(),
{
    pseudo_header(s, ihl, proto) + sum(s.skip(ihl))
}

pub fn transport_checksum_ipv4(pkt: &[u8], ihl: usize, proto: u8) -> (c: u16)
    requires 20 <= ihl <= pkt.len() <= 65535,
    ensures
        c == checksum(transport_sum(pkt@, ihl as int, proto)),
        0 <= transport_sum(pkt@, ihl as int, proto),
{
    let payload = &pkt[ihl..];
    let n = be16(pkt[12], pkt[13]) as u32 + be16(pkt[14], pkt[15]) as u32
        + be16(pkt[16], pkt[17]) as u32 + be16(pkt[18], pkt[19]) as u32
        + proto as u32 + payload.len() as u32 + internet_checksum_sum(payload);
    fold_checksum(n)
}

pub open spec fn transport_checked(s: Seq<u8>, ihl: int, proto: u8) -> Seq<u8>
    recommends 20 <= ihl, ihl + (if proto == IP_PROTO_UDP { 8int } else { 18 }) <= s.len(),
{
    let udp = proto == IP_PROTO_UDP;
    let i = ihl + if udp { 6int } else { 16 };
    let zero = write16(s, i, 0);
    write16(zero, i, wire_value(checksum(transport_sum(zero, ihl, proto)), udp))
}

pub fn set_transport_checksum(pkt: &mut [u8], ihl: usize, proto: u8)
    requires
        20 <= ihl, ihl + (if proto == IP_PROTO_UDP { 8int } else { 18 }) <= old(pkt).len() <= 65535,
    ensures
        final(pkt)@ == transport_checked(old(pkt)@, ihl as int, proto),
        final(pkt).len() == old(pkt).len(),
        final(pkt)@.take(ihl as int) == old(pkt)@.take(ihl as int),
        checksum(transport_sum(final(pkt)@, ihl as int, proto)) == 0,
        proto == IP_PROTO_UDP ==> read16(final(pkt)@, ihl + 6) != 0,
{
    let udp = proto == IP_PROTO_UDP;
    let i = ihl + if udp { 6 } else { 16 };
    put16(pkt, i, 0);
    let ghost zero = pkt@;
    let c = wire_checksum(transport_checksum_ipv4(pkt, ihl, proto), udp);
    put16(pkt, i, c);
    proof {
        let h = ihl as int;
        assert(pkt@.take(h) =~= old(pkt)@.take(h));
        assert(pseudo_header(pkt@, h, proto) == pseudo_header(zero, h, proto));
        valid_checksum(zero.skip(h), pkt@.skip(h), i - h, pseudo_header(zero, h, proto), udp);
    }
}

} // verus!
