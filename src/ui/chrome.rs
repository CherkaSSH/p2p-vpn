//! Cross-platform window chrome: unified 38 px top bar geometry with
//! native macOS traffic lights (`fullsize_content_view`) and concentric
//! 6 px top-right controls on Windows (and optional Linux CSD).

use eframe::egui::{self, CornerRadius, Frame, Id, Margin, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind, Vec2, ViewportCommand};

use super::theme::{self, pal};

/// Shared top chrome band height across macOS, Windows, and Linux Integrated.
pub(super) const CHROME_BAR_H: f32 = 38.0;
/// Window corner radius used for concentric button-inset math (`12 = 6 + 6`).
#[cfg(test)]
const WINDOW_CORNER_R: f32 = 12.0;
pub(super) const BTN_SIZE: f32 = 26.0;
/// Corner radius of each caption button (`BTN_RADIUS + BTN_INSET == WINDOW_CORNER_R`).
pub(super) const BTN_RADIUS: f32 = 6.0;
/// Equal top, right, and bottom inset (`6 + 26 + 6 == 38`).
pub(super) const BTN_INSET: f32 = 6.0;
/// Horizontal gap between adjacent caption buttons.
pub(super) const BTN_GAP: f32 = 4.0;
/// Invisible outer resize-handle thickness when using borderless chrome.
const RESIZE_BORDER: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChromeMode {
    /// OS / compositor window decorations (default on Linux).
    Native,
    /// Native macOS traffic lights embedded in the 38 px top band of the sidebar.
    MacFullsize,
    /// Borderless window with concentric 26×26 px top-right controls (Windows / optional Linux CSD).
    IntegratedRight,
}

pub(super) fn detect_chrome_mode() -> ChromeMode {
    #[cfg(target_os = "macos")]
    {
        ChromeMode::MacFullsize
    }
    #[cfg(target_os = "windows")]
    {
        ChromeMode::IntegratedRight
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        ChromeMode::Native
    }
}

/// Applies platform-appropriate viewport decoration flags before launching `eframe`.
pub(super) fn configure_viewport(vb: egui::ViewportBuilder) -> egui::ViewportBuilder {
    match detect_chrome_mode() {
        ChromeMode::MacFullsize => vb
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ChromeMode::IntegratedRight => vb.with_decorations(false),
        ChromeMode::Native => vb,
    }
}

/// Top inner margin for the left sidebar (`38 px` on macOS for native traffic lights,
/// collapsing back to `16 px` in fullscreen or on Windows/Linux).
pub(super) fn sidebar_top_margin(ctx: &egui::Context, mode: ChromeMode) -> i8 {
    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if mode == ChromeMode::MacFullsize && !fullscreen {
        CHROME_BAR_H as i8
    } else {
        16
    }
}

/// Top inner margin for the main content panel (`8 px` below the 38 px chrome bar so
/// `Overview` starts at `y = 46 px`, or `18 px` when using native OS titlebars).
pub(super) fn content_top_margin(ctx: &egui::Context, mode: ChromeMode) -> i8 {
    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    match mode {
        ChromeMode::Native => 18,
        ChromeMode::MacFullsize | ChromeMode::IntegratedRight if fullscreen => 18,
        ChromeMode::MacFullsize | ChromeMode::IntegratedRight => 8,
    }
}

/// Computed visual & hit rectangles for the 3 right-aligned caption buttons inside `bar_rect`.
#[derive(Clone, Copy, Debug)]
struct CaptionRects {
    min_vis: Rect,
    max_vis: Rect,
    close_vis: Rect,
    close_hit: Rect,
    cluster_left: f32,
}

fn layout_right_captions(bar_rect: Rect) -> CaptionRects {
    let top = bar_rect.top() + BTN_INSET;
    let close_left = bar_rect.right() - BTN_INSET - BTN_SIZE;
    let max_left = close_left - BTN_GAP - BTN_SIZE;
    let min_left = max_left - BTN_GAP - BTN_SIZE;

    let min_vis = Rect::from_min_size(Pos2::new(min_left, top), Vec2::splat(BTN_SIZE));
    let max_vis = Rect::from_min_size(Pos2::new(max_left, top), Vec2::splat(BTN_SIZE));
    let close_vis = Rect::from_min_size(Pos2::new(close_left, top), Vec2::splat(BTN_SIZE));
    // Extend Close hit target all the way to the top-right corner for Fitts's Law.
    let close_hit = Rect::from_min_max(
        Pos2::new(close_left, bar_rect.top()),
        Pos2::new(bar_rect.right(), close_vis.bottom()),
    );
    CaptionRects {
        min_vis,
        max_vis,
        close_vis,
        close_hit,
        cluster_left: min_left,
    }
}

