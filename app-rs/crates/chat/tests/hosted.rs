//! Chats in the background host (ADR 0006), from the window's side: the host's own code
//! (`host-rs/src/chats.rs`) behind a socket pair, fake CLIs that play the recordings of the real
//! ones and check what they are sent, and windows that crash at every point.
#![cfg(unix)]

#[allow(dead_code)]
#[path = "../../../../host-rs/src/chat_frames.rs"]
mod chat_frames;
#[allow(dead_code)]
#[path = "../../../../host-rs/src/chat_log.rs"]
mod chat_log;
#[allow(dead_code)]
#[path = "../../../../host-rs/src/chats.rs"]
mod chats;
mod play;
#[allow(dead_code)]
#[path = "../../../../host-rs/src/protocol.rs"]
mod protocol;
#[allow(dead_code)]
#[path = "../src/tree.rs"]
mod tree;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use play::{play, recording, same, Act, User};
use serde_json::{json, Value};
use wraithgrid_chat::live::{restore, with_live};
use wraithgrid_chat::*;
use wraithgrid_core::host::client::{MismatchChoice, PaneHost, PaneHostDeps};

// ---- A host ----------------------------------------------------------------------------------

type Conns = Arc<Mutex<HashMap<u64, UnixStream>>>;

/// The host without its panes: hello, list, and the chats as they are.
struct Server {
    chats: Arc<chats::Chats>,
    conns: Conns,
    /// None: nothing listens there any more.
    up: Mutex<bool>,
    next: AtomicU64,
}

impl Server {
    fn start(dir: &Path) -> Arc<Server> {
        let conns: Conns = Arc::default();
        let to = conns.clone();
        let send = Box::new(move |client: u64, f: &Value| {
            let sock = to
                .lock()
                .unwrap()
                .get(&client)
                .map(|s| s.try_clone().unwrap());
            if let Some(mut s) = sock {
                let _ = s.write_all(format!("{f}\n").as_bytes());
            }
        });
        Arc::new(Server {
            chats: chats::Chats::new(dir.join("logs"), send, Box::new(|| {})),
            conns,
            up: Mutex::new(true),
            next: AtomicU64::new(1),
        })
    }

    fn connect(self: &Arc<Self>) -> std::io::Result<UnixStream> {
        if !*self.up.lock().unwrap() {
            return Err(std::io::ErrorKind::ConnectionRefused.into());
        }
        let (client, server) = UnixStream::pair()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.conns.lock().unwrap().insert(id, server.try_clone()?);
        let me = self.clone();
        std::thread::spawn(move || {
            let mut out = server.try_clone().unwrap();
            for l in BufReader::new(server).lines().map_while(Result::ok) {
                let v: Value = serde_json::from_str(&l).unwrap();
                let reply = match v["t"].as_str().unwrap() {
                    "hello" => protocol::welcome("9.9.9", 1),
                    "list" => protocol::reply(
                        v["id"].as_u64().unwrap(),
                        json!({ "ok": true, "panes": [], "chats": me.chats.list() }),
                    ),
                    "config" => continue,
                    _ => {
                        assert!(me.chats.handle(id, &v), "a frame the host drops: {l:.200}");
                        continue;
                    }
                };
                let _ = out.write_all(format!("{reply}\n").as_bytes());
            }
            me.conns.lock().unwrap().remove(&id);
            me.chats.disconnected(id);
        });
        Ok(client)
    }

    /// Breaks every connection, as a crashed window or a cut link does.
    fn cut(&self) {
        // Also one just being made.
        until("the connections to go", || {
            let conns = self.conns.lock().unwrap();
            for s in conns.values() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            conns.is_empty().then_some(())
        });
    }

