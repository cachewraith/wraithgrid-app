//! Stop for a CLI that can't be interrupted over its pipe (agy, #267): its process and the
//! tools it started are ended, then it starts again on the same conversation. The new one
//! waits until the old one is gone, so two never write one conversation; a message sent
//! meanwhile waits with it. The same wait covers asking agy what it supports before a start,
//! and a choice made mid-turn that only a restart applies.

use std::path::Path;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::Shared;
use futures::FutureExt as _;
use gpui_kit::*;
use wraithgrid_chat::{agy_rules, interrupted_events, ChatEvent, ChatSession};

use super::{denied, ChatView};

/// Longer than a process is given to end by itself before it is killed.
pub(super) const GONE_WAIT: Duration = Duration::from_secs(6);

/// When a choice the running CLI can't take over its pipe applies.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Apply {
    /// It starts again at once.
    Now,
    /// It starts again when its turn ends.
    AtTurnEnd,
    /// With its next start.
    Later,
}

pub(super) fn apply_choice(session: Option<&ChatSession>) -> Apply {
    match session.filter(|s| s.is_running()) {
        Some(s) if !s.is_busy() => Apply::Now,
        Some(s) if !s.modes_live() => Apply::AtTurnEnd,
        _ => Apply::Later,
    }
}

#[derive(Default)]
pub(super) struct Stopping {
    /// What the next message waits for, by number: the ended process to be gone and the next
    /// one started, or agy's answer before a start.
    gate: Option<(u64, Shared<oneshot::Receiver<()>>)>,
    gates: u64,
    /// The gate that is agy being asked what it supports.
    probing: Option<u64>,
    /// It was asked for the start that comes now, whatever it said.
    asked: bool,
    /// Counts Stops: a message still on its way to the CLI (its checkpoint being taken) when
    /// one comes isn't sent. A new conversation, a rewind and a closed chat count too.
    stops: u64,
    /// Messages on their way.
    unsent: usize,
    /// The earlier conversation sent ahead of the last message, to go again when that message
    /// was stopped before the CLI had a conversation to resume.
    pub seed: Option<String>,
    /// A choice (mode, model) the running turn's process can't take: it starts again when the
    /// turn ends, before anything else is sent.
    pub restart: bool,
}

impl Stopping {
    pub(super) fn open_gate(&mut self) -> (u64, oneshot::Sender<()>) {
        let (done, wait) = oneshot::channel::<()>();
        self.gates += 1;
        self.gate = Some((self.gates, wait.shared()));
        (self.gates, done)
    }

    /// Opens gate `id`, unless a later one took its place.
    pub(super) fn close_gate(&mut self, id: u64) {
        if self.gate.as_ref().is_some_and(|(g, _)| *g == id) {
            self.gate = None;
        }
    }

    /// Whether a message must wait for the running turn: its process has the old mode.
    pub fn holds(&self, busy: bool) -> bool {
        self.restart && busy
    }

    pub fn waits(&self) -> bool {
        self.gate.is_some()
    }

    /// A message starts on its way: what [`ChatView::up`] needs to know it was not stopped.
    pub fn sending(&mut self) -> u64 {
        self.unsent += 1;
        self.stops
    }

    pub fn has_unsent(&self) -> bool {
        self.unsent > 0
    }

    /// Nothing on its way is sent any more. True when there was something.
    pub fn cancel(&mut self) -> bool {
        self.stops += 1;
        std::mem::take(&mut self.unsent) > 0
    }

    /// The chat's CLI was stopped for good (closed, the Running page): no start is under way.
    pub fn closed(&mut self) {
        if let Some(id) = self.probing.take() {
            self.close_gate(id);
        }
        self.restart = false;
    }
}

impl ChatView {
    /// Asks agy what it supports before `program` starts, off the UI thread; the start comes
    /// after. False when there is nothing to ask.
    pub(super) fn asks_first(&mut self, program: &Path, cx: &mut Context<Self>) -> bool {
        if self.halt.probing.is_some() {
            return true;
        }
        let asked = std::mem::take(&mut self.halt.asked);
        if !agy_rules::needs_probe(&self.setup.cli, program, asked) {
            return false;
        }
        let (id, done) = self.halt.open_gate();
        self.halt.probing = Some(id);
        let probed = denied::probe(&self.setup, cx);
        cx.spawn(async move |this, cx| {
            let _ = probed.await;
            let _ = this.update(cx, |this, cx| {
                this.halt.close_gate(id);
                if this.halt.probing == Some(id) {
                    this.halt.probing = None;
                    this.halt.asked = true;
                    this.start_or_report(cx);
                }
            });
            let _ = done.send(());
        })
        .detach();
        true
    }

    /// Waits until the CLI is up, starting it if need be, for a message on its way since
    /// `stops`. False when it isn't to be sent: it was stopped, or the CLI can't start (the bar
    /// over the box says so).
    pub(super) async fn up(this: &WeakEntity<Self>, stops: u64, cx: &mut AsyncApp) -> bool {
        loop {
            let gate = this.update(cx, |this, cx| {
                if this.halt.stops != stops {
                    // Its chat was closed meanwhile: nothing else ends the turn.
                    if this.session.is_none() && !this.halt.waits() && this.thread.busy {
                        for e in interrupted_events() {
                            this.apply(&e, cx);
                        }
                    }
                    return Err(false);
                }
                if this.halt.gate.is_none()
                    && !this.ready()
                    && (this.exit.is_some() || !this.start_or_report(cx))
                {
                    this.halt.unsent = this.halt.unsent.saturating_sub(1);
                    this.apply(&ChatEvent::Busy { busy: false }, cx);
                    return Err(false);
                }
                match &this.halt.gate {
                    Some((_, gate)) => Ok(gate.clone()),
                    None => {
                        this.halt.unsent = this.halt.unsent.saturating_sub(1);
                        Err(true)
                    }
                }
            });
            match gate {
                Ok(Ok(gate)) => {
                    let _ = gate.await;
                }
                Ok(Err(go)) => return go,
                Err(_) => return false,
            }
        }
    }

