//! A conversation as `wraithgrid read <chat>` prints it (#283): who said what, and the tool
//! steps before each answer. Bounded, because it travels in one frame of the host's socket and
//! a frame over the limit would drop the window's connection.

use serde::Serialize;

use crate::thread::{ChatItem, ItemLevel, ToolItem};
use crate::types::{take_chars, ApprovalDecision, CHAT_TEXT_MAX};

/// Messages one read gives at most.
pub const SAID_MAX: usize = 200;
/// The whole answer as JSON, well under the socket's 4 MB frame.
const BYTES_MAX: usize = 1_500_000;
const OUTPUT_MAX: usize = 4_000;
const WHAT_MAX: usize = 1_000;
/// Steps kept for a message that is too large even alone.
const STEPS_MIN: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Said {
    /// `user`, `assistant`, `error` (a turn that failed), or `handoff` (what a chat continued
    /// from another CLI was told).
    pub role: &'static str,
    pub text: String,
    /// When it was sent or began (ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
}

/// A tool the agent used on its way to an answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub tool: String,
    /// The command, file or query.
    pub what: String,
    /// `running`, `waiting` (for the user), `done`, `failed` or `denied`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

fn step(t: &ToolItem) -> Step {
    let decided = t.approval.as_ref().map(|a| a.decided);
    let status = match (&t.output, decided) {
        (_, Some(None)) => "waiting",
        (_, Some(Some(ApprovalDecision::Deny))) => "denied",
        (None, _) => "running",
        (Some(_), _) if t.is_error => "failed",
        (Some(_), _) => "done",
    };
    Step {
        tool: t.name.clone(),
        what: take_chars(&t.subtitle, WHAT_MAX).to_string(),
        status,
        output: (t.output.as_deref())
            .filter(|o| !o.is_empty())
            .map(|o| take_chars(o, OUTPUT_MAX).to_string()),
    }
}

/// The last `last` messages. With `steps`, tool steps go with the answer they led to; steps no
/// answer followed yet are a message without text. Thinking and the app's own lines are left out.
pub fn said(items: &[ChatItem], last: usize, steps: bool) -> Vec<Said> {
    let mut out: Vec<Said> = Vec::new();
    let mut pending: Vec<Step> = Vec::new();
    let mut push = |role, text: &str, at, pending: &mut Vec<Step>| {
        out.push(Said {
            role,
            text: take_chars(text, CHAT_TEXT_MAX).to_string(),
            at,
            steps: std::mem::take(pending),
        })
    };
    let mut failed: Option<&str> = None;
    for item in items {
        let error = match item {
            ChatItem::Notice {
                level: ItemLevel::Error,
                text,
                ..
            } => Some(text.as_str()),
            ChatItem::Turn { error, .. } => error.as_deref(),
            _ => None,
        };
        match item {
            ChatItem::Tool(t) if steps => pending.push(step(t)),
            ChatItem::Assistant { text, at, .. } if !text.trim().is_empty() => {
                push("assistant", text, *at, &mut pending)
            }
            ChatItem::User { text, at, .. } => {
                if !pending.is_empty() {
                    push("assistant", "", None, &mut pending);
                }
                push("user", text, *at, &mut pending);
                failed = None;
            }
            ChatItem::Handoff { text, .. } => push("handoff", text, None, &mut pending),
            _ => {}
        }
        // The same failure often shows as a notice and in the turn's footer.
        if let Some(e) = error.filter(|e| !e.trim().is_empty() && failed != Some(e)) {
            if !pending.is_empty() {
                push("assistant", "", None, &mut pending);
            }
            push("error", e, None, &mut pending);
            failed = Some(e);
        }
    }
    if !pending.is_empty() {
        push("assistant", "", None, &mut pending);
    }
    let from = out.len().saturating_sub(last.min(SAID_MAX));
    fit(out.split_off(from), BYTES_MAX)
}

