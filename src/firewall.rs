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

use crate::{
    VpnError,
    packet::{IP_PROTO_TCP, IP_PROTO_UDP, IPV4_MIN_HEADER_LEN},
};

pub const IP_PROTO_ICMP: u8 = 1;
#[cfg(test)]
const TCP_FLAG_SYN: u8 = 0x02;
const TCP_FLAG_RST: u8 = 0x04;
const TCP_FLAG_ACK: u8 = 0x10;
const ICMP_ECHO_REPLY: u8 = 0;
const ICMP_ECHO_REQUEST: u8 = 8;

/// Maximum tracked outbound flows per peer (prevents unbounded memory growth).
const MAX_CONNTRACK_PER_PEER: usize = 4096;
/// Refresh interval for cached active flows on the hot path.
const FLOW_CACHE_REFRESH_MS: u64 = 1_000;
/// Idle expiration for tracked outbound flows.
const TCP_FLOW_TTL_MS: u64 = 120_000;
const UDP_FLOW_TTL_MS: u64 = 30_000;
const ICMP_FLOW_TTL_MS: u64 = 15_000;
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
                return Err(VpnError::Config("firewall peer filter cannot be empty".into()));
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

#[derive(Clone, Debug)]
enum PeerMatcher {
    Any,
    Ip(Ipv4Addr),
    IdPrefix(String),
}

impl PeerMatcher {
    fn compile(spec: Option<&str>) -> Self {
        let Some(s) = spec.map(str::trim).filter(|s| !s.is_empty() && *s != "*") else {
            return Self::Any;
        };
        if let Ok(ip) = s.parse::<Ipv4Addr>() {
            Self::Ip(ip)
        } else {
            Self::IdPrefix(s.to_ascii_lowercase())
        }
    }

    #[inline]
    fn matches(&self, peer_id_lower: &str, peer_ip: Ipv4Addr) -> bool {
        match self {
            Self::Any => true,
            Self::Ip(ip) => *ip == peer_ip,
            Self::IdPrefix(prefix) => peer_id_lower.starts_with(prefix.as_str()),
        }
    }
}

#[derive(Clone, Debug)]
struct CompiledRule {
    action: FirewallAction,
    proto: FirewallProto,
    port_start: u16,
    port_end: u16,
    peer: PeerMatcher,
}

impl CompiledRule {
    fn compile(rule: &FirewallRule) -> Self {
        let end = if rule.port_start > 0 && rule.port_end == 0 {
            rule.port_start
        } else {
            rule.port_end
        };
        Self {
            action: rule.action,
            proto: rule.proto,
            port_start: rule.port_start,
            port_end: end,
            peer: PeerMatcher::compile(rule.peer.as_deref()),
        }
    }

    #[inline]
    fn matches_l4(&self, proto: u8, dst_port: Option<u16>) -> bool {
        let proto_ok = match self.proto {
            FirewallProto::Any => true,
            FirewallProto::Tcp => proto == IP_PROTO_TCP,
            FirewallProto::Udp => proto == IP_PROTO_UDP,
            FirewallProto::Icmp => proto == IP_PROTO_ICMP,
        };
        if !proto_ok {
            return false;
        }
        if self.port_start == 0 {
            return true;
        }
        match dst_port {
            Some(p) => p >= self.port_start && p <= self.port_end,
            None => false,
        }
    }
}

/// Immutable compiled firewall snapshot read lock-free on the datapath.
#[derive(Clone, Debug)]
pub struct CompiledFirewall {
    pub enabled: bool,
    pub default_policy: FirewallAction,
    pub allow_icmp: bool,
    rules: Vec<CompiledRule>,
    raw: FirewallConfig,
}

