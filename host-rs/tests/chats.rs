//! Chats in the host (ADR 0006), against the real binary: a window that goes away mid-turn, an
//! approval nobody sees, a window from before chats lived here, the stop of everything, a very
//! long output. The CLIs are `/bin/sh` scripts, so Unix only.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Host {
    child: Child,
    dir: PathBuf,
    token: String,
}

impl Drop for Host {
    fn drop(&mut self) {
        // Its own way out first: it takes the chats of a failed test with it.
        // SAFETY: kill(2) on our own child.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let end = Instant::now() + Duration::from_secs(8);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < end {
            sleep(25);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Host {
    fn start(what: &str) -> Host {
        // Short: Unix socket paths max out at about 104 bytes.
        let dir = std::env::temp_dir().join(format!("wgc{what}{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let h = dir.join("h");
        let paths = json!({
            "dir": h, "socket": h.join("host.sock"), "token": h.join("host.token"),
            "lock": h.join("host.lock"), "log": dir.join("host.log"),
        });
        let set = json!({ "paths": paths, "appVersion": "9.9.9", "chatLogs": dir.join("logs") });
        let child = Command::new(env!("CARGO_BIN_EXE_wraithgrid-host"))
            .env("WRAITHGRID_HOST", set.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the host");
        let token = until(10_000, "the host to listen", || {
            let t = std::fs::read_to_string(h.join("host.token")).ok()?;
            (t.len() == 64 && h.join("host.sock").exists()).then_some(t)
        });
        Host { child, dir, token }
    }
}

fn until<T>(ms: u64, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(20);
    }
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// A window, which puts long lines together again and says what it took in.
struct Window {
    sock: UnixStream,
    seen: Arc<Mutex<Seen>>,
    id: u64,
}

#[derive(Default)]
struct Seen {
    frames: Vec<Value>,
    lines: Vec<(u64, String)>,
    exit: Option<(u64, Value)>,
    half: String,
    /// Says "got" for each line at once, and "saved" too.
    acks: bool,
}

impl Window {
    fn open(h: &Host) -> Window {
        Window::speaking(h, 2, true)
    }

    fn speaking(h: &Host, protocol: i64, acks: bool) -> Window {
        let sock = UnixStream::connect(h.dir.join("h/host.sock")).expect("connect");
        let seen = Arc::new(Mutex::new(Seen {
            acks,
            ..Seen::default()
        }));
        let (read, mut back, into) = (
            sock.try_clone().unwrap(),
            sock.try_clone().unwrap(),
            seen.clone(),
        );
        std::thread::spawn(move || {
            for line in BufReader::new(read).lines() {
                let Ok(line) = line else { break };
                assert!(line.len() <= 4 * 1024 * 1024, "a frame past the limit");
                let f: Value = serde_json::from_str(&line).expect("a JSON frame");
                let mut s = into.lock().unwrap();
                if f["t"] != "chatOut" {
                    s.frames.push(f);
                    continue;
                }
                let mut last = 0;
                for e in f["l"].as_array().unwrap() {
                    let n = e["n"].as_u64().unwrap();
                    last = n;
                    if !e["exit"].is_null() {
                        s.exit = Some((n, e["exit"].clone()));
                        continue;
                    }
                    s.half.push_str(e["d"].as_str().unwrap());
                    if e["more"] == true {
                        last = n - 1;
                        continue;
                    }
                    let whole = std::mem::take(&mut s.half);
                    s.lines.push((n, whole));
                }
                if s.acks {
                    let ack = json!({ "t": "chatAck", "chat": f["chat"], "got": last, "saved": last, "input": 0 });
                    let _ = back.write_all(format!("{ack}\n").as_bytes());
                }
            }
        });
        let mut w = Window { sock, seen, id: 0 };
        w.send(json!({ "t": "hello", "protocol": protocol, "appVersion": "1", "token": h.token, "role": "gui" }));
        w.frame("welcome", |f| f["t"] == "welcome");
        w
    }

    fn send(&mut self, f: Value) {
        self.sock.write_all(format!("{f}\n").as_bytes()).unwrap();
    }

    fn ask(&mut self, mut f: Value) -> Value {
        self.id += 1;
        let id = self.id;
        f["id"] = json!(id);
        self.send(f);
        self.frame("a reply", |f| f["t"] == "reply" && f["id"] == id)["reply"].clone()
    }

    fn start(&mut self, chat: &str, pane: &str, script: &str, args: &[&str]) -> i32 {
        let mut all = vec!["-c", script, "sh"];
        all.extend(args);
        let r = self.ask(json!({ "t": "chatOpen", "req": {
            "chat": chat, "paneId": pane, "file": "/bin/sh", "args": all, "cwd": "/",
            "env": { "PATH": "/usr/bin:/bin" }, "note": { "model": "m" },
        } }));
        assert_eq!(r["ok"], true, "{r}");
        r["pid"].as_i64().unwrap() as i32
    }

    fn attach(&mut self, chat: &str, from: u64, input: u64) -> Value {
        self.ask(json!({ "t": "chatAttach", "chat": chat, "from": from, "input": input }))
    }

    fn input(&mut self, chat: &str, s: u64, text: &str) {
        self.send(
            json!({ "t": "chatInput", "chat": chat, "s": s, "after": 0, "part": text, "end": true }),
        );
    }

    fn ack(&mut self, chat: &str, n: u64, input: u64) {
        self.send(json!({ "t": "chatAck", "chat": chat, "got": n, "saved": n, "input": input }));
    }

    fn frame(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        until(10_000, what, || {
            let s = self.seen.lock().unwrap();
            s.frames.iter().find(|f| pred(f)).cloned()
        })
    }

    fn lines(&self) -> Vec<(u64, String)> {
        self.seen.lock().unwrap().lines.clone()
    }

    fn line(&self, text: &str) -> u64 {
        until(10_000, text, || {
            let s = self.seen.lock().unwrap();
            s.lines.iter().find(|(_, l)| l == text).map(|(n, _)| *n)
        })
    }

    fn exit(&self) -> (u64, Value) {
        until(20_000, "the exit", || {
            self.seen.lock().unwrap().exit.clone()
        })
    }

    fn chats(&mut self) -> Vec<Value> {
        self.ask(json!({ "t": "list" }))["chats"]
            .as_array()
            .unwrap()
            .clone()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}

/// Still a process, and not one that only waits to be reaped.
fn alive(pid: i32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    !s.trim().is_empty() && !s.trim().starts_with('Z')
}

fn pid_in(file: &Path) -> i32 {
    until(10_000, "a pid", || {
        let t = std::fs::read_to_string(file).ok()?;
        t.ends_with('\n').then(|| t.trim().parse().ok())?
    })
}

/// The numbers and texts `l1..=l<n>`, each once.
fn counted(lines: &[(u64, String)], from: u64, to: u64) {
    let want: Vec<(u64, String)> = (from..=to).map(|n| (n, format!("l{n}"))).collect();
    assert_eq!(lines, want);
}

#[test]
fn a_turn_finishes_without_its_window_and_nothing_is_missing_or_doubled() {
    let h = Host::start("a");
    let go = h.dir.join("go");
    let mut w = Window::speaking(&h, 2, false);
    let script = r#"for i in 1 2 3; do echo l$i; done; until [ -e "$1" ]; do sleep 0.05; done; i=4; while [ $i -le 200 ]; do echo l$i; i=$((i+1)); done; echo oops >&2; exit 3"#;
    w.start("c1", "p1", script, &[go.to_str().unwrap()]);
    w.line("l3");
    // Took in three, had two on disk: the crash loses the third from the window only.
    w.ack("c1", 2, 0);
    drop(w);
    std::fs::write(&go, "").unwrap();

    let mut w = Window::speaking(&h, 2, false);
    until(10_000, "the end", || {
        let c = w.chats();
        assert_eq!(c[0]["paneId"], "p1");
        (c[0]["exited"] == true).then_some(())
    });
    assert_eq!(w.attach("c1", 3, 0)["ok"], true);
    let (n, exit) = w.exit();
    counted(&w.lines(), 3, 200);
    assert_eq!(n, 201);
    assert_eq!(exit["code"], 3);
    assert_eq!(exit["stderr"], "oops\n");
    let a = w.frame("attached", |f| f["t"] == "chatAttached");
    assert_eq!((&a["first"], &a["last"]), (&json!(3), &json!(201)));
    assert_eq!(a["note"], json!({ "model": "m" }));
    // The end is on disk: the host has nothing more to keep.
    w.ack("c1", 201, 0);
    until(5000, "the chat to go", || {
        w.chats().is_empty().then_some(())
    });
    let r = w.attach("c1", 202, 0);
    assert_eq!((&r["ok"], &r["missing"]), (&json!(false), &json!(true)));
}

#[test]
fn an_approval_waits_for_a_window_and_an_answer_counts_once() {
    let h = Host::start("b");
    let mut w = Window::speaking(&h, 2, false);
    let script = r#"read a; echo "ask $a"; read b; echo "got $b"; read c; echo "then $c""#;
    w.start("c1", "p1", script, &[]);
    w.input("c1", 1, "hi");
    w.line("ask hi");
    drop(w);
    sleep(300);

    let mut w = Window::speaking(&h, 2, false);
    // Still asking: nobody answered for the user.
    assert_eq!(w.attach("c1", 1, 0)["ok"], true);
    w.line("ask hi");
    sleep(200);
    assert_eq!(w.lines().len(), 1);
    // The same input again, as a replay makes it, is not typed twice.
    w.input("c1", 1, "hi");
    w.input("c1", 2, "yes");
    w.input("c1", 2, "yes");
    assert_eq!(w.line("got yes"), 2);
    w.input("c1", 3, "bye");
    assert_eq!(w.line("then bye"), 3);
}

#[test]
fn what_the_user_did_since_the_save_comes_back_before_the_lines() {
    let h = Host::start("n");
    let mut w = Window::speaking(&h, 2, false);
    w.start("c1", "p1", "echo one; cat", &[]);
    w.line("one");
    for (s, end) in [(1, false), (1, true), (2, true)] {
        w.send(json!({ "t": "chatInput", "chat": "c1", "s": s, "after": 1,
            "note": { "s": s }, "part": format!("p{s}"), "end": end }));
    }
    // In two parts, written as one line.
    w.line("p1p1");
    w.line("p2");
    w.ack("c1", 1, 1);
    drop(w);

    let mut w = Window::speaking(&h, 2, false);
    w.attach("c1", 2, 1);
    w.line("p2");
    let kinds: Vec<Value> = w.seen.lock().unwrap().frames[1..].to_vec();
    assert_eq!(
        kinds[0],
        json!({ "t": "chatNote", "chat": "c1", "s": 2, "after": 1, "note": { "s": 2 } })
    );
    assert_eq!(kinds[1]["t"], "chatAttached");
    assert_eq!(kinds[1]["input"], 2);
}

/// A CLI that ignores a polite stop, its tool, and a tool in a session of its own.
const FAMILY: &str = r#"trap '' TERM; sleep 300 & echo $! > "$1.a"
setsid sh -c 'trap "" TERM; echo $$ > "$1.b"; sleep 300; sleep 300' sh "$1" &
echo $$ > "$1.c"; echo up; while :; do sleep 1; done"#;

fn family(h: &Host, name: &str) -> Vec<i32> {
    ["a", "b", "c"]
        .iter()
        .map(|x| pid_in(&h.dir.join(format!("{name}.{x}"))))
        .collect()
}

#[test]
fn stopping_everything_leaves_no_process() {
    let mut h = Host::start("s");
    let mut pids = Vec::new();
    {
        // One with a window, one whose window is gone.
        let mut gone = Window::open(&h);
        let base = h.dir.join("one");
        gone.start("c1", "p1", FAMILY, &[base.to_str().unwrap()]);
        gone.line("up");
    }
    let mut w = Window::open(&h);
    let base = h.dir.join("two");
    w.start("c2", "p2", FAMILY, &[base.to_str().unwrap()]);
    w.line("up");
    pids.extend(family(&h, "one"));
    pids.extend(family(&h, "two"));
    assert!(pids.iter().all(|p| alive(*p)), "{pids:?}");
    // Not before they are dead: the window quits on this answer.
    let id = 77;
    w.send(json!({ "t": "shutdown", "id": id, "exit": true }));
    until(15_000, "the host to exit", || {
        h.child.try_wait().unwrap().map(|_| ())
    });
    let left: Vec<_> = pids.iter().filter(|p| alive(**p)).collect();
    assert!(left.is_empty(), "still running: {left:?}");
}

#[test]
fn one_chat_is_stopped_with_its_tools_and_the_others_go_on() {
    let h = Host::start("k");
    let mut w = Window::open(&h);
    let base = h.dir.join("one");
    w.start("c1", "p1", FAMILY, &[base.to_str().unwrap()]);
    let other = w.start("c2", "p2", "echo here; cat", &[]);
    w.line("up");
    let pids = family(&h, "one");
    w.send(json!({ "t": "chatKill", "chat": "c1", "tree": true }));
    let e = w.frame("ended", |f| f["t"] == "chatEnded");
    assert_eq!((&e["chat"], &e["taken"]), (&json!("c1"), &json!(false)));
    assert!(pids.iter().all(|p| !alive(*p)));
    assert!(alive(other));
    assert_eq!(w.chats().len(), 1);
}

#[test]
fn a_pane_has_one_cli_and_a_chat_one_window() {
    let h = Host::start("p");
    let mut a = Window::open(&h);
    let old = a.start("c1", "p1", "echo here; cat", &[]);
    let new = a.start("c2", "p1", "echo there; cat", &[]);
    until(5000, "the first to end", || (!alive(old)).then_some(()));
    assert!(alive(new));
    let mut b = Window::open(&h);
    b.attach("c2", 1, 0);
    let e = a.frame("taken", |f| f["t"] == "chatEnded" && f["taken"] == true);
    assert_eq!(e["chat"], "c2");
    // Its input no longer counts.
    a.input("c2", 1, "from the old window");
    sleep(100);
    b.input("c2", 1, "from the new one");
    b.line("from the new one");
    assert!(b.lines().iter().all(|(_, l)| l != "from the old window"));
}

#[test]
fn a_window_from_before_sees_chats_as_panes_and_so_leaves_the_host_alone() {
    let h = Host::start("o");
    let mut w = Window::open(&h);
    w.start("c1", "p1", "echo here; cat", &[]);
    w.line("here");
    drop(w);
    let mut old = Window::speaking(&h, 1, false);
    let r = old.ask(json!({ "t": "list" }));
    assert_eq!(r["panes"][0]["paneId"], "p1");
    assert!(r["panes"][0]["exit"].is_null());
    drop(old);
    let mut w = Window::open(&h);
    let r = w.ask(json!({ "t": "list" }));
    assert!(r["panes"].as_array().unwrap().is_empty());
    assert_eq!(r["chats"][0]["chat"], "c1");
}

#[test]
fn a_very_long_output_comes_whole_with_no_window_reading() {
    let h = Host::start("l");
    let mut w = Window::speaking(&h, 2, false);
    // 60 MB in 60 000 lines, past what memory keeps, and one line of 5 MB, past a frame.
    let script = r#"awk 'BEGIN { x = sprintf("%1000s", ""); gsub(/ /, "x", x); for (i = 1; i <= 60000; i++) print i " " x; for (i = 0; i < 5000; i++) printf "%s", x; print "" }'"#;
    w.start("c1", "p1", script, &[]);
    drop(w);
    let mut w = Window::open(&h);
    until(60_000, "the end", || {
        (w.chats()[0]["exited"] == true).then_some(())
    });
    let log = h.dir.join("logs/c1.log");
    assert!(log.metadata().unwrap().len() > 30_000_000);
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&log.metadata().unwrap().permissions()) & 0o777,
        0o600
    );
    w.attach("c1", 1, 0);
    let (n, exit) = w.exit();
    assert_eq!((n, &exit["code"]), (60_002, &json!(0)));
    let lines = w.lines();
    assert_eq!(lines.len(), 60_001);
    for (i, (n, l)) in lines[..60_000].iter().enumerate() {
        assert_eq!(*n, i as u64 + 1);
        assert_eq!(l.split(' ').next().unwrap().parse(), Ok(*n));
        assert!(l.len() > 1000);
    }
    assert_eq!(lines[60_000].1.len(), 5_000_000);
    // Saved to the end: the log goes too.
    until(5000, "the log to go", || (!log.exists()).then_some(()));
}

#[test]
fn a_window_that_falls_behind_is_not_flooded() {
    let h = Host::start("f");
    let mut w = Window::speaking(&h, 2, false);
    let script =
        r#"awk 'BEGIN { x = sprintf("%1000s", ""); for (i = 1; i <= 20000; i++) print x }'"#;
    w.start("c1", "p1", script, &[]);
    until(20_000, "the end", || {
        (w.chats()[0]["exited"] == true).then_some(())
    });
    sleep(200);
    let had = w.lines().len();
    assert!((900..2000).contains(&had), "{had}");
    w.ack("c1", had as u64, 0);
    until(5000, "more", || (w.lines().len() > had).then_some(()));
}
