//! Font discovery and text style helpers.

use super::*;

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn find_system_font(patterns: &[&str]) -> Option<Vec<u8>> {
    for pat in patterns {
        let out = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", pat])
            .output()
            .ok()?;
        if !out.status.success() {
            continue;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            continue;
        }
        // Only accept if the matched font file actually belongs to the requested family.
        let lower = path.to_ascii_lowercase();
        let needle = pat
            .split(':')
            .next()
            .unwrap_or("")
            .replace(' ', "")
            .to_ascii_lowercase();
        if !needle.is_empty() && !lower.contains(&needle) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            return Some(bytes);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn first_existing_font(candidates: &[&str]) -> Option<(Vec<u8>, u32)> {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            return Some((bytes, 0));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_font_paths(files: &[&str]) -> Option<Vec<u8>> {
    let windir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");
    for name in files {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            return Some(bytes);
        }
    }
    None
}

struct PlatformFonts {
    body: Option<Vec<u8>>,
    semibold: Option<Vec<u8>>,
    mono: Option<Vec<u8>>,
}

#[cfg(target_os = "macos")]
fn find_platform_fonts() -> PlatformFonts {
    let body = first_existing_font(&[
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/HelveticaNeue.ttc",
        "/System/Library/Fonts/Helvetica.ttc",
    ])
    .map(|(b, _)| b);
    let semibold = first_existing_font(&[
        "/System/Library/Fonts/SFNSRounded.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/HelveticaNeue.ttc",
    ])
    .map(|(b, _)| b);
    let mono = first_existing_font(&[
        "/System/Library/Fonts/SFNSMono.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "/System/Library/Fonts/Monaco.ttf",
    ])
    .map(|(b, _)| b);
    PlatformFonts {
        body,
        semibold,
        mono,
    }
}

#[cfg(target_os = "windows")]
fn find_platform_fonts() -> PlatformFonts {
    let body = windows_font_paths(&["segoeui.ttf", "arial.ttf"]);
    let semibold = windows_font_paths(&["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]);
    let mono = windows_font_paths(&["CascadiaMono.ttf", "consola.ttf", "lucon.ttf"]);
    PlatformFonts {
        body,
        semibold,
        mono,
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
type FontPaths = [Option<PathBuf>; 3];

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn font_cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(".cache"))
        })?;
    Some(base.join("p2p-vpn/fonts-v1.json"))
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn cached_fonts(path: &Path) -> Option<PlatformFonts> {
    // Re-check installed families daily, or immediately if a face disappeared.
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.len() > 16 * 1024
        || meta.modified().ok()?.elapsed().ok()? >= Duration::from_secs(86_400)
    {
        return None;
    }
    let paths: FontPaths = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let load = |path: Option<PathBuf>| match path {
        Some(p) if p.is_absolute() && p.is_file() => std::fs::read(p).ok().map(Some),
        Some(_) => None,
        None => Some(None),
    };
    let [body, semibold, mono] = paths;
    Some(PlatformFonts {
        body: load(body)?,
        semibold: load(semibold)?,
        mono: load(mono)?,
    })
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn find_platform_fonts() -> PlatformFonts {
    let cache = font_cache_path();
    if let Some(fonts) = cache.as_deref().and_then(cached_fonts) {
        return fonts;
    }

    // Query the upright Latin faces once instead of starting fc-match for
    // every missing family and weight. CJK discovery stays on demand.
    let output = std::process::Command::new("fc-list")
        .args([
            "-f",
            "%{family[0]}:%{style[0]}\t%{file}\n",
            ":slant=0:lang=en",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success());
    let faces = output
        .as_ref()
        .map_or_else(Default::default, |out| String::from_utf8_lossy(&out.stdout));
    let load = |choices: &[&str]| {
        choices.iter().find_map(|choice| {
            faces
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .filter(|(face, _)| face.eq_ignore_ascii_case(choice))
                .map(|(_, path)| path)
                .min_by_key(|path| !path.ends_with(".otf"))
                .and_then(|path| std::fs::read(path).ok().map(|bytes| (path, bytes)))
        })
    };
    let selected = [
        load(&[
            "IBM Plex Sans:Regular",
            "Inter:Regular",
            "Noto Sans:Regular",
            "DejaVu Sans:Book",
        ]),
        load(&[
            "IBM Plex Sans:SemiBold",
            "IBM Plex Sans:Medium",
            "Inter:SemiBold",
            "Inter:Medium",
            "Noto Sans:SemiBold",
            "DejaVu Sans:Bold",
        ]),
        load(&[
            "IBM Plex Mono:Regular",
            "JetBrains Mono:Regular",
            "Fira Code:Regular",
            "DejaVu Sans Mono:Book",
        ]),
    ];
    if let Some(path) = cache
        && selected.iter().any(Option::is_some)
        && let Ok(json) =
            serde_json::to_vec(&selected.each_ref().map(|f| f.as_ref().map(|(p, _)| p)))
    {
        let _ = p2p_vpn::config::write_atomic(&path, &json);
    }
    let [body, semibold, mono] = selected.map(|face| face.map(|(_, bytes)| bytes));
    PlatformFonts {
        body,
        semibold,
        mono,
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "macos",
    target_os = "windows",
)))]
fn find_platform_fonts() -> PlatformFonts {
    PlatformFonts {
        body: None,
        semibold: None,
        mono: None,
    }
}
/// Finds a font covering Simplified Chinese, preferring standalone TTF/OTF faces.
fn find_cjk_font() -> Option<(Vec<u8>, u32)> {
    #[cfg(target_os = "macos")]
    {
        return first_existing_font(&[
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
        ]);
    }
    #[cfg(target_os = "windows")]
    {
        return windows_font_paths(&["msyh.ttc", "msyh.ttf", "simhei.ttf", "simsun.ttc"])
            .map(|b| (b, 0));
    }
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    ))]
    {
        if let Some(bytes) = find_system_font(&[
            "IBM Plex Sans SC:style=Regular",
            "IBM Plex Sans SC:style=Text",
            "Noto Sans SC:style=Regular",
            "Source Han Sans SC:style=Regular",
            "WenQuanYi Micro Hei",
            "WenQuanYi Zen Hei",
        ]) {
            return Some((bytes, 0));
        }
        let out = std::process::Command::new("fc-match")
            .args(["-f", "%{file}\t%{index}", ":lang=zh"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let line = String::from_utf8_lossy(&out.stdout);
        let mut parts = line.trim().split('\t');
        let path = parts.next()?.trim();
        if path.is_empty() {
            return None;
        }
        // Fontconfig stores the TrueType collection face index in the low 16 bits.
        let idx = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map_or(0, |v| v & 0xffff);
        std::fs::read(path).ok().map(|b| (b, idx))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "macos",
        target_os = "windows",
    )))]
    {
        None
    }
}

