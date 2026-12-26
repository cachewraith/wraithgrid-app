//! "Race this prompt" (`RaceDialog.tsx`): the prompt, 2–4 runners (an account each, a model
//! if wanted), the mode every runner starts in, the commit they all start from; Start makes
//! their worktrees and chats.

use super::*;
use crate::tokens::cpx;
use gpui_kit::component::input::{Textarea, TextareaState};
use wraithgrid_core::config::is_chat_model;
use wraithgrid_core::types::ChatMode;
use wraithgrid_i18n::t;

use crate::page::{self, pal, z, Btn};

pub struct RaceTarget {
    pub account: String,
    pub model: Option<String>,
}

pub enum RaceDialogEvent {
    Start {
        prompt: String,
        targets: Vec<RaceTarget>,
        /// None: the default mode (`settings.chatMode` then applies).
        mode: Option<ChatMode>,
    },
    Cancel,
}

struct RunnerRow {
    account: String,
    /// The model typed, when the account's CLI hasn't listed its models.
    model: Entity<InputState>,
    /// The model picked, when it has.
    pick: Option<String>,
}

/// Where the race starts: the branch (None: a detached HEAD) and the commit.
type Head = Result<(Option<String>, String), String>;

pub struct RaceDialog {
    prompt: Entity<TextareaState>,
    rows: Vec<RunnerRow>,
    accounts: Vec<AccountChoice>,
    cwd: String,
    /// The folder is a worktree of the project (" (a worktree)").
    worktree: bool,
    source: Option<Head>,
    remote: bool,
    mode: Option<ChatMode>,
    /// The select whose list is open.
    open_pick: Option<SharedString>,
    pub error: Option<String>,
    pub busy: bool,
    focus: ModalFocus,
    _read: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<RaceDialogEvent> for RaceDialog {}

/// `CHAT_MODE_LABEL`.
fn mode_label(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Default => t!("Ask before edits"),
        ChatMode::AcceptEdits => t!("Accept edits"),
        ChatMode::Plan => t!("Plan"),
        ChatMode::Auto => t!("Auto"),
        ChatMode::DontAsk => t!("Don't ask"),
        ChatMode::BypassPermissions => t!("Full access"),
    }
}

/// The models the account's CLI listed (`accountInfo[id].models`), its `default` left out.
fn listed_models(account: &str, cx: &App) -> Vec<(String, String)> {
    cx.try_global::<crate::settings::AccountModels>()
        .and_then(|m| m.0.get(account))
        .map(|m| m.iter().filter(|(v, _)| v != "default").cloned().collect())
        .unwrap_or_default()
}

/// A share of a row (`grid-template-columns: … minmax(0, 1.3fr) …`).
fn grow(mut d: Div, share: f32) -> Div {
    d.style().flex_grow = Some(share);
    d.style().flex_shrink = Some(1.);
    d.style().flex_basis = Some(relative(0.).into());
    d.min_w(px(0.))
}

