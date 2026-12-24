//! The host's protocol and screen (ADR 0004 §6), ported from the Vitest parity suite
//! (`tests/host` at tag react-reference-2.16) when the TypeScript tree went (#211). Unix only:
//! the panes are `/bin/sh` scripts (smoke.rs covers Windows). The screen reference is now the
//! terminal the app draws with, alacritty_terminal (as app-rs/crates/app/src/terminal.rs sets it
//! up), instead of xterm: a screen restored on attach must draw the same as the live output did.
#![cfg(unix)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, Processor, StdSyncHandler};
use serde_json::{json, Value};

const APP_VERSION: &str = "9.9.9-parity";
const ESC: &str = "\x1b";
/// The app's and the host's scrollback.
const SCROLLBACK: usize = 5000;

// ---- Harness -------------------------------------------------------------------------------

struct Host {
    child: Child,
    dir: PathBuf,
    socket: PathBuf,
    token: String,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A fresh folder under the temp dir, with a short name: the host's socket goes inside, and Unix
/// socket paths max out at ~104 bytes (macOS's temp dir alone is ~50).
fn scratch(what: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let name = format!("wg{what}{}-{}", std::process::id(), unique(""));
    let dir = std::env::temp_dir().join(format!("{name}-{}", stamp % 100_000));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

impl Host {
    fn start() -> Host {
        let dir = scratch("h");
        let socket = dir.join("h/host.sock");
        let paths = json!({
            "dir": dir.join("h"),
            "socket": socket,
            "token": dir.join("h/host.token"),
            "lock": dir.join("h/host.lock"),
            "log": dir.join("host.log"),
        });
        let child = Command::new(env!("CARGO_BIN_EXE_wraithgrid-host"))
            .env(
                "WRAITHGRID_HOST",
                json!({ "paths": paths, "appVersion": APP_VERSION }).to_string(),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the host");
        let token_file = dir.join("h/host.token");
        let token = until(10_000, "the host to listen", || {
            let t = std::fs::read_to_string(&token_file).ok()?;
            (t.len() == 64 && socket.exists()).then_some(t)
        });
        Host {
            child,
            dir,
            socket,
            token,
        }
    }
}

fn until<T>(ms: u64, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(25);
    }
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[derive(Default)]
struct Seen {
    frames: Vec<Value>,
    output: HashMap<String, String>,
    /// The longest line (frame) received: clients drop frames over MAX_FRAME.
    max_line: usize,
    closed: bool,
}

/// One connection: frames in arrival order, replies by id, output per pane.
struct Client {
    sock: UnixStream,
    seen: Arc<Mutex<Seen>>,
    next_id: u64,
}

impl Client {
    fn connect(h: &Host) -> Client {
        let sock = UnixStream::connect(&h.socket).expect("connect");
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (read, into) = (sock.try_clone().unwrap(), seen.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(read).lines() {
                let Ok(line) = line else { break };
                if line.is_empty() {
                    continue;
                }
                let f: Value = serde_json::from_str(&line).expect("a JSON frame");
                let mut s = into.lock().unwrap();
                s.max_line = s.max_line.max(line.chars().count());
                if f["t"] == "data" {
                    let pane = f["paneId"].as_str().unwrap().to_string();
                    let data = f["data"].as_str().unwrap();
                    s.output.entry(pane).or_default().push_str(data);
                }
                s.frames.push(f);
            }
            into.lock().unwrap().closed = true;
        });
        Client {
            sock,
            seen,
            next_id: 1,
        }
    }

    fn open(h: &Host) -> Client {
        Client::open_as(h, "gui")
    }

    fn open_as(h: &Host, role: &str) -> Client {
        let mut c = Client::connect(h);
        c.send(json!({ "t": "hello", "protocol": 2, "appVersion": "1.0.0", "token": h.token, "role": role }));
        let first = c.frame(5000, |_| true);
        assert_eq!(first["t"], "welcome", "refused: {first}");
        c
    }

    fn send(&mut self, frame: Value) {
        self.raw(&format!("{frame}\n"));
    }

    fn raw(&mut self, line: &str) {
        // A closed connection is what some tests wait for.
        let _ = self.sock.write_all(line.as_bytes());
    }

    fn send_with_id(&mut self, mut frame: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        frame["id"] = json!(id);
        self.send(frame);
        id
    }

    fn reply(&self, id: u64, ms: u64) -> Value {
        self.frame(ms, |f| f["t"] == "reply" && f["id"] == id)["reply"].clone()
    }

    fn request(&mut self, frame: Value) -> Value {
        self.request_within(frame, 10_000)
    }

    fn request_within(&mut self, frame: Value, ms: u64) -> Value {
        let id = self.send_with_id(frame);
        self.reply(id, ms)
    }

    /// Waits until `pred` holds for one of the frames received so far.
    fn frame(&self, ms: u64, pred: impl Fn(&Value) -> bool) -> Value {
        until(ms, "a frame", || {
            self.seen
                .lock()
                .unwrap()
                .frames
                .iter()
                .find(|f| pred(f))
                .cloned()
        })
    }

    fn frames(&self) -> Vec<Value> {
        self.seen.lock().unwrap().frames.clone()
    }

    fn output(&self, pane: &str) -> String {
        self.seen
            .lock()
            .unwrap()
            .output
            .get(pane)
            .cloned()
            .unwrap_or_default()
    }

    fn closed(&self) -> bool {
        self.seen.lock().unwrap().closed
    }

    fn max_line(&self) -> usize {
        self.seen.lock().unwrap().max_line
    }

    /// The replayed screen an attach sent for `pane`.
    fn replay(&self, pane: &str) -> String {
        self.frames()
            .iter()
            .filter(|f| f["t"] == "data" && f["paneId"] == pane && f["replay"] == true)
            .map(|f| f["data"].as_str().unwrap().to_string())
            .collect()
    }

    /// Waits until the pane's output stopped growing.
    fn settle(&self, pane: &str, step: u64, ms: u64) {
        let mut last = usize::MAX;
        until(ms, "output to settle", || {
            let n = self.output(pane).len();
            let done = n > 0 && n == last;
            last = n;
            sleep(step);
            done.then_some(())
        });
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}

/// A pane request: the given shell script under /bin/sh, in a small fixed environment.
fn sh_pane(pane: &str, script: &str, cols: u16, rows: u16, extra: &[(&str, &str)]) -> Value {
    let tmp = std::env::temp_dir().to_string_lossy().into_owned();
    let mut env = json!({ "PATH": "/usr/bin:/bin", "HOME": tmp, "LANG": "C.UTF-8" });
    for (k, v) in extra {
        env[*k] = json!(v);
    }
    json!({ "t": "create", "req": {
        "paneId": pane, "file": "/bin/sh", "args": ["-c", script], "cwd": tmp, "env": env,
        "cols": cols, "rows": rows,
    }})
}

fn sh(pane: &str, script: &str) -> Value {
    sh_pane(pane, script, 40, 12, &[])
}

fn cat_pane(pane: &str, file: &Path, cols: u16, rows: u16) -> Value {
    sh_pane(
        pane,
        &format!("stty -onlcr; cat \"{}\"; sleep 30", file.display()),
        cols,
        rows,
        &[],
    )
}

fn lines(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(f).collect::<Vec<_>>().join("\r\n")
}

fn unique(prefix: &str) -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}{n}")
}

// ---- The reference terminal ----------------------------------------------------------------

fn term(cols: u16, rows: u16) -> Term<VoidListener> {
    let config = Config {
        scrolling_history: SCROLLBACK,
        ..Config::default()
    };
    let size = TermSize::new(cols as usize, rows as usize);
    Term::new(config, &size, VoidListener)
}

/// Palette colours 0–15 drawn as `38;5;N` look the same as the 16-colour codes.
fn colour(c: Color) -> String {
    match c {
        Color::Indexed(n) if n < 16 => format!("p{n}"),
        Color::Indexed(n) => format!("i{n}"),
        Color::Named(n) if (n as usize) < 16 => format!("p{}", n as usize),
        Color::Named(n) => format!("{n:?}"),
        Color::Spec(rgb) => format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b),
    }
}

