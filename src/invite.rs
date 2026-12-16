//! Invite links: `dpvn:` + base64url(postcard(InvitePayload)).

use std::net::{Ipv4Addr, SocketAddr};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};

use crate::{
    VpnError,
    config::{MAX_PREFIX, MIN_PREFIX, StaticPeerConfig, parse_endpoint_id, sanitize_hostname},
};

pub const INVITE_PREFIX: &str = "dpvn:";
pub const LEGACY_INVITE_PREFIX: &str = "p2pvpn1:";
pub const INVITE_VERSION: u8 = 1;
/// Invite issued by a hub: joiners become spokes of that hub.
pub const INVITE_VERSION_HUB: u8 = 2;
/// Upper bound on accepted token length (guards decoding of hostile input).
const MAX_TOKEN_LEN: usize = 256 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InvitePayload {
    pub version: u8,
    pub network_name: String,
    pub network_secret: [u8; 32],
    pub subnet_addr: [u8; 4],
    pub subnet_prefix: u8,
    pub bootstrap_peers: Vec<BootstrapPeer>,
    pub custom_relays: Vec<String>,
    /// `true` for invites issued by a hub (encoded as v2; v1 tokens decode as `false`).
    #[serde(default)]
    pub hub_mode: bool,
}

/// Exact v1 wire layout (postcard is positional, so it must never change).
#[derive(Serialize, Deserialize)]
struct InviteWireV1<'a> {
    version: u8,
    #[serde(borrow)]
    network_name: std::borrow::Cow<'a, str>,
    network_secret: [u8; 32],
    subnet_addr: [u8; 4],
    subnet_prefix: u8,
    bootstrap_peers: std::borrow::Cow<'a, [BootstrapPeer]>,
    custom_relays: std::borrow::Cow<'a, [String]>,
}

/// v2 wire layout: v1 fields followed by `hub_mode`.
#[derive(Serialize, Deserialize)]
struct InviteWireV2<'a> {
    version: u8,
    #[serde(borrow)]
    network_name: std::borrow::Cow<'a, str>,
    network_secret: [u8; 32],
    subnet_addr: [u8; 4],
    subnet_prefix: u8,
    bootstrap_peers: std::borrow::Cow<'a, [BootstrapPeer]>,
    custom_relays: std::borrow::Cow<'a, [String]>,
    hub_mode: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BootstrapPeer {
    pub endpoint_id: [u8; 32],
    pub virtual_ip: [u8; 4],
    pub hostname: String,
    pub relay_urls: Vec<String>,
    pub direct_addrs: Vec<SocketAddr>,
}

impl BootstrapPeer {
    pub fn to_static_peer(&self) -> Result<StaticPeerConfig, VpnError> {
        let id = parse_endpoint_id(&hex::encode(self.endpoint_id))
            .map_err(|e| VpnError::Invite(e.to_string()))?;
        Ok(StaticPeerConfig {
            endpoint_id: id.to_string(),
            ip: Some(Ipv4Addr::from(self.virtual_ip)),
            hostname: Some(sanitize_hostname(&self.hostname)),
            relay_urls: self.relay_urls.clone(),
            direct_addrs: self.direct_addrs.clone(),
        })
    }
}

impl InvitePayload {
    pub fn subnet(&self) -> Result<Ipv4Net, VpnError> {
        if !(MIN_PREFIX..=MAX_PREFIX).contains(&self.subnet_prefix) {
            return Err(VpnError::Invite(format!(
                "invalid subnet prefix /{}",
                self.subnet_prefix
            )));
        }
        Ipv4Net::new(Ipv4Addr::from(self.subnet_addr), self.subnet_prefix)
            .map(|n| n.trunc())
            .map_err(|e| VpnError::Invite(e.to_string()))
    }

