//! Zero-allocation IPv4 inspection and datagram fragmentation/reassembly.
//!
//! Raw IPv4 packets travel as-is in a QUIC datagram (first nibble `4`). Packets
//! larger than the current max datagram size are split into fragments whose
//! first byte is [`FRAG_MAGIC`] (`0xF1`, first nibble `0xF`, never valid IPv4).

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use bytes::{BufMut, Bytes, BytesMut};
use ipnet::Ipv4Net;
use rustc_hash::FxHashMap;

use crate::VpnError;

pub const IPV4_MIN_HEADER_LEN: usize = 20;
pub const IP_PROTO_IGMP: u8 = 2;
pub const IP_PROTO_UDP: u8 = 17;
pub const IP_PROTO_TCP: u8 = 6;
pub const VNET_HDR_LEN: usize = 10;
pub const VIRTIO_NET_HDR_F_NEEDS_CSUM: u8 = 1;
pub const VIRTIO_NET_HDR_GSO_NONE: u8 = 0;
pub const VIRTIO_NET_HDR_GSO_TCPV4: u8 = 1;
pub const VIRTIO_NET_HDR_GSO_UDP_L4: u8 = 5;
/// Minecraft Java Edition LAN world announcement multicast group (`224.0.2.60:4445`).
pub const MINECRAFT_LAN_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 2, 60);
const ALL_ROUTERS_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 2);
const IGMPV3_MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 22);

pub const FRAG_MAGIC: u8 = 0xF1;
pub const FRAG_HDR_LEN: usize = 5;
pub const MAX_FRAGS: usize = 8;
pub const REASSEMBLY_CAPACITY: usize = 64;
pub const REASSEMBLY_TTL: Duration = Duration::from_secs(2);
pub const MAX_REASSEMBLED_PACKET_LEN: usize = 9216;

/// Returns `(src, dst)` of a well-formed IPv4 packet.
#[inline]
pub fn parse_ipv4_addrs(pkt: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    if pkt.len() < IPV4_MIN_HEADER_LEN || pkt[0] >> 4 != 4 {
        return None;
    }
    let ihl_bytes = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl_bytes < IPV4_MIN_HEADER_LEN || pkt.len() < ihl_bytes {
        return None;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < ihl_bytes || total_len > pkt.len() {
        return None;
    }
    let src = Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]);
    let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
    Some((src, dst))
}

#[inline]
pub fn is_raw_ipv4(datagram: &[u8]) -> bool {
    !datagram.is_empty() && datagram[0] >> 4 == 4
}

/// IPv4 protocol number (`pkt[9]`) for a validated IPv4 packet.
#[inline]
pub fn ipv4_proto(pkt: &[u8]) -> Option<u8> {
    (pkt.len() >= IPV4_MIN_HEADER_LEN && pkt[0] >> 4 == 4).then_some(pkt[9])
}

/// Destinations replicated across connected mesh peers for LAN discovery:
/// subnet broadcast, limited broadcast (`255.255.255.255`), and IPv4 multicast
/// excluding router/IGMP control groups (`224.0.0.2`, `224.0.0.22`).
#[inline]
pub fn is_mesh_group_dst(dst: Ipv4Addr, subnet: Ipv4Net) -> bool {
    dst == subnet.broadcast()
        || dst.is_broadcast()
        || (dst.is_multicast() && dst != ALL_ROUTERS_MULTICAST && dst != IGMPV3_MULTICAST)
}

/// IPv4 multicast outside the `224.0.0.0/24` link-local control block (e.g.
/// Minecraft LAN `224.0.2.60`, SSDP `239.255.255.250`, game/app multicast).
#[inline]
pub fn is_routable_multicast(dst: Ipv4Addr) -> bool {
    if !dst.is_multicast() {
        return false;
    }
    let [a, b, c, _] = dst.octets();
    !(a == 224 && b == 0 && c == 0)
}

