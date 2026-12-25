//! A chat whose CLI runs in the background host (ADR 0006): it goes on when the window or the
//! app closes. The view saves itself with the session's state after everything the user does,
//! before the CLI gets it; opened again it first reads what came meanwhile, and only then
//! takes anything from the user, says the turn ended or lets the next message go.

use std::cell::Cell;
use std::time::{Duration, Instant};
use wraithgrid_i18n::{mark, tr};

use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui_kit::*;
use serde_json::Value;
use wraithgrid_chat::hosted::{chat_of, Checkpoint, Joined};
use wraithgrid_chat::live::{with_live, Restored, Unsent};
use wraithgrid_chat::views::save_view;
use wraithgrid_chat::{
    chat_adapter_for, interrupted_events, now_ms, ChatEvent, ChatItem, ChatLaunch, ChatSession,
};

use super::waiting::WaitQueue;
use super::{ChatView, ChatViewEvent};

/// Events applied before the window gets to draw.
const BATCH: usize = 200;
/// While an answer streams the view is saved this often: the host keeps every line since.
const STREAM_SAVE: Duration = Duration::from_secs(10);

const CUT_OFF: &str =
    mark!("The agent was stopped while Wraithgrid was closed, before it finished.");

type Waits = Vec<Box<dyn FnOnce() + Send>>;

#[derive(Default)]
pub(super) struct Hosted {
    /// The session the saved view was at, until this view joins it.
    live: Option<Value>,
    /// Open while the view reads what came without it: messages wait behind it.
    gate: Option<(u64, oneshot::Sender<()>)>,
    /// How the last turn that ended meanwhile did, if it wasn't followed by another.
    ended: Option<Option<String>>,
    /// Stop was pressed meanwhile.
    stop: bool,
    /// Messages written meanwhile.
    typed: Vec<u64>,
    /// Messages in the conversation that the session doesn't have yet.
    on_way: Vec<Unsent>,
    last_sent: Option<Unsent>,
    /// Between taking events and showing them the view is not what the session says: a save
    /// waits.
    applying: bool,
    save_after: Cell<bool>,
    saved_at: Cell<Option<Instant>>,
    /// The app quits and the chat stays in the host: the view on disk is the last word.
    left: bool,
}

impl Hosted {
    /// From a saved view. Without a CLI to go on with, messages that waited are the user's to
    /// send.
    pub fn restored(back: Restored, waiting: &mut WaitQueue) -> Self {
        let alone = back.session.is_none();
        for u in back.unsent {
            waiting.restore(u);
        }
        if alone {
            waiting.hold();
        }
        Hosted {
            live: back.session,
            ..Hosted::default()
        }
    }

    /// A message starts on its way to the CLI.
    pub fn on_way(&mut self, id: &str, text: &str, files: &[String]) {
        self.on_way.push(Unsent {
            id: Some(id.to_string()),
            text: text.to_string(),
            files: files.to_vec(),
            ..Unsent::default()
        });
    }

    pub fn stored(&mut self, id: &str, images: &[String]) {
        for u in &mut self.on_way {
            if u.id.as_deref() == Some(id) {
                u.images = images.to_vec();
            }
        }
    }

    /// It is with the session, or it is not to be sent any more.
    pub fn arrived(&mut self, id: &str) {
        let at = |u: &Unsent| u.id.as_deref() == Some(id);
        if let Some(i) = self.on_way.iter().position(at) {
            self.last_sent = Some(self.on_way.remove(i));
        }
    }
}

type Wake = Box<dyn Fn() + Send + Sync>;

fn wakes() -> (Wake, mpsc::UnboundedReceiver<()>) {
    let (tx, rx) = mpsc::unbounded();
    (Box::new(move || drop(tx.unbounded_send(()))), rx)
}

impl ChatView {
    /// Still reading what the CLI said while no window was there.
    pub fn catching_up(&self) -> bool {
        self.hosted.gate.is_some() || self.hosted.live.is_some()
    }

