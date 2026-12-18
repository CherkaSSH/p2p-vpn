//! Command-line interface.

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ipnet::Ipv4Net;
use iroh::SecretKey;
use p2p_vpn::{
    config::{
        AccessStore, Config, DEFAULT_MTU, DEFAULT_TUN_NAME, NewConfigOpts, PeerStateStore,
        StaticPeerConfig, TopologyRole, client_control_socket_path, default_config_path,
        default_control_socket_path, default_service_control_socket_path, is_assignable,
        list_profiles, local_hostname, parse_endpoint_id, profile_client_socket_path,
        profile_config_path, profile_control_socket_path, profile_tun_name, random_subnet,
        sanitize_hostname,
    },
    config_keys::ConfigKey,
    firewall::{FirewallAction, FirewallProto, FirewallRule},
    invite::InvitePayload,
    ipc::{IpcRequest, IpcResponse, IpcServer, request},
    federation::{FederationStatus, PipeState, subnets_overlap},
    mesh::{DaemonStatus, MeshHandle, MeshNode, MeshRuntimeOpts, PeerStatus, offline_invite},
    service::{self, ServiceAction},
    tun::RealTun,
};
use tokio_util::sync::CancellationToken;
use tracing::info;

mod provision;

#[derive(Parser, Debug)]
#[command(
    name = "p2p-vpn",
    version,
    about = "Peer-to-peer mesh VPN over iroh QUIC"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
    /// Machine-readable JSON on stdout (for scripts and agents).
    #[arg(long, global = true)]
    pub json: bool,
    /// Named network profile (own config, control socket and TUN device).
    #[arg(long, global = true)]
    pub profile: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Create a new network; this device becomes its first member.
    Init {
        #[arg(long)]
        config: Option<PathBuf>,
        /// Network name.
        #[arg(long, default_value = "p2pvpn")]
        name: String,
        /// Network subnet (default: a random /20 in 10.101.0.0–10.254.255.255).
        #[arg(long)]
        subnet: Option<Ipv4Net>,
        /// Virtual IP (default: derived from the endpoint id).
        #[arg(long)]
        ip: Option<Ipv4Addr>,
        /// TUN device name (default: per profile, else `p2pvpn0`).
        #[arg(long)]
        tun: Option<String>,
        /// Topology role: `mesh`, `hub` or `spoke`.
        #[arg(long, default_value = "mesh")]
        role: TopologyRole,
        /// Dial peers only on demand and disconnect idle ones.
        #[arg(long)]
        lazy: bool,
        /// Hub only: forward traffic between spokes.
        #[arg(long)]
        forward_spokes: bool,
        #[arg(long, default_value_t = DEFAULT_MTU)]
        mtu: u16,
        #[arg(long)]
        hostname: Option<String>,
        /// Custom relay URL (repeatable); default: n0 public relays.
        #[arg(long = "relay")]
        relays: Vec<String>,
        /// Disable LAN mDNS discovery.
        #[arg(long)]
        no_mdns: bool,
        /// Overwrite an existing config.
        #[arg(long)]
        force: bool,
    },
    /// Join a network using an invite token.
    Join {
        token: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        ip: Option<Ipv4Addr>,
        /// TUN device name (default: per profile, else `p2pvpn0`).
        #[arg(long)]
        tun: Option<String>,
        /// Override the topology role chosen by the invite (`spoke` for hub invites).
        #[arg(long)]
        role: Option<TopologyRole>,
        /// Dial peers only on demand and disconnect idle ones.
        #[arg(long)]
        lazy: bool,
        #[arg(long, default_value_t = DEFAULT_MTU)]
        mtu: u16,
        #[arg(long)]
        hostname: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Prepare a persistent profile noninteractively, without printing an invite.
    Provision(provision::Options),
    /// Bring the VPN up (needs root / CAP_NET_ADMIN). Repeat `--config` to run several
    /// networks in one process.
    Up {
        #[arg(long = "config")]
        configs: Vec<PathBuf>,
        /// Control socket per `--config`, in the same order (repeatable).
        #[arg(long = "control-sock")]
        control_socks: Vec<PathBuf>,
    },
    /// Print an invite token (live from the daemon if running, else from disk).
    Invite {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Show the running daemon's status.
    Status {
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Block until the daemon is up and peers are connected (exit 1 on timeout).
    Wait {
        /// Minimum number of connected peers.
        #[arg(long, default_value_t = 0)]
        peers: usize,
        /// Specific peer (hostname, virtual IP or endpoint ID) that must be connected; repeatable.
        #[arg(long = "peer")]
        named: Vec<String>,
        /// Also require the listed/counted peers to use a direct (non-relay) path.
        #[arg(long)]
        direct: bool,
        /// Seconds to wait.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Read and edit config.toml settings without a UI.
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
    /// List, add, remove, and approve/deny peers.
    Peer {
        #[command(subcommand)]
        action: PeerCommand,
    },
    /// Configure the inbound L3/L4 port firewall (live-reloaded if daemon is running).
    Firewall {
        #[command(subcommand)]
        action: FirewallCommand,
    },
    Ui {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
        /// Start minimized in the system tray.
        #[arg(long)]
        minimized: bool,
        /// Optional `dpvn:<ticket>` invite URI to open directly in the Join tab.
        uri: Option<String>,
    },
    /// Open the terminal UI (TUI) for headless server configuration and monitoring.
    Tui {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Manage the Linux systemd background service, tray autostart, and `dpvn:` URI handler.
    Service {
        #[command(subcommand)]
        action: ServiceCommand,
    },
    /// Hub-to-hub federation: tokens, merge requests and pipes.
    Hub {
        #[command(subcommand)]
        action: HubCommand,
    },
    /// List named network profiles and their paths.
    Profile {
        #[command(subcommand)]
        action: ProfileCommand,
    },
    /// Check GitHub Releases for a newer version of p2p-vpn.
    Update,
}

#[derive(Subcommand, Debug)]
pub enum HubCommand {
    /// Print this hub's federation token for another hub to merge with.
    Token {
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Ask the hub behind TOKEN to merge with this hub (it must accept).
    Merge {
        token: String,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Accept a pending merge request (endpoint ID prefix, network name or hostname).
    Accept {
        query: String,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Deny a pending merge request or refuse an existing hub.
    Deny {
        query: String,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Unmerge a hub: drain existing flows gracefully, or cut immediately with --force.
    Unmerge {
        query: String,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Show hub pipes and pending merge requests.
    Status {
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProfileCommand {
    /// List profiles with network, role, subnet and paths.
    List,
    /// Print a profile's config path, control socket and TUN name.
    Path { name: String },
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommand {
    /// Print the resolved config file path.
    Path {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Print every setting (secrets redacted unless --reveal-secrets).
    Show {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        reveal_secrets: bool,
    },
    /// List editable keys with type and description.
    Keys,
    /// Print one setting.
    Get {
        key: String,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Set one or more settings atomically: `KEY=VALUE ...`. Applies on daemon restart.
    Set {
        #[arg(required = true, value_name = "KEY=VALUE")]
        pairs: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Reset settings to their defaults.
    Unset {
        #[arg(required = true)]
        keys: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum PeerCommand {
    /// Static peers from config.toml plus peers cached from earlier sessions,
    /// with live state when the daemon is running.
    List {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Add or update a static peer.
    Add {
        endpoint_id: String,
        #[arg(long)]
        ip: Option<Ipv4Addr>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long = "relay")]
        relays: Vec<String>,
        #[arg(long = "addr")]
        addrs: Vec<SocketAddr>,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Remove a static peer by endpoint ID, hostname or virtual IP.
    Remove {
        peer: String,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// List pending connection requests awaiting local approval.
    Requests {
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Approve a pending or known peer by endpoint ID (or prefix), hostname, or virtual IP.
    Approve {
        peer: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Deny/block a peer (disconnects immediately if online).
    Deny {
        peer: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Remove a peer from both approved and denied lists.
    Revoke {
        peer: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Enable or disable manual approval for unknown connecting peers (live + saved to config).
    Approval {
        /// `on`/`true` to require approval, `off`/`false` to auto-accept network members.
        mode: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum FirewallCommand {
    /// Show current firewall state and ordered rules.
    Status {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Enable the inbound port firewall (and optionally set default policy / ICMP).
    Enable {
        /// Default policy when no rule matches (`deny` or `allow`).
        #[arg(long = "default")]
        default_policy: Option<String>,
        /// Whether inbound ICMP (ping) is allowed (`true` or `false`).
        #[arg(long)]
        allow_icmp: Option<bool>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Disable the inbound port firewall.
    Disable {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Add an `allow` rule (e.g. `p2p-vpn firewall allow tcp 22 --comment SSH`).
    Allow {
        /// Protocol: `tcp`, `udp`, `icmp`, or `any`.
        proto: String,
        /// Port or inclusive range (`22`, `8000-8100`, or `*`); omit for `icmp`/`any`.
        ports: Option<String>,
        /// Optional peer filter (virtual IP or endpoint ID prefix).
        #[arg(long)]
        peer: Option<String>,
        /// Optional note.
        #[arg(long, default_value = "")]
        comment: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Add a `deny` rule (e.g. `p2p-vpn firewall deny tcp 8080`).
    Deny {
        /// Protocol: `tcp`, `udp`, `icmp`, or `any`.
        proto: String,
        /// Port or inclusive range (`22`, `8000-8100`, or `*`).
        ports: Option<String>,
        /// Optional peer filter (virtual IP or endpoint ID prefix).
        #[arg(long)]
        peer: Option<String>,
        /// Optional note.
        #[arg(long, default_value = "")]
        comment: String,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Delete a rule by its 1-based index from `p2p-vpn firewall status`.
    Remove {
        index: usize,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
    /// Remove all firewall rules.
    Clear {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
    },
}
#[derive(Subcommand, Debug)]
pub enum ServiceCommand {
    /// Install and enable the Linux systemd daemon service (plus tray autostart and `dpvn:` links).
    Install {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        control_sock: Option<PathBuf>,
        /// Do not start the daemon immediately after enabling.
        #[arg(long)]
        no_start: bool,
        /// Skip enabling desktop tray autostart and `dpvn:` URI registration.
        #[arg(long)]
        no_tray: bool,
        /// Internal: explicit executable path forwarded across `pkexec`.
        #[arg(long, hide = true)]
        exe: Option<PathBuf>,
        /// Internal: explicit socket owner UID forwarded across `pkexec`.
        #[arg(long, hide = true)]
        uid: Option<u32>,
        /// Internal: explicit socket owner GID forwarded across `pkexec`.
        #[arg(long, hide = true)]
        gid: Option<u32>,
    },
    /// Stop, disable, and remove the Linux systemd service (and tray autostart).
    Uninstall {
        /// Keep the desktop tray autostart entry.
        #[arg(long)]
        no_tray: bool,
    },
    /// Start `p2p-vpn.service`.
    Start,
    /// Stop `p2p-vpn.service`.
    Stop,
    /// Restart `p2p-vpn.service`.
    Restart,
    /// Show Linux service, tray autostart, and `dpvn:` link registration status.
    Status,
    /// Register the `dpvn:` URI scheme handler and desktop entry for the current user.
    RegisterUri,
}

pub async fn run(cli: Cli) -> Result<()> {
    let json = cli.json;
    let profile = cli.profile.as_deref();
    match cli.command {
        Command::Provision(options) => options.run(profile, json),
        Command::Init {
            config,
            name,
            subnet,
            ip,
            tun,
            role,
            lazy,
            forward_spokes,
            mtu,
            hostname,
            relays,
            no_mdns,
            force,
        } => {
            let path = resolve_cfg(config, profile)?;
            refuse_overwrite(&path, force)?;
            let sk = SecretKey::generate();
            let mut cfg = Config::new_network(
                &name,
                subnet.unwrap_or_else(random_subnet),
                &sk,
                rand::random(),
                NewConfigOpts {
                    ip,
                    tun_name: resolve_tun_name(tun, profile),
                    mtu,
                    hostname: hostname.unwrap_or_else(local_hostname),
                },
            )?;
            cfg.discovery.relays = relays;
            cfg.discovery.mdns = !no_mdns;
            cfg.topology.role = role;
            cfg.topology.lazy_connect = lazy;
            cfg.topology.forward_between_spokes = forward_spokes;
            cfg.validate()?;
            cfg.save(&path)?;
            let sync = sync_running_daemon_after_config_write(
                &path,
                profile,
                &sk.public().to_string(),
            )
            .await;
            let token = offline_invite(&cfg, &[])?.encode()?;
            if json {
                let mut out = serde_json::json!({
                    "network": cfg.network.name,
                    "subnet": cfg.network.subnet,
                    "config": path,
                    "ip": cfg.interface.ip,
                    "endpoint_id": sk.public().to_string(),
                    "role": cfg.topology.role,
                    "lazy_connect": cfg.topology.lazy_connect,
                    "invite": token,
                });
                apply_sync_json(&mut out, sync);
                return print_json(&out);
            }
            println!(
                "Created network {:?} ({})",
                cfg.network.name, cfg.network.subnet
            );
            println!("Role:        {}", cfg.topology.role);
            println!("Config:      {}", path.display());
            println!("Virtual IP:  {}", cfg.interface.ip);
            println!("Endpoint ID: {}", sk.public());
            println!("Invite:      {token}");
            report_sync_human(&path, profile, sync);
            Ok(())
        }
        Command::Join {
            token,
            config,
            ip,
            tun,
            role,
            lazy,
            mtu,
            hostname,
            force,
        } => {
            let path = resolve_cfg(config, profile)?;
            refuse_overwrite(&path, force)?;
            let invite = InvitePayload::decode(&token)?;
            let sk = SecretKey::generate();
            let mut cfg = Config::from_invite(
                &invite,
                &sk,
                NewConfigOpts {
                    ip,
                    tun_name: resolve_tun_name(tun, profile),
                    mtu,
                    hostname: hostname.unwrap_or_else(local_hostname),
                },
            )?;
            if let Some(role) = role {
                cfg.topology.role = role;
            }
            cfg.topology.lazy_connect |= lazy;
            cfg.validate()?;
            cfg.save(&path)?;
            let sync = sync_running_daemon_after_config_write(
                &path,
                profile,
                &sk.public().to_string(),
            )
            .await;
            if json {
                let mut out = serde_json::json!({
                    "network": cfg.network.name,
                    "subnet": cfg.network.subnet,
                    "config": path,
                    "ip": cfg.interface.ip,
                    "endpoint_id": sk.public().to_string(),
                    "bootstrap_peers": cfg.peers.len(),
                    "role": cfg.topology.role,
                    "lazy_connect": cfg.topology.lazy_connect,
                });
                apply_sync_json(&mut out, sync);
                return print_json(&out);
            }
            println!(
                "Joined network {:?} ({}) with {} bootstrap peer(s)",
                cfg.network.name,
                cfg.network.subnet,
                cfg.peers.len()
            );
            println!("Config:      {}", path.display());
            println!("Virtual IP:  {}", cfg.interface.ip);
            println!("Role:        {}", cfg.topology.role);
            println!("Endpoint ID: {}", sk.public());
            report_sync_human(&path, profile, sync);
            Ok(())
        }
        Command::Up {
            configs,
            control_socks,
        } => up_many(up_pairs(configs, control_socks, profile)?).await,
        Command::Invite {
            config,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let emit = |token: String, live: bool, mismatch: Option<p2p_vpn::mesh::ConfigMismatch>| {
                if json {
                    let mut obj = serde_json::json!({ "invite": token, "live": live });
                    if let Some(m) = mismatch {
                        obj["config_mismatch"] = serde_json::json!(m);
                    }
                    print_json(&obj)
                } else {
                    if let Some(m) = mismatch {
                        eprintln!(
                            "warning: live daemon identity differs from on-disk config {} ({}); restart the daemon/service to apply changes",
                            m.config_path.display(),
                            m.reason
                        );
                    }
                    println!("{token}");
                    Ok(())
                }
            };
            if sock_exists(&sock) {
                match request(&sock, &IpcRequest::Invite).await {
                    Ok(IpcResponse::Invite { token }) => {
                        let mismatch = match request(&sock, &IpcRequest::Status).await {
                            Ok(IpcResponse::Status(st)) => st.config_mismatch,
                            _ => None,
                        };
                        return emit(token, true, mismatch);
                    }
                    Ok(IpcResponse::Error { message }) => bail!("daemon: {message}"),
                    Ok(_) => bail!("unexpected daemon response"),
                    Err(e) => eprintln!("daemon not reachable ({e}); building offline invite"),
                }
            }
            let path = resolve_cfg(config, profile)?;
            let cfg = Config::load(&path)?;
            let persisted = PeerStateStore::for_config(&path).load();
            emit(offline_invite(&cfg, &persisted)?.encode()?, false, None)
        }
        Command::Status { control_sock } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let status = fetch_status(&sock).await?;
            if json {
                print_json(&status)
            } else {
                print_status(&status);
                Ok(())
            }
        }
        Command::Wait {
            peers,
            named,
            direct,
            timeout,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            wait_for(&sock, peers, &named, direct, timeout, json).await
        }
        Command::Config { action } => run_config(action, profile, json),
        Command::Peer { action } => run_peer(action, profile, json).await,
        Command::Firewall { action } => run_firewall(action, profile, json).await,
        Command::Ui { .. } | Command::Tui { .. } => {
            unreachable!("ui/tui command is dispatched on the main thread")
        }
        Command::Service { action } => run_service(action, profile, json),
        Command::Hub { action } => run_hub(action, profile, json).await,
        Command::Profile { action } => run_profile(action, json),
        Command::Update => {
            let info = p2p_vpn::update::check_for_update().await?;
            if json {
                return print_json(&info);
            }
            if info.update_available {
                println!(
                    "Update available: v{} (current: v{})",
                    info.latest_version, info.current_version
                );
                println!("Download: {}", info.release_url);
            } else {
                println!("p2p-vpn v{} is up to date.", info.current_version);
            }
            Ok(())
        }
    }
}

/// Config path: explicit `--config`, else the `--profile` config, else the default.
fn resolve_cfg(explicit: Option<PathBuf>, profile: Option<&str>) -> Result<PathBuf> {
    Ok(match (explicit, profile) {
        (Some(p), _) => p,
        (None, Some(name)) => profile_config_path(name)?,
        (None, None) => default_config_path(),
    })
}

/// Socket a client command talks to.
fn resolve_client_sock(explicit: Option<PathBuf>, profile: Option<&str>) -> Result<PathBuf> {
    Ok(match (explicit, profile) {
        (Some(p), _) => p,
        (None, Some(name)) => profile_client_socket_path(name)?,
        (None, None) => client_control_socket_path(),
    })
}

/// Socket the daemon (`up`) binds.
fn resolve_daemon_sock(explicit: Option<PathBuf>, profile: Option<&str>) -> Result<PathBuf> {
    Ok(match (explicit, profile) {
        (Some(p), _) => p,
        (None, Some(name)) => profile_control_socket_path(name)?,
        (None, None) => default_control_socket_path(),
    })
}

fn resolve_tun_name(explicit: Option<String>, profile: Option<&str>) -> String {
    match (explicit, profile) {
        (Some(t), _) => t,
        (None, Some(name)) => profile_tun_name(name),
        (None, None) => DEFAULT_TUN_NAME.to_string(),
    }
}

/// Pairs each `up --config` with its control socket. One (or no) config uses the
/// profile/default socket; several configs without `--control-sock` get a socket
/// named after each config's file stem.
fn up_pairs(
    configs: Vec<PathBuf>,
    socks: Vec<PathBuf>,
    profile: Option<&str>,
) -> Result<Vec<(PathBuf, PathBuf)>> {
    if configs.len() <= 1 {
        if socks.len() > 1 {
            bail!("{} --control-sock values for one config", socks.len());
        }
        let cfg = resolve_cfg(configs.into_iter().next(), profile)?;
        let sock = resolve_daemon_sock(socks.into_iter().next(), profile)?;
        return Ok(vec![(cfg, sock)]);
    }
    if !socks.is_empty() {
        if socks.len() != configs.len() {
            bail!(
                "got {} --config but {} --control-sock values; pass one socket per config or none",
                configs.len(),
                socks.len()
            );
        }
        return Ok(configs.into_iter().zip(socks).collect());
    }
    configs
        .into_iter()
        .map(|cfg| {
            let stem = cfg
                .file_stem()
                .and_then(|s| s.to_str())
                .with_context(|| format!("config {} has no usable file name", cfg.display()))?;
            let sock = profile_control_socket_path(stem)
                .with_context(|| format!("deriving control socket for {}", cfg.display()))?;
            Ok((cfg, sock))
        })
        .collect()
}

fn print_json(v: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

async fn fetch_status(sock: &Path) -> Result<DaemonStatus> {
    match request(sock, &IpcRequest::Status).await {
        Ok(IpcResponse::Status(s)) => Ok(s),
        Ok(IpcResponse::Error { message }) => bail!("daemon: {message}"),
        Ok(_) => bail!("unexpected daemon response"),
        Err(e) => bail!("is the daemon running? ({e})"),
    }
}

fn peer_matches(p: &PeerStatus, query: &str) -> bool {
    p.hostname == query
        || p.endpoint_id.starts_with(query)
        || p.ip.is_some_and(|ip| ip.to_string() == query)
}

fn peer_ready(p: &PeerStatus, direct: bool) -> bool {
    p.state == "connected" && (!direct || p.path.as_deref().is_some_and(|x| x.starts_with("direct")))
}

/// Polls the daemon until the peer conditions hold; errors (exit 1) on timeout.
async fn wait_for(
    sock: &Path,
    min_peers: usize,
    named: &[String],
    direct: bool,
    timeout_secs: u64,
    json: bool,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    let mut last;
    loop {
        match fetch_status(sock).await {
            Ok(s) => {
                let ready = s.peers.iter().filter(|p| peer_ready(p, direct)).count();
                let missing: Vec<&str> = named
                    .iter()
                    .filter(|q| !s.peers.iter().any(|p| peer_matches(p, q) && peer_ready(p, direct)))
                    .map(String::as_str)
                    .collect();
                if ready >= min_peers && missing.is_empty() {
                    return if json {
                        print_json(&s)
                    } else {
                        println!("ready: {ready} peer(s) connected");
                        Ok(())
                    };
                }
                last = if missing.is_empty() {
                    format!("{ready}/{min_peers} peers connected")
                } else {
                    format!("waiting for {}", missing.join(", "))
                };
            }
            Err(e) => last = e.to_string(),
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out after {timeout_secs}s: {last}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

fn run_config(action: ConfigCommand, profile: Option<&str>, json: bool) -> Result<()> {
    match action {
        ConfigCommand::Path { config } => {
            let path = resolve_cfg(config, profile)?;
            if json {
                print_json(&serde_json::json!({ "config": path, "exists": path.exists() }))
            } else {
                println!("{}", path.display());
                Ok(())
            }
        }
        ConfigCommand::Keys => {
            if json {
                let keys: Vec<_> = ConfigKey::ALL
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "key": k.name(),
                            "type": k.kind(),
                            "writable": k.writable(),
                            "description": k.description(),
                        })
                    })
                    .collect();
                return print_json(&keys);
            }
            for k in ConfigKey::ALL {
                println!(
                    "{:<26} {:<10} {}{}",
                    k.name(),
                    k.kind(),
                    k.description(),
                    if k.writable() { "" } else { " [read-only]" }
                );
            }
            Ok(())
        }
        ConfigCommand::Show {
            config,
            reveal_secrets,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            if json {
                let mut out = serde_json::Map::new();
                for k in ConfigKey::ALL {
                    out.insert(k.name().into(), k.get(&cfg)?);
                }
                out.insert("peers".into(), serde_json::to_value(&cfg.peers)?);
                if reveal_secrets {
                    out.insert("network.secret_key_hex".into(), cfg.network.secret_key_hex.into());
                    out.insert(
                        "network.network_secret_hex".into(),
                        cfg.network.network_secret_hex.into(),
                    );
                }
                return print_json(&out);
            }
            if !reveal_secrets {
                cfg.network.secret_key_hex = "<redacted>".into();
                cfg.network.network_secret_hex = "<redacted>".into();
            }
            print!("{}", toml::to_string_pretty(&cfg)?);
            Ok(())
        }
        ConfigCommand::Get { key, config } => {
            let key = ConfigKey::parse(&key)?;
            let cfg = Config::load(&resolve_cfg(config, profile)?)?;
            let v = key.get(&cfg)?;
            if json {
                return print_json(&serde_json::json!({ key.name(): v }));
            }
            match v {
                serde_json::Value::String(s) => println!("{s}"),
                serde_json::Value::Null => println!(),
                serde_json::Value::Array(a) => {
                    let items: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
                    println!("{}", items.join(","));
                }
                other => println!("{other}"),
            }
            Ok(())
        }
        ConfigCommand::Set { pairs, config } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            let mut keys = Vec::with_capacity(pairs.len());
            for pair in &pairs {
                let (k, v) = pair
                    .split_once('=')
                    .with_context(|| format!("expected KEY=VALUE, got {pair:?}"))?;
                let key = ConfigKey::parse(k)?;
                key.set(&mut cfg, v)?;
                keys.push(key);
            }
            save_edited(&path, &cfg, &keys, json)
        }
        ConfigCommand::Unset { keys, config } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            let keys = keys
                .iter()
                .map(|k| ConfigKey::parse(k))
                .collect::<Result<Vec<_>, _>>()?;
            for k in &keys {
                k.reset(&mut cfg)?;
            }
            save_edited(&path, &cfg, &keys, json)
        }
    }
}

/// Validates and saves (all-or-nothing); changes apply when the daemon restarts.
fn save_edited(path: &Path, cfg: &Config, keys: &[ConfigKey], json: bool) -> Result<()> {
    cfg.validate()?;
    cfg.save(path)?;
    if json {
        let mut changed = serde_json::Map::new();
        for k in keys {
            changed.insert(k.name().into(), k.get(cfg)?);
        }
        return print_json(&serde_json::json!({
            "config": path,
            "changed": changed,
            "restart_required": true,
        }));
    }
    for k in keys {
        println!("{} = {}", k.name(), k.get(cfg)?);
    }
    println!(
        "Saved {}. Restart the daemon to apply (p2p-vpn service restart).",
        path.display()
    );
    Ok(())
}

async fn run_peer(action: PeerCommand, profile: Option<&str>, json: bool) -> Result<()> {
    match action {
        PeerCommand::List {
            config,
            control_sock,
        } => {
            let path = resolve_cfg(config, profile)?;
            let cfg = Config::load(&path)?;
            let cached = PeerStateStore::for_config(&path).load();
            let sock = resolve_client_sock(control_sock, profile)?;
            let live = if sock_exists(&sock) {
                fetch_status(&sock).await.ok()
            } else {
                None
            };
            let live_of = |id: &str| {
                live.as_ref()
                    .and_then(|s| s.peers.iter().find(|p| p.endpoint_id == id))
            };
            let mut rows = Vec::new();
            for p in &cfg.peers {
                let l = live_of(&p.endpoint_id);
                rows.push(serde_json::json!({
                    "endpoint_id": p.endpoint_id,
                    "hostname": p.hostname.clone().or_else(|| l.map(|l| l.hostname.clone())),
                    "ip": p.ip.or_else(|| l.and_then(|l| l.ip)),
                    "source": "static",
                    "relay_urls": p.relay_urls,
                    "direct_addrs": p.direct_addrs,
                    "state": l.map(|l| l.state.clone()),
                    "path": l.and_then(|l| l.path.clone()),
                }));
            }
            for p in cached
                .iter()
                .filter(|c| !cfg.peers.iter().any(|s| s.endpoint_id == c.endpoint_id))
            {
                let l = live_of(&p.endpoint_id);
                rows.push(serde_json::json!({
                    "endpoint_id": p.endpoint_id,
                    "hostname": p.hostname,
                    "ip": p.virtual_ip,
                    "source": "cached",
                    "relay_urls": p.relay_urls,
                    "direct_addrs": p.direct_addrs,
                    "state": l.map(|l| l.state.clone()),
                    "path": l.and_then(|l| l.path.clone()),
                }));
            }
            if json {
                return print_json(&rows);
            }
            if rows.is_empty() {
                println!("(no peers)");
            }
            for r in &rows {
                let s = |k: &str| match &r[k] {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Null => "-".into(),
                    v => v.to_string(),
                };
                println!(
                    "{:<16} {:<15} {:<7} {:<12} {}",
                    s("hostname"),
                    s("ip"),
                    s("source"),
                    s("state"),
                    s("endpoint_id")
                );
            }
            Ok(())
        }
        PeerCommand::Add {
            endpoint_id,
            ip,
            name,
            relays,
            addrs,
            config,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            let id = parse_endpoint_id(&endpoint_id)?;
            if id == cfg.secret_key()?.public() {
                bail!("refusing to add this device as its own peer");
            }
            if let Some(ip) = ip {
                if !is_assignable(ip, cfg.network.subnet) {
                    bail!("{ip} is not a host address of {}", cfg.network.subnet);
                }
                if ip == cfg.interface.ip {
                    bail!("{ip} is this device's own address");
                }
            }
            let peer = StaticPeerConfig {
                endpoint_id: id.to_string(),
                ip,
                hostname: name.map(|n| sanitize_hostname(&n)),
                relay_urls: relays,
                direct_addrs: addrs,
            };
            cfg.upsert_peer(peer.clone());
            cfg.validate()?;
            cfg.save(&path)?;
            if json {
                return print_json(&serde_json::json!({ "config": path, "saved": peer }));
            }
            println!("Saved peer {id} to {}", path.display());
            Ok(())
        }
        PeerCommand::Remove { peer, config } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            let q = peer.trim();
            let hits: Vec<String> = cfg
                .peers
                .iter()
                .filter(|p| {
                    p.endpoint_id.starts_with(q)
                        || p.hostname.as_deref() == Some(q)
                        || p.ip.is_some_and(|ip| ip.to_string() == q)
                })
                .map(|p| p.endpoint_id.clone())
                .collect();
            let id = match hits.as_slice() {
                [one] => one.clone(),
                [] => bail!("no static peer matches {q:?}"),
                _ => bail!("{q:?} matches {} peers; use the full endpoint ID", hits.len()),
            };
            cfg.peers.retain(|p| p.endpoint_id != id);
            cfg.validate()?;
            cfg.save(&path)?;
            if json {
                return print_json(&serde_json::json!({ "config": path, "removed": id }));
            }
            println!("Removed peer {id} from {}", path.display());
            Ok(())
        }
        PeerCommand::Requests { control_sock } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let st = fetch_status(&sock).await?;
            if json {
                return print_json(&st.security.pending_peers);
            }
            if st.security.pending_peers.is_empty() {
                println!(
                    "(no pending connection requests; approval mode is {})",
                    if st.security.require_approval { "on" } else { "off" }
                );
                return Ok(());
            }
            println!("{:<18} {:<15} {:<24} ENDPOINT", "HOSTNAME", "IP", "REMOTE");
            for p in &st.security.pending_peers {
                println!(
                    "{:<18} {:<15} {:<24} {}",
                    if p.hostname.is_empty() { "-" } else { &p.hostname },
                    p.ip,
                    p.remote_addr.as_deref().unwrap_or("-"),
                    p.endpoint_id
                );
            }
            Ok(())
        }
        PeerCommand::Approve {
            peer,
            config,
            control_sock,
        } => run_peer_access_decision(peer, config, control_sock, profile, "approve", json).await,
        PeerCommand::Deny {
            peer,
            config,
            control_sock,
        } => run_peer_access_decision(peer, config, control_sock, profile, "deny", json).await,
        PeerCommand::Revoke {
            peer,
            config,
            control_sock,
        } => run_peer_access_decision(peer, config, control_sock, profile, "revoke", json).await,
        PeerCommand::Approval {
            mode,
            config,
            control_sock,
        } => {
            let require = match mode.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" | "1" => true,
                "off" | "false" | "no" | "0" => false,
                other => bail!("invalid approval mode {other:?}: expected on/off or true/false"),
            };
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            cfg.security.require_approval = require;
            cfg.validate()?;
            cfg.save(&path)?;
            let sock = resolve_client_sock(control_sock, profile)?;
            let live_applied = if sock_exists(&sock) {
                matches!(
                    request(&sock, &IpcRequest::SetRequireApproval { require_approval: require }).await,
                    Ok(IpcResponse::Ok { .. })
                )
            } else {
                false
            };
            if json {
                return print_json(&serde_json::json!({
                    "config": path,
                    "require_approval": require,
                    "live_applied": live_applied,
                }));
            }
            println!(
                "Connection approval: {} (saved to {}{})",
                if require { "enabled" } else { "disabled" },
                path.display(),
                if live_applied { ", applied live" } else { "" }
            );
            Ok(())
        }
    }
}

async fn run_peer_access_decision(
    query: String,
    config: Option<PathBuf>,
    control_sock: Option<PathBuf>,
    profile: Option<&str>,
    op: &str,
    json: bool,
) -> Result<()> {
    let sock = resolve_client_sock(control_sock, profile)?;
    let live_status = if sock_exists(&sock) {
        fetch_status(&sock).await.ok()
    } else {
        None
    };
    let path = resolve_cfg(config, profile)?;
    let cfg = Config::load(&path).ok();
    let q = query.trim();
    let id = resolve_peer_id_for_access(q, live_status.as_ref(), cfg.as_ref(), &path)?;

    let live_applied = if live_status.is_some() {
        let req = match op {
            "approve" => IpcRequest::ApprovePeer { endpoint_id: id.clone() },
            "deny" => IpcRequest::DenyPeer { endpoint_id: id.clone() },
            _ => IpcRequest::RevokePeer { endpoint_id: id.clone() },
        };
        match request(&sock, &req).await {
            Ok(IpcResponse::Ok { .. }) => true,
            Ok(IpcResponse::Error { message }) => bail!("daemon: {message}"),
            Ok(_) => bail!("unexpected daemon response"),
            Err(e) => bail!("sending {op} to daemon: {e}"),
        }
    } else {
        // Daemon offline: update access.json directly.
        let store = AccessStore::for_config(&path);
        let mut state = store.load();
        match op {
            "approve" => {
                state.denied.retain(|x| x != &id);
                if !state.approved.contains(&id) {
                    state.approved.push(id.clone());
                }
            }
            "deny" => {
                state.approved.retain(|x| x != &id);
                if !state.denied.contains(&id) {
                    state.denied.push(id.clone());
                }
            }
            _ => {
                state.approved.retain(|x| x != &id);
                state.denied.retain(|x| x != &id);
            }
        }
        store.save(&state)?;
        false
    };
    if json {
        return print_json(&serde_json::json!({
            "action": op,
            "endpoint_id": id,
            "live_applied": live_applied,
        }));
    }
    println!(
        "Peer {id}: {op}d{}",
        if live_applied { " (applied live)" } else { " (saved for next start)" }
    );
    Ok(())
}

fn resolve_peer_id_for_access(
    q: &str,
    live: Option<&DaemonStatus>,
    cfg: Option<&Config>,
    config_path: &Path,
) -> Result<String> {
    if let Ok(parsed) = parse_endpoint_id(q) {
        return Ok(parsed.to_string());
    }
    let mut hits: Vec<String> = Vec::new();
    let mut push_uniq = |id: String| {
        if !hits.contains(&id) {
            hits.push(id);
        }
    };
    if let Some(st) = live {
        for p in &st.security.pending_peers {
            if p.endpoint_id.starts_with(q)
                || p.hostname == q
                || p.ip.to_string() == q
            {
                push_uniq(p.endpoint_id.clone());
            }
        }
        for p in &st.peers {
            if peer_matches(p, q) {
                push_uniq(p.endpoint_id.clone());
            }
        }
        for id in st
            .security
            .approved_peers
            .iter()
            .chain(&st.security.denied_peers)
        {
            if id.starts_with(q) {
                push_uniq(id.clone());
            }
        }
    }
    if let Some(c) = cfg {
        for p in &c.peers {
            if p.endpoint_id.starts_with(q)
                || p.hostname.as_deref() == Some(q)
                || p.ip.is_some_and(|ip| ip.to_string() == q)
            {
                push_uniq(p.endpoint_id.clone());
            }
        }
    }
    let store = AccessStore::for_config(config_path).load();
    for id in store.approved.iter().chain(&store.denied) {
        if id.starts_with(q) {
            push_uniq(id.clone());
        }
    }
    match hits.as_slice() {
        [one] => Ok(one.clone()),
        [] => bail!("no peer matches {q:?}; pass the full endpoint ID"),
        _ => bail!("{q:?} matches {} peers; pass a longer endpoint ID prefix", hits.len()),
    }
}

async fn run_firewall(action: FirewallCommand, profile: Option<&str>, json: bool) -> Result<()> {
    match action {
        FirewallCommand::Status {
            config,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let live = if sock_exists(&sock) {
                fetch_status(&sock).await.ok()
            } else {
                None
            };
            let (fw, source) = if let Some(st) = live {
                (st.security.firewall, "live")
            } else {
                let path = resolve_cfg(config, profile)?;
                (Config::load(&path)?.security.firewall, "config")
            };
            if json {
                return print_json(&serde_json::json!({
                    "source": source,
                    "firewall": fw,
                }));
            }
            println!(
                "Firewall:       {} ({})",
                if fw.enabled { "enabled" } else { "disabled" },
                source
            );
            println!("Default policy: {}", fw.default_policy);
            println!("Allow ICMP:     {}", fw.allow_icmp);
            if fw.rules.is_empty() {
                println!("(no rules)");
            } else {
                println!();
                println!("{:<4} {:<6} {:<6} {:<12} {:<16} COMMENT", "#", "ACTION", "PROTO", "PORTS", "PEER");
                for (idx, r) in fw.rules.iter().enumerate() {
                    println!(
                        "{:<4} {:<6} {:<6} {:<12} {:<16} {}",
                        idx + 1,
                        r.action,
                        r.proto,
                        r.port_display(),
                        r.peer.as_deref().unwrap_or("*"),
                        r.comment
                    );
                }
            }
            Ok(())
        }
        FirewallCommand::Enable {
            default_policy,
            allow_icmp,
            config,
            control_sock,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            cfg.security.firewall.enabled = true;
            if let Some(dp) = default_policy {
                cfg.security.firewall.default_policy = dp.parse::<FirewallAction>()?;
            }
            if let Some(icmp) = allow_icmp {
                cfg.security.firewall.allow_icmp = icmp;
            }
            save_and_apply_firewall(&path, &cfg, control_sock, profile, json).await
        }
        FirewallCommand::Disable {
            config,
            control_sock,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            cfg.security.firewall.enabled = false;
            save_and_apply_firewall(&path, &cfg, control_sock, profile, json).await
        }
        FirewallCommand::Allow {
            proto,
            ports,
            peer,
            comment,
            config,
            control_sock,
        } => {
            add_firewall_rule(
                FirewallAction::Allow,
                proto,
                ports,
                peer,
                comment,
                config,
                control_sock,
                profile,
                json,
            )
            .await
        }
        FirewallCommand::Deny {
            proto,
            ports,
            peer,
            comment,
            config,
            control_sock,
        } => {
            add_firewall_rule(
                FirewallAction::Deny,
                proto,
                ports,
                peer,
                comment,
                config,
                control_sock,
                profile,
                json,
            )
            .await
        }
        FirewallCommand::Remove {
            index,
            config,
            control_sock,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            if index == 0 || index > cfg.security.firewall.rules.len() {
                bail!(
                    "rule index {index} out of range (1..={})",
                    cfg.security.firewall.rules.len()
                );
            }
            cfg.security.firewall.rules.remove(index - 1);
            save_and_apply_firewall(&path, &cfg, control_sock, profile, json).await
        }
        FirewallCommand::Clear {
            config,
            control_sock,
        } => {
            let path = resolve_cfg(config, profile)?;
            let mut cfg = Config::load(&path)?;
            cfg.security.firewall.rules.clear();
            save_and_apply_firewall(&path, &cfg, control_sock, profile, json).await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn add_firewall_rule(
    action: FirewallAction,
    proto_str: String,
    ports: Option<String>,
    peer: Option<String>,
    comment: String,
    config: Option<PathBuf>,
    control_sock: Option<PathBuf>,
    profile: Option<&str>,
    json: bool,
) -> Result<()> {
    let proto = proto_str.parse::<FirewallProto>()?;
    let (port_start, port_end) = match ports.as_deref() {
        Some(p) => FirewallRule::parse_ports(p)?,
        None => (0, 0),
    };
    let rule = FirewallRule {
        action,
        proto,
        port_start,
        port_end,
        peer,
        comment,
    }
    .normalized();
    rule.validate()?;
    let path = resolve_cfg(config, profile)?;
    let mut cfg = Config::load(&path)?;
    cfg.security.firewall.rules.push(rule);
    save_and_apply_firewall(&path, &cfg, control_sock, profile, json).await
}

async fn save_and_apply_firewall(
    path: &Path,
    cfg: &Config,
    control_sock: Option<PathBuf>,
    profile: Option<&str>,
    json: bool,
) -> Result<()> {
    cfg.validate()?;
    cfg.save(path)?;
    let sock = resolve_client_sock(control_sock, profile)?;
    let live_applied = if sock_exists(&sock) {
        match request(
            &sock,
            &IpcRequest::SetFirewall {
                firewall: cfg.security.firewall.clone(),
            },
        )
        .await
        {
            Ok(IpcResponse::Ok { .. }) => true,
            Ok(IpcResponse::Error { message }) => bail!("daemon: {message}"),
            Ok(_) => bail!("unexpected daemon response"),
            Err(_) => false,
        }
    } else {
        false
    };
    if json {
        return print_json(&serde_json::json!({
            "config": path,
            "firewall": cfg.security.firewall,
            "live_applied": live_applied,
        }));
    }
    let fw = &cfg.security.firewall;
    println!(
        "Firewall: {} (default {}, {} rule(s)) — saved to {}{}",
        if fw.enabled { "enabled" } else { "disabled" },
        fw.default_policy,
        fw.rules.len(),
        path.display(),
        if live_applied { ", applied live" } else { "" }
    );
    Ok(())
}

fn run_service(action: ServiceCommand, profile: Option<&str>, json: bool) -> Result<()> {
    match action {
        ServiceCommand::Install {
            config,
            control_sock,
            no_start,
            no_tray,
            exe,
            uid,
            gid,
        } => {
            let cfg = resolve_cfg(config, profile)?;
            if !cfg.exists() {
                bail!(
                    "config {} does not exist — run `p2p-vpn init` or `p2p-vpn join` first",
                    cfg.display()
                );
            }
            let sock = control_sock.unwrap_or_else(default_service_control_socket_path);
            service::install_systemd_service(
                &cfg,
                &sock,
                exe.as_deref(),
                uid,
                gid,
                !no_start,
            )?;
            if !no_tray {
                let _ = service::ensure_desktop_integration();
                let _ = service::set_tray_autostart(true);
            }
            println!("Installed and enabled {}", service::SYSTEMD_UNIT_NAME);
            Ok(())
        }
        ServiceCommand::Uninstall { no_tray } => {
            service::uninstall_systemd_service()?;
            if !no_tray {
                let _ = service::set_tray_autostart(false);
            }
            println!("Removed {}", service::SYSTEMD_UNIT_NAME);
            Ok(())
        }
        ServiceCommand::Start => {
            service::control_systemd_service(ServiceAction::Start)?;
            println!("Started {}", service::SYSTEMD_UNIT_NAME);
            Ok(())
        }
        ServiceCommand::Stop => {
            service::control_systemd_service(ServiceAction::Stop)?;
            println!("Stopped {}", service::SYSTEMD_UNIT_NAME);
            Ok(())
        }
        ServiceCommand::Restart => {
            service::control_systemd_service(ServiceAction::Restart)?;
            println!("Restarted {}", service::SYSTEMD_UNIT_NAME);
            Ok(())
        }
        ServiceCommand::Status => {
            let st = service::probe_status();
            if json {
                return print_json(&st);
            }
            println!(
                "systemd:        {}\nservice unit:   {} ({})\ntray autostart: {}\ndpvn: handler:  {}",
                if st.systemd_available { "available" } else { "unavailable" },
                if st.installed { "installed" } else { "not installed" },
                if st.active { "active" } else if st.enabled { "enabled, stopped" } else { "inactive" },
                if st.tray_autostart { "enabled" } else { "disabled" },
                if st.uri_handler_installed { "registered" } else { "not registered" },
            );
            Ok(())
        }
        ServiceCommand::RegisterUri => {
            service::ensure_desktop_integration()?;
            println!("Registered dpvn: URI handler");
            Ok(())
        }
    }
}

fn refuse_overwrite(path: &Path, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite)",
            path.display()
        );
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DaemonSyncOutcome {
    None,
    Restarted,
    RestartRequired { service_active: bool },
}

async fn sync_running_daemon_after_config_write(
    path: &Path,
    profile: Option<&str>,
    new_endpoint_id: &str,
) -> DaemonSyncOutcome {
    let daemon_mismatched = match resolve_client_sock(None, profile) {
        Ok(sock) if sock_exists(&sock) => match request(&sock, &IpcRequest::Status).await {
            Ok(IpcResponse::Status(st)) => {
                st.config_mismatch.is_some() || st.endpoint_id != new_endpoint_id
            }
            _ => false,
        },
        _ => false,
    };
    let service_active = match profile {
        None => service::probe_status().active,
        Some(_name) => {
            #[cfg(target_os = "linux")]
            {
                service::ProfileCommand::active(_name)
            }
            #[cfg(not(target_os = "linux"))]
            {
                false
            }
        }
    };
    if !daemon_mismatched && !service_active {
        return DaemonSyncOutcome::None;
    }
    if service_active && service::is_root() {
        let restarted = match profile {
            None => service::control_systemd_service(ServiceAction::Restart).is_ok(),
            Some(_name) => {
                #[cfg(target_os = "linux")]
                {
                    let sock = resolve_daemon_sock(None, Some(_name)).unwrap_or_default();
                    service::ProfileCommand::new(_name, ServiceAction::Restart, path, &sock)
                        .and_then(|cmd| {
                            cmd.run(service::Elevation::Pkexec)
                                .map_err(anyhow::Error::new)
                        })
                        .is_ok()
                }
                #[cfg(not(target_os = "linux"))]
                {
                    false
                }
            }
        };
        if restarted {
            return DaemonSyncOutcome::Restarted;
        }
    }
    DaemonSyncOutcome::RestartRequired { service_active }
}

fn apply_sync_json(out: &mut serde_json::Value, sync: DaemonSyncOutcome) {
    match sync {
        DaemonSyncOutcome::None => {}
        DaemonSyncOutcome::Restarted => {
            out["service_restarted"] = serde_json::Value::Bool(true);
        }
        DaemonSyncOutcome::RestartRequired { .. } => {
            out["restart_required"] = serde_json::Value::Bool(true);
        }
    }
}

fn report_sync_human(path: &Path, profile: Option<&str>, sync: DaemonSyncOutcome) {
    match sync {
        DaemonSyncOutcome::None => {}
        DaemonSyncOutcome::Restarted => {
            println!("Service:     restarted to apply new config");
        }
        DaemonSyncOutcome::RestartRequired { service_active } => {
            let hint = if service_active {
                match profile {
                    Some(name) => format!("sudo systemctl restart p2p-vpn@{name}"),
                    None => "sudo systemctl restart p2p-vpn (or `p2p-vpn service restart`)".into(),
                }
            } else {
                "restart the running `p2p-vpn up` process".into()
            };
            eprintln!(
                "warning: running daemon is still using the previous identity; {hint} to apply {}",
                path.display()
            );
        }
    }
}

fn sock_exists(sock: &Path) -> bool {
    if cfg!(unix) { sock.exists() } else { true }
}

/// A running network inside `up`.
struct UpMesh {
    mesh: Arc<MeshHandle>,
    ipc_task: tokio::task::JoinHandle<()>,
}

/// Runs every `(config, control socket)` network in this process until SIGINT/SIGTERM.
async fn up_many(pairs: Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let cfgs = pairs
        .iter()
        .map(|(p, _)| Config::load(p).with_context(|| format!("loading {}", p.display())))
        .collect::<Result<Vec<_>>>()?;
    for (i, a) in cfgs.iter().enumerate() {
        for (j, b) in cfgs.iter().enumerate().skip(i + 1) {
            let (pa, pb) = (pairs[i].0.display(), pairs[j].0.display());
            if a.interface.name == b.interface.name {
                bail!(
                    "{pa} and {pb} both use TUN device {:?}; set interface.name differently",
                    a.interface.name
                );
            }
            if subnets_overlap(a.network.subnet, b.network.subnet) {
                bail!(
                    "{pa} ({}) and {pb} ({}) have overlapping subnets",
                    a.network.subnet,
                    b.network.subnet
                );
            }
            if pairs[i].1 == pairs[j].1 {
                bail!(
                    "{pa} and {pb} share control socket {}",
                    pairs[i].1.display()
                );
            }
        }
    }

    let cancel = CancellationToken::new();
    let mut running = Vec::with_capacity(pairs.len());
    for ((path, sock), cfg) in pairs.iter().zip(cfgs) {
        match start_mesh(path, sock, cfg, &cancel).await {
            Ok(m) => running.push(m),
            Err(e) => {
                stop_all(running, &cancel).await;
                return Err(e.context(format!("starting {}", path.display())));
            }
        }
    }
    wait_for_signal().await;
    info!("shutting down");
    stop_all(running, &cancel).await;
    Ok(())
}

async fn start_mesh(
    config_path: &Path,
    sock: &Path,
    cfg: Config,
    cancel: &CancellationToken,
) -> Result<UpMesh> {
    let ipc = IpcServer::bind(sock)
        .await
        .with_context(|| format!("control socket {}", sock.display()))?;
    let (reader, writer, tun) = RealTun::create(&cfg.interface, cfg.network.subnet)
        .context("creating TUN device (are you root / do you have CAP_NET_ADMIN?)")?;
    let state = PeerStateStore::for_config(config_path).path().to_path_buf();
    let mesh = MeshNode::start(
        cfg.clone(),
        Some(state),
        reader,
        writer,
        MeshRuntimeOpts {
            tun: Some(tun),
            config_path: Some(config_path.to_path_buf()),
            ..Default::default()
        },
    )
    .await?;
    let mesh = Arc::new(mesh);
    let ipc_task = tokio::spawn(ipc.run(mesh.clone(), cancel.clone()));
    info!(
        network = %cfg.network.name,
        role = %cfg.topology.role,
        ip = %cfg.interface.ip,
        id = %mesh.endpoint_id(),
        control = %sock.display(),
        "p2p-vpn is up"
    );
    {
        let mesh = mesh.clone();
        let network = cfg.network.name;
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let relays: Vec<_> = mesh
                .status()
                .home_relays
                .into_iter()
                .filter(|r| r.connected)
                .map(|r| r.url)
                .collect();
            info!(%network, ?relays, "home relay");
        });
    }
    Ok(UpMesh { mesh, ipc_task })
}

/// Cancels the IPC servers and shuts every mesh down concurrently.
async fn stop_all(running: Vec<UpMesh>, cancel: &CancellationToken) {
    cancel.cancel();
    futures_util::future::join_all(running.into_iter().map(|m| async move {
        let _ = m.ipc_task.await;
        m.mesh.shutdown().await;
    }))
    .await;
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn human_bytes(n: u64) -> String {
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

fn print_status(s: &DaemonStatus) {
    if let Some(m) = &s.config_mismatch {
        println!(
            "WARNING:   on-disk config {} differs from running daemon ({}); restart the daemon/service to apply changes",
            m.config_path.display(),
            m.reason
        );
    }
    println!("Network:   {} ({})", s.network_name, s.subnet);
    println!(
        "Node:      {} {} [{}]",
        s.hostname, s.local_ip, s.endpoint_id
    );
    if let Some(t) = &s.tun {
        println!("Interface: {} mtu {} offload {}", t.name, t.mtu, t.offload);
    }
    let topo = &s.topology;
    let mut role = topo.role.to_string();
    if topo.lazy_connect {
        role.push_str(&format!(" (lazy, idle {}s)", topo.idle_disconnect_secs));
    }
    if topo.role == TopologyRole::Hub && topo.forward_between_spokes {
        role.push_str(", forward-spokes");
    }
    println!("Role:      {role}");
    if !topo.remote_subnets.is_empty() {
        let nets: Vec<String> = topo.remote_subnets.iter().map(|n| n.to_string()).collect();
        println!("Bridged:   {}", nets.join(", "));
    }
    let relays: Vec<String> = s
        .home_relays
        .iter()
        .map(|r| format!("{}{}", r.url, if r.connected { "" } else { " (down)" }))
        .collect();
    println!(
        "Relay:     {}",
        if relays.is_empty() {
            "-".into()
        } else {
            relays.join(", ")
        }
    );
    let addrs: Vec<String> = s.direct_addrs.iter().map(|a| a.to_string()).collect();
    println!(
        "Direct:    {}",
        if addrs.is_empty() {
            "-".into()
        } else {
            addrs.join(", ")
        }
    );
    let sec = &s.security;
    println!(
        "Security:  approval {}, firewall {}{}",
        if sec.require_approval { "on" } else { "off" },
        if sec.firewall.enabled {
            format!(
                "on (default {}, {} rule(s))",
                sec.firewall.default_policy,
                sec.firewall.rules.len()
            )
        } else {
            "off".into()
        },
        if sec.pending_peers.is_empty() {
            String::new()
        } else {
            format!(" — {} pending request(s)", sec.pending_peers.len())
        }
    );
    println!();
    let mut rows = vec![
        [
            "HOSTNAME", "IP", "ENDPOINT", "STATE", "PATH", "RTT", "TX", "RX", "DROPS",
        ]
        .map(String::from),
    ];
    for p in &s.peers {
        let c = &p.counters;
        rows.push([
            if p.hostname.is_empty() {
                "-".into()
            } else {
                p.hostname.clone()
            },
            p.ip.map_or("-".into(), |ip| ip.to_string()),
            p.endpoint_id.chars().take(10).collect(),
            p.state.clone(),
            p.path.clone().unwrap_or_else(|| "-".into()),
            p.rtt_ms.map_or("-".into(), |r| format!("{r:.1}ms")),
            human_bytes(c.tx_bytes),
            human_bytes(c.rx_bytes),
            (c.tx_dropped + c.rx_dropped + c.spoofed_drops + c.firewall_drops).to_string(),
        ]);
    }
    let mut widths = [0usize; 9];
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    for row in &rows {
        let line: Vec<String> = row
            .iter()
            .zip(widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        println!("{}", line.join("  ").trim_end());
    }
    if s.peers.is_empty() {
        println!("(no peers yet)");
    }
    if !s.security.pending_peers.is_empty() {
        println!();
        println!("Pending connection requests:");
        for p in &s.security.pending_peers {
            println!(
                "  {} ({}) [{}] — run `p2p-vpn peer approve {}` or `deny`",
                if p.hostname.is_empty() { "-" } else { &p.hostname },
                p.ip,
                p.endpoint_id.chars().take(12).collect::<String>(),
                p.endpoint_id.chars().take(12).collect::<String>()
            );
        }
    }
    let fed = &s.federation;
    if !fed.pipes.is_empty() {
        println!();
        println!("Hub pipes:");
        for p in &fed.pipes {
            println!(
                "  {} {} ({}) [{}] {} — {} flow(s)",
                if p.network_name.is_empty() { "-" } else { &p.network_name },
                p.remote_subnet,
                if p.hostname.is_empty() { "-" } else { &p.hostname },
                p.endpoint_id.chars().take(12).collect::<String>(),
                pipe_state_label(p.state, p.drain_elapsed_secs),
                p.active_flows
            );
        }
    }
    if !fed.pending_merges.is_empty() {
        println!();
        println!("Pending merges:");
        for m in &fed.pending_merges {
            let id: String = m.endpoint_id.chars().take(12).collect();
            println!(
                "  {} {} ({}) [{id}] — run `p2p-vpn hub accept {id}` or `deny`",
                if m.network_name.is_empty() { "-" } else { &m.network_name },
                m.remote_subnet,
                if m.hostname.is_empty() { "-" } else { &m.hostname },
            );
        }
    }
}

fn pipe_state_label(state: PipeState, drain_elapsed_secs: Option<u64>) -> String {
    match (state, drain_elapsed_secs) {
        (PipeState::Merged, _) => "merged".into(),
        (PipeState::Draining, Some(secs)) => format!("draining {secs}s"),
        (PipeState::Draining, None) => "draining".into(),
    }
}

/// Prints left-aligned columns separated by two spaces; the first row is the header.
fn print_table(rows: &[Vec<String>]) {
    let cols = rows.first().map_or(0, Vec::len);
    let mut widths = vec![0usize; cols];
    for row in rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    for row in rows {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, &w)| format!("{cell:<w$}"))
            .collect();
        println!("{}", line.join("  ").trim_end());
    }
}

/// Sends a federation request; daemon errors become CLI errors.
async fn hub_request(sock: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    match request(sock, req).await {
        Ok(IpcResponse::Error { message }) => bail!("daemon: {message}"),
        Ok(r) => Ok(r),
        Err(e) => bail!("is the daemon running? ({e})"),
    }
}

/// Resolves a remote hub by endpoint ID prefix, network name, hostname or (pipes only)
/// remote subnet; falls back to parsing a full endpoint ID.
fn resolve_hub_id(
    q: &str,
    fed: &FederationStatus,
    search_pending: bool,
    search_pipes: bool,
) -> Result<String> {
    let q = q.trim();
    let mut hits: Vec<&str> = Vec::new();
    if search_pending {
        for m in &fed.pending_merges {
            if m.endpoint_id.starts_with(q) || m.network_name == q || m.hostname == q {
                hits.push(&m.endpoint_id);
            }
        }
    }
    if search_pipes {
        for p in &fed.pipes {
            if p.endpoint_id.starts_with(q)
                || p.network_name == q
                || p.hostname == q
                || p.remote_subnet.to_string() == q
            {
                hits.push(&p.endpoint_id);
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits.as_slice() {
        [one] => Ok((*one).to_string()),
        [] => parse_endpoint_id(q)
            .map(|id| id.to_string())
            .map_err(|_| anyhow::anyhow!("no hub matches {q:?}; pass the full endpoint ID")),
        _ => bail!("{q:?} matches {} hubs; pass a longer endpoint ID prefix", hits.len()),
    }
}

async fn run_hub(action: HubCommand, profile: Option<&str>, json: bool) -> Result<()> {
    match action {
        HubCommand::Token { control_sock } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let IpcResponse::HubToken { token } = hub_request(&sock, &IpcRequest::HubToken).await?
            else {
                bail!("unexpected daemon response");
            };
            if json {
                return print_json(&serde_json::json!({ "token": token }));
            }
            println!("{token}");
            Ok(())
        }
        HubCommand::Merge {
            token,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let req = IpcRequest::MergeHub {
                token: token.trim().to_string(),
            };
            let IpcResponse::Ok { status } = hub_request(&sock, &req).await? else {
                bail!("unexpected daemon response");
            };
            if json {
                return print_json(&serde_json::json!({
                    "merged_requested": true,
                    "federation": status.federation,
                }));
            }
            println!("Merge requested; the remote hub must run `p2p-vpn hub accept`.");
            Ok(())
        }
        HubCommand::Accept {
            query,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let fed = fetch_status(&sock).await?.federation;
            let endpoint_id = resolve_hub_id(&query, &fed, true, false)?;
            let req = IpcRequest::AcceptMerge {
                endpoint_id: endpoint_id.clone(),
            };
            hub_decision(&sock, req, "accepted", endpoint_id, json).await
        }
        HubCommand::Deny {
            query,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let fed = fetch_status(&sock).await?.federation;
            let endpoint_id = resolve_hub_id(&query, &fed, true, true)?;
            let req = IpcRequest::DenyMerge {
                endpoint_id: endpoint_id.clone(),
            };
            hub_decision(&sock, req, "denied", endpoint_id, json).await
        }
        HubCommand::Unmerge {
            query,
            force,
            control_sock,
        } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let fed = fetch_status(&sock).await?.federation;
            let endpoint_id = resolve_hub_id(&query, &fed, false, true)?;
            let req = IpcRequest::UnmergeHub {
                endpoint_id: endpoint_id.clone(),
                force,
            };
            let action = if force { "cut" } else { "draining" };
            hub_decision(&sock, req, action, endpoint_id, json).await
        }
        HubCommand::Status { control_sock } => {
            let sock = resolve_client_sock(control_sock, profile)?;
            let fed = fetch_status(&sock).await?.federation;
            if json {
                return print_json(&fed);
            }
            print_federation(&fed);
            Ok(())
        }
    }
}

async fn hub_decision(
    sock: &Path,
    req: IpcRequest,
    action: &str,
    endpoint_id: String,
    json: bool,
) -> Result<()> {
    let IpcResponse::Ok { status } = hub_request(sock, &req).await? else {
        bail!("unexpected daemon response");
    };
    if json {
        return print_json(&serde_json::json!({
            "action": action,
            "endpoint_id": endpoint_id,
            "federation": status.federation,
        }));
    }
    println!("Hub {endpoint_id}: {action}");
    Ok(())
}

fn print_federation(fed: &FederationStatus) {
    if fed.pipes.is_empty() {
        println!("(no hub pipes)");
    } else {
        println!("Active pipes:");
        let mut rows = vec![
            [
                "HUB", "NETWORK", "SUBNET", "STATE", "FLOWS", "PATH", "TX", "RX", "DRAIN_DROPS",
            ]
            .map(String::from)
            .to_vec(),
        ];
        for p in &fed.pipes {
            rows.push(vec![
                format!(
                    "{} [{}]",
                    if p.hostname.is_empty() { "-" } else { &p.hostname },
                    p.endpoint_id.chars().take(10).collect::<String>()
                ),
                if p.network_name.is_empty() {
                    "-".into()
                } else {
                    p.network_name.clone()
                },
                p.remote_subnet.to_string(),
                pipe_state_label(p.state, p.drain_elapsed_secs),
                p.active_flows.to_string(),
                p.path.clone().unwrap_or_else(|| "-".into()),
                human_bytes(p.tx_bytes),
                human_bytes(p.rx_bytes),
                p.drain_dropped.to_string(),
            ]);
        }
        print_table(&rows);
    }
    println!();
    if fed.pending_merges.is_empty() {
        println!("(no pending merge requests)");
        return;
    }
    println!("Pending merge requests:");
    let mut rows = vec![
        ["HUB", "NETWORK", "SUBNET", "HUB_IP", "REMOTE", "ENDPOINT"]
            .map(String::from)
            .to_vec(),
    ];
    for m in &fed.pending_merges {
        rows.push(vec![
            if m.hostname.is_empty() {
                "-".into()
            } else {
                m.hostname.clone()
            },
            if m.network_name.is_empty() {
                "-".into()
            } else {
                m.network_name.clone()
            },
            m.remote_subnet.to_string(),
            m.hub_ip.to_string(),
            m.remote_addr.clone().unwrap_or_else(|| "-".into()),
            m.endpoint_id.clone(),
        ]);
    }
    print_table(&rows);
}

fn run_profile(action: ProfileCommand, json: bool) -> Result<()> {
    match action {
        ProfileCommand::List => {
            let rows: Vec<serde_json::Value> = list_profiles()
                .into_iter()
                .map(|(name, path)| {
                    let cfg = Config::load(&path).ok();
                    serde_json::json!({
                        "profile": name,
                        "network": cfg.as_ref().map(|c| c.network.name.clone()),
                        "role": cfg.as_ref().map(|c| c.topology.role),
                        "subnet": cfg.as_ref().map(|c| c.network.subnet),
                        "tun": cfg.as_ref().map_or_else(
                            || profile_tun_name(&name),
                            |c| c.interface.name.clone(),
                        ),
                        "control_sock": profile_control_socket_path(&name).ok(),
                        "config": path,
                    })
                })
                .collect();
            if json {
                return print_json(&rows);
            }
            if rows.is_empty() {
                println!("(no profiles; create one with `p2p-vpn --profile NAME init`)");
                return Ok(());
            }
            let mut table = vec![
                ["PROFILE", "NETWORK", "ROLE", "SUBNET", "TUN", "SOCKET", "CONFIG"]
                    .map(String::from)
                    .to_vec(),
            ];
            for r in &rows {
                table.push(
                    ["profile", "network", "role", "subnet", "tun", "control_sock", "config"]
                        .iter()
                        .map(|k| match &r[*k] {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Null => "-".into(),
                            v => v.to_string(),
                        })
                        .collect(),
                );
            }
            print_table(&table);
            Ok(())
        }
        ProfileCommand::Path { name } => {
            let config = profile_config_path(&name)?;
            let control_sock = profile_control_socket_path(&name)?;
            let tun = profile_tun_name(&name);
            if json {
                return print_json(&serde_json::json!({
                    "profile": name,
                    "config": config,
                    "exists": config.exists(),
                    "control_sock": control_sock,
                    "tun": tun,
                }));
            }
            println!("Config:       {}", config.display());
            println!("Control sock: {}", control_sock.display());
            println!("TUN:          {tun}");
            Ok(())
        }
    }
}
