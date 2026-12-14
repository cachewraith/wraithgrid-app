//! The message box's extras (`Composer.tsx`, `ReplyButton.tsx`, `QuestionCard.tsx`,
//! `ImageViewer.tsx`): Reply quotes from a selection in the chat (#164), earlier prompts on
//! ↑/↓ (#132), Claude's questions one at a time (#127), the pasted-image viewer (#163) and
//! "Send later" with this chat's queued messages (#77). The pure parts are the chat crate's
//! `compose` module.

use gpui_kit::base::TextSelection;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::{
    answer_of, at_edge, history_step, next_question, prompt_history, quote_of, split_recommended,
    HistoryNav, QuestionPick, Quote, QUOTES_MAX,
};
use wraithgrid_chat::present::format_duration;
use wraithgrid_chat::{ApprovalDecision, ChatAnswers, ChatItem, ChatQuestion};
use wraithgrid_schedule::SendLater;

use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;
use crate::page::Btn;

/// The frame the Reply bar is centered in: wider than the bar (~300px with Remember).
const REPLY_FRAME_W: f32 = 360.;

/// The middle of a selection's top edge, from where its drag went down and let go: halfway
/// across, half a 14px chat line (line height 1.65) above the higher of the two.
fn reply_anchor(from: Option<Point<Pixels>>, to: Point<Pixels>) -> Point<Pixels> {
    let from = from.unwrap_or(to);
    point((from.x + to.x) / 2., from.y.min(to.y) - px(12.))
}

/// Reply's shortcut (`SHORTCUT_HINT.reply`, `extras_key`).
fn reply_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘⇧R"
    } else {
        "Ctrl+Shift+R"
    }
}

/// A queued "send later" message of this chat, as the window describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub id: String,
    pub prompt: String,
    /// "at 14:00 · in 1h", "when home limit resets · in 2h".
    pub when: String,
}

#[derive(Default)]
pub(super) struct Extras {
    pub quotes: Vec<Quote>,
    /// The quote card shown in full.
    pub quote_open: Option<usize>,
    /// Sent quotes opened whole, by message id and place.
    pub sent_open: std::collections::HashSet<(String, usize)>,
    /// "Show in chat": the message a quote came from, marked for a moment.
    pub quote_hit: Option<(usize, std::time::Instant)>,
    pub history: HistoryNav,
    /// Where the Reply button shows (where the selection in the chat was let go), and the
    /// text it quotes: taken then, as pressing the button ends the selection.
    pub reply_at: Option<(Point<Pixels>, String)>,
    /// Where the press that may make a selection in the chat went down (the Reply bar is
    /// centered between it and where it let go).
    pub reply_from: Option<Point<Pixels>>,
    /// The images the viewer steps through (pasted ones, or a sent message's), and which.
    viewer: Option<(Vec<std::sync::Arc<Image>>, usize)>,
    later_menu: bool,
    later_at: Option<Entity<InputState>>,
    /// Why the "At a time…" field's time can't be used.
    later_error: Option<String>,
    pub queued: Vec<Queued>,
    /// ("When home's limit resets", "in 2h"), when the account's reset is known.
    reset: Option<(String, String)>,
    question: Option<Questions>,
    /// Attached files (paperclip or drop) other than images: sent as paths after the message.
    pub files: Vec<String>,
    /// Thinking blocks, handoff texts and tool cards opened, by item id.
    pub opened: std::collections::HashSet<String>,
    /// Reports handed in (a preview's, #74): label and text, sent after the message.
    pub notes: Vec<(String, String)>,
    /// The text the `/` menu was closed on with Esc (or a recalled prompt): no menu until
    /// it changes.
    pub dismissed: Option<String>,
    /// The pane folder's files for the `@` menu, as last listed.
    pub paths: std::sync::Arc<Vec<String>>,
    /// The reader scrolled up: new output no longer scrolls the thread.
    pub unstuck: bool,
    /// When answer text last grew (ms), for the working line.
    pub text_at: i64,
    /// The box's placeholder as last set.
    pub placeholder: String,
    /// Full access was clicked once; a second click switches.
    pub bypass_confirm: bool,
    /// Images sent from this view, full size, by message id; and saved thumbnails, decoded.
    pub sent: std::collections::HashMap<String, Vec<std::sync::Arc<Image>>>,
    pub thumbs: std::collections::HashMap<String, Vec<std::sync::Arc<Image>>>,
    /// The answer whose Copy shows a tick.
    pub copied: Option<String>,
    /// A running step's clock was drawn since the last tick; the 1s tick runs (#236).
    pub step_clock: bool,
    pub step_ticking: bool,
    /// Text views' widths as last laid out, by item, for code block heads (#242).
    pub md_widths: std::collections::HashMap<String, std::rc::Rc<std::cell::Cell<f32>>>,
}

impl Extras {
    /// Send later's menu or time field is open.
    pub fn later_open(&self) -> bool {
        self.later_menu || self.later_at.is_some()
    }

    pub fn close_later(&mut self) {
        self.later_menu = false;
        self.later_at = None;
        self.later_error = None;
    }

    /// The message to send or queue: quotes first (#164), then the text, then handed-in
    /// reports; quotes and reports are taken.
    /// What `take_message` would send for `typed` (quotes first), without taking anything.
    pub fn take_message_preview(&self, typed: &str) -> String {
        wraithgrid_chat::compose::with_quotes(&self.quotes, typed)
            .trim()
            .to_string()
    }