    /// A window's link to it, until `dead`.
    fn link(self: &Arc<Self>, dead: Arc<AtomicBool>) -> Arc<PaneHost> {
        let me = self.clone();
        PaneHost::new(PaneHostDeps {
            connect: Box::new(move || {
                if dead.load(Ordering::Relaxed) {
                    return Err(std::io::ErrorKind::ConnectionRefused.into());
                }
                let s = me.connect()?;
                // Died meanwhile: a real window's threads die with it.
                if dead.load(Ordering::Relaxed) {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
                Ok((Box::new(s.try_clone()?), Box::new(s)))
            }),
            start: Box::new(|| Err("no host here".into())),
            read_token: Box::new(|| Ok("t".into())),
            app_version: "1".into(),
            on_event: Arc::new(|_| {}),
            on_mismatch: Box::new(|_, _| MismatchChoice::Keep),
            start_timeout: Duration::from_millis(200),
            hello_timeout: Duration::from_secs(5),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.chats.stop_all();
    }
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---- A CLI -----------------------------------------------------------------------------------

/// Says line i of `$1` once it was sent as many lines as that one starts with, and writes down
/// what it was sent in `$2`.
const CLI: &str = r#"
[ "$3" = models ] && exit 0
got=0
while IFS=' ' read -r need text <&3; do
  while [ $got -lt $need ]; do
    IFS= read -r l || exit 0
    printf '%s\n' "$l" >> "$2"
    got=$((got+1))
  done
  printf '%s\n' "$text"
done 3< "$1"
while IFS= read -r l; do printf '%s\n' "$l" >> "$2"; done"#;

struct Tmp(PathBuf);

impl Tmp {
    fn new(what: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("wghosted-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sh(script: &str, args: &[&Path]) -> ChatLaunch {
    let mut l = ChatLaunch::new("/bin/sh", std::env::temp_dir());
    l.args = vec!["-c".into(), script.into(), "fake".into()];
    l.args
        .extend(args.iter().map(|p| p.to_string_lossy().into_owned()));
    l.stop_grace = Duration::from_millis(300);
    l
}

// ---- A window --------------------------------------------------------------------------------

/// What `chat_view.rs` does with a session: takes events, folds them, saves, sends.
struct Window {
    cli: &'static str,
    dead: Arc<AtomicBool>,
    session: ChatSession,
    thread: ChatThread,
    woken: mpsc::Receiver<()>,
    file: PathBuf,
}

impl Window {
    fn open(cli: &'static str, s: &Arc<Server>, launch: ChatLaunch, dir: &Path) -> Window {
        let (tx, woken) = mpsc::channel();
        let dead: Arc<AtomicBool> = Arc::default();
        let session = ChatSession::open(
            s.link(dead.clone()),
            "p1",
            launch,
            play::adapter_new(cli),
            {
                let tx = Mutex::new(tx);
                move || {
                    let _ = tx.lock().unwrap().send(());
                }
            },
        )
        .unwrap();
        until("the CLI to start", || (session.pid() != 0).then_some(()));
        let mut w = Window {
            cli,
            dead,
            session,
            thread: ChatThread::new(),
            woken,
            file: dir.join("view.json"),
        };
        w.save();
        w
    }

    /// The saved view opened again; None when its chat can't be read from it.
    fn reopen(cli: &'static str, s: &Arc<Server>, dir: &Path) -> Option<Window> {
        let file = dir.join("view.json");
        let raw = std::fs::read_to_string(&file).unwrap();
        let mut thread = ChatThread::parse(Some(&raw));
        let saved = restore(Some(&raw), cli, &mut thread).session?;
        let (tx, woken) = mpsc::channel();
        let tx = Mutex::new(tx);
        let wake = move || {
            let _ = tx.lock().unwrap().send(());
        };
        let dead: Arc<AtomicBool> = Arc::default();
        let host = s.link(dead.clone());
        let session = ChatSession::join(host, &saved, chat_adapter_for(cli)?, None, wake)?;
        Some(Window {
            cli,
            dead,
            session,
            thread,
            woken,
            file,
        })
    }

    fn save(&mut self) {
        let c = self.session.checkpoint();
        let v = with_live(
            self.thread.serialize(),
            &self.thread,
            self.cli,
            Some(&c),
            &[],
        );
        std::fs::write(&self.file, v).unwrap();
        self.session.saved(&c);
        self.session.flush();
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::Send(text) => {
                self.thread.add_user_message(text, 0, 0);
                assert!(self.session.send(text, &[], &[]));
            }
            Act::Allow(id) => assert!(self.session.approve(&id, ApprovalDecision::Allow, None)),
            Act::Stop => self.session.interrupt(),
        }
        self.save();
    }

    /// Events as they come; None after `ms` without any.
    fn next(&mut self, max: usize, ms: u64) -> Option<Batch> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            let b = self.session.take(max);
            if !b.events.is_empty() || b.joined == Joined::Gone {
                return Some(b);
            }
            let left = end.saturating_duration_since(Instant::now());
            self.woken.recv_timeout(left).ok()?;
        }
    }

    fn joined(&mut self) -> Joined {
        let mut j = Joined::Not;
        until("the chat to be caught up", || {
            let b = self.session.take(1000);
            for (e, at) in &b.events {
                self.thread.update(e, *at);
            }
            j = b.joined;
            (j != Joined::Not).then_some(())
        });
        j
    }

    /// Takes events until one is `done`.
    fn until(&mut self, what: &str, done: impl Fn(&ChatEvent) -> bool) {
        until(what, || {
            let b = self.session.take(1);
            for (e, at) in &b.events {
                self.thread.update(e, *at);
            }
            b.events.iter().any(|(e, _)| done(e)).then_some(())
        });
    }

    /// The window dies: nothing is saved or said any more.
    fn crash(self, s: &Arc<Server>) {
        self.dead.store(true, Ordering::Relaxed);
        drop(self.session);
        s.cut();
    }
}

fn idle(e: &ChatEvent) -> bool {
    *e == ChatEvent::Busy { busy: false }
}

/// The conversation without times, which differ from run to run.
fn plain(t: &ChatThread) -> Vec<ChatItem> {
    let mut items = t.items.clone();
    for i in &mut items {
        match i {
            ChatItem::User { at, .. } | ChatItem::Assistant { at, .. } => *at = None,
            ChatItem::Tool(t) => (t.at, t.end_at) = (None, None),
            _ => {}
        }
    }
    items
}

// ---- Tests -----------------------------------------------------------------------------------

/// Every recording, with the window lost after each `every`-th event taken and, between saves,
/// everything it had not saved lost too: the conversation and what the CLI was sent are those of
/// a window that was never closed.
fn survives(cli: &'static str, file: &str, every: usize) {
    let tmp = Tmp::new(&format!("{file}-{every}"));
    let server = Server::start(&tmp.0);
    // One adapter's state for both runs: agy's has a random part.
    let lines = recording(file);
    let whole = play(cli, &lines, play::adapter(cli), |a| a);
    let script = tmp.0.join("script");
    let steps: String = lines
        .iter()
        .zip(&whole.before)
        .map(|(l, n)| format!("{n} {l}\n"))
        .collect();
    std::fs::write(&script, &steps).unwrap();
    let sent = tmp.0.join("sent");
    std::fs::write(&sent, "").unwrap();

    let mut w = Window::open(cli, &server, sh(CLI, &[&script, &sent]), &tmp.0);
    if let Some(a) = User::first(cli) {
        w.act(a);
    }
    let total = whole.sent.len();
    let (mut crashes, mut n) = (0, 0);
    let end = Instant::now() + Duration::from_secs(20);
    // What the user has seen is part of the window, so it is read from the conversation.
    let user = |t: &ChatThread| User {
        turns: t
            .items
            .iter()
            .filter(|i| matches!(i, ChatItem::Turn { .. }))
            .count(),
        stopped: false,
    };
    let mut stops = 0;
    loop {
        assert!(
            Instant::now() < end,
            "{file}: still going, {n} events, {crashes} crashes, {:?}\nsent {}\n{:?}",
            w.session.take(0).joined,
            std::fs::read_to_string(&sent).unwrap().lines().count(),
            w.session.checkpoint().live.map(|l| (
                l["n"].clone(),
                l["s"].clone(),
                l["out"].clone(),
                l["turns"].clone()
            )),
        );
        let Some(b) = w.next(1, 400) else {
            let got = std::fs::read_to_string(&sent).unwrap().lines().count();
            if got >= total && !w.session.is_busy() {
                break;
            }
            continue;
        };
        assert!(b.joined != Joined::Gone, "{file}");
        for (e, at) in b.events {
            let mut u = user(&w.thread);
            u.stopped = stops > 0;
            w.thread.update(&e, at);
            if let Some(a) = u.sees(cli, &e) {
                stops += usize::from(a == Act::Stop);
                // The user acts on what is live, not on a replay of it.
                if b.joined == Joined::Not {
                    w.joined();
                }
                w.act(a);
            }
            n += 1;
            if n % (every * 3) == 0 {
                w.save();
            }
            if n % every == 0 && crashes < 25 {
                crashes += 1;
                w.crash(&server);
                w = Window::reopen(cli, &server, &tmp.0).expect("reopens");
            }
        }
    }
    assert!(crashes > 0, "{file}: {n} events");
    let got = std::fs::read_to_string(&sent).unwrap();
    let got: Vec<&str> = got.lines().collect();
    let want: Vec<&str> = whole.sent.iter().map(String::as_str).collect();
    same(&format!("{file}: sent"), &got, &want);
    // Some ids start with a random part of the adapter's.
    let rows = |items: Vec<ChatItem>| -> Vec<String> {
        items
            .iter()
            .map(|i| {
                let row = format!("{i:?}");
                match i.id().split_once(':') {
                    Some((run, _)) if cli != "codex" => row.replace(run, ""),
                    _ => row,
                }
            })
            .collect()
    };
    same(
        &format!("{file}: shown after {crashes} crashes"),
        &rows(plain(&w.thread)),
        &rows(plain(&whole.thread)),
    );
}

#[test]
fn claude_goes_on_through_crashes() {
    survives("claude", "claude-chat", 1);
    survives("claude", "claude-chat", 4);
    survives("claude", "claude-background", 2);
}

#[test]
fn codex_goes_on_through_crashes() {
    survives("codex", "codex-chat", 2);
    survives("codex", "codex-chat", 5);
}

#[test]
fn agy_goes_on_through_crashes() {
    survives("agy", "agy-chat", 3);
    survives("agy", "agy-denied", 1);
}

#[test]
fn qwen_goes_on_through_crashes() {
    survives("qwen", "qwen-chat", 1);
    survives("qwen", "qwen-chat", 3);
}

/// Like claude: "run it" asks first, "slow" says nothing until `$1` exists, "bye" ends it; the
/// rest is answered at once. What it was sent goes to `$2`.
const FAKE: &str = r#"
say() { printf '%s\n' "$1"; }
text() { say "{\"type\":\"assistant\",\"message\":{\"id\":\"$1\",\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}}"; }
result() { say '{"type":"result","subtype":"success","is_error":false}'; }
while IFS= read -r l; do
  printf '%s\n' "$l" >> "$2"
  case "$l" in
    *'"subtype":"initialize"'*) say '{"type":"system","subtype":"init","session_id":"s1","model":"m"}' ;;
    *'"behavior":"allow"'*) text ran; result ;;
    *'run it'*)
      say '{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls"}}]}}'
      say '{"type":"control_request","request_id":"rq1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"permission_suggestions":[],"tool_use_id":"tu1"}}' ;;
    *limit*) text started; until [ -e "$1" ]; do sleep 0.02; done
      say '{"type":"result","subtype":"success","is_error":true,"result":"You have hit your session limit"}' ;;
    *slow*) text started; until [ -e "$1" ]; do sleep 0.02; done; text finished; result ;;
    *bye*) text leaving; echo 'Error: gone' >&2; exit 4 ;;
    *'"type":"user"'*) n=$((n+1)); text "answer$n"; result ;;
  esac
