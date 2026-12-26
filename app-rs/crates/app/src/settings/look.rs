//! Appearance and Terminal: the theme cards and their tools, the accent, the terminal colors
//! and font (`ThemeRow`, `AccentRow`, `PaletteRow`, `FontRow` in OldRows.tsx).

use crate::switch::Switch;
use crate::tokens::cpx;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::t;

use super::{
    error_text, hint_owned, logic, row, small_button, stepper_el, z, SettingsView, ThemeMenu,
};
use crate::theme_editor::{ThemeEditor, ThemeEditorEvent};
use crate::themes_gallery::{ThemesGallery, ThemesGalleryEvent};
use wraithgrid_core::paths::{home_dir, themes_root};
use wraithgrid_core::types::*;
use wraithgrid_themes::{AppTheme, ThemeFile, ThemeName, UiColors};

/// Swatch color per accent, the same value as `--acc` in tokens.css.
fn accent_swatch(a: Accent) -> u32 {
    match a {
        Accent::Violet => 0x7c5cff,
        Accent::Blue => 0x3b82f6,
        Accent::Teal => 0x14b8a6,
        Accent::Amber => 0xf59e0b,
        Accent::Rose | Accent::Theme => 0xf43f5e,
    }
}

impl SettingsView {
    // ---- Themes ------------------------------------------------------------------------------

