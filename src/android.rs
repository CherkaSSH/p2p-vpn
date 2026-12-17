//! Android profiles use the same credentials, addressing and bootstrap records as the CLI.
use std::{net::Ipv4Addr, path::Path};

use anyhow::{Context, Result, ensure};
use ipnet::Ipv4Net;
use iroh::SecretKey;
use serde::Deserialize;

use crate::{
    config::{Config, NewConfigOpts, choose_peer_ip},
    invite::InvitePayload,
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
        cfg.validate().context("Invalid network settings.")?;
        Ok(cfg)
    }
}

fn load(path: &Path) -> Result<Config> {
    // TOML diagnostics can include the source line containing a private key.
    Config::load(path).context("Cannot read this profile. Import the original invite again.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::TopologyRole, mesh::offline_invite};

    fn profile(ip: Option<Ipv4Addr>) -> Profile {
        Profile {
            name: "Home".into(),
            subnet: "10.66.0.0/24".parse().unwrap(),
            hostname: "phone".into(),
            ip,
            mtu: 1280,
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
        let path =
            std::env::temp_dir().join(format!("android-{:016x}.toml", rand::random::<u64>()));
        phone.save(&path).unwrap();
        let saved = load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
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
}
