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
    resolve_active_theme(
        &theme_settings(&config.settings),
        system_dark,
        &wraithgrid_core::paths::themes_root(&home_dir()),
    )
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

/// `--addbg` / `--delbg`: the Changes panel's added and removed lines (the component theme has
/// no slot for them).
#[derive(Clone, Copy)]
pub struct DiffColors {
    pub add: Hsla,
    pub del: Hsla,
}

impl Global for DiffColors {}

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
        theme.font_family = crate::fonts::UI.into();
        theme.mono_font_family = crate::fonts::MONO.into();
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
    });
    cx.set_global(AccentColor(hsla(c.accent_fill)));
    cx.set_global(Density(r.style.density_scale));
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
