//! Mesh orchestration: iroh endpoint, authenticated handshakes, PEX gossip,
//! mDNS discovery, per-peer reconnect supervision (eager or on-demand),
//! hub/spoke topology roles and Hub-to-Hub federation pipes.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use futures_util::StreamExt;
use ipnet::Ipv4Net;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr, Watcher,
    address_lookup::{AddrFilter, EndpointInfo, MemoryLookup},
    endpoint::{
        AckFrequencyConfig, BindOpts, Connection, IdleTimeout, MtuDiscoveryConfig,
        PortmapperConfig, QuicTransportConfig, RecvStream, SendStream, VarInt, presets,
    },
};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::{debug, error, info, warn};

use crate::{
    VpnError,
    config::{
        AccessState, AccessStore, Config, MAX_PREFIX, MIN_PREFIX, PeerStateStore, TopologyRole,
        derive_alpn, derive_lane_alpn, derive_mdns_service_name, is_assignable, parse_endpoint_id,
        sanitize_hostname,
    },
    datapath::{self, BULK_LANE_CHANNEL_CAP, TUN_WRITER_CHANNEL_CAP, TunMsg},
    federation::{
        FED_PROTOCOL_VERSION, FEDERATION_ALPN, FedMsg, FederationStatus, FederationTable,
        HUB_TOKEN_VERSION, HubPeerToken, MAX_PENDING_MERGES, PendingMergeStatus, PipeHandle,
        read_fed_msg, subnets_overlap, write_fed_msg,
    },
    firewall::{FirewallConfig, FirewallHandle},
    invite::{BootstrapPeer, INVITE_VERSION, INVITE_VERSION_HUB, InvitePayload},
    protocol::{
        ControlMsg, LANE_HELLO_LEN, MAX_HOSTNAME_LEN, MAX_PEX_PEERS, PROTOCOL_VERSION,
        compute_auth_mac, compute_lane_auth_mac, export_session_ekm, read_control_msg,
        verify_auth_mac, write_control_msg,
    },
    routing::{
        ActiveConn, CounterSnapshot, InstallOutcome, PeerHandle, PeerInfo, PeerRegistry,
        RegisterOutcome, UpdateSource, is_canonical,
    },
    transport::lane,
    tun::{TunInfo, TunReader, TunWriter},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(15);
const PING_INTERVAL: Duration = Duration::from_secs(15);
const PING_TIMEOUT: Duration = Duration::from_secs(45);
const PEX_INTERVAL: Duration = Duration::from_secs(30);
const PEX_MIN_SPACING: Duration = Duration::from_secs(1);
const PERSIST_INTERVAL: Duration = Duration::from_secs(5);
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const LARGER_ID_DIAL_DELAY: Duration = Duration::from_millis(300);
/// Peers not seen for this long are no longer gossiped.
const PEX_MAX_AGE_MS: u64 = 24 * 3600 * 1000;
const MAX_ADVERTISED_RELAYS: usize = 4;
const MAX_ADVERTISED_ADDRS: usize = 8;
const MAX_RELAY_URL_LEN: usize = 256;
const MAX_INVITE_BOOTSTRAPS: usize = 16;
/// Serialized-size budget for one PeerExchange frame (headroom below the hard limit).
const PEX_BYTE_BUDGET: usize = crate::protocol::MAX_CONTROL_FRAME_LEN - 1024;
/// Bound on any single control-stream write; a peer that stops reading is dropped.
const CONTROL_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Cap on LAN peers tracked from mDNS before they authenticate.
const MAX_MDNS_ONLY_PEERS: usize = 256;
/// Cap on unapproved peers held in the pending connection-request queue.
const MAX_PENDING_PEERS: usize = 64;
/// Idle expiry for disconnected pending connection requests (10 minutes).
const PENDING_PEER_TTL_MS: u64 = 10 * 60 * 1000;
/// How long an inbound hub merge request waits for a local decision.
const FED_APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);
/// Drain progress check interval of an unmerging federation pipe.
const FED_DRAIN_TICK: Duration = Duration::from_millis(500);
/// Bound on the farewell exchange when a federation pipe closes gracefully.
const FED_FAREWELL_TIMEOUT: Duration = Duration::from_secs(1);
/// Lazy mode: how often a connection is checked for data-plane inactivity.
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// Lazy mode: delay before the single retry of a failed on-demand dial.
const LAZY_RETRY_DELAY: Duration = Duration::from_millis(500);
/// Upper bound on remote subnets accepted from one hub's `RouteUpdate`.
const MAX_REMOTE_SUBNETS: usize = 256;
/// QUIC application close code sent when a lazy peer disconnects after idling.
const IDLE_CLOSE_CODE: u32 = 6;

fn is_peer_idle_close(err: &iroh::endpoint::ConnectionError) -> bool {
    matches!(
        err,
        iroh::endpoint::ConnectionError::ApplicationClosed(c)
            if c.error_code == VarInt::from_u32(IDLE_CLOSE_CODE)
    )
}

/// Runtime knobs not stored in the config file.
#[derive(Clone, Debug, Default)]
pub struct MeshRuntimeOpts {
    /// Bind only `127.0.0.1:0` and disable port mapping (tests).
    pub bind_loopback: bool,
    /// Caps the datagram size used for sending, forcing fragmentation (tests).
    pub max_dgram_override: Option<usize>,
    /// Overrides the ALPN derived from the network secret (tests).
    pub alpn_override: Option<Vec<u8>>,
    /// The TUN device, reported in status.
    pub tun: Option<TunInfo>,
    /// Path to the config file loaded by this daemon, watched for identity drift.
    pub config_path: Option<PathBuf>,
}

