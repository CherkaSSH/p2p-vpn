//! A profile changes which daemon the window controls, not which daemons run.
use super::*;
use p2p_vpn::config::{
    list_profiles, profile_client_socket_path, profile_config_path, profile_tun_name,
    random_subnet, sanitize_profile_name,
};

#[derive(Default)]
pub(super) struct MeshPicker {
    pub(super) active: Option<String>,
    profiles: Vec<(String, PathBuf)>,
    base: PathBuf,
    base_is_default: bool,
    launch_socket: Option<PathBuf>,
    launch_profile: Option<String>,
    input: String,
}

impl MeshPicker {
    pub(super) fn new(path: &Path, is_default: bool, socket: Option<&Path>) -> Self {
        let active = path.file_stem().and_then(|s| s.to_str()).and_then(|name| {
            (!is_default && profile_config_path(name).ok().as_deref() == Some(path))
                .then(|| name.to_owned())
        });
        let base = if active.is_some() {
            default_config_path()
        } else {
            path.to_owned()
        };
        Self {
            base,
            base_is_default: is_default || active.is_some(),
            launch_socket: socket.map(Path::to_owned),
            launch_profile: active.clone(),
            active,
            profiles: list_profiles(),
            input: String::new(),
        }
    }

    pub(super) fn refresh(&mut self) {
        self.profiles = list_profiles();
    }

    pub(super) fn target(&self) -> WorkerTarget {
        WorkerTarget {
            profile: self.active.clone(),
            explicit: if self.active == self.launch_profile {
                self.launch_socket.clone()
            } else {
                None
            },
        }
    }

    fn base_label(&self) -> &str {
        if self.base_is_default {
            return tr().app.default_mesh;
        }
        self.base
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("config.toml")
    }

    pub(super) fn label(&self) -> &str {
        self.active.as_deref().unwrap_or_else(|| self.base_label())
    }

    pub(super) fn menu(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<Option<String>> {
        let mut choice = None;
        ui.set_min_width(204.0);
        ui.add_enabled_ui(!busy, |ui| {
            if ui
                .selectable_label(self.active.is_none(), self.base_label())
                .clicked()
            {
                choice = Some(None);
            }
            for (name, _) in &self.profiles {
                let selected = self.active.as_ref() == Some(name);
                if ui.selectable_label(selected, name).clicked() {
                    choice = Some(Some(name.clone()));
                }
            }
            ui.separator();
            let t = &tr().app;
            let edit = ui.add(
                TextEdit::singleline(&mut self.input)
                    .hint_text(t.profile_hint)
                    .desired_width(200.0),
            );
            let name = self.input.trim();
            let duplicate = self.profiles.iter().any(|(n, _)| n == name);
            let valid = sanitize_profile_name(name).is_ok() && !duplicate;
            if !valid && !duplicate && !name.is_empty() {
                ui.label(mono_text("[A–Z a–z 0–9 _ -] · 1–32", 11.0).color(pal().amber));
            }
            if ui
                .add_enabled(valid, secondary_button_widget(t.add_mesh))
                .clicked()
                || (valid && edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                choice = Some(Some(name.to_owned()));
            }
        });
        if choice.is_some() {
            self.input.clear();
            ui.close();
        }
        choice.filter(|name| name != &self.active)
    }
}

impl VpnApp {
    pub(super) fn prepare_profile(&mut self) {
        self.reload_disk_state();
        self.init_form = InitForm::default();
        self.join_form = JoinForm::default();
        if let Some(name) = &self.meshes.active {
            self.init_form.name.clone_from(name);
            self.init_form.subnet = random_subnet().to_string();
            self.init_form.tun = profile_tun_name(name);
            self.join_form.tun.clone_from(&self.init_form.tun);
        }
    }

    pub(super) fn switch_profile(&mut self, ctx: &egui::Context, name: Option<String>) {
        if self.service_busy || self.privilege_prompt.is_some() {
            return;
        }
        let Some(desktop) = &self.desktop else { return };
        let (path, mut sock, is_default) = if let Some(n) = name.as_deref() {
            let paths = profile_config_path(n).and_then(|path| {
                profile_client_socket_path(n).map(|sock| (path, Some(sock), false))
            });
            match paths {
                Ok(p) => p,
                Err(e) => {
                    self.notify_err(e.to_string());
                    return;
                }
            }
        } else {
            (self.meshes.base.clone(), None, self.meshes.base_is_default)
        };
        if name == self.meshes.launch_profile && self.meshes.launch_socket.is_some() {
            sock.clone_from(&self.meshes.launch_socket);
        }
        self.meshes.active = name;
        self.config_path = path;
        self.is_default_config = is_default;
        self.explicit_sock = sock;
        let target = self.meshes.target();
        self.last_sock = target.socket();
        // Drop the old event receiver. Late status, security and clipboard replies
        // cannot reach the new mesh, even across a rapid A -> B -> A switch.
        (self.tx_cmd, self.rx_ev) =
            spawn_worker(&desktop.rt, ctx.clone(), target, self.cancel.clone());
        self.status = None;
        self.last_error = None;
        self.service_status = ServiceStatus::default();
        self.toast = None;
        self.selected_peer = None;
        self.peer_filter.clear();
        self.merge_token_input.clear();
        self.peer_form = PeerForm::default();
        self.firewall_form = security::FirewallRuleForm::default();
        self.activity = ActivityLog::default();
        self.tracker = ThroughputTracker::default();
        self.invalidate_invite();
        self.prepare_profile();
        self.setup_mode = SetupMode::Init;
        self.tab = if self.local_config.is_none() && self.local_config_err.is_none() {
            Tab::Setup
        } else {
            Tab::Dashboard
        };
        let _ = self.tx_cmd.send(WorkerCmd::RefreshService);
    }

    pub(super) fn mesh_conflict(&self) -> Option<String> {
        let cfg = self.local_config.as_ref()?;
        let base = &self.meshes.base;
        let paths = std::iter::once(base).chain(self.meshes.profiles.iter().map(|(_, p)| p));
        for path in paths.filter(|p| *p != &self.config_path) {
            let socket = if path == base {
                if self.meshes.launch_profile.is_none() {
                    resolve_sock(self.meshes.launch_socket.as_deref())
                } else {
                    client_control_socket_path()
                }
            } else {
                let name = path.file_stem()?.to_str()?;
                profile_client_socket_path(name).ok()?
            };
            if !sock_exists(&socket) {
                continue;
            }
            let Ok(other) = Config::load(path) else {
                continue;
            };
            if cfg.interface.name == other.interface.name
                || p2p_vpn::federation::subnets_overlap(cfg.network.subnet, other.network.subnet)
            {
                return Some(fill(tr().app.mesh_conflict, &[&other.network.name]));
            }
        }
        None
    }
}
