//! "Message sent while it works" (Settings → Chat, `whileWorking`; 2.16 `lib/chat-queue.ts`,
//! `ChatView.tsx`): claude and codex take a message into the running turn (steer); with "Waits
//! for the turn to end", or a CLI that can't (agy), it waits above the box as a row with
//! Cancel and Send now, and goes by itself when the turn ends. A turn that was stopped or
//! failed leaves the rest to the user. The rows share the `.cqueue` look with Send later.

use crate::tokens::cpx;
use std::sync::Arc;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::composer::{joins_turn, turn_failed, waits_its_turn};
use wraithgrid_chat::live::Unsent;
use wraithgrid_chat::{ChatImage, ChatThread};

use super::ChatView;
use crate::page::{btn, Btn};

/// A message waiting for the turn to end.
pub(super) struct Waiting {
    id: u64,
    text: String,
    images: Vec<(ChatImage, Arc<Image>)>,
    files: Vec<String>,
    /// A Stop, a rewind or a new conversation came after it: only the user sends it now.
    held: bool,
}

#[derive(Default)]
pub(super) struct WaitQueue {
    items: Vec<Waiting>,
    next: u64,
}

impl WaitQueue {
    pub fn push(
        &mut self,
        text: String,
        images: Vec<(ChatImage, Arc<Image>)>,
        files: Vec<String>,
    ) -> u64 {
        self.next += 1;
        self.items.push(Waiting {
            id: self.next,
            text,
            images,
            files,
            held: false,
        });
        self.next
    }

    /// The images of message `id`, to be saved (`hosted.rs`).
    pub fn images(&mut self, id: u64) -> Option<&mut Vec<(ChatImage, Arc<Image>)>> {
        (self.items.iter_mut())
            .find(|w| w.id == id)
            .map(|w| &mut w.images)
    }

    /// For the saved view: another window shows them again.
    pub fn unsent(&self) -> Vec<Unsent> {
        let saved = |w: &Waiting| {
            w.images
                .iter()
                .filter_map(|(i, _)| i.path.clone())
                .collect()
        };
        self.items
            .iter()
            .map(|w| Unsent {
                id: None,
                text: w.text.clone(),
                files: w.files.clone(),
                images: saved(w),
                held: w.held,
            })
            .collect()
    }

