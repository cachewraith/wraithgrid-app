//! A chat's tool steps as they are read (#181, #191), as `src/renderer/lib/chat-steps.ts`:
//! which steps are one run, what of a run folds into one line ("Ran 3 commands, read 1
//! file"), and where the run's timeline starts and stops. Pure, so the rules are tested
//! without a window.

use std::collections::{HashMap, HashSet};
use wraithgrid_chat::present::{step_ms, step_text, tool_state, ToolState, SHOW_TIME_MS};
use wraithgrid_chat::{ChatItem, ToolItem, ToolKind};

/// Steps of a run that is still going which stay in view.
const LIVE_STEPS: usize = 3;
/// One step never folds.
const MIN_FOLD: usize = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPlan {
    /// Not drawn at all: thinking with nothing to show.
    pub skip: bool,
    /// Its turn is still running.
    pub current: bool,
    /// The index of its run's first item, None outside one.
    pub run: Option<usize>,
    /// Follows another drawn row of its run (the line comes down into it).
    pub cont: bool,
    pub folded: bool,
    /// The last row of its run in view: the timeline stops at its dot.
    pub end: bool,
    /// The next drawn row is of the same run: no gap, so the line is unbroken.
    pub joined: bool,
    /// Its folder ("in web"), when the step before it in its run ran elsewhere (#236).
    pub dir: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunHead {
    pub label: String,
    pub failed: String,
    /// All its folded steps together (ms) once the run is done; 0 says no time (#236).
    pub ms: i64,
    pub open: bool,
    /// Rows of its run are in view under it: the line goes on down.
    pub down: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepPlan {
    pub rows: Vec<RowPlan>,
    /// By the run's first item index.
    pub heads: HashMap<usize, RunHead>,
    /// Every item that folds, whether or not its run was opened by hand: what may fold while
    /// the reader is up in the chat (`held`).
    pub folds: HashSet<String>,
}

pub fn is_plan_tool(name: &str) -> bool {
    let n: String = name.trim().chars().filter(|c| !c.is_whitespace()).collect();
    n.eq_ignore_ascii_case("exitplanmode")
}

/// Never out of sight: it is asked, running, or is itself something to read.
fn stays(t: &ToolItem, s: ToolState) -> bool {
    matches!(s, ToolState::Waiting | ToolState::Running)
        || t.tool_kind == ToolKind::Todo
        || t.result.is_some()
        || t.approval
            .as_ref()
            .and_then(|a| a.questions.as_ref())
            .is_some_and(|q| !q.is_empty())
        || is_plan_tool(&t.name)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// How a kind of step is counted in a run's line.
type Words = fn(usize) -> String;

/// `Ran 7 commands, read 1 file`, and what didn't end well apart from it.
pub fn run_summary(steps: &[&ToolItem]) -> (String, String) {
    let count = |k: ToolKind| steps.iter().filter(|s| s.tool_kind == k).count();
    let words: [(ToolKind, Words); 8] = [
        (ToolKind::Shell, |n| {
            format!("ran {}", plural(n, "command", "commands"))
        }),
        (ToolKind::Read, |n| {
            format!("read {}", plural(n, "file", "files"))
        }),
        (ToolKind::Search, |n| {
            if n == 1 {
                "searched once".into()
            } else {
                format!("searched {n} times")
            }
        }),
        (ToolKind::Web, |n| {
            format!("fetched {}", plural(n, "page", "pages"))
        }),
        (ToolKind::Edit, |n| {
            format!("edited {}", plural(n, "file", "files"))
        }),
        (ToolKind::Agent, |n| {
            format!("ran {}", plural(n, "agent", "agents"))
        }),
        (ToolKind::Todo, |n| {
            if n == 1 {
                "updated the tasks".into()
            } else {
                format!("updated the tasks {n} times")
            }
        }),
        (ToolKind::Other, |n| {
            format!("used {}", plural(n, "tool", "tools"))
        }),
    ];
    let label = words
        .iter()
        .filter_map(|(k, f)| {
            let n = count(*k);
            (n > 0).then(|| f(n))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let state_count = |st: ToolState| steps.iter().filter(|s| tool_state(s, false) == st).count();
    let failed = [
        (ToolState::Error, "failed"),
        (ToolState::Denied, "denied"),
        (ToolState::Stopped, "stopped"),
    ]
    .iter()
    .filter_map(|(st, w)| {
        let n = state_count(*st);
        (n > 0).then(|| format!("{n} {w}"))
    })
    .collect::<Vec<_>>()
    .join(", ");
    let mut c = label.chars();
    let label = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    };
    (label, failed)
}

fn is_step(it: &ChatItem) -> bool {
    matches!(it, ChatItem::Tool(_) | ChatItem::Thinking { .. })
}

/// Settings → Tool calls shown (`chatToolCalls`), as `toolHidden` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolCalls {
    #[default]
    All,
    HideSuccessful,
    Zen,
    HideAll,
}

impl ToolCalls {
    /// The pref's value; anything else shows them all.
    pub fn parse(v: &str) -> Self {
        match v {
            "hideSuccessful" => Self::HideSuccessful,
            "zen" => Self::Zen,
            "hideAll" => Self::HideAll,
            _ => Self::All,
        }
    }
}

/// Settings → Thinking (`thinkingView`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Thinking {
    #[default]
    Collapsed,
    Hidden,
    Open,
}

impl Thinking {
    pub fn parse(v: &str) -> Self {
        match v {
            "hidden" => Self::Hidden,
            "open" => Self::Open,
            _ => Self::Collapsed,
        }
    }
}

/// What shapes the plan besides the items (`PlanOptions`).
#[derive(Clone, Copy, Debug)]
pub struct PlanOptions<'a> {
    pub busy: bool,
    /// When the running turn started (ms): a step from before it isn't the turn's.
    pub turn_started_at: Option<i64>,
    pub thinking: Thinking,
    /// Settings → Tool calls: Collapsed (`toolView`); Open folds no run.
    pub fold: bool,
    pub tool_calls: ToolCalls,
    /// Ids of runs (their first item) opened by hand.
    pub open: &'a HashSet<String>,
    /// Set while the reader is up in the chat: only these items may fold, so nothing moves.
    pub held: Option<&'a HashSet<String>>,
    /// Where a step's folder is its own.
    pub cwd: &'a str,
    pub home: &'a str,
}

impl<'a> PlanOptions<'a> {
    /// The defaults (runs fold, every tool call shown) for `busy` and the runs `open`.
    pub fn new(busy: bool, open: &'a HashSet<String>, cwd: &'a str, home: &'a str) -> Self {
        PlanOptions {
            busy,
            turn_started_at: None,
            thinking: Thinking::Collapsed,
            fold: true,
            tool_calls: ToolCalls::All,
            open,
            held: None,
            cwd,
            home,
        }
    }
}

/// Left out of the chat by Settings → Tool calls shown (`toolHidden`). Hide successful: steps
/// that finished well; zen and hide all: every step but one asking (an approval, a question),
/// one that failed, and a proposed plan. A plan and questions are things to read, so neither
/// ever goes. Zen drops them; hide all folds them under their run's line (`plan_steps`).
pub fn tool_hidden(t: &ToolItem, state: ToolState, mode: ToolCalls) -> bool {
    let asks = t
        .approval
        .as_ref()
        .and_then(|a| a.questions.as_ref())
        .is_some_and(|q| !q.is_empty());
    if mode == ToolCalls::All || is_plan_tool(&t.name) || asks {
        return false;
    }
    if mode == ToolCalls::HideSuccessful {
        return state == ToolState::Done;
    }
    !matches!(state, ToolState::Waiting | ToolState::Error)
}

/// Whether the item at an index belongs to the turn now running: one an earlier turn left
/// unfinished (a Stop) doesn't.
pub(crate) fn in_running_turn(
    items: &[ChatItem],
    busy: bool,
    turn_started_at: Option<i64>,
) -> impl Fn(usize, &ChatItem) -> bool {
    let last_turn = items
        .iter()
        .rposition(|i| matches!(i, ChatItem::Turn { .. }));
    move |i, it| {
        let before_turn = match (it, turn_started_at) {
            (ChatItem::Tool(t), Some(s)) => t.at.is_some_and(|at| at < s),
            _ => false,
        };
        busy && last_turn.is_none_or(|t| i > t) && !before_turn
    }
}

pub fn plan_steps(items: &[ChatItem], o: &PlanOptions) -> StepPlan {
    let current = in_running_turn(items, o.busy, o.turn_started_at);
    let shows = o.tool_calls;
    let hide_all = shows == ToolCalls::HideAll;
    let mut rows: Vec<RowPlan> = items
        .iter()
        .enumerate()
        .map(|(i, it)| RowPlan {
            skip: match it {
                ChatItem::Thinking { text, .. } => {
                    o.thinking == Thinking::Hidden || text.trim().is_empty()
                }
                ChatItem::Tool(t) => {
                    shows != ToolCalls::All
                        && !hide_all
                        && tool_hidden(t, tool_state(t, current(i, it)), shows)
                }
                _ => false,
            },
            current: current(i, it),
            ..RowPlan::default()
        })
        .collect();
    let mut plan = Plan {
        rows: &mut rows,
        heads: HashMap::new(),
        folds: HashSet::new(),
    };
    // From the end: a run is finished once text or another message follows it, or the turn
    // ended.
    let mut closed = !o.busy;
    let mut end = items.len();
    while end > 0 {
        end -= 1;
        let it = &items[end];
        if !is_step(it) {
            let says = match it {
                ChatItem::Assistant { text, .. } => !text.trim().is_empty(),
                ChatItem::Notice { .. } => false,
                _ => true,
            };
            if says {
                closed = true;
            }
            continue;
        }
        let mut start = end;
        while start > 0 && is_step(&items[start - 1]) {
            start -= 1;
        }
        plan.run(items, o, (start, end), closed);
        end = start;
    }
    let Plan { heads, folds, .. } = plan;
    // A row joins the next drawn row of its run.
    let mut next_drawn: Option<usize> = None;
    for i in (0..rows.len()).rev() {
        if rows[i].skip || rows[i].folded {
            continue;
        }
        rows[i].joined =
            next_drawn.is_some_and(|n| rows[n].run.is_some() && rows[n].run == rows[i].run);
        next_drawn = Some(i);
    }
    StepPlan { rows, heads, folds }
}

/// What `plan_steps` fills in, one run at a time.
struct Plan<'p> {
    rows: &'p mut [RowPlan],
    heads: HashMap<usize, RunHead>,
    folds: HashSet<String>,
}

