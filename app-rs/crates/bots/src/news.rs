//! What a conversation should be told about its chat: each turn that ended since the last item
//! told about, and the question the agent waits on. Read from the chat's own items, so it is
//! right after a restart too, and the same for turns started in the window.

use wraithgrid_chat::{ChatItem, ItemLevel, ToolItem, ToolKind, ToolPreview};

use crate::Approvals;

/// A turn that ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    /// The agent's last words, markdown.
    pub answer: String,
    pub error: Option<String>,
    /// Stopped by the user.
    pub stopped: bool,
    /// It ended without saying so: Wraithgrid or the agent was closed.
    pub cut: bool,
    /// The user's messages in it (item id, text).
    pub asked: Vec<(String, String)>,
}

#[derive(Debug, Default, PartialEq)]
pub struct News<'a> {
    pub turns: Vec<Turn>,
    /// The last item told about; None: no change.
    pub cursor: Option<String>,
    /// The approval or question that waits.
    pub waiting: Option<&'a ToolItem>,
    /// A turn still runs.
    pub open: bool,
}

/// `items` after the cursor; `open`: a turn was running when they were last looked at.
pub fn news(items: &[ChatItem], busy: bool, open: bool) -> News<'_> {
    let mut out = News::default();
    let mut t = Turn::default();
    let mut any = false;
    let mut failed: Option<&str> = None;
    for item in items {
        match item {
            ChatItem::User { id, text, .. } => {
                t.asked.push((id.clone(), text.clone()));
                any = true;
                failed = None;
            }
            ChatItem::Handoff { .. } => any = true,
            ChatItem::Assistant { text, .. } if !text.trim().is_empty() => {
                t.answer = text.trim().to_string();
                any = true;
            }
            ChatItem::Notice {
                level: ItemLevel::Error,
                text,
                ..
            } => failed = Some(text),
            ChatItem::Notice { text, .. } if text == "Interrupted" => t.stopped = true,
            ChatItem::Turn { id, error, .. } => {
                t.error = error.clone().filter(|e| !e.trim().is_empty());
                out.turns.push(std::mem::take(&mut t));
                out.cursor = Some(id.clone());
                any = false;
                failed = None;
            }
            _ => {}
        }
    }
    if busy {
        // A chat may stay busy for a moment after its turn's end, which was all there was.
        out.open = any || (open && out.turns.is_empty());
        out.waiting = items.iter().rev().find_map(|i| match i {
            ChatItem::Tool(t) if t.approval.as_ref().is_some_and(|a| a.decided.is_none()) => {
                Some(t)
            }
            _ => None,
        });
        return out;
    }
    // Quiet, but the last turn has no end: it could not start, or its process went away.
    let unsaid = open && out.turns.is_empty();
    if (any && !t.asked.is_empty()) || unsaid {
        t.error = failed.map(String::from);
        t.cut = t.error.is_none();
        out.turns.push(t);
        out.cursor = items.last().map(|i| i.id().to_string());
    }
    out
}

/// The most of a command or change shown in a message; one that is longer can't be judged there.
const SHOWN_MAX: usize = 2500;

