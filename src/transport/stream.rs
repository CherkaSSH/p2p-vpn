//! Bulk lanes carry a little-endian sequence number followed by a length/flag word.
//! Keep the header on the stack until the payload actually spans chunks.
use super::buffer::{Buffer, Slab};
use super::ipv4::MAX_BULK_FRAME_LEN;
use vstd::prelude::*;

verus! {

pub const BULK_HDR_LEN: usize = 12;
pub const BULK_FLAG_VNET: u32 = 0x8000_0000;
pub const BULK_LEN_MASK: u32 = 0x00ff_ffff;
pub const BULK_RESERVED: u32 = 0x7f00_0000;

/// The byte threshold is checked *before* adding the next header/payload pair.
#[inline]
pub fn can_coalesce(queued_bytes: usize, chunks: usize) -> (yes: bool)
    ensures
        yes == (queued_bytes < 131072 && chunks < 64),
        yes ==> queued_bytes + BULK_HDR_LEN + MAX_BULK_FRAME_LEN <= usize::MAX,
        yes && chunks % 2 == 0 ==> chunks + 2 <= 64,
{
    queued_bytes < 128 * 1024 && chunks < 64
}

#[verifier::inline]
pub open spec fn le32(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) | ((b as u32) << 8) | ((c as u32) << 16) | ((d as u32) << 24)
}

pub open spec fn sequence(s: Seq<u8>) -> u64
    recommends s.len() >= BULK_HDR_LEN,
{
    vstd::bytes::spec_u64_from_le_bytes(s.take(8))
}

pub open spec fn metadata(s: Seq<u8>) -> u32
    recommends s.len() >= BULK_HDR_LEN,
{
    le32(s[8], s[9], s[10], s[11])
}

pub open spec fn payload_len(s: Seq<u8>) -> int
    recommends s.len() >= BULK_HDR_LEN,
{
    (metadata(s) & BULK_LEN_MASK) as int
}

pub open spec fn has_vnet(s: Seq<u8>) -> bool
    recommends s.len() >= BULK_HDR_LEN,
{
    metadata(s) & BULK_FLAG_VNET != 0
}

pub open spec fn valid_header(s: Seq<u8>, allow_vnet: bool) -> bool {
    &&& s.len() >= BULK_HDR_LEN
    &&& metadata(s) & BULK_RESERVED == 0
    &&& 1 <= payload_len(s) <= MAX_BULK_FRAME_LEN
    &&& has_vnet(s) ==> allow_vnet
}

pub open spec fn wire_header(seq: u64, vnet: bool, len: u32) -> Seq<u8> {
    let m = if vnet { BULK_FLAG_VNET | len } else { len };
    vstd::bytes::spec_u64_to_le_bytes(seq)
        + seq![m as u8, (m >> 8) as u8, (m >> 16) as u8, (m >> 24) as u8]
}

/// Decoding a serialized header does not depend on the payload or later frames.
pub proof fn decode_encoded(seq: u64, vnet: bool, len: u32, tail: Seq<u8>, allow_vnet: bool)
    requires 1 <= len <= MAX_BULK_FRAME_LEN,
    ensures ({
        let h = wire_header(seq, vnet, len);
        let s = h + tail;
        &&& h.len() == BULK_HDR_LEN
        &&& sequence(s) == seq
        &&& has_vnet(s) == vnet
        &&& payload_len(s) == len
        &&& valid_header(s, allow_vnet) == (!vnet || allow_vnet)
    }),
{
    vstd::bytes::lemma_auto_spec_u64_to_from_le_bytes();
    let m = if vnet { BULK_FLAG_VNET | len } else { len };
    let s = wire_header(seq, vnet, len) + tail;
    assert(s.take(8) =~= vstd::bytes::spec_u64_to_le_bytes(seq));
    assert(le32(m as u8, (m >> 8) as u8, (m >> 16) as u8, (m >> 24) as u8) == m)
        by (bit_vector);
    assert(metadata(s) == m);
    assert(len <= 65561 && m == (if vnet { 0x8000_0000u32 | len } else { len }) ==> {
        &&& m & 0x00ff_ffffu32 == len
        &&& m & 0x7f00_0000u32 == 0
        &&& (m & 0x8000_0000u32 != 0) == vnet
    }) by (bit_vector);
}

