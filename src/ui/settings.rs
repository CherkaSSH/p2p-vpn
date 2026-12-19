//! Persisted UI preferences (language, theme, accent, zoom, notifications) and the Settings tab.

use super::*;
use i18n::Lang;
use serde::{Deserialize, Serialize};
use theme::{Accent, ThemeChoice};

pub(super) const ZOOM_STEPS: [f32; 6] = [0.85, 1.0, 1.1, 1.25, 1.4, 1.6];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct UiSettings {
    pub(crate) lang: Lang,
    pub(crate) theme: ThemeChoice,
    pub(crate) accent: Accent,
    pub(crate) connection_effects: bool,
    pub(crate) zoom: f32,
    /// Toast when a peer connects or disconnects.
    pub(crate) notify_peer_events: bool,
    /// Hide window to system tray when closed instead of quitting.
    pub(crate) close_to_tray: bool,
    /// Check GitHub Releases for newer versions on startup.
    pub(crate) check_updates: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            lang: Lang::from_env(),
            theme: ThemeChoice::System,
            accent: Accent::Auto,
            connection_effects: true,
            zoom: 1.0,
            notify_peer_events: true,
            close_to_tray: true,
            check_updates: true,
        }
    }
}

impl UiSettings {
    /// Per-user `ui.toml` path (`APPDATA`/`USERPROFILE` on Windows, `XDG_CONFIG_HOME` or
    /// `~/Library/Application Support` on macOS, XDG `~/.config` on Linux); independent of `--config`.
    pub(crate) fn default_path() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        {
            let base = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".config"))
                })?;
            return Some(base.join("p2p-vpn").join("ui.toml"));
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                return Some(dir.join("p2p-vpn").join("ui.toml"));
            }
            let home = std::env::var_os("HOME").map(PathBuf::from)?;
            let xdg = home.join(".config").join("p2p-vpn").join("ui.toml");
            if xdg.exists() {
                return Some(xdg);
            }
            return Some(
                home.join("Library")
                    .join("Application Support")
                    .join("p2p-vpn")
                    .join("ui.toml"),
            );
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|base| base.join("p2p-vpn").join("ui.toml"))
        }
    }

    /// Missing or unreadable files yield defaults; unknown/missing keys fall back per field.
    pub(crate) fn load(path: Option<&Path>) -> Self {
        let mut s: Self = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        s.zoom = clamp_zoom(s.zoom);
        s
    }

    pub(crate) fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }
}

pub(super) fn clamp_zoom(z: f32) -> f32 {
    if z.is_finite() {
        z.clamp(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1])
    } else {
        1.0
    }
}

/// What was last pushed into egui / thread-locals, to re-apply only on change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AppliedLook {
    theme: ThemeChoice,
    accent: Accent,
    system_dark: bool,
    lang: Lang,
    cjk: bool,
    zoom: f32,
}

impl VpnApp {
    /// Pushes theme, language, fonts and zoom into egui when settings or the OS theme changed.
    pub(super) fn sync_appearance(&mut self, ctx: &egui::Context) {
        // egui's own Ctrl +/- zoom: adopt and persist it.
        if let Some(prev) = self.applied
            && (ctx.zoom_factor() - prev.zoom).abs() > 0.001
        {
            let zoom = clamp_zoom(ctx.zoom_factor());
            if zoom != ctx.zoom_factor() {
                ctx.set_zoom_factor(zoom);
            }
            if zoom != self.settings.zoom {
                self.settings.zoom = zoom;
                self.save_settings();
            }
        }

        let s = &self.settings;
        let system_dark = ctx.system_theme() != Some(egui::Theme::Light);
        let next = AppliedLook {
            theme: s.theme,
            accent: s.accent,
            system_dark,
            lang: s.lang,
            // The language picker shows `简体中文` in its own script: load CJK while it is visible.
            cjk: s.lang.needs_cjk()
                || self.tab == Tab::Settings
                || self.applied.is_some_and(|a| a.cjk),
            zoom: s.zoom,
        };
        let prev = self.applied;
        if prev == Some(next) {
            return;
        }
        if prev.is_none_or(|p| {
            (p.theme, p.accent, p.system_dark) != (next.theme, next.accent, next.system_dark)
        }) {
            let p = theme::palette(next.theme, next.accent, next.system_dark);
            theme::set_current(p);
            theme::apply(ctx, &p);
        }
        i18n::set_lang(next.lang);
        // The CJK face is large: load it the first time it is needed, then keep it.
        if prev.is_none_or(|p| p.cjk != next.cjk) {
            configure_fonts(ctx, next.cjk);
        }
        if prev.is_none_or(|p| p.zoom != next.zoom) {
            ctx.set_zoom_factor(next.zoom);
        }
        self.applied = Some(next);
    }

    pub(super) fn save_settings(&mut self) {
        let Some(path) = self.settings_path.clone() else {
            return;
        };
        if let Err(e) = self.settings.save(&path) {
            self.notify_err(format!("{e:#}"));
        }
    }