    /// Joins the chat the saved view was at. False when there is none.
    pub(super) fn attach(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(saved) = self.hosted.live.take() else {
            return false;
        };
        // Only to list models with; the CLI itself runs.
        let program = wraithgrid_core::agent_cli::AgentCli::parse(&self.setup.cli)
            .and_then(|c| crate::runtime::chat_program(c, &mut self.setup.env).ok());
        let launch = program.map(|p| {
            let mut l = ChatLaunch::new(p, self.setup.cwd.clone());
            l.env = self.setup.env.clone();
            l.config_dir = self.setup.config_dir.clone();
            l
        });
        let (wake, wakes) = wakes();
        let session = chat_adapter_for(&self.setup.cli).and_then(|a| {
            ChatSession::join(self.setup.host.clone(), &saved, a, launch.as_ref(), wake)
        });
        let Some(session) = session else {
            // Another version's state. Its CLI would go on with nobody listening.
            self.kill_saved(&saved);
            self.cut_off(cx);
            return false;
        };
        let (id, done) = self.halt.open_gate();
        self.hosted.gate = Some((id, done));
        self.listen(session, wakes, cx);
        cx.emit(ChatViewEvent::Status(self.thread.status()));
        self.ensure_tick(cx);
        cx.notify();
        true
    }

    /// Starts `launch` in the host, or as a child of this process when no host can.
    pub(super) fn open_session(
        &mut self,
        launch: ChatLaunch,
        adapter: Box<dyn wraithgrid_chat::ChatAdapter>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.hosted.last_sent = None;
        let (wake, wakes) = wakes();
        let host = self.setup.host.clone();
        let session = ChatSession::open(host, &self.pane_id, launch, adapter, wake)
            .map_err(|e| e.to_string())?;
        self.listen(session, wakes, cx);
        Ok(())
    }

    fn listen(
        &mut self,
        session: ChatSession,
        mut wakes: mpsc::UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) {
        let serial = session.serial();
        self.session = Some(session);
        self._events = Some(cx.spawn(async move |this, cx| {
            while wakes.next().await.is_some() {
                // Several are one.
                while wakes.try_recv().is_ok() {}
                loop {
                    match this.update(cx, |this, cx| this.take_events(serial, cx)) {
                        Ok(true) => {
                            cx.background_executor()
                                .timer(Duration::from_millis(1))
                                .await
                        }
                        Ok(false) => break,
                        Err(_) => return,
                    }
                }
            }
        }));
    }

    /// Shows what session `serial` has for the view; true when there is more.
    fn take_events(&mut self, serial: u64, cx: &mut Context<Self>) -> bool {
        let is_it = |this: &Self| this.session.as_ref().is_some_and(|s| s.serial() == serial);
        let Some(session) = self.session.as_ref().filter(|_| is_it(self)) else {
            return false;
        };
        let batch = session.take(BATCH);
        self.hosted.applying = true;
        for (e, at) in &batch.events {
            self.apply_at(e, *at, cx);
            // The turn's end can start the CLI anew: the old one has no more to say.
            if !is_it(self) {
                break;
            }
        }
        self.hosted.applying = false;
        if self.hosted.save_after.take() {
            self.save();
        }
        if !is_it(self) {
            return false;
        }
        match batch.joined {
            Joined::Not => {}
            Joined::Live => self.caught_up(cx),
            Joined::Gone => self.gone(cx),
        }
        batch.more
    }

    /// An event that means something only once all that came meanwhile is known; true when it
    /// was kept for then.
    pub(super) fn hold_ended(&mut self, error: &Option<String>) -> bool {
        if self.catching_up() {
            self.hosted.ended = Some(error.clone());
        }
        self.catching_up()
    }

    /// Everything that came without this window is shown: the chat goes on here.
    fn caught_up(&mut self, cx: &mut Context<Self>) {
        let Some((id, done)) = self.hosted.gate.take() else {
            return;
        };
        self.halt.close_gate(id);
        cx.emit(ChatViewEvent::Status(self.thread.status()));
        // Busy still: claude may have taken a message into the turn that ended (#189), which
        // shows in a moment (`end_heard_late`).
        if !self.thread.busy {
            // The window decides on switching at the limit, as it does at any turn's end.
            if let Some(error) = self.hosted.ended.take() {
                cx.emit(ChatViewEvent::TurnEnded { error });
            }
            self.went_idle(cx);
        }
        self.send_typed(cx);
        if std::mem::take(&mut self.hosted.stop) && self.thread.busy {
            self.stop(cx);
        }
        let _ = done.send(());
        self.save();
        cx.notify();
    }