done"#;

struct Fake {
    tmp: Tmp,
    server: Arc<Server>,
}

impl Fake {
    fn new(what: &str) -> Fake {
        let tmp = Tmp::new(what);
        let server = Server::start(&tmp.0);
        Fake { tmp, server }
    }

    fn launch(&self) -> ChatLaunch {
        sh(FAKE, &[&self.tmp.0.join("go"), &self.tmp.0.join("sent")])
    }

    fn open(&self) -> Window {
        let mut w = Window::open("claude", &self.server, self.launch(), &self.tmp.0);
        w.until("its name", |e| matches!(e, ChatEvent::Session { .. }));
        w
    }

    fn reopen(&self) -> Window {
        self.reopen_as("claude")
    }

    fn reopen_as(&self, cli: &'static str) -> Window {
        Window::reopen(cli, &self.server, &self.tmp.0).expect("a saved chat")
    }

    fn go(&self) {
        std::fs::write(self.tmp.0.join("go"), "").unwrap();
    }

    /// How often the CLI was sent a line with `text`.
    fn sent(&self, text: &str) -> usize {
        let all = std::fs::read_to_string(self.tmp.0.join("sent")).unwrap();
        all.lines().filter(|l| l.contains(text)).count()
    }
}

fn texts(t: &ChatThread) -> Vec<&str> {
    let text = |i: &'_ ChatItem| matches!(i, ChatItem::User { .. } | ChatItem::Assistant { .. });
    t.items
        .iter()
        .filter(|i| text(i))
        .map(|i| match i {
            ChatItem::User { text, .. } | ChatItem::Assistant { text, .. } => text.as_str(),
            _ => "",
        })
        .collect()
}

