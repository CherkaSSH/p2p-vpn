//! Stateful inbound L3/L4 port firewall with lock-free rule reloads and per-peer conntrack.
//!
//! When disabled (default), the datapath takes a single relaxed `AtomicBool` check per batch
//! and performs zero packet parsing or locking. When enabled, inbound packets from peers are
//! checked against:
//! 1. Per-peer outbound conntrack (allows replies to outbound TCP/UDP/ICMP flows; never bare TCP SYN).
//! 2. Ordered user rules (first match wins, optional port range and peer scope).
//! 3. `allow_icmp` (for ICMP packets) and `default_policy` (`deny` or `allow`).
//!
//! Non-initial IPv4 fragments (`frag_off != 0`) are dropped whenever the firewall is enabled so
//! L4 port filtering cannot be bypassed via fragmentation.

use std::{
    fmt,
    net::Ipv4Addr,
    str::FromStr,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use arc_swap::{ArcSwap, Guard};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::transport::flow::{ICMP_ECHO_REPLY, ICMP_ECHO_REQUEST, TCP_FLAG_ACK, TCP_FLAG_SYN};
pub use crate::transport::{
    flow::{FlowKey, L4Packet, parse_ipv4_l4},
    ipv4::IP_PROTO_ICMP,
};
use crate::{
    VpnError,
    packet::{IP_PROTO_TCP, IP_PROTO_UDP},
    transport::{filter, track},
};

/// Maximum rules accepted in configuration.
pub const MAX_FIREWALL_RULES: usize = 256;

static MONOTONIC_EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

#[inline]
fn monotonic_ms() -> u64 {
    MONOTONIC_EPOCH.elapsed().as_millis() as u64
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FirewallAction {
    Allow,
    #[default]
    Deny,
}

impl fmt::Display for FirewallAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allow => f.write_str("allow"),
            Self::Deny => f.write_str("deny"),
        }
    }
}

impl FromStr for FirewallAction {
    type Err = VpnError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "allow" | "accept" => Ok(Self::Allow),
            "deny" | "drop" | "block" => Ok(Self::Deny),
            other => Err(VpnError::Config(format!(
                "invalid firewall action {other:?}: expected allow or deny"
            ))),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FirewallProto {
    #[default]
    Any,
    Tcp,
    Udp,
    Icmp,
}

impl fmt::Display for FirewallProto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => f.write_str("any"),
            Self::Tcp => f.write_str("tcp"),
            Self::Udp => f.write_str("udp"),
            Self::Icmp => f.write_str("icmp"),
        }
    }
}

impl FromStr for FirewallProto {
    type Err = VpnError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "any" | "*" | "all" => Ok(Self::Any),
            "tcp" => Ok(Self::Tcp),
            "udp" => Ok(Self::Udp),
            "icmp" => Ok(Self::Icmp),
            other => Err(VpnError::Config(format!(
                "invalid firewall protocol {other:?}: expected tcp, udp, icmp, or any"
            ))),
        }
    }
}

