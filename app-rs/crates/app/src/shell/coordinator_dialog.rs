//! A coordinated team's two asks (#282). "Start the team?": the goal, every account the run
//! will use, its limits. "Merge …?": what a branch would bring into the project's.

use std::path::PathBuf;
use wraithgrid_i18n::{t, tn};

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_git::{head_commit, merge_team_branch, team_work, GitCli, TeamWork};
use wraithgrid_team::{Limits, MINUTES, STOP_AT, TASKS};

use crate::a11y::A11y as _;
use crate::dialogs::ModalFocus;
use crate::page::labeled;
use crate::settings::screen::{
    button, dialog_body, dialog_foot, dialog_head, err_line, fa, fill, hair, mu, provider_logo, z,
    Btn,
};

const GOAL_MAX: usize = 8_000;

/// An agent of the run and the account it uses.
pub(super) struct RunRow {
    pub role: String,
    pub lead: bool,
    pub cli: String,
    pub account: String,
    /// Signed in, with a chat; else it sits this run out.
    pub usable: bool,
    /// How full the account is now, in percent.
    pub peak: Option<i64>,
}

pub(super) enum RunAnswer {
    Start { goal: String, limits: Limits },
    Cancel,
}

pub(super) struct RunDialog {
    goal: Entity<TextareaState>,
    rows: Vec<RunRow>,
    spare: Vec<String>,
    limits: Limits,
    /// Agents that can work: the most at once.
    workers: u32,
    /// Why it can't start.
    problem: Option<String>,
    /// The folder's repo was looked at: each agent needs a worktree.
    checked: bool,
    open: Option<&'static str>,
    focus: ModalFocus,
    _read: Task<()>,
    _typed: Subscription,
}

impl EventEmitter<RunAnswer> for RunDialog {}

impl RunDialog {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        rows: Vec<RunRow>,
        spare: Vec<String>,
        limits: Limits,
        workers: u32,
        folder: String,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let goal = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!(
                    "Add a dark mode toggle to the settings page, with tests"
                ))
                .auto_grow(3, 8)
        });
        window.focus(&goal.focus_handle(cx), cx);
        let typed = cx.observe(&goal, |_, _, cx| cx.notify());
        let dir = resolve_user_path(&folder, &home_dir());
        let read = cx.spawn(async move |this, cx| {
            let head = cx.background_spawn(async move { head_commit(&GitCli::default(), &dir) });
            let head = head.await;
            let _ = this.update(cx, |this, cx| {
                this.checked = true;
                if let Err(e) = head {
                    let why = t!("Each agent works on a git worktree of its own. {e}", e = e);
                    this.problem.get_or_insert(why);
                }
                cx.notify();
            });
        });
        RunDialog {
            goal,
            rows,
            spare,
            limits: Limits {
                workers: limits.workers.clamp(1, workers.max(1)),
                ..limits
            },
            workers,
            problem,
            checked: false,
            open: None,
            focus: ModalFocus::child_first(),
            _read: read,
            _typed: typed,
        }
    }

    fn ready(&self, cx: &App) -> bool {
        self.checked && self.problem.is_none() && !self.goal.read(cx).value().trim().is_empty()
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.ready(cx) {
            let goal = self.goal.read(cx).value().trim().to_string();
            cx.emit(RunAnswer::Start {
                goal: goal.chars().take(GOAL_MAX).collect(),
                limits: self.limits,
            });
        }
    }

    /// One limit: its name over a select of `choices` (the value now is added when it is not
    /// one of them).
    #[allow(clippy::too_many_arguments)]
    fn limit(
        &self,
        id: &'static str,
        name: &'static str,
        mut choices: Vec<i64>,
        now: i64,
        say: impl Fn(i64) -> String,
        set: impl Fn(&mut Limits, i64) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !choices.contains(&now) {
            choices.push(now);
            choices.sort_unstable();
        }
        let select = crate::select::select(
            id,
            name,
            choices.iter().map(|n| say(*n)).collect(),
            choices.iter().position(|n| *n == now),
            self.open == Some(id),
            move |this: &mut Self, on, _| this.open = on.then_some(id),
            move |this, i, _| {
                if let Some(n) = choices.get(i) {
                    set(&mut this.limits, *n);
                }
            },
            window,
            cx,
        );
        labeled(name, None, select, cx).flex_1()
    }

    fn row(&self, i: usize, r: &RunRow, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let small = |t: String| {
            div()
                .flex_none()
                .text_size(z(12.))
                .text_color(fa(cx))
                .child(t)
        };
        div()
            .id(SharedString::from(format!("team-run-{i}")))
            .role(Role::ListItem)
            .h(z(36.))
            .flex()
            .items_center()
            .gap(z(8.))
            .border_b_1()
            .border_color(hair(cx))
            .text_size(z(13.))
            .child(
                div()
                    .w(z(130.))
                    .flex_none()
                    .truncate()
                    .child(r.role.clone()),
            )
            .when(!r.cli.is_empty(), |d| {
                d.child(provider_logo(&r.cli, &r.account, 13., cx))
            })
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(mu(cx))
                    .child(r.account.clone()),
            )
            .when_some(r.peak, |d, n| {
                let full = n >= self.limits.stop_at;
                d.child(small(format!("{n}%")).when(full, |d| d.text_color(theme.warning)))
            })
            .child(div().flex_1())
            .child(match (r.lead, r.usable) {
                (true, true) => small("coordinates".into()),
                (_, false) => small(t!("left out").into()).text_color(theme.warning),
                (false, true) => small("works".into()),
            })
            .into_any_element()
    }
}

