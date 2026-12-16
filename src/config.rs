//! Configuration, deterministic addressing and peer-state persistence.

use std::{
    fmt,
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    str::FromStr,
};

use ipnet::Ipv4Net;
use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::{
    VpnError,
    firewall::FirewallConfig,
    invite::{BootstrapPeer, InvitePayload},
};

pub const DEFAULT_SUBNET: &str = "10.100.0.0/16";
pub const DEFAULT_MTU: u16 = 1280;
pub const DEFAULT_TUN_NAME: &str = "p2pvpn0";
pub const ALPN_PREFIX: &[u8] = b"p2p-vpn/1/";
pub const LANE_ALPN_PREFIX: &[u8] = b"p2p-vpn/1-lane/";

/// Smallest/largest accepted subnet prefix (need at least 2 usable host addresses).
pub const MIN_PREFIX: u8 = 8;
pub const MAX_PREFIX: u8 = 30;
pub const MIN_MTU: u16 = 576;
pub const MAX_MTU: u16 = 9000;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub network: NetworkConfig,
    pub interface: InterfaceConfig,
    #[serde(default)]
    pub discovery: DiscoveryConfig,
    #[serde(default)]
    pub security: SecurityConfig,
    #[serde(default)]
    pub peers: Vec<StaticPeerConfig>,
    #[serde(default)]
    pub topology: TopologyConfig,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkConfig {
    pub name: String,
    pub secret_key_hex: String,
    pub network_secret_hex: String,
    pub subnet: Ipv4Net,
    pub hostname: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InterfaceConfig {
    pub name: String,
    pub ip: Ipv4Addr,
    pub mtu: u16,
    /// Linux only: enable virtio-net-hdr GSO/GRO offload on the TUN device.
    #[serde(default = "default_true")]
    pub offload: bool,
    /// Forward LAN broadcast/multicast discovery (e.g. Minecraft LAN `224.0.2.60:4445`).
    #[serde(default = "default_true")]
    pub lan_discovery: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DiscoveryConfig {
    #[serde(default = "default_true")]
    pub mdns: bool,
    #[serde(default = "default_true")]
    pub pkarr_dns: bool,
    #[serde(default)]
    pub disable_relays: bool,
    /// Custom relay URLs; empty means the default n0 relays.
    #[serde(default)]
    pub relays: Vec<String>,
    #[serde(default)]
    pub bind_port: Option<u16>,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            mdns: true,
            pkarr_dns: true,
            disable_relays: false,
            relays: Vec::new(),
            bind_port: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityConfig {
    /// When `true`, unknown peers authenticating with the network secret wait
    /// for explicit local user approval before their session is established.
    #[serde(default)]
    pub require_approval: bool,
    /// Endpoint IDs pre-approved in `config.toml` (in addition to `peers` and runtime approvals).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_peers: Vec<String>,
    /// Endpoint IDs explicitly blocked from connecting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_peers: Vec<String>,
    /// Inbound L3/L4 port firewall.
    #[serde(default)]
    pub firewall: FirewallConfig,
}

/// Role of this node in the network topology.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TopologyRole {
    /// Full P2P mesh: every node connects to every other node.
    #[default]
    Mesh,
    /// Server: spokes connect only to it; may federate with other hubs.
    Hub,
    /// Client: connects only to its hub(s); never learns other spokes' real IPs.
    Spoke,
}

impl TopologyRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mesh => "mesh",
            Self::Hub => "hub",
            Self::Spoke => "spoke",
        }
    }
}

