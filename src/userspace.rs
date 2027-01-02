//! Userspace networking mode: run the mesh without a `VpnService`/TUN fd.
//!
//! The mesh engine is unchanged: it talks to an in-memory `ChannelTun`, and a
//! userspace TCP/IP stack (`tcpip`) bridges those packets to local SOCKS5 and
//! inbound port-forward listeners. This is what lets another VPN client own
//! Android's single VpnService while p2p-vpn still carries selected traffic.

use std::{
    collections::{HashMap, HashSet, VecDeque, hash_map::Entry},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex as StdMutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::Bytes;
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
};
use tokio_util::{
    sync::{CancellationToken, PollSender},
    task::TaskTracker,
};
use tcpip::{Clock, Interface, ListenOptions, Local, Port, Received, Route, Stack, TcpOptions, Transmit, UdpOptions};
use tcpip::drive::{Read as DeviceRead, Write as DeviceWrite};

use crate::{
    VpnError,
    config::Config,
    mesh::{MeshHandle, MeshNode, MeshRuntimeOpts},
    tun::{ChannelTun, ChannelTunHandle},
};

const TUN_QUEUE: usize = 4096;
const IDLE_UDP_FORWARD: Duration = Duration::from_secs(60);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SocksAuth {
    pub username: String,
    pub password: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InboundProtocol {
    #[default]
    Tcp,
    Udp,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InboundForward {
    #[serde(default)]
    pub protocol: InboundProtocol,
    /// Port on this node's virtual IP.
    pub virtual_port: u16,
    /// Local TCP/UDP port on `local_ip`. Zero means the same port as `virtual_port`.
    #[serde(default)]
    pub local_port: u16,
    /// Local destination address; loopback only.
    #[serde(default = "default_local_ip")]
    pub local_ip: Ipv4Addr,
}

fn default_local_ip() -> Ipv4Addr {
    Ipv4Addr::LOCALHOST
}

impl InboundForward {
    fn validate(&self) -> Result<SocketAddr, VpnError> {
        if self.virtual_port == 0 {
            return Err(VpnError::Config("inbound forward requires a virtual port".into()));
        }
        let local_port = if self.local_port == 0 {
            self.virtual_port
        } else {
            self.local_port
        };
        if !self.local_ip.is_loopback() {
            return Err(VpnError::Config(
                "inbound forward destination must be a loopback address".into(),
            ));
        }
        Ok(SocketAddr::new(IpAddr::V4(self.local_ip), local_port))
    }
}

/// Userspace runtime options. `mesh_opts` is mostly for tests (`bind_loopback`).
#[derive(Clone, Debug)]
pub struct UserspaceOptions {
    pub bind: SocketAddr,
    pub auth: Option<SocksAuth>,
    pub inbound: Vec<InboundForward>,
    pub mesh_opts: MeshRuntimeOpts,
}

impl Default for UserspaceOptions {
    fn default() -> Self {
        Self {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            auth: None,
            inbound: Vec::new(),
            mesh_opts: MeshRuntimeOpts::default(),
        }
    }
}

/// Handle to a running userspace mesh node.
pub struct UserspaceHandle {
    mesh: MeshHandle,
    socks_addr: SocketAddr,
    local_ip: Ipv4Addr,
    subnet: Ipv4Net,
    cancel: CancellationToken,
    tasks: TaskTracker,
}

impl UserspaceHandle {
    /// Starts the mesh on an in-memory TUN, a userspace TCP/IP stack, the local
    /// SOCKS5 proxy and configured inbound forwards.
    pub async fn start(
        config: Config,
        state_path: Option<PathBuf>,
        mut options: UserspaceOptions,
    ) -> Result<UserspaceHandle, VpnError> {
        config.validate()?;
        if let Some(auth) = &options.auth
            && (auth.username.is_empty()
                || auth.username.len() > 255
                || auth.password.is_empty()
                || auth.password.len() > 255
                || auth.username.bytes().any(|b| b == 0 || b.is_ascii_control())
                || auth.password.bytes().any(|b| b == 0 || b.is_ascii_control()))
        {
            return Err(VpnError::Config("invalid SOCKS5 credentials".into()));
        }
        let local_ip = config.interface.ip;
        let subnet = config.network.subnet;
        let mtu = config.interface.mtu as usize;

        // Validate and bind local/stack listeners before starting the mesh so
        // startup errors cannot leave a running MeshNode behind.
        let mut inbound_plan = Vec::with_capacity(options.inbound.len());
        let mut seen = HashSet::new();
        for forward in &options.inbound {
            let local = forward.validate()?;
            if !seen.insert((forward.protocol, forward.virtual_port)) {
                return Err(VpnError::Config(format!(
                    "duplicate inbound forward for {:?} port {}",
                    forward.protocol, forward.virtual_port
                )));
            }
            inbound_plan.push((forward.protocol, forward.virtual_port, local));
        }

        let clock = Clock::real();
        let stack = Stack::builder(rand::random::<[u8; 32]>())
            .clock(clock.clone())
            .build(clock.now());
        let interface = stack
            .add_interface(Interface::ip().mtu(mtu).ports(1))
            .map_err(|e| VpnError::Config(format!("userspace interface: {e}")))?;
        interface
            .add_address(format!("{local_ip}/{}", subnet.prefix_len()).parse().expect("valid prefix"))
            .map_err(|e| VpnError::Config(format!("userspace address: {e}")))?;
        stack
            .add_route(
                format!("{}/{}", subnet.network(), subnet.prefix_len()).parse().expect("valid route"),
                Route::through(&interface),
            )
            .map_err(|e| VpnError::Config(format!("userspace route: {e}")))?;

        enum BoundInbound {
            Tcp(tcpip::TcpListener, SocketAddr),
            Udp(tcpip::UdpSocket, SocketAddr),
        }
        let mut inbound_listeners = Vec::with_capacity(inbound_plan.len());
        for (protocol, virtual_port, local_addr) in inbound_plan {
            let virtual_addr = SocketAddr::new(IpAddr::V4(local_ip), virtual_port);
            match protocol {
                InboundProtocol::Tcp => {
                    let listener = stack
                        .tcp_listen(Local::Addr(virtual_addr), ListenOptions::default())
                        .map_err(|e| VpnError::Config(format!("inbound TCP {virtual_port}: {e}")))?;
                    inbound_listeners.push(BoundInbound::Tcp(listener, local_addr));
                }
                InboundProtocol::Udp => {
                    let socket = stack
                        .udp_bind(Local::Addr(virtual_addr), UdpOptions::default())
                        .map_err(|e| VpnError::Config(format!("inbound UDP {virtual_port}: {e}")))?;
                    inbound_listeners.push(BoundInbound::Udp(socket, local_addr));
                }
            }
        }

        let listener = TcpListener::bind(options.bind)
            .await
            .map_err(|e| VpnError::Transport(format!("bind SOCKS5: {e}")))?;
        let socks_addr = listener
            .local_addr()
            .map_err(|e| VpnError::Transport(format!("SOCKS5 address: {e}")))?;

        let (reader, writer, tun) = ChannelTun::new(TUN_QUEUE);
        // Leave `tun` as `None` so MeshNode knows there is no OS TUN device
        // and does not attempt `ip route` commands for remote subnets.
        let mesh_opts = MeshRuntimeOpts {
            tun: None,
            ..std::mem::take(&mut options.mesh_opts)
        };
        let mesh = MeshNode::start(config, state_path, reader, writer, mesh_opts).await?;
        let ChannelTunHandle { tx_in, rx_out } = tun;

        let cancel = CancellationToken::new();
        let tasks = TaskTracker::new();

        {
            let cancel = cancel.clone();
            tasks.spawn(async move {
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    result = tcpip::drive(
                        interface.port(0),
                        UserspaceRead::new(rx_out),
                        UserspaceWrite::new(tx_in),
                    ) => {
                        if let Err(error) = result {
                            tracing::debug!(%error, "userspace netstack drive stopped");
                        }
                    }
                }
            });
        }

        // Local SOCKS5 endpoint.
        let auth = options.auth.map(Arc::new);
        {
            let stack = stack.clone();
            let cancel = cancel.clone();
            let client_tasks = tasks.clone();
            tasks.spawn(async move {
                loop {
                    let accepted = tokio::select! {
                        _ = cancel.cancelled() => break,
                        result = listener.accept() => match result {
                            Ok(accepted) => accepted,
                            Err(error) => {
                                tracing::debug!(%error, "SOCKS5 accept failed");
                                continue;
                            }
                        },
                    };
                    let (client, _) = accepted;
                    let stack = stack.clone();
                    let auth = auth.clone();
                    let cancel = cancel.clone();
                    if cancel.is_cancelled() {
                        break;
                    }
                    client_tasks.spawn(async move {
                        if let Err(error) = handle_socks_client(client, stack, auth, cancel).await {
                            tracing::debug!(%error, "SOCKS5 client ended");
                        }
                    });
                }
            });
        }

        // Inbound TCP/UDP listeners on the node's virtual IP.
        for bound in inbound_listeners {
            let cancel = cancel.clone();
            let forward_tasks = tasks.clone();
            match bound {
                BoundInbound::Tcp(listener, local_addr) => {
                    tasks.spawn(async move {
                        run_tcp_forward(listener, local_addr, cancel, forward_tasks).await;
                    });
                }
                BoundInbound::Udp(socket, local_addr) => {
                    tasks.spawn(async move {
                        run_udp_forward(socket, local_addr, cancel, forward_tasks).await;
                    });
                }
            }
        }

        Ok(UserspaceHandle {
            mesh,
            socks_addr,
            local_ip,
            subnet,
            cancel,
            tasks,
        })
    }

    pub fn socks_addr(&self) -> SocketAddr {
        self.socks_addr
    }

    pub fn local_ip(&self) -> Ipv4Addr {
        self.local_ip
    }

    pub fn subnet(&self) -> Ipv4Net {
        self.subnet
    }

    pub fn mesh(&self) -> &MeshHandle {
        &self.mesh
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        self.tasks.close();
        self.mesh.shutdown().await;
        if tokio::time::timeout(Duration::from_secs(3), self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("userspace tasks did not stop within 3s");
        }
    }
}

struct UserspaceRead {
    rx: mpsc::Receiver<Bytes>,
    buf: Vec<Bytes>,
}

impl UserspaceRead {
    fn new(rx: mpsc::Receiver<Bytes>) -> Self {
        Self {
            rx,
            buf: Vec::with_capacity(64),
        }
    }
}

impl DeviceRead for UserspaceRead {
    fn poll_read(
        &mut self,
        cx: &mut Context<'_>,
        port: &Port,
        clock: &Clock,
    ) -> Poll<io::Result<usize>> {
        self.buf.clear();
        match self.rx.poll_recv_many(cx, &mut self.buf, 64) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(0) => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
            Poll::Ready(count) => {
                port.input(
                    clock.now(),
                    self.buf
                        .iter()
                        .map(|packet| Received::borrowed(packet.as_ref())),
                );
                self.buf.clear();
                Poll::Ready(Ok(count))
            }
        }
    }
}