/// Returns a copy of IPv4 packet `pkt` with its destination rewritten to
/// `new_dst`, updating the IPv4 header checksum and (for unfragmented UDP with
/// a non-zero checksum) incrementally updating the UDP checksum per RFC 1624.
pub fn rewrite_ipv4_dst(pkt: &[u8], new_dst: Ipv4Addr) -> Option<Bytes> {
    if pkt.len() < IPV4_MIN_HEADER_LEN || pkt[0] >> 4 != 4 {
        return None;
    }
    let ihl = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl < IPV4_MIN_HEADER_LEN || pkt.len() < ihl {
        return None;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < ihl || total_len > pkt.len() {
        return None;
    }
    let mut out = pkt[..total_len].to_vec();
    let old_dst = [out[16], out[17], out[18], out[19]];
    let new_octets = new_dst.octets();
    out[16..20].copy_from_slice(&new_octets);

    // Recompute IPv4 header checksum.
    out[10] = 0;
    out[11] = 0;
    let mut sum: u32 = 0;
    for w in out[..ihl].as_chunks::<2>().0 {
        sum += u16::from_be_bytes(*w) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    out[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());

    // Update UDP checksum incrementally when non-zero and at fragment offset 0.
    let frag_off = u16::from_be_bytes([out[6], out[7]]) & 0x1fff;
    if out[9] == IP_PROTO_UDP && frag_off == 0 && total_len >= ihl + 8 {
        let old_csum = u16::from_be_bytes([out[ihl + 6], out[ihl + 7]]);
        if old_csum != 0 {
            let next = update_csum_ipv4_addr(old_csum, old_dst, new_octets);
            let udp_csum = if next == 0 { 0xffff } else { next };
            out[ihl + 6..ihl + 8].copy_from_slice(&udp_csum.to_be_bytes());
        }
    }
    Some(Bytes::from(out))
}

#[inline]
fn update_csum_ipv4_addr(old_csum: u16, old: [u8; 4], new: [u8; 4]) -> u16 {
    let mut sum = u32::from(!old_csum);
    sum += u32::from(!u16::from_be_bytes([old[0], old[1]]));
    sum += u32::from(!u16::from_be_bytes([old[2], old[3]]));
    sum += u32::from(u16::from_be_bytes([new[0], new[1]]));
    sum += u32::from(u16::from_be_bytes([new[2], new[3]]));
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Validates a Linux `IFF_VNET_HDR` frame (`[10-byte virtio_net_hdr | IPv4 packet]`)
/// received from a peer before delivering it directly to a vnet-enabled TUN device.
/// Returns the IPv4 `(src, dst)` addresses on success.
#[inline]
pub fn validate_vnet_ipv4(frame: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    if frame.len() < VNET_HDR_LEN + IPV4_MIN_HEADER_LEN {
        return None;
    }
    let flags = frame[0];
    let gso_type = frame[1];
    if flags & !VIRTIO_NET_HDR_F_NEEDS_CSUM != 0 {
        return None;
    }
    if gso_type != VIRTIO_NET_HDR_GSO_NONE && gso_type != VIRTIO_NET_HDR_GSO_TCPV4 {
        return None;
    }
    let hdr_len = u16::from_le_bytes([frame[2], frame[3]]) as usize;
    let gso_size = u16::from_le_bytes([frame[4], frame[5]]) as usize;
    let csum_start = u16::from_le_bytes([frame[6], frame[7]]) as usize;
    let csum_offset = u16::from_le_bytes([frame[8], frame[9]]) as usize;

    let pkt = &frame[VNET_HDR_LEN..];
    if pkt[0] >> 4 != 4 {
        return None;
    }
    let ihl = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl < IPV4_MIN_HEADER_LEN || pkt.len() < ihl {
        return None;
    }
    if hdr_len > pkt.len() {
        return None;
    }
    if flags & VIRTIO_NET_HDR_F_NEEDS_CSUM != 0
        && csum_start.checked_add(csum_offset)?.checked_add(2)? > pkt.len()
    {
        return None;
    }
    if gso_type == VIRTIO_NET_HDR_GSO_NONE {
        let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
        if total_len < ihl || total_len > pkt.len() {
            return None;
        }
    } else {
        // TCPv4 GSO: require sane MSS and complete TCP header.
        if pkt[9] != IP_PROTO_TCP || gso_size < 64 || pkt.len() < ihl + 20 {
            return None;
        }
        let tcp_hdr_len = ((pkt[ihl + 12] >> 4) as usize) * 4;
        if !(20..=60).contains(&tcp_hdr_len) || pkt.len() < ihl + tcp_hdr_len {
            return None;
        }
    }
    let src = Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]);
    let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
    Some((src, dst))
}

/// Parses `(src, dst)` of an IPv4 packet inside a local Linux `IFF_VNET_HDR` frame
/// (which may be a GSO super-packet whose IPv4 `total_len` is 0 or equals `pkt.len()`).
#[inline]
pub fn parse_vnet_ipv4_addrs(frame: &[u8]) -> Option<(Ipv4Addr, Ipv4Addr)> {
    if frame.len() < VNET_HDR_LEN + IPV4_MIN_HEADER_LEN {
        return None;
    }
    let pkt = &frame[VNET_HDR_LEN..];
    if pkt[0] >> 4 != 4 {
        return None;
    }
    let ihl = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl < IPV4_MIN_HEADER_LEN || pkt.len() < ihl {
        return None;
    }
    let src = Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]);
    let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
    Some((src, dst))
}

