//! TrueColor palette adapter and GUI-matched visual primitives for the TUI.

use eframe::egui::Color32;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Padding},
};

use crate::ui::theme::{self, Accent, Palette, ThemeChoice};

#[inline]
pub(super) fn rgb(c: Color32) -> Color {
    Color::Rgb(c.r(), c.g(), c.b())
}

/// Blends `fg` onto `bg` (`t` in 0.0..=1.0) and returns a TrueColor `Color::Rgb`.
#[inline]
pub(super) fn mix(bg: Color32, fg: Color32, t: f32) -> Color {
    rgb(theme::mix(bg, fg, t))
}

/// Keeps semantic accent/status text readable on pale light themes (`Daylight`, `Latte`).
#[inline]
pub(super) fn legible(c: Color32, p: &Palette) -> Color {
    if p.dark {
        rgb(c)
    } else {
        mix(c, p.text_strong, 0.28)
    }
}

/// Convenience wrapper around [`Palette`] providing pre-converted `ratatui::style::Color`s.
#[derive(Clone, Copy, Debug)]
pub(super) struct TuiPalette {
    pub(super) raw: Palette,
    pub(super) dark: bool,
    pub(super) bg_canvas: Color,
    pub(super) bg_sidebar: Color,
    pub(super) bg_card: Color,
    pub(super) bg_card_active: Color,
    pub(super) bg_input: Color,
    pub(super) bg_raised: Color,
    pub(super) border_hairline: Color,
    pub(super) border_strong: Color,
    pub(super) text_primary: Color,
    pub(super) text_secondary: Color,
    pub(super) text_muted: Color,
    pub(super) text_strong: Color,
    pub(super) accent: Color,
    pub(super) on_accent: Color,
    pub(super) sky: Color,
    pub(super) violet: Color,
    pub(super) green: Color,
    pub(super) amber: Color,
    pub(super) red: Color,
    pub(super) grid: Color,
}

impl TuiPalette {
    pub(super) fn from_choice(choice: ThemeChoice, accent: Accent) -> Self {
        // Terminal sessions default to dark for `ThemeChoice::System`.
        let p = theme::palette(choice, accent, true);
        Self::from_palette(p)
    }

    pub(super) fn from_palette(p: Palette) -> Self {
        Self {
            raw: p,
            dark: p.dark,
            bg_canvas: rgb(p.bg_canvas),
            bg_sidebar: rgb(p.bg_sidebar),
            bg_card: rgb(p.bg_card),
            bg_card_active: rgb(p.bg_card_active),
            bg_input: rgb(p.bg_input),
            bg_raised: rgb(p.bg_raised),
            border_hairline: rgb(p.border_hairline),
            border_strong: rgb(p.border_strong),
            text_primary: rgb(p.text_primary),
            text_secondary: rgb(p.text_secondary),
            text_muted: rgb(p.text_muted),
            text_strong: rgb(p.text_strong),
            accent: rgb(p.accent),
            on_accent: rgb(p.on_accent),
            sky: rgb(p.sky),
            violet: rgb(p.violet),
            green: rgb(p.green),
            amber: rgb(p.amber),
            red: rgb(p.red),
            grid: rgb(p.grid),
        }
    }

    pub(super) fn base_style(&self) -> Style {
        Style::default().bg(self.bg_canvas).fg(self.text_primary)
    }

    pub(super) fn card_style(&self) -> Style {
        Style::default().bg(self.bg_card).fg(self.text_primary)
    }

    fn border_type(&self) -> BorderType {
        if self.raw.flat {
            BorderType::Plain
        } else {
            BorderType::Rounded
        }
    }

