//! `p2p-vpn`: a peer-to-peer L3 mesh VPN carried over iroh QUIC datagrams.
//!
//! Module map:
//! - [`config`]: on-disk configuration, deterministic addressing, peer persistence.
//! - [`config_keys`]: named config settings edited by `p2p-vpn config`.
//! - [`invite`]: invite tokens used to join a network.
//! - [`packet`]: zero-copy IPv4 inspection and datagram fragmentation.
//! - [`protocol`]: control-stream wire protocol and TLS-bound PSK authentication.
//! - [`routing`]: lock-free routing snapshot and control-plane peer registry.
//! - [`tun`]: TUN device abstraction (real device and in-memory channel device).
//! - [`datapath`]: I/O adapters for the verified transport tasks.
//! - [`mesh`]: iroh endpoint orchestration, PEX, mDNS and reconnect supervision.
//! - [`federation`]: Hub-to-Hub federation tokens, pipes and drain conntrack.
//! - [`ipc`]: local control socket used by the CLI.
//! - [`service`]: Linux systemd daemon integration, tray autostart and `dpvn:` URI handler.
#[cfg(any(target_os = "android", test))]
mod android;
pub mod config;
pub mod config_keys;
pub mod datapath;
pub mod error;
pub mod federation;
pub mod firewall;
pub mod invite;
#[cfg(not(target_os = "android"))]
pub mod ipc;
pub mod mesh;
pub mod packet;
pub mod protocol;
pub mod routing;
#[cfg(not(target_os = "android"))]
pub mod service;
#[cfg(not(target_os = "android"))]
pub mod update;
mod transport;
pub mod tun;
pub mod userspace;
pub use error::VpnError;

/// Milliseconds since the Unix epoch (0 if the clock is before the epoch).
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
