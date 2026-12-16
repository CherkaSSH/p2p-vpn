//! Topology role settings, hub-to-hub federation pipes and pending merge requests.

use p2p_vpn::config::TopologyRole;
use p2p_vpn::federation::PipeState;

use super::settings::{Swatch, choice_chip, settings_toggle_row};
use super::*;

impl VpnApp {
    /// Live role from the daemon, falling back to the on-disk config when offline.
    fn effective_role(&self) -> TopologyRole {
        self.status
            .as_ref()
            .map(|s| s.topology.role)
            .or_else(|| self.local_config.as_ref().map(|c| c.topology.role))
            .unwrap_or_default()
    }

    /// Incoming hub merge requests banner shown on the Dashboard.
    pub(super) fn show_pending_merges_card(&mut self, ui: &mut egui::Ui) {
        let pending = match &self.status {
            Some(s) if !s.federation.pending_merges.is_empty() => {
                s.federation.pending_merges.clone()
            }
            _ => return,
        };
        let f = &tr().federation;
        let p = pal();

        let mut accept_req: Option<(String, String)> = None;
        let mut deny_req: Option<(String, String)> = None;

        Frame::new()
            .fill(theme::mix(
                p.bg_card,
                p.amber,
                if p.dark { 0.10 } else { 0.08 },
            ))
            .stroke(Stroke::new(1.0, theme::alpha(p.amber, 140)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        egui::RichText::new(f.pending_merges_kicker)
                            .font(FontId::new(10.5, FontFamily::Name(FONT_SEMIBOLD.into())))
                            .color(p.amber),
                    );
                    count_badge(ui, pending.len());
                });
                ui.add_space(2.0);
                ui.label(body_text(f.pending_merges_subtitle, 12.0).color(p.text_secondary));
                ui.add_space(10.0);

