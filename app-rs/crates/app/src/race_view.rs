//! The Race page (`RaceView.tsx`, `RaceKeepDialog.tsx`): one column per runner (its account,
//! status, branch and PORT, time, cost and files changed, read every few seconds), the compare
//! panel under them (one runner against the base or another, as collapsible file diffs), and
//! keeping one: merge, cherry-pick or keep as a pane, then cleaning up the others' worktrees
//! and branches.

use crate::tokens::cpx;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use wraithgrid_i18n::{t, tn};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_git::{check_worktree, compare_trees, parse_patch, GitCli, RaceDiff};

use crate::changes::diff::FileView;
use crate::page::{self, pal, z, Btn};
use crate::race::{
    cleanup_rows, cost_line, diff_totals, files_word, snapshot, time_line, Race, RunnerStats,
    STATS_POLL,
};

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
    /// Its finished turns; the one running now is added from `started` as the clock ticks.
    pub stats: RunnerStats,
    /// When its running turn began (ms), if one is running.
    pub started: Option<i64>,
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
        /// The runner kept, and how (opened again later: as a pane, as 2.16 doesn't save it).
        kept: String,
        as_pane: bool,
        /// What the keep did ("Merged race/x-1 into main"), when it was done just now.
        done: Option<String>,
        /// Ticks changed by hand; the rest follow `cleanupRows`.
        ticked: HashMap<String, bool>,
        changed: HashMap<String, Option<usize>>,
        busy: bool,
        error: Option<String>,
    },
}

/// The compare panel's diff once read: its files, ready to draw, and whether it was cut.
struct Shown {
    files: Vec<FileView>,
    truncated: bool,
}

/// Lines drawn per open file; a bigger one ends with a note.
const FILE_LINES_MAX: usize = 2000;

