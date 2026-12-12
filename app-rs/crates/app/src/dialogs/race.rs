//! "Race this prompt" (`RaceDialog.tsx`): the prompt, 2–4 runners (an account each, a model
//! if wanted), the commit they all start from; Start makes their worktrees and chats.

use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};

pub struct RaceTarget {
    pub account: String,
    pub model: Option<String>,
}

pub enum RaceDialogEvent {
    Start {
        prompt: String,
        targets: Vec<RaceTarget>,
    },
    Cancel,
}

struct RunnerRow {
    account: String,
    model: Entity<InputState>,
}

pub struct RaceDialog {
    prompt: Entity<TextareaState>,
    rows: Vec<RunnerRow>,
    accounts: Vec<AccountChoice>,
    /// "From main at abc1234 in ~/p", when read.
    source: Option<Result<String, String>>,
    remote: bool,
    pub error: Option<String>,
    pub busy: bool,
    focus: ModalFocus,
    _read: Option<Task<()>>,
}

impl EventEmitter<RaceDialogEvent> for RaceDialog {}

impl RaceDialog {
    /// For a chat in `cwd` on account `from` (its account first, then one of another CLI).
    pub fn new(
        config: &Config,
        cwd: String,
        from: Option<String>,
        prompt: String,
        remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let accounts: Vec<AccountChoice> = account_choices(config)
            .into_iter()
            .filter(|a| a.signed_in && a.cli.spec().chat)
            .collect();
        let first = from
            .filter(|f| accounts.iter().any(|a| &a.id == f))
            .or_else(|| accounts.first().map(|a| a.id.clone()));
        let first_cli = first
            .as_ref()
            .and_then(|f| accounts.iter().find(|a| &a.id == f))
            .map(|a| a.cli);
        // `firstTargets`: the chat's account, then one of another CLI if there is one.
        let second = accounts
            .iter()
            .find(|a| Some(a.cli) != first_cli)
            .or_else(|| accounts.iter().find(|a| Some(&a.id) != first.as_ref()))
            .or(accounts.first())
            .map(|a| a.id.clone());
        let mut rows = vec![];
        for account in [first, second].into_iter().flatten() {
            rows.push(RunnerRow {
                account,
                model: cx.new(|cx| InputState::new(window, cx).placeholder("Default model")),
            });
        }
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Add a dark mode toggle to the settings page")
                .auto_grow(3, 8)
        });
        if !prompt.is_empty() {
            text.update(cx, |t, cx| t.set_value(prompt, window, cx));
        }
        window.focus(&text.focus_handle(cx), cx);
        let dir = resolve_user_path(&cwd, &home_dir());
        let read = cx.spawn(async move |this, cx| {
            let head = cx
                .background_spawn(
                    async move { wraithgrid_git::head_commit(&GitCli::default(), &dir) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                this.source = Some(head.map(|(branch, sha)| {
                    format!(
                        "From {} at {} in {cwd}",
                        branch.unwrap_or_else(|| "detached HEAD".into()),
                        &sha[..sha.len().min(7)]
                    )
                }));
                cx.notify();
            });
        });
        RaceDialog {
            prompt: text,
            rows,
            accounts,
            source: None,
            remote,
            error: None,
            busy: false,
            focus: ModalFocus::child_first(),
            _read: Some(read),
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let prompt = self.prompt.read(cx).value().trim().to_string();
        let fail = |this: &mut Self, e: &str, cx: &mut Context<Self>| {
            this.error = Some(e.into());
            cx.notify();
        };
        if prompt.is_empty() {
            return fail(self, "Write the prompt first.", cx);
        }
        if !(crate::race::RUNNERS_MIN..=crate::race::RUNNERS_MAX).contains(&self.rows.len()) {
            return fail(self, "Pick 2 to 4 runners.", cx);
        }
        if self.remote {
            return fail(self, "Races run on this computer only.", cx);
        }
        if let Some(Err(e)) = &self.source {
            let e = e.clone();
            return fail(self, &e, cx);
        }
        let targets = self
            .rows
            .iter()
            .map(|r| RaceTarget {
                account: r.account.clone(),
                model: Some(r.model.read(cx).value().trim().to_string()).filter(|m| !m.is_empty()),
            })
            .collect();
        self.busy = true;
        self.error = None;
        cx.emit(RaceDialogEvent::Start {
            prompt: prompt.chars().take(crate::race::PROMPT_MAX).collect(),
            targets,
        });
        cx.notify();
    }

    pub fn failed(&mut self, e: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(e);
        cx.notify();
    }
}