    pub fn take_message(&mut self, typed: &str) -> String {
        let body = std::iter::once(typed.to_string())
            .chain(self.notes.drain(..).map(|(_, t)| t))
            .filter(|t| !t.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let text = wraithgrid_chat::compose::with_quotes(&self.quotes, &body)
            .trim()
            .to_string();
        self.quotes.clear();
        self.quote_open = None;
        self.history = Default::default();
        text
    }
}

/// Claude's questions being answered (`QuestionCard`): which one, and what was picked.
struct Questions {
    req_id: String,
    questions: Vec<ChatQuestion>,
    at: usize,
    picks: Vec<QuestionPick>,
    other: Vec<Entity<InputState>>,
    /// Each question's option rows, focusable as `.cq-opt` buttons (↑↓, Space, the ring).
    rows: Vec<Vec<FocusHandle>>,
    /// The question whose row was last given the focus.
    shown_at: Option<usize>,
}

/// The message box this narrow or less: the pane is ≤520px (`@container pane`, the
/// footer's 20px sides off), and the question card goes narrow.
pub(super) const NARROW_CARD_BOX: f32 = 480.;

/// `hh:mm` of a time, local.
/// `.cc-file` (parts.css wins): no border, radius 8, `--fill`, 3px 4px 3px 8px, gap 5, 12px
/// `--mu`, at most 240px (the name ellipsized), an 11px icon, the full text as its tooltip and
/// an 18px round × (`--fa`; hover `--raise` with `--tx`). It pops in (`chat-pop-in`).
fn attach_chip(
    key: String,
    icon: &'static str,
    label: SharedString,
    tip: SharedString,
    remove: Stateful<Div>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let p = crate::page::pal(cx);
    let fa = crate::theme::faint(cx);
    let raise = theme.muted;
    let chip = div()
        .id(SharedString::from(format!("chip-{key}")))
        .flex()
        .items_center()
        .gap(px(5.))
        .max_w(px(240.))
        .pl(px(8.))
        .pr(px(4.))
        .py(px(3.))
        .rounded(px(8.))
        .bg(p.fill)
        .text_size(px(12.))
        .text_color(p.mu)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(super::ic::ic(icon, 11., p.mu))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
        .child(
            remove
                .flex_none()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(move |d| d.bg(raise))
                .child(super::ic::ic("Close", 11., fa)),
        );
    crate::motion::pop_in(chip, SharedString::from(format!("chip-in-{key}")), 250)
}

/// A quiet button on the box's row (`.cc-btn.attach/.later/.race/.mic`, parts.css wins): 30px,
/// radius 8 (`--ctl-r`), no border or fill, the icon in `--fa`; hover `--fill2`; disabled at
/// 0.35.
pub(super) fn box_btn(
    id: SharedString,
    label: &'static str,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let fill2 = crate::page::pal(cx).fill2;
    div()
        .id(id)
        .a11y_button(label)
        .flex_none()
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .when(enabled, |d| d.cursor_pointer().hover(move |d| d.bg(fill2)))
        .when(!enabled, |d| d.opacity(0.35))
}

fn hm(ms: i64) -> String {
    let d = wraithgrid_schedule::local_of(&chrono::Local, ms);
    format!(
        "{:02}:{:02}",
        chrono::Timelike::hour(&d),
        chrono::Timelike::minute(&d)
    )
}

impl ChatView {
    /// This chat's queued messages and its account's reset, from the window.
    pub fn set_later(
        &mut self,
        queued: Vec<Queued>,
        reset: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.x.queued != queued || self.x.reset != reset {
            self.x.queued = queued;
            self.x.reset = reset;
            cx.notify();
        }
    }

    /// Ctrl/⌘+Shift+R replies with the selection in the chat.
    pub(super) fn extras_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        if (m.control || m.platform) && m.shift && k.key.eq_ignore_ascii_case("r") {
            self.reply_from_selection(window, cx);
            return true;
        }
        // Esc hides the Reply bar (the selection stays).
        if k.key == "escape" && self.x.reply_at.is_some() {
            self.x.reply_at = None;
            cx.notify();
            return true;
        }
        false
    }

    /// ↑ from the first line or ↓ from the last walks the prompts sent before (#132); false
    /// leaves the key to the box.
    pub(super) fn history_key(
        &mut self,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.composer.read(cx);
        let text = state.value().to_string();
        let caret = state.cursor().min(text.len());
        if !at_edge(&text, caret, caret, up) {
            return false;
        }
        let list = prompt_history(self.thread.items.iter().filter_map(|i| match i {
            ChatItem::User { text, .. } => Some(text.as_str()),
            _ => None,
        }));
        let Some((nav, next)) = history_step(&list, &self.x.history, up, &text) else {
            return false;
        };
        self.x.history = nav;
        // A recalled `/command` doesn't open the menu: ↑/↓ keep going through history.
        self.x.dismissed = Some(next.clone());
        self.menu = None;
        self.set_box(next, None, window, cx);
        cx.notify();
        true
    }

    /// The selection in the chat becomes a quote above the box (`ReplyButton`).
    fn reply_from_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = match self.x.reply_at.take() {
            Some((_, text)) => text,
            None => TextSelection::selected_text(window, cx),
        };
        let Some(q) = quote_of(&selected) else {
            return cx.notify();
        };
        if self.x.quotes.len() < QUOTES_MAX {
            self.x.quotes.push(q);
            self.draft_changed(cx);
        }
        TextSelection::clear(window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// A selection made in the chat shows Reply where the mouse let go.
    pub(super) fn thread_mouse_up(
        &mut self,
        e: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = if TextSelection::has_selection(window, cx) {
            TextSelection::selected_text(window, cx)
        } else {
            String::new()
        };
        let at = reply_anchor(self.x.reply_from.take(), e.position);
        self.x.reply_at = (!text.trim().is_empty()).then_some((at, text));
        cx.notify();
    }

    /// The press that may start a selection in the chat.
    pub(super) fn thread_mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.button == MouseButton::Left {
            self.x.reply_from = Some(e.position);
            // The transcript takes the keys, as a clicked page does: the scroll keys (#235).
            // Something in it that takes the focus itself (a field) still does after.
            window.focus(&self.list_focus, cx);
        }
    }