/// `.dlg`: radius 12 on the panel's colour, as `team_dialog.rs`.
fn sheet(id: &'static str, title: &'static str, width: f32, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .a11y_dialog(title)
        .w(z(width))
        .flex()
        .flex_col()
        .rounded(crate::tokens::r3())
        .bg(theme.popover)
        .shadow(crate::page::pop_shadow(cx))
        .text_size(z(14.))
        .text_color(theme.foreground)
}

fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(z(13.))
        .line_height(relative(1.5))
        .text_color(mu(cx))
        .child(text.into())
}

impl Render for RunDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let ready = self.ready(cx);
        let l = self.limits;
        let ints = |all: &[u32]| all.iter().map(|n| i64::from(*n)).collect::<Vec<_>>();
        let limits = div()
            .flex()
            .gap(z(10.))
            .child(self.limit(
                "team-run-workers",
                t!("At work at once"),
                (1..=i64::from(self.workers.max(1))).collect(),
                l.workers.into(),
                |n| n.to_string(),
                |l, n| l.workers = n as u32,
                window,
                cx,
            ))
            .child(self.limit(
                "team-run-tasks",
                t!("Tasks at most"),
                ints(&TASKS),
                l.tasks.into(),
                |n| n.to_string(),
                |l, n| l.tasks = n as u32,
                window,
                cx,
            ))
            .child(self.limit(
                "team-run-minutes",
                t!("One answer takes"),
                ints(&MINUTES),
                l.minutes.into(),
                |n| t!("{n} min at most", n = n),
                |l, n| l.minutes = n as u32,
                window,
                cx,
            ))
            .child(self.limit(
                "team-run-stop",
                t!("Stop an account at"),
                STOP_AT.to_vec(),
                l.stop_at,
                |n| t!("{n}% of its limit", n = n),
                |l, n| l.stop_at = n,
                window,
                cx,
            ));
        let rows: Vec<AnyElement> = (self.rows.iter().enumerate())
            .map(|(i, r)| self.row(i, r, cx))
            .collect();
        let accounts = div()
            .id("team-run-accounts")
            .role(Role::List)
            .max_h(z(220.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(hair(cx))
            .children(rows);
        let body = dialog_body()
            .gap(z(16.))
            .child(labeled(
                t!("Goal"),
                None,
                div()
                    .px(z(10.))
                    .py(z(8.))
                    .rounded(crate::tokens::r2())
                    .bg(fill(cx))
                    .text_size(z(13.))
                    .child(Textarea::new(&self.goal).appearance(false)),
                cx,
            ))
            .child(labeled(t!("Accounts it will use"), None, accounts, cx))
            .when(!self.spare.is_empty(), |d| {
                d.child(quiet(
                    t!("At a limit, automatic account switching may also use {spare}.", spare = self.spare.join(", ")),
                    cx,
                ))
            })
            .child(limits)
            .child(quiet(
                t!("Each agent asks before it uses a tool as set for it; the coordinator may ask to \
                 run the wraithgrid command. Nothing is merged until you say so."),
                cx,
            ))
            .when_some(self.problem.clone(), |d, e| {
                d.child(err_line("team-run-problem", e, cx))
            });
        let foot = dialog_foot()
            .child(
                button(
                    "team-run-cancel",
                    t!("Cancel"),
                    None,
                    Btn::Ghost,
                    false,
                    true,
                    cx,
                )
                .tab_ring(theme.link)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(RunAnswer::Cancel))),
            )
            .child(
                button(
                    "team-run-go",
                    t!("Start team"),
                    None,
                    Btn::Solid,
                    false,
                    ready,
                    cx,
                )
                .tab_ring(theme.link)
                .when(ready, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.start(cx)))
                }),
            );
        sheet("team-run", t!("Start the team?"), 600., cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    // An open list closes first.
                    match this.open.take() {
                        Some(_) => cx.notify(),
                        None => cx.emit(RunAnswer::Cancel),
                    }
                }
            }))
            .child(dialog_head(None, t!("Start the team?")))
            .child(body)
            .child(foot)
    }
}

