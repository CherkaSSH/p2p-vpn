//! Network setup tab (create / join).

use super::*;

impl VpnApp {
    pub(super) fn show_setup_tab(&mut self, ui: &mut egui::Ui) {
        let f = &tr().forms;
        let show_mode_toggle = |ui: &mut egui::Ui, mode: &mut SetupMode| {
            Frame::new()
                .fill(pal().bg_card)
                .stroke(Stroke::new(1.0, pal().border_hairline))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        let mut modes = [(f.tab_create, SetupMode::Init), (f.tab_join, SetupMode::Join)];
                        if ui.layout().prefer_right_to_left() {
                            modes.reverse();
                        }
                        for (label, choice) in modes {
                            if segmented_tab(ui, label, *mode == choice) {
                                *mode = choice;
                            }
                        }
                    });
                });
        };
        if ui.available_width() >= 520.0 {
            ui.horizontal(|ui| {
                ui.label(semibold(f.setup_title, 22.0).color(pal().text_primary));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    show_mode_toggle(ui, &mut self.setup_mode);
                });
            });
        } else {
            ui.label(semibold(f.setup_title, 22.0).color(pal().text_primary));
            ui.add_space(6.0);
            show_mode_toggle(ui, &mut self.setup_mode);
        }
        ui.add(
            egui::Label::new(body_text(f.setup_subtitle, 12.5).color(pal().text_muted)).wrap(),
        );
        ui.add_space(16.0);
        let config_exists = self.config_path.exists();

        match self.setup_mode {
            SetupMode::Init => {
                show_surface_card(ui, Margin::same(16), |ui| {
                    ui.set_width(ui.available_width());
                    card_kicker(ui, f.kicker_create);
                    ui.add_space(12.0);

                    two_col_row(
                        ui,
                        |ui| {
                            labeled_input(
                                ui,
                                f.network_name_label,
                                &mut self.init_form.name,
                                f.network_name_hint,
                                false,
                            );
                        },
                        |ui| {
                            labeled_input(
                                ui,
                                f.subnet_label,
                                &mut self.init_form.subnet,
                                DEFAULT_SUBNET,
                                true,
                            );
                        },
                    );
                    ui.add_space(8.0);

                    two_col_row(
                        ui,
                        |ui| {
                            labeled_input(
                                ui,
                                f.device_hostname,
                                &mut self.init_form.hostname,
                                f.hostname_auto_hint,
                                false,
                            );
                        },
                        |ui| {
                            labeled_input(
                                ui,
                                f.vip_optional,
                                &mut self.init_form.ip,
                                f.ip_auto_hint,
                                true,
                            );
                        },
                    );
                    ui.add_space(8.0);

                    two_col_row(
                        ui,
                        |ui| {
                            labeled_input(
                                ui,
                                f.tun_label,
                                &mut self.init_form.tun,
                                DEFAULT_TUN_NAME,
                                true,
                            );
                        },
                        |ui| {
                            labeled_input(ui, f.mtu_label, &mut self.init_form.mtu, "1280", true);
                        },
                    );
                    ui.add_space(8.0);

                    labeled_input(
                        ui,
                        f.custom_relays_label,
                        &mut self.init_form.relays,
                        f.custom_relays_hint,
                        false,
                    );

                    ui.add_space(10.0);
                    ui.checkbox(&mut self.init_form.mdns, f.enable_mdns);

                    if config_exists {
                        ui.add_space(6.0);
                        ui.checkbox(
                            &mut self.init_form.force,
                            body_text(
                                fill(f.overwrite_config, &[&self.config_path.display()]),
                                12.5,
                            )
                            .color(pal().amber),
                        );
                    }

                    ui.add_space(14.0);
                    if primary_button(ui, f.create_network).clicked() {
                        match apply_init(&self.config_path, &self.init_form) {
                            Ok((cfg, inv)) => {
                                let msg =
                                    fill(f.created_network, &[&cfg.network.name, &cfg.interface.ip]);
                                self.local_config = Some(cfg);
                                self.local_config_err = None;
                                self.meshes.refresh();
                                self.invalidate_invite();
                                self.init_form.force = false;
                                let can_restart_service = self.service_status.active
                                    && (self.meshes.active.is_none() || cfg!(target_os = "linux"));
                                if can_restart_service {
                                    self.notify_ok(msg);
                                    self.trigger_service_action(ServiceAction::Restart);
                                } else if self.status.is_some() || self.service_status.active {
                                    self.notify_err(format!(
                                        "{msg} — daemon is still running on the old identity; restart it to apply"
                                    ));
                                } else {
                                    self.invite = Some(inv);
                                    self.notify_ok(msg);
                                }
                                self.tab = if self.meshes.active.is_some() {
                                    Tab::Dashboard
                                } else {
                                    Tab::Invite
                                };
                            }
                            Err(e) => self.notify_err(e.to_string()),
                        }
                    }
                });
            }
            SetupMode::Join => {
                show_surface_card(ui, Margin::same(16), |ui| {
                    ui.set_width(ui.available_width());
                    card_kicker(ui, f.kicker_join);
                    ui.add_space(12.0);

                    ui.label(body_text(f.invite_token_label, 12.0).color(pal().text_secondary));
                    ui.add_space(2.0);
                    ui.add(
                        TextEdit::multiline(&mut self.join_form.token)
                            .font(FontId::monospace(12.0))
                            .hint_text(f.paste_token_hint)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .margin(Margin::symmetric(10, 8)),
                    );

                    if !self.join_form.token.trim().is_empty() {
                        ui.add_space(6.0);
                        match InvitePayload::decode(&self.join_form.token) {
                            Ok(inv) => {
                                let subnet = inv
                                    .subnet()
                                    .map_or_else(|_| f.invalid.to_owned(), |s| s.to_string());
                                let peers =
                                    f.bootstrap_count.fmt(inv.bootstrap_peers.len() as u64);
                                Frame::new()
                                    .fill(theme::alpha(pal().green, 18))
                                    .stroke(Stroke::new(1.0, theme::alpha(pal().green, 75)))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                body_text(
                                                    fill(
                                                        f.valid_invite,
                                                        &[&inv.network_name, &subnet, &peers],
                                                    ),
                                                    12.0,
                                                )
                                                .color(pal().green),
                                            )
                                            .wrap(),
                                        );
                                    });
                            }
                            Err(e) => {
                                ui.add(
                                    egui::Label::new(
                                        body_text(fill(f.invalid_invite, &[&e]), 12.0)
                                            .color(pal().red),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    }

                    ui.add_space(10.0);
                    two_col_row(
                        ui,
                        |ui| {
                            labeled_input(
                                ui,
                                f.device_hostname,
                                &mut self.join_form.hostname,
                                f.hostname_auto_hint,
                                false,
                            );
                        },
                        |ui| {
                            labeled_input(
                                ui,
                                f.vip_optional,
                                &mut self.join_form.ip,
                                f.ip_auto_hint,
                                true,
                            );
                        },
                    );
                    ui.add_space(8.0);

                    two_col_row(
                        ui,
                        |ui| {
                            labeled_input(
                                ui,
                                f.tun_label,
                                &mut self.join_form.tun,
                                DEFAULT_TUN_NAME,
                                true,
                            );
                        },
                        |ui| {
                            labeled_input(ui, f.mtu_label, &mut self.join_form.mtu, "1280", true);
                        },
                    );

                    if config_exists {
                        ui.add_space(8.0);
                        ui.checkbox(
                            &mut self.join_form.force,
                            body_text(
                                fill(f.overwrite_config, &[&self.config_path.display()]),
                                12.5,
                            )
                            .color(pal().amber),
                        );
                    }

                    ui.add_space(14.0);
                    if primary_button(ui, f.join_network).clicked() {
                        match apply_join(&self.config_path, &self.join_form) {
                            Ok(cfg) => {
                                let msg =
                                    fill(f.joined_network, &[&cfg.network.name, &cfg.interface.ip]);
                                self.local_config = Some(cfg);
                                self.local_config_err = None;
                                self.meshes.refresh();
                                self.invalidate_invite();
                                self.join_form.token.clear();
                                self.join_form.force = false;
                                let can_restart_service = self.service_status.active
                                    && (self.meshes.active.is_none() || cfg!(target_os = "linux"));
                                if can_restart_service {
                                    self.notify_ok(msg);
                                    self.trigger_service_action(ServiceAction::Restart);
                                } else if self.status.is_some() || self.service_status.active {
                                    self.notify_err(format!(
                                        "{msg} — daemon is still running on the old identity; restart it to apply"
                                    ));
                                } else {
                                    self.notify_ok(msg);
                                }
                                self.tab = Tab::Dashboard;
                            }
                            Err(e) => self.notify_err(e.to_string()),
                        }
                    }
                });
            }
        }
    }
}

/// Places two form fields side-by-side when wide, stacking cleanly on narrow/zoomed viewports.
pub(super) fn two_col_row(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() >= 360.0 {
        let half = (ui.available_width() - 12.0) / 2.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui(Vec2::new(half, 52.0), left);
            ui.allocate_ui(Vec2::new(half, 52.0), right);
        });
    } else {
        left(ui);
        ui.add_space(8.0);
        right(ui);
    }
}
