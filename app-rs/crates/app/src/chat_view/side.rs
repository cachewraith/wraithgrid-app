//! A side chat (#196, `SideChat.tsx` + the store's `openSideChat`): a temporary chat docked on
//! the right of a chat pane, with the pane's account, CLI, model and folder, seeded with the
//! conversation so far. Its own short transcript and box; each answer can go into the main
//! chat's box as a quote (Add to chat). Closing it ends its session; it is never saved.

use std::collections::HashMap;

use futures::StreamExt as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::split_quotes;
use wraithgrid_chat::{
    chat_adapter_for, now_ms, ApprovalDecision, ArgsOptions, ChatEvent, ChatItem, ChatLaunch,
    ChatSession, ChatThread, ItemLevel,
};

use super::fork::with_seed;
use super::{ChatSetup, ChatView, ChatViewEvent};
use crate::a11y::A11y as _;
use wraithgrid_chat::compose::{quote_of, with_quotes};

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
}

pub struct SideChat {
    setup: ChatSetup,
    thread: ChatThread,
    session: Option<ChatSession>,
    seed: Option<String>,
    composer: Entity<TextareaState>,
    markdown: HashMap<String, Entity<TextViewState>>,
    error: Option<String>,
    /// Messages typed before its CLI was up.
    pending: Vec<String>,
    scroll: ScrollHandle,
    _events: Option<Task<()>>,
    _sub: Subscription,
}

impl EventEmitter<SideEvent> for SideChat {}