/// Emits what the merge did, or None when it was left.
pub(super) struct MergeDialog {
    branch: String,
    dir: PathBuf,
    /// None while git looks.
    work: Option<Result<TeamWork, String>>,
    error: Option<String>,
    busy: bool,
    focus: ModalFocus,
    task: Option<Task<()>>,
}

impl EventEmitter<Option<String>> for MergeDialog {}

impl MergeDialog {
    pub(super) fn new(branch: String, dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut this = MergeDialog {
            branch,
            dir,
            work: None,
            error: None,
            busy: false,
            focus: ModalFocus::new(),
            task: None,
        };
        this.look(cx);
        this
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let (branch, dir) = (self.branch.clone(), self.dir.clone());
        self.task = Some(cx.spawn(async move |this, cx| {
            let work =
                cx.background_spawn(async move { team_work(&GitCli::default(), &dir, &branch) });
            let work = work.await;
            let _ = this.update(cx, |this, cx| {
                this.work = Some(work);
                cx.notify();
            });
        }));
    }

    fn ready(&self) -> bool {
        let some = |w: &TeamWork| w.commits + w.changed > 0;
        !self.busy && matches!(&self.work, Some(Ok(w)) if some(w))
    }

    fn merge(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(work)) = self.work.as_ref().filter(|_| self.ready()) else {
            return;
        };
        let (branch, dir, into) = (self.branch.clone(), self.dir.clone(), work.into.clone());
        self.busy = true;
        self.error = None;
        self.task = Some(cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move {
                merge_team_branch(&GitCli::default(), &dir, &branch, &into)
            });
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Ok(line) => cx.emit(Some(line)),
                    Err(e) => {
                        this.error = Some(e);
                        this.look(cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// What the merge would do, in a sentence.
fn merge_line(branch: &str, w: &TeamWork) -> String {
    let left = match w.changed {
        0 => String::new(),
        n => format!(
            " {}",
            t!(
                "{n} its agent left uncommitted will be committed on {branch} first.",
                n = tn!(n, "{n} file", "{n} files"),
                branch = branch
            )
        ),
    };
    match (w.commits, w.changed) {
        (0, 0) => t!(
            "{branch} has nothing that {w} doesn't.",
            branch = branch,
            w = w.into
        ),
        (0, _) => t!(
            "Merges {branch} into {w}.{left}",
            branch = branch,
            w = w.into,
            left = left
        ),
        (n, _) => t!(
            "Merges {n} of {branch} into {w}.{left}",
            n = tn!(n, "{n} commit", "{n} commits"),
            branch = branch,
            w = w.into,
            left = left
        ),
    }
}

impl Render for MergeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let (ready, busy) = (self.ready(), self.busy);
        let body = match &self.work {
            None => dialog_body().child(quiet(
                t!("Reading {branch}\u{2026}", branch = self.branch),
                cx,
            )),
            Some(Ok(w)) => dialog_body().child(quiet(merge_line(&self.branch, w), cx)),
            Some(Err(e)) => dialog_body().child(err_line("team-merge-look", e.clone(), cx)),
        };
        let body = body.gap(z(12.)).when_some(self.error.clone(), |d, e| {
            d.child(err_line("team-merge-error", e, cx))
        });
        let foot = dialog_foot()
            .child(
                button(
                    "team-merge-no",
                    t!("Cancel"),
                    None,
                    Btn::Ghost,
                    false,
                    !busy,
                    cx,
                )
                .tab_ring(theme.link)
                .when(!busy, |d| {
                    d.on_click(cx.listener(|_, _, _, cx| cx.emit(None)))
                }),
            )
            .child(
                button(
                    "team-merge-go",
                    if busy {
                        t!("Merging\u{2026}")
                    } else {
                        t!("Merge")
                    },
                    None,
                    Btn::Solid,
                    false,
                    ready,
                    cx,
                )
                .tab_ring(theme.link)
                .when(ready, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.merge(cx)))
                }),
            );
        sheet("team-merge", t!("Merge this work?"), 440., cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    if !this.busy {
                        cx.emit(None);
                    }
                }
            }))
            .child(dialog_head(None, t!("Merge this work?")))
            .child(body)
            .child(foot)
    }
}

#[cfg(test)]
mod tests {
    use super::{merge_line, TeamWork};

    #[test]
    fn says_what_a_merge_brings() {
        let work = |commits, changed| TeamWork {
            into: "main".into(),
            commits,
            changed,
        };
        assert_eq!(
            merge_line("team/a", &work(2, 1)),
            "Merges 2 commits of team/a into main. 1 file its agent left uncommitted will be \
             committed on team/a first."
        );
        assert_eq!(
            merge_line("team/a", &work(0, 0)),
            "team/a has nothing that main doesn't."
        );
    }
}
