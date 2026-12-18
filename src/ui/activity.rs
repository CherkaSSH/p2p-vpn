//! Activity log: peer / daemon events derived from successive status polls.

use super::*;

/// Events kept in memory; the oldest fall off the end.
const MAX_EVENTS: usize = 200;
const CONNECTED: &str = "connected";

/// What happened. Text is rendered on demand so a language switch retranslates old entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActivityKind {
    DaemonOnline { network: String, connected_peers: usize },
    DaemonOffline,
    PeerConnected { hostname: String, direct: Option<bool> },
    PeerDisconnected { hostname: String },
    PeerPathChanged { hostname: String, to_direct: bool },
    PeerDiscovered { hostname: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActivityEvent {
    pub(crate) at_ms: u64,
    pub(crate) kind: ActivityKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category {
    Peer,
    Path,
    Daemon,
}

impl Category {
    pub(crate) fn label(self) -> &'static str {
        let a = &tr().activity;
        match self {
            Self::Peer => a.cat_peer,
            Self::Path => a.cat_path,
            Self::Daemon => a.cat_daemon,
        }
    }
}

/// Discriminants index the per-filter counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ActivityFilter {
    #[default]
    All = 0,
    Peers = 1,
    Paths = 2,
    Daemon = 3,
}

impl ActivityFilter {
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Peers, Self::Paths, Self::Daemon];

    fn of(cat: Category) -> Self {
        match cat {
            Category::Peer => Self::Peers,
            Category::Path => Self::Paths,
            Category::Daemon => Self::Daemon,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        let a = &tr().activity;
        match self {
            Self::All => a.filter_all,
            Self::Peers => a.filter_peers,
            Self::Paths => a.filter_paths,
            Self::Daemon => a.filter_daemon,
        }
    }

    pub(crate) fn matches(self, cat: Category) -> bool {
        self == Self::All || self == Self::of(cat)
    }
}

fn path_label(direct: bool) -> &'static str {
    let c = &tr().common;
    if direct { c.path_direct } else { c.path_relay }
}

fn is_direct(path: &str) -> bool {
    path.starts_with("direct")
}

fn peer_label(peer: &PeerStatus) -> String {
    if peer.hostname.is_empty() {
        short_id(&peer.endpoint_id)
    } else {
        peer.hostname.clone()
    }
}

impl ActivityKind {
    pub(crate) fn category(&self) -> Category {
        match self {
            Self::DaemonOnline { .. } | Self::DaemonOffline => Category::Daemon,
            Self::PeerPathChanged { .. } => Category::Path,
            Self::PeerConnected { .. }
            | Self::PeerDisconnected { .. }
            | Self::PeerDiscovered { .. } => Category::Peer,
        }
    }

    pub(crate) fn color(&self) -> Color32 {
        let p = pal();
        match self {
            Self::DaemonOnline { .. } | Self::PeerConnected { .. } => p.green,
            Self::DaemonOffline | Self::PeerDisconnected { .. } => p.red,
            Self::PeerPathChanged { to_direct: true, .. } => p.violet,
            Self::PeerPathChanged { to_direct: false, .. } => p.amber,
            Self::PeerDiscovered { .. } => p.sky,
        }
    }

    pub(crate) fn title(&self) -> String {
        let a = &tr().activity;
        match self {
            Self::DaemonOnline { network, .. } => fill(a.ev_online, &[network]),
            Self::DaemonOffline => a.ev_offline.to_owned(),
            Self::PeerConnected { hostname, .. } => fill(a.ev_connected, &[hostname]),
            Self::PeerDisconnected { hostname } => fill(a.ev_disconnected, &[hostname]),
            Self::PeerPathChanged { hostname, to_direct: true } => {
                fill(a.ev_path_direct, &[hostname])
            }
            Self::PeerPathChanged { hostname, to_direct: false } => {
                fill(a.ev_path_relay, &[hostname])
            }
            Self::PeerDiscovered { hostname } => fill(a.ev_discovered, &[hostname]),
        }
    }

    pub(crate) fn detail(&self) -> Option<String> {
        match self {
            Self::DaemonOnline { connected_peers, .. } => {
                Some(tr().activity.ev_online_peers.fmt(*connected_peers as u64))
            }
            Self::PeerConnected { direct: Some(d), .. } => Some(path_label(*d).to_owned()),
            Self::PeerPathChanged { to_direct, .. } => Some(format!(
                "{} → {}",
                path_label(!to_direct),
                path_label(*to_direct)
            )),
            _ => None,
        }
    }