    /// Select → Reply (`.chat-reply`): one bar, Reply, "Ask in side chat" and Remember behind
    /// hairlines, centered over the selection and 6px above it (#216).
    pub(super) fn reply_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.x.reply_at.as_ref()?.0;
        let theme = cx.theme().clone();
        let (line2, raise) = (theme.input, theme.muted);
        let pane = &self.pane_id;
        let half = |id: String, aria: &'static str, icon: &str, label: &'static str| {
            crate::motion::hover_fill(
                div()
                    .id(SharedString::from(id.clone()))
                    .a11y_button(aria)
                    .h_full()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                id,
                None,
                raise,
            )
            .child(super::ic::ic(icon, 12., theme.foreground))
            .child(label)
        };
        let reply = half(
            format!("reply-{pane}"),
            "Reply to the selected text",
            "Reply",
            "Reply",
        )
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(format!("Reply ({})", reply_hint()))
                .build(window, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| this.reply_from_selection(window, cx)));
        let side = half(
            format!("ask-side-{pane}"),
            "Ask about the selected text in a side chat",
            "SideChat",
            "Ask in side chat",
        )
        .border_l_1()
        .border_color(line2)
        .on_click(cx.listener(|this, _, window, cx| {
            let text = match this.x.reply_at.take() {
                Some((_, t)) => t,
                None => TextSelection::selected_text(window, cx),
            };
            TextSelection::clear(window, cx);
            this.ask_side_about(text, window, cx)
        }));
        let remember = half(
            format!("remember-sel-{pane}"),
            "Remember the selected text for this folder",
            "Bookmark",
            "Remember",
        )
        .border_l_1()
        .border_color(line2)
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(
                "Remember for this folder: new chats here start with it",
            )
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| {
            let text = match this.x.reply_at.take() {
                Some((_, t)) => t,
                None => TextSelection::selected_text(window, cx),
            };
            TextSelection::clear(window, cx);
            this.remember(&text, cx);
        }));
        let bar = div()
            .flex_none()
            .h(px(28.))
            .flex()
            .items_stretch()
            .rounded(px(8.))
            .border_1()
            .border_color(line2)
            .bg(theme.popover)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.25),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(12.5))
            .text_color(theme.foreground)
            .whitespace_nowrap()
            .child(reply)
            .child(side)
            .child(remember);
        // GPUI anchors by a corner, not the middle: a frame wider than the bar, centered on
        // the selection, with the bar in its middle (still snapped inside the window).
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .position(at - point(px(REPLY_FRAME_W / 2.), px(6.)))
                    .snap_to_window_with_margin(px(4.))
                    .child(
                        div()
                            .w(px(REPLY_FRAME_W))
                            .flex()
                            .justify_center()
                            // `chat-reply-in` 0.18s on the spring: a fade and 2px of rise
                            // (GPUI has no scale for elements).
                            .child(crate::motion::rise(
                                bar,
                                SharedString::from(format!("reply-in-{pane}")),
                                180,
                                2.,
                                crate::motion::spring(),
                            )),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Reports handed in, as chips with ×.
    pub(super) fn note_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.x.notes.is_empty() {
            return None;
        }
        let chips = self.x.notes.iter().enumerate().map(|(i, (label, text))| {
            let remove = div()
                .id(SharedString::from(format!("unnote-{i}")))
                .a11y_button(format!("Remove {label}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if i < this.x.notes.len() {
                        this.x.notes.remove(i);
                    }
                    cx.notify();
                }));
            attach_chip(
                format!("note-{i}-{label}"),
                "Globe",
                label.clone().into(),
                text.clone().into(),
                remove,
                cx,
            )
        });
        Some(
            div()
                .id(SharedString::from(format!("notes-{}", self.pane_id)))
                .role(Role::Group)
                .aria_label("Attached reports")
                .flex()
                .flex_wrap()
                .gap_1()
                .children(chips)
                .into_any_element(),
        )
    }

    pub(super) fn open_viewer(
        &mut self,
        images: Vec<std::sync::Arc<Image>>,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if i < images.len() {
            self.x.viewer = Some((images, i));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// ← → step through the pasted images, Esc closes the viewer.
    pub(super) fn viewer_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((images, at)) = &mut self.x.viewer else {
            return;
        };
        let n = images.len().max(1);
        match e.keystroke.key.as_str() {
            // The ends stop (no wrap), as in 2.16.
            "left" => *at = at.saturating_sub(1),
            "right" => *at = (*at + 1).min(n - 1),
            "escape" => {
                self.x.viewer = None;
                self.composer.update(cx, |c, cx| c.focus(window, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The full-window viewer over pasted or sent images (`ImageViewer`, `.chat-viewer`):
    /// black at 78% with 48px around the image (radius 6, a deep shadow), a 32px round Close
    /// at the top right, "Image N of M" at the foot only when there are several; it fades in
    /// (`chat-fade` 0.16s).
    pub(super) fn image_viewer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (images, at) = self.x.viewer.as_ref().filter(|(l, i)| *i < l.len())?;
        let (at, n) = (*at, images.len());
        let image = images[at].clone();
        let size = window.viewport_size();
        let label = if n > 1 {
            format!("Image {} of {n}", at + 1)
        } else {
            "Image".to_string()
        };
        let close = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.x.viewer = None;
            this.composer.update(cx, |c, cx| c.focus(window, cx));
            cx.notify();
        };
        let viewer = div()
            .id(SharedString::from(format!("viewer-{}", self.pane_id)))
            .a11y_dialog(label.clone())
            .occlude()
            .relative()
            .w(size.width)
            .h(size.height)
            .p(px(48.))
            .bg(hsla(0., 0., 0., 0.78))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |this, _, window, cx| close(this, window, cx)))
            .child(
                div()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., 0.5),
                        offset: point(px(0.), px(12.)),
                        blur_radius: px(48.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        img(image)
                            .max_w(size.width - px(96.))
                            .max_h(size.height - px(96.))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .child(
                div()
                    .id("viewer-close")
                    .a11y_button("Close image")
                    .absolute()
                    .top(px(14.))
                    .right(px(14.))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(hsla(0., 0., 1., 0.12))
                    .hover(|d| d.bg(hsla(0., 0., 1., 0.22)))
                    .cursor_pointer()
                    .child(super::ic::ic("Close", 16., white()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        close(this, window, cx)
                    })),
            )
            .when(n > 1, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(hsla(0., 0., 1., 0.75))
                        .child(label),
                )
            });
        Some(
            deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(crate::motion::fade_in(
                        viewer,
                        SharedString::from(format!("viewer-in-{}", self.pane_id)),
                        160,
                    )),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    /// The pending question set, when Claude asked one (an approval with questions); only
    /// while its turn runs, as nothing can answer it after.
    fn asked(&self) -> Option<(String, Vec<ChatQuestion>)> {
        if !self.thread.busy {
            return None;
        }
        self.thread.items.iter().rev().find_map(|i| match i {
            ChatItem::Tool(t) => t.approval.as_ref().and_then(|a| {
                (a.decided.is_none())
                    .then(|| a.questions.clone().map(|q| (a.req_id.clone(), q)))
                    .flatten()
            }),
            _ => None,
        })
    }

    fn answered(q: &Questions, cx: &App) -> Vec<bool> {
        q.questions
            .iter()
            .zip(&q.picks)
            .zip(&q.other)
            .map(|((x, p), o)| {
                let p = QuestionPick {
                    other: o.read(cx).value().to_string(),
                    ..p.clone()
                };
                !answer_of(x, &p).is_empty()
            })
            .collect()
    }

    fn answer_questions(&mut self, cx: &mut Context<Self>) {
        let Some(q) = self.x.question.take() else {
            return;
        };
        let answers: ChatAnswers = q
            .questions
            .iter()
            .zip(&q.picks)
            .zip(&q.other)
            .map(|((x, p), o)| {
                let p = QuestionPick {
                    other: o.read(cx).value().to_string(),
                    ..p.clone()
                };
                (x.question.clone(), answer_of(x, &p))
            })
            .collect();
        if let Some(session) = &self.session {
            session.approve(&q.req_id, ApprovalDecision::Allow, Some(answers));
        }
        cx.notify();
    }

    fn skip_questions(&mut self, cx: &mut Context<Self>) {
        if let Some(q) = self.x.question.take() {
            if let Some(session) = &self.session {
                session.approve(&q.req_id, ApprovalDecision::Deny, None);
            }
        }
        cx.notify();
    }

    fn pick(&mut self, label: String, cx: &mut Context<Self>) {
        let Some(q) = &mut self.x.question else {
            return;
        };
        let at = q.at;
        let multi = q.questions[at].multi_select;
        q.picks[at].toggle(&label, multi);
        let last = at + 1 == q.questions.len();
        if !multi && !last {
            let mut answered = Self::answered(q, cx);
            answered[at] = true;
            // A one-choice pick moves on after a moment, so the tick is seen first.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(350))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(q) = &mut this.x.question {
                        if q.at == at {
                            q.at = next_question(at, &answered);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Claude's questions, one at a time (`QuestionCard`): numbered options (keys 1…n), an
    /// answer of your own, Back / Next, then Answer (all at once) or Skip.
    pub(super) fn question_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some((req_id, questions)) = self.asked() else {
            self.x.question = None;
            return None;
        };
        if self.x.question.as_ref().is_none_or(|q| q.req_id != req_id) {
            let other = questions
                .iter()
                .map(|_| {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx).placeholder("Other: type your own answer")
                    });
                    cx.subscribe(&input, |this, input, e: &InputEvent, cx| {
                        let Some(q) = &mut this.x.question else {
                            return;
                        };
                        let Some(i) = q.other.iter().position(|o| *o == input) else {
                            return;
                        };
                        match e {
                            InputEvent::Focus => {
                                q.picks[i].other_on = true;
                                if !q.questions[i].multi_select {
                                    q.picks[i].labels.clear();
                                }
                            }
                            InputEvent::Change => q.picks[i].other_on = true,
                            _ => {}
                        }
                        cx.notify();
                    })
                    .detach();
                    input
                })
                .collect();
            self.x.question = Some(Questions {
                req_id,
                picks: vec![QuestionPick::default(); questions.len()],
                rows: questions
                    .iter()
                    .map(|x| x.options.iter().map(|_| cx.focus_handle()).collect())
                    .collect(),
                questions,
                at: 0,
                other,
                shown_at: None,
            });
        }
        // `.cq` (ui.css, parts.css): a soft raised sheet. On it `--fa` is `--fa-up` (40% faint,
        // 60% muted), `--line` the hairline, `--line2` the text at 13%.
        let p = crate::page::pal(cx);
        let fa = p.mu.opacity(0.888);
        let (line, line2) = (p.hair, p.tx.opacity(0.13));
        let (hover, sel) = (p.fill, p.fill2);
        let acct = cx.theme().link;
        let mono = crate::fonts::MONO;
        // `@container pane (max-width: 520px)`: the pane less the footer's 20px sides.
        let narrow = {
            let w = self.box_w.get();
            w > 0. && w <= NARROW_CARD_BOX
        };
        let name = self
            .current_choice()
            .map_or_else(|| self.setup.cli.clone(), |a| a.name.clone());
        let logo = crate::shell::provider_mark(&self.setup.cli, &name, 14., cx);
        let pane_focused = self.focus.contains_focused(window, cx);
        // Each question starts with its picked row (or the first) focused, so keys work at once;
        // a new card only takes the focus from its own pane.
        if let Some(q) = self.x.question.as_mut() {
            if q.shown_at != Some(q.at) {
                let first = q.shown_at.is_none();
                q.shown_at = Some(q.at);
                let at = q.at;
                let picked = q.questions[at]
                    .options
                    .iter()
                    .position(|o| q.picks[at].labels.contains(&o.label))
                    .unwrap_or(0);
                let target = q.rows[at]
                    .get(picked)
                    .cloned()
                    .unwrap_or_else(|| q.other[at].focus_handle(cx));
                if !first || pane_focused {
                    window.defer(cx, move |window, cx| window.focus(&target, cx));
                }
            }
        }
        let q = self.x.question.as_ref()?;
        let answered = Self::answered(q, cx);
        let ready = answered.iter().all(|a| *a);
        let at = q.at;
        let cur = &q.questions[at];
        let pick = &q.picks[at];
        let last = at + 1 == q.questions.len();
        let n = q.questions.len();
        // `.cq-k`: the number key; in the 22px grid column it fills the column's width.
        let key = move |k: usize, on: bool| {
            div()
                .flex_none()
                .w(px(22.))
                .h(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if on { line2 } else { line })
                .rounded(px(4.))
                .font_family(mono)
                .text_size(px(10.5))
                .text_color(if on { p.tx } else { fa })
                .child(k.to_string())
        };
        // `.cq-keys kbd`.
        let kbd = move || {
            div()
                .flex_none()
                .px(px(4.))
                .border_1()
                .border_color(line)
                .rounded(px(4.))
                .font_family(mono)
                .text_size(px(10.5))
        };
        let tabs = q.questions.iter().enumerate().map(|(i, x)| {
            let label = if x.header.is_empty() {
                format!("Question {}", i + 1)
            } else {
                x.header.clone()
            };
            let on = i == at;
            let did = answered[i] && !on;
            div()
                .id(SharedString::from(format!("cq-tab-{i}")))
                .role(Role::Tab)
                .aria_label(label.clone())
                .aria_selected(on)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .min_h(px(24.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .font_family(mono)
                .text_size(px(11.))
                .text_color(if on { p.tx } else { fa })
                .cursor_pointer()
                .when(on, |d| d.bg(sel))
                .when(!on && !did, |d| d.hover(move |s| s.text_color(p.tx)))
                .when(did, |d| d.child(super::ic::ic("Check", 14., p.ok)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(q) = &mut this.x.question {
                        q.at = i;
                    }
                    cx.notify();
                }))
        });
        let rows = q.rows[at].clone();
        let options = cur.options.iter().enumerate().map(|(k, o)| {
            let on = pick.labels.contains(&o.label);
            let (text, recommended) = split_recommended(&o.label);
            let label = o.label.clone();
            div()
                .id(SharedString::from(format!("cq-opt-{at}-{k}")))
                .a11y_toggle(label.clone(), on)
                .when_some(rows.get(k), |d, h| d.track_focus(h))
                .flex()
                .items_start()
                .gap(px(10.))
                // `padding: 10px 12px`, 2px of it the focus ring's (`outline-offset: -2px`).
                .px(px(10.))
                .py(px(8.))
                .border_2()
                .border_color(transparent_black())
                .focus_visible(move |s| s.border_color(acct))
                .rounded(px(9.))
                .text_color(p.tx)
                .cursor_pointer()
                .when(on, |d| d.bg(sel))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .child(key(k + 1, on).mt(px(1.)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(text.to_string())
                                .when(recommended, |d| {
                                    d.child(
                                        div()
                                            .ml(px(8.))
                                            .font_family(mono)
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(p.ok)
                                            .child("recommended"),
                                    )
                                }),
                        )
                        .when(!o.description.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(relative(1.55))
                                    .text_color(fa)
                                    .child(o.description.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .mt(px(3.))
                        .when(on, |d| d.child(super::ic::ic("Check", 14., p.tx))),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick(label.clone(), cx)))
        });
        let other = q.other[at].clone();
        let group = |keys: Vec<AnyElement>, word: &'static str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .children(keys)
                .child(div().ml(px(3.5)).child(word))
        };
        let hints = div()
            .flex_1()
            .min_w(px(0.))
            .overflow_hidden()
            .whitespace_nowrap()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(px(11.5))
            .text_color(fa)
            // Hidden, not gone: the buttons keep their place.
            .when(narrow, |d| d.invisible())
            .child(group(
                vec![
                    kbd().child("1").into_any_element(),
                    div().child("–").into_any_element(),
                    kbd()
                        .child((cur.options.len() + 1).to_string())
                        .into_any_element(),
                ],
                "pick",
            ))
            .child(group(
                vec![kbd().child("Enter").into_any_element()],
                if last { "answer" } else { "next" },
            ))
            .when(at > 0, |d| {
                d.child(group(
                    vec![kbd()
                        .px(px(2.))
                        .py(px(1.))
                        .flex()
                        .items_center()
                        .child(super::ic::ic("Back", 10., fa))
                        .into_any_element()],
                    "back",
                ))
            });
        let card = div()
            .id(SharedString::from(format!("cq-{}", self.pane_id)))
            .a11y_dialog("Claude asks")
            .w_full()
            .mb(px(8.))
            .pt(px(14.))
            .px(px(16.))
            .pb(px(12.))
            .rounded(px(14.))
            .bg(crate::motion::mix(p.bg, p.tx, 0.05))
            .flex()
            .flex_col()
            .text_size(px(13.5))
            .line_height(relative(1.5))
            .text_color(p.tx)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let Some(q) = &this.x.question else { return };
                let key = e.keystroke.key.as_str();
                let n_opts = q.questions[q.at].options.len();
                let typing = q.other[q.at].focus_handle(cx).is_focused(window);
                match key {
                    "escape" => this.skip_questions(cx),
                    "enter" => {
                        let answered = Self::answered(q, cx);
                        if q.at + 1 == q.questions.len() {
                            if answered.iter().all(|a| *a) {
                                this.answer_questions(cx);
                            }
                        } else if answered[q.at] {
                            if let Some(q) = &mut this.x.question {
                                q.at += 1;
                            }
                        }
                    }
                    _ if typing => return,
                    "left" => {
                        if let Some(q) = &mut this.x.question {
                            q.at = q.at.saturating_sub(1);
                        }
                    }
                    "right" => {
                        let can = Self::answered(q, cx)[q.at];
                        if let Some(q) = &mut this.x.question {
                            if can && q.at + 1 < q.questions.len() {
                                q.at += 1;
                            }
                        }
                    }
                    // ↑↓ move between the options and the Other field.
                    "up" | "down" => {
                        let mut all = q.rows[q.at].clone();
                        all.push(q.other[q.at].focus_handle(cx));
                        let i = all.iter().position(|h| h.is_focused(window));
                        let to = match (i, key) {
                            (None, _) => 0,
                            (Some(i), "up") => i.saturating_sub(1),
                            (Some(i), _) => (i + 1).min(all.len() - 1),
                        };
                        window.focus(&all[to], cx);
                    }
                    // Space presses the focused option, as on a button.
                    "space" => {
                        let at = q.at;
                        let Some(k) = q.rows[at].iter().position(|h| h.is_focused(window)) else {
                            return;
                        };
                        let label = q.questions[at].options[k].label.clone();
                        this.pick(label, cx);
                    }
                    k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
                        let d = (k.as_bytes()[0] - b'0') as usize;
                        if (1..=n_opts).contains(&d) {
                            let label = q.questions[q.at].options[d - 1].label.clone();
                            this.pick(label, cx);
                        } else if d == n_opts + 1 {
                            let input = q.other[q.at].clone();
                            input.update(cx, |i, cx| i.focus(window, cx));
                        } else {
                            return;
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                // `.cq-top`: who asks, and the questions as tabs at the right (under it when
                // the pane is narrow).
                div()
                    .mb(px(10.))
                    .min_w(px(0.))
                    .flex()
                    .map(|d| {
                        if narrow {
                            d.flex_col().items_start().gap(px(6.))
                        } else {
                            d.items_center().gap(px(14.))
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.5))
                            .text_color(p.mu)
                            .child(logo)
                            .child("Claude asks"),
                    )
                    .when(n > 1, |d| {
                        d.child(
                            div()
                                .id("cq-tabs")
                                .role(Role::TabList)
                                .aria_label("Questions")
                                .when(!narrow, |d| d.ml_auto())
                                .when(narrow, |d| d.max_w_full())
                                .min_w(px(0.))
                                .overflow_x_scroll()
                                .flex()
                                .gap(px(2.))
                                .children(tabs),
                        )
                    }),
            )
            .child(
                div()
                    .font_family(mono)
                    .text_size(px(11.))
                    .text_color(fa)
                    .child(format!(
                        "{}{}",
                        if n > 1 {
                            format!("{} of {n}", at + 1)
                        } else {
                            cur.header.clone()
                        },
                        if cur.multi_select { " · pick any" } else { "" }
                    )),
            )
            .child(
                div()
                    .mt(px(4.))
                    .mb(px(12.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.45))
                    .child(cur.question.clone()),
            )
            .child(
                div().flex().flex_col().gap(px(2.)).children(options).child(
                    // `.cq-other`: the next number, and an answer of your own.
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(6.))
                        .child(key(cur.options.len() + 1, false))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(crate::page::field(&other, false, false, cx)),
                        ),
                ),
            )
            .child(
                div()
                    .mt(px(12.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(line)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        crate::page::btn("cq-skip", "Skip", None, Btn::Ghost, false, true, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.skip_questions(cx))),
                    )
                    .child(hints)
                    .when(at > 0, |d| {
                        d.child(
                            crate::page::btn("cq-back", "Back", None, Btn::Plain, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(q) = &mut this.x.question {
                                        q.at = q.at.saturating_sub(1);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(if last {
                        crate::page::btn(
                            "cq-answer",
                            "Answer",
                            None,
                            Btn::Primary,
                            false,
                            ready,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ready {
                                this.answer_questions(cx)
                            }
                        }))
                    } else {
                        let can = answered[at];
                        crate::page::btn("cq-next", "Next", None, Btn::Primary, false, can, cx)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let (true, Some(q)) = (can, &mut this.x.question) {
                                    q.at += 1;
                                }
                                cx.notify();
                            }))
                    }),
            );
        // `chat-rise` 0.3s on the spring, once per question set.
        Some(crate::motion::rise(
            card,
            SharedString::from(format!("cq-rise-{}", q.req_id)),
            300,
            6.,
            crate::motion::spring(),
        ))
    }

    /// The text to queue: the box, with its quotes first; the box and quotes clear.
    fn take_for_later(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let typed = self.composer.read(cx).value().trim().to_string();
        if typed.is_empty() {
            return None;
        }
        let text = self.x.take_message(&typed);
        self.set_box(String::new(), None, window, cx);
        self.clear_draft();
        Some(text)
    }

    pub(super) fn queue(&mut self, when: SendLater, window: &mut Window, cx: &mut Context<Self>) {
        self.x.close_later();
        if let Some(text) = self.take_for_later(window, cx) {
            cx.emit(ChatViewEvent::Queue { text, when });
        }
        cx.notify();
    }

    /// The clock beside Send: "Send later", with its list above it. Nothing to queue while
    /// the box is empty.
    /// "Race this prompt" (`Composer.tsx`): only in a git folder (its branch is known).
    pub(super) fn race_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.meta.get(1)?;
        let enabled = !self.composer.read(cx).value().trim().is_empty();
        let fa = crate::theme::faint(cx);
        Some(
            // Nothing to race while the box is empty.
            box_btn(
                SharedString::from(format!("race-{}", self.pane_id)),
                "Race this prompt…",
                enabled,
                cx,
            )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(
                        "Race this prompt: send it to several agents, each on its own branch, and keep the best",
                    )
                    .build(window, cx)
                })
                .child(super::ic::ic("Race", 14., fa))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = this.composer.read(cx).value().trim().to_string();
                    if !enabled || text.is_empty() {
                        return;
                    }
                    cx.emit(ChatViewEvent::Race(text));
                }))
                .into_any_element(),
        )
    }

    pub(super) fn later_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let on = self.x.later_open();
        let enabled = on || !self.composer.read(cx).value().trim().is_empty();
        let list = self.later_panel(cx);
        let fa = crate::theme::faint(cx);
        // `.cc-btn.later.on`: `--sel` while its list is open.
        box_btn(
            SharedString::from(format!("later-{}", self.pane_id)),
            "Send later",
            enabled,
            cx,
        )
        .relative()
        .aria_expanded(on)
        .when(on, |d| d.bg(theme.selection))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Send later").build(window, cx)
        })
        .child(super::ic::ic(
            "Clock",
            14.,
            if on { theme.foreground } else { fa },
        ))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !enabled {
                return;
            }
            let was = this.x.later_open();
            this.close_popovers(cx);
            this.x.later_menu = !was;
            cx.notify();
        }))
        .children(list.map(|l| super::pickers::above(l, true)))
        .into_any_element()
    }

    /// Queues the box for the time in the "At a time…" field, or says why it can't.
    fn queue_at(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = input.read(cx).value().trim().to_string();
        match wraithgrid_schedule::parse_local(&chrono::Local, &at) {
            None => self.x.later_error = Some("Use a time like 2026-11-13T09:00.".into()),
            Some(t) if t <= wraithgrid_usage::now_ms() => {
                self.x.later_error = Some("Pick a time in the future.".into())
            }
            Some(_) if self.composer.read(cx).value().trim().is_empty() => {
                self.x.later_error = Some("Type the message first.".into())
            }
            Some(t) => self.queue(SendLater::At(t), window, cx),
        }
        cx.notify();
    }

    /// The menu of times, and the "At a time…" field in its place.
    fn later_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        if let Some(input) = &self.x.later_at {
            let input = input.clone();
            let ok = !self.composer.read(cx).value().trim().is_empty();
            return Some(
                super::pickers::pop_frame("later-at-pop", 320., cx)
                    .role(Role::Dialog)
                    .aria_label("Send at")
                    .gap_1()
                    .child(
                        div()
                            .px_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child("Send at")
                            .child(div().flex_1().child(Input::new(&input))),
                    )
                    .when_some(self.x.later_error.clone(), |d, e| {
                        d.child(div().px_1().text_xs().text_color(theme.danger).child(e))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("later-cancel")
                                    .a11y_button("Cancel")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme.secondary))
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.x.close_later();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("later-queue")
                                    .a11y_button("Queue")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.border)
                                    .when(ok, |d| {
                                        d.cursor_pointer().hover(|d| d.bg(theme.secondary))
                                    })
                                    .when(!ok, |d| d.opacity(0.5))
                                    .child("Queue")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.queue_at(&input, window, cx)
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if !self.x.later_menu {
            return None;
        }
        let now = wraithgrid_usage::now_ms();
        let tomorrow = {
            use chrono::{Duration, Local, NaiveTime};
            let day = Local::now().date_naive() + Duration::days(1);
            wraithgrid_schedule::local_ms(&Local, day.and_time(NaiveTime::from_hms_opt(9, 0, 0)?))
        };
        let row = |id: &'static str, label: String, hint: String| {
            div()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(format!("{label} {hint}"))
                .flex()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(theme.secondary))
                .child(div().flex_1().child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hint),
                )
        };
        Some(
            super::pickers::pop_frame("later-pop", 280., cx)
                .role(Role::Menu)
                .aria_label("Send later")
                .when_some(self.x.reset.clone(), |d, (label, hint)| {
                    d.child(row("later-reset", label, hint).on_click(
                        cx.listener(|this, _, window, cx| this.queue(SendLater::Reset, window, cx)),
                    ))
                    // `.cm-sep`: a `--hair` line, 5px 4px, under the reset row.
                    .child(
                        div()
                            .h(px(1.))
                            .mx(px(4.))
                            .my(px(5.))
                            .bg(crate::page::pal(cx).hair),
                    )
                })
                .child(
                    row("later-hour", "In 1 hour".into(), hm(now + 3_600_000)).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.queue(SendLater::At(now + 3_600_000), window, cx)
                        }),
                    ),
                )
                .child(
                    row("later-morning", "Tomorrow morning".into(), "09:00".into()).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.queue(SendLater::At(tomorrow), window, cx)
                        }),
                    ),
                )
                .child(
                    row("later-at", "At a time…".into(), String::new()).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.x.later_menu = false;
                            this.x.later_error = None;
                            let value =
                                wraithgrid_schedule::to_local(&chrono::Local, now + 3_600_000);
                            let input = cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder("2026-11-13T09:00")
                                    .default_value(value)
                            });
                            // Enter in the field queues.
                            cx.subscribe_in(
                                &input,
                                window,
                                |this, input, e: &InputEvent, window, cx| {
                                    if let InputEvent::PressEnter { .. } = e {
                                        this.queue_at(input, window, cx);
                                    }
                                },
                            )
                            .detach();
                            window.focus(&input.focus_handle(cx), cx);
                            this.x.later_at = Some(input);
                            cx.notify();
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    /// This chat's queued messages above the box: Cancel or Send now.
    pub(super) fn queued_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        self.x
            .queued
            .iter()
            .map(|j| {
                let (cancel, send) = (j.id.clone(), j.id.clone());
                let small = |id: String, label: &'static str| {
                    div()
                        .id(SharedString::from(id))
                        .a11y_button(label)
                        .px_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.secondary))
                        .child(label)
                };
                div()
                    .mx_2()
                    .mt_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(theme.secondary)
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(super::ic::ic("Clock", 14., theme.muted_foreground))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(j.prompt.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(j.when.clone()),
                    )
                    .child(
                        small(format!("qc-{}", j.id), "Cancel").on_click(cx.listener(
                            move |_, _, _, cx| cx.emit(ChatViewEvent::CancelQueued(cancel.clone())),
                        )),
                    )
                    .child(
                        small(format!("qs-{}", j.id), "Send now").on_click(cx.listener(
                            move |_, _, _, cx| cx.emit(ChatViewEvent::SendQueuedNow(send.clone())),
                        )),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl ChatView {
    pub(super) fn attach_button(&self, cx: &mut Context<Self>) -> AnyElement {
        box_btn(
            SharedString::from(format!("attach-{}", self.pane_id)),
            "Attach files",
            true,
            cx,
        )
        .child(super::ic::ic("Paperclip", 14., crate::theme::faint(cx)))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Attach files (or drop them here)")
                .build(window, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx)))
        .into_any_element()
    }

    /// The attached files as chips, each with ×.
    pub(super) fn file_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.x.files.is_empty() {
            return None;
        }
        let chips = self.x.files.iter().enumerate().map(|(i, f)| {
            let name = wraithgrid_core::paths::base_name(f);
            let path = f.clone();
            let remove = div()
                .id(SharedString::from(format!("unfile-{i}")))
                .a11y_button(format!("Remove {name}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.x.files.retain(|x| *x != path);
                    this.att.left_out = 0;
                    cx.notify();
                }));
            attach_chip(
                format!("file-{f}"),
                "File",
                name.to_string().into(),
                f.clone().into(),
                remove,
                cx,
            )
        });
        Some(
            div()
                .id(SharedString::from(format!("files-{}", self.pane_id)))
                .role(Role::Group)
                .aria_label("Attached files")
                .flex()
                .flex_wrap()
                // `.cc-files`: 6px apart.
                .gap(px(6.))
                // Twenty chips wrap, then scroll: the box stays on screen (#206).
                .max_h(px(64.))
                .overflow_y_scroll()
                .children(chips)
                .into_any_element(),
        )
    }
}

