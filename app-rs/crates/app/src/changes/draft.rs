//! "Write message" and "Write with agent" (#275): an agent drafts the commit message, or the
//! pull request's title and description, into the footer's fields. It runs apart from the chat
//! (`wraithgrid_chat::one_off`), Stop ends it, nothing is committed or opened by it, and typed
//! text is replaced only after a yes, with Undo to bring it back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::one_off::{self, OneOffError};
use wraithgrid_chat::TurnUsage;
use wraithgrid_git::draft::{
    commit_input, draft_prompt, pr_input, read_draft, DraftField, DraftKind, DraftText,
};
use wraithgrid_git::GitCli;

use super::ui::{self, z, Btn, Pal};
use super::ChangesPanel;
use crate::shell::draft::DraftJob;

/// A draft being written; dropping it ends the agent's process.
struct Run {
    id: u64,
    kind: DraftKind,
    who: String,
    /// What the field held at the start: that much may be replaced.
    over: DraftText,
    stop: Arc<AtomicBool>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// "Replace what you typed?", before the agent is asked or once its draft is there.
struct Ask {
    kind: DraftKind,
    draft: Option<(DraftText, Option<String>)>,
}

#[derive(Default)]
pub(super) struct Drafts {
    seq: u64,
    run: Option<Run>,
    ask: Option<Ask>,
    /// What to say under a field: whether it is an error, and the words.
    said: Option<(DraftKind, bool, String)>,
    commit: DraftField,
    pr: DraftField,
}

impl Drafts {
    fn field(&mut self, kind: DraftKind) -> &mut DraftField {
        match kind {
            DraftKind::Commit => &mut self.commit,
            DraftKind::Pr => &mut self.pr,
        }
    }

    /// The field's row has something to show: the agent at work, a question, a word, Undo.
    pub(super) fn has_row(&self, kind: DraftKind) -> bool {
        let field = match kind {
            DraftKind::Commit => &self.commit,
            DraftKind::Pr => &self.pr,
        };
        self.run.as_ref().is_some_and(|r| r.kind == kind)
            || self.ask.as_ref().is_some_and(|a| a.kind == kind)
            || self.said.as_ref().is_some_and(|s| s.0 == kind)
            || field.can_undo()
            || field.can_redo()
    }

    /// Ends what is being written or asked for that field.
    pub(super) fn stop(&mut self, kind: DraftKind) {
        self.run.take_if(|r| r.kind == kind);
        self.ask.take_if(|a| a.kind == kind);
        self.said.take_if(|s| s.0 == kind);
    }

    /// Another pane. The message box keeps its text, so its Undo stays too.
    pub(super) fn reset(&mut self) {
        self.stop(DraftKind::Commit);
        self.close_pr();
    }

    pub(super) fn committed(&mut self) {
        self.stop(DraftKind::Commit);
        self.commit = DraftField::default();
    }

    /// The form opened with these values of the app's.
    pub(super) fn open_pr(&mut self, title: &str, body: &str) {
        self.stop(DraftKind::Pr);
        self.pr = DraftField::given(DraftText {
            title: title.into(),
            body: body.into(),
        });
    }

    pub(super) fn close_pr(&mut self) {
        self.stop(DraftKind::Pr);
        self.pr = DraftField::default();
    }
}

struct Drafted {
    text: DraftText,
    note: Option<String>,
    usage: Option<TurnUsage>,
}

/// Reads the changes, asks the agent and reads its answer (blocking).
fn write(
    kind: DraftKind,
    cwd: PathBuf,
    files: Option<Vec<String>>,
    base: String,
    job: DraftJob,
    stop: &AtomicBool,
) -> Result<Drafted, OneOffError> {
    let git = GitCli::default();
    let input = match kind {
        DraftKind::Commit => commit_input(&git, &cwd, files.as_deref()),
        DraftKind::Pr => pr_input(&git, &cwd, &base),
    }
    .map_err(OneOffError::Failed)?;
    std::fs::create_dir_all(&job.launch.cwd).map_err(|e| OneOffError::Failed(e.to_string()))?;
    let prompt = draft_prompt(kind, &input, &job.style);
    let answer = one_off::ask(&job.cli, job.launch, job.model, &prompt, stop)?;
    let text = read_draft(kind, &answer.text)
        .ok_or_else(|| OneOffError::Failed("The agent gave no answer.".into()))?;
    Ok(Drafted {
        text,
        note: input.note(),
        usage: answer.usage,
    })
}

impl ChangesPanel {
    /// What the field (the form's two) holds; None once the form is closed.
    fn drafted_over(&self, kind: DraftKind, cx: &App) -> Option<DraftText> {
        match kind {
            DraftKind::Commit => Some(DraftText::commit(
                self.foot.message.read(cx).value().to_string(),
            )),
            DraftKind::Pr => self.foot.pr.as_ref().map(|f| f.text(cx)),
        }
    }

