//! The message box's extras (`Composer.tsx`, `ReplyButton.tsx`, `ImageViewer.tsx`): Reply
//! quotes from a selection in the chat (#164), earlier prompts on ↑/↓ (#132), the
//! pasted-image viewer (#163) and "Send later" with this chat's queued messages (#77).
//! Claude's questions are the shared cards' (`cards.rs`). The pure parts are the chat
//! crate's `compose` module.

use crate::tokens::cpx;
use gpui_kit::base::TextSelection;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::{
    at_edge, history_step, prompt_history, quote_of, HistoryNav, Quote, QUOTES_MAX,
};
use wraithgrid_chat::present::format_duration;
use wraithgrid_chat::ChatItem;
use wraithgrid_i18n::{t, tn};
use wraithgrid_schedule::SendLater;

use super::cards::CardHost as _;
use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;

/// The frame the Reply bar is centered in: wider than the bar (~300px with Remember).
const REPLY_FRAME_W: f32 = 360.;

/// The middle of a selection's top edge, from where its drag went down and let go: halfway
/// across, half a 14px chat line (line height 1.65) above the higher of the two.
fn reply_anchor(from: Option<Point<Pixels>>, to: Point<Pixels>) -> Point<Pixels> {
    let from = from.unwrap_or(to);
    point((from.x + to.x) / 2., from.y.min(to.y) - cpx(12.))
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
    /// Saved prompts, Send later and Race are out beside their button.
    pub more: bool,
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
    /// Attached files (paperclip or drop) other than images: sent as paths after the message.
    pub files: Vec<String>,
    /// Reports handed in (a preview's, #74): label and text, sent after the message.
    pub notes: Vec<(String, String)>,
    /// The one of them that is open, to read all of it.
    pub note_open: Option<usize>,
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
    /// What the shared cards keep (`cards.rs`): opened rows, Copy ticks, step clocks, Claude's
    /// questions, text view widths.
    pub cards: super::cards::CardState,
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
        self.note_open = None;
        self.history = Default::default();
        text
    }
}

