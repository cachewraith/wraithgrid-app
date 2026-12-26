//! The shortcuts sheet (`ShortcutsSheet.tsx`): the keymap as it is now, by group (App, Chat,
//! Terminal, Panels): every command with a key (rebound ones with their new keys, " · in a
//! chat" where they only work there), then the fixed keys. Opened by its own shortcut (which
//! also closes it) and the command palette.

use crate::tokens::cpx;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::{t, tr};

use crate::a11y::A11y as _;
use crate::keymap::{entries, MAC};
use crate::settings::logic::{fixed_rows, shortcut_group, when_label, SHORTCUT_GROUPS};
use wraithgrid_core::config::ShortcutSetting;
use wraithgrid_core::shortcuts::{binding_keys, label, Entry};
use wraithgrid_core::types::{ShortcutId, ShortcutWhen};

pub enum ShortcutsSheetEvent {
    Close,
}

pub struct ShortcutsSheet {
    focus: FocusHandle,
    entries: Vec<(ShortcutId, Entry)>,
}

impl ShortcutsSheet {
    pub fn new(saved: &[(ShortcutId, ShortcutSetting)], cx: &mut Context<Self>) -> Self {
        ShortcutsSheet {
            focus: cx.focus_handle(),
            entries: entries(saved),
        }
    }

    /// One group's rows: label, where it works (None: anywhere), keys.
    fn rows(&self, group: &str) -> Vec<(String, Option<String>, Vec<String>)> {
        let mut rows: Vec<_> = ShortcutId::ALL
            .iter()
            // Alt+↑/↓ are one fixed row ("Move the focused project up / down").
            .filter(|id| {
                !matches!(id, ShortcutId::MoveProjectUp | ShortcutId::MoveProjectDown)
                    && shortcut_group(**id) == group
            })
            .filter_map(|id| {
                let (_, e) = self.entries.iter().find(|(i, _)| i == id)?;
                let chord = e.chord.as_ref()?;
                let when =
                    (e.when != ShortcutWhen::Always).then(|| when_label(e.when).to_lowercase());
                Some((label(*id).to_string(), when, binding_keys(chord, MAC)))
            })
            .collect();
        rows.extend(
            fixed_rows(MAC)
                .into_iter()
                .filter(|(_, g, _)| *g == group)
                .map(|(l, _, keys)| (l.to_string(), None, keys)),
        );
        rows
    }
}

impl EventEmitter<ShortcutsSheetEvent> for ShortcutsSheet {}

impl Focusable for ShortcutsSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// One key cap (`.keys kbd`): 24px high, at least 26px wide, on `--fill2`, no border, 12px in
/// the UI font.
pub(crate) fn kbd(key: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_none()
        .min_w(cpx(26.))
        .h(cpx(24.))
        .px(cpx(7.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::tokens::r2())
        .bg(theme.foreground.opacity(0.105))
        .text_size(cpx(12.))
        .text_color(theme.foreground)
        .font_family(crate::fonts::ui())
        .child(key.into())
}

/// Key caps for a list of keys (`.keys`, 4px apart); `…` and `/` stay plain text between them.
pub(crate) fn key_caps(keys: &[String], cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(cpx(4.))
        .children(keys.iter().map(|k| {
            if k == "…" || k == "/" {
                div().text_size(cpx(12.)).child(k.clone())
            } else {
                kbd(k.clone(), cx)
            }
        }))
}

impl Render for ShortcutsSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = crate::page::pal(cx);
        // Faint text on the raised sheet (`--fa-up`).
        let fa = theme.muted_foreground.opacity(0.89);
        let sections =
            SHORTCUT_GROUPS.iter().filter_map(|group| {
                let rows = self.rows(group);
                if rows.is_empty() {
                    return None;
                }
                Some(
                    div()
                        .id(SharedString::from(format!("scl-{group}")))
                        .role(Role::Group)
                        .aria_label(tr(group))
                        .flex()
                        .flex_col()
                        // `.scl + .scl`: 14px between groups.
                        .when(*group != SHORTCUT_GROUPS[0], |d| d.mt(cpx(14.)))
                        .child(
                            div()
                                .py(cpx(6.))
                                .text_size(cpx(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fa)
                                .child(tr(group)),
                        )
                        .children(rows.into_iter().map(|(label, when, keys)| {
                            div()
                                .min_h(cpx(46.))
                                .py(cpx(4.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(cpx(16.))
                                .border_t_1()
                                .border_color(p.hair)
                                .text_size(cpx(13.))
                                .child(div().flex().flex_wrap().child(label).when_some(
                                    when,
                                    |d, w| {
                                        d.child(
                                            div()
                                                .text_size(cpx(13.))
                                                .text_color(theme.muted_foreground.opacity(0.72))
                                                .child(format!("\u{a0}· {w}")),
                                        )
                                    },
                                ))
                                .child(key_caps(&keys, cx))
                        })),
                )
            });
        div()
            .track_focus(&self.focus)
            .w(cpx(440.))
            .max_w(crate::page::fit(window))
            // The body scrolls when the window is short (the dialog keeps 64px above and below).
            .max_h(window.viewport_size().height - cpx(128.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(ShortcutsSheetEvent::Close);
                }
            }))
            // `.dlg-hd`: 24 24 8, the 17px title, the close button.
            .child(
                div()
                    .flex_none()
                    .pt(cpx(24.))
                    .px(cpx(24.))
                    .pb(cpx(8.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(cpx(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t!("Keyboard shortcuts")),
                    )
                    .child(
                        div()
                            .id("shortcuts-x")
                            .a11y_button(t!("Close (Esc)"))
                            .size(cpx(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::tokens::r2())
                            .cursor_pointer()
                            .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
                            .tooltip(|window, cx| {
                                crate::tooltip::tip(t!("Close (Esc)")).build(window, cx)
                            })
                            .children(crate::icons::named(
                                "Close",
                                cpx(16.),
                                theme.muted_foreground,
                            ))
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ShortcutsSheetEvent::Close)),
                            ),
                    ),
            )
            // `.dlg-bd`: 16 24 24, no gap; the groups scroll when the window is short.
            .child(
                div()
                    .id("shortcuts-body")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .pt(cpx(16.))
                    .px(cpx(24.))
                    .pb(cpx(24.))
                    .flex()
                    .flex_col()
                    .children(sections),
            )
            // `.dlg-ft`: 4 24 18, no line; the hint, then Done.
            .child(
                div()
                    .flex_none()
                    .pt(cpx(4.))
                    .px(cpx(24.))
                    .pb(cpx(18.))
                    .flex()
                    .items_center()
                    .gap(cpx(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(cpx(13.))
                            .text_color(theme.muted_foreground.opacity(0.72))
                            .child(t!("Change them in Settings → Keyboard.")),
                    )
                    .child(
                        crate::page::btn(
                            "shortcuts-done",
                            t!("Done"),
                            None,
                            crate::page::Btn::Plain,
                            false,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ShortcutsSheetEvent::Close))),
                    ),
            )
    }
}
