//! What a saved view keeps besides the conversation, so another window goes on where this one
//! was (ADR 0006): the session's checkpoint with the parts of the thread that are otherwise
//! never saved (`live`), and the messages that had not gone to the CLI (`unsent`). An older
//! Wraithgrid ignores both.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hosted::Checkpoint;
use crate::session::TurnState;
use crate::thread::{ChatItem, ChatThread};
use crate::types::{
    ChatAccountInfo, ChatBackgroundTask, ChatCommand, ChatControls, ChatMode, DeniedAction,
};

/// A message the CLI has not got.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Unsent {
    /// It was on its way: its row in the conversation, which goes again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Where its images are saved (#206).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    /// Only the user sends it.
    pub held: bool,
}

/// The parts of a [`ChatThread`] that belong to a running CLI.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LiveThread {
    busy: bool,
    turn_started_at: Option<i64>,
    account: Option<ChatAccountInfo>,
    commands: Vec<ChatCommand>,
    terminal_only: Vec<String>,
    mode: Option<ChatMode>,
    background: Vec<ChatBackgroundTask>,
    controls: Option<ChatControls>,
    denied: Vec<DeniedAction>,
    /// The approvals nobody has answered.
    waiting: Vec<String>,
}

impl ChatThread {
    fn live(&self) -> LiveThread {
        let waits = |i: &ChatItem| match i {
            ChatItem::Tool(t) => {
                let a = t.approval.as_ref().filter(|a| a.decided.is_none());
                a.map(|a| a.req_id.clone())
            }
            _ => None,
        };
        LiveThread {
            busy: self.busy,
            turn_started_at: self.turn_started_at,
            account: self.account.clone(),
            commands: self.commands.clone(),
            terminal_only: self.terminal_only.clone(),
            mode: self.mode,
            background: self.background.clone(),
            controls: self.controls.clone(),
            denied: self.denied.clone(),
            waiting: self.items.iter().filter_map(waits).collect(),
        }
    }

    fn go_live(&mut self, l: LiveThread) {
        self.busy = l.busy;
        self.turn_started_at = l.turn_started_at;
        self.account = l.account;
        self.commands = l.commands;
        self.terminal_only = l.terminal_only;
        self.mode = l.mode;
        self.background = l.background;
        self.controls = l.controls;
        self.denied = l.denied;
        // Read from the file as denied, as the CLI that asked is gone; this one isn't.
        for i in &mut self.items {
            if let ChatItem::Tool(t) = i {
                if let Some(a) = &mut t.approval {
                    if l.waiting.contains(&a.req_id) {
                        a.decided = None;
                    }
                }
            }
        }
    }
}

/// `view` ([`ChatThread::serialize`]d `thread`) with the session's checkpoint and the messages
/// not sent; as it is when there are none.
pub fn with_live(
    view: String,
    thread: &ChatThread,
    cli: &str,
    session: Option<&Checkpoint>,
    unsent: &[Unsent],
) -> String {
    let mut head = String::new();
    if let Some(session) = session.and_then(|c| c.live.as_ref()) {
        let live = json!({ "cli": cli, "session": session, "thread": thread.live() });
        head += &format!("\"live\":{live},");
    }
    if !unsent.is_empty() {
        head += &format!("\"unsent\":{},", json!(unsent));
    }
    match view.strip_prefix('{') {
        Some(rest) if !head.is_empty() && rest.len() > 1 => format!("{{{head}{rest}"),
        _ => view,
    }
}

/// What [`with_live`] put in a saved view.
#[derive(Default)]
pub struct Restored {
    /// For [`crate::ChatSession::join`].
    pub session: Option<Value>,
    pub unsent: Vec<Unsent>,
}

