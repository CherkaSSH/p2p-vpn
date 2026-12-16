//! Throughput tracking, form validation, config mutations and formatting.

use super::*;

impl ThroughputTracker {
    pub(crate) fn record(&mut self, at: Instant, status: &DaemonStatus) {
        let mut current_peers = HashMap::with_capacity(status.peers.len());
        for p in &status.peers {
            current_peers.insert(
                p.endpoint_id.clone(),
                (p.counters.tx_bytes, p.counters.rx_bytes),
            );
        }

        if let Some(prev_at) = self.last_at {
            let dt = at.saturating_duration_since(prev_at).as_secs_f64();
            if dt >= 0.1 {
                let mut total_tx = 0.0;
                let mut total_rx = 0.0;
                self.peer_rates.clear();

                for (id, &(tx, rx)) in &current_peers {
                    let rate = if let Some(&(prev_tx, prev_rx)) = self.last_peers.get(id) {
                        PeerRate {
                            tx_bps: tx.saturating_sub(prev_tx) as f64 / dt,
                            rx_bps: rx.saturating_sub(prev_rx) as f64 / dt,
                        }
                    } else {
                        PeerRate::default()
                    };
                    total_tx += rate.tx_bps;
                    total_rx += rate.rx_bps;
                    self.peer_rates.insert(id.clone(), rate);
                }

                self.total_rate = PeerRate {
                    tx_bps: total_tx,
                    rx_bps: total_rx,
                };
                if self.history.len() >= HISTORY_LEN {
                    self.history.pop_front();
                }
                self.history.push_back(self.total_rate);
                self.last_at = Some(at);
                self.last_peers = current_peers;
            }
        } else {
            self.last_at = Some(at);
            self.last_peers = current_peers;
        }
    }

    pub(crate) fn reset(&mut self) {
        self.last_at = None;
        self.last_peers.clear();
        self.peer_rates.clear();
        self.total_rate = PeerRate::default();
        self.history.clear();
    }

    pub(crate) fn rate_for(&self, endpoint_id: &str) -> PeerRate {
        self.peer_rates
            .get(endpoint_id)
            .copied()
            .unwrap_or_default()
    }
}

pub(crate) fn parse_list(input: &str) -> Vec<String> {
    input
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn parse_optional_ip(s: &str) -> Result<Option<Ipv4Addr>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let ip: Ipv4Addr = s
        .parse()
        .with_context(|| fill(tr().forms.err_invalid_ip, &[&s]))?;
    Ok(Some(ip))
}

pub(super) fn parse_mtu(s: &str) -> Result<u16> {
    let s = s.trim();
    let mtu: u16 = s
        .parse()
        .with_context(|| fill(tr().forms.err_invalid_mtu, &[&s]))?;
    if !(MIN_MTU..=MAX_MTU).contains(&mtu) {
        bail!(fill(tr().forms.err_mtu_range, &[&mtu, &MIN_MTU, &MAX_MTU]));
    }
    Ok(mtu)
}

/// Refuses to clobber an existing config unless the form's overwrite box is ticked.
fn ensure_writable(config_path: &Path, force: bool) -> Result<()> {
    if config_path.exists() && !force {
        bail!(fill(tr().forms.err_config_exists, &[&config_path.display()]));
    }
    Ok(())
}

fn parse_tun(tun: &str) -> Result<&str> {
    let tun = tun.trim();
    if tun.is_empty() {
        bail!(tr().forms.err_tun_empty);
    }
    Ok(tun)
}

pub(crate) fn apply_init(config_path: &Path, form: &InitForm) -> Result<(Config, InviteResult)> {
    ensure_writable(config_path, form.force)?;
    let f = &tr().forms;
    let name = form.name.trim();
    if name.is_empty() {
        bail!(f.err_name_empty);
    }
    let subnet_raw = form.subnet.trim();
    let subnet: Ipv4Net = subnet_raw
        .parse()
        .with_context(|| fill(f.err_invalid_subnet, &[&subnet_raw]))?;
    let ip = parse_optional_ip(&form.ip)?;
    let mtu = parse_mtu(&form.mtu)?;
    let tun = parse_tun(&form.tun)?;
    let hostname = if form.hostname.trim().is_empty() {
        local_hostname()
    } else {
        form.hostname.trim().to_string()
    };

    let sk = SecretKey::generate();
    let mut cfg = Config::new_network(
        name,
        subnet,
        &sk,
        rand::random(),
        NewConfigOpts {
            ip,
            tun_name: tun.to_string(),
            mtu,
            hostname,
        },
    )?;
    cfg.discovery.relays = parse_list(&form.relays);
    cfg.discovery.mdns = form.mdns;
    cfg.validate()?;
    cfg.save(config_path)?;

    let payload = offline_invite(&cfg, &[])?;
    let token = payload.encode()?;
    Ok((
        cfg,
        InviteResult {
            token,
            payload,
            live: false,
        },
    ))
}