/// Reported in [`DaemonStatus`] when the on-disk `config.toml` no longer matches
/// the identity or network parameters the running daemon was started with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ConfigMismatch {
    pub config_path: PathBuf,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RelayStatusInfo {
    pub url: String,
    pub connected: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PeerStatus {
    pub endpoint_id: String,
    pub hostname: String,
    pub ip: Option<Ipv4Addr>,
    pub state: String,
    pub path: Option<String>,
    pub rtt_ms: Option<f64>,
    pub connected_secs: Option<u64>,
    pub last_seen_ms: u64,
    pub counters: CounterSnapshot,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PendingPeerStatus {
    pub endpoint_id: String,
    pub hostname: String,
    pub ip: Ipv4Addr,
    pub remote_addr: Option<String>,
    pub requested_at_ms: u64,
    pub last_seen_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityStatus {
    pub require_approval: bool,
    pub pending_peers: Vec<PendingPeerStatus>,
    pub approved_peers: Vec<String>,
    pub denied_peers: Vec<String>,
    pub firewall: FirewallConfig,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct TopologyStatus {
    pub role: TopologyRole,
    pub lazy_connect: bool,
    pub idle_disconnect_secs: u64,
    pub forward_between_spokes: bool,
    pub hubs: Vec<String>,
    pub remote_subnets: Vec<Ipv4Net>,
    /// Indices into this status snapshot's peer list. At least one endpoint
    /// advertised the other via PEX; this does not imply a live transport path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exchange_links: Vec<[usize; 2]>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DaemonStatus {
    pub network_name: String,
    pub endpoint_id: String,
    pub hostname: String,
    pub local_ip: Ipv4Addr,
    pub subnet: Ipv4Net,
    pub tun: Option<TunInfo>,
    pub home_relays: Vec<RelayStatusInfo>,
    pub bound_sockets: Vec<SocketAddr>,
    pub direct_addrs: Vec<SocketAddr>,
    pub peers: Vec<PeerStatus>,
    #[serde(default)]
    pub security: SecurityStatus,
    #[serde(default)]
    pub topology: TopologyStatus,
    #[serde(default)]
    pub federation: FederationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_mismatch: Option<ConfigMismatch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccessDecision {
    Allow,
    Deny,
    Pending,
}

struct PendingPeerEntry {
    hostname: String,
    virtual_ip: Ipv4Addr,
    remote_addr: Option<String>,
    peer_info: PeerInfo,
    requested_at_ms: u64,
    last_seen_ms: u64,
    notify: Arc<Notify>,
}

struct AccessControl {
    require_approval: bool,
    /// Static peers from `config.toml` (trusted unless explicitly denied).
    static_approved: HashSet<EndpointId>,
    approved: HashSet<EndpointId>,
    denied: HashSet<EndpointId>,
    pending: HashMap<EndpointId, PendingPeerEntry>,
}

impl AccessControl {
    fn check(&self, id: &EndpointId) -> AccessDecision {
        if self.denied.contains(id) {
            return AccessDecision::Deny;
        }
        if !self.require_approval
            || self.static_approved.contains(id)
            || self.approved.contains(id)
        {
            return AccessDecision::Allow;
        }
        AccessDecision::Pending
    }

    fn prune_stale_pending(&mut self, now_ms: u64) {
        self.pending.retain(|_, e| {
            Arc::strong_count(&e.notify) > 1
                || now_ms.saturating_sub(e.last_seen_ms) <= PENDING_PEER_TTL_MS
        });
    }

    fn to_persisted(&self) -> AccessState {
        let mut approved: Vec<String> = self.approved.iter().map(ToString::to_string).collect();
        approved.sort();
        let mut denied: Vec<String> = self.denied.iter().map(ToString::to_string).collect();
        denied.sort();
        AccessState { approved, denied }
    }
}

struct PendingMergeEntry {
    network_name: String,
    hostname: String,
    hub_ip: Ipv4Addr,
    remote_subnet: Ipv4Net,
    remote_addr: Option<String>,
    requested_at_ms: u64,
    /// Wakes the single waiting handshake (permit-based: never lost).
    notify: Arc<Notify>,
}

/// Runtime consent state for Hub-to-Hub federation.
#[derive(Default)]
struct FederationControl {
    /// Hubs the operator consented to merge with (`merge` or `accept`).
    approved: HashSet<EndpointId>,
    denied: HashSet<EndpointId>,
    /// Inbound merge requests awaiting a local decision.
    pending: HashMap<EndpointId, PendingMergeEntry>,
    /// Outbound merge dials in flight: `(dial id, cancel)`.
    dialing: HashMap<EndpointId, (u64, CancellationToken)>,
    next_dial_id: u64,
}

struct MeshCtx {
    endpoint: Endpoint,
    local_interfaces: Mutex<LocalInterfaces>,
    registry: Arc<PeerRegistry>,
    memory: MemoryLookup,
    network_secret: [u8; 32],
    network_name: String,
    alpn: Vec<u8>,
    lane_alpn: Vec<u8>,
    hostname: String,
    custom_relays: Vec<String>,
    /// Node start time; acts as the sequence number of our own record.
    local_seq: u64,
    lan_discovery: bool,
    tun_vnet_hdr: bool,
    bulk_lanes: u8,
    tun_tx: mpsc::Sender<TunMsg>,
    cancel: CancellationToken,
    tasks: TaskTracker,
    supervisors: Mutex<HashMap<EndpointId, Arc<PeerHandle>>>,
    dialing: Mutex<HashSet<EndpointId>>,
    /// Peers known only from mDNS (never authenticated); forgotten on expiry.
    mdns_only: Mutex<HashSet<EndpointId>>,
    /// Connection-approval gate and pending request queue.
    access: Mutex<AccessControl>,
    access_store: Option<AccessStore>,
    /// Live-reloadable stateful inbound port firewall.
    firewall: Arc<FirewallHandle>,
    role: TopologyRole,
    /// Dial only on outbound demand and close idle connections.
    lazy_connect: bool,
    idle_disconnect_secs: u64,
    /// Hub only: relay traffic between spokes of the local subnet.
    forward_between_spokes: bool,
    /// Spoke only: the hubs this node may talk to (no one else).
    hub_ids: HashSet<EndpointId>,
    drain_idle_ms: u64,
    drain_max_ms: u64,
    max_dgram_override: Option<usize>,
    /// TUN device receiving OS routes for remote subnets (`None`: in-memory device).
    tun_name: Option<String>,
    /// Remote-subnet OS routes currently installed into `tun_name`.
    installed_routes: Mutex<HashSet<Ipv4Net>>,
    federation: Arc<FederationTable>,
    fed_ctrl: Mutex<FederationControl>,
}
/// Removes the peer from the in-flight dial set on drop.
struct DialGuard<'a> {
    ctx: &'a MeshCtx,
    id: EndpointId,
}

impl Drop for DialGuard<'_> {
    fn drop(&mut self) {
        lock(&self.ctx.dialing).remove(&self.id);
    }
}

/// Forgets an outbound federation dial on drop if it is still the registered one.
struct FedDialGuard<'a> {
    ctx: &'a MeshCtx,
    remote_id: EndpointId,
    dial_id: u64,
}

impl Drop for FedDialGuard<'_> {
    fn drop(&mut self) {
        let mut fed = lock(&self.ctx.fed_ctrl);
        if fed
            .dialing
            .get(&self.remote_id)
            .is_some_and(|(id, _)| *id == self.dial_id)
        {
            fed.dialing.remove(&self.remote_id);
        }
    }
}
/// Removes this supervisor from `ctx.supervisors` on drop if it is still the
/// registered handle, and spawns a replacement if the registry now holds a
/// newer handle (closing the exit-vs-re-add race).
struct SupervisorGuard {
    ctx: Arc<MeshCtx>,
    handle: Arc<PeerHandle>,
}

impl Drop for SupervisorGuard {
    fn drop(&mut self) {
        let peer_id = self.handle.endpoint_id;
        let mut sups = lock(&self.ctx.supervisors);
        if sups
            .get(&peer_id)
            .is_some_and(|cur| Arc::ptr_eq(cur, &self.handle))
        {
            sups.remove(&peer_id);
        }
        drop(sups);
        if !self.ctx.cancel.is_cancelled()
            && let Some(cur) = self.ctx.registry.peer(&peer_id)
            && !Arc::ptr_eq(&cur, &self.handle)
        {
            self.ctx.ensure_supervisor(&cur);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn sanitize_relays(urls: Vec<String>) -> Vec<String> {
    urls.into_iter()
        .filter(|u| u.len() <= MAX_RELAY_URL_LEN && u.parse::<RelayUrl>().is_ok())
        .take(MAX_ADVERTISED_RELAYS)
        .collect()
}

/// `true` for addresses on our own VPN subnet or on Tailscale/CGNAT overlays
/// (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`): dialing those would double-tunnel
/// this VPN through itself or through Tailscale instead of using LAN/WAN paths.
fn is_overlay_addr(addr: &SocketAddr, subnet: Ipv4Net) -> bool {
    let is_cgnat_or_local_vpn = |ip: Ipv4Addr| {
        let o = ip.octets();
        subnet.contains(&ip) || (o[0] == 100 && (o[1] & 0xc0) == 64)
    };
    match addr.ip() {
        std::net::IpAddr::V4(ip) => is_cgnat_or_local_vpn(ip),
        std::net::IpAddr::V6(ip) => {
            let s = ip.segments();
            (s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0)
                || ip.to_ipv4_mapped().is_some_and(is_cgnat_or_local_vpn)
        }
    }
}

fn sanitize_addrs(mut addrs: Vec<SocketAddr>, subnet: Ipv4Net) -> Vec<SocketAddr> {
    addrs.retain(|a| !is_overlay_addr(a, subnet) && !a.ip().is_unspecified() && a.port() != 0);
    addrs.truncate(MAX_ADVERTISED_ADDRS);
    addrs
}

/// Other profiles can start and stop independently, even in another process.
/// Only enumerate interfaces when the local transport candidates change, not
/// on each status poll or peer exchange.
#[derive(Default)]
struct LocalInterfaces {
    candidates: Vec<SocketAddr>,
    tunnels: Vec<Ipv4Addr>,
}

impl LocalInterfaces {
    fn exclude_tunnels(&mut self, addrs: &mut Vec<SocketAddr>) {
        if self.candidates != *addrs {
            self.candidates.clone_from(addrs);
            self.tunnels = tunnel_ips();
        }
        addrs.retain(|a| !on_tunnel(a, &self.tunnels));
    }
}

fn tunnel_ips() -> Vec<Ipv4Addr> {
    use netdev::interface::types::InterfaceType;
    netdev::get_interfaces()
        .into_iter()
        .filter(|nic| {
            nic.if_type == InterfaceType::Tunnel
                || (nic.is_tun() && nic.if_type != InterfaceType::Ppp)
        })
        .flat_map(|nic| nic.ipv4.into_iter().map(|net| net.addr()))
        .collect()
}

fn on_tunnel(addr: &SocketAddr, tunnels: &[Ipv4Addr]) -> bool {
    match addr.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => tunnels.contains(&ip),
        _ => false,
    }
}

/// Lookup publication happens independently of status, invites and PEX.
fn overlay_filter(subnet: Ipv4Net) -> AddrFilter {
    AddrFilter::new(move |addrs| {
        let tunnels = tunnel_ips();
        let hidden = |addr: &TransportAddr| {
            matches!(addr, TransportAddr::Ip(ip) if is_overlay_addr(ip, subnet) || on_tunnel(ip, &tunnels))
        };
        if addrs.iter().any(hidden) {
            Cow::Owned(addrs.iter().filter(|a| !hidden(a)).cloned().collect())
        } else {
            Cow::Borrowed(addrs)
        }
    })
}

/// A remote hub's announced subnet: prefix within bounds and no host bits set.
fn checked_subnet(addr: [u8; 4], prefix: u8) -> Option<Ipv4Net> {
    if !(MIN_PREFIX..=MAX_PREFIX).contains(&prefix) {
        return None;
    }
    let net = Ipv4Net::new(Ipv4Addr::from(addr), prefix).ok()?;
    (net.trunc() == net).then_some(net)
}

/// Printable, bounded form of free text received from a remote hub.
fn sanitize_label(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_HOSTNAME_LEN)
        .collect()
}

/// Remote address of the connection's selected path, for display.
fn selected_remote_addr(conn: &Connection) -> Option<String> {
    conn.paths()
        .iter()
        .find(|p| p.is_selected())
        .map(|p| match p.remote_addr() {
            TransportAddr::Ip(a) => a.to_string(),
            TransportAddr::Relay(r) => r.to_string(),
            other => format!("{other:?}"),
        })
}
fn jittered(d: Duration) -> Duration {
    d.mul_f64(rand::random_range(0.8..1.2))
}

fn default_bulk_lanes() -> u8 {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 6) as u8
}

fn build_transport_config() -> Result<QuicTransportConfig, VpnError> {
    let idle = IdleTimeout::try_from(Duration::from_secs(30))
        .map_err(|e| VpnError::Transport(e.to_string()))?;
    let mut ack = AckFrequencyConfig::default();
    ack.ack_eliciting_threshold(VarInt::from_u32(32));
    ack.max_ack_delay(Some(Duration::from_millis(2)));
    Ok(QuicTransportConfig::builder()
        .datagram_receive_buffer_size(Some(8 * 1024 * 1024))
        .datagram_send_buffer_size(8 * 1024 * 1024)
        .stream_receive_window(VarInt::from_u32(2 * 1024 * 1024))
        .receive_window(VarInt::from_u32(32 * 1024 * 1024))
        .send_window(32 * 1024 * 1024)
        .ack_frequency_config(Some(ack))
        .enable_segmentation_offload(true)
        .keep_alive_interval(Duration::from_secs(10))
        .max_idle_timeout(Some(idle))
        .mtu_discovery_config(Some(MtuDiscoveryConfig::default()))
        .max_concurrent_uni_streams(VarInt::from_u32(8))
        .max_concurrent_bidi_streams(VarInt::from_u32(4))
        .build())
}

pub struct MeshNode;

impl MeshNode {
    /// Binds the endpoint and starts every background task.
    pub async fn start<R: TunReader, W: TunWriter>(
        config: Config,
        state_path: Option<PathBuf>,
        tun_reader: R,
        tun_writer: W,
        opts: MeshRuntimeOpts,
    ) -> Result<MeshHandle, VpnError> {
        config.validate()?;
        let secret_key = config.secret_key()?;
        let network_secret = config.network_secret()?;
        let alpn = opts
            .alpn_override
            .clone()
            .unwrap_or_else(|| derive_alpn(&network_secret));
        let lane_alpn = derive_lane_alpn(&network_secret);
        let tun_vnet_hdr = tun_reader.supports_vnet() && tun_writer.supports_vnet();
        let bulk_lanes = if opts.max_dgram_override.is_some() {
            0
        } else {
            default_bulk_lanes()
        };
        let disc = &config.discovery;
        let topo = &config.topology;
        let role = topo.role;
        // A spoke talks to its hubs only: `topology.hubs`, else its static peers.
        let mut hub_ids = HashSet::new();
        if role == TopologyRole::Spoke {
            if topo.hubs.is_empty() {
                for p in &config.peers {
                    hub_ids.insert(parse_endpoint_id(&p.endpoint_id)?);
                }
            } else {
                for h in &topo.hubs {
                    hub_ids.insert(parse_endpoint_id(h)?);
                }
            }
        }
        let mut alpns = vec![alpn.clone(), lane_alpn.clone()];
        if role == TopologyRole::Hub {
            alpns.push(FEDERATION_ALPN.to_vec());
        }

        let relay_mode = if disc.disable_relays {
            RelayMode::Disabled
        } else if disc.relays.is_empty() {
            RelayMode::Default
        } else {
            let urls = disc
                .relays
                .iter()
                .map(|u| u.parse::<RelayUrl>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| VpnError::Config(format!("relay url: {e}")))?;
            RelayMode::custom(urls)
        };
        let mut builder = if disc.pkarr_dns {
            Endpoint::builder(presets::N0)
        } else {
            Endpoint::builder(presets::Minimal)
        };
        let memory = MemoryLookup::new();
        builder = builder
            .relay_mode(relay_mode)
            .secret_key(secret_key)
            .alpns(alpns)
            .transport_config(build_transport_config()?)
            .address_lookup(memory.clone())
            .addr_filter(overlay_filter(config.network.subnet));
        let bind_err = |e: iroh::endpoint::InvalidSocketAddr| VpnError::Transport(e.to_string());
        if opts.bind_loopback {
            builder = builder
                .clear_ip_transports()
                .bind_addr("127.0.0.1:0")
                .map_err(bind_err)?
                .portmapper_config(PortmapperConfig::Disabled);
        } else if let Some(port) = disc.bind_port {
            // `bind_addr` replaces the default socket of its family; pin both.
            builder = builder
                .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
                .map_err(bind_err)?
                .bind_addr_with_opts(
                    SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port)),
                    BindOpts::default().set_is_required(false),
                )
                .map_err(bind_err)?;
        }
        let endpoint = builder
            .bind()
            .await
            .map_err(|e| VpnError::Transport(format!("binding endpoint: {e}")))?;

        // Subscribe before anything else runs: the subscription does not replay
        // peers discovered earlier.
        let mdns = if disc.mdns {
            match MdnsAddressLookup::builder()
                .service_name(derive_mdns_service_name(&network_secret))
                .build(endpoint.id())
            {
                Ok(m) => {
                    let events = m.subscribe().await;
                    if let Ok(services) = endpoint.address_lookup() {
                        services.add(m.clone());
                    }
                    Some((m, events))
                }
                Err(e) => {
                    warn!("mDNS unavailable: {e}");
                    None
                }
            }
        } else {
            None
        };

        let registry = Arc::new(PeerRegistry::new(
            endpoint.id(),
            config.interface.ip,
            config.network.subnet,
        ));
        let access_store = state_path
            .as_deref()
            .map(AccessStore::for_peer_state_path);
        let persisted_access = access_store
            .as_ref()
            .map(AccessStore::load)
            .unwrap_or_default();
        let mut static_approved = HashSet::new();
        for p in &config.peers {
            static_approved.insert(parse_endpoint_id(&p.endpoint_id)?);
        }
        let mut approved = HashSet::new();
        for s in config
            .security
            .approved_peers
            .iter()
            .chain(&persisted_access.approved)
        {
            if let Ok(id) = parse_endpoint_id(s) {
                approved.insert(id);
            }
        }
        let mut denied = HashSet::new();
        for s in config
            .security
            .denied_peers
            .iter()
            .chain(&persisted_access.denied)
        {
            if let Ok(id) = parse_endpoint_id(s) {
                approved.remove(&id);
                denied.insert(id);
            }
        }
        let firewall = Arc::new(FirewallHandle::new(&config.security.firewall));
        let (tun_tx, tun_rx) = mpsc::channel(TUN_WRITER_CHANNEL_CAP);
        let cancel = CancellationToken::new();
        let ctx = Arc::new(MeshCtx {
            endpoint,
            local_interfaces: Mutex::default(),
            registry: registry.clone(),
            memory,
            network_secret,
            network_name: config.network.name.clone(),
            alpn,
            lane_alpn,
            hostname: config.network.hostname.clone(),
            custom_relays: config.discovery.relays.clone(),
            local_seq: crate::unix_ms(),
            lan_discovery: config.interface.lan_discovery,
            tun_vnet_hdr,
            bulk_lanes,
            tun_tx,
            cancel: cancel.clone(),
            tasks: TaskTracker::new(),
            supervisors: Mutex::new(HashMap::new()),
            dialing: Mutex::new(HashSet::new()),
            mdns_only: Mutex::new(HashSet::new()),
            access: Mutex::new(AccessControl {
                require_approval: config.security.require_approval,
                static_approved,
                approved,
                denied,
                pending: HashMap::new(),
            }),
            access_store,
            firewall: firewall.clone(),
            role,
            lazy_connect: topo.lazy_connect,
            idle_disconnect_secs: topo.idle_disconnect_secs,
            forward_between_spokes: topo.forward_between_spokes,
            hub_ids,
            drain_idle_ms: topo.drain_idle_secs.saturating_mul(1000),
            drain_max_ms: topo.drain_max_secs.saturating_mul(1000),
            max_dgram_override: opts.max_dgram_override,
            tun_name: opts.tun.as_ref().map(|t| t.name.clone()),
            installed_routes: Mutex::new(HashSet::new()),
            federation: Arc::new(FederationTable::new()),
            fed_ctrl: Mutex::new(FederationControl::default()),
        });

        // Seed from config (static peers) and persisted state.
        for p in &config.peers {
            let id = parse_endpoint_id(&p.endpoint_id)?;
            ctx.learn_peer(
                id,
                PeerInfo {
                    virtual_ip: p.ip,
                    hostname: p
                        .hostname
                        .as_deref()
                        .map(sanitize_hostname)
                        .unwrap_or_default(),
                    relay_urls: sanitize_relays(p.relay_urls.clone()),
                    direct_addrs: sanitize_addrs(p.direct_addrs.clone(), config.network.subnet),
                    last_seen_ms: 0,
                    seq: 0,
                },
                UpdateSource::Gossip,
            );
        }
        let store = state_path.map(PeerStateStore::new);
        if let Some(store) = &store {
            for p in store.load() {
                let Ok(id) = parse_endpoint_id(&p.endpoint_id) else {
                    continue;
                };
                if role == TopologyRole::Spoke && !ctx.hub_ids.contains(&id) {
                    continue;
                }
                ctx.learn_peer(
                    id,
                    PeerInfo {
                        virtual_ip: Some(p.virtual_ip),
                        hostname: sanitize_hostname(&p.hostname),
                        relay_urls: sanitize_relays(p.relay_urls),
                        direct_addrs: sanitize_addrs(p.direct_addrs, config.network.subnet),
                        last_seen_ms: p.last_seen_ms,
                        seq: 0,
                    },
                    UpdateSource::Gossip,
                );
            }
        }
        registry.take_dirty();

        // Accept loop.
        ctx.tasks.spawn(ctx.clone().accept_loop());
        // mDNS discovery.
        let mdns = mdns.map(|(m, events)| {
            ctx.tasks.spawn(ctx.clone().mdns_loop(events));
            m
        });
        // Push PEX whenever our own addresses change (relay connected, roaming).
        ctx.tasks.spawn(ctx.clone().addr_watch_loop());
        // Data plane.
        ctx.tasks.spawn(datapath::run_tun_reader(
            tun_reader,
            registry.clone(),
            ctx.federation.clone(),
            firewall,
            opts.max_dgram_override,
            ctx.lan_discovery,
            cancel.clone(),
        ));
        ctx.tasks
            .spawn(datapath::run_tun_writer(tun_writer, tun_rx, cancel.clone()));
        if let Some(store) = store.clone() {
            ctx.tasks.spawn(ctx.clone().persist_loop(store));
        }

        let config_watch = opts.config_path.map(|path| {
            let stamp = std::fs::metadata(&path)
                .ok()
                .map(|m| (m.modified().ok(), m.len()));
            Arc::new(Mutex::new(ConfigWatchState {
                path,
                running_network_name: config.network.name.clone(),
                running_endpoint_id: ctx.endpoint.id().to_string(),
                running_network_secret: network_secret,
                running_local_ip: config.interface.ip,
                running_subnet: config.network.subnet,
                last_stamp: stamp,
                cached_mismatch: None,
            }))
        });
        if let Some(watch) = config_watch.clone() {
            let cancel = cancel.clone();
            ctx.tasks.spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(5));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                tick.tick().await;
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = tick.tick() => {
                            let _ = check_config_watch(&watch);
                        }
                    }
                }
            });
        }

        info!(
            id = %ctx.endpoint.id(),
            ip = %config.interface.ip,
            network = %config.network.name,
            "mesh node started"
        );
        Ok(MeshHandle {
            ctx,
            tun: opts.tun,
            store,
            _mdns: mdns,
            config_watch,
        })
    }
}

impl MeshCtx {
    fn local_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    fn check_access(&self, id: &EndpointId) -> AccessDecision {
        lock(&self.access).check(id)
    }

    fn persist_access(&self, state: AccessState) {
        if let Some(store) = &self.access_store
            && let Err(e) = store.save(&state)
        {
            warn!("saving access state: {e}");
        }
    }

    /// Spoke only: `true` if `id` is one of our hubs.
    fn is_hub_peer(&self, id: &EndpointId) -> bool {
        self.role == TopologyRole::Spoke && self.hub_ids.contains(id)
    }

    /// `false` for a spoke and any peer that is not one of its hubs.
    fn may_contact(&self, id: &EndpointId) -> bool {
        self.role != TopologyRole::Spoke || self.hub_ids.contains(id)
    }

    /// `true` while `handle` is the registry's current handle for its peer.
    fn is_current_handle(&self, handle: &Arc<PeerHandle>) -> bool {
        self.registry
            .peer(&handle.endpoint_id)
            .is_some_and(|cur| Arc::ptr_eq(&cur, handle))
    }

    fn rx_policy(&self, peer_is_hub: bool) -> datapath::RxPolicy {
        datapath::RxPolicy {
            local_ip: self.registry.local_ip(),
            subnet: self.registry.subnet(),
            lan_discovery: self.lan_discovery,
            tun_vnet_hdr: self.tun_vnet_hdr,
            firewall: self.firewall.clone(),
            role: self.role,
            forward_between_spokes: self.forward_between_spokes,
            peer_is_hub,
            registry: self.registry.clone(),
            federation: self.federation.clone(),
            max_dgram_override: self.max_dgram_override,
        }
    }

    /// Makes the OS route exactly `desired` remote subnets into the TUN device
    /// (nothing once shutting down, so a late sync never re-adds a route).
    /// The lock is held across the route commands so concurrent syncs apply in
    /// order and the OS never diverges from `installed_routes`; nothing else
    /// takes this lock. In-memory devices (`tun_name == None`) are untouched.
    fn sync_os_remote_routes(&self, desired: &[Ipv4Net]) {
        let Some(tun) = self.tun_name.as_deref() else {
            return;
        };
        let desired = if self.cancel.is_cancelled() {
            &[][..]
        } else {
            desired
        };
        let mut installed = lock(&self.installed_routes);
        let want: HashSet<Ipv4Net> = desired.iter().copied().collect();
        for net in installed.difference(&want) {
            crate::tun::remove_remote_subnet_route(tun, *net);
        }
        for net in want.difference(&installed) {
            crate::tun::install_remote_subnet_route(tun, *net);
        }
        *installed = want;
    }

    /// Hub -> spoke: the federated subnets this hub routes and whether it
    /// relays between spokes.
    fn route_update_msg(&self) -> ControlMsg {
        ControlMsg::RouteUpdate {
            remote_subnets: self
                .federation
                .subnets()
                .into_iter()
                .map(|n| (n.network().octets(), n.prefix_len()))
                .collect(),
            hub_forwards_spokes: self.forward_between_spokes,
        }
    }