/// Reads them back, with `thread` ([`ChatThread::parse`]d from the same view) as it was: working,
/// and with its approvals open. A message that was on its way leaves it.
pub fn restore(raw: Option<&str>, cli: &str, thread: &mut ChatThread) -> Restored {
    // Most views have neither: not read a second time.
    let Some(raw) = raw.filter(|r| r.contains("\"live\":") || r.contains("\"unsent\":")) else {
        return Restored::default();
    };
    let Ok(mut v) = serde_json::from_str::<Value>(raw) else {
        return Restored::default();
    };
    let mut unsent: Vec<Unsent> = serde_json::from_value(v["unsent"].take()).unwrap_or_default();
    let mut live = v["live"].take();
    let session = Some(live["session"].take()).filter(|s| s.is_object() && live["cli"] == cli);
    if session.is_some() {
        thread.go_live(serde_json::from_value(live["thread"].take()).unwrap_or_default());
    }
    let mut taken_back = false;
    for u in &mut unsent {
        if let Some(id) = u.id.take() {
            thread.items.retain(|i| i.id() != id);
            thread.image_paths.remove(&id);
            thread.restored = thread.restored.min(thread.items.len());
            u.held = true;
            taken_back = true;
        }
    }
    if let Some(s) = session.as_ref().filter(|_| taken_back) {
        // It had made the chat look busy.
        let turns: TurnState = serde_json::from_value(s["turns"].clone()).unwrap_or_default();
        if !turns.is_busy() {
            thread.busy = false;
            thread.turn_started_at = None;
        }
    }
    Restored { session, unsent }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ChatEvent;

    fn checkpoint(live: Option<Value>) -> Checkpoint {
        Checkpoint::for_tests(live)
    }

    #[test]
    fn a_view_without_either_is_saved_as_before() {
        let t = ChatThread::new();
        let v = t.serialize();
        assert_eq!(with_live(v.clone(), &t, "claude", None, &[]), v);
        let c = checkpoint(None);
        assert_eq!(with_live(v.clone(), &t, "claude", Some(&c), &[]), v);
        let mut back = ChatThread::parse(Some(&v));
        let r = restore(Some(&v), "claude", &mut back);
        assert!(r.session.is_none() && r.unsent.is_empty());
    }

    #[test]
    fn a_waiting_approval_is_open_again_only_with_the_cli_that_asked() {
        let mut t = ChatThread::new();
        t.add_user_message("go", 0, 7);
        for req in ["r1", "r2"] {
            t.apply(
                &ChatEvent::Approval {
                    req_id: req.into(),
                    tool_id: None,
                    name: "Bash".into(),
                    subtitle: "ls".into(),
                    preview: None,
                    can_always: false,
                    questions: None,
                },
                8,
            );
        }
        t.apply(
            &ChatEvent::ApprovalDone {
                req_id: "r1".into(),
                decision: crate::types::ApprovalDecision::Allow,
                answers: None,
            },
            9,
        );
        let c = checkpoint(Some(json!({ "chat": "c1", "turns": { "turns": 1 } })));
        let v = with_live(t.serialize(), &t, "claude", Some(&c), &[]);
        // An older version reads the conversation and nothing else.
        let old = ChatThread::parse(Some(&v));
        assert!(old.pending_approval().is_none() && !old.busy);

        let mut back = old.clone();
        let r = restore(Some(&v), "claude", &mut back);
        assert_eq!(r.session.unwrap()["chat"], "c1");
        assert_eq!(
            back.pending_approval()
                .unwrap()
                .approval
                .as_ref()
                .unwrap()
                .req_id,
            "r2"
        );
        assert_eq!((back.busy, back.turn_started_at), (true, Some(7)));

        // Another CLI's session is not this chat's.
        let mut other = old.clone();
        assert!(restore(Some(&v), "codex", &mut other).session.is_none());
        assert_eq!(other, old);
    }

    #[test]
    fn a_message_on_its_way_comes_back_as_not_sent() {
        let mut t = ChatThread::new();
        t.add_user_message("first", 0, 1);
        t.apply(&ChatEvent::Busy { busy: false }, 2);
        let id = t.add_user_message("second", 1, 3);
        t.set_image_paths(&id, vec!["/x.png".into()]);
        let unsent = [
            Unsent {
                id: Some(id),
                text: "second".into(),
                images: vec!["/x.png".into()],
                ..Unsent::default()
            },
            Unsent {
                text: "queued".into(),
                files: vec!["a.rs".into()],
                ..Unsent::default()
            },
        ];
        for (turns, busy) in [(0, false), (1, true)] {
            let c = checkpoint(Some(json!({ "chat": "c", "turns": { "turns": turns } })));
            let v = with_live(t.serialize(), &t, "claude", Some(&c), &unsent);
            let mut back = ChatThread::parse(Some(&v));
            let r = restore(Some(&v), "claude", &mut back);
            assert_eq!(back.items.len(), 1);
            assert!(back.image_paths.is_empty());
            assert_eq!(back.busy, busy);
            assert!(r.unsent[0].held && r.unsent[0].id.is_none());
            assert_eq!(r.unsent[0].images, ["/x.png"]);
            assert_eq!(r.unsent[1], unsent[1]);
        }
    }
}