impl CompiledFirewall {
    pub fn compile(cfg: &FirewallConfig) -> Self {
        let rules = cfg.rules.iter().map(CompiledRule::compile).collect();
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
        if !self.enabled {
            return true;
        }
        let Some(l4) = parse_ipv4_l4(ip_pkt) else {
            return false;
        };
        match l4 {
            L4Packet::NonInitialFragment => false,
            L4Packet::Tcp {
                src_port,
                dst_port,
                flags,
            } => {
                // Outbound-initiated TCP replies carry ACK or RST (never a bare SYN).
                let is_reply = (flags & (TCP_FLAG_ACK | TCP_FLAG_RST)) != 0;
                if is_reply
                    && conntrack.matches_inbound(
                        FlowKey {
                            proto: IP_PROTO_TCP,
                            local_port: dst_port,
                            remote_port: src_port,
                        },
                        cache,
                    )
                {
                    return true;
                }
                self.eval_rules(peer_id_lower, peer_ip, IP_PROTO_TCP, Some(dst_port))
            }
            L4Packet::Udp { src_port, dst_port } => {
                if conntrack.matches_inbound(
                    FlowKey {
                        proto: IP_PROTO_UDP,
                        local_port: dst_port,
                        remote_port: src_port,
                    },
                    cache,
                ) {
                    return true;
                }
                self.eval_rules(peer_id_lower, peer_ip, IP_PROTO_UDP, Some(dst_port))
            }
            L4Packet::Icmp { icmp_type, echo_id } => {
                if icmp_type == ICMP_ECHO_REPLY
                    && conntrack.matches_inbound(
                        FlowKey {
                            proto: IP_PROTO_ICMP,
                            local_port: echo_id,
                            remote_port: 0,
                        },
                        cache,
                    )
                {
                    return true;
                }
                for rule in &self.rules {
                    if rule.peer.matches(peer_id_lower, peer_ip)
                        && rule.matches_l4(IP_PROTO_ICMP, None)
                    {
                        return rule.action == FirewallAction::Allow;
                    }
                }
                self.allow_icmp || self.default_policy == FirewallAction::Allow
            }
            L4Packet::Other(proto) => self.eval_rules(peer_id_lower, peer_ip, proto, None),
        }
    }