    /// Spoke: installs the routes one of our hubs advertised. Invalid subnets,
    /// ones overlapping our own subnet and duplicates are ignored.
    fn apply_route_update(
        &self,
        hub_id: EndpointId,
        remote_subnets: Vec<([u8; 4], u8)>,
        hub_forwards_spokes: bool,
    ) {
        let local = self.registry.subnet();
        let mut nets: Vec<Ipv4Net> = Vec::new();
        for (addr, prefix) in remote_subnets.into_iter().take(MAX_REMOTE_SUBNETS) {
            let Some(net) = checked_subnet(addr, prefix) else {
                continue;
            };
            if subnets_overlap(net, local) || nets.iter().any(|n| subnets_overlap(*n, net)) {
                continue;
            }
            nets.push(net);
        }
        debug!(
            hub = %hub_id.fmt_short(),
            subnets = nets.len(),
            hub_forwards_spokes,
            "hub route update"
        );
        self.registry.set_hub_routes(hub_id, nets, hub_forwards_spokes);
        self.sync_os_remote_routes(&self.registry.advertised_remote_subnets());
    }

    /// Registers knowledge about a peer and makes sure a supervisor runs.
    fn learn_peer(self: &Arc<Self>, id: EndpointId, info: PeerInfo, source: UpdateSource) {
        if !self.may_contact(&id) {
            return;
        }
        if self.check_access(&id) != AccessDecision::Allow {
            return;
        }
        let addr = info.endpoint_addr(id);
        let outcome = self.registry.register_or_update_peer(id, info, source);
        {
            if source == UpdateSource::Gossip {
                self.memory.add_endpoint_info(EndpointInfo::from(addr));
            } else {
                // First-hand addresses replace whatever we had.
                self.memory.set_endpoint_info(EndpointInfo::from(addr));
            }
        }
        // Lazy mode keeps supervisors parked until outbound traffic demands a dial.
        match outcome {
            RegisterOutcome::Added(h) => {
                self.ensure_supervisor(&h);
                if !self.lazy_connect {
                    h.wake();
                }
            }
            RegisterOutcome::Updated(h) => {
                self.ensure_supervisor(&h);
                if !self.lazy_connect && !h.is_idle_parked() && !h.is_connected() {
                    h.wake();
                }
            }
            RegisterOutcome::Unchanged(h) => self.ensure_supervisor(&h),
            RegisterOutcome::ConflictsWithLocal { winner_id } => {
                warn!(peer = %id.fmt_short(), winner = %winner_id.fmt_short(), "peer claims our virtual IP");
            }
            RegisterOutcome::ConflictsWithPeer { .. }
            | RegisterOutcome::Stale
            | RegisterOutcome::IsLocal
            | RegisterOutcome::InvalidIp
            | RegisterOutcome::RegistryFull => {}
        }
    }

    /// Our current transport addresses (relays, direct IPs).
    fn local_addrs(&self) -> (Vec<String>, Vec<SocketAddr>) {
        let addr = self.endpoint.addr();
        let relays: Vec<String> = addr.relay_urls().map(|u| u.to_string()).collect();
        let mut ips: Vec<SocketAddr> = addr.ip_addrs().copied().collect();
        if ips.is_empty() {
            ips.extend(
                self.endpoint
                    .bound_sockets()
                    .into_iter()
                    .filter(|s| !s.ip().is_unspecified()),
            );
        }
        lock(&self.local_interfaces).exclude_tunnels(&mut ips);
        (
            sanitize_relays(relays),
            sanitize_addrs(ips, self.registry.subnet()),
        )
    }

    fn local_endpoint_addr(&self) -> EndpointAddr {
        let (relays, ips) = self.local_addrs();
        PeerInfo {
            relay_urls: relays,
            direct_addrs: ips,
            ..Default::default()
        }
        .endpoint_addr(self.local_id())
    }

    fn local_record(&self) -> crate::protocol::PeerRecord {
        let (relay_urls, direct_addrs) = self.local_addrs();
        crate::protocol::PeerRecord {
            endpoint_id: *self.local_id().as_bytes(),
            virtual_ip: self.registry.local_ip().octets(),
            hostname: self.hostname.clone(),
            relay_urls,
            direct_addrs,
            last_seen_ms: crate::unix_ms(),
            seq: self.local_seq,
        }
    }

    /// Builds a PeerExchange that always fits in one control frame. Hubs and
    /// spokes only ever announce themselves: no spoke identity or address
    /// ever leaves a hub.
    fn pex_message(&self) -> ControlMsg {
        let local = self.local_record();
        if self.role != TopologyRole::Mesh {
            return ControlMsg::PeerExchange { peers: vec![local] };
        }
        let mut budget = PEX_BYTE_BUDGET.saturating_sub(record_size_bound(&local));
        let mut peers = vec![local];
        for rec in self.registry.pex_records(MAX_PEX_PEERS - 1, PEX_MAX_AGE_MS) {
            let size = record_size_bound(&rec);
            if size > budget {
                break;
            }
            budget -= size;
            peers.push(rec);
        }
        ControlMsg::PeerExchange { peers }
    }

    async fn addr_watch_loop(self: Arc<Self>) {
        let mut updates = self.endpoint.watch_addr().stream_updates_only();
        loop {
            tokio::select! {
                _ = self.cancel.cancelled() => break,
                u = updates.next() => match u {
                    Some(_) => self.registry.bump_pex(),
                    None => break,
                },
            }
        }
    }

    fn ensure_supervisor(self: &Arc<Self>, handle: &Arc<PeerHandle>) {
        if self.cancel.is_cancelled() {
            return;
        }
        let mut sups = lock(&self.supervisors);
        if sups
            .get(&handle.endpoint_id)
            .is_some_and(|cur| Arc::ptr_eq(cur, handle))
        {
            return;
        }
        sups.insert(handle.endpoint_id, handle.clone());
        drop(sups);
        self.tasks
            .spawn(self.clone().run_supervisor(handle.clone()));
    }