    fn set_drafted(
        &mut self,
        kind: DraftKind,
        t: &DraftText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            DraftKind::Commit => self
                .foot
                .message
                .update(cx, |s, cx| s.set_value(t.body.clone(), window, cx)),
            DraftKind::Pr => {
                if let Some(f) = self.foot.pr.as_ref() {
                    f.set_text(t, window, cx);
                }
            }
        }
    }

    /// Asks the agent for a draft; first asks the user when it would replace what they typed.
    fn start_draft(
        &mut self,
        kind: DraftKind,
        agreed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(over) = self.drafted_over(kind, cx) else {
            return;
        };
        if self.foot.drafts.run.is_some() || self.foot.busy.is_some() {
            return;
        }
        cx.notify();
        self.foot.drafts.stop(kind);
        if !agreed && self.foot.drafts.field(kind).is_typed(&over) {
            self.foot.drafts.ask = Some(Ask { kind, draft: None });
            return;
        }
        let shell = self.shell.as_ref().and_then(WeakEntity::upgrade);
        let (Some(shell), Some(pane)) = (shell, self.pane.as_ref()) else {
            return;
        };
        let job = match shell.read(cx).draft_job(&pane.id) {
            Ok(job) => job,
            Err(e) => {
                self.foot.drafts.said = Some((kind, true, e));
                return;
            }
        };
        let (who, account) = (job.who.clone(), job.account.clone());
        let (cwd, files) = (self.cwd.clone(), self.commit_list());
        let base = self
            .foot
            .pr
            .as_ref()
            .map(|f| f.base(cx))
            .unwrap_or_default();
        let stop = Arc::new(AtomicBool::new(false));
        let drafts = &mut self.foot.drafts;
        drafts.seq += 1;
        let id = drafts.seq;
        drafts.run = Some(Run {
            id,
            kind,
            who,
            over,
            stop: stop.clone(),
        });
        // A thread of its own: it waits for the agent, up to minutes.
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(write(kind, cwd, files, base, job, &stop));
        });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = rx
                .await
                .unwrap_or_else(|_| Err(OneOffError::Failed("The draft failed.".into())));
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Ok(Drafted { usage: Some(u), .. }) = &r {
                        let u = u.clone();
                        this.with_shell(cx, move |s, cx| s.record_draft(account, &u, cx));
                    }
                    this.drafted(id, r, window, cx);
                });
            });
        })
        .detach();
    }

    /// The agent answered: into the field, unless the user typed there meanwhile.
    fn drafted(
        &mut self,
        id: u64,
        r: Result<Drafted, OneOffError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Stopped, or for another pane or form.
        let Some(run) = self.foot.drafts.run.take_if(|r| r.id == id) else {
            return;
        };
        let kind = run.kind;
        let Some(now) = self.drafted_over(kind, cx) else {
            return;
        };
        cx.notify();
        match r {
            Err(OneOffError::Stopped) => {}
            Err(OneOffError::Failed(e)) => self.foot.drafts.said = Some((kind, true, e)),
            Ok(d) if now != run.over && self.foot.drafts.field(kind).is_typed(&now) => {
                self.foot.drafts.ask = Some(Ask {
                    kind,
                    draft: Some((d.text, d.note)),
                });
            }
            Ok(d) => self.land_draft(kind, now, d.text, d.note, window, cx),
        }
    }

    fn land_draft(
        &mut self,
        kind: DraftKind,
        now: DraftText,
        text: DraftText,
        note: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_drafted(kind, &text, window, cx);
        // As the field has it, so an unedited draft is known again.
        let text = self.drafted_over(kind, cx).unwrap_or(text);
        self.foot.drafts.field(kind).land(now, text);
        self.foot.drafts.said = note.map(|n| (kind, false, n));
    }

    /// The question's Replace.
    fn replace_typed(&mut self, kind: DraftKind, window: &mut Window, cx: &mut Context<Self>) {
        let ask = self.foot.drafts.ask.take_if(|a| a.kind == kind);
        match (ask.and_then(|a| a.draft), self.drafted_over(kind, cx)) {
            (Some((text, note)), Some(now)) => {
                self.land_draft(kind, now, text, note, window, cx);
                cx.notify();
            }
            _ => self.start_draft(kind, true, window, cx),
        }
    }

    fn step_draft(
        &mut self,
        kind: DraftKind,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.drafted_over(kind, cx) else {
            return;
        };
        let field = self.foot.drafts.field(kind);
        let text = if redo {
            field.redo(now)
        } else {
            field.undo(now)
        };
        if let Some(text) = text {
            self.foot.drafts.said = None;
            self.set_drafted(kind, &text, window, cx);
            cx.notify();
        }
    }

    /// The agent's button beside Commit, while there is nothing else to say about its draft.
    pub(super) fn draft_button(&self, can: bool, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let can = can && self.foot.drafts.run.is_none() && self.foot.busy.is_none();
        ui::icon_btn(
            "dp-draft-write",
            "Sparkle",
            "Write the message with an agent. Nothing is committed.",
            can,
            p,
        )
        .when(can, |b| {
            b.on_click(cx.listener(move |this, _, window, cx| {
                this.start_draft(DraftKind::Commit, false, window, cx)
            }))
        })
        .into_any_element()
    }

    /// The row under a field: the button (`can`: there is something to write from), then the
    /// agent at work with Stop, or the question, and Undo once a draft landed.
    pub(super) fn draft_row(
        &self,
        kind: DraftKind,
        can: bool,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let d = &self.foot.drafts;
        let id = |part: &str| {
            SharedString::from(match kind {
                DraftKind::Commit => format!("dp-draft-{part}"),
                DraftKind::Pr => format!("dp-pr-draft-{part}"),
            })
        };
        let row = div().flex().flex_wrap().items_center().gap(z(6.));
        let words = |text: SharedString| div().flex_1().min_w(px(0.)).text_size(z(13.)).child(text);
        let row: AnyElement =
            if let Some(run) = d.run.as_ref().filter(|r| r.kind == kind) {
                row.child(
                    div()
                        .id(id("working"))
                        .role(Role::Status)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(crate::motion::shimmer(
                            div().text_size(z(13.)),
                            id("shimmer"),
                            format!("{} is writing\u{2026}", run.who),
                            p.fa,
                            p.tx,
                        )),
                )
                .child(
                    ui::btn(id("stop"), "Stop", Btn::Plain, true, p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.foot.drafts.stop(kind);
                            cx.notify();
                        },
                    )),
                )
                .into_any_element()
            } else if let Some(ask) = d.ask.as_ref().filter(|a| a.kind == kind) {
                let text = if ask.draft.is_some() {
                    "The draft is ready. Replace what you typed?"
                } else {
                    "Replace what you typed with a draft?"
                };
                row.id(id("ask"))
                    .role(Role::Alert)
                    .child(words(text.into()))
                    .child(
                        ui::btn(id("keep"), "Keep mine", Btn::Ghost, true, p).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.foot.drafts.ask = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ui::btn(id("replace"), "Replace", Btn::Pri, true, p).on_click(cx.listener(
                            move |this, _, window, cx| this.replace_typed(kind, window, cx),
                        )),
                    )
                    .into_any_element()
            } else {
                let field = match kind {
                    DraftKind::Commit => &d.commit,
                    DraftKind::Pr => &d.pr,
                };
                let (label, tip) = match kind {
                    DraftKind::Commit => (
                        "Write message",
                        "An agent drafts it from the files to commit. Nothing is committed.",
                    ),
                    DraftKind::Pr => (
                        "Write with agent",
                        "An agent drafts both from the branch\u{2019}s commits. Nothing is opened.",
                    ),
                };
                let can = can && d.run.is_none() && self.foot.busy.is_none();
                let step = |part: &str, label: &'static str, redo: bool, cx: &mut Context<Self>| {
                    ui::btn(id(part), label, Btn::Ghost, true, p).on_click(cx.listener(
                        move |this, _, window, cx| this.step_draft(kind, redo, window, cx),
                    ))
                };
                row.child(
                    ui::btn(id("write"), label, Btn::Ghost, can, p)
                        .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                        .when(can, |b| {
                            b.on_click(cx.listener(move |this, _, window, cx| {
                                this.start_draft(kind, false, window, cx)
                            }))
                        }),
                )
                .when(field.can_undo(), |r| {
                    r.child(step("undo", "Undo", false, cx))
                })
                .when(field.can_redo(), |r| {
                    r.child(step("redo", "Redo", true, cx))
                })
                .into_any_element()
            };
        div()
            .flex()
            .flex_col()
            .gap(z(4.))
            .child(row)
            .when_some(
                d.said.clone().filter(|(k, _, _)| *k == kind),
                |col, (_, err, text)| {
                    col.child(
                        div()
                            .id(id("said"))
                            .role(Role::Status)
                            .child(ui::hint(text, err, p)),
                    )
                },
            )
            .into_any_element()
    }
}
