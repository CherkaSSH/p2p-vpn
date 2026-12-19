//! Runtime color palettes: theme presets, accent colors and egui visuals.

use std::cell::Cell;

use eframe::egui::{self, Color32, CornerRadius, Stroke};
use serde::{Deserialize, Serialize};

/// Every color the UI paints with. Copy-cheap; read through [`pal`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub flat: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_card_hover: Color32,
    pub bg_card_active: Color32,
    pub bg_input: Color32,
    pub bg_raised: Color32,
    pub bg_raised_hover: Color32,
    pub border_hairline: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_strong: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub sky: Color32,
    pub violet: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub red: Color32,
    pub grid: Color32,
    pub highlight: Color32,
    pub shadow: Color32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Obsidian,
    Nord,
    Mocha,
    HighContrast,
    Daylight,
    Latte,
    Evergreen,
    Sakura,
    Nightwave,
    Business,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 11] = [
        Self::System,
        Self::Obsidian,
        Self::Nord,
        Self::Mocha,
        Self::HighContrast,
        Self::Daylight,
        Self::Latte,
        Self::Evergreen,
        Self::Sakura,
        Self::Nightwave,
        Self::Business,
    ];

    pub(super) fn has_connection_effect(self) -> bool {
        matches!(self, Self::Sakura | Self::Nightwave)
    }

    pub fn label(self) -> &'static str {
        let s = &super::tr().settings;
        match self {
            Self::System => s.theme_system,
            Self::Obsidian => s.theme_obsidian,
            Self::Nord => s.theme_nord,
            Self::Mocha => s.theme_mocha,
            Self::HighContrast => s.theme_high_contrast,
            Self::Daylight => s.theme_daylight,
            Self::Latte => s.theme_latte,
            Self::Evergreen => s.theme_evergreen,
            Self::Sakura => s.theme_sakura,
            Self::Nightwave => s.theme_nightwave,
            Self::Business => s.theme_business,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Auto,
    Blue,
    Violet,
    Green,
    Orange,
    Pink,
    Teal,
}

impl Accent {
    pub const ALL: [Accent; 7] = [
        Self::Auto,
        Self::Blue,
        Self::Violet,
        Self::Green,
        Self::Orange,
        Self::Pink,
        Self::Teal,
    ];

    /// Concrete color for a dark or light base; `None` for [`Accent::Auto`].
    pub fn color(self, dark: bool) -> Option<Color32> {
        let (d, l) = match self {
            Self::Auto => return None,
            Self::Blue => ((76, 141, 255), (37, 99, 235)),
            Self::Violet => ((167, 139, 250), (124, 58, 237)),
            Self::Green => ((52, 211, 153), (5, 150, 105)),
            Self::Orange => ((251, 146, 60), (234, 88, 12)),
            Self::Pink => ((244, 114, 182), (219, 39, 119)),
            Self::Teal => ((45, 212, 191), (13, 148, 136)),
        };
        let (r, g, b) = if dark { d } else { l };
        Some(Color32::from_rgb(r, g, b))
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const OBSIDIAN: Palette = Palette {
    dark: true,
    flat: false,
    bg_canvas: rgb(11, 13, 19),
    bg_sidebar: rgb(15, 18, 26),
    bg_card: rgb(20, 24, 34),
    bg_card_hover: rgb(26, 32, 46),
    bg_card_active: rgb(24, 34, 54),
    bg_input: rgb(13, 16, 23),
    bg_raised: rgb(24, 29, 42),
    bg_raised_hover: rgb(34, 42, 60),
    border_hairline: rgb(34, 41, 58),
    border_strong: rgb(52, 62, 86),
    text_primary: rgb(238, 242, 250),
    text_secondary: rgb(168, 179, 199),
    text_muted: rgb(143, 156, 180),
    text_strong: Color32::WHITE,
    accent: rgb(96, 156, 255),
    on_accent: rgb(10, 19, 34),
    sky: rgb(56, 189, 248),
    violet: rgb(167, 139, 250),
    green: rgb(52, 211, 153),
    amber: rgb(251, 191, 36),
    red: rgb(248, 113, 113),
    grid: rgb(23, 29, 42),
    highlight: Color32::from_rgba_premultiplied(16, 16, 16, 16),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 120),
};

const NORD: Palette = Palette {
    dark: true,
    flat: false,
    bg_canvas: rgb(40, 44, 54),
    bg_sidebar: rgb(46, 52, 64),
    bg_card: rgb(46, 52, 64),
    bg_card_hover: rgb(59, 66, 82),
    bg_card_active: rgb(59, 66, 82),
    bg_input: rgb(36, 40, 50),
    bg_raised: rgb(59, 66, 82),
    bg_raised_hover: rgb(67, 76, 94),
    border_hairline: rgb(59, 66, 82),
    border_strong: rgb(76, 86, 106),
    text_primary: rgb(236, 239, 244),
    text_secondary: rgb(216, 222, 233),
    text_muted: rgb(139, 150, 171),
    text_strong: Color32::WHITE,
    accent: rgb(129, 161, 193),
    on_accent: rgb(12, 14, 20),
    sky: rgb(136, 192, 208),
    violet: rgb(180, 142, 173),
    green: rgb(163, 190, 140),
    amber: rgb(235, 203, 139),
    red: rgb(191, 97, 106),
    grid: rgb(52, 58, 72),
    highlight: Color32::from_rgba_premultiplied(12, 12, 12, 12),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 100),
};

