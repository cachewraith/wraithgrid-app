//! The Race page (`RaceView.tsx`, `RaceKeepDialog.tsx`): one column per runner (its account,
//! status, branch and PORT, time, cost and files changed, read every few seconds), a diff of one
//! runner against the base or another, and keeping one: merge, cherry-pick or keep as a pane,
//! then cleaning up the others' worktrees and branches.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_git::{check_worktree, compare_trees, GitCli, RaceDiff};

use crate::a11y::A11y as _;
use crate::race::{cost_line, diff_totals, snapshot, time_line, Race, RunnerStats, STATS_POLL};

/// A runner as the page shows it.
#[derive(Clone)]
pub struct RunnerRow {
    pub id: String,
    pub n: usize,
    pub pane: String,
    pub account: String,
    pub cli: String,
    pub model: Option<String>,
    pub branch: String,
    pub dir: String,
    pub port: Option<u16>,
    /// `stateOf`: starting, working, needs approval, sign in, exited, closed, done, kept.
    pub status: &'static str,
    pub stats: RunnerStats,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeepPick {
    Merge,
    CherryPick,
    Pane,
}

pub enum RaceViewEvent {
    Close,
    OpenChat(String),
    Preview(String),
    Keep { runner: String, how: KeepPick },
    Discard { runners: Vec<String> },
    Finish,
}

enum Step {
    Keep {
        runner: String,
        how: KeepPick,
        uncommitted: Option<usize>,
        busy: bool,
        error: Option<String>,
    },
    Clean {
        ticked: HashSet<String>,
        changed: HashMap<String, Option<usize>>,
        busy: bool,
        error: Option<String>,
    },
}

/// A runner, what it is compared against (None: the base), and the diff once read.
type Compare = (String, Option<String>, Option<Result<RaceDiff, String>>);

pub struct RaceView {
    race: Race,
    rows: Vec<RunnerRow>,
    /// Each runner's files against the base, as last read.
    diffs: HashMap<String, Result<RaceDiff, String>>,
    /// The compare panel: which runner, against which (None: the base), and its patch.
    compare: Option<Compare>,
    step: Option<Step>,
    focus: FocusHandle,
    _poll: Task<()>,
}

impl EventEmitter<RaceViewEvent> for RaceView {}

impl Focusable for RaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn dir_of(d: &str) -> PathBuf {
    resolve_user_path(d, &home_dir())
}

/// One runner's tree against `from` (None: the race's base commit).
fn compare(dir: &str, base: &str, against: Option<&str>, patch: bool) -> Result<RaceDiff, String> {
    let dir = dir_of(dir);
    let to = snapshot(&dir)?;
    let from = match against {
        None => base.to_string(),
        Some(other) => snapshot(&dir_of(other))?,
    };
    compare_trees(&GitCli::default(), &dir, &from, &to, patch)
}

impl RaceView {
    pub fn new(race: Race, rows: Vec<RunnerRow>, cx: &mut Context<Self>) -> Self {
        // The runners' files, read every few seconds off the UI thread (`STATS_POLL_MS`).
        let poll = cx.spawn(async move |this, cx| loop {
            let Ok(list) = this.update(cx, |this, _| {
                (
                    this.race.base.sha.clone(),
                    this.rows
                        .iter()
                        .map(|r| (r.id.clone(), r.dir.clone()))
                        .collect::<Vec<_>>(),
                )
            }) else {
                break;
            };
            let (base, dirs) = list;
            let read = cx
                .background_spawn(async move {
                    dirs.into_iter()
                        .map(|(id, dir)| (id, compare(&dir, &base, None, false)))
                        .collect::<Vec<_>>()
                })
                .await;
            if this
                .update(cx, |this, cx| {
                    this.diffs = read.into_iter().collect();
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
            cx.background_executor().timer(STATS_POLL).await;
        });
        RaceView {
            race,
            rows,
            diffs: HashMap::new(),
            compare: None,
            step: None,
            focus: cx.focus_handle(),
            _poll: poll,
        }
    }

    pub fn set_data(&mut self, race: Race, rows: Vec<RunnerRow>, cx: &mut Context<Self>) {
        self.race = race;
        self.rows = rows;
        cx.notify();
    }

    pub fn race_id(&self) -> &str {
        &self.race.id
    }

    /// The shell kept a runner (or couldn't): on to cleaning up, or the error.
    pub fn kept(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Err(e) => {
                if let Some(Step::Keep { busy, error, .. }) = self.step.as_mut() {
                    *busy = false;
                    *error = Some(e);
                }
            }
            Ok(_) => self.open_clean(cx),
        }
        cx.notify();
    }

    pub fn cleaned(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.step = None,
            Err(e) => {
                if let Some(Step::Clean { busy, error, .. }) = self.step.as_mut() {
                    *busy = false;
                    *error = Some(e);
                }
            }
        }
        cx.notify();
    }