/// Every accepted header has a unique canonical serialization, including the flag byte.
pub proof fn encode_decoded(s: Seq<u8>, allow_vnet: bool)
    requires valid_header(s, allow_vnet),
    ensures wire_header(sequence(s), has_vnet(s), payload_len(s) as u32) == s.take(BULK_HDR_LEN as int),
{
    vstd::bytes::lemma_auto_spec_u64_to_from_le_bytes();
    assert(vstd::bytes::spec_u64_to_le_bytes(sequence(s)) == s.take(8));
    let (a, b, c, d) = (s[8], s[9], s[10], s[11]);
    let m = metadata(s);
    assert(m == le32(a, b, c, d) ==> {
        &&& m as u8 == a
        &&& (m >> 8) as u8 == b
        &&& (m >> 16) as u8 == c
        &&& (m >> 24) as u8 == d
    }) by (bit_vector);
    let len = m & BULK_LEN_MASK;
    assert(m & 0x7f00_0000u32 == 0 && len == m & 0x00ff_ffffu32 ==>
        (if m & 0x8000_0000u32 != 0 { 0x8000_0000u32 | len } else { len }) == m)
        by (bit_vector);
    assert(s.take(8) + seq![a, b, c, d] =~= s.take(12));
}

#[inline]
fn encode(seq: u64, vnet: bool, len: u32) -> (h: [u8; BULK_HDR_LEN])
    requires 1 <= len <= MAX_BULK_FRAME_LEN,
    ensures h@ == wire_header(seq, vnet, len),
{
    let m = if vnet { BULK_FLAG_VNET | len } else { len };
    let h = [
        (seq & 255) as u8, ((seq >> 8) & 255) as u8,
        ((seq >> 16) & 255) as u8, ((seq >> 24) & 255) as u8,
        ((seq >> 32) & 255) as u8, ((seq >> 40) & 255) as u8,
        ((seq >> 48) & 255) as u8, ((seq >> 56) & 255) as u8,
        (m & 255) as u8, ((m >> 8) & 255) as u8,
        ((m >> 16) & 255) as u8, ((m >> 24) & 255) as u8,
    ];
    proof {
        vstd::bytes::spec_u64_to_le_bytes_to_open(seq);
        assert({
            &&& (m & 255) as u8 == m as u8
            &&& ((m >> 8) & 255) as u8 == (m >> 8) as u8
            &&& ((m >> 16) & 255) as u8 == (m >> 16) as u8
            &&& ((m >> 24) & 255) as u8 == (m >> 24) as u8
        }) by (bit_vector);
        assert(h@ =~= wire_header(seq, vnet, len));
    }
    h
}

/// Append exactly two chunks. The second is the original buffer, not a byte copy.
#[inline]
pub fn push_bulk_chunks<B: Buffer, S: Slab<B>>(
    hdr_slab: &mut S, chunks: &mut Vec<B>, seq: u64, vnet: bool, payload: B,
) -> (size: Option<usize>)
    requires old(hdr_slab).data().len() == 0,
    ensures
        final(hdr_slab).data().len() == 0,
        size.is_some() == (1 <= payload.data().len() <= MAX_BULK_FRAME_LEN),
        match size {
            None => final(chunks)@ == old(chunks)@ && *final(hdr_slab) == *old(hdr_slab),
            Some(total) => {
                let header = final(chunks)@[old(chunks)@.len() as int];
                &&& total == BULK_HDR_LEN + payload.data().len()
                &&& header.data() == wire_header(seq, vnet, payload.data().len() as u32)
                &&& header.data().len() == BULK_HDR_LEN
                &&& final(chunks)@ == old(chunks)@.push(header).push(payload)
            },
        },
{
    let len = payload.bytes().len();
    if len == 0 || len > MAX_BULK_FRAME_LEN {
        return None;
    }
    let header = encode(seq, vnet, len as u32);
    hdr_slab.reserve(BULK_HDR_LEN, 64 * BULK_HDR_LEN);
    hdr_slab.append(&header);
    let packed = hdr_slab.take_after(0);
    assert(packed.data() =~= header@);
    chunks.push(packed);
    chunks.push(payload);
    Some(BULK_HDR_LEN + len)
}