    /// `query` must already be lowercase.
    pub(crate) fn matches_query(&self, query: &str) -> bool {
        self.title().to_lowercase().contains(query)
            || self
                .detail()
                .is_some_and(|d| d.to_lowercase().contains(query))
            || self.category().label().to_lowercase().contains(query)
    }
}

#[derive(Default)]
pub(crate) struct ActivityLog {
    /// Newest first.
    pub(crate) events: VecDeque<ActivityEvent>,
    unread: usize,
    pub(crate) filter: ActivityFilter,
    pub(crate) query: String,
}

impl ActivityLog {
    pub(crate) fn push_event(&mut self, at_ms: u64, kind: ActivityKind) {
        if self.events.len() == MAX_EVENTS {
            self.events.pop_back();
        }
        self.events.push_front(ActivityEvent { at_ms, kind });
        self.unread = (self.unread + 1).min(MAX_EVENTS);
    }

    /// Records events from the transition `prev -> next`; returns a toast for notable peer events.
    pub(crate) fn on_status(
        &mut self,
        prev: Option<&DaemonStatus>,
        next: &DaemonStatus,
        now_ms: u64,
    ) -> Option<String> {
        let Some(prev) = prev else {
            let connected_peers = next.peers.iter().filter(|p| p.state == CONNECTED).count();
            self.push_event(
                now_ms,
                ActivityKind::DaemonOnline {
                    network: next.network_name.clone(),
                    connected_peers,
                },
            );
            return None;
        };

        let a = &tr().activity;
        let mut toast = None;
        for peer in &next.peers {
            let old = prev.peers.iter().find(|o| o.endpoint_id == peer.endpoint_id);
            if old.is_none() {
                self.push_event(
                    now_ms,
                    ActivityKind::PeerDiscovered {
                        hostname: peer_label(peer),
                    },
                );
            }
            let was_connected = old.is_some_and(|o| o.state == CONNECTED);
            match (was_connected, peer.state == CONNECTED) {
                (false, true) => {
                    let hostname = peer_label(peer);
                    if toast.is_none() {
                        toast = Some(fill(a.toast_connected, &[&hostname]));
                    }
                    let direct = peer.path.as_deref().map(is_direct);
                    self.push_event(now_ms, ActivityKind::PeerConnected { hostname, direct });
                }
                (true, false) => {
                    let hostname = peer_label(peer);
                    if toast.is_none() {
                        toast = Some(fill(a.toast_disconnected, &[&hostname]));
                    }
                    self.push_event(now_ms, ActivityKind::PeerDisconnected { hostname });
                }
                (true, true) => {
                    let before = old.and_then(|o| o.path.as_deref()).map(is_direct);
                    let after = peer.path.as_deref().map(is_direct);
                    if let (Some(before), Some(to_direct)) = (before, after)
                        && before != to_direct
                    {
                        self.push_event(
                            now_ms,
                            ActivityKind::PeerPathChanged {
                                hostname: peer_label(peer),
                                to_direct,
                            },
                        );
                    }
                }
                (false, false) => {}
            }
        }

        // Connected peers that vanished from the status entirely.
        for old in &prev.peers {
            if old.state == CONNECTED
                && !next.peers.iter().any(|p| p.endpoint_id == old.endpoint_id)
            {
                let hostname = peer_label(old);
                if toast.is_none() {
                    toast = Some(fill(a.toast_disconnected, &[&hostname]));
                }
                self.push_event(now_ms, ActivityKind::PeerDisconnected { hostname });
            }
        }
        toast
    }

    /// Records the daemon going away (`was_online`) or staying unreachable.
    pub(crate) fn on_offline(&mut self, was_online: bool, now_ms: u64) {
        if was_online {
            self.push_event(now_ms, ActivityKind::DaemonOffline);
        }
    }

    /// Events not yet seen on the Activity tab.
    pub(crate) fn unread(&self) -> usize {
        self.unread
    }

    pub(crate) fn mark_read(&mut self) {
        self.unread = 0;
    }

    pub(crate) fn clear(&mut self) {
        self.events.clear();
        self.unread = 0;
    }

