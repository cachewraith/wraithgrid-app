//! A coordinated team's tasks on the project page (#282), under its agents: the run's goal, how
//! the coordinator is doing, and a plain row per task with its state. A row shows its agent's
//! chat; a done one offers to merge its branch, which the user confirms.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::t;
use wraithgrid_team::{Board, End, State, Task};

use crate::a11y::A11y as _;
use crate::page::{btn, pal, section_head, z, Btn};
use crate::team_section::{TeamEvent, TeamSection};

/// Whether this row offers its branch: the last done task of an agent that has nothing left to
/// do (its chat is still, `still`), not merged since.
fn can_merge(b: &Board, t: &Task, still: bool) -> bool {
    let its = || b.tasks.iter().filter(|x| x.agent == t.agent);
    let last = its().rfind(|x| x.state == State::Done);
    let at_work = |x: &Task| matches!(x.state, State::Working | State::NeedsYou | State::Answered);
    let merged = |w: &str| b.merged.iter().any(|(m, _)| m == w);
    still
        && last.is_some_and(|l| l.id == t.id)
        && !its().any(at_work)
        && b.worker(&t.agent).is_some_and(|w| !merged(&w.branch))
}

/// What stands under a task's title.
fn note_of(b: &Board, t: &Task) -> String {
    let branch = b.worker(&t.agent).map_or("", |w| w.branch.as_str());
    match t.state {
        State::Waiting => b.waits_for(t),
        State::Answered => t!(
            "{coordinator_role} checks the answer",
            coordinator_role = b.coordinator_role
        ),
        State::Done => (b.merged.iter())
            .find(|(m, _)| m == branch)
            .map_or(t!("on {branch}", branch = branch), |(_, line)| {
                t!("{line} from {branch}", line = line, branch = branch)
            }),
        _ => t.note.replace('\n', " "),
    }
}

/// How the run as a whole is doing, and whether that is the user's to look at.
fn run_line(b: &Board) -> (String, bool) {
    let who = &b.coordinator_role;
    match b.ended {
        Some(End::Finished) => (t!("Finished").into(), false),
        Some(End::Stopped) => (t!("Stopped").into(), false),
        Some(End::NoCoordinator) => (t!("Ended: {who}'s chat was closed", who = who), false),
        Some(End::Quit) => (t!("Ended: Wraithgrid was closed").into(), false),
        None if !b.trouble.is_empty() => (format!("{who}: {}", b.trouble), true),
        None if b.tasks.is_empty() => (t!("{who} is planning", who = who), false),
        None => (t!("{who} coordinates", who = who), false),
    }
}