#[test]
fn a_turn_finishes_while_no_window_is_open() {
    let f = Fake::new("turn");
    let mut w = f.open();
    w.act(Act::Send("slow one"));
    w.until("the start", |e| matches!(e, ChatEvent::Text { .. }));
    w.save();
    w.crash(&f.server);
    f.go();
    std::thread::sleep(Duration::from_millis(200));

    let mut w = f.reopen();
    // As it was left, before a word from the host; and the user's turn comes only after.
    assert!(w.thread.busy);
    assert_eq!(texts(&w.thread), ["slow one", "started"]);
    assert_eq!(w.joined(), Joined::Live);
    assert!(!w.thread.busy && !w.session.is_busy());
    assert_eq!(texts(&w.thread), ["slow one", "started", "finished"]);
    w.act(Act::Send("more"));
    w.until("the answer", idle);
    assert_eq!(texts(&w.thread)[3..], ["more", "answer1"]);
}

#[test]
fn an_approval_is_still_open_after_a_crash_and_answered_once_by_the_user() {
    let f = Fake::new("approval");
    let mut w = f.open();
    w.act(Act::Send("run it"));
    w.until("the question", |e| matches!(e, ChatEvent::Approval { .. }));
    w.save();
    w.crash(&f.server);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(f.sent("behavior"), 0, "nobody answers for the user");

    let mut w = f.reopen();
    assert_eq!(w.thread.status(), ChatStatus::Approval);
    // Not before it has caught up: its number could be one the CLI has had.
    w.joined();
    assert_eq!(w.thread.status(), ChatStatus::Approval);
    w.act(Act::Allow("rq1".into()));
    // Lost right after: the answer went, and doesn't go twice.
    w.crash(&f.server);
    let mut w = f.reopen();
    w.joined();
    until("the end of the turn", || {
        w.joined();
        (!w.thread.busy).then_some(())
    });
    assert_eq!(texts(&w.thread), ["run it", "ran"]);
    assert_eq!(f.sent("behavior"), 1);
}

