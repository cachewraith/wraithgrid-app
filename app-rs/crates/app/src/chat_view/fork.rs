//! Fork a chat from a reply, and side chats (#196, `lib/fork.ts`, `buildRewindSeed`): both start
//! a new session that knows the conversation so far through a text seed, sent ahead of their
//! first message and kept in the saved view until then. Which items go, and their words. Pure,
//! except the seed's place in the view.

use super::ChatView;
use wraithgrid_chat::{ApprovalDecision, ChatItem};
use wraithgrid_i18n::t;

pub const FORK_SEED_HEADER: &str = "Earlier in this conversation (this chat was copied from another one to carry on from here; files were not changed):\n\n";

pub const SIDE_SEED_HEADER: &str = "The main conversation so far (you are answering a side question about it in a separate chat; keep the answer short and change no files unless asked):\n\n";

/// The seed's size caps (`buildHandoff`'s defaults).
const SEED_CHARS: usize = 20_000;
const SEED_MESSAGES: usize = 60;

/// The items a fork carries: the conversation up to and including assistant reply `reply`, or
/// all of it for None. None when that reply is not in the chat (any more).
pub fn fork_items(items: &[ChatItem], reply: Option<&str>) -> Option<Vec<ChatItem>> {
    match reply {
        None => (!items.is_empty()).then(|| items.to_vec()),
        Some(id) => items
            .iter()
            .position(|it| matches!(it, ChatItem::Assistant { id: i, .. } if i == id))
            .map(|at| items[..=at].to_vec()),
    }
}

/// Whether anything was said yet (a fork needs a message to carry on from).
pub fn has_message(items: &[ChatItem]) -> bool {
    items
        .iter()
        .any(|it| matches!(it, ChatItem::User { .. } | ChatItem::Handoff { .. }))
}

/// The forked view's items: an approval still waiting is denied there.
pub fn settle_approvals(items: Vec<ChatItem>) -> Vec<ChatItem> {
    items
        .into_iter()
        .map(|it| match it {
            ChatItem::Tool(mut t) => {
                if let Some(a) = t.approval.as_mut().filter(|a| a.decided.is_none()) {
                    a.decided = Some(ApprovalDecision::Deny);
                }
                ChatItem::Tool(t)
            }
            other => other,
        })
        .collect()
}

