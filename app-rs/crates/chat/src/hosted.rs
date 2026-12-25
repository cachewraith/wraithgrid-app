//! A chat whose CLI runs in the background host (ADR 0006), so it outlives the window. The host
//! keeps the CLI's output as numbered lines; a [`ChatSession`] folds each into its state once,
//! whoever's session it is: a view saved at line N with [`ChatSession::checkpoint`] goes on with
//! [`ChatSession::join`] from line N + 1, so nothing is missing or doubled.
//!
//! What goes to the CLI is numbered too. The user's own (a message, an answer, a Stop) leaves
//! with [`ChatSession::flush`], after the view was saved with it: folding again from a save then
//! meets no unknown input, gives the same numbers, and the host drops those it had.
//!
//! One thread per chat talks to the host (`wire`), in order and off the UI thread; the lines
//! come on the connection's reader thread. With no host that can run chats, the CLI becomes a
//! child of this process, as before.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Weak};
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use serde_json::{json, Value};
use wraithgrid_core::host::chats::{ChatMsg, ChatOpen, ChatRefused, ChatSink};
use wraithgrid_core::host::client::PaneHost;

use crate::adapter::ChatAdapter;
use crate::json::{now_ms, random_token, to_base36};
use crate::session::{
    decode, ended, list_later, settle_later, spawn_local, stop_wait_later, validate, write_reply,
    ChatLaunch, ChatSession, Shared, Sink, StartError, State, TurnState,
};
use crate::types::{ChatEvent, NoticeLevel};

/// The saved form's version.
const VERSION: u64 = 1;
/// A line for the CLI longer than this (images) isn't kept in the saved view.
const KEEP_LINE: usize = 1024 * 1024;
/// Lines taken in are reported to the host in steps of this many bytes, well under its credit.
const ACK_STEP: usize = 128 * 1024;
/// How long a quit waits for what is still on its way to the host.
const DRAIN: Duration = Duration::from_secs(2);

const HOST_GONE: &str = mark!("The background host stopped.");

/// What the wire thread does, in order.
enum Cmd {
    Input(u64, String),
    Ack {
        got: u64,
        saved: u64,
    },
    Kill {
        tree: bool,
    },
    /// The link broke: once more, from this line.
    Again {
        from: u64,
    },
    Drained(Sender<()>),
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Waiting for the host's answer; `first`: this session never had the chat before.
    Joining {
        first: bool,
    },
    /// Reading what came while no window was there, up to line `last`; the CLI has had inputs up
    /// to `input`.
    CatchUp {
        last: u64,
        input: u64,
    },
    Live,
    /// The host has no such chat (any more).
    Gone,
}

/// How far a session has read its chat, and what is on its way there.
pub(crate) struct Fold {
    chat: String,
    /// The last line folded, and the last whose events the view has taken.
    n: u64,
    got: u64,
    /// The last input numbered, and those the host hasn't said it has (None: too long to be
    /// saved). Up to `sent` they are on their way.
    s: u64,
    out: VecDeque<(u64, Option<String>)>,
    sent: u64,
    /// One of `out` is the user's: they wait for the view to be saved.
    held: bool,
    phase: Phase,
    saved: u64,
    /// Bytes folded since the last ack.
    bytes: usize,
    wire: Sender<Cmd>,
    /// It was stopped, maybe before the host had it.
    off: Arc<AtomicBool>,
}

impl Fold {
    fn new(chat: String, phase: Phase, wire: Sender<Cmd>) -> Self {
        Fold {
            chat,
            n: 0,
            got: 0,
            s: 0,
            out: VecDeque::new(),
            sent: 0,
            held: false,
            phase,
            saved: 0,
            bytes: 0,
            wire,
            off: Arc::default(),
        }
    }

    /// Not caught up yet with a chat that ran without this window.
    pub(crate) fn joining(&self) -> bool {
        matches!(
            self.phase,
            Phase::Joining { first: true } | Phase::CatchUp { .. } | Phase::Gone
        )
    }

