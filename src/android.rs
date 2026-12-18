//! Android profiles use the same credentials, addressing and bootstrap records as the CLI.
use std::{collections::BTreeSet, net::Ipv4Addr, path::Path};

use anyhow::{Context, Result, ensure};
use ipnet::Ipv4Net;
use iroh::SecretKey;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    config::{
        AccessStore, Config, NewConfigOpts, PeerStateStore, TopologyConfig, choose_peer_ip,
        parse_endpoint_id,
    },
    federation::HubPeerToken,
    firewall::FirewallConfig,
    invite::InvitePayload,
    mesh::offline_invite,
};

#[cfg(target_os = "android")]
mod bridge;

#[derive(Deserialize)]
struct Profile {
    name: String,
    subnet: Ipv4Net,
    hostname: String,
    ip: Option<Ipv4Addr>,
    mtu: u16,
    #[serde(default)]
    lan_discovery: Option<bool>,
    #[serde(default)]
    topology: Option<TopologyConfig>,
}

#[derive(Clone, Copy)]
enum AccessAction {
    Approve,
    Deny,
    Revoke,
}

impl Profile {
    fn configure(self, existing: Option<Config>, token: &str) -> Result<Config> {
        let opts = NewConfigOpts {
            ip: self.ip,
            tun_name: "Android VPN".into(),
            mtu: self.mtu,
            hostname: self.hostname,
        };
        let mut cfg = if let Some(mut cfg) = existing {
            ensure!(token.is_empty(), "Import the invite as a new profile.");
            ensure!(
                cfg.peers.is_empty() || cfg.network.subnet == self.subnet,
                "An imported network's subnet cannot change."
            );
            let ip = choose_peer_ip(
                self.ip,
                self.subnet,
                &cfg.network_secret()?,
                &cfg.secret_key()?.public(),
                |ip| cfg.peers.iter().any(|peer| peer.ip == Some(ip)),
            )?;
            cfg.network.subnet = self.subnet;
            cfg.network.hostname = opts.hostname;
            cfg.interface.ip = ip;
            cfg.interface.mtu = self.mtu;
            cfg
        } else {
            let key = SecretKey::from_bytes(&rand::random());
            if token.is_empty() {
                Config::new_network(&self.name, self.subnet, &key, rand::random(), opts)?
            } else {
                let invite = InvitePayload::decode(token).context("Invalid invite.")?;
                ensure!(
                    invite.subnet()? == self.subnet,
                    "Subnet does not match the invite."
                );
                Config::from_invite(&invite, &key, opts)
                    .context("Check the invite and choose an unused address.")?
            }
        };
        cfg.network.name = self.name;
        cfg.interface.offload = false;
        if let Some(lan) = self.lan_discovery {
            cfg.interface.lan_discovery = lan;
        }
        if let Some(topology) = self.topology {
            cfg.topology = topology;
        }
        cfg.validate().context("Invalid network settings.")?;
        Ok(cfg)
    }
}

fn load(path: &Path) -> Result<Config> {
    // TOML diagnostics can include the source line containing a private key.
    Config::load(path).context("Cannot read this profile. Import the original invite again.")
}

fn profile_summary_json(path: &Path, cfg: &Config) -> Result<Value> {
    let endpoint_id = cfg
        .secret_key()
        .context("Profile key is unavailable.")?
        .public()
        .to_string();
    let access = AccessStore::for_config(path).load();
    let mut approved: BTreeSet<String> = cfg.security.approved_peers.iter().cloned().collect();
    let mut denied: BTreeSet<String> = cfg.security.denied_peers.iter().cloned().collect();
    for id in access.approved {
        denied.remove(&id);
        approved.insert(id);
    }
    for id in access.denied {
        approved.remove(&id);
        denied.insert(id);
    }
    Ok(json!({
        "name": cfg.network.name,
        "hostname": cfg.network.hostname,
        "subnet": cfg.network.subnet,
        "ip": cfg.interface.ip,
        "mtu": cfg.interface.mtu,
        "lan_discovery": cfg.interface.lan_discovery,
        "endpoint_id": endpoint_id,
        "static_peer_count": cfg.peers.len(),
        "topology": cfg.topology,
        "discovery": cfg.discovery,
        "security": {
            "require_approval": cfg.security.require_approval,
            "approved_peers": approved.into_iter().collect::<Vec<_>>(),
            "denied_peers": denied.into_iter().collect::<Vec<_>>(),
            "firewall": cfg.security.firewall,
        },
    }))
}

