//! Sessions the CLIs keep on disk (claude's projects folder, codex's rollouts), listed for a
//! project and opened as entries. Fake session files in temp dirs only.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use beekumi_chat::cli_sessions::{
    claude_dir_name, claude_session_saved, merge_sessions, read_head, read_transcript,
    scan_account, view_with, CliAccount, CliSession, ProjectFolder, SessionCache, SessionCli,
    TranscriptEntry, HEAD_BYTES, PER_ACCOUNT_MAX,
};
use beekumi_chat::{ChatEvent, ChatItem, ChatThread};
use serde_json::json;

const SID: &str = "bb740a2b-b0b4-422a-b18f-89ef6a25b391";
const SID2: &str = "0c5e4a52-6d2d-4c39-9a8e-1f2b3c4d5e6f";
const THREAD: &str = "019a1b2c-3d4e-7f80-9a1b-2c3d4e5f6a7b";

struct Env {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    project: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    // Canonical, so the folder in the files matches the folder we pass (macOS /var → /private).
    let base = fs::canonicalize(tmp.path()).unwrap();
    let project = base.join("code").join("my.app");
    fs::create_dir_all(&project).unwrap();
    Env {
        _tmp: tmp,
        base,
        project,
    }
}

fn folder(p: &Path) -> ProjectFolder {
    ProjectFolder {
        configured: p.to_string_lossy().into_owned(),
        path: p.to_path_buf(),
    }
}

fn account(dir: &Path, cli: SessionCli) -> CliAccount {
    fs::create_dir_all(dir).unwrap();
    CliAccount {
        id: "acc1".into(),
        cli,
        dir: dir.to_path_buf(),
    }
}

fn jsonl(lines: &[serde_json::Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// A claude session the way claude 2.1 writes one (trimmed to the fields we read).
fn claude_session(cwd: &Path, prompt: &str) -> String {
    let cwd = cwd.to_string_lossy();
    jsonl(&[
        json!({"type":"summary","summary":"old","leafUuid":"x"}),
        json!({"type":"user","isMeta":true,"cwd":cwd,"timestamp":"2026-12-01T10:00:00.000Z",
               "message":{"role":"user","content":"<local-command-caveat>Caveat: ignore</local-command-caveat>"}}),
        json!({"type":"user","cwd":cwd,"sessionId":SID,"timestamp":"2026-12-01T10:00:01.000Z",
               "message":{"role":"user","content":prompt}}),
        json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-01T10:00:02.000Z",
               "message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Looking."}]}}),
        json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-01T10:00:03.000Z",
               "message":{"id":"msg_1","role":"assistant","content":[
                   {"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}}]}}),
        json!({"type":"user","cwd":cwd,"timestamp":"2026-12-01T10:00:04.000Z",
               "message":{"role":"user","content":[
                   {"type":"tool_result","tool_use_id":"toolu_1","content":"a.txt"}]}}),
        json!({"type":"assistant","cwd":cwd,"timestamp":"2026-12-01T10:00:05.000Z",
               "message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Done."}]}}),
    ])
}

fn write_claude(acc: &Path, cwd: &Path, id: &str, body: &str) -> PathBuf {
    let dir = acc.join("projects").join(claude_dir_name(cwd));
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join(format!("{id}.jsonl"));
    fs::write(&f, body).unwrap();
    f
}

fn codex_rollout(cwd: &Path, id: &str) -> String {
    jsonl(&[
        json!({"timestamp":"2026-12-02T08:00:00.000Z","type":"session_meta",
               "payload":{"id":id,"timestamp":"2026-12-02T08:00:00.000Z","cwd":cwd,
                          "originator":"codex_cli_rs","cli_version":"0.164.0"}}),
        json!({"timestamp":"2026-12-02T08:00:01.000Z","type":"response_item",
               "payload":{"type":"message","role":"user","content":[
                   {"type":"input_text","text":"<environment_context>\n  <cwd>x</cwd>\n</environment_context>"}]}}),
        json!({"timestamp":"2026-12-02T08:00:01.000Z","type":"response_item",
               "payload":{"type":"message","role":"user","content":[
                   {"type":"input_text","text":"add a readme"}]}}),
        json!({"timestamp":"2026-12-02T08:00:01.000Z","type":"event_msg",
               "payload":{"type":"user_message","message":"add a readme","images":[]}}),
        json!({"timestamp":"2026-12-02T08:00:02.000Z","type":"response_item",
               "payload":{"type":"function_call","name":"shell","call_id":"call_1",
                          "arguments":"{\"command\":[\"bash\",\"-lc\",\"ls\"]}"}}),
        json!({"timestamp":"2026-12-02T08:00:03.000Z","type":"response_item",
               "payload":{"type":"function_call_output","call_id":"call_1",
                          "output":"{\"output\":\"Cargo.toml\\n\",\"metadata\":{\"exit_code\":0}}"}}),
        json!({"timestamp":"2026-12-02T08:00:04.000Z","type":"event_msg",
               "payload":{"type":"agent_message","message":"Added README.md."}}),
        json!({"timestamp":"2026-12-02T08:00:04.000Z","type":"response_item",
               "payload":{"type":"message","role":"assistant","content":[
                   {"type":"output_text","text":"Added README.md."}]}}),
    ])
}

