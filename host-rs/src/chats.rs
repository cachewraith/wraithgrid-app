//! The chats the host runs (ADR 0006): each a CLI on plain pipes whose output lines are numbered
//! and kept until the window has saved them. The host never reads them; the window that attaches
//! does, from the line it saved last. No window: the CLI goes on, and one that asks something waits.
//!
//! Threads per chat: one reads stdout, one stderr's tail, one writes stdin, one waits for the end.
//! Locks: the map, then a chat, then the server's state (through `send`), never the other way.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::chat_frames::{self as frames, ChatFrame, OpenChat};
use crate::chat_log::{Body, ChatLog};
use crate::protocol;

/// A line this long is no protocol line: skipped rather than grown without end.
const LINE_MAX: usize = 16_000_000;
/// The most one message may take on its way in (20 images of 7 MB).
const INPUT_MAX: usize = 200_000_000;
const STDERR_KEEP: usize = 2000;
/// How long the exit waits for the last output: a tool left running may hold the pipes open.
const DRAIN_WAIT: Duration = Duration::from_millis(500);
/// Bytes on their way to a window that it hasn't said it took in.
const CREDIT: usize = 1024 * 1024;
/// Lines read from the log at a time.
const STEP: usize = 256 * 1024;
const KILL_GRACE: Duration = Duration::from_millis(2000);
#[cfg(unix)]
const TREE_POLL: Duration = Duration::from_millis(100);
#[cfg(unix)]
const TOOL_GRACE: Duration = Duration::from_millis(500);

type Send1 = Box<dyn Fn(u64, &Value) + Send + Sync>;

pub struct Chats {
    map: Mutex<Map>,
    /// Sends a frame to a client.
    send: Send1,
    /// A chat went: the host may have nothing left to do.
    gone: Box<dyn Fn() + Send + Sync>,
    /// Where logs that outgrow memory go.
    dir: PathBuf,
}

#[derive(Default)]
struct Map {
    chats: HashMap<String, Arc<Chat>>,
    opened: u64,
    stopping: bool,
}

struct Chat {
    id: String,
    pane_id: String,
    pid: u32,
    /// The later one started wins when a pane has two.
    order: u64,
    note: Value,
    child: Mutex<Child>,
    st: Mutex<St>,
    /// Room in the log again, or the process ended, or it is being stopped.
    changed: Condvar,
}

struct St {
    log: ChatLog,
    /// None once stdin is closed.
    input: Option<mpsc::Sender<Vec<u8>>>,
    /// The last whole input, and the parts of the next one.
    last_input: u64,
    partial: Vec<u8>,
    notes: VecDeque<(u64, u64, Value)>,
    owner: Option<Owner>,
    exited: bool,
    out_done: bool,
    err_done: bool,
    stderr: String,
    /// Being stopped: its output is nobody's any more.
    ending: bool,
}