/// Drops the oldest messages until the rest fits in `max` bytes of JSON; one message that is
/// too large alone loses its steps' output, then its oldest steps.
fn fit(mut list: Vec<Said>, max: usize) -> Vec<Said> {
    let sizes: Vec<usize> = list
        .iter()
        .map(|m| serde_json::to_string(m).map_or(0, |s| s.len() + 1))
        .collect();
    let mut total: usize = sizes.iter().sum();
    let mut drop = 0;
    while total > max && drop + 1 < list.len() {
        total -= sizes[drop];
        drop += 1;
    }
    list.drain(..drop);
    if total > max {
        if let Some(m) = list.first_mut() {
            m.steps.iter_mut().for_each(|s| s.output = None);
            let from = m.steps.len().saturating_sub(STEPS_MIN);
            m.steps.drain(..from);
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::ToolApproval;
    use crate::types::ToolKind;

    fn user(text: &str) -> ChatItem {
        ChatItem::User {
            id: "u".into(),
            text: text.into(),
            images: 0,
            thumbs: None,
            at: Some(5),
        }
    }
    fn answer(text: &str) -> ChatItem {
        ChatItem::Assistant {
            id: "a".into(),
            text: text.into(),
            at: None,
        }
    }
    fn tool(output: Option<&str>, asked: Option<Option<ApprovalDecision>>) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: "t".into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: "ls".into(),
            preview: None,
            output: output.map(Into::into),
            is_error: false,
            approval: asked.map(|decided| ToolApproval {
                req_id: "r".into(),
                can_always: false,
                decided,
                questions: None,
                answers: None,
            }),
            result: None,
            at: None,
            end_at: None,
        })
    }
    fn failed(text: &str) -> ChatItem {
        ChatItem::Turn {
            id: "f".into(),
            cost_usd: None,
            duration_ms: None,
            error: Some(text.into()),
        }
    }
    fn short(list: &[Said]) -> Vec<(&str, &str, usize)> {
        list.iter()
            .map(|m| (m.role, m.text.as_str(), m.steps.len()))
            .collect()
    }

    #[test]
    fn steps_go_with_the_answer_they_led_to() {
        let items = [
            user("hi"),
            tool(Some("a.rs"), None),
            answer("One file."),
            user("push"),
            tool(None, Some(None)),
        ];
        let list = said(&items, 10, true);
        assert_eq!(
            short(&list),
            [
                ("user", "hi", 0),
                ("assistant", "One file.", 1),
                ("user", "push", 0),
                ("assistant", "", 1)
            ]
        );
        assert_eq!(list[1].steps[0].output.as_deref(), Some("a.rs"));
        assert_eq!(list[1].steps[0].status, "done");
        assert_eq!(list[3].steps[0].status, "waiting");
        assert_eq!(list[0].at, Some(5));
        // Without steps nothing is empty, and the last one is the last text.
        assert_eq!(short(&said(&items, 1, false)), [("user", "push", 0)]);
    }

    #[test]
    fn a_failed_turn_is_the_last_message_once() {
        let notice = ChatItem::Notice {
            id: "n".into(),
            level: ItemLevel::Error,
            text: "Limit reached".into(),
        };
        let divider = ChatItem::Notice {
            id: "d".into(),
            level: ItemLevel::Divider,
            text: "Continued as home".into(),
        };
        let items = [
            user("a"),
            answer("old"),
            user("b"),
            notice,
            failed("Limit reached"),
            divider,
        ];
        assert_eq!(
            short(&said(&items, 2, false)),
            [("user", "b", 0), ("error", "Limit reached", 0)]
        );
    }

    #[test]
    fn denied_and_running_steps_say_so() {
        let s = |i: &ChatItem| match i {
            ChatItem::Tool(t) => step(t).status,
            _ => unreachable!(),
        };
        assert_eq!(s(&tool(None, None)), "running");
        assert_eq!(
            s(&tool(Some("no"), Some(Some(ApprovalDecision::Deny)))),
            "denied"
        );
    }

    #[test]
    fn a_long_chat_keeps_the_newest_that_fit() {
        let list: Vec<Said> = (0..10)
            .map(|i| Said {
                role: "user",
                text: format!("{i}{}", "x".repeat(100)),
                at: None,
                steps: vec![],
            })
            .collect();
        let kept = fit(list, 300);
        assert_eq!(kept.len(), 2);
        assert!(kept[1].text.starts_with('9'));
        let one = Said {
            role: "assistant",
            text: "end".into(),
            at: None,
            steps: vec![
                Step {
                    tool: "Bash".into(),
                    what: "x".into(),
                    status: "done",
                    output: Some("y".repeat(1000)),
                };
                60
            ],
        };
        let kept = fit(vec![one], 5000);
        assert_eq!(kept[0].steps.len(), STEPS_MIN);
        assert_eq!(kept[0].steps[0].output, None);
    }
}