impl ChatView {
    /// "Thought process": closed by default, a click shows it all (`cthink`).
    pub(super) fn thinking(
        &self,
        ix: usize,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if text.trim().is_empty() {
            return div().into_any_element();
        }
        let fa = crate::theme::faint(cx);
        let theme = cx.theme();
        // Settings → Thinking: Open shows it open (a click folds it), else it starts folded.
        let open = self.x.opened.contains(id) != (super::prefs::get().thinking_view == "open");
        let key = id.to_string();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id(SharedString::from(format!("think-{id}")))
                    .role(Role::Button)
                    .aria_label("Thought process")
                    .aria_expanded(open)
                    // `.cthink`: 12.5px `--fa`.
                    .text_size(px(12.5))
                    .text_color(fa)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(super::ic::chevron(
                        format!("{}-thinkchev-{id}", self.pane_id),
                        open,
                        12.,
                        fa,
                    ))
                    .child("Thought process")
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&key, cx))),
            )
            .children({
                let border = theme.border;
                let fold = format!("{}-think-{id}", self.pane_id);
                let body = crate::motion::folding(fold.clone(), open)
                    .then(|| self.marked(ix, 0, text.to_string(), cx));
                crate::motion::reveal(fold, open, || {
                    // `.cthink-body`: 6px 0 4px 4px out, 12px in, a 2px `--line` bar, 1.55.
                    div()
                        .mt(px(2.))
                        .mb(px(4.))
                        .ml(px(4.))
                        .pl(px(12.))
                        .border_l_2()
                        .border_color(border)
                        .text_size(px(12.5))
                        .line_height(relative(1.55))
                        .text_color(fa)
                        .children(body)
                })
            })
            .into_any_element()
    }
}

