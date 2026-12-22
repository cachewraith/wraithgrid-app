//! "Message sent while it works" (Settings → Chat, `whileWorking`; 2.16 `lib/chat-queue.ts`,
//! `ChatView.tsx`): claude and codex take a message into the running turn (steer); with "Waits
//! for the turn to end", or a CLI that can't (agy), it waits above the box as a row with
//! Cancel and Send now, and goes by itself when the turn ends. A turn that was stopped or
//! failed leaves the rest to the user. The rows share the `.cqueue` look with Send later.

use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::composer::{turn_failed, waits_its_turn};
use wraithgrid_chat::ChatImage;

use super::ChatView;
use crate::page::{btn, Btn};

/// A message waiting for the turn to end.
pub(super) struct Waiting {
    id: u64,
    text: String,
    images: Vec<(ChatImage, Arc<Image>)>,
    files: Vec<String>,
}

#[derive(Default)]
pub(super) struct WaitQueue {
    items: Vec<Waiting>,
    next: u64,
    /// The running turn was stopped: its end sends nothing (`stoppedTurns`).
    stopped: bool,
}

impl WaitQueue {
    pub fn push(&mut self, text: String, images: Vec<(ChatImage, Arc<Image>)>, files: Vec<String>) {
        self.next += 1;
        self.items.push(Waiting {
            id: self.next,
            text,
            images,
            files,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// A new conversation or a closed chat: nothing waits any more.
    pub fn clear(&mut self) {
        self.items.clear();
        self.stopped = false;
    }

    /// Whether the turn that ended was stopped; asked once.
    pub fn take_stopped(&mut self) -> bool {
        std::mem::take(&mut self.stopped)
    }

    /// Stop was pressed while a turn ran.
    pub fn turn_stopped(&mut self) {
        self.stopped = true;
    }
}

/// `.cqueue`: a row above the box between two `--line` hairlines, 6px 4px 6px 10px, gap 10,
/// `--fa`; an 14px clock, the text in `--mu` (one line), when in 11px mono, then its buttons.
pub(super) fn cqueue_row(
    id: impl Into<ElementId>,
    label: &str,
    text: String,
    when: String,
    buttons: Vec<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let p = crate::page::pal(cx);
    let tip: SharedString = text.clone().into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(label.to_string())
        .mb(px(8.))
        .pl(px(10.))
        .pr(px(4.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_t_1()
        .border_b_1()
        .border_color(p.hair)
        .text_size(px(13.))
        .text_color(p.fa)
        .child(super::ic::ic("Clock", 14., p.fa))
        .child(
            div()
                .id("cqueue-t")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(p.mu)
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(text),
        )
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(11.))
                .font_family(crate::terminal::mono(cx))
                .child(when),
        )
        .children(buttons)
}

impl ChatView {
    /// Whether a message sent now waits for the running turn to end.
    pub(super) fn waits_its_turn(&self) -> bool {
        // The running process has the old mode: nothing more goes to it.
        self.halt.holds(self.thread.busy)
            || waits_its_turn(
                &super::prefs::get().while_working,
                &self.setup.cli,
                self.thread.busy,
                self.waiting.items.len(),
            )
    }

    /// Whether a message sent now joins the running turn (the Send button's tooltip).
    pub(super) fn steers(&self) -> bool {
        !waits_its_turn(
            &super::prefs::get().while_working,
            &self.setup.cli,
            self.thread.busy,
            0,
        )
    }

    /// The turn ended: the first waiting message goes, unless the turn was stopped or failed.
    pub(super) fn turn_end_waiting(&mut self, cx: &mut Context<Self>) {
        let stopped = self.waiting.take_stopped();
        // Something skipped waits for a decision first (#264).
        let undecided = !self.thread.denied.is_empty();
        if stopped || undecided || turn_failed(&self.thread.items) || self.thread.busy {
            return;
        }
        if let Some(first) = self.waiting.items.first().map(|w| w.id) {
            self.send_waiting(first, cx);
        }
    }

    /// Send now: the message goes to the CLI (it joins the turn, or starts the next one).
    fn send_waiting(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.halt.holds(self.thread.busy) {
            return;
        }
        let Some(at) = self.waiting.items.iter().position(|w| w.id == id) else {
            return;
        };
        let w = self.waiting.items.remove(at);
        let text = w.text.clone();
        if self.deliver(w.text, w.images, w.files, cx) {
            cx.emit(super::ChatViewEvent::Submitted { text });
        }
        cx.notify();
    }

    /// The waiting messages above the box: "after this turn" (or "not sent" once idle), Cancel
    /// and Send now.
    pub(super) fn waiting_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.thread.busy;
        let ready = self.exit.is_none();
        self.waiting
            .items
            .iter()
            .map(|w| {
                let id = w.id;
                let text = if w.text.is_empty() {
                    let n = w.images.len();
                    format!("{n} image{}", if n == 1 { "" } else { "s" })
                } else {
                    w.text.clone()
                };
                let cancel = btn(
                    SharedString::from(format!("wait-x-{}-{id}", self.pane_id)),
                    "Cancel",
                    None,
                    Btn::Ghost,
                    true,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.waiting.items.retain(|w| w.id != id);
                    cx.notify();
                }));
                let now = btn(
                    SharedString::from(format!("wait-go-{}-{id}", self.pane_id)),
                    "Send now",
                    None,
                    Btn::Plain,
                    true,
                    ready,
                    cx,
                )
                .when(ready, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| this.send_waiting(id, cx)))
                });
                cqueue_row(
                    SharedString::from(format!("wait-{}-{id}", self.pane_id)),
                    "Queued message",
                    text,
                    if busy { "after this turn" } else { "not sent" }.into(),
                    vec![cancel.into_any_element(), now.into_any_element()],
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }
}