    /// Plain-text export, newest first.
    pub(crate) fn log_text(&self, now_ms: u64) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for ev in &self.events {
            let _ = write!(
                out,
                "{}\t{}\t{}",
                format_age(ev.at_ms, now_ms),
                ev.kind.category().label(),
                ev.kind.title()
            );
            if let Some(d) = ev.kind.detail() {
                let _ = write!(out, " · {d}");
            }
            out.push('\n');
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_SEMIBOLD.into()))
}

fn header_button(ui: &mut egui::Ui, label: &str, color: Color32, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(body_text(label, 12.5).color(color))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 30.0)),
    )
    .clicked()
}

fn count_pill(ui: &mut egui::Ui, text: &str) {
    let p = pal();
    Frame::new()
        .fill(theme::alpha(p.accent, 26))
        .stroke(Stroke::new(1.0, theme::alpha(p.accent, 80)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(semibold(text, 11.0).color(p.accent));
        });
}

/// Segment of the filter bar: label plus a muted count.
fn filter_chip(ui: &mut egui::Ui, label: &str, count: usize, active: bool) -> bool {
    let p = pal();
    let painter = ui.painter();
    let label_g = painter.layout_no_wrap(
        label.to_owned(),
        semibold_font(12.0),
        if active { p.text_strong } else { p.text_secondary },
    );
    let count_g = painter.layout_no_wrap(
        count.to_string(),
        FontId::monospace(11.0),
        if active { p.accent } else { p.text_muted },
    );
    let (pad, gap) = (Vec2::new(10.0, 5.0), 6.0);
    let size = Vec2::new(
        pad.x * 2.0 + label_g.size().x + gap + count_g.size().x,
        pad.y * 2.0 + label_g.size().y.max(count_g.size().y),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    button_feedback(ui, &resp, label);
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CornerRadius::same(6), p.bg_raised);
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, p.border_strong),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), theme::mix(p.bg_input, p.bg_raised, 0.6));
    }
    let label_pos = Pos2::new(rect.left() + pad.x, rect.center().y - label_g.size().y / 2.0);
    let count_pos = Pos2::new(
        rect.right() - pad.x - count_g.size().x,
        rect.center().y - count_g.size().y / 2.0,
    );
    painter.galley(label_pos, label_g, p.text_secondary);
    painter.galley(count_pos, count_g, p.text_muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn paint_empty_icon(ui: &mut egui::Ui) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    painter.circle_filled(c, 24.0, theme::alpha(p.accent, 22));
    painter.circle_stroke(c, 16.0, Stroke::new(1.2, theme::alpha(p.accent, 90)));
    let pulse = [(-10.0, 0.0), (-5.0, 0.0), (-2.0, -6.0), (2.0, 6.0), (5.0, 0.0), (10.0, 0.0)]
        .map(|(x, y)| c + Vec2::new(x, y));
    painter.add(egui::Shape::line(pulse.to_vec(), Stroke::new(1.8, p.accent)));
}

fn show_empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    let p = pal();
    show_surface_card(ui, Margin::symmetric(24, 32), |ui| {
        ui.set_min_width(ui.available_width());
        ui.vertical_centered(|ui| {
            paint_empty_icon(ui);
            ui.add_space(12.0);
            ui.label(semibold(title, 15.0).color(p.text_primary));
            ui.add_space(2.0);
            ui.label(body_text(body, 12.5).color(p.text_muted));
        });
    });
}

