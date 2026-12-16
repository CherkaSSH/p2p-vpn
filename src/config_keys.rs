//! Named, individually editable `config.toml` settings for scripts and agents
//! (`p2p-vpn config get/set/unset/keys`).

use std::net::Ipv4Addr;

use serde_json::{Value, json};

use crate::{
    VpnError,
    config::{
        Config, DEFAULT_IDLE_DISCONNECT_SECS, DEFAULT_MTU, MAX_MTU, MIN_MTU, TopologyRole,
        derive_network_id, derive_virtual_ip, is_assignable, local_hostname, sanitize_hostname,
    },
    federation::{DEFAULT_DRAIN_IDLE_SECS, DEFAULT_DRAIN_MAX_SECS},
    firewall::FirewallAction,
};
/// Linux `IFNAMSIZ - 1`.
const MAX_TUN_NAME_LEN: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigKey {
    NetworkName,
    NetworkSubnet,
    EndpointId,
    Hostname,
    Ip,
    Tun,
    Mtu,
    Offload,
    LanDiscovery,
    BindPort,
    Mdns,
    PkarrDns,
    DisableRelays,
    Relays,
    RequireApproval,
    FirewallEnabled,
    FirewallDefaultPolicy,
    FirewallAllowIcmp,
    TopologyRole,
    LazyConnect,
    IdleDisconnectSecs,
    ForwardBetweenSpokes,
    DrainIdleSecs,
    DrainMaxSecs,
}

impl ConfigKey {
    pub const ALL: [Self; 24] = [
        Self::NetworkName,
        Self::NetworkSubnet,
        Self::EndpointId,
        Self::Hostname,
        Self::Ip,
        Self::Tun,
        Self::Mtu,
        Self::Offload,
        Self::LanDiscovery,
        Self::BindPort,
        Self::Mdns,
        Self::PkarrDns,
        Self::DisableRelays,
        Self::Relays,
        Self::RequireApproval,
        Self::FirewallEnabled,
        Self::FirewallDefaultPolicy,
        Self::FirewallAllowIcmp,
        Self::TopologyRole,
        Self::LazyConnect,
        Self::IdleDisconnectSecs,
        Self::ForwardBetweenSpokes,
        Self::DrainIdleSecs,
        Self::DrainMaxSecs,
    ];

