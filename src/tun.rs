//! TUN device abstraction.
//!
//! [`TunReader`]/[`TunWriter`] are generic (monomorphized) so the data plane has
//! no dynamic dispatch, and tests can inject [`ChannelTun`] without root.

use std::{future::Future, io, sync::Arc};
#[cfg(not(target_os = "android"))]
use std::net::Ipv4Addr;

use bytes::{Bytes, BytesMut};
use ipnet::Ipv4Net;
use tokio::sync::mpsc;
#[cfg(not(target_os = "android"))]
use tracing::info;

#[cfg(not(target_os = "android"))]
use crate::{VpnError, config::InterfaceConfig};
use crate::datapath::{BATCH_SIZE, SLAB_CAPACITY};

/// One frame exchanged with the TUN device.
#[derive(Clone, Debug)]
pub enum TunFrame {
    /// Plain L3 IPv4 packet (no `virtio_net_hdr` prefix).
    Ip(Bytes),
    /// Linux `IFF_VNET_HDR` frame: 10-byte `virtio_net_hdr` followed by an IPv4
    /// packet (possibly a TCP/UDP GSO super-packet).
    Vnet(Bytes),
}

impl TunFrame {
    /// Underlying IPv4 bytes (strips the 10-byte `virtio_net_hdr` if present).
    #[inline]
    pub fn ip_slice(&self) -> &[u8] {
        match self {
            Self::Ip(b) => b,
            Self::Vnet(b) => b.get(crate::packet::VNET_HDR_LEN..).unwrap_or(&[]),
        }
    }

    /// Byte length of the IPv4 payload (excluding `virtio_net_hdr`).
    #[inline]
    pub fn ip_len(&self) -> usize {
        self.ip_slice().len()
    }
}

/// Source of outbound IP packets (what the OS sends into the tunnel).
pub trait TunReader: Send + 'static {
    /// Whether frames yielded by this reader carry a 10-byte Linux `virtio_net_hdr`.
    fn supports_vnet(&self) -> bool {
        false
    }

    /// Appends at least one frame to `out`, carving storage from `slab`.
    fn recv_batch(
        &mut self,
        out: &mut Vec<TunFrame>,
        slab: &mut BytesMut,
    ) -> impl Future<Output = io::Result<usize>> + Send;
}

/// Sink for inbound IP packets (delivered to the OS).
pub trait TunWriter: Send + 'static {
    /// Whether this writer can accept `TunFrame::Vnet` frames directly.
    fn supports_vnet(&self) -> bool {
        false
    }

    fn write_batch(&mut self, packets: &[TunFrame]) -> impl Future<Output = io::Result<()>> + Send;
}

/// Copies one frame into the shared slab and returns the frozen view.
/// A fresh slab is started when the current one is exhausted (earlier
/// slices keep the old allocation alive until they are dropped).
#[inline]
fn slice_from_slab(slab: &mut BytesMut, pkt: &[u8]) -> Bytes {
    if slab.capacity() - slab.len() < pkt.len() {
        *slab = BytesMut::with_capacity(SLAB_CAPACITY.max(pkt.len()));
    }
    slab.extend_from_slice(pkt);
    slab.split().freeze()
}
/// Facts about a created TUN device.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TunInfo {
    pub name: String,
    pub mtu: u16,
    pub offload: bool,
}

/// Real OS TUN device backed by `tun-rs`.
pub struct RealTun;

pub struct RealTunReader {
    dev: Arc<tun_rs::AsyncDevice>,
    /// Zeroed once; each frame is read here and only its bytes are copied
    /// into the slab (no per-packet memset of a 64 KiB buffer).
    buf: Vec<u8>,
    #[cfg(target_os = "linux")]
    vnet_hdr: bool,
}
/// Owned by exactly one writer task: `tun-rs` supports a single waker per direction.
pub struct RealTunWriter {
    dev: Arc<tun_rs::AsyncDevice>,
    #[cfg(target_os = "linux")]
    offload: Option<OffloadTx>,
}

#[cfg(target_os = "linux")]
struct OffloadTx {
    gro: tun_rs::GROTable,
    scratch: Vec<Vec<u8>>,
}

/// Whether a configured TUN name can be requested directly on the target OS.
/// macOS requires `utun[N]` and FreeBSD/OpenBSD/NetBSD require `tun<N>`;
/// other names (such as the default `p2pvpn0`) let the kernel assign a free unit.
#[cfg(not(target_os = "android"))]
fn should_pass_tun_name(name: &str) -> bool {
    if cfg!(target_os = "macos") {
        name.starts_with("utun")
    } else if cfg!(any(
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )) {
        is_bsd_tun_name(name)
    } else {
        true
    }
}

