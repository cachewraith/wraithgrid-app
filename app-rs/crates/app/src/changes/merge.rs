//! Finishing a pull request from its tab (#274): ready for review, close, reopen, and merge
//! with the methods the repository allows, or why Merge is off. The rules and gh calls are in
//! `wraithgrid_git::merge`; each runs on the user's click only, and a merge asks first, naming
//! the branches and the method. What it was asked about is what is merged, never what the tab
//! shows by then. Afterwards the tab reads the pull request again, without going blank.

use std::path::Path;
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::{
    can_merge_later, merge_block, merge_question, pr_step, pr_view, pr_work, GitCli, MergeAsk,
    MergeFacts, MergeMethod, PrLookup, PrStep, PrView, PrWork,
};

use super::review::{fetch, gh, section};
use super::ui::{self, z, Btn, Pal};
use super::{ChangesPanel, Load};

/// GitHub works out "can it be merged" after it is first asked: how often and how many times
/// the tab asks again by itself.
const CHECK_AGAIN: Duration = Duration::from_secs(3);
const CHECKS_MAX: u8 = 5;

type Work = Load<Result<PrWork, String>>;

#[derive(Default)]
pub(super) struct Merge {
    pub(super) work: Option<Work>,
    /// The method picked; None: the repository's default.
    method: Option<MergeMethod>,
    /// The merge being asked about.
    asking: Option<PrStep>,
    busy: Option<PrStep>,
    error: Option<String>,
    /// Another pane: answers from before are dropped.
    epoch: u64,
    /// The newest quiet reload.
    reload: u64,
    checks: u8,
    waiting: bool,
}

impl Merge {
    pub(super) fn reset(&mut self) {
        *self = Merge {
            epoch: self.epoch + 1,
            reload: self.reload + 1,
            ..Merge::default()
        };
    }

    pub(super) fn work(&self) -> Option<&PrWork> {
        self.work.as_ref()?.value.as_ref()?.as_ref().ok()
    }

    pub(super) fn work_mut(&mut self) -> Option<&mut PrWork> {
        self.work.as_mut()?.value.as_mut()?.as_mut().ok()
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }
}

fn work_slot(p: &mut ChangesPanel) -> &mut Option<Work> {
    &mut p.review.merge.work
}

/// The branch's pull request, remembered for the sidebar's cards (#266).
pub(super) fn read_pr(cwd: &Path) -> Result<PrLookup, String> {
    let found = pr_view(&GitCli::default(), &gh(), cwd);
    if let Ok(PrLookup { pr: Some(pr), .. }) = &found {
        super::footer::remember_pr(cwd, &pr.head, pr.number, pr.state);
    }
    found
}

fn read_work(cwd: &Path, pr: &PrView) -> Result<PrWork, String> {
    let repo = pr.repo().ok_or(t!("gh gave no page for it."))?;
    pr_work(&gh(), cwd, repo, pr.number)
}

fn method_label(m: MergeMethod) -> &'static str {
    match m {
        MergeMethod::Merge => t!("Merge commit"),
        MergeMethod::Squash => t!("Squash"),
        MergeMethod::Rebase => t!("Rebase"),
    }
}

fn confirm_label(m: MergeMethod) -> &'static str {
    match m {
        MergeMethod::Merge => t!("Merge"),
        MergeMethod::Squash => t!("Squash and merge"),
        MergeMethod::Rebase => t!("Rebase and merge"),
    }
}

/// The question on screen is still about this pull request: a push or another base since then
/// takes it away.
fn still_asks(step: &PrStep, f: &MergeFacts) -> bool {
    match step {
        PrStep::Merge(a) | PrStep::MergeLater(a) => {
            f.open && a.head_commit == f.head_commit && a.base == f.base && a.head == f.head
        }
        _ => false,
    }
}

impl ChangesPanel {
    /// After the pull request itself: its threads and merge facts.
    pub(super) fn ensure_work(&mut self, cx: &mut Context<Self>) {
        let Some((key, pr)) = self.review.shown_pr() else {
            return;
        };
        let (key, pr, cwd) = (format!("{key}:{}", pr.number), pr.clone(), self.cwd.clone());
        let m = &mut self.review.merge;
        if m.work.as_ref().is_none_or(|w| w.key != key) {
            m.checks = 0;
        }
        fetch(self, key, work_slot, move || read_work(&cwd, &pr), cx);
        self.check_again(cx);
    }

