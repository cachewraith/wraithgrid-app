//! The one menu every popup uses (`ContextMenu.tsx`): the pane menu, the top row's ⋯, the Git
//! menu and the sidebar's project and account menus. Rows with an icon, a second line, a
//! shortcut and a check; headings and dividers. It takes the keyboard when it opens: ↑/↓ move,
//! Enter picks, Esc or Tab closes; then the keyboard goes back to the focused pane.

use crate::tokens::cpx;
use std::rc::Rc;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::icons::{small, z, Glyph};
use super::sidebar::pal;
use super::Shell;

/// One row (`MenuItem`).
pub(super) struct MenuItem<A> {
    pub label: String,
    pub icon: Option<AnyElement>,
    /// A quieter second line (an account's plan); `sub_warn` draws it amber.
    pub sub: Option<String>,
    pub sub_warn: bool,
    /// The item's shortcut, at the end.
    pub kbd: Option<String>,
    /// A quiet word at the end (`.cm-note`: a count, an email, a wake time); `note_warn`
    /// draws it amber ("Login needed").
    pub note: Option<String>,
    pub note_warn: bool,
    /// The current choice: filled, with a check at the end.
    pub checked: bool,
    /// A small heading above this row, starting a section.
    pub heading: Option<&'static str>,
    /// A line above this row.
    pub divider: bool,
    pub danger: bool,
    pub disabled: bool,
    pub act: A,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<String>, act: A) -> Self {
        MenuItem {
            label: label.into(),
            icon: None,
            sub: None,
            sub_warn: false,
            kbd: None,
            note: None,
            note_warn: false,
            checked: false,
            heading: None,
            divider: false,
            danger: false,
            disabled: false,
            act,
        }
    }

    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn kbd(mut self, kbd: impl Into<String>) -> Self {
        let kbd = kbd.into();
        self.kbd = (!kbd.is_empty()).then_some(kbd);
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        let note = note.into();
        self.note = (!note.is_empty()).then_some(note);
        self
    }

    pub fn sub(mut self, sub: impl Into<String>) -> Self {
        self.sub = Some(sub.into());
        self
    }
}

/// The open menu's keyboard: which row is lit, and focus handed over or back.
#[derive(Default)]
pub(super) struct MenuNav {
    focus: Option<FocusHandle>,
    /// The lit row, by index among all rows.
    lit: Option<usize>,
    /// Lit rows show only once the keyboard moved (`:focus-visible`).
    keys: bool,
    /// A menu just opened: focus it when it is drawn.
    take_focus: bool,
    /// A menu just closed: the keyboard goes back to the focused pane.
    give_back: bool,
}

/// What a row does, once picked.
pub(super) type MenuRun<A> = fn(&mut Shell, A, &mut Window, &mut Context<Shell>);

impl Shell {
    /// A menu opened: it takes the keyboard on its first frame. `keys`: opened from the
    /// keyboard (Shift+F10), so its first row shows lit.
    pub(super) fn menu_opened(&mut self, keys: bool) {
        self.menu_nav.take_focus = true;
        self.menu_nav.lit = None;
        self.menu_nav.keys = keys;
    }

    pub(super) fn menus_open(&self) -> bool {
        self.pane_menu.is_some()
            || self.utility_menu.is_some()
            || self.git_menu.is_some()
            || self.actions_menu_open()
            || self.layout_menu_open()
            || self.tab_menu_open()
            || self.sidebar_popup_open()
            || self.sidebar.drawer
    }

    /// Every popup menu closed (pane, ⋯, Git, sidebar); the keyboard goes back to the pane.
    pub(super) fn close_menus(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.pane_menu.take().is_some()
            | self.utility_menu.take().is_some()
            | self.git_menu.take().is_some()
            | self.close_actions_menu()
            | self.close_layout_menu()
            | self.close_tab_menu()
            | self.close_side_menu();
        if open {
            self.menu_nav.give_back = true;
            self.menu_nav.lit = None;
            cx.notify();
        }
        open
    }