    fn begin_dial(&self, id: EndpointId) -> Option<DialGuard<'_>> {
        // The guard must only exist when we inserted: its Drop removes the id
        // and takes the lock, so it must never be built while the lock is held.
        let inserted = lock(&self.dialing).insert(id);
        if inserted {
            Some(DialGuard { ctx: self, id })
        } else {
            None
        }
    }

    /// Dials and authenticates. A dial already in flight for this peer is not
    /// duplicated (reported as an error). Aborts promptly on shutdown.
    async fn dial(self: &Arc<Self>, addr: EndpointAddr) -> Result<(), VpnError> {
        let Some(_guard) = self.begin_dial(addr.id) else {
            return Err(VpnError::Transport("dial already in progress".into()));
        };
        let attempt = async {
            let conn = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(addr, &self.alpn))
                .await
                .map_err(|_| VpnError::Transport("dial timed out".into()))?
                .map_err(|e| VpnError::Transport(format!("dial failed: {e}")))?;
            self.establish(conn).await
        };
        self.cancel
            .run_until_cancelled(attempt)
            .await
            .unwrap_or_else(|| Err(VpnError::Transport("shutting down".into())))
    }

    async fn sleep_or_cancel(&self, d: Duration) -> bool {
        tokio::select! {
            _ = self.cancel.cancelled() => true,
            _ = tokio::time::sleep(d) => false,
        }
    }

    async fn run_supervisor(self: Arc<Self>, handle: Arc<PeerHandle>) {
        let _guard = SupervisorGuard {
            ctx: self.clone(),
            handle: handle.clone(),
        };
        let peer_id = handle.endpoint_id;
        if !self.may_contact(&peer_id) {
            return;
        }
        // Let the smaller id dial first to avoid needless dual dials.
        if self.local_id() > peer_id && self.sleep_or_cancel(LARGER_ID_DIAL_DELAY).await {
            return;
        }
        let mut backoff = INITIAL_BACKOFF;
        while !self.cancel.is_cancelled() {
            // Exit immediately if this PeerHandle was evicted/replaced in the registry.
            if !self.is_current_handle(&handle) {
                break;
            }
            let live = handle
                .active
                .load_full()
                .filter(|a| a.conn.close_reason().is_none());
            if let Some(active) = live {
                let conn = active.conn.clone();
                drop(active);
                tokio::select! {
                    _ = self.cancel.cancelled() => break,
                    err = conn.closed() => {
                        if is_peer_idle_close(&err) {
                            handle.set_idle_parked(true);
                        }
                    }
                    _ = handle.demand_notify.notified() => {}
                }
                backoff = INITIAL_BACKOFF;
                continue;
            }
            if self.lazy_connect || handle.is_idle_parked() {
                // On demand (or remote lazy peer went idle): stay parked until
                // outbound traffic (or an eviction) wakes us.
                tokio::select! {
                    _ = self.cancel.cancelled() => break,
                    _ = handle.demand_notify.notified() => {}
                }
                if self.cancel.is_cancelled() || !self.is_current_handle(&handle) {
                    break;
                }
                if handle.is_connected() {
                    continue;
                }
                if !self.lazy_connect && handle.is_idle_parked() {
                    continue;
                }
                let Some(addr) = self.registry.dial_addr(&peer_id) else {
                    break;
                };
                if let Err(e) = self.dial(addr.clone()).await {
                    debug!(peer = %peer_id.fmt_short(), "on-demand dial failed: {e}");
                    if !self.sleep_or_cancel(LAZY_RETRY_DELAY).await
                        && self.is_current_handle(&handle)
                        && !handle.is_connected()
                        && let Err(e) = self.dial(addr).await
                    {
                        debug!(peer = %peer_id.fmt_short(), "on-demand dial retry failed: {e}");
                    }
                }
                continue;
            }
            let Some(addr) = self.registry.dial_addr(&peer_id) else {
                break;
            };
            match self.dial(addr).await {
                Ok(()) if handle.is_connected() => {
                    backoff = INITIAL_BACKOFF;
                    continue;
                }
                Ok(()) => {}
                Err(e) => debug!(peer = %peer_id.fmt_short(), "dial failed: {e}"),
            }
            let delay = jittered(backoff);
            backoff = (backoff * 2).min(MAX_BACKOFF);
            tokio::select! {
                _ = self.cancel.cancelled() => break,
                _ = tokio::time::sleep(delay) => {}
                _ = handle.demand_notify.notified() => {}
            }
        }
    }

    async fn accept_loop(self: Arc<Self>) {
        loop {
            let incoming = tokio::select! {
                _ = self.cancel.cancelled() => break,
                i = self.endpoint.accept() => match i {
                    Some(i) => i,
                    None => break,
                },
            };
            let ctx = self.clone();
            self.tasks.spawn(async move {
                let accept = async {
                    match tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming).await {
                        Ok(Ok(conn)) => {
                            if conn.alpn() == FEDERATION_ALPN {
                                if let Err(e) = ctx.clone().accept_federation(conn).await {
                                    debug!("inbound hub merge rejected: {e}");
                                }
                            } else if conn.alpn() == ctx.lane_alpn.as_slice() {
                                if let Err(e) = ctx.accept_bulk_lane(conn).await {
                                    debug!("inbound bulk lane rejected: {e}");
                                }
                            } else if let Err(e) = ctx.establish(conn).await {
                                debug!("inbound connection rejected: {e}");
                            }
                        }
                        Ok(Err(e)) => debug!("inbound handshake failed: {e}"),
                        Err(_) => debug!("inbound handshake timed out"),
                    }
                };
                ctx.cancel.run_until_cancelled(accept).await;
            });
        }
    }

    async fn mdns_loop<S>(self: Arc<Self>, mut events: S)
    where
        S: futures_util::Stream<Item = DiscoveryEvent> + Unpin + Send + 'static,
    {
        let subnet = self.registry.subnet();
        loop {
            let ev = tokio::select! {
                _ = self.cancel.cancelled() => break,
                ev = events.next() => match ev {
                    Some(ev) => ev,
                    None => break,
                },
            };
            match ev {
                DiscoveryEvent::Discovered { endpoint_info, .. } => {
                    let id = endpoint_info.endpoint_id;
                    if id == self.local_id() || !self.may_contact(&id) {
                        continue;
                    }
                    let info = PeerInfo {
                        relay_urls: sanitize_relays(
                            endpoint_info.relay_urls().map(|u| u.to_string()).collect(),
                        ),
                        direct_addrs: sanitize_addrs(
                            endpoint_info.ip_addrs().copied().collect(),
                            subnet,
                        ),
                        ..Default::default()
                    };
                    let addr = info.endpoint_addr(id);
                    if addr.is_empty() {
                        continue;
                    }
                    if let Some(h) = self.registry.peer(&id) {
                        self.memory.add_endpoint_info(EndpointInfo::from(addr));
                        // Lazy mode / idle-parked peer: fresher addresses only, no dial.
                        if !self.lazy_connect && !h.is_idle_parked() && !h.is_connected() {
                            h.signal_demand();
                        }
                        continue;
                    }
                    if lock(&self.mdns_only).len() >= MAX_MDNS_ONLY_PEERS {
                        continue;
                    }
                    // Unknown LAN peer: track it without an IP (no route, not
                    // gossiped or persisted) so its supervisor dials with
                    // retries; the handshake supplies its virtual IP.
                    info!(peer = %id.fmt_short(), "discovered LAN peer via mDNS");
                    self.learn_peer(id, info, UpdateSource::Gossip);
                    // Only track in `mdns_only` if the peer wasn't already authenticated
                    // concurrently before we reached this line.
                    if self
                        .registry
                        .peer_info(&id)
                        .is_some_and(|p| p.virtual_ip.is_none())
                    {
                        lock(&self.mdns_only).insert(id);
                    }
                }
                DiscoveryEvent::Expired { endpoint_id }
                    if lock(&self.mdns_only).remove(&endpoint_id) =>
                {
                    if let Some(old_handle) = self.registry.remove_unverified(&endpoint_id) {
                        old_handle.wake();
                    }
                }
                _ => {}
            }
        }
    }

    async fn persist_loop(self: Arc<Self>, store: PeerStateStore) {
        loop {
            if self.sleep_or_cancel(PERSIST_INTERVAL).await {
                break;
            }
            if self.registry.take_dirty() {
                save_peers(&store, &self.registry).await;
            }
        }
    }

    fn local_hello(&self, ekm: &[u8; 32], remote_id: &EndpointId) -> ControlMsg {
        let (relay_urls, direct_addrs) = self.local_addrs();
        ControlMsg::Hello {
            version: PROTOCOL_VERSION,
            auth_mac: compute_auth_mac(&self.network_secret, ekm, &self.local_id(), remote_id),
            virtual_ip: self.registry.local_ip().octets(),
            hostname: self.hostname.clone(),
            relay_urls,
            direct_addrs,
            timestamp_ms: self.local_seq,
        }
    }

    /// Validates the peer's Hello (version, PSK MAC, address) and turns it
    /// into first-hand peer info.
    fn check_hello(
        &self,
        ekm: &[u8; 32],
        remote_id: &EndpointId,
        msg: ControlMsg,
    ) -> Result<PeerInfo, VpnError> {
        let ControlMsg::Hello {
            version,
            auth_mac,
            virtual_ip,
            hostname,
            relay_urls,
            direct_addrs,
            timestamp_ms,
        } = msg
        else {
            return Err(VpnError::Protocol("first message was not Hello".into()));
        };
        if version != PROTOCOL_VERSION {
            return Err(VpnError::Protocol(format!("unsupported version {version}")));
        }
        let expected = compute_auth_mac(&self.network_secret, ekm, remote_id, &self.local_id());
        if !verify_auth_mac(&expected, &auth_mac) {
            return Err(VpnError::Auth(format!(
                "bad network credentials from {}",
                remote_id.fmt_short()
            )));
        }
        let peer_ip = Ipv4Addr::from(virtual_ip);
        if !is_assignable(peer_ip, self.registry.subnet()) {
            return Err(VpnError::Protocol(format!(
                "peer ip {peer_ip} outside subnet"
            )));
        }
        Ok(PeerInfo {
            virtual_ip: Some(peer_ip),
            hostname: sanitize_hostname(&hostname),
            relay_urls: sanitize_relays(relay_urls),
            direct_addrs: sanitize_addrs(direct_addrs, self.registry.subnet()),
            last_seen_ms: crate::unix_ms(),
            seq: timestamp_ms,
        })
    }

    /// Authenticates a fresh connection (either direction) and, on success,
    /// installs it and spawns its RX and control tasks.
    ///
    /// The dialer speaks first; the acceptor verifies the dialer's MAC before
    /// revealing anything about itself to an unauthenticated party.
    async fn establish(self: &Arc<Self>, conn: Connection) -> Result<(), VpnError> {
        let remote_id = conn.remote_id();
        if remote_id == self.local_id() {
            conn.close(VarInt::from_u32(1), b"self");
            return Err(VpnError::Protocol("connected to self".into()));
        }
        if !self.may_contact(&remote_id) {
            conn.close(VarInt::from_u32(5), b"spoke only connects to hub");
            return Err(VpnError::Auth(
                "spoke accepts connections from its hubs only".into(),
            ));
        }
        if self.check_access(&remote_id) == AccessDecision::Deny {
            conn.close(VarInt::from_u32(5), b"access denied");
            return Err(VpnError::Auth("peer is denied".into()));
        }
        let ekm = match export_session_ekm(&conn) {
            Ok(e) => e,
            Err(e) => {
                conn.close(VarInt::from_u32(1), b"auth failed");
                return Err(e);
            }
        };
        let stream_err = |e: iroh::endpoint::ConnectionError| {
            VpnError::Transport(format!("control stream: {e}"))
        };
        let (mut send, recv, info, primary_ekm) = if conn.side().is_client() {
            let handshake = async {
                let (mut send, mut recv) = conn.open_bi().await.map_err(stream_err)?;
                write_control_msg(&mut send, &self.local_hello(&ekm, &remote_id)).await?;
                let info =
                    self.check_hello(&ekm, &remote_id, read_control_msg(&mut recv).await?)?;
                Ok::<_, VpnError>((send, recv, info, ekm))
            };
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    if let VpnError::Auth(_) = e {
                        warn!(peer = %remote_id.fmt_short(), "rejected peer: bad network credentials");
                        conn.close(VarInt::from_u32(1), b"auth failed");
                    } else {
                        conn.close(VarInt::from_u32(1), b"handshake failed");
                    }
                    return Err(e);
                }
                Err(_) => {
                    conn.close(VarInt::from_u32(1), b"handshake timeout");
                    return Err(VpnError::Protocol("handshake timed out".into()));
                }
            }
        } else {
            // Server side: read and cryptographically verify peer's Hello BEFORE checking
            // approval and BEFORE revealing our own Hello (zero info leak to unapproved peers).
            let read_hello = async {
                let (send, mut recv) = conn.accept_bi().await.map_err(stream_err)?;
                let info =
                    self.check_hello(&ekm, &remote_id, read_control_msg(&mut recv).await?)?;
                Ok::<_, VpnError>((send, recv, info))
            };
            let (mut send, recv, info) =
                match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_hello).await {
                    Ok(Ok(v)) => v,
                    Ok(Err(e)) => {
                        if let VpnError::Auth(_) = e {
                            warn!(peer = %remote_id.fmt_short(), "rejected peer: bad network credentials");
                            conn.close(VarInt::from_u32(1), b"auth failed");
                        } else {
                            conn.close(VarInt::from_u32(1), b"handshake failed");
                        }
                        return Err(e);
                    }
                    Err(_) => {
                        conn.close(VarInt::from_u32(1), b"handshake timeout");
                        return Err(VpnError::Protocol("handshake timed out".into()));
                    }
                };
            let Some(peer_ip) = info.virtual_ip else {
                conn.close(VarInt::from_u32(1), b"internal");
                return Err(VpnError::Protocol("missing peer ip".into()));
            };
            // Connection approval gate: wait until user accepts or denies.
            loop {
                match self.check_access(&remote_id) {
                    AccessDecision::Allow => break,
                    AccessDecision::Deny => {
                        conn.close(VarInt::from_u32(5), b"access denied");
                        return Err(VpnError::Auth("peer is denied".into()));
                    }
                    AccessDecision::Pending => {
                        let remote_addr = selected_remote_addr(&conn);
                        let notify = {
                            let now = crate::unix_ms();
                            let mut access = lock(&self.access);
                            // Re-check under the lock so an approve/deny between check_access and
                            // inserting into `pending` cannot be missed.
                            match access.check(&remote_id) {
                                AccessDecision::Allow => break,
                                AccessDecision::Deny => {
                                    conn.close(VarInt::from_u32(5), b"access denied");
                                    return Err(VpnError::Auth("peer is denied".into()));
                                }
                                AccessDecision::Pending => {}
                            }
                            access.prune_stale_pending(now);
                            if !access.pending.contains_key(&remote_id)
                                && access.pending.len() >= MAX_PENDING_PEERS
                            {
                                conn.close(VarInt::from_u32(5), b"pending queue full");
                                return Err(VpnError::Auth(
                                    "too many pending approval requests".into(),
                                ));
                            }
                            let is_new = !access.pending.contains_key(&remote_id);
                            let entry = access.pending.entry(remote_id).or_insert_with(|| {
                                PendingPeerEntry {
                                    hostname: info.hostname.clone(),
                                    virtual_ip: peer_ip,
                                    remote_addr: remote_addr.clone(),
                                    peer_info: info.clone(),
                                    requested_at_ms: now,
                                    last_seen_ms: now,
                                    notify: Arc::new(Notify::new()),
                                }
                            });
                            entry.hostname = info.hostname.clone();
                            entry.virtual_ip = peer_ip;
                            if remote_addr.is_some() {
                                entry.remote_addr = remote_addr;
                            }
                            entry.peer_info = info.clone();
                            entry.last_seen_ms = now;
                            if is_new {
                                info!(
                                    peer = %remote_id.fmt_short(),
                                    host = %info.hostname,
                                    ip = %peer_ip,
                                    "connection request awaiting local approval"
                                );
                            }
                            entry.notify.clone()
                        };
                        tokio::select! {
                            biased;
                            _ = self.cancel.cancelled() => {
                                conn.close(VarInt::from_u32(0), b"shutdown");
                                return Err(VpnError::Protocol("shutdown".into()));
                            }
                            _ = notify.notified() => continue,
                            _ = conn.closed() => {
                                // Keep the pending entry so the user can still accept/deny later.
                                return Err(VpnError::Protocol("pending peer disconnected".into()));
                            }
                        }
                    }
                }
            }
            match tokio::time::timeout(
                HANDSHAKE_TIMEOUT,
                write_control_msg(&mut send, &self.local_hello(&ekm, &remote_id)),
            )
            .await
            {
                Ok(Ok(())) => (send, recv, info, ekm),
                Ok(Err(e)) => {
                    conn.close(VarInt::from_u32(1), b"handshake failed");
                    return Err(e);
                }
                Err(_) => {
                    conn.close(VarInt::from_u32(1), b"handshake timeout");
                    return Err(VpnError::Protocol("handshake timed out".into()));
                }
            }
        };
        if self.check_access(&remote_id) == AccessDecision::Deny {
            conn.close(VarInt::from_u32(5), b"access denied");
            return Err(VpnError::Auth("peer is denied".into()));
        }
        let Some(peer_ip) = info.virtual_ip else {
            conn.close(VarInt::from_u32(1), b"internal");
            return Err(VpnError::Protocol("missing peer ip".into()));
        };
        let addr = info.endpoint_addr(remote_id);
        let conn_cancel = self.cancel.child_token();
        let handle = match self.registry.register_and_install(
            remote_id,
            info,
            conn.clone(),
            primary_ekm,
            conn_cancel.child_token(),
        ) {
            Ok((h, InstallOutcome::Installed | InstallOutcome::Replaced)) => h,
            Ok((_, InstallOutcome::RejectedDuplicate)) => {
                debug!(peer = %remote_id.fmt_short(), "dropped duplicate connection");
                return Ok(());
            }
            Ok((_, InstallOutcome::NotRegistered)) => {
                conn.close(VarInt::from_u32(1), b"internal");
                return Err(VpnError::Protocol("peer vanished during handshake".into()));
            }
            Err(
                RegisterOutcome::ConflictsWithLocal { winner_id }
                | RegisterOutcome::ConflictsWithPeer { winner_id },
            ) => {
                error!(
                    peer = %remote_id.fmt_short(),
                    ip = %peer_ip,
                    holder = %winner_id.fmt_short(),
                    "virtual IP conflict; rejecting peer (give one node a different interface.ip)"
                );
                // A hub never reveals which spoke holds the address.
                let notice = ControlMsg::IpConflict {
                    claimed_ip: peer_ip.octets(),
                    winner_id: if self.role == TopologyRole::Hub {
                        [0u8; 32]
                    } else {
                        *winner_id.as_bytes()
                    },
                };
                let _ = tokio::time::timeout(
                    Duration::from_secs(1),
                    write_control_msg(&mut send, &notice),
                )
                .await;
                let _ = tokio::time::timeout(Duration::from_secs(1), conn.closed()).await;
                conn.close(VarInt::from_u32(4), b"ip conflict");
                return Err(VpnError::Protocol(format!(
                    "virtual IP conflict on {peer_ip}"
                )));
            }
            Err(other) => {
                conn.close(VarInt::from_u32(1), b"rejected");
                return Err(VpnError::Protocol(format!("peer rejected: {other:?}")));
            }
        };
        if !addr.is_empty() {
            self.memory.set_endpoint_info(EndpointInfo::from(addr));
        }
        lock(&self.mdns_only).remove(&remote_id);
        self.ensure_supervisor(&handle);
        info!(
            peer = %remote_id.fmt_short(),
            ip = %peer_ip,
            host = %handle_hostname(&self.registry, &remote_id),
            side = ?conn.side(),
            "peer connected"
        );

        self.tasks.spawn(datapath::run_peer_rx(
            conn.clone(),
            handle.clone(),
            peer_ip,
            self.rx_policy(self.is_hub_peer(&remote_id)),
            self.tun_tx.clone(),
            conn_cancel.clone(),
        ));
        self.tasks.spawn(
            self.clone()
                .run_control(conn, handle, send, recv, conn_cancel),
        );
        Ok(())
    }

    /// Dials `n_lanes` parallel QUIC connections for bulk TCP traffic and
    /// installs them into `active.bulk` once authenticated.
    async fn dial_bulk_lanes(
        self: Arc<Self>,
        handle: Arc<PeerHandle>,
        active: Arc<ActiveConn>,
        n_lanes: usize,
        use_vnet: bool,
    ) {
        let remote_id = handle.endpoint_id;
        let addr = self
            .registry
            .dial_addr(&remote_id)
            .unwrap_or_else(|| EndpointAddr::from(remote_id));
        let mut policy = self.rx_policy(self.is_hub_peer(&remote_id));
        policy.tun_vnet_hdr = use_vnet;
        let mut futs = Vec::with_capacity(n_lanes);
        for lane_idx in 0..n_lanes {
            let ctx = self.clone();
            let addr = addr.clone();
            let handle = handle.clone();
            let active = active.clone();
            let policy = policy.clone();
            futs.push(async move {
                let dial = tokio::time::timeout(
                    HANDSHAKE_TIMEOUT,
                    ctx.endpoint.connect(addr, &ctx.lane_alpn),
                )
                .await;
                let lane_conn = match dial {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        debug!(peer = %remote_id.fmt_short(), lane_idx, "bulk lane dial failed: {e}");
                        return None;
                    }
                    Err(_) => {
                        debug!(peer = %remote_id.fmt_short(), lane_idx, "bulk lane dial timed out");
                        return None;
                    }
                };
                let Ok(lane_ekm) = export_session_ekm(&lane_conn) else {
                    lane_conn.close(VarInt::from_u32(1), b"ekm");
                    return None;
                };
                let mut send = match lane_conn.open_uni().await {
                    Ok(s) => s,
                    Err(_) => {
                        lane_conn.close(VarInt::from_u32(1), b"open_uni");
                        return None;
                    }
                };
                let mac = compute_lane_auth_mac(
                    &ctx.network_secret,
                    &lane_ekm,
                    &active.primary_ekm,
                    &ctx.local_id(),
                    &remote_id,
                );
                let hello = lane::hello(&mac, lane_idx as u8, use_vnet);
                if send.write_all(&hello).await.is_err() {
                    lane_conn.close(VarInt::from_u32(1), b"hello write");
                    return None;
                }
                let mut recv = match tokio::time::timeout(HANDSHAKE_TIMEOUT, lane_conn.accept_uni()).await {
                    Ok(Ok(r)) => r,
                    _ => {
                        lane_conn.close(VarInt::from_u32(1), b"accept_uni");
                        return None;
                    }
                };
                let mut peer_hello = [0u8; LANE_HELLO_LEN];
                if tokio::time::timeout(HANDSHAKE_TIMEOUT, recv.read_exact(&mut peer_hello))
                    .await
                    .map(|r| r.is_ok())
                    != Ok(true)
                {
                    lane_conn.close(VarInt::from_u32(1), b"peer hello read");
                    return None;
                }
                let expected = compute_lane_auth_mac(
                    &ctx.network_secret,
                    &lane_ekm,
                    &active.primary_ekm,
                    &remote_id,
                    &ctx.local_id(),
                );
                let Some((got, _, _)) = lane::parse_hello(&peer_hello) else {
                    lane_conn.close(VarInt::from_u32(1), b"invalid lane flags");
                    return None;
                };
                if !verify_auth_mac(&expected, &got)
                    || !lane::accepts_reply(lane_idx as u8, use_vnet, &peer_hello)
                {
                    lane_conn.close(VarInt::from_u32(1), b"lane auth failed");
                    return None;
                }
                let (lane_tx, lane_rx) = mpsc::channel(BULK_LANE_CHANNEL_CAP);
                ctx.tasks.spawn(datapath::run_bulk_lane_rx(
                    recv,
                    handle.clone(),
                    active.virtual_ip,
                    policy,
                    ctx.tun_tx.clone(),
                    active.stable_id,
                    lane_conn.clone(),
                    active.bulk_cancel.clone(),
                ));
                ctx.tasks.spawn(datapath::run_bulk_lane_tx(
                    send,
                    lane_rx,
                    handle,
                    active.stable_id,
                    lane_conn,
                    active.bulk_cancel.clone(),
                ));
                Some(lane_tx)
            });
        }
        let results = tokio::select! {
            _ = active.bulk_cancel.cancelled() => return,
            r = futures_util::future::join_all(futs) => r,
        };
        let txs: Vec<_> = results.into_iter().flatten().collect();
        if !txs.is_empty() && !active.bulk_cancel.is_cancelled() {
            info!(
                peer = %remote_id.fmt_short(),
                lanes = txs.len(),
                vnet_hdr = use_vnet,
                "bulk data lanes active"
            );
            active.install_bulk_pool(txs, use_vnet);
        }
    }

    /// Authenticates an inbound bulk data lane against the peer's active primary
    /// session and attaches its RX/TX tasks.
    async fn accept_bulk_lane(self: &Arc<Self>, lane_conn: Connection) -> Result<(), VpnError> {
        let remote_id = lane_conn.remote_id();
        let Some(handle) = self.registry.peer(&remote_id) else {
            lane_conn.close(VarInt::from_u32(1), b"unknown peer");
            return Err(VpnError::Auth("lane for unknown peer".into()));
        };
        let Some(active) = handle.active_conn().as_ref().map(Arc::clone) else {
            lane_conn.close(VarInt::from_u32(1), b"no primary");
            return Err(VpnError::Auth("lane without primary session".into()));
        };
        let lane_ekm = export_session_ekm(&lane_conn)?;
        let mut recv = tokio::time::timeout(HANDSHAKE_TIMEOUT, lane_conn.accept_uni())
            .await
            .map_err(|_| VpnError::Protocol("lane stream timeout".into()))?
            .map_err(|e| VpnError::Transport(format!("lane accept_uni: {e}")))?;
        let mut peer_hello = [0u8; LANE_HELLO_LEN];
        tokio::time::timeout(HANDSHAKE_TIMEOUT, recv.read_exact(&mut peer_hello))
            .await
            .map_err(|_| VpnError::Protocol("lane hello timeout".into()))?
            .map_err(|e| VpnError::Transport(format!("lane hello read: {e}")))?;
        let expected = compute_lane_auth_mac(
            &self.network_secret,
            &lane_ekm,
            &active.primary_ekm,
            &remote_id,
            &self.local_id(),
        );
        let Some((got, lane_idx, requested_vnet)) = lane::parse_hello(&peer_hello) else {
            lane_conn.close(VarInt::from_u32(1), b"invalid lane flags");
            return Err(VpnError::Protocol("invalid lane flags".into()));
        };
        if !verify_auth_mac(&expected, &got) {
            lane_conn.close(VarInt::from_u32(1), b"lane auth failed");
            return Err(VpnError::Auth("invalid lane MAC".into()));
        }
        let use_vnet = self.tun_vnet_hdr && requested_vnet;
        let mut send = lane_conn
            .open_uni()
            .await
            .map_err(|e| VpnError::Transport(format!("lane open_uni: {e}")))?;
        let mac = compute_lane_auth_mac(
            &self.network_secret,
            &lane_ekm,
            &active.primary_ekm,
            &self.local_id(),
            &remote_id,
        );
        let reply = lane::hello(&mac, lane_idx, use_vnet);
        send.write_all(&reply)
            .await
            .map_err(|e| VpnError::Transport(format!("lane reply write: {e}")))?;

        let mut policy = self.rx_policy(self.is_hub_peer(&remote_id));
        policy.tun_vnet_hdr = use_vnet;
        let (lane_tx, lane_rx) = mpsc::channel(BULK_LANE_CHANNEL_CAP);
        self.tasks.spawn(datapath::run_bulk_lane_rx(
            recv,
            handle.clone(),
            active.virtual_ip,
            policy,
            self.tun_tx.clone(),
            active.stable_id,
            lane_conn.clone(),
            active.bulk_cancel.clone(),
        ));
        self.tasks.spawn(datapath::run_bulk_lane_tx(
            send,
            lane_rx,
            handle,
            active.stable_id,
            lane_conn,
            active.bulk_cancel.clone(),
        ));
        if active.add_server_lane(lane_tx) {
            info!(
                peer = %remote_id.fmt_short(),
                vnet_hdr = use_vnet,
                "bulk data lanes active (server)"
            );
        }
        Ok(())
    }

    async fn run_control(
        self: Arc<Self>,
        conn: Connection,
        handle: Arc<PeerHandle>,
        send: SendStream,
        mut recv: RecvStream,
        conn_cancel: CancellationToken,
    ) {
        let remote_id = conn.remote_id();
        let stable_id = conn.stable_id();
        // Reads happen in their own task: framed reads are not cancel-safe.
        let (msg_tx, msg_rx) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            loop {
                let m = read_control_msg(&mut recv).await;
                let done = m.is_err();
                if msg_tx.send(m).await.is_err() || done {
                    break;
                }
            }
        });
        let reason = self
            .control_loop(&conn, &handle, send, msg_rx, &conn_cancel)
            .await;
        reader.abort();
        conn_cancel.cancel();
        // Without its control stream a connection is unusable (no liveness, no PEX).
        if conn.close_reason().is_none() {
            conn.close(VarInt::from_u32(5), b"control stream closed");
        }
        let peer_idle = conn.close_reason().as_ref().is_some_and(is_peer_idle_close);
        if peer_idle {
            handle.set_idle_parked(true);
        }
        self.registry.clear_connection(&remote_id, stable_id);
        // Never lose the reorder-window teardown when the writer queue is full.
        tokio::select! {
            _ = self.cancel.cancelled() => {}
            _ = self.tun_tx.send(TunMsg::BulkClosed { peer_session: stable_id }) => {}
        }
        // Lazy mode and remote idle disconnects redial only on outbound demand.
        if !self.lazy_connect && !peer_idle {
            handle.wake();
        }
        info!(peer = %remote_id.fmt_short(), %reason, "peer connection closed");
    }

    async fn control_loop(
        self: &Arc<Self>,
        conn: &Connection,
        handle: &Arc<PeerHandle>,
        mut send: SendStream,
        mut msg_rx: mpsc::Receiver<Result<ControlMsg, VpnError>>,
        conn_cancel: &CancellationToken,
    ) -> String {
        let is_hub = self.role == TopologyRole::Hub;
        // Subscribe before the first RouteUpdate so no pipe change is missed.
        let mut fed_sub = self.federation.subscribe_subnets();
        fed_sub.mark_unchanged();
        let mut fed_updates = is_hub;
        let caps = ControlMsg::Capabilities {
            vnet_hdr: self.tun_vnet_hdr,
            bulk_lanes: self.bulk_lanes,
        };
        if let Err(e) = send_ctrl(&mut send, &caps, conn_cancel).await {
            return e;
        }
        if let Err(e) = send_ctrl(&mut send, &self.pex_message(), conn_cancel).await {
            return e;
        }
        if is_hub
            && let Err(e) = send_ctrl(&mut send, &self.route_update_msg(), conn_cancel).await
        {
            return e;
        }
        let mut caps_received = false;
        let mut last_pex = Instant::now();
        let mut pex_gen = self.registry.subscribe_pex();
        pex_gen.mark_unchanged();
        let start = tokio::time::Instant::now();
        let mut ping = tokio::time::interval_at(start + PING_INTERVAL, PING_INTERVAL);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut pex = tokio::time::interval_at(start + PEX_INTERVAL, PEX_INTERVAL);
        pex.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_pong = Instant::now();
        let mut ping_nonce: u64 = rand::random();
        // Lazy mode: close after this long without data-plane traffic.
        let idle_limit_ms = (self.lazy_connect && self.idle_disconnect_secs > 0)
            .then(|| self.idle_disconnect_secs.saturating_mul(1000));
        let mut idle_check =
            tokio::time::interval_at(start + IDLE_CHECK_INTERVAL, IDLE_CHECK_INTERVAL);
        idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            let send_pex = tokio::select! {
                _ = conn_cancel.cancelled() => return "shutdown".into(),
                e = conn.closed() => return e.to_string(),
                m = msg_rx.recv() => {
                    let msg = match m {
                        Some(Ok(msg)) => msg,
                        Some(Err(e)) => return e.to_string(),
                        None => return "control stream ended".into(),
                    };
                    match msg {
                        ControlMsg::PeerExchange { peers } => {
                            if peers.len() <= MAX_PEX_PEERS {
                                if self.role == TopologyRole::Mesh
                                    && let Some(active) = handle.active_conn().as_ref()
                                    && active.stable_id == conn.stable_id()
                                {
                                    let local = self.local_id();
                                    let mut advertised = lock(&active.advertised);
                                    advertised.clear();
                                    advertised.extend(peers.iter().map(|p| p.endpoint_id).filter(|id| {
                                        id != local.as_bytes() && id != handle.endpoint_id.as_bytes()
                                    }));
                                }
                                self.handle_pex(handle.endpoint_id, peers);
                            }
                        }
                        ControlMsg::Ping { nonce } => {
                            if let Err(e) = send_ctrl(&mut send, &ControlMsg::Pong { nonce }, conn_cancel).await {
                                return e;
                            }
                        }
                        ControlMsg::Pong { .. } => last_pong = Instant::now(),
                        ControlMsg::IpConflict { claimed_ip, winner_id } => {
                            let winner = EndpointId::from_bytes(&winner_id)
                                .map(|w| w.fmt_short().to_string())
                                .unwrap_or_default();
                            error!(
                                peer = %handle.endpoint_id.fmt_short(),
                                ip = %Ipv4Addr::from(claimed_ip),
                                %winner,
                                "peer rejected us: virtual IP conflict; change interface.ip in the config"
                            );
                            conn.close(VarInt::from_u32(4), b"ip conflict");
                            return "ip conflict".into();
                        }
                        ControlMsg::Capabilities {
                            vnet_hdr: peer_vnet,
                            bulk_lanes: peer_lanes,
                        } if !caps_received => {
                            caps_received = true;
                            let n_lanes = self.bulk_lanes.min(peer_lanes) as usize;
                            let use_vnet = self.tun_vnet_hdr && peer_vnet;
                            if n_lanes > 0
                                && let Some(active) = handle.active_conn().as_ref().map(Arc::clone)
                                && active.stable_id == conn.stable_id()
                            {
                                if conn.side().is_client() {
                                    self.tasks.spawn(self.clone().dial_bulk_lanes(
                                        handle.clone(),
                                        active,
                                        n_lanes,
                                        use_vnet,
                                    ));
                                } else if !active.configure_server_bulk(n_lanes, use_vnet) {
                                    let active_bg = active.clone();
                                    let peer_short = handle.endpoint_id.fmt_short();
                                    self.tasks.spawn(async move {
                                        tokio::select! {
                                            _ = active_bg.bulk_cancel.cancelled() => {}
                                            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                                                if active_bg.flush_server_bulk() {
                                                    info!(peer = %peer_short, vnet_hdr = use_vnet, "bulk data lanes active (server partial)");
                                                }
                                            }
                                        }
                                    });
                                } else {
                                    info!(
                                        peer = %handle.endpoint_id.fmt_short(),
                                        lanes = n_lanes,
                                        vnet_hdr = use_vnet,
                                        "bulk data lanes active (server)"
                                    );
                                }
                            }
                        }
                        ControlMsg::RouteUpdate {
                            remote_subnets,
                            hub_forwards_spokes,
                        } => {
                            if self.is_hub_peer(&handle.endpoint_id) {
                                self.apply_route_update(
                                    handle.endpoint_id,
                                    remote_subnets,
                                    hub_forwards_spokes,
                                );
                            }
                        }
                        ControlMsg::Capabilities { .. } => debug!("ignoring repeated Capabilities"),
                        ControlMsg::Hello { .. } => debug!("ignoring repeated Hello"),
                    }
                    false
                }
                _ = ping.tick() => {
                    if last_pong.elapsed() > PING_TIMEOUT {
                        conn.close(VarInt::from_u32(5), b"ping timeout");
                        return "ping timeout".into();
                    }
                    ping_nonce = ping_nonce.wrapping_add(1);
                    if let Err(e) = send_ctrl(&mut send, &ControlMsg::Ping { nonce: ping_nonce }, conn_cancel).await {
                        return e;
                    }
                    false
                }
                _ = pex.tick() => true,
                r = pex_gen.changed() => r.is_ok(),
                // Hub: every merged/closed pipe changes the routes spokes need.
                r = fed_sub.changed(), if fed_updates => {
                    if r.is_ok() {
                        if let Err(e) = send_ctrl(&mut send, &self.route_update_msg(), conn_cancel).await {
                            return e;
                        }
                    } else {
                        fed_updates = false;
                    }
                    false
                }
                _ = idle_check.tick(), if idle_limit_ms.is_some() => {
                    if idle_limit_ms.is_some_and(|limit| handle.idle_ms() >= limit) {
                        conn.close(VarInt::from_u32(IDLE_CLOSE_CODE), b"idle timeout");
                        return "idle timeout".into();
                    }
                    false
                }
            };
            if send_pex {
                let since = last_pex.elapsed();
                if since < PEX_MIN_SPACING {
                    tokio::select! {
                        _ = conn_cancel.cancelled() => return "shutdown".into(),
                        _ = tokio::time::sleep(PEX_MIN_SPACING - since) => {}
                    }
                }
                pex_gen.mark_unchanged();
                last_pex = Instant::now();
                if let Err(e) = send_ctrl(&mut send, &self.pex_message(), conn_cancel).await {
                    return e;
                }
            }
        }
    }

    fn handle_pex(self: &Arc<Self>, sender: EndpointId, peers: Vec<crate::protocol::PeerRecord>) {
        let local = self.local_id();
        for rec in peers {
            let Ok(id) = EndpointId::from_bytes(&rec.endpoint_id) else {
                continue;
            };
            if id == local {
                continue;
            }
            // Hubs and spokes accept only the sender's own record: spokes never
            // learn each other and a hub never acts on hearsay.
            if self.role != TopologyRole::Mesh && (id != sender || !self.may_contact(&id)) {
                continue;
            }
            // The sender's own record is first-hand (refreshes its addresses);
            // everything else is gossip.
            let source = if id == sender {
                UpdateSource::SelfUpdate
            } else {
                UpdateSource::Gossip
            };
            self.learn_peer(
                id,
                PeerInfo {
                    virtual_ip: Some(Ipv4Addr::from(rec.virtual_ip)),
                    hostname: sanitize_hostname(&rec.hostname),
                    relay_urls: sanitize_relays(rec.relay_urls),
                    direct_addrs: sanitize_addrs(rec.direct_addrs, self.registry.subnet()),
                    last_seen_ms: rec.last_seen_ms,
                    seq: rec.seq,
                },
                source,
            );
        }
    }

    /// Our side of the merge handshake: `MergeAccepted` or `MergeRequest`.
    fn fed_hello(&self, accepted: bool) -> FedMsg {
        let subnet = self.registry.subnet();
        let network_name = self.network_name.clone();
        let hostname = self.hostname.clone();
        let hub_ip = self.registry.local_ip().octets();
        let subnet_addr = subnet.network().octets();
        let subnet_prefix = subnet.prefix_len();
        if accepted {
            FedMsg::MergeAccepted {
                version: FED_PROTOCOL_VERSION,
                network_name,
                hostname,
                hub_ip,
                subnet_addr,
                subnet_prefix,
            }
        } else {
            FedMsg::MergeRequest {
                version: FED_PROTOCOL_VERSION,
                network_name,
                hostname,
                hub_ip,
                subnet_addr,
                subnet_prefix,
            }
        }
    }

    /// `Err` (the reason) if `subnet` overlaps ours or another pipe's.
    fn check_no_overlap(&self, remote_id: EndpointId, subnet: Ipv4Net) -> Result<(), String> {
        match self
            .federation
            .has_overlap(subnet, self.registry.subnet(), Some(remote_id))
        {
            Some(net) => Err(format!("subnet {subnet} overlaps {net}")),
            None => Ok(()),
        }
    }

    /// Validates what a remote hub announced; `Err` is the reason told to it.
    fn check_remote_hub(
        &self,
        remote_id: EndpointId,
        version: u8,
        hub_ip: [u8; 4],
        subnet_addr: [u8; 4],
        subnet_prefix: u8,
    ) -> Result<(Ipv4Net, Ipv4Addr), String> {
        if version != FED_PROTOCOL_VERSION {
            return Err(format!("unsupported federation version {version}"));
        }
        let subnet = checked_subnet(subnet_addr, subnet_prefix).ok_or_else(|| {
            format!(
                "invalid subnet {}/{subnet_prefix}",
                Ipv4Addr::from(subnet_addr)
            )
        })?;
        let hub_ip = Ipv4Addr::from(hub_ip);
        if !is_assignable(hub_ip, subnet) {
            return Err(format!("hub ip {hub_ip} is not a host address of {subnet}"));
        }
        self.check_no_overlap(remote_id, subnet)?;
        Ok((subnet, hub_ip))
    }

    /// Inbound Hub-to-Hub merge: validates the request, waits for local
    /// consent unless the remote hub is already approved, then installs the pipe.
    async fn accept_federation(self: Arc<Self>, conn: Connection) -> Result<(), VpnError> {
        let remote_id = conn.remote_id();
        if self.role != TopologyRole::Hub {
            conn.close(VarInt::from_u32(5), b"not a hub");
            return Err(VpnError::Auth("hub merge request on a non-hub node".into()));
        }
        if remote_id == self.local_id() {
            conn.close(VarInt::from_u32(1), b"self");
            return Err(VpnError::Protocol("hub merge with self".into()));
        }
        let read_request = async {
            let (send, mut recv) = conn
                .accept_bi()
                .await
                .map_err(|e| VpnError::Transport(format!("federation stream: {e}")))?;
            let msg = read_fed_msg(&mut recv).await?;
            Ok::<_, VpnError>((send, recv, msg))
        };
        let (mut send, recv, msg) = match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_request).await
        {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                conn.close(VarInt::from_u32(1), b"handshake failed");
                return Err(e);
            }
            Err(_) => {
                conn.close(VarInt::from_u32(1), b"handshake timeout");
                return Err(VpnError::Protocol("hub merge handshake timed out".into()));
            }
        };
        let FedMsg::MergeRequest {
            version,
            network_name,
            hostname,
            hub_ip,
            subnet_addr,
            subnet_prefix,
        } = msg
        else {
            conn.close(VarInt::from_u32(1), b"expected merge request");
            return Err(VpnError::Protocol(
                "first federation message was not MergeRequest".into(),
            ));
        };
        let (remote_subnet, hub_ip) =
            match self.check_remote_hub(remote_id, version, hub_ip, subnet_addr, subnet_prefix) {
                Ok(v) => v,
                Err(reason) => {
                    reject_merge(&conn, &mut send, &reason).await;
                    return Err(VpnError::Protocol(reason));
                }
            };
        let network_name = sanitize_label(&network_name);
        let hostname = sanitize_hostname(&hostname);
        let remote_addr = selected_remote_addr(&conn);

        // Consent gate. Decisions wake the single waiter with a stored permit,
        // so a decision made before the waiter parks is never lost.
        let gate = {
            let mut fed = lock(&self.fed_ctrl);
            if fed.denied.contains(&remote_id) {
                Err("merge denied")
            } else if fed.approved.contains(&remote_id) {
                Ok(None)
            } else if !fed.pending.contains_key(&remote_id)
                && fed.pending.len() >= MAX_PENDING_MERGES
            {
                Err("too many pending merge requests")
            } else {
                let notify = Arc::new(Notify::new());
                let entry = PendingMergeEntry {
                    network_name: network_name.clone(),
                    hostname: hostname.clone(),
                    hub_ip,
                    remote_subnet,
                    remote_addr,
                    requested_at_ms: crate::unix_ms(),
                    notify: notify.clone(),
                };
                // A newer request from the same hub supersedes the older one.
                if let Some(old) = fed.pending.insert(remote_id, entry) {
                    old.notify.notify_one();
                }
                Ok(Some(notify))
            }
        };
        let notify = match gate {
            Ok(n) => n,
            Err(reason) => {
                reject_merge(&conn, &mut send, reason).await;
                return Err(VpnError::Auth(format!("hub merge rejected: {reason}")));
            }
        };
        if let Some(notify) = notify {
            info!(
                hub = %remote_id.fmt_short(),
                network = %network_name,
                host = %hostname,
                subnet = %remote_subnet,
                "hub merge request awaiting local approval"
            );
            enum Wait {
                Shutdown,
                Closed,
                TimedOut,
                Woken,
            }
            let wait = tokio::select! {
                _ = self.cancel.cancelled() => Wait::Shutdown,
                _ = conn.closed() => Wait::Closed,
                _ = notify.notified() => Wait::Woken,
                _ = tokio::time::sleep(FED_APPROVAL_TIMEOUT) => Wait::TimedOut,
            };
            let (approved, superseded) = {
                let mut fed = lock(&self.fed_ctrl);
                let ours = fed
                    .pending
                    .get(&remote_id)
                    .is_some_and(|e| Arc::ptr_eq(&e.notify, &notify));
                if ours {
                    fed.pending.remove(&remote_id);
                }
                (
                    !fed.denied.contains(&remote_id) && fed.approved.contains(&remote_id),
                    !ours && fed.pending.contains_key(&remote_id),
                )
            };
            match wait {
                Wait::Shutdown => {
                    conn.close(VarInt::from_u32(0), b"shutdown");
                    return Err(VpnError::Protocol("shutdown".into()));
                }
                Wait::Closed => {
                    return Err(VpnError::Protocol(
                        "hub merge requester disconnected".into(),
                    ));
                }
                Wait::TimedOut | Wait::Woken if !approved => {
                    let reason = if matches!(wait, Wait::TimedOut) {
                        "approval timed out"
                    } else if superseded {
                        "superseded by a newer merge request"
                    } else {
                        "merge denied"
                    };
                    reject_merge(&conn, &mut send, reason).await;
                    return Err(VpnError::Auth(format!("hub merge rejected: {reason}")));
                }
                Wait::TimedOut | Wait::Woken => {}
            }
            // Another pipe may have merged while we waited.
            if let Err(reason) = self.check_no_overlap(remote_id, remote_subnet) {
                reject_merge(&conn, &mut send, &reason).await;
                return Err(VpnError::Protocol(reason));
            }
        }
        match tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            write_fed_msg(&mut send, &self.fed_hello(true)),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                conn.close(VarInt::from_u32(1), b"handshake failed");
                return Err(e);
            }
            Err(_) => {
                conn.close(VarInt::from_u32(1), b"handshake timeout");
                return Err(VpnError::Protocol("hub merge handshake timed out".into()));
            }
        }
        self.install_pipe(
            conn,
            send,
            recv,
            remote_id,
            network_name,
            hostname,
            hub_ip,
            remote_subnet,
        )
    }

    /// Outbound Hub-to-Hub merge with the hub a token describes. Waits for the
    /// remote operator's consent; `deny`/`unmerge`/shutdown cancel it.
    async fn dial_federation(
        self: Arc<Self>,
        token: HubPeerToken,
        dial_id: u64,
        cancel: CancellationToken,
    ) {
        let Ok(remote_id) = token.endpoint_id() else {
            return;
        };
        let _guard = FedDialGuard {
            ctx: self.as_ref(),
            remote_id,
            dial_id,
        };
        if let Err(e) = self.merge_via_token(&token, remote_id, &cancel).await {
            if cancel.is_cancelled() {
                debug!(hub = %remote_id.fmt_short(), "hub merge cancelled: {e}");
            } else {
                warn!(hub = %remote_id.fmt_short(), "hub merge failed: {e}");
            }
        }
    }

    async fn merge_via_token(
        self: &Arc<Self>,
        token: &HubPeerToken,
        remote_id: EndpointId,
        cancel: &CancellationToken,
    ) -> Result<(), VpnError> {
        let expected_subnet = token.subnet()?;
        let addr = token.endpoint_addr()?;
        let conn = tokio::select! {
            _ = cancel.cancelled() => return Err(VpnError::Transport("hub merge cancelled".into())),
            r = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(addr, FEDERATION_ALPN)) => r
                .map_err(|_| VpnError::Transport("hub dial timed out".into()))?
                .map_err(|e| VpnError::Transport(format!("hub dial failed: {e}")))?,
        };
        let open = async {
            let (mut send, recv) = conn
                .open_bi()
                .await
                .map_err(|e| VpnError::Transport(format!("federation stream: {e}")))?;
            write_fed_msg(&mut send, &self.fed_hello(false)).await?;
            Ok::<_, VpnError>((send, recv))
        };
        let (send, mut recv) = match tokio::time::timeout(HANDSHAKE_TIMEOUT, open).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                conn.close(VarInt::from_u32(1), b"handshake failed");
                return Err(e);
            }
            Err(_) => {
                conn.close(VarInt::from_u32(1), b"handshake timeout");
                return Err(VpnError::Protocol("hub merge handshake timed out".into()));
            }
        };
        info!(hub = %remote_id.fmt_short(), "hub merge requested; awaiting the remote hub's approval");
        // The acceptor answers within FED_APPROVAL_TIMEOUT (rejecting on expiry).
        let reply = tokio::select! {
            _ = cancel.cancelled() => {
                conn.close(VarInt::from_u32(5), b"merge cancelled");
                return Err(VpnError::Transport("hub merge cancelled".into()));
            }
            r = tokio::time::timeout(FED_APPROVAL_TIMEOUT + HANDSHAKE_TIMEOUT, read_fed_msg(&mut recv)) => match r {
                Ok(r) => r,
                Err(_) => {
                    conn.close(VarInt::from_u32(1), b"approval timeout");
                    return Err(VpnError::Protocol("remote hub never answered the merge request".into()));
                }
            },
        };
        match reply {
            Ok(FedMsg::MergeAccepted {
                version,
                network_name,
                hostname,
                hub_ip,
                subnet_addr,
                subnet_prefix,
            }) => {
                let checked = self
                    .check_remote_hub(remote_id, version, hub_ip, subnet_addr, subnet_prefix)
                    .and_then(|(subnet, hub_ip)| {
                        if subnet == expected_subnet {
                            Ok((subnet, hub_ip))
                        } else {
                            Err(format!(
                                "remote hub now uses subnet {subnet}, its token announced {expected_subnet}"
                            ))
                        }
                    });
                let (subnet, hub_ip) = match checked {
                    Ok(v) => v,
                    Err(reason) => {
                        conn.close(VarInt::from_u32(1), b"invalid merge reply");
                        return Err(VpnError::Protocol(reason));
                    }
                };
                self.install_pipe(
                    conn,
                    send,
                    recv,
                    remote_id,
                    network_name,
                    hostname,
                    hub_ip,
                    subnet,
                )
            }
            Ok(FedMsg::MergeRejected { reason }) => {
                conn.close(VarInt::from_u32(5), b"merge rejected");
                Err(VpnError::Auth(format!(
                    "remote hub rejected the merge: {}",
                    sanitize_label(&reason)
                )))
            }
            Ok(_) => {
                conn.close(VarInt::from_u32(1), b"unexpected message");
                Err(VpnError::Protocol(
                    "unexpected federation message during merge".into(),
                ))
            }
            Err(e) => {
                if conn.close_reason().is_none() {
                    conn.close(VarInt::from_u32(1), b"handshake failed");
                }
                Err(e)
            }
        }
    }

    /// Installs a merged pipe, routes its subnet and spawns its RX and control
    /// tasks. Consent is re-checked under the federation lock, so a concurrent
    /// `deny`/`unmerge` either sees the pipe or prevents it.
    #[allow(clippy::too_many_arguments)]
    fn install_pipe(
        self: &Arc<Self>,
        conn: Connection,
        send: SendStream,
        recv: RecvStream,
        remote_id: EndpointId,
        network_name: String,
        hostname: String,
        hub_ip: Ipv4Addr,
        remote_subnet: Ipv4Net,
    ) -> Result<(), VpnError> {
        let local_id = self.local_id();
        let (pipe, ctrl_rx, displaced) = {
            let fed = lock(&self.fed_ctrl);
            if fed.denied.contains(&remote_id) || !fed.approved.contains(&remote_id) {
                conn.close(VarInt::from_u32(5), b"merge not approved");
                return Err(VpnError::Auth("hub merge is no longer approved".into()));
            }
            // Simultaneous mutual dial (opposite sides): both hubs keep the
            // connection dialed by the smaller id. A same-side duplicate is a
            // re-dial (e.g. remote restart) and replaces the old pipe.
            if let Some(old) = self.federation.get(&remote_id)
                && !old.is_closed()
                && !old.is_draining()
                && old.conn.close_reason().is_none()
                && old.conn.side() != conn.side()
                && !is_canonical(&local_id, &remote_id, conn.side())
            {
                conn.close(VarInt::from_u32(1), b"duplicate pipe");
                debug!(hub = %remote_id.fmt_short(), "dropped duplicate federation pipe");
                return Ok(());
            }
            let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
            let pipe = Arc::new(PipeHandle::new(
                remote_id,
                sanitize_label(&network_name),
                sanitize_hostname(&hostname),
                hub_ip,
                remote_subnet,
                conn.clone(),
                self.drain_idle_ms,
                self.drain_max_ms,
                self.cancel.child_token(),
                ctrl_tx,
            ));
            match self.federation.insert(pipe.clone(), self.registry.subnet()) {
                Ok(displaced) => (pipe, ctrl_rx, displaced),
                Err(e) => {
                    conn.close(VarInt::from_u32(1), b"subnet overlap");
                    return Err(e);
                }
            }
        };
        if let Some(old) = displaced {
            old.mark_closed();
            if old.conn.close_reason().is_none() {
                old.conn.close(VarInt::from_u32(7), b"pipe replaced");
            }
        }
        self.sync_os_remote_routes(&self.federation.subnets());
        info!(
            hub = %remote_id.fmt_short(),
            network = %pipe.network_name,
            host = %pipe.hostname,
            subnet = %remote_subnet,
            side = ?conn.side(),
            "federation pipe merged"
        );
        self.tasks.spawn(datapath::run_pipe_rx(
            pipe.clone(),
            self.rx_policy(false),
            self.tun_tx.clone(),
        ));
        self.tasks
            .spawn(self.clone().run_pipe_control(pipe, send, recv, ctrl_rx));
        Ok(())
    }

    /// Control stream of one federation pipe: liveness, graceful drain or
    /// forced cut on unmerge, and teardown (routes withdrawn, spokes updated).
    async fn run_pipe_control(
        self: Arc<Self>,
        pipe: Arc<PipeHandle>,
        mut send: SendStream,
        mut recv: RecvStream,
        mut ctrl_rx: mpsc::UnboundedReceiver<FedMsg>,
    ) {
        // Framed reads are not cancel-safe: read in a dedicated task.
        let (msg_tx, mut msg_rx) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            loop {
                let m = read_fed_msg(&mut recv).await;
                let done = m.is_err();
                if msg_tx.send(m).await.is_err() || done {
                    break;
                }
            }
        });
        let hub = pipe.remote_hub_id.fmt_short();
        let start = tokio::time::Instant::now();
        let mut ping = tokio::time::interval_at(start + PING_INTERVAL, PING_INTERVAL);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut drain_tick = tokio::time::interval_at(start + FED_DRAIN_TICK, FED_DRAIN_TICK);
        drain_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_pong = Instant::now();
        let mut ping_nonce: u64 = rand::random();
        // Set once a final message was written: the remote gets a moment to read it.
        let mut farewell = false;
        let reason: String = loop {
            tokio::select! {
                _ = pipe.cancel.cancelled() => break "pipe closed".into(),
                e = pipe.conn.closed() => break e.to_string(),
                Some(out) = ctrl_rx.recv() => {
                    let last = matches!(out, FedMsg::Unmerge { force: true } | FedMsg::Close { .. });
                    if let Err(e) = send_fed(&mut send, &out, &pipe.cancel).await {
                        break e;
                    }
                    if last {
                        farewell = true;
                        break "closed locally".into();
                    }
                }
                m = msg_rx.recv() => match m {
                    Some(Ok(FedMsg::Ping { nonce })) => {
                        if let Err(e) = send_fed(&mut send, &FedMsg::Pong { nonce }, &pipe.cancel).await {
                            break e;
                        }
                    }
                    Some(Ok(FedMsg::Pong { .. })) => last_pong = Instant::now(),
                    Some(Ok(FedMsg::Unmerge { force: true })) => {
                        // An unmerge ends consent on both sides: re-merging
                        // takes a fresh decision from each operator.
                        lock(&self.fed_ctrl).approved.remove(&pipe.remote_hub_id);
                        pipe.mark_closed();
                        break "force unmerged by the remote hub".into();
                    }
                    Some(Ok(FedMsg::Unmerge { force: false })) => {
                        lock(&self.fed_ctrl).approved.remove(&pipe.remote_hub_id);
                        if pipe.start_draining() {
                            info!(%hub, "remote hub is unmerging: draining pipe");
                        }
                        if pipe.conntrack.prune(pipe.drain_idle_ms) == 0 {
                            let close = FedMsg::Close { reason: "drain complete".into() };
                            let _ = tokio::time::timeout(FED_FAREWELL_TIMEOUT, write_fed_msg(&mut send, &close)).await;
                            farewell = true;
                            break "drain complete".into();
                        }
                    }
                    Some(Ok(FedMsg::Close { reason })) => {
                        pipe.mark_closed();
                        break format!("closed by the remote hub: {}", sanitize_label(&reason));
                    }
                    Some(Ok(_)) => debug!(%hub, "ignoring unexpected federation message"),
                    Some(Err(e)) => break e.to_string(),
                    None => break "federation control stream ended".into(),
                },
                _ = ping.tick() => {
                    if last_pong.elapsed() > PING_TIMEOUT {
                        pipe.conn.close(VarInt::from_u32(5), b"ping timeout");
                        break "ping timeout".into();
                    }
                    ping_nonce = ping_nonce.wrapping_add(1);
                    if let Err(e) = send_fed(&mut send, &FedMsg::Ping { nonce: ping_nonce }, &pipe.cancel).await {
                        break e;
                    }
                }
                _ = drain_tick.tick() => {
                    if pipe.is_draining() {
                        let remaining = pipe.conntrack.prune(pipe.drain_idle_ms);
                        let exceeded = pipe
                            .drain_elapsed_ms()
                            .is_some_and(|e| e >= pipe.drain_max_ms);
                        if remaining == 0 || exceeded {
                            let reason = if exceeded { "drain timeout" } else { "drain complete" };
                            let close = FedMsg::Close { reason: reason.into() };
                            let _ = tokio::time::timeout(FED_FAREWELL_TIMEOUT, write_fed_msg(&mut send, &close)).await;
                            farewell = true;
                            break reason.into();
                        }
                    }
                }
            }
        };
        reader.abort();
        pipe.mark_closed();
        if farewell {
            let _ = send.finish();
            let _ = tokio::time::timeout(FED_FAREWELL_TIMEOUT, pipe.conn.closed()).await;
        }
        if pipe.conn.close_reason().is_none() {
            pipe.conn.close(VarInt::from_u32(7), b"pipe closed");
        }
        // Removal bumps the subnet watch: every spoke gets a fresh RouteUpdate.
        if self.federation.remove_if_same(&pipe) {
            self.sync_os_remote_routes(&self.federation.subnets());
        }
        info!(
            %hub,
            network = %pipe.network_name,
            subnet = %pipe.remote_subnet,
            %reason,
            "federation pipe closed"
        );
    }

    /// Cuts a pipe at once (no drain) and withdraws its routes.
    fn force_close_pipe(&self, pipe: &Arc<PipeHandle>, reason: &'static [u8]) {
        // Best effort: the connection close below also carries `reason`.
        let _ = pipe.ctrl_tx.send(FedMsg::Unmerge { force: true });
        pipe.mark_closed();
        if pipe.conn.close_reason().is_none() {
            pipe.conn.close(VarInt::from_u32(7), reason);
        }
        if self.federation.remove_if_same(pipe) {
            self.sync_os_remote_routes(&self.federation.subnets());
        }
    }
}

