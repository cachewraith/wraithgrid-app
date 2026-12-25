//! The ACP adapter against what the real CLIs said. `fixtures/acp-*.txt` are conversations of
//! [`AcpAdapter`](wraithgrid_chat::AcpAdapter) with the real binaries, run without a network
//! against a stand-in for the model service (long lists cut short): `#` is what the user did,
//! `>` what the adapter wrote, `<` what the CLI wrote. Replaying one checks both sides: the
//! adapter must still write the same lines, and what it shows is checked per step.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use serde_json::Value;
use wraithgrid_chat::{
    chat_adapter_for, ApprovalDecision, ArgsOptions, ChatAdapter, ChatEvent, ChatImage,
    ChatImageType, ChatMode, NoticeLevel, ToolKind, ToolPreview,
};

/// What the user did, and what the chat showed for it.
struct Step {
    did: String,
    events: Vec<ChatEvent>,
}

impl Step {
    fn text(&self) -> String {
        self.events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::Text { delta, .. } => Some(delta.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The step's last tool card.
    fn tool(&self) -> (&str, ToolKind, &str, Option<&ToolPreview>) {
        let last = self.events.iter().rev().find_map(|e| match e {
            ChatEvent::Tool {
                name,
                kind,
                subtitle,
                preview,
                ..
            } => Some((name.as_str(), *kind, subtitle.as_str(), preview.as_ref())),
            _ => None,
        });
        last.unwrap_or_else(|| panic!("no tool in {:?}", self.did))
    }

    fn result(&self) -> (&str, bool) {
        let last = self.events.iter().find_map(|e| match e {
            ChatEvent::ToolResult {
                output, is_error, ..
            } => Some((output.as_str(), *is_error)),
            _ => None,
        });
        last.unwrap_or_else(|| panic!("no result in {:?}", self.did))
    }

    /// How the turn ended.
    fn error(&self) -> Option<&str> {
        let ends: Vec<Option<&str>> = self
            .events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::TurnEnd { error, .. } => Some(error.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 1, "one end of {:?}", self.did);
        ends[0]
    }

    fn asked(&self) -> bool {
        self.has(|e| matches!(e, ChatEvent::Approval { .. }))
    }

    fn has(&self, f: impl Fn(&ChatEvent) -> bool) -> bool {
        self.events.iter().any(f)
    }

    fn says(&self, level: NoticeLevel, part: &str) -> bool {
        self.has(
            |e| matches!(e, ChatEvent::Notice { level: l, text } if *l == level && text.contains(part)),
        )
    }
}

fn options(said: &str) -> ArgsOptions {
    let o: Value = serde_json::from_str(said).unwrap();
    let of = |k: &str| o[k].as_str().map(String::from);
    ArgsOptions {
        session_id: of("session"),
        model: of("model"),
        effort: of("effort"),
        mode: o["mode"].as_str().and_then(ChatMode::parse),
        memory: of("memory"),
        ..ArgsOptions::default()
    }
}

/// Plays a recording: as it is, then with the adapter saved and read back after every line and
/// everything the user did (ADR 0006), which must show the same.
fn replay(cli: &str, recording: &str) -> Vec<Step> {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().canonicalize().unwrap();
    // Windows: as a chat's folder is written, where the recording's `/` separates too.
    let work = work.to_string_lossy();
    let work = Path::new(work.trim_start_matches(r"\\?\"));
    let steps = replay_with(cli, recording, work, |a| a);
    let again = replay_with(cli, recording, work, |a| {
        let saved: Value = serde_json::from_str(&a.save().to_string()).unwrap();
        let mut b = chat_adapter_for(cli).unwrap();
        assert!(!b.restore(&Value::Null));
        assert!(b.restore(&saved), "{saved}");
        b
    });
    let shown = |steps: &[Step]| -> Vec<String> {
        let events = steps.iter().flat_map(|s| &s.events);
        events.map(|e| timeless(e.clone())).collect()
    };
    assert_eq!(shown(&steps), shown(&again));
    steps
}

/// Without how long it took and the random part of its ids.
fn timeless(mut e: ChatEvent) -> String {
    if let ChatEvent::TurnEnd { duration_ms, .. } = &mut e {
        *duration_ms = None;
    }
    let mut v = serde_json::to_value(&e).unwrap();
    for key in ["id", "reqId"] {
        if let Some(id) = v[key].as_str().and_then(|id| id.rsplit_once('-')) {
            v[key] = id.1.into();
        }
    }
    v.to_string()
}

/// An answer follows the step it belongs to.
fn replay_with(
    cli: &str,
    recording: &str,
    work: &Path,
    each: impl Fn(Box<dyn ChatAdapter>) -> Box<dyn ChatAdapter>,
) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    let mut a: Box<dyn ChatAdapter> = chat_adapter_for(cli).unwrap();
    let mut written: VecDeque<Value> = VecDeque::new();
    let mut asked = String::new();
    // It stands inside JSON strings there, where a Windows path's `\` is written twice.
    let folder = work.to_string_lossy().replace('\\', r"\\");
    for line in recording.replace("/work", &folder).lines() {
        let (kind, rest) = (&line[..1], &line[2..]);
        let write = |written: &mut VecDeque<Value>, v: Option<Value>| match v {
            None | Some(Value::Null) => {}
            Some(Value::Array(lines)) => written.extend(lines),
            Some(line) => written.push_back(line),
        };
        match kind {
            ">" => {
                let want: Value = serde_json::from_str(rest).unwrap();
                assert_eq!(
                    written.pop_front(),
                    Some(want),
                    "after {:?}",
                    steps.last().unwrap().did
                );
            }
            "<" => {
                let out = a.decode_line(rest);
                written.extend(out.replies);
                let step = steps.last_mut().unwrap();
                for e in out.events {
                    if let ChatEvent::Approval { req_id, .. } = &e {
                        asked = req_id.clone();
                    }
                    step.events.push(e);
                }
            }
            "!" => {}
            _ => {
                let (what, with) = rest.split_once(' ').unwrap_or((rest, ""));
                if !matches!(what, "answer" | "pick" | "stop") {
                    steps.push(Step {
                        did: rest.into(),
                        events: Vec::new(),
                    });
                }
                match what {
                    "start" => {
                        assert!(written.is_empty(), "left over: {written:?}");
                        a = chat_adapter_for(cli).unwrap();
                        a.args(&options(with));
                        a.prepare(work, &mut BTreeMap::new());
                        written.extend(a.hello());
                    }
                    "say" => write(&mut written, a.user(with, &[])),
                    "image" => {
                        let image = ChatImage {
                            media_type: ChatImageType::Png,
                            data: PNG.into(),
                            path: None,
                        };
                        write(&mut written, a.user(with, &[image]));
                    }
                    "stop" => write(&mut written, a.interrupt()),
                    "model" => write(&mut written, a.set_model(with)),
                    "mode" => write(&mut written, a.set_mode(ChatMode::parse(with).unwrap())),
                    "answer" => {
                        let decision: ApprovalDecision = serde_json::from_str(with).unwrap();
                        let line = a.answer(&asked, decision, None);
                        assert!(line.is_some(), "not asked: {rest}");
                        write(&mut written, line);
                    }
                    "pick" => {
                        let said = [("?".to_string(), with.to_string())].into();
                        let line = a.answer(&asked, ApprovalDecision::Allow, Some(&said));
                        write(&mut written, line);
                    }
                    _ => panic!("{rest}"),
                }
            }
        }
        a = each(a);
    }
    assert!(written.is_empty(), "left over: {written:?}");
    steps
}

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn step<'a>(steps: &'a [Step], did: &str) -> &'a Step {
    steps
        .iter()
        .find(|s| s.did == did)
        .unwrap_or_else(|| panic!("no {did:?}"))
}

/// What every CLI's recording shows the same way.
fn check_common(steps: &[Step]) {
    let open = &steps[0];
    assert!(open.has(|e| matches!(e, ChatEvent::Session { id, .. } if !id.is_empty())));
    let Some(ChatEvent::Controls { controls }) = open
        .events
        .iter()
        .find(|e| matches!(e, ChatEvent::Controls { .. }))
    else {
        panic!("no controls");
    };
    assert!(controls.approvals && controls.live.interrupt && controls.live.model);
    assert_eq!(
        controls.modes,
        [
            ChatMode::Default,
            ChatMode::AcceptEdits,
            ChatMode::Plan,
            ChatMode::BypassPermissions
        ]
    );

    let hello = step(steps, "say hello there");
    assert!(hello.text().starts_with("Pretend answer (images 0"));
    assert_eq!(hello.error(), None);
    let Some(ChatEvent::TurnEnd { usage: Some(u), .. }) = hello
        .events
        .iter()
        .find(|e| matches!(e, ChatEvent::TurnEnd { .. }))
    else {
        panic!("no usage");
    };
    assert_eq!((u.input, u.output, u.cache_read), (1000, 30, 200));

    let run = step(steps, "say please RUN it");
    let (name, kind, subtitle, _) = run.tool();
    assert_eq!(
        (name, kind, subtitle),
        ("Shell", ToolKind::Shell, "touch made.txt && echo ran")
    );
    assert!(run.has(|e| matches!(
        e,
        ChatEvent::Approval {
            can_always: true,
            questions: None,
            ..
        }
    )));
    assert_eq!((run.result().0.trim(), run.result().1), ("ran", false));

    // Refused; then the same allowed, with the change on the card.
    let new = step(steps, "say please NEW file");
    assert!(new.asked() && new.result().1);
    let edit = step(steps, "say please EDIT it");
    assert!(edit.asked() && !edit.result().1);
    let (_, kind, path, preview) = edit.tool();
    assert!(kind == ToolKind::Edit && path.ends_with("/hello.txt"));
    assert!(
        matches!(preview, Some(ToolPreview::Diff { before, after, .. })
        if before.starts_with("hello") && after.starts_with("goodbye"))
    );

    // Stopped mid-answer, and while it waited for an answer of ours.
    for did in ["say SLOW one", "say RUN again"] {
        let stopped = step(steps, did);
        assert!(stopped.says(NoticeLevel::Info, "Interrupted"), "{did}");
        assert_eq!(stopped.error(), None);
    }
    let dropped = step(steps, "say RUN again");
    assert!(dropped.has(|e| matches!(
        e,
        ChatEvent::ApprovalDone {
            decision: ApprovalDecision::Deny,
            ..
        }
    )));
    assert!(dropped.result().1);

    assert!(step(steps, "image look").text().contains("(images 1"));
    let failed = step(steps, "say FAIL");
    assert!(failed
        .error()
        .unwrap()
        .ends_with("You are out of pretend quota."));
    assert!(failed.text().is_empty());

    // The second of two messages waited for the first.
    let two = step(steps, "say second of two");
    let ends = two
        .events
        .iter()
        .filter(|e| matches!(e, ChatEvent::TurnEnd { .. }));
    assert_eq!(ends.count(), 2);

    // Resumed: the old messages are not shown again, and the new one is answered.
    let resumed = steps
        .iter()
        .position(|s| s.did.starts_with("start") && s.did.contains("\"plan\""))
        .unwrap();
    assert!(!steps[resumed].has(|e| matches!(
        e,
        ChatEvent::Text { .. } | ChatEvent::Thinking { .. } | ChatEvent::Tool { .. }
    )));
    assert_eq!(step(steps, "say after the load").error(), None);
    let lost = &steps[resumed + 2];
    assert!(lost.says(NoticeLevel::Info, "started a new conversation"));
    assert!(lost.has(|e| matches!(e, ChatEvent::Session { .. })));
}

/// The last step of that name.
fn again<'a>(steps: &'a [Step], did: &str, nth: usize) -> &'a Step {
    steps
        .iter()
        .filter(|s| s.did == did)
        .nth(nth)
        .unwrap_or_else(|| panic!("no {did:?} #{nth}"))
}

