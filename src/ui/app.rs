//! App shell: state lifecycle, shortcuts, sidebar, toasts and frame routing.

use super::*;

impl VpnApp {
    pub(super) fn new(
        ctx: egui::Context,
        rt: tokio::runtime::Handle,
        config_path: PathBuf,
        is_default_config: bool,
        explicit_sock: Option<PathBuf>,
        start_minimized: bool,
        initial_uri: Option<String>,
    ) -> Self {
        let cancel = CancellationToken::new();
        let meshes = profiles::MeshPicker::new(&config_path, is_default_config, explicit_sock.as_deref());
        let target = meshes.target();
        let last_sock = target.socket();
        let explicit_sock = if meshes.active.is_some() {
            Some(last_sock.clone())
        } else {
            explicit_sock
        };
        let (tx_cmd, rx_ev) = spawn_worker(&rt, ctx.clone(), target, cancel.clone());
        let settings_path = UiSettings::default_path();
        let settings = UiSettings::load(settings_path.as_deref());
        i18n::set_lang(settings.lang);

        let (tray_tx, tray_rx) = std_mpsc::channel();
        let uri_sock_bound =
            tray::spawn_uri_listener(&rt, ctx.clone(), tray_tx.clone(), cancel.clone());
        let window_state = if start_minimized && Self::platform_supports_tray_hide() {
            WindowLifecycle::PendingInitialHide {
                frames_left: 2,
                deadline: Instant::now() + Duration::from_secs(2),
            }
        } else {
            WindowLifecycle::Visible
        };

        let mut app = Self {
            config_path,
            is_default_config,
            explicit_sock,
            last_sock,
            meshes,
            tx_cmd,
            rx_ev,
            cancel: cancel.clone(),
            tab: Tab::Dashboard,
            setup_mode: SetupMode::Init,
            peer_view: PeerViewMode::Topology,
            status: None,
            last_error: None,
            tracker: ThroughputTracker::default(),
            selected_peer: None,
            peer_filter: String::new(),
            local_config: None,
            local_config_err: None,
            persisted_peers: Vec::new(),
            invite: None,
            invite_loading: false,
            invite_error: None,
            invite_gen: 0,
            init_form: InitForm::default(),
            join_form: JoinForm::default(),
            peer_form: PeerForm::default(),
            firewall_form: security::FirewallRuleForm::default(),
            toast: None,
            settings,
            settings_path,
            applied: None,
            activity: ActivityLog::default(),
            show_shortcuts: false,
            desktop: Some(Desktop { rt: rt.clone(), initialized: false }),
            tray_rx: Some(tray_rx),
            tray_handle: None,
            uri_sock_bound,
            last_tray_state: None,
            window_state,
            pending_copy_invite: false,
            merge_token_input: String::new(),
            service_status: ServiceStatus::default(),
            service_busy: false,
            privilege_prompt: None,
            update_info: None,
            update_checking: false,
            update_error: None,
            update_dismissed: false,
        };
        app.prepare_profile();
        if app.settings.check_updates {
            app.request_update_check();
        }
        if let Some(uri) = initial_uri {
            app.handle_open_uri(uri);
        }
        // egui applies font and zoom changes at the start of the next pass.
        app.sync_appearance(&ctx);
        let initial_tray = app.build_tray_state();
        app.tray_handle = tray::spawn_tray(&rt, ctx, initial_tray.clone(), tray_tx, cancel);
        app.last_tray_state = Some(initial_tray);
        app
    }

    pub(super) fn remove_live_peer(&mut self, endpoint_id: String) {
        let label = short_id(&endpoint_id);
        if self.local_config.as_ref().is_some_and(|cfg| {
            cfg.peers.iter().any(|peer| peer.endpoint_id == endpoint_id)
        }) {
            match remove_static_peer(&self.config_path, &endpoint_id) {
                Ok(cfg) => self.local_config = Some(cfg),
                Err(e) => {
                    self.notify_err(e.to_string());
                    return;
                }
            }
        }
        self.selected_peer = None;
        self.invalidate_invite();
        self.deny_peer_ui(endpoint_id, &label);
    }