impl Plan<'_> {
    fn run(
        &mut self,
        items: &[ChatItem],
        o: &PlanOptions,
        (start, end): (usize, usize),
        finished: bool,
    ) {
        let tool = |i: usize| match &items[i] {
            ChatItem::Tool(t) => Some(t),
            _ => None,
        };
        let rows = &mut *self.rows;
        // A step left out by Tool calls shown is not one of the run's.
        let steps: Vec<usize> = (start..=end)
            .filter(|&i| tool(i).is_some() && !rows[i].skip)
            .collect();
        let cut = if finished {
            end + 1
        } else {
            steps
                .len()
                .checked_sub(LIVE_STEPS)
                .map_or(start, |k| steps[k])
        };
        let held = |i: usize| o.held.is_some_and(|h| h.contains(items[i].id()));
        let may = |i: usize| i < cut && (o.held.is_none() || held(i));
        let hide_all = o.tool_calls == ToolCalls::HideAll;
        // Hide all: every step it leaves out folds, running or not, however few, whatever
        // the Tool calls setting; the run keeps its line.
        let gone: Vec<usize> = steps
            .iter()
            .copied()
            .filter(|&i| {
                let t = tool(i).expect("a step");
                let st = tool_state(t, rows[i].current);
                if hide_all {
                    return tool_hidden(t, st, o.tool_calls);
                }
                o.fold
                    && may(i)
                    && !stays(t, st)
                    // Edited files come back when the run is done, unless someone reads
                    // further up.
                    && !(finished && t.tool_kind == ToolKind::Edit && !held(i))
            })
            .collect();
        let folding = gone.len() >= if hide_all { 1 } else { MIN_FOLD };
        let id = items[start].id().to_string();
        let open = o.open.contains(&id);
        if folding {
            let hidden: Vec<&ToolItem> = gone.iter().filter_map(|&i| tool(i)).collect();
            let (label, failed) = if finished || hide_all {
                run_summary(&hidden)
            } else {
                (
                    plural(hidden.len(), "earlier step", "earlier steps"),
                    String::new(),
                )
            };
            let ms: i64 = if finished {
                hidden.iter().map(|t| step_ms(t)).sum()
            } else {
                0
            };
            self.heads.insert(
                start,
                RunHead {
                    label,
                    failed,
                    ms: if ms >= SHOW_TIME_MS { ms } else { 0 },
                    open,
                    down: false,
                },
            );
        }
        let goes: HashSet<usize> = if folding {
            gone.into_iter().collect()
        } else {
            HashSet::new()
        };
        let mut before = folding;
        let mut shown = None;
        let mut dir = String::new();
        for (i, row) in rows.iter_mut().enumerate().take(end + 1).skip(start) {
            row.run = Some(start);
            let fold = goes.contains(&i)
                || (folding
                    && matches!(items[i], ChatItem::Thinking { .. })
                    && o.thinking != Thinking::Open
                    && !row.skip
                    && may(i));
            if fold {
                self.folds.insert(items[i].id().to_string());
            }
            row.folded = fold && !open;
            if row.skip {
                continue;
            }
            if !row.folded {
                shown = Some(i);
            }
            row.cont = before;
            before = true;
            if let ChatItem::Tool(t) = &items[i] {
                // Only a shell step has a folder of its own (a leading `cd`).
                let at = if t.tool_kind == ToolKind::Shell {
                    step_text(t, o.cwd, o.home).dir
                } else {
                    String::new()
                };
                row.dir = if at == dir { String::new() } else { at.clone() };
                dir = at;
            }
        }
        if let Some(s) = shown {
            rows[s].end = true;
        }
        if let Some(h) = self.heads.get_mut(&start) {
            h.down = shown.is_some();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(id: &str, out: Option<&str>) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: id.into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: format!("run {id}"),
            preview: None,
            output: out.map(String::from),
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        })
    }
    fn say(id: &str, text: &str) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: text.into(),
            at: None,
        }
    }

    #[test]
    fn a_finished_run_folds_into_one_line() {
        let items = vec![
            shell("a", Some("ok")),
            shell("b", Some("ok")),
            say("c", "Done."),
        ];
        let p = plan_steps(
            &items,
            &PlanOptions::new(false, &HashSet::new(), "/p", "/h"),
        );
        assert!(p.rows[0].folded && p.rows[1].folded);
        assert_eq!(p.heads[&0].label, "Ran 2 commands");
        assert!(!p.heads[&0].down);
    }

    #[test]
    fn one_step_never_folds_and_opening_shows_the_steps() {
        let one = vec![shell("a", Some("ok")), say("c", "x")];
        assert!(
            plan_steps(&one, &PlanOptions::new(false, &HashSet::new(), "/p", "/h"))
                .heads
                .is_empty()
        );
        let two = vec![
            shell("a", Some("ok")),
            shell("b", Some("ok")),
            say("c", "x"),
        ];
        let open: HashSet<String> = ["a".to_string()].into();
        let p = plan_steps(&two, &PlanOptions::new(false, &open, "/p", "/h"));
        assert!(!p.rows[0].folded && p.rows[1].end && p.rows[0].joined);
        assert!(p.heads[&0].down);
    }

    #[test]
    fn a_live_run_keeps_its_last_three_steps() {
        let items: Vec<ChatItem> = (0..6)
            .map(|i| shell(&format!("s{i}"), (i < 5).then_some("ok")))
            .collect();
        let p = plan_steps(&items, &PlanOptions::new(true, &HashSet::new(), "/p", "/h"));
        let folded: Vec<bool> = p.rows.iter().map(|r| r.folded).collect();
        assert_eq!(folded, [true, true, true, false, false, false]);
        assert_eq!(p.heads[&0].label, "3 earlier steps");
        assert!(p.rows[5].end && !p.rows[3].end);
    }

    #[test]
    fn a_done_run_says_its_time_and_a_step_its_folder_once() {
        let timed = |id: &str, cmd: &str, ms: i64| {
            let mut it = shell(id, Some("ok"));
            if let ChatItem::Tool(t) = &mut it {
                t.preview = Some(wraithgrid_chat::ToolPreview::Code { text: cmd.into() });
                t.subtitle = cmd.into();
                t.at = Some(1_000);
                t.end_at = Some(1_000 + ms);
            }
            it
        };
        let items = vec![
            timed("a", "cd /p/web && npm ci", 1_500),
            timed("b", "cd /p/web && npm test", 1_000),
            say("c", "x"),
        ];
        let p = plan_steps(
            &items,
            &PlanOptions::new(false, &HashSet::new(), "/p", "/h"),
        );
        assert_eq!(p.heads[&0].ms, 2_500);
        assert_eq!(
            (p.rows[0].dir.as_str(), p.rows[1].dir.as_str()),
            ("web", "")
        );
        let short = vec![timed("a", "ls", 500), timed("b", "ls", 500), say("c", "x")];
        assert_eq!(
            plan_steps(
                &short,
                &PlanOptions::new(false, &HashSet::new(), "/p", "/h")
            )
            .heads[&0]
                .ms,
            0
        );
    }

    #[test]
    fn failures_are_said_apart() {
        let mut bad = shell("b", Some("boom"));
        if let ChatItem::Tool(t) = &mut bad {
            t.is_error = true;
        }
        let items = vec![shell("a", Some("ok")), bad, say("c", "x")];
        let p = plan_steps(
            &items,
            &PlanOptions::new(false, &HashSet::new(), "/p", "/h"),
        );
        assert_eq!(p.heads[&0].failed, "1 failed");
    }

    fn think(id: &str, text: &str) -> ChatItem {
        ChatItem::Thinking {
            id: id.into(),
            text: text.into(),
        }
    }
    fn failed(id: &str) -> ChatItem {
        let mut it = shell(id, Some("boom"));
        if let ChatItem::Tool(t) = &mut it {
            t.is_error = true;
        }
        it
    }
    fn plan_with<'a>(items: &[ChatItem], busy: bool, f: impl Fn(&mut PlanOptions<'a>)) -> StepPlan {
        let open: &'a HashSet<String> = Box::leak(Box::default());
        let mut o = PlanOptions::new(busy, open, "/p", "/h");
        f(&mut o);
        plan_steps(items, &o)
    }

    #[test]
    fn thinking_hidden_draws_no_row_and_open_never_folds() {
        let items = vec![
            think("t", "hmm"),
            shell("a", Some("ok")),
            shell("b", Some("ok")),
            say("c", "x"),
        ];
        let p = plan_with(&items, false, |o| o.thinking = Thinking::Hidden);
        assert!(p.rows[0].skip && !p.folds.contains("t"));
        let p = plan_with(&items, false, |o| o.thinking = Thinking::Collapsed);
        assert!(!p.rows[0].skip && p.rows[0].folded);
        let p = plan_with(&items, false, |o| o.thinking = Thinking::Open);
        assert!(!p.rows[0].skip && !p.rows[0].folded);
        assert!(p.rows[1].folded && p.rows[2].folded);
    }

    #[test]
    fn tool_view_open_folds_no_run() {
        let items = vec![
            shell("a", Some("ok")),
            shell("b", Some("ok")),
            say("c", "x"),
        ];
        let p = plan_with(&items, false, |o| o.fold = false);
        assert!(p.heads.is_empty() && p.folds.is_empty());
        assert!(p.rows.iter().all(|r| !r.folded && !r.skip));
    }

    #[test]
    fn hide_successful_leaves_out_what_went_well() {
        let items = vec![
            shell("a", Some("ok")),
            failed("b"),
            shell("c", Some("ok")),
            say("d", "x"),
        ];
        let p = plan_with(&items, false, |o| {
            o.tool_calls = ToolCalls::HideSuccessful;
            o.fold = false;
        });
        let skip: Vec<bool> = p.rows.iter().map(|r| r.skip).collect();
        assert_eq!(skip, [true, false, true, false]);
        // A step still running stays.
        let live = vec![shell("a", None)];
        let p = plan_with(&live, true, |o| o.tool_calls = ToolCalls::HideSuccessful);
        assert!(!p.rows[0].skip);
    }

    #[test]
    fn zen_keeps_only_failures_asks_and_plans() {
        let mut ask = shell("q", None);
        if let ChatItem::Tool(t) = &mut ask {
            t.approval = Some(wraithgrid_chat::ToolApproval {
                req_id: "r".into(),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            });
        }
        let mut plan = shell("p", Some("ok"));
        if let ChatItem::Tool(t) = &mut plan {
            t.name = "ExitPlanMode".into();
        }
        let items = vec![
            shell("a", Some("ok")),
            failed("b"),
            plan,
            shell("r", None),
            ask,
        ];
        let p = plan_with(&items, true, |o| o.tool_calls = ToolCalls::Zen);
        let skip: Vec<bool> = p.rows.iter().map(|r| r.skip).collect();
        // Done and running go; the failure, the plan and the one waiting stay.
        assert_eq!(skip, [true, false, false, true, false]);
        assert!(p.heads.is_empty());
    }

    #[test]
    fn hide_all_folds_even_one_step_under_its_line() {
        let items = vec![shell("a", Some("ok")), say("c", "x")];
        let p = plan_with(&items, false, |o| o.tool_calls = ToolCalls::HideAll);
        assert!(!p.rows[0].skip && p.rows[0].folded);
        assert_eq!(p.heads[&0].label, "Ran 1 command");
        // A live run: its summary, not "earlier steps", and a running step folds too.
        let live = vec![shell("a", Some("ok")), shell("b", None)];
        let p = plan_with(&live, true, |o| o.tool_calls = ToolCalls::HideAll);
        assert!(p.rows[1].folded);
        assert_eq!(p.heads[&0].label, "Ran 2 commands");
        // Whatever Tool calls (Open) says.
        let p = plan_with(&items, false, |o| {
            o.tool_calls = ToolCalls::HideAll;
            o.fold = false;
        });
        assert!(p.rows[0].folded);
    }

    #[test]
    fn held_folds_nothing_new_while_reading_up() {
        // Three steps of a live run: nothing folds yet.
        let mut items: Vec<ChatItem> = (0..3)
            .map(|i| shell(&format!("s{i}"), Some("ok")))
            .collect();
        let before = plan_with(&items, true, |_| {});
        assert!(before.folds.is_empty());
        // The reader is up in the chat; two more steps come: what was there stays put.
        items.push(shell("s3", Some("ok")));
        items.push(shell("s4", None));
        let held = before.folds.clone();
        let p = plan_with(&items, true, |o| o.held = Some(&held));
        assert!(p.rows.iter().all(|r| !r.folded));
        // Back at the end, the run folds as usual.
        let p = plan_with(&items, true, |_| {});
        assert!(p.rows[0].folded && p.rows[1].folded);
        // An edit held folded stays folded once the run is done.
        let mut edit = shell("e", Some("ok"));
        if let ChatItem::Tool(t) = &mut edit {
            t.tool_kind = ToolKind::Edit;
        }
        let done = vec![
            shell("a", Some("ok")),
            edit,
            shell("b", Some("ok")),
            say("c", "x"),
        ];
        let all: HashSet<String> = ["a", "e", "b"].iter().map(|s| s.to_string()).collect();
        let p = plan_with(&done, false, |o| o.held = Some(&all));
        assert!(p.rows[1].folded);
        let p = plan_with(&done, false, |_| {});
        assert!(!p.rows[1].folded);
    }

    #[test]
    fn a_step_from_before_the_turn_is_not_live() {
        let mut old = shell("a", None);
        if let ChatItem::Tool(t) = &mut old {
            t.at = Some(10);
        }
        let p = plan_with(&[old], true, |o| o.turn_started_at = Some(100));
        assert!(!p.rows[0].current);
    }

    #[test]
    fn a_step_a_stop_left_is_not_live_in_the_next_turn() {
        let mut t = wraithgrid_chat::ChatThread::new();
        let step = |id: &str| wraithgrid_chat::ChatEvent::Tool {
            id: id.into(),
            name: "run_command".into(),
            kind: ToolKind::Shell,
            subtitle: "sleep 9".into(),
            preview: None,
        };
        t.add_user_message("one", 0, 10);
        t.update(&step("a"), 20);
        for e in wraithgrid_chat::interrupted_events() {
            t.update(&e, 30);
        }
        t.add_user_message("two", 0, 40);
        t.update(&step("b"), 50);
        let live = in_running_turn(&t.items, t.busy, t.turn_started_at);
        let states: Vec<ToolState> = (t.items.iter().enumerate())
            .filter_map(|(i, it)| match it {
                ChatItem::Tool(s) => Some(tool_state(s, live(i, it))),
                _ => None,
            })
            .collect();
        assert_eq!(states, [ToolState::Stopped, ToolState::Running]);
    }

    #[test]
    fn the_settings_parse_with_defaults() {
        assert_eq!(ToolCalls::parse("zen"), ToolCalls::Zen);
        assert_eq!(ToolCalls::parse("hideAll"), ToolCalls::HideAll);
        assert_eq!(
            ToolCalls::parse("hideSuccessful"),
            ToolCalls::HideSuccessful
        );
        assert_eq!(ToolCalls::parse("nope"), ToolCalls::All);
        assert_eq!(Thinking::parse("open"), Thinking::Open);
        assert_eq!(Thinking::parse("hidden"), Thinking::Hidden);
        assert_eq!(Thinking::parse(""), Thinking::Collapsed);
    }
}