const MOCHA: Palette = Palette {
    dark: true,
    flat: false,
    bg_canvas: rgb(17, 17, 27),
    bg_sidebar: rgb(24, 24, 37),
    bg_card: rgb(30, 30, 46),
    bg_card_hover: rgb(36, 36, 54),
    bg_card_active: rgb(40, 42, 62),
    bg_input: rgb(24, 24, 37),
    bg_raised: rgb(49, 50, 68),
    bg_raised_hover: rgb(69, 71, 90),
    border_hairline: rgb(49, 50, 68),
    border_strong: rgb(69, 71, 90),
    text_primary: rgb(205, 214, 244),
    text_secondary: rgb(166, 173, 200),
    text_muted: rgb(127, 132, 156),
    text_strong: rgb(235, 240, 255),
    accent: rgb(137, 180, 250),
    on_accent: rgb(17, 17, 27),
    sky: rgb(137, 220, 235),
    violet: rgb(203, 166, 247),
    green: rgb(166, 227, 161),
    amber: rgb(249, 226, 175),
    red: rgb(243, 139, 168),
    grid: rgb(36, 36, 54),
    highlight: Color32::from_rgba_premultiplied(12, 12, 12, 12),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 120),
};

const HIGH_CONTRAST: Palette = Palette {
    dark: true,
    flat: false,
    bg_canvas: rgb(0, 0, 0),
    bg_sidebar: rgb(8, 8, 8),
    bg_card: rgb(14, 14, 16),
    bg_card_hover: rgb(30, 30, 34),
    bg_card_active: rgb(24, 32, 48),
    bg_input: rgb(0, 0, 0),
    bg_raised: rgb(24, 24, 28),
    bg_raised_hover: rgb(44, 44, 50),
    border_hairline: rgb(90, 90, 100),
    border_strong: rgb(170, 170, 180),
    text_primary: Color32::WHITE,
    text_secondary: rgb(225, 225, 230),
    text_muted: rgb(180, 180, 190),
    text_strong: Color32::WHITE,
    accent: rgb(77, 166, 255),
    on_accent: rgb(0, 0, 0),
    sky: rgb(0, 210, 255),
    violet: rgb(200, 160, 255),
    green: rgb(0, 255, 140),
    amber: rgb(255, 210, 0),
    red: rgb(255, 90, 90),
    grid: rgb(40, 40, 46),
    highlight: Color32::TRANSPARENT,
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 160),
};

