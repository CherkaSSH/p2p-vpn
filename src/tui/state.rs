//! TUI application state, keyboard navigation, form editing, and event handling.

use std::{
    path::PathBuf,
    sync::mpsc as std_mpsc,
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use p2p_vpn::{
    config::{Config, PeerStateStore, StaticPeerConfig, TopologyConfig, TopologyRole},
    firewall::{FirewallAction, FirewallConfig, FirewallProto, FirewallRule},
    invite::InvitePayload,
    ipc::IpcRequest,
    mesh::DaemonStatus,
    service::{self, ServiceAction, ServiceStatus},
    unix_ms,
};
use tokio::sync::mpsc as tokio_mpsc;

use crate::ui::{
    InitForm, InviteResult, JoinForm, PeerForm, TOAST_TTL, Tab, ThroughputTracker, WorkerCmd,
    WorkerEvent,
    activity::{ActivityFilter, ActivityLog},
    i18n::{self, Lang, fill, tr},
    logic::{
        ServerConfigForm, apply_init, apply_join, apply_server_config, apply_upsert_peer,
        remove_static_peer,
    },
    settings::UiSettings,
    theme::{self, Accent, ThemeChoice},
    worker::resolve_sock,
};

use super::style::TuiPalette;

pub(super) const SERVER_FIELD_COUNT: usize = 11;
pub(super) const INIT_FIELD_COUNT: usize = 9;
pub(super) const JOIN_FIELD_COUNT: usize = 6;
pub(super) const PEER_FIELD_COUNT: usize = 5;
pub(super) const SETTINGS_ROW_COUNT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PeerView {
    List,
    Topology,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SetupSubTab {
    ServerConfig,
    Init,
    Join,
}

pub(super) struct FwRuleEditor {
    pub action: FirewallAction,
    pub proto: FirewallProto,
    pub ports: String,
    pub peer: String,
    pub comment: String,
    pub field: usize, // 0=action, 1=proto, 2=ports, 3=peer, 4=comment
    pub error: Option<String>,
}

impl Default for FwRuleEditor {
    fn default() -> Self {
        Self {
            action: FirewallAction::Allow,
            proto: FirewallProto::Tcp,
            ports: String::new(),
            peer: String::new(),
            comment: String::new(),
            field: 2,
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct TuiToast {
    pub(super) message: String,
    pub(super) is_error: bool,
    pub(super) until: Instant,
}

pub(super) struct PeerEditor {
    pub(super) editing_existing: bool,
    pub(super) form: PeerForm,
    pub(super) field: usize,
    pub(super) error: Option<String>,
}

pub(super) struct SudoPrompt {
    pub(super) action: ServiceAction,
    pub(super) config_path: PathBuf,
    pub(super) sock: PathBuf,
    pub(super) command_preview: String,
    pub(super) password: String,
    pub(super) show_password: bool,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
}

impl SudoPrompt {
    pub(super) fn take_password(&mut self) -> String {
        std::mem::take(&mut self.password)
    }

    fn wipe_password(&mut self) {
        let mut bytes = std::mem::take(&mut self.password).into_bytes();
        bytes.fill(0);
    }
}

impl Drop for SudoPrompt {
    fn drop(&mut self) {
        self.wipe_password();
    }
}

pub(super) struct TuiApp {
    pub(super) config_path: PathBuf,
    pub(super) is_default_config: bool,
    pub(super) explicit_sock: Option<PathBuf>,
    pub(super) last_sock: PathBuf,

    pub(super) tx_cmd: tokio_mpsc::UnboundedSender<WorkerCmd>,
    pub(super) rx_ev: std_mpsc::Receiver<WorkerEvent>,

    pub(super) tab: Tab,
    pub(super) peer_view: PeerView,
    pub(super) setup_sub: SetupSubTab,

    // Live daemon state
    pub(super) status: Option<DaemonStatus>,
    pub(super) last_error: Option<String>,
    pub(super) tracker: ThroughputTracker,
    pub(super) selected_peer_idx: usize,
    pub(super) inspector_open: bool,
    pub(super) peer_filter: String,
    pub(super) peer_filter_editing: bool,

    // Disk config & persisted peers
    pub(super) local_config: Option<Config>,
    pub(super) local_config_err: Option<String>,
    pub(super) persisted_peers: Vec<PersistedPeer>,

    // Invite state
    pub(super) invite: Option<InviteResult>,
    pub(super) invite_loading: bool,
    pub(super) invite_error: Option<String>,
    pub(super) invite_gen: u64,
    // Server Config + Setup forms
    pub(super) server_form: ServerConfigForm,
    pub(super) server_dirty: bool,
    pub(super) server_field: usize,
    pub(super) init_form: InitForm,
    pub(super) init_field: usize,
    pub(super) join_form: JoinForm,
    pub(super) join_field: usize,
    pub(super) form_editing: bool,
    pub(super) setup_error: Option<String>,

    // Static peers
    pub(super) static_peer_idx: usize,
    pub(super) peer_editor: Option<PeerEditor>,
    pub(super) confirm_delete: Option<(String, String)>,

    // Activity
    pub(super) activity: ActivityLog,
    pub(super) activity_scroll: usize,
    pub(super) activity_search_editing: bool,

    // Settings & systemd service
    pub(super) settings: UiSettings,
    pub(super) settings_path: Option<PathBuf>,
    pub(super) settings_row: usize,
    pub(super) update_info: Option<p2p_vpn::update::UpdateInfo>,
    pub(super) update_error: Option<String>,
    pub(super) service_status: ServiceStatus,
    pub(super) service_busy: bool,
    pub(super) sudo_prompt: Option<SudoPrompt>,
    pub(super) fw_editor: Option<FwRuleEditor>,
    // Overlays & chrome
    pub(super) show_shortcuts: bool,
    pub(super) toast: Option<TuiToast>,
    pub(super) should_quit: bool,
    pub(super) pending_clipboard: Option<String>,
}

use p2p_vpn::config::PersistedPeer;

impl TuiApp {
    pub(super) fn new(
        config_path: PathBuf,
        is_default_config: bool,
        explicit_sock: Option<PathBuf>,
        tx_cmd: tokio_mpsc::UnboundedSender<WorkerCmd>,
        rx_ev: std_mpsc::Receiver<WorkerEvent>,
    ) -> Self {
        let last_sock = resolve_sock(explicit_sock.as_deref());
        let settings_path = UiSettings::default_path();
        let settings = UiSettings::load(settings_path.as_deref());
        let mut app = Self {
            config_path,
            is_default_config,
            explicit_sock,
            last_sock,
            tx_cmd,
            rx_ev,
            tab: Tab::Dashboard,
            peer_view: PeerView::List,
            setup_sub: SetupSubTab::ServerConfig,
            status: None,
            last_error: None,
            tracker: ThroughputTracker::default(),
            selected_peer_idx: 0,
            inspector_open: false,
            peer_filter: String::new(),
            peer_filter_editing: false,
            local_config: None,
            local_config_err: None,
            persisted_peers: Vec::new(),
            invite: None,
            invite_loading: false,
            invite_error: None,
            invite_gen: 0,
            server_form: ServerConfigForm::default(),
            server_dirty: false,
            server_field: 0,
            init_form: InitForm::default(),
            init_field: 0,
            join_form: JoinForm::default(),
            join_field: 0,
            form_editing: false,
            setup_error: None,
            static_peer_idx: 0,
            peer_editor: None,
            confirm_delete: None,
            activity: ActivityLog::default(),
            activity_scroll: 0,
            activity_search_editing: false,
            settings,
            settings_path,
            settings_row: 0,
            service_status: ServiceStatus::default(),
            service_busy: false,
            sudo_prompt: None,
            fw_editor: None,
            show_shortcuts: false,
            toast: None,
            should_quit: false,
            pending_clipboard: None,
            update_info: None,
            update_error: None,
        };
        app.sync_theme_and_lang();
        app.reload_disk_state();
        if app.local_config.is_none() {
            app.setup_sub = SetupSubTab::Init;
        }
        let _ = app.tx_cmd.send(WorkerCmd::RefreshStatus);
        let _ = app.tx_cmd.send(WorkerCmd::RefreshService);
        if app.settings.check_updates {
            let _ = app.tx_cmd.send(WorkerCmd::CheckUpdate);
        }
        app
    }

    pub(super) fn sync_theme_and_lang(&self) {
        let p = theme::palette(self.settings.theme, self.settings.accent, true);
        theme::set_current(p);
        i18n::set_lang(self.settings.lang);
    }

    pub(super) fn palette(&self) -> TuiPalette {
        TuiPalette::from_choice(self.settings.theme, self.settings.accent)
    }

    pub(super) fn reload_disk_state(&mut self) {
        if self.config_path.exists() {
            match Config::load(&self.config_path) {
                Ok(cfg) => {
                    if !self.server_dirty {
                        self.server_form = ServerConfigForm::from_config(&cfg);
                    }
                    self.local_config = Some(cfg);
                    self.local_config_err = None;
                }
                Err(e) => {
                    self.local_config = None;
                    self.local_config_err = Some(e.to_string());
                }
            }
            self.persisted_peers = PeerStateStore::for_config(&self.config_path).load();
        } else {
            self.local_config = None;
            self.local_config_err = None;
            self.persisted_peers.clear();
        }
        if let Some(cfg) = &self.local_config
            && self.static_peer_idx >= cfg.peers.len()
        {
            self.static_peer_idx = cfg.peers.len().saturating_sub(1);
        }
    }

    pub(super) fn notify_ok(&mut self, msg: impl Into<String>) {
        self.toast = Some(TuiToast {
            message: msg.into(),
            is_error: false,
            until: Instant::now() + TOAST_TTL,
        });
    }

    pub(super) fn notify_err(&mut self, msg: impl Into<String>) {
        self.toast = Some(TuiToast {
            message: msg.into(),
            is_error: true,
            until: Instant::now() + TOAST_TTL + Duration::from_secs(2),
        });
    }

    pub(super) fn copy_with_toast(&mut self, text: impl Into<String>, label: &str) {
        self.pending_clipboard = Some(text.into());
        self.notify_ok(fill(tr().common.copied, &[&label]));
    }

    pub(super) fn save_settings(&mut self) {
        self.sync_theme_and_lang();
        let Some(path) = self.settings_path.clone() else {
            return;
        };
        if let Err(e) = self.settings.save(&path) {
            self.notify_err(format!("{e:#}"));
        }
    }

    pub(super) fn select_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.peer_filter_editing = false;
        self.activity_search_editing = false;
        self.form_editing = false;
        self.setup_error = None;
        if tab == Tab::Invite {
            self.request_invite();
        } else if tab == Tab::Activity {
            self.activity.mark_read();
        } else if tab == Tab::Settings {
            let _ = self.tx_cmd.send(WorkerCmd::RefreshService);
        } else if tab == Tab::Setup {
            self.reload_disk_state();
            if self.local_config.is_some() && !self.server_dirty {
                self.setup_sub = SetupSubTab::ServerConfig;
            }
        }
    }

    pub(super) fn invalidate_invite(&mut self) {
        self.invite_gen = self.invite_gen.wrapping_add(1);
        self.invite = None;
        self.invite_loading = false;
        self.invite_error = None;
    }

    pub(super) fn request_invite(&mut self) {
        self.invite_gen = self.invite_gen.wrapping_add(1);
        self.invite_loading = true;
        self.invite_error = None;
        let _ = self.tx_cmd.send(WorkerCmd::FetchInvite {
            config_path: self.config_path.clone(),
            generation: self.invite_gen,
        });
    }

    pub(super) fn refresh_all(&mut self) {
        self.reload_disk_state();
        let _ = self.tx_cmd.send(WorkerCmd::RefreshStatus);
        let _ = self.tx_cmd.send(WorkerCmd::RefreshService);
        if self.tab == Tab::Invite {
            self.request_invite();
        }
    }

    pub(super) fn trigger_service_action(&mut self, action: ServiceAction) {
        if self.service_busy || self.sudo_prompt.is_some() {
            return;
        }
        let sock = self
            .explicit_sock
            .clone()
            .unwrap_or_else(p2p_vpn::config::default_service_control_socket_path);
        if service::is_root() {
            self.dispatch_service_action(
                action,
                self.config_path.clone(),
                sock,
                service::Elevation::Pkexec,
            );
            return;
        }
        if !service::sudo_available() {
            self.notify_err("sudo is not installed; run as root or install sudo");
            return;
        }
        // In a headless SSH/TUI session there is typically no graphical Polkit agent,
        // so open our styled sudo password modal directly.
        self.show_shortcuts = false;
        let command_preview = service::format_sudo_command(action, &self.config_path, &sock);
        self.sudo_prompt = Some(SudoPrompt {
            action,
            config_path: self.config_path.clone(),
            sock,
            command_preview,
            password: String::new(),
            show_password: false,
            error: None,
            busy: false,
        });
    }

    fn dispatch_service_action(
        &mut self,
        action: ServiceAction,
        config_path: PathBuf,
        sock: PathBuf,
        elevation: service::Elevation,
    ) {
        self.service_busy = true;
        let _ = self.tx_cmd.send(WorkerCmd::RunServiceAction {
            action,
            config_path,
            sock,
            elevation,
        });
    }

    pub(super) fn drain_events(&mut self) {
        self.sync_theme_and_lang();
        while let Ok(ev) = self.rx_ev.try_recv() {
            match ev {
                WorkerEvent::Status { sock, status, at } => {
                    self.last_sock = sock;
                    let came_online = self.status.is_none();
                    self.tracker.record(at, &status);
                    let toast = self
                        .activity
                        .on_status(self.status.as_ref(), &status, unix_ms());
                    self.status = Some(status);
                    self.last_error = None;
                    if came_online && self.invite.as_ref().is_some_and(|i| !i.live) {
                        self.invalidate_invite();
                        if self.tab == Tab::Invite {
                            self.request_invite();
                        }
                    }
                    if self.tab == Tab::Activity {
                        self.activity.mark_read();
                    }
                    if self.settings.notify_peer_events
                        && let Some(msg) = toast
                    {
                        self.notify_ok(msg);
                    }
                }
                WorkerEvent::Offline { sock, error } => {
                    self.last_sock = sock;
                    let was_online = self.status.is_some();
                    if was_online {
                        self.tracker.reset();
                        self.reload_disk_state();
                        if self.invite.as_ref().is_some_and(|i| i.live) {
                            self.invalidate_invite();
                            if self.tab == Tab::Invite {
                                self.request_invite();
                            }
                        }
                    }
                    self.activity.on_offline(was_online, unix_ms());
                    self.status = None;
                    self.last_error = Some(error);
                }
                WorkerEvent::Invite { generation, result } => {
                    if generation != self.invite_gen {
                        continue;
                    }
                    self.invite_loading = false;
                    match result {
                        Ok(inv) => {
                            self.invite = Some(inv);
                            self.invite_error = None;
                        }
                        Err(e) => {
                            self.invite_error = Some(e);
                        }
                    }
                }
                WorkerEvent::ServiceStatus(st) => {
                    self.service_status = st;
                }
                WorkerEvent::ServiceActionDone { action, result } => {
                    self.service_busy = false;
                    let s = &tr().settings;
                    match result {
                        Ok(st) => {
                            self.sudo_prompt = None;
                            self.service_status = st;
                            let msg = match action {
                                ServiceAction::Install => s.service_installed_toast,
                                ServiceAction::Uninstall => s.service_uninstalled_toast,
                                ServiceAction::Start => s.service_started_toast,
                                ServiceAction::Stop => s.service_stopped_toast,
                                ServiceAction::Restart => s.service_restarted_toast,
                            };
                            self.notify_ok(msg);
                            if matches!(action, ServiceAction::Start | ServiceAction::Restart) {
                                self.invalidate_invite();
                            }
                        }
                        Err(service::ElevationError::Dismissed) => {
                            if let Some(prompt) = &mut self.sudo_prompt {
                                prompt.busy = false;
                            }
                        }
                        Err(
                            service::ElevationError::NoPolkitAgent(msg)
                            | service::ElevationError::Failed(msg),
                        ) => {
                            if let Some(prompt) = &mut self.sudo_prompt {
                                prompt.busy = false;
                                prompt.error = Some(msg);
                            } else {
                                self.notify_err(msg);
                            }
                        }
                    }
                }
                WorkerEvent::SecurityIpcDone { toast, result } => match result {
                    Ok(status) => {
                        self.status = Some(status);
                        self.last_error = None;
                        self.notify_ok(toast);
                    }
                    Err(e) => self.notify_err(e),
                },
                WorkerEvent::HubToken(res) => match res {
                    Ok(token) => {
                        self.pending_clipboard = Some(token);
                        self.notify_ok(tr().federation.toast_token_copied);
                    }
                    Err(e) => self.notify_err(e),
                },
                WorkerEvent::UpdateChecked(res) => match res {
                    Ok(info) => {
                        self.update_error = None;
                        if info.update_available {
                            self.notify_ok(format!(
                                "Update available: v{} ({})",
                                info.latest_version, info.release_url
                            ));
                        }
                        self.update_info = Some(info);
                    }
                    Err(e) => {
                        self.update_error = Some(e);
                    }
                },
            }
        }
        if let Some(t) = &self.toast
            && Instant::now() >= t.until
        {
            self.toast = None;
        }
    }

    pub(super) fn filtered_live_peers(&self) -> Vec<usize> {
        let Some(status) = &self.status else {
            return Vec::new();
        };
        let q = self.peer_filter.trim().to_ascii_lowercase();
        let mut indices: Vec<usize> = status
            .peers
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                q.is_empty()
                    || p.hostname.to_ascii_lowercase().contains(&q)
                    || p.endpoint_id.to_ascii_lowercase().contains(&q)
                    || p.ip.is_some_and(|ip| ip.to_string().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        // Keep connected peers first, then sorted by hostname.
        indices.sort_by(|&a, &b| {
            let pa = &status.peers[a];
            let pb = &status.peers[b];
            (pb.state == "connected")
                .cmp(&(pa.state == "connected"))
                .then_with(|| pa.hostname.cmp(&pb.hostname))
        });
        indices
    }

    pub(super) fn diagnostics_json(&self) -> String {
        let json = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "interface": "tui",
            "lang": self.settings.lang,
            "theme": self.settings.theme,
            "accent": self.settings.accent,
            "connection_effects": self.settings.connection_effects,
            "config_path": self.config_path,
            "socket_path": self.last_sock,
            "daemon_online": self.status.is_some(),
            "service_installed": self.service_status.installed,
            "service_active": self.service_status.active,
            "status": self.status,
            "last_error": self.last_error,
            "total_tx_bps": self.tracker.total_rate.tx_bps,
            "total_rx_bps": self.tracker.total_rate.rx_bps,
        });
        serde_json::to_string_pretty(&json).unwrap_or_else(|_| "{}".into())
    }

    /// True when keystrokes should be captured by an active text input instead of global shortcuts.
    pub(super) fn is_typing(&self) -> bool {
        self.sudo_prompt.is_some()
            || self.peer_editor.is_some()
            || self.peer_filter_editing
            || self.activity_search_editing
            || self.form_editing
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) {
        self.sync_theme_and_lang();

        // Ctrl+C always quits cleanly (unless busy in sudo? still allow quit).
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        // 1. Sudo password modal has top priority.
        if self.sudo_prompt.is_some() {
            self.handle_sudo_key(key);
            return;
        }

        // 2. Delete confirmation modal.
        if self.confirm_delete.is_some() {
            self.handle_confirm_delete_key(key);
            return;
        }
        // 3. Peer editor / Firewall rule editor modals.
        if self.fw_editor.is_some() {
            self.handle_fw_editor_key(key);
            return;
        }
        if self.peer_editor.is_some() {
            self.handle_peer_editor_key(key);
            return;
        }
        // 4. Shortcuts help modal.
        if self.show_shortcuts {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::F(1) | KeyCode::Char('q')
            ) {
                self.show_shortcuts = false;
            }
            return;
        }

        // 5. Inline search/filter text input capture.
        if self.peer_filter_editing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.peer_filter_editing = false,
                KeyCode::Backspace => {
                    self.peer_filter.pop();
                    self.selected_peer_idx = 0;
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.peer_filter.push(c);
                    self.selected_peer_idx = 0;
                }
                _ => {}
            }
            return;
        }
        if self.activity_search_editing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.activity_search_editing = false,
                KeyCode::Backspace => {
                    self.activity.query.pop();
                    self.activity_scroll = 0;
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.activity.query.push(c);
                    self.activity_scroll = 0;
                }
                _ => {}
            }
            return;
        }

        // 6. Active form text editing on Tab::Setup.
        if self.tab == Tab::Setup && self.form_editing {
            self.handle_setup_typing_key(key);
            return;
        }

        // 7. Global shortcuts (when not typing text).
        match key.code {
            KeyCode::Char('q') => {
                self.should_quit = true;
                return;
            }
            KeyCode::Char('?') | KeyCode::F(1) => {
                self.show_shortcuts = true;
                return;
            }
            KeyCode::Char('1') => {
                self.select_tab(Tab::Dashboard);
                return;
            }
            KeyCode::Char('2') => {
                self.select_tab(Tab::Invite);
                return;
            }
            KeyCode::Char('3') => {
                self.select_tab(Tab::Peers);
                return;
            }
            KeyCode::Char('4') => {
                self.select_tab(Tab::Setup);
                return;
            }
            KeyCode::Char('5') => {
                self.select_tab(Tab::Activity);
                return;
            }
            KeyCode::Char('6') => {
                self.select_tab(Tab::Settings);
                return;
            }
            KeyCode::Char('r') => {
                self.refresh_all();
                return;
            }
            _ => {}
        }

        // 8. Tab-specific navigation and actions.
        match self.tab {
            Tab::Dashboard => self.handle_dashboard_key(key),
            Tab::Invite => self.handle_invite_key(key),
            Tab::Peers => self.handle_peers_key(key),
            Tab::Setup => self.handle_setup_nav_key(key),
            Tab::Activity => self.handle_activity_key(key),
            Tab::Settings => self.handle_settings_key(key),
        }
    }

    fn handle_sudo_key(&mut self, key: KeyEvent) {
        let busy = self.sudo_prompt.as_ref().is_some_and(|p| p.busy);
        if busy {
            return;
        }
        match key.code {
            KeyCode::Esc => self.sudo_prompt = None,
            KeyCode::Tab => {
                if let Some(p) = &mut self.sudo_prompt {
                    p.show_password = !p.show_password;
                }
            }
            KeyCode::Enter => {
                let dispatch = self.sudo_prompt.as_mut().map(|p| {
                    p.busy = true;
                    p.error = None;
                    let pw = p.take_password();
                    (
                        p.action,
                        p.config_path.clone(),
                        p.sock.clone(),
                        service::Elevation::SudoPassword(pw),
                    )
                });
                if let Some((action, cfg, sock, elev)) = dispatch {
                    self.dispatch_service_action(action, cfg, sock, elev);
                }
            }
            KeyCode::Backspace => {
                if let Some(p) = &mut self.sudo_prompt {
                    p.password.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(p) = &mut self.sudo_prompt {
                    p.password.push(c);
                }
            }
            _ => {}
        }
    }

    fn handle_confirm_delete_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                self.confirm_delete = None;
            }
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                if let Some((id, label)) = self.confirm_delete.take() {
                    match remove_static_peer(&self.config_path, &id) {
                        Ok(cfg) => {
                            self.local_config = Some(cfg);
                            self.notify_ok(fill(tr().forms.removed_peer, &[&label]));
                            self.reload_disk_state();
                        }
                        Err(e) => self.notify_err(format!("{e:#}")),
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_peer_editor_key(&mut self, key: KeyEvent) {
        let save = key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s');
        if save {
            self.save_peer_editor();
            return;
        }
        match key.code {
            KeyCode::Esc => self.peer_editor = None,
            KeyCode::Tab | KeyCode::Down => {
                if let Some(ed) = &mut self.peer_editor {
                    ed.field = (ed.field + 1) % PEER_FIELD_COUNT;
                }
            }
            KeyCode::BackTab | KeyCode::Up => {
                if let Some(ed) = &mut self.peer_editor {
                    ed.field = (ed.field + PEER_FIELD_COUNT - 1) % PEER_FIELD_COUNT;
                }
            }
            KeyCode::Enter => {
                let last_field = self
                    .peer_editor
                    .as_ref()
                    .is_some_and(|ed| ed.field + 1 >= PEER_FIELD_COUNT);
                if last_field {
                    self.save_peer_editor();
                } else if let Some(ed) = &mut self.peer_editor {
                    ed.field += 1;
                }
            }
            KeyCode::Backspace => {
                if let Some(ed) = &mut self.peer_editor {
                    if ed.editing_existing && ed.field == 0 {
                        return;
                    }
                    peer_field_mut(&mut ed.form, ed.field).pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ed) = &mut self.peer_editor {
                    if ed.editing_existing && ed.field == 0 {
                        return;
                    }
                    peer_field_mut(&mut ed.form, ed.field).push(c);
                }
            }
            _ => {}
        }
    }

    fn save_peer_editor(&mut self) {
        let Some(ed) = &self.peer_editor else { return };
        let form = ed.form.clone();
        match apply_upsert_peer(&self.config_path, &form) {
            Ok(cfg) => {
                self.local_config = Some(cfg);
                self.peer_editor = None;
                self.notify_ok(fill(tr().forms.saved_peer, &[&form.endpoint_id.trim()]));
                self.reload_disk_state();
            }
            Err(e) => {
                if let Some(ed) = &mut self.peer_editor {
                    ed.error = Some(format!("{e:#}"));
                }
            }
        }
    }

    fn handle_dashboard_key(&mut self, key: KeyEvent) {
        let filtered = self.filtered_live_peers();
        match key.code {
            KeyCode::Char('t') if self.status.is_some() => {
                self.peer_view = match self.peer_view {
                    PeerView::List => PeerView::Topology,
                    PeerView::Topology => PeerView::List,
                };
            }
            KeyCode::Char('/') if self.status.is_some() => {
                self.peer_filter_editing = true;
            }
            KeyCode::Esc => {
                if !self.peer_filter.is_empty() {
                    self.peer_filter.clear();
                    self.selected_peer_idx = 0;
                } else {
                    self.inspector_open = false;
                }
            }
            KeyCode::Down | KeyCode::Char('j') if !filtered.is_empty() => {
                self.selected_peer_idx = (self.selected_peer_idx + 1) % filtered.len();
            }
            KeyCode::Up | KeyCode::Char('k') if !filtered.is_empty() => {
                self.selected_peer_idx =
                    (self.selected_peer_idx + filtered.len() - 1) % filtered.len();
            }
            KeyCode::Enter | KeyCode::Char(' ') if !filtered.is_empty() => {
                self.inspector_open = !self.inspector_open;
            }
            KeyCode::Char('c') => {
                if let Some(s) = &self.status {
                    if self.inspector_open
                        && let Some(&idx) = filtered.get(self.selected_peer_idx)
                    {
                        let id = s.peers[idx].endpoint_id.clone();
                        self.copy_with_toast(id, tr().common.what_endpoint_id);
                    } else {
                        let ip = s.local_ip.to_string();
                        self.copy_with_toast(ip, tr().common.what_virtual_ip);
                    }
                } else if let Some(cfg) = &self.local_config {
                    let ip = cfg.interface.ip.to_string();
                    self.copy_with_toast(ip, tr().common.what_virtual_ip);
                }
            }
            KeyCode::Char('Y') => self.decide_first_merge(true),
            KeyCode::Char('X') => self.decide_first_merge(false),
            KeyCode::Char('y') => self.decide_first_pending(true),
            KeyCode::Char('x') => self.decide_first_pending(false),
            KeyCode::Char('s')
                if self.status.is_none()
                    && self.local_config.is_some()
                    && self.service_status.systemd_available =>
            {
                let action = if self.service_status.installed {
                    ServiceAction::Start
                } else {
                    ServiceAction::Install
                };
                self.trigger_service_action(action);
            }
            _ => {}
        }
    }

    fn handle_invite_key(&mut self, key: KeyEvent) {
        let Some(inv) = self.invite.clone() else {
            return;
        };
        let uri = inv.token.clone();
        match key.code {
            KeyCode::Char('c') => {
                self.copy_with_toast(uri, tr().common.what_invite_token);
            }
            KeyCode::Char('k') => {
                self.copy_with_toast(inv.token, tr().common.what_invite_token);
            }
            KeyCode::Char('j') => {
                let cmd = format!("p2p-vpn join {uri}");
                self.copy_with_toast(cmd, tr().forms.what_join_command);
            }
            _ => {}
        }
    }

    fn handle_peers_key(&mut self, key: KeyEvent) {
        let count = self.local_config.as_ref().map_or(0, |c| c.peers.len());
        match key.code {
            KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                self.static_peer_idx = (self.static_peer_idx + 1) % count;
            }
            KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                self.static_peer_idx = (self.static_peer_idx + count - 1) % count;
            }
            KeyCode::Char('y') => self.decide_first_pending(true),
            KeyCode::Char('x') => self.decide_first_pending(false),
            KeyCode::Char('a') if self.local_config.is_some() => {
                self.peer_editor = Some(PeerEditor {
                    editing_existing: false,
                    form: PeerForm::default(),
                    field: 0,
                    error: None,
                });
            }
            KeyCode::Char('e') | KeyCode::Enter if count > 0 => {
                if let Some(peer) = self
                    .local_config
                    .as_ref()
                    .and_then(|c| c.peers.get(self.static_peer_idx))
                {
                    self.peer_editor = Some(PeerEditor {
                        editing_existing: true,
                        form: peer_to_form(peer),
                        field: 1,
                        error: None,
                    });
                }
            }
            KeyCode::Char('d') | KeyCode::Delete if count > 0 => {
                if let Some(peer) = self
                    .local_config
                    .as_ref()
                    .and_then(|c| c.peers.get(self.static_peer_idx))
                {
                    let label = peer
                        .hostname
                        .clone()
                        .unwrap_or_else(|| crate::ui::logic::short_id(&peer.endpoint_id));
                    self.confirm_delete = Some((peer.endpoint_id.clone(), label));
                }
            }
            KeyCode::Char('c') if count > 0 => {
                if let Some(peer) = self
                    .local_config
                    .as_ref()
                    .and_then(|c| c.peers.get(self.static_peer_idx))
                {
                    let id = peer.endpoint_id.clone();
                    self.copy_with_toast(id, tr().common.what_endpoint_id);
                }
            }
            _ => {}
        }
    }

    fn handle_setup_nav_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            self.submit_setup_sub(false);
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('r') {
            self.submit_setup_sub(true);
            return;
        }
        match key.code {
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.setup_sub = match self.setup_sub {
                    SetupSubTab::ServerConfig => SetupSubTab::Init,
                    SetupSubTab::Init => SetupSubTab::Join,
                    SetupSubTab::Join => SetupSubTab::ServerConfig,
                };
                self.setup_error = None;
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.setup_sub = match self.setup_sub {
                    SetupSubTab::ServerConfig => SetupSubTab::Join,
                    SetupSubTab::Init => SetupSubTab::ServerConfig,
                    SetupSubTab::Join => SetupSubTab::Init,
                };
                self.setup_error = None;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let (f, n) = self.active_setup_field_mut();
                *f = (*f + 1) % n;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let (f, n) = self.active_setup_field_mut();
                *f = (*f + n - 1) % n;
            }
            KeyCode::Char(' ') => {
                self.toggle_setup_bool_or_edit();
            }
            KeyCode::Enter | KeyCode::Char('e') => {
                if !self.toggle_setup_bool() {
                    self.form_editing = true;
                }
            }
            KeyCode::Char('s') => {
                self.submit_setup_sub(false);
            }
            KeyCode::Char('R') => {
                self.submit_setup_sub(true);
            }
            KeyCode::Char('c') if self.setup_sub == SetupSubTab::ServerConfig => {
                if let Some(cfg) = &self.local_config
                    && let Ok(sk) = cfg.secret_key()
                {
                    let id = sk.public().to_string();
                    self.copy_with_toast(id, tr().common.what_endpoint_id);
                }
            }
            _ => {}
        }
    }

    fn handle_setup_typing_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            self.form_editing = false;
            self.submit_setup_sub(false);
            return;
        }
        match key.code {
            KeyCode::Esc => self.form_editing = false,
            KeyCode::Enter => {
                self.form_editing = false;
                let (f, n) = self.active_setup_field_mut();
                if *f + 1 < n {
                    *f += 1;
                }
            }
            KeyCode::Tab | KeyCode::Down => {
                let (f, n) = self.active_setup_field_mut();
                *f = (*f + 1) % n;
                if self.is_current_setup_field_bool() {
                    self.form_editing = false;
                }
            }
            KeyCode::BackTab | KeyCode::Up => {
                let (f, n) = self.active_setup_field_mut();
                *f = (*f + n - 1) % n;
                if self.is_current_setup_field_bool() {
                    self.form_editing = false;
                }
            }
            KeyCode::Backspace => {
                if let Some(s) = self.current_setup_text_mut() {
                    s.pop();
                    if self.setup_sub == SetupSubTab::ServerConfig {
                        self.server_dirty = true;
                    }
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(s) = self.current_setup_text_mut() {
                    s.push(c);
                    if self.setup_sub == SetupSubTab::ServerConfig {
                        self.server_dirty = true;
                    }
                }
            }
            _ => {}
        }
    }

    fn active_setup_field_mut(&mut self) -> (&mut usize, usize) {
        match self.setup_sub {
            SetupSubTab::ServerConfig => (&mut self.server_field, SERVER_FIELD_COUNT),
            SetupSubTab::Init => (&mut self.init_field, INIT_FIELD_COUNT),
            SetupSubTab::Join => (&mut self.join_field, JOIN_FIELD_COUNT),
        }
    }

    fn is_current_setup_field_bool(&self) -> bool {
        match self.setup_sub {
            SetupSubTab::ServerConfig => matches!(self.server_field, 4 | 5 | 7 | 8 | 9),
            SetupSubTab::Init => matches!(self.init_field, 7 | 8),
            SetupSubTab::Join => self.join_field == 5,
        }
    }

    fn toggle_setup_bool(&mut self) -> bool {
        match self.setup_sub {
            SetupSubTab::ServerConfig => {
                let flag = match self.server_field {
                    4 => &mut self.server_form.offload,
                    5 => &mut self.server_form.lan_discovery,
                    7 => &mut self.server_form.mdns,
                    8 => &mut self.server_form.pkarr_dns,
                    9 => &mut self.server_form.disable_relays,
                    _ => return false,
                };
                *flag = !*flag;
                self.server_dirty = true;
                true
            }
            SetupSubTab::Init => {
                let flag = match self.init_field {
                    7 => &mut self.init_form.mdns,
                    8 => &mut self.init_form.force,
                    _ => return false,
                };
                *flag = !*flag;
                true
            }
            SetupSubTab::Join => {
                if self.join_field == 5 {
                    self.join_form.force = !self.join_form.force;
                    true
                } else {
                    false
                }
            }
        }
    }

    fn toggle_setup_bool_or_edit(&mut self) {
        if !self.toggle_setup_bool() {
            self.form_editing = true;
        }
    }

    fn current_setup_text_mut(&mut self) -> Option<&mut String> {
        match self.setup_sub {
            SetupSubTab::ServerConfig => match self.server_field {
                0 => Some(&mut self.server_form.hostname),
                1 => Some(&mut self.server_form.ip),
                2 => Some(&mut self.server_form.tun),
                3 => Some(&mut self.server_form.mtu),
                6 => Some(&mut self.server_form.bind_port),
                10 => Some(&mut self.server_form.relays),
                _ => None,
            },
            SetupSubTab::Init => match self.init_field {
                0 => Some(&mut self.init_form.name),
                1 => Some(&mut self.init_form.subnet),
                2 => Some(&mut self.init_form.hostname),
                3 => Some(&mut self.init_form.ip),
                4 => Some(&mut self.init_form.tun),
                5 => Some(&mut self.init_form.mtu),
                6 => Some(&mut self.init_form.relays),
                _ => None,
            },
            SetupSubTab::Join => match self.join_field {
                0 => Some(&mut self.join_form.token),
                1 => Some(&mut self.join_form.hostname),
                2 => Some(&mut self.join_form.ip),
                3 => Some(&mut self.join_form.tun),
                4 => Some(&mut self.join_form.mtu),
                _ => None,
            },
        }
    }

    fn submit_setup_sub(&mut self, restart_after: bool) {
        self.setup_error = None;
        match self.setup_sub {
            SetupSubTab::ServerConfig => {
                match apply_server_config(&self.config_path, &self.server_form) {
                    Ok(cfg) => {
                        self.server_form = ServerConfigForm::from_config(&cfg);
                        self.server_dirty = false;
                        self.local_config = Some(cfg);
                        self.invalidate_invite();
                        self.notify_ok(fill(tr().tui.saved, &[&self.config_path.display()]));
                        if restart_after && self.service_status.installed {
                            self.trigger_service_action(ServiceAction::Restart);
                        }
                    }
                    Err(e) => {
                        self.setup_error = Some(format!("{e:#}"));
                    }
                }
            }
            SetupSubTab::Init => match apply_init(&self.config_path, &self.init_form) {
                Ok((cfg, inv)) => {
                    let name = cfg.network.name.clone();
                    let subnet = cfg.network.subnet;
                    self.server_form = ServerConfigForm::from_config(&cfg);
                    self.server_dirty = false;
                    self.local_config = Some(cfg);
                    self.invalidate_invite();
                    self.init_form.force = false;
                    let restarting = restart_after && self.service_status.installed;
                    if restarting || self.status.is_some() || self.service_status.active {
                        if !restarting {
                            self.notify_err(
                                "Config updated; restart the running daemon/service to apply it",
                            );
                        } else {
                            self.notify_ok(fill(tr().forms.created_network, &[&name, &subnet]));
                        }
                    } else {
                        self.invite = Some(inv);
                        self.notify_ok(fill(tr().forms.created_network, &[&name, &subnet]));
                    }
                    self.setup_sub = SetupSubTab::ServerConfig;
                    if restarting {
                        self.trigger_service_action(ServiceAction::Restart);
                    }
                }
                Err(e) => self.setup_error = Some(format!("{e:#}")),
            },
            SetupSubTab::Join => match apply_join(&self.config_path, &self.join_form) {
                Ok(cfg) => {
                    let name = cfg.network.name.clone();
                    let ip = cfg.interface.ip;
                    self.server_form = ServerConfigForm::from_config(&cfg);
                    self.server_dirty = false;
                    self.local_config = Some(cfg);
                    self.invalidate_invite();
                    self.join_form.token.clear();
                    self.join_form.force = false;
                    let restarting = restart_after && self.service_status.installed;
                    if !restarting && (self.status.is_some() || self.service_status.active) {
                        self.notify_err(
                            "Config updated; restart the running daemon/service to apply it",
                        );
                    } else {
                        self.notify_ok(fill(tr().forms.joined_network, &[&name, &ip]));
                    }
                    self.setup_sub = SetupSubTab::ServerConfig;
                    if restarting {
                        self.trigger_service_action(ServiceAction::Restart);
                    }
                }
                Err(e) => self.setup_error = Some(format!("{e:#}")),
            },
        }
    }

    fn handle_activity_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('/') => self.activity_search_editing = true,
            KeyCode::Esc => {
                self.activity.query.clear();
                self.activity_scroll = 0;
            }
            KeyCode::Left | KeyCode::Char('h') => {
                let idx = self.activity.filter as usize;
                let prev = (idx + ActivityFilter::ALL.len() - 1) % ActivityFilter::ALL.len();
                self.activity.filter = ActivityFilter::ALL[prev];
                self.activity_scroll = 0;
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab | KeyCode::Char('f') => {
                let idx = self.activity.filter as usize;
                let next = (idx + 1) % ActivityFilter::ALL.len();
                self.activity.filter = ActivityFilter::ALL[next];
                self.activity_scroll = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.activity_scroll + 1 < self.activity.events.len() {
                    self.activity_scroll += 1;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.activity_scroll = self.activity_scroll.saturating_sub(1);
            }
            KeyCode::Char('x') => {
                self.activity.clear();
                self.activity_scroll = 0;
            }
            KeyCode::Char('c') if !self.activity.events.is_empty() => {
                let text = self.activity.log_text(unix_ms());
                self.copy_with_toast(text, tr().activity.what_log);
            }
            _ => {}
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.settings_row = (self.settings_row + 1) % SETTINGS_ROW_COUNT;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.settings_row =
                    (self.settings_row + SETTINGS_ROW_COUNT - 1) % SETTINGS_ROW_COUNT;
            }
            KeyCode::Right | KeyCode::Char('l') => self.cycle_setting(1),
            KeyCode::Left | KeyCode::Char('h') => self.cycle_setting(-1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                if self.settings_row == 3 {
                    self.settings.notify_peer_events = !self.settings.notify_peer_events;
                    self.save_settings();
                } else if self.settings_row == 4 {
                    let json = self.diagnostics_json();
                    self.copy_with_toast(json, tr().common.what_diagnostics);
                } else {
                    self.cycle_setting(1);
                }
            }
            KeyCode::Char('i')
                if self.service_status.systemd_available && self.local_config.is_some() =>
            {
                self.trigger_service_action(ServiceAction::Install);
            }
            KeyCode::Char('s') if self.service_status.systemd_available => {
                let act = if !self.service_status.installed {
                    if self.local_config.is_none() {
                        return;
                    }
                    ServiceAction::Install
                } else if self.service_status.active {
                    ServiceAction::Stop
                } else {
                    ServiceAction::Start
                };
                self.trigger_service_action(act);
            }
            KeyCode::Char('R')
                if self.service_status.systemd_available && self.service_status.installed =>
            {
                self.trigger_service_action(ServiceAction::Restart);
            }
            KeyCode::Char('u')
                if self.service_status.systemd_available && self.service_status.installed =>
            {
                self.trigger_service_action(ServiceAction::Uninstall);
            }
            KeyCode::Char('A') => self.toggle_require_approval(),
            KeyCode::Char('F') => self.toggle_firewall(),
            KeyCode::Char('P') => self.toggle_firewall_policy(),
            KeyCode::Char('M') => self.toggle_firewall_icmp(),
            KeyCode::Char('w') if self.local_config.is_some() || self.status.is_some() => {
                self.fw_editor = Some(FwRuleEditor::default());
            }
            KeyCode::Char('D') => self.remove_last_firewall_rule(),
            KeyCode::Char('T') => self.save_topology(|t| {
                t.role = match t.role {
                    TopologyRole::Mesh => TopologyRole::Hub,
                    TopologyRole::Hub => TopologyRole::Spoke,
                    TopologyRole::Spoke => TopologyRole::Mesh,
                }
            }),
            KeyCode::Char('L') => self.save_topology(|t| t.lazy_connect = !t.lazy_connect),
            KeyCode::Char('S') if self.config_role() == Some(TopologyRole::Hub) => {
                self.save_topology(|t| t.forward_between_spokes = !t.forward_between_spokes)
            }
            KeyCode::Char('H') if self.live_hub() => {
                let _ = self.tx_cmd.send(WorkerCmd::FetchHubToken);
            }
            KeyCode::Char('U') if self.live_hub() => self.unmerge_first_pipe(),
            KeyCode::Char('Y') => self.decide_first_merge(true),
            KeyCode::Char('X') => self.decide_first_merge(false),
            KeyCode::Char('c') => {
                let json = self.diagnostics_json();
                self.copy_with_toast(json, tr().common.what_diagnostics);
            }
            KeyCode::Char('0') => {
                self.settings = UiSettings::default();
                self.save_settings();
                self.notify_ok(tr().settings.reset_toast);
            }
            _ => {}
        }
    }

    pub(super) fn effective_require_approval(&self) -> bool {
        self.status
            .as_ref()
            .map(|s| s.security.require_approval)
            .or_else(|| {
                self.local_config
                    .as_ref()
                    .map(|c| c.security.require_approval)
            })
            .unwrap_or(false)
    }

    pub(super) fn effective_firewall(&self) -> FirewallConfig {
        self.status
            .as_ref()
            .map(|s| s.security.firewall.clone())
            .or_else(|| {
                self.local_config
                    .as_ref()
                    .map(|c| c.security.firewall.clone())
            })
            .unwrap_or_default()
    }

    fn config_role(&self) -> Option<TopologyRole> {
        self.local_config.as_ref().map(|c| c.topology.role)
    }

    /// Daemon is online and running as a hub.
    fn live_hub(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| s.topology.role == TopologyRole::Hub)
    }

    fn save_topology(&mut self, edit: impl FnOnce(&mut TopologyConfig)) {
        let Some(cfg) = &mut self.local_config else {
            return;
        };
        edit(&mut cfg.topology);
        match cfg.save(&self.config_path) {
            Ok(()) => self.notify_ok(tr().federation.toast_topology_saved),
            Err(e) => self.notify_err(e.to_string()),
        }
    }

    fn unmerge_first_pipe(&mut self) {
        let Some(pipe) = self
            .status
            .as_ref()
            .and_then(|s| s.federation.pipes.first().cloned())
        else {
            return;
        };
        let toast = fill(
            tr().federation.toast_unmerge_draining,
            &[&pipe.network_name],
        );
        let req = IpcRequest::UnmergeHub {
            endpoint_id: pipe.endpoint_id,
            force: false,
        };
        let _ = self.tx_cmd.send(WorkerCmd::SendSecurityIpc { req, toast });
    }

    fn decide_first_merge(&mut self, accept: bool) {
        let Some(req) = self
            .status
            .as_ref()
            .and_then(|s| s.federation.pending_merges.first().cloned())
        else {
            return;
        };
        let f = &tr().federation;
        let label = req.network_name;
        let endpoint_id = req.endpoint_id;
        let (req, toast) = if accept {
            (
                IpcRequest::AcceptMerge { endpoint_id },
                fill(f.toast_merge_accepted, &[&label]),
            )
        } else {
            (
                IpcRequest::DenyMerge { endpoint_id },
                fill(f.toast_merge_denied, &[&label]),
            )
        };
        let _ = self.tx_cmd.send(WorkerCmd::SendSecurityIpc { req, toast });
    }

    fn decide_first_pending(&mut self, approve: bool) {
        let Some(req) = self
            .status
            .as_ref()
            .and_then(|s| s.security.pending_peers.first().cloned())
        else {
            return;
        };
        let label = if req.hostname.is_empty() {
            req.endpoint_id.chars().take(10).collect()
        } else {
            req.hostname.clone()
        };
        let (ipc, toast) = if approve {
            (
                IpcRequest::ApprovePeer {
                    endpoint_id: req.endpoint_id,
                },
                fill(tr().security.toast_approved, &[&label]),
            )
        } else {
            (
                IpcRequest::DenyPeer {
                    endpoint_id: req.endpoint_id,
                },
                fill(tr().security.toast_denied, &[&label]),
            )
        };
        let _ = self
            .tx_cmd
            .send(WorkerCmd::SendSecurityIpc { req: ipc, toast });
    }

    fn toggle_require_approval(&mut self) {
        let next = !self.effective_require_approval();
        if let Some(cfg) = &mut self.local_config {
            cfg.security.require_approval = next;
            if let Err(e) = cfg.save(&self.config_path) {
                self.notify_err(e.to_string());
                return;
            }
        }
        let toast = if next {
            tr().security.toast_approval_on.to_string()
        } else {
            tr().security.toast_approval_off.to_string()
        };
        if self.status.is_some() {
            let _ = self.tx_cmd.send(WorkerCmd::SendSecurityIpc {
                req: IpcRequest::SetRequireApproval {
                    require_approval: next,
                },
                toast,
            });
        } else {
            self.notify_ok(toast);
        }
    }

    fn apply_firewall(&mut self, fw: FirewallConfig) {
        let normalized = FirewallConfig {
            rules: fw.rules.into_iter().map(|r| r.normalized()).collect(),
            ..fw
        };
        if let Err(e) = normalized.validate() {
            self.notify_err(e.to_string());
            return;
        }
        if let Some(cfg) = &mut self.local_config {
            cfg.security.firewall = normalized.clone();
            if let Err(e) = cfg.save(&self.config_path) {
                self.notify_err(e.to_string());
                return;
            }
        }
        let toast = tr().security.toast_fw_updated.to_string();
        if self.status.is_some() {
            let _ = self.tx_cmd.send(WorkerCmd::SendSecurityIpc {
                req: IpcRequest::SetFirewall {
                    firewall: normalized,
                },
                toast,
            });
        } else {
            self.notify_ok(toast);
        }
    }

    fn toggle_firewall(&mut self) {
        let mut fw = self.effective_firewall();
        fw.enabled = !fw.enabled;
        self.apply_firewall(fw);
    }

    fn toggle_firewall_policy(&mut self) {
        let mut fw = self.effective_firewall();
        fw.default_policy = match fw.default_policy {
            FirewallAction::Deny => FirewallAction::Allow,
            FirewallAction::Allow => FirewallAction::Deny,
        };
        self.apply_firewall(fw);
    }

    fn toggle_firewall_icmp(&mut self) {
        let mut fw = self.effective_firewall();
        fw.allow_icmp = !fw.allow_icmp;
        self.apply_firewall(fw);
    }

    fn remove_last_firewall_rule(&mut self) {
        let mut fw = self.effective_firewall();
        if fw.rules.pop().is_some() {
            self.apply_firewall(fw);
        }
    }

    fn handle_fw_editor_key(&mut self, key: KeyEvent) {
        const FW_FIELDS: usize = 5;
        match key.code {
            KeyCode::Esc => self.fw_editor = None,
            KeyCode::Tab | KeyCode::Down => {
                if let Some(ed) = &mut self.fw_editor {
                    ed.field = (ed.field + 1) % FW_FIELDS;
                }
            }
            KeyCode::BackTab | KeyCode::Up => {
                if let Some(ed) = &mut self.fw_editor {
                    ed.field = (ed.field + FW_FIELDS - 1) % FW_FIELDS;
                }
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                if self.fw_editor.as_ref().is_some_and(|e| e.field < 2) =>
            {
                if let Some(ed) = &mut self.fw_editor {
                    if ed.field == 0 {
                        ed.action = match ed.action {
                            FirewallAction::Allow => FirewallAction::Deny,
                            FirewallAction::Deny => FirewallAction::Allow,
                        };
                    } else {
                        ed.proto = match ed.proto {
                            FirewallProto::Tcp => FirewallProto::Udp,
                            FirewallProto::Udp => FirewallProto::Any,
                            FirewallProto::Any => FirewallProto::Icmp,
                            FirewallProto::Icmp => FirewallProto::Tcp,
                        };
                    }
                }
            }
            KeyCode::Enter => {
                let Some(ed) = self.fw_editor.as_ref() else {
                    return;
                };
                let ports = if ed.proto == FirewallProto::Icmp {
                    Ok((0, 0))
                } else {
                    FirewallRule::parse_ports(&ed.ports)
                };
                match ports.and_then(|(ps, pe)| {
                    let r = FirewallRule {
                        action: ed.action,
                        proto: ed.proto,
                        port_start: ps,
                        port_end: pe,
                        peer: Some(ed.peer.clone()),
                        comment: ed.comment.clone(),
                    }
                    .normalized();
                    r.validate()?;
                    Ok(r)
                }) {
                    Ok(rule) => {
                        self.fw_editor = None;
                        let mut fw = self.effective_firewall();
                        fw.rules.push(rule);
                        self.apply_firewall(fw);
                    }
                    Err(e) => {
                        if let Some(ed) = &mut self.fw_editor {
                            ed.error = Some(e.to_string());
                        }
                    }
                }
            }
            KeyCode::Backspace => {
                if let Some(ed) = &mut self.fw_editor {
                    match ed.field {
                        2 => {
                            ed.ports.pop();
                        }
                        3 => {
                            ed.peer.pop();
                        }
                        4 => {
                            ed.comment.pop();
                        }
                        _ => {}
                    }
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ed) = &mut self.fw_editor {
                    match ed.field {
                        2 => ed.ports.push(c),
                        3 => ed.peer.push(c),
                        4 => ed.comment.push(c),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn cycle_setting(&mut self, dir: i32) {
        match self.settings_row {
            0 => {
                let all = ThemeChoice::ALL;
                let idx = all
                    .iter()
                    .position(|&t| t == self.settings.theme)
                    .unwrap_or(0);
                let next = (idx as i32 + dir).rem_euclid(all.len() as i32) as usize;
                self.settings.theme = all[next];
                self.save_settings();
            }
            1 => {
                let all = Accent::ALL;
                let idx = all
                    .iter()
                    .position(|&a| a == self.settings.accent)
                    .unwrap_or(0);
                let next = (idx as i32 + dir).rem_euclid(all.len() as i32) as usize;
                self.settings.accent = all[next];
                self.save_settings();
            }
            2 => {
                let all = Lang::ALL;
                let idx = all
                    .iter()
                    .position(|&l| l == self.settings.lang)
                    .unwrap_or(0);
                let next = (idx as i32 + dir).rem_euclid(all.len() as i32) as usize;
                self.settings.lang = all[next];
                self.save_settings();
            }
            3 => {
                self.settings.notify_peer_events = !self.settings.notify_peer_events;
                self.save_settings();
            }
            _ => {}
        }
    }
}

pub(super) fn peer_field_mut(form: &mut PeerForm, field: usize) -> &mut String {
    match field {
        0 => &mut form.endpoint_id,
        1 => &mut form.name,
        2 => &mut form.ip,
        3 => &mut form.direct_addrs,
        _ => &mut form.relays,
    }
}

fn peer_to_form(peer: &StaticPeerConfig) -> PeerForm {
    PeerForm {
        endpoint_id: peer.endpoint_id.clone(),
        name: peer.hostname.clone().unwrap_or_default(),
        ip: peer.ip.map(|ip| ip.to_string()).unwrap_or_default(),
        relays: peer.relay_urls.join(", "),
        direct_addrs: peer
            .direct_addrs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Helper for Join tab live invite preview.
pub(super) fn decode_join_preview(raw: &str) -> Option<Result<InvitePayload, String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(InvitePayload::decode(trimmed).map_err(|e| e.to_string()))
}