    pub(super) fn show_settings_tab(&mut self, ui: &mut egui::Ui) {
        let system_dark = ui.ctx().system_theme() != Some(egui::Theme::Light);

        self.settings_header(ui);
        ui.add_space(16.0);
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.security_section(ui);
        });
        ui.add_space(14.0);
        if self.local_config.is_some() {
            show_surface_card(ui, Margin::same(18), |ui| {
                ui.set_width(ui.available_width());
                self.topology_and_federation_section(ui);
            });
            ui.add_space(14.0);
        }
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.appearance_section(ui, system_dark);
        });
        ui.add_space(14.0);
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.language_section(ui);
        });
        ui.add_space(14.0);
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.system_section(ui);
        });
        ui.add_space(14.0);
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.behavior_section(ui);
        });
        ui.add_space(14.0);
        show_surface_card(ui, Margin::same(18), |ui| {
            ui.set_width(ui.available_width());
            self.diagnostics_section(ui);
        });
        ui.add_space(8.0);
    }

    fn settings_header(&mut self, ui: &mut egui::Ui) {
        let s = &tr().settings;
        let galley = button_galley(ui, s.reset_defaults);
        let mut reset = false;
        text_with_control(
            ui,
            galley.size().x + BUTTON_PAD_X,
            |ui| {
                ui.label(semibold(s.title, 22.0).color(pal().text_primary));
                ui.label(body_text(s.subtitle, 13.0).color(pal().text_secondary));
            },
            |ui| reset = ghost_button(ui, galley).clicked(),
        );
        if reset {
            self.settings = UiSettings::default();
            self.save_settings();
            self.notify_ok(s.reset_toast);
        }
    }

    fn appearance_section(&mut self, ui: &mut egui::Ui, system_dark: bool) {
        let s = &tr().settings;
        card_kicker(ui, s.appearance);
        ui.add_space(6.0);

        section_label(ui, s.theme);
        if let Some(t) = theme_gallery(ui, self.settings.theme, self.settings.accent, system_dark)
            && t != self.settings.theme
        {
            self.settings.theme = t;
            self.settings.start_connection_effect(ui.ctx());
            self.save_settings();
        }
        ui.add_space(14.0);

        if self.settings.theme == ThemeChoice::Business {
            ui.label(body_text(s.business_hint, 12.0).color(pal().text_secondary));
            ui.add_space(6.0);
        } else if self.settings.theme.has_connection_effect() {
            let animate = &mut self.settings.connection_effects;
            let mut changed = false;
            text_with_control(
                ui,
                TOGGLE_SIZE.x,
                |ui| {
                    ui.label(body_text(s.connection_effects, 12.5).color(pal().text_primary));
                },
                |ui| changed = toggle_switch(ui, animate, s.connection_effects).changed(),
            );
            if changed {
                self.settings.start_connection_effect(ui.ctx());
                self.save_settings();
            }
            ui.add_space(6.0);
        }

        section_label(ui, s.accent);
        let dark = pal().dark;
        let auto_color = theme::palette(self.settings.theme, Accent::Auto, system_dark).accent;
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            for a in Accent::ALL {
                let swatch = match a.color(dark) {
                    Some(c) => Swatch::Solid(c),
                    None => Swatch::Auto(auto_color),
                };
                if choice_chip(ui, accent_name(a), a == self.settings.accent, swatch).clicked() {
                    picked = Some(a);
                }
            }
        });
        if let Some(a) = picked
            && a != self.settings.accent
        {
            self.settings.accent = a;
            self.save_settings();
        }
        ui.add_space(14.0);

        section_label(ui, s.scale);
        let zoom = if ui.available_width() >= 480.0 {
            let mut z = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                z = zoom_selector(ui, self.settings.zoom);
                ui.add(egui::Label::new(body_text(s.scale_hint, 11.5).color(pal().text_muted)).wrap());
            });
            z
        } else {
            let z = zoom_selector(ui, self.settings.zoom);
            ui.add_space(4.0);
            ui.label(body_text(s.scale_hint, 11.5).color(pal().text_muted));
            z
        };
        if let Some(z) = zoom {
            self.settings.zoom = z;
            self.save_settings();
        }
    }

    fn language_section(&mut self, ui: &mut egui::Ui) {
        let s = &tr().settings;
        card_kicker(ui, s.language);
        ui.label(body_text(s.language_desc, 12.0).color(pal().text_secondary));
        ui.add_space(6.0);
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            for l in Lang::ALL {
                if choice_chip(ui, l.native_name(), l == self.settings.lang, Swatch::None).clicked()
                {
                    picked = Some(l);
                }
            }
        });
        if let Some(l) = picked
            && l != self.settings.lang
        {
            self.settings.lang = l;
            self.save_settings();
        }
    }
    fn system_section(&mut self, ui: &mut egui::Ui) {
        let s = &tr().settings;
        let p = pal();
        card_kicker(ui, s.system_section);
        ui.add_space(6.0);

        // 1. OS background daemon service (systemd / launchd / rc.d)
        let st = self.service_status.clone();
        let service_label = if cfg!(any(
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
        )) {
            "rc.d service"
        } else if cfg!(target_os = "macos") {
            "launchd service"
        } else {
            s.service_label
        };
        let service_unavail = if cfg!(any(
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
        )) {
            "rc.d unavailable"
        } else if cfg!(target_os = "macos") {
            "launchd unavailable"
        } else {
            s.service_unavailable
        };
        let (pill_col, pill_txt) = if !st.systemd_available {
            (p.text_muted, service_unavail)
        } else if st.active {
            (p.green, s.service_active)
        } else if st.installed {
            (p.amber, s.service_stopped)
        } else {
            (p.text_muted, s.service_not_installed)
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.label(semibold(service_label, 13.0).color(p.text_primary));
            status_pill(ui, pill_col, pill_txt);
        });
        let desc = if self.meshes.active.is_some() {
            tr().app.profile_service
        } else {
            s.service_desc
        };
        ui.add(egui::Label::new(body_text(desc, 12.0).color(p.text_secondary)).wrap());
        ui.add_space(8.0);

        if st.systemd_available {
            let has_cfg = self.config_path.exists() || self.local_config.is_some();
            let mut act: Option<ServiceAction> = None;
            ui.add_enabled_ui(!self.service_busy && (self.meshes.active.is_none() || has_cfg || st.active), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if !st.installed {
                        ui.add_enabled_ui(has_cfg, |ui| {
                            let lbl = if self.service_busy {
                                s.service_working
                            } else {
                                s.service_install
                            };
                            if primary_button(ui, lbl).clicked() {
                                act = Some(ServiceAction::Install);
                            }
                        });
                    } else {
                        if st.active {
                            if secondary_button(ui, s.service_stop).clicked() {
                                act = Some(ServiceAction::Stop);
                            }
                            if self.meshes.active.is_none() && secondary_button(ui, s.service_restart).clicked() {
                                act = Some(ServiceAction::Restart);
                            }
                        } else if primary_button(ui, s.service_start).clicked() {
                            act = Some(ServiceAction::Start);
                        }
                        if self.meshes.active.is_none() && danger_ghost_button(ui, s.service_uninstall).clicked() {
                            act = Some(ServiceAction::Uninstall);
                        }
                    }
                });
            });
            if !st.installed && !has_cfg {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(body_text(s.service_need_config, 11.5).color(p.text_muted))
                        .wrap(),
                );
            }
            if let Some(a) = act {
                self.trigger_service_action(a);
            }
        }

        ui.add_space(6.0);
        paint_hairline_divider(ui);
        ui.add_space(6.0);

        // 2. Minimize to tray on close
        let can_hide = Self::platform_supports_tray_hide() && self.tray_is_active();
        let mut close_tray = can_hide && self.settings.close_to_tray;
        let description = if can_hide {
            s.close_to_tray_desc
        } else {
            s.tray_unavailable
        };
        text_with_control(
            ui,
            TOGGLE_SIZE.x,
            |ui| setting_text(ui, s.close_to_tray, description),
            |ui| {
                ui.add_enabled_ui(can_hide, |ui| {
                    toggle_switch(ui, &mut close_tray, s.close_to_tray);
                });
            },
        );
        if can_hide && close_tray != self.settings.close_to_tray {
            self.settings.close_to_tray = close_tray;
            self.save_settings();
        }

        ui.add_space(6.0);
        paint_hairline_divider(ui);
        ui.add_space(6.0);

        // 3. Start in tray on desktop login
        let mut autostart = self.service_status.tray_autostart;
        text_with_control(
            ui,
            TOGGLE_SIZE.x,
            |ui| setting_text(ui, s.tray_autostart, s.tray_autostart_desc),
            |ui| {
                toggle_switch(ui, &mut autostart, s.tray_autostart);
            },
        );
        if autostart != self.service_status.tray_autostart {
            match service::set_tray_autostart(autostart) {
                Ok(()) => self.service_status.tray_autostart = autostart,
                Err(e) => self.notify_err(format!("{e:#}")),
            }
        }

        ui.add_space(6.0);
        paint_hairline_divider(ui);
        ui.add_space(6.0);

        // 4. `dpvn:` invite URI handler
        let uri_ok = self.service_status.uri_handler_installed;
        let galley = button_galley(ui, s.uri_register_btn);
        text_with_control(
            ui,
            galley.size().x + BUTTON_PAD_X,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                    ui.label(semibold(s.uri_handler, 13.0).color(p.text_primary));
                    status_pill(
                        ui,
                        if uri_ok { p.green } else { p.text_muted },
                        if uri_ok {
                            s.uri_registered
                        } else {
                            s.uri_not_registered
                        },
                    );
                });
                ui.add(
                    egui::Label::new(body_text(s.uri_handler_desc, 12.0).color(p.text_secondary))
                        .wrap(),
                );
            },
            |ui| {
                if ghost_button(ui, galley).clicked() {
                    match service::ensure_desktop_integration() {
                        Ok(()) => {
                            self.service_status.uri_handler_installed = true;
                            self.notify_ok(s.uri_registered_toast);
                        }
                        Err(e) => self.notify_err(format!("{e:#}")),
                    }
                }
            },
        );
    }

    fn behavior_section(&mut self, ui: &mut egui::Ui) {
        let s = &tr().settings;
        card_kicker(ui, s.behavior);
        ui.add_space(6.0);

        let mut on = self.settings.notify_peer_events;
        text_with_control(
            ui,
            TOGGLE_SIZE.x,
            |ui| setting_text(ui, s.notify_peers, s.notify_peers_desc),
            |ui| {
                toggle_switch(ui, &mut on, s.notify_peers);
            },
        );
        if on != self.settings.notify_peer_events {
            self.settings.notify_peer_events = on;
            self.save_settings();
        }

        ui.add_space(4.0);
        paint_hairline_divider(ui);
        ui.add_space(4.0);

        let mut check_updates = self.settings.check_updates;
        text_with_control(
            ui,
            TOGGLE_SIZE.x,
            |ui| {
                setting_text(
                    ui,
                    "Check for updates on startup",
                    "Query GitHub Releases in the background when opening the app",
                )
            },
            |ui| {
                toggle_switch(ui, &mut check_updates, "Check for updates on startup");
            },
        );
        if check_updates != self.settings.check_updates {
            self.settings.check_updates = check_updates;
            self.save_settings();
        }

        ui.add_space(4.0);
        paint_hairline_divider(ui);
        ui.add_space(4.0);

        let galley = button_galley(ui, s.shortcuts_open);
        text_with_control(
            ui,
            galley.size().x + BUTTON_PAD_X,
            |ui| setting_text(ui, s.shortcuts_title, s.shortcuts_desc),
            |ui| {
                if ghost_button(ui, galley).clicked() {
                    self.show_shortcuts = true;
                }
            },
        );
    }

    fn diagnostics_section(&mut self, ui: &mut egui::Ui) {
        let s = &tr().settings;
        card_kicker(ui, s.diagnostics);
        ui.add_space(6.0);

        // Side-by-side keys need room for long paths next to them; stack on narrow cards.
        let key_w = if ui.available_width() >= 460.0 {
            150.0
        } else {
            0.0
        };
        let config_path = self.config_path.display().to_string();
        let socket_path = self.last_sock.display().to_string();
        let mut copy: Option<(String, &str)> = None;

        kv_row(ui, s.version, key_w, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                ui.label(mono_text(env!("CARGO_PKG_VERSION"), 12.0).color(pal().text_primary));
                if self.update_checking {
                    ui.label(body_text("Checking...", 11.5).color(pal().text_muted));
                } else if let Some(info) = self.update_info.clone() {
                    if info.update_available {
                        status_pill(
                            ui,
                            pal().accent,
                            &format!("v{} available", info.latest_version),
                        );
                        if secondary_button(ui, "Open release").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(info.release_url));
                        }
                    } else {
                        status_pill(ui, pal().green, "Up to date");
                    }
                } else if let Some(err) = &self.update_error {
                    ui.label(body_text(err, 11.5).color(pal().red));
                }
                if !self.update_checking && secondary_button(ui, "Check for updates").clicked() {
                    self.request_update_check();
                }
            });
        });
        kv_divider(ui);
        kv_row(ui, s.daemon, key_w, |ui| {
            if self.status.is_some() {
                status_pill(ui, pal().green, s.daemon_running);
            } else {
                status_pill(ui, pal().text_muted, s.daemon_stopped);
            }
        });
        kv_divider(ui);
        kv_row(ui, s.config_path, key_w, |ui| {
            if path_value(ui, &config_path) {
                copy = Some((config_path.clone(), tr().common.what_config_path));
            }
        });
        kv_divider(ui);
        kv_row(ui, s.socket_path, key_w, |ui| {
            if path_value(ui, &socket_path) {
                copy = Some((socket_path.clone(), tr().common.what_socket_path));
            }
        });
        kv_divider(ui);
        kv_row(ui, s.settings_path, key_w, |ui| match &self.settings_path {
            Some(p) => {
                ui.label(mono_text(p.display().to_string(), 12.0).color(pal().text_primary));
            }
            None => {
                ui.label(body_text(s.settings_unsaved, 12.0).color(pal().text_muted));
            }
        });
        if let Some((text, what)) = copy {
            self.copy_with_toast(ui.ctx(), text, what);
        }

        ui.add_space(12.0);
        if primary_button(ui, s.copy_diagnostics).clicked() {
            let json = self.diagnostics_json(&config_path, &socket_path);
            self.copy_with_toast(ui.ctx(), json, tr().common.what_diagnostics);
        }
    }

    fn diagnostics_json(&self, config_path: &str, socket_path: &str) -> String {
        let s = &self.settings;
        let report = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "lang": s.lang,
            "theme": s.theme,
            "accent": s.accent,
            "connection_effects": s.connection_effects,
            "zoom": s.zoom,
            "config_path": config_path,
            "socket_path": socket_path,
            "daemon_online": self.status.is_some(),
            "status": self.status,
            "last_error": self.last_error,
            "total_tx_bps": self.tracker.total_rate.tx_bps,
            "total_rx_bps": self.tracker.total_rate.rx_bps,
        });
        serde_json::to_string_pretty(&report).expect("a JSON value always serializes")
    }
}

