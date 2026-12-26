//! A side chat (#196, `SideChat.tsx` + the store's `openSideChat`): a temporary chat docked on
//! the right of a chat pane, with the pane's account, CLI, model and folder, seeded with the
//! conversation so far. Its own short transcript and box; each answer can go into the main
//! chat's box as a quote (Add to chat). Closing it ends its session; it is never saved.
//! Tool calls, approvals, questions and the working line are the chat's own (#239).

use crate::tokens::cpx;
use beekumi_i18n::{mark, t, tn};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use beekumi_chat::attach::{is_image_file, read_picked, to_image};
use beekumi_chat::compose::split_quotes;
use beekumi_chat::{
    chat_adapter_for, now_ms, ArgsOptions, ChatEvent, ChatImage, ChatItem, ChatLaunch, ChatMode,
    ChatSession, ChatThread, ItemLevel, CHAT_ATTACH_MAX,
};
use futures::StreamExt as _;
use gpui_kit::component::input::{self, InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::attachments::Copied;
use super::cards::{self, CardHost, CardState};
use super::denied::{self, Access};
use super::fork::with_seed;
use super::stopping::Apply;
use super::{ChatSetup, ChatView, ChatViewEvent};
use crate::a11y::A11y as _;
use crate::page::{btn, Btn};
use beekumi_chat::compose::{quote_of, with_quotes};
use beekumi_chat::composer::{joins_turn, turn_failed, waits_its_turn};

/// A pasted image: its data, or a copied file's path.
enum Source {
    Data(Vec<u8>),
    File(PathBuf),
}

/// A message waiting for the side chat's CLI.
struct Pending {
    id: u64,
    text: String,
    images: Vec<ChatImage>,
    /// Stop was pressed after it: only the user sends it now.
    held: bool,
}

/// Takes what the CLI's start sends; what a Stop held stays.
fn take_unheld(pending: &mut Vec<Pending>) -> Vec<Pending> {
    let (held, go) = std::mem::take(pending).into_iter().partition(|p| p.held);
    *pending = held;
    go
}

/// The id its session runs under (`sidePaneId`): the pane's, cut to fit, then `-side`.
pub fn side_pane_id(pane: &str) -> String {
    let keep: String = pane.chars().take(64 - 5).collect();
    format!("{keep}-side")
}

/// A message that asks in a side chat (`sideCommand`): `/side <question>` or `/btw <question>`
/// after any quotes; the question may be empty (just open it). None for any other message.
pub fn side_command(text: &str) -> Option<(String, Option<String>)> {
    let (quotes, rest) = split_quotes(text);
    let rest = rest.trim();
    let after = rest
        .strip_prefix("/side")
        .or_else(|| rest.strip_prefix("/btw"))?;
    if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
        return None;
    }
    let quote = (!quotes.is_empty()).then(|| quotes.join("\n\n"));
    Some((after.trim().to_string(), quote))
}

/// For each answer's last text part: the whole answer (`sideAnswers`); an answer ends at the
/// next user message or turn end, the one still streaming gets none yet.
pub fn side_answers(items: &[ChatItem], busy: bool) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut parts: Vec<&str> = Vec::new();
    let mut last: Option<&str> = None;
    let mut close = |parts: &mut Vec<&str>, last: &mut Option<&str>| {
        if let Some(id) = last.take() {
            if parts.iter().any(|p| !p.trim().is_empty()) {
                out.insert(id.to_string(), parts.join("\n\n"));
            }
        }
        parts.clear();
    };
    for it in items {
        match it {
            ChatItem::Assistant { id, text, .. } => {
                parts.push(text);
                last = Some(id);
            }
            ChatItem::User { .. } | ChatItem::Turn { .. } => close(&mut parts, &mut last),
            _ => {}
        }
    }
    if !busy {
        close(&mut parts, &mut last);
    }
    out
}

pub enum SideEvent {
    Close,
    /// Add to chat: the answer as a quote in the main chat's box.
    AddToChat(String),
    /// A file named here (`ChatViewEvent::OpenFile`).
    OpenFile(beekumi_files::link::Target, Option<String>),
}

pub struct SideChat {
    /// Its session's pane id (`<pane>-side`): element ids and motion keys.
    key: String,
    /// The CLI and its account's name, for the working line and the question card.
    logo: (String, String),
    focus: FocusHandle,
    setup: ChatSetup,
    thread: ChatThread,
    session: Option<ChatSession>,
    seed: Option<String>,
    composer: Entity<TextareaState>,
    /// The box's grey text.
    ask: SharedString,
    markdown: HashMap<String, Entity<TextViewState>>,
    sent_md: super::sent::SentCache,
    /// The shared cards' state: tool cards opened, Copy ticks, Claude's questions (#239).
    cards: CardState,
    /// Pasted images waiting to be sent, and their thumbnails; images still being made to fit.
    images: Vec<(ChatImage, Arc<Image>)>,
    fitting: usize,
    error: Option<String>,
    /// Messages typed while its CLI wasn't up, or was to start again: shown as queued.
    pending: Vec<Pending>,
    pendings: u64,
    /// What agy may do in this side chat beyond its settings (#264).
    access: Access,
    /// agy is being asked what it supports, or was, before its start (#267).
    probing: bool,
    asked: bool,
    /// The mode changed mid-turn and only a restart applies it (#264).
    restart: bool,
    /// The seed as sent, to go again when Stop came before there was a conversation (#267).
    seed_sent: Option<String>,
    scroll: ScrollHandle,
    _events: Option<Task<()>>,
    _sub: Subscription,
}