pub(crate) fn apply_join(config_path: &Path, form: &JoinForm) -> Result<Config> {
    ensure_writable(config_path, form.force)?;
    let invite = InvitePayload::decode(&form.token)?;
    let ip = parse_optional_ip(&form.ip)?;
    let mtu = parse_mtu(&form.mtu)?;
    let tun = parse_tun(&form.tun)?;
    let hostname = if form.hostname.trim().is_empty() {
        local_hostname()
    } else {
        form.hostname.trim().to_string()
    };

    let sk = SecretKey::generate();
    let cfg = Config::from_invite(
        &invite,
        &sk,
        NewConfigOpts {
            ip,
            tun_name: tun.to_string(),
            mtu,
            hostname,
        },
    )?;
    cfg.save(config_path)?;
    Ok(cfg)
}

pub(crate) fn apply_upsert_peer(config_path: &Path, form: &PeerForm) -> Result<Config> {
    let f = &tr().forms;
    let mut cfg = Config::load(config_path)
        .with_context(|| fill(f.err_no_config, &[&config_path.display()]))?;
    let id = parse_endpoint_id(&form.endpoint_id)?;
    if id == cfg.secret_key()?.public() {
        bail!(f.err_self_peer);
    }
    let ip = parse_optional_ip(&form.ip)?;
    if let Some(ip) = ip {
        if !is_assignable(ip, cfg.network.subnet) {
            bail!(fill(f.err_ip_not_host, &[&ip, &cfg.network.subnet]));
        }
        if ip == cfg.interface.ip {
            bail!(fill(f.err_own_ip, &[&ip]));
        }
    }
    let relays = parse_list(&form.relays);
    let mut direct_addrs = Vec::new();
    for raw in parse_list(&form.direct_addrs) {
        let addr: SocketAddr = raw
            .parse()
            .with_context(|| fill(f.err_invalid_direct, &[&raw]))?;
        direct_addrs.push(addr);
    }
    let hostname = {
        let trimmed = form.name.trim();
        if trimmed.is_empty() {
            None
        } else {
            let clean = sanitize_hostname(trimmed);
            if clean.is_empty() { None } else { Some(clean) }
        }
    };

    cfg.upsert_peer(StaticPeerConfig {
        endpoint_id: id.to_string(),
        ip,
        hostname,
        relay_urls: relays,
        direct_addrs,
    });
    cfg.validate()?;
    cfg.save(config_path)?;
    Ok(cfg)
}

pub(crate) fn remove_static_peer(config_path: &Path, endpoint_id: &str) -> Result<Config> {
    let mut cfg = Config::load(config_path)?;
    let before = cfg.peers.len();
    cfg.peers.retain(|p| p.endpoint_id != endpoint_id);
    if cfg.peers.len() == before {
        bail!(tr().forms.err_peer_not_found);
    }
    cfg.validate()?;
    cfg.save(config_path)?;
    Ok(cfg)
}

/// Editable representation of an existing server `config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServerConfigForm {
    pub(crate) hostname: String,
    pub(crate) ip: String,
    pub(crate) tun: String,
    pub(crate) mtu: String,
    pub(crate) offload: bool,
    pub(crate) lan_discovery: bool,
    pub(crate) bind_port: String,
    pub(crate) mdns: bool,
    pub(crate) pkarr_dns: bool,
    pub(crate) disable_relays: bool,
    pub(crate) relays: String,
}

impl ServerConfigForm {
    pub(crate) fn from_config(cfg: &Config) -> Self {
        Self {
            hostname: cfg.network.hostname.clone(),
            ip: cfg.interface.ip.to_string(),
            tun: cfg.interface.name.clone(),
            mtu: cfg.interface.mtu.to_string(),
            offload: cfg.interface.offload,
            lan_discovery: cfg.interface.lan_discovery,
            bind_port: cfg
                .discovery
                .bind_port
                .map(|p| p.to_string())
                .unwrap_or_default(),
            mdns: cfg.discovery.mdns,
            pkarr_dns: cfg.discovery.pkarr_dns,
            disable_relays: cfg.discovery.disable_relays,
            relays: cfg.discovery.relays.join(", "),
        }
    }
}