    /// Dotted path matching the TOML layout.
    pub fn name(self) -> &'static str {
        match self {
            Self::NetworkName => "network.name",
            Self::NetworkSubnet => "network.subnet",
            Self::EndpointId => "endpoint_id",
            Self::Hostname => "network.hostname",
            Self::Ip => "interface.ip",
            Self::Tun => "interface.name",
            Self::Mtu => "interface.mtu",
            Self::Offload => "interface.offload",
            Self::LanDiscovery => "interface.lan_discovery",
            Self::BindPort => "discovery.bind_port",
            Self::Mdns => "discovery.mdns",
            Self::PkarrDns => "discovery.pkarr_dns",
            Self::DisableRelays => "discovery.disable_relays",
            Self::Relays => "discovery.relays",
            Self::RequireApproval => "security.require_approval",
            Self::FirewallEnabled => "security.firewall.enabled",
            Self::FirewallDefaultPolicy => "security.firewall.default_policy",
            Self::FirewallAllowIcmp => "security.firewall.allow_icmp",
            Self::TopologyRole => "topology.role",
            Self::LazyConnect => "topology.lazy_connect",
            Self::IdleDisconnectSecs => "topology.idle_disconnect_secs",
            Self::ForwardBetweenSpokes => "topology.forward_between_spokes",
            Self::DrainIdleSecs => "topology.drain_idle_secs",
            Self::DrainMaxSecs => "topology.drain_max_secs",
        }
    }

    /// Accepts the dotted name; `-` is treated as `_`.
    pub fn parse(s: &str) -> Result<Self, VpnError> {
        let norm = s.trim().replace('-', "_");
        Self::ALL.into_iter().find(|k| k.name() == norm).ok_or_else(|| {
            let names: Vec<_> = Self::ALL.iter().map(|k| k.name()).collect();
            VpnError::Config(format!("unknown key {s:?}; valid keys: {}", names.join(", ")))
        })
    }

    /// Network identity keys are fixed by the invite and cannot be edited.
    pub fn writable(self) -> bool {
        !matches!(self, Self::NetworkName | Self::NetworkSubnet | Self::EndpointId)
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::NetworkName | Self::Hostname | Self::Tun | Self::EndpointId => "string",
            Self::NetworkSubnet => "cidr",
            Self::Ip => "ipv4",
            Self::Mtu => "u16",
            Self::BindPort => "port|null",
            Self::Relays => "list<url>",
            Self::FirewallDefaultPolicy => "allow|deny",
            Self::TopologyRole => "mesh|hub|spoke",
            Self::IdleDisconnectSecs | Self::DrainIdleSecs | Self::DrainMaxSecs => "u64",
            _ => "bool",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::NetworkName => "Network name (fixed by the invite)",
            Self::NetworkSubnet => "Network subnet (fixed by the invite)",
            Self::EndpointId => "This node's public endpoint ID",
            Self::Hostname => "Name advertised to peers",
            Self::Ip => "Virtual IP inside the subnet; unset re-derives it",
            Self::Tun => "TUN interface name",
            Self::Mtu => "TUN MTU (576..9000)",
            Self::Offload => "Linux GSO/GRO offload on the TUN device",
            Self::LanDiscovery => "Forward LAN broadcast/multicast (e.g. Minecraft LAN)",
            Self::BindPort => "Fixed UDP port; null/0/auto = random",
            Self::Mdns => "Discover peers on the local network via mDNS",
            Self::PkarrDns => "Publish/resolve the endpoint via pkarr DNS",
            Self::DisableRelays => "Direct UDP only, no relay fallback",
            Self::Relays => "Custom relay URLs (comma-separated); empty = n0 defaults",
            Self::RequireApproval => "Require manual approval before unknown peers can connect",
            Self::FirewallEnabled => "Enable inbound L3/L4 port firewall",
            Self::FirewallDefaultPolicy => "Default inbound firewall action (allow or deny)",
            Self::FirewallAllowIcmp => "Allow inbound ICMP (ping) when firewall is enabled",
            Self::TopologyRole => "Node role: mesh (full P2P), hub (server), or spoke (client)",
            Self::LazyConnect => "Dial peers only on outbound traffic instead of eagerly on startup",
            Self::IdleDisconnectSecs => {
                "Seconds of inactivity before closing a lazy connection (0 = never)"
            }
            Self::ForwardBetweenSpokes => {
                "Hub only: route L3 traffic between spokes without revealing real IPs"
            }
            Self::DrainIdleSecs => "Hub federation: idle seconds before an unmerging flow closes",
            Self::DrainMaxSecs => "Hub federation: max seconds to keep an unmerging pipe draining",
        }
    }

    pub fn get(self, cfg: &Config) -> Result<Value, VpnError> {
        Ok(match self {
            Self::NetworkName => json!(cfg.network.name),
            Self::NetworkSubnet => json!(cfg.network.subnet.to_string()),
            Self::EndpointId => json!(cfg.secret_key()?.public().to_string()),
            Self::Hostname => json!(cfg.network.hostname),
            Self::Ip => json!(cfg.interface.ip.to_string()),
            Self::Tun => json!(cfg.interface.name),
            Self::Mtu => json!(cfg.interface.mtu),
            Self::Offload => json!(cfg.interface.offload),
            Self::LanDiscovery => json!(cfg.interface.lan_discovery),
            Self::BindPort => json!(cfg.discovery.bind_port),
            Self::Mdns => json!(cfg.discovery.mdns),
            Self::PkarrDns => json!(cfg.discovery.pkarr_dns),
            Self::DisableRelays => json!(cfg.discovery.disable_relays),
            Self::Relays => json!(cfg.discovery.relays),
            Self::RequireApproval => json!(cfg.security.require_approval),
            Self::FirewallEnabled => json!(cfg.security.firewall.enabled),
            Self::FirewallDefaultPolicy => json!(cfg.security.firewall.default_policy.to_string()),
            Self::FirewallAllowIcmp => json!(cfg.security.firewall.allow_icmp),
            Self::TopologyRole => json!(cfg.topology.role.to_string()),
            Self::LazyConnect => json!(cfg.topology.lazy_connect),
            Self::IdleDisconnectSecs => json!(cfg.topology.idle_disconnect_secs),
            Self::ForwardBetweenSpokes => json!(cfg.topology.forward_between_spokes),
            Self::DrainIdleSecs => json!(cfg.topology.drain_idle_secs),
            Self::DrainMaxSecs => json!(cfg.topology.drain_max_secs),
        })
    }

    /// Parses `raw` and stores it; the caller validates and saves the whole config.
    pub fn set(self, cfg: &mut Config, raw: &str) -> Result<(), VpnError> {
        let raw = raw.trim();
        let err = |msg: String| VpnError::Config(format!("{}: {msg}", self.name()));
        match self {
            Self::NetworkName | Self::NetworkSubnet | Self::EndpointId => {
                return Err(err("read-only".into()));
            }
            Self::Hostname => {
                let h = sanitize_hostname(raw);
                if h.is_empty() {
                    return Err(err(format!("invalid hostname {raw:?}")));
                }
                cfg.network.hostname = h;
            }
            Self::Ip => {
                let ip: Ipv4Addr = raw
                    .parse()
                    .map_err(|_| err(format!("invalid IPv4 address {raw:?}")))?;
                if !is_assignable(ip, cfg.network.subnet) {
                    return Err(err(format!(
                        "{ip} is not a host address of {}",
                        cfg.network.subnet
                    )));
                }
                cfg.interface.ip = ip;
            }
            Self::Tun => {
                if raw.is_empty()
                    || raw.len() > MAX_TUN_NAME_LEN
                    || !raw
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                {
                    return Err(err(format!(
                        "invalid interface name {raw:?} (1..={MAX_TUN_NAME_LEN} chars of [A-Za-z0-9._-])"
                    )));
                }
                cfg.interface.name = raw.to_string();
            }
            Self::Mtu => {
                let mtu: u16 = raw
                    .parse()
                    .ok()
                    .filter(|m| (MIN_MTU..=MAX_MTU).contains(m))
                    .ok_or_else(|| err(format!("expected {MIN_MTU}..={MAX_MTU}, got {raw:?}")))?;
                cfg.interface.mtu = mtu;
            }
            Self::BindPort => {
                cfg.discovery.bind_port = match raw.to_ascii_lowercase().as_str() {
                    "" | "0" | "null" | "none" | "auto" => None,
                    _ => Some(
                        raw.parse::<u16>()
                            .ok()
                            .filter(|p| *p != 0)
                            .ok_or_else(|| err(format!("expected 1..=65535 or auto, got {raw:?}")))?,
                    ),
                };
            }
            Self::Relays => {
                let relays: Vec<String> = raw
                    .split([',', ' ', '\n'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                for r in &relays {
                    r.parse::<iroh::RelayUrl>()
                        .map_err(|e| err(format!("invalid relay url {r:?}: {e}")))?;
                }
                cfg.discovery.relays = relays;
            }
            Self::FirewallDefaultPolicy => {
                cfg.security.firewall.default_policy = raw
                    .parse::<FirewallAction>()
                    .map_err(|e| err(e.to_string()))?;
            }
            Self::TopologyRole => {
                cfg.topology.role = raw.parse::<TopologyRole>().map_err(|e| err(e.to_string()))?;
            }
            Self::IdleDisconnectSecs | Self::DrainIdleSecs | Self::DrainMaxSecs => {
                let v: u64 = raw
                    .parse()
                    .map_err(|_| err(format!("expected a non-negative integer, got {raw:?}")))?;
                *self.u64_field(cfg) = v;
            }
            Self::Offload
            | Self::LanDiscovery
            | Self::Mdns
            | Self::PkarrDns
            | Self::DisableRelays
            | Self::RequireApproval
            | Self::FirewallEnabled
            | Self::FirewallAllowIcmp
            | Self::LazyConnect
            | Self::ForwardBetweenSpokes => {
                let v = parse_bool(raw).ok_or_else(|| err(format!("expected true/false, got {raw:?}")))?;
                *self.bool_field(cfg) = v;
            }
        }
        Ok(())
    }

    /// Restores the default value.
    pub fn reset(self, cfg: &mut Config) -> Result<(), VpnError> {
        match self {
            Self::NetworkName | Self::NetworkSubnet | Self::EndpointId => {
                return Err(VpnError::Config(format!("{}: read-only", self.name())));
            }
            Self::Hostname => cfg.network.hostname = local_hostname(),
            Self::Ip => {
                let network_id = derive_network_id(&cfg.network_secret()?);
                cfg.interface.ip = derive_virtual_ip(
                    &network_id,
                    &cfg.secret_key()?.public(),
                    cfg.network.subnet,
                    0,
                )?;
            }
            Self::Tun => cfg.interface.name = crate::config::DEFAULT_TUN_NAME.into(),
            Self::Mtu => cfg.interface.mtu = DEFAULT_MTU,
            Self::BindPort => cfg.discovery.bind_port = None,
            Self::Relays => cfg.discovery.relays.clear(),
            Self::DisableRelays
            | Self::RequireApproval
            | Self::FirewallEnabled
            | Self::LazyConnect
            | Self::ForwardBetweenSpokes => {
                *self.bool_field(cfg) = false;
            }
            Self::FirewallDefaultPolicy => {
                cfg.security.firewall.default_policy = FirewallAction::Deny;
            }
            Self::TopologyRole => cfg.topology.role = TopologyRole::Mesh,
            Self::IdleDisconnectSecs => {
                cfg.topology.idle_disconnect_secs = DEFAULT_IDLE_DISCONNECT_SECS;
            }
            Self::DrainIdleSecs => cfg.topology.drain_idle_secs = DEFAULT_DRAIN_IDLE_SECS,
            Self::DrainMaxSecs => cfg.topology.drain_max_secs = DEFAULT_DRAIN_MAX_SECS,
            Self::Offload
            | Self::LanDiscovery
            | Self::Mdns
            | Self::PkarrDns
            | Self::FirewallAllowIcmp => {
                *self.bool_field(cfg) = true;
            }
        }
        Ok(())
    }

    fn bool_field(self, cfg: &mut Config) -> &mut bool {
        match self {
            Self::Offload => &mut cfg.interface.offload,
            Self::LanDiscovery => &mut cfg.interface.lan_discovery,
            Self::Mdns => &mut cfg.discovery.mdns,
            Self::PkarrDns => &mut cfg.discovery.pkarr_dns,
            Self::DisableRelays => &mut cfg.discovery.disable_relays,
            Self::RequireApproval => &mut cfg.security.require_approval,
            Self::FirewallEnabled => &mut cfg.security.firewall.enabled,
            Self::FirewallAllowIcmp => &mut cfg.security.firewall.allow_icmp,
            Self::LazyConnect => &mut cfg.topology.lazy_connect,
            Self::ForwardBetweenSpokes => &mut cfg.topology.forward_between_spokes,
            _ => unreachable!("{} is not a bool key", self.name()),
        }
    }

    fn u64_field(self, cfg: &mut Config) -> &mut u64 {
        match self {
            Self::IdleDisconnectSecs => &mut cfg.topology.idle_disconnect_secs,
            Self::DrainIdleSecs => &mut cfg.topology.drain_idle_secs,
            Self::DrainMaxSecs => &mut cfg.topology.drain_max_secs,
            _ => unreachable!("{} is not a u64 key", self.name()),
        }
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_SUBNET, NewConfigOpts};
    use iroh::SecretKey;

    fn cfg() -> Config {
        Config::new_network(
            "t",
            DEFAULT_SUBNET.parse().unwrap(),
            &SecretKey::from_bytes(&[5u8; 32]),
            [9u8; 32],
            NewConfigOpts::default(),
        )
        .unwrap()
    }

    #[test]
    fn set_get_roundtrip_and_reset() {
        let mut c = cfg();
        let derived = c.interface.ip;
        ConfigKey::parse("discovery.bind-port").unwrap().set(&mut c, "41641").unwrap();
        ConfigKey::Mtu.set(&mut c, "1400").unwrap();
        ConfigKey::Mdns.set(&mut c, "off").unwrap();
        ConfigKey::Ip.set(&mut c, "10.100.7.7").unwrap();
        ConfigKey::Relays.set(&mut c, "https://r1.example.com, https://r2.example.com").unwrap();
        c.validate().unwrap();
        assert_eq!(ConfigKey::BindPort.get(&c).unwrap(), json!(41641));
        assert_eq!(ConfigKey::Mtu.get(&c).unwrap(), json!(1400));
        assert_eq!(ConfigKey::Mdns.get(&c).unwrap(), json!(false));
        assert_eq!(c.discovery.relays.len(), 2);

        ConfigKey::BindPort.set(&mut c, "auto").unwrap();
        assert_eq!(c.discovery.bind_port, None);
        ConfigKey::Ip.reset(&mut c).unwrap();
        assert_eq!(c.interface.ip, derived);
        ConfigKey::Mdns.reset(&mut c).unwrap();
        assert!(c.discovery.mdns);
    }

    #[test]
    fn rejects_bad_values_and_readonly() {
        let mut c = cfg();
        assert!(ConfigKey::parse("nope").is_err());
        assert!(ConfigKey::Mtu.set(&mut c, "100").is_err());
        assert!(ConfigKey::Ip.set(&mut c, "192.168.1.1").is_err());
        assert!(ConfigKey::Ip.set(&mut c, "10.100.0.0").is_err());
        assert!(ConfigKey::BindPort.set(&mut c, "70000").is_err());
        assert!(ConfigKey::Tun.set(&mut c, "way-too-long-iface-name").is_err());
        assert!(ConfigKey::Offload.set(&mut c, "maybe").is_err());
        assert!(ConfigKey::Relays.set(&mut c, "not a url").is_err());
        assert!(ConfigKey::NetworkSubnet.set(&mut c, "10.0.0.0/8").is_err());
        assert!(ConfigKey::EndpointId.reset(&mut c).is_err());
    }

    #[test]
    fn topology_keys() {
        let mut c = cfg();
        assert_eq!(ConfigKey::ALL.len(), 24);
        assert_eq!(ConfigKey::parse("topology.lazy-connect").unwrap(), ConfigKey::LazyConnect);
        assert_eq!(ConfigKey::TopologyRole.kind(), "mesh|hub|spoke");
        assert_eq!(ConfigKey::DrainMaxSecs.kind(), "u64");
        assert_eq!(ConfigKey::LazyConnect.kind(), "bool");
        assert_eq!(ConfigKey::TopologyRole.get(&c).unwrap(), json!("mesh"));

        ConfigKey::TopologyRole.set(&mut c, "hub").unwrap();
        ConfigKey::LazyConnect.set(&mut c, "on").unwrap();
        ConfigKey::ForwardBetweenSpokes.set(&mut c, "true").unwrap();
        ConfigKey::IdleDisconnectSecs.set(&mut c, "0").unwrap();
        ConfigKey::DrainIdleSecs.set(&mut c, "30").unwrap();
        ConfigKey::DrainMaxSecs.set(&mut c, "600").unwrap();
        c.validate().unwrap();
        assert_eq!(ConfigKey::TopologyRole.get(&c).unwrap(), json!("hub"));
        assert_eq!(ConfigKey::LazyConnect.get(&c).unwrap(), json!(true));
        assert_eq!(ConfigKey::ForwardBetweenSpokes.get(&c).unwrap(), json!(true));
        assert_eq!(ConfigKey::IdleDisconnectSecs.get(&c).unwrap(), json!(0));
        assert_eq!(ConfigKey::DrainIdleSecs.get(&c).unwrap(), json!(30));
        assert_eq!(ConfigKey::DrainMaxSecs.get(&c).unwrap(), json!(600));

        assert!(ConfigKey::TopologyRole.set(&mut c, "ring").is_err());
        assert!(ConfigKey::DrainMaxSecs.set(&mut c, "-1").is_err());
        assert!(ConfigKey::LazyConnect.set(&mut c, "maybe").is_err());

        for k in [
            ConfigKey::TopologyRole,
            ConfigKey::LazyConnect,
            ConfigKey::IdleDisconnectSecs,
            ConfigKey::ForwardBetweenSpokes,
            ConfigKey::DrainIdleSecs,
            ConfigKey::DrainMaxSecs,
        ] {
            k.reset(&mut c).unwrap();
        }
        assert_eq!(c.topology, crate::config::TopologyConfig::default());
    }
}
