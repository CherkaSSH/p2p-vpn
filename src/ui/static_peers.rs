//! Static peers tab.

use super::*;

impl VpnApp {
    pub(super) fn show_peers_tab(&mut self, ui: &mut egui::Ui) {
        let f = &tr().forms;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(semibold(f.peers_title, 22.0).color(pal().text_primary));
            ui.label(body_text(f.peers_subtitle, 12.5).color(pal().text_muted));
        });
        ui.add_space(16.0);
        self.show_pending_requests_card(ui);

        if self.local_config.is_none() {
            show_surface_card(ui, Margin::same(16), |ui| {
                ui.set_width(ui.available_width());
                ui.label(body_text(f.peers_need_config, 13.0).color(pal().text_secondary));
                ui.add_space(10.0);
                if primary_button(ui, f.go_to_setup).clicked() {
                    self.tab = Tab::Setup;
                }
            });
            return;
        }

        // Add / Update form card
        show_surface_card(ui, Margin::same(16), |ui| {
            ui.set_width(ui.available_width());
            card_kicker(ui, f.kicker_add_peer);
            ui.add_space(10.0);

            labeled_input(
                ui,
                f.endpoint_id_label,
                &mut self.peer_form.endpoint_id,
                f.endpoint_id_hint,
                true,
            );
            ui.add_space(8.0);

            setup::two_col_row(
                ui,
                |ui| labeled_input(ui, f.hostname_optional, &mut self.peer_form.name, f.hostname_hint, false),
                |ui| labeled_input(ui, f.vip_optional, &mut self.peer_form.ip, f.vip_hint, true),
            );
            ui.add_space(8.0);
            setup::two_col_row(
                ui,
                |ui| labeled_input(ui, f.relays_optional, &mut self.peer_form.relays, f.relays_hint, false),
                |ui| labeled_input(ui, f.direct_optional, &mut self.peer_form.direct_addrs, f.direct_hint, true),
            );

            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                if primary_button(ui, f.save_peer).clicked() {
                    match apply_upsert_peer(&self.config_path, &self.peer_form) {
                        Ok(cfg) => {
                            let id_short = short_id(self.peer_form.endpoint_id.trim());
                            self.local_config = Some(cfg);
                            self.peer_form = PeerForm::default();
                            self.notify_ok(fill(f.saved_peer, &[&id_short]));
                        }
                        Err(e) => self.notify_err(e.to_string()),
                    }
                }
                if secondary_button(ui, f.clear).clicked() {
                    self.peer_form = PeerForm::default();
                }
            });
        });

        ui.add_space(14.0);

        // Configured static peers card
        let peers = self
            .local_config
            .as_ref()
            .map(|c| c.peers.clone())
            .unwrap_or_default();

        let mut edit_target: Option<StaticPeerConfig> = None;
        let mut remove_target: Option<String> = None;
        let mut copy_peer_id: Option<String> = None;
        show_surface_card(ui, Margin::symmetric(0, 14), |ui| {
            ui.set_width(ui.available_width());
            Frame::new()
                .inner_margin(Margin::symmetric(16, 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        card_kicker(ui, f.kicker_configured);
                        count_badge(ui, peers.len());
                    });
                });
            ui.add_space(10.0);

            if peers.is_empty() {
                Frame::new()
                    .inner_margin(Margin::symmetric(16, 16))
                    .show(ui, |ui| {
                        ui.label(body_text(f.no_static_peers, 13.0).color(pal().text_muted));
                    });
                return;
            }
            for p in &peers {
                paint_hairline_divider(ui);
                Frame::new()
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        semibold(p.hostname.as_deref().unwrap_or(f.unnamed), 13.0)
                                            .color(pal().text_primary),
                                    );
                                    if let Some(ip) = p.ip {
                                        info_chip(ui, &ip.to_string(), pal().sky);
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        mono_text(short_id(&p.endpoint_id), 11.0)
                                            .color(pal().text_muted),
                                    )
                                    .on_hover_text(&p.endpoint_id);
                                    if icon_copy_button(ui, f.copy_endpoint_id) {
                                        copy_peer_id = Some(p.endpoint_id.clone());
                                    }
                                    ui.label(
                                        mono_text(
                                            fill(
                                                f.peer_paths,
                                                &[&p.direct_addrs.len(), &p.relay_urls.len()],
                                            ),
                                            11.0,
                                        )
                                        .color(pal().text_muted),
                                    );
                                });
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if danger_ghost_button(ui, f.remove).clicked() {
                                    remove_target = Some(p.endpoint_id.clone());
                                }
                                if secondary_button(ui, f.edit).clicked() {
                                    edit_target = Some(p.clone());
                                }
                            });
                        });
                    });
            }
        });

        if let Some(id) = copy_peer_id {
            self.copy_with_toast(ui.ctx(), id, tr().common.what_endpoint_id);
        }
        if let Some(p) = edit_target {
            self.peer_form = PeerForm {
                endpoint_id: p.endpoint_id,
                name: p.hostname.unwrap_or_default(),
                ip: p.ip.map_or(String::new(), |ip| ip.to_string()),
                relays: p.relay_urls.join(", "),
                direct_addrs: p
                    .direct_addrs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            };
        }
        if let Some(id) = remove_target {
            match remove_static_peer(&self.config_path, &id) {
                Ok(cfg) => {
                    self.local_config = Some(cfg);
                    self.notify_ok(fill(f.removed_peer, &[&short_id(&id)]));
                }
                Err(e) => self.notify_err(e.to_string()),
            }
        }
    }
}