/// One timeline entry: rail + dot, wrapped title, category pill with detail, relative time.
fn paint_event_row(ui: &mut egui::Ui, ev: &ActivityEvent, now_ms: u64, first: bool, last: bool) {
    const DOT_COL: f32 = 28.0;
    const PAD_Y: f32 = 9.0;
    const GAP: f32 = 10.0;
    const RIGHT_PAD: f32 = 6.0;

    let p = pal();
    let color = ev.kind.color();
    let cat = ev.kind.category();
    let width = ui.available_width();

    let painter = ui.painter();
    let time = painter.layout_no_wrap(
        format_age(ev.at_ms, now_ms),
        FontId::proportional(11.5),
        p.text_muted,
    );
    let text_w = (width - DOT_COL - GAP - RIGHT_PAD - time.size().x).max(60.0);
    let title = painter.layout(ev.kind.title(), semibold_font(13.0), p.text_primary, text_w);
    let pill_text = theme::mix(color, p.text_primary, 0.3);
    let pill = painter.layout_no_wrap(cat.label().to_owned(), semibold_font(10.0), pill_text);
    let pill_size = pill.size() + Vec2::new(12.0, 4.0);
    let detail = ev.kind.detail().map(|d| {
        painter.layout(
            d,
            FontId::proportional(11.5),
            p.text_muted,
            (text_w - pill_size.x - 8.0).max(40.0),
        )
    });
    let title_h = title.size().y;
    let line2_h = detail
        .as_ref()
        .map_or(pill_size.y, |g| g.size().y.max(pill_size.y));
    let height = PAD_Y * 2.0 + title_h + 5.0 + line2_h;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), p.bg_card_hover);
    }

    // Timeline rail and dot.
    let dot = Pos2::new(rect.left() + DOT_COL / 2.0, rect.top() + PAD_Y + 8.5);
    let rail = Stroke::new(1.5, p.border_hairline);
    if !first {
        painter.line_segment([Pos2::new(dot.x, rect.top()), Pos2::new(dot.x, dot.y - 8.0)], rail);
    }
    if !last {
        painter.line_segment(
            [Pos2::new(dot.x, dot.y + 8.0), Pos2::new(dot.x, rect.bottom())],
            rail,
        );
    }
    painter.circle_filled(dot, 7.0, theme::alpha(color, 40));
    painter.circle_filled(dot, 3.6, color);

    let text_x = rect.left() + DOT_COL;
    painter.galley(Pos2::new(text_x, rect.top() + PAD_Y), title, p.text_primary);
    painter.galley(
        Pos2::new(rect.right() - RIGHT_PAD - time.size().x, rect.top() + PAD_Y + 1.5),
        time,
        p.text_muted,
    );

    let y2 = rect.top() + PAD_Y + title_h + 5.0;
    let pill_rect = Rect::from_min_size(Pos2::new(text_x, y2), pill_size);
    painter.rect_filled(pill_rect, CornerRadius::same(4), theme::alpha(color, 30));
    painter.galley(pill_rect.min + Vec2::new(6.0, 2.0), pill, pill_text);
    if let Some(g) = detail {
        let dy = ((pill_size.y - g.size().y) / 2.0).max(0.0);
        painter.galley(Pos2::new(pill_rect.right() + 8.0, y2 + dy), g, p.text_muted);
    }
}