impl ChatView {
    pub(super) fn toggle_opened(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.x.opened.remove(id) {
            self.x.opened.insert(id.to_string());
        }
        cx.notify();
    }

    /// A handoff from another CLI (#78): the divider, then "Handoff from X · N messages" that
    /// opens on what was carried over.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handoff(
        &self,
        id: &str,
        text: &str,
        messages: u64,
        from_cli: &str,
        to_cli: &str,
        divider: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.x.opened.contains(id);
        let from = wraithgrid_core::agent_cli::AgentCli::parse(from_cli)
            .map_or(from_cli, |c| c.spec().provider_label);
        let key = id.to_string();
        let line = div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().h(px(1.)).bg(theme.border))
            .when(!to_cli.is_empty(), |d| {
                d.child(crate::shell::provider_mark(to_cli, to_cli, 12., cx))
            })
            .child(format!(
                "{} · {messages} message{} carried over",
                if divider.is_empty() {
                    "continued"
                } else {
                    divider
                },
                if messages == 1 { "" } else { "s" }
            ))
            .child(div().flex_1().h(px(1.)).bg(theme.border));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(line)
            .when(!text.trim().is_empty(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("handoff-{id}")))
                        .role(Role::Button)
                        .aria_label(format!("Handoff from {from}"))
                        .aria_expanded(open)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(super::ic::chevron(
                            format!("{}-handchev-{id}", self.pane_id),
                            open,
                            12.,
                            theme.muted_foreground,
                        ))
                        .child(format!(
                            "Handoff from {from} · {messages} messages · {}",
                            if open { "hide" } else { "show" }
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&key, cx))),
                )
                .children({
                    let (border, mono) = (theme.border, crate::terminal::mono(cx));
                    let text = text.to_string();
                    crate::motion::reveal(format!("{}-hand-{id}", self.pane_id), open, || {
                        div()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .font_family(mono)
                            .child(text)
                    })
                })
            })
            .into_any_element()
    }
}

