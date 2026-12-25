//! A one-off answer (#275) against shell stand-ins for claude and codex.
#![cfg(unix)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use wraithgrid_chat::one_off::{ask, OneOffError};
use wraithgrid_chat::*;

/// One test at a time: a script being written while another test forks can't be run ("Text file
/// busy").
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn fake(dir: &Path, script: &str) -> ChatLaunch {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("cli");
    std::fs::write(&bin, format!("#!/bin/sh\n{script}")).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut l = ChatLaunch::new(&bin, dir);
    // What the pane and the user add to a chat must not reach it.
    l.args = vec!["--pane-arg".into()];
    l.extra_args = vec!["--extra-arg".into()];
    l.config_dir = Some("/accounts/work".into());
    l.stop_grace = Duration::from_millis(300);
    l.env
        .insert("OUT".into(), dir.to_string_lossy().into_owned());
    l
}

/// Says "feat: x"; "use a tool" makes it call one, "wait" leaves a child running and says nothing.
const CLAUDE: &str = r#"
printf '%s\n' "$@" > "$OUT/args"; echo "$CLAUDE_CONFIG_DIR $CLAUDE_CODE_SAFE_MODE" > "$OUT/env"
while IFS= read -r line; do case "$line" in
  *'"type":"user"'*'use a tool'*)
    echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}' ;;
  *'"type":"user"'*wait*) sleep 60 & echo $! > "$OUT/child"; echo $$ > "$OUT/pid"; wait ;;
  *'"type":"user"'*fail*) echo '{"type":"result","subtype":"error","is_error":true,"result":"Usage limit reached"}' ;;
  *'"type":"user"'*)
    echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"feat: x"}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.001,"usage":{"input_tokens":5,"output_tokens":3}}' ;;
esac; done
"#;

const CODEX: &str = r#"
printf '%s\n' "$@" > "$OUT/args"; echo "$CODEX_HOME" > "$OUT/env"
id() { printf '%s' "$1" | sed -E 's/.*"id":([0-9]+).*/\1/'; }
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$OUT/in"; n=$(id "$line")
  case "$line" in
  *'"method":"initialize"'*) echo "{\"id\":$n,\"result\":{}}" ;;
  *'"method":"config/read"'*) echo "{\"id\":$n,\"result\":{\"config\":{\"mcp_servers\":{\"git hub\":{\"command\":\"x\"}}}}}" ;;
  *'"method":"model/list"'*) echo "{\"id\":$n,\"result\":{\"data\":[{\"id\":\"big\"},{\"id\":\"gpt-6-luna\"}]}}" ;;
  *'"method":"thread/start"'*) echo "{\"id\":$n,\"result\":{\"thread\":{\"id\":\"th\"},\"model\":\"big\"}}" ;;
  *'"method":"turn/start"'*)
    echo "{\"id\":$n,\"result\":{}}"
    echo '{"method":"turn/started","params":{"turn":{"id":"tu"}}}'
    echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"a","text":"Reading the changes."}}}'
    echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"b","text":"fix: y"}}}'
    echo '{"method":"turn/completed","params":{"turn":{"id":"tu","status":"completed"}}}' ;;
  esac
done
"#;

fn go(cli: &str, l: ChatLaunch, prompt: &str) -> Result<String, OneOffError> {
    ask(cli, l, None, prompt, &AtomicBool::new(false)).map(|a| a.text)
}