const DAYLIGHT: Palette = Palette {
    dark: false,
    flat: false,
    bg_canvas: rgb(243, 245, 249),
    bg_sidebar: rgb(236, 239, 245),
    bg_card: rgb(255, 255, 255),
    bg_card_hover: rgb(245, 247, 251),
    bg_card_active: rgb(232, 240, 254),
    bg_input: rgb(248, 249, 252),
    bg_raised: rgb(243, 245, 249),
    bg_raised_hover: rgb(233, 237, 244),
    border_hairline: rgb(225, 229, 237),
    border_strong: rgb(198, 205, 218),
    text_primary: rgb(17, 24, 39),
    text_secondary: rgb(75, 85, 99),
    text_muted: rgb(87, 98, 116),
    text_strong: rgb(3, 7, 18),
    accent: rgb(37, 99, 235),
    on_accent: Color32::WHITE,
    sky: rgb(2, 132, 199),
    violet: rgb(124, 58, 237),
    green: rgb(5, 150, 105),
    amber: rgb(217, 119, 6),
    red: rgb(220, 38, 38),
    grid: rgb(236, 239, 244),
    highlight: Color32::TRANSPARENT,
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 28),
};

const LATTE: Palette = Palette {
    dark: false,
    flat: false,
    bg_canvas: rgb(239, 241, 245),
    bg_sidebar: rgb(230, 233, 239),
    bg_card: rgb(249, 250, 252),
    bg_card_hover: rgb(238, 240, 245),
    bg_card_active: rgb(228, 234, 250),
    bg_input: rgb(243, 244, 248),
    bg_raised: rgb(236, 238, 243),
    bg_raised_hover: rgb(220, 224, 232),
    border_hairline: rgb(204, 208, 218),
    border_strong: rgb(188, 192, 204),
    text_primary: rgb(76, 79, 105),
    text_secondary: rgb(92, 95, 119),
    text_muted: rgb(90, 93, 113),
    text_strong: rgb(48, 50, 70),
    accent: rgb(30, 102, 245),
    on_accent: Color32::WHITE,
    sky: rgb(4, 165, 229),
    violet: rgb(136, 57, 239),
    green: rgb(64, 160, 43),
    amber: rgb(223, 142, 29),
    red: rgb(210, 15, 57),
    grid: rgb(230, 233, 239),
    highlight: Color32::TRANSPARENT,
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 24),
};

const EVERGREEN: Palette = Palette {
    bg_canvas: rgb(12, 25, 23),
    bg_sidebar: rgb(16, 33, 30),
    bg_card: rgb(22, 42, 38),
    bg_card_hover: rgb(28, 52, 46),
    bg_card_active: rgb(33, 65, 53),
    bg_input: rgb(13, 30, 26),
    bg_raised: rgb(31, 55, 49),
    bg_raised_hover: rgb(40, 67, 59),
    border_hairline: rgb(43, 69, 61),
    border_strong: rgb(77, 109, 96),
    text_primary: rgb(232, 247, 235),
    text_secondary: rgb(184, 209, 195),
    text_muted: rgb(156, 185, 171),
    accent: rgb(147, 234, 178),
    on_accent: rgb(9, 41, 28),
    sky: rgb(105, 212, 225),
    violet: rgb(196, 180, 246),
    green: rgb(175, 226, 112),
    amber: rgb(251, 196, 110),
    red: rgb(255, 142, 128),
    grid: rgb(33, 54, 48),
    ..OBSIDIAN
};