    /// Non-hub invites use the v1 layout byte-for-byte; hub invites use v2.
    pub fn encode(&self) -> Result<String, VpnError> {
        use std::borrow::Cow;
        let bytes = if self.hub_mode {
            postcard::to_allocvec(&InviteWireV2 {
                version: INVITE_VERSION_HUB,
                network_name: Cow::Borrowed(&self.network_name),
                network_secret: self.network_secret,
                subnet_addr: self.subnet_addr,
                subnet_prefix: self.subnet_prefix,
                bootstrap_peers: Cow::Borrowed(&self.bootstrap_peers),
                custom_relays: Cow::Borrowed(&self.custom_relays),
                hub_mode: true,
            })
        } else {
            postcard::to_allocvec(&InviteWireV1 {
                version: self.version,
                network_name: Cow::Borrowed(&self.network_name),
                network_secret: self.network_secret,
                subnet_addr: self.subnet_addr,
                subnet_prefix: self.subnet_prefix,
                bootstrap_peers: Cow::Borrowed(&self.bootstrap_peers),
                custom_relays: Cow::Borrowed(&self.custom_relays),
            })
        }
        .map_err(|e| VpnError::Invite(e.to_string()))?;
        Ok(format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
    }

    pub fn decode(token: &str) -> Result<Self, VpnError> {
        let token = token.trim();
        if token.len() > MAX_TOKEN_LEN {
            return Err(VpnError::Invite("token too long".into()));
        }
        let body = strip_invite_prefix(token).ok_or_else(|| {
            VpnError::Invite(format!(
                "token must start with {INVITE_PREFIX:?} (or legacy {LEGACY_INVITE_PREFIX:?})"
            ))
        })?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| VpnError::Invite(format!("bad base64: {e}")))?;
        let bad = |e: postcard::Error| VpnError::Invite(format!("bad payload: {e}"));
        // postcard encodes the leading `version: u8` as a single raw byte.
        let payload = match bytes.first().copied() {
            Some(INVITE_VERSION) => {
                let w: InviteWireV1 = postcard::from_bytes(&bytes).map_err(bad)?;
                InvitePayload {
                    version: w.version,
                    network_name: w.network_name.into_owned(),
                    network_secret: w.network_secret,
                    subnet_addr: w.subnet_addr,
                    subnet_prefix: w.subnet_prefix,
                    bootstrap_peers: w.bootstrap_peers.into_owned(),
                    custom_relays: w.custom_relays.into_owned(),
                    hub_mode: false,
                }
            }
            Some(INVITE_VERSION_HUB) => {
                let w: InviteWireV2 = postcard::from_bytes(&bytes).map_err(bad)?;
                InvitePayload {
                    version: w.version,
                    network_name: w.network_name.into_owned(),
                    network_secret: w.network_secret,
                    subnet_addr: w.subnet_addr,
                    subnet_prefix: w.subnet_prefix,
                    bootstrap_peers: w.bootstrap_peers.into_owned(),
                    custom_relays: w.custom_relays.into_owned(),
                    hub_mode: w.hub_mode,
                }
            }
            Some(v) => {
                return Err(VpnError::Invite(format!("unsupported invite version {v}")));
            }
            None => return Err(VpnError::Invite("empty invite payload".into())),
        };
        payload.subnet()?;
        if payload.network_secret == [0u8; 32] {
            return Err(VpnError::Invite("network secret is all zeros".into()));
        }
        for p in &payload.bootstrap_peers {
            p.to_static_peer()?;
        }
        Ok(payload)
    }
}