    /// The turn is over: a choice made meanwhile that the CLI couldn't take applies first, then
    /// the first waiting message goes.
    pub(super) fn went_idle(&mut self, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        if self.halt.restart {
            self.restart_if_idle(cx);
        }
        self.turn_end_waiting(cx);
    }

    pub(super) fn stop_by_ending(&mut self, cx: &mut Context<Self>) {
        let ended = self.session.as_ref().is_some_and(|s| s.end_turn());
        if !ended && !self.halt.has_unsent() {
            return;
        }
        let unsent = self.halt.cancel();
        // agy names its conversation as it starts, so an id doesn't mean the seed arrived.
        if unsent || self.session_id().is_none() {
            if let Some(seed) = self.halt.seed.take() {
                self.seed = Some(seed);
            }
        }
        let Some(session) = self.session.as_ref().filter(|_| ended) else {
            // Nothing had reached the CLI: only the view waits.
            for e in interrupted_events() {
                self.apply(&e, cx);
            }
            return;
        };
        let (serial, gone) = (session.serial(), session.exit_waiter());
        let (id, done) = self.halt.open_gate();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move { gone(GONE_WAIT) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.halt.close_gate(id);
                // Unless a restart, a new conversation or a close came first.
                if this.session.as_ref().is_some_and(|s| s.serial() == serial) {
                    this.session = None;
                    this.start_or_report(cx);
                }
                cx.notify();
            });
            let _ = done.send(());
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Stopping;

    /// Full access left while its retry runs (#264): the busy agy starts again at the end of
    /// that turn, and nothing goes to it before.
    #[cfg(unix)]
    #[test]
    fn a_mode_left_mid_turn_applies_at_its_end_and_holds_messages_until_then() {
        use super::{apply_choice, Apply};
        use wraithgrid_chat::{chat_adapter_for, ChatEvent, ChatLaunch, ChatSession};
        let start = |cli: &str, script: &str| {
            let mut l = ChatLaunch::new("sh", std::env::temp_dir());
            l.args = vec!["-c".into(), script.into(), "fake".into()];
            ChatSession::start(l, chat_adapter_for(cli).unwrap()).unwrap()
        };
        let turn = r#"[ "$1" = models ] && exit; read a; read b; echo '{"event":"result","result":{"status":"SUCCESS"}}'; read c"#;
        let (agy, rx) = start("agy", turn);
        assert_eq!(apply_choice(None), Apply::Later);
        assert_eq!(apply_choice(Some(&agy)), Apply::Now);
        assert!(agy.send("go", &[], &[]));
        assert_eq!(apply_choice(Some(&agy)), Apply::AtTurnEnd);
        let mut h = Stopping::default();
        assert!(!h.holds(true));
        h.restart = true;
        assert!(h.holds(true) && !h.holds(false));
        // The turn ends: by the time the view hears of it, the restart can go ahead.
        assert!(agy.send("more", &[], &[]));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let left = end.saturating_duration_since(std::time::Instant::now());
            if rx.recv_timeout(left).expect("the turn's end") == (ChatEvent::Busy { busy: false }) {
                break;
            }
        }
        assert_eq!(apply_choice(Some(&agy)), Apply::Now);
        // opencode can be stopped live, but its rules for asking are the process's.
        let (opencode, _rx) = start("opencode", "cat >/dev/null");
        assert!(opencode.send("go", &[], &[]));
        assert!(opencode.interrupts_live());
        assert_eq!(apply_choice(Some(&opencode)), Apply::AtTurnEnd);
        // claude takes a mode live.
        let (claude, _rx) = start("claude", "cat >/dev/null");
        assert!(claude.send("go", &[], &[]));
        assert_eq!(apply_choice(Some(&claude)), Apply::Later);
    }

    #[test]
    fn a_message_on_its_way_is_not_sent_after_a_stop_or_a_new_conversation() {
        let mut h = Stopping::default();
        let stops = h.sending();
        assert!(h.has_unsent());
        assert!(h.cancel());
        assert_ne!(h.stops, stops);
        assert!(!h.has_unsent() && !h.cancel());
        // The next one goes.
        assert_eq!(h.sending(), h.stops);
    }

    #[test]
    fn closing_ends_the_wait_for_agys_answer_but_not_for_a_process_to_be_gone() {
        let mut h = Stopping::default();
        let (id, _done) = h.open_gate();
        h.probing = Some(id);
        h.restart = true;
        h.closed();
        assert!(!h.waits() && h.probing.is_none() && !h.restart);
        let (first, _a) = h.open_gate();
        h.closed();
        assert!(h.waits());
        let (second, _b) = h.open_gate();
        h.close_gate(first);
        assert!(h.waits());
        h.close_gate(second);
        assert!(!h.waits());
    }
}