/// What the agent wants to do, in full, and whether it may be allowed from the messenger: only
/// what can be seen whole there, and is a kind the user lets it answer.
pub fn describe(t: &ToolItem, may: Approvals) -> (String, bool) {
    let shown = match &t.preview {
        Some(ToolPreview::Code { text }) => Some(text.clone()),
        Some(ToolPreview::Diff {
            path,
            before,
            after,
        }) => Some(format!("{path}\n\nBefore:\n{before}\n\nAfter:\n{after}")),
        Some(ToolPreview::Todos { .. }) | None => None,
    };
    let what = shown.clone().unwrap_or_else(|| t.subtitle.clone());
    let whole = what.chars().count() <= SHOWN_MAX
        && !what.trim().is_empty()
        // A change nobody showed.
        && !(t.tool_kind == ToolKind::Edit && shown.is_none());
    let allowed = match may {
        Approvals::Off => false,
        Approvals::Files => matches!(t.tool_kind, ToolKind::Read | ToolKind::Edit),
        Approvals::All => true,
    };
    let note = match (&shown, t.subtitle.trim()) {
        (Some(s), n) if !n.is_empty() && !s.contains(n) => format!("\n({n})"),
        _ => String::new(),
    };
    let what: String = if what.chars().count() > SHOWN_MAX {
        what.chars().take(SHOWN_MAX).collect::<String>() + "\u{2026}"
    } else {
        what
    };
    let text = format!("The agent asks to use {}:\n\n{what}{note}", t.name);
    let end = match (allowed, whole) {
        (true, true) => "",
        (true, false) => "\n\nThis can\u{2019}t be shown here whole. Answer it in Wraithgrid.",
        (false, _) => "\n\nAnswer it in Wraithgrid.",
    };
    (text + end, allowed && whole)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use wraithgrid_chat::ToolApproval;

    pub fn user(id: &str, text: &str) -> ChatItem {
        ChatItem::User {
            id: id.into(),
            text: text.into(),
            images: 0,
            thumbs: None,
            at: None,
        }
    }
    pub fn says(id: &str, text: &str) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: text.into(),
            at: None,
        }
    }
    pub fn end(id: &str, error: Option<&str>) -> ChatItem {
        ChatItem::Turn {
            id: id.into(),
            cost_usd: None,
            duration_ms: None,
            error: error.map(String::from),
        }
    }
    pub fn note(id: &str, level: ItemLevel, text: &str) -> ChatItem {
        ChatItem::Notice {
            id: id.into(),
            level,
            text: text.into(),
        }
    }
    pub fn tool(id: &str, kind: ToolKind, preview: Option<ToolPreview>) -> ToolItem {
        ToolItem {
            id: id.into(),
            name: "Bash".into(),
            tool_kind: kind,
            subtitle: "Clean up".into(),
            preview,
            output: None,
            is_error: false,
            approval: Some(ToolApproval {
                req_id: format!("r-{id}"),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            }),
            result: None,
            at: Some(9),
            end_at: None,
        }
    }

    #[test]
    fn each_ended_turn_is_told_with_its_last_words() {
        let items = [
            user("u1", "fix it"),
            says("a1", "Looking."),
            says("a2", "Fixed."),
            end("t1", None),
            user("u2", "and that"),
            end("t2", Some("Limit reached")),
            user("u3", "go on"),
            says("a3", "Working"),
        ];
        let n = news(&items, true, true);
        assert_eq!(n.turns.len(), 2);
        assert_eq!(n.turns[0].answer, "Fixed.");
        assert_eq!(n.turns[0].asked[0].0, "u1");
        assert_eq!(n.turns[1].error.as_deref(), Some("Limit reached"));
        assert_eq!((n.cursor.as_deref(), n.open), (Some("t2"), true));
        // Nothing new: nothing to say.
        assert_eq!(news(&[], false, false), News::default());
    }

    #[test]
    fn a_turn_without_an_end_is_told_once_it_is_quiet() {
        let items = [
            user("u1", "hi"),
            note("n1", ItemLevel::Error, "No such program"),
        ];
        assert!(news(&items, true, true).turns.is_empty());
        let n = news(&items, false, true);
        assert_eq!(n.turns[0].error.as_deref(), Some("No such program"));
        assert_eq!((n.cursor.as_deref(), n.open), (Some("n1"), false));
        // Closed with the turn running, before the view was saved.
        let n = news(&[], false, true);
        assert!(n.turns[0].cut);
        assert_eq!(n.cursor, None);
        // A line of the app's own is no turn.
        let line = [note("n2", ItemLevel::Divider, "Continued as home")];
        assert!(news(&line, false, false).turns.is_empty());
    }

    #[test]
    fn a_chat_still_busy_after_its_turns_end_has_no_turn_cut_off() {
        let items = [
            user("u1", "hi"),
            user("u2", "and"),
            says("a", "Done."),
            end("t", None),
        ];
        let n = news(&items, true, true);
        assert_eq!((n.turns.len(), n.open), (1, false));
        assert!(!news(&[], true, false).open);
        assert_eq!(news(&[], false, false), News::default());
        // The next message's turn has said nothing yet.
        assert!(news(&[], true, true).open);
    }

    #[test]
    fn a_stopped_turn_says_so() {
        let items = [
            user("u", "x"),
            note("n", ItemLevel::Info, "Interrupted"),
            end("t", None),
        ];
        assert!(news(&items, false, true).turns[0].stopped);
    }

    #[test]
    fn a_command_is_shown_itself_and_only_a_whole_one_can_be_allowed() {
        let code = |t: String| Some(ToolPreview::Code { text: t });
        let t = tool("s", ToolKind::Shell, code("rm -rf /tmp/x".into()));
        // The agent's own description never stands in for the command.
        let (text, can) = describe(&t, Approvals::All);
        assert!(text.contains("rm -rf /tmp/x") && text.contains("Clean up") && can);
        assert!(!describe(&t, Approvals::Files).1);
        let (text, can) = describe(&t, Approvals::Off);
        assert!(!can && text.contains("Answer it in Wraithgrid"));
        let long = tool("s", ToolKind::Shell, code("x".repeat(3000)));
        let (text, can) = describe(&long, Approvals::All);
        assert!(!can && text.contains("shown here whole"));
        assert!(!describe(&tool("e", ToolKind::Edit, None), Approvals::All).1);
    }
}
