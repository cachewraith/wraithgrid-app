//! Project memory per CLI (`ArgsOptions::memory`): claude gets it in its system prompt on
//! every start, codex as a new thread's developer instructions, agy ahead of a new
//! conversation's first message. Nothing goes when there is none.

use serde_json::{json, Value};
use wraithgrid_chat::*;

const MEMORY: &str = "Project memory (\u{2026}):\n- uses bun";

fn flag(args: &[String], f: &str) -> Option<usize> {
    args.iter().position(|x| x == f)
}

#[test]
fn claude_gets_project_memory_in_its_system_prompt_on_every_start() {
    let mut a = ClaudeAdapter::new();
    let none = a.args(&ArgsOptions::default());
    assert_eq!(flag(&none, "--append-system-prompt-file"), None);
    assert_eq!(flag(&none, "--append-system-prompt"), None);
    let with = ArgsOptions {
        memory: Some(MEMORY.into()),
        memory_file: Some("/ud/memory/prompt/abc.md".into()),
        ..ArgsOptions::default()
    };
    let args = a.args(&with);
    let at = flag(&args, "--append-system-prompt-file").expect("passed");
    assert_eq!(args[at + 1], "/ud/memory/prompt/abc.md");
    assert_eq!(flag(&args, "--append-system-prompt"), None);
    // A resume passes it too: the system prompt belongs to the process.
    let resumed = a.args(&ArgsOptions {
        session_id: Some("abc-1".into()),
        ..with.clone()
    });
    assert!(flag(&resumed, "--append-system-prompt-file").is_some());
    // No file: the text itself.
    let text = a.args(&ArgsOptions {
        memory_file: None,
        ..with
    });
    let at = flag(&text, "--append-system-prompt").expect("passed");
    assert_eq!(text[at + 1], MEMORY);
    // The message itself is untouched.
    assert_eq!(
        a.user("hi", &[]).unwrap()["message"]["content"],
        json!("hi")
    );
}

#[test]
fn agy_puts_project_memory_ahead_of_a_new_conversations_first_message_only() {
    let mut a = AgyAdapter::new();
    a.args(&ArgsOptions {
        memory: Some(MEMORY.into()),
        ..ArgsOptions::default()
    });
    assert_eq!(
        a.user("hi", &[]).unwrap()["message"]["content"],
        json!(format!("{MEMORY}\n\nhi"))
    );
    assert_eq!(
        a.user("again", &[]).unwrap()["message"]["content"],
        json!("again")
    );
    // A resumed conversation already had it.
    for resumed in [
        ArgsOptions {
            session_id: Some("c-1".into()),
            ..ArgsOptions::default()
        },
        ArgsOptions {
            continue_last: true,
            ..ArgsOptions::default()
        },
    ] {
        let mut b = AgyAdapter::new();
        b.args(&ArgsOptions {
            memory: Some(MEMORY.into()),
            ..resumed
        });
        assert_eq!(
            b.user("hi", &[]).unwrap()["message"]["content"],
            json!("hi")
        );
    }
}

fn contexts(events: &[ChatEvent]) -> Vec<(u64, Option<u64>)> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Context { tokens, window } => Some((*tokens, *window)),
            _ => None,
        })
        .collect()
}

#[test]
fn claude_context_is_the_last_main_calls_not_the_turns_sum() {
    let mut a = ClaudeAdapter::new();
    let usage = |i: u64, r: u64, w: u64| json!({ "input_tokens": i, "cache_read_input_tokens": r, "cache_creation_input_tokens": w, "output_tokens": 9 });
    let assistant = |u: Value, parent: Value| {
        json!({ "type": "assistant", "parent_tool_use_id": parent,
                "message": { "id": "m", "content": [], "usage": u } })
    };
    let mut events = Vec::new();
    events.extend(
        a.decode(&assistant(usage(3, 1000, 200), Value::Null))
            .events,
    );
    events.extend(
        a.decode(&assistant(usage(5, 2000, 300), Value::Null))
            .events,
    );
    // A subagent's call has its own context.
    events.extend(
        a.decode(&assistant(usage(1, 90_000, 0), json!("toolu_1")))
            .events,
    );
    events.extend(
        a.decode(&json!({
            "type": "result", "subtype": "success", "is_error": false,
            "usage": usage(8, 93_000, 500),
            "modelUsage": { "claude-opus-5-5": { "contextWindow": 1_000_000 } }
        }))
        .events,
    );
    assert_eq!(contexts(&events), vec![(2305, Some(1_000_000))]);
    // A result without call usage: its own sum; no window said.
    let out = a.decode(&json!({ "type": "result", "is_error": false, "usage": usage(10, 20, 30) }));
    assert_eq!(contexts(&out.events), vec![(60, None)]);
    // The event comes before the turn's end.
    assert!(matches!(out.events[0], ChatEvent::Context { .. }));
    // No usage: no meter.
    let none = a.decode(&json!({ "type": "result", "is_error": false }));
    assert!(contexts(&none.events).is_empty());
}

#[test]
fn codex_context_is_the_last_calls_input() {
    let (mut a, _) = codex(ArgsOptions::default());
    let out = a.decode(
        &json!({ "method": "thread/tokenUsage/updated", "params": { "tokenUsage": {
        "total": { "inputTokens": 30000, "cachedInputTokens": 20000, "outputTokens": 10 },
        "last": { "inputTokens": 14303, "cachedInputTokens": 12288, "outputTokens": 73 },
        "modelContextWindow": 475000 } } }),
    );
    assert_eq!(contexts(&out.events), vec![(14303, Some(475_000))]);
}

/// The codex adapter after `initialize` was answered, with its requests.
fn codex(o: ArgsOptions) -> (CodexAdapter, Vec<Value>) {
    let mut a = CodexAdapter::new();
    a.args(&o);
    let hello = a.hello();
    let out = a.decode(&json!({ "id": hello[0]["id"], "result": {} }));
    (a, out.replies)
}

fn request<'a>(lines: &'a [Value], method: &str) -> &'a Value {
    lines
        .iter()
        .find(|m| m["method"] == method)
        .unwrap_or_else(|| panic!("no {method} request"))
}

#[test]
fn codex_gets_project_memory_as_a_new_threads_developer_instructions() {
    let (mut a, ready) = codex(ArgsOptions {
        memory: Some(MEMORY.into()),
        ..ArgsOptions::default()
    });
    let start = request(&ready, "thread/start");
    assert_eq!(start["params"]["developerInstructions"], json!(MEMORY));
    a.decode(&json!({ "id": start["id"], "result": { "thread": { "id": "t1" } } }));
    // The message goes as typed.
    assert_eq!(
        a.user("hi", &[]).unwrap()["params"]["input"][0]["text"],
        "hi"
    );
    // A resumed thread has them already; one codex lost starts anew with them.
    let (mut b, ready) = codex(ArgsOptions {
        memory: Some(MEMORY.into()),
        session_id: Some("old".into()),
        ..ArgsOptions::default()
    });
    let resume = request(&ready, "thread/resume");
    assert!(resume["params"].get("developerInstructions").is_none());
    let out = b.decode(&json!({ "id": resume["id"], "error": { "message": "gone" } }));
    assert_eq!(out.replies[0]["method"], "thread/start");
    assert_eq!(
        out.replies[0]["params"]["developerInstructions"],
        json!(MEMORY)
    );
    // No memory: no field.
    let (_, ready) = codex(ArgsOptions::default());
    assert!(request(&ready, "thread/start")["params"]
        .get("developerInstructions")
        .is_none());
}
