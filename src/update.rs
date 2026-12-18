//! GitHub Releases update checker for `p2p-vpn`.

use std::{cmp::Ordering, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/CherkaSSH/p2p-vpn/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/CherkaSSH/p2p-vpn/releases";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Parses a `major.minor.patch[-pre][+build]` version string, with optional leading `v`.
pub fn parse_version(raw: &str) -> Option<SemVer> {
    let s = raw.trim();
    let s = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    let s = s.split('+').next()?;
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
        Some((c, _)) => (c, None),
        None => (s, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

/// Returns `true` when `latest` parses to a strictly newer SemVer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
}

/// Queries the GitHub Releases API for the latest stable release.
pub async fn check_for_update() -> Result<UpdateInfo> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("p2p-vpn/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building HTTP client")?;
    check_for_update_at(&client, LATEST_RELEASE_API_URL, CURRENT_VERSION).await
}

/// Queries `url` for a GitHub-style latest-release JSON payload and compares it to `current_version`.
pub async fn check_for_update_at(
    client: &reqwest::Client,
    url: &str,
    current_version: &str,
) -> Result<UpdateInfo> {
    let resp = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .context("querying GitHub releases")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("GitHub releases returned HTTP {status}");
    }
    let body = resp.text().await.context("reading release response")?;
    let rel: GithubRelease =
        serde_json::from_str(&body).context("parsing GitHub release JSON")?;
    if rel.draft || rel.prerelease {
        return Ok(UpdateInfo {
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            update_available: false,
            release_url: RELEASES_PAGE_URL.to_string(),
        });
    }
    let latest = rel
        .tag_name
        .trim()
        .strip_prefix('v')
        .or_else(|| rel.tag_name.trim().strip_prefix('V'))
        .unwrap_or(rel.tag_name.trim())
        .to_string();
    let update_available = is_newer(&latest, current_version);
    let release_url = if rel.html_url.trim().is_empty() {
        RELEASES_PAGE_URL.to_string()
    } else {
        rel.html_url
    };
    Ok(UpdateInfo {
        current_version: current_version.to_string(),
        latest_version: latest,
        update_available,
        release_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn semver_ordering_handles_v_prefix_and_prerelease() {
        assert!(is_newer("v0.3.2", "0.3.1"));
        assert!(is_newer("0.4.0", "0.3.1"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.3.1", "0.3.1-rc.1"));
        assert!(!is_newer("0.3.1", "0.3.1"));
        assert!(!is_newer("v0.3.0", "0.3.1"));
        assert!(!is_newer("0.3.2-rc.1", "0.3.2"));
        assert!(!is_newer("not-a-version", "0.3.1"));
    }

    #[tokio::test]
    async fn check_for_update_at_parses_release_json() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"tag_name":"v0.4.0","html_url":"https://github.com/CherkaSSH/p2p-vpn/releases/tag/v0.4.0","prerelease":false,"draft":false}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/repos/CherkaSSH/p2p-vpn/releases/latest");
        let newer = check_for_update_at(&client, &url, "0.3.1").await.unwrap();
        assert!(newer.update_available);
        assert_eq!(newer.latest_version, "0.4.0");
        assert_eq!(
            newer.release_url,
            "https://github.com/CherkaSSH/p2p-vpn/releases/tag/v0.4.0"
        );

        let same = check_for_update_at(&client, &url, "0.4.0").await.unwrap();
        assert!(!same.update_available);
    }
}
