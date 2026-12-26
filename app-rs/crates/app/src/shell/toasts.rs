//! In-app notes (`Toasts.tsx`, Settings → In-app notes, #222): a chat finished, waits for an
//! approval or nears its limit while another one is in view. Plain rows in the window's
//! corner, the newest 3; each goes after 5 s, never while the pointer is on it (the 5 s start
//! again when it leaves); a click shows that chat.

use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::icons::z;
use super::sidebar::pal;
use super::Shell;
use crate::a11y::A11y as _;

/// `TOAST_MS` and `TOASTS_MAX`.
const TOAST_MS: u64 = 5000;
const TOASTS_MAX: usize = 3;

struct Toast {
    id: u64,
    pane: String,
    title: String,
    body: String,
    /// Bumped when the pointer comes or goes: an older timer finds it changed and does nothing.
    timer: u64,
    hover: bool,
}

#[derive(Default)]
pub(super) struct Toasts {
    list: Vec<Toast>,
    seq: u64,
}

impl Shell {
    /// `showToast`: a note for `pane`, in place of the one it already had; the newest few only.
    pub(super) fn show_toast(
        &mut self,
        pane: &str,
        title: String,
        body: String,
        cx: &mut Context<Self>,
    ) {
        let t = &mut self.toasts;
        t.seq += 1;
        let id = t.seq;
        t.list.retain(|n| n.pane != pane);
        t.list.push(Toast {
            id,
            pane: pane.to_string(),
            title,
            body,
            timer: 0,
            hover: false,
        });
        let over = t.list.len().saturating_sub(TOASTS_MAX);
        t.list.drain(..over);
        self.start_toast_timer(id, cx);
        cx.notify();
    }

    /// Closes the note `TOAST_MS` from now, unless the pointer came onto it meanwhile.
    fn start_toast_timer(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(timer) = self
            .toasts
            .list
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.timer)
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(TOAST_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                let list = &mut this.toasts.list;
                let before = list.len();
                list.retain(|n| n.id != id || n.timer != timer || n.hover);
                if list.len() != before {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hover_toast(&mut self, id: u64, hover: bool, cx: &mut Context<Self>) {
        let Some(n) = self.toasts.list.iter_mut().find(|n| n.id == id) else {
            return;
        };
        if n.hover == hover {
            return;
        }
        n.hover = hover;
        n.timer += 1;
        if !hover {
            self.start_toast_timer(id, cx);
        }
        cx.notify();
    }

    /// `closeToast(id, open)`: gone, and with `open` its chat is shown.
    fn close_toast(&mut self, id: u64, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.toasts.list.iter().position(|n| n.id == id) else {
            return;
        };
        let n = self.toasts.list.remove(at);
        if open && n.pane == super::bots::NOTICE {
            self.show_bots_page(window, cx);
        } else if open && n.pane == super::plugins::NOTICE {
            self.show_plugins_page(window, cx);
        } else if open {
            let ws = self
                .config()
                .workspaces
                .iter()
                .find(|w| w.panes.iter().any(|p| p.id == n.pane))
                .map(|w| w.id.clone());
            if let Some(ws) = ws {
                self.reveal_chat(&ws, &n.pane, window, cx);
            }
        }
        cx.notify();
    }

    /// `.toasts`: 18px from the right, 132px up (over a chat's message box, so its Send and
    /// Stop stay in reach), `min(340px, 100vw - 28px)` wide; one card, rows on hairlines.
    pub(super) fn toasts_layer(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.toasts.list.is_empty() {
            return None;
        }
        let p = pal(cx);
        let hair = p.tx.opacity(0.08);
        let zoom = self.config().settings.ui_zoom as f32;
        let viewport = window.viewport_size();
        let w = (340. * zoom).min(f32::from(viewport.width) - 28.);
        let rows = self.toasts.list.iter().enumerate().map(|(i, n)| {
            let id = n.id;
            crate::motion::rise(
                div()
                    .id(SharedString::from(format!("toast-{id}")))
                    .a11y_button(format!("{} {}", n.title, n.body))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .min_w_0()
                    .px(z(14.))
                    .py(z(8.))
                    .cursor_pointer()
                    .when(i > 0, |d| d.border_t_1().border_color(hair))
                    .child(crate::motion::glow(None, p.hover, px(0.)))
                    .tooltip(|window, cx| {
                        crate::tooltip::tip(t!("Show this chat")).build(window, cx)
                    })
                    .on_hover(
                        cx.listener(move |this, h: &bool, _, cx| this.hover_toast(id, *h, cx)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_toast(id, true, window, cx)
                    }))
                    .child(
                        div()
                            .truncate()
                            .text_size(z(13.))
                            .text_color(p.tx)
                            .child(n.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(z(12.))
                            .text_color(p.mu)
                            .child(n.body.clone()),
                    ),
                // `undo-in` over `--ui-time`: it fades in from 4px up.
                SharedString::from(format!("toast-in-{id}")),
                180,
                -4.,
                crate::motion::ui_ease(),
            )
        });
        let card = div()
            .id("toasts")
            .role(Role::Status)
            .aria_label(t!("Notes"))
            .occlude()
            .w(px(w))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r2())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .overflow_hidden()
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(point(
                        viewport.width - px(18. * zoom + w),
                        viewport.height - px(132. * zoom),
                    ))
                    .anchor(Anchor::BottomLeft)
                    .child(card),
            )
            .with_priority(6)
            .into_any_element(),
        )
    }
}