    pub(super) fn reload_disk_state(&mut self) {
        if self.config_path.exists() {
            match Config::load(&self.config_path) {
                Ok(cfg) => {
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
    }

    pub(super) fn notify_ok(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            is_error: false,
            until: Instant::now() + TOAST_TTL,
        });
    }

    pub(super) fn notify_err(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            is_error: true,
            until: Instant::now() + TOAST_TTL + Duration::from_secs(2),
        });
    }

    pub(super) fn copy_with_toast(
        &mut self,
        ctx: &egui::Context,
        text: impl Into<String>,
        label: &str,
    ) {
        ctx.copy_text(text.into());
        self.notify_ok(fill(tr().common.copied, &[&label]));
    }

    pub(super) fn invalidate_invite(&mut self) {
        self.invite_gen = self.invite_gen.wrapping_add(1);
        self.invite = None;
        self.invite_loading = false;
        self.invite_error = None;
        self.pending_copy_invite = false;
    }

    pub(super) fn config_mismatch(&self) -> Option<String> {
        let status = self.status.as_ref()?;
        if let Some(m) = &status.config_mismatch {
            return Some(m.reason.clone());
        }
        if let Some(cfg) = &self.local_config {
            let mut diffs = Vec::new();
            if cfg
                .secret_key()
                .ok()
                .map(|k| k.public().to_string())
                .as_deref()
                != Some(status.endpoint_id.as_str())
            {
                diffs.push("endpoint_id");
            }
            if cfg.interface.ip != status.local_ip {
                diffs.push("local_ip");
            }
            if cfg.network.subnet != status.subnet {
                diffs.push("subnet");
            }
            if cfg.network.name != status.network_name {
                diffs.push("network_name");
            }
            if !diffs.is_empty() {
                return Some(format!("{} changed on disk", diffs.join(", ")));
            }
        } else if let Some(err) = &self.local_config_err {
            return Some(err.clone());
        }
        None
    }

    pub(super) fn show_config_mismatch_banner(&mut self, ui: &mut egui::Ui) {
        let Some(reason) = self.config_mismatch() else {
            return;
        };
        let p = pal();
        Frame::new()
            .fill(theme::alpha(p.amber, 16))
            .stroke(Stroke::new(1.0, theme::alpha(p.amber, 90)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            body_text(
                                format!(
                                    "On-disk config differs from running daemon ({reason}). Restart the service to apply changes."
                                ),
                                12.5,
                            )
                            .color(p.amber),
                        )
                        .wrap(),
                    );
                    let can_restart = self.service_status.installed
                        && !self.service_busy
                        && (self.meshes.active.is_none() || cfg!(target_os = "linux"));
                    if can_restart && primary_button(ui, tr().settings.service_restart).clicked() {
                        self.trigger_service_action(ServiceAction::Restart);
                    }
                });
            });
        ui.add_space(12.0);
    }

    pub(super) fn request_update_check(&mut self) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        self.update_error = None;
        let _ = self.tx_cmd.send(WorkerCmd::CheckUpdate);
    }

    pub(super) fn show_update_banner(&mut self, ui: &mut egui::Ui) {
        if self.update_dismissed {
            return;
        }
        let Some(info) = self.update_info.clone().filter(|i| i.update_available) else {
            return;
        };
        let p = pal();
        Frame::new()
            .fill(theme::alpha(p.accent, 16))
            .stroke(Stroke::new(1.0, theme::alpha(p.accent, 90)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(
                            body_text(
                                format!(
                                    "Update available: p2p-vpn v{} (current v{}).",
                                    info.latest_version, info.current_version
                                ),
                                12.5,
                            )
                            .color(p.text_primary),
                        )
                        .wrap(),
                    );
                    if primary_button(ui, "Open release").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(info.release_url));
                    }
                    if secondary_button(ui, "Dismiss").clicked() {
                        self.update_dismissed = true;
                    }
                });
            });
        ui.add_space(12.0);
    }

    pub(super) fn request_invite(&mut self) {
        self.invite_gen = self.invite_gen.wrapping_add(1);
        if self.local_config.is_none() && self.status.is_none() {
            self.invite = None;
            self.invite_loading = false;
            self.invite_error = None;
            self.pending_copy_invite = false;
            return;
        }
        self.invite_loading = true;
        self.invite_error = None;
        let _ = self.tx_cmd.send(WorkerCmd::FetchInvite {
            config_path: self.config_path.clone(),
            generation: self.invite_gen,
        });
    }

    pub(super) fn trigger_service_action(&mut self, action: ServiceAction) {
        if self.service_busy || self.privilege_prompt.is_some() {
            return;
        }
        if self.meshes.active.is_some()
            && (!cfg!(target_os = "linux")
                || !matches!(
                    action,
                    ServiceAction::Start | ServiceAction::Stop | ServiceAction::Restart
                ))
        {
            return;
        }
        if matches!(action, ServiceAction::Start | ServiceAction::Install | ServiceAction::Restart)
            && let Some(conflict) = self.mesh_conflict()
        {
            self.notify_err(conflict);
            return;
        }
        let sock = self
            .explicit_sock
            .clone()
            .unwrap_or_else(p2p_vpn::config::default_service_control_socket_path);
        // Prefer native OS Polkit dialog (`pkexec`); fall back to our in-app `sudo` modal
        // only when `pkexec` is missing or reports no running authentication agent.
        if service::is_root() || service::pkexec_available() {
            self.dispatch_service_action(
                action,
                self.config_path.clone(),
                sock,
                service::Elevation::Pkexec,
            );
            return;
        }
        self.open_privilege_prompt(action, sock, None);
    }

    fn open_privilege_prompt(
        &mut self,
        action: ServiceAction,
        sock: PathBuf,
        error: Option<String>,
    ) {
        self.show_shortcuts = false;
        let command_preview = service::format_sudo_command(action, &self.config_path, &sock);
        #[cfg(target_os = "linux")]
        let command_preview = match self.meshes.active.as_deref() {
            Some(name) => match service::ProfileCommand::new(name, action, &self.config_path, &sock) {
                Ok(command) => command.preview(),
                Err(e) => {
                    self.notify_err(e.to_string());
                    return;
                }
            },
            None => command_preview,
        };
        self.privilege_prompt = Some(PrivilegePrompt {
            action,
            config_path: self.config_path.clone(),
            sock,
            command_preview,
            password: String::new(),
            show_password: false,
            focus_requested: true,
            error,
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

    pub(super) fn handle_open_uri(&mut self, uri: String) {
        let trimmed = uri.trim();
        if trimmed.is_empty() {
            return;
        }
        self.join_form.token = trimmed.to_string();
        self.setup_mode = SetupMode::Join;
        self.tab = Tab::Setup;
        self.show_shortcuts = false;
    }

    pub(super) fn refresh_all(&mut self) {
        self.meshes.refresh();
        self.reload_disk_state();
        let _ = self.tx_cmd.send(WorkerCmd::RefreshStatus);
        let _ = self.tx_cmd.send(WorkerCmd::RefreshService);
        if self.tab == Tab::Invite {
            self.request_invite();
        }
    }

    pub(super) fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx_ev.try_recv() {
            match ev {
                WorkerEvent::Status { sock, status, at } => {
                    self.last_sock = sock;
                    let came_online = self.status.is_none();
                    if came_online && self.window_state.is_visible() {
                        self.settings.start_connection_effect(ctx);
                    }
                    let identity_changed = self.status.as_ref().is_some_and(|prev| {
                        prev.endpoint_id != status.endpoint_id
                            || prev.local_ip != status.local_ip
                            || prev.network_name != status.network_name
                    });
                    if self.selected_peer.as_ref().is_some_and(|id| {
                        !status.peers.iter().any(|peer| &peer.endpoint_id == id)
                    }) {
                        self.selected_peer = None;
                    }
                    self.tracker.record(at, &status);
                    let toast = self
                        .activity
                        .on_status(self.status.as_ref(), &status, unix_ms());
                    self.status = Some(status);
                    self.last_error = None;
                    if (came_online && self.invite.as_ref().is_some_and(|i| !i.live))
                        || identity_changed
                    {
                        self.invalidate_invite();
                        if self.tab == Tab::Invite {
                            self.request_invite();
                        }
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
                            if std::mem::take(&mut self.pending_copy_invite) {
                                self.copy_with_toast(ctx, inv.token.clone(), tr().common.what_invite_token);
                            }
                            self.invite = Some(inv);
                            self.invite_error = None;
                        }
                        Err(e) => {
                            if std::mem::take(&mut self.pending_copy_invite) {
                                self.tab = Tab::Invite;
                                self.show_window(ctx);
                            }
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
                            self.privilege_prompt = None;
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
                                if self.tab == Tab::Invite {
                                    self.request_invite();
                                }
                            }
                        }
                        Err(service::ElevationError::Dismissed) => {
                            if let Some(prompt) = &mut self.privilege_prompt {
                                prompt.busy = false;
                                prompt.focus_requested = true;
                            }
                        }
                        Err(service::ElevationError::NoPolkitAgent(msg)) => {
                            if let Some(prompt) = &mut self.privilege_prompt {
                                prompt.busy = false;
                                prompt.error = Some(msg);
                                prompt.focus_requested = true;
                            } else {
                                let sock = self
                                    .explicit_sock
                                    .clone()
                                    .unwrap_or_else(p2p_vpn::config::default_service_control_socket_path);
                                self.open_privilege_prompt(action, sock, None);
                                self.show_window(ctx);
                            }
                        }
                        Err(service::ElevationError::Failed(msg)) => {
                            if let Some(prompt) = &mut self.privilege_prompt {
                                prompt.busy = false;
                                prompt.error = Some(msg);
                                prompt.focus_requested = true;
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
                        ctx.copy_text(token);
                        self.notify_ok(tr().federation.toast_token_copied);
                    }
                    Err(e) => self.notify_err(e),
                },
                WorkerEvent::UpdateChecked(res) => {
                    self.update_checking = false;
                    match res {
                        Ok(info) => {
                            self.update_error = None;
                            if info.update_available {
                                self.update_dismissed = false;
                            }
                            self.update_info = Some(info);
                        }
                        Err(e) => {
                            self.update_error = Some(e);
                        }
                    }
                }
            }
        }
        if let Some(t) = &self.toast
            && Instant::now() >= t.until
        {
            self.toast = None;
        }
    }

    fn build_tray_state(&self) -> tray::TrayState {
        let a = &tr().app;
        let connected_peers = self.status.as_ref().map_or(0, |s| {
            s.peers.iter().filter(|p| p.state == "connected").count()
        });
        tray::TrayState {
            visible: self.window_state.is_visible(),
            can_hide: self.can_hide_to_tray(),
            online: self.status.is_some(),
            network_name: self
                .status
                .as_ref()
                .map(|s| s.network_name.clone())
                .or_else(|| self.local_config.as_ref().map(|c| c.network.name.clone())),
            local_ip: self.status.as_ref().map(|s| s.local_ip.to_string()),
            connected_peers,
            service_installed: self.service_status.systemd_available && self.service_status.installed,
            service_active: self.service_status.active,
            has_config: self.local_config.is_some(),
            labels: tray::TrayLabels {
                show_window: a.tray_show,
                hide_window: a.tray_hide,
                copy_ip: a.copy_virtual_ip,
                copy_invite: a.tray_copy_invite,
                start_service: a.tray_start_service,
                stop_service: a.tray_stop_service,
                settings: a.nav_settings,
                quit: a.tray_quit,
                status_online: a.tray_online,
                status_offline: a.status_offline,
            },
        }
    }

    fn sync_tray(&mut self) {
        let Some(handle) = &self.tray_handle else {
            return;
        };
        let next = self.build_tray_state();
        if self.last_tray_state.as_ref() != Some(&next) {
            handle.update(next.clone());
            self.last_tray_state = Some(next);
        }
    }

    pub(super) fn platform_supports_tray_hide() -> bool {
        // Native Wayland cannot hide or restore a winit window. Keep the menu,
        // but never intercept Close when there's no reliable way to reopen it.
        cfg!(any(target_os = "macos", target_os = "windows"))
            || (cfg!(any(
                target_os = "linux",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
            )) && std::env::var_os("WAYLAND_DISPLAY").is_none()
                && std::env::var_os("WAYLAND_SOCKET").is_none())
    }

    pub(super) fn tray_is_active(&self) -> bool {
        self.tray_handle
            .as_ref()
            .is_some_and(tray::TrayHandle::is_active)
    }

    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        if self.window_state == WindowLifecycle::Quitting {
            return;
        }
        self.window_state = WindowLifecycle::Visible;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(super) fn can_hide_to_tray(&self) -> bool {
        Self::platform_supports_tray_hide()
            && self.settings.close_to_tray
            && self.window_state != WindowLifecycle::Quitting
            && self.tray_is_active()
    }

    pub(super) fn hide_window(&mut self, ctx: &egui::Context) {
        if self.window_state == WindowLifecycle::Quitting
            || !Self::platform_supports_tray_hide()
            || !self.tray_is_active()
        {
            return;
        }
        self.window_state = WindowLifecycle::HiddenToTray;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    pub(super) fn request_quit(&mut self, ctx: &egui::Context) {
        self.window_state = WindowLifecycle::Quitting;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    pub(super) fn drain_tray_commands(&mut self, ctx: &egui::Context) {
        while let Some(cmd) = self.tray_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match cmd {
                tray::TrayCommand::ToggleVisible => {
                    if self.window_state.is_visible() && self.can_hide_to_tray() {
                        self.hide_window(ctx);
                    } else {
                        self.show_window(ctx);
                    }
                }
                tray::TrayCommand::Show => self.show_window(ctx),
                tray::TrayCommand::OpenUri(uri) => {
                    self.handle_open_uri(uri);
                    self.show_window(ctx);
                }
                tray::TrayCommand::CopyVirtualIp => {
                    if let Some(ip) = self.status.as_ref().map(|s| s.local_ip.to_string()) {
                        self.copy_with_toast(ctx, ip, tr().common.what_virtual_ip);
                    }
                }
                tray::TrayCommand::CopyInvite => {
                    let fresh_tok = self
                        .invite
                        .as_ref()
                        .filter(|i| i.live || self.status.is_none())
                        .map(|i| i.token.clone());
                    if let Some(tok) = fresh_tok {
                        self.copy_with_toast(ctx, tok, tr().common.what_invite_token);
                    } else if self.local_config.is_some() || self.status.is_some() {
                        self.pending_copy_invite = true;
                        self.request_invite();
                    }
                }
                tray::TrayCommand::OpenSettings => {
                    self.select_tab(Tab::Settings);
                    self.show_window(ctx);
                }
                tray::TrayCommand::ServiceStart => {
                    self.trigger_service_action(ServiceAction::Start);
                    if self.privilege_prompt.is_some() {
                        self.show_window(ctx);
                    }
                }
                tray::TrayCommand::ServiceStop => {
                    self.trigger_service_action(ServiceAction::Stop);
                    if self.privilege_prompt.is_some() {
                        self.show_window(ctx);
                    }
                }
                tray::TrayCommand::Quit => {
                    self.request_quit(ctx);
                    break;
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Keyboard shortcuts
    // -----------------------------------------------------------------------

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::Key;
        const TAB_KEYS: [(Key, Tab); 6] = [
            (Key::Num1, Tab::Dashboard),
            (Key::Num2, Tab::Invite),
            (Key::Num3, Tab::Peers),
            (Key::Num4, Tab::Setup),
            (Key::Num5, Tab::Activity),
            (Key::Num6, Tab::Settings),
        ];

        // Global window commands must work even while a text field or modal has focus.
        let (quit_app, toggle_fullscreen) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(Key::Q),
                i.key_pressed(Key::F11),
            )
        });
        if quit_app {
            self.request_quit(ctx);
            return;
        }
        if toggle_fullscreen {
            let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
        }

        if self.privilege_prompt.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        let modal_open = self.show_shortcuts;
        let on_dashboard = self.tab == Tab::Dashboard;
        let mut next_tab = None;
        let mut do_refresh = false;
        let mut toggle_view = false;
        let mut toggle_help = false;
        let mut escape = false;

        ctx.input(|i| {
            toggle_help = i.key_pressed(Key::F1)
                || i
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(s) if s == "?"));
            escape = i.key_pressed(Key::Escape);
            // While the overlay is open only Esc / ? / F1 act.
            if modal_open {
                return;
            }
            next_tab = TAB_KEYS
                .iter()
                .find(|(k, _)| i.key_pressed(*k))
                .map(|&(_, t)| t);
            do_refresh = i.key_pressed(Key::R);
            toggle_view = on_dashboard && i.key_pressed(Key::T);
        });
        if toggle_help {
            self.show_shortcuts = !self.show_shortcuts;
        } else if escape {
            if self.show_shortcuts {
                self.show_shortcuts = false;
            } else {
                self.selected_peer = None;
            }
        }
        if let Some(t) = next_tab {
            self.select_tab(t);
        }
        if do_refresh {
            self.refresh_all();
        }
        if toggle_view {
            self.peer_view = match self.peer_view {
                PeerViewMode::List => PeerViewMode::Topology,
                PeerViewMode::Topology => PeerViewMode::List,
            };
        }
    }

    fn select_tab(&mut self, t: Tab) {
        self.tab = t;
        if t == Tab::Invite
            && (self.invite.is_none()
                || (self.status.is_some() && self.invite.as_ref().is_some_and(|i| !i.live)))
        {
            self.request_invite();
        }
    }

    // -----------------------------------------------------------------------
    // Left Navigation Rail
    // -----------------------------------------------------------------------

    pub(super) fn show_sidebar(&mut self, ui: &mut egui::Ui) {
        /// Height of the bottom identity card (host row + IP row + margins).
        const IDENTITY_H: f32 = 58.0;
        /// Height of the cfg/sock footer rows.
        const PATHS_H: f32 = 31.0;

        let p = pal();
        let t = &tr().app;
        let screen = ui.ctx().content_rect();
        let compact = screen.width() < 680.0 || screen.height() < 450.0;
        let sidebar_w = if compact { 62.0 } else { SIDEBAR_WIDTH };
        let top_margin = chrome::sidebar_top_margin(ui.ctx(), chrome::detect_chrome_mode());
        egui::Panel::left("sidebar")
            .exact_size(sidebar_w)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.bg_sidebar)
                    .inner_margin(Margin {
                        left: if compact { 9 } else { 12 },
                        right: if compact { 9 } else { 12 },
                        top: top_margin,
                        bottom: if compact { 6 } else { 16 },
                    })
                    .stroke(Stroke::new(1.0, p.border_hairline)),
            )
            .show(ui, |ui| {
                // Subtle ambient status glow wash at top of sidebar
                let (wash_color, status_label, sub_label) = if let Some(s) = &self.status {
                    (p.green, tr().common.state_connected, s.network_name.as_str())
                } else if let Some(cfg) = &self.local_config {
                    (p.amber, t.status_offline, cfg.network.name.as_str())
                } else {
                    (p.accent, t.status_unconfigured, t.unconfigured_hint)
                };
                if !p.flat {
                    let wash_rect = Rect::from_min_size(
                        Pos2::new(
                            ui.max_rect().left() - 12.0,
                            ui.max_rect().top() - f32::from(top_margin),
                        ),
                        Vec2::new(sidebar_w, 96.0 + f32::from(top_margin - 16)),
                    );
                    paint_vertical_gradient(
                        ui.painter(),
                        wash_rect,
                        theme::alpha(wash_color, if p.dark { 24 } else { 30 }),
                        Color32::TRANSPARENT,
                    );
                }

                let mut switch = None;
                if compact {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let brand = ui.vertical_centered(|ui| {
                        self.sidebar_emblem(ui);
                    }).response.interact(Sense::click());
                    ui.painter().circle_filled(brand.rect.center() + Vec2::splat(12.0), 5.0, p.bg_sidebar);
                    ui.painter().circle_filled(brand.rect.center() + Vec2::splat(12.0), 3.5, wash_color);
                    brand.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, status_label));
                    let mut copy = None;
                    egui::Popup::menu(&brand)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                        ui.set_max_width(300.0);
                        ScrollArea::vertical().max_height(screen.height() - 32.0).show(ui, |ui| {
                        ui.label(semibold(status_label, 13.0).color(wash_color));
                        ui.label(sub_label);
                        ui.separator();
                        switch = self.meshes.menu(ui, self.service_busy);
                        ui.separator();
                        if let Some(ip) = self.status.as_ref().map(|s| s.local_ip)
                            .or_else(|| self.local_config.as_ref().map(|c| c.interface.ip))
                            && ui.button(format!("{} ({ip})", t.copy_virtual_ip)).clicked()
                        {
                            copy = Some((ip.to_string(), tr().common.what_virtual_ip));
                        }
                        for (label, path, what) in [
                            (t.path_config, &self.config_path, tr().common.what_config_path),
                            (t.path_socket, &self.last_sock, tr().common.what_socket_path),
                        ] {
                            let path = path.display().to_string();
                            if ui.button(format!("{label}: {path}")).clicked() {
                                copy = Some((path, what));
                            }
                        }
                        });
                    });
                    brand.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("{status_label}\n{sub_label}"));
                    if let Some((text, what)) = copy {
                        self.copy_with_toast(ui.ctx(), text, what);
                        egui::Popup::close_all(ui.ctx());
                    }
                } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    self.sidebar_emblem(ui);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(semibold("p2p-vpn", 16.0).color(p.text_primary));
                        ui.label(body_text(t.tagline, 11.0).color(p.text_muted));
                    });
                });

                ui.add_space(6.0);

                let dot_color = if self.status.is_some() {
                    p.green
                } else if self.local_config.is_some() {
                    p.amber
                } else {
                    p.text_muted
                };
                Frame::new()
                    .fill(theme::alpha(dot_color, if p.dark { 16 } else { 22 }))
                    .stroke(Stroke::new(
                        1.0,
                        theme::alpha(dot_color, if p.dark { 62 } else { 90 }),
                    ))
                    .corner_radius(p.corners(9))
                    .inner_margin(Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            paint_status_dot(ui, dot_color, self.status.is_some());
                            ui.add(
                                egui::Label::new(semibold(status_label, 12.5).color(dot_color))
                                    .truncate(),
                            );
                        });
                        ui.add(egui::Label::new(body_text(sub_label, 11.5).color(p.text_secondary)).truncate());
                    });

                ui.add_space(6.0);
                egui::ComboBox::from_id_salt("mesh_profile_switcher")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(format!("{}: {}", t.mesh, self.meshes.label()))
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        switch = self.meshes.menu(ui, self.service_busy);
                    });
                }
                if let Some(choice) = switch {
                    self.switch_profile(ui.ctx(), choice);
                }
                let online_badge = self.status.as_ref().map(|s| {
                    s.peers
                        .iter()
                        .filter(|p| p.state == "connected")
                        .count()
                        .to_string()
                });
                let pending_count = self
                    .status
                    .as_ref()
                    .map_or(0, |s| s.security.pending_peers.len());
                let static_badge = if pending_count > 0 {
                    Some(format!("{pending_count}!"))
                } else {
                    self.local_config
                        .as_ref()
                        .filter(|c| !c.peers.is_empty())
                        .map(|c| c.peers.len().to_string())
                };
                let unread = self.activity.unread();
                let unread_badge = (unread > 0).then(|| {
                    if unread > 99 {
                        "99+".to_owned()
                    } else {
                        unread.to_string()
                    }
                });

                let items: [(NavIcon, &str, Option<&str>, &str, Tab); 6] = [
                    (NavIcon::Overview, t.nav_overview, online_badge.as_deref(), "1", Tab::Dashboard),
                    (NavIcon::Invite, t.nav_invite, None, "2", Tab::Invite),
                    (NavIcon::Peers, t.nav_peers, static_badge.as_deref(), "3", Tab::Peers),
                    (NavIcon::Setup, t.nav_setup, None, "4", Tab::Setup),
                    (NavIcon::Activity, t.nav_activity, unread_badge.as_deref(), "5", Tab::Activity),
                    (NavIcon::Settings, t.nav_settings, None, "6", Tab::Settings),
                ];
                let mut clicked_tab = None;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (icon, label, badge, key, tab) in items {
                        if nav_item(ui, icon, label, badge, Some(key), self.tab == tab) {
                            clicked_tab = Some(tab);
                        }
                    }
                });
                if let Some(tab) = clicked_tab {
                    self.select_tab(tab);
                }

                if compact {
                    ui.add_space((ui.available_height() - 18.0).max(0.0));
                    ui.vertical_centered(|ui| {
                        if keycap(ui, "?", true).on_hover_text(t.shortcuts_hint).clicked() {
                            self.show_shortcuts = true;
                        }
                    });
                    return;
                }

                // Bottom-pinned identity card (dropped when the window is too short) + paths
                let local_identity = if let Some(s) = &self.status {
                    Some((s.hostname.clone(), s.local_ip.to_string(), s.subnet))
                } else {
                    self.local_config.as_ref().map(|c| {
                        (
                            c.network.hostname.clone(),
                            c.interface.ip.to_string(),
                            c.network.subnet,
                        )
                    })
                };
                let full_footer = IDENTITY_H + PATHS_H + 2.0 * ui.spacing().item_spacing.y;
                let local_identity =
                    local_identity.filter(|_| ui.available_height() >= full_footer + 4.0);
                let footer_h = if local_identity.is_some() {
                    full_footer
                } else {
                    PATHS_H + ui.spacing().item_spacing.y
                };
                ui.add_space((ui.available_height() - footer_h).max(4.0));

                if let Some((host, ip, subnet)) = local_identity {
                    let mut clicked_copy = false;
                    Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_hairline))
                        .corner_radius(p.corners(9))
                        .inner_margin(Margin::symmetric(11, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.horizontal(|ui| {
                                let name_w = ui.available_width() - 26.0;
                                ui.scope(|ui| {
                                    ui.set_max_width(name_w);
                                    ui.add(
                                        egui::Label::new(
                                            semibold(&host, 12.5).color(p.text_primary),
                                        )
                                        .truncate(),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_copy_button(ui, t.copy_virtual_ip) {
                                        clicked_copy = true;
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.label(mono_text(&ip, 13.0).color(p.sky))
                                    .on_hover_text(subnet.to_string());
                                ui.label(
                                    mono_text(format!("/{}", subnet.prefix_len()), 11.0)
                                        .color(p.text_muted),
                                );
                            });
                        });
                    if clicked_copy {
                        self.copy_with_toast(ui.ctx(), ip, tr().common.what_virtual_ip);
                    }
                }

                let file_name = |path: &Path| {
                    path.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string())
                };
                let cfg_name = file_name(&self.config_path);
                let cfg_full = self.config_path.display().to_string();
                let sock_name = file_name(&self.last_sock);
                let sock_full = self.last_sock.display().to_string();
                let mut copy_cfg = false;
                let mut copy_sock = false;
                let mut open_help = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let paths_w = ui.available_width() - 26.0;
                    ui.vertical(|ui| {
                        ui.set_width(paths_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let path_label = |ui: &mut egui::Ui,
                                          prefix: &str,
                                          name: &str,
                                          what: &str,
                                          full: &str| {
                            ui.add(
                                egui::Label::new(
                                    mono_text(format!("{prefix}: {name}"), 10.5)
                                        .color(p.text_muted),
                                )
                                .sense(Sense::click())
                                .truncate(),
                            )
                            .on_hover_text(fill(t.click_to_copy, &[&what, &full]))
                            .clicked()
                        };
                        copy_cfg = path_label(
                            ui,
                            t.path_config,
                            &cfg_name,
                            tr().common.what_config_path,
                            &cfg_full,
                        );
                        copy_sock = path_label(
                            ui,
                            t.path_socket,
                            &sock_name,
                            tr().common.what_socket_path,
                            &sock_full,
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        open_help = keycap(ui, "?", true)
                            .on_hover_text(t.shortcuts_hint)
                            .clicked();
                    });
                });
                if copy_cfg {
                    self.copy_with_toast(ui.ctx(), cfg_full, tr().common.what_config_path);
                }
                if copy_sock {
                    self.copy_with_toast(ui.ctx(), sock_full, tr().common.what_socket_path);
                }
                if open_help {
                    self.show_shortcuts = true;
                }
            });
    }

    // -----------------------------------------------------------------------
    // Keyboard Shortcuts Overlay
    // -----------------------------------------------------------------------

    pub(super) fn show_shortcuts_modal(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let p = pal();
        let t = &tr().app;
        let screen = ctx.content_rect();
        let mut close = false;

        egui::Area::new(Id::unique("shortcuts_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let scrim = if p.dark {
                    theme::alpha(p.bg_canvas, 175)
                } else {
                    theme::alpha(p.text_strong, 85)
                };
                ui.painter().rect_filled(screen, CornerRadius::ZERO, scrim);
                if ui.allocate_rect(screen, Sense::click()).clicked() {
                    close = true;
                }
            });

        let card_w = 380.0_f32.min(screen.width() - 40.0).max(240.0);
        let nav_rows: [(&str, &str); 6] = [
            ("1", t.nav_overview),
            ("2", t.nav_invite),
            ("3", t.nav_peers),
            ("4", t.nav_setup),
            ("5", t.nav_activity),
            ("6", t.nav_settings),
        ];
        let action_rows: [(&[&str], &str); 5] = [
            (&["R"], t.sc_refresh),
            (&["T"], t.sc_toggle_view),
            (&[t.key_ctrl, "+", "-"], t.sc_zoom),
            (&["?", "F1"], t.sc_help),
            (&[t.key_esc], t.sc_escape),
        ];
        let row = |ui: &mut egui::Ui, keys: &[&str], desc: &str| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(104.0, 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(104.0);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for k in keys {
                            keycap(ui, k, false);
                        }
                    },
                );
                ui.add(
                    egui::Label::new(body_text(desc, 12.5).color(p.text_secondary)).truncate(),
                );
            });
        };

        egui::Area::new(Id::unique("shortcuts_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fade_in(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(p.corners(12))
                    .inner_margin(Margin::same(18))
                    .shadow(egui::Shadow {
                        offset: [0, 10],
                        blur: 28,
                        spread: 0,
                        color: p.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_width(card_w - 36.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.add(
                            egui::Label::new(semibold(t.shortcuts_title, 15.0).color(p.text_strong))
                                .truncate(),
                        );
                        paint_hairline_divider(ui);
                        ScrollArea::vertical()
                            .max_height((screen.height() - 170.0).max(80.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                card_kicker(ui, t.shortcuts_nav);
                                for (key, desc) in nav_rows {
                                    row(ui, &[key], desc);
                                }
                                ui.add_space(4.0);
                                card_kicker(ui, t.shortcuts_actions);
                                for (keys, desc) in action_rows {
                                    row(ui, keys, desc);
                                }
                            });
                        paint_hairline_divider(ui);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(ui, tr().common.close).clicked() {
                                close = true;
                            }
                        });
                    });
            });

        if close {
            self.show_shortcuts = false;
        }
    }

    // -----------------------------------------------------------------------
    // Privilege Escalation Modal
    // -----------------------------------------------------------------------

    pub(super) fn show_privilege_modal(&mut self, ctx: &egui::Context) {
        if self.privilege_prompt.is_none() {
            return;
        }
        let p = pal();
        let t = &tr().app;
        let screen = ctx.content_rect();
        let sudo_ok = service::sudo_available();
        let pkexec_ok = service::pkexec_available();

        let is_busy = self.privilege_prompt.as_ref().is_some_and(|pr| pr.busy);
        let esc_pressed = !is_busy && ctx.input(|i| i.key_pressed(egui::Key::Escape));

        let mut cancel = esc_pressed;
        let mut submit_sudo = false;
        let mut submit_pkexec = false;
        let mut copy_cmd: Option<String> = None;

        egui::Area::new(Id::unique("privilege_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let scrim = if p.dark {
                    theme::alpha(p.bg_canvas, 185)
                } else {
                    theme::alpha(p.text_strong, 95)
                };
                ui.painter().rect_filled(screen, CornerRadius::ZERO, scrim);
                if ui.allocate_rect(screen, Sense::click()).clicked() && !is_busy {
                    cancel = true;
                }
            });

        let card_w = 440.0_f32.min(screen.width() - 32.0).max(280.0);

        egui::Area::new(Id::unique("privilege_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fade_in(false)
            .show(ctx, |ui| {
                let Some(prompt) = self.privilege_prompt.as_mut() else {
                    return;
                };
                let (action_title, action_desc, accent_tone) = match prompt.action {
                    ServiceAction::Install => (t.priv_action_install, t.priv_desc_install, p.accent),
                    ServiceAction::Uninstall => (t.priv_action_uninstall, t.priv_desc_uninstall, p.red),
                    ServiceAction::Start => (t.priv_action_start, t.priv_desc_control, p.green),
                    ServiceAction::Stop => (t.priv_action_stop, t.priv_desc_control, p.amber),
                    ServiceAction::Restart => (t.priv_action_restart, t.priv_desc_control, p.accent),
                };

                Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(p.corners(12))
                    .inner_margin(Margin::same(18))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 32,
                        spread: 0,
                        color: p.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_width(card_w - 38.0);
                        ScrollArea::vertical()
                            .max_height((screen.height() - 70.0).max(80.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;

                        // Header: shield-lock emblem + title & specific action
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            paint_privilege_emblem(ui, accent_tone);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(
                                    egui::Label::new(
                                        semibold(t.priv_title, 15.0).color(p.text_strong),
                                    )
                                    .wrap(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        body_text(action_title, 12.5).color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                            });
                        });

                        ui.add(
                            egui::Label::new(body_text(action_desc, 12.0).color(p.text_muted))
                                .wrap(),
                        );

                        // Command preview + copy icon
                        ui.horizontal(|ui| {
                            ui.label(semibold(t.priv_command, 10.0).color(p.text_muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_copy_button(ui, t.priv_copy_command) {
                                    copy_cmd = Some(prompt.command_preview.clone());
                                }
                            });
                        });
                        Frame::new()
                            .fill(p.bg_input)
                            .stroke(Stroke::new(1.0, p.border_hairline))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        mono_text(format!("$ {}", prompt.command_preview), 11.5)
                                            .color(p.text_primary),
                                    )
                                    .wrap(),
                                );
                            });

                        // Password field for sudo -S
                        if sudo_ok {
                            ui.add_space(2.0);
                            ui.label(
                                semibold(t.priv_password_label, 12.0).color(p.text_primary),
                            );
                            ui.add_enabled_ui(!prompt.busy, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let toggle_lbl = if prompt.show_password {
                                        t.priv_hide
                                    } else {
                                        t.priv_show
                                    };
                                    let toggle_w = (toggle_lbl.chars().count() as f32 * 7.2 + 24.0)
                                        .clamp(58.0, 96.0);
                                    let field_w = (ui.available_width() - toggle_w - 26.0).max(120.0);
                                    let edit = egui::TextEdit::singleline(&mut prompt.password)
                                        .password(!prompt.show_password)
                                        .hint_text(t.priv_password_hint)
                                        .desired_width(field_w)
                                        .margin(Margin::symmetric(10, 7));
                                    let resp = ui.add(edit);
                                    if prompt.focus_requested {
                                        resp.request_focus();
                                        prompt.focus_requested = false;
                                    }
                                    if resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        submit_sudo = true;
                                    }
                                    if ui
                                        .add_sized(
                                            Vec2::new(toggle_w, 31.0),
                                            secondary_button_widget(toggle_lbl),
                                        )
                                        .clicked()
                                    {
                                        prompt.show_password = !prompt.show_password;
                                    }
                                });
                            });
                        }

                        // Inline authentication error
                        if let Some(err) = &prompt.error {
                            let err_bg = theme::mix(p.bg_card, p.red, if p.dark { 0.16 } else { 0.08 });
                            let err_fg = if p.dark {
                                theme::mix(p.text_strong, p.red, 0.25)
                            } else {
                                theme::mix(p.text_primary, p.red, 0.45)
                            };
                            Frame::new()
                                .fill(err_bg)
                                .stroke(Stroke::new(1.0, theme::alpha(p.red, 140)))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(7.0, 4.0);
                                        paint_status_dot(ui, p.red, false);
                                        ui.add(
                                            egui::Label::new(body_text(err, 11.5).color(err_fg))
                                                .wrap(),
                                        );
                                    });
                                });
                        }

                        paint_hairline_divider(ui);

                        // Footer buttons
                        ui.add_enabled_ui(!prompt.busy, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                if pkexec_ok && sudo_ok
                                    && secondary_button(ui, t.priv_use_pkexec)
                                        .on_hover_text(t.priv_use_pkexec_hint)
                                        .clicked()
                                {
                                    submit_pkexec = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let ok_lbl = if prompt.busy {
                                        t.priv_working
                                    } else {
                                        t.priv_authenticate
                                    };
                                    if (sudo_ok || pkexec_ok)
                                        && primary_button(ui, ok_lbl).clicked()
                                    {
                                        if sudo_ok {
                                            submit_sudo = true;
                                        } else {
                                            submit_pkexec = true;
                                        }
                                    }
                                    if secondary_button(ui, t.priv_cancel).clicked() {
                                        cancel = true;
                                    }
                                });
                            });
                        });
                        });
                    });
            });

        if let Some(cmd) = copy_cmd {
            self.copy_with_toast(ctx, cmd, tr().common.what_start_command);
        }
        if cancel && !is_busy {
            self.privilege_prompt = None;
            return;
        }
        if (submit_sudo || submit_pkexec) && !is_busy {
            let dispatch = self.privilege_prompt.as_mut().map(|pr| {
                pr.busy = true;
                pr.error = None;
                let elevation = if submit_sudo {
                    service::Elevation::SudoPassword(pr.take_password())
                } else {
                    pr.wipe_password();
                    service::Elevation::Pkexec
                };
                (pr.action, pr.config_path.clone(), pr.sock.clone(), elevation)
            });
            if let Some((action, cfg, sock, elevation)) = dispatch {
                self.dispatch_service_action(action, cfg, sock, elevation);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Floating Toast Overlay
    // -----------------------------------------------------------------------

    pub(super) fn show_floating_toast(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else { return };
        let p = pal();
        let tone = if toast.is_error { p.red } else { p.green };
        let bg = theme::mix(p.bg_card, tone, if p.dark { 0.14 } else { 0.08 });
        let border = theme::alpha(tone, if p.dark { 140 } else { 160 });
        let fg = if p.dark {
            theme::mix(p.text_strong, tone, 0.18)
        } else {
            theme::mix(p.text_primary, tone, 0.35)
        };
        let msg = &toast.message;
        let mut dismiss = false;

        egui::Area::new(Id::unique("floating_toast"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(p.corners(9))
                    .inner_margin(Margin::symmetric(14, 9))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: p.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_max_width((ctx.content_rect().width() - 72.0).min(390.0));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            paint_status_dot(ui, tone, false);
                            ui.scope(|ui| {
                                ui.set_max_width(ui.available_width() - 34.0);
                                ui.add(egui::Label::new(body_text(msg, 12.5).color(fg)).wrap());
                            });
                            if ui
                                .add(
                                    egui::Button::new(body_text("x", 11.5).color(p.text_muted))
                                        .frame(false),
                                )
                                .on_hover_text(tr().common.dismiss)
                                .clicked()
                            {
                                dismiss = true;
                            }
                        });
                    });
            });

        if dismiss {
            self.toast = None;
        }
    }

    pub(super) fn render(&mut self, ui: &mut egui::Ui) {
        self.sync_appearance(ui.ctx());
        self.drain_events(ui.ctx());
        self.handle_shortcuts(ui.ctx());

        let prev_tab = self.tab;
        self.show_sidebar(ui);
        if self.tab != prev_tab {
            // Ensure lazy CJK font is installed before Settings renders "简体中文".
            self.sync_appearance(ui.ctx());
        }

        let chrome_mode = chrome::detect_chrome_mode();
        if chrome::show_titlebar(ui, chrome_mode) {
            if self.can_hide_to_tray() {
                self.hide_window(ui.ctx());
            } else {
                self.request_quit(ui.ctx());
            }
        }

        let panel_pad: i8 = if ui.ctx().content_rect().width() < 640.0 {
            14
        } else {
            20
        };
        let top_pad = chrome::content_top_margin(ui.ctx(), chrome_mode);
        // The native renderer already cleared the canvas. Only overpaint it
        // when the theme changed after the start of this frame.
        let mut canvas = Frame::new().inner_margin(Margin {
            left: panel_pad,
            right: panel_pad,
            top: top_pad,
            bottom: 18,
        });
        if ui.visuals().panel_fill != pal().bg_canvas {
            canvas = canvas.fill(pal().bg_canvas);
        }
        egui::CentralPanel::default()
            .frame(canvas)
            .show(ui, |ui| {
                // Keep form labels and controls within scanning distance on wide displays.
                let max_width = match self.tab {
                    Tab::Dashboard | Tab::Activity => 1400.0,
                    _ => 1040.0,
                };
                let gutter = ((ui.available_width() - max_width) * 0.5).max(0.0);
                let mut bounds = ui.available_rect_before_wrap();
                bounds.min.x += gutter;
                bounds.max.x -= gutter;
                // Scroll fades read the background from the UI stack, not the framebuffer.
                let stack = egui::UiStackInfo::default().with_frame(canvas.fill(pal().bg_canvas));
                let content = egui::UiBuilder::new()
                    .id_salt(&self.config_path)
                    .max_rect(bounds)
                    .ui_stack_info(stack);
                ui.scope_builder(content, |ui| {
                    ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            match self.tab {
                                Tab::Dashboard => self.show_dashboard(ui),
                                Tab::Invite => self.show_invite_tab(ui),
                                Tab::Peers => self.show_peers_tab(ui),
                                Tab::Setup => self.show_setup_tab(ui),
                                Tab::Activity => self.show_activity_tab(ui),
                                Tab::Settings => self.show_settings_tab(ui),
                            }
                        });
                });
            });

        self.show_shortcuts_modal(ui.ctx());
        self.show_privilege_modal(ui.ctx());
        self.show_floating_toast(ui.ctx());
        self.sync_tray();
    }
}

