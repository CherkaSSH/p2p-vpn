//! Overview tab: online, offline and unconfigured dashboards.

use super::*;

/// Page title plus a truncated subtitle on the left; `actions` adds buttons right-to-left.
///
/// The buttons are laid out first so long subtitles elide instead of running under them.
fn page_header(ui: &mut egui::Ui, subtitle: &str, actions: impl FnOnce(&mut egui::Ui)) {
    let w = ui.available_width();
    let title = |ui: &mut egui::Ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(semibold(tr().dashboard.title, 22.0).color(pal().text_primary));
            ui.add(egui::Label::new(body_text(subtitle, 12.5).color(pal().text_muted)).truncate());
        });
    };
    if w < 460.0 {
        title(ui);
        ui.horizontal_wrapped(actions);
    } else {
        ui.allocate_ui_with_layout(
            Vec2::new(w, 48.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                actions(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), title);
            },
        );
    }
}

fn peer_search(ui: &mut egui::Ui, query: &mut String, width: f32) {
    let field = ui.add(
        TextEdit::singleline(query)
            .hint_text(tr().dashboard.filter_hint)
            .desired_width(width - 36.0)
            .margin(Margin {
                left: 10,
                right: 26,
                top: 5,
                bottom: 5,
            }),
    );
    if !query.is_empty() && filter_clear_button(ui, field.rect) {
        query.clear();
    }
}

/// Round `×` hit target painted over the right edge of the filter field.
fn filter_clear_button(ui: &mut egui::Ui, field: Rect) -> bool {
    let rect = Rect::from_center_size(
        Pos2::new(field.right() - 14.0, field.center().y),
        Vec2::splat(22.0),
    );
    let resp = ui
        .interact(rect, ui.scope_id().with("peer_filter_clear"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr().dashboard.clear_filter);
    let p = ui.painter();
    let hovered = resp.hovered();
    if hovered {
        p.circle_filled(rect.center(), 9.0, pal().bg_raised_hover);
    }
    let stroke = Stroke::new(1.4, if hovered { pal().text_primary } else { pal().text_muted });
    let c = rect.center();
    let k = 3.5;
    p.line_segment([c + Vec2::new(-k, -k), c + Vec2::new(k, k)], stroke);
    p.line_segment([c + Vec2::new(-k, k), c + Vec2::new(k, -k)], stroke);
    resp.clicked()
}

/// Centered, muted empty-state message for list cards.
fn empty_state(ui: &mut egui::Ui, margin_y: i8, text: &str) {
    Frame::new()
        .inner_margin(Margin::symmetric(16, margin_y))
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.label(body_text(text, 13.0).color(pal().text_muted));
            });
        });
}

impl VpnApp {
    pub(super) fn show_dashboard(&mut self, ui: &mut egui::Ui) {
        if let Some(status) = self.status.clone() {
            self.show_online_dashboard(ui, &status);
        } else if let Some(cfg) = self.local_config.clone() {
            self.show_offline_dashboard(ui, &cfg);
        } else {
            self.show_unconfigured_dashboard(ui);
        }
    }