/// Writes one control frame, bounded in time and abandoned on cancellation,
/// so a peer that stops reading cannot wedge the control loop.
async fn send_ctrl(
    send: &mut SendStream,
    msg: &ControlMsg,
    conn_cancel: &CancellationToken,
) -> Result<(), String> {
    tokio::select! {
        _ = conn_cancel.cancelled() => Err("shutdown".into()),
        r = tokio::time::timeout(CONTROL_WRITE_TIMEOUT, write_control_msg(send, msg)) => match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("control write timed out".into()),
        },
    }
}

/// Writes one federation control frame, bounded in time and abandoned when the
/// pipe closes.
async fn send_fed(
    send: &mut SendStream,
    msg: &FedMsg,
    cancel: &CancellationToken,
) -> Result<(), String> {
    tokio::select! {
        _ = cancel.cancelled() => Err("pipe closed".into()),
        r = tokio::time::timeout(CONTROL_WRITE_TIMEOUT, write_fed_msg(send, msg)) => match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("federation write timed out".into()),
        },
    }
}

/// Tells a merge requester why it was rejected, then closes the connection.
async fn reject_merge(conn: &Connection, send: &mut SendStream, reason: &str) {
    let msg = FedMsg::MergeRejected {
        reason: reason.into(),
    };
    if let Ok(Ok(())) = tokio::time::timeout(FED_FAREWELL_TIMEOUT, write_fed_msg(send, &msg)).await
    {
        let _ = send.finish();
        // The requester closes on receipt; bounded so the reason is delivered.
        let _ = tokio::time::timeout(FED_FAREWELL_TIMEOUT, conn.closed()).await;
    }
    conn.close(VarInt::from_u32(5), b"merge rejected");
}

