//! Plays a recording of a real CLI against its adapter as the app does: a user who sends the
//! messages the recorder sent and allows what is asked, at the same points.
#![allow(dead_code)]

use serde_json::Value;
use wraithgrid_chat::*;

pub const CLIS: [(&str, &str); 6] = [
    ("claude", "claude-chat"),
    ("claude", "claude-background"),
    ("codex", "codex-chat"),
    ("agy", "agy-chat"),
    ("agy", "agy-denied"),
    ("qwen", "qwen-chat"),
];

pub fn recording(name: &str) -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/{name}.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    let all = std::fs::read_to_string(path).expect("fixture");
    all.lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

pub fn adapter_new(cli: &str) -> Box<dyn ChatAdapter> {
    match cli {
        // A clock that stands still: a task's age is not what is compared.
        "claude" => Box::new(ClaudeAdapter::with_clock(Box::new(|| 5))),
        _ => chat_adapter_for(cli).expect("adapter"),
    }
}

/// A fresh adapter as a new chat has it.
pub fn adapter(cli: &str) -> Box<dyn ChatAdapter> {
    let mut a = adapter_new(cli);
    a.args(&ArgsOptions::default());
    a
}

/// What the user does when they see an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Send(&'static str),
    Allow(String),
    Stop,
}

/// The recorder's user, one event at a time. It remembers nothing a window doesn't: `turns` and
/// `stopped` are read from the events before.
#[derive(Debug, Clone, Default)]
pub struct User {
    pub turns: usize,
    pub stopped: bool,
}

impl User {
    /// Before anything is heard.
    pub fn first(cli: &str) -> Option<Act> {
        (cli != "codex").then_some(Act::Send("do it"))
    }

    pub fn sees(&mut self, cli: &str, e: &ChatEvent) -> Option<Act> {
        match e {
            ChatEvent::Approval { req_id, .. } => Some(Act::Allow(req_id.clone())),
            _ if cli != "codex" => None,
            ChatEvent::Session { .. } => Some(Act::Send("do it")),
            ChatEvent::TurnEnd { .. } => {
                self.turns += 1;
                (self.turns < 3).then_some(Act::Send("next"))
            }
            ChatEvent::Text { .. } if self.turns == 1 && !self.stopped => {
                self.stopped = true;
                Some(Act::Stop)
            }
            _ => None,
        }
    }
}

/// Without the moment it was read.
pub fn timeless(e: ChatEvent) -> ChatEvent {
    match e {
        ChatEvent::Limits { mut limits } => {
            limits.at = 0;
            ChatEvent::Limits { limits }
        }
        e => e,
    }
}

/// Where two lists part, short enough to read.
#[track_caller]
pub fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: &[T], want: &[T]) {
    let at = (0..got.len().max(want.len())).find(|i| got.get(*i) != want.get(*i));
    if let Some(i) = at {
        let show = |x: Option<&T>| format!("{x:?}").chars().take(400).collect::<String>();
        let (g, w) = (show(got.get(i)), show(want.get(i)));
        panic!(
            "{what}: at {i} of {}/{}:\n got {g}\nwant {w}",
            got.len(),
            want.len()
        );
    }
}

#[derive(Default)]
pub struct Played {
    pub sent: Vec<String>,
    pub events: Vec<ChatEvent>,
    /// How many lines the CLI had been sent before it said line `i`.
    pub before: Vec<usize>,
    pub thread: ChatThread,
}

/// From the start of the process on. `each` may swap the adapter after every line and every act.
pub fn play(
    cli: &str,
    lines: &[String],
    mut a: Box<dyn ChatAdapter>,
    mut each: impl FnMut(Box<dyn ChatAdapter>) -> Box<dyn ChatAdapter>,
) -> Played {
    let (mut p, mut user, mut turns) = (Played::default(), User::default(), TurnState::default());
    let act = |x: Act, a: &mut Box<dyn ChatAdapter>, p: &mut Played, turns: &mut TurnState| {
        let (line, e) = match x {
            Act::Send(text) => {
                p.thread.add_user_message(text, 0, 0);
                (a.user(text, &[]), Some(turns.sent()))
            }
            Act::Allow(id) => (
                a.answer(&id, ApprovalDecision::Allow, None),
                Some(ChatEvent::ApprovalDone {
                    req_id: id,
                    decision: ApprovalDecision::Allow,
                    answers: None,
                }),
            ),
            Act::Stop => {
                turns.interrupt();
                (a.interrupt(), None)
            }
        };
        p.sent.extend(line.map(|l: Value| l.to_string()));
        if let Some(e) = e {
            p.thread.update(&e, 0);
        }
    };
    p.sent = a.hello().iter().map(Value::to_string).collect();
    if let Some(x) = User::first(cli) {
        act(x, &mut a, &mut p, &mut turns);
        a = each(a);
    }
    for l in lines {
        p.before.push(p.sent.len());
        let out = a.decode_line(l);
        p.sent.extend(out.replies.iter().map(Value::to_string));
        for e in turns.filter(out.events) {
            p.thread.update(&e, 0);
            p.events.push(timeless(e.clone()));
            if let Some(x) = user.sees(cli, &e) {
                act(x, &mut a, &mut p, &mut turns);
            }
        }
        a = each(a);
    }
    p
}
