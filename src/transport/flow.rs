//! The firewall and federation use the same validated IP length and L4 fields.
use super::ipv4::*;
use vstd::prelude::*;

verus! {

pub const TCP_FLAG_FIN: u8 = 0x01;
pub const TCP_FLAG_SYN: u8 = 0x02;
pub const TCP_FLAG_RST: u8 = 0x04;
pub const TCP_FLAG_ACK: u8 = 0x10;
pub const ICMP_ECHO_REPLY: u8 = 0;
pub const ICMP_ECHO_REQUEST: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum L4Packet {
    Tcp { src_port: u16, dst_port: u16, flags: u8 },
    Udp { src_port: u16, dst_port: u16 },
    Icmp { icmp_type: u8, echo_id: u16 },
    Other(u8),
    NonInitialFragment,
}

pub open spec fn port(s: Seq<u8>, i: int) -> u16
    recommends 0 <= i, i + 2 <= s.len(),
{
    word(s[i], s[i + 1]) as u16
}

pub open spec fn decode(s: Seq<u8>, gso: bool) -> Option<L4Packet> {
    if well_formed(s, gso) { decode_valid(s, gso) } else { None }
}

pub open spec fn decode_valid(s: Seq<u8>, gso: bool) -> Option<L4Packet>
    recommends well_formed(s, gso),
{
    let h = header_len(s);
    let n = (if gso { s.len() as int } else { word(s[2], s[3]) }) - h;
    if word(s[6], s[7]) % 8192 != 0 {
        Some(L4Packet::NonInitialFragment)
    } else if s[9] == 6 {
        if n < 20 { None } else {
            Some(L4Packet::Tcp { src_port: port(s, h), dst_port: port(s, h + 2), flags: s[h + 13] })
        }
    } else if s[9] == 17 {
        if n < 8 { None } else {
            Some(L4Packet::Udp { src_port: port(s, h), dst_port: port(s, h + 2) })
        }
    } else if s[9] == 1 {
        if n < 8 { None } else {
            Some(L4Packet::Icmp { icmp_type: s[h], echo_id: port(s, h + 4) })
        }
    } else {
        Some(L4Packet::Other(s[9]))
    }
}

#[inline]
fn parse_at(pkt: &[u8], ip: Ipv4, _gso: bool) -> (l4: Option<L4Packet>)
    requires describes(ip, pkt@, _gso),
    ensures l4 == decode(pkt@, _gso),
{
    let h = ip.ihl;
    let n = ip.len - h;
    if be16(pkt[6], pkt[7]) % 8192 != 0 {
        return Some(L4Packet::NonInitialFragment);
    }
    match ip.proto {
        IP_PROTO_TCP => {
            if n < 20 { return None; }
            Some(L4Packet::Tcp {
                src_port: be16(pkt[h], pkt[h + 1]),
                dst_port: be16(pkt[h + 2], pkt[h + 3]),
                flags: pkt[h + 13],
            })
        },
        IP_PROTO_UDP => {
            if n < 8 { return None; }
            Some(L4Packet::Udp {
                src_port: be16(pkt[h], pkt[h + 1]),
                dst_port: be16(pkt[h + 2], pkt[h + 3]),
            })
        },
        IP_PROTO_ICMP => {
            if n < 8 { return None; }
            Some(L4Packet::Icmp { icmp_type: pkt[h], echo_id: be16(pkt[h + 4], pkt[h + 5]) })
        },
        proto => Some(L4Packet::Other(proto)),
    }
}

#[inline]
pub fn parse_ipv4_l4(pkt: &[u8]) -> (l4: Option<L4Packet>)
    ensures l4 == decode(pkt@, false),
{
    let ip = inspect(pkt, false)?;
    parse_at(pkt, ip, false)
}

#[inline]
pub fn parse_l4(pkt: &[u8], gso: bool) -> (l4: Option<L4Packet>)
    ensures l4 == decode(pkt@, gso),
{
    if !gso { return parse_ipv4_l4(pkt); }
    let ip = inspect(pkt, true)?;
    parse_at(pkt, ip, true)
}

/// The two traffic directions use the same local/remote orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub proto: u8,
    pub local_port: u16,
    pub remote_port: u16,
    /// Real remote endpoint, including when several hosts share a hub tunnel.
    pub remote_ip: u32,
}

