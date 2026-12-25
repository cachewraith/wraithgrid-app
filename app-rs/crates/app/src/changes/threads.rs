//! The pull request tab's review threads (#274): the unresolved ones first, by file, each with
//! its code lines and comments, and Reply, Resolve and Send to agent under it. Reading, posting
//! and the agent's message are in `wraithgrid_git::threads`. A reply goes out on the button
//! only: no key sends it.

use std::collections::{HashMap, HashSet};
use wraithgrid_i18n::t;

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::{
    about_pr, reply_to_thread, resolve_thread, thread_place, threads_by_file, threads_message,
    DiffLineKind, PrWork, ReviewThread,
};

use super::review::{gh, gh_time, meta_line, section};
use super::ui::{self, z, Btn, Pal};
use super::{now_ms, ChangesPanel};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Reply,
    Resolve,
}

struct Reply {
    text: Entity<TextareaState>,
    _sub: Subscription,
}

#[derive(Default)]
pub(super) struct Threads {
    /// The reply boxes open now, by thread. Kept when the panel follows another pane, so
    /// nothing typed is lost: a thread's id is its own everywhere on GitHub.
    replies: HashMap<String, Reply>,
    /// Replies on their way, kept like the boxes: coming back must not offer one again.
    sending: HashSet<String>,
    busy: Option<(String, Act)>,
    /// Under a thread: what went wrong, or what GitHub did with a reply.
    said: Option<(String, bool, String)>,
    hand_error: Option<String>,
    show_resolved: bool,
}

impl Threads {
    pub(super) fn reset(&mut self) {
        self.busy = None;
        self.said = None;
        self.hand_error = None;
        self.show_resolved = false;
    }
}

