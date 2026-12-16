//! Shared tray menu, native Windows/macOS icons, Linux StatusNotifierItem and URI handoff.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
};

use eframe::egui;
#[cfg(unix)]
use serde::{Deserialize, Serialize};
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
use tokio::sync::mpsc as tokio_mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(super) enum TrayCommand {
    ToggleVisible,
    Show,
    OpenUri(String),
    CopyVirtualIp,
    CopyInvite,
    OpenSettings,
    ServiceStart,
    ServiceStop,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TrayLabels {
    pub show_window: &'static str,
    pub hide_window: &'static str,
    pub copy_ip: &'static str,
    pub copy_invite: &'static str,
    pub start_service: &'static str,
    pub stop_service: &'static str,
    pub settings: &'static str,
    pub quit: &'static str,
    pub status_online: &'static str,
    pub status_offline: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TrayState {
    pub visible: bool,
    pub can_hide: bool,
    pub online: bool,
    pub network_name: Option<String>,
    pub local_ip: Option<String>,
    pub connected_peers: usize,
    pub service_installed: bool,
    pub service_active: bool,
    pub has_config: bool,
    pub labels: TrayLabels,
}

enum Entry {
    Header(String),
    Action(String, TrayCommand),
    Separator,
}

impl TrayState {
    fn accent(&self) -> [u8; 3] {
        if !self.online {
            [110, 148, 224]
        } else if self.connected_peers > 0 {
            [52, 211, 153]
        } else {
            [251, 191, 36]
        }
    }

    fn description(&self) -> String {
        if !self.online {
            return self.labels.status_offline.into();
        }
        let mut text = String::new();
        for part in [self.network_name.as_deref(), self.local_ip.as_deref()]
            .into_iter()
            .flatten()
        {
            text.push_str(part);
            text.push_str(" · ");
        }
        text.push_str(self.labels.status_online);
        text
    }

    fn menu(&self) -> Vec<Entry> {
        use Entry::{Action, Header, Separator};
        use TrayCommand::*;

        let l = &self.labels;
        let mut menu = Vec::with_capacity(10);
        menu.push(Header(self.description()));
        menu.push(if self.visible && self.can_hide {
            Action(l.hide_window.into(), ToggleVisible)
        } else {
            Action(l.show_window.into(), Show)
        });
        if self.local_ip.is_some() || self.online || self.has_config {
            menu.push(Separator);
            if let Some(ip) = &self.local_ip {
                menu.push(Action(format!("{} ({ip})", l.copy_ip), CopyVirtualIp));
            }
            if self.online || self.has_config {
                menu.push(Action(l.copy_invite.into(), CopyInvite));
            }
        }
        if self.service_installed {
            menu.push(Separator);
            menu.push(if self.service_active {
                Action(l.stop_service.into(), ServiceStop)
            } else {
                Action(l.start_service.into(), ServiceStart)
            });
        }
        menu.push(Separator);
        menu.push(Action(l.settings.into(), OpenSettings));
        menu.push(Action(l.quit.into(), Quit));
        menu
    }
}

pub(super) struct TrayHandle {
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    ))]
    tx: tokio_mpsc::UnboundedSender<TrayState>,
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    ))]
    active: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    native: native::NativeTray,
}

impl TrayHandle {
    pub(super) fn update(&self, state: TrayState) {
        #[cfg(any(
            target_os = "linux",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
        ))]
        let _ = self.tx.send(state);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Err(err) = self.native.update(&state) {
            tracing::warn!("could not update tray: {err}");
        }
    }

    pub(super) fn is_active(&self) -> bool {
        #[cfg(any(
            target_os = "linux",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
        ))]
        return self.active.load(Ordering::Relaxed);
        #[cfg(not(any(
            target_os = "linux",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
        )))]
        cfg!(any(target_os = "macos", target_os = "windows"))
    }
}

#[cfg(unix)]
#[derive(Serialize, Deserialize)]
struct UiHandoffMsg {
    show: bool,
    uri: Option<String>,
}

/// Per-user Unix socket used to wake a running tray UI and hand off `dpvn:` links.
#[cfg(unix)]
pub(super) fn ui_handoff_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return dir.join("p2p-vpn-ui.sock");
    }
    let uid = p2p_vpn::service::current_uid_gid().map_or(0, |(u, _)| u);
    PathBuf::from(format!("/tmp/p2p-vpn-ui-{uid}.sock"))
}

