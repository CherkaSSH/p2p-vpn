//! Native desktop UI (`eframe`/`egui`) for monitoring and managing `p2p-vpn`.

use std::{
    collections::{HashMap, VecDeque},
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc as std_mpsc},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Layout, Margin, Mesh, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, Vec2,
};
use ipnet::Ipv4Net;
use iroh::SecretKey;
use p2p_vpn::{
    config::{
        Config, DEFAULT_MTU, DEFAULT_SUBNET, DEFAULT_TUN_NAME, MAX_MTU, MIN_MTU, NewConfigOpts,
        PeerStateStore, PersistedPeer, StaticPeerConfig, client_control_socket_path,
        default_config_path, is_assignable, local_hostname, parse_endpoint_id, sanitize_hostname,
    },
    invite::InvitePayload,
    ipc::{IpcRequest, IpcResponse, request},
    mesh::{DaemonStatus, PeerStatus, offline_invite},
    unix_ms,
};
use tokio::sync::mpsc as tokio_mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) const POLL_INTERVAL: Duration = Duration::from_secs(1);
pub(crate) const HISTORY_LEN: usize = 60;
pub(crate) const TOAST_TTL: Duration = Duration::from_secs(4);
const SIDEBAR_WIDTH: f32 = 198.0;
const FONT_SEMIBOLD: &str = "semibold";