/// Applies server configuration edits to an existing `config.toml` and validates before saving.
pub(crate) fn apply_server_config(config_path: &Path, form: &ServerConfigForm) -> Result<Config> {
    let f = &tr().forms;
    let mut cfg = Config::load(config_path)
        .with_context(|| fill(f.err_no_config, &[&config_path.display()]))?;
    let ip: Ipv4Addr = form
        .ip
        .trim()
        .parse()
        .with_context(|| fill(f.err_invalid_ip, &[&form.ip.trim()]))?;
    if !is_assignable(ip, cfg.network.subnet) {
        bail!(fill(f.err_ip_not_host, &[&ip, &cfg.network.subnet]));
    }
    let mtu = parse_mtu(&form.mtu)?;
    let tun = parse_tun(&form.tun)?;
    let bind_port = {
        let raw = form.bind_port.trim();
        if raw.is_empty() || raw == "0" {
            None
        } else {
            let port: u16 = raw
                .parse()
                .with_context(|| format!("invalid UDP bind port {raw:?} (1..65535)"))?;
            if port == 0 { None } else { Some(port) }
        }
    };
    let hostname = {
        let trimmed = form.hostname.trim();
        if trimmed.is_empty() {
            local_hostname()
        } else {
            sanitize_hostname(trimmed)
        }
    };

    cfg.network.hostname = hostname;
    cfg.interface.ip = ip;
    cfg.interface.name = tun.to_string();
    cfg.interface.mtu = mtu;
    cfg.interface.offload = form.offload;
    cfg.interface.lan_discovery = form.lan_discovery;
    cfg.discovery.bind_port = bind_port;
    cfg.discovery.mdns = form.mdns;
    cfg.discovery.pkarr_dns = form.pkarr_dns;
    cfg.discovery.disable_relays = form.disable_relays;
    cfg.discovery.relays = parse_list(&form.relays);
    cfg.validate()?;
    cfg.save(config_path)?;
    Ok(cfg)
}

pub(crate) fn daemon_up_command(
    config_path: &Path,
    is_default_config: bool,
    control_sock: Option<&Path>,
) -> String {
    let mut cmd = String::from(if cfg!(target_os = "windows") {
        "p2p-vpn up"
    } else if cfg!(target_os = "openbsd") {
        "doas p2p-vpn up"
    } else {
        "sudo p2p-vpn up"
    });
    if !is_default_config {
        cmd.push_str(&format!(" --config {}", shell_quote(config_path)));
    }
    if let Some(sock) = control_sock {
        cmd.push_str(&format!(" --control-sock {}", shell_quote(sock)));
    }
    cmd
}

pub(super) fn shell_quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'))
    {
        s.into_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(crate) fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

pub(crate) fn format_rate(bps: f64) -> String {
    const UNITS: [&str; 4] = ["B/s", "KiB/s", "MiB/s", "GiB/s"];
    let mut v = bps.max(0.0);
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{v:.0} B/s")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

pub(crate) fn format_duration(secs: u64) -> String {
    let c = &tr().common;
    if secs < 60 {
        fill(c.dur_sec, &[&secs])
    } else if secs < 3600 {
        fill(c.dur_min_sec, &[&(secs / 60), &format!("{:02}", secs % 60)])
    } else if secs < 86_400 {
        fill(
            c.dur_hr_min,
            &[&(secs / 3600), &format!("{:02}", (secs % 3600) / 60)],
        )
    } else {
        fill(c.dur_day_hr, &[&(secs / 86_400), &((secs % 86_400) / 3600)])
    }
}

pub(crate) fn format_age(last_seen_ms: u64, now_ms: u64) -> String {
    if last_seen_ms == 0 {
        return "-".into();
    }
    let c = &tr().common;
    let delta_secs = now_ms.saturating_sub(last_seen_ms) / 1000;
    if delta_secs < 5 {
        c.just_now.into()
    } else {
        fill(c.ago, &[&format_duration(delta_secs)])
    }
}

pub(crate) fn short_id(id: &str) -> String {
    if id.len() <= 12 {
        id.to_string()
    } else {
        let end = id.char_indices().nth(12).map_or(id.len(), |(i, _)| i);
        format!("{}...", &id[..end])
    }
}

pub(crate) fn short_relay_host(url: &str) -> String {
    let trimmed = url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .trim_end_matches('.');
    if trimmed.len() <= 20 {
        trimmed.to_string()
    } else {
        format!("{}...", &trimmed[..17])
    }
}
