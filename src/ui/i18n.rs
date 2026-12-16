//! Typed UI string tables.
//!
//! Every feature owns a sub-table in `i18n/<feature>.rs` holding one `const` per
//! language, so a missing translation is a compile error rather than a blank label.
//! Templates use `{}` placeholders filled in order by [`fill`]; counts go through [`Plural`].

use std::{cell::Cell, fmt::Display};

use serde::{Deserialize, Serialize};

mod activity;
mod app;
mod common;
mod dashboard;
mod federation;
mod forms;
mod peers;
mod security;
mod settings;
mod tui;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    En,
    Ru,
    Uk,
    De,
    Es,
    Fr,
    Zh,
}

impl Lang {
    pub const ALL: [Lang; 7] = [
        Self::En,
        Self::Ru,
        Self::Uk,
        Self::De,
        Self::Es,
        Self::Fr,
        Self::Zh,
    ];

    /// The language's own name, shown in the picker regardless of the active language.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
            Self::Uk => "Українська",
            Self::De => "Deutsch",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::Zh => "简体中文",
        }
    }

    /// Whether rendering needs a CJK fallback font.
    pub fn needs_cjk(self) -> bool {
        matches!(self, Self::Zh)
    }

    /// Picks the language from `LC_ALL` / `LC_MESSAGES` / `LANG`, defaulting to English.
    pub fn from_env() -> Self {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty())
            .map_or(Self::En, |v| Self::from_locale(&v))
    }

    fn from_locale(locale: &str) -> Self {
        let code = locale
            .split(['_', '.', '@', '-'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match code.as_str() {
            "ru" => Self::Ru,
            "uk" => Self::Uk,
            "de" => Self::De,
            "es" => Self::Es,
            "fr" => Self::Fr,
            "zh" => Self::Zh,
            _ => Self::En,
        }
    }

    fn strings(self) -> &'static Strings {
        match self {
            Self::En => &EN,
            Self::Ru => &RU,
            Self::Uk => &UK,
            Self::De => &DE,
            Self::Es => &ES,
            Self::Fr => &FR,
            Self::Zh => &ZH,
        }
    }
}

/// All UI strings for one language.
pub struct Strings {
    pub common: common::Common,
    pub app: app::App,
    pub dashboard: dashboard::Dashboard,
    pub forms: forms::Forms,
    pub peers: peers::Peers,
    pub security: security::Security,
    pub federation: federation::Federation,
    pub activity: activity::Activity,
    pub settings: settings::Settings,
    pub tui: tui::Tui,
}

macro_rules! table {
    ($name:ident) => {
        static $name: Strings = Strings {
            common: common::$name,
            app: app::$name,
            dashboard: dashboard::$name,
            forms: forms::$name,
            peers: peers::$name,
            security: security::$name,
            federation: federation::$name,
            activity: activity::$name,
            settings: settings::$name,
            tui: tui::$name,
        };
    };
}
table!(EN);
table!(RU);
table!(UK);
table!(DE);
table!(ES);
table!(FR);
table!(ZH);

thread_local! {
    static CURRENT: Cell<Lang> = const { Cell::new(Lang::En) };
}

/// The language of the frame being built.
pub fn lang() -> Lang {
    CURRENT.with(Cell::get)
}

pub fn set_lang(l: Lang) {
    CURRENT.with(|c| c.set(l));
}

/// Strings for the active language.
pub fn tr() -> &'static Strings {
    lang().strings()
}

/// Replaces each `{}` in `tpl` with the next argument, in order.
pub fn fill(tpl: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(tpl.len() + 16 * args.len());
    let mut args = args.iter();
    let mut rest = tpl;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = args.next() {
            let _ = write!(out, "{a}");
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// Count-dependent forms; each may contain one `{}` for the number.
///
/// `one` is used for 1 (and 0 in French), `few` for Slavic 2–4 endings, `many` otherwise.
/// Languages without the distinction repeat the same text.
#[derive(Clone, Copy, Debug)]
pub struct Plural {
    pub one: &'static str,
    pub few: &'static str,
    pub many: &'static str,
}

impl Plural {
    pub fn pick(&self, n: u64) -> &'static str {
        match lang() {
            Lang::Ru | Lang::Uk => {
                let (m10, m100) = (n % 10, n % 100);
                if m10 == 1 && m100 != 11 {
                    self.one
                } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                    self.few
                } else {
                    self.many
                }
            }
            Lang::Fr if n <= 1 => self.one,
            Lang::Zh => self.many,
            _ if n == 1 => self.one,
            _ => self.many,
        }
    }

    pub fn fmt(&self, n: u64) -> String {
        fill(self.pick(n), &[&n])
    }
}

/// Localized label for a daemon peer state (`connected` / `disconnected`); unknown states pass through.
pub fn peer_state(state: &str) -> &str {
    let c = &tr().common;
    match state {
        "connected" => c.state_connected,
        "disconnected" => c.state_disconnected,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_substitutes_in_order_and_tolerates_missing_args() {
        assert_eq!(fill("{} of {}", &[&1, &"two"]), "1 of two");
        assert_eq!(fill("a {} b {}", &[&9]), "a 9 b ");
        assert_eq!(fill("plain", &[&1]), "plain");
    }

    #[test]
    fn plural_rules_per_language() {
        let p = Plural {
            one: "{} one",
            few: "{} few",
            many: "{} many",
        };
        set_lang(Lang::Ru);
        let ru: Vec<_> = [1, 2, 5, 11, 12, 21, 22, 25, 111].map(|n| p.pick(n)).into();
        assert_eq!(
            ru,
            ["{} one", "{} few", "{} many", "{} many", "{} many", "{} one", "{} few", "{} many", "{} many"]
        );
        set_lang(Lang::En);
        assert_eq!(p.fmt(1), "1 one");
        assert_eq!(p.fmt(0), "0 many");
        set_lang(Lang::Fr);
        assert_eq!(p.fmt(0), "0 one");
        set_lang(Lang::Zh);
        assert_eq!(p.fmt(1), "1 many");
        set_lang(Lang::En);
    }

    #[test]
    fn locale_parsing() {
        assert_eq!(Lang::from_locale("ru_RU.UTF-8"), Lang::Ru);
        assert_eq!(Lang::from_locale("zh_CN"), Lang::Zh);
        assert_eq!(Lang::from_locale("de"), Lang::De);
        assert_eq!(Lang::from_locale("C.UTF-8"), Lang::En);
        assert_eq!(Lang::from_locale("pt_BR"), Lang::En);
    }
}
