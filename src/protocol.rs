//! Control-stream wire protocol and TLS-bound pre-shared-key authentication.
//!
//! Each side proves knowledge of the network secret with
//! `blake3::keyed_hash(secret, ekm || sender || receiver)`, where `ekm` is TLS
//! keying material exported from this very QUIC session. The MAC is useless on
//! any other connection and reveals nothing about the secret.

use std::net::SocketAddr;

use iroh::{
    EndpointId,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};

use crate::VpnError;

pub const PROTOCOL_VERSION: u8 = 1;
pub const EKM_LABEL: &[u8] = b"p2p-vpn-auth-v1";
pub const MAX_CONTROL_FRAME_LEN: usize = 64 * 1024;
pub const MAX_HOSTNAME_LEN: usize = 64;
pub const MAX_PEX_PEERS: usize = 512;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum ControlMsg {
    Hello {
        version: u8,
        auth_mac: [u8; 32],
        virtual_ip: [u8; 4],
        hostname: String,
        relay_urls: Vec<String>,
        direct_addrs: Vec<SocketAddr>,
        timestamp_ms: u64,
    },
    PeerExchange {
        peers: Vec<PeerRecord>,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    IpConflict {
        claimed_ip: [u8; 4],
        winner_id: [u8; 32],
    },
    Capabilities {
        vnet_hdr: bool,
        bulk_lanes: u8,
    },
    RouteUpdate {
        /// Remote federated subnets reachable through the sender (hub).
        remote_subnets: Vec<([u8; 4], u8)>,
        /// Whether the sender (hub) forwards traffic between spokes of its own subnet.
        hub_forwards_spokes: bool,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PeerRecord {
    pub endpoint_id: [u8; 32],
    pub virtual_ip: [u8; 4],
    pub hostname: String,
    pub relay_urls: Vec<String>,
    pub direct_addrs: Vec<SocketAddr>,
    pub last_seen_ms: u64,
    pub seq: u64,
}

pub fn export_session_ekm(conn: &Connection) -> Result<[u8; 32], VpnError> {
    let mut ekm = [0u8; 32];
    conn.export_keying_material(&mut ekm, EKM_LABEL, &[])
        .map_err(|e| VpnError::Auth(format!("exporting keying material: {e:?}")))?;
    Ok(ekm)
}

pub fn compute_auth_mac(
    network_secret: &[u8; 32],
    ekm: &[u8; 32],
    sender: &EndpointId,
    receiver: &EndpointId,
) -> [u8; 32] {
    let mut msg = [0u8; 96];
    msg[..32].copy_from_slice(ekm);
    msg[32..64].copy_from_slice(sender.as_bytes());
    msg[64..].copy_from_slice(receiver.as_bytes());
    *blake3::keyed_hash(network_secret, &msg).as_bytes()
}

/// Fixed byte length of the authentication header at the start of every bulk lane stream:
/// `[auth_mac: 32][lane_idx: 1][flags: 1]`.
pub const LANE_HELLO_LEN: usize = 34;
pub const LANE_FLAG_VNET_HDR: u8 = 1;

/// MAC binding a bulk data lane to both its own TLS session (`lane_ekm`) and
/// the authenticated primary control session (`primary_ekm`).
pub fn compute_lane_auth_mac(
    network_secret: &[u8; 32],
    lane_ekm: &[u8; 32],
    primary_ekm: &[u8; 32],
    sender: &EndpointId,
    receiver: &EndpointId,
) -> [u8; 32] {
    let mut msg = [0u8; 128];
    msg[..32].copy_from_slice(lane_ekm);
    msg[32..64].copy_from_slice(primary_ekm);
    msg[64..96].copy_from_slice(sender.as_bytes());
    msg[96..].copy_from_slice(receiver.as_bytes());
    *blake3::keyed_hash(network_secret, &msg).as_bytes()
}

/// Constant-time MAC comparison.
pub fn verify_auth_mac(expected: &[u8; 32], received: &[u8; 32]) -> bool {
    blake3::Hash::from(*expected) == blake3::Hash::from(*received)
}

pub async fn write_control_msg(send: &mut SendStream, msg: &ControlMsg) -> Result<(), VpnError> {
    let payload = postcard::to_allocvec(msg).map_err(|e| VpnError::Protocol(e.to_string()))?;
    if payload.len() > MAX_CONTROL_FRAME_LEN {
        return Err(VpnError::Protocol(format!(
            "control frame of {} bytes exceeds limit",
            payload.len()
        )));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    send.write_all(&frame)
        .await
        .map_err(|e| VpnError::Protocol(format!("control write: {e}")))
}

pub async fn read_control_msg(recv: &mut RecvStream) -> Result<ControlMsg, VpnError> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| VpnError::Protocol(format!("control read: {e}")))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CONTROL_FRAME_LEN {
        return Err(VpnError::Protocol(format!(
            "invalid control frame length {len}"
        )));
    }
    let mut payload = vec![0u8; len];
    recv.read_exact(&mut payload)
        .await
        .map_err(|e| VpnError::Protocol(format!("control read: {e}")))?;
    postcard::from_bytes(&payload).map_err(|e| VpnError::Protocol(format!("control decode: {e}")))
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    #[test]
    fn auth_mac_binding() {
        let a = SecretKey::from_bytes(&[1u8; 32]).public();
        let b = SecretKey::from_bytes(&[2u8; 32]).public();
        let secret = [9u8; 32];
        let ekm = [4u8; 32];
        let mac = compute_auth_mac(&secret, &ekm, &a, &b);
        assert!(verify_auth_mac(
            &compute_auth_mac(&secret, &ekm, &a, &b),
            &mac
        ));
        assert!(!verify_auth_mac(
            &compute_auth_mac(&[8u8; 32], &ekm, &a, &b),
            &mac
        ));
        assert!(!verify_auth_mac(
            &compute_auth_mac(&secret, &ekm, &b, &a),
            &mac
        ));
        let mut ekm2 = ekm;
        ekm2[31] ^= 1;
        assert!(!verify_auth_mac(
            &compute_auth_mac(&secret, &ekm2, &a, &b),
            &mac
        ));
    }

    #[test]
    fn control_msg_postcard_roundtrip() {
        let msg = ControlMsg::PeerExchange {
            peers: vec![PeerRecord {
                endpoint_id: [3u8; 32],
                virtual_ip: [10, 1, 2, 3],
                hostname: "h".into(),
                relay_urls: vec!["https://r.example./".into()],
                direct_addrs: vec!["1.2.3.4:5".parse().unwrap()],
                last_seen_ms: 7,
                seq: 8,
            }],
        };
        let bytes = postcard::to_allocvec(&msg).unwrap();
        assert_eq!(postcard::from_bytes::<ControlMsg>(&bytes).unwrap(), msg);
    }
}