impl SideChat {
    pub fn new(
        setup: ChatSetup,
        cli_label: String,
        seed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(format!("Ask {cli_label} on the side…"))
                .submit_on_enter(true)
                .auto_grow(1, 6)
        });
        let sub = cx.subscribe_in(&composer, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = e {
                let text = this.composer.read(cx).value().trim().to_string();
                if !text.is_empty() {
                    this.composer
                        .update(cx, |c, cx| c.set_value("", window, cx));
                    this.send(text, cx);
                }
            }
        });
        window.focus(&composer.focus_handle(cx), cx);
        let mut side = SideChat {
            setup,
            thread: ChatThread::new(),
            session: None,
            seed: (!seed.is_empty()).then_some(seed),
            composer,
            markdown: HashMap::new(),
            error: None,
            pending: Vec::new(),
            scroll: ScrollHandle::new(),
            _events: None,
            _sub: sub,
        };
        side.start(cx);
        side
    }

    /// Its CLI, as the chat's own starts but on a fresh session.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        match self.launch(cx) {
            Ok(()) => {
                for text in std::mem::take(&mut self.pending) {
                    self.send(text, cx);
                }
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn launch(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let s = &self.setup;
        let adapter = chat_adapter_for(&s.cli)
            .ok_or_else(|| format!("Side chats aren't ported for {} yet.", s.cli))?;
        let program = s
            .program
            .clone()
            .ok_or_else(|| format!("{} was not found on PATH. Set its path in Settings.", s.cli))?;
        let mut launch = ChatLaunch::new(program, s.cwd.clone());
        if let Some(cli) = wraithgrid_core::agent_cli::AgentCli::parse(&s.cli) {
            launch.args = wraithgrid_core::agent_cli::with_project_doc_args(cli, &[]);
        }
        launch.env = s.env.clone();
        launch.config_dir = s.config_dir.clone();
        launch.options = ArgsOptions {
            session_id: None,
            continue_last: false,
            model: s.model.clone(),
            effort: s.effort.clone(),
            mode: s.mode,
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
            self.error = Some("The side chat stopped.".into());
        }
        // Follows the end only while the reader is within 40px of it (`SideChat.tsx` stick).
        let max = f32::from(self.scroll.max_offset().y);
        let at = -f32::from(self.scroll.offset().y);
        let stuck = max - at <= 40.;
        self.thread.update(e, now_ms());
        if stuck {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// Asks in it (`sideChatSend`): queued until its CLI is up; the first carries the seed.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            self.pending.push(text);
            return cx.notify();
        };
        let wire = match self.seed.take() {
            Some(seed) => with_seed(&seed, &text),
            None => text.clone(),
        };
        if !session.send(&wire, &[], &[]) {
            self.thread
                .add_notice(ItemLevel::Error, "The message is too long to send.");
        } else {
            self.thread.add_user_message(&text, 0, now_ms());
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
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
        if let Some(s) = self.session.take() {
            s.stop();
        }
    }

    fn approve(&mut self, req: String, d: ApprovalDecision, cx: &mut Context<Self>) {
        if let Some(s) = &self.session {
            s.approve(&req, d, None);
        }
        cx.notify();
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
}

impl Drop for SideChat {
    fn drop(&mut self) {
        self.end();
    }
}

impl Render for SideChat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.thread.busy;
        let items = self.thread.items.clone();
        let answers = side_answers(&items, busy);
        let streaming = match items.last() {
            Some(ChatItem::Assistant { id, .. }) if busy => Some(id.clone()),
            _ => None,
        };
        let pending = self
            .thread
            .pending_approval()
            .filter(|_| busy)
            .and_then(|t| {
                t.approval
                    .as_ref()
                    .map(|a| (t.name.clone(), t.subtitle.clone(), a.req_id.clone()))
            });
        let mu = theme.muted_foreground;
        let fa = crate::theme::faint(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if items.is_empty() && !busy {
            rows.push(
                div()
                    // `.sc-empty`: 12.5px at 1.5, `--fa`.
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(fa)
                    .child("Ask about this conversation without adding to it. Add to chat puts an answer in your message as a quote.")
                    .into_any_element(),
            );
        }
        for it in &items {
            match it {
                ChatItem::User { text, .. } => {
                    let (quotes, rest) = split_quotes(text);
                    rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .children(quotes.into_iter().map(|q| {
                                div()
                                    .w_full()
                                    .pl(px(8.))
                                    .border_l_1()
                                    .border_color(theme.input)
                                    .text_size(px(12.))
                                    .text_color(mu)
                                    .line_clamp(2)
                                    .child(q)
                            }))
                            .when(!rest.trim().is_empty(), |d| {
                                d.child(
                                    div()
                                        .max_w_full()
                                        .px(px(12.))
                                        .py(px(7.))
                                        .rounded(px(12.))
                                        .bg(cx.global::<crate::theme::ChatColors>().user_bubble)
                                        .text_size(px(13.5))
                                        .child(rest.clone()),
                                )
                            })
                            .into_any_element(),
                    );
                }
                ChatItem::Assistant { id, text, .. } => {
                    let state = self.markdown(id, text, cx);
                    let whole = answers.get(id).cloned();
                    let live = streaming.as_deref() == Some(id.as_str());
                    rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(px(13.5))
                            .line_height(relative(1.6))
                            .child(
                                super::ic::md(TextView::new(&state), text, cx).selectable(true),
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
                                                .a11y_button("Copy answer")
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .text_color(mu)
                                                .cursor_pointer()
                                                .hover(|d| d.bg(theme.secondary))
                                                .child("Copy")
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("sc-add-{id}")))
                                                .a11y_button("Add to chat")
                                                .h(px(22.))
                                                .px(px(8.))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .rounded(px(6.))
                                                .text_xs()
                                                .text_color(mu)
                                                .cursor_pointer()
                                                .hover(|d| d.bg(theme.secondary).text_color(theme.foreground))
                                                .tooltip(|window, cx| {
                                                    gpui_kit::component::tooltip::Tooltip::new(
                                                        "Put this answer in the main chat's message box as a quote",
                                                    )
                                                    .build(window, cx)
                                                })
                                                .child(super::ic::ic("Quote", 11., mu))
                                                .child("Add to chat")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(SideEvent::AddToChat(whole.clone()))
                                                })),
                                        ),
                                )
                            })
                            .into_any_element(),
                    );
                }
                ChatItem::Tool(t) => rows.push(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(px(12.5))
                        .text_color(mu)
                        .child(div().flex_none().child(t.name.clone()))
                        .child(div().min_w_0().truncate().child(t.subtitle.clone()))
                        .into_any_element(),
                ),
                ChatItem::Notice { level, text, .. } if *level != ItemLevel::Divider => rows.push(
                    div()
                        .text_size(px(12.5))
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
                        .text_size(px(12.5))
                        .text_color(theme.danger)
                        .child(e.clone())
                        .into_any_element(),
                ),
                _ => {}
            }
        }
        if busy && pending.is_none() && streaming.is_none() {
            rows.push(
                div()
                    .text_size(px(13.))
                    .text_color(mu)
                    .child(
                        if matches!(
                            items.last(),
                            Some(ChatItem::Tool(_) | ChatItem::Assistant { .. })
                        ) {
                            "Working…"
                        } else {
                            "Thinking…"
                        },
                    )
                    .into_any_element(),
            );
        }
        // `.sc-head`: 34px, 0 6px 0 12px, gap 7, 12.5px `--mu`; the title `--tx` semibold, the
        // note `--fa`; Close as `.md-copy` (24px, radius 6, `--fa`).
        let head = div()
            .flex_none()
            .h(px(34.))
            .pl(px(12.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(7.))
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(12.5))
            .text_color(mu)
            .child(super::ic::ic("SideChat", 14., mu))
            .child(
                div()
                    .text_color(theme.foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Side chat"),
            )
            .child(div().text_color(fa).child("Not saved"))
            .child(div().flex_1())
            .child(
                div()
                    .id("sc-close")
                    .a11y_button("Close side chat")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.secondary))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "Close the side chat (ends its session)",
                        )
                        .build(window, cx)
                    })
                    .child(super::ic::ic("Close", 14., fa))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SideEvent::Close))),
            );
        let approval = pending.map(|(name, sub, req)| {
            let (allow, deny) = (req.clone(), req);
            div()
                .p(px(10.))
                .rounded(px(10.))
                .border_1()
                .border_color(theme.warning.opacity(0.55))
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(px(13.))
                .child(format!("{name} {sub}"))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("sc-allow")
                                .a11y_button("Allow")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(theme.primary)
                                .text_color(theme.primary_foreground)
                                .cursor_pointer()
                                .child("Allow")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.approve(allow.clone(), ApprovalDecision::Allow, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("sc-deny")
                                .a11y_button("Deny")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .cursor_pointer()
                                .hover(|d| d.bg(theme.secondary))
                                .child("Deny")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.approve(deny.clone(), ApprovalDecision::Deny, cx)
                                })),
                        ),
                )
        });
        let error = self.error.clone().map(|e| {
            div()
                .p(px(8.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap_2()
                .bg(theme.danger.opacity(0.08))
                .text_size(px(12.5))
                .text_color(theme.danger)
                .child(div().flex_1().child(e))
                .child(
                    div()
                        .id("sc-again")
                        .a11y_button("Start again")
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.foreground)
                        .cursor_pointer()
                        .child("Start again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.thread = ChatThread::new();
                            this.start(cx)
                        })),
                )
        });
        div()
            .id("sc-panel")
            .role(Role::Complementary)
            .aria_label("Side chat")
            .flex_none()
            .w(px(360.))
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
                            .pt(px(12.))
                            .px(px(12.))
                            .pb(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(rows),
                    ),
            )
            .child(
                // `.sc-foot`: 4px 10px 10px.
                div()
                    .flex_none()
                    .pt(px(4.))
                    .px(px(10.))
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(approval)
                    .children(error)
                    .child(
                        div()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .p(px(8.))
                            .child(Textarea::new(&self.composer).appearance(false)),
                    ),
            )
    }
}

impl ChatView {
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
            setup
                .env
                .insert("WRAITHGRID_PANE".into(), side_pane_id(&self.pane_id));
            let label = self.cli_label();
            let side = cx.new(|cx| SideChat::new(setup, label.to_string(), seed, window, cx));
            let sub = cx.subscribe_in(
                &side,
                window,
                |this, _, e: &SideEvent, window, cx| match e {
                    SideEvent::Close => {
                        this.close_side(cx);
                        this.composer.update(cx, |c, cx| c.focus(window, cx));
                    }
                    SideEvent::AddToChat(text) => {
                        if let Some(q) = quote_of(text) {
                            this.x.quotes.push(q);
                            this.draft_changed(cx);
                        }
                        this.composer.update(cx, |c, cx| c.focus(window, cx));
                        cx.notify();
                    }
                },
            );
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
    use wraithgrid_chat::ChatItem;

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
