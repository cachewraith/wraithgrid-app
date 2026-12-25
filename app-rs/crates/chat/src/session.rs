//! Runs a chat pane's CLI process (ADR 0002), ported from `src/main/chat/sessions.ts` and
//! `spawn.ts`: one headless process per pane, fed JSON lines on stdin, its stdout decoded by
//! the CLI's adapter into ChatEvents for the view. A process belongs to its [`ChatSession`]
//! handle and stops with it, so they end when Wraithgrid quits; the next start resumes the
//! conversation by its session id. A pane's chat runs in the background host instead when there
//! is one (`hosted.rs`, ADR 0006): the same session, its lines numbered and its process there.
//!
//! Threads: one reads stdout (line in, events out), one keeps stderr's tail, one waits for the
//! exit; timers (Stop's wait, the stop grace) are short-lived threads. Events go to the sink
//! in order, under the session's lock: a callback sink must not call back into the session.
//! The turn bookkeeping is [`TurnState`], pure and tested without a process.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapter::{ArgsOptions, ChatAdapter, ListModels};
use crate::hosted::Fold;
use crate::json::now_ms;
use crate::types::{
    is_valid_model, is_valid_session_id, with_attachments, ApprovalDecision, ChatAnswers,
    ChatEvent, ChatImage, ChatMode, NoticeLevel, CHAT_EFFORTS, CHAT_FILES_MAX, CHAT_IMAGES_MAX,
    CHAT_IMAGE_MAX, CHAT_TEXT_MAX,
};

/// A line this long is not a protocol line: dropped rather than grown without end.
const LINE_MAX: usize = 16_000_000;
const STDERR_KEEP: usize = 2000;
/// How long the exit report waits for the last output after the process ended.
const DRAIN_WAIT: Duration = Duration::from_millis(500);
const EXIT_POLL: Duration = Duration::from_millis(20);
/// How often a tree being ended is looked over for new processes, and how long its tools have
/// to end by themselves.
#[cfg(unix)]
const TREE_POLL: Duration = Duration::from_millis(100);
#[cfg(unix)]
const TOOL_GRACE: Duration = Duration::from_millis(500);
/// The same at quit, for the CLI and its tools together.
const QUIT_GRACE: Duration = Duration::from_millis(500);
const LIST_MODELS_TIMEOUT: Duration = Duration::from_secs(30);
const LIST_MODELS_MAX: usize = 1 << 20;

/// How to start a chat: the CLI, where, as whom, and which conversation.
#[derive(Debug, Clone)]
pub struct ChatLaunch {
    /// The CLI binary (resolved by the app: PATH, the user's override).
    pub program: PathBuf,
    /// The pane's own args; the adapter's (`-p --input-format stream-json …`) follow them.
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The whole environment the CLI sees ([`ChatLaunch::new`] starts from this process's).
    pub env: BTreeMap<String, String>,
    /// The account's config dir, set as the CLI's own variable (claude: CLAUDE_CONFIG_DIR).
    pub config_dir: Option<PathBuf>,
    /// The conversation to resume (or the folder's last), model, effort and mode.
    pub options: ArgsOptions,
    /// The user's extra arguments (Settings → Agent CLIs), after the adapter's own.
    pub extra_args: Vec<String>,
    /// How long Stop waits for the CLI to end the turn before the chat is marked idle anyway.
    pub interrupt_wait: Duration,
    /// How long a stop waits after SIGTERM before it kills the process tree.
    pub stop_grace: Duration,
}

impl ChatLaunch {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        ChatLaunch {
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: std::env::vars().collect(),
            config_dir: None,
            options: ArgsOptions::default(),
            extra_args: Vec::new(),
            interrupt_wait: Duration::from_millis(3000),
            stop_grace: Duration::from_millis(2000),
        }
    }

    /// The CLI's environment: the account's config dir under the adapter's variable, and what
    /// the adapter adds ([`ChatAdapter::prepare`]).
    pub(crate) fn env_for(&self, adapter: &mut dyn ChatAdapter) -> BTreeMap<String, String> {
        let mut env = self.env.clone();
        if let (Some(dir), Some(var)) = (&self.config_dir, adapter.config_dir_var()) {
            env.insert(var.to_string(), dir.to_string_lossy().into_owned());
        }
        adapter.prepare(&self.cwd, &mut env);
        env
    }

    /// The full argument list for `adapter` (the pane's args, then the adapter's, then the
    /// user's extra ones).
    pub fn command_args(&self, adapter: &mut dyn ChatAdapter) -> Vec<String> {
        let mut args = self.args.clone();
        args.extend(adapter.args(&self.options));
        args.extend(self.extra_args.iter().cloned());
        args
    }
}