    /// The editor draws its draft over the whole app until it closes.
    pub(super) fn toggle_theme_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_editor.take().is_some() {
            crate::theme_editor::apply_settings(&self.config.settings, Some(window), cx);
            return cx.notify();
        }
        let editor = cx.new(|cx| ThemeEditor::new(&self.config.settings, window, cx));
        cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &ThemeEditorEvent, window, cx| {
                this.reload_themes();
                if let ThemeEditorEvent::Saved(t) = event {
                    this.choose_theme(t, cx);
                }
                this.theme_editor = None;
                crate::theme_editor::apply_settings(&this.config.settings, Some(window), cx);
                cx.notify();
            },
        )
        .detach();
        let restore = cx.on_release(|this, cx| {
            crate::theme_editor::apply_settings(&this.config.settings, None, cx)
        });
        self.theme_editor = Some((editor, restore));
        cx.notify();
    }

    pub(super) fn toggle_themes_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.themes_gallery.take().is_some() {
            return cx.notify();
        }
        let gallery = cx.new(|cx| ThemesGallery::new(window, cx));
        cx.subscribe_in(
            &gallery,
            window,
            |this, _, event: &ThemesGalleryEvent, window, cx| {
                this.reload_themes();
                match event {
                    ThemesGalleryEvent::Use(t) => this.choose_theme(t, cx),
                    ThemesGalleryEvent::Changed => {}
                    ThemesGalleryEvent::Close => this.themes_gallery = None,
                }
                // Theme files may have changed under the same settings.
                crate::theme_editor::apply_settings(&this.config.settings, Some(window), cx);
                cx.notify();
            },
        )
        .detach();
        self.themes_gallery = Some(gallery);
        cx.notify();
    }

    pub(super) fn reload_themes(&mut self) {
        let (themes, problems) = wraithgrid_themes::all_themes(&themes_root(&home_dir()));
        self.themes = themes;
        self.theme_problems = problems;
    }

    /// `chooseTheme`: drawn now; also the theme for its mode when following the OS.
    pub(super) fn choose_theme(&mut self, t: &AppTheme, cx: &mut Context<Self>) {
        let t = t.clone();
        self.update(cx, move |s| crate::theme_editor::choose_theme(s, &t));
    }

    pub(super) fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let imported = cx
                .background_spawn(async move {
                    wraithgrid_themes::import_theme(&src, &themes_root(&home_dir()))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reload_themes();
                match imported {
                    Ok(Ok(id)) => {
                        this.theme_error = None;
                        if let Some(t) = this.themes.iter().find(|t| t.id == id).cloned() {
                            this.choose_theme(&t, cx);
                        }
                        crate::theme_editor::apply_settings(
                            &this.config.settings,
                            Some(window),
                            cx,
                        );
                    }
                    Ok(Err(e)) => this.theme_error = Some(e),
                    Err(_) => this.theme_error = Some(t!("Could not import the theme").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Export…: a theme as a file anywhere, written as a theme file is.
    pub(super) fn export_theme(&mut self, theme: ThemeFile, cx: &mut Context<Self>) {
        let text = wraithgrid_themes::theme_file_text(&theme);
        let name = format!("{}.json", wraithgrid_themes::theme_slug(&theme.name));
        let pick = cx.prompt_for_new_path(&home_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = pick.await else {
                return;
            };
            let error = std::fs::write(&path, text)
                .err()
                .map(|_| t!("Could not export the theme").to_string());
            let _ = this.update(cx, |this, cx| {
                this.theme_error = error;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        let dir = themes_root(&home_dir());
        match std::fs::create_dir_all(&dir) {
            Ok(()) => {
                self.theme_error = None;
                cx.open_with_system(&dir);
            }
            Err(e) => self.theme_error = Some(t!("Could not open the themes folder: {e}", e = e)),
        }
        cx.notify();
    }

    pub(super) fn delete_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match wraithgrid_themes::delete_theme(&id, &themes_root(&home_dir())) {
            Ok(_) => self.theme_error = None,
            Err(e) => self.theme_error = Some(e.to_string()),
        }
        self.reload_themes();
        crate::theme_editor::apply_settings(&self.config.settings, Some(window), cx);
        cx.notify();
    }
    /// The theme chosen, and the one drawn now (it differs while following the OS).
    pub(super) fn picked_and_drawn(&self, dark_os: bool) -> (AppTheme, ThemeFile) {
        let ts = crate::theme::theme_settings(&self.config.settings);
        let (picked, drawn) = wraithgrid_themes::drawn_theme(&self.themes, &ts, dark_os);
        (picked.clone(), drawn)
    }

    pub(super) fn theme_row(&mut self, dark_os: bool, cx: &mut Context<Self>) -> AnyElement {
        let (picked, drawn) = self.picked_and_drawn(dark_os);
        self.theme_row_with(&picked, &drawn, dark_os, cx)
    }

    pub(super) fn accent_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (picked, _) = self.picked_and_drawn(crate::theme::system_dark(window));
        row(
            t!("Accent color"),
            t!("Buttons, selection, focus rings and the terminal cursor. Theme keeps the theme's own."),
            cx,
        )
        .child(self.accent_swatches(&picked, cx))
        .into_any_element()
    }

    pub(super) fn palette_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.config.settings.clone();
        let theme = cx.theme().clone();
        let (_, drawn) = self.picked_and_drawn(crate::theme::system_dark(window));
        let palettes: Vec<AnyElement> =
            TerminalPalette::ALL
                .iter()
                .map(|p| {
                    let p = *p;
                    let tp = wraithgrid_themes::TerminalPalette::parse(p.as_str())
                        .unwrap_or(wraithgrid_themes::TerminalPalette::Match);
                    let t = wraithgrid_themes::terminal_theme(tp, &drawn);
                    let on = s.terminal_palette == p;
                    let hex = |h: &str| crate::shell::parse_hex(h).unwrap_or(theme.foreground);
                    // `.palette` (parts.css): no border, radius 10, `--bg`, `--mu` words;
                    // chosen: `--sel` (`--fill2`, drawn solid so the ring stays outside) and a
                    // 2px ring of `--tx` (refresh.css).
                    let sel = crate::motion::mix(theme.background, theme.foreground, 0.105);
                    div()
                        .id(SharedString::from(format!("palette-{}", p.as_str())))
                        .role(Role::RadioButton)
                        .aria_label(wraithgrid_themes::palette_label(tp))
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .min_w(px(0.))
                        .p(z(6.))
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .rounded(crate::tokens::r3())
                        .cursor_pointer()
                        .bg(if on { sel } else { theme.background })
                        .text_color(if on {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .when(on, |d| d.shadow(outer_ring(theme.foreground, 2.)))
                        // `.pal-prev`: one 34px line in the palette's own colours, mono
                        // 11.5px, a faint inner edge; the six colour dots at the end.
                        .child(
                            div()
                                .h(z(34.))
                                .px(z(8.))
                                .flex()
                                .items_center()
                                .gap(z(6.))
                                .overflow_hidden()
                                .rounded(crate::tokens::r1())
                                .bg(hex(&t.background))
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0.5, 0.18),
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(0.),
                                    spread_radius: px(1.),
                                    inset: true,
                                }])
                                .text_color(hex(&t.foreground))
                                .font_family(crate::terminal::mono(cx))
                                .text_size(z(12.))
                                .whitespace_nowrap()
                                .child(div().text_color(hex(&t.cursor)).child(">"))
                                .child("claude")
                                .child(div().ml_auto().flex().gap(cpx(3.)).children((1..=6).map(
                                    |i| div().size(cpx(6.)).rounded_full().bg(hex(&t.ansi[i])),
                                ))),
                        )
                        // `.pal-name`: 12px, 0 2px 2px.
                        .child(
                            div()
                                .px(z(2.))
                                .pb(z(2.))
                                .text_size(z(12.))
                                .child(wraithgrid_themes::palette_label(tp)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update(cx, move |s| s.terminal_palette = p)
                        }))
                        .into_any_element()
                })
                .collect();
        row(
            t!("Terminal colors"),
            t!("Match app uses the theme's own terminal colors. The others keep theirs in every theme."),
            cx,
        )
        // `.palettes`: `repeat(auto-fill, minmax(140px, 1fr))`, 8 apart.
        .child(
            div()
                .grid()
                .grid_cols(logic::grid_cols(self.content_width(), 140., 8., None))
                .gap(z(8.))
                .children(palettes),
        )
        .into_any_element()
    }

    pub(super) fn font_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.config.settings.clone();
        let theme = cx.theme().clone();
        let (_, drawn) = self.picked_and_drawn(crate::theme::system_dark(window));
        let term = wraithgrid_themes::terminal_theme(
            wraithgrid_themes::TerminalPalette::parse(s.terminal_palette.as_str())
                .unwrap_or(wraithgrid_themes::TerminalPalette::Match),
            &drawn,
        );
        let (fill, fill2) = (super::fill(cx), super::fill2(cx));
        // `.fopt.on`: `--fill2` (solid here, so the ring stays outside) and a 1px `--acc` ring.
        let (sel, acc) = (
            crate::motion::mix(theme.background, theme.foreground, 0.105),
            crate::theme::accent(cx),
        );
        let fonts: Vec<AnyElement> = TerminalFont::ALL
            .iter()
            .map(|f| {
                let f = *f;
                let on = s.font_family == f;
                // `.fopt`: 36px, 0 8px, radius 8, `--fill`, `--mu` 12.5px, one line.
                div()
                    .id(SharedString::from(format!("font-{}", f.as_str())))
                    .role(Role::RadioButton)
                    .aria_label(f.as_str())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .min_w(px(0.))
                    .h(z(36.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(crate::tokens::r2())
                    .text_size(z(13.))
                    .cursor_pointer()
                    .bg(if on { sel } else { fill })
                    .text_color(if on {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(on, |d| d.shadow(outer_ring(acc, 1.)))
                    .when(!on, |d| {
                        d.child(crate::motion::glow(None, fill2, crate::tokens::r2()))
                    })
                    .font_family(self.font_face(f.as_str(), cx))
                    .child(div().min_w(px(0.)).truncate().child(f.as_str()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update(cx, move |s| s.font_family = f)
                    }))
                    .into_any_element()
            })
            .collect();
        let size = s.font_size;
        row(
            t!("Terminal font"),
            t!("Applies to every pane. Monospace fonts only; a font that is not installed falls back to your system monospace."),
            cx,
        )
        // `.fonts`: `repeat(auto-fit, minmax(128px, 1fr))`, 6 apart.
        .child(
            div()
                .grid()
                .grid_cols(logic::grid_cols(
                    self.content_width(),
                    128.,
                    6.,
                    Some(TerminalFont::ALL.len()),
                ))
                .gap(z(6.))
                .children(fonts),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(z(12.))
                // `.lbl`: 13px, 500.
                .child(
                    div()
                        .text_size(z(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(t!("Size")),
                )
                .child(stepper_el(
                    "fontsize",
                    t!("Terminal font size"),
                    format!("{size} px"),
                    size <= FONT_SIZE_MIN,
                    size >= FONT_SIZE_MAX,
                    |this, d, cx| {
                        this.update(cx, move |s| {
                            s.font_size = (s.font_size + d).clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
                        })
                    },
                    cx,
                )),
        )
        .child(font_preview(
            self.font_face(s.font_family.as_str(), cx),
            s.font_size as f32,
            &term,
            theme.foreground,
        ))
        .into_any_element()
    }

    /// The family a font is drawn in: itself if installed, else the terminal's monospace.
    pub(super) fn font_face(&self, family: &str, cx: &App) -> SharedString {
        if self.installed_fonts.iter().any(|f| f == family) {
            SharedString::from(family.to_string())
        } else {
            crate::terminal::mono(cx)
        }
    }

    pub(super) fn accent_swatches(&self, picked: &AppTheme, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let current = self.config.settings.accent;
        let own = rgba_h(UiColors::from_vars(&wraithgrid_themes::theme_vars(&picked.theme)).accent);
        let (line2, hover_line) = (theme.foreground.opacity(0.13), theme.ring);
        let swatch = |a: Accent, color: Hsla, cx: &mut Context<Self>| {
            let on = current == a;
            let label = if a == Accent::Theme {
                t!("Theme accent").to_string()
            } else {
                let n = a.as_str();
                format!("{}{}", n[..1].to_uppercase(), &n[1..])
            };
            // `.accent`: 30px, the colour inside a 2px clear edge, a 1px `--line2` ring
            // (`--hover-line` under the pointer); chosen (parts.css): 2px of the page, then a
            // 2px ring of its `currentcolor` (#fff), and a check.
            let group = SharedString::from(format!("accent-sw-{}", a.as_str()));
            let ring = |inset: f32, width: f32, color: Hsla| {
                div()
                    .absolute()
                    .top(px(-inset))
                    .left(px(-inset))
                    .size(px(30. + 2. * inset))
                    .rounded_full()
                    .border(px(width))
                    .border_color(color)
            };
            div()
                .id(SharedString::from(format!("accent-{}", a.as_str())))
                .group(group.clone())
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .relative()
                .flex_none()
                .size(cpx(30.))
                .p(cpx(2.))
                .rounded_full()
                .cursor_pointer()
                .child(if on {
                    ring(4., 2., white())
                } else {
                    ring(1., 1., line2).group_hover(group, move |d| d.border_color(hover_line))
                })
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(color)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |d| {
                            d.children(crate::icons::named("Check", z(13.), white()))
                        }),
                )
                .tooltip(move |window, cx| crate::tooltip::tip(label.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.update(cx, move |s| s.accent = a)))
        };
        // `.accents`: 10 apart; `.accents-sep` 1 × 20 of `--line2`.
        div()
            .flex()
            .items_center()
            .gap(cpx(10.))
            .child(swatch(Accent::Theme, own, cx))
            .child(div().w(px(1.)).h(cpx(20.)).bg(line2))
            .children(
                Accent::ALL
                    .iter()
                    .filter(|a| **a != Accent::Theme)
                    .map(|a| swatch(*a, rgb(accent_swatch(*a)).into(), cx))
                    .collect::<Vec<_>>(),
            )
    }

    /// Theme: a card per theme drawn in its own colors, Import/Export/folder/reload, and the
    /// follow-the-OS switch (`ThemeRow`).
    pub(super) fn theme_row_with(
        &mut self,
        picked: &AppTheme,
        drawn: &ThemeFile,
        dark_os: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.config.settings.clone();
        let theme = cx.theme().clone();
        let follow = s.theme == ThemePreference::System;
        let dark =
            wraithgrid_themes::pick_theme(&self.themes, &s.theme_dark, ThemeName::Dark).clone();
        let light =
            wraithgrid_themes::pick_theme(&self.themes, &s.theme_light, ThemeName::Light).clone();
        let drawn_id = picked.id.clone();
        let cards: Vec<AnyElement> = self
            .themes
            .clone()
            .into_iter()
            .map(|t| {
                let on = t.id == drawn_id;
                let slot = follow && !on && (t.id == dark.id || t.id == light.id);
                let sub = format!(
                    "{}{}{}",
                    if t.mode == ThemeName::Dark {
                        t!("Dark")
                    } else {
                        t!("Light")
                    },
                    match (&t.author, wraithgrid_themes::of_plugin(&t.id)) {
                        _ if t.built_in => String::new(),
                        (Some(plugin), true) => format!(" · {plugin}"),
                        _ => format!(" {}", t!("· yours")),
                    },
                    if slot {
                        format!(
                            " {}",
                            if t.mode == ThemeName::Dark {
                                t!("· when the OS is dark")
                            } else {
                                t!("· when the OS is light")
                            }
                        )
                    } else {
                        String::new()
                    }
                );
                let title = match &t.author {
                    Some(a) => t!("{name} by {author}", name = t.name, author = a),
                    None => t.name.clone(),
                };
                let (pick, menu_id) = (t.clone(), t.id.clone());
                // `.thm`: the preview with its own ring, the name (and a check) and the kind
                // under it, no box around them.
                let edge = if on {
                    theme.foreground
                } else {
                    theme.foreground.opacity(0.12)
                };
                let hover_edge = theme.foreground.opacity(0.2);
                let group = SharedString::from(format!("theme-card-{}", t.id));
                div()
                    .id(SharedString::from(format!("theme-{}", t.id)))
                    .group(group.clone())
                    .role(Role::RadioButton)
                    .aria_label(t.name.clone())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .min_w(px(0.))
                    .pb(z(8.))
                    .flex()
                    .flex_col()
                    .gap(z(2.))
                    .cursor_pointer()
                    .tooltip(move |window, cx| crate::tooltip::tip(title.clone()).build(window, cx))
                    .child(theme_preview(&t.theme, on, edge).when(!on, |d| {
                        d.group_hover(group.clone(), move |d| d.border_color(hover_edge))
                    }))
                    .child(
                        div()
                            .mt(z(8.))
                            .mx(z(4.))
                            .flex()
                            .items_center()
                            .gap(z(6.))
                            .text_size(z(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(div().min_w(px(0.)).truncate().child(t.name.clone()))
                            .when(on, |d| {
                                d.children(crate::icons::named("Check", z(13.), theme.foreground))
                            }),
                    )
                    .child(
                        div()
                            .mx(z(4.))
                            .text_size(z(12.))
                            .text_color(super::faint(cx))
                            .truncate()
                            .child(sub),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_theme(&pick, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.confirm_delete = false;
                            this.theme_menu = Some((ThemeMenu::Card(menu_id.clone()), e.position));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let mode_now = if drawn.mode == ThemeName::Dark {
            ThemePreference::Dark
        } else {
            ThemePreference::Light
        };
        let note = if follow {
            t!("Your desktop is {dark_os} now. Dark uses {name}, light uses {name2}: pick a card of each kind to change them.", dark_os = if dark_os { t!("dark") } else { t!("light") }, name = dark.name, name2 = light.name)
        } else {
            t!("{name} is on for the whole app.", name = picked.name)
        };
        let problems = self.theme_problems.clone();
        row(
            t!("Theme"),
            t!("Built in, or your own: a theme is a small JSON file of colors you can import and share."),
            cx,
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    small_button("theme-browse", t!("Browse community…"), true, cx)
                        .aria_expanded(self.themes_gallery.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_themes_gallery(window, cx)
                        })),
                )
                .child(
                    small_button("theme-customize", t!("Customize…"), true, cx)
                        .aria_expanded(self.theme_editor.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_theme_editor(window, cx)
                        })),
                )
                .child(
                    small_button("theme-import", t!("Import theme…"), true, cx).on_click(
                        cx.listener(|this, _, window, cx| this.import_theme(window, cx)),
                    ),
                )
                .child(
                    super::screen::icon_button("theme-more", "More", t!("More theme actions"), 30., cx)
                        .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                            this.theme_menu = Some((ThemeMenu::Actions, e.position()));
                            cx.notify();
                        })),
                ),
        )
        .children(self.themes_gallery.clone())
        .children(self.theme_editor.as_ref().map(|(e, _)| e.clone()))
        // `.thm-grid`: `repeat(auto-fill, minmax(150px, 1fr))`, 14 apart.
        .child(
            div()
                .grid()
                .grid_cols(logic::grid_cols(self.content_width(), 150., 14., None))
                .gap(z(14.))
                .children(cards),
        )
        .child(
            Switch::new("theme-follow")
                .color(crate::theme::accent(cx))
                .checked(follow)
                .label(t!("Follow the OS light or dark setting"))
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    let next = if *on { ThemePreference::System } else { mode_now };
                    this.update(cx, move |s| s.theme = next);
                })),
        )
        .child(hint_owned(note, cx))
        .when_some(self.theme_error.clone(), |d, e| d.child(error_text(e, cx)))
        .when(!problems.is_empty(), |d| {
            d.child(
                div()
                    .id("theme-problems")
                    .role(Role::Status)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(crate::tokens::r2())
                    .border_1()
                    .border_color(theme.warning)
                    .text_xs()
                    .child(if problems.len() == 1 {
                        t!("A theme file could not be loaded:").to_string()
                    } else {
                        t!("{problems} theme files could not be loaded:", problems = problems.len())
                    })
                    .children(problems.into_iter().map(|p| {
                        div()
                            .flex()
                            .gap_1()
                            .child(div().font_family(crate::terminal::mono(cx)).child(p.file))
                            .child(format!("— {}", p.error))
                    })),
            )
        })
        .into_any_element()
    }

    /// The Theme row's menus, over a scrim that closes them.
    pub(super) fn theme_menu_layer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, at) = self.theme_menu.clone()?;
        let theme = cx.theme().clone();
        let size = window.viewport_size();
        // `.cm-it` (parts.css): 34px, 4px 12px 4px 10px, radius 7, `--fill2` under the
        // pointer; the icon in a 16px `--mu` column (`.cm-ic`), a danger row's in its colour.
        let (fill2, sep) = (super::fill2(cx), super::hair(cx));
        let item = |id: &'static str, glyph: &str, label: String, danger: bool| {
            let tint = if danger {
                theme.danger
            } else {
                theme.muted_foreground
            };
            div()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .min_h(z(34.))
                .pl(z(10.))
                .pr(z(12.))
                .py(z(4.))
                .flex()
                .items_center()
                .gap(z(8.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(None, fill2, crate::tokens::r2()))
                .when(danger, |d| d.text_color(theme.danger))
                .child(
                    div()
                        .w(z(16.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .children(crate::icons::named(glyph, z(14.), tint)),
                )
                .child(label)
        };
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.theme_menu = None;
            this.confirm_delete = false;
            cx.notify();
        };
        let ts = crate::theme::theme_settings(&self.config.settings);
        let dark_os = crate::theme::system_dark(window);
        let (picked, _) = wraithgrid_themes::drawn_theme(&self.themes, &ts, dark_os);
        let mut list = div()
            .id("theme-menu")
            .role(Role::Menu)
            .absolute()
            .left(at.x.min(size.width - cpx(250.)))
            .top(at.y.min(size.height - cpx(120.)))
            // `.cm`: 6px inside, radius 12, no border, the popover's edge and shadow.
            .w(cpx(240.))
            .p(z(6.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .text_size(z(13.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match menu {
            ThemeMenu::Actions => {
                let file = picked.theme.clone();
                list = list
                    .aria_label(t!("Theme actions"))
                    .child(
                        item(
                            "tm-export",
                            "Export",
                            t!("Export {name}…", name = picked.name),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            close(this, cx);
                            this.export_theme(file.clone(), cx);
                        })),
                    )
                    .child(
                        item(
                            "tm-folder",
                            "Folder",
                            t!("Open themes folder").into(),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            close(this, cx);
                            this.open_themes_folder(cx);
                        })),
                    )
                    .child(
                        item("tm-reload", "Restart", t!("Reload themes").into(), false).on_click(
                            cx.listener(move |this, _, window, cx| {
                                close(this, cx);
                                this.reload_themes();
                                crate::theme_editor::apply_settings(
                                    &this.config.settings,
                                    Some(window),
                                    cx,
                                );
                            }),
                        ),
                    );
            }
            ThemeMenu::Card(id) => {
                let t = self.themes.iter().find(|t| t.id == id).cloned()?;
                let (use_t, file, del) = (t.clone(), t.theme.clone(), t.id.clone());
                list = list
                    .aria_label(t!("Theme {name}", name = t.name))
                    .child(
                        item("tm-use", "Check", t!("Use this theme").into(), false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                close(this, cx);
                                this.choose_theme(&use_t, cx);
                            }),
                        ),
                    )
                    .child(
                        item(
                            "tm-card-export",
                            "Export",
                            if t.built_in {
                                t!("Export as a starting point…").into()
                            } else {
                                t!("Export…").into()
                            },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            close(this, cx);
                            this.export_theme(file.clone(), cx);
                        })),
                    )
                    // A plugin's goes with the plugin.
                    .when(!t.built_in && !wraithgrid_themes::of_plugin(&t.id), |d| {
                        d.child(div().h(px(1.)).my(z(4.)).bg(sep)).child(
                            item(
                                "tm-delete",
                                "Trash",
                                if self.confirm_delete {
                                    t!("Click again to delete").into()
                                } else {
                                    t!("Delete theme").into()
                                },
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if !this.confirm_delete {
                                        this.confirm_delete = true;
                                        return cx.notify();
                                    }
                                    close(this, cx);
                                    this.delete_theme(del.clone(), window, cx);
                                },
                            )),
                        )
                    });
            }
        }
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("theme-scrim")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| close(this, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, _, cx| close(this, cx)),
                        )
                        .child(list),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// `box-shadow: 0 0 0 <width> <color>`: a ring outside the element (GPUI paints a shadow under