#[test]
fn a_message_saved_but_not_handed_over_goes_when_the_window_is_back() {
    let f = Fake::new("handover");
    let mut w = f.open();
    w.thread.add_user_message("hello", 0, 0);
    assert!(w.session.send("hello", &[], &[]));
    // The view is on disk with it; the app dies before it goes.
    let c = w.session.checkpoint();
    let v = with_live(w.thread.serialize(), &w.thread, "claude", Some(&c), &[]);
    std::fs::write(&w.file, v).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.sent("hello"), 0, "not before the save");
    w.crash(&f.server);

    let mut w = f.reopen();
    until("the answer", || {
        w.joined();
        (!w.thread.busy).then_some(())
    });
    assert_eq!(texts(&w.thread), ["hello", "answer1"]);
    assert_eq!(f.sent("hello"), 1);
}

#[test]
fn a_message_too_long_to_save_is_said_to_be_lost_if_it_is() {
    let f = Fake::new("long");
    let mut w = f.open();
    let image = ChatImage {
        media_type: ChatImageType::Png,
        data: "A".repeat(2_000_000),
        path: None,
    };
    w.thread.add_user_message("look", 1, 0);
    assert!(w.session.send("look", std::slice::from_ref(&image), &[]));
    let c = w.session.checkpoint();
    let v = with_live(w.thread.serialize(), &w.thread, "claude", Some(&c), &[]);
    assert!(v.len() < 100_000);
    std::fs::write(&w.file, v).unwrap();
    w.crash(&f.server);
    let mut w = f.reopen();
    w.joined();
    assert!(!w.thread.busy);
    let last = w.thread.items.last().unwrap();
    assert!(
        matches!(last, ChatItem::Notice { text, .. } if text.contains("did not reach")),
        "{last:?}"
    );
    // Sent again it arrives, in parts and whole.
    w.thread.add_user_message("look", 1, 0);
    assert!(w.session.send("look", &[image], &[]));
    w.save();
    w.until("the answer", idle);
    assert_eq!(f.sent("look"), 1);
}