/// "Accept edits" lets an edit in the folder through and still asks for a command; "Full
/// access" asks for nothing.
fn check_modes(steps: &[Step]) {
    let new = again(steps, "say please NEW file", 1);
    assert!(!new.asked() && !new.result().1);
    assert!(again(steps, "say please RUN it", 1).asked());
    let run = again(steps, "say please RUN it", 2);
    assert!(!run.asked());
    assert_eq!(run.result().0.trim(), "ran");
}

fn models(steps: &[Step]) -> Vec<&str> {
    let list = steps[0].events.iter().rev().find_map(|e| match e {
        ChatEvent::Capabilities { models, .. } => Some(models),
        _ => None,
    });
    list.unwrap().iter().map(|m| m.value.as_str()).collect()
}

/// Commands of the `/` menu, with their hints.
fn commands(steps: &[Step]) -> Vec<(&str, &str)> {
    let all = steps.iter().flat_map(|s| &s.events);
    let last = all.rev().find_map(|e| match e {
        ChatEvent::Capabilities {
            commands: Some(c), ..
        } if !c.is_empty() => Some(c),
        _ => None,
    });
    last.unwrap()
        .iter()
        .map(|c| (c.name.as_str(), c.argument_hint.as_str()))
        .collect()
}

/// Nobody signed in: said once, and again as the end of a message sent anyway.
fn check_unsigned(cli: &str, recording: &str, label: &str) {
    let mut a = chat_adapter_for(cli).unwrap();
    a.args(&ArgsOptions::default());
    a.hello();
    let answers: Vec<&str> = recording
        .lines()
        .filter_map(|l| l.strip_prefix("< "))
        .collect();
    let mut events = Vec::new();
    for l in &answers {
        events.extend(a.decode_line(l).events);
    }
    let [ChatEvent::Notice {
        level: NoticeLevel::Error,
        text,
    }] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert!(
        text.starts_with(&format!("{label} is not signed in")),
        "{text}"
    );
    let again = a.user("hi", &[]).unwrap();
    assert_eq!(again["method"], "session/new");
    let refused = answers[1].replace("\"id\":2", "\"id\":3");
    let events = a.decode_line(&refused).events;
    assert!(
        matches!(&events[..], [ChatEvent::TurnEnd { error: Some(e), .. }, ChatEvent::Busy { busy: false }] if e == text)
    );
}