/// Upper bound of a record's postcard encoding (varints counted at max width).
fn record_size_bound(r: &crate::protocol::PeerRecord) -> usize {
    const VARINT: usize = 10;
    const SOCKET_ADDR: usize = 1 + 16 + 3;
    32 + 4
        + VARINT
        + r.hostname.len()
        + VARINT
        + r.relay_urls.iter().map(|u| VARINT + u.len()).sum::<usize>()
        + VARINT
        + r.direct_addrs.len() * SOCKET_ADDR
        + 2 * VARINT
}

fn handle_hostname(registry: &PeerRegistry, id: &EndpointId) -> String {
    registry
        .peer_info(id)
        .map(|i| i.hostname)
        .unwrap_or_default()
}

async fn save_peers(store: &PeerStateStore, registry: &PeerRegistry) {
    let peers = registry.persisted_peers();
    let store = store.clone();
    let res = tokio::task::spawn_blocking(move || store.save(&peers)).await;
    match res {
        Ok(Ok(())) => {}
        Ok(Err(e)) => warn!("saving peer state: {e}"),
        Err(e) => warn!("saving peer state: {e}"),
    }
}

struct ConfigWatchState {
    path: PathBuf,
    running_network_name: String,
    running_endpoint_id: String,
    running_network_secret: [u8; 32],
    running_local_ip: Ipv4Addr,
    running_subnet: Ipv4Net,
    last_stamp: Option<(Option<SystemTime>, u64)>,
    cached_mismatch: Option<ConfigMismatch>,
}