#[test]
fn a_cut_link_is_joined_again_without_a_word() {
    let f = Fake::new("cut");
    let mut w = f.open();
    w.act(Act::Send("slow one"));
    w.until("the start", |e| matches!(e, ChatEvent::Text { .. }));
    let conns = |s: &Server| s.conns.lock().unwrap().keys().max().copied();
    let before = conns(&f.server);
    for s in f.server.conns.lock().unwrap().values() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
    f.go();
    w.until("the end", idle);
    assert_ne!(conns(&f.server), before);
    assert_eq!(texts(&w.thread), ["slow one", "started", "finished"]);
    assert!(w.session.is_running());
}

#[test]
fn a_host_that_dies_ends_the_chat_and_says_so() {
    let f = Fake::new("dead");
    let mut w = f.open();
    w.act(Act::Send("slow one"));
    w.until("the start", |e| matches!(e, ChatEvent::Text { .. }));
    w.save();
    *f.server.up.lock().unwrap() = false;
    f.server.cut();
    let mut why = None;
    until("the exit", || {
        for (e, at) in w.session.take(10).events {
            w.thread.update(&e, at);
            if let ChatEvent::Exit { error, .. } = e {
                why = error;
            }
        }
        why.is_some().then_some(())
    });
    assert_eq!(why.as_deref(), Some("The background host stopped."));
    assert!(!w.thread.busy && !w.session.is_running());
    // Its view opened later: there is nothing to go on with.
    let mut w = f.reopen();
    assert_eq!(w.joined(), Joined::Gone);
}

#[test]
fn an_end_nobody_saw_is_shown_and_then_forgotten_by_the_host() {
    let f = Fake::new("end");
    let mut w = f.open();
    w.act(Act::Send("bye"));
    until("the CLI to hear it", || (f.sent("bye") == 1).then_some(()));
    w.crash(&f.server);
    until("the CLI to end", || {
        (f.server.chats.list()[0]["exited"] == true).then_some(())
    });
    let mut w = f.reopen();
    w.until("the exit", |e| {
        matches!(e, ChatEvent::Exit { code: Some(4), error: Some(m), .. } if m == "Error: gone")
    });
    assert_eq!(texts(&w.thread), ["bye", "leaving"]);
    assert_eq!(f.server.chats.list().len(), 1);
    w.save();
    until("the host to let go", || {
        f.server.chats.list().is_empty().then_some(())
    });
    let raw = std::fs::read_to_string(&w.file).unwrap();
    assert!(!raw.contains("\"live\":"));
}

#[test]
fn a_stop_ends_it_in_the_host_and_a_dropped_window_does_not() {
    let f = Fake::new("stop");
    let w = f.open();
    let pid = w.session.pid() as i32;
    // SAFETY: signal 0 only asks whether the process is there.
    let there = || unsafe { libc::kill(pid, 0) } == 0;
    drop(w);
    std::thread::sleep(Duration::from_millis(200));
    assert!(there());
    let mut w = f.reopen();
    w.joined();
    let gone = w.session.exit_waiter();
    w.session.stop();
    assert!(!w.session.is_running());
    assert!(gone(Duration::from_secs(5)));
    assert!(!there() && f.server.chats.list().is_empty());
    // Quiet, as a stop is; and nothing of it is saved.
    assert!(w.session.take(10).events.is_empty());
    assert!(w.session.checkpoint().live.is_none());
}