    /// While GitHub works out whether it can be merged, asks again a few times.
    fn check_again(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.review.merge;
        let checking = m.work().is_some_and(|w| w.facts.open && w.facts.checking);
        if !checking || m.waiting || m.checks >= CHECKS_MAX {
            return;
        }
        m.waiting = true;
        m.checks += 1;
        let epoch = m.epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHECK_AGAIN).await;
            let _ = this.update(cx, |this, cx| {
                if this.review.merge.epoch == epoch {
                    this.review.merge.waiting = false;
                    this.reload_pr(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the pull request again under what is shown, which stays until the answer is there.
    pub(super) fn reload_pr(&mut self, cx: &mut Context<Self>) {
        let Some((key, _)) = self.review.shown_pr() else {
            return;
        };
        let key = key.to_string();
        self.review.merge.reload += 1;
        let reload = self.review.merge.reload;
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let (pr, work) = cx
                .background_spawn(async move {
                    let pr = read_pr(&cwd);
                    let work = match &pr {
                        Ok(PrLookup { pr: Some(pr), .. }) => Some((pr.number, read_work(&cwd, pr))),
                        _ => None,
                    };
                    (pr, work)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let r = &mut this.review;
                let same = r.shown_pr().is_some_and(|(k, _)| k == key);
                // Offline for a moment: what was read before is better than an error.
                if !same || r.merge.reload != reload || pr.is_err() {
                    return;
                }
                r.show_pr(pr);
                if let Some((n, Ok(work))) = work {
                    r.merge.work = Some(Load {
                        key: format!("{key}:{n}"),
                        value: Some(Ok(work)),
                    });
                }
                this.ensure_work(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// After a change: what is shown is read again, and so is a read already on its way, which
    /// may have started before the change.
    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.review.shown_pr().is_some() {
            self.reload_pr(cx);
        } else {
            self.review.pr_nonce += 1;
            self.ensure_review(cx);
        }
    }

    /// Makes one change to the pull request, then reads it again.
    fn run_step(&mut self, step: PrStep, cx: &mut Context<Self>) {
        let m = &mut self.review.merge;
        let Some(f) = m.work().map(|w| w.facts.clone()) else {
            return;
        };
        if m.busy.is_some() {
            return;
        }
        m.asking = None;
        m.error = None;
        m.busy = Some(step.clone());
        let (epoch, cwd) = (m.epoch, self.cwd.clone());
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { pr_step(&gh(), &cwd, &f.repo, f.number, &step) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.review.merge;
                if m.epoch == epoch {
                    m.busy = None;
                    m.error = r.err();
                    m.checks = 0;
                }
                this.read_again(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn step_button(
        &self,
        id: &'static str,
        step: PrStep,
        (label, doing): (&'static str, &'static str),
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy = self.review.merge.busy.as_ref();
        let label = if busy == Some(&step) { doing } else { label };
        let on = busy.is_none();
        ui::btn(id, label, Btn::Plain, on, p).when(on, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| this.run_step(step.clone(), cx)))
        })
    }

    /// Next to Open on GitHub: Mark ready for review, and Close or Reopen.
    pub(super) fn state_buttons(&self, p: &Pal, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(f) = self.review.merge.work().map(|w| &w.facts) else {
            return vec![];
        };
        let mut out = vec![];
        if f.open && f.draft && f.can_ready {
            let words = (t!("Mark ready for review"), t!("Marking\u{2026}"));
            out.push(self.step_button("gr-ready", PrStep::Ready, words, p, cx));
        }
        if f.open && f.can_close {
            let words = (t!("Close"), t!("Closing\u{2026}"));
            out.push(self.step_button("gr-close", PrStep::Close, words, p, cx));
        }
        if !f.open && f.can_reopen {
            let words = (t!("Reopen"), t!("Reopening\u{2026}"));
            out.push(self.step_button("gr-reopen", PrStep::Reopen, words, p, cx));
        }
        out.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// Merge: the methods, the button or why it is off, and the question before it happens.
    pub(super) fn merge_section(&self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let m = &self.review.merge;
        let error = m.error.clone().map(|e| ui::hint(e, true, p));
        let w = match m.work.as_ref().and_then(|l| l.value.as_ref()) {
            None => {
                let wait = ui::hint(
                    t!("Asking GitHub about threads and merging\u{2026}"),
                    false,
                    p,
                );
                return Some(wait);
            }
            Some(Err(e)) => {
                let why = t!("Its threads and merge state could not be read: {e}", e = e);
                return Some(ui::hint(why, false, p));
            }
            Some(Ok(w)) => w,
        };
        let f = &w.facts;
        if !f.open {
            return error;
        }
        let unresolved = w.threads.iter().filter(|t| !t.resolved).count();
        let block = merge_block(f, unresolved);
        let mut out = section(t!("Merge"), 0, p).gap(z(6.));
        if let Some(on) = f.auto {
            out = out.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .child(ui::hint(
                        t!(
                            "Merges by itself with {words} when what {base} requires has passed.",
                            words = on.words(),
                            base = f.base
                        ),
                        false,
                        p,
                    ))
                    .when(f.can_stop_auto, |d| {
                        let words = (t!("Turn off"), t!("Turning off\u{2026}"));
                        d.child(self.step_button(
                            "gr-auto-off",
                            PrStep::StopMergeLater,
                            words,
                            p,
                            cx,
                        ))
                    }),
            );
        }
        if let Some(why) = &block {
            out = out.child(ui::hint(t!("Merge is off. {why}", why = why), false, p));
        } else if f.status == "UNSTABLE" {
            let open = t!("Some checks haven\u{2019}t passed. None of them is required.");
            out = out.child(ui::hint(open, false, p));
        }
        let asking = m.asking.as_ref().filter(|s| still_asks(s, f)).cloned();
        if let Some(step) = asking {
            return Some(out.child(self.merge_ask(step, p, cx)).children(error));
        }
        let picked = m
            .method
            .filter(|x| f.methods.contains(x))
            .or(f.default_method);
        let Some(method) = picked else {
            return Some(out.children(error));
        };
        let later = can_merge_later(f, unresolved);
        let ask = MergeAsk {
            method,
            head: f.head.clone(),
            base: f.base.clone(),
            head_commit: f.head_commit.clone(),
        };
        let idle = m.busy.is_none();
        let can = block.is_none() && idle;
        let methods = (f.methods.len() > 1 && (block.is_none() || later)).then(|| {
            let all = f.methods.clone();
            let this = cx.entity().downgrade();
            ui::chip(
                "gr-methods",
                method_label(method),
                t!("How to merge"),
                p,
                move |at, keys, _, cx| {
                    let (all, me) = (all.clone(), this.clone());
                    let choice = crate::shell::Choice {
                        label: t!("How to merge"),
                        items: all
                            .iter()
                            .map(|m| (method_label(*m).to_string(), None, *m == method))
                            .collect(),
                        run: Box::new(move |i, _, cx| {
                            let _ = me.update(cx, |this, cx| {
                                this.review.merge.method = Some(all[i]);
                                cx.notify();
                            });
                        }),
                    };
                    let _ = this.update(cx, |this, cx| this.offer(choice, at, keys, cx));
                },
            )
        });
        let label = match &m.busy {
            Some(PrStep::Merge(_)) => t!("Merging\u{2026}"),
            _ => t!("Merge"),
        };
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(z(6.))
            .children(methods)
            .child(self.ask_button(
                "gr-merge",
                label,
                (Btn::Pri, can),
                PrStep::Merge(ask.clone()),
                p,
                cx,
            ))
            .children(later.then(|| {
                let label = match &m.busy {
                    Some(PrStep::MergeLater(_)) => t!("Turning on\u{2026}"),
                    _ => t!("Merge when checks pass"),
                };
                let step = PrStep::MergeLater(ask);
                self.ask_button("gr-merge-later", label, (Btn::Plain, idle), step, p, cx)
            }));
        Some(out.child(row).children(error))
    }

    /// A merge button: it only asks.
    fn ask_button(
        &self,
        id: &'static str,
        label: &'static str,
        (kind, on): (Btn, bool),
        step: PrStep,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::btn(id, label, kind, on, p).when(on, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                this.review.merge.asking = Some(step.clone());
                this.review.merge.error = None;
                cx.notify();
            }))
        })
    }

    /// The question, naming the branches and the method, with Cancel first.
    fn merge_ask(&self, step: PrStep, p: &Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        let (text, label) = match &step {
            PrStep::MergeLater(a) => (merge_question(a, true), t!("Merge when checks pass")),
            PrStep::Merge(a) => (merge_question(a, false), confirm_label(a.method)),
            _ => (String::new(), ""),
        };
        div()
            .id("gr-merge-ask")
            .role(Role::Alert)
            .flex()
            .flex_col()
            .gap(z(6.))
            .child(div().text_size(z(13.)).child(text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .child(
                        ui::btn("gr-merge-no", t!("Cancel"), Btn::Ghost, true, p).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.review.merge.asking = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(ui::btn("gr-merge-yes", label, Btn::Pri, true, p).on_click(
                        cx.listener(move |this, _, _, cx| this.run_step(step.clone(), cx)),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{still_asks, MergeAsk, MergeFacts, MergeMethod, PrStep};

    #[test]
    fn a_push_or_another_base_takes_the_question_away() {
        let f = MergeFacts {
            repo: "acme/app".into(),
            number: 1,
            head: "feat/x".into(),
            base: "main".into(),
            head_commit: "a".repeat(40),
            open: true,
            draft: false,
            conflicts: false,
            checking: false,
            status: "CLEAN".into(),
            review: String::new(),
            required_failed: vec![],
            required_running: vec![],
            methods: vec![MergeMethod::Merge],
            default_method: Some(MergeMethod::Merge),
            can_write: true,
            queue: false,
            auto: None,
            can_auto: false,
            can_stop_auto: false,
            can_ready: true,
            can_close: true,
            can_reopen: false,
        };
        let ask = MergeAsk {
            method: MergeMethod::Merge,
            head: f.head.clone(),
            base: f.base.clone(),
            head_commit: f.head_commit.clone(),
        };
        let step = PrStep::Merge(ask);
        assert!(still_asks(&step, &f));
        for changed in [
            MergeFacts {
                head_commit: "b".repeat(40),
                ..f.clone()
            },
            MergeFacts {
                base: "release".into(),
                ..f.clone()
            },
            MergeFacts {
                open: false,
                ..f.clone()
            },
        ] {
            assert!(!still_asks(&step, &changed));
        }
        assert!(!still_asks(&PrStep::Close, &f));
    }
}