const SAKURA: Palette = Palette {
    bg_canvas: rgb(255, 245, 245),
    bg_sidebar: rgb(251, 231, 236),
    bg_card: rgb(255, 252, 249),
    bg_card_hover: rgb(255, 241, 242),
    bg_card_active: rgb(252, 223, 233),
    bg_input: rgb(255, 247, 245),
    bg_raised: rgb(251, 236, 238),
    bg_raised_hover: rgb(246, 220, 228),
    border_hairline: rgb(236, 211, 218),
    border_strong: rgb(200, 156, 173),
    text_primary: rgb(62, 33, 52),
    text_secondary: rgb(100, 64, 82),
    text_muted: rgb(120, 81, 99),
    text_strong: rgb(48, 16, 38),
    accent: rgb(166, 35, 91),
    sky: rgb(24, 96, 142),
    violet: rgb(116, 62, 157),
    green: rgb(12, 100, 79),
    amber: rgb(140, 70, 9),
    red: rgb(177, 32, 38),
    grid: rgb(245, 224, 230),
    ..DAYLIGHT
};

const NIGHTWAVE: Palette = Palette {
    bg_canvas: rgb(16, 15, 40),
    bg_sidebar: rgb(22, 22, 53),
    bg_card: rgb(30, 29, 66),
    bg_card_hover: rgb(39, 38, 81),
    bg_card_active: rgb(43, 59, 96),
    bg_input: rgb(19, 18, 46),
    bg_raised: rgb(42, 40, 83),
    bg_raised_hover: rgb(54, 53, 102),
    border_hairline: rgb(61, 58, 106),
    border_strong: rgb(99, 95, 155),
    text_primary: rgb(238, 238, 255),
    text_secondary: rgb(200, 198, 237),
    text_muted: rgb(171, 169, 213),
    accent: rgb(118, 228, 255),
    on_accent: rgb(15, 22, 56),
    sky: rgb(133, 186, 255),
    violet: rgb(206, 163, 255),
    green: rgb(96, 235, 187),
    amber: rgb(255, 199, 110),
    red: rgb(255, 137, 171),
    grid: rgb(46, 44, 87),
    ..OBSIDIAN
};

const BUSINESS_LIGHT: Palette = Palette {
    flat: true,
    bg_canvas: rgb(242, 245, 248),
    bg_sidebar: rgb(231, 236, 242),
    bg_card_hover: rgb(240, 244, 249),
    bg_card_active: rgb(220, 232, 245),
    bg_input: rgb(250, 251, 253),
    bg_raised: rgb(237, 241, 246),
    bg_raised_hover: rgb(224, 232, 240),
    border_hairline: rgb(201, 210, 221),
    border_strong: rgb(145, 161, 181),
    text_primary: rgb(25, 40, 59),
    text_secondary: rgb(58, 74, 94),
    text_muted: rgb(78, 95, 115),
    accent: rgb(25, 76, 134),
    sky: rgb(14, 92, 130),
    violet: rgb(85, 67, 137),
    green: rgb(13, 102, 69),
    amber: rgb(131, 73, 4),
    red: rgb(166, 34, 43),
    grid: rgb(226, 232, 239),
    ..DAYLIGHT
};

const BUSINESS_DARK: Palette = Palette {
    flat: true,
    bg_canvas: rgb(20, 26, 34),
    bg_sidebar: rgb(26, 33, 43),
    bg_card: rgb(33, 41, 52),
    bg_card_hover: rgb(40, 50, 63),
    bg_card_active: rgb(45, 65, 88),
    bg_input: rgb(23, 30, 40),
    bg_raised: rgb(42, 53, 66),
    bg_raised_hover: rgb(53, 66, 82),
    border_hairline: rgb(60, 74, 91),
    border_strong: rgb(95, 113, 134),
    text_primary: rgb(239, 244, 249),
    text_secondary: rgb(192, 204, 219),
    text_muted: rgb(165, 181, 200),
    accent: rgb(152, 196, 245),
    sky: rgb(131, 199, 223),
    violet: rgb(185, 172, 233),
    green: rgb(110, 211, 169),
    amber: rgb(238, 190, 113),
    red: rgb(252, 143, 143),
    grid: rgb(46, 57, 70),
    highlight: Color32::TRANSPARENT,
    ..OBSIDIAN
};

