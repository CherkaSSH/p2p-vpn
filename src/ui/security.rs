//! Connection approval requests and inbound L3/L4 port firewall UI.

use p2p_vpn::firewall::{FirewallAction, FirewallConfig, FirewallProto, FirewallRule};

use super::settings::{Swatch, choice_chip, settings_toggle_row};
use super::*;
#[derive(Clone, Debug)]
pub(super) struct FirewallRuleForm {
    pub action: FirewallAction,
    pub proto: FirewallProto,
    pub ports: String,
    pub peer: String,
    pub comment: String,
}

impl Default for FirewallRuleForm {
    fn default() -> Self {
        Self {
            action: FirewallAction::Allow,
            proto: FirewallProto::Tcp,
            ports: String::new(),
            peer: String::new(),
            comment: String::new(),
        }
    }
}

impl VpnApp {
    pub(super) fn send_security_ipc(&self, req: IpcRequest, toast: String) {
        let _ = self.tx_cmd.send(WorkerCmd::SendSecurityIpc { req, toast });
    }

    pub(super) fn approve_peer_ui(&mut self, endpoint_id: String, label: &str) {
        let toast = fill(tr().security.toast_approved, &[&label]);
        if self.status.is_some() {
            self.send_security_ipc(IpcRequest::ApprovePeer { endpoint_id }, toast);
        } else {
            let store = p2p_vpn::config::AccessStore::for_config(&self.config_path);
            let mut st = store.load();
            st.denied.retain(|x| x != &endpoint_id);
            if !st.approved.contains(&endpoint_id) {
                st.approved.push(endpoint_id);
            }
            match store.save(&st) {
                Ok(()) => self.notify_ok(toast),
                Err(e) => self.notify_err(e.to_string()),
            }
        }
    }

    pub(super) fn deny_peer_ui(&mut self, endpoint_id: String, label: &str) {
        let toast = fill(tr().security.toast_denied, &[&label]);
        if self.status.is_some() {
            self.send_security_ipc(IpcRequest::DenyPeer { endpoint_id }, toast);
        } else {
            let store = p2p_vpn::config::AccessStore::for_config(&self.config_path);
            let mut st = store.load();
            st.approved.retain(|x| x != &endpoint_id);
            if !st.denied.contains(&endpoint_id) {
                st.denied.push(endpoint_id);
            }
            match store.save(&st) {
                Ok(()) => self.notify_ok(toast),
                Err(e) => self.notify_err(e.to_string()),
            }
        }
    }

    pub(super) fn revoke_peer_ui(&mut self, endpoint_id: String, label: &str) {
        let toast = fill(tr().security.toast_unblocked, &[&label]);
        if self.status.is_some() {
            self.send_security_ipc(IpcRequest::RevokePeer { endpoint_id }, toast);
        } else {
            let store = p2p_vpn::config::AccessStore::for_config(&self.config_path);
            let mut st = store.load();
            st.approved.retain(|x| x != &endpoint_id);
            st.denied.retain(|x| x != &endpoint_id);
            match store.save(&st) {
                Ok(()) => self.notify_ok(toast),
                Err(e) => self.notify_err(e.to_string()),
            }
        }
    }

    fn apply_require_approval(&mut self, require: bool) {
        let toast = if require {
            tr().security.toast_approval_on.to_string()
        } else {
            tr().security.toast_approval_off.to_string()
        };
        if let Some(cfg) = &mut self.local_config {
            cfg.security.require_approval = require;
            if let Err(e) = cfg.save(&self.config_path) {
                self.notify_err(e.to_string());
                return;
            }
        }
        if self.status.is_some() {
            self.send_security_ipc(
                IpcRequest::SetRequireApproval {
                    require_approval: require,
                },
                toast,
            );
        } else {
            self.notify_ok(toast);
        }
    }

    fn apply_firewall_config(&mut self, next: FirewallConfig) {
        let normalized = FirewallConfig {
            rules: next.rules.into_iter().map(|r| r.normalized()).collect(),
            ..next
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
            self.send_security_ipc(
                IpcRequest::SetFirewall {
                    firewall: normalized,
                },
                toast,
            );
        } else {
            self.notify_ok(toast);
        }
    }