struct UserspaceWrite {
    tx: PollSender<Bytes>,
    pending: VecDeque<Bytes>,
}

impl UserspaceWrite {
    fn new(tx: mpsc::Sender<Bytes>) -> Self {
        Self {
            tx: PollSender::new(tx),
            pending: VecDeque::new(),
        }
    }
}

impl DeviceWrite for UserspaceWrite {
    fn poll_writable(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while !self.pending.is_empty() {
            match self.tx.poll_reserve(cx) {
                Poll::Ready(Ok(())) => {
                    let packet = self.pending.pop_front().expect("checked non-empty");
                    self.tx
                        .send_item(packet)
                        .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
                }
                Poll::Ready(Err(_)) => {
                    return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
        Poll::Ready(Ok(()))
    }

    fn write(&mut self, packets: &[Transmit<'_>]) -> io::Result<()> {
        for packet in packets {
            let mut bytes = Vec::with_capacity(
                packet.head.len() + packet.body.iter().map(|piece| piece.len()).sum::<usize>(),
            );
            bytes.extend_from_slice(packet.head);
            for piece in packet.body {
                bytes.extend_from_slice(piece);
            }
            self.pending.push_back(Bytes::from(bytes));
        }
        Ok(())
    }
}

// --- SOCKS5 ---

async fn handle_socks_client(
    mut client: TcpStream,
    stack: Stack,
    auth: Option<Arc<SocksAuth>>,
    cancel: CancellationToken,
) -> io::Result<()> {
    let authed = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        result = socks_auth(&mut client, auth.as_deref()) => result?,
    };
    if !authed {
        return Ok(());
    }
    let mut head = [0u8; 4];
    tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        result = client.read_exact(&mut head) => result?,
    };
    if head[0] != 5 || head[2] != 0 {
        socks_reply(&mut client, 1, None).await?;
        return Ok(());
    }
    let cmd = head[1];
    let atyp = head[3];
    let raw_addr = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        result = read_raw_socks_address(&mut client, atyp) => result,
    };
    let raw_addr = match raw_addr {
        Some(Ok(addr)) => addr,
        Some(Err(code)) => {
            socks_reply(&mut client, code, None).await?;
            return Ok(());
        }
        None => return Ok(()),
    };
    match cmd {
        1 => {
            let target = tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                result = resolve_socks_target(raw_addr) => result,
            };
            match target {
                Ok(addr) => socks_connect(client, stack, addr, cancel).await,
                Err(code) => {
                    socks_reply(&mut client, code, None).await?;
                    Ok(())
                }
            }
        }
        3 => socks_udp_associate(client, stack, cancel).await,
        _ => {
            socks_reply(&mut client, 7, None).await?;
            Ok(())
        }
    }
}