/// Why a chat did not start.
#[derive(Debug)]
pub enum StartError {
    /// A resume id, model or effort that is not a plain token / known value.
    Invalid(&'static str),
    /// The process could not be started (not found, not executable, …).
    Spawn(io::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Invalid(what) => write!(f, "Invalid request: {what}"),
            StartError::Spawn(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StartError {}

/// The checks the IPC schema made on a start (`chatStartArgs`).
pub(crate) fn validate(o: &ArgsOptions) -> Result<(), StartError> {
    if o.session_id
        .as_deref()
        .is_some_and(|s| !is_valid_session_id(s))
    {
        return Err(StartError::Invalid("not a conversation id"));
    }
    if o.model.as_deref().is_some_and(|m| !is_valid_model(m)) {
        return Err(StartError::Invalid("not a model name"));
    }
    if o.effort
        .as_deref()
        .is_some_and(|e| !CHAT_EFFORTS.contains(&e))
    {
        return Err(StartError::Invalid("not an effort level"));
    }
    Ok(())
}

/// A turn's bookkeeping: which of the adapter's events reach the view. Turns sent and not
/// finished are counted, since a message sent while one runs is queued by the CLI.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnState {
    turns: u32,
    /// Stop was asked: the next turn end clears the queue too.
    interrupted: bool,
    /// The turn ended in an error (a usage limit…): the CLI runs none of the queued ones.
    failed: bool,
    /// Background work was running when last heard of: it dies with the process.
    background: bool,
    /// The Stop wait running (by generation), ended early by a turn end.
    stop_wait: Option<u64>,
    stop_gen: u64,
    /// A turn ended with messages still counted (#189): the wait for the next turn to start
    /// (by generation). claude folds a message sent mid-turn into that turn, or runs it after;
    /// only the second says anything more.
    settle_wait: Option<u64>,
    /// A settle wait just armed, for the caller to start its timer ([`TurnState::take_settle`]).
    settle_new: bool,
    /// The settle wait ran out and marked the chat idle: a turn that starts after all shows
    /// it busy again.
    settled_idle: bool,
}

/// How long a turn end with messages still counted waits for the next turn to start (#189).
pub const SETTLE_WAIT: Duration = Duration::from_millis(2500);

impl TurnState {
    /// Mid-turn or with background work: what a quit would cut short (#137).
    pub fn is_busy(&self) -> bool {
        self.turns > 0 || self.background
    }

    /// The waits running (settle, Stop), for new timers after a restore.
    pub(crate) fn waits(&self) -> (Option<u64>, Option<u64>) {
        (self.settle_wait, self.stop_wait)
    }

    /// A message counted by [`TurnState::sent`] never reached the CLI: the event to show, if
    /// nothing else runs.
    pub(crate) fn unsent(&mut self) -> Option<ChatEvent> {
        self.turns = self.turns.saturating_sub(1);
        (self.turns == 0).then_some(ChatEvent::Busy { busy: false })
    }

    /// A message was sent: the event to show.
    pub fn sent(&mut self) -> ChatEvent {
        self.turns += 1;
        self.settled_idle = false;
        ChatEvent::Busy { busy: true }
    }

    /// The adapter's events for one line, less the ones that would mislead the view.
    pub fn filter(&mut self, events: Vec<ChatEvent>) -> Vec<ChatEvent> {
        let mut out = Vec::with_capacity(events.len());
        for e in events {
            let answer = matches!(
                e,
                ChatEvent::Text { .. }
                    | ChatEvent::Thinking { .. }
                    | ChatEvent::Tool { .. }
                    | ChatEvent::Approval { .. }
            );
            if answer {
                // The queued message's own turn started: no fold to wait for (#189).
                self.settle_wait = None;
                if self.settled_idle && self.turns == 0 {
                    // The wait ran out before it started: busy again, until its end.
                    self.settled_idle = false;
                    self.turns = 1;
                    out.push(ChatEvent::Busy { busy: true });
                }
            }
            match &e {
                ChatEvent::Background { tasks } => self.background = !tasks.is_empty(),
                ChatEvent::Busy { busy: true } => {
                    self.settle_wait = None;
                    self.settled_idle = false;
                    // A turn the CLI started on its own (background work ended, #39); one
                    // already running covers it.
                    if self.turns > 0 {
                        continue;
                    }
                    self.turns = 1;
                }
                ChatEvent::TurnEnd { error: Some(_), .. } => self.failed = true,
                ChatEvent::Busy { busy: false } => {
                    // An earlier turn ending must not mark the chat idle while a queued one
                    // runs. claude also folds queued messages into one turn, and a failed turn
                    // (a usage limit) ends them all: either way nothing is left waiting.
                    self.turns = if self.interrupted || self.failed {
                        0
                    } else {
                        self.turns.saturating_sub(1)
                    };
                    self.interrupted = false;
                    self.failed = false;
                    self.stop_wait = None;
                    self.settle_wait = None;
                    if self.turns > 0 {
                        // Folded, or the next one starts soon: wait and see (#189).
                        self.stop_gen += 1;
                        self.settle_wait = Some(self.stop_gen);
                        self.settle_new = true;
                        continue;
                    }
                }
                _ => {}
            }
            out.push(e);
        }
        out
    }

    /// A settle wait armed by the last [`TurnState::filter`]: its generation, for
    /// [`TurnState::settled`] after [`SETTLE_WAIT`]. Once per wait.
    pub fn take_settle(&mut self) -> Option<u64> {
        if !std::mem::take(&mut self.settle_new) {
            return None;
        }
        self.settle_wait
    }

    /// The settle wait `gen` ran out with no new turn started (#189): claude folded the
    /// messages sent mid-turn into the one that ended. Then it is idle: the event to show.
    pub fn settled(&mut self, gen: u64) -> Option<ChatEvent> {
        if self.settle_wait != Some(gen) {
            return None;
        }
        self.settle_wait = None;
        if self.turns == 0 {
            return None;
        }
        self.turns = 0;
        self.settled_idle = true;
        Some(ChatEvent::Busy { busy: false })
    }

    /// Stop was asked: returns the generation to hand to [`TurnState::stop_waited`] later.
    pub fn interrupt(&mut self) -> u64 {
        self.interrupted = true;
        self.stop_gen += 1;
        self.stop_wait = Some(self.stop_gen);
        self.stop_gen
    }

    /// The Stop wait `gen` ran out. claude answers a Stop with the turn's end; with no turn
    /// running there it says nothing, and the chat would wait for ever. Then it is idle: the
    /// event to show, if any.
    pub fn stop_waited(&mut self, gen: u64) -> Option<ChatEvent> {
        if self.stop_wait != Some(gen) {
            return None;
        }
        self.stop_wait = None;
        if self.turns == 0 {
            return None;
        }
        self.turns = 0;
        self.interrupted = false;
        Some(ChatEvent::Busy { busy: false })
    }
}

/// Where a session's events go.
pub(crate) enum Sink {
    Call(Box<dyn Fn(ChatEvent) + Send + Sync>),
    /// Into [`State::queue`], and this says there is something in it.
    Queue(Box<dyn Fn() + Send + Sync>),
}

pub(crate) struct State {
    pub(crate) adapter: Box<dyn ChatAdapter>,
    pub(crate) stdin: Option<ChildStdin>,
    /// The process runs in the background host: how far its output was read (ADR 0006).
    pub(crate) fold: Option<Fold>,
    /// Events not taken yet, with when they came (ms).
    pub(crate) queue: VecDeque<(ChatEvent, i64)>,
    pub(crate) turns: TurnState,
    /// Set once stop() was asked, so the exit is not reported as a failure.
    pub(crate) stopping: bool,
    pub(crate) exited: bool,
    /// It never ran: the CLI could not be started.
    pub(crate) no_start: bool,
    /// When what is left of a tree being ended is killed, and whether that is over.
    tree_until: Option<Instant>,
    tree_done: bool,
    pub(crate) stderr: String,
}

impl State {
    /// Takes nothing from the user: over, or not caught up yet with what the host has.
    fn closed(&self) -> bool {
        self.exited || self.stopping || self.fold.as_ref().is_some_and(Fold::joining)
    }

    /// All it started is gone too.
    pub(crate) fn tree_over(&mut self) {
        self.tree_done = true;
    }

    pub(crate) fn new(adapter: Box<dyn ChatAdapter>) -> Self {
        State {
            adapter,
            stdin: None,
            fold: None,
            queue: VecDeque::new(),
            turns: TurnState::default(),
            stopping: false,
            exited: false,
            no_start: false,
            tree_until: None,
            tree_done: false,
            stderr: String::new(),
        }
    }
}

pub(crate) struct Shared {
    state: Mutex<State>,
    pub(crate) exit: Condvar,
    /// None while the process is the background host's, or not started yet.
    child: Mutex<Option<Child>>,
    sink: Sink,
    /// 0 until it runs.
    pub(crate) pid: AtomicU32,
    /// Tells sessions apart.
    serial: u64,
    interrupt_wait: Duration,
    stop_grace: Duration,
}

impl Shared {
    pub(crate) fn new(state: State, sink: Sink, launch: Option<&ChatLaunch>) -> Arc<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let ms = Duration::from_millis;
        Arc::new(Shared {
            state: Mutex::new(state),
            exit: Condvar::new(),
            child: Mutex::new(None),
            sink,
            pid: AtomicU32::new(0),
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            interrupt_wait: launch.map_or(ms(3000), |l| l.interrupt_wait),
            stop_grace: launch.map_or(ms(2000), |l| l.stop_grace),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, s: &mut State, e: ChatEvent) {
        self.emit_at(s, e, now_ms());
    }

    /// Hands an event on, in order: `s` is this session's state, locked.
    pub(crate) fn emit_at(&self, s: &mut State, e: ChatEvent, at: i64) {
        match &self.sink {
            Sink::Call(f) => f(e),
            Sink::Queue(wake) => {
                s.queue.push_back((e, at));
                wake();
            }
        }
    }

    pub(crate) fn wake(&self) {
        if let Sink::Queue(wake) = &self.sink {
            wake();
        }
    }
}

/// A line for the CLI from the user: in the background host only once the view is saved with it
/// ([`ChatSession::flush`]).
fn write_line(s: &mut State, msg: &Value) {
    for line in lines(msg) {
        match &mut s.fold {
            Some(f) => f.push(line.to_string(), true),
            None => write_text(s, &line.to_string()),
        }
    }
}

/// An answer the adapter gives by itself: at once.
pub(crate) fn write_reply(s: &mut State, msg: &Value) {
    for line in lines(msg) {
        match &mut s.fold {
            Some(f) => f.push(line.to_string(), false),
            None => write_text(s, &line.to_string()),
        }
    }
}

/// What an adapter gave as one line ([`ChatAdapter`]): it may be several, or none.
fn lines(msg: &Value) -> &[Value] {
    match msg {
        Value::Null => &[],
        Value::Array(lines) => lines,
        line => std::slice::from_ref(line),
    }
}

pub(crate) fn write_text(s: &mut State, line: &str) {
    if let Some(stdin) = s.stdin.as_mut() {
        // A write after the process died must not fail the caller.
        let _ = writeln!(stdin, "{line}").and_then(|_| stdin.flush());
    }
}

/// One running chat process. Dropping it stops the process.
pub struct ChatSession {
    pub(crate) shared: Arc<Shared>,
}

impl ChatSession {
    /// Starts the CLI; its events arrive on the returned receiver.
    pub fn start(
        launch: ChatLaunch,
        adapter: Box<dyn ChatAdapter>,
    ) -> Result<(ChatSession, Receiver<ChatEvent>), StartError> {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let session = Self::start_with(launch, adapter, move |e| {
            let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(e);
        })?;
        Ok((session, rx))
    }

    /// Starts the CLI; each event is handed to `sink` (called on the session's threads, in
    /// order, under its lock: it must not call back into this session).
    pub fn start_with(
        launch: ChatLaunch,
        mut adapter: Box<dyn ChatAdapter>,
        sink: impl Fn(ChatEvent) + Send + Sync + 'static,
    ) -> Result<ChatSession, StartError> {
        validate(&launch.options)?;
        let args = launch.command_args(&mut *adapter);
        let env = launch.env_for(&mut *adapter);
        let hello = adapter.hello();
        let list_models = adapter.list_models();
        let sink = Sink::Call(Box::new(sink));
        let shared = Shared::new(State::new(adapter), sink, Some(&launch));
        spawn_local(&shared, &mut shared.lock(), &launch, &args, &env, |s| {
            for line in &hello {
                write_reply(s, line);
            }
        })
        .map_err(StartError::Spawn)?;
        if let Some(list) = list_models {
            list_later(&shared, list, &launch, env);
        }
        Ok(ChatSession { shared })
    }

    /// The process id; 0 while it isn't started yet.
    pub fn pid(&self) -> u32 {
        self.shared.pid.load(Ordering::Relaxed)
    }

    /// Tells it from every other session of this run.
    pub fn serial(&self) -> u64 {
        self.shared.serial
    }

    /// The process runs and no stop was asked.
    pub fn is_running(&self) -> bool {
        let s = self.shared.lock();
        !s.exited && !s.stopping
    }

    /// Mid-turn or with background work: what a quit would cut short (#137).
    pub fn is_busy(&self) -> bool {
        let s = self.shared.lock();
        !s.exited && !s.stopping && s.turns.is_busy()
    }

    /// Sends a message with its pasted images and attached file paths; false when the
    /// session ended or the message is past the limits.
    pub fn send(&self, text: &str, images: &[ChatImage], files: &[String]) -> bool {
        let too_big = text.chars().count() > CHAT_TEXT_MAX
            || images.len() > CHAT_IMAGES_MAX
            || files.len() > CHAT_FILES_MAX
            || images.iter().any(|i| {
                i.data.len() > CHAT_IMAGE_MAX
                    || !i
                        .data
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
            });
        let mut s = self.shared.lock();
        if too_big || s.closed() {
            return false;
        }
        if let Some(line) = s.adapter.user(&with_attachments(text, files), images) {
            write_line(&mut s, &line);
        }
        let e = s.turns.sent();
        self.shared.emit(&mut s, e);
        true
    }

    /// Answers an approval; false when it is not pending (any more).
    pub fn approve(
        &self,
        req_id: &str,
        decision: ApprovalDecision,
        answers: Option<ChatAnswers>,
    ) -> bool {
        let mut s = self.shared.lock();
        if s.closed() {
            return false;
        }
        let Some(line) = s.adapter.answer(req_id, decision, answers.as_ref()) else {
            return false;
        };
        write_line(&mut s, &line);
        let done = ChatEvent::ApprovalDone {
            req_id: req_id.to_string(),
            decision,
            answers,
        };
        self.shared.emit(&mut s, done);
        true
    }

    /// Switches the running session's model; false when the CLI can't (restart it instead).
    pub fn set_model(&self, model: &str) -> bool {
        if !is_valid_model(model) {
            return false;
        }
        self.write_with(|a| a.set_model(model))
    }

    /// Switches the permission mode live; false when the CLI can't.
    pub fn set_mode(&self, mode: ChatMode) -> bool {
        self.write_with(|a| a.set_mode(mode))
    }

    fn write_with(&self, f: impl FnOnce(&mut dyn ChatAdapter) -> Option<Value>) -> bool {
        let mut s = self.shared.lock();
        if s.closed() {
            return false;
        }
        let Some(line) = f(&mut *s.adapter) else {
            return false;
        };
        write_line(&mut s, &line);
        true
    }

    /// An event about the chat from outside its pipe (its CLI's model list).
    pub fn announce(&self, e: ChatEvent) {
        announce(&self.shared, e);
    }

    /// Stops the running turn, over the pipe (not a signal). With no answer within
    /// `interrupt_wait`, the chat is marked idle.
    pub fn interrupt(&self) {
        let gen = {
            let mut s = self.shared.lock();
            if s.closed() {
                return;
            }
            let gen = s.turns.interrupt();
            if let Some(line) = s.adapter.interrupt() {
                write_line(&mut s, &line);
            }
            gen
        };
        stop_wait_later(&self.shared, gen);
    }

    /// Whether [`ChatSession::interrupt`] can stop a turn; if not, [`ChatSession::end_turn`].
    pub fn interrupts_live(&self) -> bool {
        self.shared.lock().adapter.interrupts_live()
    }

    /// Whether [`ChatSession::set_mode`] can reach this process; if not, start again.
    pub fn modes_live(&self) -> bool {
        self.shared.lock().adapter.modes_live()
    }

    /// Stops the turn of a CLI that can't be interrupted (agy, #267): ends its process and all
    /// it started, and shows the turn as interrupted. False with no turn running, or when it
    /// is stopping already. The process's own exit stays quiet, as after a [`stop`]; start
    /// again once [`exit_waiter`] says it is gone, to carry on the conversation.
    ///
    /// [`stop`]: ChatSession::stop
    /// [`exit_waiter`]: ChatSession::exit_waiter
    pub fn end_turn(&self) -> bool {
        {
            let mut s = self.shared.lock();
            if s.closed() || !s.turns.is_busy() {
                return false;
            }
            s.stopping = true;
            s.tree_until = Some(Instant::now() + self.shared.stop_grace);
            if std::mem::take(&mut s.turns.background) {
                self.shared
                    .emit(&mut s, ChatEvent::Background { tasks: Vec::new() });
            }
            for e in interrupted_events() {
                self.shared.emit(&mut s, e);
            }
            if let Some(f) = &s.fold {
                f.kill(true);
                return true;
            }
        }
        end_tree(&self.shared);
        true
    }

    /// Waits (blocking) for the process to end, without holding the session: true when it has.
    pub fn exit_waiter(&self) -> impl FnOnce(Duration) -> bool + Send + 'static {
        let sh = self.shared.clone();
        move |timeout| wait_exit(&sh, timeout)
    }

    /// Stops the process: closes stdin, then SIGTERM, then a forced kill of the whole tree
    /// after the grace time. Quiet: no exit event follows (only `background` emptied when
    /// work was running). Returns at once; see [`ChatSession::wait_exit`].
    pub fn stop(&self) {
        {
            let mut s = self.shared.lock();
            if let Some(f) = s.fold.as_ref().filter(|_| s.exited && !s.stopping) {
                // Its last lines are kept there for a view that is no longer interested.
                return f.kill(true);
            }
            if s.stopping || s.exited {
                return;
            }
            s.stopping = true;
            let tree = s.adapter.leaves_tools();
            if let Some(f) = &s.fold {
                // The host sees it through, also when this app goes (agy's tree too).
                return f.kill(tree);
            }
            if !tree {
                s.stdin = None;
            } else {
                // A CLI whose tools don't end with it (agy, #267): the whole tree.
                s.tree_until = Some(Instant::now() + self.shared.stop_grace);
                drop(s);
                return end_tree(&self.shared);
            }
        }
        signal(&self.shared, false);
        let sh = self.shared.clone();
        thread::spawn(move || {
            if !wait_exit(&sh, sh.stop_grace) {
                signal(&sh, true);
            }
        });
    }

    /// [`ChatSession::stop`] for the whole tree, whatever the CLI: a one-off answer (#275)
    /// leaves nothing running behind it.
    pub fn stop_tree(&self) {
        {
            let mut s = self.shared.lock();
            if s.stopping || s.exited {
                return;
            }
            s.stopping = true;
            if let Some(f) = &s.fold {
                return f.kill(true);
            }
            s.tree_until = Some(Instant::now() + self.shared.stop_grace);
        }
        end_tree(&self.shared);
    }

    /// For quitting: [`ChatSession::stop`] for a CLI whose tree is ended (agy, acp), with less time
    /// to end by itself, and what to wait for (blocking, off the UI thread) so nothing of it
    /// outlives the app. None for the others, and when it is over already.
    pub fn stop_for_quit(&self) -> Option<impl FnOnce() + Send + 'static> {
        let here = {
            let s = self.shared.lock();
            s.adapter.leaves_tools() && s.fold.is_none()
        };
        if !here {
            return None;
        }
        self.stop();
        hurry(&self.shared)
    }

    /// The same for the sessions closed or stopped just before, which may still be ending.
    pub fn ending_for_quit() -> Vec<Box<dyn FnOnce() + Send>> {
        let ending = ENDING.lock().unwrap_or_else(PoisonError::into_inner);
        ending
            .iter()
            .filter_map(|e| Some(Box::new(hurry(&e.upgrade()?)?) as Box<dyn FnOnce() + Send>))
            .collect()
    }

    /// Waits up to `timeout` for the process to end; true when it has.
    pub fn wait_exit(&self, timeout: Duration) -> bool {
        wait_exit(&self.shared, timeout)
    }
}

/// A chat in the background host stays there unless [`ChatSession::stop`] was asked.
impl Drop for ChatSession {
    fn drop(&mut self) {
        if self.shared.lock().fold.is_none() {
            self.stop();
        }
    }
}

/// Starts the CLI as a child of this process, with the threads that listen to it. `first` runs
/// once its stdin is there, before it can say anything.
pub(crate) fn spawn_local(
    shared: &Arc<Shared>,
    s: &mut State,
    launch: &ChatLaunch,
    args: &[String],
    env: &BTreeMap<String, String>,
    first: impl FnOnce(&mut State),
) -> io::Result<()> {
    let mut cmd = Command::new(&launch.program);
    cmd.args(args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // std opens every fd close-on-exec, so nothing past stdio leaks into the CLI (the TS
    // masked Chromium's fds by hand). On POSIX the CLI leads its own process group, so a
    // stop also ends the tools it started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let mut child = cmd.spawn()?;
    shared.pid.store(child.id(), Ordering::Relaxed);
    s.stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    *shared.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    first(s);

    let (out_done_tx, out_done) = mpsc::channel::<()>();
    if let Some(stdout) = stdout {
        let sh = shared.clone();
        thread::spawn(move || {
            read_lines(stdout, |line| handle_line(&sh, line));
            let _ = out_done_tx.send(());
        });
    }
    let (err_done_tx, err_done) = mpsc::channel::<()>();
    if let Some(mut stderr) = stderr {
        let sh = shared.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut s = sh.lock();
                s.stderr.push_str(&String::from_utf8_lossy(&buf[..n]));
                let len = s.stderr.chars().count();
                if len > STDERR_KEEP {
                    let cut = s
                        .stderr
                        .char_indices()
                        .nth(len - STDERR_KEEP)
                        .map_or(0, |c| c.0);
                    s.stderr.drain(..cut);
                }
            }
            let _ = err_done_tx.send(());
        });
    }
    let sh = shared.clone();
    thread::spawn(move || {
        let status = loop {
            let got = {
                let mut child = sh.child.lock().unwrap_or_else(PoisonError::into_inner);
                child.as_mut().map(|c| c.try_wait())
            };
            match got {
                Some(Ok(Some(status))) => break Some(status),
                Some(Ok(None)) => {}
                Some(Err(_)) | None => break None,
            }
            thread::sleep(EXIT_POLL);
        };
        // The last lines and stderr come in after the exit; a tool the CLI left running
        // may hold the pipes open, so the wait is short.
        let _ = out_done.recv_timeout(DRAIN_WAIT);
        let _ = err_done.recv_timeout(DRAIN_WAIT);
        let code = status.and_then(|st| st.code());
        let signal = status.as_ref().and_then(signal_number);
        ended(&sh, &mut sh.lock(), code, signal, now_ms());
    });
    Ok(())
}