/// One inbound firewall rule evaluated in order (first match wins).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FirewallRule {
    pub action: FirewallAction,
    #[serde(default)]
    pub proto: FirewallProto,
    /// Destination port or inclusive range start (`0` means any port).
    #[serde(default)]
    pub port_start: u16,
    /// Inclusive range end (`0` means single port `port_start`).
    #[serde(default)]
    pub port_end: u16,
    /// Optional peer filter: an IPv4 address or endpoint ID (full or prefix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// Optional human-readable label (e.g. `"SSH"`, `"Minecraft"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl FirewallRule {
    /// Normalizes `port_end` (filling single-port end) and trims `peer`/`comment`.
    pub fn normalized(mut self) -> Self {
        if self.port_start > 0 && self.port_end == 0 {
            self.port_end = self.port_start;
        }
        if self.proto == FirewallProto::Icmp {
            self.port_start = 0;
            self.port_end = 0;
        }
        self.peer = self
            .peer
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty() && p != "*");
        self.comment = self.comment.trim().chars().take(64).collect();
        self
    }

    pub fn validate(&self) -> Result<(), VpnError> {
        if self.proto == FirewallProto::Icmp && (self.port_start != 0 || self.port_end != 0) {
            return Err(VpnError::Config(
                "ICMP firewall rules cannot specify a port".into(),
            ));
        }
        if self.port_start == 0 && self.port_end != 0 {
            return Err(VpnError::Config(
                "firewall rule has port_end without port_start".into(),
            ));
        }
        if self.port_start > 0 && self.port_end != 0 && self.port_end < self.port_start {
            return Err(VpnError::Config(format!(
                "invalid firewall port range {}-{}",
                self.port_start, self.port_end
            )));
        }
        if let Some(peer) = &self.peer {
            let trimmed = peer.trim();
            if trimmed.is_empty() {
                return Err(VpnError::Config(
                    "firewall peer filter cannot be empty".into(),
                ));
            }
            if trimmed.parse::<Ipv4Addr>().is_err()
                && !trimmed.chars().all(|c| c.is_ascii_alphanumeric())
            {
                return Err(VpnError::Config(format!(
                    "invalid firewall peer filter {trimmed:?}: expected IPv4 address or endpoint ID prefix"
                )));
            }
        }
        Ok(())
    }

    pub fn port_display(&self) -> String {
        if self.proto == FirewallProto::Icmp {
            return "-".into();
        }
        if self.port_start == 0 {
            "*".into()
        } else if self.port_end == 0 || self.port_end == self.port_start {
            self.port_start.to_string()
        } else {
            format!("{}-{}", self.port_start, self.port_end)
        }
    }

    /// Parses `"*"` / `"any"` / `"22"` / `"8000-8100"` into `(port_start, port_end)`.
    pub fn parse_ports(spec: &str) -> Result<(u16, u16), VpnError> {
        let s = spec.trim();
        if s.is_empty() || s == "*" || s.eq_ignore_ascii_case("any") {
            return Ok((0, 0));
        }
        if let Some((a, b)) = s.split_once('-') {
            let start: u16 = a
                .trim()
                .parse()
                .map_err(|_| VpnError::Config(format!("invalid start port in {spec:?}")))?;
            let end: u16 = b
                .trim()
                .parse()
                .map_err(|_| VpnError::Config(format!("invalid end port in {spec:?}")))?;
            if start == 0 || end < start {
                return Err(VpnError::Config(format!(
                    "invalid port range {spec:?}: expected 1..=65535 with start <= end"
                )));
            }
            Ok((start, end))
        } else {
            let port: u16 = s
                .parse()
                .map_err(|_| VpnError::Config(format!("invalid port {spec:?}")))?;
            if port == 0 {
                return Err(VpnError::Config("port must be in 1..=65535 (or *)".into()));
            }
            Ok((port, port))
        }
    }
}

/// Inbound firewall configuration persisted under `[security.firewall]` in `config.toml`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FirewallConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub default_policy: FirewallAction,
    #[serde(default = "default_true")]
    pub allow_icmp: bool,
    #[serde(default)]
    pub rules: Vec<FirewallRule>,
}

fn default_true() -> bool {
    true
}

impl Default for FirewallConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_policy: FirewallAction::Deny,
            allow_icmp: true,
            rules: Vec::new(),
        }
    }
}

impl FirewallConfig {
    pub fn validate(&self) -> Result<(), VpnError> {
        if self.rules.len() > MAX_FIREWALL_RULES {
            return Err(VpnError::Config(format!(
                "too many firewall rules ({} > {MAX_FIREWALL_RULES})",
                self.rules.len()
            )));
        }
        for rule in &self.rules {
            rule.validate()?;
        }
        Ok(())
    }
}

fn compile_rule(rule: &FirewallRule) -> filter::Rule {
    let peer = match rule.peer.as_deref().map(str::trim) {
        None | Some("" | "*") => filter::Scope::Any,
        Some(s) => match s.parse::<Ipv4Addr>() {
            Ok(ip) => filter::Scope::Ip(ip.into()),
            Err(_) => filter::Scope::Prefix(s.to_ascii_lowercase().into_bytes()),
        },
    };
    let proto = match rule.proto {
        FirewallProto::Any => None,
        FirewallProto::Tcp => Some(IP_PROTO_TCP),
        FirewallProto::Udp => Some(IP_PROTO_UDP),
        FirewallProto::Icmp => Some(IP_PROTO_ICMP),
    };
    filter::Rule {
        allow: rule.action == FirewallAction::Allow,
        proto,
        start: rule.port_start,
        end: if rule.port_end == 0 {
            rule.port_start
        } else {
            rule.port_end
        },
        peer,
    }
}

