//! Zero-allocation IPv4 inspection and datagram fragmentation/reassembly.
//!
//! Raw IPv4 packets travel as-is in a QUIC datagram (first nibble `4`). Packets
//! larger than the current max datagram size are split into fragments whose
//! first byte is [`FRAG_MAGIC`] (`0xF1`, first nibble `0xF`, never valid IPv4).

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use ipnet::Ipv4Net;

pub use crate::transport::{
    fragment::{
        FRAG_HDR_LEN, FRAG_MAGIC, MAX_FRAGS, MAX_REASSEMBLED_PACKET_LEN, REASSEMBLY_CAPACITY,
    },
    ipv4::{
        IP_PROTO_IGMP, IP_PROTO_TCP, IP_PROTO_UDP, IPV4_MIN_HEADER_LEN,
        VIRTIO_NET_HDR_F_NEEDS_CSUM, VIRTIO_NET_HDR_GSO_NONE, VIRTIO_NET_HDR_GSO_TCPV4,
        VIRTIO_NET_HDR_GSO_UDP_L4, VNET_HDR_LEN, ipv4_proto, is_raw_ipv4,
    },
};
use crate::{
    VpnError,
    transport::{buffer, fragment, frame, ipv4, offload},
};

/// Minecraft Java Edition LAN world announcement multicast group.
pub const MINECRAFT_LAN_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 2, 60);
pub const REASSEMBLY_TTL: Duration = Duration::from_nanos(fragment::REASSEMBLY_TTL_NS as u64);

// The only implementations of the byte storage contracts in transport/buffer.rs.
impl buffer::Buffer for Bytes {
    #[inline]
    fn bytes(&self) -> &[u8] {
        self
    }

    fn from_vec(v: Vec<u8>) -> Self {
        Self::from(v)
    }

    #[inline]
    fn shared(&self, start: usize, end: usize) -> Self {
        self.slice(start..end)
    }

    #[inline]
    fn advance(&mut self, n: usize) {
        bytes::Buf::advance(self, n);
    }

    #[inline]
    fn split_prefix(&mut self, len: usize) -> Self {
        self.split_to(len)
    }
}

impl buffer::Slab<Bytes> for BytesMut {
    #[inline]
    fn bytes(&self) -> &[u8] {
        self
    }

    #[inline]
    fn reserve(&mut self, needed: usize, preferred: usize) {
        if self.capacity() - self.len() < needed {
            self.reserve(preferred);
        }
    }

    #[inline]
    fn append(&mut self, data: &[u8]) {
        self.extend_from_slice(data);
    }

    #[inline]
    fn take_after(&mut self, skip: usize) -> Bytes {
        bytes::Buf::advance(self, skip);
        self.split().freeze()
    }
}

#[inline]
fn addrs(ip: ipv4::Ipv4) -> (Ipv4Addr, Ipv4Addr) {
    (ip.src.into(), ip.dst.into())
}

/// Accepts IPv4 options and trailing padding, but not a truncated packet.
#[inline]
pub fn parse_ipv4_addrs(pkt: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    ipv4::inspect(pkt, false).map(addrs)
}

/// Broadcasts and multicast destinations eligible for mesh discovery.
#[inline]
pub fn is_mesh_group_dst(dst: Ipv4Addr, subnet: Ipv4Net) -> bool {
    ipv4::is_group(dst.into(), subnet.broadcast().into())
}

/// Multicast outside the link-local control block.
#[inline]
pub fn is_routable_multicast(dst: Ipv4Addr) -> bool {
    ipv4::routable_multicast(dst.into())
}

/// Rewrite the destination and update the IPv4 and nonzero UDP checksums.
pub fn rewrite_ipv4_dst(pkt: &[u8], new_dst: Ipv4Addr) -> Option<Bytes> {
    offload::rewrite_ipv4_dst(pkt, new_dst.octets())
}

/// Check peer-supplied VNET metadata before delivery to an offload device.
pub fn validate_vnet_ipv4(frame: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    frame::validate_vnet_ipv4(frame).map(addrs)
}

/// A local GSO super-packet may not have a finalized IPv4 total length.
pub fn parse_vnet_ipv4_addrs(frame: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    ipv4::inspect(frame::strip_vnet(frame), true).map(addrs)
}

/// Finalize checksums and expand a local VNET frame into plain IPv4 packets.
pub fn split_vnet_to_ip(frame: &Bytes, out: &mut Vec<Bytes>) {
    offload::split_vnet_to_ip(frame, out);
}