/// "3 unresolved · 5 resolved".
fn summary(unresolved: usize, resolved: usize) -> String {
    [(unresolved, t!("unresolved")), (resolved, t!("resolved"))]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{n} {w}"))
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

impl ChangesPanel {
    /// Posts a reply or resolves a thread, off the UI thread, then reads the threads again.
    fn act_on_thread(&mut self, id: String, act: Act, cx: &mut Context<Self>) {
        let t = &self.review.threads;
        if t.busy.is_some() || t.sending.contains(&id) {
            return;
        }
        let Some(resolve) = self
            .review
            .merge
            .work()
            .and_then(|w| w.threads.iter().find(|t| t.id == id))
            .map(|t| !t.resolved)
        else {
            return;
        };
        let body = match (act, self.review.threads.replies.get(&id)) {
            (Act::Reply, Some(r)) => r.text.read(cx).value().to_string(),
            (Act::Reply, None) => return,
            _ => String::new(),
        };
        let t = &mut self.review.threads;
        t.said = None;
        t.busy = Some((id.clone(), act));
        if act == Act::Reply {
            t.sending.insert(id.clone());
        }
        let (epoch, cwd) = (self.review.merge.epoch(), self.cwd.clone());
        cx.spawn(async move |this, cx| {
            let r = {
                let id = id.clone();
                cx.background_spawn(async move {
                    match act {
                        Act::Reply => reply_to_thread(&gh(), &cwd, &id, &body),
                        Act::Resolve => {
                            resolve_thread(&gh(), &cwd, &id, resolve).map(|()| false)
                        }
                    }
                })
                .await
            };
            let _ = this.update(cx, |this, cx| {
                // Whichever pane the panel follows by now: a posted reply's box goes.
                let t = &mut this.review.threads;
                if act == Act::Reply {
                    t.sending.remove(&id);
                    if r.is_ok() {
                        t.replies.remove(&id);
                    }
                }
                if this.review.merge.epoch() == epoch {
                    this.review.threads.busy = None;
                }
                match r {
                    Err(e) => this.review.threads.said = Some((id, true, e)),
                    Ok(pending) => {
                        if pending {
                            let text = t!("Added to your review on GitHub, which you haven\u{2019}t submitted yet.");
                            this.review.threads.said = Some((id.clone(), false, text.into()));
                        }
                        let shown = this.review.merge.work_mut();
                        let thread =
                            shown.and_then(|w| w.threads.iter_mut().find(|t| t.id == id));
                        if let Some(t) = thread.filter(|_| act == Act::Resolve) {
                            t.resolved = resolve;
                        }
                    }
                }
                this.read_again(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_reply(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("Reply"))
                .auto_grow(2, 8)
        });
        let sub = cx.subscribe(&text, |_: &mut ChangesPanel, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        });
        text.update(cx, |s, cx| s.focus(window, cx));
        let reply = Reply { text, _sub: sub };
        self.review.threads.replies.insert(id, reply);
        cx.notify();
    }

    fn send_threads(&mut self, ids: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let (Some(w), Some((_, pr))) = (self.review.merge.work(), self.review.shown_pr()) else {
            return;
        };
        let list: Vec<&ReviewThread> = threads_by_file(&w.threads, false)
            .into_iter()
            .chain(threads_by_file(&w.threads, true))
            .flat_map(|(_, list)| list)
            .filter(|t| ids.contains(&t.id))
            .collect();
        if list.is_empty() {
            return;
        }
        let text = threads_message(&about_pr(pr), &list);
        self.review.threads.hand_error = None;
        self.hand_to_chat(
            text,
            |this, e| this.review.threads.hand_error = Some(e),
            window,
            cx,
        );
    }

    fn send_button(
        &self,
        id: String,
        label: String,
        kind: Btn,
        ids: Vec<String>,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::btn(id, label, kind, true, p)
            .tooltip(|window, cx| {
                crate::tooltip::tip(
                    t!("Puts the comments and their code in the message box of the chat on this branch, not sent"),
                )
                .build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.send_threads(&ids, window, cx)
            }))
    }

    pub(super) fn threads_section(&mut self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        // Lent out while it is drawn (the comments' markdown needs the panel), not copied.
        let work = self.review.merge.work.take()?;
        let out = match &work.value {
            Some(Ok(w)) => Some(self.threads_of(w, p, cx)),
            _ => None,
        };
        self.review.merge.work = Some(work);
        out
    }

    fn threads_of(&mut self, w: &PrWork, p: &Pal, cx: &mut Context<Self>) -> Div {
        let open: Vec<String> = w
            .threads
            .iter()
            .filter(|t| !t.resolved)
            .map(|t| t.id.clone())
            .collect();
        let resolved = w.threads.len() - open.len();
        let mut out = section(t!("Review threads"), w.threads.len(), p);
        if w.threads.is_empty() {
            return out.child(ui::hint(t!("No review threads."), false, p));
        }
        out = out.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(z(8.))
                .child(ui::hint(summary(open.len(), resolved), false, p))
                .when(!open.is_empty(), |d| {
                    let label = match open.len() {
                        1 => t!("Send to agent").to_string(),
                        n => t!("Send all {n} to agent", n = n),
                    };
                    let id = "gr-send-all".into();
                    d.child(self.send_button(id, label, Btn::Plain, open.clone(), p, cx))
                }),
        );
        let failed = self.review.threads.hand_error.clone();
        out = out.children(failed.map(|e| ui::hint(e, true, p)));
        out = out.children(self.thread_files(&w.threads, false, p, cx));
        if resolved > 0 {
            let shown = self.review.threads.show_resolved;
            let label = if shown {
                t!("Hide resolved").to_string()
            } else {
                t!("Show {resolved} resolved", resolved = resolved)
            };
            out = out.child(div().flex().mt(z(6.)).child(
                ui::btn("gr-resolved", label, Btn::Ghost, true, p).on_click(cx.listener(
                    |this, _, _, cx| {
                        let t = &mut this.review.threads;
                        t.show_resolved = !t.show_resolved;
                        cx.notify();
                    },
                )),
            ));
            if shown {
                out = out.children(self.thread_files(&w.threads, true, p, cx));
            }
        }
        if w.more_threads > 0 {
            let more = t!(
                "{more_threads} more threads are on GitHub.",
                more_threads = w.more_threads
            );
            out = out.child(ui::hint(more, false, p));
        }
        out
    }

    /// The threads of one kind: each file's path, then its threads between hairlines.
    fn thread_files(
        &mut self,
        threads: &[ReviewThread],
        resolved: bool,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![];
        for (path, list) in threads_by_file(threads, resolved) {
            out.push(
                div()
                    .mt(z(8.))
                    .font_family(crate::fonts::mono())
                    .text_size(z(12.))
                    .text_color(p.tx)
                    .child(path.to_string())
                    .into_any_element(),
            );
            for (i, t) in list.into_iter().enumerate() {
                out.push(self.thread(t, i > 0, p, cx).into_any_element());
            }
        }
        out
    }

    fn thread(
        &mut self,
        t: &ReviewThread,
        line_over: bool,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = now_ms();
        let comments: Vec<AnyElement> = t
            .comments
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let id = format!("gr-th-{}-{i}", t.id);
                let body = (!c.body.trim().is_empty()).then(|| self.md_at(&id, &c.body, cx));
                let pending = c
                    .pending
                    .then(|| div().text_color(p.warn).child(t!("\u{b7} Not submitted")));
                div()
                    .child(meta_line(id, &c.author, pending, gh_time(&c.at), now, p))
                    .children(body)
                    .into_any_element()
            })
            .collect();
        let more = (t.more > 0).then(|| {
            ui::hint(
                t!("{more} more comments are on GitHub.", more = t.more),
                false,
                p,
            )
        });
        let said = self.review.threads.said.clone();
        let said = said
            .filter(|(id, ..)| *id == t.id)
            .map(|(_, err, text)| ui::hint(text, err, p));
        div()
            .flex()
            .flex_col()
            .gap(z(6.))
            .py(z(8.))
            .when(line_over, |d| d.border_t_1().border_color(p.hair))
            .child(
                div()
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(super::review::state_words(&thread_place(t))),
            )
            .children((!t.code.is_empty()).then(|| code_lines(t, p)))
            .children(comments)
            .children(more)
            .child(self.thread_actions(t, p, cx))
            .children(said)
    }

    /// Reply, Resolve and Send to agent, or the reply box with its own buttons.
    fn thread_actions(&self, t: &ReviewThread, p: &Pal, cx: &mut Context<Self>) -> Div {
        let state = &self.review.threads;
        let doing = |act: Act| matches!(&state.busy, Some((id, a)) if *id == t.id && *a == act);
        let idle = state.busy.is_none();
        let key = &t.id;
        if let Some(reply) = state.replies.get(key) {
            let sending = state.sending.contains(key);
            let can = idle && !sending && !reply.text.read(cx).value().trim().is_empty();
            let label = if sending {
                t!("Replying\u{2026}")
            } else {
                t!("Reply")
            };
            let (cancel, send) = (t.id.clone(), t.id.clone());
            return div()
                .flex()
                .flex_col()
                .gap(z(6.))
                .child(
                    div().text_size(z(13.)).child(
                        Textarea::new(&reply.text)
                            .small()
                            .aria_label(t!("Reply"))
                            .disabled(sending),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .gap(z(6.))
                        .child(
                            ui::btn(
                                format!("gr-reply-no-{key}"),
                                t!("Cancel"),
                                Btn::Ghost,
                                !sending,
                                p,
                            )
                            .when(!sending, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.review.threads.replies.remove(&cancel);
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            ui::btn(format!("gr-reply-go-{key}"), label, Btn::Pri, can, p).when(
                                can,
                                |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        this.act_on_thread(send.clone(), Act::Reply, cx)
                                    }))
                                },
                            ),
                        ),
                );
        }
        let (reply, resolve) = (t.id.clone(), t.id.clone());
        let label = match (doing(Act::Resolve), t.resolved) {
            (true, true) => t!("Opening\u{2026}"),
            (true, false) => t!("Resolving\u{2026}"),
            (false, true) => t!("Unresolve"),
            (false, false) => t!("Resolve"),
        };
        div()
            .flex()
            .flex_wrap()
            .gap(z(6.))
            .when(t.can_reply, |d| {
                d.child(
                    ui::btn(format!("gr-reply-{key}"), t!("Reply"), Btn::Plain, true, p).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.open_reply(reply.clone(), window, cx)
                        }),
                    ),
                )
            })
            .when(t.can_resolve, |d| {
                d.child(
                    ui::btn(format!("gr-resolve-{key}"), label, Btn::Plain, idle, p).when(
                        idle,
                        |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.act_on_thread(resolve.clone(), Act::Resolve, cx)
                            }))
                        },
                    ),
                )
            })
            .child(self.send_button(
                format!("gr-send-{key}"),
                t!("Send to agent").into(),
                Btn::Ghost,
                vec![t.id.clone()],
                p,
                cx,
            ))
    }
}