pub(super) fn base_fonts() -> &'static FontDefinitions {
    static FONTS: std::sync::LazyLock<FontDefinitions> = std::sync::LazyLock::new(build_base_fonts);
    &FONTS
}

fn build_base_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    let PlatformFonts {
        body: body_bytes,
        semibold: semibold_bytes,
        mono: mono_bytes,
    } = find_platform_fonts();

    if let Some(bytes) = body_bytes {
        fonts
            .font_data
            .insert("ui_sans".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "ui_sans".into());
    }

    if let Some(bytes) = mono_bytes {
        fonts
            .font_data
            .insert("ui_mono".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "ui_mono".into());
    }

    let mut semibold_chain = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(bytes) = semibold_bytes {
        fonts
            .font_data
            .insert("ui_semibold".into(), Arc::new(FontData::from_owned(bytes)));
        semibold_chain.insert(0, "ui_semibold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name(FONT_SEMIBOLD.into()), semibold_chain);
    fonts
}

pub(super) fn configure_fonts(ctx: &egui::Context, load_cjk: bool) {
    // The font data is Arc-backed; adding CJK reuses the already loaded faces.
    let mut fonts = base_fonts().clone();
    if load_cjk && let Some((bytes, index)) = find_cjk_font() {
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        fonts.font_data.insert("ui_cjk".into(), Arc::new(data));
        for family in [
            FontFamily::Proportional,
            FontFamily::Monospace,
            FontFamily::Name(FONT_SEMIBOLD.into()),
        ] {
            let list = fonts.families.entry(family).or_default();
            let pos = usize::from(!list.is_empty());
            list.insert(pos, "ui_cjk".into());
        }
    }

    ctx.set_fonts(fonts);
}

pub(super) fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name(FONT_SEMIBOLD.into())))
}

pub(super) fn body_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::proportional(size))
}

pub(super) fn mono_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::monospace(size))
}