/// the whole element, so the element itself must be opaque).
fn outer_ring(color: Hsla, width: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(width),
        inset: false,
    }]
}

fn rgba_h(c: wraithgrid_themes::Rgba) -> Hsla {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

/// A small window drawn in a theme's own colors: sidebar, a chat bubble, the accent.
fn theme_preview(t: &ThemeFile, on: bool, edge: Hsla) -> Div {
    let c = UiColors::from_vars(&wraithgrid_themes::theme_vars(t));
    // `.thm-ln`: the faint colour at 55%, the first sidebar line the text colour at 90%.
    let line = |color: Hsla, short: bool| {
        div().h(z(4.)).rounded(z(2.)).bg(color).map(|d| {
            if short {
                d.w(relative(0.6))
            } else {
                d.w_full()
            }
        })
    };
    let faint = rgba_h(c.faint).opacity(0.55);
    div()
        .h(z(78.))
        .w_full()
        .p(z(5.))
        .flex()
        .gap(z(4.))
        .overflow_hidden()
        .rounded(crate::tokens::r3())
        .bg(rgba_h(c.frame))
        // The ring: `--edge`, or 2px of the text colour on the chosen one.
        .border(z(if on { 2. } else { 1. }))
        .border_color(edge)
        .child(
            div()
                .w(relative(0.3))
                .h_full()
                .py(z(7.))
                .px(z(5.))
                .flex()
                .flex_col()
                .gap(z(5.))
                .rounded(crate::tokens::r1())
                .bg(rgba_h(c.sidebar))
                .child(line(rgba_h(c.text).opacity(0.9), false))
                .child(line(faint, false))
                .child(line(faint, true)),
        )
        .child(
            div()
                .flex_1()
                .h_full()
                .relative()
                .p(z(7.))
                .flex()
                .flex_col()
                .gap(z(5.))
                .rounded(crate::tokens::r1())
                .bg(rgba_h(c.bg))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .w(relative(0.45))
                            .h(z(10.))
                            .rounded(crate::tokens::r1())
                            .bg(rgba_h(c.raised)),
                    ),
                )
                .child(line(faint, false))
                .child(line(faint, true))
                .child(
                    div()
                        .absolute()
                        .right(z(7.))
                        .bottom(z(7.))
                        .size(z(14.))
                        .rounded_full()
                        .bg(rgba_h(c.accent)),
                ),
        )
}