async fn socks_auth(stream: &mut TcpStream, auth: Option<&SocksAuth>) -> io::Result<bool> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    if head[0] != 5 || head[1] == 0 {
        return Ok(false);
    }
    let mut methods = vec![0u8; head[1] as usize];
    stream.read_exact(&mut methods).await?;
    let Some(auth) = auth else {
        if !methods.contains(&0) {
            stream.write_all(&[5, 0xff]).await?;
            return Ok(false);
        }
        stream.write_all(&[5, 0]).await?;
        return Ok(true);
    };
    if !methods.contains(&2) {
        stream.write_all(&[5, 0xff]).await?;
        return Ok(false);
    }
    stream.write_all(&[5, 2]).await?;
    let mut version = [0u8; 2];
    stream.read_exact(&mut version).await?;
    if version[0] != 1 {
        let _ = stream.write_all(&[1, 1]).await;
        return Ok(false);
    }
    let mut user = vec![0u8; version[1] as usize];
    stream.read_exact(&mut user).await?;
    let mut plen = [0u8; 1];
    stream.read_exact(&mut plen).await?;
    let mut pass = vec![0u8; plen[0] as usize];
    stream.read_exact(&mut pass).await?;
    let ok = user == auth.username.as_bytes() && pass == auth.password.as_bytes();
    stream.write_all(&[1, if ok { 0 } else { 1 }]).await?;
    Ok(ok)
}

