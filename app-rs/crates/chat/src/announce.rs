//! What a screen reader hears from a chat (#240; 2.16 `lib/chat-announce.ts`, Settings →
//! "Screen readers hear", `announce`): the view puts these words in a live region. Pure, so
//! the rules are tested without a window.

use crate::present::{step_text, tool_verb};
use crate::thread::ChatItem;

/// How much of a finished answer is read out.
pub const ANSWER_CHARS: usize = 200;

/// The `announce` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Announce {
    /// Working, Done, Needs approval.
    Status,
    /// Also each answer once it is finished (its first 200 characters, as plain text).
    Messages,
    /// Also each step as it starts ("Ran npm test").
    Everything,
}

impl Announce {
    /// The option's saved value; anything else is the default (`status`).
    pub fn parse(s: &str) -> Announce {
        match s {
            "messages" => Announce::Messages,
            "everything" => Announce::Everything,
            _ => Announce::Status,
        }
    }
}

/// A chat's state as far as reading out goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChatState {
    pub busy: bool,
    /// A tool waits for an approval or a question for its answer.
    pub asking: bool,
}

/// Where the last look stopped: before every item, or after the one with this id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Since {
    Start,
    After(String),
}

impl Since {
    /// Only what comes after now is said: after the last item there is.
    pub fn now(items: &[ChatItem]) -> Since {
        items
            .last()
            .map_or(Since::Start, |i| Since::After(i.id().to_string()))
    }

    /// The first item not yet done with; an item no longer there (rewound away): none.
    fn index(&self, items: &[ChatItem]) -> usize {
        match self {
            Since::Start => 0,
            Since::After(id) => items
                .iter()
                .rposition(|i| i.id() == id)
                .map_or(items.len(), |i| i + 1),
        }
    }
}

/// What changed between two looks at a chat, as words. `speak` turns an answer's markdown into
/// plain text of at most that many characters (Read aloud's `speakable_text`).
#[allow(clippy::too_many_arguments)]
pub fn heard(
    before: ChatState,
    after: ChatState,
    items: &[ChatItem],
    since: &Since,
    mode: Announce,
    cwd: &str,
    home: &str,
    speak: &dyn Fn(&str, usize) -> String,
) -> (Vec<String>, Since) {
    let mut say = Vec::new();
    if after.asking && !before.asking {
        say.push("Needs approval".to_string());
    }
    if after.busy && !before.busy {
        say.push("Working".to_string());
    }
    let mut next = since.index(items);
    if mode == Announce::Status {
        next = items.len();
    } else {
        for (i, it) in items.iter().enumerate().skip(next) {
            match it {
                ChatItem::Assistant { text, .. } => {
                    // Still being written: said once it is done.
                    if after.busy && i + 1 == items.len() {
                        break;
                    }
                    let text: String = speak(text, ANSWER_CHARS * 2)
                        .chars()
                        .take(ANSWER_CHARS)
                        .collect();
                    let text = text.trim();
                    if !text.is_empty() {
                        say.push(text.to_string());
                    }
                }
                ChatItem::Tool(t) if mode == Announce::Everything => {
                    let what = step_text(t, cwd, home).text;
                    let verb = tool_verb(t.tool_kind).unwrap_or("Used");
                    say.push(format!("{verb} {what}").trim().to_string());
                }
                _ => {}
            }
            next = i + 1;
        }
    }
    if before.busy && !after.busy {
        say.push("Done".to_string());
    }
    let since = match next.checked_sub(1).and_then(|i| items.get(i)) {
        Some(it) => Since::After(it.id().to_string()),
        None => Since::Start,
    };
    (say, since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::ToolItem;
    use crate::types::ToolKind;

    fn answer(id: &str, text: &str) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: text.into(),
            at: None,
        }
    }

    fn tool(id: &str, kind: ToolKind, subtitle: &str) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: id.into(),
            name: "Bash".into(),
            tool_kind: kind,
            subtitle: subtitle.into(),
            preview: None,
            output: None,
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        })
    }

    fn plain(md: &str, max: usize) -> String {
        md.replace('*', "").chars().take(max).collect()
    }

    const IDLE: ChatState = ChatState {
        busy: false,
        asking: false,
    };
    const BUSY: ChatState = ChatState {
        busy: true,
        asking: false,
    };
    const ASKING: ChatState = ChatState {
        busy: true,
        asking: true,
    };

    fn run(
        before: ChatState,
        after: ChatState,
        items: &[ChatItem],
        since: &Since,
        mode: Announce,
    ) -> (Vec<String>, Since) {
        heard(before, after, items, since, mode, "/p", "/home/u", &plain)
    }

    #[test]
    fn the_state_alone_by_default() {
        assert_eq!(Announce::parse(""), Announce::Status);
        assert_eq!(Announce::parse("everything"), Announce::Everything);
        let items = vec![answer("a", "Hello there")];
        let (say, since) = run(IDLE, BUSY, &items, &Since::Start, Announce::Status);
        assert_eq!(say, ["Working"]);
        assert_eq!(since, Since::After("a".into()));
        let (say, _) = run(BUSY, ASKING, &items, &since, Announce::Status);
        assert_eq!(say, ["Needs approval"]);
        let (say, _) = run(ASKING, IDLE, &items, &since, Announce::Status);
        assert_eq!(say, ["Done"]);
        // Nothing changed: nothing said.
        let (say, _) = run(IDLE, IDLE, &items, &since, Announce::Status);
        assert!(say.is_empty());
    }

    #[test]
    fn answers_once_finished_with_their_start_as_plain_text() {
        let mut items = vec![answer("a", "**Half** an ans")];
        // Still being written: waits.
        let (say, since) = run(IDLE, BUSY, &items, &Since::Start, Announce::Messages);
        assert_eq!(say, ["Working"]);
        assert_eq!(since, Since::Start);
        items[0] = answer("a", &format!("**Done** {}", "x".repeat(300)));
        let (say, since) = run(BUSY, IDLE, &items, &since, Announce::Messages);
        assert_eq!(say.len(), 2);
        assert!(say[0].starts_with("Done x"));
        assert_eq!(say[0].chars().count(), ANSWER_CHARS);
        assert_eq!(say[1], "Done");
        // Said once.
        let (say, _) = run(IDLE, IDLE, &items, &since, Announce::Messages);
        assert!(say.is_empty());
    }

    #[test]
    fn everything_says_each_step() {
        let items = vec![
            tool("t1", ToolKind::Shell, "npm test"),
            tool("t2", ToolKind::Read, "/p/src/a.rs"),
            tool("t3", ToolKind::Other, "thing"),
            answer("a", "more"),
        ];
        let (say, since) = run(BUSY, BUSY, &items, &Since::Start, Announce::Everything);
        assert_eq!(say, ["Ran npm test", "Read src/a.rs", "Used Bash thing"]);
        assert_eq!(since, Since::After("t3".into()));
        // Messages mode lets steps go quietly.
        let (say, _) = run(BUSY, BUSY, &items, &Since::Start, Announce::Messages);
        assert!(say.is_empty());
    }

    #[test]
    fn only_what_came_after_the_view_opened() {
        let items = vec![answer("old", "Earlier answer")];
        let since = Since::now(&items);
        let (say, _) = run(IDLE, IDLE, &items, &since, Announce::Messages);
        assert!(say.is_empty());
        // Rewound away: its place is gone, nothing old is said again.
        let (say, _) = run(
            IDLE,
            IDLE,
            &[answer("x", "other")],
            &Since::After("gone".into()),
            Announce::Messages,
        );
        assert!(say.is_empty());
        assert_eq!(Since::now(&[]), Since::Start);
    }
}