impl RaceDialog {
    /// For a chat in `cwd` on account `from` (its account first, then one of another CLI).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: &Config,
        cwd: String,
        worktree: bool,
        from: Option<String>,
        prompt: String,
        remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let accounts: Vec<AccountChoice> = account_choices(config)
            .into_iter()
            .filter(|a| a.signed_in && config.opens_chat(a.cli))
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
        let mut subs = vec![];
        let mut rows = vec![];
        for account in [first, second].into_iter().flatten() {
            rows.push(Self::row(account, &mut subs, window, cx));
        }
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("Add a dark mode toggle to the settings page"))
                .auto_grow(4, 8)
        });
        if !prompt.is_empty() {
            text.update(cx, |t, cx| t.set_value(prompt, window, cx));
        }
        // Start follows what is typed.
        subs.push(cx.observe(&text, |_, _, cx| cx.notify()));
        subs.push(cx.observe_global::<crate::settings::AccountModels>(|_, cx| cx.notify()));
        window.focus(&text.focus_handle(cx), cx);
        let dir = resolve_user_path(&cwd, &home_dir());
        let read = cx.spawn(async move |this, cx| {
            let head = cx
                .background_spawn(
                    async move { wraithgrid_git::head_commit(&GitCli::default(), &dir) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                this.source = Some(head);
                cx.notify();
            });
        });
        RaceDialog {
            prompt: text,
            rows,
            accounts,
            cwd,
            worktree,
            source: None,
            remote,
            mode: config.settings.chat_mode,
            open_pick: None,
            error: None,
            busy: false,
            focus: ModalFocus::child_first(),
            _read: Some(read),
            _subs: subs,
        }
    }

    fn row(
        account: String,
        subs: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunnerRow {
        let model = cx.new(|cx| InputState::new(window, cx).placeholder(t!("default model")));
        subs.push(cx.observe(&model, |_, _, cx| cx.notify()));
        RunnerRow {
            account,
            model,
            pick: None,
        }
    }

    /// A runner's model: the one picked from its CLI's list, else the one typed.
    fn model_of(&self, row: &RunnerRow, cx: &App) -> Option<String> {
        if listed_models(&row.account, cx).is_empty() {
            Some(row.model.read(cx).value().trim().to_string()).filter(|m| !m.is_empty())
        } else {
            row.pick.clone()
        }
    }

    /// `ready`: a prompt, 2–4 runners with valid models, the commit read, on this computer.
    fn ready(&self, cx: &App) -> bool {
        let models_ok = self
            .rows
            .iter()
            .all(|r| self.model_of(r, cx).is_none_or(|m| is_chat_model(&m)));
        !self.busy
            && !self.remote
            && matches!(self.source, Some(Ok(_)))
            && !self.prompt.read(cx).value().trim().is_empty()
            && models_ok
            && self.rows.len() >= crate::race::RUNNERS_MIN
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let prompt = self.prompt.read(cx).value().trim().to_string();
        let targets = self
            .rows
            .iter()
            .map(|r| RaceTarget {
                account: r.account.clone(),
                model: self.model_of(r, cx),
            })
            .collect();
        self.busy = true;
        self.error = None;
        cx.emit(RaceDialogEvent::Start {
            prompt: prompt.chars().take(crate::race::PROMPT_MAX).collect(),
            targets,
            mode: self.mode.filter(|m| *m != ChatMode::Default),
        });
        cx.notify();
    }

    pub fn failed(&mut self, e: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(e);
        cx.notify();
    }

    /// A select (`race_view::select`), its list open while it is the one picked.
    #[allow(clippy::too_many_arguments)]
    fn select(
        &self,
        id: SharedString,
        aria: String,
        options: Vec<String>,
        current: Option<usize>,
        on_pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_pick.as_ref() == Some(&id);
        crate::race_view::select(
            id,
            aria,
            options,
            current,
            open,
            |this: &mut Self, v| this.open_pick = v,
            on_pick,
            window,
            cx,
        )
    }

    /// `.race-row`: `#n`, the logo, the account, the model, the branch it will get, remove.
    fn runner_row(
        &self,
        i: usize,
        slug: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let row = &self.rows[i];
        let account = self.accounts.iter().find(|a| a.id == row.account);
        let at = self.accounts.iter().position(|a| a.id == row.account);
        let accounts = self.select(
            format!("race-acct-{i}").into(),
            t!("Runner {i} account", i = i + 1),
            self.accounts
                .iter()
                .map(|a| format!("{} · {}", a.name, a.cli.spec().label))
                .collect(),
            at,
            move |this, k, window, cx| {
                let Some(id) = this.accounts.get(k).map(|a| a.id.clone()) else {
                    return;
                };
                if let Some(r) = this.rows.get_mut(i) {
                    // A new account: its model starts over (`model: null`).
                    if r.account != id {
                        r.account = id;
                        r.pick = None;
                        r.model.update(cx, |m, cx| m.set_value("", window, cx));
                    }
                }
            },
            window,
            cx,
        );
        let models = listed_models(&row.account, cx);
        let model: AnyElement = if models.is_empty() {
            let typed = row.model.read(cx).value().trim().to_string();
            let bad = !typed.is_empty() && !is_chat_model(&typed);
            page::field(&row.model, false, bad, cx)
                .when(bad, |d| d.border_1().border_color(p.err))
                .into_any_element()
        } else {
            let at = row
                .pick
                .as_ref()
                .and_then(|m| models.iter().position(|(v, _)| v == m))
                .map_or(0, |k| k + 1);
            let values: Vec<Option<String>> = std::iter::once(None)
                .chain(models.iter().map(|(v, _)| Some(v.clone())))
                .collect();
            self.select(
                format!("race-model-{i}").into(),
                t!("Runner {i} model", i = i + 1),
                std::iter::once(t!("Default model").to_string())
                    .chain(models.iter().map(|(_, l)| l.clone()))
                    .collect(),
                Some(at),
                move |this, k, _, _| {
                    if let Some(r) = this.rows.get_mut(i) {
                        r.pick = values.get(k).cloned().flatten();
                    }
                },
                window,
                cx,
            )
        };
        let can_remove = self.rows.len() > crate::race::RUNNERS_MIN;
        div()
            .id(SharedString::from(format!("race-row-{i}")))
            .min_h(z(44.))
            .flex()
            .items_center()
            .gap(z(8.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .w(z(24.))
                    .flex_none()
                    .font_family(crate::fonts::mono())
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(format!("#{}", i + 1)),
            )
            .child(
                div()
                    .w(z(18.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .children(
                        account
                            .map(|a| crate::shell::provider_mark(a.cli.as_str(), &a.name, 15., cx)),
                    ),
            )
            .child(grow(div(), 1.3).child(accounts))
            .child(grow(div(), 1.).child(model))
            .child(
                // `direction: rtl`: the end (`…-file-2`) is what tells runners apart.
                grow(div(), 0.9)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .font_family(crate::fonts::mono())
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(crate::race::race_branch(slug, i + 1)),
            )
            .child(
                div().w(z(28.)).flex_none().child(
                    page::icon_btn(
                        SharedString::from(format!("race-rm-{i}")),
                        t!("Remove runner {i}", i = i + 1),
                        "Close",
                        cx,
                    )
                    .when(!can_remove, |d| d.opacity(0.4).cursor_default())
                    .when(can_remove, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if this.rows.len() > crate::race::RUNNERS_MIN && i < this.rows.len() {
                                this.rows.remove(i);
                                this.open_pick = None;
                            }
                            cx.notify();
                        }))
                    }),
                ),
            )
            .into_any_element()
    }

    /// `.race-src`: the branch and commit the runners start from, and the folder.
    fn source_line(&self, cx: &App) -> Div {
        let p = pal(cx);
        let warn = |t: String| div().text_color(p.warn).truncate().child(t);
        let line = div()
            .flex()
            .items_center()
            .gap(z(8.))
            .min_w(px(0.))
            .text_size(z(13.))
            .text_color(p.mu)
            .children(crate::icons::named("Branch", z(14.), p.mu));
        if self.remote {
            return line.child(warn(t!("Races run on this computer only.").into()));
        }
        match &self.source {
            None => line.child(
                div()
                    .truncate()
                    .child(t!("Reading {cwd}\u{2026}", cwd = self.cwd)),
            ),
            Some(Err(e)) => line.child(warn(e.clone())),
            Some(Ok((branch, sha))) => line.child(
                div()
                    .flex()
                    .items_baseline()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(format!("{}\u{a0}", t!("From")))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.tx)
                            .child(branch.clone().unwrap_or_else(|| t!("detached HEAD").into())),
                    )
                    .child(format!("\u{a0}{}\u{a0}", t!("at")))
                    .child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .child(sha.chars().take(7).collect::<String>()),
                    )
                    .child(format!("\u{a0}{}\u{a0}", t!("in")))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .child(format!(
                                "{}{}",
                                self.cwd,
                                if self.worktree {
                                    format!(" {}", t!("(a worktree)"))
                                } else {
                                    String::new()
                                }
                            )),
                    ),
            ),
        }
    }
}