                for (idx, req) in pending.iter().enumerate() {
                    if idx > 0 {
                        paint_hairline_divider(ui);
                        ui.add_space(6.0);
                    }
                    let label = if req.network_name.is_empty() {
                        short_id(&req.endpoint_id)
                    } else {
                        req.network_name.clone()
                    };
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(w, 36.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if danger_ghost_button(ui, f.deny_btn).clicked() {
                                deny_req = Some((req.endpoint_id.clone(), label.clone()));
                            }
                            if primary_button(ui, f.accept_btn).clicked() {
                                accept_req = Some((req.endpoint_id.clone(), label.clone()));
                            }
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(
                                    egui::Label::new(
                                        semibold(format!("{label} · {}", req.remote_subnet), 13.0)
                                            .color(p.text_strong),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        mono_text(
                                            format!(
                                                "{} · {}",
                                                req.hostname,
                                                short_id(&req.endpoint_id)
                                            ),
                                            11.0,
                                        )
                                        .color(p.text_muted),
                                    )
                                    .truncate(),
                                );
                            });
                        },
                    );
                }
            });

        if let Some((endpoint_id, lbl)) = accept_req {
            self.send_security_ipc(
                IpcRequest::AcceptMerge { endpoint_id },
                fill(f.toast_merge_accepted, &[&lbl]),
            );
        }
        if let Some((endpoint_id, lbl)) = deny_req {
            self.send_security_ipc(
                IpcRequest::DenyMerge { endpoint_id },
                fill(f.toast_merge_denied, &[&lbl]),
            );
        }
        ui.add_space(14.0);
    }

    fn save_topology(&mut self, edit: impl FnOnce(&mut p2p_vpn::config::TopologyConfig)) {
        let Some(cfg) = &mut self.local_config else {
            return;
        };
        edit(&mut cfg.topology);
        match cfg.save(&self.config_path) {
            Ok(()) => self.notify_ok(tr().federation.toast_topology_saved),
            Err(e) => self.notify_err(e.to_string()),
        }
    }

    /// Topology role + hub-to-hub pipes card rendered inside the Settings tab.
    pub(super) fn topology_and_federation_section(&mut self, ui: &mut egui::Ui) {
        let f = &tr().federation;
        let p = pal();

        card_kicker(ui, f.kicker);
        ui.add_space(8.0);

        let Some(topo) = self.local_config.as_ref().map(|c| c.topology.clone()) else {
            return;
        };

        // 1. Role selector
        ui.label(semibold(f.role_label, 12.5).color(p.text_secondary));
        ui.label(body_text(f.role_desc, 11.5).color(p.text_muted));
        ui.add_space(4.0);
        let mut next_role = topo.role;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            for (role, label) in [
                (TopologyRole::Mesh, f.role_mesh),
                (TopologyRole::Hub, f.role_hub),
                (TopologyRole::Spoke, f.role_spoke),
            ] {
                if choice_chip(ui, label, topo.role == role, Swatch::None).clicked() {
                    next_role = role;
                }
            }
        });
        if next_role != topo.role {
            self.save_topology(|t| t.role = next_role);
        }

        // 2. Lazy connect
        ui.add_space(8.0);
        let mut lazy = topo.lazy_connect;
        settings_toggle_row(ui, f.lazy_label, f.lazy_desc, &mut lazy);
        if lazy != topo.lazy_connect {
            self.save_topology(|t| t.lazy_connect = lazy);
        }

        // 3. Spoke forwarding (hub only)
        if next_role == TopologyRole::Hub {
            let mut fwd = topo.forward_between_spokes;
            settings_toggle_row(ui, f.forward_spokes_label, f.forward_spokes_desc, &mut fwd);
            if fwd != topo.forward_between_spokes {
                self.save_topology(|t| t.forward_between_spokes = fwd);
            }
        }
        ui.add_space(4.0);
        ui.label(body_text(f.restart_note, 11.5).color(p.text_muted));

        let remote_subnets = self
            .status
            .as_ref()
            .map(|s| s.topology.remote_subnets.clone())
            .unwrap_or_default();
        if !remote_subnets.is_empty() {
            ui.add_space(6.0);
            let joined = remote_subnets
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            ui.horizontal_wrapped(|ui| {
                ui.label(semibold(f.remote_subnets_label, 12.0).color(p.text_secondary));
                ui.label(mono_text(joined, 12.0).color(p.text_primary));
            });
        }

        ui.add_space(12.0);
        paint_hairline_divider(ui);
        ui.add_space(12.0);

        // 4. Hub-to-hub pipes
        card_kicker(ui, f.pipes_kicker);
        ui.add_space(6.0);
        if self.effective_role() != TopologyRole::Hub {
            ui.label(body_text(f.hub_only_hint, 12.0).color(p.text_muted));
            return;
        }

        let mut merge_clicked = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            if secondary_button(ui, f.copy_hub_token).clicked() {
                let _ = self.tx_cmd.send(WorkerCmd::FetchHubToken);
            }
            let field_w = (ui.available_width() - 90.0).clamp(140.0, 360.0);
            ui.add(
                TextEdit::singleline(&mut self.merge_token_input)
                    .hint_text(f.merge_placeholder)
                    .desired_width(field_w)
                    .font(FontId::monospace(12.0))
                    .margin(Margin::symmetric(10, 6)),
            );
            if primary_button(ui, f.merge_btn).clicked() {
                merge_clicked = true;
            }
        });
        let token = self.merge_token_input.trim().to_string();
        if merge_clicked && !token.is_empty() {
            self.merge_token_input.clear();
            self.send_security_ipc(IpcRequest::MergeHub { token }, f.toast_merge_sent.into());
        }

        ui.add_space(8.0);
        let pipes = self
            .status
            .as_ref()
            .map(|s| s.federation.pipes.clone())
            .unwrap_or_default();
        if pipes.is_empty() {
            ui.label(body_text(f.no_pipes, 12.0).color(p.text_muted));
            return;
        }

        let mut unmerge: Option<(String, String, bool)> = None;
        for (idx, pipe) in pipes.iter().enumerate() {
            if idx > 0 {
                paint_hairline_divider(ui);
                ui.add_space(4.0);
            }
            let label = if pipe.network_name.is_empty() {
                short_id(&pipe.endpoint_id)
            } else {
                pipe.network_name.clone()
            };
            let mut flows = fill(f.active_flows, &[&pipe.active_flows]);
            if pipe.drain_dropped > 0 {
                flows.push_str(" · ");
                flows.push_str(&fill(f.drain_dropped, &[&pipe.drain_dropped]));
            }
            let w = ui.available_width();
            ui.allocate_ui_with_layout(
                Vec2::new(w, 36.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if danger_ghost_button(ui, f.force_cut_btn).clicked() {
                        unmerge = Some((pipe.endpoint_id.clone(), label.clone(), true));
                    }
                    if pipe.state == PipeState::Merged
                        && secondary_button(ui, f.unmerge_btn).clicked()
                    {
                        unmerge = Some((pipe.endpoint_id.clone(), label.clone(), false));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (color, state) = match pipe.state {
                            PipeState::Merged => (p.green, f.state_merged),
                            PipeState::Draining => (p.amber, f.state_draining),
                        };
                        status_pill(ui, color, state);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(
                                    semibold(format!("{label} · {}", pipe.remote_subnet), 13.0)
                                        .color(p.text_strong),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(body_text(flows, 11.0).color(p.text_muted))
                                    .truncate(),
                            );
                        });
                    });
                },
            );
        }

        if let Some((endpoint_id, lbl, force)) = unmerge {
            let toast = if force {
                fill(f.toast_unmerge_forced, &[&lbl])
            } else {
                fill(f.toast_unmerge_draining, &[&lbl])
            };
            self.send_security_ipc(IpcRequest::UnmergeHub { endpoint_id, force }, toast);
        }
    }
}