#[derive(Clone, Copy)]
struct Header {
    seq: u64,
    vnet: bool,
    len: usize,
}

impl Header {
    spec fn legal(self) -> bool {
        1 <= self.len <= MAX_BULK_FRAME_LEN
    }

    spec fn wire(self) -> Seq<u8> {
        wire_header(self.seq, self.vnet, self.len as u32)
    }

    spec fn describes(self, s: Seq<u8>) -> bool {
        &&& s.len() >= BULK_HDR_LEN
        &&& self.seq == sequence(s)
        &&& self.vnet == has_vnet(s)
        &&& self.len == payload_len(s)
    }
}

#[inline]
fn decode(s: &[u8], allow_vnet: bool) -> (result: Result<Header, ()>)
    requires s.len() >= BULK_HDR_LEN,
    ensures
        result.is_ok() == valid_header(s@, allow_vnet),
        result matches Ok(h) ==> h.legal() && h.describes(s@),
{
    let meta = (s[8] as u32) | ((s[9] as u32) << 8)
        | ((s[10] as u32) << 16) | ((s[11] as u32) << 24);
    let len = (meta & BULK_LEN_MASK) as usize;
    let vnet = meta & BULK_FLAG_VNET != 0;
    if meta & BULK_RESERVED != 0 || len == 0 || len > MAX_BULK_FRAME_LEN
        || (vnet && !allow_vnet) {
        return Err(());
    }
    let bytes = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
    assert(bytes@ =~= s@.take(8));
    Ok(Header { seq: u64::from_le_bytes(bytes), vnet, len })
}

/// Fold just enough of a fragmented header into a fixed-size scratch array.
#[inline]
fn copy_header(dst: &mut [u8; BULK_HDR_LEN], used: usize, src: &[u8])
    requires used <= BULK_HDR_LEN, src.len() <= BULK_HDR_LEN - used,
    ensures
        final(dst)@.take(used + src.len()) == old(dst)@.take(used as int) + src@,
        final(dst)@.take(used as int) == old(dst)@.take(used as int),
{
    dst[used..used + src.len()].copy_from_slice(src);
    assert(dst@.take(used + src.len()) =~= old(dst)@.take(used as int) + src@);
    assert(dst@.take(used as int) =~= old(dst)@.take(used as int));
}

/// Assemble only a split payload. If all bytes are already in `chunk`, the
/// returned buffer is a prefix split and the slab stays untouched.
#[inline]
fn take_payload<B: Buffer, S: Slab<B>>(
    slab: &mut S, chunk: &mut B, len: usize,
) -> (out: Option<B>)
    requires old(slab).data().len() < len <= MAX_BULK_FRAME_LEN,
    ensures ({
        let input = old(slab).data() + old(chunk).data();
        match out {
            None => {
                &&& input.len() < len
                &&& final(slab).data() == input
                &&& final(chunk).data().len() == 0
            },
            Some(payload) => {
                &&& input.len() >= len
                &&& final(slab).data().len() == 0
                &&& payload.data() == input.take(len as int)
                &&& final(chunk).data() == input.skip(len as int)
                &&& old(slab).data().len() == 0 ==> *final(slab) == *old(slab)
            },
        }
    }),
{
    let ghost input = slab.data() + chunk.data();
    let used = slab.bytes().len();
    let available = chunk.bytes().len();
    if used == 0 && available >= len {
        assert(input =~= chunk.data());
        return Some(chunk.split_prefix(len));
    }
    let needed = len - used;
    if available < needed {
        if available > 0 {
            slab.reserve(needed, needed);
            slab.append(chunk.bytes());
            chunk.advance(available);
        } else {
            assert(input =~= slab.data());
        }
        return None;
    }
    slab.append(&chunk.bytes()[..needed]);
    chunk.advance(needed);
    assert(slab.data() =~= input.take(len as int));
    assert(chunk.data() =~= input.skip(len as int));
    let payload = slab.take_after(0);
    assert(payload.data() =~= input.take(len as int));
    Some(payload)
}