/// Immutable compiled firewall snapshot read lock-free on the datapath.
#[derive(Clone, Debug)]
pub struct CompiledFirewall {
    pub enabled: bool,
    pub default_policy: FirewallAction,
    pub allow_icmp: bool,
    rules: Vec<filter::Rule>,
    raw: FirewallConfig,
}

impl CompiledFirewall {
    pub fn compile(cfg: &FirewallConfig) -> Self {
        let rules = cfg.rules.iter().map(compile_rule).collect();
        Self {
            enabled: cfg.enabled,
            default_policy: cfg.default_policy,
            allow_icmp: cfg.allow_icmp,
            rules,
            raw: cfg.clone(),
        }
    }

    pub fn config(&self) -> &FirewallConfig {
        &self.raw
    }

    /// Evaluates one inbound IPv4 packet from `(peer_id_lower, peer_ip)`.
    /// Returns `true` if allowed, `false` if dropped.
    #[inline]
    pub fn allow_inbound(
        &self,
        peer_id_lower: &str,
        peer_ip: Ipv4Addr,
        ip_pkt: &[u8],
        conntrack: &PeerConntrack,
        cache: &mut RxFlowCache,
    ) -> bool {
        self.allow_frame(
            peer_id_lower,
            peer_ip.into(),
            ip_pkt,
            false,
            conntrack,
            cache,
        )
    }

    /// Only call with `gso` after validating the peer's virtio header.
    #[inline]
    pub(crate) fn allow_frame(
        &self,
        id: &str,
        source: u32,
        pkt: &[u8],
        gso: bool,
        conntrack: &PeerConntrack,
        cache: &mut RxFlowCache,
    ) -> bool {
        filter::allow_inbound(
            self.enabled,
            &self.rules,
            self.default_policy == FirewallAction::Allow,
            self.allow_icmp,
            id.as_bytes(),
            source,
            pkt,
            gso,
            &mut Replies { conntrack, cache },
        )
    }
}

/// Shared, live-reloadable firewall handle passed to mesh + datapath tasks.
#[derive(Debug)]
pub struct FirewallHandle {
    enabled: AtomicBool,
    inner: ArcSwap<CompiledFirewall>,
}

impl FirewallHandle {
    pub fn new(cfg: &FirewallConfig) -> Self {
        Self {
            enabled: AtomicBool::new(cfg.enabled),
            inner: ArcSwap::from_pointee(CompiledFirewall::compile(cfg)),
        }
    }

    pub fn update(&self, cfg: &FirewallConfig) {
        let compiled = Arc::new(CompiledFirewall::compile(cfg));
        self.inner.store(compiled);
        self.enabled.store(cfg.enabled, Ordering::Release);
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    #[inline]
    pub fn load(&self) -> Guard<Arc<CompiledFirewall>> {
        self.inner.load()
    }

    pub fn config(&self) -> FirewallConfig {
        self.inner.load().config().clone()
    }
}

impl Default for FirewallHandle {
    fn default() -> Self {
        Self::new(&FirewallConfig::default())
    }
}

/// Per-task caches are scoped to a connection and remote IP, not just ports.
#[derive(Default, Clone, Copy)]
pub struct TxFlowCache(track::FlowCache);

#[derive(Default, Clone, Copy)]
pub struct RxFlowCache(track::FlowCache);

struct Replies<'a> {
    conntrack: &'a PeerConntrack,
    cache: &'a mut RxFlowCache,
}

impl filter::Replies for Replies<'_> {
    #[inline]
    fn check(&mut self, key: FlowKey) -> bool {
        self.conntrack.matches_inbound(key, self.cache)
    }
}

// Both firewall and federation use the same locked-map adapter.
impl<K: Copy + Eq + std::hash::Hash, V: Copy> track::Table<K, V> for FxHashMap<K, V> {
    fn size(&self) -> usize {
        self.len()
    }