#[inline]
fn internet_checksum_sum(data: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    let (chunks, rem) = data.as_chunks::<2>();
    for w in chunks {
        sum += u16::from_be_bytes(*w) as u32;
    }
    if let Some(&last) = rem.first() {
        sum += (u16::from(last) << 8) as u32;
    }
    sum
}

#[inline]
fn fold_checksum(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn set_ipv4_checksum(pkt: &mut [u8], ihl: usize) {
    pkt[10] = 0;
    pkt[11] = 0;
    let csum = fold_checksum(internet_checksum_sum(&pkt[..ihl]));
    pkt[10..12].copy_from_slice(&csum.to_be_bytes());
}

fn transport_checksum_ipv4(pkt: &[u8], ihl: usize, proto: u8) -> u16 {
    let payload = &pkt[ihl..];
    let mut sum: u32 = 0;
    sum += u16::from_be_bytes([pkt[12], pkt[13]]) as u32;
    sum += u16::from_be_bytes([pkt[14], pkt[15]]) as u32;
    sum += u16::from_be_bytes([pkt[16], pkt[17]]) as u32;
    sum += u16::from_be_bytes([pkt[18], pkt[19]]) as u32;
    sum += u32::from(proto);
    sum += payload.len() as u32;
    sum += internet_checksum_sum(payload);
    fold_checksum(sum)
}

/// Converts a Linux `IFF_VNET_HDR` frame into one or more plain IPv4 packets
/// with finalized checksums (splitting TCPv4/UDP_L4 GSO super-packets when needed).
pub fn split_vnet_to_ip(frame: &Bytes, out: &mut Vec<Bytes>) {
    if frame.len() < VNET_HDR_LEN + IPV4_MIN_HEADER_LEN {
        return;
    }
    let flags = frame[0];
    let gso_type = frame[1];
    let gso_size = u16::from_le_bytes([frame[4], frame[5]]) as usize;
    let csum_start = u16::from_le_bytes([frame[6], frame[7]]) as usize;
    let csum_offset = u16::from_le_bytes([frame[8], frame[9]]) as usize;
    let pkt = &frame[VNET_HDR_LEN..];
    if pkt[0] >> 4 != 4 {
        return;
    }
    let ihl = ((pkt[0] & 0x0F) as usize) * 4;
    if ihl < IPV4_MIN_HEADER_LEN || pkt.len() < ihl {
        return;
    }

    if gso_type == VIRTIO_NET_HDR_GSO_NONE {
        if flags & VIRTIO_NET_HDR_F_NEEDS_CSUM == 0 {
            // Zero-copy slice past the 10-byte virtio header.
            out.push(frame.slice(VNET_HDR_LEN..));
            return;
        }
        let mut buf = pkt.to_vec();
        if let Some(pos) = csum_start.checked_add(csum_offset)
            && pos + 2 <= buf.len()
        {
            // Kernel pre-populates buf[pos..pos+2] with the ones'-complement
            // pseudo-header sum; folding over [csum_start..] completes it.
            let csum = fold_checksum(internet_checksum_sum(&buf[csum_start..]));
            let csum = if buf[9] == IP_PROTO_UDP && csum == 0 {
                0xffff
            } else {
                csum
            };
            buf[pos..pos + 2].copy_from_slice(&csum.to_be_bytes());
        }
        out.push(Bytes::from(buf));
        return;
    }

    if gso_size == 0 {
        return;
    }
    let proto = pkt[9];
    if gso_type == VIRTIO_NET_HDR_GSO_TCPV4 && proto == IP_PROTO_TCP {
        if pkt.len() < ihl + 20 {
            return;
        }
        let tcp_hdr_len = ((pkt[ihl + 12] >> 4) as usize) * 4;
        let hdr_len = ihl + tcp_hdr_len;
        if !(20..=60).contains(&tcp_hdr_len) || pkt.len() < hdr_len {
            return;
        }
        let payload = &pkt[hdr_len..];
        let base_ip_id = u16::from_be_bytes([pkt[4], pkt[5]]);
        let base_seq = u32::from_be_bytes([pkt[ihl + 4], pkt[ihl + 5], pkt[ihl + 6], pkt[ihl + 7]]);
        let n_chunks = payload.len().div_ceil(gso_size).max(1);
        let mut slab = BytesMut::with_capacity(n_chunks * hdr_len + payload.len());
        for (idx, chunk) in payload.chunks(gso_size).enumerate() {
            let seg_len = hdr_len + chunk.len();
            let start = slab.len();
            slab.put_slice(&pkt[..hdr_len]);
            slab.put_slice(chunk);
            let seg = &mut slab[start..start + seg_len];
            seg[2..4].copy_from_slice(&(seg_len as u16).to_be_bytes());
            seg[4..6].copy_from_slice(&base_ip_id.wrapping_add(idx as u16).to_be_bytes());
            set_ipv4_checksum(seg, ihl);
            let seq = base_seq.wrapping_add((idx * gso_size) as u32);
            seg[ihl + 4..ihl + 8].copy_from_slice(&seq.to_be_bytes());
            // Clear FIN (0x01) and PSH (0x08) on non-final segments.
            if idx + 1 < n_chunks {
                seg[ihl + 13] &= !(0x01 | 0x08);
            }
            seg[ihl + 16] = 0;
            seg[ihl + 17] = 0;
            let tcp_csum = transport_checksum_ipv4(seg, ihl, IP_PROTO_TCP);
            seg[ihl + 16..ihl + 18].copy_from_slice(&tcp_csum.to_be_bytes());
        }
        let frozen = slab.freeze();
        let mut off = 0;
        for chunk in payload.chunks(gso_size) {
            let seg_len = hdr_len + chunk.len();
            out.push(frozen.slice(off..off + seg_len));
            off += seg_len;
        }
    } else if gso_type == VIRTIO_NET_HDR_GSO_UDP_L4 && proto == IP_PROTO_UDP {
        let hdr_len = ihl + 8;
        if pkt.len() < hdr_len {
            return;
        }
        let payload = &pkt[hdr_len..];
        let base_ip_id = u16::from_be_bytes([pkt[4], pkt[5]]);
        let n_chunks = payload.len().div_ceil(gso_size).max(1);
        let mut slab = BytesMut::with_capacity(n_chunks * hdr_len + payload.len());
        for (idx, chunk) in payload.chunks(gso_size).enumerate() {
            let seg_len = hdr_len + chunk.len();
            let udp_len = (8 + chunk.len()) as u16;
            let start = slab.len();
            slab.put_slice(&pkt[..hdr_len]);
            slab.put_slice(chunk);
            let seg = &mut slab[start..start + seg_len];
            seg[2..4].copy_from_slice(&(seg_len as u16).to_be_bytes());
            seg[4..6].copy_from_slice(&base_ip_id.wrapping_add(idx as u16).to_be_bytes());
            set_ipv4_checksum(seg, ihl);
            seg[ihl + 4..ihl + 6].copy_from_slice(&udp_len.to_be_bytes());
            seg[ihl + 6] = 0;
            seg[ihl + 7] = 0;
            let udp_csum = transport_checksum_ipv4(seg, ihl, IP_PROTO_UDP);
            let udp_csum = if udp_csum == 0 { 0xffff } else { udp_csum };
            seg[ihl + 6..ihl + 8].copy_from_slice(&udp_csum.to_be_bytes());
        }
        let frozen = slab.freeze();
        let mut off = 0;
        for chunk in payload.chunks(gso_size) {
            let seg_len = hdr_len + chunk.len();
            out.push(frozen.slice(off..off + seg_len));
            off += seg_len;
        }
    }
}
/// Splits `pkt` into `[0xF1, id_hi, id_lo, idx, count] ++ chunk` fragments that
/// each fit in `max_datagram_size`. All fragments share one allocation.
pub fn fragment_packet(
    pkt: &[u8],
    max_datagram_size: usize,
    msg_id: u16,
    out: &mut Vec<Bytes>,
) -> Result<(), VpnError> {
    if max_datagram_size <= FRAG_HDR_LEN {
        return Err(VpnError::Packet(format!(
            "max datagram size {max_datagram_size} too small to fragment"
        )));
    }
    if pkt.is_empty() {
        return Err(VpnError::Packet("cannot fragment empty packet".into()));
    }
    let max_payload = max_datagram_size - FRAG_HDR_LEN;
    let frag_count = pkt.len().div_ceil(max_payload);
    if frag_count > MAX_FRAGS {
        return Err(VpnError::Packet(format!(
            "packet of {} bytes needs {frag_count} fragments (max {MAX_FRAGS})",
            pkt.len()
        )));
    }
    if frag_count < 2 {
        // The receiver only reassembles 2..=MAX_FRAGS; a fitting packet must
        // travel unfragmented.
        return Err(VpnError::Packet("packet fits in one datagram".into()));
    }
    let mut buf = BytesMut::with_capacity(pkt.len() + frag_count * FRAG_HDR_LEN);
    let [id_hi, id_lo] = msg_id.to_be_bytes();
    for (idx, chunk) in pkt.chunks(max_payload).enumerate() {
        buf.put_slice(&[FRAG_MAGIC, id_hi, id_lo, idx as u8, frag_count as u8]);
        buf.put_slice(chunk);
    }
    let all = buf.freeze();
    let mut start = 0;
    for chunk in pkt.chunks(max_payload) {
        let end = start + FRAG_HDR_LEN + chunk.len();
        out.push(all.slice(start..end));
        start = end;
    }
    Ok(())
}

struct ReassemblyEntry {
    created: Instant,
    frag_count: u8,
    received_mask: u8,
    total_len: usize,
    parts: [Bytes; MAX_FRAGS],
}

/// Per-connection fragment reassembly; owned by a single RX task (no locking).
pub struct ReassemblyTable {
    entries: FxHashMap<u16, ReassemblyEntry>,
}

impl Default for ReassemblyTable {
    fn default() -> Self {
        Self::new()
    }
}

impl ReassemblyTable {
    pub fn new() -> Self {
        Self {
            entries: FxHashMap::with_capacity_and_hasher(REASSEMBLY_CAPACITY, Default::default()),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn make_room(&mut self, now: Instant) {
        if self.entries.len() < REASSEMBLY_CAPACITY {
            return;
        }
        self.entries
            .retain(|_, e| now.saturating_duration_since(e.created) <= REASSEMBLY_TTL);
        if self.entries.len() >= REASSEMBLY_CAPACITY
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.created)
                .map(|(k, _)| *k)
        {
            self.entries.remove(&oldest);
        }
    }

    /// Feeds one fragment datagram. Returns the reassembled packet once every
    /// fragment arrived. Malformed, duplicate or oversized input is dropped.
    /// Fragment payloads are kept as zero-copy slices of `datagram`.
    pub fn insert(&mut self, datagram: &Bytes, now: Instant) -> Option<Bytes> {
        if datagram.len() <= FRAG_HDR_LEN || datagram[0] != FRAG_MAGIC {
            return None;
        }
        let msg_id = u16::from_be_bytes([datagram[1], datagram[2]]);
        let frag_idx = datagram[3];
        let frag_count = datagram[4];
        if !(2..=MAX_FRAGS as u8).contains(&frag_count) || frag_idx >= frag_count {
            return None;
        }
        let payload_len = datagram.len() - FRAG_HDR_LEN;
        if payload_len > MAX_REASSEMBLED_PACKET_LEN {
            return None;
        }

        let stale = self.entries.get(&msg_id).is_some_and(|e| {
            now.saturating_duration_since(e.created) > REASSEMBLY_TTL || e.frag_count != frag_count
        });
        if stale {
            self.entries.remove(&msg_id);
        }
        if !self.entries.contains_key(&msg_id) {
            self.make_room(now);
            self.entries.insert(
                msg_id,
                ReassemblyEntry {
                    created: now,
                    frag_count,
                    received_mask: 0,
                    total_len: 0,
                    parts: Default::default(),
                },
            );
        }
        let entry = self.entries.get_mut(&msg_id)?;
        let bit = 1u8 << frag_idx;
        if entry.received_mask & bit != 0 {
            return None;
        }
        if entry.total_len + payload_len > MAX_REASSEMBLED_PACKET_LEN {
            self.entries.remove(&msg_id);
            return None;
        }
        entry.received_mask |= bit;
        entry.total_len += payload_len;
        entry.parts[frag_idx as usize] = datagram.slice(FRAG_HDR_LEN..);

        let full_mask = if frag_count as usize == 8 {
            u8::MAX
        } else {
            (1u8 << frag_count) - 1
        };
        if entry.received_mask != full_mask {
            return None;
        }
        let entry = self.entries.remove(&msg_id)?;
        let mut out = BytesMut::with_capacity(entry.total_len);
        for part in &entry.parts[..frag_count as usize] {
            out.put_slice(part);
        }
        Some(out.freeze())
    }
}

/// Builds a minimal IPv4/UDP packet (valid header checksum, zero UDP checksum).
/// Used by tests and benchmarks.
pub fn build_ipv4_udp(src: Ipv4Addr, dst: Ipv4Addr, payload: &[u8]) -> Vec<u8> {
    build_ipv4_udp_ports(src, dst, 4000, 4001, payload, false)
}

/// Builds an IPv4/UDP packet with explicit ports and optional RFC 768 UDP checksum.
pub fn build_ipv4_udp_ports(
    src: Ipv4Addr,
    dst: Ipv4Addr,
    sport: u16,
    dport: u16,
    payload: &[u8],
    with_udp_checksum: bool,
) -> Vec<u8> {
    let total = 20 + 8 + payload.len();
    let udp_len = (8 + payload.len()) as u16;
    let mut p = Vec::with_capacity(total);
    p.extend_from_slice(&[0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, IP_PROTO_UDP, 0, 0]);
    p[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    p.extend_from_slice(&src.octets());
    p.extend_from_slice(&dst.octets());
    let mut sum: u32 = 0;
    for w in p[..20].as_chunks::<2>().0 {
        sum += u16::from_be_bytes(*w) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    p[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
    p.extend_from_slice(&sport.to_be_bytes());
    p.extend_from_slice(&dport.to_be_bytes());
    p.extend_from_slice(&udp_len.to_be_bytes());
    p.extend_from_slice(&[0, 0]);
    p.extend_from_slice(payload);
    if with_udp_checksum {
        let csum = compute_udp_checksum(src, dst, &p[20..]);
        p[26..28].copy_from_slice(&csum.to_be_bytes());
    }
    p
}

fn compute_udp_checksum(src: Ipv4Addr, dst: Ipv4Addr, udp_seg: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for ip in [src.octets(), dst.octets()] {
        sum += u16::from_be_bytes([ip[0], ip[1]]) as u32;
        sum += u16::from_be_bytes([ip[2], ip[3]]) as u32;
    }
    sum += u32::from(IP_PROTO_UDP);
    sum += udp_seg.len() as u32;
    let (chunks, rem) = udp_seg.as_chunks::<2>();
    for w in chunks {
        sum += u16::from_be_bytes(*w) as u32;
    }
    if let Some(&last) = rem.first() {
        sum += u16::from_be_bytes([last, 0]) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    let res = !(sum as u16);
    if res == 0 { 0xffff } else { res }
}

#[cfg(test)]
mod tests {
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
            &b"[MOTD]Odd![/MOTD][AD]25565[/AD]"[..],       // odd length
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
        assert_eq!(u32::from_be_bytes(segs[0][24..28].try_into().unwrap()), 1000);
        assert_eq!(u32::from_be_bytes(segs[1][24..28].try_into().unwrap()), 2200);
        assert_eq!(u32::from_be_bytes(segs[2][24..28].try_into().unwrap()), 3400);
        // Valid IPv4 + TCP checksums on every segment.
        for s in &segs {
            assert_eq!(parse_ipv4_addrs(s), Some((src, dst)));
            assert_eq!(fold_checksum(internet_checksum_sum(&s[..20])), 0);
            assert_eq!(transport_checksum_ipv4(s, 20, IP_PROTO_TCP), 0);
        }
    }
}