/// Append a single allocation's worth of fragments, or leave `out` untouched.
/// Packets exceeding the receiver's reassembly limit cannot be fragmented.
pub fn fragment_packet(
    pkt: &[u8],
    max_datagram_size: usize,
    msg_id: u16,
    out: &mut Vec<Bytes>,
) -> Result<(), VpnError> {
    use fragment::FragmentError::*;
    fragment::fragment_packet(pkt, max_datagram_size, msg_id, out).map_err(|error| {
        VpnError::Packet(match error {
            DatagramTooSmall => {
                format!("max datagram size {max_datagram_size} too small to fragment")
            }
            Empty => "cannot fragment empty packet".into(),
            PacketTooLarge => {
                format!("packet exceeds {MAX_REASSEMBLED_PACKET_LEN}-byte reassembly limit")
            }
            TooMany(n) => format!(
                "packet of {} bytes needs {n} fragments (max {MAX_FRAGS})",
                pkt.len()
            ),
            Fits => "packet fits in one datagram".into(),
        })
    })
}

/// Per-connection fragment table. The first arrival establishes the clock origin.
pub struct ReassemblyTable {
    table: fragment::ReassemblyTable<Bytes>,
    epoch: Option<Instant>,
}

impl Default for ReassemblyTable {
    fn default() -> Self {
        Self::new()
    }
}

impl ReassemblyTable {
    pub fn new() -> Self {
        Self {
            table: fragment::ReassemblyTable::new(),
            epoch: None,
        }
    }

    pub fn len(&self) -> usize {
        self.table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Returns the ordered payload once the last missing fragment arrives.
    pub fn insert(&mut self, datagram: &Bytes, now: Instant) -> Option<Bytes> {
        let age = now.saturating_duration_since(*self.epoch.get_or_insert(now));
        self.table.insert(datagram, age.as_nanos())
    }
}

/// Build a test datagram. Returns an empty vector for an unrepresentable payload.
pub fn build_ipv4_udp(src: Ipv4Addr, dst: Ipv4Addr, payload: &[u8]) -> Vec<u8> {
    build_ipv4_udp_ports(src, dst, 4000, 4001, payload, false)
}

/// Build a UDP packet with optional RFC 768 checksum. Payloads larger than
/// 65,507 bytes cannot fit in IPv4 and return an empty vector.
pub fn build_ipv4_udp_ports(
    src: Ipv4Addr,
    dst: Ipv4Addr,
    sport: u16,
    dport: u16,
    payload: &[u8],
    with_udp_checksum: bool,
) -> Vec<u8> {
    offload::build_ipv4_udp_ports(
        src.octets(),
        dst.octets(),
        sport,
        dport,
        payload,
        with_udp_checksum,
    )
}

#[cfg(test)]
mod tests {
    use crate::transport::checksum::{
        fold_checksum, internet_checksum_sum, transport_checksum_ipv4,
    };