/// `still`: whether the chat with this stable id has no turn going; None: it isn't open.
pub fn tasks_view(
    ws: &str,
    b: &Board,
    still: impl Fn(&str) -> Option<bool>,
    tight: bool,
    cx: &mut Context<TeamSection>,
) -> AnyElement {
    let p = pal(cx);
    let theme = cx.theme().clone();
    let small = |t: String| {
        div()
            .min_w(px(0.))
            .truncate()
            .text_size(z(12.))
            .text_color(p.fa)
            .child(t)
    };
    let rows: Vec<AnyElement> = (b.tasks.iter())
        .map(|t| {
            let w = b.worker(&t.agent);
            let role = w.map_or(String::new(), |w| w.role.clone());
            let chat = w.and_then(|w| w.chat.clone());
            let quiet = chat.as_deref().and_then(&still);
            let chat = chat.filter(|_| quiet.is_some());
            let merge = w
                .filter(|_| can_merge(b, t, quiet.unwrap_or(true)))
                .map(|w| (ws.to_string(), w.branch.clone()));
            let tone = match t.state {
                State::NeedsYou => theme.warning,
                State::Working | State::Answered => theme.success,
                State::Failed => theme.danger,
                State::Waiting | State::Done => theme.muted_foreground,
            };
            let note = note_of(b, t);
            let whole = t.note.clone();
            let id = SharedString::from(format!("team-task-{}", t.id));
            div()
                .id(id.clone())
                .when(chat.is_some(), |d| {
                    d.child(crate::motion::glow(None, p.fill, px(0.)))
                })
                .a11y_button(format!("{} {}, {}", t.id, t.title, t.state.shown()))
                .min_h(z(40.))
                .py(z(5.))
                .flex()
                .items_center()
                .gap(z(if tight { 8. } else { 12. }))
                .border_b_1()
                .border_color(p.hair)
                .child(
                    div()
                        .w(z(26.))
                        .flex_none()
                        .font_family(crate::terminal::mono(cx))
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .child(t.id.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(t.title.clone()))
                        .when(!note.is_empty(), |d| d.child(small(note))),
                )
                .when_some(merge, |d, (ws, branch)| {
                    let id = format!("{id}-merge");
                    d.child(
                        btn(
                            SharedString::from(id),
                            t!("Merge…"),
                            None,
                            Btn::Ghost,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(TeamEvent::Merge(ws.clone(), branch.clone()));
                        })),
                    )
                })
                .when(!tight, |d| {
                    d.child(div().w(z(120.)).flex_none().child(small(role)))
                })
                .child(
                    div()
                        .w(z(70.))
                        .pr(z(8.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .text_size(z(12.))
                        .text_color(tone)
                        .child(t.state.shown()),
                )
                .when(t.state == State::Failed && !whole.is_empty(), |d| {
                    d.tooltip(move |window, cx| {
                        crate::tooltip::tip(whole.clone()).build(window, cx)
                    })
                })
                .when_some(chat, |d, chat| {
                    d.cursor_pointer().on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(TeamEvent::Reveal(chat.clone()))),
                    )
                })
                .into_any_element()
        })
        .collect();
    let (line, look) = run_line(b);
    let lead = b.coordinator.clone();
    let open = still(&lead).map(|_| {
        btn(
            "team-lead",
            t!(
                "Open {coordinator_role}'s chat",
                coordinator_role = b.coordinator_role
            ),
            None,
            Btn::Ghost,
            true,
            true,
            cx,
        )
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(TeamEvent::Reveal(lead.clone()))))
        .into_any_element()
    });
    let goal = b.goal.split_whitespace().collect::<Vec<_>>().join(" ");
    div()
        .id("team-tasks")
        .mt(z(18.))
        .flex()
        .flex_col()
        .child(section_head(t!("Tasks"), Some(b.summary()), open, cx))
        .child(
            div()
                .pb(z(8.))
                .pt(z(8.))
                .flex()
                .flex_col()
                .gap(z(2.))
                .text_size(z(13.))
                .child(div().truncate().text_color(p.mu).child(goal))
                .child(
                    div()
                        .id("team-run-line")
                        .text_size(z(12.))
                        .text_color(if look { theme.warning } else { p.fa })
                        .child(line),
                ),
        )
        .child(div().flex().flex_col().children(rows))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wraithgrid_team::{Board, End};

    use super::{can_merge, note_of, run_line};

    fn board(states: [&str; 3]) -> Board {
        let task = |id: &str, agent: &str, state: &str, after: &[&str]| {
            json!({ "id": id, "agent": agent, "title": id, "after": after, "state": state,
                    "note": "", "answer": "", "text": "", "next": "", "begun": true,
                    "byItself": false })
        };
        serde_json::from_value(json!({
            "coordinatorRole": "Lead",
            "workers": [{ "agent": "a", "role": "A", "branch": "team/a" },
                        { "agent": "b", "role": "B", "branch": "team/b" }],
            "tasks": [task("t1", "a", states[0], &[]), task("t2", "a", states[1], &[]),
                      task("t3", "b", states[2], &["t1"])],
        }))
        .unwrap()
    }

    #[test]
    fn a_branch_is_offered_once_when_its_agent_is_through() {
        let offers = |b: &Board| -> Vec<String> {
            let can = b.tasks.iter().filter(|t| can_merge(b, t, true));
            can.map(|t| t.id.clone()).collect()
        };
        let mut b = board(["done", "done", "done"]);
        assert_eq!(offers(&b), ["t2", "t3"]);
        assert!(!can_merge(&b, &b.tasks[1], false));
        b.merged("team/a", "Merged into main".into());
        assert_eq!(offers(&b), ["t3"]);
        assert_eq!(note_of(&b, &b.tasks[1]), "Merged into main from team/a");
        assert!(offers(&board(["done", "answered", "failed"])).is_empty());
    }

    #[test]
    fn says_what_a_task_waits_for_and_how_the_run_goes() {
        let mut b = board(["working", "waiting", "waiting"]);
        assert_eq!(note_of(&b, &b.tasks[2]), "after t1");
        assert_eq!(run_line(&b), ("Lead coordinates".into(), false));
        b.trouble = "at its limit".into();
        assert_eq!(run_line(&b), ("Lead: at its limit".into(), true));
        b.end(End::Stopped);
        assert_eq!(run_line(&b), ("Stopped".into(), false));
    }
}