fn check_config_watch(watch: &Mutex<ConfigWatchState>) -> Option<ConfigMismatch> {
    let mut state = lock(watch);
    let stamp = match std::fs::metadata(&state.path) {
        Ok(m) => Some((m.modified().ok(), m.len())),
        Err(e) => {
            state.last_stamp = None;
            let mismatch = ConfigMismatch {
                config_path: state.path.clone(),
                reason: format!("config unreadable: {e}"),
            };
            if state.cached_mismatch.as_ref() != Some(&mismatch) {
                warn!(
                    path = %state.path.display(),
                    reason = %mismatch.reason,
                    "on-disk config differs from running daemon; restart required"
                );
                state.cached_mismatch = Some(mismatch.clone());
            }
            return Some(mismatch);
        }
    };
    if stamp == state.last_stamp {
        return state.cached_mismatch.clone();
    }
    state.last_stamp = stamp;

    let mismatch = match Config::load(&state.path) {
        Ok(cfg) => {
            let mut diffs = Vec::new();
            match cfg.secret_key() {
                Ok(sk) if sk.public().to_string() != state.running_endpoint_id => {
                    diffs.push("endpoint_id");
                }
                Err(_) => diffs.push("endpoint_id"),
                _ => {}
            }
            match cfg.network_secret() {
                Ok(sec) if sec != state.running_network_secret => diffs.push("network_secret"),
                Err(_) => diffs.push("network_secret"),
                _ => {}
            }
            if cfg.interface.ip != state.running_local_ip {
                diffs.push("local_ip");
            }
            if cfg.network.subnet != state.running_subnet {
                diffs.push("subnet");
            }
            if cfg.network.name != state.running_network_name {
                diffs.push("network_name");
            }
            if diffs.is_empty() {
                None
            } else {
                Some(ConfigMismatch {
                    config_path: state.path.clone(),
                    reason: format!("{} changed on disk", diffs.join(", ")),
                })
            }
        }
        Err(e) => Some(ConfigMismatch {
            config_path: state.path.clone(),
            reason: format!("config unreadable: {e}"),
        }),
    };
    if mismatch.is_some() && state.cached_mismatch != mismatch {
        if let Some(m) = &mismatch {
            warn!(
                path = %m.config_path.display(),
                reason = %m.reason,
                "on-disk config differs from running daemon; restart required"
            );
        }
    }
    state.cached_mismatch = mismatch.clone();
    mismatch
}

/// Handle to a running mesh node.
pub struct MeshHandle {
    ctx: Arc<MeshCtx>,
    tun: Option<TunInfo>,
    store: Option<PeerStateStore>,
    _mdns: Option<MdnsAddressLookup>,
    config_watch: Option<Arc<Mutex<ConfigWatchState>>>,
}

impl MeshHandle {
    pub fn endpoint(&self) -> &Endpoint {
        &self.ctx.endpoint
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.ctx.local_id()
    }

    pub fn local_ip(&self) -> Ipv4Addr {
        self.ctx.registry.local_ip()
    }

    pub fn registry(&self) -> &Arc<PeerRegistry> {
        &self.ctx.registry
    }

    pub fn alpn(&self) -> &[u8] {
        &self.ctx.alpn
    }

    /// Our dialable address (relays + direct IPs, falling back to bound sockets).
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.ctx.local_endpoint_addr()
    }
    /// Approves a peer (from the pending queue or by ID), persists the decision,
    /// unblocks any waiting handshake, and dials the peer if we have their address.
    pub fn approve_peer(&self, id: EndpointId) -> Result<(), VpnError> {
        if id == self.endpoint_id() {
            return Err(VpnError::Config("cannot approve local node".into()));
        }
        let (entry, state) = {
            let mut access = lock(&self.ctx.access);
            access.denied.remove(&id);
            access.approved.insert(id);
            let entry = access.pending.remove(&id);
            (entry, access.to_persisted())
        };
        self.ctx.persist_access(state);
        if let Some(entry) = entry {
            entry.notify.notify_waiters();
            self.ctx
                .learn_peer(id, entry.peer_info, UpdateSource::Gossip);
        }
        info!(peer = %id.fmt_short(), "peer approved");
        Ok(())
    }

    /// Denies/blocks a peer, persists the decision, closes any waiting or active
    /// connection, and removes them from the routing table.
    pub fn deny_peer(&self, id: EndpointId) -> Result<(), VpnError> {
        if id == self.endpoint_id() {
            return Err(VpnError::Config("cannot deny local node".into()));
        }
        let (entry, state) = {
            let mut access = lock(&self.ctx.access);
            access.approved.remove(&id);
            access.denied.insert(id);
            let entry = access.pending.remove(&id);
            (entry, access.to_persisted())
        };
        self.ctx.persist_access(state);
        if let Some(entry) = entry {
            entry.notify.notify_waiters();
        }
        if let Some(handle) = self.ctx.registry.remove_peer(&id, b"access denied") {
            handle.wake();
        }
        info!(peer = %id.fmt_short(), "peer denied");
        Ok(())
    }

    /// Removes a peer from both approved and denied lists (returning them to unknown).
    /// When approval mode is enabled and the peer is not a static peer, disconnects them.
    pub fn revoke_peer(&self, id: EndpointId) -> Result<(), VpnError> {
        let (should_disconnect, state) = {
            let mut access = lock(&self.ctx.access);
            access.approved.remove(&id);
            access.denied.remove(&id);
            if let Some(entry) = access.pending.remove(&id) {
                entry.notify.notify_waiters();
            }
            let disc = access.require_approval && !access.static_approved.contains(&id);
            (disc, access.to_persisted())
        };
        self.ctx.persist_access(state);
        if should_disconnect
            && let Some(handle) = self.ctx.registry.remove_peer(&id, b"access revoked")
        {
            handle.wake();
        }
        info!(peer = %id.fmt_short(), "peer access revoked");
        Ok(())
    }

    /// Toggles connection-approval mode live.
    /// Turning it ON preserves currently connected peers by approving them;
    /// turning it OFF immediately unblocks all waiting pending requests.
    pub fn set_require_approval(&self, require: bool) -> Result<(), VpnError> {
        let (to_unblock, state) = {
            let mut access = lock(&self.ctx.access);
            access.require_approval = require;
            let mut to_unblock = Vec::new();
            if require {
                for (id, _, handle) in self.ctx.registry.entries() {
                    if handle.is_connected() && !access.denied.contains(&id) {
                        access.approved.insert(id);
                    }
                }
            } else {
                for (id, entry) in access.pending.drain() {
                    to_unblock.push((id, entry));
                }
            }
            (to_unblock, access.to_persisted())
        };
        self.ctx.persist_access(state);
        for (id, entry) in to_unblock {
            entry.notify.notify_waiters();
            self.ctx
                .learn_peer(id, entry.peer_info, UpdateSource::Gossip);
        }
        info!(require_approval = require, "updated connection approval policy");
        Ok(())
    }

    /// Validates and atomically swaps the live inbound port firewall rules.
    pub fn set_firewall(&self, firewall: FirewallConfig) -> Result<(), VpnError> {
        let normalized = FirewallConfig {
            rules: firewall.rules.into_iter().map(|r| r.normalized()).collect(),
            ..firewall
        };
        normalized.validate()?;
        self.ctx.firewall.update(&normalized);
        info!(
            enabled = normalized.enabled,
            default = %normalized.default_policy,
            rules = normalized.rules.len(),
            "updated live firewall"
        );
        Ok(())
    }

    pub fn firewall(&self) -> &Arc<FirewallHandle> {
        &self.ctx.firewall
    }

    pub fn security_status(&self) -> SecurityStatus {
        let now = crate::unix_ms();
        let mut access = lock(&self.ctx.access);
        access.prune_stale_pending(now);
        let mut pending_peers: Vec<PendingPeerStatus> = access
            .pending
            .iter()
            .map(|(id, e)| PendingPeerStatus {
                endpoint_id: id.to_string(),
                hostname: e.hostname.clone(),
                ip: e.virtual_ip,
                remote_addr: e.remote_addr.clone(),
                requested_at_ms: e.requested_at_ms,
                last_seen_ms: e.last_seen_ms,
            })
            .collect();
        pending_peers.sort_by_key(|p| (p.requested_at_ms, p.endpoint_id.clone()));
        let mut approved_peers: Vec<String> = access
            .approved
            .union(&access.static_approved)
            .filter(|id| !access.denied.contains(*id))
            .map(ToString::to_string)
            .collect();
        approved_peers.sort();
        let mut denied_peers: Vec<String> = access.denied.iter().map(ToString::to_string).collect();
        denied_peers.sort();
        SecurityStatus {
            require_approval: access.require_approval,
            pending_peers,
            approved_peers,
            denied_peers,
            firewall: self.ctx.firewall.config(),
        }
    }

    /// Dials and authenticates `addr` immediately (in addition to supervisors).
    pub async fn connect_to(&self, addr: EndpointAddr) -> Result<(), VpnError> {
        self.ctx.dial(addr).await
    }

    fn require_hub(&self) -> Result<(), VpnError> {
        if self.ctx.role != TopologyRole::Hub {
            return Err(VpnError::Config(
                "hub federation requires topology role \"hub\"".into(),
            ));
        }
        Ok(())
    }

    fn require_remote_hub(&self, remote_hub_id: EndpointId) -> Result<(), VpnError> {
        self.require_hub()?;
        if remote_hub_id == self.endpoint_id() {
            return Err(VpnError::Config("a hub cannot merge with itself".into()));
        }
        Ok(())
    }

    /// `dpvnhub:` token another hub operator uses to request a merge with us.
    pub fn hub_token(&self) -> Result<String, VpnError> {
        self.require_hub()?;
        let subnet = self.ctx.registry.subnet();
        let (relay_urls, direct_addrs) = self.ctx.local_addrs();
        HubPeerToken {
            version: HUB_TOKEN_VERSION,
            endpoint_id: *self.endpoint_id().as_bytes(),
            network_name: self.ctx.network_name.clone(),
            hostname: self.ctx.hostname.clone(),
            hub_ip: self.local_ip().octets(),
            subnet_addr: subnet.network().octets(),
            subnet_prefix: subnet.prefix_len(),
            relay_urls,
            direct_addrs,
        }
        .encode()
    }

    /// Consents to merging with the hub behind `token`: completes its pending
    /// inbound request if there is one, otherwise dials it (the remote operator
    /// must consent too).
    pub fn merge_hub(&self, token: &str) -> Result<(), VpnError> {
        self.require_hub()?;
        let tok = HubPeerToken::decode(token)?;
        let remote_id = tok.endpoint_id()?;
        self.require_remote_hub(remote_id)?;
        let remote_subnet = tok.subnet()?;
        if let Err(reason) = self.ctx.check_no_overlap(remote_id, remote_subnet) {
            return Err(VpnError::Config(reason));
        }
        let addr = tok.endpoint_addr()?;
        let existing = self
            .ctx
            .federation
            .get(&remote_id)
            .filter(|p| !p.is_closed());
        if existing.as_ref().is_some_and(|p| p.is_draining()) {
            return Err(VpnError::Config(format!(
                "the pipe to hub {} is still draining; merge again once it has closed",
                remote_id.fmt_short()
            )));
        }
        let (pending, dial) = {
            let mut fed = lock(&self.ctx.fed_ctrl);
            fed.denied.remove(&remote_id);
            fed.approved.insert(remote_id);
            let pending = fed.pending.remove(&remote_id);
            let dial = if pending.is_some()
                || existing.is_some()
                || fed.dialing.contains_key(&remote_id)
            {
                None
            } else {
                fed.next_dial_id += 1;
                let dial_id = fed.next_dial_id;
                let cancel = self.ctx.cancel.child_token();
                fed.dialing.insert(remote_id, (dial_id, cancel.clone()));
                Some((dial_id, cancel))
            };
            (pending, dial)
        };
        if let Some(entry) = pending {
            entry.notify.notify_one();
            info!(hub = %remote_id.fmt_short(), "accepted the pending hub merge request");
        } else if let Some((dial_id, cancel)) = dial {
            self.ctx.memory.add_endpoint_info(EndpointInfo::from(addr));
            self.ctx
                .tasks
                .spawn(self.ctx.clone().dial_federation(tok, dial_id, cancel));
            info!(hub = %remote_id.fmt_short(), subnet = %remote_subnet, "requesting hub merge");
        }
        Ok(())
    }

    /// Consents to a hub's merge request (pending now or arriving later).
    pub fn accept_merge(&self, remote_hub_id: EndpointId) -> Result<(), VpnError> {
        self.require_remote_hub(remote_hub_id)?;
        let entry = {
            let mut fed = lock(&self.ctx.fed_ctrl);
            fed.denied.remove(&remote_hub_id);
            fed.approved.insert(remote_hub_id);
            fed.pending.remove(&remote_hub_id)
        };
        if let Some(entry) = entry {
            entry.notify.notify_one();
        }
        info!(hub = %remote_hub_id.fmt_short(), "hub merge approved");
        Ok(())
    }

    /// Refuses a hub: rejects its pending request, cancels our own dial and
    /// cuts an active pipe at once.
    pub fn deny_merge(&self, remote_hub_id: EndpointId) -> Result<(), VpnError> {
        self.require_remote_hub(remote_hub_id)?;
        let (entry, dial) = {
            let mut fed = lock(&self.ctx.fed_ctrl);
            fed.approved.remove(&remote_hub_id);
            fed.denied.insert(remote_hub_id);
            (
                fed.pending.remove(&remote_hub_id),
                fed.dialing.remove(&remote_hub_id),
            )
        };
        if let Some(entry) = entry {
            entry.notify.notify_one();
        }
        if let Some((_, cancel)) = dial {
            cancel.cancel();
        }
        if let Some(pipe) = self.ctx.federation.get(&remote_hub_id) {
            self.ctx.force_close_pipe(&pipe, b"merge denied");
        }
        info!(hub = %remote_hub_id.fmt_short(), "hub merge denied");
        Ok(())
    }

    /// Ends a merge. Graceful: new flows stop at once, established ones drain
    /// until idle (bounded by `drain_max_secs`). `force`: cut immediately.
    /// Consent is withdrawn either way, so the hubs never re-merge silently.
    pub fn unmerge_hub(&self, remote_hub_id: EndpointId, force: bool) -> Result<(), VpnError> {
        self.require_hub()?;
        let pipe = self
            .ctx
            .federation
            .get(&remote_hub_id)
            .filter(|p| !p.is_closed())
            .ok_or_else(|| {
                VpnError::Config(format!(
                    "not merged with hub {}",
                    remote_hub_id.fmt_short()
                ))
            })?;
        let dial = {
            let mut fed = lock(&self.ctx.fed_ctrl);
            fed.approved.remove(&remote_hub_id);
            fed.dialing.remove(&remote_hub_id)
        };
        if let Some((_, cancel)) = dial {
            cancel.cancel();
        }
        if force {
            self.ctx.force_close_pipe(&pipe, b"force unmerge");
            info!(hub = %remote_hub_id.fmt_short(), "hub pipe cut (forced unmerge)");
        } else if pipe.start_draining() {
            // The pipe's drain tick closes it once its flows are gone.
            let _ = pipe.ctrl_tx.send(FedMsg::Unmerge { force: false });
            info!(hub = %remote_hub_id.fmt_short(), "hub unmerge started: draining pipe");
        }
        Ok(())
    }

    pub fn federation_status(&self) -> FederationStatus {
        let pipes = self
            .ctx
            .federation
            .list()
            .iter()
            .filter(|p| !p.is_closed())
            .map(|p| p.status())
            .collect();
        let mut pending_merges: Vec<PendingMergeStatus> = lock(&self.ctx.fed_ctrl)
            .pending
            .iter()
            .map(|(id, e)| PendingMergeStatus {
                endpoint_id: id.to_string(),
                network_name: e.network_name.clone(),
                hostname: e.hostname.clone(),
                hub_ip: e.hub_ip,
                remote_subnet: e.remote_subnet,
                remote_addr: e.remote_addr.clone(),
                requested_at_ms: e.requested_at_ms,
            })
            .collect();
        pending_merges.sort_by_key(|p| (p.requested_at_ms, p.endpoint_id.clone()));
        FederationStatus {
            pipes,
            pending_merges,
        }
    }

    fn topology_status(&self, entries: &[(EndpointId, PeerInfo, Arc<PeerHandle>)]) -> TopologyStatus {
        let ctx = &self.ctx;
        let mut hubs: Vec<String> = ctx.hub_ids.iter().map(ToString::to_string).collect();
        hubs.sort();
        let mut exchange_links = Vec::new();
        if ctx.role == TopologyRole::Mesh && entries.len() > 1 {
            let indices: HashMap<_, _> = entries.iter().enumerate()
                .map(|(i, (id, _, _))| (*id.as_bytes(), i))
                .collect();
            // Bound the IPC payload even if every peer advertises every other peer.
            'reports: for (i, (_, _, handle)) in entries.iter().enumerate() {
                let active = handle.active_conn();
                let Some(conn) = active.as_ref().filter(|a| a.conn.close_reason().is_none()) else {
                    continue;
                };
                for id in lock(&conn.advertised).iter() {
                    if let Some(&j) = indices.get(id) {
                        exchange_links.push([i.min(j), i.max(j)]);
                        if exchange_links.len() == MAX_PEX_PEERS * 2 {
                            break 'reports;
                        }
                    }
                }
            }
            exchange_links.sort_unstable();
            exchange_links.dedup();
        }
        TopologyStatus {
            exchange_links,
            role: ctx.role,
            lazy_connect: ctx.lazy_connect,
            idle_disconnect_secs: ctx.idle_disconnect_secs,
            forward_between_spokes: ctx.forward_between_spokes,
            hubs,
            remote_subnets: match ctx.role {
                TopologyRole::Hub => ctx.federation.subnets(),
                TopologyRole::Spoke => ctx.registry.advertised_remote_subnets(),
                TopologyRole::Mesh => Vec::new(),
            },
        }
    }

    pub fn status(&self) -> DaemonStatus {
        let ep = &self.ctx.endpoint;
        let mut relay_watch = ep.home_relay_status();
        let home_relays = relay_watch
            .get()
            .into_iter()
            .map(|r| RelayStatusInfo {
                url: r.url().to_string(),
                connected: r.is_connected(),
            })
            .collect();
        let (_, direct_addrs) = self.ctx.local_addrs();
        let entries = self.ctx.registry.entries();
        let topology = self.topology_status(&entries);
        let peers = entries
            .into_iter()
            .map(|(id, info, handle)| {
                let active = handle
                    .active
                    .load_full()
                    .filter(|a| a.conn.close_reason().is_none());
                let (path, rtt_ms) = active
                    .as_ref()
                    .and_then(|a| {
                        let paths = a.conn.paths();
                        let p = paths.iter().find(|p| p.is_selected())?;
                        let desc = match p.remote_addr() {
                            TransportAddr::Ip(addr) => format!("direct {addr}"),
                            TransportAddr::Relay(url) => format!("relay {url}"),
                            other => format!("other {other}"),
                        };
                        Some((Some(desc), Some(p.rtt().as_secs_f64() * 1000.0)))
                    })
                    .unwrap_or((None, None));
                PeerStatus {
                    endpoint_id: id.to_string(),
                    hostname: info.hostname,
                    ip: info.virtual_ip,
                    state: if active.is_some() {
                        "connected"
                    } else {
                        "disconnected"
                    }
                    .into(),
                    path,
                    rtt_ms,
                    connected_secs: active.as_ref().map(|a| a.connected_at.elapsed().as_secs()),
                    last_seen_ms: info.last_seen_ms,
                    counters: handle.counters.snapshot(),
                }
            })
            .collect();
        DaemonStatus {
            network_name: self.ctx.network_name.clone(),
            endpoint_id: self.endpoint_id().to_string(),
            hostname: self.ctx.hostname.clone(),
            local_ip: self.local_ip(),
            subnet: self.ctx.registry.subnet(),
            tun: self.tun.clone(),
            home_relays,
            bound_sockets: ep.bound_sockets(),
            direct_addrs,
            peers,
            security: self.security_status(),
            topology,
            federation: self.federation_status(),
            config_mismatch: self.config_watch.as_deref().and_then(check_config_watch),
        }
    }

    /// Invite with our live addresses plus currently connected peers as
    /// bootstraps. A hub invite names the hub alone, so joiners become its
    /// spokes and never learn about each other.
    pub fn invite_payload(&self) -> InvitePayload {
        let subnet = self.ctx.registry.subnet();
        let (relay_urls, direct_addrs) = self.ctx.local_addrs();
        let hub_mode = self.ctx.role == TopologyRole::Hub;
        let mut bootstrap_peers = vec![BootstrapPeer {
            endpoint_id: *self.endpoint_id().as_bytes(),
            virtual_ip: self.local_ip().octets(),
            hostname: self.ctx.hostname.clone(),
            relay_urls,
            direct_addrs,
        }];
        if !hub_mode {
            bootstrap_peers.extend(
                self.ctx
                    .registry
                    .entries()
                    .into_iter()
                    .filter(|(_, _, h)| h.is_connected())
                    .filter_map(|(id, info, _)| {
                        Some(BootstrapPeer {
                            endpoint_id: *id.as_bytes(),
                            virtual_ip: info.virtual_ip?.octets(),
                            hostname: info.hostname,
                            relay_urls: info.relay_urls,
                            direct_addrs: info.direct_addrs,
                        })
                    })
                    .take(MAX_INVITE_BOOTSTRAPS - 1),
            );
        }
        InvitePayload {
            version: if hub_mode {
                INVITE_VERSION_HUB
            } else {
                INVITE_VERSION
            },
            network_name: self.ctx.network_name.clone(),
            network_secret: self.ctx.network_secret,
            subnet_addr: subnet.network().octets(),
            subnet_prefix: subnet.prefix_len(),
            bootstrap_peers,
            custom_relays: self.ctx.custom_relays.clone(),
            hub_mode,
        }
    }

    pub fn build_invite(&self) -> Result<String, VpnError> {
        self.invite_payload().encode()
    }

    /// Stops all tasks, persists peer state and closes the endpoint.
    pub async fn shutdown(&self) {
        self.ctx.cancel.cancel();
        self.ctx.tasks.close();
        if tokio::time::timeout(Duration::from_secs(5), self.ctx.tasks.wait())
            .await
            .is_err()
        {
            warn!("some tasks did not stop within 5s");
        }
        // Withdraw remote-subnet OS routes left by pipes or hub route updates.
        self.ctx.sync_os_remote_routes(&[]);
        if let Some(store) = &self.store {
            save_peers(store, &self.ctx.registry).await;
        }
        self.ctx.endpoint.close().await;
    }
}

