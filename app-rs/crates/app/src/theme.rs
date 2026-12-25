//! The app's look from the user's theme (`src/renderer/app/theme.ts`): the settings and the
//! OS light/dark mode pick a theme (built-in or from ~/.wraithgrid/themes) through the
//! `wraithgrid-themes` crate; its colors are laid onto gpui-component's theme, and its terminal
//! palette onto the terminal panes.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;
use wraithgrid_core::config::{Config, Settings};
use wraithgrid_core::paths::home_dir;
use wraithgrid_themes::{resolve_active_theme, ResolvedTheme, Rgba as ThemeRgba, ThemeSettings};
use wraithgrid_themes::{Accent, TerminalPalette, ThemeName, ThemePreference};

fn hsla(c: ThemeRgba) -> Hsla {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

pub fn system_dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// The theme the settings and OS mode pick, resolved to colors.
pub fn resolve(config: &Config, system_dark: bool) -> ResolvedTheme {
    resolve_for(&config.settings, system_dark)
}

fn blend(from: ThemeRgba, to: ThemeRgba, k: f32) -> ThemeRgba {
    let l = |a: f32, b: f32| a + (b - a) * k;
    ThemeRgba {
        r: l(from.r, to.r),
        g: l(from.g, to.g),
        b: l(from.b, to.b),
        a: from.a,
    }
}

/// Appearance → Contrast (50–200, 100 as the theme has it): quiet text and lines move toward
/// the text for more, toward the ground for less.
fn with_contrast(r: &mut ResolvedTheme, percent: i64) {
    let k = (percent.clamp(50, 200) - 100) as f32 / 100.;
    let c = &mut r.colors;
    let to = if k > 0. { c.text } else { c.bg };
    let (words, lines) = if k > 0. {
        (0.7 * k, 0.3 * k)
    } else {
        (-0.5 * k, -k)
    };
    c.muted = blend(c.muted, to, words);
    c.faint = blend(c.faint, to, words);
    c.line = blend(c.line, to, lines);
    c.line_strong = blend(c.line_strong, to, lines);
}

/// The same from the settings alone.
pub fn resolve_for(s: &Settings, system_dark: bool) -> ResolvedTheme {
    let mut r = resolve_active_theme(
        &theme_settings(s),
        system_dark,
        &wraithgrid_core::paths::themes_root(&home_dir()),
    );
    // Appearance → Density and Corners go over the theme's own.
    let choice = |key| wraithgrid_core::prefs::text(&s.prefs, key);
    if let Some(d) = crate::tokens::density_of(choice("uiDensity")) {
        r.style.density_scale = d;
    }
    if let Some(c) = crate::tokens::corners_of(choice("uiCorners")) {
        r.style.radius_scale = c;
    }
    with_contrast(
        &mut r,
        wraithgrid_core::prefs::number(&s.prefs, "contrast") as i64,
    );
    r
}

/// The settings that pick the theme, as the themes crate takes them.
pub fn theme_settings(s: &Settings) -> ThemeSettings {
    ThemeSettings {
        preference: ThemePreference::parse(s.theme.as_str()).unwrap_or(ThemePreference::Dark),
        theme_dark: s.theme_dark.clone(),
        theme_light: s.theme_light.clone(),
        accent: Accent::parse(s.accent.as_str()).unwrap_or(Accent::Theme),
        terminal_palette: TerminalPalette::parse(s.terminal_palette.as_str())
            .unwrap_or(TerminalPalette::Match),
    }
}

/// What the terminal panes draw with: the theme's (or the fixed palette's) colors.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalColors {
    pub ansi: [Hsla; 16],
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
}

impl Global for TerminalColors {}

/// Theme colours the component theme has no slot for: `--user-bg` (your messages),
/// `--code-bg` (code and command boxes) and `--fa` (the faint text under `--mu`).
#[derive(Clone, Copy)]
pub struct ChatColors {
    pub user_bubble: Hsla,
    pub code_block: Hsla,
    pub faint: Hsla,
    /// `--chat-size`: the theme's answer text size (14.5px unless the theme sets one).
    pub text_size: f32,
}

impl Global for ChatColors {}

/// `--addbg` / `--delbg`: the theme's added and removed line backgrounds (the component theme
/// has no slot for them).
#[derive(Clone, Copy)]
pub struct DiffColors {
    pub add: Hsla,
    pub del: Hsla,
}

impl Global for DiffColors {}

/// Settings → Git and worktrees → Diff colors (`diffColors`) is Blue and orange.
#[derive(Clone, Copy, PartialEq)]
pub struct DiffBlueOrange(pub bool);

impl Global for DiffBlueOrange {}

/// `--dadd` / `--ddel` and their backgrounds (`lib/diff-colors.ts`): what every diff draws
/// added and removed lines and counts with.
#[derive(Clone, Copy)]
pub struct DiffInk {
    pub add: Hsla,
    pub del: Hsla,
    pub add_bg: Hsla,
    pub del_bg: Hsla,
}