/// Renders the integrated top drag/caption bar (if enabled for the current OS) and
/// borderless edge-resize handles. Returns `true` if the Close button was clicked.
pub(super) fn show_titlebar(ui: &mut egui::Ui, mode: ChromeMode) -> bool {
    let ctx = ui.ctx().clone();
    let (fullscreen, maximized, focused) = ctx.input(|i| {
        let vp = i.viewport();
        (
            vp.fullscreen.unwrap_or(false),
            vp.maximized.unwrap_or(false),
            vp.focused.unwrap_or(true),
        )
    });

    if mode == ChromeMode::Native || fullscreen {
        return false;
    }

    if mode == ChromeMode::IntegratedRight && !maximized {
        handle_borderless_resize(&ctx);
    }

    let mut close_clicked = false;
    let p = pal();
    egui::Panel::top("chrome_bar")
        .exact_size(CHROME_BAR_H)
        .frame(Frame::new().fill(p.bg_canvas).inner_margin(Margin::ZERO))
        .show(ui, |ui| {
            let bar_rect = ui.max_rect();
            match mode {
                ChromeMode::MacFullsize => {
                    handle_drag_region(ui, bar_rect, maximized);
                }
                ChromeMode::IntegratedRight => {
                    let rects = layout_right_captions(bar_rect);
                    let drag_rect = Rect::from_min_max(
                        bar_rect.min,
                        Pos2::new((rects.cluster_left - BTN_GAP).max(bar_rect.left()), bar_rect.bottom()),
                    );
                    handle_drag_region(ui, drag_rect, maximized);

                    let base_glyph = if focused {
                        p.text_muted
                    } else {
                        theme::alpha(p.text_muted, 130)
                    };

                    // Minimize
                    let min_resp = ui
                        .interact(rects.min_vis, Id::unique("chrome_btn_min"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if min_resp.hovered() {
                        ui.painter().rect_filled(
                            rects.min_vis,
                            CornerRadius::same(BTN_RADIUS as u8),
                            p.bg_raised_hover,
                        );
                    }
                    let c = rects.min_vis.center();
                    let stroke = Stroke::new(1.4, if min_resp.hovered() { p.text_primary } else { base_glyph });
                    ui.painter()
                        .line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], stroke);
                    if min_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }

                    // Maximize / Restore
                    let max_resp = ui
                        .interact(rects.max_vis, Id::unique("chrome_btn_max"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if max_resp.hovered() {
                        ui.painter().rect_filled(
                            rects.max_vis,
                            CornerRadius::same(BTN_RADIUS as u8),
                            p.bg_raised_hover,
                        );
                    }
                    let c = rects.max_vis.center();
                    let stroke = Stroke::new(1.3, if max_resp.hovered() { p.text_primary } else { base_glyph });
                    if maximized {
                        let back = Rect::from_center_size(c + Vec2::new(1.5, -1.5), Vec2::splat(7.5));
                        let front = Rect::from_center_size(c + Vec2::new(-1.5, 1.5), Vec2::splat(7.5));
                        ui.painter().rect_stroke(back, CornerRadius::same(1), stroke, StrokeKind::Inside);
                        ui.painter().rect_filled(front, CornerRadius::same(1), if max_resp.hovered() { p.bg_raised_hover } else { p.bg_canvas });
                        ui.painter().rect_stroke(front, CornerRadius::same(1), stroke, StrokeKind::Inside);
                    } else {
                        let box_r = Rect::from_center_size(c, Vec2::splat(9.0));
                        ui.painter().rect_stroke(box_r, CornerRadius::same(1), stroke, StrokeKind::Inside);
                    }
                    if max_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }

                    // Close (concentric visual pill + corner-extended hit box)
                    let close_resp = ui
                        .interact(rects.close_hit, Id::unique("chrome_btn_close"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if close_resp.hovered() {
                        ui.painter().rect_filled(
                            rects.close_vis,
                            CornerRadius::same(BTN_RADIUS as u8),
                            theme::alpha(p.red, if p.dark { 42 } else { 32 }),
                        );
                        ui.painter().rect_stroke(
                            rects.close_vis,
                            CornerRadius::same(BTN_RADIUS as u8),
                            Stroke::new(1.0, theme::alpha(p.red, 160)),
                            StrokeKind::Inside,
                        );
                    }
                    let c = rects.close_vis.center();
                    let stroke = Stroke::new(1.5, if close_resp.hovered() { p.red } else { base_glyph });
                    ui.painter().line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], stroke);
                    ui.painter().line_segment([c + Vec2::new(4.0, -4.0), c + Vec2::new(-4.0, 4.0)], stroke);
                    if close_resp.clicked() {
                        close_clicked = true;
                    }
                }
                ChromeMode::Native => {}
            }
        });
    close_clicked
}

