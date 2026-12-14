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

/// `open`: ids of runs (their first item) opened by hand; `cwd` / `home` say where a step's
/// folder is its own.
pub fn plan_steps(
    items: &[ChatItem],
    busy: bool,
    open: &HashSet<String>,
    cwd: &str,
    home: &str,
) -> StepPlan {
    let last_turn = items
        .iter()
        .rposition(|i| matches!(i, ChatItem::Turn { .. }));
    let mut rows: Vec<RowPlan> = items
        .iter()
        .enumerate()
        .map(|(i, it)| RowPlan {
            skip: matches!(it, ChatItem::Thinking { text, .. } if text.trim().is_empty()),
            current: busy && last_turn.is_none_or(|t| i > t),
            ..RowPlan::default()
        })
        .collect();
    let mut heads = HashMap::new();
    // From the end: a run is finished once text or another message follows it, or the turn
    // ended.
    let mut closed = !busy;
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
        plan_run(
            items,
            &mut rows,
            &mut heads,
            open,
            (start, end),
            closed,
            (cwd, home),
        );
        end = start;
    }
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
    StepPlan { rows, heads }
}

fn plan_run(
    items: &[ChatItem],
    rows: &mut [RowPlan],
    heads: &mut HashMap<usize, RunHead>,
    open_runs: &HashSet<String>,
    (start, end): (usize, usize),
    finished: bool,
    (cwd, home): (&str, &str),
) {
    let tool = |i: usize| match &items[i] {
        ChatItem::Tool(t) => Some(t),
        _ => None,
    };
    let steps: Vec<usize> = (start..=end).filter(|&i| tool(i).is_some()).collect();
    let cut = if finished {
        end + 1
    } else {
        steps
            .len()
            .checked_sub(LIVE_STEPS)
            .map_or(start, |k| steps[k])
    };
    let gone: Vec<usize> = steps
        .iter()
        .copied()
        .filter(|&i| {
            let t = tool(i).expect("a step");
            let st = tool_state(t, rows[i].current);
            i < cut
                && !stays(t, st)
                // Edited files come back when the run is done.
                && !(finished && t.tool_kind == ToolKind::Edit)
        })
        .collect();
    let folding = gone.len() >= MIN_FOLD;
    let id = items[start].id().to_string();
    let open = open_runs.contains(&id);
    if folding {
        let hidden: Vec<&ToolItem> = gone.iter().filter_map(|&i| tool(i)).collect();
        let (label, failed) = if finished {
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
        heads.insert(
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
            || (folding && matches!(items[i], ChatItem::Thinking { .. }) && !row.skip && i < cut);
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
                step_text(t, cwd, home).dir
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
    if let Some(h) = heads.get_mut(&start) {
        h.down = shown.is_some();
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
        let p = plan_steps(&items, false, &HashSet::new(), "/p", "/h");
        assert!(p.rows[0].folded && p.rows[1].folded);
        assert_eq!(p.heads[&0].label, "Ran 2 commands");
        assert!(!p.heads[&0].down);
    }

    #[test]
    fn one_step_never_folds_and_opening_shows_the_steps() {
        let one = vec![shell("a", Some("ok")), say("c", "x")];
        assert!(plan_steps(&one, false, &HashSet::new(), "/p", "/h")
            .heads
            .is_empty());
        let two = vec![
            shell("a", Some("ok")),
            shell("b", Some("ok")),
            say("c", "x"),
        ];
        let open: HashSet<String> = ["a".to_string()].into();
        let p = plan_steps(&two, false, &open, "/p", "/h");
        assert!(!p.rows[0].folded && p.rows[1].end && p.rows[0].joined);
        assert!(p.heads[&0].down);
    }

    #[test]
    fn a_live_run_keeps_its_last_three_steps() {
        let items: Vec<ChatItem> = (0..6)
            .map(|i| shell(&format!("s{i}"), (i < 5).then_some("ok")))
            .collect();
        let p = plan_steps(&items, true, &HashSet::new(), "/p", "/h");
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
        let p = plan_steps(&items, false, &HashSet::new(), "/p", "/h");
        assert_eq!(p.heads[&0].ms, 2_500);
        assert_eq!(
            (p.rows[0].dir.as_str(), p.rows[1].dir.as_str()),
            ("web", "")
        );
        let short = vec![timed("a", "ls", 500), timed("b", "ls", 500), say("c", "x")];
        assert_eq!(
            plan_steps(&short, false, &HashSet::new(), "/p", "/h").heads[&0].ms,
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
        let p = plan_steps(&items, false, &HashSet::new(), "/p", "/h");
        assert_eq!(p.heads[&0].failed, "1 failed");
    }
}