fn offline_invite_for_path(path: &Path) -> Result<String> {
    let cfg = load(path)?;
    let persisted = PeerStateStore::for_config(path).load();
    offline_invite(&cfg, &persisted)
        .context("Could not build an invite for this profile.")?
        .encode()
        .context("Could not encode this invite.")
}

fn update_require_approval(path: &Path, require: bool) -> Result<()> {
    let mut cfg = load(path)?;
    cfg.security.require_approval = require;
    cfg.save(path)
        .context("Could not save peer approval setting.")?;
    Ok(())
}

fn update_firewall(path: &Path, firewall: FirewallConfig) -> Result<FirewallConfig> {
    let normalized = FirewallConfig {
        rules: firewall.rules.into_iter().map(|r| r.normalized()).collect(),
        ..firewall
    };
    normalized
        .validate()
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let mut cfg = load(path)?;
    cfg.security.firewall = normalized.clone();
    cfg.save(path)
        .context("Could not save firewall settings.")?;
    Ok(normalized)
}

fn update_topology(path: &Path, topology: TopologyConfig, lan_discovery: bool) -> Result<Config> {
    let mut cfg = load(path)?;
    cfg.topology = topology;
    cfg.interface.lan_discovery = lan_discovery;
    cfg.validate()
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    cfg.save(path)
        .context("Could not save topology settings.")?;
    Ok(cfg)
}

fn update_offline_access(path: &Path, endpoint_id: &str, action: AccessAction) -> Result<()> {
    let id = parse_endpoint_id(endpoint_id)
        .map_err(|e| anyhow::anyhow!(e.to_string()))?
        .to_string();
    let store = AccessStore::for_config(path);
    let mut state = store.load();
    match action {
        AccessAction::Approve => {
            state.denied.retain(|x| x != &id);
            if !state.approved.contains(&id) {
                state.approved.push(id);
            }
        }
        AccessAction::Deny => {
            state.approved.retain(|x| x != &id);
            if !state.denied.contains(&id) {
                state.denied.push(id);
            }
        }
        AccessAction::Revoke => {
            state.approved.retain(|x| x != &id);
            state.denied.retain(|x| x != &id);
        }
    }
    store
        .save(&state)
        .context("Could not save peer access state.")?;
    Ok(())
}

fn remove_static_peer_if_present(path: &Path, endpoint_id: &str) -> Result<()> {
    let mut cfg = load(path)?;
    let before = cfg.peers.len();
    cfg.peers.retain(|peer| peer.endpoint_id != endpoint_id);
    if cfg.peers.len() != before {
        cfg.save(path)
            .context("Could not update profile peer list.")?;
    }
    Ok(())
}