/// The messages so far as text under `header` (`buildRewindSeed`): user and assistant text,
/// a handoff as the message it was, newest kept under the caps. '' when nothing was said.
pub fn seed(items: &[ChatItem], header: &str) -> String {
    let mut remaining = SEED_CHARS.saturating_sub(header.chars().count());
    let mut parts: Vec<String> = Vec::new();
    for item in items.iter().rev() {
        if parts.len() >= SEED_MESSAGES {
            break;
        }
        let (kind, text) = match item {
            ChatItem::User { text, .. } | ChatItem::Handoff { text, .. } => ("user", text),
            ChatItem::Assistant { text, .. } => ("assistant", text),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        let prefix = format!("{kind}: ");
        let gap = if parts.is_empty() { 0 } else { 2 };
        if remaining <= prefix.len() + gap {
            break;
        }
        let available = remaining - prefix.len() - gap;
        let len = text.chars().count();
        let kept: String = if len > available {
            text.chars().skip(len - available).collect()
        } else {
            text.clone()
        };
        let cut = kept.chars().count() != len;
        remaining -= prefix.len() + kept.chars().count() + gap;
        parts.insert(0, format!("{prefix}{kept}"));
        if cut {
            break;
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("{header}{}", parts.join("\n\n"))
        .chars()
        .take(SEED_CHARS)
        .collect()
}

/// What the new session hears first: the seed, then what was typed (`withSeed`).
pub fn with_seed(seed: &str, text: &str) -> String {
    format!("{seed}\n\nMy next message:\n\n{text}")
}

const TITLE_MAX: usize = 128;
const FORK_MARK: &str = " (fork)";

/// "<title> (fork)": a fork of a fork is marked once.
pub fn fork_title(title: &str) -> String {
    let t = title.trim();
    let base = t.strip_suffix(FORK_MARK).unwrap_or(t);
    let base = if base.is_empty() { "Chat" } else { base };
    let cut: String = base
        .chars()
        .take(TITLE_MAX - FORK_MARK.chars().count())
        .collect();
    format!("{cut}{FORK_MARK}")
}

/// The line across a fork's view where its own conversation begins.
pub fn fork_divider(title: &str, time: &str) -> String {
    let name = if title.chars().count() > 60 {
        format!("{}…", title.chars().take(57).collect::<String>())
    } else {
        title.to_string()
    };
    t!(
        "Forked from “{name}” · new session · {time}",
        name = name,
        time = time
    )
}

/// A saved view with its seed (`seed` in the view's JSON, as the Tauri app saves it).
pub fn with_seed_field(view: &str, seed: Option<&str>) -> String {
    let Some(seed) = seed else {
        return view.to_string();
    };
    match serde_json::from_str::<serde_json::Value>(view) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("seed".into(), seed.into());
            serde_json::Value::Object(m).to_string()
        }
        _ => view.to_string(),
    }
}

/// The seed a saved view still carries.
pub fn seed_field(view: Option<&str>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(view?).ok()?;
    v.get("seed")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl ChatView {
    /// The text the CLI gets for `text`: the seed first once, after which it is gone.
    pub(super) fn take_seed(&mut self, text: &str) -> String {
        match self.seed.take() {
            Some(seed) => with_seed(&seed, text),
            None => text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fork_divider, fork_items, fork_title, has_message, seed, seed_field, settle_approvals,
        with_seed_field, FORK_SEED_HEADER,
    };
    use wraithgrid_chat::{ApprovalDecision, ChatItem, ToolApproval, ToolItem, ToolKind};

    fn user(id: &str) -> ChatItem {
        ChatItem::User {
            id: id.into(),
            text: format!("q {id}"),
            images: 0,
            thumbs: None,
            at: None,
        }
    }
    fn agent(id: &str) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: format!("a {id}"),
            at: None,
        }
    }

    #[test]
    fn forks_up_to_a_reply_or_all() {
        let items = vec![user("u1"), agent("a1"), user("u2"), agent("a2")];
        assert_eq!(fork_items(&items, Some("a1")).unwrap().len(), 2);
        assert_eq!(fork_items(&items, None).unwrap().len(), 4);
        assert!(fork_items(&items, Some("gone")).is_none());
        assert!(fork_items(&items, Some("u1")).is_none());
        assert!(fork_items(&[], None).is_none());
        assert!(has_message(&items));
        assert!(!has_message(&[agent("a")]));
    }

    #[test]
    fn titles_and_divider() {
        assert_eq!(fork_title("Fix login"), "Fix login (fork)");
        assert_eq!(fork_title("Fix login (fork)"), "Fix login (fork)");
        assert_eq!(fork_title("  "), "Chat (fork)");
        assert_eq!(fork_title(&"x".repeat(200)).chars().count(), 128);
        assert_eq!(
            fork_divider("Fix login", "14:05"),
            "Forked from “Fix login” · new session · 14:05"
        );
        let long = "y".repeat(61);
        assert!(fork_divider(&long, "1").contains(&format!("{}…", "y".repeat(57))));
    }

    #[test]
    fn the_seed_carries_messages_under_its_header() {
        let s = seed(&[user("u1"), agent("a1")], FORK_SEED_HEADER);
        assert_eq!(
            s,
            format!("{FORK_SEED_HEADER}user: q u1\n\nassistant: a a1")
        );
        assert_eq!(seed(&[], FORK_SEED_HEADER), "");
        let handoff = ChatItem::Handoff {
            id: "h".into(),
            text: "from codex".into(),
            messages: 2,
            from_cli: "codex".into(),
            to_cli: "claude".into(),
            divider: String::new(),
        };
        assert!(seed(&[handoff], "H:").ends_with("user: from codex"));
    }

    #[test]
    fn waiting_approvals_are_denied_in_the_fork() {
        let tool = ChatItem::Tool(ToolItem {
            id: "t".into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: String::new(),
            preview: None,
            output: None,
            is_error: false,
            approval: Some(ToolApproval {
                req_id: "r".into(),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            }),
            result: None,
            at: None,
            end_at: None,
        });
        match &settle_approvals(vec![tool])[0] {
            ChatItem::Tool(t) => {
                assert_eq!(
                    t.approval.as_ref().unwrap().decided,
                    Some(ApprovalDecision::Deny)
                )
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_seed_rides_in_the_saved_view() {
        let v = with_seed_field(r#"{"v":1,"items":[]}"#, Some("S"));
        assert_eq!(seed_field(Some(&v)).as_deref(), Some("S"));
        assert_eq!(seed_field(Some(r#"{"v":1}"#)), None);
        assert_eq!(with_seed_field("{}", None), "{}");
    }
}