/// Asks the CLI for its models on the side, for one that doesn't list them over its pipe.
pub(crate) fn list_later(
    shared: &Arc<Shared>,
    list: ListModels,
    launch: &ChatLaunch,
    env: BTreeMap<String, String>,
) {
    let sh = shared.clone();
    let (program, cwd) = (launch.program.clone(), launch.cwd.clone());
    thread::spawn(move || {
        let out = run_capped(&program, &list.args, &cwd, &env);
        let models = out.map(|o| (list.parse)(&o)).unwrap_or_default();
        if !models.is_empty() {
            announce(
                &sh,
                ChatEvent::Capabilities {
                    models,
                    account: None,
                    commands: Some(Vec::new()),
                },
            );
        }
    });
}

/// What the view is told when a turn ends by Stop with no word from the CLI.
pub fn interrupted_events() -> [ChatEvent; 3] {
    [
        ChatEvent::Notice {
            level: NoticeLevel::Info,
            text: "Interrupted".into(),
        },
        ChatEvent::TurnEnd {
            cost_usd: None,
            duration_ms: None,
            error: None,
            usage: None,
        },
        ChatEvent::Busy { busy: false },
    ]
}

/// The sessions whose trees are being ended, also after their view is gone.
static ENDING: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// Leaves a tree being ended less time, and gives the wait for it: until a set time from now,
/// so waiting for several, one after another, takes no longer than for one.
fn hurry(sh: &Arc<Shared>) -> Option<impl FnOnce() + Send + 'static> {
    let now = Instant::now();
    {
        let mut s = sh.lock();
        let until = s.tree_until.filter(|_| !s.tree_done)?;
        s.tree_until = Some(until.min(now + QUIT_GRACE));
    }
    let sh = sh.clone();
    Some(move || {
        let left = (now + QUIT_GRACE * 3).saturating_duration_since(Instant::now());
        let _ = sh
            .exit
            .wait_timeout_while(sh.lock(), left, |s| !s.tree_done);
    })
}