    fn open_keep(&mut self, runner: String, cx: &mut Context<Self>) {
        let detached = self.race.base.branch.is_none();
        self.step = Some(Step::Keep {
            runner: runner.clone(),
            how: if detached {
                KeepPick::Pane
            } else {
                KeepPick::Merge
            },
            uncommitted: None,
            busy: false,
            error: None,
        });
        let dir = self
            .rows
            .iter()
            .find(|r| r.id == runner)
            .map(|r| dir_of(&r.dir));
        cx.spawn(async move |this, cx| {
            let Some(dir) = dir else { return };
            let n = cx
                .background_spawn(async move {
                    check_worktree(&GitCli::default(), &dir)
                        .map(|c| c.changed)
                        .ok()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Step::Keep { uncommitted, .. }) = this.step.as_mut() {
                    *uncommitted = n;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// "Clean up the race": every runner but the kept one (when kept as a pane) ticked when it
    /// has nothing uncommitted (`cleanupRows`).
    fn open_clean(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<RunnerRow> = self.rows.clone();
        self.step = Some(Step::Clean {
            ticked: HashSet::new(),
            changed: rows.iter().map(|r| (r.id.clone(), None)).collect(),
            busy: false,
            error: None,
        });
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    rows.into_iter()
                        .map(|r| {
                            let n = check_worktree(&GitCli::default(), &dir_of(&r.dir))
                                .map(|c| c.changed)
                                .ok();
                            (r.id, n)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let kept = this.race.kept_id.clone();
                if let Some(Step::Clean {
                    ticked, changed, ..
                }) = this.step.as_mut()
                {
                    for (id, n) in read {
                        if n == Some(0) && Some(&id) != kept.as_ref() {
                            ticked.insert(id.clone());
                        }
                        changed.insert(id, n);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_compare(&mut self, runner: String, against: Option<String>, cx: &mut Context<Self>) {
        self.compare = Some((runner.clone(), against.clone(), None));
        let dir = self
            .rows
            .iter()
            .find(|r| r.id == runner)
            .map(|r| r.dir.clone());
        let other = against
            .as_ref()
            .and_then(|a| self.rows.iter().find(|r| &r.id == a))
            .map(|r| r.dir.clone());
        let base = self.race.base.sha.clone();
        cx.spawn(async move |this, cx| {
            let Some(dir) = dir else { return };
            let d = cx
                .background_spawn(async move { compare(&dir, &base, other.as_deref(), true) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some((r, a, slot)) = this.compare.as_mut() {
                    if *r == runner && *a == against {
                        *slot = Some(d);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn small_button(id: SharedString, label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (fill, fg) = (theme.secondary, theme.foreground);
    let label = label.into();
    div()
        .id(id)
        .a11y_button(label.clone())
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(move |d| d.bg(fill).text_color(fg))
        .child(label)
}

/// The step's main button (`btn pri`, `dng` when files would be lost): solid, its own hover.
fn solid_button(
    id: SharedString,
    label: impl Into<SharedString>,
    danger: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (bg, fg) = if danger {
        (theme.danger, white())
    } else {
        (theme.primary, theme.primary_foreground)
    };
    let hover = if danger {
        theme.danger.opacity(0.85)
    } else {
        theme.primary_hover
    };
    let label = label.into();
    div()
        .id(id)
        .a11y_button(label.clone())
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(label)
}

impl RaceView {
    fn card(&self, r: &RunnerRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let ink = crate::theme::diff_ink(cx);
        let mu = theme.muted_foreground;
        let diff = self.diffs.get(&r.id);
        let changes = match diff {
            None => "…".to_string(),
            Some(Err(_)) => "can\u{2019}t read".to_string(),
            Some(Ok(d)) => {
                let (n, add, del) = diff_totals(&d.files);
                if n == 0 {
                    "–".into()
                } else {
                    format!(
                        "{n} {} +{add} −{del}",
                        if n == 1 { "file" } else { "files" }
                    )
                }
            }
        };
        let files: Vec<AnyElement> = match diff {
            Some(Ok(d)) if !d.files.is_empty() => {
                let mut v: Vec<AnyElement> = d
                    .files
                    .iter()
                    .take(6)
                    .map(|f| {
                        div()
                            .flex()
                            .gap_2()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(crate::terminal::mono(cx))
                                    .child(f.path.clone()),
                            )
                            .child(
                                div()
                                    .text_color(ink.add)
                                    .child(format!("+{}", f.added.max(0))),
                            )
                            .child(
                                div()
                                    .text_color(ink.del)
                                    .child(format!("−{}", f.removed.max(0))),
                            )
                            .into_any_element()
                    })
                    .collect();
                if d.files.len() > 6 {
                    v.push(
                        div()
                            .text_size(px(12.))
                            .text_color(mu)
                            .child(format!("and {} more", d.files.len() - 6))
                            .into_any_element(),
                    );
                }
                v
            }
            _ => vec![div()
                .text_size(px(12.))
                .text_color(mu)
                .child("No changes yet")
                .into_any_element()],
        };
        let kept = self.race.kept_id.as_deref() == Some(r.id.as_str());
        let stat = |k: &'static str, v: String| {
            div()
                .flex()
                .flex_col()
                .child(div().text_size(px(11.5)).text_color(mu).child(k))
                .child(div().text_size(px(13.)).child(v))
        };
        let (id1, id2, id3, id4) = (r.id.clone(), r.pane.clone(), r.id.clone(), r.id.clone());
        div()
            .id(SharedString::from(format!("runner-{}", r.id)))
            .flex_1()
            .min_w(px(220.))
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(if kept { theme.success } else { theme.border })
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("#{}", r.n)),
                    )
                    .child(crate::shell::provider_mark(&r.cli, &r.account, 15., cx))
                    .child(div().flex_1().min_w_0().truncate().child(r.account.clone()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(match r.status {
                                "working" => theme.success,
                                "needs approval" | "sign in" => theme.warning,
                                "exited" | "closed" => theme.danger,
                                _ => mu,
                            })
                            .child(r.status),
                    ),
            )
            .child(div().text_size(px(12.)).text_color(mu).child(format!(
                "{} · {}",
                r.cli,
                r.model.clone().unwrap_or_else(|| "default model".into())
            )))
            .child(
                div()
                    .text_size(px(12.))
                    .font_family(crate::terminal::mono(cx))
                    .truncate()
                    .child(match r.port {
                        Some(p) => format!("{} :{p}", r.branch),
                        None => r.branch.clone(),
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .child(stat("Time", time_line(r.stats.ms)))
                    .child(stat("Cost", cost_line(r.stats.cost)))
                    .child(stat("Changes", changes)),
            )
            .child(div().flex().flex_col().gap(px(2.)).children(files))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        small_button(format!("diff-{}", r.id).into(), "Diff", cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.open_compare(id1.clone(), None, cx)
                            }),
                        ),
                    )
                    .child(
                        small_button(format!("prev-{}", r.id).into(), "Preview", cx).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.emit(RaceViewEvent::Preview(id3.clone()))
                            }),
                        ),
                    )
                    .child(
                        small_button(format!("chat-{}", r.id).into(), "Chat", cx).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.emit(RaceViewEvent::OpenChat(id2.clone()))
                            }),
                        ),
                    )
                    .when(self.race.kept_id.is_none(), |d| {
                        d.child(
                            small_button(format!("keep-{}", r.id).into(), "Keep this one", cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_keep(id4.clone(), cx)
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn compare_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (runner, against, diff) = self.compare.as_ref()?;
        let theme = cx.theme().clone();
        let mu = theme.muted_foreground;
        let name = |id: &str| {
            self.rows
                .iter()
                .find(|r| r.id == id)
                .map_or(id.to_string(), |r| format!("#{} {}", r.n, r.account))
        };
        let sha7: String = self.race.base.sha.chars().take(7).collect();
        let choices: Vec<AnyElement> = std::iter::once(None)
            .chain(
                self.rows
                    .iter()
                    .filter(|r| &r.id != runner)
                    .map(|r| Some(r.id.clone())),
            )
            .map(|a| {
                let on = &a == against;
                let label = match &a {
                    None => format!("the base ({sha7})"),
                    Some(id) => name(id),
                };
                let (r, a2) = (runner.clone(), a.clone());
                small_button(
                    format!("cmp-{}", a.clone().unwrap_or_else(|| "base".into())).into(),
                    label,
                    cx,
                )
                .when(on, |d| d.bg(theme.secondary).text_color(theme.foreground))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.open_compare(r.clone(), a2.clone(), cx)),
                )
                .into_any_element()
            })
            .collect();
        let body: AnyElement = match diff {
            None => div()
                .text_color(mu)
                .child("Reading the diff…")
                .into_any_element(),
            Some(Err(e)) => div()
                .text_color(theme.danger)
                .child(e.clone())
                .into_any_element(),
            Some(Ok(d)) if d.files.is_empty() => div()
                .text_color(mu)
                .child(if against.is_some() {
                    "These two runners have the same files."
                } else {
                    "No changes against the base yet."
                })
                .into_any_element(),
            Some(Ok(d)) => {
                let patch = d.patch.clone().unwrap_or_default();
                let lines: Vec<AnyElement> = patch
                    .lines()
                    .take(4000)
                    .map(|l| {
                        let color = if l.starts_with('+') && !l.starts_with("+++") {
                            theme.success
                        } else if l.starts_with('-') && !l.starts_with("---") {
                            theme.danger
                        } else if l.starts_with("@@") || l.starts_with("diff ") {
                            mu
                        } else {
                            theme.foreground
                        };
                        div()
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(l.to_string())
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .font_family(crate::terminal::mono(cx))
                    .text_size(px(12.))
                    .children(lines)
                    .when(d.truncated, |d| {
                        d.child(
                            div()
                                .text_color(mu)
                                .child("The diff was cut: it is very big."),
                        )
                    })
                    .into_any_element()
            }
        };
        Some(
            div()
                .p(px(14.))
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("Diff {}", name(runner))),
                        )
                        .child(div().text_color(mu).child("against"))
                        .children(choices)
                        .child(div().flex_1())
                        .child(small_button("cmp-close".into(), "Close", cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.compare = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .id("race-diff")
                        .max_h(px(420.))
                        .overflow_scroll()
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn keep_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = self.step.as_ref()?;
        let theme = cx.theme().clone();
        let mu = theme.muted_foreground;
        let card = match step {
            Step::Keep {
                runner,
                how,
                uncommitted,
                busy,
                error,
            } => {
                let r = self.rows.iter().find(|r| &r.id == runner)?.clone();
                let target = self.race.base.branch.clone();
                let detached = target.is_none();
                let t = target.clone().unwrap_or_default();
                let opts = [
                    (
                        KeepPick::Merge,
                        format!("Merge into {t}"),
                        format!("One merge commit on {t}, its history kept."),
                    ),
                    (
                        KeepPick::CherryPick,
                        format!("Cherry-pick its commits onto {t}"),
                        "Its commits copied on top, no merge commit.".to_string(),
                    ),
                    (
                        KeepPick::Pane,
                        "Keep working in it".to_string(),
                        format!(
                            "A normal worktree pane on {}; merge it later yourself.",
                            r.branch
                        ),
                    ),
                ];
                let radios: Vec<AnyElement> = opts
                    .into_iter()
                    .map(|(pick, title, sub)| {
                        let off = detached && pick != KeepPick::Pane;
                        let on = *how == pick;
                        div()
                            .id(SharedString::from(format!("keep-{pick:?}")))
                            .role(Role::RadioButton)
                            .aria_label(title.clone())
                            .aria_toggled(if on { Toggled::True } else { Toggled::False })
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if on { theme.ring } else { theme.border })
                            .when(on, |d| d.bg(theme.secondary))
                            .when(off, |d| d.opacity(0.45))
                            .when(!off, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(Step::Keep { how, .. }) = this.step.as_mut() {
                                            *how = pick;
                                        }
                                        cx.notify();
                                    }))
                            })
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(div().text_size(px(12.5)).text_color(mu).child(sub))
                            .into_any_element()
                    })
                    .collect();
                let note = if *how == KeepPick::Pane {
                    "Nothing is merged.".to_string()
                } else {
                    match uncommitted {
                        None => "Checking it for uncommitted work…".into(),
                        Some(0) => "Everything in it is committed.".into(),
                        Some(n) => format!(
                            "Its {n} uncommitted files are committed on {} first, as “{}”.",
                            r.branch,
                            crate::race::keep_message(&self.race.prompt)
                        ),
                    }
                };
                let (rid, h, b) = (r.id.clone(), *how, *busy);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(format!("Keep #{}, {}?", r.n, r.branch)))
                    .children(radios)
                    .child(div().text_size(px(12.5)).text_color(mu).child(note))
                    .when(detached, |d| {
                        d.child(div().text_size(px(12.5)).text_color(theme.warning).child(
                            "The race began on a detached HEAD: keep it as a pane and merge by hand.",
                        ))
                    })
                    .children(error.clone().map(|e| div().text_size(px(12.5)).text_color(theme.danger).child(e)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(small_button("keep-cancel".into(), "Cancel", cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                solid_button(
                                    "keep-go".into(),
                                    if b { "Keeping…".to_string() } else { format!("Keep #{}", r.n) },
                                    false,
                                    cx,
                                )
                                .when(!b, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(Step::Keep { busy, error, .. }) = this.step.as_mut() {
                                            *busy = true;
                                            *error = None;
                                        }
                                        cx.emit(RaceViewEvent::Keep { runner: rid.clone(), how: h });
                                        cx.notify();
                                    }))
                                }),
                            ),
                    )
                    .into_any_element()
            }
            Step::Clean {
                ticked,
                changed,
                busy,
                error,
            } => {
                let kept = self.race.kept_id.clone();
                let rows: Vec<AnyElement> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let on = ticked.contains(&r.id);
                        let n = changed.get(&r.id).copied().flatten();
                        let what = match changed.get(&r.id) {
                            None | Some(None) => "checking…".to_string(),
                            Some(Some(0)) => "nothing uncommitted".into(),
                            Some(Some(n)) => format!("{n} uncommitted files: lost if deleted"),
                        };
                        let id = r.id.clone();
                        div()
                            .id(SharedString::from(format!("clean-{}", r.id)))
                            .role(Role::CheckBox)
                            .aria_label(format!("#{} {}", r.n, r.branch))
                            .aria_toggled(if on { Toggled::True } else { Toggled::False })
                            .flex()
                            .items_center()
                            .gap_2()
                            .p(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.secondary))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(theme.input)
                                    .when(on, |d| d.bg(theme.primary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(px(12.5))
                                    .child(format!(
                                        "#{} {}{}",
                                        r.n,
                                        r.branch,
                                        if kept.as_deref() == Some(r.id.as_str()) {
                                            " (kept, merged)"
                                        } else {
                                            ""
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(if n.unwrap_or(0) > 0 {
                                        theme.warning
                                    } else {
                                        mu
                                    })
                                    .child(what),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Step::Clean { ticked, .. }) = this.step.as_mut() {
                                    if !ticked.remove(&id) {
                                        ticked.insert(id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect();
                let lose: usize = ticked
                    .iter()
                    .filter_map(|id| changed.get(id).copied().flatten())
                    .sum();
                let k = ticked.len();
                let label = if *busy {
                    "Deleting…".to_string()
                } else if lose > 0 {
                    format!("Delete {k} and lose {lose} files")
                } else {
                    format!("Delete {k}")
                };
                let ids: Vec<String> = ticked.iter().cloned().collect();
                let b = *busy;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Clean up the race"))
                    .child(div().text_size(px(12.5)).text_color(mu).child(
                        "Delete these worktrees and their race/… branches? Unticked ones stay as normal worktree panes.",
                    ))
                    .children(rows)
                    .children(error.clone().map(|e| div().text_size(px(12.5)).text_color(theme.danger).child(e)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(small_button("clean-keep".into(), "Keep them all", cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step = None;
                                    cx.emit(RaceViewEvent::Finish);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                solid_button("clean-go".into(), label, lose > 0, cx)
                                    .when(!b && k > 0, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(Step::Clean { busy, error, .. }) = this.step.as_mut() {
                                                *busy = true;
                                                *error = None;
                                            }
                                            cx.emit(RaceViewEvent::Discard { runners: ids.clone() });
                                            cx.notify();
                                        }))
                                    }),
                            ),
                    )
                    .into_any_element()
            }
        };
        Some(crate::motion::animate(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .pt(px(64.))
                .child(
                    div()
                        .id("race-keep")
                        .occlude()
                        // `.dlg.w6.race-dlg`: 680px, the edge shadow, no border.
                        .w(px(680.))
                        .p(px(20.))
                        .rounded(px(12.))
                        .bg(theme.popover)
                        .shadow(crate::page::pop_shadow(cx))
                        .child(card),
                ),
            "race-keep-in",
            180,
            crate::motion::ui_ease(),
            |d, t| d.bg(hsla(0., 0., 0., 0.35 * t)),
        ))
    }
}

impl Render for RaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mu = theme.muted_foreground;
        let sha7: String = self.race.base.sha.chars().take(7).collect();
        let ago = {
            let s = ((wraithgrid_usage::now_ms() - self.race.created_at) / 1000).max(0);
            match s {
                0..=59 => "just now".to_string(),
                60..=3599 => format!("{}m ago", s / 60),
                _ => format!("{}h ago", s / 3600),
            }
        };
        let cards: Vec<AnyElement> = self.rows.clone().iter().map(|r| self.card(r, cx)).collect();
        let kept = self
            .race
            .kept_id
            .as_ref()
            .and_then(|k| self.rows.iter().find(|r| &r.id == k))
            .cloned();
        div()
            .id("race-view")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .id("race-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(20.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Race"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .line_clamp(3)
                                            .child(self.race.prompt.clone()),
                                    )
                                    .child(div().text_size(px(12.5)).text_color(mu).child(
                                        format!(
                                            "From {} at {sha7} · {} runners · started {ago}",
                                            self.race
                                                .base
                                                .branch
                                                .clone()
                                                .unwrap_or_else(|| "detached HEAD".into()),
                                            self.rows.len()
                                        ),
                                    )),
                            )
                            .child(
                                small_button("race-chats".into(), "Chats", cx).on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(RaceViewEvent::Close)),
                                ),
                            )
                            .when(self.race.kept_id.is_some(), |d| {
                                d.child(small_button("race-end".into(), "End race", cx).on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(RaceViewEvent::Finish)),
                                ))
                            }),
                    )
                    .when_some(kept, |d, k| {
                        d.child(
                            div()
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(theme.success.opacity(0.1))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().child(format!("Kept #{} {}", k.n, k.branch)))
                                .child(
                                    small_button("race-clean".into(), "Clean up the others…", cx)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_clean(cx)),
                                        ),
                                ),
                        )
                    })
                    .child(div().flex().flex_wrap().gap(px(12.)).children(cards))
                    .children(self.compare_panel(cx)),
            )
            .children(self.keep_dialog(cx))
    }
}