impl Drop for VpnApp {
    fn drop(&mut self) {
        self.cancel.cancel();
        tray::cleanup_uri_socket(&self.uri_sock_bound);
    }
}

impl eframe::App for VpnApp {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Leave the first frame to the renderer. This also runs when the
        // window is hidden, so minimized launches still register the URI.
        if let Some(desktop) = &mut self.desktop && !desktop.initialized {
            if ctx.cumulative_frame_nr() == 0 {
                ctx.request_repaint();
            } else {
                desktop.initialized = true;
                let tx = self.tx_cmd.clone();
                desktop.rt.spawn_blocking(move || {
                    let _ = service::ensure_desktop_integration();
                    let _ = tx.send(WorkerCmd::RefreshService);
                });
            }
        }
        self.sync_appearance(ctx);
        self.drain_events(ctx);
        self.drain_tray_commands(ctx);

        // Hide to tray after eframe's mandatory first-frame `window.set_visible(true)`,
        // once the tray icon is actually registered (never hide into a trayless black hole).
        if let WindowLifecycle::PendingInitialHide {
            frames_left,
            deadline,
        } = self.window_state
        {
            let next_frames = frames_left.saturating_sub(1);
            if next_frames == 0 && self.tray_is_active() {
                self.hide_window(ctx);
            } else if Instant::now() >= deadline {
                self.window_state = WindowLifecycle::Visible;
            } else {
                self.window_state = WindowLifecycle::PendingInitialHide {
                    frames_left: next_frames,
                    deadline,
                };
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        // The frame that hides a window can still report focus. Only a show
        // command or the loss of the tray host should reverse that transition.
        if self.window_state == WindowLifecycle::HiddenToTray && !self.tray_is_active() {
            self.show_window(ctx);
        }

        if ctx.input(|i| i.viewport().close_requested()) && self.can_hide_to_tray() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }

        self.sync_tray();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.cancel.cancel();
        tray::cleanup_uri_socket(&self.uri_sock_bound);
    }
}