impl EventEmitter<SideEvent> for SideChat {}

impl SideChat {
    pub fn new(
        key: String,
        setup: ChatSetup,
        logo: (String, String),
        cli_label: String,
        seed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ask: SharedString = t!("Ask {cli_label} on the side…", cli_label = cli_label).into();
        let (composer, sub) = Self::new_box(ask.clone(), window, cx);
        window.focus(&composer.focus_handle(cx), cx);
        let mut side = SideChat {
            key,
            logo,
            focus: cx.focus_handle(),
            setup,
            thread: ChatThread::new(),
            session: None,
            seed: (!seed.is_empty()).then_some(seed),
            composer,
            ask,
            markdown: HashMap::new(),
            sent_md: Default::default(),
            cards: CardState::default(),
            images: Vec::new(),
            fitting: 0,
            error: None,
            pending: Vec::new(),
            pendings: 0,
            access: Access::default(),
            probing: false,
            asked: false,
            restart: false,
            seed_sent: None,
            scroll: ScrollHandle::new(),
            _events: None,
            _sub: sub,
        };
        side.start(cx);
        side
    }

    fn new_box(
        ask: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TextareaState>, Subscription) {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ask)
                .submit_on_enter(true)
                .auto_grow(1, 6)
        });
        let sub = cx.subscribe_in(&composer, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = e {
                this.submit(window, cx);
            }
        });
        (composer, sub)
    }

    /// It goes on in another window (`moved.rs`).
    pub(super) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.composer.read(cx).value().to_string();
        (self.composer, self._sub) = Self::new_box(self.ask.clone(), window, cx);
        if !typed.is_empty() {
            (self.composer).update(cx, |c, cx| c.set_value(typed, window, cx));
        }
        cards::attach_window(self, window, cx);
        cx.notify();
    }

    /// Its CLI, as the chat's own starts but on a fresh session.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        if self.probing || self.asks_first(cx) {
            return cx.notify();
        }
        self.restart = false;
        match self.launch(cx) {
            Ok(()) => self.send_pending(cx),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// The messages that wait and weren't held go, unless something skipped waits for a decision
    /// (#264). For a CLI that takes one a turn, the rest wait again.
    fn send_pending(&mut self, cx: &mut Context<Self>) {
        if self.thread.denied.is_empty() {
            for p in take_unheld(&mut self.pending) {
                self.send_with(p.text, p.images, cx);
            }
        }
    }

    /// As [`Self::send_pending`], once a turn ended: not after one that failed.
    fn send_after_turn(&mut self, cx: &mut Context<Self>) {
        let up = self.session.as_ref().is_some_and(|s| s.is_running());
        if up && !self.thread.busy && !turn_failed(&self.thread.items) {
            self.send_pending(cx);
        }
    }

    /// As the chat's own start: agy says what it supports first, then it starts.
    fn asks_first(&mut self, cx: &mut Context<Self>) -> bool {
        let asked = std::mem::take(&mut self.asked);
        let Some((program, _)) = denied::agy_program(&self.setup) else {
            return false;
        };
        if !beekumi_chat::agy_rules::needs_probe(&self.setup.cli, &program, asked) {
            return false;
        }
        self.probing = true;
        let probed = denied::probe(&self.setup, cx);
        cx.spawn(async move |this, cx| {
            let _ = probed.await;
            let _ = this.update(cx, |this, cx| {
                if std::mem::take(&mut this.probing) {
                    this.asked = true;
                    this.start(cx);
                }
            });
        })
        .detach();
        true
    }

    /// The chat left Full access: its side chat does too. agy and opencode take a mode only as
    /// they start, so it starts again, a busy one when its turn ends; the others keep their own
    /// mode.
    pub(super) fn leave_full_access(&mut self, mode: ChatMode, cx: &mut Context<Self>) {
        if !matches!(self.setup.cli.as_str(), "agy" | "opencode")
            || self.setup.mode != Some(ChatMode::BypassPermissions)
        {
            return;
        }
        self.setup.mode = Some(mode);
        match super::stopping::apply_choice(self.session.as_ref()) {
            Apply::AtTurnEnd => self.restart = true,
            Apply::Now => {
                self.end();
                self.start(cx);
            }
            // Not up yet: it starts in the new mode.
            Apply::Later => {}
        }
        cx.notify();
    }

    /// Its turn runs, in a child of this process.
    pub(super) fn works(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_busy())
    }

    /// See [`ChatView::leave`].
    pub(super) fn stop_for_quit(&self) -> Option<Box<dyn FnOnce() + Send>> {
        let wait = self.session.as_ref()?.stop_for_quit()?;
        Some(Box::new(wait))
    }

    fn launch(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let cli = beekumi_core::agent_cli::AgentCli::parse(&self.setup.cli)
            .ok_or_else(|| t!("Unknown CLI: {cli}", cli = self.setup.cli))?;
        let s = &self.setup;
        let adapter = chat_adapter_for(&s.cli)
            .ok_or_else(|| t!("Side chats aren't ported for {cli} yet.", cli = s.cli))?;
        let program = crate::runtime::chat_program(cli, &mut self.setup.env)?;
        let s = &self.setup;
        let mut launch = ChatLaunch::new(program, s.cwd.clone());
        if let Some(cli) = beekumi_core::agent_cli::AgentCli::parse(&s.cli) {
            launch.args = beekumi_core::agent_cli::with_project_doc_args(cli, &[]);
        }
        launch.env = s.env.clone();
        launch.config_dir = s.config_dir.clone();
        crate::agent_tools::attach(&mut launch, cli);
        launch.options = ArgsOptions {
            // None at first; its own conversation when it starts again (a Stop, #267).
            session_id: self.thread.session_id.clone(),
            continue_last: false,
            model: s.model.clone(),
            effort: s.effort.clone(),
            mode: s.mode,
            allow: self.access.allow(),
            own_server: denied::own_server(s, &launch.program),
            // A side chat carries the chat's own conversation; no project memory.
            ..ArgsOptions::default()
        };
        let (session, rx) = ChatSession::start(launch, adapter).map_err(|e| e.to_string())?;
        let (tx, mut events) = futures::channel::mpsc::unbounded::<ChatEvent>();
        std::thread::spawn(move || {
            for e in rx {
                if tx.unbounded_send(e).is_err() {
                    break;
                }
            }
        });
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Some(e) = events.next().await {
                if this.update(cx, |this, cx| this.apply(&e, cx)).is_err() {
                    break;
                }
            }
        }));
        self.session = Some(session);
        Ok(())
    }

    fn apply(&mut self, e: &ChatEvent, cx: &mut Context<Self>) {
        if let ChatEvent::Exit { .. } = e {
            self.session = None;
            self.error = Some(t!("The side chat stopped.").into());
        }
        // Follows the end only while the reader is within 40px of it (`SideChat.tsx` stick).
        let max = f32::from(self.scroll.max_offset().y);
        let at = -f32::from(self.scroll.offset().y);
        let stuck = max - at <= 40.;
        let was_busy = self.thread.busy;
        self.thread.update(e, now_ms());
        if let ChatEvent::Denied { .. } = e {
            denied::ask_support(self, cx);
        }
        if stuck {
            self.scroll.scroll_to_bottom();
        }
        if self.restart && matches!(e, ChatEvent::Busy { busy: false }) {
            // Unless a Stop starts it again already, or it is gone.
            if self.session.as_ref().is_some_and(|s| s.is_running()) {
                self.end();
                self.start(cx);
            }
        } else if super::waiting::became_idle(was_busy, &self.thread) {
            self.send_after_turn(cx);
        }
        cx.notify();
    }

    /// Asks in it (`sideChatSend`): queued until its CLI is up; the first carries the seed.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        self.send_with(text, Vec::new(), cx);
    }

    fn send_with(&mut self, text: String, images: Vec<ChatImage>, cx: &mut Context<Self>) {
        // Not up yet, or being ended by a Stop (#267): sent once the next one is. A CLI that
        // takes no message into its turn gets it after that.
        let waits = self.restart
            || waits_its_turn(
                "steer",
                &self.setup.cli,
                self.thread.busy,
                self.pending.len(),
            );
        let Some(session) = (self.session.as_ref()).filter(|s| s.is_running() && !waits) else {
            self.pendings += 1;
            self.pending.push(Pending {
                id: self.pendings,
                text,
                images,
                held: false,
            });
            return cx.notify();
        };
        let wire = match self.seed.take() {
            Some(seed) => {
                let wire = with_seed(&seed, &text);
                self.seed_sent = Some(seed);
                wire
            }
            None => text.clone(),
        };
        if !session.send(&wire, &images, &[]) {
            self.thread
                .add_notice(ItemLevel::Error, t!("The message is too long to send."));
        } else {
            self.thread.add_user_message(&text, images.len(), now_ms());
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// The queued messages over its box, each with Cancel and Send now, as in the chat.
    fn pending_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Send now goes when there is a CLI to take it; a mode change waits for the turn.
        let up = self.session.as_ref().is_some_and(|s| s.is_running()) && !self.restart;
        let ready = up && (!self.thread.busy || joins_turn(&self.setup.cli));
        self.pending
            .iter()
            .map(|p| {
                let id = p.id;
                let text = match (p.text.is_empty(), p.images.len()) {
                    (false, _) => p.text.clone(),
                    (true, n) => tn!(n, "{n} image", "{n} images"),
                };
                let when = match p.held || self.error.is_some() {
                    true => t!("not sent"),
                    false if self.thread.busy => t!("after this turn"),
                    false if up => t!("not sent"),
                    false => t!("starting"),
                };
                let cancel = btn(
                    SharedString::from(format!("sc-wait-x-{}-{id}", self.key)),
                    t!("Cancel"),
                    None,
                    Btn::Ghost,
                    true,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pending.retain(|p| p.id != id);
                    cx.notify();
                }));
                let now = btn(
                    SharedString::from(format!("sc-wait-go-{}-{id}", self.key)),
                    t!("Send now"),
                    None,
                    Btn::Plain,
                    true,
                    ready,
                    cx,
                )
                .when(ready, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(at) = this.pending.iter().position(|p| p.id == id) {
                            let p = this.pending.remove(at);
                            this.send_with(p.text, p.images, cx);
                        }
                    }))
                });
                super::waiting::cqueue_row(
                    SharedString::from(format!("sc-wait-{}-{id}", self.key)),
                    t!("Queued message"),
                    text,
                    when.into(),
                    vec![cancel.into_any_element(), now.into_any_element()],
                    cx,
                )
                .into_any_element()
            })
            .collect()
    }

    /// Enter or Send: the box and its images go; nothing while an image is still being made
    /// to fit.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if (text.is_empty() && self.images.is_empty()) || self.fitting > 0 {
            return;
        }
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        let images = std::mem::take(&mut self.images)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        self.send_with(text, images, cx);
    }

    /// Stop (or Esc in its box while it works): the turn is interrupted (`sideChatInterrupt`).
    fn stop(&mut self, cx: &mut Context<Self>) {
        // What waits is the user's to send now, not the next start's.
        self.pending.iter_mut().for_each(|p| p.held = true);
        if let Some(s) = &self.session {
            if s.interrupts_live() {
                s.interrupt();
            } else if s.end_turn() {
                self.start_when_gone(cx);
            }
        }
        cx.notify();
    }

    /// Its process was ended (a CLI that can't be interrupted, #267): once it is gone, the
    /// next one starts on the same conversation.
    fn start_when_gone(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.session else {
            return;
        };
        let (pid, gone) = (s.pid(), s.exit_waiter());
        if self.thread.session_id.is_none() {
            self.seed = self.seed_sent.take().or(self.seed.take());
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move { gone(super::stopping::GONE_WAIT) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.session.as_ref().is_some_and(|s| s.pid() == pid) {
                    this.session = None;
                    this.start(cx);
                }
            });
        })
        .detach();
    }

    /// Debug builds' chat script (`side-stop`).
    pub(super) fn debug_stop(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
    }

    /// An image on the clipboard is attached rather than pasted as text, up to the limit,
    /// made to fit off the UI thread (as the chat's box does).
    fn paste_image(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        // This box takes images only: of copied files the images, else the box pastes the text.
        let raw: Vec<Source> = match Copied::of(item) {
            Copied::Images(images) => images.into_iter().map(Source::Data).collect(),
            Copied::Files(paths) => (paths.into_iter().filter(|p| is_image_file(p)))
                .map(Source::File)
                .collect(),
            Copied::Text => Vec::new(),
        };
        if raw.is_empty() {
            return false;
        }
        let room = CHAT_ATTACH_MAX.saturating_sub(self.images.len() + self.fitting);
        let take = raw.len().min(room);
        self.fitting += take;
        let tasks: Vec<_> = raw
            .into_iter()
            .take(take)
            .map(|source| {
                cx.background_executor().spawn(async move {
                    let img = match source {
                        Source::Data(bytes) => to_image(bytes),
                        Source::File(p) => read_picked(&[p]).images.pop(),
                    };
                    img.and_then(|i| super::attachments::shown(&i).map(|s| (i, s)))
                })
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let done = futures::future::join_all(tasks).await;
            let _ = this.update(cx, |this, cx| {
                this.fitting = this.fitting.saturating_sub(take);
                this.images.extend(done.into_iter().flatten());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    /// Debug builds' chat script (`side-approve`): Allow on what waits.
    pub(super) fn debug_approve(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = cards::pending_tool(&self.thread) {
            if let Some(a) = t.approval {
                self.decide(a.req_id, beekumi_chat::ApprovalDecision::Allow, None, cx);
            }
        }
    }

    /// Puts `quote` (text chosen in the main chat) in its box, to ask about.
    pub fn quote(&mut self, quote: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = quote
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        self.composer.update(cx, |c, cx| {
            c.set_value(format!("{text}\n\n"), window, cx);
            c.focus(window, cx);
        });
    }

    pub fn box_focus(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }

    /// Ends its session (closing it, or its chat going).
    pub fn end(&mut self) {
        self.probing = false;
        if let Some(s) = self.session.take() {
            s.stop();
        }
    }

    fn markdown(&mut self, id: &str, text: &str, cx: &mut Context<Self>) -> Entity<TextViewState> {
        if let Some(m) = self.markdown.get(id) {
            let m = m.clone();
            m.update(cx, |s, cx| s.set_text(text, cx));
            return m;
        }
        let m = cx.new(|cx| TextViewState::markdown(text, cx));
        self.markdown.insert(id.to_string(), m.clone());
        m
    }

    /// The pasted images over its box (`.cc-img`, 48px here), each with ×.
    fn image_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.images.is_empty() && self.fitting == 0 {
            return None;
        }
        let theme = cx.theme().clone();
        let thumbs = self.images.iter().enumerate().map(|(i, (_, image))| {
            div()
                .id(SharedString::from(format!("sc-thumb-{i}")))
                .relative()
                .size(cpx(48.))
                .rounded(crate::tokens::r2())
                .overflow_hidden()
                .bg(theme.foreground.opacity(0.06))
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div()
                        .id(SharedString::from(format!("sc-unattach-{i}")))
                        .a11y_button(t!("Remove image"))
                        .absolute()
                        .top(cpx(3.))
                        .right(cpx(3.))
                        .size(cpx(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(black().opacity(0.65))
                        .cursor_pointer()
                        .child(super::ic::ic("Close", 10., white()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if i < this.images.len() {
                                this.images.remove(i);
                            }
                            cx.notify();
                        })),
                )
        });
        let busy = (0..self.fitting).map(|i| {
            div()
                .id(SharedString::from(format!("sc-fitting-{i}")))
                .size(cpx(48.))
                .rounded(crate::tokens::r2())
                .bg(theme.foreground.opacity(0.06))
        });
        Some(
            div()
                .id("sc-thumbs")
                .flex()
                .flex_wrap()
                .gap(cpx(6.))
                .max_h(cpx(48. * 2. + 6.))
                .overflow_y_scroll()
                .children(thumbs)
                .children(busy)
                .into_any_element(),
        )
    }

    /// Stop while it works, else Send (`.cc-btn`, 30px round): as the chat's box has them.
    fn send_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let pal = crate::page::pal(cx);
        let fa = crate::theme::faint(cx);
        if self.thread.busy {
            return div()
                .id("sc-stop")
                .a11y_button(t!("Stop (Esc)"))
                .flex_none()
                .size(cpx(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(pal.fill2)
                .cursor_pointer()
                .child(crate::motion::glow(None, theme.selection, cpx(9999.)))
                .tooltip(|window, cx| crate::tooltip::tip(t!("Stop (Esc)")).build(window, cx))
                .child(div().size(cpx(10.)).rounded(cpx(2.)).bg(theme.foreground))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                .into_any_element();
        }
        let can = self.error.is_none()
            && self.fitting == 0
            && (!self.images.is_empty() || !self.composer.read(cx).value().trim().is_empty());
        let (bg, fg) = if can {
            (pal.solid, pal.on_solid)
        } else {
            (theme.foreground.opacity(0.1), fa)
        };
        div()
            .id("sc-send")
            .a11y_button(t!("Send (Enter)"))
            .flex_none()
            .size(cpx(30.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(bg)
            .when(can, |d| {
                d.cursor_pointer()
                    .child(crate::motion::glow(None, pal.solid_hover, cpx(9999.)))
            })
            .child(super::ic::ic("ArrowUp", 14., fg))
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            .into_any_element()
    }
}

/// The side chat draws the chat's own cards (#239): no Find, no runs, a narrow panel.
impl CardHost for SideChat {
    fn card_key(&self) -> &str {
        &self.key
    }
    fn card_thread(&self) -> &ChatThread {
        &self.thread
    }
    fn card_session(&self) -> Option<&ChatSession> {
        self.session.as_ref()
    }
    fn card_cwd(&self) -> String {
        self.setup.cwd.to_string_lossy().into_owned()
    }
    fn card_cli(&self, _: &App) -> (String, String) {
        self.logo.clone()
    }
    fn cards(&self) -> &CardState {
        &self.cards
    }
    fn cards_mut(&mut self) -> &mut CardState {
        &mut self.cards
    }
    const FULL_ACCESS_NOTE: &'static str = mark!("Full access lets agy run every command and edit without asking in this side chat, until you close it or pick another mode in the chat.");
    fn open_file(
        &mut self,
        target: beekumi_files::link::Target,
        near: Option<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(SideEvent::OpenFile(target, near));
    }
    fn card_setup(&self) -> &ChatSetup {
        &self.setup
    }
    fn access(&self) -> &Access {
        &self.access
    }
    fn access_mut(&mut self) -> &mut Access {
        &mut self.access
    }
    fn retry_denied(&mut self, text: String, full: bool, cx: &mut Context<Self>) {
        if full {
            self.setup.mode = Some(ChatMode::BypassPermissions);
        }
        // Before what waited for the decision.
        self.pendings += 1;
        let again = Pending {
            id: self.pendings,
            text,
            images: Vec::new(),
            held: false,
        };
        self.pending.insert(0, again);
        self.thread.denied.clear();
        self.end();
        self.start(cx);
    }
    fn dismiss_denied(&mut self, cx: &mut Context<Self>) {
        self.thread.denied.clear();
        self.send_after_turn(cx);
        cx.notify();
    }
    fn card_markdown(
        &mut self,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Entity<TextViewState> {
        self.markdown(id, text, cx)
    }
    fn card_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }
    fn card_width(&self) -> f32 {
        // The 360px panel less its foot's sides: always the question card's narrow look.
        SIDE_BOX_W
    }
}

/// The side chat's box width (`.sc-panel` 360px, `.sc-foot` 10px sides).
const SIDE_BOX_W: f32 = 340.;

impl Drop for SideChat {
    fn drop(&mut self) {
        self.end();
    }
}

impl Render for SideChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cards::fit_verbs(window);
        let theme = cx.theme().clone();
        let busy = self.thread.busy;
        let items = self.thread.items.clone();
        let answers = side_answers(&items, busy);
        let streaming = match items.last() {
            Some(ChatItem::Assistant { id, .. }) if busy => Some(id.clone()),
            _ => None,
        };
        let waiting = busy && self.thread.pending_approval().is_some();
        let mu = theme.muted_foreground;
        let fa = crate::theme::faint(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if items.is_empty() && !busy {
            rows.push(
                div()
                    // `.sc-empty`: 12.5px at 1.5, `--fa`.
                    .text_size(cpx(13.))
                    .line_height(relative(1.5))
                    .text_color(fa)
                    .child(t!("Ask about this conversation without adding to it. Add to chat puts an answer in your message as a quote."))
                    .into_any_element(),
            );
        }
        let live = super::steps::in_running_turn(&items, busy, self.thread.turn_started_at);
        for (ix, it) in items.iter().enumerate() {
            match it {
                ChatItem::User {
                    id, text, images, ..
                } => {
                    let (quotes, rest) = split_quotes(text);
                    let group = SharedString::from(format!("sc-um-{id}"));
                    // Markdown as the chat draws it (#271).
                    let known = self.sent_md.get(id, &rest);
                    let wide = known.as_ref().is_some_and(|s| s.wide);
                    let sent = known.map(|sent| {
                        let md = super::sent::tinted(&sent, cx);
                        let state = self.markdown(id, &md, cx);
                        let width = self.md_width(id);
                        super::sent::sent_view(&state, &md, group.clone(), width, cx)
                    });
                    let n = *images;
                    rows.push(
                        div()
                            .group(group)
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .children(quotes.into_iter().map(|q| {
                                div()
                                    .w_full()
                                    .pl(cpx(8.))
                                    .border_l_1()
                                    .border_color(theme.input)
                                    .text_size(cpx(12.))
                                    .text_color(mu)
                                    .line_clamp(2)
                                    .child(q)
                            }))
                            .when(!rest.trim().is_empty() || n > 0, |d| {
                                d.child(
                                    div()
                                        .max_w_full()
                                        .when(wide, |d| d.w_full())
                                        .px(cpx(12.))
                                        .py(cpx(7.))
                                        .rounded(crate::tokens::r3())
                                        .bg(cx.global::<crate::theme::ChatColors>().user_bubble)
                                        .text_size(cpx(13.))
                                        .child(
                                            sent.unwrap_or_else(|| rest.clone().into_any_element()),
                                        )
                                        // `.cmsg-imgs`: "2 images" after the text, `--mu`.
                                        .when(n > 0, |d| {
                                            d.child(div().text_color(mu).child(format!(
                                                " {}",
                                                tn!(n, "{n} image", "{n} images")
                                            )))
                                            .flex()
                                            .flex_wrap()
                                        }),
                                )
                            })
                            .into_any_element(),
                    );
                }
                ChatItem::Assistant { id, text, .. } => {
                    let whole = answers.get(id).cloned();
                    let live = streaming.as_deref() == Some(id.as_str());
                    let linked = super::file_links::with_links(text, text, live);
                    let state = self.markdown(id, &linked, cx);
                    rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(cpx(13.))
                            .line_height(relative(1.6))
                            .child(
                                super::file_links::on_links(
                                    super::ic::md(TextView::new(&state), text, cx),
                                    cx,
                                )
                                .selectable(true),
                            )
                            .when_some(whole.filter(|_| !live), |d, whole| {
                                let copy = whole.clone();
                                d.child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("sc-copy-{id}")))
                                                .a11y_button(t!("Copy answer"))
                                                .px_1()
                                                .rounded(crate::tokens::r1())
                                                .text_xs()
                                                .text_color(mu)
                                                .cursor_pointer()
                                                .child(crate::motion::glow(None, theme.secondary, rems(0.25)))
                                                .child(t!("Copy"))
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("sc-add-{id}")))
                                                .a11y_button(t!("Add to chat"))
                                                .h(cpx(22.))
                                                .px(cpx(8.))
                                                .flex()
                                                .items_center()
                                                .gap(cpx(5.))
                                                .rounded(crate::tokens::r2())
                                                .text_xs()
                                                .text_color(mu)
                                                .cursor_pointer()
                                                .child(crate::motion::glow(None, theme.secondary, crate::tokens::r2())).hover(|d| d.text_color(theme.foreground))
                                                .tooltip(|window, cx| {
                                                    crate::tooltip::tip(
                                                        t!("Put this answer in the main chat's message box as a quote"),
                                                    )
                                                    .build(window, cx)
                                                })
                                                .child(super::ic::ic("Quote", 11., mu))
                                                .child(t!("Add to chat"))
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(SideEvent::AddToChat(whole.clone()))
                                                })),
                                        ),
                                )
                            })
                            .into_any_element(),
                    );
                }
                // The chat's own tool card (`ToolCard`): a line that opens, its state, the
                // question line when Claude asks.
                ChatItem::Tool(t) => rows.push(cards::tool_card(self, ix, t, live(ix, it), cx)),
                ChatItem::Notice { level, text, .. } if *level != ItemLevel::Divider => rows.push(
                    div()
                        .text_size(cpx(13.))
                        .text_color(if *level == ItemLevel::Error {
                            theme.danger
                        } else {
                            mu
                        })
                        .child(text.clone())
                        .into_any_element(),
                ),
                ChatItem::Turn { error: Some(e), .. } => rows.push(
                    div()
                        .text_size(cpx(13.))
                        .text_color(theme.danger)
                        .child(e.clone())
                        .into_any_element(),
                ),
                _ => {}
            }
        }
        // The chat's working line: the logo popping, "Working" / "Thinking", the time.
        if busy && !waiting && streaming.is_none() {
            let (cli, name) = self.logo.clone();
            rows.push(super::working::working_row(
                &self.key,
                &self.thread,
                (&cli, &name),
                cx,
            ));
        }
        // `.sc-head`: 34px, 0 6px 0 12px, gap 7, 12.5px `--mu`; the title `--tx` semibold, the
        // note `--fa`; Close as `.md-copy` (24px, radius 6, `--fa`).
        let head = div()
            .flex_none()
            .h(cpx(34.))
            .pl(cpx(12.))
            .pr(cpx(6.))
            .flex()
            .items_center()
            .gap(cpx(7.))
            .border_b_1()
            .border_color(theme.border)
            .text_size(cpx(13.))
            .text_color(mu)
            .child(super::ic::ic("SideChat", 14., mu))
            .child(
                div()
                    .text_color(theme.foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("Side chat")),
            )
            .child(div().text_color(fa).child(t!("Not saved")))
            .child(div().flex_1())
            .child(
                div()
                    .id("sc-close")
                    .a11y_button(t!("Close side chat"))
                    .size(cpx(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(crate::tokens::r2())
                    .cursor_pointer()
                    .child(crate::motion::glow(
                        None,
                        theme.secondary,
                        crate::tokens::r2(),
                    ))
                    .tooltip(|window, cx| {
                        crate::tooltip::tip(t!("Close the side chat (ends its session)"))
                            .build(window, cx)
                    })
                    .child(super::ic::ic("Close", 14., fa))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SideEvent::Close))),
            );
        // Claude's questions (answered here), else Allow / Deny: the chat's own cards.
        let ask = cards::question_card(self, window, cx)
            .or_else(|| cards::approval_bar(self, cx))
            .or_else(|| denied::denied_bar(self, cx))
            .or_else(|| denied::cant_ask_line(self, cx));
        let error = self.error.clone().map(|e| {
            div()
                .p(cpx(8.))
                .rounded(crate::tokens::r2())
                .flex()
                .items_center()
                .gap_2()
                .bg(theme.danger.opacity(0.08))
                .text_size(cpx(13.))
                .text_color(theme.danger)
                .child(div().flex_1().child(e))
                .child(
                    div()
                        .id("sc-again")
                        .a11y_button(t!("Start again"))
                        .px(cpx(8.))
                        .py(cpx(3.))
                        .rounded(crate::tokens::r2())
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.foreground)
                        .cursor_pointer()
                        .child(t!("Start again"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.thread = ChatThread::new();
                            this.access = Access::default();
                            this.start(cx)
                        })),
                )
        });
        let images = self.image_row(cx);
        let queued = self.pending_rows(cx);
        let send = self.send_button(cx);
        let panel = div()
            .id("sc-panel")
            .role(Role::Complementary)
            .aria_label(t!("Side chat"))
            .track_focus(&self.focus)
            .flex_none()
            .w(cpx(360.))
            .max_w(relative(0.6))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(head)
            .child(
                div()
                    .id("sc-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    // `.sc-col`: 12px 12px 8px, 6px apart.
                    .child(
                        div()
                            .pt(cpx(12.))
                            .px(cpx(12.))
                            .pb(cpx(8.))
                            .flex()
                            .flex_col()
                            .gap(cpx(6.))
                            .children(rows),
                    ),
            )
            .child(
                // `.sc-foot`: 4px 10px 10px.
                div()
                    .flex_none()
                    .pt(cpx(4.))
                    .px(cpx(10.))
                    .pb(cpx(10.))
                    .flex()
                    .flex_col()
                    .gap(cpx(8.))
                    .children(ask)
                    .children(error)
                    .when(!queued.is_empty(), |d| {
                        d.child(
                            div()
                                .id("sc-queued")
                                .max_h(cpx(120.))
                                .overflow_y_scroll()
                                .children(queued),
                        )
                    })
                    .child(
                        div()
                            .rounded(crate::tokens::r3())
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .p(cpx(8.))
                            .flex()
                            .flex_col()
                            .gap(cpx(6.))
                            // Esc in the box stops a turn; an image on the clipboard attaches.
                            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape" && this.thread.busy {
                                    this.stop(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                                if this.paste_image(cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .children(images)
                            .child(Textarea::new(&self.composer).appearance(false))
                            .child(div().flex().justify_end().child(send)),
                    ),
            );
        // `.sc-panel` fades in (`ui-fade-in`, `--ui-time` on `--ui-ease`).
        crate::motion::animate(
            panel,
            SharedString::from(format!("sc-in-{}", self.key)),
            180,
            crate::motion::ui_ease(),
            |el, t| el.opacity(t),
        )
    }
}

impl ChatView {
    pub(super) fn side_events(
        side: &Entity<SideChat>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(side, window, |this, _, e: &SideEvent, window, cx| match e {
            SideEvent::Close => {
                this.close_side(cx);
                this.composer.update(cx, |c, cx| c.focus(window, cx));
            }
            SideEvent::OpenFile(target, near) => cx.emit(ChatViewEvent::OpenFile {
                target: target.clone(),
                near: near.clone(),
            }),
            SideEvent::AddToChat(text) => {
                if let Some(q) = quote_of(text) {
                    this.x.quotes.push(q);
                    this.draft_changed(cx);
                }
                this.composer.update(cx, |c, cx| c.focus(window, cx));
                cx.notify();
            }
        })
    }

    /// `openSideChat`: the side chat with `question` (and the quote it asks about) sent in it;
    /// an empty question just opens it. One with an error starts again.
    pub(super) fn open_side(
        &mut self,
        question: &str,
        quote: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let broken = self
            .side
            .as_ref()
            .is_some_and(|(s, _)| s.read(cx).error.is_some());
        if broken {
            self.close_side(cx);
        }
        let message = match quote.and_then(quote_of) {
            Some(q) => with_quotes(&[q], question.trim()),
            None => question.trim().to_string(),
        };
        if self.side.is_none() {
            let seed = super::fork::seed(&self.thread.items, super::fork::SIDE_SEED_HEADER);
            let mut setup = self.setup.clone();
            setup.session_id = None;
            let key = side_pane_id(&self.pane_id);
            setup.env.insert("BEEKUMI_PANE".into(), key.clone());
            // The coordinator's own chat only (#282).
            setup.env.remove(beekumi_core::agent_tools::team::TEAM_ENV);
            let label = self.cli_label();
            let logo = cards::CardHost::card_cli(self, cx);
            let side =
                cx.new(|cx| SideChat::new(key, setup, logo, label.to_string(), seed, window, cx));
            let sub = Self::side_events(&side, window, cx);
            self.side = Some((side, sub));
        }
        if let Some((side, _)) = &self.side {
            if !message.is_empty() {
                side.update(cx, |s, cx| s.send(message, cx));
            }
            let f = side.read(cx).box_focus(cx);
            window.focus(&f, cx);
        }
        cx.emit(ChatViewEvent::SideOpened);
        cx.notify();
    }

    /// The side chat's shortcut: its box when open, else it opens.
    pub fn side_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.side {
            Some((side, _)) => {
                let f = side.read(cx).box_focus(cx);
                window.focus(&f, cx);
            }
            None => self.open_side("", None, window, cx),
        }
    }

    /// "Ask in side chat" on a selection: it opens, the selection a quote in its box.
    pub(super) fn ask_side_about(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_side("", None, window, cx);
        if let Some((side, _)) = &self.side {
            side.update(cx, |s, cx| s.quote(&text, window, cx));
        }
    }

    pub fn close_side(&mut self, cx: &mut Context<Self>) {
        if let Some((side, _)) = self.side.take() {
            side.update(cx, |s, _| s.end());
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{side_answers, side_command, side_pane_id};
    use beekumi_chat::ChatItem;

    #[test]
    fn a_start_sends_what_waits_but_not_what_a_stop_held() {
        let p = |id, held| super::Pending {
            id,
            text: String::new(),
            images: Vec::new(),
            held,
        };
        let mut q = vec![p(1, true), p(2, false), p(3, false)];
        let go: Vec<u64> = super::take_unheld(&mut q).iter().map(|p| p.id).collect();
        assert_eq!(go, [2, 3]);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, 1);
    }

    #[test]
    fn side_ids_fit() {
        assert_eq!(side_pane_id("p1"), "p1-side");
        assert_eq!(side_pane_id(&"x".repeat(80)).len(), 64);
    }

    #[test]
    fn side_and_btw_ask_on_the_side() {
        assert_eq!(side_command("/side why?"), Some(("why?".into(), None)));
        assert_eq!(side_command("/btw"), Some((String::new(), None)));
        assert_eq!(side_command("/sidebar"), None);
        assert_eq!(side_command("hello"), None);
        let (q, quote) = side_command("> the plan\n\n/side is it safe?").unwrap();
        assert_eq!(q, "is it safe?");
        assert_eq!(quote.as_deref(), Some("the plan"));
    }

    #[test]
    fn an_answer_is_its_parts_once() {
        let a = |id: &str, t: &str| ChatItem::Assistant {
            id: id.into(),
            text: t.into(),
            at: None,
        };
        let u = ChatItem::User {
            id: "u".into(),
            text: "q".into(),
            images: 0,
            thumbs: None,
            at: None,
        };
        let items = vec![
            u.clone(),
            a("a1", "one"),
            a("a2", "two"),
            u,
            a("a3", "three"),
        ];
        let done = side_answers(&items, false);
        assert_eq!(done.get("a2").map(String::as_str), Some("one\n\ntwo"));
        assert!(!done.contains_key("a1"));
        assert_eq!(done.get("a3").map(String::as_str), Some("three"));
        assert!(!side_answers(&items, true).contains_key("a3"));
    }
}