/// A few lines of a claude session in the terminal font and colors (`.prev`).
fn font_preview(
    family: SharedString,
    size: f32,
    t: &wraithgrid_themes::TerminalTheme,
    fallback: Hsla,
) -> Stateful<Div> {
    let hex = |h: &str| crate::shell::parse_hex(h).unwrap_or(fallback);
    let (fg, dim, acc, ok) = (
        hex(&t.foreground),
        hex(&t.ansi[8]),
        hex(&t.cursor),
        hex(&t.ansi[2]),
    );
    let span = |text: &'static str, color: Hsla| div().text_color(color).child(text);
    let line = || div().flex().whitespace_nowrap();
    div()
        .id("font-preview")
        .role(Role::Group)
        .aria_label(t!("Font preview"))
        .p_3()
        .rounded(crate::tokens::r2())
        .bg(hex(&t.background))
        .font_family(family)
        .text_size(px(size))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            line()
                .child(span("> ", acc))
                .child(span(t!("fix the failing auth test"), fg)),
        )
        .child(
            line()
                .child(span("● ", ok))
                .child(span("Bash", fg))
                .child(span("(pnpm test auth)", dim)),
        )
        .child(
            line()
                .child(span("  ⎿  ", dim))
                .child(span("PASS", ok))
                .child(span(" src/auth/auth.controller.spec.ts", dim)),
        )
        .child(line().child(span(
            "  13 + import { Throttle } from '@nestjs/throttler';",
            ok,
        )))
        .child(line().child(span("  0O 1lI {}[] => !== ─│╭╮ ✻ ⎿", dim)))
}