impl fmt::Display for TopologyRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TopologyRole {
    type Err = VpnError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mesh" => Ok(Self::Mesh),
            "hub" => Ok(Self::Hub),
            "spoke" => Ok(Self::Spoke),
            other => Err(VpnError::Config(format!(
                "invalid topology role {other:?} (expected mesh, hub or spoke)"
            ))),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TopologyConfig {
    #[serde(default)]
    pub role: TopologyRole,
    /// Dial peers only on outbound traffic instead of eagerly on startup.
    #[serde(default)]
    pub lazy_connect: bool,
    /// Seconds of inactivity before a lazy connection is closed (0 = never).
    #[serde(default = "default_idle_disconnect_secs")]
    pub idle_disconnect_secs: u64,
    /// Hub only: route L3 traffic between spokes without revealing real IPs.
    #[serde(default)]
    pub forward_between_spokes: bool,
    /// Spoke only: endpoint IDs of the hub(s) this node connects to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hubs: Vec<String>,
    /// Hub federation: idle seconds before an unmerging flow closes.
    #[serde(default = "default_drain_idle_secs")]
    pub drain_idle_secs: u64,
    /// Hub federation: max seconds to keep an unmerging pipe draining.
    #[serde(default = "default_drain_max_secs")]
    pub drain_max_secs: u64,
}

pub const DEFAULT_IDLE_DISCONNECT_SECS: u64 = 120;

fn default_idle_disconnect_secs() -> u64 {
    DEFAULT_IDLE_DISCONNECT_SECS
}

fn default_drain_idle_secs() -> u64 {
    crate::federation::DEFAULT_DRAIN_IDLE_SECS
}

fn default_drain_max_secs() -> u64 {
    crate::federation::DEFAULT_DRAIN_MAX_SECS
}

impl Default for TopologyConfig {
    fn default() -> Self {
        Self {
            role: TopologyRole::Mesh,
            lazy_connect: false,
            idle_disconnect_secs: default_idle_disconnect_secs(),
            forward_between_spokes: false,
            hubs: Vec::new(),
            drain_idle_secs: default_drain_idle_secs(),
            drain_max_secs: default_drain_max_secs(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct StaticPeerConfig {
    pub endpoint_id: String,
    #[serde(default)]
    pub ip: Option<Ipv4Addr>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub relay_urls: Vec<String>,
    #[serde(default)]
    pub direct_addrs: Vec<SocketAddr>,
}

fn default_true() -> bool {
    true
}

/// Network identifier derived from the network secret (safe to reveal).
pub fn derive_network_id(network_secret: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"p2p-vpn-network-id-v1");
    h.update(network_secret);
    *h.finalize().as_bytes()
}

/// Network-scoped QUIC ALPN: `p2p-vpn/1/<16 hex chars>`.
pub fn derive_alpn(network_secret: &[u8; 32]) -> Vec<u8> {
    let id = derive_network_id(network_secret);
    let mut alpn = ALPN_PREFIX.to_vec();
    alpn.extend_from_slice(hex::encode(&id[..8]).as_bytes());
    alpn
}

/// Network-scoped QUIC ALPN for parallel bulk data lanes.
pub fn derive_lane_alpn(network_secret: &[u8; 32]) -> Vec<u8> {
    let id = derive_network_id(network_secret);
    let mut alpn = LANE_ALPN_PREFIX.to_vec();
    alpn.extend_from_slice(hex::encode(&id[..8]).as_bytes());
    alpn
}

/// Network-scoped mDNS service name (14 lowercase alphanumeric chars).
pub fn derive_mdns_service_name(network_secret: &[u8; 32]) -> String {
    let id = derive_network_id(network_secret);
    format!("p2pvpn{}", hex::encode(&id[..4]))
}

fn check_prefix(subnet: Ipv4Net) -> Result<(), VpnError> {
    let p = subnet.prefix_len();
    if !(MIN_PREFIX..=MAX_PREFIX).contains(&p) {
        return Err(VpnError::Config(format!(
            "subnet prefix /{p} out of range /{MIN_PREFIX}..=/{MAX_PREFIX}"
        )));
    }
    Ok(())
}

/// Deterministically maps an endpoint to a host address of `subnet`, never
/// yielding the network or broadcast address.
pub fn derive_virtual_ip(
    network_id: &[u8; 32],
    endpoint_id: &EndpointId,
    subnet: Ipv4Net,
    nonce: u32,
) -> Result<Ipv4Addr, VpnError> {
    check_prefix(subnet)?;
    let mut h = blake3::Hasher::new();
    h.update(b"p2p-vpn-ip-v1");
    h.update(network_id);
    h.update(endpoint_id.as_bytes());
    h.update(&nonce.to_be_bytes());
    let digest = h.finalize();
    let b = digest.as_bytes();
    let raw = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64;
    let usable_hosts = (1u64 << (32 - subnet.prefix_len())) - 2;
    let offset = (raw % usable_hosts) as u32;
    Ok(Ipv4Addr::from(u32::from(subnet.network()) + 1 + offset))
}

/// `true` if `ip` is a host address of `subnet` (not network/broadcast).
pub fn is_assignable(ip: Ipv4Addr, subnet: Ipv4Net) -> bool {
    subnet.contains(&ip) && ip != subnet.network() && ip != subnet.broadcast()
}

pub fn parse_hex32(s: &str, what: &str) -> Result<[u8; 32], VpnError> {
    let v = hex::decode(s.trim()).map_err(|e| VpnError::Config(format!("{what}: {e}")))?;
    v.try_into()
        .map_err(|_| VpnError::Config(format!("{what}: expected 32 bytes")))
}

pub fn parse_endpoint_id(s: &str) -> Result<EndpointId, VpnError> {
    s.trim()
        .parse::<EndpointId>()
        .map_err(|e| VpnError::Config(format!("invalid endpoint id {s:?}: {e}")))
}

/// Restricts a hostname to a safe printable subset and bounded length.
pub fn sanitize_hostname(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(crate::protocol::MAX_HOSTNAME_LEN)
        .collect()
}

pub fn local_hostname() -> String {
    let h = sanitize_hostname(&gethostname::gethostname().to_string_lossy());
    if h.is_empty() { "node".to_string() } else { h }
}

/// Resolves the default config path (`P2P_VPN_CONFIG`, sudo-aware, OS-standard dir).
pub fn default_config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("P2P_VPN_CONFIG") {
        return PathBuf::from(p);
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("p2p-vpn").join("config.toml");
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(user) = std::env::var("SUDO_USER")
            && !user.is_empty()
            && user != "root"
        {
            let xdg = PathBuf::from(format!("/Users/{user}/.config/p2p-vpn/config.toml"));
            if xdg.exists() {
                return xdg;
            }
            return PathBuf::from(format!(
                "/Users/{user}/Library/Application Support/p2p-vpn/config.toml"
            ));
        }
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return dir.join("p2p-vpn").join("config.toml");
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            let xdg = home.join(".config").join("p2p-vpn").join("config.toml");
            if xdg.exists() {
                return xdg;
            }
            return home
                .join("Library")
                .join("Application Support")
                .join("p2p-vpn")
                .join("config.toml");
        }
        return PathBuf::from(".").join("p2p-vpn").join("config.toml");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(user) = std::env::var("SUDO_USER") {
            let root_cfg = Path::new("/root/.config/p2p-vpn/config.toml");
            if !user.is_empty() && user != "root" && !root_cfg.exists() {
                return PathBuf::from(format!("/home/{user}/.config/p2p-vpn/config.toml"));
            }
        }
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("p2p-vpn").join("config.toml")
    }
}

/// Default system-service control socket path per OS.
pub fn default_service_control_socket_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"\\.\pipe\p2p-vpn")
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/var/run/p2p-vpn.sock")
    }
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/run/p2p-vpn/control.sock")
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        PathBuf::from("/run/p2p-vpn.sock")
    }
}