fn hex_a(hex: u32, a: f32) -> Hsla {
    let mut c = gpui_kit::rgba((hex << 8) | 0xff);
    c.a = a;
    c.into()
}

/// The theme's green and red, or (`blue_orange`) Okabe–Ito blue and orange, which stay apart
/// for red–green colour blindness.
pub fn diff_ink_of(blue_orange: bool, dark: bool, ok: Hsla, err: Hsla, bg: DiffColors) -> DiffInk {
    match (blue_orange, dark) {
        (false, _) => DiffInk {
            add: ok,
            del: err,
            add_bg: bg.add,
            del_bg: bg.del,
        },
        (true, true) => DiffInk {
            add: hex_a(0x56b4e9, 1.),
            del: hex_a(0xe69f00, 1.),
            add_bg: hex_a(0x56b4e9, 0.12),
            del_bg: hex_a(0xe69f00, 0.12),
        },
        (true, false) => DiffInk {
            add: hex_a(0x0072b2, 1.),
            del: hex_a(0xb35a00, 1.),
            add_bg: hex_a(0x0072b2, 0.1),
            del_bg: hex_a(0xd55e00, 0.1),
        },
    }
}

pub fn diff_ink(cx: &App) -> DiffInk {
    let t = cx.theme();
    let blue = cx.try_global::<DiffBlueOrange>().is_some_and(|d| d.0);
    diff_ink_of(blue, t.mode.is_dark(), t.success, t.danger, diff_colors(cx))
}

pub fn diff_colors(cx: &App) -> DiffColors {
    cx.try_global::<DiffColors>()
        .copied()
        .unwrap_or(DiffColors {
            add: cx.theme().success.opacity(0.1),
            del: cx.theme().danger.opacity(0.1),
        })
}

/// `--accf`: switches that are on (`.sw.on`), and other marks of the accent.
pub fn accent(cx: &App) -> Hsla {
    cx.try_global::<AccentColor>()
        .map_or(cx.theme().link, |a| a.0)
}

#[derive(Clone, Copy)]
pub struct AccentColor(pub Hsla);

impl Global for AccentColor {}

/// The theme's spacing scale (`--dens`: 0.85 compact, 1 comfortable, 1.15 spacious).
#[derive(Clone, Copy)]
pub struct Density(pub f32);

impl Global for Density {}

/// `--dens`, for row heights and paddings written as `calc(Npx * var(--dens))`.
pub fn density(cx: &App) -> f32 {
    cx.try_global::<Density>().map_or(1., |d| d.0)
}

/// The drawn theme's own chat layout is the lane one (`style.layout: 'lane'`: Carbon).
#[derive(Clone, Copy)]
pub struct ThemeLane(pub bool);

impl Global for ThemeLane {}

/// `data-layout='lane'` (`App.tsx`): Appearance → Chat layout, "From theme" taking the theme's.
pub fn lane_layout(chat_layout: &str, cx: &App) -> bool {
    match chat_layout {
        "lane" => true,
        "classic" => false,
        _ => cx.try_global::<ThemeLane>().is_some_and(|l| l.0),
    }
}

/// `--fa`: the faint text (times, labels, quiet icons) under `--mu`.
pub fn faint(cx: &App) -> Hsla {
    chat_colors(cx).faint
}

pub fn chat_colors(cx: &App) -> ChatColors {
    cx.try_global::<ChatColors>()
        .copied()
        .unwrap_or(ChatColors {
            user_bubble: cx.theme().muted,
            code_block: cx.theme().secondary,
            faint: cx.theme().muted_foreground.opacity(0.72),
            text_size: 14.5,
        })
}