    /// One read from a saved view; an image that is gone leaves it to the user.
    pub fn restore(&mut self, u: Unsent) {
        let images: Vec<_> = (u.images.iter())
            .filter_map(|p| super::attachments::load_saved(std::slice::from_ref(p))?.pop())
            .filter_map(|i| super::attachments::shown(&i).map(|s| (i, s)))
            .collect();
        let held = u.held || images.len() < u.images.len();
        self.push(u.text, images, u.files);
        if let Some(w) = self.items.last_mut() {
            w.held = held;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Stop, a rewind or a new conversation: what waits stays in its row, for the user to send
    /// or cancel, and is never sent on its own.
    pub fn hold(&mut self) {
        for w in &mut self.items {
            w.held = true;
        }
    }

    /// The message to send now that `thread` is idle: none after a failed turn, or while
    /// something skipped waits for a decision (#264).
    fn next_for(&self, thread: &ChatThread) -> Option<u64> {
        if thread.busy || !thread.denied.is_empty() || turn_failed(&thread.items) {
            return None;
        }
        self.items.iter().find(|w| !w.held).map(|w| w.id)
    }
}

/// Whether the last event ended the chat's work. A CLI can say idle twice (codex, a late answer
/// to a Stop): only the first counts.
pub(super) fn became_idle(was_busy: bool, thread: &ChatThread) -> bool {
    was_busy && !thread.busy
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
        .mb(cpx(8.))
        .pl(cpx(10.))
        .pr(cpx(4.))
        .py(cpx(6.))
        .flex()
        .items_center()
        .gap(cpx(10.))
        .border_t_1()
        .border_b_1()
        .border_color(p.hair)
        .text_size(cpx(13.))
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
                .text_size(cpx(12.))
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

    /// Whether message `id` waits for the running turn, or for one before it.
    pub(super) fn waits_behind(&self, id: u64) -> bool {
        let before = (self.waiting.items.iter()).take_while(|w| w.id != id);
        let ahead = before.filter(|w| !w.held).count();
        self.halt.holds(self.thread.busy)
            || waits_its_turn(
                &super::prefs::get().while_working,
                &self.setup.cli,
                self.thread.busy,
                ahead,
            )
    }

    /// The turn ended: the first message still waiting for that goes.
    pub(super) fn turn_end_waiting(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.waiting.next_for(&self.thread) {
            self.send_waiting(first, cx);
        }
    }

    /// Send now: the message goes to the CLI (it joins the turn, or starts the next one).
    pub(super) fn send_waiting(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.halt.holds(self.thread.busy) || self.catching_up() {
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
        let ready = self.exit.is_none() && (!busy || joins_turn(&self.setup.cli));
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
                    t!("Cancel"),
                    None,
                    Btn::Ghost,
                    true,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.waiting.items.retain(|w| w.id != id);
                    this.save();
                    cx.notify();
                }));
                let now = btn(
                    SharedString::from(format!("wait-go-{}-{id}", self.pane_id)),
                    t!("Send now"),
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
                    t!("Queued message"),
                    text,
                    if busy && !w.held {
                        t!("after this turn")
                    } else {
                        t!("not sent")
                    }
                    .into(),
                    vec![cancel.into_any_element(), now.into_any_element()],
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{became_idle, WaitQueue};
    use wraithgrid_chat::{ChatEvent, ChatThread, NoticeLevel};

    fn push(q: &mut WaitQueue, text: &str) {
        q.push(text.into(), Vec::new(), Vec::new());
    }

    /// What the view does with each event: the text of the message it sends, if any.
    fn hear(q: &mut WaitQueue, t: &mut ChatThread, e: ChatEvent) -> Option<String> {
        let was = t.busy;
        t.update(&e, 0);
        let id = became_idle(was, t).then(|| q.next_for(t)).flatten()?;
        let at = q.items.iter().position(|w| w.id == id)?;
        let text = q.items.remove(at).text;
        t.add_user_message(&text, 0, 0);
        Some(text)
    }

    fn turn_end() -> ChatEvent {
        ChatEvent::TurnEnd {
            cost_usd: None,
            duration_ms: None,
            error: None,
            usage: None,
        }
    }

    const IDLE: ChatEvent = ChatEvent::Busy { busy: false };

    #[test]
    fn a_stop_holds_the_queue_though_the_cli_says_idle_twice() {
        // Codex, queue mode: two queued, one sent into the turn, then Stop.
        let (mut q, mut t) = (WaitQueue::default(), ChatThread::new());
        t.add_user_message("go", 0, 0);
        push(&mut q, "a");
        push(&mut q, "b");
        q.items.remove(0);
        q.hold();
        for e in [turn_end(), IDLE, IDLE] {
            assert_eq!(hear(&mut q, &mut t, e), None);
        }
        // Nor after the user's next message; one queued behind that goes.
        t.add_user_message("next", 0, 0);
        push(&mut q, "c");
        hear(&mut q, &mut t, turn_end());
        assert_eq!(hear(&mut q, &mut t, IDLE).as_deref(), Some("c"));
        hear(&mut q, &mut t, turn_end());
        assert_eq!(hear(&mut q, &mut t, IDLE), None);
        assert_eq!(q.items.len(), 1);
        assert_eq!(q.items[0].text, "b");
    }

    #[test]
    fn a_result_that_comes_long_after_a_stop_sends_nothing() {
        // Claude: the Stop wait ran out and marked the chat idle, then the turn's end came.
        let (mut q, mut t) = (WaitQueue::default(), ChatThread::new());
        t.add_user_message("go", 0, 0);
        push(&mut q, "a");
        q.hold();
        for e in [IDLE, turn_end(), IDLE] {
            assert_eq!(hear(&mut q, &mut t, e), None);
        }
        assert_eq!(q.items.len(), 1);
    }

    #[test]
    fn a_rewound_or_new_conversation_keeps_the_rows_but_never_sends_them() {
        let mut q = WaitQueue::default();
        push(&mut q, "a");
        q.hold();
        let mut t = ChatThread::new();
        t.add_user_message("fresh", 0, 0);
        hear(&mut q, &mut t, turn_end());
        assert_eq!(hear(&mut q, &mut t, IDLE), None);
        assert!(!q.is_empty());
    }

    #[test]
    fn a_refused_start_keeps_the_rest_of_the_queue() {
        let (mut q, mut t) = (WaitQueue::default(), ChatThread::new());
        t.add_user_message("go", 0, 0);
        push(&mut q, "a");
        push(&mut q, "b");
        hear(&mut q, &mut t, turn_end());
        assert_eq!(hear(&mut q, &mut t, IDLE).as_deref(), Some("a"));
        // Codex's `turn/start` refused: an error and idle, no turn end.
        let refused = ChatEvent::Notice {
            level: NoticeLevel::Error,
            text: "no".into(),
        };
        hear(&mut q, &mut t, refused);
        assert_eq!(hear(&mut q, &mut t, IDLE), None);
        assert_eq!(q.items.len(), 1);
    }

    #[test]
    fn what_waits_is_the_same_in_another_window_and_the_users_when_an_image_is_gone() {
        use wraithgrid_chat::live::Unsent;
        let mut q = WaitQueue::default();
        q.push("a".into(), Vec::new(), vec!["x.rs".into()]);
        q.hold();
        push(&mut q, "b");
        let mut back = WaitQueue::default();
        q.unsent().into_iter().for_each(|u| back.restore(u));
        assert_eq!(back.unsent(), q.unsent());
        assert_eq!(back.next_for(&ChatThread::new()), Some(2));
        back.restore(Unsent {
            text: "see this".into(),
            images: vec!["/nowhere/x.png".into()],
            ..Unsent::default()
        });
        assert!(back.items[2].held && !back.items[1].held);
    }
}