/// Per-lane decoder. A partial header lives in `scratch`; once decoded, the
/// cached header determines how many payload bytes may enter the slab.
pub struct BulkPending<S> {
    scratch: [u8; BULK_HDR_LEN],
    used: usize,
    header: Option<Header>,
    slab: S,
}

impl<S> BulkPending<S> {
    pub closed spec fn valid<B: Buffer>(&self) -> bool where S: Slab<B> {
        match self.header {
            None => self.used < BULK_HDR_LEN && self.slab.data().len() == 0,
            Some(h) => self.used == 0 && h.legal() && self.slab.data().len() < h.len,
        }
    }

    /// The exact wire prefix being held for the next chunk.
    pub closed spec fn data<B: Buffer>(&self) -> Seq<u8> where S: Slab<B> {
        match self.header {
            None => self.scratch@.take(self.used as int),
            Some(h) => h.wire() + self.slab.data(),
        }
    }

    pub closed spec fn slab(&self) -> S {
        self.slab
    }

    pub fn new<B: Buffer>(slab: S) -> (pending: Self) where S: Slab<B>
        requires slab.data().len() == 0,
        ensures
            pending.valid::<B>(),
            pending.data::<B>().len() == 0,
            pending.slab() == slab,
    {
        Self { scratch: [0; BULK_HDR_LEN], used: 0, header: None, slab }
    }

    pub fn is_empty<B: Buffer>(&self) -> (empty: bool) where S: Slab<B>
        requires self.valid::<B>(),
        ensures empty == (self.data::<B>().len() == 0),
    {
        proof { vstd::bytes::lemma_auto_spec_u64_to_from_le_bytes(); }
        self.header.is_none() && self.used == 0
    }
}

proof fn same_header(a: Seq<u8>, b: Seq<u8>, allow_vnet: bool)
    requires a.len() >= BULK_HDR_LEN, b.len() >= BULK_HDR_LEN, a.take(12) == b.take(12),
    ensures
        sequence(a) == sequence(b),
        has_vnet(a) == has_vnet(b),
        payload_len(a) == payload_len(b),
        valid_header(a, allow_vnet) == valid_header(b, allow_vnet),
{
    assert(a.take(8) =~= a.take(12).take(8));
    assert(b.take(8) =~= b.take(12).take(8));
    assert(metadata(a) == metadata(a.take(12)));
    assert(metadata(b) == metadata(b.take(12)));
}

/// On success, the old payload slab and the remaining chunk are exactly the
/// bytes after the header. On error, neither input prefix has been consumed.
#[inline]
fn read_header<B: Buffer, S: Slab<B>>(
    pending: &mut BulkPending<S>, chunk: &mut B, allow_vnet: bool,
) -> (result: Result<Option<Header>, ()>)
    requires old(pending).valid::<B>(),
    ensures
        final(pending).valid::<B>(),
        final(pending).slab == old(pending).slab,
        ({
            let input = old(pending).data::<B>() + old(chunk).data();
            match result {
                Err(()) => {
                    &&& input.len() >= BULK_HDR_LEN
                    &&& !valid_header(input, allow_vnet)
                    &&& final(pending).data::<B>() == old(pending).data::<B>()
                    &&& *final(chunk) == *old(chunk)
                },
                Ok(None) => {
                    &&& input.len() < BULK_HDR_LEN
                    &&& final(pending).data::<B>() == input
                    &&& final(chunk).data().len() == 0
                },
                Ok(Some(h)) => {
                    &&& valid_header(input, allow_vnet)
                    &&& h.describes(input)
                    &&& h.legal()
                    &&& final(pending).slab.data().len() < h.len
                    &&& final(pending).slab.data() + final(chunk).data() == input.skip(12)
                },
            }
        }),
{
    let ghost input = pending.data::<B>() + chunk.data();
    if let Some(h) = pending.header {
        proof {
            let tail = pending.slab.data() + chunk.data();
            decode_encoded(h.seq, h.vnet, h.len as u32, tail, allow_vnet);
            assert(input =~= h.wire() + tail);
            assert(input.skip(12) =~= tail);
        }
        if h.vnet && !allow_vnet {
            return Err(());
        }
        return Ok(Some(h));
    }
    let used = pending.used;
    let needed = BULK_HDR_LEN - used;
    let available = chunk.bytes().len();
    if available < needed {
        copy_header(&mut pending.scratch, used, chunk.bytes());
        pending.used = used + available;
        chunk.advance(available);
        return Ok(None);
    }
    let bytes = if used == 0 {
        chunk.bytes()
    } else {
        copy_header(&mut pending.scratch, used, &chunk.bytes()[..needed]);
        pending.scratch.as_slice()
    };
    proof {
        assert(bytes@.take(12) =~= input.take(12));
        same_header(bytes@, input, allow_vnet);
    }
    let h = match decode(bytes, allow_vnet) {
        Ok(h) => h,
        Err(()) => return Err(()),
    };
    chunk.advance(needed);
    assert(pending.slab.data() + chunk.data() =~= input.skip(12));
    Ok(Some(h))
}

