//! Invite tab.

use super::*;

impl VpnApp {
    pub(super) fn show_invite_tab(&mut self, ui: &mut egui::Ui) {
        let f = &tr().forms;
        let has_network = self.local_config.is_some() || self.status.is_some();
        let mut actions = |ui: &mut egui::Ui| {
            if let Some(inv) = &self.invite
                && primary_button(ui, f.copy_token).clicked()
            {
                self.copy_with_toast(ui.ctx(), inv.token.clone(), tr().common.what_invite_token);
            }
            let lbl = if self.invite_loading {
                f.generating
            } else {
                f.refresh
            };
            if ui
                .add_enabled(!self.invite_loading, secondary_button_widget(lbl))
                .clicked()
            {
                self.request_invite();
            }
        };
        let title = semibold(f.invite_title, 22.0).color(pal().text_primary);
        if has_network && ui.available_width() >= 500.0 {
            ui.horizontal(|ui| {
                ui.label(title);
                ui.with_layout(Layout::right_to_left(Align::Center), actions);
            });
        } else {
            ui.label(title);
            if has_network {
                ui.horizontal_wrapped(&mut actions);
            }
        }
        ui.add(egui::Label::new(body_text(f.invite_subtitle, 12.5).color(pal().text_muted)).wrap());
        ui.add_space(16.0);

        if !has_network {
            show_surface_card(ui, Margin::same(16), |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(body_text(f.peers_need_config, 13.0).color(pal().text_secondary))
                        .wrap(),
                );
                ui.add_space(10.0);
                if primary_button(ui, f.go_to_setup).clicked() {
                    self.tab = Tab::Setup;
                }
            });
            return;
        }

        self.show_config_mismatch_banner(ui);

        let mut copy_cmd: Option<String> = None;
        show_surface_card(ui, Margin::same(16), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                card_kicker(ui, f.kicker_invite_token);
                ui.add_space(6.0);
                if let Some(inv) = &self.invite {
                    if inv.live {
                        status_pill(ui, pal().green, f.live_from_daemon);
                    } else {
                        status_pill(ui, pal().amber, f.offline_from_disk);
                    }
                }
            });
            ui.add_space(10.0);

            if let Some(err) = &self.invite_error {
                ui.add(egui::Label::new(body_text(err, 13.0).color(pal().red)).wrap());
            } else if let Some(inv) = &self.invite {
                let mut ro = inv.token.clone();
                Frame::new()
                    .fill(pal().bg_input)
                    .stroke(Stroke::new(1.0, pal().border_hairline))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                            ui.add(
                                TextEdit::multiline(&mut ro)
                                    .frame(Frame::NONE)
                                    .font(FontId::monospace(12.0))
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(4),
                            );
                        });
                    });

                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(body_text(f.token_warning, 11.5).color(pal().text_muted))
                        .wrap(),
                );
                if !inv.live {
                    ui.add(
                        egui::Label::new(body_text(f.offline_note, 11.5).color(pal().amber)).wrap(),
                    );
                }

                ui.add_space(14.0);
                let cmd = format!("p2p-vpn join {}", inv.token);
                ui.horizontal(|ui| {
                    card_kicker(ui, f.kicker_cli_join);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if secondary_button(ui, f.copy_command).clicked() {
                            copy_cmd = Some(cmd.clone());
                        }
                    });
                });
                ui.add(egui::Label::new(body_text(f.cli_hint, 11.5).color(pal().text_muted)).wrap());
                ui.add_space(6.0);
                Frame::new()
                    .fill(pal().bg_input)
                    .stroke(Stroke::new(1.0, pal().border_hairline))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                mono_text(format!("$ {cmd}"), 12.0).color(pal().text_primary),
                            )
                            .truncate(),
                        );
                    });
            } else if self.invite_loading {
                ui.label(body_text(f.generating_token, 13.0).color(pal().text_muted));
            } else {
                ui.label(body_text(f.click_refresh, 13.0).color(pal().text_muted));
            }
        });
        if let Some(cmd) = copy_cmd {
            self.copy_with_toast(ui.ctx(), cmd, f.what_join_command);
        }

        if let Some(inv) = &self.invite {
            ui.add_space(14.0);
            let subnet_str = inv
                .payload
                .subnet()
                .map_or_else(|_| f.invalid.to_owned(), |s| s.to_string());

            show_surface_card(ui, Margin::same(16), |ui| {
                ui.set_width(ui.available_width());
                card_kicker(ui, f.kicker_payload);
                ui.add_space(10.0);
                let bootstrap_val = inv.payload.bootstrap_peers.len().to_string();
                let relays_val = inv.payload.custom_relays.len().to_string();
                let pills = [
                    (f.metric_network, inv.payload.network_name.as_str()),
                    (f.metric_subnet, subnet_str.as_str()),
                    (f.metric_bootstrap, bootstrap_val.as_str()),
                    (f.metric_relays, relays_val.as_str()),
                ];
                let gap = Vec2::new(10.0, 8.0);
                let (cols, col_w) =
                    metric_grid_layout(ui.available_width(), pills.len(), 145.0, gap.x);
                for (row_idx, row) in pills.chunks(cols).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(gap.y);
                    }
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = gap;
                        for (label, value) in row {
                            ui.allocate_ui(Vec2::new(col_w, 0.0), |ui| {
                                metric_pill(ui, label, value);
                            });
                        }
                    });
                }

                if !inv.payload.bootstrap_peers.is_empty() {
                    ui.add_space(14.0);
                    card_kicker(ui, f.kicker_bootstrap);
                    ui.add_space(6.0);
                    for bp in &inv.payload.bootstrap_peers {
                        Frame::new()
                            .fill(pal().bg_input)
                            .stroke(Stroke::new(1.0, pal().border_hairline))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        semibold(
                                            if bp.hostname.is_empty() {
                                                f.unnamed
                                            } else {
                                                &bp.hostname
                                            },
                                            13.0,
                                        )
                                        .color(pal().text_primary),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        mono_text(Ipv4Addr::from(bp.virtual_ip).to_string(), 12.5)
                                            .color(pal().sky),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            mono_text(
                                                fill(
                                                    f.bootstrap_paths,
                                                    &[
                                                        &bp.relay_urls.len(),
                                                        &bp.direct_addrs.len(),
                                                    ],
                                                ),
                                                11.5,
                                            )
                                            .color(pal().text_muted),
                                        );
                                    });
                                });
                            });
                    }
                }
            });
        }
    }
}