    /// The end of a turn that came before the chat was known to be idle, once it is. Another
    /// turn's end is told by itself.
    pub(super) fn end_heard_late(&mut self, e: &ChatEvent, was_busy: bool, cx: &mut Context<Self>) {
        if self.catching_up() {
            return;
        }
        if matches!(e, ChatEvent::TurnEnd { .. }) {
            self.hosted.ended = None;
        } else if super::waiting::became_idle(was_busy, &self.thread) {
            if let Some(error) = self.hosted.ended.take() {
                cx.emit(ChatViewEvent::TurnEnded { error });
            }
        }
    }

    /// Made while the app quits: as one that was left.
    pub fn set_left(&mut self) {
        self.hosted.left = true;
    }

    /// The app quits and the chat is the host's: nothing starts here any more.
    pub(super) fn has_left(&self) -> bool {
        self.hosted.left
    }

    /// What was written while the view caught up goes as it would have, had it been live.
    fn send_typed(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.hosted.typed) {
            if !self.waits_behind(id) {
                self.send_waiting(id, cx);
            }
        }
    }

    /// The host doesn't have the chat any more (the computer or the host was restarted): the
    /// conversation starts its CLI again.
    fn gone(&mut self, cx: &mut Context<Self>) {
        let missed = self.session.take().is_some_and(|s| s.may_have_missed());
        self.hosted.ended = None;
        self.hosted.stop = false;
        if missed {
            self.take_back_last();
        }
        self.cut_off(cx);
        let gate = self.hosted.gate.take();
        if let Some((id, _)) = &gate {
            self.halt.close_gate(*id);
        }
        self.start_or_report(cx);
        self.send_typed(cx);
        if let Some((_, done)) = gate {
            let _ = done.send(());
        }
        self.save();
        cx.notify();
    }

    /// The CLI went without its window: a turn it had is over, and what waited for it is the
    /// user's to send.
    fn cut_off(&mut self, cx: &mut Context<Self>) {
        self.waiting.hold();
        if self.thread.busy || !self.thread.background.is_empty() {
            self.thread.settle(tr(CUT_OFF), now_ms());
            self.thread.items = super::settle_approvals(std::mem::take(&mut self.thread.items));
        }
        cx.emit(ChatViewEvent::Status(self.thread.status()));
    }

    /// Nothing waits for a chat that is not joined any more.
    pub(super) fn close_catch_up(&mut self) {
        if let Some((id, _)) = self.hosted.gate.take() {
            self.halt.close_gate(id);
        }
        self.hosted.ended = None;
        self.hosted.stop = false;
        self.hosted.typed.clear();
    }

    /// Ends the CLI, wherever it runs; quiet.
    pub(super) fn end_cli(&mut self) {
        self.close_catch_up();
        if let Some(saved) = self.hosted.live.take() {
            self.kill_saved(&saved);
        }
        if let Some(s) = self.session.take() {
            s.stop();
        }
    }

    fn kill_saved(&self, saved: &Value) {
        if let Some(chat) = chat_of(saved).map(str::to_string) {
            let host = self.setup.host.clone();
            std::thread::spawn(move || host.chat_kill(&chat, true));
        }
    }

    /// A message that waits because the turn runs, or the view still catches up. Its images are
    /// saved, so it is still there in another window.
    pub(super) fn keep_waiting(
        &mut self,
        text: String,
        images: Vec<(wraithgrid_chat::ChatImage, std::sync::Arc<Image>)>,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut copies: Vec<_> = images.iter().map(|(i, _)| i.clone()).collect();
        let id = self.waiting.push(text, images, files);
        if self.catching_up() {
            self.hosted.typed.push(id);
        }
        self.save();
        let dir = wraithgrid_chat::views::attachments_dir(&self.views_dir, &self.pane_id);
        let Some(dir) = dir.filter(|_| !copies.is_empty()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let copies = cx
                .background_executor()
                .spawn(async move {
                    wraithgrid_chat::attach::store_images(&dir, &mut copies);
                    copies
                })
                .await;
            let _ = this.update(cx, |this, _| {
                for (i, copy) in (this.waiting.images(id).into_iter().flatten()).zip(copies) {
                    i.0.path = copy.path;
                }
                this.save();
            });
        })
        .detach();
    }

    /// The CLI could not be started: the message it was to get goes back above the box, unless
    /// that is still being made ready.
    pub(super) fn take_back(&mut self) {
        let Some(ChatItem::User { id, text, .. }) = self.thread.items.last() else {
            return;
        };
        if self.hosted.on_way.iter().any(|u| u.id.as_ref() == Some(id)) {
            return;
        }
        let sent = self.hosted.last_sent.take();
        let Some(sent) = sent.filter(|u| u.id.as_deref() == Some(id)) else {
            return;
        };
        let (id, text) = (id.clone(), text.clone());
        self.take_back_row(id, text, sent);
    }

    /// Opened again with nothing there to have got the last message: it is the user's to send.
    fn take_back_last(&mut self) {
        let Some(ChatItem::User { id, text, .. }) = self.thread.items.last() else {
            return;
        };
        let (id, text) = (id.clone(), text.clone());
        let sent = Unsent {
            images: self
                .thread
                .image_paths
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            ..Unsent::default()
        };
        self.take_back_row(id, text, sent);
        // Nothing ran but for it, unless it was sent into a turn.
        if matches!(
            self.thread.items.last(),
            None | Some(ChatItem::Turn { .. } | ChatItem::Notice { .. })
        ) {
            self.thread
                .update(&ChatEvent::Busy { busy: false }, now_ms());
        }
    }

    fn take_back_row(&mut self, id: String, text: String, mut back: Unsent) {
        self.thread.items.pop();
        self.thread.image_paths.remove(&id);
        self.x.sent.remove(&id);
        if let Some(seed) = self.halt.seed.take() {
            self.seed = Some(seed);
        }
        (back.id, back.text, back.held) = (None, text, true);
        self.waiting.restore(back);
    }

    /// Stop, or a choice, while the view catches up: once it has.
    pub(super) fn stop_later(&mut self) -> bool {
        self.hosted.stop |= self.catching_up();
        self.catching_up()
    }

    /// Whether to save now, in the middle of an answer.
    pub(super) fn save_due(&self) -> bool {
        let last = self.hosted.saved_at.get();
        last.is_none_or(|t| t.elapsed() >= STREAM_SAVE)
            && self.session.as_ref().is_some_and(|s| s.is_hosted())
    }

    /// Writes the view, then hands the session what the user did: it reaches the CLI only
    /// once it is on disk, so a window that is gone the next moment loses and doubles nothing.
    pub fn save(&self) {
        if self.hosted.left {
            return;
        }
        if self.hosted.applying {
            return self.hosted.save_after.set(true);
        }
        let at = match (&self.session, &self.hosted.live) {
            (Some(s), _) => Some(s.checkpoint()),
            (None, live) => live.clone().map(Checkpoint::of_saved),
        };
        let mut unsent = self.hosted.on_way.clone();
        unsent.extend(self.waiting.unsent());
        // A message on its way took the seed with it.
        let taken = (!self.hosted.on_way.is_empty()).then_some(self.halt.seed.as_deref());
        let seed = self.seed.as_deref().or(taken.flatten());
        let view = self.thread.serialize();
        let view = with_live(view, &self.thread, &self.setup.cli, at.as_ref(), &unsent);
        let view = super::with_seed_field(&view, seed);
        let saved = save_view(&self.views_dir, &self.pane_id, &view);
        self.hosted.saved_at.set(Some(Instant::now()));
        if let Err(e) = &saved {
            eprintln!("[wraithgrid] could not save chat {}: {e}", self.pane_id);
        }
        if let Some(s) = &self.session {
            if let Some(at) = at.as_ref().filter(|_| saved.is_ok()) {
                s.saved(at);
            }
            s.flush();
        }
    }

    /// Mid-turn, or with work in the background: what a quit would cut short. Also one not known
    /// yet to be done.
    pub fn works(&self) -> bool {
        self.is_busy() || self.session.as_ref().is_some_and(|s| s.is_busy())
    }

    /// Its running agents: itself and its side chat.
    pub fn agents(&self, cx: &App) -> usize {
        let side = (self.side.as_ref()).is_some_and(|(s, _)| s.read(cx).works());
        usize::from(self.works()) + usize::from(side)
    }

    /// Which of this chat's running CLIs are children of this process and end with it: its own
    /// when no host can run it, and its side chat's.
    pub fn tied_to_app(&self, cx: &App) -> (bool, bool) {
        let own = self.session.as_ref().is_some_and(|s| !s.is_hosted()) && self.works();
        let side = (self.side.as_ref()).is_some_and(|(s, _)| s.read(cx).works());
        (own, side)
    }

    /// The app quits. `keep`: a chat that works stays in the host as it is, on disk too; an idle
    /// one's CLI ends. Else all of it ends here, and the host is told to stop everything next.
    /// Gives what to wait for, off the UI thread, before the link to the host goes.
    pub fn leave(&mut self, keep: bool, cx: &mut App) -> Waits {
        let mut waits: Waits = Vec::new();
        if let Some((side, _)) = &self.side {
            waits.extend(side.read(cx).stop_for_quit());
        }
        let hosted = self.session.as_ref().is_some_and(|s| s.is_hosted());
        if !hosted && !self.catching_up() {
            self.save();
            // Its tools could outlive it (agy, #267).
            if let Some(w) = self.session.as_ref().and_then(|s| s.stop_for_quit()) {
                waits.push(Box::new(w));
            }
            return waits;
        }
        if !keep || !self.works() {
            if self.thread.busy {
                self.waiting.hold();
                for e in interrupted_events() {
                    self.thread.update(&e, now_ms());
                }
            }
            self.close_catch_up();
            self.hosted.live = None;
            if let Some(s) = &self.session {
                if keep {
                    s.stop();
                } else {
                    s.let_go();
                }
            }
        }
        self.save();
        self.hosted.left = true;
        // A message still being made ready is saved as not sent. It must not start another CLI,
        // which would end the one that goes on.
        self.halt.cancel();
        self.close_catch_up();
        if let Some(s) = self.session.take() {
            if let Some(w) = s.drain_for_quit() {
                waits.push(Box::new(w));
            }
        }
        waits
    }

    /// Whether `e` says that the CLI could not be started at all.
    pub(super) fn exit_is_no_start(&self, e: &ChatEvent) -> bool {
        matches!(e, ChatEvent::Exit { .. })
            && self.session.as_ref().is_some_and(|s| s.failed_to_start())
    }
}

