//! The job form's part for jobs that start when something happens (#284): which event, its
//! filters and limits, the webhook's address and secret; and the list of a job's runs, which
//! says what started each.

use wraithgrid_core::event_job::{
    is_repo, EventKind, EventTrigger, EVERY_CHOICES, FILTER_MAX, PER_HOUR_MAX, PRE_RUN_MAX,
};
use wraithgrid_i18n::t;
use wraithgrid_schedule::events::{prompt_problem, Hook, JobStatus};

use super::*;

pub(super) struct EventForm {
    on: EventKind,
    every: i64,
    anyone: bool,
    repo: Entity<InputState>,
    branch: Entity<InputState>,
    author: Entity<InputState>,
    label: Entity<InputState>,
    check: Entity<InputState>,
    per_hour: Entity<InputState>,
    pre_run: Entity<InputState>,
    /// The webhook's address and secret, once asked for.
    hook: Option<Result<Hook, String>>,
    /// Which of the two was copied last.
    copied: Option<&'static str>,
}

impl EventForm {
    pub fn new(when: &ScheduleWhen, window: &mut Window, cx: &mut Context<JobDialog>) -> Self {
        let t = match when {
            ScheduleWhen::Event(t) => (**t).clone(),
            _ => EventTrigger::new(EventKind::PullRequest),
        };
        let mut input = |value: String, placeholder: &'static str| {
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            cx.observe(&i, |_, _, cx| cx.notify()).detach();
            i
        };
        EventForm {
            on: t.on,
            every: t.every,
            anyone: t.anyone,
            repo: input(t.repo, t!("the project's")),
            branch: input(t.branch, t!("any")),
            author: input(t.author, t!("any")),
            label: input(t.label, t!("any")),
            check: input(t.check, t!("any")),
            per_hour: input(t.per_hour.to_string(), "5"),
            pre_run: input(t.pre_run, t!("none")),
            hook: None,
            copied: None,
        }
    }

    /// The trigger as the form says it now. A pasted GitHub address is its `owner/name`.
    pub fn trigger(&self, cx: &App) -> EventTrigger {
        let v = |i| JobDialog::value(i, cx);
        let repo = v(&self.repo);
        let on = |kinds: &[EventKind], i| {
            if kinds.contains(&self.on) {
                v(i)
            } else {
                String::new()
            }
        };
        use EventKind::{CheckFailed, Issue, PullRequest};
        EventTrigger {
            on: self.on,
            repo: match (self.on, is_repo(&repo)) {
                (EventKind::Webhook, _) => String::new(),
                (_, true) => repo,
                _ => wraithgrid_git::github_repo(&repo).unwrap_or(repo),
            },
            branch: on(&[PullRequest, CheckFailed], &self.branch),
            author: on(&[PullRequest, CheckFailed, Issue], &self.author),
            label: on(&[PullRequest, Issue], &self.label),
            check: on(&[CheckFailed], &self.check),
            every: self.every,
            anyone: self.anyone,
            per_hour: v(&self.per_hour).parse().unwrap_or(0),
            pre_run: v(&self.pre_run),
        }
    }
}

/// What a card's "Next" says of a job that waits for something.
pub(super) fn next_text(s: &JobStatus, tz: &chrono::Local, now: i64) -> String {
    match (s.waiting, s.full_until) {
        (0, _) if !s.error.is_empty() => s.error.clone(),
        (0, _) if s.watching => t!("when it happens").into(),
        (0, _) => t!("starting to watch").into(),
        (n, Some(t)) => t!("{n} waiting · {when}", n = n, when = fmt_when(tz, t, now)),
        (n, None) => t!("{n} waiting", n = n),
    }
}

fn every_label(minutes: i64) -> String {
    match minutes {
        1 => t!("Every minute").into(),
        60 => t!("Every hour").into(),
        m => t!("Every {m} minutes", m = m),
    }
}