#[cfg(not(target_os = "android"))]
fn is_bsd_tun_name(name: &str) -> bool {
    name.strip_prefix("tun")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

impl RealTun {
    #[cfg(not(target_os = "android"))]
    fn builder(cfg: &InterfaceConfig, subnet: Ipv4Net) -> tun_rs::DeviceBuilder {
        let mut b = tun_rs::DeviceBuilder::new();
        if should_pass_tun_name(&cfg.name) {
            b = b.name(cfg.name.clone());
        }
        #[cfg(target_os = "windows")]
        {
            // 8 MiB Wintun ring buffer (up from 2 MiB default) for high throughput.
            b = b.ring_capacity(0x80_0000);
            if let Some(dll) = resolve_wintun_dll() {
                b = b.wintun_file(dll.to_string_lossy().into_owned());
            }
        }
        b.ipv4(cfg.ip, subnet.prefix_len(), None::<Ipv4Addr>)
            .mtu(cfg.mtu)
            .layer(tun_rs::Layer::L3)
    }

    /// Creates and configures the device (requires root/CAP_NET_ADMIN).
    #[cfg(not(target_os = "android"))]
    pub fn create(
        cfg: &InterfaceConfig,
        subnet: Ipv4Net,
    ) -> Result<(RealTunReader, RealTunWriter, TunInfo), VpnError> {
        // Offload (IFF_VNET_HDR) and the txqueuelen ioctl are optimizations:
        // some kernels/containers refuse them (e.g. SIOCSIFTXQLEN is EPERM in
        // user namespaces), so degrade step by step instead of failing.
        #[cfg(target_os = "linux")]
        let (dev, offload) = {
            let mut attempts = Vec::with_capacity(4);
            if cfg.offload {
                attempts.extend([(true, true), (true, false)]);
            }
            attempts.extend([(false, true), (false, false)]);
            let mut last_err = None;
            let mut built = None;
            for (offload, txq) in attempts {
                let mut b = Self::builder(cfg, subnet).offload(offload);
                if txq {
                    b = b.tx_queue_len(1000);
                }
                match b.build_async() {
                    Ok(dev) => {
                        built = Some((dev, offload));
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(offload, txqueuelen = txq, "TUN setup attempt failed: {e}");
                        last_err = Some(e);
                    }
                }
            }
            match built {
                Some(v) => v,
                None => return Err(last_err.expect("at least one attempt").into()),
            }
        };
        #[cfg(not(target_os = "linux"))]
        let (dev, offload) = (Self::builder(cfg, subnet).build_async()?, false);
        let dev = Arc::new(dev);
        let name = dev.name().unwrap_or_else(|_| cfg.name.clone());
        if cfg.lan_discovery {
            configure_lan_discovery(&dev, &name, subnet);
        }
        info!(%name, mtu = cfg.mtu, offload, lan_discovery = cfg.lan_discovery, "TUN device up");
        Ok(Self::split(dev, name, cfg.mtu, offload))
    }

    /// The OS owns interface configuration. Adopt the duplicate, not Java's descriptor.
    #[cfg(target_os = "android")]
    pub(crate) fn from_vpn_service(
        fd: std::os::fd::OwnedFd,
        mtu: u16,
    ) -> io::Result<(RealTunReader, RealTunWriter, TunInfo)> {
        use std::os::fd::IntoRawFd;
        // SAFETY: this is an owned duplicate of VpnService.establish()'s raw IP TUN.
        let dev = unsafe { tun_rs::AsyncDevice::from_fd(fd.into_raw_fd()) }?;
        Ok(Self::split(Arc::new(dev), "Android VPN".into(), mtu, false))
    }

    fn split(
        dev: Arc<tun_rs::AsyncDevice>,
        name: String,
        mtu: u16,
        offload: bool,
    ) -> (RealTunReader, RealTunWriter, TunInfo) {
        #[cfg(target_os = "linux")]
        let buf_len = if offload {
            tun_rs::VIRTIO_NET_HDR_LEN + 65535
        } else {
            mtu as usize + 64
        };
        #[cfg(not(target_os = "linux"))]
        let buf_len = mtu as usize + 64;
        let reader = RealTunReader {
            dev: dev.clone(),
            buf: vec![0; buf_len],
            #[cfg(target_os = "linux")]
            vnet_hdr: offload,
        };
        let writer = RealTunWriter {
            dev,
            #[cfg(target_os = "linux")]
            offload: offload.then(|| OffloadTx {
                gro: tun_rs::GROTable::new(),
                scratch: Vec::new(),
            }),
        };
        (reader, writer, TunInfo { name, mtu, offload })
    }
}

/// Best-effort OS-level setup for LAN game/service discovery (e.g. Minecraft
/// Java `224.0.2.60:4445`): sets the TUN broadcast address and installs a host
/// route for `224.0.2.60/32` so multicast announcements enter the VPN without
/// touching physical-LAN mDNS (`224.0.0.251`) or UPnP/SSDP (`239.255.255.250`).
/// Routes attached to the TUN device are removed automatically by the kernel
/// when the device closes.
#[cfg(not(target_os = "android"))]
fn configure_lan_discovery(dev: &tun_rs::AsyncDevice, name: &str, subnet: Ipv4Net) {
    let _ = (dev, name, subnet);
    #[cfg(target_os = "linux")]
    {
        if let Err(e) = dev.set_broadcast(std::net::IpAddr::V4(subnet.broadcast())) {
            tracing::debug!(%name, "setting TUN broadcast address skipped: {e}");
        }
        let mc = format!("{}/32", crate::packet::MINECRAFT_LAN_MULTICAST);
        let ip_bin = ip_bin();
        match std::process::Command::new(ip_bin)
            .args(["route", "replace", &mc, "dev", name])
            .output()
        {
            Ok(out) if out.status.success() => {
                info!(%name, route = %mc, "LAN discovery multicast route active");
            }
            Ok(out) => {
                let msg = String::from_utf8_lossy(&out.stderr);
                tracing::warn!(%name, route = %mc, err = %msg.trim(), "could not add LAN discovery multicast route");
            }
            Err(e) => {
                tracing::warn!(%name, route = %mc, "could not invoke `{ip_bin}` for LAN discovery route: {e}");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mc = crate::packet::MINECRAFT_LAN_MULTICAST.to_string();
        match std::process::Command::new("/sbin/route")
            .args(["-n", "add", "-host", &mc, "-interface", name])
            .output()
        {
            Ok(out) if out.status.success() => {
                info!(%name, route = %mc, "LAN discovery multicast route active");
            }
            Ok(out) => {
                let msg = String::from_utf8_lossy(&out.stderr);
                tracing::debug!(%name, route = %mc, err = %msg.trim(), "could not add LAN discovery multicast route");
            }
            Err(e) => {
                tracing::debug!(%name, route = %mc, "could not invoke /sbin/route: {e}");
            }
        }
    }
    #[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        let mc = crate::packet::MINECRAFT_LAN_MULTICAST;
        let route =
            route_manager::Route::new(std::net::IpAddr::V4(mc), 32).with_if_name(name.to_string());
        match route_manager::RouteManager::new().and_then(|mut m| m.add(&route)) {
            Ok(()) => {
                info!(%name, route = %mc, "LAN discovery multicast route active");
            }
            Err(e) => {
                tracing::debug!(%name, route = %mc, "could not add LAN discovery multicast route: {e}");
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let mc = format!("{}/32", crate::packet::MINECRAFT_LAN_MULTICAST);
        match std::process::Command::new("netsh")
            .args([
                "interface",
                "ipv4",
                "add",
                "route",
                &mc,
                &format!("interface={name}"),
                "store=active",
            ])
            .output()
        {
            Ok(out) if out.status.success() => {
                info!(%name, route = %mc, "LAN discovery multicast route active");
            }
            Ok(out) => {
                let msg = String::from_utf8_lossy(&out.stderr);
                tracing::debug!(%name, route = %mc, err = %msg.trim(), "could not add LAN discovery multicast route");
            }
            Err(e) => {
                tracing::debug!(%name, route = %mc, "could not invoke netsh for LAN discovery route: {e}");
            }
        }
    }
}

/// Locates the `ip` binary (NixOS and distros with `/sbin` off `PATH` included).
#[cfg(target_os = "linux")]
fn ip_bin() -> &'static str {
    [
        "/run/current-system/sw/bin/ip",
        "/usr/sbin/ip",
        "/sbin/ip",
        "/usr/bin/ip",
        "ip",
    ]
    .into_iter()
    .find(|p| *p == "ip" || std::path::Path::new(p).exists())
    .unwrap_or("ip")
}

/// Kernel route metric for remote federated subnets: higher than the TUN's own
/// connected route (metric 0), so a multi-mesh node's directly attached subnet always wins.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const REMOTE_ROUTE_METRIC: &str = "100";

/// Best-effort: routes a remote federated `subnet` into `tun_name`.
pub fn install_remote_subnet_route(tun_name: &str, subnet: Ipv4Net) {
    run_route_cmd(tun_name, subnet, true);
}

/// Best-effort: removes a route installed by [`install_remote_subnet_route`].
pub fn remove_remote_subnet_route(tun_name: &str, subnet: Ipv4Net) {
    run_route_cmd(tun_name, subnet, false);
}

fn run_route_cmd(tun_name: &str, subnet: Ipv4Net, add: bool) {
    let net = subnet.trunc().to_string();
    #[cfg(target_os = "linux")]
    let (prog, args): (&str, Vec<String>) = (
        ip_bin(),
        vec![
            "route".into(),
            if add { "replace" } else { "del" }.into(),
            net.clone(),
            "dev".into(),
            tun_name.into(),
            "metric".into(),
            REMOTE_ROUTE_METRIC.into(),
        ],
    );
    #[cfg(target_os = "macos")]
    let (prog, args): (&str, Vec<String>) = (
        "/sbin/route",
        vec![
            "-n".into(),
            if add { "add" } else { "delete" }.into(),
            "-net".into(),
            net.clone(),
            "-interface".into(),
            tun_name.into(),
        ],
    );
    #[cfg(target_os = "windows")]
    let (prog, args): (&str, Vec<String>) = (
        "netsh",
        vec![
            "interface".into(),
            "ipv4".into(),
            if add { "add" } else { "delete" }.into(),
            "route".into(),
            net.clone(),
            format!("interface={tun_name}"),
            format!("metric={REMOTE_ROUTE_METRIC}"),
            "store=active".into(),
        ],
    );
    #[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        let route = route_manager::Route::new(
            std::net::IpAddr::V4(subnet.network()),
            subnet.prefix_len(),
        )
        .with_if_name(tun_name.to_string());
        let res = route_manager::RouteManager::new().and_then(|mut m| {
            if add {
                m.add(&route)
            } else {
                m.delete(&route)
            }
        });
        match res {
            Ok(()) => {
                info!(tun = %tun_name, route = %net, add, "remote subnet route updated");
            }
            Err(e) if add => {
                tracing::warn!(tun = %tun_name, route = %net, "could not add remote subnet route: {e}");
            }
            Err(e) => {
                tracing::debug!(tun = %tun_name, route = %net, "could not remove remote subnet route: {e}");
            }
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        let _ = add;
        tracing::debug!(tun = %tun_name, route = %net, "remote subnet routes unsupported on this OS");
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let action = if add { "add" } else { "remove" };
        match std::process::Command::new(prog).args(&args).output() {
            Ok(out) if out.status.success() => {
                info!(tun = %tun_name, route = %net, add, "remote subnet route updated");
            }
            Ok(out) => {
                let msg = String::from_utf8_lossy(&out.stderr);
                if add {
                    tracing::warn!(tun = %tun_name, route = %net, err = %msg.trim(), "could not add remote subnet route");
                } else {
                    // The kernel drops routes with the device; a missing route is expected.
                    tracing::debug!(tun = %tun_name, route = %net, err = %msg.trim(), "could not remove remote subnet route");
                }
            }
            Err(e) => {
                tracing::warn!(tun = %tun_name, route = %net, "could not invoke `{prog}` to {action} remote subnet route: {e}");
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn resolve_wintun_dll() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("P2P_VPN_WINTUN_DLL").map(std::path::PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("wintun.dll");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}
/// Cap batch byte volume so large 64 KiB GSO frames flush promptly.
const MAX_BATCH_BYTES: usize = 512 * 1024;

impl TunReader for RealTunReader {
    fn supports_vnet(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.vnet_hdr
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    async fn recv_batch(
        &mut self,
        out: &mut Vec<TunFrame>,
        slab: &mut BytesMut,
    ) -> io::Result<usize> {
        #[cfg(target_os = "linux")]
        let vnet = self.vnet_hdr;
        #[cfg(not(target_os = "linux"))]
        let vnet = false;
        let wrap = |b: Bytes| if vnet { TunFrame::Vnet(b) } else { TunFrame::Ip(b) };

        let start = out.len();
        let n = self.dev.recv(&mut self.buf).await?;
        let mut bytes = n;
        out.push(wrap(slice_from_slab(slab, &self.buf[..n])));
        while out.len() - start < BATCH_SIZE && bytes < MAX_BATCH_BYTES {
            match self.dev.try_recv(&mut self.buf) {
                Ok(n) => {
                    bytes += n;
                    out.push(wrap(slice_from_slab(slab, &self.buf[..n])));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    tracing::debug!("tun drain error: {e}");
                    break;
                }
            }
        }
        Ok(out.len() - start)
    }
}

impl RealTunWriter {
    #[cfg(target_os = "linux")]
    async fn flush_ip_gro(&mut self, pkts: &[TunFrame]) -> io::Result<()> {
        let Some(tx) = self.offload.as_mut() else {
            return Ok(());
        };
        use tun_rs::VIRTIO_NET_HDR_LEN;
        if tx.scratch.len() < pkts.len() {
            tx.scratch.resize_with(pkts.len(), Vec::new);
        }
        for (buf, pkt) in tx.scratch.iter_mut().zip(pkts) {
            buf.clear();
            buf.resize(VIRTIO_NET_HDR_LEN, 0);
            buf.extend_from_slice(pkt.ip_slice());
        }
        self.dev
            .send_multiple(
                &mut tx.gro,
                &mut tx.scratch[..pkts.len()],
                VIRTIO_NET_HDR_LEN,
            )
            .await?;
        Ok(())
    }
}

impl TunWriter for RealTunWriter {
    fn supports_vnet(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.offload.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    async fn write_batch(&mut self, packets: &[TunFrame]) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if self.offload.is_some() {
            // Vnet frames bypass GRO. Flush the borrowed IP run before each
            // such frame so mixed batches reach the kernel in wire order.
            let mut result = Ok(());
            let mut start = 0;
            for (i, frame) in packets.iter().enumerate() {
                if let TunFrame::Vnet(b) = frame {
                    if start < i
                        && let Err(e) = self.flush_ip_gro(&packets[start..i]).await
                    {
                        result = Err(e);
                    }
                    if let Err(e) = self.dev.send(b).await {
                        result = Err(e);
                    }
                    start = i + 1;
                }
            }
            if start < packets.len()
                && let Err(e) = self.flush_ip_gro(&packets[start..]).await
            {
                result = Err(e);
            }
            return result;
        }
        let mut result = Ok(());
        for pkt in packets {
            if let Err(e) = self.dev.send(pkt.ip_slice()).await {
                result = Err(e);
            }
        }
        result
    }
}

/// In-memory TUN for tests and benchmarks.
pub struct ChannelTun;

pub struct ChannelTunReader {
    rx: mpsc::Receiver<Bytes>,
}

pub struct ChannelTunWriter {
    tx: mpsc::Sender<Bytes>,
}

/// The "kernel" side of a [`ChannelTun`].
pub struct ChannelTunHandle {
    /// Inject packets as if the OS routed them into the tunnel.
    pub tx_in: mpsc::Sender<Bytes>,
    /// Packets the VPN delivered to the OS.
    pub rx_out: mpsc::Receiver<Bytes>,
}

impl ChannelTun {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(capacity: usize) -> (ChannelTunReader, ChannelTunWriter, ChannelTunHandle) {
        let (tx_in, rx) = mpsc::channel(capacity);
        let (tx, rx_out) = mpsc::channel(capacity);
        (
            ChannelTunReader { rx },
            ChannelTunWriter { tx },
            ChannelTunHandle { tx_in, rx_out },
        )
    }
}

impl TunReader for ChannelTunReader {
    async fn recv_batch(
        &mut self,
        out: &mut Vec<TunFrame>,
        _slab: &mut BytesMut,
    ) -> io::Result<usize> {
        let first = self
            .rx
            .recv()
            .await
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
        out.push(TunFrame::Ip(first));
        let mut n = 1;
        while n < BATCH_SIZE {
            match self.rx.try_recv() {
                Ok(p) => {
                    out.push(TunFrame::Ip(p));
                    n += 1;
                }
                Err(_) => break,
            }
        }
        Ok(n)
    }
}

impl TunWriter for ChannelTunWriter {
    async fn write_batch(&mut self, packets: &[TunFrame]) -> io::Result<()> {
        for p in packets {
            let bytes = match p {
                TunFrame::Ip(b) => b.clone(),
                TunFrame::Vnet(b) => b.slice(crate::packet::VNET_HDR_LEN..),
            };
            self.tx
                .send(bytes)
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bsd_tun_name_matches_only_numbered_tun_units() {
        assert!(is_bsd_tun_name("tun0"));
        assert!(is_bsd_tun_name("tun12"));
        assert!(!is_bsd_tun_name("tun"));
        assert!(!is_bsd_tun_name("tun0a"));
        assert!(!is_bsd_tun_name("p2pvpn0"));
        assert!(!is_bsd_tun_name("utun0"));
    }
}
