//! Plain and virtio frames at the TUN boundary. Only a locally sourced
//! super-packet may omit the IPv4 length without validating its GSO header.
use super::buffer::Buffer;
use super::ipv4::*;
use vstd::prelude::*;

verus! {

#[derive(Clone, Debug)]
pub enum Frame<B> {
    Ip(B),
    Vnet(B),
}

impl<B: Buffer> Frame<B> {
    pub open spec fn data(&self) -> Seq<u8> {
        match self {
            Self::Ip(b) => b.data(),
            Self::Vnet(b) => b.data(),
        }
    }

    pub open spec fn ip(&self) -> Seq<u8> {
        match self {
            Self::Ip(b) => b.data(),
            Self::Vnet(b) => if b.data().len() >= 10 { b.data().skip(10) } else { Seq::empty() },
        }
    }

    #[inline]
    pub fn ip_slice(&self) -> (s: &[u8])
        ensures s@ == self.ip(),
    {
        match self {
            Self::Ip(b) => b.bytes(),
            Self::Vnet(b) => strip_vnet(b.bytes()),
        }
    }

    #[inline]
    pub fn ip_len(&self) -> (n: usize)
        ensures n == self.ip().len(),
    {
        self.ip_slice().len()
    }

    /// Move the backing storage out while retaining the input vector's capacity.
    #[inline]
    pub fn take(&mut self) -> (f: Self)
        ensures
            f.data() == old(self).data(), (f is Vnet) == (*old(self) is Vnet),
            final(self).data().len() == 0,
    {
        let f = match self {
            Self::Ip(b) => {
                let n = b.bytes().len();
                Self::Ip(b.split_prefix(n))
            },
            Self::Vnet(b) => {
                let n = b.bytes().len();
                Self::Vnet(b.split_prefix(n))
            },
        };
        assert(f.data() =~= old(self).data());
        f
    }

    #[inline]
    pub fn into_wire(self) -> (result: (bool, B))
        ensures result.0 == (self is Vnet), result.1.data() == self.data(),
    {
        match self {
            Self::Ip(b) => (false, b),
            Self::Vnet(b) => (true, b),
        }
    }

    #[inline]
    pub fn plain_bytes(&self) -> (b: Option<B>)
        ensures
            b.is_some() == (self is Ip || self.data().len() >= 10),
            b matches Some(p) ==> p.data() == self.ip(),
    {
        let (buf, start) = match self {
            Self::Ip(b) => (b, 0),
            Self::Vnet(b) => (b, VNET_HDR_LEN),
        };
        let n = buf.bytes().len();
        if n < start {
            None
        } else {
            let p = buf.shared(start, n);
            assert(p.data() =~= self.ip());
            Some(p)
        }
    }
}

#[inline]
pub fn strip_vnet(frame: &[u8]) -> (s: &[u8])
    ensures s@ == if frame.len() < 10 { Seq::<u8>::empty() } else { frame@.skip(10) },
{
    if frame.len() < VNET_HDR_LEN { &[] } else { &frame[VNET_HDR_LEN..] }
}

pub open spec fn vnet_ok(f: Seq<u8>) -> bool {
    if f.len() < 30 || f.len() > MAX_BULK_FRAME_LEN || f[0] > 1 || f[1] > 1 {
        false
    } else {
        let s = f.skip(10);
        let ihl = header_len(s);
        let csum_start = word(f[7], f[6]);
        let csum_offset = word(f[9], f[8]);
        &&& well_formed(s, f[1] == 1)
        &&& word(f[3], f[2]) <= s.len()
        &&& (f[0] == 1 ==> ihl <= csum_start && csum_start + csum_offset + 2 <= s.len())
        &&& (f[1] == 1 ==> {
            &&& s[9] == 6
            &&& word(f[5], f[4]) >= 64
            &&& ihl + 20 <= s.len()
            &&& 20 <= 4 * (s[ihl + 12] / 16) <= s.len() - ihl
        })
    }
}

/// Check the peer-supplied offload header before handing it to the device.
#[inline]
pub fn validate_vnet_ipv4(frame: &[u8]) -> (result: Option<Ipv4>)
    ensures
        result.is_some() == vnet_ok(frame@),
        result matches Some(ip) ==> {
            &&& frame.len() >= 30
            &&& describes(ip, frame@.skip(10), frame@[1] == 1)
            &&& ip.ihl + 10 <= frame.len()
        },
{
    if frame.len() < VNET_HDR_LEN + IPV4_MIN_HEADER_LEN || frame.len() > MAX_BULK_FRAME_LEN
        || frame[0] > VIRTIO_NET_HDR_F_NEEDS_CSUM || frame[1] > VIRTIO_NET_HDR_GSO_TCPV4 {
        return None;
    }
    let pkt = strip_vnet(frame);
    let gso = frame[1] == VIRTIO_NET_HDR_GSO_TCPV4;
    let ip = inspect(pkt, gso)?;
    if be16(frame[3], frame[2]) as usize > pkt.len() {
        return None;
    }
    if frame[0] == VIRTIO_NET_HDR_F_NEEDS_CSUM {
        let start = be16(frame[7], frame[6]) as usize;
        let offset = be16(frame[9], frame[8]) as usize;
        if start < ip.ihl || start + offset + 2 > pkt.len() {
            return None;
        }
    }
    if gso {
        if ip.proto != IP_PROTO_TCP || be16(frame[5], frame[4]) < 64 || pkt.len() < ip.ihl + 20 {
            return None;
        }
        let tcp_len = (pkt[ip.ihl + 12] as usize / 16) * 4;
        if tcp_len < 20 || ip.ihl + tcp_len > pkt.len() {
            return None;
        }
    }
    Some(ip)
}

} // verus!