/// Control socket path the daemon binds (`P2P_VPN_SOCK`, system run dir if writable, else `/tmp`).
pub fn default_control_socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("P2P_VPN_SOCK") {
        return PathBuf::from(p);
    }
    #[cfg(target_os = "windows")]
    {
        default_service_control_socket_path()
    }
    #[cfg(unix)]
    {
        let run_dir = if cfg!(target_os = "macos") {
            Path::new("/var/run")
        } else {
            Path::new("/run")
        };
        let probe = run_dir.join(format!(".p2p-vpn-probe-{}", std::process::id()));
        if std::fs::File::create(&probe).is_ok() {
            let _ = std::fs::remove_file(&probe);
            return run_dir.join("p2p-vpn.sock");
        }
        PathBuf::from("/tmp/p2p-vpn.sock")
    }
}

/// Control socket path clients connect to. Unlike the daemon, an unprivileged
/// client cannot write `/run` or `/var/run`, so it looks for an existing socket there first.
pub fn client_control_socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("P2P_VPN_SOCK") {
        return PathBuf::from(p);
    }
    #[cfg(unix)]
    {
        let svc = default_service_control_socket_path();
        if svc.exists() {
            return svc;
        }
        // Root-run `up`, NixOS units and containers bind directly in /run.
        #[cfg(target_os = "linux")]
        if Path::new("/run/p2p-vpn.sock").exists() {
            return PathBuf::from("/run/p2p-vpn.sock");
        }
        PathBuf::from("/tmp/p2p-vpn.sock")
    }
    #[cfg(not(unix))]
    {
        default_service_control_socket_path()
    }
}

/// Random `/20` inside `10.101.0.0 – 10.254.255.255`, so independently created
/// networks (and multi-mesh profiles) rarely overlap with each other or with
/// [`DEFAULT_SUBNET`].
pub fn random_subnet() -> Ipv4Net {
    let octet2 = rand::random_range(101u8..=254u8);
    let octet3 = rand::random_range(0u8..16u8) * 16;
    Ipv4Net::new(Ipv4Addr::new(10, octet2, octet3, 0), 20).expect("valid /20")
}

const MAX_PROFILE_NAME_LEN: usize = 32;

/// Validates a multi-mesh profile name (`[A-Za-z0-9_-]{1,32}`).
pub fn sanitize_profile_name(name: &str) -> Result<String, VpnError> {
    let clean = name.trim();
    if clean.is_empty()
        || clean.len() > MAX_PROFILE_NAME_LEN
        || clean == "."
        || clean == ".."
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(VpnError::Config(format!(
            "invalid profile name {name:?} (1..={MAX_PROFILE_NAME_LEN} chars of [A-Za-z0-9_-])"
        )));
    }
    Ok(clean.to_string())
}

/// Directory holding per-profile configs, next to the default config.
pub fn profiles_dir() -> PathBuf {
    default_config_path()
        .parent()
        .unwrap_or(Path::new("."))
        .join("profiles")
}

pub fn profile_config_path(profile: &str) -> Result<PathBuf, VpnError> {
    let clean = sanitize_profile_name(profile)?;
    Ok(profiles_dir().join(format!("{clean}.toml")))
}