impl JobDialog {
    /// The second row under When: what a job can wait for.
    pub(super) fn event_kinds(&self, cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            (
                EventKind::PullRequest,
                t!("Pull request opened or updated"),
                1.75,
            ),
            (EventKind::CheckFailed, t!("Check failed"), 0.8),
            (EventKind::Issue, t!("Issue opened or labelled"), 1.45),
            (EventKind::Webhook, t!("Webhook"), 0.6),
        ]
        .map(|(k, l, share)| {
            let on = self.kind == Kind::Event && self.event.on == k;
            let mut item =
                crate::settings::screen::seg_item(format!("job-kind-{}", k.as_str()), l, on, cx)
                    .px(z(4.))
                    .text_size(z(12.))
                    .whitespace_nowrap();
            item.style().flex_grow = Some(share);
            item.on_click(cx.listener(move |this, _, window, cx| {
                this.event.on = k;
                if this.kind != Kind::Event {
                    this.set_kind(Kind::Event, window, cx);
                }
                this.load_hook(cx);
                cx.notify();
            }))
        });
        crate::settings::screen::seg_track(cx)
            .w_full()
            .id("job-when-event")
            .role(Role::RadioGroup)
            .aria_label(t!("When something happens"))
            .children(kinds)
            .into_any_element()
    }

    /// The webhook's address and secret, off the UI thread: a port may have to be found.
    pub(super) fn load_hook(&mut self, cx: &mut Context<Self>) {
        let wanted = self.kind == Kind::Event && self.event.on == EventKind::Webhook;
        if wanted && self.event.hook.is_none() {
            self.ask_hook(false, cx);
        }
    }

    fn ask_hook(&mut self, renew: bool, cx: &mut Context<Self>) {
        let (engine, id) = (self.engine.clone(), self.job.id.clone());
        cx.spawn(async move |this, cx| {
            let hook = cx
                .background_spawn(async move {
                    if renew {
                        engine.new_secret(&id)
                    } else {
                        engine.hook(&id)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.event.hook = Some(hook);
                this.event.copied = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn event_problems(&self, cx: &App) -> Vec<(&'static str, String)> {
        let t = self.event.trigger(cx);
        let mut out = vec![];
        let mut bad = |field, why: &str| out.push((field, why.to_string()));
        if t.on != EventKind::Webhook {
            let here = self.workspace().is_some_and(|w| w.machine_id.is_none());
            if t.repo.is_empty() && !here {
                bad(
                    "repo",
                    t!("The project is on another machine: type owner/name."),
                );
            } else if !t.repo.is_empty() && !is_repo(&t.repo) {
                bad("repo", t!("A GitHub repository like owner/name."));
            }
        }
        for (field, text) in [
            ("branch", &t.branch),
            ("author", &t.author),
            ("label", &t.label),
            ("check", &t.check),
        ] {
            if text.chars().count() > FILTER_MAX {
                bad(field, t!("Too long."));
            }
        }
        if !(1..=PER_HOUR_MAX).contains(&t.per_hour) {
            bad("per-hour", t!("A whole number, 1 to 60."));
        }
        if t.pre_run.chars().count() > PRE_RUN_MAX {
            bad("pre-run", t!("Too long."));
        }
        if let Some(why) = prompt_problem(&self.prompt.read(cx).value()) {
            bad("prompt", why);
        }
        out
    }

    /// A named field of the form, with what is wrong with it under it.
    fn event_field(
        &self,
        name: &'static str,
        field: &'static str,
        input: &Entity<InputState>,
        problems: &[(&'static str, String)],
        cx: &App,
    ) -> AnyElement {
        let problem = problems.iter().find(|(f, _)| *f == field);
        team_f(name, Self::input(input, problem.is_some(), cx), cx)
            .children(problem.map(|(_, e)| job_note(e.clone(), pal(cx).err)))
            .into_any_element()
    }

    pub(super) fn event_cells(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Cell> {
        let p = pal(cx);
        let f = &self.event;
        let problems = self.event_problems(cx);
        let mut cells = vec![];
        let names = match f.on {
            EventKind::CheckFailed => "{check}, {branch}, {link}, {title}, {number} and {author}",
            EventKind::Webhook => "",
            _ => "{number}, {title}, {branch}, {link}, {author} and {label}",
        };
        let hint = match names {
            "" => t!("The call's body is added under the prompt as quoted data.").to_string(),
            names => t!(
                "The prompt can use {names}. What happened is added under it as quoted data.",
                names = names
            ),
        };
        cells.push(Cell::Wide(job_note(hint, p.fa).into_any_element()));
        if let Some((_, why)) = problems.iter().find(|(f, _)| *f == "prompt") {
            cells.push(Cell::Wide(job_note(why.clone(), p.err).into_any_element()));
        }

        let field =
            |name, id, input, cx: &App| Cell::One(self.event_field(name, id, input, &problems, cx));
        if f.on == EventKind::Webhook {
            cells.extend(self.hook_cells(cx));
        } else {
            cells.push(field(t!("Repository"), "repo", &f.repo, cx));
            let at = EVERY_CHOICES.iter().position(|m| *m == f.every);
            let mut choices: Vec<i64> = EVERY_CHOICES.to_vec();
            // Set by hand in the config: shown as it is.
            if at.is_none() {
                choices.push(f.every);
            }
            let shown = choices.iter().map(|m| every_label(*m)).collect();
            let every = self.select(
                "job-every",
                t!("Look at GitHub"),
                shown,
                Some(at.unwrap_or(choices.len() - 1)),
                move |this, i, cx| {
                    this.event.every = choices[i];
                    cx.notify();
                },
                window,
                cx,
            );
            cells.push(Cell::One(
                team_f(t!("Look at GitHub"), every, cx).into_any_element(),
            ));
            match f.on {
                EventKind::PullRequest => {
                    cells.push(field(t!("Into branch"), "branch", &f.branch, cx));
                    cells.push(field(t!("Label"), "label", &f.label, cx));
                }
                EventKind::CheckFailed => {
                    cells.push(field(t!("On branch"), "branch", &f.branch, cx));
                    cells.push(field(t!("Check"), "check", &f.check, cx));
                }
                _ => cells.push(field(t!("Label"), "label", &f.label, cx)),
            }
            cells.push(field(t!("Author"), "author", &f.author, cx));
            let from = self.select(
                "job-from",
                t!("Only for events by"),
                vec![t!("People with write access").into(), t!("Anyone").into()],
                Some(usize::from(f.anyone)),
                |this, i, cx| {
                    this.event.anyone = i == 1;
                    cx.notify();
                },
                window,
                cx,
            );
            cells.push(Cell::One(
                team_f(t!("Only for events by"), from, cx).into_any_element(),
            ));
            let how = match f.on {
                EventKind::PullRequest => t!("Runs when one is opened, and at each push to it."),
                EventKind::CheckFailed => {
                    t!("Looks at open pull requests and the commits of these branches (none given: the default one).")
                }
                _ => {
                    t!("With a label: when it is put on an issue, by someone with access. Without: when an issue is opened.")
                }
            };
            cells.push(Cell::Wide(
                job_note(
                    t!("{how}Fields take several, comma separated, and * in branches and checks. Asked through gh, as you are signed in there.", how = format!("{how} ")),
                    p.fa,
                )
                .into_any_element(),
            ));
            if f.anyone {
                cells.push(Cell::Wide(
                    job_note(
                        t!("Anyone on GitHub can start these runs and write the text they read."),
                        p.warn,
                    )
                    .into_any_element(),
                ));
            }
        }
        cells.push(field(
            t!("Runs an hour, at most"),
            "per-hour",
            &f.per_hour,
            cx,
        ));
        cells.push(field(t!("Command before a run"), "pre-run", &f.pre_run, cx));
        cells.push(Cell::Wide(
            job_note(
                t!("The command runs in the project's folder; the run is skipped if it fails. It gets $WRAITHGRID_EVENT_NUMBER, _TITLE, _BRANCH, _LINK, _CHECK, _AUTHOR and _BODY."),
                p.fa,
            )
            .into_any_element(),
        ));
        cells.extend(self.status_note(cx).map(Cell::Wide));
        cells
    }

    fn hook_cells(&self, cx: &mut Context<Self>) -> Vec<Cell> {
        let p = pal(cx);
        let (hook, error) = match &self.event.hook {
            Some(Ok(h)) => (Some(h.clone()), None),
            Some(Err(e)) => (None, Some(e.clone())),
            None => (None, None),
        };
        let row =
            |id: &'static str, shown: String, copy: Option<String>, cx: &mut Context<Self>| {
                let copied = self.event.copied == Some(id);
                div()
                    .flex()
                    .gap(z(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h(z(34.))
                            .px(z(10.))
                            .flex()
                            .items_center()
                            .rounded(crate::tokens::r2())
                            .bg(p.fill)
                            .text_size(z(13.))
                            .text_color(p.mu)
                            .child(div().min_w(px(0.)).truncate().child(shown)),
                    )
                    .child(
                        btn(
                            id,
                            if copied { t!("Copied") } else { t!("Copy") },
                            None,
                            Btn::Ghost,
                            false,
                            copy.is_some(),
                            cx,
                        )
                        .when_some(copy, |d, text| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                this.event.copied = Some(id);
                                cx.notify();
                            }))
                        }),
                    )
            };
        let address = hook.as_ref().map(|h| h.address.clone());
        let secret = hook.map(|h| h.secret);
        let dots = secret.as_ref().map_or("", |_| "••••••••••••••••");
        let renew = btn(
            "hook-new-secret",
            t!("New secret"),
            None,
            Btn::Ghost,
            false,
            secret.is_some(),
            cx,
        )
        .when(secret.is_some(), |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.ask_hook(true, cx)))
        });
        let first = row(
            "hook-copy-address",
            address.clone().unwrap_or_default(),
            address,
            cx,
        );
        let second = row("hook-copy-secret", dots.into(), secret, cx).child(renew);
        let mut cells = vec![
            Cell::Wide(team_f(t!("Address"), first, cx).into_any_element()),
            Cell::Wide(team_f(t!("Secret"), second, cx).into_any_element()),
            Cell::Wide(
                job_note(
                    t!("Takes a POST from this computer while Wraithgrid is open or in the tray. Sign the body with the secret as GitHub does: X-Hub-Signature-256: sha256=<HMAC-SHA256>. The same X-GitHub-Delivery (without one, the same body) counts once."),
                    p.fa,
                )
                .into_any_element(),
            ),
        ];
        if let Some(e) = error {
            cells.push(Cell::Wide(job_note(e, p.err).into_any_element()));
        }
        cells
    }

    /// What the watching job has to say: an error, an event it left out, a call it refused.
    fn status_note(&self, cx: &App) -> Option<AnyElement> {
        if !self.editing {
            return None;
        }
        let p = pal(cx);
        let now = wraithgrid_usage::now_ms();
        let s = self.engine.status(&self.job, now);
        let refused = s.refused.map(|(at, why)| match ago(at, now).as_str() {
            t if t == t!("now") => t!("Refused a call just now: {why}.", why = why),
            t => t!("Refused a call {t} ago: {why}.", t = t, why = why),
        });
        if !s.error.is_empty() {
            return Some(job_note(s.error, p.err).into_any_element());
        }
        let text = refused.or((!s.note.is_empty()).then_some(s.note))?;
        Some(job_note(text, p.warn).into_any_element())
    }

    /// Plan and Ask look before they touch; anything else gets a word of warning.
    pub(super) fn mode_note(&self, cx: &App) -> Option<AnyElement> {
        let mode = self.job.chat_mode.unwrap_or(ChatMode::Default);
        let text = match (mode, &self.job.target) {
            (ChatMode::Plan | ChatMode::Default, ScheduleTarget::New) => return None,
            (ChatMode::Plan | ChatMode::Default, _) => {
                return Some(
                    job_note(t!("That chat is put in this mode for the run."), pal(cx).fa)
                        .into_any_element(),
                )
            }
            _ => t!("These runs read text other people wrote: Plan or Ask before edits is safer."),
        };
        Some(job_note(text, pal(cx).warn).into_any_element())
    }

    /// The job's runs, newest first: when, how it went, what started it; a click shows its chat.
    pub(super) fn run_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.job.runs.is_empty() {
            return None;
        }
        let p = pal(cx);
        let tz = chrono::Local;
        let rows: Vec<AnyElement> = self
            .job
            .runs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let tone = match r.result.as_str() {
                    "done" | "running" => p.ok,
                    "failed" | "missed" => p.err,
                    _ => p.warn,
                };
                let by = match r.started_by.as_str() {
                    "" => t!("On schedule"),
                    by => by,
                };
                let chat = r.pane_id.clone();
                let ws = self.job.ws_id.clone();
                let text = if r.note.is_empty() {
                    by.to_string()
                } else {
                    format!("{by} · {}", r.note)
                };
                let full = SharedString::from(text.clone());
                div()
                    .id(SharedString::from(format!("job-run-{i}")))
                    .role(Role::ListItem)
                    .aria_label(format!("{} {text}", r.result))
                    .h(z(30.))
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .border_t_1()
                    .border_color(p.hair)
                    .text_size(z(12.))
                    .text_color(p.mu)
                    .child(
                        div()
                            .w(z(74.))
                            .flex_none()
                            .text_color(p.fa)
                            .child(fmt_when(&tz, r.at, self.now)),
                    )
                    .child(
                        div()
                            .w(z(54.))
                            .flex_none()
                            .text_color(tone)
                            .child(r.result.clone()),
                    )
                    .child(div().flex_1().min_w(px(0.)).truncate().child(text))
                    .tooltip(move |window, cx| crate::tooltip::tip(full.clone()).build(window, cx))
                    .when_some(chat, |d, pane| {
                        d.cursor_pointer()
                            .hover(|d| d.text_color(p.tx))
                            .child(div().flex_none().child(t!("Open chat")))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(JobEvent::OpenChat(ws.clone(), pane.clone()))
                            }))
                    })
                    .into_any_element()
            })
            .collect();
        let list = div()
            .id("job-runs")
            .role(Role::List)
            .aria_label(t!("Runs"))
            .flex()
            .flex_col()
            .children(rows);
        Some(team_f(t!("Runs"), list, cx).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{every_label, next_text, JobStatus};

    #[test]
    fn a_card_says_what_the_job_waits_for() {
        let now = 1_800_000_000_000;
        let say = |s: &JobStatus| next_text(s, &chrono::Local, now);
        let mut s = JobStatus::default();
        assert_eq!(say(&s), "starting to watch");
        s.watching = true;
        assert_eq!(say(&s), "when it happens");
        s.error = "gh is not signed in.".into();
        assert_eq!(say(&s), "gh is not signed in.");
        // What waits still runs, whatever the last look said.
        s.waiting = 2;
        assert_eq!(say(&s), "2 waiting");
        s.full_until = Some(now + 60_000);
        assert!(say(&s).starts_with("2 waiting · "));
        assert_eq!(every_label(15), "Every 15 minutes");
    }
}