impl VpnApp {
    pub(super) fn show_activity_tab(&mut self, ui: &mut egui::Ui) {
        self.activity.mark_read();
        let a = &tr().activity;
        let p = pal();
        let now_ms = unix_ms();

        // Search applies to every filter's count; the filter only to the feed.
        let query = self.activity.query.trim().to_lowercase();
        let filter = self.activity.filter;
        let mut counts = [0usize; ActivityFilter::ALL.len()];
        let mut visible: Vec<&ActivityEvent> = Vec::new();
        for ev in &self.activity.events {
            if !query.is_empty() && !ev.kind.matches_query(&query) {
                continue;
            }
            let cat = ev.kind.category();
            counts[ActivityFilter::All as usize] += 1;
            counts[ActivityFilter::of(cat) as usize] += 1;
            if filter.matches(cat) {
                visible.push(ev);
            }
        }
        let total = self.activity.events.len();

        // Header
        let (mut copy, mut clear) = (false, false);
        ui.horizontal(|ui| {
            ui.label(semibold(a.title, 22.0).color(p.text_primary));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clear = header_button(ui, a.clear, p.red, total > 0);
                copy = header_button(ui, a.copy_log, p.text_primary, total > 0);
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            count_pill(ui, &a.events.fmt(total as u64));
            ui.label(body_text(a.subtitle, 12.5).color(p.text_muted));
        });
        ui.add_space(12.0);

        // Filter bar
        let mut changed = false;
        show_surface_card(ui, Margin::symmetric(12, 10), |ui| {
            ui.set_width(ui.available_width());
            let stacked = ui.available_width() < 580.0;
            let controls = |ui: &mut egui::Ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::new(1.0, p.border_hairline))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for f in ActivityFilter::ALL {
                                if filter_chip(ui, f.label(), counts[f as usize], filter == f) {
                                    self.activity.filter = f;
                                    changed = true;
                                }
                            }
                        });
                    });
                let search_w = (ui.available_width() - 46.0).min(if stacked { f32::INFINITY } else { 260.0 });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    changed |= ui
                        .add(
                            TextEdit::singleline(&mut self.activity.query)
                                .hint_text(a.search_hint)
                                .desired_width(search_w)
                                .margin(Margin::symmetric(10, 5)),
                        )
                        .changed();
                    if !self.activity.query.is_empty()
                        && ui
                            .add(
                                egui::Button::new(body_text("×", 15.0).color(p.text_muted))
                                    .frame(false),
                            )
                            .on_hover_text(a.clear_search)
                            .clicked()
                    {
                        self.activity.query.clear();
                        changed = true;
                    }
                });
            };
            if stacked {
                ui.vertical(controls);
            } else {
                ui.horizontal(controls);
            }
        });
        ui.add_space(12.0);

        // Feed
        if visible.is_empty() {
            let (title, body) = if total == 0 {
                (a.empty_title, a.empty_body)
            } else {
                (a.no_match_title, a.no_match_body)
            };
            show_empty_state(ui, title, body);
        } else {
            show_surface_card(ui, Margin::symmetric(8, 6), |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                let n = visible.len();
                for (i, ev) in visible.iter().enumerate() {
                    paint_event_row(ui, ev, now_ms, i == 0, i + 1 == n);
                }
            });
        }

        if copy {
            let ctx = ui.ctx().clone();
            let text = self.activity.log_text(now_ms);
            self.copy_with_toast(&ctx, text, a.what_log);
        }
        if clear {
            self.activity.clear();
            changed = true;
        }
        if changed {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2p_vpn::routing::CounterSnapshot;

    fn peer(id: &str, state: &str, path: Option<&str>) -> PeerStatus {
        PeerStatus {
            endpoint_id: id.into(),
            hostname: id.into(),
            ip: Some(Ipv4Addr::new(10, 100, 0, 2)),
            state: state.into(),
            path: path.map(Into::into),
            rtt_ms: None,
            connected_secs: None,
            last_seen_ms: 0,
            counters: CounterSnapshot::default(),
        }
    }

    fn status(peers: Vec<PeerStatus>) -> DaemonStatus {
        DaemonStatus {
            network_name: "home".into(),
            endpoint_id: "a".repeat(64),
            hostname: "node1".into(),
            local_ip: Ipv4Addr::new(10, 100, 0, 1),
            subnet: DEFAULT_SUBNET.parse().unwrap(),
            tun: None,
            home_relays: vec![],
            bound_sockets: vec![],
            direct_addrs: vec![],
            peers,
            security: Default::default(),
            topology: Default::default(),
            federation: Default::default(),
            config_mismatch: None,
        }
    }

    /// Newest first.
    fn kinds(log: &ActivityLog) -> Vec<ActivityKind> {
        log.events.iter().map(|e| e.kind.clone()).collect()
    }

    #[test]
    fn initial_snapshot_records_only_daemon_online() {
        i18n::set_lang(i18n::Lang::En);
        let mut log = ActivityLog::default();
        let s = status(vec![
            peer("laptop", "connected", Some("direct")),
            peer("phone", "disconnected", None),
        ]);
        assert_eq!(log.on_status(None, &s, 1_000), None);
        assert_eq!(
            kinds(&log),
            [ActivityKind::DaemonOnline {
                network: "home".into(),
                connected_peers: 1
            }]
        );
        assert_eq!(log.events[0].at_ms, 1_000);
        assert_eq!(log.events[0].kind.detail().as_deref(), Some("1 peer connected"));
    }

    #[test]
    fn peer_connect_and_disconnect_emit_events_and_toasts() {
        i18n::set_lang(i18n::Lang::En);
        let mut log = ActivityLog::default();
        let s0 = status(vec![peer("laptop", "disconnected", None)]);
        let s1 = status(vec![peer("laptop", "connected", Some("relay:https://r"))]);
        assert_eq!(log.on_status(Some(&s0), &s1, 2_000).as_deref(), Some("Peer laptop connected"));
        assert_eq!(
            kinds(&log),
            [ActivityKind::PeerConnected {
                hostname: "laptop".into(),
                direct: Some(false)
            }]
        );

        let s2 = status(vec![peer("laptop", "disconnected", None)]);
        assert_eq!(
            log.on_status(Some(&s1), &s2, 3_000).as_deref(),
            Some("Peer laptop disconnected")
        );
        assert_eq!(
            log.events[0].kind,
            ActivityKind::PeerDisconnected {
                hostname: "laptop".into()
            }
        );

        // A connected peer vanishing from the status counts as a disconnect.
        let s3 = status(vec![]);
        assert_eq!(log.on_status(Some(&s1), &s3, 4_000).as_deref(), Some("Peer laptop disconnected"));
        // Unchanged state: no events, no toast.
        assert_eq!(log.on_status(Some(&s3), &s3, 5_000), None);
        assert_eq!(log.events.len(), 3);
    }

    #[test]
    fn new_peer_is_discovered_then_connected_with_one_toast() {
        i18n::set_lang(i18n::Lang::En);
        let mut log = ActivityLog::default();
        let s0 = status(vec![]);
        let s1 = status(vec![
            peer("laptop", "connected", Some("direct")),
            peer("phone", "connected", Some("direct")),
        ]);
        assert_eq!(log.on_status(Some(&s0), &s1, 1).as_deref(), Some("Peer laptop connected"));
        assert_eq!(
            kinds(&log),
            [
                ActivityKind::PeerConnected {
                    hostname: "phone".into(),
                    direct: Some(true)
                },
                ActivityKind::PeerDiscovered {
                    hostname: "phone".into()
                },
                ActivityKind::PeerConnected {
                    hostname: "laptop".into(),
                    direct: Some(true)
                },
                ActivityKind::PeerDiscovered {
                    hostname: "laptop".into()
                },
            ]
        );
    }

    #[test]
    fn path_upgrade_and_fallback_without_toast() {
        i18n::set_lang(i18n::Lang::En);
        let mut log = ActivityLog::default();
        let relay = status(vec![peer("laptop", "connected", Some("relay:https://r"))]);
        let direct = status(vec![peer("laptop", "connected", Some("direct:1.2.3.4:5"))]);
        assert_eq!(log.on_status(Some(&relay), &direct, 1), None);
        assert_eq!(log.on_status(Some(&direct), &relay, 2), None);
        assert_eq!(
            kinds(&log),
            [
                ActivityKind::PeerPathChanged {
                    hostname: "laptop".into(),
                    to_direct: false
                },
                ActivityKind::PeerPathChanged {
                    hostname: "laptop".into(),
                    to_direct: true
                },
            ]
        );
        assert_eq!(log.events[1].kind.title(), "laptop switched to a direct path");
        assert_eq!(log.events[1].kind.detail().as_deref(), Some("Relay → Direct"));

        // Unknown path on either side is not a path change.
        let unknown = status(vec![peer("laptop", "connected", None)]);
        log.on_status(Some(&direct), &unknown, 3);
        assert_eq!(log.events.len(), 2);
    }

    #[test]
    fn daemon_offline_only_after_being_online() {
        let mut log = ActivityLog::default();
        log.on_offline(false, 1);
        assert!(log.events.is_empty());
        log.on_offline(true, 2);
        assert_eq!(kinds(&log), [ActivityKind::DaemonOffline]);
    }

    #[test]
    fn unread_counter_and_capacity() {
        let mut log = ActivityLog::default();
        log.push_event(1, ActivityKind::DaemonOffline);
        log.push_event(2, ActivityKind::DaemonOffline);
        assert_eq!(log.unread(), 2);
        log.mark_read();
        assert_eq!(log.unread(), 0);

        for i in 0..(MAX_EVENTS as u64 + 5) {
            log.push_event(10 + i, ActivityKind::DaemonOffline);
        }
        assert_eq!(log.events.len(), MAX_EVENTS);
        assert_eq!(log.unread(), MAX_EVENTS);
        assert_eq!(log.events[0].at_ms, 10 + MAX_EVENTS as u64 + 4);

        log.clear();
        assert!(log.events.is_empty());
        assert_eq!(log.unread(), 0);
    }

    #[test]
    fn filters_and_search_match_localized_text() {
        i18n::set_lang(i18n::Lang::En);
        let kind = ActivityKind::PeerPathChanged {
            hostname: "laptop".into(),
            to_direct: false,
        };
        assert!(ActivityFilter::Paths.matches(kind.category()));
        assert!(!ActivityFilter::Peers.matches(kind.category()));
        assert!(ActivityFilter::All.matches(kind.category()));
        assert!(kind.matches_query("relay"));
        assert!(kind.matches_query("lapt"));
        assert!(!kind.matches_query("phone"));

        i18n::set_lang(i18n::Lang::De);
        assert_eq!(kind.title(), "laptop zurück auf Relay");
        i18n::set_lang(i18n::Lang::En);
    }
}