#[cfg(test)]
mod tests {
    use super::{Hosted, Restored, Unsent, WaitQueue};

    fn unsent(text: &str) -> Unsent {
        Unsent {
            text: text.into(),
            ..Unsent::default()
        }
    }

    #[test]
    fn waiting_messages_go_on_their_own_only_when_the_cli_is_still_there() {
        for (live, held) in [
            (Some(serde_json::json!({ "chat": "c" })), false),
            (None, true),
        ] {
            let mut waiting = WaitQueue::default();
            let back = Restored {
                session: live.clone(),
                unsent: vec![unsent("a")],
            };
            assert_eq!(Hosted::restored(back, &mut waiting).live, live);
            assert_eq!(waiting.unsent()[0].held, held);
        }
    }

    #[test]
    fn a_message_is_on_its_way_until_the_session_has_it() {
        let mut h = Hosted::default();
        h.on_way("u-1", "one", &["a.rs".into()]);
        h.on_way("u-2", "two", &[]);
        h.stored("u-1", &["/i.png".into()]);
        assert_eq!(h.on_way[0].images, ["/i.png"]);
        h.arrived("u-1");
        assert_eq!(h.on_way.len(), 1);
        assert_eq!(h.last_sent.as_ref().unwrap().files, ["a.rs"]);
        // Known by its row: not sent again by a second word of it.
        h.arrived("u-1");
        assert_eq!(h.on_way[0].id.as_deref(), Some("u-2"));
    }
}
