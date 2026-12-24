//! Fix failing checks (#273): the pull request tab's button on the failed checks. It reads each
//! one's job, step and log end through `gh` (`wraithgrid_git::fix_checks`), off the UI thread,
//! and puts the message in the box of the chat on this folder; the user sends it.

use gpui_kit::*;

use wraithgrid_git::{fix_checks, CheckState, GitCli, PrCheck, PrView, LOG_BUFFER};

use super::review::{gh, gh_note};
use super::ui::{self, z, Btn, Pal};
use super::ChangesPanel;
use crate::shell::hand_over::{HandAs, HandOver};

/// Which checks are being read: every failed one, or the one in that row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    All,
    Row(usize),
}

#[derive(Default)]
pub(super) struct Fix {
    busy: Option<Which>,
    /// Lines under the button: a log that could not be read, or why nothing was handed over.
    said: Vec<String>,
    /// Another pane or a later click: an older answer is dropped.
    ask: u64,
}

impl Fix {
    pub(super) fn reset(&mut self) {
        self.busy = None;
        self.said.clear();
        self.ask += 1;
    }
}

fn failed(c: &PrCheck) -> bool {
    c.state == CheckState::Fail
}

impl ChangesPanel {
    /// Puts `text` in the box of the chat on this folder, unsent (`Shell::hand_over`). An
    /// error goes to `said`.
    pub(super) fn hand_to_chat(
        &self,
        text: String,
        said: fn(&mut ChangesPanel, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = HandOver {
            folder: self.cwd.display().to_string(),
            pane: None,
            text,
            how: HandAs::Text,
        };
        let me = cx.entity().downgrade();
        self.with_shell_window(window, cx, move |s, window, cx| {
            let Err(e) = s.hand_over(&h, window, cx) else {
                return;
            };
            let _ = me.update(cx, |this, cx| {
                said(this, e);
                cx.notify();
            });
        });
    }

    fn fix(&mut self, which: Which, pr: &PrView, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.fix.busy.is_some() {
            return;
        }
        let checks: Vec<PrCheck> = match which {
            Which::All => pr.checks.iter().filter(|c| failed(c)).cloned().collect(),
            Which::Row(i) => pr.checks.get(i).cloned().into_iter().collect(),
        };
        let fix = &mut self.review.fix;
        fix.reset();
        fix.busy = Some(which);
        let ask = fix.ask;
        let (cwd, pr) = (self.cwd.clone(), pr.clone());
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    let gh = GitCli {
                        max_buffer: LOG_BUFFER,
                        ..gh()
                    };
                    fix_checks(&GitCli::default(), &gh, &cwd, &pr, &checks)
                })
                .await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let fix = &mut this.review.fix;
                    if fix.ask != ask {
                        return;
                    }
                    fix.busy = None;
                    match r {
                        Ok(Ok(m)) => {
                            fix.said = m.notes;
                            this.hand_to_chat(
                                m.text,
                                |this, e| this.review.fix.said.push(e),
                                window,
                                cx,
                            );
                        }
                        Ok(Err(state)) => fix.said.extend(gh_note(state, false)),
                        Err(e) => fix.said.push(e),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn fix_button(
        &self,
        which: Which,
        pr: &PrView,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy = self.review.fix.busy;
        let (id, label, kind) = match which {
            Which::All => ("gr-fix".into(), "Fix failing checks", Btn::Plain),
            Which::Row(i) => (format!("gr-fix-{i}"), "Fix", Btn::Ghost),
        };
        let label = if busy == Some(which) {
            "Reading\u{2026}"
        } else {
            label
        };
        let b = ui::btn(id, label, kind, busy.is_none(), p).tooltip(|window, cx| {
            crate::tooltip::tip(
                "Puts what failed and the end of its log in the message box of the chat on this branch, not sent",
            )
            .build(window, cx)
        });
        if busy.is_some() {
            return b;
        }
        let pr = pr.clone();
        b.on_click(cx.listener(move |this, _, window, cx| this.fix(which, &pr, window, cx)))
    }

    /// A failed check's own Fix, in its row.
    pub(super) fn fix_one(
        &self,
        i: usize,
        pr: &PrView,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        failed(pr.checks.get(i)?).then(|| self.fix_button(Which::Row(i), pr, p, cx))
    }

    /// Under the checks' summary: Fix failing checks and what came of it, or that none failed.
    pub(super) fn fix_all(&self, pr: &PrView, p: &Pal, cx: &mut Context<Self>) -> Div {
        let row = div().flex().flex_col().items_start().gap(z(4.)).mt(z(4.));
        if !pr.checks.iter().any(failed) {
            return row.child(ui::hint("No failed checks.", false, p));
        }
        row.child(self.fix_button(Which::All, pr, p, cx)).children(
            self.review
                .fix
                .said
                .iter()
                .map(|s| ui::hint(s.clone(), false, p)),
        )
    }
}