impl Render for RaceDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let n = self.rows.len();
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let chips = self.accounts.iter().map(|a| {
                    let pick = a.id.clone();
                    account_chip(a, a.id == row.account, true, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(r) = this.rows.get_mut(i) {
                                r.account = pick.clone();
                            }
                            cx.notify();
                        },
                    ))
                });
                div()
                    .id(SharedString::from(format!("race-row-{i}")))
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("#{}", i + 1)),
                            )
                            .child(div().flex_1())
                            .when(n > crate::race::RUNNERS_MIN, |d| {
                                d.child(
                                    button(
                                        ["race-rm-0", "race-rm-1", "race-rm-2", "race-rm-3"]
                                            [i.min(3)],
                                        "Remove",
                                        false,
                                        true,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if this.rows.len() > crate::race::RUNNERS_MIN {
                                                this.rows.remove(i);
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(div().flex().flex_wrap().gap_2().children(chips))
                    .child(Input::new(&row.model))
                    .into_any_element()
            })
            .collect();
        let can_add = n < crate::race::RUNNERS_MAX && !self.accounts.is_empty();
        let busy = self.busy;
        frame("race-dialog", "Race this prompt", 560., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && !this.busy {
                    cx.emit(RaceDialogEvent::Cancel);
                    cx.stop_propagation();
                }
            }))
            .child(header(
                "Race this prompt",
                cx.listener(|this, _, _, cx| {
                    if !this.busy {
                        cx.emit(RaceDialogEvent::Cancel)
                    }
                }),
                cx,
            ))
            .child(hint(
                "Each runner gets the same prompt on its own branch from the same commit. Compare what they did, then keep one.",
                cx,
            ))
            .child(label("Prompt", cx))
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.input)
                    .child(Textarea::new(&self.prompt).appearance(false)),
            )
            .child(match &self.source {
                None => hint("Reading the commit…", cx),
                Some(Ok(s)) => hint(s.clone(), cx),
                Some(Err(e)) => hint(e.clone(), cx).text_color(theme.danger),
            })
            .when(self.remote, |d| {
                d.child(hint("Races run on this computer only.", cx).text_color(theme.danger))
            })
            .child(label("Runners", cx))
            .child(hint(format!("{n} of up to {}", crate::race::RUNNERS_MAX), cx))
            .children(rows)
            .when(can_add, |d| {
                d.child(
                    button("race-add", "Add a runner", false, true, cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            let account = this
                                .accounts
                                .iter()
                                .find(|a| !this.rows.iter().any(|r| r.account == a.id))
                                .or(this.accounts.first())
                                .map(|a| a.id.clone());
                            if let Some(account) = account {
                                let model = cx.new(|cx| {
                                    InputState::new(window, cx).placeholder("Default model")
                                });
                                this.rows.push(RunnerRow { account, model });
                            }
                            cx.notify();
                        },
                    )),
                )
            })
            .child(hint(
                "Tip: different CLIs often solve a task in different ways.",
                cx,
            ))
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line("race-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("race-cancel", "Cancel", false, !busy, cx).on_click(cx.listener(
                            |this, _, _, cx| {
                                if !this.busy {
                                    cx.emit(RaceDialogEvent::Cancel)
                                }
                            },
                        )),
                    )
                    .child(
                        button(
                            "race-start",
                            if busy {
                                "Starting…".to_string()
                            } else {
                                format!("Start {n} runners")
                            },
                            true,
                            !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                    ),
            )
    }
}