impl Render for RaceDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let p = pal(cx);
        let theme = cx.theme().clone();
        let n = self.rows.len();
        let slug = crate::race::race_slug(&self.prompt.read(cx).value());
        let rows: Vec<AnyElement> = (0..n)
            .map(|i| self.runner_row(i, &slug, window, cx))
            .collect();
        let can_add = n < crate::race::RUNNERS_MAX && !self.accounts.is_empty();
        let busy = self.busy;
        let ready = self.ready(cx);
        // The tip, when every runner is on one CLI and there are accounts of another.
        let clis: std::collections::HashSet<AgentCli> = self
            .rows
            .iter()
            .filter_map(|r| self.accounts.iter().find(|a| a.id == r.account))
            .map(|a| a.cli)
            .collect();
        let tip = clis.len() < 2
            && n >= 2
            && self
                .accounts
                .first()
                .is_some_and(|f| self.accounts.iter().any(|a| a.cli != f.cli));
        let mode_at = ChatMode::ALL
            .iter()
            .position(|m| *m == self.mode.unwrap_or(ChatMode::Default));
        let mode = self.select(
            "race-mode".into(),
            t!("Race mode").into(),
            ChatMode::ALL
                .iter()
                .map(|m| mode_label(*m).into())
                .collect(),
            mode_at,
            |this, k, _, _| {
                this.mode = ChatMode::ALL
                    .get(k)
                    .copied()
                    .filter(|m| *m != ChatMode::Default);
            },
            window,
            cx,
        );
        let field_name = |name: &'static str| div().text_size(z(12.)).text_color(p.fa).child(name);
        let (hov, mu) = (theme.foreground.opacity(0.1), theme.muted_foreground);
        frame("race-dialog", t!("Race this prompt"), 680., window, cx)
            .gap(z(14.))
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && !this.busy {
                    if this.open_pick.take().is_none() {
                        cx.emit(RaceDialogEvent::Cancel);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // `.race-dlg .dlg-hd`: the title with IconRace, the hint under it.
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(z(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(z(8.))
                                    .text_size(cpx(16.))
                                    .line_height(cpx(24.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .children(crate::icons::named("Race", z(16.), p.tx))
                                    .child(t!("Race this prompt")),
                            )
                            .child(div().text_size(z(13.)).text_color(p.fa).child(t!(
                                "Each runner gets the same prompt on its own branch from \
                                         the same commit. Compare what they did, then keep one."
                            ))),
                    )
                    .child(
                        div()
                            .id("dialog-close")
                            .a11y_button(t!("Close dialog (Esc)"))
                            .size(cpx(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::tokens::r2())
                            .cursor_pointer()
                            .child(crate::motion::glow(None, hov, crate::tokens::r2()))
                            .child(ic("Close", 16., mu))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.busy {
                                    cx.emit(RaceDialogEvent::Cancel)
                                }
                            })),
                    ),
            )
            // `.team-f`: Prompt.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .child(field_name(t!("Prompt")))
                    .child(
                        div()
                            .min_h(z(76.))
                            .px(z(10.))
                            .py(z(8.))
                            .rounded(crate::tokens::r2())
                            .bg(p.fill)
                            .text_size(z(13.))
                            .line_height(relative(1.5))
                            .child(Textarea::new(&self.prompt).appearance(false)),
                    ),
            )
            .child(self.source_line(cx))
            // `.race-runners`: the legend, then a row per runner between hairlines.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pb(z(6.))
                            .flex()
                            .items_baseline()
                            .gap(z(4.))
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(t!("Runners"))
                            .child(div().font_family(crate::fonts::mono()).child(t!(
                                "{n} of up to {runners_max}",
                                n = n,
                                runners_max = crate::race::RUNNERS_MAX
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .border_t_1()
                            .border_color(p.line)
                            .children(rows),
                    )
                    .when(can_add, |d| {
                        // `.team-add`: a quiet 40px row, no fill.
                        let (fa, tx) = (p.fa, p.tx);
                        d.child(
                            div().flex().child(
                                div()
                                    .id("race-add")
                                    .a11y_button(t!("Add a runner"))
                                    .h(z(40.))
                                    .px(z(10.))
                                    .flex()
                                    .items_center()
                                    .gap(z(8.))
                                    .text_size(z(13.))
                                    .text_color(fa)
                                    .cursor_pointer()
                                    .hover(|d| d.text_color(tx))
                                    .children(crate::icons::named("Plus", z(14.), fa))
                                    .child(t!("Add a runner"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let account = this
                                            .accounts
                                            .iter()
                                            .find(|a| !this.rows.iter().any(|r| r.account == a.id))
                                            .or(this.accounts.first())
                                            .map(|a| a.id.clone());
                                        if let Some(account) = account {
                                            let mut subs = vec![];
                                            let row = Self::row(account, &mut subs, window, cx);
                                            this.rows.push(row);
                                            this._subs.extend(subs);
                                        }
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .when(self.accounts.is_empty(), |d| {
                        d.child(
                            div()
                                .pt(z(8.))
                                .text_size(z(13.))
                                .text_color(p.warn)
                                .child(t!("Add an account of a CLI with a chat view first.")),
                        )
                    }),
            )
            // `.race-mode`: Mode for every runner.
            .child(
                div()
                    .max_w(z(260.))
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .child(
                        div()
                            .flex()
                            .gap(z(4.))
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(t!("Mode"))
                            .child(div().text_color(p.mu).child(t!("for every runner"))),
                    )
                    .child(mode),
            )
            .when(tip, |d| {
                d.child(div().text_size(z(13.)).text_color(p.fa).child(t!(
                    "Tip: different CLIs often solve a task in different ways."
                )))
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line("race-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        page::btn(
                            "race-cancel",
                            t!("Cancel"),
                            None,
                            Btn::Ghost,
                            false,
                            !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                cx.emit(RaceDialogEvent::Cancel)
                            }
                        })),
                    )
                    .child(
                        page::btn(
                            "race-start",
                            if busy {
                                t!("Starting…").to_string()
                            } else {
                                t!("Start {n} runners", n = n)
                            },
                            Some("Race"),
                            Btn::Primary,
                            false,
                            ready,
                            cx,
                        )
                        .when(ready, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.start(cx)))
                        }),
                    ),
            )
    }
}