enum RawSocksAddr {
    V4(SocketAddr),
    Domain(Vec<u8>, u16),
    V6,
}

async fn read_raw_socks_address(
    stream: &mut TcpStream,
    atyp: u8,
) -> Option<Result<RawSocksAddr, u8>> {
    match atyp {
        1 => {
            let mut ip = [0u8; 4];
            let mut port = [0u8; 2];
            if stream.read_exact(&mut ip).await.is_err()
                || stream.read_exact(&mut port).await.is_err()
            {
                return None;
            }
            Some(Ok(RawSocksAddr::V4(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::from(ip)),
                u16::from_be_bytes(port),
            ))))
        }
        3 => {
            let mut len = [0u8; 1];
            if stream.read_exact(&mut len).await.is_err() {
                return None;
            }
            let mut domain = vec![0u8; len[0] as usize];
            let mut port = [0u8; 2];
            if stream.read_exact(&mut domain).await.is_err()
                || stream.read_exact(&mut port).await.is_err()
            {
                return None;
            }
            Some(Ok(RawSocksAddr::Domain(domain, u16::from_be_bytes(port))))
        }
        4 => {
            let mut rest = [0u8; 18];
            if stream.read_exact(&mut rest).await.is_err() {
                return None;
            }
            Some(Ok(RawSocksAddr::V6))
        }
        _ => Some(Err(8)),
    }
}

