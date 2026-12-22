//! Stop for a CLI that can't be interrupted over its pipe (agy, #267): its process and the
//! tools it started are ended, then it starts again on the same conversation. The new one
//! waits until the old one is gone, so two never write one conversation; a message sent
//! meanwhile waits with it.

use std::time::Duration;

use futures::channel::oneshot;
use futures::future::Shared;
use futures::FutureExt as _;
use gpui_kit::*;
use wraithgrid_chat::interrupted_events;

use super::ChatView;

/// Longer than a process is given to end by itself before it is killed.
pub(super) const GONE_WAIT: Duration = Duration::from_secs(6);

#[derive(Default)]
pub(super) struct Stopping {
    /// Done once the ended process (its pid) is gone and the next one started.
    pub ending: Option<(u32, Shared<oneshot::Receiver<()>>)>,
    /// Counts Stops: a message still on its way to the CLI (its checkpoint being taken) when
    /// one comes isn't sent.
    pub stops: u64,
    /// Messages on their way.
    pub unsent: usize,
    /// The earlier conversation sent ahead of the last message, to go again when that message
    /// was stopped before the CLI had a conversation to resume.
    pub seed: Option<String>,
}

impl ChatView {
    pub(super) fn stop_by_ending(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let (pid, gone) = (session.pid(), session.exit_waiter());
        let ended = session.end_turn();
        let unsent = std::mem::take(&mut self.halt.unsent) > 0;
        if !ended && !unsent {
            return;
        }
        self.halt.stops += 1;
        // agy names its conversation as it starts, so an id doesn't mean the seed arrived.
        if unsent || self.session_id().is_none() {
            if let Some(seed) = self.halt.seed.take() {
                self.seed = Some(seed);
            }
        }
        if !ended {
            // Nothing had reached the CLI: only the view waits.
            for e in interrupted_events() {
                self.apply(&e, cx);
            }
            return;
        }
        let (done, ending) = oneshot::channel::<()>();
        self.halt.ending = Some((pid, ending.shared()));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move { gone(GONE_WAIT) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // A later Stop's own wait stays.
                if this.halt.ending.as_ref().is_some_and(|(p, _)| *p == pid) {
                    this.halt.ending = None;
                }
                // Unless a restart, a new conversation or a close came first.
                if this.session.as_ref().is_some_and(|s| s.pid() == pid) {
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