pub open spec fn eligible(flags: u8, inbound: bool) -> bool {
    if inbound {
        flags & 0x14u8 != 0 && !(flags & 2u8 != 0 && flags & 16u8 == 0)
    } else {
        flags & 4u8 == 0
    }
}

pub open spec fn ports(proto: u8, src: u16, dst: u16, remote_ip: u32, inbound: bool) -> FlowKey {
    FlowKey {
        proto, remote_ip, local_port: if inbound { dst } else { src }, remote_port: if inbound { src } else { dst },
    }
}

pub open spec fn flow_key(l4: L4Packet, remote_ip: u32, inbound: bool) -> Option<FlowKey> {
    match l4 {
        L4Packet::Tcp { src_port, dst_port, flags } => if eligible(flags, inbound) {
            Some(ports(6, src_port, dst_port, remote_ip, inbound))
        } else { None },
        L4Packet::Udp { src_port, dst_port } => Some(ports(17, src_port, dst_port, remote_ip, inbound)),
        L4Packet::Icmp { icmp_type, echo_id } => if icmp_type == (if inbound { 0u8 } else { 8u8 }) {
            Some(FlowKey { proto: 1, remote_ip, local_port: echo_id, remote_port: 0 })
        } else { None },
        _ => None,
    }
}

#[inline]
pub fn tracking_key(l4: L4Packet, remote_ip: u32, inbound: bool) -> (r: Option<FlowKey>)
    ensures r == flow_key(l4, remote_ip, inbound), r matches Some(k) ==> k.remote_ip == remote_ip,
{
    let (proto, src, dst) = match l4 {
        L4Packet::Tcp { src_port, dst_port, flags } => {
            if inbound {
                assert(16u8 | 4u8 == 20u8) by (bit_vector);
                if flags & (TCP_FLAG_ACK | TCP_FLAG_RST) == 0
                    || (flags & TCP_FLAG_SYN != 0 && flags & TCP_FLAG_ACK == 0) {
                    return None;
                }
            } else if flags & TCP_FLAG_RST != 0 {
                return None;
            }
            (IP_PROTO_TCP, src_port, dst_port)
        },
        L4Packet::Udp { src_port, dst_port } => (IP_PROTO_UDP, src_port, dst_port),
        L4Packet::Icmp { icmp_type, echo_id } => {
            let expected = if inbound { ICMP_ECHO_REPLY } else { ICMP_ECHO_REQUEST };
            if icmp_type != expected { return None; }
            return Some(FlowKey { proto: IP_PROTO_ICMP, remote_ip, local_port: echo_id, remote_port: 0 });
        },
        _ => return None,
    };
    Some(FlowKey {
        proto,
        remote_ip,
        local_port: if inbound { dst } else { src },
        remote_port: if inbound { src } else { dst },
    })
}

pub proof fn reverse_tcp(src: u16, dst: u16, remote: u32, request: u8, reply: u8)
    requires eligible(request, false), eligible(reply, true),
    ensures
        flow_key(L4Packet::Tcp { src_port: src, dst_port: dst, flags: request }, remote, false)
            == flow_key(L4Packet::Tcp { src_port: dst, dst_port: src, flags: reply }, remote, true),
        flow_key(L4Packet::Tcp { src_port: dst, dst_port: src, flags: TCP_FLAG_SYN }, remote, true).is_none(),
{
    assert(2u8 & 20u8 == 0u8) by (bit_vector);
}

/// Canonical direction-independent identity for a federation pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipeFlowKey {
    pub lo_ip: u32,
    pub lo_port: u16,
    pub hi_ip: u32,
    pub hi_port: u16,
    pub proto: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcpFlowFlags {
    pub is_bare_syn: bool,
    pub is_closing: bool,
}