// ---------------------------------------------------------------------------
// Settings widgets

const BUTTON_PAD_X: f32 = 28.0;
const TOGGLE_SIZE: Vec2 = Vec2::new(36.0, 20.0);

fn accent_name(a: Accent) -> &'static str {
    let s = &tr().settings;
    match a {
        Accent::Auto => s.accent_auto,
        Accent::Blue => s.accent_blue,
        Accent::Violet => s.accent_violet,
        Accent::Green => s.accent_green,
        Accent::Orange => s.accent_orange,
        Accent::Pink => s.accent_pink,
        Accent::Teal => s.accent_teal,
    }
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(semibold(text, 13.0).color(pal().text_primary));
}

fn setting_text(ui: &mut egui::Ui, title: &str, desc: &str) {
    ui.label(semibold(title, 13.0).color(pal().text_primary));
    ui.label(body_text(desc, 12.0).color(pal().text_secondary));
}

/// Wrapping text column on the left, a fixed-width control right-aligned beside it.
fn text_with_control(
    ui: &mut egui::Ui,
    control_w: f32,
    text: impl FnOnce(&mut egui::Ui),
    control: impl FnOnce(&mut egui::Ui),
) {
    let text_w = ui.available_width() - control_w - 16.0;
    if text_w < 180.0 {
        ui.vertical(text);
        ui.horizontal(control);
        return;
    }
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            text(ui);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

/// Lays out a button label once so its width can be reserved before painting.
fn button_galley(ui: &egui::Ui, label: &str) -> Arc<egui::Galley> {
    ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(12.5),
        Color32::PLACEHOLDER,
    )
}