/// Builds an invite from on-disk state (daemon not running). A hub invite
/// names the hub alone.
pub fn offline_invite(
    config: &Config,
    persisted: &[crate::config::PersistedPeer],
) -> Result<InvitePayload, VpnError> {
    let sk = config.secret_key()?;
    let subnet = config.network.subnet;
    let hub_mode = config.topology.role == TopologyRole::Hub;
    let mut bootstrap_peers = vec![BootstrapPeer {
        endpoint_id: *sk.public().as_bytes(),
        virtual_ip: config.interface.ip.octets(),
        hostname: config.network.hostname.clone(),
        relay_urls: Vec::new(),
        direct_addrs: Vec::new(),
    }];
    if !hub_mode {
        let mut seen: HashSet<String> = HashSet::new();
        for p in persisted {
            if bootstrap_peers.len() >= MAX_INVITE_BOOTSTRAPS || !seen.insert(p.endpoint_id.clone())
            {
                continue;
            }
            let id = parse_endpoint_id(&p.endpoint_id)?;
            bootstrap_peers.push(BootstrapPeer {
                endpoint_id: *id.as_bytes(),
                virtual_ip: p.virtual_ip.octets(),
                hostname: p.hostname.clone(),
                relay_urls: p.relay_urls.clone(),
                direct_addrs: p.direct_addrs.clone(),
            });
        }
        for p in &config.peers {
            if bootstrap_peers.len() >= MAX_INVITE_BOOTSTRAPS || !seen.insert(p.endpoint_id.clone())
            {
                continue;
            }
            let Some(ip) = p.ip else { continue };
            let id = parse_endpoint_id(&p.endpoint_id)?;
            bootstrap_peers.push(BootstrapPeer {
                endpoint_id: *id.as_bytes(),
                virtual_ip: ip.octets(),
                hostname: p.hostname.clone().unwrap_or_default(),
                relay_urls: p.relay_urls.clone(),
                direct_addrs: p.direct_addrs.clone(),
            });
        }
    }
    Ok(InvitePayload {
        version: if hub_mode {
            INVITE_VERSION_HUB
        } else {
            INVITE_VERSION
        },
        network_name: config.network.name.clone(),
        network_secret: config.network_secret()?,
        subnet_addr: subnet.network().octets(),
        subnet_prefix: subnet.prefix_len(),
        bootstrap_peers,
        custom_relays: config.discovery.relays.clone(),
        hub_mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{MAX_CONTROL_FRAME_LEN, PeerRecord};

    fn max_record(i: u8) -> PeerRecord {
        PeerRecord {
            endpoint_id: [i; 32],
            virtual_ip: [10, 100, 0, i],
            hostname: "h".repeat(crate::protocol::MAX_HOSTNAME_LEN),
            relay_urls: vec![
                format!("https://{}.example.com./", "r".repeat(200));
                MAX_ADVERTISED_RELAYS
            ],
            direct_addrs: vec!["[2001:db8::1]:65535".parse().unwrap(); MAX_ADVERTISED_ADDRS],
            last_seen_ms: u64::MAX,
            seq: u64::MAX,
        }
    }

    #[test]
    fn record_size_bound_covers_encoding() {
        for rec in [
            max_record(1),
            PeerRecord {
                relay_urls: vec![],
                direct_addrs: vec![],
                hostname: String::new(),
                ..max_record(2)
            },
        ] {
            let actual = postcard::to_allocvec(&rec).unwrap().len();
            assert!(
                record_size_bound(&rec) >= actual,
                "{} < {actual}",
                record_size_bound(&rec)
            );
        }
    }

    #[test]
    fn budgeted_pex_fits_one_frame() {
        // Same packing loop as `pex_message`, with worst-case records.
        let mut budget = PEX_BYTE_BUDGET;
        let mut peers = Vec::new();
        for i in 0..=255u8 {
            let rec = max_record(i);
            let size = record_size_bound(&rec);
            if size > budget {
                break;
            }
            budget -= size;
            peers.push(rec);
        }
        assert!(peers.len() > 10);
        let frame = postcard::to_allocvec(&ControlMsg::PeerExchange { peers }).unwrap();
        assert!(frame.len() <= MAX_CONTROL_FRAME_LEN);
    }

    #[test]
    fn overlay_addresses_are_never_advertised() {
        let subnet: Ipv4Net = "10.100.0.0/16".parse().unwrap();
        let addrs = vec![
            "10.100.3.4:1000".parse().unwrap(),
            "[::ffff:10.100.3.4]:1000".parse().unwrap(),
            "100.127.255.254:1000".parse().unwrap(),
            "100.64.0.1:1234".parse().unwrap(),
            "[::ffff:100.64.0.2]:1000".parse().unwrap(),
            "[fd7a:115c:a1e0::1]:1000".parse().unwrap(),
            "192.168.1.2:1000".parse().unwrap(),
            "172.18.0.2:41641".parse().unwrap(),
            "0.0.0.0:1000".parse().unwrap(),
        ];
        assert_eq!(
            sanitize_addrs(addrs, subnet),
            vec![
                "192.168.1.2:1000".parse::<SocketAddr>().unwrap(),
                "172.18.0.2:41641".parse::<SocketAddr>().unwrap(),
            ]
        );
    }

    #[test]
    fn config_watch_detects_overwritten_identity() {
        let dir = std::env::temp_dir().join(format!("p2p-vpn-watch-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");

        let sk1 = iroh::SecretKey::from_bytes(&[1u8; 32]);
        let subnet: Ipv4Net = "10.100.0.0/16".parse().unwrap();
        let cfg1 = Config::new_network(
            "lab",
            subnet,
            &sk1,
            [2u8; 32],
            crate::config::NewConfigOpts {
                ip: Some(Ipv4Addr::new(10, 100, 0, 1)),
                ..Default::default()
            },
        )
        .unwrap();
        cfg1.save(&path).unwrap();

        let watch = Mutex::new(ConfigWatchState {
            path: path.clone(),
            running_network_name: cfg1.network.name.clone(),
            running_endpoint_id: sk1.public().to_string(),
            running_network_secret: cfg1.network_secret().unwrap(),
            running_local_ip: cfg1.interface.ip,
            running_subnet: cfg1.network.subnet,
            last_stamp: None,
            cached_mismatch: None,
        });
        assert!(check_config_watch(&watch).is_none());

        let sk2 = iroh::SecretKey::from_bytes(&[3u8; 32]);
        let cfg2 = Config::new_network(
            "lab",
            subnet,
            &sk2,
            [4u8; 32],
            crate::config::NewConfigOpts {
                ip: Some(Ipv4Addr::new(10, 100, 0, 2)),
                ..Default::default()
            },
        )
        .unwrap();
        cfg2.save(&path).unwrap();
        // Force a re-check even if the filesystem timestamp has coarse 1s granularity.
        lock(&watch).last_stamp = None;

        let mismatch = check_config_watch(&watch).expect("expected config mismatch");
        assert!(mismatch.reason.contains("endpoint_id"));
        assert!(mismatch.reason.contains("network_secret"));
        assert!(mismatch.reason.contains("local_ip"));

        cfg1.save(&path).unwrap();
        lock(&watch).last_stamp = None;
        assert!(check_config_watch(&watch).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