/// Launches the desktop UI on the main thread; background IPC runs on `rt`.
pub fn run(
    rt: tokio::runtime::Handle,
    config_path: Option<PathBuf>,
    control_sock: Option<PathBuf>,
    minimized: bool,
    uri: Option<String>,
) -> Result<()> {
    if tray::try_handoff_to_running_ui(!minimized || uri.is_some(), uri.as_deref()) {
        return Ok(());
    }

    // Overlap font discovery with native window and graphics initialization.
    rt.spawn_blocking(fonts::base_fonts);

    let is_default_config = config_path.is_none();
    let resolved_config = config_path.unwrap_or_else(default_config_path);

    let options = eframe::NativeOptions {
        viewport: chrome::configure_viewport(
            egui::ViewportBuilder::default()
                .with_title("p2p-vpn")
                .with_icon(tray::app_icon())
                .with_inner_size([1040.0, 680.0])
                .with_min_inner_size([720.0, 500.0]),
        ),
        system_font_fallback: false,
        ..Default::default()
    };

    eframe::run_native(
        "p2p-vpn",
        options,
        Box::new(move |cc| {
            Ok(Box::new(VpnApp::new(
                cc.egui_ctx.clone(),
                rt,
                resolved_config,
                is_default_config,
                control_sock,
                minimized && uri.is_none(),
                uri,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("desktop UI failed: {e}"))
}


pub(crate) mod activity;
mod app;
mod cards;
mod chrome;
mod chart;
mod dashboard;
mod federation;
mod fonts;
pub(crate) mod i18n;
mod invite;
pub(crate) mod logic;
mod peer_table;
mod profiles;
mod security;
pub(crate) mod settings;
mod setup;
mod static_peers;
pub(crate) mod theme;
mod topology;
mod tray;
mod widgets;
pub(crate) mod worker;
#[cfg(test)]
mod tests;

use cards::*;
use chart::*;
use fonts::*;
use logic::*;
use peer_table::*;
use topology::*;
use widgets::*;
use worker::*;

use activity::ActivityLog;
use i18n::{fill, tr};
use p2p_vpn::service::{self, ServiceAction, ServiceStatus};
use settings::{AppliedLook, UiSettings};
use theme::pal;
// ---------------------------------------------------------------------------
// Shared state types
// ---------------------------------------------------------------------------

pub(crate) enum WorkerCmd {
    RefreshStatus,
    FetchInvite {
        config_path: PathBuf,
        generation: u64,
    },
    RefreshService,
    RunServiceAction {
        action: ServiceAction,
        config_path: PathBuf,
        sock: PathBuf,
        elevation: service::Elevation,
    },
    SendSecurityIpc {
        req: IpcRequest,
        toast: String,
    },
    FetchHubToken,
    CheckUpdate,
}

pub(crate) enum WorkerEvent {
    Status {
        sock: PathBuf,
        status: DaemonStatus,
        at: Instant,
    },
    Offline {
        sock: PathBuf,
        error: String,
    },
    Invite {
        generation: u64,
        result: std::result::Result<InviteResult, String>,
    },
    ServiceStatus(ServiceStatus),
    ServiceActionDone {
        action: ServiceAction,
        result: std::result::Result<ServiceStatus, service::ElevationError>,
    },
    SecurityIpcDone {
        toast: String,
        result: std::result::Result<DaemonStatus, String>,
    },
    HubToken(std::result::Result<String, String>),
    UpdateChecked(std::result::Result<p2p_vpn::update::UpdateInfo, String>),
}

#[derive(Clone, Debug)]
pub(crate) struct InviteResult {
    pub(crate) token: String,
    pub(crate) payload: InvitePayload,
    pub(crate) live: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PeerRate {
    pub(crate) tx_bps: f64,
    pub(crate) rx_bps: f64,
}

#[derive(Default)]
pub(crate) struct ThroughputTracker {
    pub(crate) last_at: Option<Instant>,
    pub(crate) last_peers: HashMap<String, (u64, u64)>,
    pub(crate) peer_rates: HashMap<String, PeerRate>,
    pub(crate) total_rate: PeerRate,
    pub(crate) history: VecDeque<PeerRate>,
}

#[derive(Clone, Debug)]
pub(crate) struct InitForm {
    pub(crate) name: String,
    pub(crate) subnet: String,
    pub(crate) hostname: String,
    pub(crate) ip: String,
    pub(crate) tun: String,
    pub(crate) mtu: String,
    pub(crate) relays: String,
    pub(crate) mdns: bool,
    pub(crate) force: bool,
}

impl Default for InitForm {
    fn default() -> Self {
        Self {
            name: "p2pvpn".into(),
            subnet: DEFAULT_SUBNET.into(),
            hostname: local_hostname(),
            ip: String::new(),
            tun: DEFAULT_TUN_NAME.into(),
            mtu: DEFAULT_MTU.to_string(),
            relays: String::new(),
            mdns: true,
            force: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct JoinForm {
    pub(crate) token: String,
    pub(crate) hostname: String,
    pub(crate) ip: String,
    pub(crate) tun: String,
    pub(crate) mtu: String,
    pub(crate) force: bool,
}

impl Default for JoinForm {
    fn default() -> Self {
        Self {
            token: String::new(),
            hostname: local_hostname(),
            ip: String::new(),
            tun: DEFAULT_TUN_NAME.into(),
            mtu: DEFAULT_MTU.to_string(),
            force: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PeerForm {
    pub(crate) endpoint_id: String,
    pub(crate) name: String,
    pub(crate) ip: String,
    pub(crate) relays: String,
    pub(crate) direct_addrs: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Dashboard,
    Invite,
    Peers,
    Setup,
    Activity,
    Settings,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupMode {
    Init,
    Join,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PeerViewMode {
    List,
    Topology,
}
/// Explicit window visibility & shutdown state machine.
/// Replaces loose booleans (`window_visible`, `hide_after_first_frame`, `allow_quit`)
/// so illegal transitions (e.g. black-holing a window with no tray, or un-quitting)
/// are unrepresentable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowLifecycle {
    Visible,
    /// Started with `--minimized`: wait for eframe's mandatory first-frame `set_visible(true)`
    /// and active tray registration before hiding; falls back to `Visible` on deadline.
    PendingInitialHide {
        frames_left: u8,
        deadline: Instant,
    },
    HiddenToTray,
    /// Terminal state: ignores show/hide/tray toggles until viewport exits.
    Quitting,
}

impl WindowLifecycle {
    pub(super) fn is_visible(self) -> bool {
        !matches!(self, Self::HiddenToTray)
    }
}

struct Toast {
    message: String,
    is_error: bool,
    until: Instant,
}

struct PrivilegePrompt {
    action: ServiceAction,
    config_path: PathBuf,
    sock: PathBuf,
    command_preview: String,
    password: String,
    show_password: bool,
    focus_requested: bool,
    error: Option<String>,
    busy: bool,
}

impl PrivilegePrompt {
    fn take_password(&mut self) -> String {
        std::mem::take(&mut self.password)
    }

    fn wipe_password(&mut self) {
        let mut bytes = std::mem::take(&mut self.password).into_bytes();
        bytes.fill(0);
    }
}

impl Drop for PrivilegePrompt {
    fn drop(&mut self) {
        self.wipe_password();
    }
}

struct Desktop {
    rt: tokio::runtime::Handle,
    initialized: bool,
}

struct VpnApp {
    config_path: PathBuf,
    is_default_config: bool,
    explicit_sock: Option<PathBuf>,
    last_sock: PathBuf,
    meshes: profiles::MeshPicker,

    tx_cmd: tokio_mpsc::UnboundedSender<WorkerCmd>,
    rx_ev: std_mpsc::Receiver<WorkerEvent>,
    cancel: CancellationToken,

    tab: Tab,
    setup_mode: SetupMode,
    peer_view: PeerViewMode,

    // Live daemon state
    status: Option<DaemonStatus>,
    last_error: Option<String>,
    tracker: ThroughputTracker,
    selected_peer: Option<String>,
    peer_filter: String,

    // On-disk config & persisted peers
    local_config: Option<Config>,
    local_config_err: Option<String>,
    persisted_peers: Vec<PersistedPeer>,

    // Invite state
    invite: Option<InviteResult>,
    invite_loading: bool,
    invite_error: Option<String>,
    invite_gen: u64,
    // Forms
    init_form: InitForm,
    join_form: JoinForm,
    peer_form: PeerForm,
    firewall_form: security::FirewallRuleForm,
    toast: Option<Toast>,

    // Preferences & presentation
    settings: UiSettings,
    /// `None` disables persistence (tests).
    settings_path: Option<PathBuf>,
    applied: Option<AppliedLook>,
    activity: ActivityLog,
    show_shortcuts: bool,

    // System tray and service state
    desktop: Option<Desktop>,
    tray_rx: Option<std_mpsc::Receiver<tray::TrayCommand>>,
    tray_handle: Option<tray::TrayHandle>,
    uri_sock_bound: Arc<AtomicBool>,
    last_tray_state: Option<tray::TrayState>,
    window_state: WindowLifecycle,
    pending_copy_invite: bool,
    merge_token_input: String,
    service_status: ServiceStatus,
    service_busy: bool,
    privilege_prompt: Option<PrivilegePrompt>,
    update_info: Option<p2p_vpn::update::UpdateInfo>,
    update_checking: bool,
    update_error: Option<String>,
    update_dismissed: bool,
}

#[derive(Clone, Copy)]
enum NavIcon {
    Overview,
    Invite,
    Peers,
    Setup,
    Activity,
    Settings,
}

enum PeerRowAction {
    None,
    ToggleSelect,
    CopyIp(String),
}

struct PeerCols {
    compact: bool,
    peer_x: f32,
    ip_x: f32,
    path_x: f32,
    rtt_x: f32,
    rate_x: f32,
    total_x: f32,
    uptime_x: f32,
}
