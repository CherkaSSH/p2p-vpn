//! Bootstrap once, then apply declarative settings to the same device identity.
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use iroh::SecretKey;
use p2p_vpn::{
    config::{Config, NewConfigOpts, random_subnet},
    config_keys::ConfigKey,
    invite::InvitePayload,
};
use toml::Value;

#[derive(clap::Args, Debug)]
pub struct Options {
    /// Writable destination (defaults to the selected profile).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Create a network only if the destination does not exist.
    #[arg(long, group = "source")]
    init: bool,
    /// Read an invite only on first enrollment. The file can then be removed.
    #[arg(long, group = "source")]
    invite_file: Option<PathBuf>,
    /// Authoritative full configuration, including keys, read on every run.
    #[arg(long, group = "source")]
    config_file: Option<PathBuf>,
    /// Partial TOML configuration applied on every run. Arrays replace rather than append.
    #[arg(long)]
    settings: Option<PathBuf>,
}

impl Options {
    pub(super) fn run(mut self, profile: Option<&str>, json: bool) -> Result<()> {
        let path = super::resolve_cfg(self.config.take(), profile)?;
        let settings = self.settings.as_deref().map(read_settings).transpose()?;
        let mut cfg = if let Some(src) = &self.config_file {
            ensure!(
                src != &path,
                "--config-file must be separate from the writable destination"
            );
            load_private(src)?
        } else if path.try_exists()? {
            load_private(&path)?
        } else {
            self.enroll(profile, settings.as_ref())?
        };
        if let Some(settings) = settings {
            cfg = apply_settings(cfg, settings)?;
        }
        cfg.save(&path)?;
        if json {
            return super::print_json(&serde_json::json!({
                "config": path, "network": cfg.network.name, "ip": cfg.interface.ip,
                "endpoint_id": cfg.secret_key()?.public().to_string(),
            }));
        }
        println!("Configured {} at {}", cfg.network.name, path.display());
        Ok(())
    }

    fn enroll(&self, profile: Option<&str>, settings: Option<&Value>) -> Result<Config> {
        let field = |section: &str, key: &str| settings?.get(section)?.get(key)?.as_str();
        let opts = NewConfigOpts {
            ip: field("interface", "ip").map(str::parse).transpose()?,
            tun_name: super::resolve_tun_name(None, profile),
            ..Default::default()
        };
        let key = SecretKey::generate();
        if let Some(path) = &self.invite_file {
            let token = fs::read_to_string(path)
                .with_context(|| format!("reading invite {}", path.display()))?;
            let invite = InvitePayload::decode(&token)?;
            return Ok(Config::from_invite(&invite, &key, opts)?);
        }
        ensure!(
            self.init,
            "no saved profile; specify --init, --invite-file or --config-file"
        );
        let subnet = field("network", "subnet")
            .map(str::parse)
            .transpose()?
            .unwrap_or_else(random_subnet);
        Ok(Config::new_network(
            field("network", "name").unwrap_or("p2pvpn"),
            subnet,
            &key,
            rand::random(),
            opts,
        )?)
    }
}

fn load_private(path: &Path) -> Result<Config> {
    // TOML diagnostics can include source lines containing keys. Keep them out of service logs.
    Config::load(path).map_err(|_| {
        anyhow::anyhow!(
            "cannot read or validate private configuration {}",
            path.display()
        )
    })
}

fn read_settings(path: &Path) -> Result<Value> {
    let text =
        fs::read_to_string(path).with_context(|| format!("reading settings {}", path.display()))?;
    let settings: Value = toml::from_str(&text)
        .map_err(|e| anyhow::anyhow!("invalid settings TOML: {}", e.message()))?;
    if let Some(network) = settings.get("network") {
        ensure!(
            network.get("secret_key_hex").is_none() && network.get("network_secret_hex").is_none(),
            "keys belong in --config-file, not --settings"
        );
    }
    Ok(settings)
}

fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Table(base), Value::Table(patch)) => {
            for (key, value) in patch {
                if let Some(current) = base.get_mut(&key) {
                    merge(current, value);
                } else {
                    base.insert(key, value);
                }
            }
        }
        (base, patch) => *base = patch,
    }
}

fn apply_settings(base: Config, settings: Value) -> Result<Config> {
    let mut value = Value::try_from(&base)?;
    merge(&mut value, settings);
    let mut unknown = None;
    let mut cfg: Config = serde_ignored::deserialize(value, |key| unknown = Some(key.to_string()))?;
    if let Some(key) = unknown {
        bail!("unknown setting: {key}");
    }
    ensure!(
        cfg.network.subnet == base.network.subnet,
        "subnet differs from the enrolled network"
    );
    ensure!(
        !cfg.peers
            .iter()
            .any(|peer| peer.ip == Some(cfg.interface.ip)),
        "interface IP is in use by a bootstrap peer"
    );
    let hostname = std::mem::take(&mut cfg.network.hostname);
    ConfigKey::Hostname.set(&mut cfg, &hostname)?;
    let tun = std::mem::take(&mut cfg.interface.name);
    ConfigKey::Tun.set(&mut cfg, &tun)?;
    cfg.validate()?;
    Ok(cfg)
}
