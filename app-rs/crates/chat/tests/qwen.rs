//! qwen's stream-json, as qwen 0.30.6 wrote it for one turn with an approved shell command.

use wraithgrid_chat::{chat_adapter_for, ApprovalDecision, ChatAdapter, ChatEvent, ToolKind};

fn decode(adapter: &mut dyn ChatAdapter, lines: &str) -> Vec<ChatEvent> {
    lines
        .lines()
        .flat_map(|l| adapter.decode_line(l).events)
        .collect()
}

#[test]
fn one_turn_with_a_tool() {
    let mut a = chat_adapter_for("qwen").unwrap();
    a.hello();
    let events = decode(&mut *a, include_str!("fixtures/qwen-chat.ndjson"));

    // Each text shows once: qwen repeats every block as a message of its own.
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Text { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Let me do that.Hello from fake.");

    // Thinking and the answer are different blocks, though qwen numbers both 0.
    let ids: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Text { id, .. } | ChatEvent::Thinking { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    let thinking = ids[1];
    assert!(ids[2..].iter().all(|id| *id != thinking));

    assert!(events.iter().any(|e| matches!(
        e,
        ChatEvent::Tool { name, kind: ToolKind::Shell, subtitle, .. }
            if name == "Bash" && subtitle == "make a file"
    )));
    let Some(ChatEvent::Approval {
        req_id, can_always, ..
    }) = events
        .iter()
        .find(|e| matches!(e, ChatEvent::Approval { .. }))
    else {
        panic!("no approval");
    };
    assert!(!can_always);
    let line = a.answer(req_id, ApprovalDecision::Allow, None).unwrap();
    assert_eq!(line["response"]["response"]["behavior"], "allow");

    let Some(ChatEvent::TurnEnd { error, usage, .. }) = events
        .iter()
        .find(|e| matches!(e, ChatEvent::TurnEnd { .. }))
    else {
        panic!("no turn end");
    };
    assert_eq!(*error, None);
    let usage = usage.as_ref().unwrap();
    assert_eq!((usage.input, usage.output, usage.cost_usd), (200, 10, None));
    assert_eq!(usage.model.as_deref(), Some("fake-model"));
}

#[test]
fn a_stopped_turn_is_not_an_error() {
    let mut a = chat_adapter_for("qwen").unwrap();
    let events = decode(
        &mut *a,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"cancelled","usage":{"input_tokens":0,"output_tokens":0},"error":{"message":"Operation cancelled."}}"#,
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, ChatEvent::Notice { text, .. } if text == "Interrupted")));
    assert!(events
        .iter()
        .any(|e| matches!(e, ChatEvent::TurnEnd { error: None, .. })));
}

#[test]
fn a_failed_turn_says_why() {
    let mut a = chat_adapter_for("qwen").unwrap();
    let events = decode(
        &mut *a,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"error":{"message":"No auth type is selected."}}"#,
    );
    assert!(events.iter().any(|e| matches!(
        e,
        ChatEvent::TurnEnd { error: Some(why), .. } if why == "No auth type is selected."
    )));
}
