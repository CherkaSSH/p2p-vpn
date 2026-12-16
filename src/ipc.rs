//! Local control channel: JSON lines over Unix domain sockets (Linux/macOS) or Named Pipes (Windows).

use std::{path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::{
    VpnError,
    config::parse_endpoint_id,
    firewall::FirewallConfig,
    mesh::{DaemonStatus, MeshHandle},
};
const MAX_REQUEST_LEN: u64 = 64 * 1024;
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Idle clients are disconnected after this long without a request.
const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CLIENTS: usize = 32;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Status,
    Invite,
    ApprovePeer { endpoint_id: String },
    DenyPeer { endpoint_id: String },
    RevokePeer { endpoint_id: String },
    SetRequireApproval { require_approval: bool },
    SetFirewall { firewall: FirewallConfig },
    HubToken,
    MergeHub { token: String },
    AcceptMerge { endpoint_id: String },
    DenyMerge { endpoint_id: String },
    UnmergeHub { endpoint_id: String, force: bool },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Status(DaemonStatus),
    Invite { token: String },
    HubToken { token: String },
    Ok { status: DaemonStatus },
    Error { message: String },
}

fn respond(mesh: &MeshHandle, req: &str) -> IpcResponse {
    let res = match serde_json::from_str::<IpcRequest>(req) {
        Ok(IpcRequest::Status) => return IpcResponse::Status(mesh.status()),
        Ok(IpcRequest::Invite) => {
            return match mesh.build_invite() {
                Ok(token) => IpcResponse::Invite { token },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            };
        }
        Ok(IpcRequest::ApprovePeer { endpoint_id }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.approve_peer(id))
        }
        Ok(IpcRequest::DenyPeer { endpoint_id }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.deny_peer(id))
        }
        Ok(IpcRequest::RevokePeer { endpoint_id }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.revoke_peer(id))
        }
        Ok(IpcRequest::SetRequireApproval { require_approval }) => {
            mesh.set_require_approval(require_approval)
        }
        Ok(IpcRequest::SetFirewall { firewall }) => mesh.set_firewall(firewall),
        Ok(IpcRequest::HubToken) => {
            return match mesh.hub_token() {
                Ok(token) => IpcResponse::HubToken { token },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            };
        }
        Ok(IpcRequest::MergeHub { token }) => mesh.merge_hub(&token),
        Ok(IpcRequest::AcceptMerge { endpoint_id }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.accept_merge(id))
        }
        Ok(IpcRequest::DenyMerge { endpoint_id }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.deny_merge(id))
        }
        Ok(IpcRequest::UnmergeHub { endpoint_id, force }) => {
            parse_endpoint_id(&endpoint_id).and_then(|id| mesh.unmerge_hub(id, force))
        }
        Err(e) => {
            return IpcResponse::Error {
                message: format!("bad request: {e}"),
            };
        }
    };
    match res {
        Ok(()) => IpcResponse::Ok {
            status: mesh.status(),
        },
        Err(e) => IpcResponse::Error {
            message: e.to_string(),
        },
    }
}

async fn handle_client<S: AsyncRead + AsyncWrite + Unpin>(stream: S, mesh: Arc<MeshHandle>) {
    let (rd, mut wr) = tokio::io::split(stream);
    let mut rd = BufReader::new(rd.take(MAX_REQUEST_LEN));
    let mut line = String::new();
    loop {
        line.clear();
        match tokio::time::timeout(CLIENT_IDLE_TIMEOUT, rd.read_line(&mut line)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(_)) => {}
        }
        let resp = respond(&mesh, line.trim());
        let Ok(mut out) = serde_json::to_vec(&resp) else {
            break;
        };
        out.push(b'\n');
        if wr.write_all(&out).await.is_err() {
            break;
        }
    }
}

/// A bound control listener. The Unix socket file is removed when dropped.
pub struct IpcServer {
    #[cfg(unix)]
    listener: tokio::net::UnixListener,
    #[cfg(target_os = "windows")]
    pipe: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
    #[cfg(all(not(unix), not(target_os = "windows")))]
    listener: tokio::net::TcpListener,
    path: std::path::PathBuf,
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
    }
}