pub struct RaceView {
    race: Race,
    rows: Vec<RunnerRow>,
    /// Each runner's files against the base, as last read.
    diffs: HashMap<String, Result<RaceDiff, String>>,
    /// The compare panel: which runner (None: the first), against which (None: the base),
    /// and its diff once read.
    cmp_a: Option<String>,
    cmp_b: Option<String>,
    cmp: Option<Result<Shown, String>>,
    /// Bumped on every new read, so a late answer to an old one is dropped.
    cmp_gen: u64,
    /// The select whose list is open.
    open_pick: Option<SharedString>,
    step: Option<Step>,
    focus: FocusHandle,
    _poll: Task<()>,
    _tick: Task<()>,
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

/// `Its 2 uncommitted files are` / `Its 1 uncommitted file is`.
fn uncommitted_phrase(n: usize) -> String {
    if n == 1 {
        t!("1 uncommitted file is").into()
    } else {
        t!("{n} uncommitted files are", n = n)
    }
}

/// The 2.16 status words start with a capital (`.sch-st::first-letter`).
fn cap(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// A `select.inpt`: the choice on a soft fill with its chevron; the list under it once clicked
/// (the system's `<select>` popup in 2.16). `open`: its list shows; `toggle` opens or closes it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn select<V: 'static>(
    id: SharedString,
    aria: String,
    options: Vec<String>,
    current: Option<usize>,
    open: bool,
    toggle: impl Fn(&mut V, Option<SharedString>) + 'static,
    on_pick: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + 'static,
    window: &Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = pal(cx);
    let shown = current
        .and_then(|i| options.get(i).cloned())
        .unwrap_or_default();
    let toggle = std::rc::Rc::new(toggle);
    let (t1, t2, t3, id2) = (toggle.clone(), toggle.clone(), toggle, id.clone());
    let button = div()
        .id(id.clone())
        .role(Role::ComboBox)
        .aria_label(aria)
        .aria_expanded(open)
        .w_full()
        .h(z(34.))
        .px(z(10.))
        .flex()
        .items_center()
        .gap(z(8.))
        .rounded(crate::tokens::r2())
        .bg(if open { p.fill2 } else { p.fill })
        .text_size(z(13.))
        .cursor_pointer()
        .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
        .on_click(cx.listener(move |this, _, _, cx| {
            t1(this, (!open).then(|| id2.clone()));
            cx.notify();
        }))
        .child(div().flex_1().min_w(px(0.)).truncate().child(shown))
        .children(crate::icons::named("Chevron", z(12.), p.mu).map(|i| {
            // Pointing down, as `select.inpt`'s arrow.
            i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))
        }));
    let on_pick = std::rc::Rc::new(on_pick);
    let list = open.then(|| {
        let size = window.viewport_size();
        let items = options.into_iter().enumerate().map(|(i, label)| {
            let on = current == Some(i);
            let (on_pick, t) = (on_pick.clone(), t2.clone());
            div()
                .id(SharedString::from(format!("{id}-opt-{i}")))
                .role(Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_selected(on)
                .min_h(z(30.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(8.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .text_size(z(13.))
                .when(on, |d| d.bg(p.fill))
                .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(div().w(z(14.)).flex_none().when(on, |d| {
                    d.children(crate::icons::named("Check", z(13.), p.tx))
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    t(this, None);
                    on_pick(this, i, window, cx);
                    cx.notify();
                }))
        });
        let list = div()
            .id(SharedString::from(format!("{id}-list")))
            .role(Role::ListBox)
            .occlude()
            .min_w(z(200.))
            .max_h(z(280.))
            .overflow_y_scroll()
            .mt(z(4.))
            .p(z(4.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(p.panel)
            .shadow(page::pop_shadow(cx))
            .children(items);
        div()
            .absolute()
            .left_0()
            .bottom_0()
            .child(
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .id(SharedString::from(format!("{id}-scrim")))
                            .occlude()
                            .w(size.width)
                            .h(size.height)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    t3(this, None);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ),
                )
                .with_priority(3),
            )
            .child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(cpx(8.))
                        // `refresh-pop` 130ms.
                        .child(crate::motion::rise_in(list, "race-pick-in", 130, 4.)),
                )
                .with_priority(4),
            )
    });
    div()
        .relative()
        .w_full()
        .child(button)
        .children(list)
        .into_any_element()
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
        // `useNow`: the clocks of runners at work move every second.
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(()) = this.update(cx, |this, cx| {
                if this.rows.iter().any(|r| r.started.is_some()) {
                    cx.notify();
                }
            }) else {
                break;
            };
        });
        let mut view = RaceView {
            race,
            rows,
            diffs: HashMap::new(),
            cmp_a: None,
            cmp_b: None,
            cmp: None,
            cmp_gen: 0,
            open_pick: None,
            step: None,
            focus: cx.focus_handle(),
            _poll: poll,
            _tick: tick,
        };
        view.read_compare(cx);
        view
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
            Ok(done) => {
                let (runner, as_pane) = match &self.step {
                    Some(Step::Keep { runner, how, .. }) => {
                        (runner.clone(), *how == KeepPick::Pane)
                    }
                    _ => match self.race.kept_id.clone() {
                        Some(k) => (k, true),
                        None => return,
                    },
                };
                self.open_clean(runner, as_pane, Some(done), cx);
            }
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

    /// "Clean up the race" (`cleanupRows`): the others, and the kept one when it was merged;
    /// each checked again for uncommitted work (the winner's was committed by the keep).
    fn open_clean(
        &mut self,
        kept: String,
        as_pane: bool,
        done: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let rows: Vec<RunnerRow> = self.rows.clone();
        self.step = Some(Step::Clean {
            kept,
            as_pane,
            done,
            ticked: HashMap::new(),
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
                if let Some(Step::Clean { changed, .. }) = this.step.as_mut() {
                    changed.extend(read);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The runner the compare panel shows, and what it is against (None: the base): the first
    /// runner when none was picked or it is gone, the base when the other is the same or gone.
    fn compare_pair(&self) -> Option<(RunnerRow, Option<RunnerRow>)> {
        let a = self
            .cmp_a
            .as_ref()
            .and_then(|a| self.rows.iter().find(|r| &r.id == a))
            .or(self.rows.first())?
            .clone();
        let b = self
            .cmp_b
            .as_ref()
            .filter(|b| **b != a.id)
            .and_then(|b| self.rows.iter().find(|r| &r.id == b))
            .cloned();
        Some((a, b))
    }

    /// Reads the compare panel's diff again (`raceCompare` with the patch).
    fn read_compare(&mut self, cx: &mut Context<Self>) {
        self.cmp_gen += 1;
        self.cmp = None;
        let Some((a, b)) = self.compare_pair() else {
            return;
        };
        let (gen, base) = (self.cmp_gen, self.race.base.sha.clone());
        cx.spawn(async move |this, cx| {
            let d = cx
                .background_spawn(async move {
                    compare(&a.dir, &base, b.as_ref().map(|b| b.dir.as_str()), true).map(|d| {
                        let files = parse_patch(d.patch.as_deref().unwrap_or_default());
                        // Open when there are few (`initiallyOpen={files.length <= 8}`).
                        let open = files.len() <= 8;
                        Shown {
                            files: files.into_iter().map(|f| FileView::new(f, open)).collect(),
                            truncated: d.truncated,
                        }
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.cmp_gen == gen {
                    this.cmp = Some(d);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

/// `.race-stats dd`: 13px mono, tabular.
fn stat(name: &'static str, value: impl IntoElement, p: &page::Pal) -> Div {
    div()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(div().text_size(z(12.)).text_color(p.fa).child(name))
        .child(
            div()
                .mt(z(2.))
                .font_family(crate::fonts::mono())
                .text_size(z(13.))
                .text_color(p.tx)
                .child(value),
        )
}

/// `3 files +12 −4`, the counts in the diff's colours.
fn totals(files: usize, add: i64, del: i64, ink: &crate::theme::DiffInk) -> Div {
    div()
        .flex()
        .gap(z(6.))
        .whitespace_nowrap()
        .child(files_word(files))
        .child(div().text_color(ink.add).child(format!("+{add}")))
        .child(div().text_color(ink.del).child(format!("\u{2212}{del}")))
}

/// `RunnerRow::status` as the card shows it.
fn status_word(s: &'static str) -> &'static str {
    match s {
        "kept" => t!("kept"),
        "closed" => t!("closed"),
        "working" => t!("working"),
        "needs approval" => t!("needs approval"),
        "sign in" => t!("sign in"),
        "exited" => t!("exited"),
        "done" => t!("done"),
        "starting" => t!("starting"),
        s => s,
    }
}

impl RaceView {
    /// `.race-st.sch-st`: the status word, sweeping while the runner works.
    fn status(&self, r: &RunnerRow, kept: bool, cx: &App) -> AnyElement {
        let p = pal(cx);
        let word = if kept { "kept" } else { r.status };
        let el = div()
            .id(SharedString::from(format!("race-st-el-{}", r.id)))
            .flex_none()
            .text_size(z(12.))
            .aria_label(t!("Runner #{n} status", n = r.n));
        match word {
            "starting" | "working" => crate::motion::sweep(
                el,
                SharedString::from(format!("race-st-{}", r.id)),
                cap(status_word(word)),
                p.ok,
                p.fa,
                p.mu,
            ),
            "needs approval" | "sign in" | "exited" => el
                .text_color(p.warn)
                .child(cap(status_word(word)))
                .into_any_element(),
            "closed" => el
                .text_color(p.mu)
                .child(cap(status_word(word)))
                .into_any_element(),
            _ => el
                .text_color(crate::motion::mix(p.fa, p.ok, 0.7))
                .child(cap(status_word(word)))
                .into_any_element(),
        }
    }

    fn card(&self, r: &RunnerRow, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        // Settings → Diff colors (#233).
        let ink = crate::theme::diff_ink(cx);
        let theme = cx.theme().clone();
        let diff = self.diffs.get(&r.id);
        let kept = self.race.kept_id.as_deref() == Some(r.id.as_str());
        let gone = r.status == "closed";
        let live = r
            .started
            .map(|t| (wraithgrid_usage::now_ms() - t).max(0) as f64);
        let ms = match (r.stats.ms, live) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.) + b.unwrap_or(0.)),
        };
        let changes: AnyElement = match diff {
            None => div().child("…").into_any_element(),
            Some(Err(e)) => div()
                .id(SharedString::from(format!("race-cant-{}", r.id)))
                .text_color(p.warn)
                .child(t!("can\u{2019}t read"))
                .tooltip({
                    let e = e.clone();
                    move |window, cx| crate::tooltip::tip(e.clone()).build(window, cx)
                })
                .into_any_element(),
            Some(Ok(d)) => {
                let (n, add, del) = diff_totals(&d.files);
                totals(n, add, del, &ink).into_any_element()
            }
        };
        let files: AnyElement = match diff {
            Some(Ok(d)) if !d.files.is_empty() => div()
                .id(SharedString::from(format!("race-files-{}", r.id)))
                .min_h(z(40.))
                .flex()
                .flex_col()
                .gap(z(3.))
                .aria_label(t!("Runner #{n} files", n = r.n))
                .children(d.files.iter().take(6).map(|f| {
                    div()
                        .flex()
                        .gap(z(6.))
                        .font_family(crate::fonts::mono())
                        .text_size(z(12.))
                        .text_color(p.mu)
                        .child(
                            // `direction: rtl`: the file's name is what matters.
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_start()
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
                                .child(format!("\u{2212}{}", f.removed.max(0))),
                        )
                }))
                .when(d.files.len() > 6, |d2| {
                    d2.child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(t!("and {files} more", files = d.files.len() - 6)),
                    )
                })
                .into_any_element(),
            _ => div()
                .min_h(z(40.))
                .text_size(z(12.))
                .text_color(p.fa)
                .child(if matches!(diff, Some(Ok(_))) {
                    t!("No changes yet")
                } else {
                    "\u{a0}"
                })
                .into_any_element(),
        };
        let cli_label = wraithgrid_core::agent_cli::AgentCli::parse(&r.cli)
            .map_or_else(|| r.cli.clone(), |c| c.spec().label.to_string());
        let (id1, id2, id3, id4) = (r.id.clone(), r.pane.clone(), r.id.clone(), r.id.clone());
        let panel = theme.popover;
        let port_tip: SharedString = match r.port {
            Some(port) => t!("Its dev server on PORT {port}", port = port).into(),
            None => t!("Its dev server").into(),
        };
        div()
            .id(SharedString::from(format!("runner-{}", r.id)))
            .aria_label(t!("Runner #{n}", n = r.n))
            .flex_1()
            .min_w(px(0.))
            .pt(z(14.))
            .px(z(14.))
            .pb(z(12.))
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(if kept {
                crate::motion::mix(p.line, p.ok, 0.55)
            } else if selected {
                theme.foreground.opacity(0.16)
            } else {
                p.line
            })
            .bg(if selected {
                crate::motion::mix(panel, p.tx, 0.08)
            } else {
                panel
            })
            .flex()
            .flex_col()
            .gap(z(10.))
            // `.race-col-hd`: #n, the logo, who, the status.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex_none()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(format!("#{}", r.n)),
                    )
                    .child(crate::shell::provider_mark(&r.cli, &r.account, 16., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .line_height(relative(1.25))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(r.account.clone()),
                            )
                            .child(div().truncate().text_size(z(12.)).text_color(p.fa).child(
                                format!(
                                        "{cli_label}{}",
                                        r.model
                                            .as_ref()
                                            .map(|m| format!(" · {m}"))
                                            .unwrap_or_default()
                                    ),
                            )),
                    )
                    .child(self.status(r, kept, cx)),
            )
            // `.race-br-row`: the branch, the PORT.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .min_w(px(0.))
                    .text_color(p.fa)
                    .children(crate::icons::named("Branch", z(14.), p.fa))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .child(r.branch.clone()),
                    )
                    .when_some(r.port, |d, port| {
                        d.child(
                            div()
                                .ml_auto()
                                .flex_none()
                                .px(z(6.))
                                .py(z(1.))
                                .rounded_full()
                                .bg(theme.muted)
                                .font_family(crate::fonts::mono())
                                .text_size(z(12.))
                                .text_color(p.mu)
                                .child(format!(":{port}")),
                        )
                    }),
            )
            // `.race-stats`: Time | Cost, then Changes across.
            .child(
                div()
                    .py(z(10.))
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(z(8.))
                    .child(
                        div()
                            .flex()
                            .gap(z(12.))
                            .child(stat(t!("Time"), time_line(ms), &p).flex_1())
                            .child(stat(t!("Cost"), cost_line(r.stats.cost), &p).flex_1()),
                    )
                    .child(stat(t!("Changes"), changes, &p)),
            )
            .child(files)
            // `.race-col-ft`.
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .flex_wrap()
                    .gap(z(6.))
                    .child(
                        page::btn(
                            SharedString::from(format!("diff-{}", r.id)),
                            t!("Diff"),
                            Some("Diff"),
                            Btn::Ghost,
                            false,
                            true,
                            cx,
                        )
                        .aria_toggled(if selected {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .when(selected, |d| d.bg(p.fill2).text_color(p.tx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cmp_a = Some(id1.clone());
                            this.cmp_b = None;
                            this.read_compare(cx);
                        })),
                    )
                    .child(
                        page::btn(
                            SharedString::from(format!("prev-{}", r.id)),
                            t!("Preview"),
                            Some("Globe"),
                            Btn::Ghost,
                            false,
                            true,
                            cx,
                        )
                        .tooltip(move |window, cx| {
                            crate::tooltip::tip(port_tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(RaceViewEvent::Preview(id3.clone()))
                        })),
                    )
                    .when(!gone, |d| {
                        d.child(
                            page::btn(
                                SharedString::from(format!("chat-{}", r.id)),
                                t!("Chat"),
                                None,
                                Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| cx.emit(RaceViewEvent::OpenChat(id2.clone())),
                            )),
                        )
                    })
                    .when(self.race.kept_id.is_none(), |d| {
                        d.child(
                            page::btn(
                                SharedString::from(format!("keep-{}", r.id)),
                                t!("Keep this one"),
                                Some("Check"),
                                Btn::Plain,
                                false,
                                true,
                                cx,
                            )
                            .w_full()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_keep(id4.clone(), cx)),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// One file of the compare panel (`FileDiff`): its header opens and closes it.
    fn file_diff(&self, i: usize, f: &FileView, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::changes::ui::pal(cx);
        let open = f.open;
        let title = match &f.file.old_path {
            Some(old) => format!("{old} \u{2192} {}", f.file.path),
            None => f.file.path.clone(),
        };
        let tag = match f.file.status {
            wraithgrid_git::DiffStatus::Modified => None,
            wraithgrid_git::DiffStatus::Added => Some(t!("added")),
            wraithgrid_git::DiffStatus::Deleted => Some(t!("deleted")),
            wraithgrid_git::DiffStatus::Renamed => Some(t!("renamed")),
        };
        let name_text = format!("{}{}", f.dir, f.name);
        let dir_len = f.dir.len();
        let chev = crate::icons::named("Chevron", z(14.), p.fa).map(|s| {
            s.with_transformation(Transformation::rotate(radians(if open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.
            })))
        });
        let head = div()
            .id(SharedString::from(format!("race-df-{i}")))
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_expanded(open)
            .w_full()
            .h(z(36.))
            .pl(z(6.))
            .pr(z(10.))
            .flex()
            .items_center()
            .gap(z(6.))
            .cursor_pointer()
            .child(crate::motion::glow(None, p.fill, px(0.)))
            .children(chev)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(z(13.))
                    .child(StyledText::new(name_text).with_highlights([(
                        0..dir_len,
                        HighlightStyle {
                            color: Some(p.fa),
                            ..Default::default()
                        },
                    )])),
            )
            .when_some(tag, |d, t| {
                d.child(
                    div()
                        .flex_none()
                        .px(z(6.))
                        .rounded(crate::tokens::r1())
                        .bg(p.raise)
                        .text_size(z(12.))
                        .text_color(p.mu)
                        .child(t),
                )
            })
            .child(crate::changes::ui::counts(f.file.added, f.file.removed, &p))
            .tooltip(move |window, cx| crate::tooltip::tip(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Ok(s)) = this.cmp.as_mut() {
                    if let Some(f) = s.files.get_mut(i) {
                        f.open = !f.open;
                    }
                }
                cx.notify();
            }));
        let body =
            open.then(|| {
                if f.file.binary {
                    return div()
                        .px(z(12.))
                        .py(z(10.))
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .child(t!("Binary file"))
                        .into_any_element();
                }
                let shown = f.file.lines.len().min(FILE_LINES_MAX);
                // As wide as its longest line, so the lines scroll sideways together.
                let ch = 11.5 * 0.6;
                let wide = (f.cols + 2 * f.digits) as f32 * ch + 60.;
                div()
                    .id(SharedString::from(format!("race-df-body-{i}")))
                    .w_full()
                    .overflow_x_scroll()
                    .pb(z(4.))
                    .child(
                        div().min_w(z(wide)).flex().flex_col().children(
                            (0..shown).map(|l| crate::changes::rows::unified_line(f, l, &p)),
                        ),
                    )
                    .when(f.file.lines.len() > shown, |d| {
                        d.child(
                            div()
                                .px(z(12.))
                                .py(z(6.))
                                .text_size(z(12.))
                                .text_color(p.fa)
                                .child(t!(
                                    "{shown} more lines not shown.",
                                    shown = f.file.lines.len() - shown
                                )),
                        )
                    })
                    .into_any_element()
            });
        div()
            .w_full()
            .when(i > 0, |d| d.border_t_1().border_color(p.line))
            .child(head)
            .children(body)
            .into_any_element()
    }

    /// `.race-cmp`: Diff, the runner, "against", the base or another runner, Refresh; then the
    /// files.
    fn compare_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (a, b) = self.compare_pair()?;
        let p = pal(cx);
        let name = |r: &RunnerRow| format!("#{} {}", r.n, r.branch);
        let sha7: String = self.race.base.sha.chars().take(7).collect();
        let open_a = self.open_pick.as_deref() == Some("race-cmp-a");
        let open_b = self.open_pick.as_deref() == Some("race-cmp-b");
        let set_open = |this: &mut Self, v: Option<SharedString>| this.open_pick = v;
        let ids: Vec<String> = self.rows.iter().map(|r| r.id.clone()).collect();
        let runner = select(
            "race-cmp-a".into(),
            t!("Runner to show").into(),
            self.rows.iter().map(name).collect(),
            self.rows.iter().position(|r| r.id == a.id),
            open_a,
            set_open,
            move |this: &mut Self, k, _, cx| {
                this.cmp_a = ids.get(k).cloned();
                this.read_compare(cx);
            },
            window,
            cx,
        );
        let others: Vec<&RunnerRow> = self.rows.iter().filter(|r| r.id != a.id).collect();
        let other_ids: Vec<Option<String>> = std::iter::once(None)
            .chain(others.iter().map(|r| Some(r.id.clone())))
            .collect();
        let against_at = b
            .as_ref()
            .and_then(|b| others.iter().position(|r| r.id == b.id))
            .map_or(0, |k| k + 1);
        let against = select(
            "race-cmp-b".into(),
            t!("Compare against").into(),
            std::iter::once(t!("the base ({sha7})", sha7 = sha7))
                .chain(others.iter().map(|r| name(r)))
                .collect(),
            Some(against_at),
            open_b,
            set_open,
            move |this: &mut Self, k, _, cx| {
                this.cmp_b = other_ids.get(k).cloned().flatten();
                this.read_compare(cx);
            },
            window,
            cx,
        );
        let none = |t: String| {
            div()
                .p(z(14.))
                .text_size(z(12.))
                .text_color(p.fa)
                .child(t)
                .into_any_element()
        };
        let body: AnyElement = match &self.cmp {
            None => none(t!("Reading the diff\u{2026}").into()),
            Some(Err(e)) => div()
                .p(z(14.))
                .text_size(z(13.))
                .text_color(p.err)
                .child(e.clone())
                .into_any_element(),
            Some(Ok(s)) if s.files.is_empty() => none(
                if b.is_some() {
                    t!("These two runners have the same files.")
                } else {
                    t!("No changes against the base yet.")
                }
                .into(),
            ),
            Some(Ok(s)) => div()
                .flex()
                .flex_col()
                .children(
                    s.files
                        .iter()
                        .enumerate()
                        .map(|(i, f)| self.file_diff(i, f, cx))
                        .collect::<Vec<_>>(),
                )
                .when(s.truncated, |d| {
                    d.child(none(t!("The diff was cut: it is very big.").into()))
                })
                .into_any_element(),
        };
        Some(
            div()
                .id("race-cmp")
                .flex()
                .flex_col()
                .gap(z(10.))
                .aria_label(t!("Compare"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(z(8.))
                        .child(page::heading(t!("Diff"), None, cx).mr(z(6.)))
                        .child(div().w(z(240.)).child(runner))
                        .child(
                            div()
                                .text_size(z(13.))
                                .text_color(p.fa)
                                .child(t!("against")),
                        )
                        .child(div().w(z(240.)).child(against))
                        .child(
                            div().ml_auto().child(
                                page::btn(
                                    "race-refresh",
                                    t!("Refresh"),
                                    None,
                                    Btn::Ghost,
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.read_compare(cx))),
                            ),
                        ),
                )
                .child(
                    div()
                        .id("race-diff")
                        .aria_label(t!("Race diff"))
                        .rounded(crate::tokens::r3())
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        .bg(crate::theme::chat_colors(cx).code_block)
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn keep_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = self.step.as_ref()?;
        let theme = cx.theme().clone();
        let p = pal(cx);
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
                let t = target.clone().unwrap_or_else(|| t!("its branch").into());
                let opts = [
                    (
                        KeepPick::Merge,
                        t!("Merge into {t}", t = t),
                        t!(
                            "One merge commit on {target}, its history kept.",
                            target = target.as_deref().unwrap_or(t!("the source branch"))
                        ),
                    ),
                    (
                        KeepPick::CherryPick,
                        t!("Cherry-pick its commits onto {t}", t = t),
                        t!("Its commits copied on top, no merge commit.").to_string(),
                    ),
                    (
                        KeepPick::Pane,
                        t!("Keep working in it").to_string(),
                        t!(
                            "A normal worktree pane on {branch}; merge it later yourself.",
                            branch = r.branch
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
                            .p(cpx(10.))
                            .rounded(crate::tokens::r2())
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
                                    .text_size(cpx(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(div().text_size(cpx(13.)).text_color(mu).child(sub))
                            .into_any_element()
                    })
                    .collect();
                let note = if *how == KeepPick::Pane {
                    t!("Nothing is merged.").to_string()
                } else {
                    let first = match uncommitted {
                        None => t!("Checking it for uncommitted work…").into(),
                        Some(0) => t!("Everything in it is committed.").into(),
                        Some(n) => t!(
                            "Its {n} committed on {branch} first, as “{prompt}”.",
                            n = uncommitted_phrase(*n),
                            branch = r.branch,
                            prompt = crate::race::keep_message(&self.race.prompt)
                        ),
                    };
                    t!(
                        "{first} Into {cwd}.",
                        first = first,
                        cwd = self.race.base.cwd
                    )
                };
                let (rid, h, b) = (r.id.clone(), *how, *busy);
                // `disabled={busy || (how !== 'pane' && dirty === null)}`.
                let can = !b && (h == KeepPick::Pane || uncommitted.is_some());
                div()
                    .flex()
                    .flex_col()
                    .gap(cpx(10.))
                    .child(div().text_size(cpx(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("Keep #{n}, {branch}?", n = r.n, branch = r.branch)))
                    .children(radios)
                    .child(div().text_size(cpx(13.)).text_color(mu).child(note))
                    .when(detached, |d| {
                        d.child(div().text_size(cpx(13.)).text_color(theme.warning).child(
                            t!("The race began on a detached HEAD: keep it as a pane and merge by hand."),
                        ))
                    })
                    .children(error.clone().map(|e| div().text_size(cpx(13.)).text_color(theme.danger).child(e)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(page::btn("keep-cancel", t!("Cancel"), None, Btn::Ghost, false, true, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                page::btn(
                                    "keep-go",
                                    if b { t!("Keeping…").to_string() } else { t!("Keep #{n}", n = r.n) },
                                    None,
                                    Btn::Primary,
                                    false,
                                    can,
                                    cx,
                                )
                                .when(can, |d| {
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
                kept,
                as_pane,
                done,
                ticked,
                changed,
                busy,
                error,
            } => {
                let ids: Vec<String> = self.rows.iter().map(|r| r.id.clone()).collect();
                let offered = cleanup_rows(&ids, kept, *as_pane, changed);
                let is_ticked =
                    |id: &str, by_default: bool| ticked.get(id).copied().unwrap_or(by_default);
                let picked: Vec<&crate::race::CleanupRow> = offered
                    .iter()
                    .filter(|c| is_ticked(&c.runner, c.checked))
                    .collect();
                let lose: usize = picked.iter().map(|c| c.changed.unwrap_or(0)).sum();
                let rows: Vec<AnyElement> = offered
                    .iter()
                    .filter_map(|c| {
                        let r = self.rows.iter().find(|r| r.id == c.runner)?;
                        let on = is_ticked(&c.runner, c.checked);
                        let checking = c.changed.is_none();
                        let what = match c.changed {
                            None => t!("checking…").to_string(),
                            Some(0) => t!("nothing uncommitted").into(),
                            Some(n) => tn!(
                                n,
                                "{n} uncommitted file: lost if deleted",
                                "{n} uncommitted files: lost if deleted"
                            ),
                        };
                        let (id, default) = (c.runner.clone(), c.checked);
                        Some(
                            div()
                                .id(SharedString::from(format!("clean-{}", r.id)))
                                .role(Role::CheckBox)
                                .aria_label(format!("#{} {}", r.n, r.branch))
                                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                                .flex()
                                .items_start()
                                .gap(cpx(10.))
                                .py(cpx(10.))
                                .px(cpx(2.))
                                .border_b_1()
                                .border_color(p.line)
                                .when(checking, |d| d.opacity(0.6))
                                .when(!checking, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(Step::Clean { ticked, .. }) =
                                                this.step.as_mut()
                                            {
                                                let now =
                                                    ticked.get(&id).copied().unwrap_or(default);
                                                ticked.insert(id.clone(), !now);
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child(
                                    div()
                                        .mt(cpx(3.))
                                        .size(cpx(14.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(cpx(3.))
                                        .border_1()
                                        .border_color(if on { p.tx } else { theme.input })
                                        .when(on, |d| {
                                            d.bg(p.tx).children(crate::icons::named(
                                                "Check",
                                                cpx(11.),
                                                theme.background,
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .flex()
                                                .items_baseline()
                                                .gap(cpx(6.))
                                                .text_size(cpx(13.))
                                                .child(format!("#{}", r.n))
                                                .child(
                                                    div()
                                                        .font_family(crate::fonts::mono())
                                                        .text_size(cpx(12.))
                                                        .text_color(p.mu)
                                                        .child(r.branch.clone()),
                                                )
                                                .when(c.kept, |d| d.child(t!("(kept, merged)"))),
                                        )
                                        .child(
                                            div()
                                                .text_size(cpx(12.))
                                                .text_color(if c.changed.unwrap_or(0) > 0 {
                                                    p.warn
                                                } else {
                                                    p.fa
                                                })
                                                .child(what),
                                        ),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect();
                let k = picked.len();
                let label = if *busy {
                    t!("Deleting…").to_string()
                } else if lose > 0 {
                    t!("Delete {k} and lose {lose}", k = k, lose = files_word(lose))
                } else {
                    t!("Delete {k}", k = k)
                };
                let ids: Vec<String> = picked.iter().map(|c| c.runner.clone()).collect();
                let can = !*busy && k > 0;
                let addbg = crate::theme::diff_colors(cx).add;
                div()
                    .flex()
                    .flex_col()
                    .gap(cpx(12.))
                    .child(div().text_size(cpx(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("Clean up the race")))
                    .when_some(done.clone(), |d, done| {
                        d.child(
                            div()
                                .id("race-done")
                                .role(Role::Status)
                                .px(cpx(12.))
                                .py(cpx(10.))
                                .rounded(crate::tokens::r2())
                                .bg(addbg)
                                .text_size(cpx(13.))
                                .child(done),
                        )
                    })
                    .child(div().text_size(cpx(13.)).text_color(p.fa).child(
                        t!("Delete these worktrees and their race/… branches? Unticked ones stay as normal worktree panes."),
                    ))
                    .child(div().id("race-clean-list").flex().flex_col().border_t_1().border_color(p.line).aria_label(t!("Runners to delete")).children(rows))
                    .children(error.clone().map(|e| div().text_size(cpx(13.)).text_color(theme.danger).child(e)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(page::btn("clean-keep", t!("Keep them all"), None, Btn::Ghost, false, true, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step = None;
                                    cx.emit(RaceViewEvent::Finish);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                page::btn(
                                    "clean-go",
                                    label,
                                    None,
                                    if lose > 0 { Btn::Danger } else { Btn::Primary },
                                    false,
                                    can,
                                    cx,
                                )
                                .when(can, |d| {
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
                .items_start()
                .justify_center()
                .pt(cpx(64.))
                .child(
                    div()
                        .id("race-keep")
                        .occlude()
                        // `.dlg.w6.race-dlg`: 680px, the edge shadow, no border.
                        .w(cpx(680.))
                        .max_w(relative(0.94))
                        .p(cpx(20.))
                        .rounded(crate::tokens::r3())
                        .bg(theme.popover)
                        .shadow(page::pop_shadow(cx))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = pal(cx);
        let sha7: String = self.race.base.sha.chars().take(7).collect();
        let ago = {
            let s = ((wraithgrid_usage::now_ms() - self.race.created_at) / 1000).max(0);
            match s {
                0..=59 => t!("just now").to_string(),
                60..=3599 => t!("{s}m ago", s = s / 60),
                3600..=86_399 => t!("{s}h ago", s = s / 3600),
                _ => t!("{s}d ago", s = s / 86_400),
            }
        };
        let shown = self.compare_pair().map(|(a, _)| a.id);
        let cards: Vec<AnyElement> = self
            .rows
            .clone()
            .iter()
            .map(|r| self.card(r, shown.as_ref() == Some(&r.id), cx))
            .collect();
        let kept = self
            .race
            .kept_id
            .as_ref()
            .and_then(|k| self.rows.iter().find(|r| &r.id == k))
            .cloned();
        let compare = self.compare_panel(window, cx);
        div()
            .id("race-view")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .line_height(relative(1.5))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                // Esc closes an open list, else the keep / clean-up dialog.
                if e.keystroke.key == "escape"
                    && (this.open_pick.take().is_some() || this.step.take().is_some())
                {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id("race-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        // `.race-page > .race`: 1320px at most, centred.
                        div()
                            .w_full()
                            .max_w(z(1320.))
                            .mx_auto()
                            .pt(z(32.))
                            .px(z(page::side_pad(1100.)))
                            .pb(z(64.))
                            .flex()
                            .flex_col()
                            .gap(z(18.))
                            // `.race-hd`.
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(z(16.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(z(10.))
                                                    .text_size(z(20.))
                                                    .line_height(relative(1.25))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .children(crate::icons::named(
                                                        "Race",
                                                        z(18.),
                                                        p.tx,
                                                    ))
                                                    .child(t!("Race")),
                                            )
                                            .child(
                                                div()
                                                    .id("race-prompt")
                                                    .mt(z(8.))
                                                    .text_size(z(16.))
                                                    .line_clamp(3)
                                                    .child(self.race.prompt.clone()),
                                            )
                                            .child(
                                                div()
                                                    .mt(z(6.))
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_baseline()
                                                    .text_size(z(13.))
                                                    .text_color(p.fa)
                                                    .child(format!("{}\u{a0}", t!("From")))
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(
                                                                self.race
                                                                    .base
                                                                    .branch
                                                                    .clone()
                                                                    .unwrap_or_else(|| {
                                                                        t!("detached HEAD").into()
                                                                    }),
                                                            ),
                                                    )
                                                    .child(format!("\u{a0}{}\u{a0}", t!("at")))
                                                    .child(
                                                        div()
                                                            .font_family(crate::fonts::mono())
                                                            .text_size(z(12.))
                                                            .text_color(p.mu)
                                                            .child(sha7),
                                                    )
                                                    .child(format!(
                                                        "\u{a0}{}",
                                                        t!(
                                                            "· {rows} runners · started {ago}",
                                                            rows = self.rows.len(),
                                                            ago = ago
                                                        )
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .gap(z(8.))
                                            .child(
                                                page::btn(
                                                    "race-chats",
                                                    t!("Chats"),
                                                    Some("Back"),
                                                    Btn::Ghost,
                                                    false,
                                                    true,
                                                    cx,
                                                )
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(RaceViewEvent::Close)
                                                })),
                                            )
                                            .when(self.race.kept_id.is_some(), |d| {
                                                d.child(
                                                    page::btn(
                                                        "race-end",
                                                        t!("End race"),
                                                        None,
                                                        Btn::Plain,
                                                        false,
                                                        true,
                                                        cx,
                                                    )
                                                    .on_click(cx.listener(|_, _, _, cx| {
                                                        cx.emit(RaceViewEvent::Finish)
                                                    })),
                                                )
                                            }),
                                    ),
                            )
                            // `.race-kept-bar`.
                            .when_some(kept, |d, k| {
                                let kid = k.id.clone();
                                d.child(
                                    div()
                                        .id("race-kept-bar")
                                        .role(Role::Status)
                                        .px(z(12.))
                                        .py(z(10.))
                                        .rounded(crate::tokens::r3())
                                        .border_1()
                                        .border_color(p.line)
                                        .bg(crate::theme::diff_colors(cx).add)
                                        .flex()
                                        .items_center()
                                        .gap(z(8.))
                                        .text_size(z(13.))
                                        .children(crate::icons::named("Check", z(14.), p.tx))
                                        .child(t!("Kept #{n}", n = k.n))
                                        .child(
                                            div()
                                                .min_w(px(0.))
                                                .truncate()
                                                .font_family(crate::fonts::mono())
                                                .text_size(z(12.))
                                                .text_color(p.mu)
                                                .child(k.branch.clone()),
                                        )
                                        .child(
                                            div().ml_auto().child(
                                                page::btn(
                                                    "race-clean",
                                                    t!("Clean up the others…"),
                                                    None,
                                                    Btn::Ghost,
                                                    false,
                                                    true,
                                                    cx,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_clean(kid.clone(), true, None, cx)
                                                })),
                                            ),
                                        ),
                                )
                            })
                            .child(div().flex().gap(z(12.)).children(cards))
                            .children(compare),
                    ),
            )
            .children(self.keep_dialog(cx))
    }
}