#[test]
fn claude_answers_with_no_tools_and_keeps_no_session() {
    let _alone = alone();
    let t = tempfile::tempdir().unwrap();
    let a = ask(
        "claude",
        fake(t.path(), CLAUDE),
        None,
        "hi",
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(a.text, "feat: x");
    assert_eq!(a.usage.unwrap().output, 3);
    let args = std::fs::read_to_string(t.path().join("args")).unwrap();
    assert!(
        args.contains("--tools\n\n--strict-mcp-config\n--no-session-persistence\n"),
        "{args}"
    );
    assert!(args.contains("--model\nhaiku\n"), "{args}");
    for never in [
        "dangerously",
        "--resume",
        "--continue",
        "pane-arg",
        "extra-arg",
    ] {
        assert!(!args.contains(never), "{never}: {args}");
    }
    let env = std::fs::read_to_string(t.path().join("env")).unwrap();
    assert_eq!(env.trim(), "/accounts/work 1");
}

#[test]
fn codex_answers_on_a_thread_kept_nowhere_with_its_servers_off() {
    let _alone = alone();
    let t = tempfile::tempdir().unwrap();
    // `$name` attaches a skill in a chat; in a diff it is only text.
    assert_eq!(
        go("codex", fake(t.path(), CODEX), "echo $deploy").unwrap(),
        "fix: y"
    );
    let read = |f: &str| std::fs::read_to_string(t.path().join(f)).unwrap();
    assert_eq!(read("env").trim(), "/accounts/work");
    assert!(read("args").starts_with("app-server\n-c\nfeatures.shell_tool=false\n"));
    let sent: Vec<Value> = read("in")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let params = |m: &str| sent.iter().find(|v| v["method"] == m).unwrap()["params"].clone();
    let thread = params("thread/start");
    assert_eq!(thread["ephemeral"], true);
    assert_eq!(thread["sandbox"], "read-only");
    assert_eq!(thread["approvalPolicy"], "never");
    assert_eq!(
        thread["config"]["mcp_servers"],
        json!({ "git hub": { "enabled": false } })
    );
    let turn = params("turn/start");
    assert_eq!(turn["model"], "gpt-6-luna");
    assert_eq!(turn["effort"], "low");
    assert_eq!(turn["approvalPolicy"], "never");
    assert_eq!(turn["sandboxPolicy"]["type"], "readOnly");
    assert_eq!(turn["input"].as_array().unwrap().len(), 1);
    assert!(!sent.iter().any(|v| v["method"] == "skills/list"));
}

#[test]
fn a_tool_or_a_failure_gives_no_answer() {
    let _alone = alone();
    let t = tempfile::tempdir().unwrap();
    let why = |p: &str| match go("claude", fake(t.path(), CLAUDE), p) {
        Err(OneOffError::Failed(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(why("use a tool").contains("tool"));
    assert_eq!(why("fail"), "Usage limit reached");
    assert!(matches!(
        go("claude", fake(t.path(), "echo 'no such option' >&2; exit 1"), "hi"),
        Err(OneOffError::Failed(w)) if w == "no such option"
    ));
    // CLIs that can't be started without their tools are not started at all.
    std::fs::remove_file(t.path().join("args")).unwrap();
    for cli in ["agy", "qwen", "gemini"] {
        assert!(go(cli, fake(t.path(), CLAUDE), "hi").is_err());
    }
    assert!(!t.path().join("args").exists());
}

#[test]
fn stop_ends_the_process_and_what_it_started() {
    let _alone = alone();
    let t = tempfile::tempdir().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (l, flag) = (fake(t.path(), CLAUDE), stop.clone());
    let run = std::thread::spawn(move || ask("claude", l, None, "wait", &flag));
    let until = Instant::now() + Duration::from_secs(10);
    let pid = loop {
        let text = std::fs::read_to_string(t.path().join("pid")).unwrap_or_default();
        if let Ok(pid) = text.trim().parse::<i32>() {
            break pid;
        }
        assert!(Instant::now() < until, "never started");
        std::thread::sleep(Duration::from_millis(20));
    };
    let child = std::fs::read_to_string(t.path().join("child")).unwrap();
    let child: i32 = child.trim().parse().unwrap();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(run.join().unwrap(), Err(OneOffError::Stopped));
    // SAFETY: signal 0 sends nothing; it only asks whether the process is there.
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    while alive(pid) || alive(child) {
        assert!(Instant::now() < until, "still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}
