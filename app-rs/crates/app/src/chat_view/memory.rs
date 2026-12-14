//! Project memory in a chat (`crate::project_memory`): Remember an answer, a selection or
//! `/remember <note>`; "Save what this chat learned" (one message to this chat, its bullets
//! become notes); the quiet "Memory · N" mark on a new chat; the context meter under the box;
//! and "Start fresh with memory" once the chat is long. Nothing here runs on its own: every
//! token it spends is one the user asked for.

use gpui_kit::*;
use wraithgrid_chat::context::{context_level, context_percent, context_window, short_tokens};
use wraithgrid_chat::context::{ContextLevel, LONG_AT};
use wraithgrid_chat::ChatItem;
use wraithgrid_core::memory::{learn_prompt, parse_learned, remember_text, MemoryError};

use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;

/// How long a Remember note stays over the box.
const NOTE_FOR: std::time::Duration = std::time::Duration::from_millis(4500);

#[derive(Default)]
pub(super) struct MemoryUi {
    /// The note over the box: its text, whether it is a refusal, its number.
    note: Option<(String, bool, u64)>,
    seq: u64,
    /// The folder's note count and the save generation it was read at.
    count: Option<(usize, u64)>,
    /// "Save what this chat learned" was sent: the transcript's length then, and whether a
    /// fresh chat follows its answer.
    learning: Option<(usize, bool)>,
    /// The last model call's context and the window the CLI reported.
    pub context: Option<(u64, Option<u64>)>,
    /// "Start fresh" was dismissed in this chat.
    fresh_dismissed: bool,
}

impl ChatView {
    /// The folder's note count, read again after any save (`project_memory::generation`).
    pub(super) fn sync_memory(&mut self) {
        // A new conversation (`/new`, a rewind to the start) has no context yet.
        if self.thread.items.is_empty() {
            self.mem.context = None;
        }
        let generation = crate::project_memory::generation();
        if self.mem.count.is_none_or(|(_, g)| g != generation) {
            let n = crate::project_memory::load(&self.setup.memory_folder)
                .notes
                .len();
            self.mem.count = Some((n, generation));
        }
    }

    fn memory_count(&self) -> usize {
        self.mem.count.map_or(0, |(n, _)| n)
    }

    /// Adds `text` (an answer cut to its start, a selection, `/remember`'s note) to the
    /// folder's memory; the note over the box says what happened.
    pub(super) fn remember(&mut self, text: &str, cx: &mut Context<Self>) {
        let note = remember_text(text);
        let today = crate::project_memory::today();
        let r = crate::project_memory::change(&self.setup.memory_folder, |m| {
            m.add(&note, Some(&today)).map_err(|e| e.to_string())?;
            Ok(m.notes.len())
        });
        match r {
            Ok(n) => self.memory_note(
                format!(
                    "Remembered for this folder \u{b7} {n} note{}",
                    if n == 1 { "" } else { "s" }
                ),
                false,
                cx,
            ),
            Err(e) if e == MemoryError::Duplicate.to_string() => {
                self.memory_note("Already in this folder's memory.".into(), false, cx)
            }
            Err(e) => self.memory_note(e, true, cx),
        }
    }