/// The code a thread is about, as it was in the diff; long lines scroll sideways.
fn code_lines(t: &ReviewThread, p: &Pal) -> Stateful<Div> {
    let rows = t.code.iter().map(|(kind, text)| {
        let (mark, bg) = match kind {
            DiffLineKind::Add => ("+", Some(p.add_bg)),
            DiffLineKind::Del => ("\u{2212}", Some(p.del_bg)),
            _ => (" ", None),
        };
        div()
            .flex()
            .min_w_full()
            .px(z(8.))
            .whitespace_nowrap()
            .when_some(bg, |d, bg| d.bg(bg))
            .child(div().flex_none().w(z(14.)).text_color(p.fa).child(mark))
            .child(div().flex_none().child(text.replace('\t', "    ")))
    });
    div()
        .id(SharedString::from(format!("gr-code-{}", t.id)))
        .overflow_x_scroll()
        .py(z(4.))
        .bg(p.code)
        .font_family(crate::fonts::mono())
        .text_size(z(12.))
        .line_height(z(18.))
        .child(div().flex().flex_col().min_w_full().children(rows))
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn the_summary_leaves_out_what_there_is_none_of() {
        assert_eq!(summary(3, 5), "3 unresolved \u{b7} 5 resolved");
        assert_eq!(summary(0, 1), "1 resolved");
    }
}
