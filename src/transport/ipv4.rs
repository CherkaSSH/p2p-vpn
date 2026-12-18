//! Packet lengths are in bytes. Addresses are integers in network byte order.
use vstd::prelude::*;

verus! {

pub const IPV4_MIN_HEADER_LEN: usize = 20;
pub const IP_PROTO_ICMP: u8 = 1;
pub const IP_PROTO_IGMP: u8 = 2;
pub const IP_PROTO_TCP: u8 = 6;
pub const IP_PROTO_UDP: u8 = 17;
pub const VNET_HDR_LEN: usize = 10;
pub const MAX_BULK_FRAME_LEN: usize = VNET_HDR_LEN + 65535 + 16;
pub const VIRTIO_NET_HDR_F_NEEDS_CSUM: u8 = 1;
pub const VIRTIO_NET_HDR_GSO_NONE: u8 = 0;
pub const VIRTIO_NET_HDR_GSO_TCPV4: u8 = 1;
pub const VIRTIO_NET_HDR_GSO_UDP_L4: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ipv4 {
    pub src: u32,
    pub dst: u32,
    pub proto: u8,
    pub ihl: usize,
    pub len: usize,
}

pub open spec fn word(hi: u8, lo: u8) -> int {
    hi * 256 + lo
}

#[inline]
pub fn be16(hi: u8, lo: u8) -> (n: u16)
    ensures n == word(hi, lo),
{
    (hi as u16) * 256 + (lo as u16)
}

pub open spec fn address(s: Seq<u8>, i: int) -> int
    recommends 0 <= i, i + 4 <= s.len(),
{
    65536 * word(s[i], s[i + 1]) + word(s[i + 2], s[i + 3])
}

#[inline]
pub fn be32(s: &[u8], i: usize) -> (n: u32)
    requires i + 4 <= s.len(),
    ensures n == address(s@, i as int),
{
    (be16(s[i], s[i + 1]) as u32) * 65536 + (be16(s[i + 2], s[i + 3]) as u32)
}

pub open spec fn version4(s: Seq<u8>) -> bool {
    s.len() > 0 && 0x40 <= s[0] < 0x50
}

#[inline]
pub fn is_raw_ipv4(s: &[u8]) -> (ok: bool)
    ensures ok == version4(s@),
{
    !s.is_empty() && s[0] >= 0x40 && s[0] < 0x50
}

#[inline]
pub fn ipv4_proto(s: &[u8]) -> (proto: Option<u8>)
    ensures proto == if s.len() >= 20 && version4(s@) { Some(s@[9]) } else { None },
{
    if s.len() >= IPV4_MIN_HEADER_LEN && is_raw_ipv4(s) { Some(s[9]) } else { None }
}

pub open spec fn header_len(s: Seq<u8>) -> int
    recommends version4(s),
{
    4 * (s[0] - 0x40)
}

/// The kernel may leave total length unset in a local GSO super-packet.
/// A non-GSO packet can have trailing padding beyond the declared length.
pub open spec fn well_formed(s: Seq<u8>, gso: bool) -> bool {
    &&& s.len() >= 20
    &&& version4(s)
    &&& 20 <= header_len(s) <= s.len()
    &&& gso || header_len(s) <= word(s[2], s[3]) <= s.len()
}

pub open spec fn describes(ip: Ipv4, s: Seq<u8>, gso: bool) -> bool {
    &&& well_formed(s, gso)
    &&& ip.src == address(s, 12)
    &&& ip.dst == address(s, 16)
    &&& ip.proto == s[9]
    &&& ip.ihl == header_len(s)
    &&& ip.len == if gso { s.len() as int } else { word(s[2], s[3]) }
}

#[inline]
pub fn inspect(pkt: &[u8], gso: bool) -> (result: Option<Ipv4>)
    ensures
        result.is_some() == well_formed(pkt@, gso),
        result matches Some(ip) ==> {
            &&& describes(ip, pkt@, gso)
            &&& 20 <= ip.ihl <= 60
            &&& ip.ihl <= ip.len <= pkt.len()
            &&& !gso ==> ip.len <= 65535
        },
{
    if pkt.len() < IPV4_MIN_HEADER_LEN || !is_raw_ipv4(pkt) {
        return None;
    }
    let ihl = ((pkt[0] - 0x40) as usize) * 4;
    let len = if gso { pkt.len() } else { be16(pkt[2], pkt[3]) as usize };
    if ihl < IPV4_MIN_HEADER_LEN || len < ihl || len > pkt.len() {
        return None;
    }
    Some(Ipv4 { src: be32(pkt, 12), dst: be32(pkt, 16), proto: pkt[9], ihl, len })
}

pub open spec fn multicast(dst: u32) -> bool {
    0xe0000000 <= dst < 0xf0000000
}

pub open spec fn mesh_group(dst: u32, broadcast: u32) -> bool {
    dst == broadcast || dst == 0xffffffff
        || (multicast(dst) && dst != 0xe0000002 && dst != 0xe0000016)
}

#[inline]
pub fn is_group(dst: u32, broadcast: u32) -> (ok: bool)
    ensures ok == mesh_group(dst, broadcast),
{
    dst == broadcast || dst == u32::MAX
        || (dst >= 0xe0000000 && dst < 0xf0000000 && dst != 0xe0000002 && dst != 0xe0000016)
}

#[inline]
pub fn routable_multicast(dst: u32) -> (ok: bool)
    ensures ok == (multicast(dst) && dst >= 0xe0000100),
{
    dst >= 0xe0000100 && dst < 0xf0000000
}

} // verus!