/// If another UI instance is already running in the tray, notifies it (forwarding `uri`) and returns `true`.
#[cfg(unix)]
pub(super) fn try_handoff_to_running_ui(show: bool, uri: Option<&str>) -> bool {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let path = ui_handoff_socket_path();
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let msg = UiHandoffMsg {
        show,
        uri: uri.map(ToOwned::to_owned),
    };
    let Ok(mut bytes) = serde_json::to_vec(&msg) else {
        return false;
    };
    bytes.push(b'\n');
    stream.write_all(&bytes).is_ok()
}

#[cfg(not(unix))]
pub(super) fn try_handoff_to_running_ui(_show: bool, _uri: Option<&str>) -> bool {
    false
}

/// Listens on the per-user UI socket so clicking `dpvn:` links or re-launching `p2p-vpn ui`
/// wakes the existing tray window immediately.
#[cfg(unix)]
pub(super) fn spawn_uri_listener(
    rt: &tokio::runtime::Handle,
    ctx: egui::Context,
    tx_cmd: std_mpsc::Sender<TrayCommand>,
    cancel: CancellationToken,
) -> Arc<AtomicBool> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    use tokio::net::UnixListener;

    let bound = Arc::new(AtomicBool::new(false));
    let bound_bg = bound.clone();
    let path = ui_handoff_socket_path();
    rt.spawn(async move {
        if path.exists() {
            // Only replace if no live listener is answering.
            if tokio::net::UnixStream::connect(&path).await.is_ok() {
                return;
            }
            let _ = std::fs::remove_file(&path);
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(listener) = UnixListener::bind(&path) else {
            return;
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        bound_bg.store(true, Ordering::Relaxed);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                res = listener.accept() => {
                    let Ok((stream, _)) = res else { continue };
                    let mut line = String::new();
                    let mut rd = BufReader::new(stream.take(64 * 1024));
                    if rd.read_line(&mut line).await.is_ok()
                        && let Ok(msg) = serde_json::from_str::<UiHandoffMsg>(line.trim())
                    {
                        if let Some(uri) = msg.uri.filter(|u| !u.trim().is_empty()) {
                            let _ = tx_cmd.send(TrayCommand::OpenUri(uri));
                        } else if msg.show {
                            let _ = tx_cmd.send(TrayCommand::Show);
                        }
                        ctx.request_repaint();
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&path);
        bound_bg.store(false, Ordering::Relaxed);
    });
    bound
}

#[cfg(not(unix))]
pub(super) fn spawn_uri_listener(
    _rt: &tokio::runtime::Handle,
    _ctx: egui::Context,
    _tx_cmd: std_mpsc::Sender<TrayCommand>,
    _cancel: CancellationToken,
) -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

/// Removes the per-user UI handoff socket synchronously on shutdown if this process bound it.
pub(super) fn cleanup_uri_socket(bound: &AtomicBool) {
    #[cfg(unix)]
    if bound.swap(false, Ordering::Relaxed) {
        let _ = std::fs::remove_file(ui_handoff_socket_path());
    }
    #[cfg(not(unix))]
    let _ = bound;
}

/// Spawns the StatusNotifierItem tray icon on `rt` (Linux and *BSD desktops).
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
pub(super) fn spawn_tray(
    rt: &tokio::runtime::Handle,
    ctx: egui::Context,
    initial: TrayState,
    tx_cmd: std_mpsc::Sender<TrayCommand>,
    cancel: CancellationToken,
) -> Option<TrayHandle> {
    use ksni::TrayMethods;

    let (tx_state, mut rx_state) = tokio_mpsc::unbounded_channel::<TrayState>();
    let active = Arc::new(AtomicBool::new(false));
    let active_bg = active.clone();
    rt.spawn(async move {
        let tray = VpnTray {
            state: initial,
            tx_cmd,
            ctx: ctx.clone(),
            active: active_bg.clone(),
        };
        let handle = match tray.assume_sni_available(false).spawn().await {
            Ok(h) => h,
            Err(e) => {
                tracing::debug!("system tray unavailable: {e}");
                return;
            }
        };
        active_bg.store(true, Ordering::Relaxed);
        ctx.request_repaint();
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    handle.shutdown().await;
                    break;
                }
                maybe = rx_state.recv() => {
                    let Some(mut latest) = maybe else {
                        handle.shutdown().await;
                        break;
                    };
                    while let Ok(newer) = rx_state.try_recv() {
                        latest = newer;
                    }
                    handle.update(|t| t.state = latest).await;
                }
            }
        }
        active_bg.store(false, Ordering::Relaxed);
        ctx.request_repaint();
    });
    Some(TrayHandle {
        tx: tx_state,
        active,
    })
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn spawn_tray(
    _rt: &tokio::runtime::Handle,
    ctx: egui::Context,
    initial: TrayState,
    tx_cmd: std_mpsc::Sender<TrayCommand>,
    _cancel: CancellationToken,
) -> Option<TrayHandle> {
    // AppKit and the Windows message pump must own their icons on the UI thread.
    match native::NativeTray::new(ctx, &initial, tx_cmd) {
        Ok(native) => Some(TrayHandle { native }),
        Err(err) => {
            tracing::warn!("system tray unavailable: {err}");
            None
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "macos",
    target_os = "windows",
)))]
pub(super) fn spawn_tray(
    _rt: &tokio::runtime::Handle,
    _ctx: egui::Context,
    _initial: TrayState,
    _tx_cmd: std_mpsc::Sender<TrayCommand>,
    _cancel: CancellationToken,
) -> Option<TrayHandle> {
    None
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
struct VpnTray {
    state: TrayState,
    tx_cmd: std_mpsc::Sender<TrayCommand>,
    ctx: egui::Context,
    active: Arc<AtomicBool>,
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
impl VpnTray {
    fn send(&self, cmd: TrayCommand) {
        let _ = self.tx_cmd.send(cmd);
        self.ctx.request_repaint();
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
impl ksni::Tray for VpnTray {
    fn id(&self) -> String {
        "p2p-vpn".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }

    fn title(&self) -> String {
        "p2p-vpn".into()
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.active.store(false, Ordering::Relaxed);
        self.ctx.request_repaint();
        true
    }

    fn watcher_online(&self) {
        self.active.store(true, Ordering::Relaxed);
        self.ctx.request_repaint();
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let mut data = render_tray_icon(self.state.accent());
        // StatusNotifierItem expects big-endian ARGB, not RGBA.
        for pixel in data.chunks_exact_mut(4) {
            pixel.rotate_right(1);
        }
        vec![ksni::Icon {
            width: ICON_SIZE as i32,
            height: ICON_SIZE as i32,
            data,
        }]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            description: self.state.description(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::ToggleVisible);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};

        self.state
            .menu()
            .into_iter()
            .map(|entry| match entry {
                Entry::Header(label) => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                Entry::Action(label, cmd) => StandardItem {
                    label,
                    activate: Box::new(move |t: &mut Self| t.send(cmd.clone())),
                    ..Default::default()
                }
                .into(),
                Entry::Separator => MenuItem::Separator,
            })
            .collect()
    }
}

const ICON_SIZE: u32 = 64;
// Rasterized from assets/p2p-vpn.svg at 64px, straight RGBA.
const ICON: &[u8; 64 * 64 * 4] = include_bytes!("../../assets/p2p-vpn.rgba");

pub(super) fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: ICON.to_vec(),
        width: ICON_SIZE,
        height: ICON_SIZE,
    }
}

/// Tint only the two green links; keep the neutral bridge and tile.
pub(super) fn render_tray_icon(accent: [u8; 3]) -> Vec<u8> {
    let mut data = ICON.to_vec();
    for pixel in data.chunks_exact_mut(4) {
        let coverage = i16::from(pixel[1]) - i16::from(pixel[2]) - 6;
        if coverage > 0 {
            for ((channel, target), source) in pixel.iter_mut().zip(accent).zip([64, 226, 172]) {
                let delta = (i16::from(target) - source) * coverage / (226 - 172 - 6);
                *channel = (i16::from(*channel) + delta).clamp(0, 255) as u8;
            }
        }
    }
    data
}