    fn lookup(&self, k: K) -> Option<V> {
        self.get(&k).copied()
    }

    fn put(&mut self, k: K, v: V) {
        self.insert(k, v);
    }

    fn remove_key(&mut self, k: K) {
        self.remove(&k);
    }

    fn retain_if<F: Fn(K, V) -> bool>(&mut self, f: F) {
        self.retain(|k, v| f(*k, *v));
    }
}

impl track::PeerTable for FxHashMap<FlowKey, u64> {
    fn oldest(&self) -> Option<FlowKey> {
        self.iter().min_by_key(|(_, ts)| **ts).map(|(k, _)| *k)
    }
}

/// Per-peer outbound connection-tracking table.
#[derive(Debug, Default)]
pub struct PeerConntrack {
    flows: Mutex<FxHashMap<FlowKey, u64>>,
}

impl PeerConntrack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an outbound IPv4 packet sent from this node to the peer so its
    /// return traffic is allowed through an inbound firewall.
    #[inline]
    pub fn record_outbound(&self, peer_ptr: usize, ip_pkt: &[u8], cache: &mut TxFlowCache) {
        self.record_frame(peer_ptr, ip_pkt, false, cache);
    }

    #[inline]
    pub(crate) fn record_frame(&self, peer: usize, pkt: &[u8], gso: bool, cache: &mut TxFlowCache) {
        let now = monotonic_ms();
        if let Some(key) = track::outbound(peer, pkt, gso, &cache.0, now) {
            let mut map = self.flows.lock().unwrap_or_else(|e| e.into_inner());
            track::record_outbound(&mut *map, key, now);
            cache.0.remember(peer, key, now);
        }
    }

    /// Returns `true` for the reverse direction of an active outbound flow.
    #[inline]
    pub fn matches_inbound(&self, key: FlowKey, cache: &mut RxFlowCache) -> bool {
        let now = monotonic_ms();
        let peer = std::ptr::from_ref(self).addr();
        if cache.0.hit(peer, key, now) {
            return true;
        }
        let mut map = self.flows.lock().unwrap_or_else(|e| e.into_inner());
        let matched = track::matches_inbound(&mut *map, key, now);
        if matched {
            cache.0.remember(peer, key, now);
        }
        matched
    }

    pub fn clear(&self) {
        self.flows.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ipv4_tcp(src: Ipv4Addr, dst: Ipv4Addr, sport: u16, dport: u16, flags: u8) -> Vec<u8> {
        let total = 40u16;
        let mut pkt = vec![0u8; total as usize];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&total.to_be_bytes());
        pkt[9] = IP_PROTO_TCP;
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        pkt[20..22].copy_from_slice(&sport.to_be_bytes());
        pkt[22..24].copy_from_slice(&dport.to_be_bytes());
        pkt[32] = 0x50;
        pkt[33] = flags;
        pkt
    }

    fn build_ipv4_udp(src: Ipv4Addr, dst: Ipv4Addr, sport: u16, dport: u16) -> Vec<u8> {
        let total = 28u16;
        let mut pkt = vec![0u8; total as usize];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&total.to_be_bytes());
        pkt[9] = IP_PROTO_UDP;
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        pkt[20..22].copy_from_slice(&sport.to_be_bytes());
        pkt[22..24].copy_from_slice(&dport.to_be_bytes());
        pkt[24..26].copy_from_slice(&8u16.to_be_bytes());
        pkt
    }

    fn build_ipv4_icmp(src: Ipv4Addr, dst: Ipv4Addr, icmp_type: u8, id: u16) -> Vec<u8> {
        let total = 28u16;
        let mut pkt = vec![0u8; total as usize];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&total.to_be_bytes());
        pkt[9] = IP_PROTO_ICMP;
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        pkt[20] = icmp_type;
        pkt[24..26].copy_from_slice(&id.to_be_bytes());
        pkt
    }

    #[test]
    fn disabled_firewall_allows_all_traffic() {
        let fw = CompiledFirewall::compile(&FirewallConfig::default());
        let ct = PeerConntrack::new();
        let mut rx = RxFlowCache::default();
        let pkt = build_ipv4_tcp(
            Ipv4Addr::new(10, 100, 0, 2),
            Ipv4Addr::new(10, 100, 0, 1),
            40000,
            80,
            TCP_FLAG_SYN,
        );
        assert!(fw.allow_inbound("abcdef", Ipv4Addr::new(10, 100, 0, 2), &pkt, &ct, &mut rx));
    }

    #[test]
    fn default_deny_enforces_port_ranges_peer_scope_and_first_match() {
        let cfg = FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Deny,
            allow_icmp: false,
            rules: vec![
                // Deny 8080 even though 8000-8100 is allowed below (first match wins).
                FirewallRule {
                    action: FirewallAction::Deny,
                    proto: FirewallProto::Tcp,
                    port_start: 8080,
                    port_end: 8080,
                    peer: None,
                    comment: "block admin".into(),
                },
                FirewallRule {
                    action: FirewallAction::Allow,
                    proto: FirewallProto::Tcp,
                    port_start: 8000,
                    port_end: 8100,
                    peer: None,
                    comment: "apps".into(),
                },
                FirewallRule {
                    action: FirewallAction::Allow,
                    proto: FirewallProto::Tcp,
                    port_start: 22,
                    port_end: 22,
                    peer: Some("10.100.0.2".into()),
                    comment: "ssh from peer 2 only".into(),
                },
                FirewallRule {
                    action: FirewallAction::Allow,
                    proto: FirewallProto::Udp,
                    port_start: 25565,
                    port_end: 25565,
                    peer: Some("deadbeef".into()),
                    comment: "mc from id prefix".into(),
                },
            ],
        };
        cfg.validate().unwrap();
        let fw = CompiledFirewall::compile(&cfg);
        let ct = PeerConntrack::new();
        let mut rx = RxFlowCache::default();
        let local = Ipv4Addr::new(10, 100, 0, 1);
        let p2 = Ipv4Addr::new(10, 100, 0, 2);
        let p3 = Ipv4Addr::new(10, 100, 0, 3);

        // 8080 denied by first rule; 8081 allowed by range; 80 denied by default.
        assert!(!fw.allow_inbound(
            "aaaa",
            p2,
            &build_ipv4_tcp(p2, local, 50000, 8080, TCP_FLAG_SYN),
            &ct,
            &mut rx
        ));
        assert!(fw.allow_inbound(
            "aaaa",
            p2,
            &build_ipv4_tcp(p2, local, 50000, 8081, TCP_FLAG_SYN),
            &ct,
            &mut rx
        ));
        assert!(!fw.allow_inbound(
            "aaaa",
            p2,
            &build_ipv4_tcp(p2, local, 50000, 80, TCP_FLAG_SYN),
            &ct,
            &mut rx
        ));

        // SSH allowed only from 10.100.0.2, not 10.100.0.3.
        assert!(fw.allow_inbound(
            "aaaa",
            p2,
            &build_ipv4_tcp(p2, local, 50000, 22, TCP_FLAG_SYN),
            &ct,
            &mut rx
        ));
        assert!(!fw.allow_inbound(
            "bbbb",
            p3,
            &build_ipv4_tcp(p3, local, 50000, 22, TCP_FLAG_SYN),
            &ct,
            &mut rx
        ));

        // Peer endpoint ID prefix match.
        assert!(fw.allow_inbound(
            "deadbeef1234",
            p3,
            &build_ipv4_udp(p3, local, 40000, 25565),
            &ct,
            &mut rx
        ));
        assert!(!fw.allow_inbound(
            "cafebabe1234",
            p3,
            &build_ipv4_udp(p3, local, 40000, 25565),
            &ct,
            &mut rx
        ));

        // ICMP blocked when allow_icmp = false and default = deny.
        assert!(!fw.allow_inbound(
            "aaaa",
            p2,
            &build_ipv4_icmp(p2, local, ICMP_ECHO_REQUEST, 42),
            &ct,
            &mut rx
        ));
    }

    #[test]
    fn stateful_conntrack_allows_outbound_replies_and_blocks_reverse_syn() {
        let cfg = FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Deny,
            allow_icmp: false,
            rules: vec![],
        };
        let fw = CompiledFirewall::compile(&cfg);
        let ct = PeerConntrack::new();
        let mut tx = TxFlowCache::default();
        let mut rx = RxFlowCache::default();
        let local = Ipv4Addr::new(10, 100, 0, 1);
        let peer = Ipv4Addr::new(10, 100, 0, 2);

        // Local initiates TCP connection local:54321 -> peer:443.
        let out_syn = build_ipv4_tcp(local, peer, 54321, 443, TCP_FLAG_SYN);
        ct.record_outbound(1, &out_syn, &mut tx);

        // Peer replies with SYN+ACK and ACK: allowed!
        let in_synack = build_ipv4_tcp(peer, local, 443, 54321, TCP_FLAG_SYN | TCP_FLAG_ACK);
        let in_ack = build_ipv4_tcp(peer, local, 443, 54321, TCP_FLAG_ACK);
        assert!(fw.allow_inbound("peer", peer, &in_synack, &ct, &mut rx));
        assert!(fw.allow_inbound("peer", peer, &in_ack, &ct, &mut rx));

        // Peer tries bare SYN on same ports (reverse connection attempt): blocked!
        let in_bare_syn = build_ipv4_tcp(peer, local, 443, 54321, TCP_FLAG_SYN);
        assert!(!fw.allow_inbound("peer", peer, &in_bare_syn, &ct, &mut rx));

        // Outbound ICMP ping allows inbound echo reply even with allow_icmp = false.
        let out_ping = build_ipv4_icmp(local, peer, ICMP_ECHO_REQUEST, 99);
        ct.record_outbound(1, &out_ping, &mut tx);
        let in_pong = build_ipv4_icmp(peer, local, ICMP_ECHO_REPLY, 99);
        assert!(fw.allow_inbound("peer", peer, &in_pong, &ct, &mut rx));
    }

    #[test]
    fn hub_return_traffic_is_scoped_to_the_actual_remote_ip() {
        let fw = CompiledFirewall::compile(&FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Deny,
            ..Default::default()
        });
        let ct = PeerConntrack::new();
        let mut rx = RxFlowCache::default();
        let local = Ipv4Addr::new(10, 0, 0, 1);
        let remote = Ipv4Addr::new(10, 1, 0, 2);
        let other = Ipv4Addr::new(10, 1, 0, 3);
        ct.record_outbound(
            1,
            &build_ipv4_udp(local, remote, 4000, 53),
            &mut TxFlowCache::default(),
        );
        for (src, expected) in [(other, false), (remote, true), (other, false)] {
            let reply = build_ipv4_udp(src, local, 53, 4000);
            assert_eq!(fw.allow_inbound("hub", src, &reply, &ct, &mut rx), expected);
        }
    }

    #[test]
    fn non_initial_ip_fragments_are_dropped_when_enabled() {
        let cfg = FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Allow,
            allow_icmp: true,
            rules: vec![],
        };
        let fw = CompiledFirewall::compile(&cfg);
        let ct = PeerConntrack::new();
        let mut rx = RxFlowCache::default();
        let mut pkt = build_ipv4_tcp(
            Ipv4Addr::new(10, 100, 0, 2),
            Ipv4Addr::new(10, 100, 0, 1),
            50000,
            22,
            TCP_FLAG_SYN,
        );
        // Set non-zero IPv4 fragment offset (bytes 6..8).
        pkt[6] = 0x00;
        pkt[7] = 0x05;
        assert!(!fw.allow_inbound("peer", Ipv4Addr::new(10, 100, 0, 2), &pkt, &ct, &mut rx));
    }

    #[test]
    fn port_parsing_and_validation() {
        assert_eq!(FirewallRule::parse_ports("*").unwrap(), (0, 0));
        assert_eq!(FirewallRule::parse_ports("22").unwrap(), (22, 22));
        assert_eq!(
            FirewallRule::parse_ports("8000-8100").unwrap(),
            (8000, 8100)
        );
        assert!(FirewallRule::parse_ports("0").is_err());
        assert!(FirewallRule::parse_ports("9000-8000").is_err());

        let bad_icmp = FirewallRule {
            action: FirewallAction::Allow,
            proto: FirewallProto::Icmp,
            port_start: 22,
            port_end: 22,
            peer: None,
            comment: String::new(),
        };
        assert!(bad_icmp.validate().is_err());
    }
}