#[test]
fn a_limit_reached_with_no_window_is_heard_on_open_and_the_chat_goes_on_as_another_account() {
    let f = Fake::new("switch");
    let mut w = f.open();
    let old = w.session.pid() as i32;
    w.act(Act::Send("limit it"));
    w.until("the start", |e| matches!(e, ChatEvent::Text { .. }));
    w.save();
    w.crash(&f.server);
    f.go();
    std::thread::sleep(Duration::from_millis(200));

    // The failed turn comes with why: what the window decides on switching by.
    let mut w = f.reopen();
    let mut failed = None;
    until("the failed turn", || {
        for (e, at) in w.session.take(100).events {
            w.thread.update(&e, at);
            if let ChatEvent::TurnEnd { error, .. } = e {
                failed = error;
            }
        }
        failed.is_some().then_some(())
    });
    assert!(failed.unwrap().contains("session limit"));

    // "Continue as": the old CLI ends, the view says nothing of it, and the other account's
    // takes the conversation on under the same pane.
    w.session.stop();
    w.save();
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("\"live\":"));
    let mut next = Window::open("claude", &f.server, f.launch(), &f.tmp.0);
    next.thread = w.thread.clone();
    next.until("its name", |e| matches!(e, ChatEvent::Session { .. }));
    next.act(Act::Send("hi again"));
    next.until("the answer", idle);
    assert_eq!(
        texts(&next.thread),
        ["limit it", "started", "hi again", "answer1"]
    );
    // SAFETY: signal 0 only asks whether the process is there.
    until("the old CLI to end", || {
        (unsafe { libc::kill(old, 0) } != 0).then_some(())
    });
    assert_eq!(f.server.chats.list().len(), 1);
    next.session.stop();
}

#[test]
fn with_no_host_it_runs_here_as_before() {
    let f = Fake::new("here");
    *f.server.up.lock().unwrap() = false;
    let mut w = Window::open("claude", &f.server, f.launch(), &f.tmp.0);
    w.act(Act::Send("hi"));
    w.until("the answer", idle);
    assert_eq!(texts(&w.thread), ["hi", "answer1"]);
    assert!(!w.session.is_hosted());
    w.save();
    assert!(!std::fs::read_to_string(&w.file)
        .unwrap()
        .contains("\"live\":"));
    let pid = w.session.pid() as i32;
    drop(w);
    // SAFETY: as above.
    until("its process to end with it", || {
        (unsafe { libc::kill(pid, 0) } != 0).then_some(())
    });
}

#[test]
fn a_cli_that_cannot_start_says_why() {
    let f = Fake::new("nostart");
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let launch = ChatLaunch::new("/no/such/cli", std::env::temp_dir());
    let host = f.server.link(Arc::default());
    let s = ChatSession::open(host, "p1", launch, play::adapter_new("claude"), move || {
        let _ = tx.lock().unwrap().send(());
    })
    .unwrap();
    let mut why = None;
    until("the exit", || {
        let _ = rx.recv_timeout(Duration::from_millis(50));
        for (e, _) in s.take(10).events {
            if let ChatEvent::Exit { error, .. } = e {
                why = error;
            }
        }
        why.clone()
    });
    assert!(why.unwrap().contains("No such file"));
    assert!(s.failed_to_start() && !s.is_running());
}

/// The host takes its time to come up, and the window is done with the chat before it has.
#[test]
fn a_chat_stopped_before_the_host_was_there_never_starts_and_one_left_gets_its_message() {
    let f = Fake::new("early");
    let open = || {
        let host = f.server.link(Arc::default());
        ChatSession::open(host, "p1", f.launch(), play::adapter_new("claude"), || {}).unwrap()
    };
    for stop in [true, false] {
        let starting = f.server.up.lock().unwrap();
        let s = open();
        assert!(s.send("early bird", &[], &[]));
        if stop {
            s.stop();
        } else {
            s.flush();
        }
        drop(s);
        drop(starting);
        if stop {
            std::thread::sleep(Duration::from_millis(300));
            assert!(f.server.chats.list().is_empty() && !f.tmp.0.join("sent").exists());
        } else {
            until("the message", || {
                f.tmp.0.join("sent").exists().then_some(())?;
                (f.sent("early bird") == 1).then_some(())
            });
        }
    }
}

