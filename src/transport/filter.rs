//! Inbound decisions over one immutable rule snapshot. Conntrack is consulted
//! only for a reply key; fragments without L4 headers cannot match a rule.
use super::flow::*;
use super::ipv4::*;
use vstd::prelude::*;

verus! {

#[derive(Clone, Debug)]
pub enum Scope {
    Any,
    Ip(u32),
    Prefix(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub allow: bool,
    pub proto: Option<u8>,
    pub start: u16,
    pub end: u16,
    pub peer: Scope,
}

pub open spec fn scope_matches(peer: Scope, id: Seq<u8>, ip: u32) -> bool {
    match peer {
        Scope::Any => true,
        Scope::Ip(addr) => addr == ip,
        Scope::Prefix(p) => p@.is_prefix_of(id),
    }
}

#[inline]
fn matches_peer(peer: &Scope, id: &[u8], ip: u32) -> (ok: bool)
    ensures ok == scope_matches(*peer, id@, ip),
{
    match peer {
        Scope::Any => true,
        Scope::Ip(addr) => *addr == ip,
        Scope::Prefix(p) => {
            if p.len() > id.len() { return false; }
            let mut i = 0usize;
            while i < p.len()
                invariant
                    i <= p.len() <= id.len(),
                    *peer == Scope::Prefix(*p),
                    forall|j: int| 0 <= j < i ==> p@[j] == id@[j],
                decreases p.len() - i,
            {
                if p[i] != id[i] {
                    assert(p@[i as int] != id@.take(p.len() as int)[i as int]);
                    assert(!p@.is_prefix_of(id@));
                    return false;
                }
                i += 1;
            }
            assert(p@ =~= id@.take(p.len() as int));
            true
        },
    }
}

pub open spec fn applies(r: Rule, id: Seq<u8>, ip: u32, proto: u8, port: Option<u16>) -> bool {
    &&& scope_matches(r.peer, id, ip)
    &&& r.proto.is_none() || r.proto == Some(proto)
    &&& r.start == 0 || (port matches Some(p) && r.start <= p <= r.end)
}

#[inline]
fn matches_rule(r: &Rule, id: &[u8], ip: u32, proto: u8, port: Option<u16>) -> (ok: bool)
    ensures ok == applies(*r, id@, ip, proto, port),
{
    if let Some(p) = r.proto {
        if p != proto { return false; }
    }
    if r.start != 0 {
        let Some(p) = port else { return false; };
        if p < r.start || p > r.end { return false; }
    }
    matches_peer(&r.peer, id, ip)
}

pub open spec fn no_match(rules: Seq<Rule>, id: Seq<u8>, ip: u32, proto: u8, port: Option<u16>, n: int) -> bool {
    forall|i: int| 0 <= i < n ==> !applies(#[trigger] rules[i], id, ip, proto, port)
}

/// The default applies only if no rule matches. Otherwise the result must
/// be explained by a matching rule with no earlier match.
pub open spec fn ordered_result(rules: Seq<Rule>, id: Seq<u8>, ip: u32, proto: u8,
    port: Option<u16>, default: bool, result: bool) -> bool {
    ||| (no_match(rules, id, ip, proto, port, rules.len() as int) && result == default)
    ||| exists|i: int| 0 <= i < rules.len() && {
        &&& applies(rules[i], id, ip, proto, port)
        &&& #[trigger] no_match(rules, id, ip, proto, port, i)
        &&& result == rules[i].allow
    }
}

#[inline]
fn eval_rules(rules: &[Rule], id: &[u8], ip: u32, proto: u8, port: Option<u16>, default: bool)
    -> (result: bool)
    ensures ordered_result(rules@, id@, ip, proto, port, default, result),
{
    let mut i = 0usize;
    while i < rules.len()
        invariant i <= rules.len(), no_match(rules@, id@, ip, proto, port, i as int),
        decreases rules.len() - i,
    {
        if matches_rule(&rules[i], id, ip, proto, port) {
            return rules[i].allow;
        }
        i += 1;
    }
    default
}

pub trait Replies {
    spec fn tracked(&self, key: FlowKey) -> bool;

    fn check(&mut self, key: FlowKey) -> (ok: bool)
        ensures ok == old(self).tracked(key);
}

pub open spec fn verdict<C: Replies>(rules: Seq<Rule>, id: Seq<u8>, src: u32, packet: Seq<u8>, gso: bool,
    default: bool, icmp: bool, ct: &C, result: bool) -> bool {
    match decode(packet, gso) {
        None | Some(L4Packet::NonInitialFragment) => !result,
        Some(l4) => {
            if flow_key(l4, src, true) matches Some(k) && ct.tracked(k) {
                result
            } else {
                match l4 {
                    L4Packet::Tcp { dst_port, .. } => ordered_result(rules, id, src, 6, Some(dst_port), default, result),
                    L4Packet::Udp { dst_port, .. } => ordered_result(rules, id, src, 17, Some(dst_port), default, result),
                    L4Packet::Icmp { .. } => ordered_result(rules, id, src, 1, None, default || icmp, result),
                    L4Packet::Other(p) => ordered_result(rules, id, src, p, None, default, result),
                    L4Packet::NonInitialFragment => false,
                }
            }
        },
    }
}

#[inline]
pub fn allow_inbound<C: Replies>(
    enabled: bool, rules: &[Rule], default: bool, icmp: bool,
    id: &[u8], src: u32, packet: &[u8], gso: bool, ct: &mut C,
) -> (ok: bool)
    ensures
        !enabled ==> ok && *final(ct) == *old(ct),
        enabled ==> verdict(rules@, id@, src, packet@, gso, default, icmp, old(ct), ok),
        enabled && (decode(packet@, gso).is_none() || decode(packet@, gso) == Some(L4Packet::NonInitialFragment))
            ==> !ok && *final(ct) == *old(ct),
{
    if !enabled { return true; }
    let Some(l4) = parse_l4(packet, gso) else { return false; };
    if let Some(key) = tracking_key(l4, src, true) {
        if ct.check(key) { return true; }
    }
    let (proto, port, fallback) = match l4 {
        L4Packet::NonInitialFragment => return false,
        L4Packet::Tcp { dst_port, .. } => (IP_PROTO_TCP, Some(dst_port), default),
        L4Packet::Udp { dst_port, .. } => (IP_PROTO_UDP, Some(dst_port), default),
        L4Packet::Icmp { .. } => (IP_PROTO_ICMP, None, icmp || default),
        L4Packet::Other(p) => (p, None, default),
    };
    eval_rules(rules, id, src, proto, port, fallback)
}

} // verus!