fn write_codex(acc: &Path, day: &str, cwd: &Path, id: &str) -> PathBuf {
    let dir = acc.join("sessions").join(day);
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join(format!("rollout-2026-12-02T08-00-00-{id}.jsonl"));
    fs::write(&f, codex_rollout(cwd, id)).unwrap();
    f
}

#[test]
fn lists_claude_sessions_of_the_project_folder_with_title_times_and_count() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    write_claude(
        &acc.dir,
        &e.project,
        SID,
        &claude_session(&e.project, "fix the\n  build"),
    );
    // Another folder's session is not listed.
    let other = e.base.join("elsewhere");
    write_claude(&acc.dir, &other, SID2, &claude_session(&other, "other"));

    let rows = scan_account(&acc, &[folder(&e.project)]);
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(r.cli, SessionCli::Claude);
    assert_eq!(r.session_id, SID);
    assert_eq!(r.account_id, "acc1");
    assert_eq!(r.title, "fix the build");
    assert_eq!(r.started_at, Some(1_796_119_200_000));
    assert!(r.modified_at > 0);
    // One prompt and one answer (three lines of the same message).
    assert_eq!(r.messages, Some(2));
    assert_eq!(r.cwd, e.project.to_string_lossy());
}

#[test]
fn skips_claude_files_without_a_typed_message_and_ones_from_a_folder_with_the_same_name() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    let only_meta = jsonl(&[json!({"type":"summary","summary":"x","leafUuid":"y"})]);
    write_claude(&acc.dir, &e.project, SID, &only_meta);
    // `/code/my-app` encodes like `/code/my.app`: its own cwd says it is not ours.
    let twin = e.base.join("code").join("my-app");
    write_claude(&acc.dir, &e.project, SID2, &claude_session(&twin, "twin"));
    assert_eq!(claude_dir_name(&twin), claude_dir_name(&e.project));
    assert!(scan_account(&acc, &[folder(&e.project)]).is_empty());
}

#[test]
fn a_claude_file_without_a_cwd_counts_for_the_folder_its_name_stands_for() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    // What tests/fixtures/fake-claude-chat.sh appends: the input line only.
    let body = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hello\"}]}}\n";
    write_claude(&acc.dir, &e.project, SID, body);
    let rows = scan_account(&acc, &[folder(&e.project)]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "hello");
    assert_eq!(rows[0].started_at, None);
}

#[test]
fn lists_codex_rollouts_whose_meta_names_the_folder() {
    let e = env();
    let acc = account(&e.base.join("accounts/codex"), SessionCli::Codex);
    write_codex(&acc.dir, "2026/12/02", &e.project, THREAD);
    write_codex(
        &acc.dir,
        "2026/12/01",
        &e.base.join("elsewhere"),
        "019a1b2c-0000-7f80-9a1b-2c3d4e5f6a7b",
    );
    // A rollout whose name does not end with its id can't be resumed by it: left out.
    let bad = acc
        .dir
        .join("sessions/2026/12/02/rollout-2026-12-02T09-00-00-other.jsonl");
    fs::write(
        &bad,
        codex_rollout(&e.project, "019a1b2c-1111-7f80-9a1b-2c3d4e5f6a7b"),
    )
    .unwrap();

    let rows = scan_account(&acc, &[folder(&e.project)]);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let r = &rows[0];
    assert_eq!(r.cli, SessionCli::Codex);
    assert_eq!(r.session_id, THREAD);
    assert_eq!(r.title, "add a readme");
    assert_eq!(r.started_at, Some(1_796_198_400_000));
    assert_eq!(r.messages, Some(2));
}