pub open spec fn ordered(a: (u32, u16), b: (u32, u16)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 <= b.1)
}

pub open spec fn canonical(a: (u32, u16), b: (u32, u16), proto: u8) -> PipeFlowKey {
    let (lo, hi) = if ordered(a, b) { (a, b) } else { (b, a) };
    PipeFlowKey { lo_ip: lo.0, lo_port: lo.1, hi_ip: hi.0, hi_port: hi.1, proto }
}

pub proof fn bidirectional(a: (u32, u16), b: (u32, u16), proto: u8)
    ensures canonical(a, b, proto) == canonical(b, a, proto),
{}

pub open spec fn pipe_key(src: u32, dst: u32, l4: L4Packet) -> Option<(PipeFlowKey, TcpFlowFlags)> {
    let idle = TcpFlowFlags { is_bare_syn: false, is_closing: false };
    match l4 {
        L4Packet::Tcp { src_port, dst_port, flags } => Some((
            canonical((src, src_port), (dst, dst_port), 6),
            TcpFlowFlags {
                is_bare_syn: flags & 2u8 != 0 && flags & 16u8 == 0,
                is_closing: flags & 5u8 != 0,
            },
        )),
        L4Packet::Udp { src_port, dst_port } => Some((canonical((src, src_port), (dst, dst_port), 17), idle)),
        L4Packet::Icmp { echo_id, .. } => Some((PipeFlowKey {
            lo_ip: if src <= dst { src } else { dst }, lo_port: echo_id,
            hi_ip: if src <= dst { dst } else { src }, hi_port: 0, proto: 1,
        }, idle)),
        L4Packet::Other(p) => Some((canonical((src, 0), (dst, 0), p), idle)),
        L4Packet::NonInitialFragment => None,
    }
}

#[inline]
pub fn parse_pipe_flow(pkt: &[u8]) -> (r: Option<(PipeFlowKey, TcpFlowFlags)>)
    ensures r == match decode(pkt@, false) {
        Some(l4) => pipe_key(address(pkt@, 12) as u32, address(pkt@, 16) as u32, l4),
        None => None,
    },
{
    let ip = inspect(pkt, false)?;
    let l4 = parse_at(pkt, ip, false)?;
    let mut flags = TcpFlowFlags { is_bare_syn: false, is_closing: false };
    let (proto, sp, dp) = match l4 {
        L4Packet::Tcp { src_port, dst_port, flags: f } => {
            flags.is_bare_syn = f & TCP_FLAG_SYN != 0 && f & TCP_FLAG_ACK == 0;
            assert(1u8 | 4u8 == 5u8) by (bit_vector);
            flags.is_closing = f & (TCP_FLAG_FIN | TCP_FLAG_RST) != 0;
            (IP_PROTO_TCP, src_port, dst_port)
        },
        L4Packet::Udp { src_port, dst_port } => (IP_PROTO_UDP, src_port, dst_port),
        L4Packet::Icmp { echo_id, .. } => {
            let (lo_ip, hi_ip) = if ip.src <= ip.dst { (ip.src, ip.dst) } else { (ip.dst, ip.src) };
            return Some((PipeFlowKey { lo_ip, lo_port: echo_id, hi_ip, hi_port: 0, proto: IP_PROTO_ICMP }, flags));
        },
        L4Packet::Other(p) => (p, 0, 0),
        L4Packet::NonInitialFragment => return None,
    };
    let a = (ip.src, sp);
    let b = (ip.dst, dp);
    let (lo, hi) = if ip.src < ip.dst || (ip.src == ip.dst && sp <= dp) { (a, b) } else { (b, a) };
    Some((PipeFlowKey { lo_ip: lo.0, lo_port: lo.1, hi_ip: hi.0, hi_port: hi.1, proto }, flags))
}

} // verus!