async fn resolve_socks_target(raw: RawSocksAddr) -> Result<SocketAddr, u8> {
    match raw {
        RawSocksAddr::V4(addr) => Ok(addr),
        RawSocksAddr::Domain(domain, port) => {
            let name = String::from_utf8(domain).map_err(|_| 8u8)?;
            match tokio::net::lookup_host((name.as_str(), port)).await {
                Ok(mut addrs) => addrs.find(|addr| addr.is_ipv4()).ok_or(4u8),
                Err(_) => Err(4),
            }
        }
        // IPv6 destination is unsupported by the IPv4-only mesh.
        RawSocksAddr::V6 => Err(8),
    }
}

async fn socks_reply(
    stream: &mut TcpStream,
    code: u8,
    bound: Option<SocketAddr>,
) -> io::Result<()> {
    let mut reply = [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
    if let Some(addr) = bound
        && let IpAddr::V4(ip) = addr.ip()
    {
        reply[4..8].copy_from_slice(&ip.octets());
        reply[8..10].copy_from_slice(&addr.port().to_be_bytes());
    }
    stream.write_all(&reply).await
}

fn socks_code(error: tcpip::Error) -> u8 {
    match error {
        tcpip::Error::PortUnreachable => 5,
        tcpip::Error::NetworkUnreachable => 3,
        tcpip::Error::HostUnreachable => 4,
        _ => 1,
    }
}

async fn socks_connect(
    mut client: TcpStream,
    stack: Stack,
    target: SocketAddr,
    cancel: CancellationToken,
) -> io::Result<()> {
    if !target.is_ipv4() {
        return socks_reply(&mut client, 8, None).await;
    }
    let mut upstream = match stack
        .tcp_connect(None, target, TcpOptions::default())
        .await
    {
        Ok(stream) => stream,
        Err(error) => {
            let _ = socks_reply(&mut client, socks_code(error), None).await;
            return Ok(());
        }
    };
    socks_reply(&mut client, 0, None).await?;
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = copy_bidirectional(&mut client, &mut upstream) => {}
    }
    Ok(())
}

async fn socks_udp_associate(
    mut client: TcpStream,
    stack: Stack,
    cancel: CancellationToken,
) -> io::Result<()> {
    let host_socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
    let bound = host_socket.local_addr()?;
    let stack_socket = stack
        .udp_bind(Local::Port(0), UdpOptions::default())
        .map_err(io::Error::from)?;
    socks_reply(&mut client, 0, Some(bound)).await?;

    let client_addr: Arc<StdMutex<Option<SocketAddr>>> = Arc::new(StdMutex::new(None));
    let session_cancel = cancel.child_token();

    let host = {
        let socket = host_socket.clone();
        let stack_socket = stack_socket.clone();
        let client_addr = client_addr.clone();
        let token = session_cancel.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65535];
            loop {
                let (len, from) = tokio::select! {
                    _ = token.cancelled() => break,
                    result = socket.recv_from(&mut buf) => match result {
                        Ok(value) => value,
                        Err(_) => break,
                    },
                };
                if let Ok(mut guard) = client_addr.lock() {
                    *guard = Some(from);
                }
                if len < 10 || buf[0] != 0 || buf[1] != 0 || buf[2] != 0 || buf[3] != 1 {
                    continue;
                }
                let dst_ip = Ipv4Addr::new(buf[4], buf[5], buf[6], buf[7]);
                let dst_port = u16::from_be_bytes([buf[8], buf[9]]);
                let dst = SocketAddr::new(IpAddr::V4(dst_ip), dst_port);
                let payload = Bytes::copy_from_slice(&buf[10..len]);
                if stack_socket.send_to(payload, dst).await.is_err() {
                    continue;
                }
            }
        })
    };

    let replies = {
        let socket = host_socket;
        let token = session_cancel.clone();
        tokio::spawn(async move {
            loop {
                let datagram = tokio::select! {
                    _ = token.cancelled() => break,
                    result = stack_socket.recv() => match result {
                        Ok(datagram) => datagram,
                        Err(_) => break,
                    },
                };
                let Some(peer) = client_addr.lock().ok().and_then(|guard| *guard) else {
                    continue;
                };
                let IpAddr::V4(ip) = datagram.src.ip() else {
                    continue;
                };
                let mut packet = Vec::with_capacity(10 + datagram.payload.len());
                packet.extend_from_slice(&[0, 0, 0, 1]);
                packet.extend_from_slice(&ip.octets());
                packet.extend_from_slice(&datagram.src.port().to_be_bytes());
                packet.extend_from_slice(&datagram.payload);
                if socket.send_to(&packet, peer).await.is_err() {
                    break;
                }
            }
        })
    };

    // The TCP control connection keeps the UDP association alive.
    let mut scratch = [0u8; 1];
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            result = client.read(&mut scratch) => match result {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            },
        }
    }
    session_cancel.cancel();
    let _ = tokio::join!(host, replies);
    Ok(())
}