/// The window that shows the chat.
struct Owner {
    client: u64,
    /// The next line to send, and those sent but not taken in yet.
    next: u64,
    sent: VecDeque<(u64, usize)>,
    bytes: usize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The folder for logs, empty: what is in it belonged to a host that died.
fn fresh_dir(dir: &PathBuf) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    for e in std::fs::read_dir(dir)?.flatten() {
        if e.path().extension().is_some_and(|x| x == "log") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

impl Chats {
    pub fn new(dir: PathBuf, send: Send1, gone: Box<dyn Fn() + Send + Sync>) -> Arc<Self> {
        if let Err(e) = fresh_dir(&dir) {
            eprintln!("chat logs: {}: {e}", dir.display());
        }
        Arc::new(Chats {
            map: Mutex::default(),
            send,
            gone,
            dir,
        })
    }

    /// Nothing runs and no window is owed anything.
    pub fn is_empty(&self) -> bool {
        lock(&self.map).chats.is_empty()
    }

    fn get(&self, id: &str) -> Option<Arc<Chat>> {
        lock(&self.map).chats.get(id).cloned()
    }

    /// The chats for `list`, those started first ahead.
    pub fn list(&self) -> Vec<Value> {
        let mut all: Vec<Arc<Chat>> = lock(&self.map).chats.values().cloned().collect();
        all.sort_by_key(|c| c.order);
        all.iter()
            .map(|c| {
                let st = lock(&c.st);
                json!({
                    "chat": c.id,
                    "paneId": c.pane_id,
                    "pid": c.pid,
                    "exited": st.exited,
                    "ending": st.ending,
                })
            })
            .collect()
    }

    /// One frame from window `client`; false drops it.
    pub fn handle(self: &Arc<Self>, client: u64, raw: &Value) -> bool {
        let Some(f) = frames::parse(raw) else {
            return false;
        };
        match f {
            ChatFrame::Open { id, req } => {
                let r = match self.open(client, *req) {
                    Ok(pid) => json!({ "ok": true, "pid": pid }),
                    Err(e) => protocol::err(&e),
                };
                (self.send)(client, &protocol::reply(id, r));
            }
            ChatFrame::Attach {
                id,
                chat,
                from,
                input,
            } => {
                let r = match self.get(&chat) {
                    Some(c) if self.attach(&c, client, from, input) => json!({ "ok": true }),
                    _ => protocol::missing("No such chat."),
                };
                (self.send)(client, &protocol::reply(id, r));
                if let Some(c) = self.get(&chat) {
                    self.pump(&c, &mut lock(&c.st));
                }
            }
            ChatFrame::Input {
                chat,
                s,
                after,
                note,
                part,
                end,
            } => {
                if let Some(c) = self.get(&chat) {
                    return take_input(&mut lock(&c.st), client, s, after, note, &part, end);
                }
            }
            ChatFrame::Ack {
                chat,
                got,
                saved,
                input,
            } => {
                if let Some(c) = self.get(&chat) {
                    self.ack(&c, client, got, saved, input);
                }
            }
            ChatFrame::Kill { chat, tree } => {
                if let Some(c) = self.get(&chat) {
                    self.kill(&c, tree);
                }
            }
        }
        true
    }

    fn open(self: &Arc<Self>, client: u64, req: OpenChat) -> Result<u32, String> {
        // Under the map's lock to the end, so a stop of everything finds it or refuses it.
        let mut map = lock(&self.map);
        if map.stopping {
            return Err("The background host is stopping.".into());
        }
        if map.chats.contains_key(&req.chat) {
            return Err("That chat runs already.".into());
        }
        let mut cmd = Command::new(&req.file);
        cmd.args(&req.args)
            .current_dir(&req.cwd)
            .env_clear()
            .envs(req.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Its own process group, so a stop reaches the tools it started too.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let (stdin, stdout, stderr) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (input, lines) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let Some(mut stdin) = stdin else { return };
            for l in lines {
                if stdin.write_all(&l).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        map.opened += 1;
        let chat = Arc::new(Chat {
            pid: child.id(),
            order: map.opened,
            note: req.note,
            child: Mutex::new(child),
            st: Mutex::new(St {
                log: ChatLog::new(self.dir.join(format!("{}.log", req.chat))),
                input: Some(input),
                last_input: 0,
                partial: Vec::new(),
                notes: VecDeque::new(),
                owner: Some(Owner::new(client, 1)),
                exited: false,
                out_done: stdout.is_none(),
                err_done: stderr.is_none(),
                stderr: String::new(),
                ending: false,
            }),
            changed: Condvar::new(),
            id: req.chat,
            pane_id: req.pane_id,
        });
        // One process per pane: two would write one conversation.
        let old: Vec<Arc<Chat>> = map
            .chats
            .values()
            .filter(|c| c.pane_id == chat.pane_id)
            .cloned()
            .collect();
        map.chats.insert(chat.id.clone(), Arc::clone(&chat));
        drop(map);
        for c in old {
            self.kill(&c, true);
        }
        if let Some(out) = stdout {
            let (me, c) = (Arc::clone(self), Arc::clone(&chat));
            std::thread::spawn(move || {
                read_lines(out, |l| me.line(&c, l));
                lock(&c.st).out_done = true;
                c.changed.notify_all();
                me.settle(&c);
            });
        }
        if let Some(err) = stderr {
            let c = Arc::clone(&chat);
            std::thread::spawn(move || {
                keep_tail(err, &c);
                lock(&c.st).err_done = true;
                c.changed.notify_all();
            });
        }
        let pid = chat.pid;
        let me = Arc::clone(self);
        std::thread::spawn(move || me.wait(&chat));
        Ok(pid)
    }

    /// A line of the CLI's. Waits while the log is full, which leaves the rest in its pipe.
    fn line(&self, c: &Chat, text: &str) {
        let mut st = lock(&c.st);
        while st.log.is_full() && !st.ending {
            st = c.changed.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
        if st.ending {
            return;
        }
        st.log.push(now_ms(), Body::Line(text.into()));
        self.pump(c, &mut st);
    }

    /// Sends what the window has credit for.
    fn pump(&self, c: &Chat, st: &mut St) {
        let St {
            owner: Some(o),
            log,
            ending: false,
            ..
        } = st
        else {
            return;
        };
        while o.bytes < CREDIT && o.next <= log.last() {
            let got = match log.read(o.next, STEP) {
                Ok(got) if !got.is_empty() => got,
                Ok(_) => return,
                Err(e) => {
                    // Not sent and not skipped: an attach tries again from there.
                    eprintln!("chat {}: its log: {e}", c.id);
                    return;
                }
            };
            for f in frames::entries(&c.id, &got) {
                (self.send)(o.client, &f);
            }
            for e in &got {
                o.next = e.n + 1;
                o.bytes += e.size();
                o.sent.push_back((e.n, e.size()));
            }
        }
    }

    /// The window `client` shows it from line `from` on; whoever had it is told.
    fn attach(&self, c: &Chat, client: u64, from: u64, input: u64) -> bool {
        let mut st = lock(&c.st);
        if st.ending {
            return false;
        }
        if let Some(o) = st.owner.take().filter(|o| o.client != client) {
            (self.send)(o.client, &frames::ended(&c.id, true));
        }
        st.partial.clear();
        for (s, after, note) in st.notes.iter().filter(|(s, ..)| *s > input) {
            (self.send)(client, &frames::note(&c.id, *s, *after, note));
        }
        let (first, last) = (st.log.first(), st.log.last());
        (self.send)(
            client,
            &frames::attached(&c.id, &c.note, st.last_input, first, last),
        );
        st.owner = Some(Owner::new(client, from.max(first)));
        true
    }

    fn ack(&self, c: &Arc<Chat>, client: u64, got: u64, saved: u64, input: u64) {
        {
            let mut st = lock(&c.st);
            let Some(o) = st.owner.as_mut().filter(|o| o.client == client) else {
                return;
            };
            while o.sent.front().is_some_and(|(n, _)| *n <= got) {
                if let Some((_, size)) = o.sent.pop_front() {
                    o.bytes -= size;
                }
            }
            st.log.trim(saved);
            st.notes.retain(|(s, ..)| *s > input);
            c.changed.notify_all();
            self.pump(c, &mut st);
        }
        self.settle(c);
    }

    /// Lets go of a chat that ended and whose every line the window has on disk.
    fn settle(&self, c: &Chat) {
        let over = {
            let st = lock(&c.st);
            st.exited && st.out_done && !st.ending && st.log.first() > st.log.last()
        };
        if over {
            lock(&self.map).chats.remove(&c.id);
            (self.gone)();
        }
    }

    /// Reports the end once the last output is in.
    fn wait(&self, c: &Chat) {
        os::wait_exit(&c.child);
        let until = Instant::now() + DRAIN_WAIT;
        let mut st = lock(&c.st);
        while !(st.out_done && st.err_done) {
            let left = until.saturating_duration_since(Instant::now());
            // A reader held up by a full log is not a tool holding the pipe: wait for it.
            let full = st.log.is_full();
            if left.is_zero() && !full {
                break;
            }
            let nap = if full { DRAIN_WAIT } else { left };
            st = c
                .changed
                .wait_timeout(st, nap)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            if st.ending {
                break;
            }
        }
        drop(st);
        let status = lock(&c.child).wait().ok();
        let mut st = lock(&c.st);
        st.exited = true;
        st.input = None;
        if !st.ending {
            #[cfg(unix)]
            let signal = status
                .as_ref()
                .and_then(std::os::unix::process::ExitStatusExt::signal);
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            let code = status.and_then(|s| s.code());
            let exit = json!({ "code": code, "signal": signal, "stderr": st.stderr });
            st.log.push(now_ms(), Body::Exit(exit.to_string().into()));
            self.pump(c, &mut st);
        }
        c.changed.notify_all();
    }

    /// Stops it on a thread of its own; `tree`: with every process it started.
    fn kill(self: &Arc<Self>, c: &Arc<Chat>, tree: bool) {
        {
            let mut st = lock(&c.st);
            if st.ending {
                return;
            }
            st.ending = true;
            c.changed.notify_all();
        }
        let (me, c) = (Arc::clone(self), Arc::clone(c));
        std::thread::spawn(move || {
            os::end(&c, tree);
            me.over(&c);
        });
    }

    fn over(&self, c: &Chat) {
        lock(&self.map).chats.remove(&c.id);
        if let Some(o) = lock(&c.st).owner.take() {
            (self.send)(o.client, &frames::ended(&c.id, false));
        }
        (self.gone)();
    }

    /// Ends every chat and all it started, and waits for that. No new one starts until
    /// [`Chats::resume`].
    pub fn stop_all(self: &Arc<Self>) {
        let all: Vec<Arc<Chat>> = {
            let mut map = lock(&self.map);
            map.stopping = true;
            map.chats.values().cloned().collect()
        };
        let ends: Vec<_> = all
            .into_iter()
            .map(|c| {
                let me = Arc::clone(self);
                std::thread::spawn(move || {
                    // One a window closed just now may be ending without its tree.
                    lock(&c.st).ending = true;
                    c.changed.notify_all();
                    os::end(&c, true);
                    me.over(&c);
                })
            })
            .collect();
        for t in ends {
            let _ = t.join();
        }
    }

    pub fn resume(&self) {
        lock(&self.map).stopping = false;
    }

    /// The window went: its chats go on without it.
    pub fn disconnected(&self, client: u64) {
        let all: Vec<Arc<Chat>> = lock(&self.map).chats.values().cloned().collect();
        for c in all {
            let mut st = lock(&c.st);
            if st.owner.as_ref().is_some_and(|o| o.client == client) {
                st.owner = None;
                st.partial.clear();
            }
        }
    }
}

impl Owner {
    fn new(client: u64, next: u64) -> Self {
        Owner {
            client,
            next,
            sent: VecDeque::new(),
            bytes: 0,
        }
    }
}

/// Takes in a part of an input; whole, it goes to the CLI unless that has it already. False when it
/// is past all limits.
fn take_input(
    st: &mut St,
    client: u64,
    s: u64,
    after: u64,
    note: Option<Value>,
    part: &str,
    end: bool,
) -> bool {
    if !st.owner.as_ref().is_some_and(|o| o.client == client) {
        return true;
    }
    if st.partial.len() + part.len() > INPUT_MAX {
        return false;
    }
    st.partial.extend_from_slice(part.as_bytes());
    if !end {
        return true;
    }
    let mut line = std::mem::take(&mut st.partial);
    if s <= st.last_input {
        return true;
    }
    st.last_input = s;
    if let Some(n) = note {
        st.notes.push_back((s, after, n));
    }
    if let Some(tx) = st.input.as_ref().filter(|_| !line.is_empty()) {
        line.push(b'\n');
        let _ = tx.send(line);
    }
    true
}

/// Splits a stream into lines (no trailing newline), skipping any past [`LINE_MAX`].
fn read_lines(stream: impl Read, mut each: impl FnMut(&str)) {
    let mut r = BufReader::with_capacity(64 * 1024, stream);
    let mut buf: Vec<u8> = Vec::new();
    let mut skipping = false;
    loop {
        let (used, newline) = match r.fill_buf() {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Ok([]) | Err(_) => break,
            Ok(chunk) => {
                let nl = chunk.iter().position(|b| *b == b'\n');
                if !skipping {
                    buf.extend_from_slice(&chunk[..nl.unwrap_or(chunk.len())]);
                }
                (nl.map_or(chunk.len(), |i| i + 1), nl.is_some())
            }
        };
        r.consume(used);
        if buf.len() > LINE_MAX {
            buf = Vec::new();
            skipping = true;
        }
        if newline {
            if !skipping {
                each(&String::from_utf8_lossy(&buf));
            }
            buf.clear();
            skipping = false;
        }
    }
    if !skipping && !buf.is_empty() {
        each(&String::from_utf8_lossy(&buf));
    }
}

fn keep_tail(mut stream: impl Read, c: &Chat) {
    let mut buf = [0u8; 4096];
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        let mut st = lock(&c.st);
        st.stderr.push_str(&String::from_utf8_lossy(&buf[..n]));
        let len = st.stderr.chars().count();
        if let Some((cut, _)) = st
            .stderr
            .char_indices()
            .nth(len.saturating_sub(STDERR_KEEP))
        {
            st.stderr.drain(..cut);
        }
    }
}

/// Waits up to `timeout` for the CLI itself to be gone.
fn wait_gone(c: &Chat, timeout: Duration) -> bool {
    let st = lock(&c.st);
    let (st, _) = c
        .changed
        .wait_timeout_while(st, timeout, |s| !s.exited)
        .unwrap_or_else(PoisonError::into_inner);
    st.exited
}

#[cfg(unix)]
mod os {
    use super::*;
    use crate::tree::Tree;

    /// Waits until the process ended, leaving it to be reaped under its lock: until then its pid
    /// can't become another program's.
    pub fn wait_exit(child: &Mutex<Child>) {
        let pid = lock(child).id();
        loop {
            // SAFETY: waitid on our own child, into our own buffer; WNOWAIT leaves it a zombie.
            let r = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return;
            }
        }
    }

    /// To the CLI's group while the CLI is there (its pid is ours until it is reaped).
    fn signal(c: &Chat, sig: libc::c_int) {
        let mut child = lock(&c.child);
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        let pid = c.pid as libc::pid_t;
        // SAFETY: kill(2) on a process we started and have not reaped.
        unsafe {
            if libc::kill(-pid, sig) != 0 {
                libc::kill(pid, sig);
            }
        }
    }

    /// Asks it to end (it saves its conversation), then makes it. With `tree`, everything it
    /// started too, also what is started meanwhile. Its stdin stays open until its tools are
    /// known: with the CLI gone they'd be lost.
    pub fn end(c: &Chat, tree: bool) {
        // Looked at while the CLI can't be reaped: afterwards its pid may be another program's.
        let mut tools = {
            let mut child = lock(&c.child);
            (tree && matches!(child.try_wait(), Ok(None))).then(|| Tree::of(c.pid))
        };
        lock(&c.st).input = None;
        signal(c, libc::SIGTERM);
        if let Some(t) = &tools {
            t.signal(libc::SIGTERM);
        }
        let until = Instant::now() + KILL_GRACE;
        let mut gone_at: Option<Instant> = None;
        loop {
            if wait_gone(c, TREE_POLL) {
                gone_at.get_or_insert_with(Instant::now);
            }
            let running = tools.as_mut().is_some_and(Tree::look);
            if gone_at.is_some() && !running {
                return;
            }
            let now = Instant::now();
            if now >= until || gone_at.is_some_and(|g| now >= g + TOOL_GRACE) {
                break;
            }
            if gone_at.is_some() {
                std::thread::sleep(TREE_POLL);
            }
        }
        signal(c, libc::SIGKILL);
        if let Some(t) = &mut tools {
            t.look();
            t.signal(libc::SIGKILL);
        }
        wait_gone(c, KILL_GRACE);
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};

    pub fn wait_exit(child: &Mutex<Child>) {
        let handle = lock(child).as_raw_handle() as isize;
        // SAFETY: the handle lives as long as the child, which this thread's chat keeps.
        unsafe { WaitForSingleObject(handle as _, INFINITE) };
    }

    /// Windows has no gentle way to ask: with `tree` at once, while the CLI still links it.
    pub fn end(c: &Chat, tree: bool) {
        if !tree {
            lock(&c.st).input = None;
            if wait_gone(c, KILL_GRACE) {
                return;
            }
        }
        let _ = Command::new("taskkill")
            .args(["/PID", &c.pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        lock(&c.st).input = None;
        if !wait_gone(c, KILL_GRACE) {
            let _ = lock(&c.child).kill();
            wait_gone(c, KILL_GRACE);
        }
    }
}