fn ghost_button(ui: &mut egui::Ui, galley: Arc<egui::Galley>) -> egui::Response {
    let size = Vec2::new(galley.size().x + BUTTON_PAD_X, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    button_feedback(ui, &resp, galley.text());
    if ui.is_rect_visible(rect) {
        let p = pal();
        let (fill, border) = if resp.is_pointer_button_down_on() {
            (theme::mix(p.bg_raised_hover, p.accent, 0.2), p.accent)
        } else if resp.hovered() {
            (p.bg_raised_hover, p.border_strong)
        } else {
            (p.bg_raised, p.border_hairline)
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        painter.galley(rect.center() - galley.size() * 0.5, galley, p.text_primary);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
pub(super) enum Swatch {
    None,
    Solid(Color32),
    /// Ring in the theme's own accent: the color follows the theme.
    Auto(Color32),
}

pub(super) fn settings_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    desc: &str,
    value: &mut bool,
) {
    text_with_control(
        ui,
        TOGGLE_SIZE.x,
        |ui| setting_text(ui, title, desc),
        |ui| {
            toggle_switch(ui, value, title);
        },
    );
}

pub(super) fn choice_chip(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    swatch: Swatch,
) -> egui::Response {
    let galley = button_galley(ui, label);
    let lead = if matches!(swatch, Swatch::None) {
        0.0
    } else {
        20.0
    };
    let size = Vec2::new(galley.size().x + 26.0 + lead, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    button_feedback(ui, &resp, label);
    if ui.is_rect_visible(rect) {
        let p = pal();
        let hovered = resp.hovered();
        let (fill, stroke) = if selected {
            (p.bg_card_active, Stroke::new(1.5, p.accent))
        } else if hovered {
            (p.bg_raised_hover, Stroke::new(1.0, p.border_strong))
        } else {
            (p.bg_raised, Stroke::new(1.0, p.border_hairline))
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(15),
            fill,
            stroke,
            StrokeKind::Inside,
        );
        let dot = Pos2::new(rect.left() + 19.0, rect.center().y);
        match swatch {
            Swatch::None => {}
            Swatch::Solid(c) => {
                painter.circle_filled(dot, 6.5, c);
                painter.circle_stroke(dot, 6.5, Stroke::new(1.0, theme::alpha(p.text_primary, 40)));
            }
            Swatch::Auto(c) => {
                painter.circle_stroke(dot, 5.5, Stroke::new(2.0, c));
                painter.circle_filled(dot, 2.2, c);
            }
        }
        let color = if selected || hovered {
            p.text_strong
        } else {
            p.text_secondary
        };
        let pos = Pos2::new(
            rect.left() + 13.0 + lead,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(pos, galley, color);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn theme_gallery(
    ui: &mut egui::Ui,
    current: ThemeChoice,
    accent: Accent,
    system_dark: bool,
) -> Option<ThemeChoice> {
    const GAP: f32 = 10.0;
    const MIN_W: f32 = 92.0;
    let w = ui.available_width();
    // Balance rows instead of leaving a single tile on the last line.
    let count = ThemeChoice::ALL.len();
    let capacity = ((w + GAP) / (MIN_W + GAP)).floor() as usize;
    let cols = count.div_ceil(count.div_ceil(capacity.max(1)));
    let cell_w = ((w - (cols - 1) as f32 * GAP) / cols as f32)
        .min(150.0)
        .floor();
    let preview_h = (cell_w * 0.6).round();

    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        for row in ThemeChoice::ALL.chunks(cols) {
            ui.horizontal(|ui| {
                for &choice in row {
                    let card = theme_card(
                        ui,
                        choice,
                        choice == current,
                        accent,
                        system_dark,
                        cell_w,
                        preview_h,
                    );
                    if card.clicked() {
                        picked = Some(choice);
                    }
                }
            });
        }
    });
    picked
}

fn theme_card(
    ui: &mut egui::Ui,
    choice: ThemeChoice,
    selected: bool,
    accent: Accent,
    system_dark: bool,
    cell_w: f32,
    preview_h: f32,
) -> egui::Response {
    const PAD: f32 = 5.0;
    const LABEL_H: f32 = 24.0;
    let size = Vec2::new(cell_w, PAD + preview_h + LABEL_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    button_feedback(ui, &resp, choice.label());
    if ui.is_rect_visible(rect) {
        let p = pal();
        let hovered = resp.hovered();
        let (fill, stroke) = if selected {
            (p.bg_card_active, Stroke::new(2.0, p.accent))
        } else if hovered {
            (p.bg_card_hover, Stroke::new(1.0, p.border_strong))
        } else {
            (p.bg_input, Stroke::new(1.0, p.border_hairline))
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(9),
            fill,
            stroke,
            StrokeKind::Inside,
        );

        let preview = Rect::from_min_size(
            rect.min + Vec2::splat(PAD),
            Vec2::new(cell_w - 2.0 * PAD, preview_h),
        );
        if matches!(choice, ThemeChoice::System | ThemeChoice::Business) {
            // Dark and light halves: the OS decides which one applies.
            let mid = preview.center().x.round();
            let left = Rect::from_min_max(preview.min, Pos2::new(mid, preview.bottom()));
            let right = Rect::from_min_max(Pos2::new(mid, preview.top()), preview.max);
            let clip = painter.clip_rect();
            paint_theme_preview(
                &painter.with_clip_rect(left.intersect(clip)),
                preview,
                &theme::palette(choice, accent, true),
            );
            paint_theme_preview(
                &painter.with_clip_rect(right.intersect(clip)),
                preview,
                &theme::palette(choice, accent, false),
            );
        } else {
            paint_theme_preview(painter, preview, &theme::palette(choice, accent, system_dark));
        }
        painter.rect_stroke(
            preview,
            CornerRadius::same(5),
            Stroke::new(1.0, theme::alpha(p.text_muted, 60)),
            StrokeKind::Inside,
        );
        if selected {
            paint_check_badge(
                painter,
                Pos2::new(preview.right() - 8.0, preview.top() + 8.0),
            );
        }

        let font = if selected {
            FontId::new(11.5, FontFamily::Name(FONT_SEMIBOLD.into()))
        } else {
            FontId::proportional(11.5)
        };
        let color = if selected || hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        let mut job =
            egui::text::LayoutJob::simple_singleline(choice.label().to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(cell_w - 12.0);
        let galley = painter.layout_job(job);
        let label_center = Pos2::new(
            rect.center().x,
            preview.bottom() + (rect.bottom() - preview.bottom()) * 0.5,
        );
        painter.galley(label_center - galley.size() * 0.5, galley, color);
    }
    resp.on_hover_text(choice.label())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Miniature app window in `p`'s colors: sidebar with nav, header, two cards.
fn paint_theme_preview(painter: &egui::Painter, r: Rect, p: &theme::Palette) {
    painter.rect_filled(r, CornerRadius::same(5), p.bg_canvas);

    let side_w = (r.width() * 0.28).round();
    let side = Rect::from_min_size(r.min, Vec2::new(side_w, r.height()));
    painter.rect_filled(
        side,
        CornerRadius {
            nw: 5,
            sw: 5,
            ne: 0,
            se: 0,
        },
        p.bg_sidebar,
    );
    painter.line_segment(
        [side.right_top(), side.right_bottom()],
        Stroke::new(1.0, p.border_hairline),
    );
    painter.circle_filled(
        Pos2::new(side.left() + 7.0, side.top() + 7.0),
        2.5,
        p.accent,
    );
    for i in 0..3 {
        let w = (side_w - 10.0) * if i == 0 { 1.0 } else { 0.72 };
        let nav = Rect::from_min_size(
            Pos2::new(side.left() + 5.0, side.top() + 15.0 + i as f32 * 7.0),
            Vec2::new(w, 3.0),
        );
        let c = if i == 0 {
            p.accent
        } else {
            theme::alpha(p.text_muted, 150)
        };
        painter.rect_filled(nav, CornerRadius::same(1), c);
    }

    let m = Rect::from_min_max(
        Pos2::new(side.right() + 6.0, r.top() + 6.0),
        Pos2::new(r.right() - 6.0, r.bottom() - 6.0),
    );
    painter.rect_filled(
        Rect::from_min_size(m.min, Vec2::new(m.width() * 0.42, 3.5)),
        CornerRadius::same(1),
        p.text_primary,
    );
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(m.right() - 14.0, m.top() - 0.5),
            Vec2::new(14.0, 5.0),
        ),
        CornerRadius::same(2),
        p.accent,
    );

    let cards_top = m.top() + 10.0;
    let gap = 4.0;
    let cw = (m.width() - gap) * 0.5;
    for i in 0..2 {
        let c = Rect::from_min_max(
            Pos2::new(m.left() + i as f32 * (cw + gap), cards_top),
            Pos2::new(m.left() + i as f32 * (cw + gap) + cw, m.bottom()),
        );
        painter.rect(
            c,
            CornerRadius::same(3),
            p.bg_card,
            Stroke::new(1.0, p.border_hairline),
            StrokeKind::Inside,
        );
        painter.rect_filled(
            Rect::from_min_size(c.min + Vec2::new(4.0, 4.0), Vec2::new(cw * 0.45, 2.5)),
            CornerRadius::same(1),
            p.text_secondary,
        );
        if i == 0 {
            let bar = Rect::from_min_max(
                Pos2::new(c.left() + 4.0, c.bottom() - 7.0),
                Pos2::new(c.left() + 4.0 + (cw - 8.0) * 0.7, c.bottom() - 4.0),
            );
            painter.rect_filled(bar, CornerRadius::same(1), p.accent);
        } else {
            let dot = Pos2::new(c.left() + 6.0, c.bottom() - 5.5);
            painter.circle_filled(dot, 2.0, p.green);
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(dot.x + 5.0, dot.y - 1.0),
                    Vec2::new(cw * 0.4, 2.0),
                ),
                CornerRadius::same(1),
                p.text_muted,
            );
        }
    }
}

fn paint_check_badge(painter: &egui::Painter, c: Pos2) {
    let p = pal();
    painter.circle_filled(c, 6.5, p.accent);
    painter.circle_stroke(c, 6.5, Stroke::new(1.5, p.bg_card));
    let st = Stroke::new(1.5, p.on_accent);
    let a = c + Vec2::new(-2.8, 0.2);
    let b = c + Vec2::new(-0.8, 2.2);
    painter.line_segment([a, b], st);
    painter.line_segment([b, c + Vec2::new(3.0, -2.2)], st);
}

fn zoom_selector(ui: &mut egui::Ui, current: f32) -> Option<f32> {
    let p = pal();
    let mut picked = None;
    let narrow = ui.available_width() < 340.0;
    Frame::new()
        .fill(p.bg_input)
        .stroke(Stroke::new(1.0, p.border_hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            if narrow {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                    for z in ZOOM_STEPS {
                        let active = (current - z).abs() < 0.005;
                        if zoom_segment(ui, z, active).clicked() && !active {
                            picked = Some(z);
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for z in ZOOM_STEPS {
                        let active = (current - z).abs() < 0.005;
                        if zoom_segment(ui, z, active).clicked() && !active {
                            picked = Some(z);
                        }
                    }
                });
            }
        });
    picked
}

fn zoom_segment(ui: &mut egui::Ui, zoom: f32, active: bool) -> egui::Response {
    let font = if active {
        FontId::new(12.0, FontFamily::Name(FONT_SEMIBOLD.into()))
    } else {
        FontId::proportional(12.0)
    };
    let label = format!("{}%", (zoom * 100.0).round() as u32);
    let galley = ui
        .painter()
        .layout_no_wrap(label, font, Color32::PLACEHOLDER);
    let size = Vec2::new((galley.size().x + 20.0).max(48.0), 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    button_feedback(ui, &resp, galley.text());
    if ui.is_rect_visible(rect) {
        let p = pal();
        let hovered = resp.hovered();
        let painter = ui.painter();
        let color = if active {
            painter.rect_filled(rect, CornerRadius::same(6), p.accent);
            p.on_accent
        } else if hovered {
            painter.rect_filled(rect, CornerRadius::same(6), p.bg_raised_hover);
            p.text_primary
        } else {
            p.text_secondary
        };
        painter.galley(rect.center() - galley.size() * 0.5, galley, color);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(TOGGLE_SIZE, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, label)
    });
    if ui.is_rect_visible(rect) {
        let p = pal();
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let border = if resp.hovered() {
            p.text_muted
        } else {
            p.border_strong
        };
        let painter = ui.painter();
        if resp.has_focus() {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(12), Stroke::new(1.5, p.accent), StrokeKind::Outside);
        }
        painter.rect(
            rect,
            CornerRadius::same(10),
            theme::mix(p.bg_raised_hover, p.accent, t),
            Stroke::new(1.0, theme::mix(border, p.accent, t)),
            StrokeKind::Inside,
        );
        let r = rect.height() * 0.5 - 3.0;
        let x = rect.left() + 3.0 + r + t * (rect.width() - 2.0 * (3.0 + r));
        painter.circle_filled(
            Pos2::new(x, rect.center().y),
            r,
            theme::mix(p.text_secondary, p.on_accent, t),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Key/value row; `key_w == 0` stacks the key above the value.
fn kv_row(ui: &mut egui::Ui, key: &str, key_w: f32, value: impl FnOnce(&mut egui::Ui)) {
    let key_text = body_text(key, 12.0).color(pal().text_muted);
    if key_w <= 0.0 {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(key_text);
            ui.horizontal(value);
        });
    } else {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(key_w, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(key_w);
                    ui.add(egui::Label::new(key_text).truncate());
                },
            );
            value(ui);
        });
    }
}

fn kv_divider(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    paint_hairline_divider(ui);
    ui.add_space(2.0);
}

/// Wrapping monospace path plus a copy icon; returns whether copy was clicked.
fn path_value(ui: &mut egui::Ui, path: &str) -> bool {
    let w = (ui.available_width() - 30.0).max(60.0);
    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(w);
        ui.add(egui::Label::new(mono_text(path, 12.0).color(pal().text_primary)).wrap());
    });
    icon_copy_button(ui, tr().common.copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fresh per-test directory under the system temp dir.
    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("p2p-vpn-ui-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn load_text(name: &str, text: &str) -> UiSettings {
        let dir = temp_dir(name);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ui.toml");
        std::fs::write(&path, text).unwrap();
        let s = UiSettings::load(Some(path.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
        s
    }

    #[test]
    fn save_load_round_trip() {
        let dir = temp_dir("round-trip");
        // Nested, not-yet-existing parent: `save` must create it.
        let path = dir.join("nested").join("ui.toml");
        let saved = UiSettings {
            lang: Lang::Zh,
            theme: ThemeChoice::HighContrast,
            accent: Accent::Teal,
            connection_effects: false,
            zoom: 1.25,
            notify_peer_events: false,
            close_to_tray: false,
            check_updates: false,
        };
        saved.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#"theme = "high_contrast""#), "{text}");
        assert_eq!(UiSettings::load(Some(path.as_path())), saved);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn partial_file_keeps_defaults_for_missing_keys() {
        let s = load_text("partial", "theme = \"nord\"\naccent = \"pink\"\n");
        assert_eq!(
            s,
            UiSettings {
                theme: ThemeChoice::Nord,
                accent: Accent::Pink,
                ..UiSettings::default()
            }
        );
    }

    #[test]
    fn invalid_or_missing_file_falls_back_to_defaults() {
        assert_eq!(
            load_text("garbage", "this is = = not toml [["),
            UiSettings::default()
        );
        assert_eq!(
            load_text("bad-enum", "theme = \"neon\"\n"),
            UiSettings::default()
        );
        assert_eq!(
            load_text("bad-type", "zoom = \"big\"\n"),
            UiSettings::default()
        );
        let missing = temp_dir("missing").join("ui.toml");
        assert_eq!(
            UiSettings::load(Some(missing.as_path())),
            UiSettings::default()
        );
        assert_eq!(UiSettings::load(None), UiSettings::default());
    }

    #[test]
    fn loaded_zoom_is_clamped() {
        assert_eq!(load_text("zoom-high", "zoom = 9.0\n").zoom, 1.6);
        assert_eq!(load_text("zoom-low", "zoom = 0.1\n").zoom, 0.85);
        assert_eq!(load_text("zoom-nan", "zoom = nan\n").zoom, 1.0);
    }

    #[test]
    fn clamp_zoom_bounds_and_non_finite() {
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
        assert_eq!(clamp_zoom(f32::INFINITY), 1.0);
        assert_eq!(clamp_zoom(f32::NEG_INFINITY), 1.0);
        assert_eq!(clamp_zoom(0.0), 0.85);
        assert_eq!(clamp_zoom(-3.0), 0.85);
        assert_eq!(clamp_zoom(10.0), 1.6);
        for z in ZOOM_STEPS {
            assert_eq!(clamp_zoom(z), z);
        }
    }
}