    /// Surface card matching the desktop GUI.
    pub(super) fn card_block<'a>(&self, title: impl Into<Line<'a>>) -> Block<'a> {
        Block::default()
            .borders(Borders::ALL)
            .border_type(self.border_type())
            .border_style(Style::default().fg(self.border_hairline).bg(self.bg_card))
            .style(self.card_style())
            .padding(Padding::horizontal(1))
            .title(title)
    }

    /// Rounded KPI card with a small colored accent notch (`━━`) on the top edge, matching GUI cards.
    pub(super) fn kpi_block<'a>(&self, title: &'a str, tone: Color32) -> Block<'a> {
        let title_line = Line::from(vec![
            Span::styled(if self.raw.flat { " " } else { " ━━ " }, Style::default().fg(rgb(tone))),
            Span::styled(
                title.to_uppercase(),
                Style::default()
                    .fg(self.text_muted)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
        ]);
        self.card_block(title_line)
    }

    /// Modal dialog card with stronger border.
    pub(super) fn modal_block<'a>(&self, title: impl Into<Line<'a>>) -> Block<'a> {
        Block::default()
            .borders(Borders::ALL)
            .border_type(self.border_type())
            .border_style(Style::default().fg(self.border_strong).bg(self.bg_card))
            .style(self.card_style())
            .padding(Padding::new(2, 2, 1, 1))
            .title(title)
    }

    /// Subtle tinted status/category pill matching GUI `status_pill`.
    pub(super) fn pill<'a>(&self, text: impl Into<String>, tone: Color32) -> Span<'a> {
        let bg = mix(self.raw.bg_card, tone, if self.dark { 0.22 } else { 0.14 });
        let fg = legible(tone, &self.raw);
        Span::styled(
            format!(" {} ", text.into()),
            Style::default()
                .bg(bg)
                .fg(fg)
                .add_modifier(Modifier::BOLD),
        )
    }

    /// Subtle neutral badge (counts, secondary tags).
    pub(super) fn badge<'a>(&self, text: impl Into<String>, selected: bool) -> Span<'a> {
        let (bg, fg) = if selected {
            (
                mix(self.raw.bg_sidebar, self.raw.accent, if self.dark { 0.30 } else { 0.20 }),
                legible(self.raw.accent, &self.raw),
            )
        } else {
            (self.bg_raised, self.text_muted)
        };
        Span::styled(
            format!(" {} ", text.into()),
            Style::default().bg(bg).fg(fg),
        )
    }

    /// Small keycap badge (`[R]`, `[Enter]`) used in hints and shortcuts modal.
    pub(super) fn keycap<'a>(&self, key: &'a str) -> Span<'a> {
        Span::styled(
            format!(" {key} "),
            Style::default()
                .bg(self.bg_raised)
                .fg(self.text_primary)
                .add_modifier(Modifier::BOLD),
        )
    }

    /// Primary accent action button span.
    pub(super) fn primary_btn<'a>(&self, label: impl Into<String>) -> Span<'a> {
        Span::styled(
            format!(" {} ", label.into()),
            Style::default()
                .bg(self.accent)
                .fg(self.on_accent)
                .add_modifier(Modifier::BOLD),
        )
    }

    /// Secondary subtle action button span.
    pub(super) fn secondary_btn<'a>(&self, label: impl Into<String>) -> Span<'a> {
        Span::styled(
            format!(" {} ", label.into()),
            Style::default().bg(self.bg_raised).fg(self.text_primary),
        )
    }

    /// Danger action button span.
    pub(super) fn danger_btn<'a>(&self, label: impl Into<String>) -> Span<'a> {
        let bg = mix(self.raw.bg_card, self.raw.red, if self.dark { 0.24 } else { 0.15 });
        let fg = legible(self.raw.red, &self.raw);
        Span::styled(
            format!(" {} ", label.into()),
            Style::default()
                .bg(bg)
                .fg(fg)
                .add_modifier(Modifier::BOLD),
        )
    }

    /// Tinted banner background (amber warning / green valid / red error).
    pub(super) fn tint_bg(&self, tone: Color32) -> Color {
        mix(self.raw.bg_card, tone, if self.dark { 0.16 } else { 0.10 })
    }
}

/// Computes a centered rectangle of `(width, height)` clamped to `area`.
pub(super) fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width.saturating_sub(2)).max(1);
    let h = height.min(area.height.saturating_sub(2)).max(1);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}