impl ChatView {
    /// Work the agent left running after its turn (`BackgroundTasks`, `.chat-bg`): a dashed
    /// green card with the slow ring; it reports back when done.
    pub(super) fn background_tasks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tasks = &self.thread.background;
        if tasks.is_empty() {
            return None;
        }
        let p = crate::page::pal(cx);
        let now = wraithgrid_usage::now_ms();
        let title = if tasks.len() == 1 {
            "Running in background".to_string()
        } else {
            format!("{} running in background", tasks.len())
        };
        // `color-mix(in srgb, var(--ok) 45%, var(--line))`, `--line` being the hairline.
        let edge = {
            let (a, b) = (Rgba::from(p.ok), Rgba::from(p.hair));
            let (wa, wb) = (0.45 * a.a, 0.55 * b.a);
            let alpha = wa + wb;
            let c = |x: f32, y: f32| (x * wa + y * wb) / alpha.max(1e-6);
            Hsla::from(Rgba {
                r: c(a.r, b.r),
                g: c(a.g, b.g),
                b: c(a.b, b.b),
                a: alpha,
            })
        };
        let tabular = FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
        let card = div()
            .id(SharedString::from(format!("bg-{}", self.pane_id)))
            .role(Role::Status)
            .aria_label(title.clone())
            .my(px(6.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_dashed()
            .border_color(edge)
            .bg(p.ok.opacity(0.05))
            .flex()
            .flex_col()
            .text_size(px(12.5))
            .child(
                // `.cb-head`: the ring, the count, and the hint at the right.
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(p.tx)
                    .child(crate::page::spinner_bg(
                        SharedString::from(format!("bg-spin-{}", self.pane_id)),
                        11.,
                        p.ok,
                    ))
                    .child(title)
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(11.5))
                            .text_color(p.fa)
                            .child("it reports back when done"),
                    ),
            )
            .children(tasks.iter().map(|t| {
                let label = t.label.clone();
                div()
                    .mt(px(6.))
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // `.cb-kind`: a mono mark, `$` shell, `◇` agent, `•` other.
                    .child(
                        div()
                            .w(px(11.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .font_family(crate::fonts::MONO)
                            .text_color(p.fa)
                            .child(match t.kind {
                                wraithgrid_chat::BackgroundKind::Shell => "$",
                                wraithgrid_chat::BackgroundKind::Agent => "◇",
                                wraithgrid_chat::BackgroundKind::Other => "•",
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("bg-task-{}", t.id)))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(p.mu)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(label.clone())
                                    .build(window, cx)
                            })
                            .child(t.label.clone()),
                    )
                    // `.cw-time`.
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.5))
                            .text_color(p.fa)
                            .font_features(tabular.clone())
                            .child(format_duration((now - t.since).max(0) as f64)),
                    )
            }));
        // `chat-fade` 0.3s ease-out as it appears.
        Some(crate::motion::fade_in(
            card,
            SharedString::from(format!("bg-in-{}", self.pane_id)),
            300,
        ))
    }
}
