//! The Actions button (`ActionsButton.tsx`, #226): the active project's saved commands, each
//! opened in a new terminal in the project's folder (`run_project_action`). It sits in the grid's
//! top row, the project page's and a lone chat's header; hidden while the project has none, and
//! the actions are edited on the project page.

use crate::tokens::cpx;
use std::cell::RefCell;
use std::rc::Rc;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::icons::{small, z, Glyph};
use super::menu::MenuItem;
use super::sidebar::pal;
use super::{bounds_probe, Shell};
use crate::a11y::A11y as _;

/// The menu's width (`WIDTH`).
const MENU_W: f32 = 260.0;

/// The menu while open, at a point of the window, and where the button was drawn.
#[derive(Default)]
pub(super) struct ActionsMenu {
    at: Option<Point<Pixels>>,
    bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

/// What a row of the menu does.
#[derive(Clone)]
enum Act {
    Run(String, String),
    Edit(String),
}

impl Shell {
    /// The menu closed (with every other menu, `close_menus`); true when it was open.
    pub(super) fn close_actions_menu(&mut self) -> bool {
        self.actions_menu.at.take().is_some()
    }

    pub(super) fn actions_menu_open(&self) -> bool {
        self.actions_menu.at.is_some()
    }

    /// The button and, while open, its menu; None while the project has no actions. `solo`: in
    /// a lone chat's header, where it keeps to its size so the title keeps its room.
    pub(super) fn actions_button(
        &mut self,
        solo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ws = self.config().active();
        if ws.actions.is_empty() {
            return None;
        }
        let (ws_id, n) = (ws.id.clone(), ws.actions.len());
        let p = pal(cx);
        let viewport = window.viewport_size();
        let open = self.actions_menu.at.is_some();
        let menu = self.actions_menu.at.map(|at| {
            let items = self.actions_items(cx);
            let card = self.menu_card(
                "actions-menu",
                t!("Actions"),
                items,
                Some(MENU_W),
                |this, act, window, cx| {
                    this.close_menus(cx);
                    match act {
                        Act::Run(ws, id) => this.run_project_action(&ws, &id, window, cx),
                        Act::Edit(ws) => this.open_project_page(ws, window, cx),
                    }
                },
                window,
                cx,
            );
            anchored()
                .position(at)
                .snap_to_window_with_margin(cpx(4.))
                .child(card)
        });
        let bounds = self.actions_menu.bounds.clone();
        let tip = t!("Run a project action in a new terminal");
        // In a row of tabs the icon alone; its name is in the tooltip.
        let words = !solo;
        Some(
            // `.top-git.top-act` (parts.css): as the Git button, the Terminal icon and "Actions".
            div()
                .id(if solo {
                    "actions-button-solo"
                } else {
                    "actions-button"
                })
                .a11y_toggle(t!("Actions: {n}", n = n), open)
                .occlude()
                .flex_none()
                .h(z(28.))
                .px(z(if solo { 6. } else { 9. }))
                .flex()
                .items_center()
                .gap(z(6.))
                .rounded(crate::tokens::radius(crate::tokens::R2))
                .text_size(z(12.))
                .text_color(if open { p.tx } else { p.mu })
                .cursor_pointer()
                .when(open, |d| d.bg(p.tx.opacity(0.06)))
                .child(crate::motion::glow(
                    None,
                    p.tx.opacity(0.105),
                    crate::tokens::radius(crate::tokens::R2),
                ))
                .hover(|d| d.text_color(p.tx))
                .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                .child(bounds_probe(self.actions_menu.bounds.clone()))
                .child(small(Glyph::Terminal, p.mu, p.bg))
                .when(words, |d| {
                    d.child(
                        div()
                            .font_family(crate::fonts::ui())
                            .text_size(z(13.))
                            .child(t!("Actions")),
                    )
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if open {
                        this.close_menus(cx);
                        return;
                    }
                    this.close_menus(cx);
                    let b = *bounds.borrow();
                    let (left, bottom) = b.map_or(
                        (e.position().x - cpx(12.), e.position().y + cpx(14.)),
                        |b| (b.left(), b.bottom()),
                    );
                    let x = left
                        .min(
                            window.viewport_size().width
                                - z(MENU_W + 8.).to_pixels(window.rem_size()),
                        )
                        .max(cpx(8.));
                    this.actions_menu.at = Some(point(x, bottom + cpx(6.)));
                    this.menu_opened(e.is_keyboard());
                    cx.notify();
                }))
                .when_some(menu, |d, menu| {
                    // A scrim over the window closes the menu on any click outside it.
                    d.child(
                        deferred(
                            anchored().position(point(px(0.), px(0.))).child(
                                div()
                                    .id(SharedString::from(format!("actions-scrim-{ws_id}")))
                                    .occlude()
                                    .w(viewport.width)
                                    .h(viewport.height)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.close_menus(cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, _, _, cx| {
                                            this.close_menus(cx);
                                        }),
                                    )
                                    .child(menu),
                            ),
                        )
                        .with_priority(3),
                    )
                })
                .into_any_element(),
        )
    }

    /// Debug builds: `WRAITHGRID_OPEN=actions-menu` opens the menu under the button once the
    /// window is drawn.
    pub(super) fn open_actions_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                let b = *this.actions_menu.bounds.borrow();
                if let Some(b) = b {
                    this.actions_menu.at = Some(point(b.left(), b.bottom() + cpx(6.)));
                    this.menu_opened(true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// One row per action (its command under it), then "Edit actions…" on the project page.
    fn actions_items(&self, cx: &App) -> Vec<MenuItem<Act>> {
        let p = pal(cx);
        let ws = self.config().active();
        let mut items: Vec<MenuItem<Act>> = ws
            .actions
            .iter()
            .map(|a| {
                MenuItem::new(a.name.clone(), Act::Run(ws.id.clone(), a.id.clone()))
                    .icon(small(Glyph::Terminal, p.mu, p.panel))
                    .sub(a.command.clone())
            })
            .collect();
        let edit = small(Glyph::Rename, p.mu, p.panel);
        items.push(MenuItem {
            divider: true,
            ..MenuItem::new(t!("Edit actions…"), Act::Edit(ws.id.clone())).icon(edit)
        });
        items
    }
}