    pub(crate) fn push(&mut self, line: String, user: bool) {
        self.s += 1;
        if matches!(self.phase, Phase::CatchUp { input, .. } if self.s <= input) {
            // Said by the window before, too.
            return;
        }
        self.out.push_back((self.s, Some(line)));
        self.held |= user;
        if !self.held {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.held = false;
        if matches!(self.phase, Phase::Joining { .. } | Phase::Gone) {
            return;
        }
        for (s, line) in self.out.iter().filter(|(s, _)| *s > self.sent) {
            if let Some(line) = line {
                let _ = self.wire.send(Cmd::Input(*s, line.clone()));
            }
        }
        self.sent = self.s;
    }

    pub(crate) fn kill(&self, tree: bool) {
        self.off.store(true, Ordering::Relaxed);
        let _ = self.wire.send(Cmd::Kill { tree });
    }

    fn ack(&mut self) {
        self.bytes = 0;
        let _ = self.wire.send(Cmd::Ack {
            got: self.got,
            saved: self.saved,
        });
    }

    /// The view has everything folded so far.
    fn taken(&mut self, over: bool) {
        self.got = self.n;
        if self.bytes >= ACK_STEP || (over && self.bytes > 0) {
            self.ack();
        }
    }
}

/// Where a session is with its chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// Still reading what came without this window. It takes nothing from the user yet.
    Not,
    Live,
    /// The host has no such chat: start the CLI again.
    Gone,
}

/// Events for the view ([`ChatSession::take`]).
#[derive(Debug)]
pub struct Batch {
    /// Each with when it came (ms).
    pub events: Vec<(ChatEvent, i64)>,
    pub more: bool,
    pub joined: Joined,
}

/// What a saved view keeps of its session ([`ChatSession::checkpoint`]).
pub struct Checkpoint {
    /// None when there is nothing to go on with: no host, or the CLI ended.
    pub live: Option<Value>,
    n: u64,
}

impl Checkpoint {
    /// For a session read from a saved view and not joined yet.
    pub fn of_saved(live: Value) -> Self {
        Checkpoint {
            live: Some(live),
            n: 0,
        }
    }
}

#[cfg(test)]
impl Checkpoint {
    pub(crate) fn for_tests(live: Option<Value>) -> Self {
        Checkpoint { live, n: 0 }
    }
}

/// The chat a saved session belongs to.
pub fn chat_of(saved: &Value) -> Option<&str> {
    saved["chat"].as_str()
}