    const ALL_ROUTERS_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 2);
    const IGMPV3_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 22);
    use super::*;

    const A: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 1);
    const B: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 2);

    fn pkt(len: usize) -> Vec<u8> {
        let payload: Vec<u8> = (0..len - 28).map(|i| (i * 7 + 3) as u8).collect();
        build_ipv4_udp(A, B, &payload)
    }

    #[test]
    fn parses_valid_headers() {
        let p = pkt(100);
        assert_eq!(parse_ipv4_addrs(&p), Some((A, B)));
        // 24-byte header with options.
        let mut q = p.clone();
        q[0] = 0x46;
        q.splice(20..20, [1, 1, 1, 1]);
        let total = q.len() as u16;
        q[2..4].copy_from_slice(&total.to_be_bytes());
        assert_eq!(parse_ipv4_addrs(&q), Some((A, B)));
        // Trailing bytes beyond total_len are tolerated.
        let mut r = p.clone();
        r.extend_from_slice(&[0; 4]);
        assert_eq!(parse_ipv4_addrs(&r), Some((A, B)));
    }

    #[test]
    fn rejects_malformed_headers() {
        for n in 0..IPV4_MIN_HEADER_LEN {
            assert_eq!(ipv4_proto(&[0x45; IPV4_MIN_HEADER_LEN][..n]), None);
        }
        let p = pkt(100);
        assert_eq!(parse_ipv4_addrs(&p[..19]), None);
        assert_eq!(parse_ipv4_addrs(&p[..50]), None, "total_len > len");
        let mut v6 = p.clone();
        v6[0] = 0x60;
        assert_eq!(parse_ipv4_addrs(&v6), None);
        let mut small_ihl = p.clone();
        small_ihl[0] = 0x44;
        assert_eq!(parse_ipv4_addrs(&small_ihl), None);
        let mut big_ihl = p[..24].to_vec();
        big_ihl[0] = 0x4f;
        assert_eq!(parse_ipv4_addrs(&big_ihl), None);
        let mut short_total = p.clone();
        short_total[2..4].copy_from_slice(&10u16.to_be_bytes());
        assert_eq!(parse_ipv4_addrs(&short_total), None);
        assert!(!is_raw_ipv4(&[]));
        assert!(!is_raw_ipv4(&[FRAG_MAGIC]));
        assert!(is_raw_ipv4(&p));
    }

    fn frags(p: &[u8], max: usize, id: u16) -> Vec<Bytes> {
        let mut out = Vec::new();
        fragment_packet(p, max, id, &mut out).unwrap();
        out
    }

    #[test]
    fn eight_fragments_at_the_receiver_limit() {
        let packet = pkt(MAX_REASSEMBLED_PACKET_LEN);
        let mut wire = frags(&packet, 1157, 0xffff);
        assert_eq!(wire.len(), 8);
        let before = wire.clone();
        assert!(fragment_packet(&pkt(MAX_REASSEMBLED_PACKET_LEN + 1), 1200, 1, &mut wire).is_err());
        assert_eq!(wire, before);
        let mut table = ReassemblyTable::new();
        let now = Instant::now();
        for part in wire[1..].iter().rev() {
            assert!(table.insert(part, now).is_none());
        }
        let result = table.insert(&wire[0], now + REASSEMBLY_TTL);
        assert_eq!(result.as_deref(), Some(packet.as_slice()));
    }

    #[test]
    fn udp_payload_must_fit_the_length_field() {
        let p = build_ipv4_udp_ports(A, B, 7, 9, &[1; 65507], true);
        assert_eq!(p.len(), 65535);
        assert_eq!(transport_checksum_ipv4(&p, 20, IP_PROTO_UDP), 0);
        assert!(build_ipv4_udp(A, B, &[1; 65508]).is_empty());
    }

    #[test]
    fn fragment_roundtrip_sizes() {
        let now = Instant::now();
        for (i, size) in [1200usize, 1280, 1500, 4096].into_iter().enumerate() {
            let p = pkt(size);
            let fs = frags(&p, 600, i as u16);
            assert!(fs.len() >= 2);
            assert!(fs.iter().all(|f| f.len() <= 600 && f[0] == FRAG_MAGIC));
            let mut t = ReassemblyTable::new();
            let mut result = None;
            for f in &fs {
                assert!(result.is_none());
                result = t.insert(f, now);
            }
            assert_eq!(result.as_deref(), Some(&p[..]));
            assert!(t.is_empty());
        }
    }

    #[test]
    fn out_of_order_and_duplicates() {
        let now = Instant::now();
        let p = pkt(1400);
        let fs = frags(&p, 400, 9);
        assert_eq!(fs.len(), 4);
        let mut t = ReassemblyTable::new();
        assert!(t.insert(&fs[3], now).is_none());
        assert!(t.insert(&fs[3], now).is_none(), "duplicate ignored");
        assert!(t.insert(&fs[0], now).is_none());
        assert!(t.insert(&fs[2], now).is_none());
        assert!(t.insert(&fs[0], now).is_none());
        assert_eq!(t.insert(&fs[1], now).as_deref(), Some(&p[..]));
    }

    #[test]
    fn ttl_expiry_discards_partial() {
        let now = Instant::now();
        let p = pkt(1000);
        let fs = frags(&p, 400, 1);
        let mut t = ReassemblyTable::new();
        assert!(t.insert(&fs[0], now).is_none());
        let later = now + REASSEMBLY_TTL + Duration::from_millis(1);
        assert!(t.insert(&fs[1], later).is_none());
        assert!(
            t.insert(&fs[2], later).is_none(),
            "first fragment was expired"
        );
        assert!(t.insert(&fs[0], later).is_some());
    }

    #[test]
    fn capacity_eviction() {
        let now = Instant::now();
        let p = pkt(1000);
        let mut t = ReassemblyTable::new();
        for id in 0..(REASSEMBLY_CAPACITY as u16 + 10) {
            let fs = frags(&p, 400, id);
            t.insert(&fs[0], now + Duration::from_millis(id as u64));
            assert!(t.len() <= REASSEMBLY_CAPACITY);
        }
        // The newest entries survive and still complete.
        let id = REASSEMBLY_CAPACITY as u16 + 9;
        let fs = frags(&p, 400, id);
        assert!(t.insert(&fs[1], now).is_none());
        assert_eq!(t.insert(&fs[2], now).as_deref(), Some(&p[..]));
        // The oldest were evicted.
        let fs = frags(&p, 400, 0);
        assert!(t.insert(&fs[1], now).is_none());
        assert!(t.insert(&fs[2], now).is_none());
    }

    #[test]
    fn malformed_fragments() {
        let now = Instant::now();
        let mut t = ReassemblyTable::new();
        let b = |v: &[u8]| Bytes::copy_from_slice(v);
        assert!(
            t.insert(&b(&[FRAG_MAGIC, 0, 1, 0, 2]), now).is_none(),
            "no payload"
        );
        assert!(
            t.insert(&b(&[FRAG_MAGIC, 0, 1, 0, 1, 9]), now).is_none(),
            "count 1"
        );
        assert!(
            t.insert(&b(&[FRAG_MAGIC, 0, 1, 0, 9, 9]), now).is_none(),
            "count 9"
        );
        assert!(
            t.insert(&b(&[FRAG_MAGIC, 0, 1, 2, 2, 9]), now).is_none(),
            "idx>=count"
        );
        assert!(
            t.insert(&b(&[0x45, 0, 1, 0, 2, 9]), now).is_none(),
            "bad magic"
        );
        assert!(t.is_empty());
        let mut out = Vec::new();
        assert!(fragment_packet(&pkt(100), FRAG_HDR_LEN, 0, &mut out).is_err());
        assert!(fragment_packet(&[], 100, 0, &mut out).is_err());
        assert!(fragment_packet(&pkt(4096), 100, 0, &mut out).is_err());
        assert!(
            fragment_packet(&pkt(100), 200, 0, &mut out).is_err(),
            "a fitting packet must not become a 1-fragment datagram"
        );
        // Oversized reassembly is rejected.
        let big = vec![0u8; 2000];
        let mut over = vec![FRAG_MAGIC, 0, 7, 0, 8];
        over.extend_from_slice(&big);
        for idx in 0..8u8 {
            over[3] = idx;
            assert!(t.insert(&b(&over), now).is_none());
        }
        // Count mismatch resets the entry instead of mixing packets.
        let fs4 = frags(&pkt(1400), 400, 3);
        let fs2 = frags(&pkt(700), 400, 3);
        assert!(t.insert(&fs4[0], now).is_none());
        assert!(t.insert(&fs2[0], now).is_none());
        assert!(t.insert(&fs2[1], now).is_some());
    }

    #[test]
    fn mesh_group_dst_classifies_minecraft_and_broadcasts() {
        let subnet: Ipv4Net = "10.100.0.0/16".parse().unwrap();
        assert!(is_mesh_group_dst(MINECRAFT_LAN_MULTICAST, subnet));
        assert!(is_routable_multicast(MINECRAFT_LAN_MULTICAST));
        assert!(is_mesh_group_dst(Ipv4Addr::BROADCAST, subnet));
        assert!(is_mesh_group_dst(Ipv4Addr::new(10, 100, 255, 255), subnet));
        assert!(is_mesh_group_dst(Ipv4Addr::new(224, 0, 0, 251), subnet));
        assert!(!is_routable_multicast(Ipv4Addr::new(224, 0, 0, 251)));
        assert!(!is_mesh_group_dst(ALL_ROUTERS_MULTICAST, subnet));
        assert!(!is_mesh_group_dst(IGMPV3_MULTICAST, subnet));
        assert!(!is_mesh_group_dst(Ipv4Addr::new(10, 100, 1, 5), subnet));
    }

    #[test]
    fn rewrite_ipv4_dst_updates_ip_and_udp_checksums_exactly() {
        let src = Ipv4Addr::new(10, 100, 1, 5);
        let new_dst = Ipv4Addr::new(10, 100, 4, 12);
        for payload in [
            &b"[MOTD]Alice World[/MOTD][AD]41234[/AD]"[..], // even length
            &b"[MOTD]Odd![/MOTD][AD]25565[/AD]"[..],        // odd length
            &b""[..],
        ] {
            let orig =
                build_ipv4_udp_ports(src, MINECRAFT_LAN_MULTICAST, 51234, 4445, payload, true);
            let rewritten = rewrite_ipv4_dst(&orig, new_dst).unwrap();
            let expected = build_ipv4_udp_ports(src, new_dst, 51234, 4445, payload, true);
            assert_eq!(&rewritten[..], &expected[..]);
        }
        // Zero UDP checksum stays zero.
        let no_csum = build_ipv4_udp_ports(src, Ipv4Addr::BROADCAST, 1234, 19132, b"ping", false);
        let rewritten = rewrite_ipv4_dst(&no_csum, new_dst).unwrap();
        assert_eq!(&rewritten[26..28], &[0, 0]);
        assert_eq!(parse_ipv4_addrs(&rewritten), Some((src, new_dst)));
    }

    #[test]
    fn validate_vnet_and_split_tcp_gso() {
        let src = Ipv4Addr::new(10, 100, 0, 1);
        let dst = Ipv4Addr::new(10, 100, 0, 2);
        let payload: Vec<u8> = (0..3000).map(|i| (i * 17) as u8).collect();
        let ip_len = 40 + payload.len();
        let mut frame = vec![0u8; VNET_HDR_LEN + ip_len];
        // VirtioNetHdr: NEEDS_CSUM | GSO_TCPV4, hdr_len=40, gso_size=1200, csum_start=20, csum_offset=16
        frame[0] = VIRTIO_NET_HDR_F_NEEDS_CSUM;
        frame[1] = VIRTIO_NET_HDR_GSO_TCPV4;
        frame[2..4].copy_from_slice(&40u16.to_le_bytes());
        frame[4..6].copy_from_slice(&1200u16.to_le_bytes());
        frame[6..8].copy_from_slice(&20u16.to_le_bytes());
        frame[8..10].copy_from_slice(&16u16.to_le_bytes());

        let pkt = &mut frame[VNET_HDR_LEN..];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&(ip_len as u16).to_be_bytes());
        pkt[4..6].copy_from_slice(&100u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = IP_PROTO_TCP;
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        // TCP header
        pkt[20..22].copy_from_slice(&40000u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&5001u16.to_be_bytes());
        pkt[24..28].copy_from_slice(&1000u32.to_be_bytes());
        pkt[32] = 5 << 4;
        pkt[33] = 0x19; // FIN | PSH | ACK
        pkt[40..].copy_from_slice(&payload);

        assert_eq!(validate_vnet_ipv4(&frame), Some((src, dst)));

        // Reject unknown flags and tiny gso_size.
        let mut bad = frame.clone();
        bad[0] = 0x80;
        assert!(validate_vnet_ipv4(&bad).is_none());
        let mut bad_mss = frame.clone();
        bad_mss[4..6].copy_from_slice(&16u16.to_le_bytes());
        assert!(validate_vnet_ipv4(&bad_mss).is_none());

        // Split into 3 segments: 1200 + 1200 + 600.
        let mut segs = Vec::new();
        split_vnet_to_ip(&Bytes::from(frame), &mut segs);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].len(), 40 + 1200);
        assert_eq!(segs[1].len(), 40 + 1200);
        assert_eq!(segs[2].len(), 40 + 600);
        // FIN/PSH cleared on first two, preserved on last.
        assert_eq!(segs[0][33], 0x10);
        assert_eq!(segs[1][33], 0x10);
        assert_eq!(segs[2][33], 0x19);
        // Sequence numbers advance by 1200.
        assert_eq!(
            u32::from_be_bytes(segs[0][24..28].try_into().unwrap()),
            1000
        );
        assert_eq!(
            u32::from_be_bytes(segs[1][24..28].try_into().unwrap()),
            2200
        );
        assert_eq!(
            u32::from_be_bytes(segs[2][24..28].try_into().unwrap()),
            3400
        );
        // Valid IPv4 + TCP checksums on every segment.
        for s in &segs {
            assert_eq!(parse_ipv4_addrs(s), Some((src, dst)));
            assert_eq!(fold_checksum(internet_checksum_sum(&s[..20])), 0);
            assert_eq!(transport_checksum_ipv4(s, 20, IP_PROTO_TCP), 0);
        }
    }
}