impl IpcServer {
    /// Binds the control socket. On Unix a stale socket file is replaced, but
    /// a live daemon's socket is never stolen.
    pub async fn bind(path: &Path) -> Result<Self, VpnError> {
        #[cfg(unix)]
        {
            use std::{io::ErrorKind, os::unix::fs::PermissionsExt};
            if path.exists() {
                match tokio::net::UnixStream::connect(path).await {
                    Ok(_) => {
                        return Err(VpnError::Ipc(format!(
                            "another daemon is listening on {}",
                            path.display()
                        )));
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::ConnectionRefused | ErrorKind::NotFound
                        ) =>
                    {
                        std::fs::remove_file(path)?;
                    }
                    Err(e) => return Err(VpnError::Ipc(format!("{}: {e}", path.display()))),
                }
            }
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            let listener = tokio::net::UnixListener::bind(path)?;
            // Owner-only: the socket hands out invites containing the network
            // secret. Under sudo, the owner becomes the invoking user so plain
            // `p2p-vpn status` works for them (root can always connect).
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            let sock_owner = ["P2P_VPN_SOCK_UID", "SUDO_UID"]
                .iter()
                .find_map(|k| std::env::var(k).ok()?.parse::<u32>().ok())
                .zip(
                    ["P2P_VPN_SOCK_GID", "SUDO_GID"]
                        .iter()
                        .find_map(|k| std::env::var(k).ok()?.parse::<u32>().ok()),
                )
                .or_else(crate::service::doas_user_uid_gid);
            if let Some((uid, gid)) = sock_owner
                && let Err(e) = std::os::unix::fs::lchown(path, Some(uid), Some(gid))
            {
                warn!("cannot chown control socket: {e}");
            }
            Ok(Self {
                listener,
                path: path.to_path_buf(),
            })
        }
        #[cfg(target_os = "windows")]
        {
            use tokio::net::windows::named_pipe::ServerOptions;
            let pipe = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(path)
                .map_err(|e| VpnError::Ipc(format!("binding {}: {e}", path.display())))?;
            Ok(Self {
                pipe: Some(pipe),
                path: path.to_path_buf(),
            })
        }
        #[cfg(all(not(unix), not(target_os = "windows")))]
        {
            let addr = path.to_string_lossy().into_owned();
            let listener = tokio::net::TcpListener::bind(&addr)
                .await
                .map_err(|e| VpnError::Ipc(format!("binding {addr}: {e}")))?;
            Ok(Self {
                listener,
                path: path.to_path_buf(),
            })
        }
    }

    /// Serves requests until `cancel` fires; the socket file goes with `self`.
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    pub async fn run(mut self, mesh: Arc<MeshHandle>, cancel: CancellationToken) {
        let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CLIENTS));
        #[cfg(target_os = "windows")]
        {
            use tokio::net::windows::named_pipe::ServerOptions;
            let mut server = match self.pipe.take() {
                Some(s) => s,
                None => return,
            };
            loop {
                let connected = tokio::select! {
                    _ = cancel.cancelled() => break,
                    r = server.connect() => r,
                };
                if let Err(e) = connected {
                    debug!("control pipe accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
                let client = server;
                server = match ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(&self.path)
                {
                    Ok(next) => next,
                    Err(e) => {
                        warn!("control pipe recreate failed: {e}");
                        break;
                    }
                };
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let mesh = mesh.clone();
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    cancel
                        .run_until_cancelled(handle_client(client, mesh))
                        .await;
                    drop(permit);
                });
            }
            return;
        }
        #[cfg(not(target_os = "windows"))]
        loop {
            let accepted = tokio::select! {
                _ = cancel.cancelled() => break,
                a = self.listener.accept() => a,
            };
            match accepted {
                Ok((stream, _)) => {
                    // Excess clients are refused rather than queued.
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    let mesh = mesh.clone();
                    let cancel = cancel.clone();
                    tokio::spawn(async move {
                        cancel
                            .run_until_cancelled(handle_client(stream, mesh))
                            .await;
                        drop(permit);
                    });
                }
                Err(e) => {
                    debug!("control accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
}

/// Sends one request to a running daemon.
pub async fn request(path: &Path, req: &IpcRequest) -> Result<IpcResponse, VpnError> {
    let fut = async {
        #[cfg(unix)]
        let stream = tokio::net::UnixStream::connect(path).await;
        #[cfg(target_os = "windows")]
        let stream = {
            use tokio::net::windows::named_pipe::ClientOptions;
            // ERROR_PIPE_BUSY (231): briefly retry while the server creates the next instance.
            let mut last = ClientOptions::new().open(path);
            for _ in 0..10 {
                match &last {
                    Ok(_) => break,
                    Err(e) if e.raw_os_error() == Some(231) => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        last = ClientOptions::new().open(path);
                    }
                    Err(_) => break,
                }
            }
            last
        };
        #[cfg(all(not(unix), not(target_os = "windows")))]
        let stream = tokio::net::TcpStream::connect(path.to_string_lossy().as_ref()).await;
        let stream =
            stream.map_err(|e| VpnError::Ipc(format!("connecting to {}: {e}", path.display())))?;
        let (rd, mut wr) = tokio::io::split(stream);
        let mut msg = serde_json::to_vec(req).map_err(|e| VpnError::Ipc(e.to_string()))?;
        msg.push(b'\n');
        wr.write_all(&msg).await?;
        let mut line = String::new();
        BufReader::new(rd).read_line(&mut line).await?;
        if line.is_empty() {
            return Err(VpnError::Ipc("daemon closed the connection".into()));
        }
        serde_json::from_str(&line).map_err(|e| VpnError::Ipc(format!("bad response: {e}")))
    };
    tokio::time::timeout(CLIENT_TIMEOUT, fut)
        .await
        .map_err(|_| VpnError::Ipc("daemon did not answer".into()))?
}