#[test]
fn lists_worktree_folders_too_and_gives_back_the_folder_as_configured() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    let tree = e.base.join(".beekumi/worktrees/my.app/feat-x");
    fs::create_dir_all(&tree).unwrap();
    write_claude(
        &acc.dir,
        &tree,
        SID,
        &claude_session(&tree, "on the branch"),
    );
    let folders = [
        folder(&e.project),
        ProjectFolder {
            configured: "~/.beekumi/worktrees/my.app/feat-x".into(),
            path: tree.clone(),
        },
    ];
    let rows = scan_account(&acc, &folders);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cwd, "~/.beekumi/worktrees/my.app/feat-x");
}

#[test]
fn merge_drops_known_ids_and_duplicates_and_sorts_newest_first() {
    let row = |id: &str, acc: &str, at: i64| CliSession {
        cli: SessionCli::Claude,
        account_id: acc.into(),
        session_id: id.into(),
        title: id.into(),
        started_at: None,
        modified_at: at,
        messages: None,
        cwd: "/p".into(),
    };
    let known: HashSet<String> = ["open-chat".to_string()].into();
    let rows = merge_sessions(
        vec![
            vec![row("a", "x", 10), row("open-chat", "x", 50)],
            vec![row("a", "y", 99), row("b", "y", 20)],
        ],
        &known,
    );
    let got: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r.session_id.as_str(), r.account_id.as_str()))
        .collect();
    assert_eq!(got, [("b", "y"), ("a", "x")]);
}

#[test]
fn keeps_the_newest_200_per_account() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    let body = claude_session(&e.project, "hi");
    for n in 0..(PER_ACCOUNT_MAX + 5) {
        write_claude(&acc.dir, &e.project, &format!("s-{n:04}"), &body);
    }
    assert_eq!(
        scan_account(&acc, &[folder(&e.project)]).len(),
        PER_ACCOUNT_MAX
    );
}

#[cfg(unix)]
#[test]
fn never_follows_a_symlink_out_of_the_account_dir() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    // The real file lives outside the account; a link to it sits where claude's file would.
    let outside = e.base.join("secret.jsonl");
    fs::write(&outside, claude_session(&e.project, "not yours")).unwrap();
    let dir = acc.dir.join("projects").join(claude_dir_name(&e.project));
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join(format!("{SID}.jsonl"))).unwrap();
    // A linked project folder is skipped as well.
    let other_dir = e.base.join("linked");
    fs::create_dir_all(&other_dir).unwrap();
    fs::write(
        other_dir.join(format!("{SID2}.jsonl")),
        claude_session(&e.project, "also not yours"),
    )
    .unwrap();
    let tree = e.base.join("tree");
    std::os::unix::fs::symlink(
        &other_dir,
        acc.dir.join("projects").join(claude_dir_name(&tree)),
    )
    .unwrap();

    let folders = [folder(&e.project), folder(&tree)];
    assert!(scan_account(&acc, &folders).is_empty());
    assert!(read_transcript(&acc, &folders, SID).is_err());
    assert!(read_transcript(&acc, &folders, SID2).is_err());
}