    /// Per frame, after the menus are drawn: a closed menu hands the keyboard back.
    pub(super) fn menu_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.menu_nav.give_back) || self.modal.is_some() {
            return;
        }
        // Only when nothing else took it: a picked item may have opened a screen.
        let mine = self
            .menu_nav
            .focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window));
        if !mine && window.focused(cx).is_some() {
            return;
        }
        if let Some(id) = self.focused.clone() {
            self.focus_pane_view(&id, window, cx);
        }
    }

    /// The menu card: rows from `items`, `width` CSS px (else at least 210), picks run `run`.
    #[allow(clippy::too_many_arguments)]
    /// An open menu at a point of the window, over a scrim that closes it.
    pub(super) fn menu_layer(
        &mut self,
        id: &'static str,
        at: Point<Pixels>,
        card: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = window.viewport_size();
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.close_menus(cx);
            };
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id(id)
                    .occlude()
                    .w(size.width)
                    .h(size.height)
                    .on_mouse_down(MouseButton::Left, cx.listener(close))
                    .on_mouse_down(MouseButton::Right, cx.listener(close))
                    .child(
                        anchored()
                            .position(at)
                            .snap_to_window_with_margin(cpx(4.))
                            .child(card),
                    ),
            ),
        )
        .with_priority(3)
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn menu_card<A: Clone + 'static>(
        &mut self,
        id: &'static str,
        label: &'static str,
        items: Vec<MenuItem<A>>,
        width: Option<f32>,
        run: MenuRun<A>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = self.menu_card_inner(id, label, items, width, run, window, cx);
        // `refresh-pop`: menus fade in and rise 4px over 130ms on `--ui-ease`.
        crate::motion::rise(
            div().child(card),
            SharedString::from(format!("menu-{id}")),
            130,
            4.,
            crate::motion::glide_ease(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_card_inner<A: Clone + 'static>(
        &mut self,
        id: &'static str,
        label: &'static str,
        items: Vec<MenuItem<A>>,
        width: Option<f32>,
        run: MenuRun<A>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = pal(cx);
        // Faint text sits on the raised card a step stronger (`--fa-up`, parts.css).
        let fa = p.mu.opacity(0.89);
        // `--fill2`: a lit or hovered row.
        let fill2 = p.tx.opacity(0.105);
        let focus = self
            .menu_nav
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if std::mem::take(&mut self.menu_nav.take_focus) {
            window.focus(&focus, cx);
        }
        let acts: Rc<Vec<Option<A>>> = Rc::new(
            items
                .iter()
                .map(|it| (!it.disabled).then(|| it.act.clone()))
                .collect(),
        );
        // The first enabled row is lit to start with, as the first item takes focus.
        let lit = self
            .menu_nav
            .lit
            .filter(|i| acts.get(*i).is_some_and(Option::is_some))
            .or_else(|| acts.iter().position(Option::is_some));
        self.menu_nav.lit = lit;
        let show_lit = self.menu_nav.keys;
        // `.acct-menu` (polish.css): one-line rows sit at 11px with a 15px gap, and the menu
        // scrolls past min(520px, the window less 80px).
        let acct = label == t!("Accounts");
        let max_h =
            (window.viewport_size().height - cpx(80.)).min(z(520.).to_pixels(window.rem_size()));
        let icons = items.iter().any(|it| it.icon.is_some());
        let rows = items.into_iter().enumerate().map(|(i, it)| {
            let act = it.act.clone();
            let color = if it.disabled {
                fa
            } else if it.danger {
                p.err
            } else {
                p.tx
            };
            let two = it.sub.is_some();
            let on = show_lit && lit == Some(i);
            div()
                .flex()
                .flex_col()
                // Never a line above the first row (`it.divider && i > 0`).
                .when(it.divider && i > 0, |d| {
                    d.child(div().h(px(1.)).mx(z(4.)).my(z(5.)).bg(p.tx.opacity(0.08)))
                })
                .when_some(it.heading, |d, h| {
                    d.child(
                        div()
                            .px(z(8.))
                            .pt(z(6.))
                            .pb(z(4.))
                            .text_size(z(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fa)
                            .child(h),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-{i}")))
                        .role(Role::MenuItem)
                        .aria_label(it.label.clone())
                        .min_h(z(if two { 44. } else { 30. }))
                        .flex()
                        .items_center()
                        .gap(z(if acct && !two { 15. } else { 10. }))
                        .py(z(if two { 6. } else { 4. }))
                        .pl(z(if two {
                            6.
                        } else if acct {
                            11.
                        } else {
                            10.
                        }))
                        .pr(z(if two { 10. } else { 12. }))
                        .rounded(crate::tokens::radius(crate::tokens::R2))
                        .text_size(z(crate::tokens::TEXT_UI))
                        .text_color(color)
                        .when(it.checked, |d| d.bg(p.sel))
                        .when(it.disabled && on, |d| d.bg(fill2))
                        .when(!it.checked && !it.disabled, |d| {
                            crate::motion::hover_fill(
                                d,
                                format!("{id}-{i}-fill"),
                                on.then_some(fill2),
                                fill2,
                            )
                        })
                        .when(!it.disabled, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    run(this, act.clone(), window, cx)
                                }))
                        })
                        .when(icons, |d| {
                            d.child(
                                div()
                                    .w(z(if two { 26. } else { 16. }))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .children(it.icon),
                            )
                        })
                        .child(if two {
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(it.label),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(z(12.))
                                        .text_color(if it.sub_warn { p.warn } else { fa })
                                        .child(it.sub.unwrap_or_default()),
                                )
                        } else if it.note.is_some() {
                            // `.cm-note` gives way first (ellipsis); the label keeps its words.
                            div().flex_none().child(it.label)
                        } else {
                            div().flex_1().min_w(px(0.)).truncate().child(it.label)
                        })
                        .when_some(it.note, |d, n| {
                            d.child(
                                div()
                                    .ml_auto()
                                    .min_w(px(0.))
                                    // A warning is always there to read in full.
                                    .when(it.note_warn, |d| d.flex_none())
                                    .pl(z(16.))
                                    .truncate()
                                    .text_size(z(12.))
                                    .text_color(if it.note_warn { p.warn } else { fa })
                                    .child(n),
                            )
                        })
                        .when_some(it.kbd, |d, k| {
                            d.child(
                                div()
                                    .flex_none()
                                    .pl(z(16.))
                                    .text_size(z(12.))
                                    .text_color(fa)
                                    .child(k),
                            )
                        })
                        .when(it.checked, |d| d.child(small(Glyph::Check, p.tx, p.panel))),
                )
        });
        let keys_acts = acts.clone();
        div()
            .id(id)
            .role(Role::Menu)
            .aria_label(label)
            .track_focus(&focus)
            .occlude()
            .min_w(z(210.))
            .when_some(width, |d, w| d.w(z(w)))
            .when(acct, |d| d.max_h(max_h).overflow_y_scroll())
            .p(z(6.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .text_color(p.tx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let enabled: Vec<usize> = keys_acts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, a)| a.as_ref().map(|_| i))
                    .collect();
                let at = this
                    .menu_nav
                    .lit
                    .and_then(|l| enabled.iter().position(|i| *i == l));
                match e.keystroke.key.as_str() {
                    "escape" | "tab" => {
                        this.close_menus(cx);
                    }
                    "down" | "up" if !enabled.is_empty() => {
                        let n = enabled.len();
                        let next = match (at, e.keystroke.key == "down") {
                            (Some(a), true) => (a + 1) % n,
                            (Some(a), false) => (a + n - 1) % n,
                            (None, true) => 0,
                            (None, false) => n - 1,
                        };
                        this.menu_nav.lit = Some(enabled[next]);
                        this.menu_nav.keys = true;
                        cx.notify();
                    }
                    "enter" | "space" => {
                        if let Some(act) = this
                            .menu_nav
                            .lit
                            .and_then(|l| keys_acts.get(l).cloned().flatten())
                        {
                            run(this, act, window, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .children(rows)
    }
}
