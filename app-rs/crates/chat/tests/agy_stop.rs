//! Stop for a CLI that can't be interrupted over its pipe (agy, #267), against a small shell
//! stand-in: the process and the tools it started end, and the conversation goes on in a new
//! one.
#![cfg(unix)]

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use wraithgrid_chat::*;

/// "run" starts a tool that ignores SIGTERM (in a session of its own where there is
/// `setsid`), writes its pid to `$PIDS`, and never ends the turn; anything else is answered
/// with the conversation it is in.
const FAKE: &str = r#"
cid=new-1; prev=
for a in "$@"; do [ "$prev" = --conversation ] && cid="$a"; prev="$a"; done
[ "$1" = models ] && exit 0
own=; command -v setsid >/dev/null && own=setsid
printf '%s\n' "{\"event\":\"init\",\"conversation_id\":\"$cid\",\"init\":{}}"
while IFS= read -r line; do
  case "$line" in
    *'"run"'*)
      $own sh -c 'trap "" TERM; echo $$ >>"$PIDS"; while :; do sleep 0.2; done' &
      printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"state\":\"ACTIVE\",\"step_type\":\"tool\",\"tool_info\":{\"name\":\"run_command\",\"parameters\":{\"CommandLine\":\"x\"}}}}"
      wait ;;
    *'"steps"'*)
      $own sh -c 'trap "" TERM; echo $$ >>"$PIDS"; while :; do sh -c "trap \"\" TERM; echo \$\$ >>\"$PIDS\"; sleep 0.3"; done' &
      wait ;;
    *)
      printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{\"step_index\":2,\"state\":\"ACTIVE\",\"step_type\":\"agent_response\",\"text_delta\":\"in $cid\"}}"
      printf '%s\n' '{"event":"result","result":{"status":"SUCCESS"}}' ;;
  esac
done
"#;

fn start(pids: &Path, session: Option<&str>) -> (ChatSession, Receiver<ChatEvent>) {
    let mut l = ChatLaunch::new("sh", std::env::temp_dir());
    l.args = vec!["-c".into(), FAKE.into(), "fake-agy".into()];
    l.env
        .insert("PIDS".into(), pids.to_string_lossy().into_owned());
    l.options.session_id = session.map(String::from);
    l.stop_grace = Duration::from_millis(800);
    ChatSession::start(l, chat_adapter_for("agy").unwrap()).expect("starts")
}

fn until(rx: &Receiver<ChatEvent>, done: impl Fn(&ChatEvent) -> bool) -> Vec<ChatEvent> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    loop {
        let e = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| panic!("timed out; got {out:?}"));
        let stop = done(&e);
        out.push(e);
        if stop {
            return out;
        }
    }
}

fn idle(e: &ChatEvent) -> bool {
    *e == ChatEvent::Busy { busy: false }
}

fn eventually(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn stop_ends_the_running_tool_and_the_next_process_carries_the_conversation_on() {
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    let (chat, rx) = start(&pids, None);
    let id = until(&rx, |e| matches!(e, ChatEvent::Session { .. }))
        .into_iter()
        .find_map(|e| match e {
            ChatEvent::Session { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    assert!(!chat.interrupts_live());
    // Nothing runs: nothing to end.
    assert!(!chat.end_turn());
    assert!(chat.is_running());

    assert!(chat.send("run", &[], &[]));
    until(&rx, |e| matches!(e, ChatEvent::Tool { .. }));
    let read = || std::fs::read_to_string(&pids).unwrap_or_default();
    eventually("the tool started", || read().ends_with('\n'));
    let tool: i32 = read().trim().parse().unwrap();
    assert!(alive(tool) && alive(chat.pid() as i32));

    assert!(chat.end_turn());
    // A second Stop, and a message to the ending process, do nothing.
    assert!(!chat.end_turn());
    assert!(!chat.send("late", &[], &[]));
    let told = until(&rx, idle);
    assert!(told
        .iter()
        .any(|e| matches!(e, ChatEvent::Notice { text, .. } if text == "Interrupted")));
    assert!(told
        .iter()
        .any(|e| matches!(e, ChatEvent::TurnEnd { error: None, .. })));

    assert!(chat.exit_waiter()(Duration::from_secs(10)));
    eventually("the tool ended", || !alive(tool));
    // Its exit is no news: the next process must not be marked stopped by it.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rx.try_iter().count(), 0);

    let (next, rx) = start(&pids, Some(&id));
    assert!(next.send("hello", &[], &[]));
    let answer = until(&rx, idle);
    assert!(answer
        .iter()
        .any(|e| matches!(e, ChatEvent::Text { delta, .. } if delta == "in new-1")));
}

fn pids_in(path: &Path) -> Vec<i32> {
    let s = std::fs::read_to_string(path).unwrap_or_default();
    s.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// Closing a chat (or the Running page's Stop) mid-turn: its tool goes too, though it leads a
/// group of its own, ignores the first signal and starts new processes after agy is gone.
#[test]
fn closing_a_chat_ends_its_tools_and_what_they_start_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    let (chat, rx) = start(&pids, None);
    assert!(chat.send("steps", &[], &[]));
    eventually("the tool started", || pids_in(&pids).len() >= 2);
    drop(chat);
    eventually("all ended", || !pids_in(&pids).iter().any(|p| alive(*p)));
    let n = pids_in(&pids).len();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(pids_in(&pids).len(), n, "a step came after the kill");
    // Quiet, as a stop the app asked for is.
    assert!(!rx.try_iter().any(|e| matches!(e, ChatEvent::Exit { .. })));
}

#[test]
fn quitting_waits_shortly_for_the_tools_to_be_gone() {
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    let (chat, _rx) = start(&pids, None);
    assert!(chat.send("run", &[], &[]));
    eventually("the tool started", || pids_in(&pids).len() == 1);
    let at = Instant::now();
    chat.stop_for_quit().expect("something to wait for")();
    assert!(at.elapsed() < Duration::from_millis(1500));
    eventually("the tool ended", || !alive(pids_in(&pids)[0]));
    assert!(chat.stop_for_quit().is_none());
}

/// A chat closed just before the app quits is waited for too, within the one limit.
#[test]
fn quitting_waits_for_a_chat_closed_just_before() {
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    let (chat, _rx) = start(&pids, None);
    assert!(chat.send("run", &[], &[]));
    eventually("the tool started", || pids_in(&pids).len() == 1);
    drop(chat);
    let at = Instant::now();
    let waits = ChatSession::ending_for_quit();
    assert!(!waits.is_empty());
    waits.into_iter().for_each(|w| w());
    assert!(at.elapsed() < Duration::from_millis(1700));
    eventually("the tool ended", || !alive(pids_in(&pids)[0]));
}