impl ChatSession {
    /// Starts the CLI for pane `pane_id` in the background host, or here when none can run it.
    /// `wake` says that [`ChatSession::take`] has something; it must not call the session.
    pub fn open(
        host: Arc<PaneHost>,
        pane_id: &str,
        launch: ChatLaunch,
        mut adapter: Box<dyn ChatAdapter>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<ChatSession, StartError> {
        validate(&launch.options)?;
        let args = launch.command_args(&mut *adapter);
        let env = launch.env_for(&mut *adapter);
        let hello = adapter.hello();
        let list = adapter.list_models();
        let (tx, rx) = mpsc::channel();
        let chat = format!(
            "{pane_id:.40}-{}{}",
            to_base36(now_ms().max(0) as u64),
            random_token()
        );
        let mut state = State::new(adapter);
        let fold = Fold::new(chat.clone(), Phase::Live, tx);
        let off = fold.off.clone();
        state.fold = Some(fold);
        for line in &hello {
            write_reply(&mut state, line);
        }
        let shared = Shared::new(state, Sink::Queue(Box::new(wake)), Some(&launch));
        if let Some(list) = list {
            list_later(&shared, list, &launch, env.clone());
        }
        let text = |p: &std::path::Path| p.to_str().map(String::from);
        let open = text(&launch.program)
            .zip(text(&launch.cwd))
            .map(|(file, cwd)| ChatOpen {
                chat: chat.clone(),
                pane_id: pane_id.to_string(),
                file,
                args: args.clone(),
                cwd,
                env: env.clone(),
            });
        let me = Arc::downgrade(&shared);
        std::thread::spawn(move || {
            let opened = match &open {
                Some(o) => host.chat_open(o, sink(&me), || !off.load(Ordering::Relaxed)),
                None => Err(ChatRefused::NoHost("not a UTF-8 path".into())),
            };
            let sh = me.upgrade();
            if let Ok(pid) = opened {
                if let Some(sh) = sh {
                    sh.pid.store(pid, Ordering::Relaxed);
                }
                // Also for a session that is gone: what it said last (a stop, a message before
                // a quit) is still to be done.
                return wire(&host, &chat, &me, rx);
            }
            let Some(sh) = sh else { return };
            match opened {
                Err(ChatRefused::Failed(e)) => {
                    let mut s = sh.lock();
                    s.no_start = true;
                    s.stderr = e;
                    ended(&sh, &mut s, None, None, now_ms());
                }
                _ => run_here(&sh, &launch, &args, &env, &rx),
            }
        });
        Ok(ChatSession { shared })
    }

    /// Goes on with the chat a view was saved with ([`Checkpoint::live`]): `adapter` is a fresh
    /// one of its CLI. None when the saved state can't be read. `launch` is for a CLI that lists
    /// its models on the side.
    pub fn join(
        host: Arc<PaneHost>,
        saved: &Value,
        mut adapter: Box<dyn ChatAdapter>,
        launch: Option<&ChatLaunch>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Option<ChatSession> {
        let chat = chat_of(saved)?.to_string();
        let num = |k: &str| saved[k].as_u64();
        let turns: TurnState = serde_json::from_value(saved["turns"].clone()).ok()?;
        let queue = serde_json::from_value(saved["queue"].clone()).ok()?;
        let out = serde_json::from_value(saved["out"].clone()).ok()?;
        if num("v") != Some(VERSION) || !adapter.restore(&saved["adapter"]) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let mut fold = Fold::new(chat.clone(), Phase::Joining { first: true }, tx);
        (fold.n, fold.s, fold.out) = (num("n")?, num("s")?, out);
        (fold.got, fold.saved) = (fold.n, fold.n);
        let from = fold.n + 1;
        let list = adapter.list_models();
        let mut state = State::new(adapter);
        (state.turns, state.queue, state.fold) = (turns, queue, Some(fold));
        let shared = Shared::new(state, Sink::Queue(Box::new(wake)), launch);
        if let (Some(list), Some(launch)) = (list, launch) {
            let env = launch.env_for(&mut *shared.lock().adapter);
            list_later(&shared, list, launch, env);
        }
        let me = Arc::downgrade(&shared);
        std::thread::spawn(move || {
            match host.chat_attach(&chat, from, sink(&me)) {
                Ok(()) => {}
                Err(ChatRefused::Kept(why)) => {
                    // Its host runs, and this Wraithgrid can't talk to it: not a second CLI on
                    // the same conversation, unless the user says so.
                    let Some(sh) = me.upgrade() else { return };
                    let mut s = sh.lock();
                    s.stderr = why;
                    return ended(&sh, &mut s, None, None, now_ms());
                }
                Err(_) => {
                    let Some(sh) = me.upgrade() else { return };
                    let mut s = sh.lock();
                    if let Some(f) = &mut s.fold {
                        f.phase = Phase::Gone;
                    }
                    if s.stopping {
                        s.exited = true;
                        sh.exit.notify_all();
                    }
                    return sh.wake();
                }
            }
            wire(&host, &chat, &me, rx);
        });
        Some(ChatSession { shared })
    }

    /// Up to `max` events for the view, in order.
    pub fn take(&self, max: usize) -> Batch {
        let mut s = self.shared.lock();
        let s = &mut *s;
        let many = s.queue.len().min(max);
        let events: Vec<_> = s.queue.drain(..many).collect();
        let more = !s.queue.is_empty();
        let over = s.exited;
        let joined = match &mut s.fold {
            _ if more => Joined::Not,
            None => Joined::Live,
            Some(f) => {
                f.taken(over);
                match f.phase {
                    Phase::Gone => Joined::Gone,
                    _ if over || !f.joining() => Joined::Live,
                    _ => Joined::Not,
                }
            }
        };
        Batch {
            events,
            more,
            joined,
        }
    }

    /// What to save with the view, whose thread has exactly the events taken so far.
    pub fn checkpoint(&self) -> Checkpoint {
        let s = self.shared.lock();
        let Some(f) = &s.fold else {
            return Checkpoint { live: None, n: 0 };
        };
        // One that couldn't be joined is still there (its host is another version's).
        let kept = f.phase == (Phase::Joining { first: true });
        let over = s.stopping || (s.exited && !kept) || f.phase == Phase::Gone;
        let live = (!over).then(|| {
            let out: Vec<(u64, Option<&String>)> = f
                .out
                .iter()
                .map(|(n, l)| (*n, l.as_ref().filter(|l| l.len() <= KEEP_LINE)))
                .collect();
            json!({
                "v": VERSION,
                "chat": f.chat,
                "n": f.n,
                "s": f.s,
                "out": out,
                "adapter": s.adapter.save(),
                "turns": s.turns,
                "queue": s.queue,
            })
        });
        Checkpoint { live, n: f.n }
    }

    /// The view with checkpoint `c` is on disk: the host may let go of those lines.
    pub fn saved(&self, c: &Checkpoint) {
        let mut s = self.shared.lock();
        let over = s.exited;
        if let Some(f) = &mut s.fold {
            if c.n > f.saved {
                f.saved = c.n;
                f.got = if over { f.n } else { f.got };
                f.ack();
            }
        }
    }

    /// Sends what the user did since the last call. Right after a save: when it failed too, as
    /// the chat has to go on.
    pub fn flush(&self) {
        if let Some(f) = &mut self.shared.lock().fold {
            f.flush();
        }
    }

    /// Its CLI runs in the background host, and goes on when this app quits.
    pub fn is_hosted(&self) -> bool {
        self.shared.lock().fold.is_some()
    }

    /// The host has no such chat, and what the user said last may never have got to its CLI.
    pub fn may_have_missed(&self) -> bool {
        let s = self.shared.lock();
        let unsent = |f: &Fold| !f.out.is_empty() || s.adapter.holds_message();
        (s.fold.as_ref()).is_some_and(|f| f.phase == Phase::Gone && unsent(f))
    }

    /// The CLI could not be started (its exit came with why).
    pub fn failed_to_start(&self) -> bool {
        self.shared.lock().no_start
    }

    /// Everything is about to be stopped in the host: this session says nothing more.
    pub fn let_go(&self) {
        let mut s = self.shared.lock();
        if let Some(f) = &s.fold {
            f.kill(true);
            s.stopping = true;
        }
    }

    /// For quitting: waits (blocking, off the UI thread) until the host has what was sent, a
    /// stop too. None when the CLI isn't there.
    pub fn drain_for_quit(&self) -> Option<impl FnOnce() + Send + 'static> {
        let (tx, rx) = mpsc::channel();
        let s = self.shared.lock();
        s.fold.as_ref()?.wire.send(Cmd::Drained(tx)).ok()?;
        Some(move || {
            let _ = rx.recv_timeout(DRAIN);
        })
    }
}

/// No host can run it: a child of this process then, which gets what was sent meanwhile.
fn run_here(
    sh: &Arc<Shared>,
    launch: &ChatLaunch,
    args: &[String],
    env: &std::collections::BTreeMap<String, String>,
    rx: &Receiver<Cmd>,
) {
    let mut s = sh.lock();
    let Some(fold) = s.fold.take() else { return };
    let mut waits = Vec::new();
    for c in rx.try_iter() {
        if let Cmd::Drained(tx) = c {
            waits.push(tx);
        }
    }
    let lines: Vec<String> = fold.out.into_iter().filter_map(|(_, l)| l).collect();
    if s.stopping {
        s.exited = true;
        s.tree_over();
        sh.exit.notify_all();
        return;
    }
    let started = spawn_local(sh, &mut s, launch, args, env, |s| {
        for l in &lines {
            crate::session::write_text(s, l);
        }
    });
    if let Err(e) = started {
        s.no_start = true;
        s.stderr = e.to_string();
        ended(sh, &mut s, None, None, now_ms());
    }
}

/// Does what the session asks until it is gone.
fn wire(host: &Arc<PaneHost>, chat: &str, me: &Weak<Shared>, rx: Receiver<Cmd>) {
    for c in rx {
        match c {
            Cmd::Input(s, line) => host.chat_input(chat, s, &line),
            Cmd::Ack { got, saved } => host.chat_ack(chat, got, saved),
            Cmd::Kill { tree } => {
                if host.chat_kill(chat, tree) {
                    continue;
                }
                // No host, and so no chat.
                let Some(sh) = me.upgrade() else { return };
                let mut s = sh.lock();
                s.tree_over();
                ended(&sh, &mut s, None, None, now_ms());
            }
            Cmd::Drained(tx) => drop(tx),
            Cmd::Again { from } => {
                if host.chat_attach(chat, from, sink(me)).is_ok() {
                    continue;
                }
                let Some(sh) = me.upgrade() else { return };
                let mut s = sh.lock();
                s.stderr = tr(HOST_GONE).into();
                ended(&sh, &mut s, None, None, now_ms());
            }
        }
    }
}

fn sink(me: &Weak<Shared>) -> ChatSink {
    let me = me.clone();
    Arc::new(move |m| {
        if let Some(sh) = me.upgrade() {
            heard(&sh, m);
        }
    })
}

/// One message from the host, on its connection's reader thread.
fn heard(sh: &Arc<Shared>, m: ChatMsg) {
    let mut guard = sh.lock();
    let s = &mut *guard;
    if s.exited || s.fold.is_none() {
        return;
    }
    match m {
        ChatMsg::Attached { input, last } => attached(sh, s, input, last),
        ChatMsg::Took { s: input } => {
            if let Some(f) = &mut s.fold {
                f.out.retain(|(n, _)| *n > input);
            }
        }
        ChatMsg::Line { n, at, text } => {
            if s.stopping || !next(s, n, text.len()) {
                return;
            }
            decode(sh, s, &text, at);
            folded(sh, s);
        }
        ChatMsg::Exit {
            n,
            at,
            code,
            signal,
            stderr,
        } => {
            if !next(s, n, 1) {
                return;
            }
            s.stderr = stderr;
            // Those the view knows by name.
            let signal = signal.filter(|x| [2, 9, 15].contains(x));
            folded(sh, s);
            ended(sh, s, code, signal, at);
        }
        ChatMsg::Ended { taken } => {
            if taken {
                s.stderr = t!("This chat is open in another Wraithgrid window.").into();
            }
            s.tree_over();
            ended(sh, s, (!taken).then_some(0), None, now_ms());
        }
        ChatMsg::Lost => {
            if s.stopping {
                // It was told, or went with the host.
                s.tree_over();
                return ended(sh, s, None, None, now_ms());
            }
            if let Some(f) = &mut s.fold {
                let first = f.joining();
                f.phase = Phase::Joining { first };
                let _ = f.wire.send(Cmd::Again { from: f.n + 1 });
            }
        }
    }
}

/// Whether line `n` is new; then it counts as read.
fn next(s: &mut State, n: u64, size: usize) -> bool {
    let Some(f) = s.fold.as_mut().filter(|f| n > f.n) else {
        return false;
    };
    f.n = n;
    // As the host counts it: many short lines are not free.
    f.bytes += size + 64;
    true
}

/// After a line: nothing to take means the view won't, and at the end of the backlog the chat
/// is live.
fn folded(sh: &Arc<Shared>, s: &mut State) {
    let quiet = s.queue.is_empty();
    let Some(f) = &mut s.fold else { return };
    if quiet {
        f.taken(false);
    }
    if let Phase::CatchUp { last, input } = f.phase {
        if f.n >= last {
            go_live(sh, s, input);
        }
    }
}

fn attached(sh: &Arc<Shared>, s: &mut State, input: u64, last: u64) {
    let Some(f) = &mut s.fold else { return };
    // Sent before the window went, or never: those the CLI doesn't have go now.
    f.out.retain(|(n, _)| *n > input);
    let lost = f.out.iter().filter(|(_, l)| l.is_none()).count();
    f.out.retain(|(_, l)| l.is_some());
    f.phase = Phase::CatchUp { last, input };
    f.sent = input;
    f.flush();
    let done = f.n >= last;
    for _ in 0..lost {
        let idle = s.turns.unsent();
        let text = t!("Your last message did not reach the agent. Send it again.").to_string();
        let notice = ChatEvent::Notice {
            level: NoticeLevel::Error,
            text,
        };
        for e in std::iter::once(notice).chain(idle) {
            sh.emit_at(s, e, now_ms());
        }
    }
    if done {
        go_live(sh, s, input);
    }
}

fn go_live(sh: &Arc<Shared>, s: &mut State, input: u64) {
    if let Some(f) = &mut s.fold {
        f.phase = Phase::Live;
        // Past what the CLI had, or the next input would count as one of those.
        f.s = f.s.max(input);
    }
    let (settle, stop) = s.turns.waits();
    if let Some(gen) = settle {
        settle_later(sh, gen);
    }
    if let Some(gen) = stop {
        stop_wait_later(sh, gen);
    }
    sh.wake();
}