/// Control socket a profile's daemon binds (system run dir if writable, else `/tmp`).
pub fn profile_control_socket_path(profile: &str) -> Result<PathBuf, VpnError> {
    let clean = sanitize_profile_name(profile)?;
    #[cfg(target_os = "windows")]
    {
        Ok(PathBuf::from(format!(r"\\.\pipe\p2p-vpn-{clean}")))
    }
    #[cfg(unix)]
    {
        let run_dir = if cfg!(target_os = "macos") {
            Path::new("/var/run")
        } else {
            Path::new("/run")
        };
        let probe = run_dir.join(format!(".p2p-vpn-probe-{}", std::process::id()));
        if std::fs::File::create(&probe).is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Ok(run_dir.join(format!("p2p-vpn-{clean}.sock")));
        }
        Ok(PathBuf::from(format!("/tmp/p2p-vpn-{clean}.sock")))
    }
}

/// Control socket clients use to reach a profile's daemon.
pub fn profile_client_socket_path(profile: &str) -> Result<PathBuf, VpnError> {
    let clean = sanitize_profile_name(profile)?;
    #[cfg(target_os = "windows")]
    {
        Ok(PathBuf::from(format!(r"\\.\pipe\p2p-vpn-{clean}")))
    }
    #[cfg(unix)]
    {
        let svc = if cfg!(target_os = "macos") {
            PathBuf::from(format!("/var/run/p2p-vpn-{clean}.sock"))
        } else {
            PathBuf::from(format!("/run/p2p-vpn-{clean}.sock"))
        };
        if svc.exists() {
            return Ok(svc);
        }
        Ok(PathBuf::from(format!("/tmp/p2p-vpn-{clean}.sock")))
    }
}

/// TUN interface name for a profile, always a valid Linux name (<= 15 chars).
/// Invalid profile names fall back to a hash-only name.
pub fn profile_tun_name(profile: &str) -> String {
    let clean = sanitize_profile_name(profile).unwrap_or_else(|_| {
        let h = blake3::hash(profile.as_bytes());
        hex::encode(&h.as_bytes()[..4])
    });
    if clean.len() <= 8 {
        return format!("p2pvpn-{clean}");
    }
    let h = blake3::hash(clean.as_bytes());
    let h = h.as_bytes();
    format!("pv-{}-{:02x}{:02x}", &clean[..7], h[0], h[1])
}

/// All profiles in [`profiles_dir`] as sorted `(name, path)` pairs.
pub fn list_profiles() -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(profiles_dir()) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?;
            sanitize_profile_name(stem).ok().map(|s| (s, p.clone()))
        })
        .collect();
    out.sort();
    out
}

/// Writes `data` to `path` atomically (unique temp file + rename), mode 0600
/// on Unix. The temp file is created exclusively (never follows a planted
/// symlink) and, when running as root (e.g. `sudo p2p-vpn up`), handed to the
/// owner of the target directory so the invoking user can still read it.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), VpnError> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{:016x}.tmp",
        std::process::id(),
        rand::random::<u64>()
    ));
    let tmp = PathBuf::from(tmp);
    let write = || -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            let dir_meta = std::fs::metadata(dir)?;
            let file_meta = f.metadata()?;
            if dir_meta.uid() != file_meta.uid()
                && let Err(e) =
                    std::os::unix::fs::fchown(&f, Some(dir_meta.uid()), Some(dir_meta.gid()))
            {
                tracing::debug!("cannot hand {} to directory owner: {e}", path.display());
            }
        }
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        VpnError::from(e)
    })
}

/// Options for creating a new configuration.
#[derive(Clone, Debug)]
pub struct NewConfigOpts {
    pub ip: Option<Ipv4Addr>,
    pub tun_name: String,
    pub mtu: u16,
    pub hostname: String,
}

impl Default for NewConfigOpts {
    fn default() -> Self {
        Self {
            ip: None,
            tun_name: DEFAULT_TUN_NAME.to_string(),
            mtu: DEFAULT_MTU,
            hostname: local_hostname(),
        }
    }
}