/// The message box this narrow or less: the pane is ≤520px (`@container pane`, the
/// footer's 20px sides off), and the question card goes narrow.
pub(super) const NARROW_CARD_BOX: f32 = 480.;
/// The message box this narrow or less: the choices have a row to themselves, over the buttons.
pub(super) const TIGHT_BOX: f32 = 300.;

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
        .gap(cpx(5.))
        .max_w(cpx(240.))
        .pl(cpx(8.))
        .pr(cpx(4.))
        .py(cpx(3.))
        .rounded(crate::tokens::r2())
        .bg(p.fill)
        .text_size(cpx(12.))
        .text_color(p.mu)
        .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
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
                .size(cpx(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|d| d.bg(raise))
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
    crate::page::icon_shape(id, label, None, crate::tokens::CTL, enabled, cx)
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
                    .px(cpx(10.))
                    .flex()
                    .items_center()
                    .gap(cpx(5.))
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
            t!("Reply to the selected text"),
            "Reply",
            t!("Reply"),
        )
        .tooltip(|window, cx| {
            crate::tooltip::tip(t!("Reply ({reply_hint})", reply_hint = reply_hint()))
                .build(window, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| this.reply_from_selection(window, cx)));
        let side = half(
            format!("ask-side-{pane}"),
            t!("Ask about the selected text in a side chat"),
            "SideChat",
            t!("Ask in side chat"),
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
            t!("Remember the selected text for this folder"),
            "Bookmark",
            t!("Remember"),
        )
        .border_l_1()
        .border_color(line2)
        .tooltip(|window, cx| {
            crate::tooltip::tip(t!("Remember for this folder: new chats here start with it"))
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
            .h(cpx(28.))
            .flex()
            .items_stretch()
            .rounded(crate::tokens::r2())
            .border_1()
            .border_color(line2)
            .bg(theme.popover)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.25),
                offset: point(px(0.), cpx(4.)),
                blur_radius: cpx(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(cpx(13.))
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
                    .position(at - point(px(REPLY_FRAME_W / 2.), cpx(6.)))
                    .snap_to_window_with_margin(cpx(4.))
                    .child(
                        div()
                            .w(cpx(REPLY_FRAME_W))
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
                .a11y_button(t!("Remove {label}", label = label))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if i < this.x.notes.len() {
                        this.x.notes.remove(i);
                    }
                    this.x.note_open = None;
                    cx.notify();
                }));
            let chip = attach_chip(
                format!("note-{i}-{label}"),
                "Quote",
                label.clone().into(),
                // Open, all of it is below the chip.
                (if self.x.note_open == Some(i) {
                    label
                } else {
                    text
                })
                .clone()
                .into(),
                remove,
                cx,
            );
            div()
                .id(SharedString::from(format!("note-open-{i}")))
                .a11y_button(label.clone())
                .aria_expanded(self.x.note_open == Some(i))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.x.note_open = (this.x.note_open != Some(i)).then_some(i);
                    cx.notify();
                }))
                .child(chip)
        });
        let open = self.x.note_open.and_then(|i| self.x.notes.get(i));
        let open = open.map(|(_, text)| {
            div()
                .id("note-text")
                .w_full()
                .max_h(cpx(220.))
                .overflow_y_scroll()
                .py(cpx(6.))
                .px(cpx(8.))
                .rounded(crate::tokens::r2())
                .bg(crate::page::pal(cx).fill)
                .text_size(cpx(12.))
                .line_height(relative(1.5))
                .text_color(crate::page::pal(cx).mu)
                .child(text.clone())
        });
        Some(
            div()
                .id(SharedString::from(format!("notes-{}", self.pane_id)))
                .role(Role::Group)
                .aria_label(t!("Attached reports"))
                .flex()
                .flex_wrap()
                .gap_1()
                .children(chips)
                .children(open)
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
            t!("Image {at} of {n}", at = at + 1, n = n)
        } else {
            t!("Image").to_string()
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
            .p(cpx(48.))
            .bg(hsla(0., 0., 0., 0.78))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| close(this, window, cx)))
            .child(
                div()
                    .rounded(crate::tokens::r2())
                    .overflow_hidden()
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., 0.5),
                        offset: point(px(0.), cpx(12.)),
                        blur_radius: cpx(48.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        img(image)
                            .max_w(size.width - cpx(96.))
                            .max_h(size.height - cpx(96.))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .child(
                div()
                    .id("viewer-close")
                    .a11y_button(t!("Close image"))
                    .absolute()
                    .top(cpx(14.))
                    .right(cpx(14.))
                    .size(cpx(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(hsla(0., 0., 1., 0.12))
                    .child(crate::motion::glow(
                        None,
                        hsla(0., 0., 1., 0.22),
                        cpx(9999.),
                    ))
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
                        .bottom(cpx(16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .text_size(cpx(12.))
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

    /// Saved prompts, Send later and Race behind one button, so the box shows what every
    /// message needs. They stay out while one of their lists is open.
    pub(super) fn more_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let open = self.x.more || self.saved_menu || self.x.later_open();
        let key = SharedString::from(format!("box-more-{}", self.pane_id));
        let mut out: Vec<AnyElement> = vec![];
        if open {
            let list = [
                Some(self.saved_button(cx)),
                Some(self.later_button(cx)),
                self.race_button(cx),
            ];
            out.push(
                crate::motion::animate(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(list.into_iter().flatten()),
                    key.clone(),
                    140,
                    crate::motion::ui_ease(),
                    |d, t| d.opacity(t).left(cpx(8. * (1. - t))),
                )
                .into_any_element(),
            );
        }
        let (tx, fa) = (cx.theme().foreground, crate::theme::faint(cx));
        out.push(
            box_btn(key, t!("More for this message"), true, cx)
                .aria_expanded(open)
                .when(open, |d| d.bg(tx.opacity(crate::tokens::FILL)))
                .tooltip(|window, cx| {
                    crate::tooltip::tip(t!("Saved prompts, send later, race")).build(window, cx)
                })
                .child(super::ic::ic("More", 16., if open { tx } else { fa }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.close_popovers(cx);
                    this.x.more = !open;
                    cx.notify();
                }))
                .into_any_element(),
        );
        out
    }

    /// "Race this prompt" (`Composer.tsx`): only in a git folder (its branch is known).
    pub(super) fn race_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.meta.get(1)?;
        let enabled = !self.composer.read(cx).value().trim().is_empty();
        let fa = crate::theme::faint(cx);
        Some(
            // Nothing to race while the box is empty.
            box_btn(
                SharedString::from(format!("race-{}", self.pane_id)),
                t!("Race this prompt…"),
                enabled,
                cx,
            )
                .tooltip(|window, cx| {
                    crate::tooltip::tip(
                        t!("Race this prompt: send it to several agents, each on its own branch, and keep the best"),
                    )
                    .build(window, cx)
                })
                .child(super::ic::ic("Race", 16., fa))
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

    /// The clock beside Send: "Send later", with its list above it. Nothing to queue while
    /// the box is empty.
    pub(super) fn later_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let on = self.x.later_open();
        let enabled = on || !self.composer.read(cx).value().trim().is_empty();
        let at = self.chip_place(260., 420.);
        let list = self.later_panel(cx);
        let fa = crate::theme::faint(cx);
        // `.cc-btn.later.on`: `--sel` while its list is open.
        box_btn(
            SharedString::from(format!("later-{}", self.pane_id)),
            t!("Send later"),
            enabled,
            cx,
        )
        .relative()
        .aria_expanded(on)
        .when(on, |d| d.bg(theme.selection))
        .tooltip(|window, cx| crate::tooltip::tip(t!("Send later")).build(window, cx))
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
        .when(on, |d| d.child(self.geo.measure(super::place::Part::Chip)))
        .children(list.map(|l| {
            let l = div().max_h(px(at.0.max_h)).flex().flex_col().child(l);
            super::pickers::pop_at(l, true, at)
        }))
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
            None => self.x.later_error = Some(t!("Use a time like 2026-11-13T09:00.").into()),
            Some(t) if t <= wraithgrid_usage::now_ms() => {
                self.x.later_error = Some(t!("Pick a time in the future.").into())
            }
            Some(_) if self.composer.read(cx).value().trim().is_empty() => {
                self.x.later_error = Some(t!("Type the message first.").into())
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
                    .aria_label(t!("Send at"))
                    .gap_1()
                    .child(
                        div()
                            .px_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(t!("Send at"))
                            .child(
                                div()
                                    .flex_1()
                                    .child(crate::page::soft(Input::new(&input), cx)),
                            ),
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
                                    .a11y_button(t!("Cancel"))
                                    .px_2()
                                    .py_1()
                                    .rounded(crate::tokens::r2())
                                    .cursor_pointer()
                                    .child(crate::motion::glow(
                                        None,
                                        theme.secondary,
                                        crate::tokens::r2(),
                                    ))
                                    .child(t!("Cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.x.close_later();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("later-queue")
                                    .a11y_button(t!("Queue"))
                                    .px_2()
                                    .py_1()
                                    .rounded(crate::tokens::r2())
                                    .border_1()
                                    .border_color(theme.border)
                                    .when(ok, |d| {
                                        d.cursor_pointer().child(crate::motion::glow(
                                            None,
                                            theme.secondary,
                                            rems(0.375),
                                        ))
                                    })
                                    .when(!ok, |d| d.opacity(0.5))
                                    .child(t!("Queue"))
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
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.secondary,
                    crate::tokens::r2(),
                ))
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
                .aria_label(t!("Send later"))
                .when_some(self.x.reset.clone(), |d, (label, hint)| {
                    d.child(row("later-reset", label, hint).on_click(
                        cx.listener(|this, _, window, cx| this.queue(SendLater::Reset, window, cx)),
                    ))
                    // `.cm-sep`: a `--hair` line, 5px 4px, under the reset row.
                    .child(
                        div()
                            .h(px(1.))
                            .mx(cpx(4.))
                            .my(cpx(5.))
                            .bg(crate::page::pal(cx).hair),
                    )
                })
                .child(
                    row("later-hour", t!("In 1 hour").into(), hm(now + 3_600_000)).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.queue(SendLater::At(now + 3_600_000), window, cx)
                        }),
                    ),
                )
                .child(
                    row(
                        "later-morning",
                        t!("Tomorrow morning").into(),
                        "09:00".into(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.queue(SendLater::At(tomorrow), window, cx)
                    })),
                )
                .child(
                    row("later-at", t!("At a time…").into(), String::new()).on_click(cx.listener(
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
        use crate::page::{btn, Btn};
        self.x
            .queued
            .iter()
            .map(|j| {
                let (cancel, send) = (j.id.clone(), j.id.clone());
                let buttons = vec![
                    btn(
                        SharedString::from(format!("qc-{}", j.id)),
                        t!("Cancel"),
                        None,
                        Btn::Ghost,
                        true,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ChatViewEvent::CancelQueued(cancel.clone()))
                    }))
                    .into_any_element(),
                    btn(
                        SharedString::from(format!("qs-{}", j.id)),
                        t!("Send now"),
                        None,
                        Btn::Plain,
                        true,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ChatViewEvent::SendQueuedNow(send.clone()))
                    }))
                    .into_any_element(),
                ];
                super::waiting::cqueue_row(
                    SharedString::from(format!("queued-{}", j.id)),
                    t!("Queued message"),
                    j.prompt.clone(),
                    j.when.clone(),
                    buttons,
                    cx,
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
            t!("Attach files"),
            true,
            cx,
        )
        // With the chips on two lines, on the bottom one, as folded (`box_fold.rs`).
        .self_end()
        .child(super::ic::ic("Paperclip", 16., crate::theme::faint(cx)))
        .tooltip(|window, cx| {
            crate::tooltip::tip(t!("Attach files (or drop them here)")).build(window, cx)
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
                .a11y_button(t!("Remove {name}", name = name))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.x.files.retain(|x| *x != path);
                    this.att.left_out = 0;
                    cx.notify();
                }));
            attach_chip(
                format!("file-{f}"),
                t!("File"),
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
                .aria_label(t!("Attached files"))
                .flex()
                .flex_wrap()
                // `.cc-files`: 6px apart.
                .gap(cpx(6.))
                // Twenty chips wrap, then scroll: the box stays on screen (#206).
                .max_h(cpx(64.))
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
        let open =
            self.x.cards.opened.contains(id) != (super::prefs::get().thinking_view == "open");
        let key = id.to_string();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id(SharedString::from(format!("think-{id}")))
                    .role(Role::Button)
                    .aria_label(t!("Thought process"))
                    .aria_expanded(open)
                    // One of the steps' own rows.
                    .h(cpx(super::cards::STEP_H))
                    .mx(cpx(-super::cards::STEP_PAD))
                    .px(cpx(super::cards::STEP_PAD))
                    .rounded(crate::tokens::radius(crate::tokens::R2))
                    .text_size(cpx(13.))
                    .text_color(fa)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(cpx(6.))
                    .child(crate::motion::glow(
                        None,
                        theme.foreground.opacity(crate::tokens::FILL),
                        crate::tokens::radius(crate::tokens::R2),
                    ))
                    .child(t!("Thought process"))
                    .child(super::ic::chevron(
                        format!("{}-thinkchev-{id}", self.pane_id),
                        open,
                        12.,
                        fa,
                    ))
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
                        .mt(cpx(2.))
                        .mb(cpx(4.))
                        .ml(cpx(4.))
                        .pl(cpx(12.))
                        .border_l_2()
                        .border_color(border)
                        .text_size(cpx(13.))
                        .line_height(relative(1.55))
                        .text_color(fa)
                        .children(body)
                })
            })
            .into_any_element()
    }
}