#[test]
fn gemini() {
    let steps = replay("gemini", include_str!("fixtures/acp-gemini.txt"));
    check_common(&steps);
    check_modes(&steps);
    assert_eq!(models(&steps)[..2], ["default", "auto"]);
    let c = commands(&steps);
    assert!(
        c.contains(&("memory", "[show|refresh|list|inbox]")),
        "{c:?}"
    );
    // It tells mode changes as answer text.
    assert!(steps.iter().all(|s| !s.text().contains("MODE_UPDATE")));
    check_unsigned(
        "gemini",
        include_str!("fixtures/acp-gemini-unsigned.txt"),
        "Gemini CLI",
    );
}

#[test]
fn opencode() {
    for recording in [
        include_str!("fixtures/acp-opencode-1.txt"),
        include_str!("fixtures/acp-opencode-2.txt"),
    ] {
        let steps = replay("opencode", recording);
        check_common(&steps);
        check_modes(&steps);
        assert_eq!(models(&steps), ["default", "mock/mock-1", "mock/mock-2"]);
        assert_eq!(step(&steps, "say OUTSIDE").result(), ("Exit code 3", true));
    }
}

#[test]
fn copilot() {
    let steps = replay("copilot", include_str!("fixtures/acp-copilot.txt"));
    check_common(&steps);
    check_modes(&steps);
    assert_eq!(models(&steps), ["default", "auto", "gpt-4o"]);
    assert!(commands(&steps).contains(&("allow-all", "[on|off|show]")));
    assert_eq!(step(&steps, "say OUTSIDE").result(), ("Exit code 3", true));
    // Its log lines are not answers.
    assert!(steps.iter().all(|s| !s.text().contains("Info:")));
    check_unsigned(
        "copilot",
        include_str!("fixtures/acp-copilot-unsigned.txt"),
        "Copilot CLI",
    );
}