    #[inline]
    fn eval_rules(
        &self,
        peer_id_lower: &str,
        peer_ip: Ipv4Addr,
        proto: u8,
        dst_port: Option<u16>,
    ) -> bool {
        for rule in &self.rules {
            if rule.peer.matches(peer_id_lower, peer_ip) && rule.matches_l4(proto, dst_port) {
                return rule.action == FirewallAction::Allow;
            }
        }
        self.default_policy == FirewallAction::Allow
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

// ---------------------------------------------------------------------------
// Zero-allocation IPv4 L4 parser
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum L4Packet {
    Tcp {
        src_port: u16,
        dst_port: u16,
        flags: u8,
    },
    Udp {
        src_port: u16,
        dst_port: u16,
    },
    Icmp {
        icmp_type: u8,
        echo_id: u16,
    },
    Other(u8),
    NonInitialFragment,
}

/// Extracts L4 protocol & ports from a validated IPv4 packet without allocating.
#[inline]
pub fn parse_ipv4_l4(pkt: &[u8]) -> Option<L4Packet> {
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
    let frag_off = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x1FFF;
    if frag_off != 0 {
        return Some(L4Packet::NonInitialFragment);
    }
    let proto = pkt[9];
    let l4 = &pkt[ihl..total_len];
    match proto {
        IP_PROTO_TCP => {
            if l4.len() < 20 {
                return None;
            }
            Some(L4Packet::Tcp {
                src_port: u16::from_be_bytes([l4[0], l4[1]]),
                dst_port: u16::from_be_bytes([l4[2], l4[3]]),
                flags: l4[13],
            })
        }
        IP_PROTO_UDP => {
            if l4.len() < 8 {
                return None;
            }
            Some(L4Packet::Udp {
                src_port: u16::from_be_bytes([l4[0], l4[1]]),
                dst_port: u16::from_be_bytes([l4[2], l4[3]]),
            })
        }
        IP_PROTO_ICMP => {
            if l4.len() < 8 {
                return None;
            }
            Some(L4Packet::Icmp {
                icmp_type: l4[0],
                echo_id: u16::from_be_bytes([l4[4], l4[5]]),
            })
        }
        other => Some(L4Packet::Other(other)),
    }
}

// ---------------------------------------------------------------------------
// Per-peer stateful outbound conntrack
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub proto: u8,
    pub local_port: u16,
    pub remote_port: u16,
}

impl FlowKey {
    #[inline]
    fn ttl_ms(self) -> u64 {
        match self.proto {
            IP_PROTO_TCP => TCP_FLOW_TTL_MS,
            IP_PROTO_UDP => UDP_FLOW_TTL_MS,
            _ => ICMP_FLOW_TTL_MS,
        }
    }
}

/// 1-entry TX task cache avoiding per-packet locking on steady bulk flows.
#[derive(Default, Clone, Copy)]
pub struct TxFlowCache {
    peer_ptr: usize,
    key: Option<FlowKey>,
    recorded_ms: u64,
}

/// 1-entry RX task cache avoiding per-packet locking on steady bulk flows.
#[derive(Default, Clone, Copy)]
pub struct RxFlowCache {
    key: Option<FlowKey>,
    verified_ms: u64,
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
        let Some(l4) = parse_ipv4_l4(ip_pkt) else {
            return;
        };
        let key = match l4 {
            L4Packet::Tcp {
                src_port,
                dst_port,
                flags,
            } => {
                if (flags & TCP_FLAG_RST) != 0 {
                    return;
                }
                FlowKey {
                    proto: IP_PROTO_TCP,
                    local_port: src_port,
                    remote_port: dst_port,
                }
            }
            L4Packet::Udp { src_port, dst_port } => FlowKey {
                proto: IP_PROTO_UDP,
                local_port: src_port,
                remote_port: dst_port,
            },
            L4Packet::Icmp { icmp_type, echo_id } if icmp_type == ICMP_ECHO_REQUEST => FlowKey {
                proto: IP_PROTO_ICMP,
                local_port: echo_id,
                remote_port: 0,
            },
            _ => return,
        };
        let now = monotonic_ms();
        if cache.peer_ptr == peer_ptr
            && cache.key == Some(key)
            && now.saturating_sub(cache.recorded_ms) < FLOW_CACHE_REFRESH_MS
        {
            return;
        }
        cache.peer_ptr = peer_ptr;
        cache.key = Some(key);
        cache.recorded_ms = now;

        let mut map = self.flows.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_CONNTRACK_PER_PEER && !map.contains_key(&key) {
            map.retain(|k, ts| now.saturating_sub(*ts) < k.ttl_ms());
            if map.len() >= MAX_CONNTRACK_PER_PEER
                && let Some((&oldest, _)) = map.iter().min_by_key(|(_, ts)| **ts)
            {
                map.remove(&oldest);
            }
        }
        map.insert(key, now);
    }

    /// Returns `true` if `key` matches an active outbound-initiated flow.
    #[inline]
    pub fn matches_inbound(&self, key: FlowKey, cache: &mut RxFlowCache) -> bool {
        let now = monotonic_ms();
        if cache.key == Some(key) && now.saturating_sub(cache.verified_ms) < FLOW_CACHE_REFRESH_MS {
            return true;
        }
        let mut map = self.flows.lock().unwrap_or_else(|e| e.into_inner());
        let Some(&last_ms) = map.get(&key) else {
            return false;
        };
        if now.saturating_sub(last_ms) > key.ttl_ms() {
            map.remove(&key);
            return false;
        }
        // Refresh flow timestamp while bidirectional traffic is active.
        map.insert(key, now);
        cache.key = Some(key);
        cache.verified_ms = now;
        true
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
        assert_eq!(FirewallRule::parse_ports("8000-8100").unwrap(), (8000, 8100));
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