fn handle_drag_region(ui: &mut egui::Ui, rect: Rect, maximized: bool) {
    let resp = ui.interact(rect, Id::unique("chrome_drag_region"), Sense::click_and_drag());
    if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if resp.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
}

/// Returns the resize direction for `pos` on a borderless window of `rect`,
/// excluding the top-right caption button cluster so Fitts's Law corner clicks
/// on Close/Max/Min are never hijacked as a window resize.
fn borderless_resize_dir(rect: Rect, pos: Pos2) -> Option<ResizeDirection> {
    let bar_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), CHROME_BAR_H));
    let captions = layout_right_captions(bar_rect);
    let caption_zone = Rect::from_min_max(
        Pos2::new(captions.cluster_left, bar_rect.top()),
        Pos2::new(bar_rect.right(), bar_rect.bottom()),
    );
    if caption_zone.contains(pos) {
        return None;
    }
    let left = pos.x - rect.left() <= RESIZE_BORDER;
    let right = rect.right() - pos.x <= RESIZE_BORDER;
    let top = pos.y - rect.top() <= RESIZE_BORDER;
    let bottom = rect.bottom() - pos.y <= RESIZE_BORDER;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (_, true, true, _) => Some(ResizeDirection::NorthEast),
        (true, _, _, true) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, _, _, _) => Some(ResizeDirection::West),
        (_, true, _, _) => Some(ResizeDirection::East),
        (_, _, true, _) => Some(ResizeDirection::North),
        (_, _, _, true) => Some(ResizeDirection::South),
        _ => None,
    }
}

/// Invisible 6 px outer border resize handles for borderless windows.
fn handle_borderless_resize(ctx: &egui::Context) {
    let rect = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(dir) = borderless_resize_dir(rect, pos) else {
        return;
    };
    let cursor = match dir {
        ResizeDirection::North | ResizeDirection::South => egui::CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => egui::CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concentric_corner_and_bar_proportions_hold() {
        assert_eq!(BTN_INSET + BTN_SIZE + BTN_INSET, CHROME_BAR_H);
        assert_eq!(BTN_RADIUS + BTN_INSET, WINDOW_CORNER_R);
        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, CHROME_BAR_H));
        let r = layout_right_captions(bar);
        assert_eq!(r.min_vis.center().y, CHROME_BAR_H * 0.5);
        assert_eq!(r.max_vis.center().y, CHROME_BAR_H * 0.5);
        assert_eq!(r.close_vis.center().y, CHROME_BAR_H * 0.5);
        assert!(r.min_vis.right() < r.max_vis.left());
        assert!(r.max_vis.right() < r.close_vis.left());
        // Close hit-box extends flush to top-right window corner.
        assert_eq!(r.close_hit.top(), bar.top());
        assert_eq!(r.close_hit.right(), bar.right());
    }

    #[test]
    fn top_right_close_corner_is_not_hijacked_by_borderless_resize() {
        let win = Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 640.0));
        // Slamming the pointer into the exact top-right pixel must click Close, not resize.
        assert_eq!(borderless_resize_dir(win, Pos2::new(959.0, 1.0)), None);
        assert_eq!(borderless_resize_dir(win, Pos2::new(930.0, 2.0)), None);
        // Other corners & edges still resize normally.
        assert_eq!(
            borderless_resize_dir(win, Pos2::new(2.0, 2.0)),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            borderless_resize_dir(win, Pos2::new(958.0, 638.0)),
            Some(ResizeDirection::SouthEast)
        );
        assert_eq!(
            borderless_resize_dir(win, Pos2::new(400.0, 2.0)),
            Some(ResizeDirection::North)
        );
    }
}