/// Ends the CLI and every process it started: asked first (the CLI saves its conversation),
/// killed at `tree_until`. On a thread of its own, as reading the process list takes a moment.
/// The CLI's stdin stays open until its tools are known: with the CLI gone they'd be lost.
fn end_tree(sh: &Arc<Shared>) {
    {
        let mut ending = ENDING.lock().unwrap_or_else(PoisonError::into_inner);
        ending.retain(|e| e.strong_count() > 0);
        ending.push(Arc::downgrade(sh));
    }
    let sh = sh.clone();
    thread::spawn(move || {
        kill_tree(&sh);
        sh.lock().tree_done = true;
        sh.exit.notify_all();
    });
}

/// What is started meanwhile is found too, also by a tool that goes on after the CLI is gone. A
/// process whose parent had ended before the first look, in a group of its own, is not.
#[cfg(unix)]
fn kill_tree(sh: &Shared) {
    let mut tree = crate::tree::Tree::of(sh.pid.load(Ordering::Relaxed));
    sh.lock().stdin = None;
    signal(sh, false);
    tree.signal(libc::SIGTERM);
    let mut gone_at: Option<Instant> = None;
    loop {
        if wait_exit(sh, TREE_POLL) {
            gone_at.get_or_insert_with(Instant::now);
        }
        let running = tree.look();
        if gone_at.is_some() && !running {
            return;
        }
        let until = sh.lock().tree_until;
        let now = Instant::now();
        if until.is_none_or(|u| now >= u) || gone_at.is_some_and(|g| now >= g + TOOL_GRACE) {
            break;
        }
        if gone_at.is_some() {
            thread::sleep(TREE_POLL);
        }
    }
    tree.look();
    signal(sh, true);
    tree.signal(libc::SIGKILL);
}