/// Hand-written from its shipped code, but for the handshake: see the fixture's head.
#[test]
fn cursor() {
    let steps = replay("cursor", include_str!("fixtures/acp-cursor.txt"));
    assert_eq!(models(&steps), ["default", "auto", "composer-2"]);
    assert_eq!(commands(&steps), [("review", "")]);
    let edit = step(&steps, "say edit it");
    assert!(edit.asked() && edit.text() == "On it.");
    assert_eq!(edit.tool().1, ToolKind::Edit);
    assert!(matches!(edit.tool().3, Some(ToolPreview::Diff { .. })));

    // Several ways to say yes are a question; an answer of the user's own becomes a message.
    let asked = step(&steps, "say ask me");
    let questions: Vec<_> = asked
        .events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Approval {
                questions: Some(q),
                can_always: false,
                ..
            } => Some(&q[0]),
            _ => None,
        })
        .collect();
    assert_eq!(questions[0].question, "Which colour?");
    let labels: Vec<_> = questions[0]
        .options
        .iter()
        .map(|o| o.label.as_str())
        .collect();
    assert_eq!(labels, ["Red", "Blue"]);
    assert_eq!(questions[1].question, "Which size?");

    // It left plan mode by itself: the chat says so.
    let plan = step(&steps, "say plan it");
    assert_eq!(plan.tool().1, ToolKind::Todo);
    assert!(plan.has(|e| matches!(
        e,
        ChatEvent::Mode {
            mode: ChatMode::Default
        }
    )));
    check_unsigned(
        "cursor",
        include_str!("fixtures/acp-cursor-unsigned.txt"),
        "Cursor Agent",
    );
}