/// Everything about a drawn screen that a user could see, for cell-by-cell comparison.
#[derive(Debug, PartialEq)]
struct Drawn {
    alternate: bool,
    /// (column, row of the screen)
    cursor: (usize, i32),
    /// The cursor's row counted from the top of the scrollback.
    cursor_in_buffer: i32,
    lines: Vec<String>,
    /// Bracketed paste, application cursor keys, application keypad, mouse reporting.
    modes: [bool; 4],
}

fn drawn(t: &Term<VoidListener>) -> Drawn {
    drawn_from(t, t.grid().topmost_line())
}

/// The rows from `top` down (`Line(0)`: the screen without the scrollback).
fn drawn_from(t: &Term<VoidListener>, top: Line) -> Drawn {
    let grid = t.grid();
    let cols = grid.columns();
    let mut out = Vec::new();
    let mut blank = Vec::new();
    let mut wrapped_above = false;
    for y in top.0..=grid.bottommost_line().0 {
        let row = &grid[Line(y)];
        let mut cells = Vec::with_capacity(cols);
        let mut styled = false;
        let mut text = String::new();
        for x in 0..cols {
            let c = &row[Column(x)];
            let width = if c.flags.contains(Flags::WIDE_CHAR) {
                2
            } else if c
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                0
            } else {
                1
            };
            let mut ch: String = c.c.to_string();
            if let Some(z) = c.zerowidth() {
                ch.extend(z);
            }
            let style = [
                colour(c.fg),
                colour(c.bg),
                format!(
                    "{}{}{}{}{}",
                    u8::from(c.flags.contains(Flags::BOLD)),
                    u8::from(c.flags.contains(Flags::DIM)),
                    u8::from(c.flags.contains(Flags::ITALIC)),
                    u8::from(c.flags.intersects(Flags::ALL_UNDERLINES)),
                    u8::from(c.flags.contains(Flags::INVERSE)),
                ),
            ];
            if colour(c.fg) != "Foreground" || colour(c.bg) != "Background" || style[2] != "00000" {
                styled = true;
            }
            if width > 0 {
                text.push_str(&ch);
            }
            cells.push(format!("{ch}|{width}|{}", style.join(".")));
        }
        out.push(format!(
            "{} {}",
            if wrapped_above { 'w' } else { '-' },
            cells.join(" ")
        ));
        blank.push(!styled && text.trim_end().is_empty());
        wrapped_above = row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
    }
    // Trailing untouched rows are the same blank in every buffer: compare what was drawn.
    while blank.last() == Some(&true) {
        blank.pop();
        out.pop();
    }
    let mode = t.mode();
    Drawn {
        alternate: mode.contains(TermMode::ALT_SCREEN),
        cursor: (grid.cursor.point.column.0, grid.cursor.point.line.0),
        cursor_in_buffer: grid.cursor.point.line.0 - top.0,
        lines: out,
        modes: [
            mode.contains(TermMode::BRACKETED_PASTE),
            mode.contains(TermMode::APP_CURSOR),
            mode.contains(TermMode::APP_KEYPAD),
            mode.intersects(TermMode::MOUSE_MODE),
        ],
    }
}