    /// Pending connection request banner shown prominently on Dashboard & Peers.
    pub(super) fn show_pending_requests_card(&mut self, ui: &mut egui::Ui) {
        let pending = match &self.status {
            Some(s) if !s.security.pending_peers.is_empty() => s.security.pending_peers.clone(),
            _ => return,
        };
        let sec = &tr().security;
        let p = pal();

        let mut accept_req: Option<(String, String)> = None;
        let mut deny_req: Option<(String, String)> = None;

        Frame::new()
            .fill(theme::mix(p.bg_card, p.amber, if p.dark { 0.10 } else { 0.08 }))
            .stroke(Stroke::new(1.0, theme::alpha(p.amber, 140)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        egui::RichText::new(sec.pending_kicker)
                            .font(FontId::new(10.5, FontFamily::Name(FONT_SEMIBOLD.into())))
                            .color(p.amber),
                    );
                    count_badge(ui, pending.len());
                });
                ui.add_space(2.0);
                ui.label(body_text(sec.pending_subtitle, 12.0).color(p.text_secondary));
                ui.add_space(10.0);

                for (idx, req) in pending.iter().enumerate() {
                    if idx > 0 {
                        paint_hairline_divider(ui);
                        ui.add_space(6.0);
                    }
                    let label = if req.hostname.is_empty() {
                        short_id(&req.endpoint_id)
                    } else {
                        req.hostname.clone()
                    };
                    let remote_meta = req
                        .remote_addr
                        .as_deref()
                        .map(|a| format!(" · {a}"))
                        .unwrap_or_default();
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(w, 36.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if danger_ghost_button(ui, sec.deny).clicked() {
                                deny_req = Some((req.endpoint_id.clone(), label.clone()));
                            }
                            if primary_button(ui, sec.accept).clicked() {
                                accept_req = Some((req.endpoint_id.clone(), label.clone()));
                            }
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(
                                    egui::Label::new(
                                        semibold(format!("{} · {}", label, req.ip), 13.0)
                                            .color(p.text_strong),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        mono_text(
                                            format!("{}{}", short_id(&req.endpoint_id), remote_meta),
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

        if let Some((id, lbl)) = accept_req {
            self.approve_peer_ui(id, &lbl);
        }
        if let Some((id, lbl)) = deny_req {
            self.deny_peer_ui(id, &lbl);
        }
        ui.add_space(14.0);
    }

    /// Security & Firewall card rendered inside the Settings tab.
    pub(super) fn security_section(&mut self, ui: &mut egui::Ui) {
        let sec = &tr().security;
        let p = pal();

        let total_fw_drops: u64 = self
            .status
            .as_ref()
            .map(|s| s.peers.iter().map(|peer| peer.counters.firewall_drops).sum())
            .unwrap_or(0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            card_kicker(ui, sec.kicker);
            if total_fw_drops > 0 {
                status_pill(
                    ui,
                    p.amber,
                    &fill(sec.blocked_packets, &[&total_fw_drops]),
                );
            }
        });
        ui.add_space(8.0);

        if self.local_config.is_none() && self.status.is_none() {
            ui.label(body_text(sec.need_config, 12.5).color(p.text_muted));
            if secondary_button(ui, tr().forms.go_to_setup).clicked() {
                self.tab = Tab::Setup;
            }
            return;
        }

        // Effective live state (falling back to on-disk config when offline).
        let require_approval = self
            .status
            .as_ref()
            .map(|s| s.security.require_approval)
            .or_else(|| self.local_config.as_ref().map(|c| c.security.require_approval))
            .unwrap_or(false);
        let fw = self
            .status
            .as_ref()
            .map(|s| s.security.firewall.clone())
            .or_else(|| self.local_config.as_ref().map(|c| c.security.firewall.clone()))
            .unwrap_or_default();
        let denied_peers: Vec<String> = self
            .status
            .as_ref()
            .map(|s| s.security.denied_peers.clone())
            .unwrap_or_else(|| {
                p2p_vpn::config::AccessStore::for_config(&self.config_path)
                    .load()
                    .denied
            });

        // 1. Connection approval toggle
        let mut next_approval = require_approval;
        settings_toggle_row(ui, sec.approval_label, sec.approval_desc, &mut next_approval);
        if next_approval != require_approval {
            self.apply_require_approval(next_approval);
        }

        // Blocked peers list (if any)
        if !denied_peers.is_empty() {
            ui.add_space(6.0);
            ui.label(semibold(sec.blocked_peers_label, 12.0).color(p.text_secondary));
            ui.add_space(4.0);
            let mut unblock_id: Option<String> = None;
            for id in &denied_peers {
                ui.horizontal(|ui| {
                    ui.label(mono_text(short_id(id), 12.0).color(p.text_primary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if secondary_button(ui, sec.unblock).clicked() {
                            unblock_id = Some(id.clone());
                        }
                    });
                });
            }
            if let Some(id) = unblock_id {
                let lbl = short_id(&id);
                self.revoke_peer_ui(id, &lbl);
            }
        }

        ui.add_space(12.0);
        paint_hairline_divider(ui);
        ui.add_space(12.0);

        // 2. Inbound port firewall
        card_kicker(ui, sec.firewall_kicker);
        ui.add_space(6.0);

        let mut next_fw = fw.clone();
        let mut fw_changed = false;

        let mut fw_enabled = next_fw.enabled;
        settings_toggle_row(ui, sec.firewall_enable, sec.firewall_desc, &mut fw_enabled);
        if fw_enabled != next_fw.enabled {
            next_fw.enabled = fw_enabled;
            fw_changed = true;
        }

        ui.add_space(8.0);
        ui.label(semibold(sec.default_policy, 12.5).color(p.text_secondary));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            if choice_chip(
                ui,
                sec.policy_deny,
                next_fw.default_policy == FirewallAction::Deny,
                Swatch::None,
            )
            .clicked()
                && next_fw.default_policy != FirewallAction::Deny
            {
                next_fw.default_policy = FirewallAction::Deny;
                fw_changed = true;
            }
            if choice_chip(
                ui,
                sec.policy_allow,
                next_fw.default_policy == FirewallAction::Allow,
                Swatch::None,
            )
            .clicked()
                && next_fw.default_policy != FirewallAction::Allow
            {
                next_fw.default_policy = FirewallAction::Allow;
                fw_changed = true;
            }
        });

        ui.add_space(8.0);
        let mut allow_icmp = next_fw.allow_icmp;
        settings_toggle_row(ui, sec.allow_icmp, sec.allow_icmp_desc, &mut allow_icmp);
        if allow_icmp != next_fw.allow_icmp {
            next_fw.allow_icmp = allow_icmp;
            fw_changed = true;
        }

        // Quick presets
        ui.add_space(10.0);
        ui.label(semibold(sec.presets, 12.0).color(p.text_secondary));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            let presets: [(&str, FirewallProto, u16, u16, &str); 5] = [
                ("+ SSH (22)", FirewallProto::Tcp, 22, 22, "SSH"),
                ("+ HTTP (80)", FirewallProto::Tcp, 80, 80, "HTTP"),
                ("+ HTTPS (443)", FirewallProto::Tcp, 443, 443, "HTTPS"),
                ("+ Minecraft (25565)", FirewallProto::Any, 25565, 25565, "Minecraft"),
                ("+ RDP (3389)", FirewallProto::Tcp, 3389, 3389, "RDP"),
            ];
            for (label, proto, ps, pe, comment) in presets {
                if secondary_button(ui, label).clicked() {
                    next_fw.rules.push(FirewallRule {
                        action: FirewallAction::Allow,
                        proto,
                        port_start: ps,
                        port_end: pe,
                        peer: None,
                        comment: comment.into(),
                    });
                    fw_changed = true;
                }
            }
        });