// --- Inbound forwarding ---

async fn run_tcp_forward(
    listener: tcpip::TcpListener,
    local_addr: SocketAddr,
    cancel: CancellationToken,
    tasks: TaskTracker,
) {
    loop {
        let incoming = tokio::select! {
            _ = cancel.cancelled() => break,
            result = listener.accept() => match result {
                Ok(incoming) => incoming,
                Err(_) => break,
            },
        };
        let cancel = cancel.clone();
        if cancel.is_cancelled() {
            break;
        }
        tasks.spawn(async move {
            let mut stream = tokio::select! {
                _ = cancel.cancelled() => return,
                result = incoming.accept() => match result {
                    Ok(stream) => stream,
                    Err(_) => return,
                },
            };
            let mut local = tokio::select! {
                _ = cancel.cancelled() => return,
                result = TcpStream::connect(local_addr) => match result {
                    Ok(local) => local,
                    Err(_) => return,
                },
            };
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = copy_bidirectional(&mut stream, &mut local) => {}
            }
        });
    }
}

struct UdpSession {
    socket: Arc<UdpSocket>,
    cancel: CancellationToken,
    last_seen: Instant,
}

async fn run_udp_forward(
    incoming: tcpip::UdpSocket,
    local_addr: SocketAddr,
    cancel: CancellationToken,
    tasks: TaskTracker,
) {
    let mut sessions: HashMap<SocketAddr, UdpSession> = HashMap::new();
    let mut cleanup = tokio::time::interval(CLEANUP_INTERVAL);
    cleanup.tick().await;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = cleanup.tick() => {
                let cutoff = Instant::now() - IDLE_UDP_FORWARD;
                sessions.retain(|_, session| {
                    if session.last_seen < cutoff {
                        session.cancel.cancel();
                        false
                    } else {
                        true
                    }
                });
            }
            result = incoming.recv() => {
                let datagram = match result {
                    Ok(datagram) => datagram,
                    Err(_) => break,
                };
                let peer = datagram.src;
                let session = match sessions.entry(peer) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let Ok(socket) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await else {
                            continue;
                        };
                        if socket.connect(local_addr).await.is_err() {
                            continue;
                        }
                        let socket = Arc::new(socket);
                        let session_cancel = cancel.child_token();
                        let socket_task = socket.clone();
                        let replies = incoming.clone();
                        let token = session_cancel.clone();
                        tasks.spawn(async move {
                            let mut buf = vec![0u8; 65535];
                            loop {
                                let n = tokio::select! {
                                    _ = token.cancelled() => break,
                                    result = socket_task.recv(&mut buf) => match result {
                                        Ok(n) => n,
                                        Err(_) => break,
                                    },
                                };
                                let payload = Bytes::copy_from_slice(&buf[..n]);
                                if replies.send_to(payload, peer).await.is_err() {
                                    break;
                                }
                            }
                        });
                        entry.insert(UdpSession {
                            socket,
                            cancel: session_cancel,
                            last_seen: Instant::now(),
                        })
                    }
                };
                session.last_seen = Instant::now();
                if session.socket.send(&datagram.payload).await.is_err()
                    && let Some(session) = sessions.remove(&peer)
                {
                    session.cancel.cancel();
                }
            }
        }
    }
    for (_, session) in sessions {
        session.cancel.cancel();
    }
}