impl Config {
    /// Creates the configuration of the first node of a brand-new network.
    pub fn new_network(
        name: &str,
        subnet: Ipv4Net,
        secret_key: &SecretKey,
        network_secret: [u8; 32],
        opts: NewConfigOpts,
    ) -> Result<Self, VpnError> {
        let subnet = subnet.trunc();
        check_prefix(subnet)?;
        let ip = match opts.ip {
            Some(ip) => ip,
            None => derive_virtual_ip(
                &derive_network_id(&network_secret),
                &secret_key.public(),
                subnet,
                0,
            )?,
        };
        let cfg = Config {
            network: NetworkConfig {
                name: name.to_string(),
                secret_key_hex: hex::encode(secret_key.to_bytes()),
                network_secret_hex: hex::encode(network_secret),
                subnet,
                hostname: sanitize_hostname(&opts.hostname),
            },
            interface: InterfaceConfig {
                name: opts.tun_name,
                ip,
                mtu: opts.mtu,
                offload: true,
                lan_discovery: true,
            },
            discovery: DiscoveryConfig::default(),
            security: SecurityConfig::default(),
            peers: Vec::new(),
            topology: TopologyConfig::default(),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Creates the configuration of a node joining via an invite. The virtual
    /// IP is derived deterministically, bumping the nonce until it does not
    /// collide with any bootstrap peer.
    pub fn from_invite(
        invite: &InvitePayload,
        secret_key: &SecretKey,
        opts: NewConfigOpts,
    ) -> Result<Self, VpnError> {
        let subnet = invite.subnet()?;
        let taken: Vec<Ipv4Addr> = invite
            .bootstrap_peers
            .iter()
            .map(|p| Ipv4Addr::from(p.virtual_ip))
            .collect();
        let ip = match opts.ip {
            Some(ip) => {
                if taken.contains(&ip) {
                    return Err(VpnError::Config(format!(
                        "{ip} is already used by a bootstrap peer"
                    )));
                }
                ip
            }
            None => {
                let network_id = derive_network_id(&invite.network_secret);
                let mut found = None;
                for nonce in 0..1024u32 {
                    let ip = derive_virtual_ip(&network_id, &secret_key.public(), subnet, nonce)?;
                    if !taken.contains(&ip) {
                        found = Some(ip);
                        break;
                    }
                }
                found.ok_or_else(|| VpnError::Config("could not derive a free IP".into()))?
            }
        };
        let discovery = DiscoveryConfig {
            relays: invite.custom_relays.clone(),
            ..DiscoveryConfig::default()
        };
        // A hub-issued invite makes this node a spoke of the inviting hub(s).
        let mut topology = TopologyConfig::default();
        if invite.hub_mode {
            topology.role = TopologyRole::Spoke;
            topology.hubs = invite
                .bootstrap_peers
                .iter()
                .filter_map(|p| {
                    EndpointId::from_bytes(&p.endpoint_id)
                        .ok()
                        .map(|id| id.to_string())
                })
                .collect();
        }
        let cfg = Config {
            network: NetworkConfig {
                name: invite.network_name.clone(),
                secret_key_hex: hex::encode(secret_key.to_bytes()),
                network_secret_hex: hex::encode(invite.network_secret),
                subnet,
                hostname: sanitize_hostname(&opts.hostname),
            },
            interface: InterfaceConfig {
                name: opts.tun_name,
                ip,
                mtu: opts.mtu,
                offload: true,
                lan_discovery: true,
            },
            discovery,
            security: SecurityConfig::default(),
            peers: invite
                .bootstrap_peers
                .iter()
                .map(BootstrapPeer::to_static_peer)
                .collect::<Result<_, _>>()?,
            topology,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Self, VpnError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| VpnError::Config(format!("reading {}: {e}", path.display())))?;
        let cfg: Config = toml::from_str(&text)
            .map_err(|e| VpnError::Config(format!("parsing {}: {e}", path.display())))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<(), VpnError> {
        let text = toml::to_string_pretty(self)
            .map_err(|e| VpnError::Config(format!("serialize: {e}")))?;
        write_atomic(path, text.as_bytes())
    }

    pub fn validate(&self) -> Result<(), VpnError> {
        self.secret_key()?;
        let ns = self.network_secret()?;
        if ns == [0u8; 32] {
            return Err(VpnError::Config(
                "network secret must not be all zeros".into(),
            ));
        }
        let subnet = self.network.subnet;
        check_prefix(subnet)?;
        if subnet.trunc() != subnet {
            return Err(VpnError::Config(format!(
                "subnet {subnet} has host bits set (did you mean {}?)",
                subnet.trunc()
            )));
        }
        if !is_assignable(self.interface.ip, subnet) {
            return Err(VpnError::Config(format!(
                "interface ip {} is not a host address of {subnet}",
                self.interface.ip
            )));
        }
        if !(MIN_MTU..=MAX_MTU).contains(&self.interface.mtu) {
            return Err(VpnError::Config(format!(
                "mtu {} out of range {MIN_MTU}..={MAX_MTU}",
                self.interface.mtu
            )));
        }
        for relay in &self.discovery.relays {
            relay
                .parse::<iroh::RelayUrl>()
                .map_err(|e| VpnError::Config(format!("invalid relay url {relay:?}: {e}")))?;
        }
        for p in &self.peers {
            parse_endpoint_id(&p.endpoint_id)?;
            for relay in &p.relay_urls {
                relay.parse::<iroh::RelayUrl>().map_err(|e| {
                    VpnError::Config(format!(
                        "peer {} has invalid relay url {relay:?}: {e}",
                        p.endpoint_id
                    ))
                })?;
            }
            if let Some(ip) = p.ip
                && !is_assignable(ip, subnet)
            {
                return Err(VpnError::Config(format!(
                    "peer {} ip {ip} is not a host address of {subnet}",
                    p.endpoint_id
                )));
            }
        }
        for id in &self.security.approved_peers {
            parse_endpoint_id(id)?;
        }
        for id in &self.topology.hubs {
            parse_endpoint_id(id)?;
        }
        for id in &self.security.denied_peers {
            parse_endpoint_id(id)?;
        }
        self.security.firewall.validate()?;
        Ok(())
    }

    pub fn secret_key(&self) -> Result<SecretKey, VpnError> {
        Ok(SecretKey::from_bytes(&parse_hex32(
            &self.network.secret_key_hex,
            "secret_key_hex",
        )?))
    }

    pub fn network_secret(&self) -> Result<[u8; 32], VpnError> {
        parse_hex32(&self.network.network_secret_hex, "network_secret_hex")
    }

    /// Adds or updates a static peer entry keyed by endpoint id.
    pub fn upsert_peer(&mut self, peer: StaticPeerConfig) {
        match self
            .peers
            .iter_mut()
            .find(|p| p.endpoint_id == peer.endpoint_id)
        {
            Some(existing) => *existing = peer,
            None => self.peers.push(peer),
        }
    }
}

/// A peer remembered across restarts.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PersistedPeer {
    pub endpoint_id: String,
    pub virtual_ip: Ipv4Addr,
    pub hostname: String,
    #[serde(default)]
    pub relay_urls: Vec<String>,
    #[serde(default)]
    pub direct_addrs: Vec<SocketAddr>,
    #[serde(default)]
    pub last_seen_ms: u64,
}

/// Sidecar JSON store of learned peers (`peers.json` next to `config.toml`).
#[derive(Clone, Debug)]
pub struct PeerStateStore {
    path: PathBuf,
}

impl PeerStateStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// `config.toml` -> `peers.json`; any other `<stem>.toml` -> `<stem>.peers.json`
    /// so several configs can share a directory.
    pub fn for_config(config_path: &Path) -> Self {
        let dir = config_path.parent().unwrap_or(Path::new(""));
        let stem = config_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = if stem == "config" || stem.is_empty() {
            "peers.json".to_string()
        } else {
            format!("{stem}.peers.json")
        };
        Self {
            path: dir.join(name),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads persisted peers; a missing or corrupt file yields an empty list.
    pub fn load(&self) -> Vec<PersistedPeer> {
        match std::fs::read(&self.path) {
            Ok(data) => match serde_json::from_slice(&data) {
                Ok(peers) => peers,
                Err(e) => {
                    warn!(path = %self.path.display(), "ignoring corrupt peer state: {e}");
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                warn!(path = %self.path.display(), "cannot read peer state: {e}");
                Vec::new()
            }
        }
    }

    pub fn save(&self, peers: &[PersistedPeer]) -> Result<(), VpnError> {
        let data = serde_json::to_vec_pretty(peers).map_err(|e| VpnError::Config(e.to_string()))?;
        write_atomic(&self.path, &data)
    }
}

/// Runtime peer access decisions persisted alongside `peers.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessState {
    #[serde(default)]
    pub approved: Vec<String>,
    #[serde(default)]
    pub denied: Vec<String>,
}

/// Sidecar JSON store of runtime peer approval/denial decisions (`access.json`).
#[derive(Clone, Debug)]
pub struct AccessStore {
    path: PathBuf,
}

impl AccessStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Derives the access store path next to `config.toml` (`access.json` / `<stem>.access.json`).
    pub fn for_config(config_path: &Path) -> Self {
        let dir = config_path.parent().unwrap_or(Path::new(""));
        let stem = config_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = if stem == "config" || stem.is_empty() {
            "access.json".to_string()
        } else {
            format!("{stem}.access.json")
        };
        Self {
            path: dir.join(name),
        }
    }

    /// Derives the access store path next to a `PeerStateStore` path (`peers.json` -> `access.json`).
    pub fn for_peer_state_path(state_path: &Path) -> Self {
        let dir = state_path.parent().unwrap_or(Path::new(""));
        let name = state_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let access_name = if let Some(prefix) = name.strip_suffix("peers.json") {
            format!("{prefix}access.json")
        } else {
            format!("{name}.access.json")
        };
        Self {
            path: dir.join(access_name),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> AccessState {
        match std::fs::read(&self.path) {
            Ok(data) => match serde_json::from_slice(&data) {
                Ok(state) => state,
                Err(e) => {
                    warn!(path = %self.path.display(), "ignoring corrupt access state: {e}");
                    AccessState::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AccessState::default(),
            Err(e) => {
                warn!(path = %self.path.display(), "cannot read access state: {e}");
                AccessState::default()
            }
        }
    }

    pub fn save(&self, state: &AccessState) -> Result<(), VpnError> {
        let data = serde_json::to_vec_pretty(state).map_err(|e| VpnError::Config(e.to_string()))?;
        write_atomic(&self.path, &data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subnet(s: &str) -> Ipv4Net {
        s.parse().unwrap()
    }

    #[test]
    fn derived_ip_is_stable_and_in_range() {
        let nid = derive_network_id(&[7u8; 32]);
        for i in 0..200u8 {
            let id = SecretKey::from_bytes(&[i.wrapping_add(1); 32]).public();
            for s in [
                "10.100.0.0/16",
                "192.168.5.0/30",
                "10.0.0.0/8",
                "172.16.0.0/24",
            ] {
                let net = subnet(s);
                let a = derive_virtual_ip(&nid, &id, net, 0).unwrap();
                let b = derive_virtual_ip(&nid, &id, net, 0).unwrap();
                assert_eq!(a, b);
                assert!(is_assignable(a, net), "{a} not assignable in {net}");
            }
        }
    }

    #[test]
    fn derived_ip_changes_with_nonce_and_network() {
        let id = SecretKey::from_bytes(&[3u8; 32]).public();
        let net = subnet(DEFAULT_SUBNET);
        let nid = derive_network_id(&[1u8; 32]);
        let ips: std::collections::HashSet<_> = (0..16)
            .map(|n| derive_virtual_ip(&nid, &id, net, n).unwrap())
            .collect();
        assert!(ips.len() > 1);
        let other = derive_virtual_ip(&derive_network_id(&[2u8; 32]), &id, net, 0).unwrap();
        assert_ne!(other, derive_virtual_ip(&nid, &id, net, 0).unwrap());
    }

    #[test]
    fn slash30_only_yields_two_hosts() {
        let net = subnet("10.0.0.0/30");
        let nid = derive_network_id(&[9u8; 32]);
        for i in 0..64u8 {
            let id = SecretKey::from_bytes(&[i ^ 0x5a; 32]).public();
            let ip = derive_virtual_ip(&nid, &id, net, 0).unwrap();
            assert!(ip == Ipv4Addr::new(10, 0, 0, 1) || ip == Ipv4Addr::new(10, 0, 0, 2));
        }
    }

    #[test]
    fn rejects_bad_prefix() {
        let nid = derive_network_id(&[9u8; 32]);
        let id = SecretKey::from_bytes(&[1u8; 32]).public();
        assert!(derive_virtual_ip(&nid, &id, subnet("10.0.0.0/31"), 0).is_err());
        assert!(derive_virtual_ip(&nid, &id, subnet("10.0.0.0/32"), 0).is_err());
        assert!(derive_virtual_ip(&nid, &id, subnet("10.0.0.0/7"), 0).is_err());
    }

    #[test]
    fn alpn_and_mdns_names() {
        let alpn = derive_alpn(&[1u8; 32]);
        assert_eq!(alpn.len(), 26);
        assert!(alpn.starts_with(ALPN_PREFIX));
        let svc = derive_mdns_service_name(&[1u8; 32]);
        assert_eq!(svc.len(), 14);
        assert!(
            svc.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        assert_ne!(derive_alpn(&[2u8; 32]), alpn);
    }

    #[test]
    fn config_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("p2pvpn-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        let sk = SecretKey::from_bytes(&[5u8; 32]);
        let cfg = Config::new_network(
            "net",
            subnet(DEFAULT_SUBNET),
            &sk,
            [8u8; 32],
            NewConfigOpts::default(),
        )
        .unwrap();
        cfg.save(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.interface.ip, cfg.interface.ip);
        assert_eq!(loaded.secret_key().unwrap().public(), sk.public());

        let mut bad = cfg.clone();
        bad.interface.ip = Ipv4Addr::new(10, 100, 255, 255);
        assert!(bad.validate().is_err());
        let mut bad = cfg.clone();
        bad.interface.mtu = 100;
        assert!(bad.validate().is_err());
        let mut bad = cfg.clone();
        bad.network.secret_key_hex = "abcd".into();
        assert!(bad.validate().is_err());
        let mut bad = cfg;
        bad.peers.push(StaticPeerConfig {
            endpoint_id: "not-a-key".into(),
            ip: None,
            hostname: None,
            relay_urls: vec![],
            direct_addrs: vec![],
        });
        assert!(bad.validate().is_err());

        let store = PeerStateStore::for_config(&path);
        assert_eq!(store.path(), dir.join("peers.json"));
        assert!(store.load().is_empty());
        std::fs::write(store.path(), b"{garbage").unwrap();
        assert!(store.load().is_empty());
        let peers = vec![PersistedPeer {
            endpoint_id: sk.public().to_string(),
            virtual_ip: Ipv4Addr::new(10, 100, 0, 9),
            hostname: "x".into(),
            relay_urls: vec![],
            direct_addrs: vec!["127.0.0.1:5".parse().unwrap()],
            last_seen_ms: 1,
        }];
        store.save(&peers).unwrap();
        assert_eq!(store.load(), peers);
        assert_eq!(
            PeerStateStore::for_config(&dir.join("a.toml")).path(),
            dir.join("a.peers.json")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn random_subnet_is_private_slash20() {
        for _ in 0..500 {
            let n = random_subnet();
            assert_eq!(n.prefix_len(), 20);
            assert_eq!(n.trunc(), n);
            let o = n.network().octets();
            assert_eq!(o[0], 10);
            assert!(o[1] >= 101);
            assert_eq!(o[3], 0);
            assert!(!crate::federation::subnets_overlap(n, subnet(DEFAULT_SUBNET)));
        }
    }

    #[test]
    fn topology_toml_roundtrip_and_defaults() {
        let sk = SecretKey::from_bytes(&[5u8; 32]);
        let mut cfg = Config::new_network(
            "net",
            subnet(DEFAULT_SUBNET),
            &sk,
            [8u8; 32],
            NewConfigOpts::default(),
        )
        .unwrap();
        assert_eq!(cfg.topology, TopologyConfig::default());
        assert_eq!(cfg.topology.idle_disconnect_secs, 120);
        assert_eq!(cfg.topology.drain_idle_secs, 15);
        assert_eq!(cfg.topology.drain_max_secs, 300);

        cfg.topology = TopologyConfig {
            role: TopologyRole::Hub,
            lazy_connect: true,
            idle_disconnect_secs: 30,
            forward_between_spokes: true,
            hubs: vec![SecretKey::from_bytes(&[6u8; 32]).public().to_string()],
            drain_idle_secs: 5,
            drain_max_secs: 60,
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("role = \"hub\""));
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.topology, cfg.topology);
        back.validate().unwrap();

        // Configs written before topology existed load with defaults.
        let mut legacy: toml::Table = toml::from_str(&text).unwrap();
        legacy.remove("topology");
        let old: Config = toml::from_str(&toml::to_string(&legacy).unwrap()).unwrap();
        assert_eq!(old.topology, TopologyConfig::default());
        let partial: TopologyConfig = toml::from_str("role = \"spoke\"").unwrap();
        assert_eq!(partial.role, TopologyRole::Spoke);
        assert_eq!(partial.idle_disconnect_secs, 120);

        let mut bad = cfg;
        bad.topology.hubs.push("not-a-key".into());
        assert!(bad.validate().is_err());

        assert_eq!("SPOKE".parse::<TopologyRole>().unwrap(), TopologyRole::Spoke);
        assert!("ring".parse::<TopologyRole>().is_err());
        assert_eq!(TopologyRole::Hub.to_string(), "hub");
    }

    #[test]
    fn profile_names_and_tun_names() {
        for name in ["a", "work", "home-lab", "exactly8", "a-much-longer-name_42", "x".repeat(32).as_str()] {
            let tun = profile_tun_name(name);
            assert!(tun.len() <= 15, "{tun} too long");
            assert!(
                tun.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            );
        }
        assert_eq!(profile_tun_name("work"), "p2pvpn-work");
        assert_ne!(
            profile_tun_name("longname-one"),
            profile_tun_name("longname-two")
        );
        assert!(sanitize_profile_name("..").is_err());
        assert!(sanitize_profile_name("a/b").is_err());
        assert!(sanitize_profile_name("").is_err());
        assert!(sanitize_profile_name(&"x".repeat(33)).is_err());
        assert_eq!(sanitize_profile_name(" work ").unwrap(), "work");
        assert!(
            profile_config_path("work")
                .unwrap()
                .ends_with("profiles/work.toml")
        );
    }

    #[test]
    fn hub_invite_makes_spoke() {
        let hub = SecretKey::from_bytes(&[1u8; 32]).public();
        let mut invite = InvitePayload {
            version: crate::invite::INVITE_VERSION_HUB,
            network_name: "hubnet".into(),
            network_secret: [42u8; 32],
            subnet_addr: [10, 120, 0, 0],
            subnet_prefix: 20,
            bootstrap_peers: vec![BootstrapPeer {
                endpoint_id: *hub.as_bytes(),
                virtual_ip: [10, 120, 0, 1],
                hostname: "hub".into(),
                relay_urls: vec![],
                direct_addrs: vec![],
            }],
            custom_relays: vec![],
            hub_mode: true,
        };
        let sk = SecretKey::from_bytes(&[2u8; 32]);
        let cfg = Config::from_invite(&invite, &sk, NewConfigOpts::default()).unwrap();
        assert_eq!(cfg.topology.role, TopologyRole::Spoke);
        assert_eq!(cfg.topology.hubs, vec![hub.to_string()]);

        invite.hub_mode = false;
        let cfg = Config::from_invite(&invite, &sk, NewConfigOpts::default()).unwrap();
        assert_eq!(cfg.topology, TopologyConfig::default());
    }
}