impl ChatView {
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
        let open = self.x.cards.opened.contains(id);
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
            .child(tn!(
                messages,
                "{what} · {n} message carried over",
                "{what} · {n} messages carried over",
                what = if divider.is_empty() {
                    t!("continued")
                } else {
                    divider
                }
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
                        .aria_label(t!("Handoff from {from}", from = from))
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
                        .child(t!(
                            "Handoff from {from} · {messages} messages · {open}",
                            from = from,
                            messages = messages,
                            open = if open { t!("hide") } else { t!("show") }
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&key, cx))),
                )
                .children({
                    let (border, mono) = (theme.border, crate::terminal::mono(cx));
                    crate::motion::reveal(format!("{}-hand-{id}", self.pane_id), open, || {
                        div()
                            .p_2()
                            .rounded(crate::tokens::r2())
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .font_family(mono)
                            .child(self.carried_text(id, text, cx))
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
            t!("Running in background").to_string()
        } else {
            t!("{tasks} running in background", tasks = tasks.len())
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
            .my(cpx(6.))
            .px(cpx(10.))
            .py(cpx(8.))
            .rounded(crate::tokens::r2())
            .border_1()
            .border_dashed()
            .border_color(edge)
            .bg(p.ok.opacity(0.05))
            .flex()
            .flex_col()
            .text_size(cpx(13.))
            .child(
                // `.cb-head`: the ring, the count, and the hint at the right.
                div()
                    .flex()
                    .items_center()
                    .gap(cpx(8.))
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
                            .text_size(cpx(12.))
                            .text_color(p.fa)
                            .child(t!("it reports back when done")),
                    ),
            )
            .children(tasks.iter().map(|t| {
                let label = t.label.clone();
                div()
                    .mt(cpx(6.))
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(cpx(8.))
                    // `.cb-kind`: a mono mark, `$` shell, `◇` agent, `•` other.
                    .child(
                        div()
                            .w(cpx(11.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .font_family(crate::fonts::mono())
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
                                crate::tooltip::tip(label.clone()).build(window, cx)
                            })
                            .child(t.label.clone()),
                    )
                    // `.cw-time`.
                    .child(
                        div()
                            .flex_none()
                            .text_size(cpx(12.))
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
