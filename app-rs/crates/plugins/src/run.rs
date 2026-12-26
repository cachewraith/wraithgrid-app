//! A running plugin: one thread, one instance, one message at a time (ADR 0007, section 6). A
//! crash ends the instance, not the thread; the next message starts a fresh one. Three crashes
//! in five minutes and it is turned off.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use serde_json::{json, Value};

use crate::broker::{Happened, Out, Session};
use crate::engine::{Checked, Clock, Instance, Stopped};

const CALL_MAX: Duration = Duration::from_secs(2);
/// Work in `MINUTE`; past it events are dropped until there is room again.
const WORK_MAX: Duration = Duration::from_secs(5);
const MINUTE: Duration = Duration::from_secs(60);
const CRASHES: usize = 3;
const CRASHES_IN: Duration = Duration::from_secs(5 * 60);
const QUEUE: usize = 64;

pub enum Msg {
    /// The first message; answered once it was handled.
    Start(SyncSender<Result<(), String>>),
    Command {
        id: String,
        at: Instant,
    },
    Action {
        id: String,
        value: Value,
        at: Instant,
    },
    PanelOpened,
    Settings,
    Event(Happened),
}

pub struct Running {
    tx: Option<SyncSender<Msg>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// `off` is called, from the plugin's thread, when it crashed too often.
    pub fn start(
        module: Checked,
        session: Session,
        off: impl FnOnce(String) + Send + 'static,
    ) -> std::io::Result<Running> {
        let (tx, rx) = sync_channel(QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            module,
            session,
            stop: stop.clone(),
            instance: None,
            work: VecDeque::new(),
            crashes: VecDeque::new(),
        };
        let thread = std::thread::Builder::new()
            .name("wg-plugin".into())
            .spawn(move || worker.run(&rx, off))?;
        Ok(Running {
            tx: Some(tx),
            stop,
            thread: Some(thread),
        })
    }

    /// Never waits: a plugin that doesn't keep up misses the message. False when it did.
    pub fn send(&self, m: Msg) -> bool {
        let Some(tx) = &self.tx else {
            return false;
        };
        !matches!(
            tx.try_send(m),
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_))
        )
    }

    /// Stops it and waits until its thread is gone, so two never run on the same data. Waits
    /// at most for one network request.
    pub fn end(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Worker {
    module: Checked,
    session: Session,
    stop: Arc<AtomicBool>,
    instance: Option<Instance>,
    /// When each piece of work ended, and how long it was.
    work: VecDeque<(Instant, Duration)>,
    crashes: VecDeque<Instant>,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Msg>, off: impl FnOnce(String)) {
        while let Ok(m) = rx.recv() {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let clicked = matches!(m, Msg::Command { .. } | Msg::Action { .. });
            if self.worked() > WORK_MAX {
                if clicked {
                    let why = t!("is using too much time. Try again in a minute.");
                    self.session
                        .desk
                        .tell(&self.session.id, Out::Refused(why.into()));
                }
                continue;
            }
            let (message, started) = self.message(m);
            let got = self.give(&message);
            self.session.settle();
            match got {
                Ok(()) => {
                    if let Some(tx) = started {
                        let _ = tx.try_send(Ok(()));
                    }
                }
                Err(Stopped::Asked) => break,
                Err(why) => {
                    self.instance = None;
                    let why = why.to_string();
                    self.session.note(format!("Stopped: {why}."));
                    self.session.settle();
                    if let Some(tx) = started {
                        // Whoever starts it decides what a failed start means.
                        let _ = tx.try_send(Err(why));
                        continue;
                    }
                    if clicked {
                        let said = t!("could not do that: {why}.", why = why);
                        self.session.desk.tell(&self.session.id, Out::Refused(said));
                    }
                    let now = Instant::now();
                    self.crashes.retain(|t| now - *t < CRASHES_IN);
                    self.crashes.push_back(now);
                    if self.crashes.len() >= CRASHES {
                        return off(t!(
                            "Turned off after {CRASHES} crashes in a few minutes: {why}.",
                            CRASHES = CRASHES,
                            why = why
                        ));
                    }
                }
            }
        }
    }

    fn worked(&mut self) -> Duration {
        let now = Instant::now();
        self.work.retain(|(t, _)| now - *t < MINUTE);
        self.work.iter().map(|(_, d)| *d).sum()
    }

    fn message(&mut self, m: Msg) -> (Value, Option<SyncSender<Result<(), String>>>) {
        let v = match m {
            Msg::Start(tx) => return (json!({ "type": "start" }), Some(tx)),
            Msg::Command { id, at } => {
                self.session.click(at);
                json!({ "type": "command", "id": id })
            }
            Msg::Action { id, value, at } => {
                self.session.click(at);
                json!({ "type": "action", "id": id, "value": value })
            }
            Msg::PanelOpened => json!({ "type": "panel.opened" }),
            Msg::Settings => json!({ "type": "settings.changed" }),
            Msg::Event(h) => self.session.event(&h),
        };
        (v, None)
    }

    /// One message, and before it `start` when the instance is a fresh one.
    fn give(&mut self, message: &Value) -> Result<(), Stopped> {
        let start = json!({ "type": "start" });
        if self.instance.is_none() {
            self.instance = Some(self.module.start()?);
            if *message != start {
                self.one(&start)?;
            }
        }
        self.one(message)
    }

    fn one(&mut self, message: &Value) -> Result<(), Stopped> {
        let Some(instance) = &mut self.instance else {
            return Err(Stopped::Asked);
        };
        let stop = self.stop.clone();
        let asked = move || stop.load(Ordering::Relaxed);
        let mut clock = Clock::new(CALL_MAX, &asked);
        let session = &mut self.session;
        // A panic in here would be a bug of ours or of wasmi; it ends the instance like a crash.
        let got = catch_unwind(AssertUnwindSafe(|| {
            instance.handle(message.to_string().as_bytes(), &mut clock, &mut |r| {
                session.answer(r)
            })
        }));
        let worked = clock.worked();
        self.work.push_back((Instant::now(), worked));
        match got {
            Ok(Ok(reply)) => {
                // `{"error": "…"}` is for the log; anything else is not looked at.
                let said = serde_json::from_slice::<Value>(&reply).ok();
                let error = said.as_ref().and_then(|v| v.get("error")?.as_str());
                if let Some(e) = error {
                    session.note(format!("[error] {e}"));
                }
                Ok(())
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(Stopped::Crashed(
                "Wraithgrid failed while running it".into(),
            )),
        }
    }
}