fn draw(data: &str, cols: u16, rows: u16) -> Drawn {
    drawn(&fed(data, cols, rows))
}

fn fed(data: &str, cols: u16, rows: u16) -> Term<VoidListener> {
    let mut t = term(cols, rows);
    Processor::<StdSyncHandler>::new().advance(&mut t, data.as_bytes());
    t
}

/// Plain text of the visible rows, or of the last `n` rows including scrollback, wrapped rows
/// joined (what the host's `read` answers).
fn text(t: &Term<VoidListener>, n: usize) -> String {
    let grid = t.grid();
    let end = grid.screen_lines() as i32;
    let start = (end - n as i32).max(grid.topmost_line().0);
    let mut out: Vec<String> = Vec::new();
    let mut wrapped_above = false;
    for y in start..end {
        let row = &grid[Line(y)];
        let mut s = String::new();
        for x in 0..grid.columns() {
            let c = &row[Column(x)];
            if c.flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            s.push(c.c);
            if let Some(z) = c.zerowidth() {
                s.extend(z);
            }
        }
        let s = s.trim_end().to_string();
        match out.last_mut() {
            Some(last) if wrapped_above => last.push_str(&s),
            _ => out.push(s),
        }
        wrapped_above = row[Column(grid.columns() - 1)]
            .flags
            .contains(Flags::WRAPLINE);
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.join("\n")
}

// ---- Protocol ------------------------------------------------------------------------------

#[test]
fn welcomes_the_right_token_and_refuses_others() {
    let h = Host::start();
    let mut bad = Client::connect(&h);
    bad.send(json!({ "t": "hello", "protocol": 1, "appVersion": "1", "token": "nope" }));
    assert_eq!(
        bad.frame(5000, |f| f["t"] == "refused"),
        json!({ "t": "refused", "error": "bad token" })
    );
    until(3000, "refused client to close", || {
        bad.closed().then_some(())
    });

    let mut cli = Client::connect(&h);
    cli.send(
        json!({ "t": "hello", "protocol": 1, "appVersion": "1", "token": h.token, "role": "cli" }),
    );
    assert_eq!(
        cli.frame(5000, |f| f["t"] == "refused"),
        json!({
            "t": "refused",
            "error": "Command-line access is off. Turn it on in Wraithgrid: Settings → Command line."
        })
    );

    let gui = Client::open(&h);
    let welcome = &gui.frames()[0];
    assert_eq!(welcome["t"], "welcome");
    assert_eq!(welcome["protocol"], 2);
    assert_eq!(welcome["appVersion"], APP_VERSION);
    assert_eq!(welcome["pid"], h.child.id());
}

#[test]
fn drops_a_client_that_sends_something_that_is_not_a_frame() {
    let h = Host::start();
    let mut c = Client::open(&h);
    c.send(json!({ "t": "nope", "id": 1 }));
    until(3000, "invalid client to close", || c.closed().then_some(()));
    let mut d = Client::open(&h);
    d.raw("not json\n");
    until(3000, "garbage client to close", || d.closed().then_some(()));
}

#[test]
fn runs_a_pane_with_the_guis_environment_and_term_reads_it_lists_it_kills_it() {
    let h = Host::start();
    let mut c = Client::open(&h);
    let r = c.request(sh_pane(
        "env1",
        r#"printf "hello\nworld\n"; echo "TERM=$TERM TMUX=[$TMUX] COLS=[$COLUMNS] KEEP=$KEEP"; sleep 30"#,
        60,
        10,
        &[("TMUX", "/tmp/x"), ("COLUMNS", "33"), ("KEEP", "yes"), ("TERM", "dumb")],
    ));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["pid"].is_number());
    let text = until(10_000, "the pane's text", || {
        let t = c.request(json!({ "t": "read", "paneId": "env1" }));
        let t = t["text"].as_str()?.to_string();
        t.contains("KEEP").then_some(t)
    });
    // The env is the GUI's as given (the app strips terminal variables); only TERM is set.
    assert_eq!(
        text,
        "hello\nworld\nTERM=xterm-256color TMUX=[/tmp/x] COLS=[33] KEEP=yes"
    );
    assert!(c.output("env1").contains("hello\r\nworld\r\n"));

    let list = c.request(json!({ "t": "list" }));
    let pane = list["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["paneId"] == "env1")
        .unwrap();
    assert_eq!(pane["pid"], r["pid"]);
    assert_eq!(pane["exit"], Value::Null);
    c.send(json!({ "t": "kill", "paneId": "env1" }));
    sleep(300);
    let after = c.request(json!({ "t": "list" }));
    assert!(!after["panes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["paneId"] == "env1"));
    // A killed pane reports no exit.
    assert!(!c
        .frames()
        .iter()
        .any(|f| f["t"] == "exit" && f["paneId"] == "env1"));
}

#[test]
fn types_into_a_pane_and_a_write_right_after_create_reaches_it() {
    let h = Host::start();
    let mut c = Client::open(&h);
    let mut create = sh("cat1", "stty -echo; cat");
    create["id"] = json!(900);
    c.send(create);
    c.send(json!({ "t": "write", "paneId": "cat1", "data": "typed early\r" }));
    c.reply(900, 10_000);
    c.send(json!({ "t": "write", "paneId": "cat1", "data": "ünïcødé 日本\r" }));
    until(5000, "echo", || {
        c.output("cat1").contains("日本").then_some(())
    });
    assert!(c.output("cat1").contains("typed early"));
    c.send(json!({ "t": "kill", "paneId": "cat1" }));
}

#[test]
fn resizes_the_pty_and_the_screen() {
    let h = Host::start();
    let mut c = Client::open(&h);
    c.request(sh(
        "size1",
        r#"trap "stty size" WINCH; stty size; while :; do sleep 0.05; done"#,
    ));
    until(5000, "first size", || {
        c.output("size1").contains("12 40").then_some(())
    });
    c.send(json!({ "t": "resize", "paneId": "size1", "cols": 100, "rows": 30 }));
    until(5000, "new size", || {
        c.output("size1").contains("30 100").then_some(())
    });
    c.send(json!({ "t": "kill", "paneId": "size1" }));
}

#[test]
fn reports_exit_codes_and_signals() {
    let h = Host::start();
    let mut c = Client::open(&h);
    c.request(sh("code3", "echo bye; exit 3"));
    assert_eq!(
        c.frame(5000, |f| f["t"] == "exit" && f["paneId"] == "code3"),
        json!({ "t": "exit", "paneId": "code3", "exitCode": 3, "signal": 0 })
    );
    assert!(c.output("code3").contains("bye"));
    c.request(sh("sig15", "kill -TERM $$"));
    assert_eq!(
        c.frame(5000, |f| f["t"] == "exit" && f["paneId"] == "sig15"),
        json!({ "t": "exit", "paneId": "sig15", "exitCode": 0, "signal": 15 })
    );
    // The window saw it end: the pane is gone.
    assert_eq!(
        c.request(json!({ "t": "read", "paneId": "code3" })),
        json!({ "ok": false, "error": "No pane code3 is running.", "missing": true })
    );
}

#[test]
fn keeps_an_exit_nobody_saw_for_the_next_attach_with_its_screen() {
    let h = Host::start();
    let mut a = Client::open(&h);
    a.request(sh("later", r#"sleep 0.5; echo "last words"; exit 5"#));
    drop(a);
    sleep(1500);
    let mut b = Client::open(&h);
    let r = b.request(json!({ "t": "attach", "paneId": "later", "cols": 40, "rows": 12 }));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["attached"], true);
    assert_eq!(r["exit"], json!({ "exitCode": 5, "signal": 0 }));
    assert!(b.replay("later").contains("last words"));
    // The window has seen it now: gone.
    assert_eq!(
        b.request(json!({ "t": "attach", "paneId": "later", "cols": 40, "rows": 12 })),
        json!({ "ok": false, "error": "Not running", "missing": true })
    );
}

#[test]
fn waits_for_a_state_and_times_out_with_the_state_it_saw() {
    let h = Host::start();
    let mut c = Client::open(&h);
    c.request(sh("w1", "sleep 0.4"));
    assert_eq!(
        c.request(json!({ "t": "wait", "paneId": "w1", "until": "exited", "timeoutMs": 5000 })),
        json!({ "ok": true, "state": "exited" })
    );
    c.request(sh("w2", "echo hi; sleep 30"));
    assert_eq!(
        c.request(json!({ "t": "wait", "paneId": "w2", "until": "idle", "quietMs": 200, "timeoutMs": 5000 })),
        json!({ "ok": true, "state": "idle" })
    );
    assert_eq!(
        c.request(json!({ "t": "wait", "paneId": "w2", "until": "exited", "timeoutMs": 300 })),
        json!({ "ok": false, "error": "Timed out; the pane is idle." })
    );
    assert_eq!(
        c.request(json!({ "t": "wait", "paneId": "nope", "until": "idle", "timeoutMs": 300 })),
        json!({ "ok": false, "error": "No pane nope is running.", "missing": true })
    );
    c.send(json!({ "t": "kill", "paneId": "w2" }));
}

#[test]
fn says_blocked_when_the_approval_pattern_is_on_screen() {
    let h = Host::start();
    let mut c = Client::open(&h);
    let mut req = sh("ap1", r#"echo "Do you want to proceed?"; sleep 30"#);
    req["req"]["approval"] = json!("do you want to proceed");
    c.request(req);
    until(5000, "prompt", || {
        c.output("ap1").contains("proceed").then_some(())
    });
    let list = c.request(json!({ "t": "list" }));
    let state = list["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["paneId"] == "ap1")
        .map(|p| p["state"].clone());
    assert_eq!(state, Some(json!("blocked")));
    c.send(json!({ "t": "kill", "paneId": "ap1" }));
}

#[test]
fn relays_window_commands_from_the_command_line_and_keeps_the_rest_to_the_window() {
    let h = Host::start();
    let mut gui = Client::open(&h);
    gui.send(json!({ "t": "config", "cliAccess": true }));
    sleep(100);
    let mut cli = Client::open_as(&h, "cli");
    let only_window = json!({ "ok": false, "error": "Only the Wraithgrid window may do that." });
    assert_eq!(
        cli.request(json!({ "t": "spawn", "spec": {} })),
        only_window
    );
    assert_eq!(cli.request(sh("nope", "true")), only_window);

    let pending =
        cli.send_with_id(json!({ "t": "gui", "action": { "kind": "new", "cwd": "/tmp" } }));
    let relayed = gui.frame(5000, |f| f["t"] == "gui");
    assert_eq!(relayed["action"], json!({ "kind": "new", "cwd": "/tmp" }));
    gui.send(
        json!({ "t": "guiReply", "id": relayed["id"], "reply": { "ok": true, "paneId": "p9" } }),
    );
    assert_eq!(
        cli.reply(pending, 10_000),
        json!({ "ok": true, "result": { "ok": true, "paneId": "p9" } })
    );
    let refused = cli.send_with_id(json!({ "t": "gui", "action": { "kind": "x" } }));
    let first = relayed["id"].clone();
    let second = gui.frame(5000, |f| f["t"] == "gui" && f["id"] != first);
    gui.send(
        json!({ "t": "guiReply", "id": second["id"], "reply": { "ok": false, "error": "No." } }),
    );
    assert_eq!(
        cli.reply(refused, 10_000),
        json!({ "ok": false, "error": "No." })
    );
    assert_eq!(
        gui.request(json!({ "t": "spawn", "spec": {} })),
        json!({ "ok": false, "error": "Remote panes are started through wraithgrid host-stdio." })
    );
    gui.send(json!({ "t": "config", "cliAccess": false }));
}

#[test]
fn relays_an_agents_ask_without_command_line_access_and_nothing_else() {
    let h = Host::start();
    // Command-line access stays off: an agent's tools are the window's to allow.
    let mut tool = Client::open_as(&h, "tool");
    let ask = json!({ "t": "ask", "name": "agentTool", "body": { "tool": "read" } });
    assert_eq!(
        tool.request(ask.clone()),
        json!({ "ok": false, "error": "Wraithgrid is not open." })
    );
    let mut gui = Client::open(&h);
    for frame in [
        json!({ "t": "list" }),
        json!({ "t": "read", "paneId": "p1" }),
        json!({ "t": "gui", "action": { "kind": "new" } }),
        json!({ "t": "shutdown", "exit": true }),
        json!({ "t": "askReply", "reply": { "ok": true } }),
        sh("nope", "true"),
    ] {
        assert_eq!(
            tool.request(frame),
            json!({ "ok": false, "error": "Only the Wraithgrid window may do that." })
        );
    }

    let pending = tool.send_with_id(ask);
    let relayed = gui.frame(5000, |f| f["t"] == "ask");
    assert_eq!(relayed["name"], "agentTool");
    assert_eq!(relayed["from"], "tool");
    assert_eq!(relayed["body"], json!({ "tool": "read" }));
    // The answer comes back as the window wrote it.
    gui.send(json!({ "t": "askReply", "id": relayed["id"], "reply": { "ok": true, "text": "x" } }));
    assert_eq!(
        tool.reply(pending, 10_000),
        json!({ "ok": true, "text": "x" })
    );
    // The window closing answers an open ask.
    let pending = tool.send_with_id(json!({ "t": "ask", "name": "agentTool", "body": {} }));
    let first = relayed["id"].clone();
    gui.frame(5000, |f| f["t"] == "ask" && f["id"] != first);
    drop(gui);
    assert_eq!(
        tool.reply(pending, 10_000),
        json!({ "ok": false, "error": "The Wraithgrid window closed." })
    );
}

/// A team's run (#282): its coordinator's commands are asks named `team`. With command-line
/// access off everything else stays shut meanwhile, by the host itself.
#[test]
fn a_teams_commands_pass_without_command_line_access_which_stays_shut_meanwhile() {
    let h = Host::start();
    let mut gui = Client::open(&h);
    gui.send(json!({ "t": "config", "cliAccess": false }));
    let typed = scratch("typed").join("typed.txt");
    let r = gui.request(sh("p1", &format!("cat > \"{}\"", typed.display())));
    assert_eq!(r["ok"], true, "{r}");

    let size = "trap 'stty size' WINCH; echo up; while :; do sleep 0.1; done";
    let r = gui.request(sh("p2", size));
    assert_eq!(r["ok"], true, "{r}");
    until(5000, "p2", || gui.output("p2").contains("up").then_some(()));

    let mut lead = Client::open_as(&h, "tool");
    let give = json!({ "op": "give", "key": "s", "from": "c1", "agent": "B", "text": "go" });
    let pending = lead.send_with_id(json!({ "t": "ask", "name": "team", "body": give }));
    let asked = gui.frame(5000, |f| f["t"] == "ask");
    assert_eq!(
        (&asked["name"], &asked["body"]),
        (&json!("team"), &give),
        "as it was sent"
    );

    // `wraithgrid list` and `send` begin as role `cli`: refused at the door.
    let hello = json!({ "t": "hello", "protocol": 1, "appVersion": "1.0.0", "token": h.token, "role": "cli" });
    let write = json!({ "t": "write", "paneId": "p1", "data": "hi\n" });
    let mut cli = Client::connect(&h);
    cli.send(hello);
    cli.send_with_id(json!({ "t": "list" }));
    cli.send_with_id(write.clone());
    let first = cli.frame(5000, |_| true);
    assert_eq!(first["t"], "refused", "{first}");
    assert!(
        first["error"]
            .as_str()
            .unwrap()
            .contains("Command-line access is off"),
        "{first}"
    );
    until(5000, "the host to hang up", || cli.closed().then_some(()));
    assert_eq!(cli.frames().len(), 1, "nothing after the refusal");

    // The coordinator's own way in reaches no terminal either, and can't open the other one.
    for frame in [
        json!({ "t": "list" }),
        json!({ "t": "read", "paneId": "p1" }),
        json!({ "t": "wait", "paneId": "p1", "until": "idle", "timeoutMs": 10 }),
        json!({ "t": "attach", "paneId": "p1", "cols": 80, "rows": 24 }),
        json!({ "t": "gui", "action": { "kind": "chat", "op": "send" } }),
        json!({ "t": "shutdown", "exit": false }),
    ] {
        assert_eq!(
            lead.request(frame.clone()),
            json!({ "ok": false, "error": "Only the Wraithgrid window may do that." }),
            "{frame}"
        );
    }
    lead.send(write);
    lead.send(json!({ "t": "resize", "paneId": "p2", "cols": 9, "rows": 9 }));
    lead.send(json!({ "t": "kill", "paneId": "p1" }));
    lead.send(json!({ "t": "config", "cliAccess": true }));
    // The last one was handled once this is answered.
    let r = lead.request(json!({ "t": "list" }));
    assert_eq!(r["ok"], false);
    let mut cli = Client::connect(&h);
    cli.send(json!({ "t": "hello", "protocol": 1, "appVersion": "1.0.0", "token": h.token, "role": "cli" }));
    assert_eq!(cli.frame(5000, |_| true)["t"], "refused");
    // The window can still resize and type: only its size and words are there.
    gui.send(json!({ "t": "resize", "paneId": "p2", "cols": 50, "rows": 20 }));
    until(5000, "the window's size", || {
        gui.output("p2").contains("20 50").then_some(())
    });
    assert!(!gui.output("p2").contains("9 9"));
    gui.send(json!({ "t": "write", "paneId": "p1", "data": "mine\n" }));
    until(5000, "the window's words", || {
        let text = std::fs::read_to_string(&typed).ok()?;
        text.ends_with("mine\n").then_some(text)
    });
    assert_eq!(std::fs::read_to_string(&typed).unwrap(), "mine\n");

    let done = json!({ "ok": true, "id": "t1" });
    gui.send(json!({ "t": "askReply", "id": asked["id"], "reply": done }));
    assert_eq!(lead.reply(pending, 10_000), done);
}

// ---- Screens restored on attach draw the same as they did live -----------------------------

fn fixtures() -> Vec<(&'static str, String)> {
    let e = ESC;
    vec![
        (
            "plain",
            "first line\r\nsecond line\r\n  indented\r\nlast".into(),
        ),
        (
            "colours",
            lines(8, |i| format!("{e}[3{i}mfg{i}{e}[0m {e}[4{i}mbg{i}{e}[0m"))
                + &format!(
                    "\r\n{e}[38;5;202m256{e}[48;5;22m on{e}[0m {e}[38;2;10;200;30mtrue{e}[0m"
                ),
        ),
        (
            "attributes",
            format!(
                "{e}[1mbold{e}[0m {e}[2mdim{e}[0m {e}[3mitalic{e}[0m {e}[4munder{e}[0m \
                 {e}[7minverse{e}[0m {e}[1;3;4;31mmixed{e}[0m"
            ),
        ),
        (
            "wide",
            "日本語テキスト\r\n😀 emoji 🙂 ok\r\nmix 中文 and text".into(),
        ),
        ("wrapped", format!("{}\r\nnext", "0123456789".repeat(12))),
        (
            "cursor and erase",
            format!("aaaaaaaaaa\r\nbbbbbbbbbb\r\ncccccccccc{e}[2;3H{e}[K{e}[1;5H{e}[1K{e}[3;1HX"),
        ),
        (
            "scroll region",
            format!(
                "top\r\n{e}[3;6r{e}[3;1H{}{e}[r{e}[10;1Hbelow",
                lines(9, |i| format!("region {i}"))
            ),
        ),
        ("scrollback", lines(300, |i| format!("scroll line {i}"))),
        (
            "past the scrollback cap",
            lines(5100, |i| format!("cap {i}")),
        ),
        (
            "cleared after scrollback",
            format!(
                "{}{e}[2J{e}[Htop line\r\nsecond",
                lines(60, |i| format!("old {i}"))
            ),
        ),
        (
            "cursor above blank rows",
            format!(
                "{}\r\n\r\n\r\n{e}[3Aprompt> ",
                lines(40, |i| format!("log {i}"))
            ),
        ),
        (
            "modes and hidden cursor",
            format!("modes{e}[?2004h{e}[?1h{e}={e}[?25l{e}[5;7H"),
        ),
        ("alternate screen", alternate_screen()),
    ]
}

fn alternate_screen() -> String {
    let e = ESC;
    format!("under{e}[?1049h{e}[2;3Halt screen text{e}[5;1H{e}[1mbold alt{e}[0m")
}

#[test]
fn every_screen_restores_on_attach_like_it_drew_live() {
    let h = Host::start();
    let dir = scratch("fixtures");
    let (cols, rows) = (40, 12);
    let mut failed = Vec::new();
    for (name, data) in fixtures() {
        let file = dir.join(format!("{}.txt", name.replace(' ', "_")));
        std::fs::write(&file, data).unwrap();
        let mut live = Client::open(&h);
        let pane = unique("fx");
        live.request(cat_pane(&pane, &file, cols, rows));
        live.settle(&pane, 150, 15_000);
        // ADR 0004, known differences: alacritty keeps a screen cleared with `ESC[2J` in its
        // scrollback, xterm and the host drop it; there only the screen is compared.
        let top = |t: &Term<VoidListener>| {
            if name == "cleared after scrollback" {
                Line(0)
            } else {
                t.grid().topmost_line()
            }
        };
        let live_term = fed(&live.output(&pane), cols, rows);
        let truth = drawn_from(&live_term, top(&live_term));
        let mut other = Client::open(&h);
        other.request(json!({ "t": "attach", "paneId": pane, "cols": cols, "rows": rows }));
        let restored_term = fed(&other.replay(&pane), cols, rows);
        let restored = drawn_from(&restored_term, top(&restored_term));
        live.send(json!({ "t": "kill", "paneId": pane }));
        if restored != truth {
            let (t, r) = (&truth.lines, &restored.lines);
            let at = (0..t.len().min(r.len()))
                .find(|&i| t[i] != r[i])
                .unwrap_or(t.len().min(r.len()));
            failed.push(format!(
                "{name}: alternate {} vs {}, cursor {:?} vs {:?}, modes {:?} vs {:?}, \
                 {} vs {} rows, first difference at row {at}:\n  live     {:?}\n  restored {:?}",
                truth.alternate,
                restored.alternate,
                truth.cursor,
                restored.cursor,
                truth.modes,
                restored.modes,
                t.len(),
                r.len(),
                t.get(at),
                r.get(at)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// ---- The terminal reflows the normal buffer on resize; the host must keep the same text ------

#[test]
fn resizes_keep_the_same_text_cells_and_cursor_as_the_app_terminal() {
    let cases: [(&str, &[(u16, u16)]); 5] = [
        ("narrower then back", &[(20, 12), (40, 12)]),
        ("much narrower then wider", &[(7, 6), (60, 15)]),
        ("fewer rows then more", &[(40, 4), (40, 20)]),
        ("collapsed to 1x1 then back", &[(1, 1), (40, 12)]),
        ("wider then narrower", &[(90, 12), (25, 12)]),
    ];
    let h = Host::start();
    let dir = scratch("resize");
    let file = dir.join("resize.txt");
    let e = ESC;
    std::fs::write(
        &file,
        format!(
            "short\r\n{e}[1mbold{e}[0m line\r\n{}\r\n{e}[32mgreen{e}[0m and more\r\n$ prompt",
            "long wrapped text ".repeat(6)
        ),
    )
    .unwrap();
    let mut failed = Vec::new();
    for (name, steps) in cases {
        let mut c = Client::open(&h);
        let pane = unique("rz");
        c.request(cat_pane(&pane, &file, 40, 12));
        until(5000, "output", || {
            c.output(&pane).contains("prompt").then_some(())
        });
        sleep(200);
        // The reference: the app's terminal given the same output and the same resizes.
        let mut reference = term(40, 12);
        let mut parser = Processor::<StdSyncHandler>::new();
        parser.advance(&mut reference, c.output(&pane).as_bytes());
        for &(cols, rows) in steps {
            c.send(json!({ "t": "resize", "paneId": pane, "cols": cols, "rows": rows }));
            reference.resize(TermSize::new(cols as usize, rows as usize));
            sleep(100);
        }
        let (cols, rows) = *steps.last().unwrap();
        let host_text = c.request(json!({ "t": "read", "paneId": pane, "lines": 200 }))["text"]
            .as_str()
            .unwrap()
            .to_string();
        let mut other = Client::open(&h);
        other.request(json!({ "t": "attach", "paneId": pane, "cols": cols, "rows": rows }));
        let host_drawn = draw(&other.replay(&pane), cols, rows);
        let ref_text = text(&reference, 200);
        let ref_drawn = drawn(&reference);
        c.send(json!({ "t": "kill", "paneId": pane }));

        // The host keeps a space the program wrote at the end of a line (as xterm did);
        // alacritty can't tell it from an empty cell, so line ends are compared trimmed.
        let (hl, rl): (Vec<&str>, Vec<&str>) = (
            host_text.split('\n').map(str::trim_end).collect(),
            ref_text.split('\n').collect(),
        );
        let mut problems = Vec::new();
        // Every line but the cursor's is the same, row for row and cell for cell.
        if hl[..hl.len() - 1] != rl[..rl.len() - 1] {
            problems.push(format!("text {hl:?} vs {rl:?}"));
        }
        let (hd, rd) = (&host_drawn.lines, &ref_drawn.lines);
        if hd[..hd.len().saturating_sub(1)] != rd[..rd.len().saturating_sub(1)] {
            let at = (0..hd.len().min(rd.len()))
                .find(|&i| hd[i] != rd[i])
                .unwrap_or(hd.len().min(rd.len()));
            problems.push(format!(
                "cells: {} vs {} rows, first difference at row {at}: {:?} vs {:?}",
                hd.len(),
                rd.len(),
                hd.get(at),
                rd.get(at)
            ));
        }
        // Where the screen sits after a reflow differs (alacritty moves rows a narrower width
        // pushed down into the scrollback, xterm and the host keep them on screen): the cursor
        // is compared as a row of the whole buffer.
        if host_drawn.cursor_in_buffer != ref_drawn.cursor_in_buffer {
            problems.push(format!(
                "cursor row {:?} vs {:?}",
                host_drawn.cursor, ref_drawn.cursor
            ));
        }
        // ADR 0004, known differences: a terminal may cut the cursor's line when it reflows
        // a much narrower width; the host keeps the whole line, with the cursor after its text.
        let (h_last, r_last) = (*hl.last().unwrap(), *rl.last().unwrap());
        if !h_last.starts_with(r_last) {
            problems.push(format!("cursor line {h_last:?} vs {r_last:?}"));
        }
        if !problems.is_empty() {
            failed.push(format!("{name}: {}", problems.join("; ")));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// #134: a screen far over MAX_FRAME as one frame arrives in pieces every client can read.
#[test]
fn a_big_screen_is_restored_in_frames_under_the_4_mb_limit_drawn_the_same() {
    let h = Host::start();
    let dir = scratch("big");
    let file = dir.join("big.txt");
    let e = ESC;
    let row = |i: usize| {
        (0..60)
            .map(|k| format!("{e}[48;5;{}m{e}[38;5;{}mab", (i + k) % 256, (k * 7) % 256))
            .collect::<String>()
            + &format!("{e}[0m")
    };
    std::fs::write(&file, lines(5000, row)).unwrap();
    let (cols, rows) = (200, 50);
    let mut live = Client::open(&h);
    live.request(cat_pane("big", &file, cols, rows));
    live.settle("big", 300, 30_000);
    let mut other = Client::open(&h);
    other.request_within(
        json!({ "t": "attach", "paneId": "big", "cols": cols, "rows": rows }),
        30_000,
    );
    let parts = other
        .frames()
        .iter()
        .filter(|f| f["t"] == "data" && f["paneId"] == "big" && f["replay"] == true)
        .count();
    let replay = other.replay("big");
    assert!(
        json!(replay).to_string().len() > 4 * 1024 * 1024,
        "would have been one oversized frame"
    );
    assert!(parts > 1, "{parts} pieces");
    assert!(other.max_line() < 4 * 1024 * 1024, "largest frame");
    let truth = draw(&live.output("big"), cols, rows);
    let restored = draw(&replay, cols, rows);
    assert_eq!(restored.lines, truth.lines);
    assert_eq!(restored.cursor, truth.cursor);
    live.send(json!({ "t": "kill", "paneId": "big" }));
    let _ = std::fs::remove_dir_all(dir);
}

// ADR 0004, known differences: vt100 keeps only the active buffer, so the normal buffer under
// a full-screen program is not restored by the host. Pinned so a change is noticed.
#[test]
fn leaving_the_alternate_screen_after_a_restore_shows_a_blank() {
    let h = Host::start();
    let dir = scratch("alt");
    let file = dir.join("alt_leave.txt");
    std::fs::write(&file, alternate_screen()).unwrap();
    let mut live = Client::open(&h);
    live.request(cat_pane("alt", &file, 40, 12));
    until(5000, "alt output", || {
        live.output("alt").contains("bold alt").then_some(())
    });
    sleep(300);
    let mut other = Client::open(&h);
    other.request(json!({ "t": "attach", "paneId": "alt", "cols": 40, "rows": 12 }));
    let left = draw(&format!("{}\x1b[?1049l", other.replay("alt")), 40, 12);
    assert!(!left.alternate);
    assert!(!left.lines.join("\n").contains("u|1|"), "{:?}", left.lines);
    live.send(json!({ "t": "kill", "paneId": "alt" }));
    let _ = std::fs::remove_dir_all(dir);
}