    fn memory_note(&mut self, text: String, refusal: bool, cx: &mut Context<Self>) {
        self.mem.seq += 1;
        let seq = self.mem.seq;
        self.mem.note = Some((text, refusal, seq));
        // A refusal stays until dismissed or replaced: it asks the user to tidy.
        if !refusal {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(NOTE_FOR).await;
                let _ = this.update(cx, |this, cx| {
                    if this.mem.note.as_ref().is_some_and(|n| n.2 == seq) {
                        this.mem.note = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// "Save what this chat learned": one message to this chat asking for at most five
    /// durable facts; its answer's bullets become notes ([`Self::learned`]). With `fresh`, a
    /// new chat in the same folder follows.
    pub fn save_learned(&mut self, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.thread.busy || self.mem.learning.is_some() {
            return self.memory_note(
                "Wait for the answer to finish, then save what this chat learned.".into(),
                true,
                cx,
            );
        }
        if !self
            .thread
            .items
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant { .. }))
        {
            if fresh {
                cx.emit(ChatViewEvent::StartFresh);
                return;
            }
            return self.memory_note(
                "Nothing learned yet: the chat has no answers.".into(),
                true,
                cx,
            );
        }
        if self.can_send(cx) {
            return self.memory_note("Send or clear the message box first.".into(), true, cx);
        }
        let at = self.thread.items.len();
        self.set_box(learn_prompt(), None, window, cx);
        self.send(window, cx);
        // Sent (it is in the transcript now): wait for its answer.
        if self.thread.items.len() > at {
            self.mem.learning = Some((at, fresh));
        }
    }

    /// A turn ended: when it answered "Save what this chat learned", its notes are saved.
    pub(super) fn learned(&mut self, error: Option<&str>, cx: &mut Context<Self>) {
        let Some((at, fresh)) = self.mem.learning.take() else {
            return;
        };
        if let Some(e) = error {
            return self.memory_note(format!("Nothing saved: {e}"), true, cx);
        }
        let answer: Vec<&str> = self
            .thread
            .items
            .iter()
            .skip(at)
            .filter_map(|i| match i {
                ChatItem::Assistant { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let notes = parse_learned(&answer.join("\n"));
        let today = crate::project_memory::today();
        let r = crate::project_memory::change(&self.setup.memory_folder, |m| {
            Ok(m.add_many(&notes, Some(&today)))
        });
        match r {
            Err(e) => self.memory_note(e, true, cx),
            Ok(r) if !r.refused.is_empty() => self.memory_note(
                format!(
                    "Saved {} note{}; {} left out: memory is full. Tidy it on the project page.",
                    r.added.len(),
                    if r.added.len() == 1 { "" } else { "s" },
                    r.refused.len()
                ),
                true,
                cx,
            ),
            Ok(r) if r.added.is_empty() => self.memory_note(
                if r.duplicates > 0 {
                    "Nothing new to remember: those notes are saved already.".into()
                } else {
                    "Nothing durable to remember from this chat.".into()
                },
                false,
                cx,
            ),
            Ok(r) => self.memory_note(
                format!(
                    "Saved {} note{} to memory: {}",
                    r.added.len(),
                    if r.added.len() == 1 { "" } else { "s" },
                    r.added.join(" \u{b7} ")
                ),
                false,
                cx,
            ),
        }
        if fresh {
            cx.emit(ChatViewEvent::StartFresh);
        }
    }

    /// The context's level and share of the window, once a turn reported it.
    fn context_state(&self) -> Option<(u64, u64, ContextLevel)> {
        let (tokens, reported) = self.mem.context?;
        let window = context_window(self.setup.model.as_deref(), reported);
        Some((tokens, window, context_level(tokens, window)))
    }

    /// Under the box, before the folder: "Context 84k" (amber from 60% of the window, red from
    /// 85%), or "Memory · N" on a new chat whose folder has notes.
    pub(super) fn memory_meter(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = crate::page::pal(cx);
        let base = |id: String| {
            div()
                .id(SharedString::from(id))
                .flex_none()
                .px_1()
                .text_size(px(12.5))
                .whitespace_nowrap()
        };
        if let Some((tokens, window, level)) = self.context_state() {
            let color = match level {
                ContextLevel::Fine => p.fa,
                ContextLevel::Long => p.warn,
                ContextLevel::Full => p.err,
            };
            let pct = context_percent(tokens, window);
            let tip = format!(
                "Context: {} of {} tokens ({pct}%). Every message sends all of it again; a fresh chat with memory costs less.",
                short_tokens(tokens),
                short_tokens(window)
            );
            let label = format!("Context {}", short_tokens(tokens));
            return Some(
                base(format!("ctx-{}", self.pane_id))
                    .role(Role::Status)
                    .aria_label(tip.clone())
                    .text_color(color)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .child(label)
                    .into_any_element(),
            );
        }
        let n = self.memory_count();
        if n == 0 || !super::prefs::get().project_memory || !self.thread.items.is_empty() {
            return None;
        }
        let ws = self.setup.workspace.clone();
        let tip =
            "This chat starts with the notes saved for this folder. See them on the project page.";
        Some(
            base(format!("memchip-{}", self.pane_id))
                .a11y_button(format!("Memory, {n} notes. Show on the project page"))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .text_color(p.fa)
                .cursor_pointer()
                .hover(|d| d.text_color(p.mu))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .child(super::ic::ic("Bookmark", 12., p.fa))
                .child(format!("Memory \u{b7} {n}"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ChatViewEvent::OpenProject(ws.clone()));
                }))
                .into_any_element(),
        )
    }

    /// Over the box: a Remember note, else "Start fresh with memory" once the chat is long.
    pub(super) fn memory_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = crate::page::pal(cx);
        let line = |id: String| {
            div()
                .id(SharedString::from(id))
                .mx_2()
                .mt_2()
                .pl(px(12.))
                .pr(px(6.))
                .min_h(px(32.))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.5))
                .text_color(p.mu)
        };
        let close = |id: String, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(id))
                .a11y_button("Dismiss")
                .flex_none()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(p.fill))
                .child(super::ic::ic("Close", 12., p.fa))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.mem.note.take().is_none() {
                        this.mem.fresh_dismissed = true;
                    }
                    cx.notify();
                }))
        };
        if let Some((text, refusal, seq)) = self.mem.note.clone() {
            let icon = if refusal { "Warn" } else { "Bookmark" };
            let color = if refusal { p.warn } else { p.mu };
            let row = line(format!("memnote-{}", self.pane_id))
                .role(Role::Status)
                .aria_label(text.clone())
                .child(super::ic::ic(icon, 13., color))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(close(format!("memnote-x-{}", self.pane_id), cx));
            return Some(crate::motion::rise_in(
                row,
                SharedString::from(format!("memnote-in-{}-{seq}", self.pane_id)),
                180,
                4.,
            ));
        }
        let (_, _, level) = self.context_state()?;
        if level == ContextLevel::Fine
            || self.mem.fresh_dismissed
            || self.thread.busy
            || self.mem.learning.is_some()
        {
            return None;
        }
        let tip = format!(
            "Over {LONG_AT}% of the context window. Saves what this chat learned to memory, then opens a new chat here that starts with it."
        );
        let row = line(format!("fresh-{}", self.pane_id))
            .role(Role::Status)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child("This chat is long. Start fresh with memory saves tokens."),
            )
            .child(
                div()
                    .id(SharedString::from(format!("fresh-go-{}", self.pane_id)))
                    .a11y_button("Start fresh with memory")
                    .flex_none()
                    .px_2()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .text_color(p.tx)
                    .bg(p.fill)
                    .cursor_pointer()
                    .hover(move |d| d.bg(p.fill2))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .child("Start fresh")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.save_learned(true, window, cx)),
                    ),
            )
            .child(close(format!("fresh-x-{}", self.pane_id), cx));
        Some(crate::motion::rise_in(
            row,
            SharedString::from(format!("fresh-in-{}", self.pane_id)),
            180,
            4.,
        ))
    }
}