/// Lays the resolved theme onto the components and the terminals.
pub fn apply(r: &ResolvedTheme, window: Option<&mut Window>, cx: &mut App) {
    Theme::change(
        if r.mode == ThemeName::Light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        window,
        cx,
    );
    let c = r.colors.clone();
    // `Theme::update` keeps the component theme's two copies (`colors` and the `tokens`
    // controls paint with) in step; editing `colors` alone left switches and buttons on
    // the default palette.
    Theme::update(cx, |theme| {
        let c = &c;
        // `--font-ui` and `--font-mono` (fonts.rs).
        theme.font_family = crate::fonts::ui().into();
        theme.mono_font_family = crate::fonts::mono().into();
        let t = &mut theme.colors;
        t.background = hsla(c.bg);
        t.foreground = hsla(c.text);
        t.border = hsla(c.line);
        t.input = hsla(c.line_strong);
        // `.inpt:focus`: a neutral border, not the accent.
        t.ring = hsla(c.hover_line);
        t.caret = hsla(c.accent);
        t.selection = hsla(c.selection);
        t.muted = hsla(c.raised);
        t.muted_foreground = hsla(c.muted);
        // `.btn.pri`: the solid button, near-white on dark and near-black on light (`--solid`).
        t.primary = hsla(c.solid);
        t.primary_hover = hsla(c.solid_hover);
        t.primary_active = hsla(c.solid_hover);
        t.primary_foreground = hsla(c.on_solid);
        t.secondary = hsla(c.hover);
        t.secondary_hover = hsla(c.hover);
        t.secondary_active = hsla(c.selection);
        t.secondary_foreground = hsla(c.text);
        t.accent = hsla(c.hover);
        t.accent_foreground = hsla(c.text);
        t.sidebar = hsla(c.sidebar);
        t.sidebar_foreground = hsla(c.text);
        t.sidebar_border = hsla(c.line);
        t.sidebar_accent = hsla(c.hover);
        t.sidebar_accent_foreground = hsla(c.text);
        t.title_bar = hsla(c.sidebar);
        t.title_bar_border = hsla(c.line);
        t.popover = hsla(c.panel);
        t.popover_foreground = hsla(c.text);
        t.danger = hsla(c.err);
        t.success = hsla(c.ok);
        t.warning = hsla(c.warn);
        t.info = hsla(c.info);
        t.link = hsla(c.accent_text);
        t.list_hover = hsla(c.hover);
        t.list_active = hsla(c.selection);
        t.scrollbar_thumb = hsla(c.line_strong);
        t.window_border = hsla(c.frame);
        // `.sw`: the track a faint tint of the text, the knob white (on: the accent track).
        t.switch = hsla(c.text).opacity(0.17);
        t.switch_thumb = white();
        // Markdown tables read like the Tauri app's: no fills, hairlines between rows, a muted
        // header row.
        t.table = hsla(c.bg).opacity(0.);
        t.table_even = hsla(c.bg).opacity(0.);
        t.table_head = hsla(c.bg).opacity(0.);
        t.table_head_foreground = hsla(c.muted);
        t.table_hover = hsla(c.bg).opacity(0.);
        t.table_row_border = hsla(c.line);
        // The Files tab's editor (#277): its gutter is the sheet, not a strip of its own.
        let mut h = (*theme.highlight_theme).clone();
        h.style.editor_gutter_background = Some(hsla(c.bg));
        h.style.editor_line_number = Some(hsla(c.faint));
        h.style.editor_active_line_number = Some(hsla(c.muted));
        theme.highlight_theme = std::sync::Arc::new(h);
    });
    cx.set_global(AccentColor(hsla(c.accent_fill)));
    cx.set_global(Density(r.style.density_scale));
    crate::tokens::set_corners(r.style.radius_scale);
    cx.set_global(ThemeLane(
        r.drawn.style.as_ref().and_then(|s| s.layout) == Some(wraithgrid_themes::ThemeLayout::Lane),
    ));
    crate::motion::set_theme_motion(r.style.motion);
    cx.set_global(ChatColors {
        user_bubble: hsla(c.user_bubble),
        code_block: hsla(c.code_block),
        faint: hsla(c.faint),
        text_size: r.style.chat_text_size,
    });
    cx.set_global(DiffColors {
        add: hsla(c.diff_add),
        del: hsla(c.diff_del),
    });
    let term = &r.terminal;
    cx.set_global(TerminalColors {
        ansi: term.ansi.map(hsla),
        foreground: hsla(term.foreground),
        background: hsla(term.background),
        cursor: hsla(term.cursor),
        selection: hsla(term.selection),
    });
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's own `test` macro would shadow `#[test]`.
    use super::{diff_ink_of, hex_a, DiffColors};
    use gpui_kit::Hsla;

    #[test]
    fn contrast_moves_quiet_text_and_lines_and_100_changes_nothing() {
        use wraithgrid_core::config::Settings;
        let at = |percent: i64| {
            let mut s = Settings::default();
            s.prefs.insert("contrast".into(), percent.into());
            super::resolve_for(&s, true).colors
        };
        let plain = super::resolve_for(&Settings::default(), true).colors;
        assert_eq!(at(100).faint, plain.faint);
        // On a dark theme more contrast is lighter.
        assert!(at(200).faint.r > plain.faint.r && plain.faint.r > at(50).faint.r);
        assert!(at(200).line.r > plain.line.r && plain.line.r > at(50).line.r);
        assert_eq!(at(200).text, plain.text);
    }

    #[test]
    fn diff_ink_is_the_theme_s_green_and_red_or_okabe_ito_blue_and_orange() {
        let (ok, err): (Hsla, Hsla) = (gpui_kit::green(), gpui_kit::red());
        let bg = DiffColors {
            add: ok.opacity(0.1),
            del: err.opacity(0.1),
        };
        let theme = diff_ink_of(false, true, ok, err, bg);
        assert_eq!((theme.add, theme.del, theme.add_bg), (ok, err, bg.add));
        let dark = diff_ink_of(true, true, ok, err, bg);
        assert_eq!(dark.add, hex_a(0x56b4e9, 1.));
        assert_eq!(dark.del_bg, hex_a(0xe69f00, 0.12));
        let light = diff_ink_of(true, false, ok, err, bg);
        assert_eq!(light.add, hex_a(0x0072b2, 1.));
        assert_eq!(light.del, hex_a(0xb35a00, 1.));
        assert!((light.add_bg.a - 0.1).abs() < 1e-6);
    }
}