/// Windows has no gentle way to ask: the whole tree at once, while the CLI still links it.
#[cfg(not(unix))]
fn kill_tree(sh: &Shared) {
    let _ = wraithgrid_process::background("taskkill")
        .args([
            "/PID",
            &sh.pid.load(Ordering::Relaxed).to_string(),
            "/T",
            "/F",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    sh.lock().stdin = None;
    if !wait_exit(sh, sh.stop_grace) {
        signal(sh, true);
    }
}

fn announce(sh: &Shared, e: ChatEvent) {
    let mut s = sh.lock();
    if !s.exited && !s.stopping {
        sh.emit(&mut s, e);
    }
}

pub(crate) fn wait_exit(sh: &Shared, timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    let mut s = sh.lock();
    while !s.exited {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        s = sh
            .exit
            .wait_timeout(s, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    true
}

/// SIGTERM (or SIGKILL when `force`) to the CLI's process group, else the CLI alone.
/// Windows: ends the process, and with `force` its whole tree (`taskkill /T /F`).
fn signal(sh: &Shared, force: bool) {
    if sh.lock().exited {
        return;
    }
    #[cfg(unix)]
    {
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        let pid = sh.pid.load(Ordering::Relaxed) as libc::pid_t;
        // SAFETY: kill(2) with a pid we started; it only sends a signal.
        let group = unsafe { libc::kill(-pid, sig) } == 0;
        if !group {
            // The group is gone; try the leader alone.
            // SAFETY: as above.
            unsafe { libc::kill(pid, sig) };
        }
    }
    #[cfg(not(unix))]
    {
        if force {
            let _ = wraithgrid_process::background("taskkill")
                .args([
                    "/PID",
                    &sh.pid.load(Ordering::Relaxed).to_string(),
                    "/T",
                    "/F",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        if let Some(child) = &mut *sh.child.lock().unwrap_or_else(PoisonError::into_inner) {
            let _ = child.kill();
        }
    }
}

/// Splits a stream into lines (no trailing `\r\n`), skipping any line past LINE_MAX.
fn read_lines(stream: impl Read, mut each: impl FnMut(&str)) {
    let mut r = BufReader::new(stream);
    let mut buf: Vec<u8> = Vec::new();
    let mut skipping = false;
    loop {
        let (used, newline) = match r.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(chunk) => match chunk.iter().position(|b| *b == b'\n') {
                Some(i) => {
                    if !skipping {
                        buf.extend_from_slice(&chunk[..i]);
                    }
                    (i + 1, true)
                }
                None => {
                    if !skipping {
                        buf.extend_from_slice(chunk);
                    }
                    (chunk.len(), false)
                }
            },
        };
        r.consume(used);
        if !newline && buf.len() > LINE_MAX {
            buf.clear();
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

fn handle_line(sh: &Arc<Shared>, line: &str) {
    let mut s = sh.lock();
    // A stopped process still talks until it exits: not into the view.
    if !s.stopping {
        decode(sh, &mut s, line, now_ms());
    }
}

/// One output line: its events, and the answers the CLI waits for.
pub(crate) fn decode(sh: &Arc<Shared>, s: &mut State, line: &str, at: i64) {
    let decoded = s.adapter.decode_line(line);
    for r in &decoded.replies {
        write_reply(s, r);
    }
    for e in s.turns.filter(decoded.events) {
        sh.emit_at(s, e, at);
    }
    if let Some(gen) = s.turns.take_settle() {
        settle_later(sh, gen);
    }
}

/// After the interrupt wait, marks the chat idle if the CLI never answered the Stop.
pub(crate) fn stop_wait_later(sh: &Arc<Shared>, gen: u64) {
    let sh = sh.clone();
    thread::spawn(move || {
        thread::sleep(sh.interrupt_wait);
        let mut s = sh.lock();
        if s.exited || s.stopping {
            return;
        }
        if let Some(e) = s.turns.stop_waited(gen) {
            sh.emit(&mut s, e);
        }
    });
}

/// After [`SETTLE_WAIT`], marks the chat idle if no new turn started (#189).
pub(crate) fn settle_later(sh: &Arc<Shared>, gen: u64) {
    let sh = sh.clone();
    thread::spawn(move || {
        thread::sleep(SETTLE_WAIT);
        let mut s = sh.lock();
        if s.exited || s.stopping {
            return;
        }
        if let Some(e) = s.turns.settled(gen) {
            sh.emit(&mut s, e);
        }
    });
}

/// The signal numbers the view knows by name (`SIGNALS` in the TS).
#[cfg(unix)]
fn signal_number(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status
        .signal()
        .filter(|s| [libc::SIGINT, libc::SIGKILL, libc::SIGTERM].contains(s))
}

#[cfg(not(unix))]
fn signal_number(_: &std::process::ExitStatus) -> Option<i32> {
    None
}

/// The process ended.
pub(crate) fn ended(sh: &Shared, s: &mut State, code: Option<i32>, signal: Option<i32>, at: i64) {
    if s.exited {
        return;
    }
    s.exited = true;
    s.stdin = None;
    sh.exit.notify_all();
    if s.turns.background {
        sh.emit_at(s, ChatEvent::Background { tasks: Vec::new() }, at);
    }
    // A stop the app asked for (restart, view switch, close): a new process may already run
    // for the pane, so this one's exit is not news.
    if s.stopping {
        return;
    }
    let failed = code != Some(0);
    let last_err = s
        .stderr
        .trim()
        .split('\n')
        .rfind(|l| !l.is_empty())
        .map(String::from);
    sh.emit_at(s, ChatEvent::Busy { busy: false }, at);
    let exit = ChatEvent::Exit {
        code,
        signal,
        error: if failed { last_err } else { None },
    };
    sh.emit_at(s, exit, at);
}

/// Runs a short command (a model list) with the chat's env and folder: its stdout, or None
/// when it failed, ran past 30 s or printed more than 1 MB.
fn run_capped(
    program: &Path,
    args: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let mut child = wraithgrid_process::background(program)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout
            .by_ref()
            .take(LIST_MODELS_MAX as u64 + 1)
            .read_to_end(&mut out);
        out
    });
    let until = Instant::now() + LIST_MODELS_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < until => thread::sleep(EXIT_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    (status.success() && out.len() <= LIST_MODELS_MAX)
        .then(|| String::from_utf8_lossy(&out).into_owned())
}