fn inspect_hub_token(token: &str) -> Result<Value> {
    let tok = HubPeerToken::decode(token).context("Invalid hub token.")?;
    let endpoint_id = tok
        .endpoint_id()
        .context("Invalid hub endpoint ID.")?
        .to_string();
    let subnet = tok.subnet().context("Invalid hub subnet.")?;
    Ok(json!({
        "endpoint_id": endpoint_id,
        "network_name": tok.network_name,
        "hostname": tok.hostname,
        "hub_ip": tok.hub_ip(),
        "subnet": subnet,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::TopologyRole,
        federation::HUB_TOKEN_VERSION,
        firewall::{FirewallAction, FirewallProto, FirewallRule},
    };

    fn profile(ip: Option<Ipv4Addr>) -> Profile {
        Profile {
            name: "Home".into(),
            subnet: "10.66.0.0/24".parse().unwrap(),
            hostname: "phone".into(),
            ip,
            mtu: 1280,
            lan_discovery: None,
            topology: None,
        }
    }

    fn temp_config_path(tag: &str) -> PathBufDir {
        let dir = std::env::temp_dir().join(format!(
            "p2pvpn-android-{tag}-{:016x}",
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        PathBufDir(dir)
    }

    struct PathBufDir(std::path::PathBuf);
    impl PathBufDir {
        fn config(&self) -> std::path::PathBuf {
            self.0.join("config.toml")
        }
    }
    impl Drop for PathBufDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn imported_profile_retains_keys_and_hub_across_edits() {
        let mut hub = profile(None).configure(None, "").unwrap();
        hub.topology.role = TopologyRole::Hub;
        let invite = offline_invite(&hub, &[]).unwrap().encode().unwrap();
        assert!(
            profile(Some(hub.interface.ip))
                .configure(None, &invite)
                .is_err()
        );
        let phone = profile(None).configure(None, &invite).unwrap();
        let dir = temp_config_path("retain");
        let path = dir.config();
        phone.save(&path).unwrap();
        let saved = load(&path).unwrap();
        let mut edit = profile(None);
        edit.hostname = "tablet".into();
        let edited = edit.configure(Some(saved), "").unwrap();
        assert_eq!(edited.network.hostname, "tablet");
        assert_eq!(
            edited.secret_key().unwrap().public(),
            phone.secret_key().unwrap().public()
        );
        assert_eq!(
            edited.network_secret().unwrap(),
            hub.network_secret().unwrap()
        );
        assert_eq!(edited.interface.ip, phone.interface.ip);
        assert_eq!(edited.topology.role, TopologyRole::Spoke);
        assert_eq!(
            edited.topology.hubs,
            [hub.secret_key().unwrap().public().to_string()]
        );
        assert_eq!(edited.peers[0].ip, Some(hub.interface.ip));
        assert!(
            profile(Some(hub.interface.ip))
                .configure(Some(edited), "")
                .is_err()
        );
    }

    #[test]
    fn summary_excludes_secrets_and_persists_firewall_topology_and_access() {
        let dir = temp_config_path("parity");
        let path = dir.config();
        let cfg = profile(None).configure(None, "").unwrap();
        cfg.save(&path).unwrap();

        let other_key = SecretKey::from_bytes(&rand::random()).public().to_string();
        update_require_approval(&path, true).unwrap();
        update_offline_access(&path, &other_key, AccessAction::Approve).unwrap();
        update_offline_access(&path, &other_key, AccessAction::Deny).unwrap();

        let fw = FirewallConfig {
            enabled: true,
            default_policy: FirewallAction::Deny,
            allow_icmp: false,
            rules: vec![FirewallRule {
                action: FirewallAction::Allow,
                proto: FirewallProto::Tcp,
                port_start: 22,
                port_end: 0,
                peer: None,
                comment: "SSH".into(),
            }],
        };
        let normalized = update_firewall(&path, fw).unwrap();
        assert_eq!(normalized.rules[0].port_end, 22);

        let topo = TopologyConfig {
            role: TopologyRole::Hub,
            lazy_connect: true,
            idle_disconnect_secs: 90,
            forward_between_spokes: true,
            hubs: Vec::new(),
            drain_idle_secs: 20,
            drain_max_secs: 180,
        };
        let saved = update_topology(&path, topo, false).unwrap();
        let summary = profile_summary_json(&path, &saved).unwrap();
        let text = summary.to_string();
        assert!(!text.contains("secret_key_hex"));
        assert!(!text.contains("network_secret_hex"));
        assert_eq!(summary["lan_discovery"], false);
        assert_eq!(summary["topology"]["role"], "hub");
        assert_eq!(summary["topology"]["forward_between_spokes"], true);
        assert_eq!(summary["security"]["require_approval"], true);
        assert_eq!(summary["security"]["denied_peers"][0], other_key);
        assert_eq!(summary["security"]["firewall"]["enabled"], true);
        assert_eq!(summary["security"]["firewall"]["rules"][0]["port_end"], 22);

        // Offline invite works before connecting and carries hub_mode = true.
        let inv = offline_invite_for_path(&path).unwrap();
        let decoded = InvitePayload::decode(&inv).unwrap();
        assert!(decoded.hub_mode);
        assert_eq!(decoded.network_name, "Home");

        update_offline_access(&path, &other_key, AccessAction::Revoke).unwrap();
        remove_static_peer_if_present(&path, &other_key).unwrap();
        let reloaded = load(&path).unwrap();
        let summary_after = profile_summary_json(&path, &reloaded).unwrap();
        assert_eq!(
            summary_after["security"]["denied_peers"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn inspect_hub_token_decodes_valid_token() {
        let key = SecretKey::from_bytes(&rand::random());
        let token = HubPeerToken {
            version: HUB_TOKEN_VERSION,
            endpoint_id: *key.public().as_bytes(),
            network_name: "Office".into(),
            hostname: "hub-a".into(),
            hub_ip: [10, 200, 0, 1],
            subnet_addr: [10, 200, 0, 0],
            subnet_prefix: 16,
            relay_urls: Vec::new(),
            direct_addrs: Vec::new(),
        }
        .encode()
        .unwrap();
        let parsed = inspect_hub_token(&token).unwrap();
        assert_eq!(parsed["network_name"], "Office");
        assert_eq!(parsed["subnet"], "10.200.0.0/16");
        assert_eq!(parsed["hub_ip"], "10.200.0.1");
        assert_eq!(parsed["endpoint_id"], key.public().to_string());
    }
}