impl Palette {
    pub(super) fn corners(&self, radius: u8) -> CornerRadius {
        CornerRadius::same(if self.flat { 4 } else { radius })
    }
}

fn base(choice: ThemeChoice, system_dark: bool) -> Palette {
    match choice {
        ThemeChoice::System if system_dark => OBSIDIAN,
        ThemeChoice::System => DAYLIGHT,
        ThemeChoice::Obsidian => OBSIDIAN,
        ThemeChoice::Nord => NORD,
        ThemeChoice::Mocha => MOCHA,
        ThemeChoice::HighContrast => HIGH_CONTRAST,
        ThemeChoice::Daylight => DAYLIGHT,
        ThemeChoice::Latte => LATTE,
        ThemeChoice::Evergreen => EVERGREEN,
        ThemeChoice::Sakura => SAKURA,
        ThemeChoice::Nightwave => NIGHTWAVE,
        ThemeChoice::Business if system_dark => BUSINESS_DARK,
        ThemeChoice::Business => BUSINESS_LIGHT,
    }
}

/// System and Business track the desktop's light/dark preference.
pub fn palette(choice: ThemeChoice, accent: Accent, system_dark: bool) -> Palette {
    let mut p = base(choice, system_dark);
    if let Some(a) = accent.color(p.dark) {
        p.accent = a;
        p.on_accent = if luminance(a) > 0.55 {
            rgb(12, 14, 20)
        } else {
            Color32::WHITE
        };
        p.bg_card_active = mix(p.bg_card, a, if p.dark { 0.14 } else { 0.10 });
    }
    p
}

fn luminance(c: Color32) -> f32 {
    (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0
}

thread_local! {
    static CURRENT: Cell<Palette> = const { Cell::new(OBSIDIAN) };
}

/// The palette of the frame being painted.
pub fn pal() -> Palette {
    CURRENT.with(Cell::get)
}

pub fn set_current(p: Palette) {
    CURRENT.with(|c| c.set(p));
}

/// `c` with straight alpha `a`.
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Linear blend from `a` to `b` (opaque colors).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Installs egui visuals and spacing matching `p`, pinning egui's dark/light mode to it.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.bg_canvas;
    v.window_fill = p.bg_card;
    v.window_corner_radius = p.corners(10);
    v.window_shadow.color = p.shadow;
    v.popup_shadow.color = p.shadow;
    v.warn_fg_color = p.amber;
    v.error_fg_color = p.red;
    v.window_stroke = Stroke::new(1.0, p.border_hairline);
    v.extreme_bg_color = p.bg_input;
    v.faint_bg_color = p.bg_card_hover;
    v.override_text_color = Some(p.text_primary);
    v.weak_text_color = Some(p.text_muted);
    v.menu_corner_radius = p.corners(7);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = alpha(p.accent, 58);
    v.selection.stroke = Stroke::new(1.0, p.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg_card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_hairline);
    w.noninteractive.corner_radius = p.corners(8);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    for (state, fill, stroke, fg) in [
        (&mut w.inactive, p.bg_raised, p.border_hairline, p.text_primary),
        (&mut w.hovered, p.bg_raised_hover, p.border_strong, p.text_strong),
        (
            &mut w.active,
            mix(p.bg_raised_hover, p.accent, 0.25),
            p.accent,
            p.text_strong,
        ),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.corner_radius = p.corners(7);
        state.fg_stroke = Stroke::new(1.0, fg);
    }
    w.open = w.active;
    let theme = if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |style| {
        style.visuals = v;
        style.spacing.item_spacing = egui::Vec2::new(8.0, 8.0);
        style.spacing.button_padding = egui::Vec2::new(12.0, 6.0);
        style.spacing.text_edit_width = 280.0;
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 6.0,
            ..egui::style::ScrollStyle::thin()
        };
    });
}
