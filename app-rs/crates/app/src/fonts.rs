//! The React app's fonts, bundled (`@fontsource/geist`, `@fontsource/jetbrains-mono`, OFL):
//! Geist for the UI (400/500/600/700) and JetBrains Mono for code, latin subsets converted
//! to TTF with one family name each so GPUI picks the real weights instead of faking them.
//! Geist also has Vietnamese and, from Noto Sans Khmer, Khmer (#287, `scripts/build-ui-fonts.py`);
//! LanguageNames is only the letters of 日本語, 한국어 and 简体中文 for Settings → Language.
//! Without them GPUI fell back to the system sans, with no real medium or bold.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use wraithgrid_i18n::mark;

use gpui_kit::*;

/// What Appearance offers for each, the bundled one first; the rest are the system's.
const UI: [&str; 5] = [
    "Geist",
    mark!("System"),
    "Inter",
    "IBM Plex Sans",
    "Noto Sans",
];
const MONO: [&str; 5] = [
    "JetBrains Mono",
    mark!("System"),
    "IBM Plex Mono",
    "Fira Code",
    "Cascadia Code",
];
const SYSTEM_MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "monospace"
};

/// The chosen ones, by their place in the lists.
static UI_NOW: AtomicUsize = AtomicUsize::new(0);
static MONO_NOW: AtomicUsize = AtomicUsize::new(0);

/// The interface's font.
pub fn ui() -> &'static str {
    match UI[UI_NOW.load(Ordering::Relaxed)] {
        "System" => ".SystemUIFont",
        name => name,
    }
}

/// Code's font: blocks, commands, paths and diffs.
pub fn mono() -> &'static str {
    match MONO[MONO_NOW.load(Ordering::Relaxed)] {
        "System" => SYSTEM_MONO,
        name => name,
    }
}

/// The place of `pick` in `list` if it can be drawn, else the bundled font's.
fn chosen(list: &[&str], pick: &str, installed: &[String]) -> usize {
    list.iter()
        .position(|f| *f == pick)
        .filter(|i| *i < 2 || installed.iter().any(|f| f == pick))
        .unwrap_or(0)
}

/// Takes Appearance → Interface font and Code font from the config's prefs.
pub fn sync(prefs: &serde_json::Map<String, serde_json::Value>, cx: &App) {
    use wraithgrid_core::prefs::text;
    let (u, m) = (text(prefs, "uiFont"), text(prefs, "codeFont"));
    let named = |pick: &str| !matches!(pick, "theme" | "System");
    // Listing the system's fonts takes a moment: only when one of them is asked for.
    let installed = if named(u) || named(m) {
        cx.text_system().all_font_names()
    } else {
        vec![]
    };
    UI_NOW.store(chosen(&UI, u, &installed), Ordering::Relaxed);
    MONO_NOW.store(chosen(&MONO, m, &installed), Ordering::Relaxed);
}

pub fn load(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-500.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-600.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-700.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-700.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/LanguageNames.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("wraithgrid: couldn't load the bundled fonts: {e}");
    }
}

/// How wide `text` is in the interface's font at `size` CSS px, in CSS px.
pub fn width(
    text: &str,
    size: f32,
    weight: gpui_kit::FontWeight,
    window: &gpui_kit::Window,
) -> f32 {
    let run = gpui_kit::TextRun {
        len: text.len(),
        font: gpui_kit::Font {
            weight,
            ..gpui_kit::font(ui())
        },
        color: Default::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = (window.text_system()).shape_line(
        text.to_string().into(),
        crate::tokens::cpx(size),
        &[run],
        None,
    );
    f32::from(line.width) / crate::tokens::zoom()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use wraithgrid_i18n::Lang;

    #[test]
    fn a_font_that_is_not_installed_falls_back_to_the_bundled_one() {
        let have = ["Inter".to_string()];
        assert_eq!(super::chosen(&super::UI, "theme", &have), 0);
        assert_eq!(super::chosen(&super::UI, "System", &[]), 1);
        assert_eq!(super::chosen(&super::UI, "Inter", &have), 2);
        assert_eq!(super::chosen(&super::UI, "Noto Sans", &have), 0);
        // Everything Settings offers is known here.
        for (key, list) in [("uiFont", super::UI), ("codeFont", super::MONO)] {
            let known = wraithgrid_core::prefs::PREFS;
            let Some((_, wraithgrid_core::prefs::Pref::One(all))) =
                known.iter().find(|(k, _)| *k == key)
            else {
                panic!("{key} isn't a choice");
            };
            assert!(all[1..].iter().all(|f| list.contains(f)), "{key}");
        }
    }

    fn lacks(font: &[u8], text: &str) -> String {
        let face = ttf_parser::Face::parse(font, 0).unwrap();
        text.chars()
            .filter(|c| !c.is_control() && face.glyph_index(*c).is_none())
            .collect()
    }

    /// Every language that says it needs no other font can be drawn with the bundled one (#287).
    #[test]
    fn the_bundled_font_has_the_letters_of_its_languages() {
        let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../i18n/locales");
        for lang in Lang::ALL {
            if wraithgrid_core::ui_fonts::for_lang(lang).is_some() {
                continue;
            }
            let mut text = lang.native_name().to_string();
            for area in std::fs::read_dir(&locales).unwrap() {
                let file = area.unwrap().path().join(format!("{}.json", lang.code()));
                text.push_str(&std::fs::read_to_string(file).unwrap());
            }
            // Key signs and arrows come from a font of the system, as they always have.
            text.retain(|c| !"⌘⌥⇧⌃↵←→●✓".contains(c));
            for font in [
                &include_bytes!("../assets/fonts/Geist-400.ttf")[..],
                include_bytes!("../assets/fonts/Geist-500.ttf"),
                include_bytes!("../assets/fonts/Geist-600.ttf"),
                include_bytes!("../assets/fonts/Geist-700.ttf"),
            ] {
                assert_eq!(lacks(font, &text), "", "{lang:?}");
            }
        }
    }

    /// With the dotted circle in the font, every Khmer vowel sign is measured on one and lines
    /// break far too early (`scripts/build-ui-fonts.py`).
    #[test]
    fn the_bundled_font_has_no_dotted_circle() {
        let geist = include_bytes!("../assets/fonts/Geist-400.ttf");
        assert_eq!(lacks(geist, "\u{25cc}"), "\u{25cc}");
    }

    #[test]
    fn the_names_font_has_every_languages_name() {
        let names = include_bytes!("../assets/fonts/LanguageNames.ttf");
        // Both names must be there: without a PostScript name the font isn't loaded on Linux.
        let face = ttf_parser::Face::parse(names, 0).unwrap();
        let name = |id| {
            face.names()
                .into_iter()
                .find(|n| n.name_id == id && n.is_unicode())
                .and_then(|n| n.to_string())
        };
        assert_eq!(
            name(ttf_parser::name_id::FAMILY).as_deref(),
            Some(crate::lang::NAMES)
        );
        assert!(name(ttf_parser::name_id::POST_SCRIPT_NAME).is_some());
        let geist = include_bytes!("../assets/fonts/Geist-400.ttf");
        for lang in Lang::ALL {
            assert_eq!(
                lacks(names, &lacks(geist, lang.native_name())),
                "",
                "{lang:?}"
            );
        }
    }
}
