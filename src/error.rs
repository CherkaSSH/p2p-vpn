/// Errors produced by the VPN library.
#[derive(Debug, thiserror::Error)]
pub enum VpnError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("invite error: {0}")]
    Invite(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("packet error: {0}")]
    Packet(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("tun/io error: {0}")]
    Tun(#[from] std::io::Error),
    #[error("ipc error: {0}")]
    Ipc(String),
    #[error("transport error: {0}")]
    Transport(String),
}