#[test]
fn reads_only_the_head_of_a_large_file() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    let mut body = claude_session(&e.project, "big one");
    let filler = json!({"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"x".repeat(4000)}]}});
    while body.len() < 4 << 20 {
        body.push_str(&format!("{filler}\n"));
    }
    let f = write_claude(&acc.dir, &e.project, SID, &body);
    let (head, whole) = read_head(&f, HEAD_BYTES).unwrap();
    assert!(!whole);
    assert!(head.len() as u64 <= HEAD_BYTES);
    assert!(head.ends_with('\n'), "cut after a whole line");
    let rows = scan_account(&acc, &[folder(&e.project)]);
    assert_eq!(rows[0].title, "big one");
    assert_eq!(rows[0].messages, None, "no count from a part of the file");
}

#[test]
fn opens_a_claude_session_as_user_messages_and_events() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    write_claude(
        &acc.dir,
        &e.project,
        SID,
        &claude_session(&e.project, "fix the build"),
    );
    let (entries, cwd) = read_transcript(&acc, &[folder(&e.project)], SID).unwrap();
    assert_eq!(cwd, e.project.to_string_lossy());
    assert!(
        matches!(&entries[0], TranscriptEntry::User { user, at: Some(_) } if user == "fix the build")
    );
    let texts: Vec<(String, String)> = entries
        .iter()
        .filter_map(|e| match e {
            TranscriptEntry::Event {
                event: ChatEvent::Text { id, delta },
                ..
            } => Some((id.clone(), delta.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 2);
    assert_ne!(texts[0].0, texts[1].0, "each saved block gets its own id");
    assert_eq!(texts[1].1, "Done.");
    assert!(entries.iter().any(|e| matches!(e,
        TranscriptEntry::Event { event: ChatEvent::Tool { id, subtitle, .. }, .. }
            if id == "toolu_1" && subtitle == "ls")));
    assert!(entries.iter().any(|e| matches!(e,
        TranscriptEntry::Event { event: ChatEvent::ToolResult { id, output, .. }, .. }
            if id == "toolu_1" && output == "a.txt")));
    // The shape the window reads.
    let v = serde_json::to_value(&entries[0]).unwrap();
    assert_eq!(v["user"], "fix the build");
    let v = serde_json::to_value(&entries[1]).unwrap();
    assert_eq!(v["event"]["t"], "text");
}

#[test]
fn opens_a_codex_rollout_from_its_events() {
    let e = env();
    let acc = account(&e.base.join("accounts/codex"), SessionCli::Codex);
    write_codex(&acc.dir, "2026/12/02", &e.project, THREAD);
    let (entries, _) = read_transcript(&acc, &[folder(&e.project)], THREAD).unwrap();
    let users: Vec<&str> = entries
        .iter()
        .filter_map(|e| match e {
            TranscriptEntry::User { user, .. } => Some(user.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["add a readme"], "no environment context, no repeat");
    assert!(entries.iter().any(|e| matches!(e,
        TranscriptEntry::Event { event: ChatEvent::Tool { id, subtitle, .. }, .. }
            if id == "call_1" && subtitle == "ls")));
    assert!(entries.iter().any(|e| matches!(e,
        TranscriptEntry::Event { event: ChatEvent::ToolResult { output, .. }, .. }
            if output == "Cargo.toml\n")));
    let answers = entries
        .iter()
        .filter(|e| {
            matches!(
                e,
                TranscriptEntry::Event {
                    event: ChatEvent::Text { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(answers, 1);
    // Another folder's project can't open it.
    let other = e.base.join("elsewhere");
    assert!(read_transcript(&acc, &[folder(&other)], THREAD).is_err());
}

#[test]
fn refuses_ids_that_are_not_plain_tokens() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    assert!(read_transcript(&acc, &[folder(&e.project)], "../../etc/passwd").is_err());
}

#[test]
fn the_cache_sees_a_new_session() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    let folders = [folder(&e.project)];
    let cache = SessionCache::new();
    write_claude(
        &acc.dir,
        &e.project,
        SID,
        &claude_session(&e.project, "one"),
    );
    assert_eq!(cache.scan(&acc, &folders).len(), 1);
    // A new file changes the folder's mtime; make sure it is a different one.
    let dir = acc.dir.join("projects").join(claude_dir_name(&e.project));
    let before = fs::metadata(&dir).unwrap().modified().unwrap();
    write_claude(
        &acc.dir,
        &e.project,
        SID2,
        &claude_session(&e.project, "two"),
    );
    let after = fs::metadata(&dir).unwrap().modified().unwrap();
    if after != before {
        assert_eq!(cache.scan(&acc, &folders).len(), 2);
    }
}

#[test]
fn what_the_cli_wrote_joins_the_saved_view() {
    let e = env();
    let acc = account(&e.base.join("accounts/work"), SessionCli::Claude);
    write_claude(
        &acc.dir,
        &e.project,
        SID,
        &claude_session(&e.project, "fix the build"),
    );
    assert!(claude_session_saved(&acc.dir, SID));
    assert!(!claude_session_saved(&acc.dir, SID2));
    let (entries, _) = read_transcript(&acc, &[folder(&e.project)], SID).unwrap();
    let asked = |view: &str| {
        let thread = ChatThread::parse(Some(view));
        assert_eq!(thread.session_id.as_deref(), Some(SID));
        let texts = thread.items.iter().filter_map(|i| match i {
            ChatItem::User { text, .. } => Some(text.clone()),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    // No view yet: all of it.
    let all = view_with(None, None, &entries, SID).unwrap();
    assert_eq!(asked(&all)[0], "fix the build");
    // Saved after the last entry: nothing new, and nothing twice.
    assert_eq!(view_with(Some(&all), Some(i64::MAX), &entries, SID), None);
    // One more message in the CLI, after the chat was saved; what waits in the chat stays.
    let mut more = entries.clone();
    more.push(TranscriptEntry::User {
        at: Some(i64::MAX - 1),
        user: "and the tests".into(),
    });
    let mut old: serde_json::Value = serde_json::from_str(&all).unwrap();
    old["seed"] = json!("notes");
    let next = view_with(Some(&old.to_string()), Some(i64::MAX - 2), &more, SID).unwrap();
    let (before, after) = (asked(&all), asked(&next));
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().unwrap(), "and the tests");
    assert!(next.contains("\"seed\":\"notes\""));
}