        // Add custom rule form
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            if choice_chip(
                ui,
                sec.action_allow,
                self.firewall_form.action == FirewallAction::Allow,
                Swatch::None,
            )
            .clicked()
            {
                self.firewall_form.action = FirewallAction::Allow;
            }
            if choice_chip(
                ui,
                sec.action_deny,
                self.firewall_form.action == FirewallAction::Deny,
                Swatch::None,
            )
            .clicked()
            {
                self.firewall_form.action = FirewallAction::Deny;
            }
            ui.add_space(6.0);
            for (lbl, proto) in [
                ("TCP", FirewallProto::Tcp),
                ("UDP", FirewallProto::Udp),
                ("ANY", FirewallProto::Any),
                ("ICMP", FirewallProto::Icmp),
            ] {
                if choice_chip(ui, lbl, self.firewall_form.proto == proto, Swatch::None).clicked() {
                    self.firewall_form.proto = proto;
                }
            }
        });
        ui.add_space(8.0);

        let avail = ui.available_width();
        if avail >= 520.0 {
            let third = ((avail - 16.0) / 3.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui(Vec2::new(third, 52.0), |ui| {
                    labeled_input(
                        ui,
                        sec.ports,
                        &mut self.firewall_form.ports,
                        sec.ports_hint,
                        true,
                    );
                });
                ui.allocate_ui(Vec2::new(third, 52.0), |ui| {
                    labeled_input(
                        ui,
                        sec.peer_filter,
                        &mut self.firewall_form.peer,
                        sec.peer_hint,
                        true,
                    );
                });
                ui.allocate_ui(Vec2::new(third, 52.0), |ui| {
                    labeled_input(
                        ui,
                        sec.note,
                        &mut self.firewall_form.comment,
                        sec.note_hint,
                        false,
                    );
                });
            });
        } else {
            labeled_input(
                ui,
                sec.ports,
                &mut self.firewall_form.ports,
                sec.ports_hint,
                true,
            );
            ui.add_space(6.0);
            labeled_input(
                ui,
                sec.peer_filter,
                &mut self.firewall_form.peer,
                sec.peer_hint,
                true,
            );
            ui.add_space(6.0);
            labeled_input(
                ui,
                sec.note,
                &mut self.firewall_form.comment,
                sec.note_hint,
                false,
            );
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            if primary_button(ui, sec.add_rule).clicked() {
                let ports_res = if self.firewall_form.proto == FirewallProto::Icmp {
                    Ok((0, 0))
                } else {
                    FirewallRule::parse_ports(&self.firewall_form.ports)
                };
                match ports_res {
                    Ok((port_start, port_end)) => {
                        let rule = FirewallRule {
                            action: self.firewall_form.action,
                            proto: self.firewall_form.proto,
                            port_start,
                            port_end,
                            peer: Some(self.firewall_form.peer.clone()),
                            comment: self.firewall_form.comment.clone(),
                        }
                        .normalized();
                        match rule.validate() {
                            Ok(()) => {
                                next_fw.rules.push(rule);
                                self.firewall_form.ports.clear();
                                self.firewall_form.peer.clear();
                                self.firewall_form.comment.clear();
                                fw_changed = true;
                            }
                            Err(e) => self.notify_err(e.to_string()),
                        }
                    }
                    Err(e) => self.notify_err(e.to_string()),
                }
            }
            if !next_fw.rules.is_empty() && danger_ghost_button(ui, sec.clear_rules).clicked() {
                next_fw.rules.clear();
                fw_changed = true;
            }
        });

        // Rules list
        ui.add_space(10.0);
        if next_fw.rules.is_empty() {
            ui.label(body_text(sec.no_rules, 12.0).color(p.text_muted));
        } else {
            let mut remove_idx: Option<usize> = None;
            for (idx, rule) in next_fw.rules.iter().enumerate() {
                if idx > 0 {
                    paint_hairline_divider(ui);
                }
                ui.add_space(4.0);
                let w = ui.available_width();
                ui.allocate_ui_with_layout(
                    Vec2::new(w, 28.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if danger_ghost_button(ui, sec.remove).clicked() {
                            remove_idx = Some(idx);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(mono_text(format!("#{}", idx + 1), 11.5).color(p.text_muted));
                            let (act_col, act_lbl) = match rule.action {
                                FirewallAction::Allow => (p.green, sec.action_allow),
                                FirewallAction::Deny => (p.red, sec.action_deny),
                            };
                            status_pill(ui, act_col, act_lbl);
                            let peer_txt = rule.peer.as_deref().unwrap_or(sec.any_peer);
                            let detail = if rule.comment.is_empty() {
                                format!(
                                    "{} {} · {}",
                                    rule.proto.to_string().to_uppercase(),
                                    rule.port_display(),
                                    peer_txt
                                )
                            } else {
                                format!(
                                    "{} {} · {} · {}",
                                    rule.proto.to_string().to_uppercase(),
                                    rule.port_display(),
                                    peer_txt,
                                    rule.comment
                                )
                            };
                            ui.add(
                                egui::Label::new(mono_text(detail, 11.5).color(p.text_strong))
                                    .truncate(),
                            );
                        });
                    },
                );
                ui.add_space(4.0);
            }
            if let Some(i) = remove_idx {
                next_fw.rules.remove(i);
                fw_changed = true;
            }
        }

        if fw_changed {
            self.apply_firewall_config(next_fw);
        }
    }
}
