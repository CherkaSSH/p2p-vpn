//! Select a lane from observed capacities, then reserve a slot before
//! allocating a sequence number. Capacity observations are not reservations.
use core::future::Future;
use vstd::prelude::*;

verus! {

pub enum Reserve<T> { Ready(T), Full, Closed }

/// The producer owns one handle. Other tasks may concurrently free slots
/// or break the pool. `commit` consumes a Tokio permit and one sequence.
pub trait Pool<F> {
    type Permit;

    spec fn count(&self) -> nat;
    spec fn samples(&self) -> Seq<(usize, usize)>;
    spec fn commits(&self) -> Seq<F>;

    fn len(&self) -> (n: usize)
        ensures n == self.count();
    fn broken(&self) -> bool;
    fn mark_broken(&self);
    fn head(&self) -> u64;

    fn capacity(&mut self, index: usize) -> (n: usize)
        requires index < old(self).count(),
        ensures
            final(self).count() == old(self).count(),
            final(self).commits() == old(self).commits(),
            final(self).samples() == old(self).samples().push((index, n));

    fn reserve(&self, index: usize) -> Reserve<Self::Permit>
        requires index < self.count();

    fn commit(&mut self, permit: Self::Permit, frame: F)
        ensures
            final(self).count() == old(self).count(),
            final(self).commits() == old(self).commits().push(frame);
}

/// Last maximal lane, as in Iterator::max_by_key. There is deliberately no
/// assumption that a queue remains at the sampled capacity.
fn best_lane<F, P: Pool<F>>(pool: &mut P) -> (r: Option<usize>)
    ensures
        final(pool).count() == old(pool).count(),
        final(pool).commits() == old(pool).commits(),
        ({
            let obs = final(pool).samples().skip(old(pool).samples().len() as int);
            &&& obs.len() == old(pool).count()
            &&& forall|j: int| 0 <= j < obs.len() ==> #[trigger] obs[j].0 == j
            &&& match r {
                None => forall|j: int| 0 <= j < obs.len() ==> #[trigger] obs[j].1 == 0,
                Some(k) => {
                    &&& k < obs.len() && obs[k as int].1 > 0
                    &&& forall|j: int| 0 <= j < obs.len() ==> {
                        &&& #[trigger] obs[j].1 <= obs[k as int].1
                        &&& j > k ==> obs[j].1 < obs[k as int].1
                    }
                },
            }
        }),
{
    let n = pool.len();
    let ghost start = pool.samples().len() as int;
    let mut best = 0usize;
    let mut space = 0usize;
    let mut i = 0usize;
    while i < n
        invariant
            n == old(pool).count() == pool.count(), i <= n,
            pool.commits() == old(pool).commits(),
            start == old(pool).samples().len(), pool.samples().len() == start + i,
            i == 0 ==> space == 0,
            i > 0 ==> best < i && pool.samples()[start + best].1 == space,
            forall|j: int| start <= j < start + i ==> {
                &&& (#[trigger] pool.samples()[j]).0 == j - start
                &&& pool.samples()[j].1 <= space
                &&& j > start + best ==> pool.samples()[j].1 < space
            },
        decreases n - i,
    {
        let observed = pool.capacity(i);
        if observed >= space {
            space = observed;
            best = i;
        }
        i += 1;
    }
    proof {
        let obs = pool.samples().skip(start);
        assert forall|j: int| 0 <= j < n implies {
            &&& (#[trigger] obs[j]).0 == j
            &&& obs[j].1 <= space
            &&& j > best ==> obs[j].1 < space
        } by {
            assert(obs[j] == pool.samples()[start + j]);
        }
    }
    if space == 0 { None } else { Some(best) }
}

#[inline]
pub fn usable(n: usize, broken: bool) -> (ok: bool)
    ensures ok == (n > 0 && !broken),
{
    n != 0 && !broken
}

#[inline]
pub fn try_enqueue<F, P: Pool<F>>(pool: &mut P, frame: F) -> (r: Result<(), F>)
    ensures
        final(pool).count() == old(pool).count(),
        match r {
            Ok(()) => final(pool).commits() == old(pool).commits().push(frame),
            Err(f) => f == frame && final(pool).commits() == old(pool).commits(),
        },
{
    if pool.broken() { return Err(frame); }
    let Some(best) = best_lane(pool) else { return Err(frame); };
    match pool.reserve(best) {
        Reserve::Ready(permit) => { pool.commit(permit, frame); Ok(()) },
        Reserve::Closed => { pool.mark_broken(); Err(frame) },
        Reserve::Full => Err(frame),
    }
}

/// `true` in the error means a broken pool (datagram fallback). Timeout
/// returns the identical frame and does not create a hole in the stream.
pub async fn enqueue_wait<F, T, P: Pool<F, Permit = T>, W: FnOnce(usize) -> Fut,
    Fut: Future<Output = Reserve<T>>>(
    pool: &mut P, frame: F, wait: W,
) -> (r: Result<(), (F, bool)>)
    requires forall|i: usize| i < old(pool).count() ==> call_requires(wait, (i,)),
    ensures
        final(pool).count() == old(pool).count(),
        match r {
            Ok(()) => final(pool).commits() == old(pool).commits().push(frame),
            Err((f, _)) => f == frame && final(pool).commits() == old(pool).commits(),
        },
{
    let frame = match try_enqueue(pool, frame) {
        Ok(()) => return Ok(()),
        Err(f) => f,
    };
    let n = pool.len();
    if !usable(n, pool.broken()) { return Err((frame, true)); }
    let idx = (pool.head() % (n as u64)) as usize;
    assert(idx < pool.count());
    match wait(idx).await {
        Reserve::Ready(permit) => { pool.commit(permit, frame); Ok(()) },
        Reserve::Closed => { pool.mark_broken(); Err((frame, true)) },
        Reserve::Full => Err((frame, false)),
    }
}

/// Lane hellos can arrive before the primary stream's capabilities. Publish
/// exactly one nonempty pool, and allow partial publication only on timeout.
pub fn publish(published: bool, have: usize, expected: usize, timeout: bool) -> (ready: bool)
    ensures ready == (!published && have > 0 && (timeout || (expected > 0 && have >= expected))),
{
    !published && have != 0 && (timeout || (expected != 0 && have >= expected))
}

pub const LANE_HELLO_LEN: usize = 34;
pub const LANE_FLAG_VNET_HDR: u8 = 1;

pub fn auth_input(ekm: &[u8; 32], sender: &[u8; 32], receiver: &[u8; 32]) -> (msg: [u8; 96])
    ensures msg@ == ekm@ + sender@ + receiver@,
{
    let mut msg = [0u8; 96];
    msg[..32].copy_from_slice(ekm);
    msg[32..64].copy_from_slice(sender);
    msg[64..].copy_from_slice(receiver);
    assert(msg@ =~= ekm@ + sender@ + receiver@);
    msg
}

/// Prove the exact input to keyed BLAKE3, not a property of the hash itself.
pub fn lane_auth_input(lane: &[u8; 32], primary: &[u8; 32], sender: &[u8; 32], receiver: &[u8; 32])
    -> (msg: [u8; 128])
    ensures msg@ == lane@ + primary@ + sender@ + receiver@,
{
    let mut msg = [0u8; 128];
    msg[..32].copy_from_slice(lane);
    msg[32..64].copy_from_slice(primary);
    msg[64..96].copy_from_slice(sender);
    msg[96..].copy_from_slice(receiver);
    assert(msg@ =~= lane@ + primary@ + sender@ + receiver@);
    msg
}

pub fn hello(mac: &[u8; 32], index: u8, vnet: bool) -> (h: [u8; LANE_HELLO_LEN])
    ensures h@ == mac@ + seq![index, if vnet { 1u8 } else { 0u8 }],
{
    let mut h = [0u8; LANE_HELLO_LEN];
    h[..32].copy_from_slice(mac);
    h[32] = index;
    h[33] = if vnet { LANE_FLAG_VNET_HDR } else { 0 };
    assert(h@ =~= mac@ + seq![index, if vnet { 1u8 } else { 0u8 }]);
    h
}

pub fn parse_hello(h: &[u8; LANE_HELLO_LEN]) -> (r: Option<([u8; 32], u8, bool)>)
    ensures
        r.is_some() == (h@[33] <= 1),
        r matches Some((mac, index, vnet)) ==> {
            &&& mac@ == h@.take(32) && index == h@[32] && vnet == (h@[33] == 1)
            &&& h@ == mac@ + seq![index, if vnet { 1u8 } else { 0u8 }]
        },
{
    if h[33] > LANE_FLAG_VNET_HDR { return None; }
    let mut mac = [0u8; 32];
    mac.copy_from_slice(&h[..32]);
    assert(mac@ =~= h@.take(32));
    assert(h@ =~= mac@ + seq![h@[32], h@[33]]);
    Some((mac, h[32], h[33] == LANE_FLAG_VNET_HDR))
}

/// A server's acknowledgement must name the lane it is answering and cannot
/// enable a capability that the client did not offer.
pub fn accepts_reply(index: u8, offered_vnet: bool, reply: &[u8]) -> (ok: bool)
    ensures ok == (reply.len() == 34 && reply@[32] == index && reply@[33] == if offered_vnet { 1u8 } else { 0u8 }),
{
    reply.len() == 34 && reply[32] == index && reply[33] == if offered_vnet { 1 } else { 0 }
}

} // verus!