/// As gemini, opencode, cursor and copilot: "run it" asks first, the rest is answered at once.
const ACP: &str = r#"
say() { printf '%s\n' "$1"; }
told() { say "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s1\",\"update\":$1}}"; }
text() { told "{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"$1\"}}"; }
answer() { say "{\"jsonrpc\":\"2.0\",\"id\":$1,\"result\":$2}"; }
while IFS= read -r l; do
  printf '%s\n' "$l" >> "$1"
  id=${l#*\"id\":}; id=${id%%[,\}]*}
  case "$l" in
    *'"method":"initialize"'*) answer "$id" '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    *'"method":"session/new"'*) answer "$id" '{"sessionId":"s1"}' ;;
    *'run it'*) turn=$id
      say '{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t1","title":"ls","kind":"execute"},"options":[{"optionId":"yes","name":"Yes","kind":"allow_once"},{"optionId":"no","name":"No","kind":"reject_once"}]}}' ;;
    *'"optionId":"yes"'*) text ran; answer "$turn" '{"stopReason":"end_turn"}' ;;
    *'"method":"session/prompt"'*) text "answer$id"; answer "$id" '{"stopReason":"end_turn"}' ;;
  esac
done"#;

/// These CLIs number both ways, and their messages wait in the adapter: neither the numbers nor
/// a waiting message may be lost, or used twice, by a window that goes at any point.
#[test]
fn an_acp_cli_goes_on_with_its_numbers_and_what_waits_for_the_turn() {
    for cli in ["gemini", "opencode", "cursor", "copilot"] {
        let f = Fake::new(cli);
        let launch = sh(ACP, &[&f.tmp.0.join("sent")]);
        let mut w = Window::open(cli, &f.server, launch, &f.tmp.0);
        w.until("its name", |e| matches!(e, ChatEvent::Session { .. }));
        w.act(Act::Send("run it"));
        w.until("the question", |e| matches!(e, ChatEvent::Approval { .. }));
        w.act(Act::Send("then this"));
        assert_eq!(f.sent("then this"), 0, "{cli}: one turn at a time");
        w.crash(&f.server);

        let mut w = f.reopen_as(cli);
        w.joined();
        assert_eq!(w.thread.status(), ChatStatus::Approval, "{cli}");
        let asked = w.thread.pending_approval().and_then(|t| t.approval.clone());
        w.act(Act::Allow(asked.expect("a question").req_id));
        // The waiting message goes as the turn ends, and no window has saved that yet.
        until("the waiting message", || {
            let _ = w.next(1, 50);
            (f.sent("then this") == 1).then_some(())
        });
        w.crash(&f.server);

        let mut w = f.reopen_as(cli);
        w.joined();
        until("the end of the turn", || {
            w.joined();
            (!w.thread.busy).then_some(())
        });
        let shown = texts(&w.thread);
        assert_eq!(shown, ["run it", "then this", "ran", "answer4"], "{cli}");
        assert_eq!((f.sent("then this"), f.sent("optionId")), (1, 1), "{cli}");
        w.act(Act::Send("more"));
        w.until("the answer", idle);
        assert_eq!(texts(&w.thread)[4..], ["more", "answer5"], "{cli}");
    }
}

/// Sent while its CLI still opened the conversation, so it never left the app.
#[test]
fn a_message_its_cli_was_not_ready_for_is_known_to_be_unsent() {
    for cli in ["codex", "gemini"] {
        let f = Fake::new(&format!("ready-{cli}"));
        let launch = sh("cat > /dev/null", &[]);
        let mut w = Window::open(cli, &f.server, launch, &f.tmp.0);
        w.act(Act::Send("hello"));
        w.crash(&f.server);
        f.server.chats.stop_all();
        *f.server.up.lock().unwrap() = false;
        let mut w = f.reopen_as(cli);
        assert_eq!(w.joined(), Joined::Gone);
        assert!(w.session.may_have_missed(), "{cli}");
    }
}
