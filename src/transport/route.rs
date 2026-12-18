//! The control plane supplies immutable routes sorted by preference. A
//! source route is authorization for its advertising hub, not every hub.
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, Debug, Default)]
pub struct Subnet {
    pub first: u32,
    pub last: u32,
}

impl Subnet {
    pub open spec fn covers(self, addr: u32) -> bool {
        self.first <= addr <= self.last
    }

    #[inline]
    pub fn contains(&self, addr: u32) -> (yes: bool)
        ensures yes == self.covers(addr),
    {
        self.first <= addr && addr <= self.last
    }
}

#[derive(Debug)]
pub enum Target<'a, P> {
    Direct(&'a P),
    ViaHub(&'a P),
}

pub open spec fn routed<P>(routes: Seq<(Subnet, P)>, dst: u32, n: int) -> bool {
    exists|i: int| 0 <= i < n && (#[trigger] routes[i]).0.covers(dst)
}

/// Direct ownership wins, followed by the first advertised route and finally
/// local spoke forwarding. An unrelated destination has no default route.
#[inline]
pub fn lookup_target<'a, P>(
    dst: u32, direct: Option<&'a P>, routes: &'a [(Subnet, P)], local: Subnet, fallback: Option<&'a P>,
) -> (target: Option<Target<'a, P>>)
    ensures match direct {
        Some(p) => target == Some(Target::Direct(p)),
        None => if routed(routes@, dst, routes.len() as int) {
            exists|i: int| 0 <= i < routes.len() && {
                &&& routes@[i].0.covers(dst)
                &&& !#[trigger] routed(routes@, dst, i)
                &&& target == Some(Target::ViaHub(&routes@[i].1))
            }
        } else {
            target == match fallback {
                Some(p) if local.covers(dst) => Some(Target::ViaHub(p)),
                _ => None,
            }
        },
    },
{
    if let Some(p) = direct { return Some(Target::Direct(p)); }
    let mut i = 0usize;
    while i < routes.len()
        invariant i <= routes.len(), direct.is_none(), !routed(routes@, dst, i as int),
        decreases routes.len() - i,
    {
        if routes[i].0.contains(dst) { return Some(Target::ViaHub(&routes[i].1)); }
        i += 1;
    }
    if local.contains(dst) {
        if let Some(p) = fallback { return Some(Target::ViaHub(p)); }
    }
    None
}

pub trait Peer {
    spec fn identity(&self) -> [u8; 32];
    fn endpoint(&self) -> (id: &[u8; 32])
        ensures *id == self.identity();
}

#[inline]
fn same_endpoint(a: &[u8; 32], b: &[u8; 32]) -> (same: bool)
    ensures same == (a@ == b@),
{
    let same = *a == *b;
    if same {
        assert(a@ =~= b@);
    }
    same
}

pub open spec fn authorized<P: Peer>(
    routes: Seq<(Subnet, P)>, src: u32, id: [u8; 32], n: int,
) -> bool {
    exists|i: int| 0 <= i < n && (#[trigger] routes[i]).0.covers(src) && routes[i].1.identity()@ == id@
}

#[inline]
pub fn valid_hub_source<P: Peer>(src: u32, id: &[u8; 32], routes: &[(Subnet, P)],
    local: Subnet, fallback: Option<&P>) -> (ok: bool)
    ensures ok == (authorized(routes@, src, *id, routes.len() as int) ||
        (local.covers(src) && (fallback matches Some(p) && p.identity()@ == id@))),
{
    let mut i = 0usize;
    while i < routes.len()
        invariant i <= routes.len(), !authorized(routes@, src, *id, i as int),
        decreases routes.len() - i,
    {
        if routes[i].0.contains(src) && same_endpoint(routes[i].1.endpoint(), id) { return true; }
        i += 1;
    }
    match fallback {
        Some(p) => local.contains(src) && same_endpoint(p.endpoint(), id),
        None => false,
    }
}

/// A route observation is specific to this lookup; a connection can still
/// close before a later send. Admission checks the live pipe state again.
pub trait Pipe {
    spec fn range(&self) -> Subnet;
    spec fn open(&self) -> bool;

    fn subnet(&self) -> (s: Subnet)
        ensures s == self.range();
    fn available(&self) -> (ok: bool)
        ensures ok == self.open();
}

pub open spec fn available<P: Pipe>(pipes: Seq<P>, dst: u32, n: int) -> bool {
    exists|i: int| 0 <= i < n && (#[trigger] pipes[i]).range().covers(dst) && pipes[i].open()
}

#[inline]
pub fn lookup_pipe<P: Pipe>(pipes: &[P], dst: u32) -> (r: Option<&P>)
    ensures match r {
        None => !available(pipes@, dst, pipes.len() as int),
        Some(p) => {
            &&& p.range().covers(dst) && p.open()
            &&& exists|i: int| 0 <= i < pipes.len() && *p == pipes@[i] && !#[trigger] available(pipes@, dst, i)
        },
    },
{
    let mut i = 0usize;
    while i < pipes.len()
        invariant i <= pipes.len(), !available(pipes@, dst, i as int),
        decreases pipes.len() - i,
    {
        if pipes[i].subnet().contains(dst) && pipes[i].available() { return Some(&pipes[i]); }
        i += 1;
    }
    None
}

} // verus!