/// Strips `dpvn:` (with optional `//` from URI launchers) or legacy `p2pvpn1:`.
fn strip_invite_prefix(token: &str) -> Option<&str> {
    if let Some(rest) = token.strip_prefix(INVITE_PREFIX) {
        return Some(rest.strip_prefix("//").unwrap_or(rest).trim_end_matches('/'));
    }
    if let Some(rest) = token.strip_prefix(LEGACY_INVITE_PREFIX) {
        return Some(rest);
    }
    // Case-insensitive scheme handling (browsers often lowercase/uppercase schemes).
    let bytes = token.as_bytes();
    if bytes.len() >= INVITE_PREFIX.len()
        && bytes[..INVITE_PREFIX.len()].eq_ignore_ascii_case(INVITE_PREFIX.as_bytes())
    {
        let rest = &token[INVITE_PREFIX.len()..];
        return Some(rest.strip_prefix("//").unwrap_or(rest).trim_end_matches('/'));
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> InvitePayload {
        InvitePayload {
            version: INVITE_VERSION,
            network_name: "home".into(),
            network_secret: [42u8; 32],
            subnet_addr: [10, 100, 0, 0],
            subnet_prefix: 16,
            bootstrap_peers: vec![BootstrapPeer {
                endpoint_id: *iroh::SecretKey::from_bytes(&[1u8; 32]).public().as_bytes(),
                virtual_ip: [10, 100, 3, 4],
                hostname: "alpha".into(),
                relay_urls: vec!["https://relay.example.com./".into()],
                direct_addrs: vec!["192.168.1.2:4242".parse().unwrap()],
            }],
            custom_relays: vec![],
            hub_mode: false,
        }
    }

    #[test]
    fn v1_and_v2_hub_roundtrip() {
        let v1 = sample();
        let t1 = v1.encode().unwrap();
        // v1 layout is exactly the legacy 7-field struct.
        let raw = URL_SAFE_NO_PAD.decode(t1.strip_prefix(INVITE_PREFIX).unwrap()).unwrap();
        assert_eq!(raw[0], INVITE_VERSION);
        let decoded = InvitePayload::decode(&t1).unwrap();
        assert!(!decoded.hub_mode);
        assert_eq!(decoded, v1);

        let hub = InvitePayload {
            version: INVITE_VERSION_HUB,
            hub_mode: true,
            ..sample()
        };
        let t2 = hub.encode().unwrap();
        let raw2 = URL_SAFE_NO_PAD.decode(t2.strip_prefix(INVITE_PREFIX).unwrap()).unwrap();
        assert_eq!(raw2[0], INVITE_VERSION_HUB);
        assert_eq!(raw2.len(), raw.len() + 1);
        assert_eq!(InvitePayload::decode(&t2).unwrap(), hub);
    }

    #[test]
    fn roundtrip() {
        let p = sample();
        let token = p.encode().unwrap();
        assert!(token.starts_with("dpvn:"));
        assert_eq!(InvitePayload::decode(&token).unwrap(), p);
        assert_eq!(InvitePayload::decode(&format!("  {token}\n")).unwrap(), p);
        // URI form with `//` and trailing slash (as browsers / xdg-open may normalize).
        let body = token.strip_prefix("dpvn:").unwrap();
        assert_eq!(InvitePayload::decode(&format!("dpvn://{body}/")).unwrap(), p);
        assert_eq!(InvitePayload::decode(&format!("DPVN:{body}")).unwrap(), p);
        // Legacy `p2pvpn1:` tokens still decode cleanly.
        assert_eq!(InvitePayload::decode(&format!("p2pvpn1:{body}")).unwrap(), p);
    }

    #[test]
    fn rejects_bad_tokens() {
        let token = sample().encode().unwrap();
        assert!(InvitePayload::decode(&token.replacen("dpvn:", "other:", 1)).is_err());
        assert!(InvitePayload::decode("dpvn:!!!not-base64!!!").is_err());
        assert!(InvitePayload::decode(&token[..token.len() - 6]).is_err());

        let mut p = sample();
        p.version = 7;
        assert!(InvitePayload::decode(&p.encode().unwrap()).is_err());
        // A v1 layout claiming version 2 lacks the trailing `hub_mode` byte.
        let mut p = sample();
        p.version = INVITE_VERSION_HUB;
        assert!(InvitePayload::decode(&p.encode().unwrap()).is_err());
        let mut p = sample();
        p.network_secret = [0u8; 32];
        assert!(InvitePayload::decode(&p.encode().unwrap()).is_err());
        let mut p = sample();
        p.subnet_prefix = 31;
        assert!(InvitePayload::decode(&p.encode().unwrap()).is_err());
        let mut p = sample();
        p.bootstrap_peers[0].endpoint_id = [0xff; 32];
        // Not necessarily a valid curve point; decoding must not panic either way.
        let _ = InvitePayload::decode(&p.encode().unwrap());
    }
}