    pub(super) fn show_unconfigured_dashboard(&mut self, ui: &mut egui::Ui) {
        let d = &tr().dashboard;
        let avail_w = ui.available_width();
        let short = ui.available_height() < 380.0;
        let card_pad: i8 = if short {
            16
        } else if avail_w < 420.0 {
            20
        } else {
            32
        };
        let card_outer_w = avail_w.min(480.0);
        let inner_w = card_outer_w - f32::from(card_pad) * 2.0 - 2.0;

        if !short {
            ui.add_space(((ui.available_height() - 320.0) * 0.4).clamp(12.0, 144.0));
        }
        ui.allocate_ui_with_layout(
            Vec2::new(avail_w, 0.0),
            Layout::top_down(Align::Center),
            |ui| {
                show_surface_card(ui, Margin::same(card_pad), |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.vertical_centered(|ui| {
                        if !short {
                            paint_brand_emblem(ui, 48.0, false);
                            ui.add_space(16.0);
                        }
                        ui.add(
                            egui::Label::new(
                                semibold(d.setup_title, 20.0).color(pal().text_strong),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        if let Some(err) = &self.local_config_err {
                            ui.add(
                                egui::Label::new(
                                    body_text(fill(d.config_error, &[err]), 13.0)
                                        .color(pal().red),
                                )
                                .wrap(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(
                                    body_text(d.setup_body, 13.5).color(pal().text_secondary),
                                )
                                .wrap(),
                            );
                        }
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                mono_text(self.config_path.display().to_string(), 11.5)
                                    .color(pal().text_muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(if short { 6.0 } else { 22.0 });

                        let painter = ui.painter();
                        let primary_w = (painter
                            .layout_no_wrap(
                                d.create_network.into(),
                                FontId::new(12.5, FontFamily::Name(FONT_SEMIBOLD.into())),
                                pal().text_primary,
                            )
                            .size()
                            .x
                            + 26.0)
                            .max(88.0);
                        let secondary_w = painter
                            .layout_no_wrap(
                                d.join_invite.into(),
                                FontId::proportional(12.5),
                                pal().text_primary,
                            )
                            .size()
                            .x
                            + ui.spacing().button_padding.x * 2.0
                            + 2.0;
                        let gap = 10.0;
                        let pair_w = primary_w + secondary_w + gap;

                        if pair_w <= inner_w {
                            ui.allocate_ui_with_layout(
                                Vec2::new(pair_w, 32.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    if primary_button(ui, d.create_network).clicked() {
                                        self.setup_mode = SetupMode::Init;
                                        self.tab = Tab::Setup;
                                    }
                                    if secondary_button(ui, d.join_invite).clicked() {
                                        self.setup_mode = SetupMode::Join;
                                        self.tab = Tab::Setup;
                                    }
                                },
                            );
                        } else {
                            if primary_button(ui, d.create_network).clicked() {
                                self.setup_mode = SetupMode::Init;
                                self.tab = Tab::Setup;
                            }
                            ui.add_space(8.0);
                            if secondary_button(ui, d.join_invite).clicked() {
                                self.setup_mode = SetupMode::Join;
                                self.tab = Tab::Setup;
                            }
                        }
                    });
                });
            },
        );
    }

    pub(super) fn show_online_dashboard(&mut self, ui: &mut egui::Ui, s: &DaemonStatus) {
        let d = &tr().dashboard;
        let connected = s.peers.iter().filter(|p| p.state == "connected").count();
        let total_tx: u64 = s.peers.iter().map(|p| p.counters.tx_bytes).sum();
        let total_rx: u64 = s.peers.iter().map(|p| p.counters.rx_bytes).sum();
        let rate = self.tracker.total_rate;

        // Page header
        let tun_meta = s.tun.as_ref().map_or_else(
            || format!("{} · {}", s.network_name, s.subnet),
            |t| {
                format!(
                    "{} · {} · {} (MTU {})",
                    s.network_name, s.subnet, t.name, t.mtu
                )
            },
        );
        page_header(ui, &tun_meta, |ui| {
            if primary_button(ui, d.share_invite).clicked() {
                self.tab = Tab::Invite;
                self.request_invite();
            }
            if refresh_button(ui).on_hover_text(d.refresh_hint).clicked() {
                self.refresh_all();
            }
        });

        ui.add_space(16.0);
        self.show_update_banner(ui);
        self.show_config_mismatch_banner(ui);
        self.show_pending_requests_card(ui);
        self.show_pending_merges_card(ui);

        self.show_mesh(ui, s);
        ui.add_space(14.0);

        // Responsive KPI strip: 3-up on wide windows, 2+1 on narrow tiles.
        let mut copy_req: Option<(String, &'static str)> = None;
        let gap = 12.0;
        let avail_w = ui.available_width();
        let kpi_h = 138.0;

        if avail_w >= 690.0 {
            let col_w = (avail_w - gap * 2.0) / 3.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                render_device_kpi(ui, col_w, kpi_h, s, &mut copy_req);
                render_health_kpi(ui, col_w, kpi_h, s, connected);
                render_bandwidth_kpi(ui, col_w, kpi_h, s, rate, total_rx, total_tx, false);
            });
        } else if avail_w >= 410.0 {
            let col_w = (avail_w - gap) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                render_device_kpi(ui, col_w, kpi_h, s, &mut copy_req);
                render_health_kpi(ui, col_w, kpi_h, s, connected);
            });
            ui.add_space(gap);
            render_bandwidth_kpi(ui, avail_w, 96.0, s, rate, total_rx, total_tx, true);
        } else {
            render_device_kpi(ui, avail_w, kpi_h, s, &mut copy_req);
            render_health_kpi(ui, avail_w, kpi_h, s, connected);
            render_bandwidth_kpi(ui, avail_w, 96.0, s, rate, total_rx, total_tx, true);
        }
        ui.add_space(12.0);

        // Throughput area chart
        let peak_bps = self
            .tracker
            .history
            .iter()
            .map(|r| r.tx_bps.max(r.rx_bps))
            .fold(0.0_f64, f64::max);
        show_surface_card(ui, Margin::same(16), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                card_kicker(ui, d.throughput);
                if peak_bps > 0.0 {
                    ui.add_space(8.0);
                    ui.label(
                        mono_text(fill(d.peak, &[&format_rate(peak_bps)]), 11.0)
                            .color(pal().text_muted),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(body_text(d.tx, 11.5).color(pal().text_secondary));
                    paint_legend_dot(ui, pal().violet);
                    ui.add_space(10.0);
                    ui.label(body_text(d.rx, 11.5).color(pal().text_secondary));
                    paint_legend_dot(ui, pal().sky);
                });
            });
            ui.add_space(10.0);
            paint_area_chart(ui, &self.tracker.history, 96.0);
        });

        if let Some((text, label)) = copy_req {
            self.copy_with_toast(ui.ctx(), text, label);
        }
    }

    fn show_mesh(&mut self, ui: &mut egui::Ui, s: &DaemonStatus) {
        let d = &tr().dashboard;
        let c = &tr().common;
        let avail_w = ui.available_width();
        let mut copy_req = None;
        let mut action = PeerInspectorAction::None;
        show_surface_card(ui, Margin::symmetric(0, 14), |ui| {
            ui.set_width(ui.available_width());

            // Header: title + count, then List/Topology switcher and filter on the right.
            Frame::new()
                .inner_margin(Margin::symmetric(16, 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if avail_w >= 420.0 {
                            card_kicker(ui, d.mesh_peers);
                            count_badge(ui, s.peers.len());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            Frame::new()
                                .fill(pal().bg_input)
                                .stroke(Stroke::new(1.0, pal().border_hairline))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::same(2))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        for (mode, label) in [
                                            (PeerViewMode::Topology, d.view_topology),
                                            (PeerViewMode::List, d.view_list),
                                        ] {
                                            if segmented_tab(ui, label, self.peer_view == mode) {
                                                self.peer_view = mode;
                                            }
                                        }
                                    });
                                });

                            if self.peer_view == PeerViewMode::List && avail_w >= 540.0 {
                                ui.add_space(6.0);
                                peer_search(ui, &mut self.peer_filter, (avail_w * 0.28).min(190.0));
                            }
                        });
                    });
                    if self.peer_view == PeerViewMode::List && avail_w < 540.0 {
                        peer_search(ui, &mut self.peer_filter, ui.available_width());
                    }
                });

            ui.add_space(10.0);

            match self.peer_view {
                PeerViewMode::Topology => {
                    Frame::new()
                        .inner_margin(Margin::symmetric(16, 0))
                        .show(ui, |ui| {
                            if let Some(clicked_id) = paint_mesh_topology(
                                ui,
                                s,
                                &self.tracker,
                                self.selected_peer.as_deref(),
                                268.0,
                            ) {
                                self.selected_peer =
                                    if self.selected_peer.as_deref() == Some(clicked_id.as_str()) {
                                        None
                                    } else {
                                        Some(clicked_id)
                                    };
                            }
                            ui.add_space(6.0);
                            ui.label(body_text(d.topology_hint, 11.0).color(pal().text_muted));
                            if !s.topology.exchange_links.is_empty() {
                                ui.label(body_text(d.exchange_hint, 11.0).color(pal().text_secondary));
                            }
                        });
                    if let Some(sel_id) = &self.selected_peer
                        && let Some(p) = s.peers.iter().find(|p| &p.endpoint_id == sel_id)
                    {
                        ui.add_space(10.0);
                        action = paint_peer_inspector(ui, p, unix_ms());
                    }
                }
                PeerViewMode::List => {
                    let filter = self.peer_filter.trim().to_ascii_lowercase();
                    let filtered: Vec<&PeerStatus> = s
                        .peers
                        .iter()
                        .filter(|p| {
                            filter.is_empty()
                                || p.hostname.to_ascii_lowercase().contains(&filter)
                                || p.endpoint_id.to_ascii_lowercase().contains(&filter)
                                || p.ip.is_some_and(|ip| ip.to_string().contains(&filter))
                        })
                        .collect();

                    if s.peers.is_empty() {
                        empty_state(ui, 22, d.no_peers);
                    } else if filtered.is_empty() {
                        empty_state(ui, 18, d.no_match);
                        ui.vertical_centered(|ui| {
                            if secondary_button(ui, d.clear_filter).clicked() {
                                self.peer_filter.clear();
                            }
                        });
                        ui.add_space(4.0);
                    } else {
                        let table_w = ui.available_width();
                        paint_peer_table_header(ui, table_w);

                        let now_ms = unix_ms();
                        for p in &filtered {
                            let is_selected = self.selected_peer.as_deref() == Some(&p.endpoint_id);
                            let pr = self.tracker.rate_for(&p.endpoint_id);
                            match paint_peer_row(ui, table_w, p, pr, is_selected) {
                                PeerRowAction::ToggleSelect => {
                                    self.selected_peer = if is_selected {
                                        None
                                    } else {
                                        Some(p.endpoint_id.clone())
                                    };
                                }
                                PeerRowAction::CopyIp(ip) => {
                                    copy_req = Some((ip, c.what_peer_ip));
                                }
                                PeerRowAction::None => {}
                            }

                            if is_selected {
                                action = paint_peer_inspector(ui, p, now_ms);
                            }
                        }
                    }
                }
            }
        });

        if let Some((text, label)) = copy_req {
            self.copy_with_toast(ui.ctx(), text, label);
        }
        match action {
            PeerInspectorAction::CopyId(id) => self.copy_with_toast(ui.ctx(), id, c.what_endpoint_id),
            PeerInspectorAction::RemovePeer(id) => self.remove_live_peer(id),
            PeerInspectorAction::None => {}
        }
    }

    pub(super) fn show_offline_dashboard(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        let d = &tr().dashboard;
        let up_cmd = daemon_up_command(
            &self.config_path,
            self.is_default_config,
            self.explicit_sock.as_deref(),
        );

        let meta = fill(d.offline_meta, &[&cfg.network.name, &cfg.network.subnet]);
        page_header(ui, &meta, |ui| {
            if primary_button(ui, d.offline_invite).clicked() {
                self.tab = Tab::Invite;
                self.request_invite();
            }
            if refresh_button(ui).on_hover_text(d.refresh_hint).clicked() {
                self.refresh_all();
            }
        });

        ui.add_space(16.0);
        self.show_update_banner(ui);

        // Start-daemon banner, tinted with the palette's warning color.
        let mut copy_req: Option<(String, &'static str)> = None;
        let p = pal();
        let warn_text = if p.dark {
            p.amber
        } else {
            theme::mix(p.amber, p.text_strong, 0.3)
        };
        Frame::new()
            .fill(theme::alpha(p.amber, if p.dark { 16 } else { 26 }))
            .stroke(Stroke::new(
                1.0,
                theme::alpha(p.amber, if p.dark { 75 } else { 120 }),
            ))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(16, 13))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut service_act: Option<ServiceAction> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    paint_status_dot(ui, warn_text, false);
                    ui.label(semibold(d.daemon_down, 13.0).color(warn_text));
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(body_text(d.daemon_hint, 12.0).color(p.text_secondary))
                        .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if self.service_status.systemd_available {
                        let (lbl, act) = if self.service_busy {
                            (d.service_working, None)
                        } else if self.service_status.installed {
                            (d.start_service, Some(ServiceAction::Start))
                        } else {
                            (d.install_service, Some(ServiceAction::Install))
                        };
                        ui.add_enabled_ui(!self.service_busy, |ui| {
                            if primary_button(ui, lbl).clicked() {
                                service_act = act;
                            }
                        });
                    }
                    if secondary_button(ui, d.copy_command).clicked() {
                        copy_req = Some((up_cmd.clone(), tr().common.what_start_command));
                    }
                });
                if let Some(act) = service_act {
                    self.trigger_service_action(act);
                }
                Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::new(1.0, p.border_hairline))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                mono_text(format!("$ {up_cmd}"), 12.0).color(p.text_primary),
                            )
                            .wrap(),
                        );
                    });
            });

        ui.add_space(14.0);

        let endpoint_id = cfg
            .secret_key()
            .map(|sk| sk.public().to_string())
            .unwrap_or_else(|_| d.invalid_key.into());

        // Config summary cards: 2-up when wide, stacked on narrow tiles.
        let avail_w = ui.available_width();
        let gap = 12.0;
        if avail_w >= 580.0 {
            let col_w = (avail_w - gap) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                render_offline_identity_card(ui, col_w, 136.0, cfg, &endpoint_id, &mut copy_req);
                render_offline_interface_card(ui, col_w, 136.0, cfg);
            });
        } else {
            render_offline_identity_card(ui, avail_w, 114.0, cfg, &endpoint_id, &mut copy_req);
            ui.add_space(gap);
            render_offline_interface_card(ui, avail_w, 108.0, cfg);
        }

        ui.add_space(14.0);

        // Known peers: static config entries plus cached daemon state.
        let now_ms = unix_ms();
        show_surface_card(ui, Margin::symmetric(0, 14), |ui| {
            ui.set_width(ui.available_width());
            Frame::new()
                .inner_margin(Margin::symmetric(16, 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        card_kicker(ui, d.known_peers);
                        count_badge(ui, cfg.peers.len() + self.persisted_peers.len());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(ui, d.manage_static).clicked() {
                                self.tab = Tab::Peers;
                            }
                        });
                    });
                });
            ui.add_space(10.0);

            if cfg.peers.is_empty() && self.persisted_peers.is_empty() {
                empty_state(ui, 18, d.no_known_peers);
            } else {
                let mut seen = HashMap::<&str, bool>::new();
                for peer in &cfg.peers {
                    seen.insert(&peer.endpoint_id, true);
                    paint_offline_peer_row(
                        ui,
                        peer.hostname.as_deref().unwrap_or(d.unnamed),
                        peer.ip.map(|ip| ip.to_string()),
                        &peer.endpoint_id,
                        d.source_static,
                        p.accent,
                        "-",
                    );
                }
                for peer in &self.persisted_peers {
                    if seen.contains_key(peer.endpoint_id.as_str()) {
                        continue;
                    }
                    paint_offline_peer_row(
                        ui,
                        if peer.hostname.is_empty() { d.unnamed } else { &peer.hostname },
                        Some(peer.virtual_ip.to_string()),
                        &peer.endpoint_id,
                        d.source_cached,
                        p.text_muted,
                        &format_age(peer.last_seen_ms, now_ms),
                    );
                }
            }
        });

        if let Some((text, label)) = copy_req {
            self.copy_with_toast(ui.ctx(), text, label);
        }
    }
}