/// Consume at most one frame. `Ok(None)` always exhausts the chunk and saves
/// the entire input prefix. A complete invalid header fails before any payload
/// is consumed, even if it straddles two chunks.
#[inline]
pub fn next_bulk_frame<B: Buffer, S: Slab<B>>(
    pending: &mut BulkPending<S>, chunk: &mut B, allow_vnet: bool,
) -> (result: Result<Option<(u64, bool, B)>, ()>)
    requires old(pending).valid::<B>(),
    ensures
        final(pending).valid::<B>(),
        ({
            let input = old(pending).data::<B>() + old(chunk).data();
            match result {
                Err(()) => {
                    &&& input.len() >= BULK_HDR_LEN
                    &&& !valid_header(input, allow_vnet)
                    &&& final(pending).data::<B>() == old(pending).data::<B>()
                    &&& *final(chunk) == *old(chunk)
                },
                Ok(None) => {
                    &&& input.len() < BULK_HDR_LEN || (
                        valid_header(input, allow_vnet) && input.len() < BULK_HDR_LEN + payload_len(input)
                    )
                    &&& final(pending).data::<B>() == input
                    &&& final(chunk).data().len() == 0
                },
                Ok(Some((seq, vnet, payload))) => {
                    &&& valid_header(input, allow_vnet)
                    &&& input.len() >= BULK_HDR_LEN + payload_len(input)
                    &&& seq == sequence(input)
                    &&& vnet == has_vnet(input)
                    &&& payload.data().len() == payload_len(input)
                    &&& payload.data() == input.skip(12).take(payload_len(input))
                    &&& final(chunk).data() == input.skip(BULK_HDR_LEN + payload_len(input))
                    &&& final(pending).data::<B>().len() == 0
                    &&& input == wire_header(seq, vnet, payload.data().len() as u32)
                                 + payload.data() + final(chunk).data()
                    &&& old(pending).data::<B>().len() <= BULK_HDR_LEN ==>
                        final(pending).slab() == old(pending).slab()
                },
            }
        }),
{
    let ghost input = pending.data::<B>() + chunk.data();
    let h = match read_header(pending, chunk, allow_vnet) {
        Err(()) => return Err(()),
        Ok(None) => return Ok(None),
        Ok(Some(h)) => h,
    };
    proof {
        encode_decoded(input, allow_vnet);
        assert(h.wire() == input.take(12));
        vstd::bytes::lemma_auto_spec_u64_to_from_le_bytes();
        assert(old(pending).data::<B>().len() <= BULK_HDR_LEN ==> pending.slab.data().len() == 0);
    }
    pending.used = 0;
    match take_payload(&mut pending.slab, chunk, h.len) {
        None => {
            pending.header = Some(h);
            assert(pending.data::<B>() =~= input);
            Ok(None)
        },
        Some(payload) => {
            pending.header = None;
            assert(chunk.data() =~= input.skip(12 + h.len));
            assert(h.wire() + payload.data() + chunk.data() =~= input);
            Ok(Some((h.seq, h.vnet, payload)))
        },
    }
}

} // verus!
