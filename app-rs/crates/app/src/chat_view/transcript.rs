//! The conversation itself (`Item`, `ToolCard`, `ApprovalBar` and the first screen of
//! ChatView.tsx): messages with their chips and images, answers with Copy, tool calls as a
//! line that opens, notices and turn footers, the working line, and the approval pinned over
//! the box. How each row is worded is the chat crate's `present` module.

use std::sync::Arc;

use gpui_kit::base::SelectableText;
use gpui_kit::component::text::TextView;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::present::{
    failure, format_duration, plain_first_line, split_cd, step_ms, step_text, tool_state,
    tool_verb, turn_footer, ToolState, SHOW_TIME_MS,
};
use wraithgrid_chat::{ApprovalDecision, ChatItem, ItemLevel, ToolItem, ToolKind, ToolPreview};

use super::ChatView;
use crate::a11y::A11y as _;

/// How long streamed text must stop growing before the working line shows under it again
/// (#129): the turn goes on unseen (e.g. Claude writing a big tool call).
pub(super) const TEXT_QUIET_MS: i64 = 1200;

/// A saved thumbnail (`data:image/png;base64,…`) as an image to draw.
fn decode_thumb(url: &str) -> Option<Arc<Image>> {
    use base64::Engine as _;
    let (head, data) = url.split_once(";base64,")?;
    let format = match head.strip_prefix("data:image/")? {
        "png" => ImageFormat::Png,
        "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// The code block copied last and when: its Copy shows a tick for a moment (`.md-copy.done`).
static CODE_COPIED: std::sync::Mutex<Option<(u64, std::time::Instant)>> =
    std::sync::Mutex::new(None);
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1200);

/// A code block's head (`.md-code-h`, #242): a 30px strip with the language at its left
/// (12px in, 11.5px `--fa`, "text" when it has none) and Copy at its right (`.md-copy`, 6px
/// in, "Copy code"): shown while `hover` (the answer, the step's details) or the head is
/// pointed at, with a tick once copied.
///
/// gpui-base draws this in its actions slot, placed 8px in from the block's top-right corner,
/// sized to its content and on a fill of its own; it can't learn the block's width. So the
/// slot is left empty (no fill shows) and the head hangs from it, `width` wide: the text
/// view's width as last laid out (`measure_width`), which a code block spans.
pub(super) fn code_copy(
    code: SharedString,
    lang: Option<SharedString>,
    hover: Option<SharedString>,
    width: f32,
    cx: &App,
) -> AnyElement {
    use std::hash::{Hash as _, Hasher as _};
    let theme = cx.theme().clone();
    let fa = crate::theme::faint(cx);
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (code.as_ref(), lang.as_deref()).hash(&mut h);
        h.finish()
    };
    let copied = CODE_COPIED
        .lock()
        .ok()
        .and_then(|c| *c)
        .is_some_and(|(k, at)| k == key && at.elapsed() < COPIED_FOR);
    let own = SharedString::from(format!("code-{key:x}"));
    let group = hover.unwrap_or_else(|| own.clone());
    let copy = div()
        .id("copy")
        .a11y_button("Copy code")
        .flex_none()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|d| d.bg(theme.secondary))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Copy code").build(window, cx)
        })
        .map(|d| {
            if copied {
                d.child(crate::motion::pop_in(
                    super::ic::ic("Check", 14., theme.success),
                    SharedString::from(format!("code-copied-{key:x}")),
                    300,
                ))
            } else {
                d.opacity(0.)
                    .group_hover(group.clone(), |d| d.opacity(1.))
                    .child(super::ic::ic("Copy", 14., fa))
            }
        })
        .on_click(move |_, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
            if let Ok(mut c) = CODE_COPIED.lock() {
                *c = Some((key, std::time::Instant::now()));
            }
            window.refresh();
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(COPIED_FOR).await;
                let _ = handle.update(cx, |_, window, _| window.refresh());
            })
            .detach();
        });
    // Until the text view's width is known (its first frame), Copy alone.
    let head = div()
        .group(own)
        .absolute()
        .right(px(-8.))
        .top(px(-8.))
        .when(width > 0., |d| d.w(px(width)))
        .h(px(30.))
        .pl(px(12.))
        .pr(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .when(width > 0., |d| {
            d.child(
                div()
                    .font_family(crate::fonts::UI)
                    .text_size(px(11.5))
                    .text_color(fa)
                    .child(lang.filter(|l| !l.is_empty()).unwrap_or("text".into())),
            )
        })
        .child(copy);
    div().relative().child(head).into_any_element()
}

/// Keeps `cell` at the width its parent was laid out at (the text view a code block head
/// spans, `code_copy`); a change draws the window again.
pub(super) fn measure_width(cell: std::rc::Rc<std::cell::Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let w = f32::from(bounds.size.width);
            if (cell.get() - w).abs() > 0.5 {
                cell.set(w);
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// When a message was sent or an answer began (`messageTime`): "14:32" (Settings → Clock),
/// with the day in front when it wasn't today and the year when it wasn't this year; and the
/// full date for its title.
pub(super) fn message_time<Tz: chrono::TimeZone>(
    tz: &Tz,
    at: i64,
    now: i64,
    clock: &str,
) -> Option<(String, String)>
where
    Tz::Offset: std::fmt::Display,
{
    use chrono::Datelike as _;
    let (d, today) = (
        tz.timestamp_millis_opt(at).single()?,
        tz.timestamp_millis_opt(now).single()?,
    );
    let (hm, hms) = if clock == "12h" {
        ("%I:%M %p", "%-I:%M:%S %p")
    } else {
        ("%H:%M", "%H:%M:%S")
    };
    let time = d.format(hm).to_string();
    let label = if d.date_naive() == today.date_naive() {
        time
    } else if d.year() == today.year() {
        format!("{}, {time}", d.format("%b %-d"))
    } else {
        format!("{}, {time}", d.format("%b %-d, %Y"))
    };
    let title = d.format(&format!("%A, %-d %B %Y, {hms}")).to_string();
    Some((label, title))
}

/// `.cmsg-time`: 11.5px `--fa`, tabular figures, 4px under an answer (the column's gap), at a
/// message's foot left of Rewind; the full date as its title. None while the setting is off or the item has no time.
fn message_time_el(id: &str, at: Option<i64>, cx: &App) -> Option<AnyElement> {
    let prefs = super::prefs::get();
    if !prefs.show_times {
        return None;
    }
    let (label, title) = message_time(
        &chrono::Local,
        at?,
        wraithgrid_usage::now_ms(),
        &prefs.clock,
    )?;
    let title = SharedString::from(title);
    Some(
        div()
            .id(SharedString::from(format!("mtime-{id}")))
            .flex_none()
            .text_size(px(11.5))
            .text_color(crate::theme::faint(cx))
            .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
            .aria_label(title.clone())
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
            })
            .child(label)
            .into_any_element(),
    )
}

impl ChatView {
    /// Claude asked questions and waits on them (the box dims; the card is above it).
    pub(super) fn asking(&self) -> bool {
        self.thread.busy
            && self
                .thread
                .pending_approval()
                .is_some_and(|t| t.approval.as_ref().is_some_and(|a| a.questions.is_some()))
    }

    /// The tool call waiting on Allow / Deny: only while its turn runs.
    fn pending_tool(&self) -> Option<ToolItem> {
        self.thread
            .busy
            .then(|| self.thread.pending_approval())
            .flatten()
            .filter(|t| t.approval.as_ref().is_some_and(|a| a.questions.is_none()))
            .cloned()
    }

    /// Each item of the conversation as a row; items that draw nothing have no row (and no
    /// gap).
    pub(super) fn transcript_row(
        &mut self,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let busy = self.thread.busy;
        let last = self.thread.items.len().checked_sub(1);
        let item = self.thread.items.get(ix)?.clone();
        let streaming = (busy && Some(ix) == last)
            .then(|| match &item {
                ChatItem::Assistant { id, .. } => Some(id.clone()),
                _ => None,
            })
            .flatten();
        {
            let item = &item;
            let row = match item {
                ChatItem::User {
                    id,
                    text,
                    images,
                    thumbs,
                    at,
                } => Some(self.user_row(ix, id, text, *images, thumbs.as_deref(), *at, cx)),
                ChatItem::Assistant { id, text, at } => {
                    let streaming = streaming.as_ref() == Some(id);
                    Some(self.answer_row(
                        ix,
                        id,
                        text,
                        streaming,
                        (!streaming).then_some(*at).flatten(),
                        cx,
                    ))
                }
                // Settings → Thinking: Hidden draws no row.
                ChatItem::Thinking { id, text } => (!text.trim().is_empty()
                    && super::prefs::get().thinking_view != "hidden")
                    .then(|| self.thinking(ix, id, text, cx)),
                ChatItem::Tool(t) => Some(match super::plan::plan_of(t) {
                    Some(plan) => {
                        let live = self.plan.rows.get(ix).is_some_and(|r| r.current);
                        self.plan_card(ix, t, &plan, live, cx)
                    }
                    None => self.tool_card(ix, t, busy, cx),
                }),
                ChatItem::Notice { level, text, .. } => Some(self.notice(ix, *level, text, cx)),
                ChatItem::Turn {
                    cost_usd,
                    duration_ms,
                    error,
                    ..
                } => {
                    let foot = match error {
                        Some(e) => Some(self.notice(ix, ItemLevel::Error, e, cx)),
                        // `.cturn`: 11px `--fa`.
                        None => turn_footer(*cost_usd, *duration_ms).map(|line| {
                            div()
                                .text_size(px(11.))
                                .text_color(crate::theme::faint(cx))
                                .child(self.marked(ix, 0, line, cx))
                                .into_any_element()
                        }),
                    };
                    let files = self.turn_files(ix, cx);
                    match (files, foot) {
                        (None, None) => None,
                        (f, foot) => Some(
                            div()
                                .flex()
                                .flex_col()
                                .children(f)
                                .children(foot)
                                .into_any_element(),
                        ),
                    }
                }
                ChatItem::Handoff {
                    id,
                    text,
                    messages,
                    from_cli,
                    to_cli,
                    divider,
                } => Some(self.handoff(id, text, *messages, from_cli, to_cli, divider, cx)),
            };
            row
        }
    }

    /// A sent message: the quotes it replies to above the bubble (#184), then its images and
    /// the text with `/command` and `@path` as chips (`UserText`); the text can be selected.
    #[allow(clippy::too_many_arguments)]
    fn user_row(
        &mut self,
        ix: usize,
        id: &str,
        text: &str,
        images: u64,
        thumbs: Option<&[String]>,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (quotes, cmd, text_parts) = super::find::user_fields(text);
        let shown = self.x.sent.get(id).cloned().or_else(|| {
            let thumbs = thumbs?;
            Some(
                self.x
                    .thumbs
                    .entry(id.to_string())
                    .or_insert_with(|| thumbs.iter().filter_map(|t| decode_thumb(t)).collect())
                    .clone(),
            )
        });
        let shown = shown.filter(|s| !s.is_empty());
        let tiles = shown.as_ref().map(|list| {
            let n = list.len();
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(list.iter().enumerate().map(|(i, image)| {
                    let (all, mid) = (list.clone(), id.to_string());
                    div()
                        .id(SharedString::from(format!("sent-{id}-{i}")))
                        .a11y_button(format!("Open image {} of {n}", i + 1))
                        .size(px(if n == 1 { 160. } else { 72. }))
                        .rounded_md()
                        .overflow_hidden()
                        .border_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_sent_viewer(&mid, all.clone(), i, window, cx)
                        }))
                }))
        });
        // Saved before thumbnails, or still being made: the count.
        let count = (shown.is_none() && images > 0).then(|| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "{images} image{}",
                    if images == 1 { "" } else { "s" }
                ))
        });
        let chip = |label: String, mention: bool| {
            div()
                .flex_none()
                .px_1()
                .rounded_sm()
                .bg(if mention {
                    theme.info.opacity(0.15)
                } else {
                    theme.primary.opacity(0.15)
                })
                .font_family(crate::terminal::mono(cx))
                .text_sm()
                .child(label)
        };
        // The texts' places as find counts them: the quotes, the command, then the parts.
        let q = quotes.len();
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(c) = cmd {
            parts.push(chip(c, false).into_any_element());
        }
        for (k, (mention, part)) in text_parts.into_iter().enumerate() {
            let field = q + 1 + k;
            parts.push(if mention {
                chip(part, true).into_any_element()
            } else if part.is_empty() {
                continue;
            } else {
                // A text's min-content is its unwrapped width (GPUI): `min_w_0` lets it shrink
                // to the bubble and wrap there instead of running past its edge (#205).
                div()
                    .min_w_0()
                    .child(if self.has_hits(ix, field) {
                        // Marked while find shows its matches; selectable again once it closes.
                        self.marked(ix, field, part, cx)
                    } else {
                        SelectableText::new(SharedString::from(format!("utext-{id}-{k}")), part)
                            .into_any_element()
                    })
                    .into_any_element()
            });
        }
        // Every box below gets the column's width as given (stretched; a quote's row and the
        // bubble's row push their content to the right), so wrapped text is measured at the
        // width it's drawn at and never runs past its card or bubble (#205).
        let cards = (!quotes.is_empty()).then(|| {
            div().flex().flex_col().gap(px(3.)).children(
                quotes
                    .into_iter()
                    .enumerate()
                    .map(|(k, quote)| self.sent_quote(ix, id, k, quote, cx)),
            )
        });
        let bubble = (!parts.is_empty() || tiles.is_some() || count.is_some() || cards.is_none())
            .then(|| {
                div()
                    .min_w_0()
                    .max_w_full()
                    // `.cmsg-bubble` (parts.css): 9px 15px, radius 16.
                    .px(px(15.))
                    .py(px(9.))
                    .rounded(px(16.))
                    .bg(crate::theme::chat_colors(cx).user_bubble)
                    .text_size(px(14.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(tiles)
                    .children(count)
                    .when(!parts.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .gap_x_1()
                                .children(parts),
                        )
                    })
            });
        // "Rewind to here" beside the message, on hover (`ChatView.tsx` RewindButton).
        let group = SharedString::from(format!("um-{id}"));
        let (rw_id, rw_text) = (id.to_string(), text.to_string());
        let rewind = div()
            .id(SharedString::from(format!("rewind-{id}")))
            .a11y_button("Rewind to here")
            .flex_none()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .hover(|d| d.bg(theme.secondary))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Rewind to here").build(window, cx)
            })
            .child(super::ic::ic("Rewind", 14., crate::theme::faint(cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_rewind(rw_id.clone(), rw_text.clone(), window, cx)
            }));
        // `.cmsg.user`: Rewind at the bubble's foot, 4px from it; the time (#234) before it.
        div()
            .group(group)
            .flex()
            .justify_end()
            .items_end()
            .gap_1()
            .children(message_time_el(id, at, cx))
            .child(div().mb(px(2.)).child(rewind))
            .child(
                // `.cmsg-col`: max-width min(85%, 600px).
                div()
                    .min_w_0()
                    .max_w(relative(0.85))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(600.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(cards)
                            .children(bubble.map(|b| div().flex().justify_end().child(b))),
                    ),
            )
            .into_any_element()
    }

    /// An answer: markdown with Copy on each code block, and "Copy answer" once it is done.
    /// `at`: when it began, drawn under it once done (Settings → Show message times, #234).
    fn answer_row(
        &mut self,
        ix: usize,
        id: &str,
        text: &str,
        streaming: bool,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.markdown(id, text, cx);
        self.mark_markdown(ix, 0, id, &state, cx);
        let size = super::prefs::chat_size(cx);
        let theme = cx.theme().clone();
        let copied = self.x.copied.as_deref() == Some(id);
        let (key, whole) = (id.to_string(), text.to_string());
        let group = SharedString::from(format!("ans-{id}"));
        let width = self.md_width(id);
        div()
            .group(group.clone())
            .flex()
            .flex_col()
            .gap_1()
            // `.cmsg.agent`: `--chat-size`.
            .text_size(px(size))
            .line_height(relative(1.65))
            .child(
                div()
                    .relative()
                    .child(
                        super::ic::md(TextView::new(&state), text, cx)
                            .selectable(true)
                            .code_block_actions({
                                let (hover, w) = (group.clone(), width.get());
                                move |block, _, cx| {
                                    code_copy(
                                        block.code(),
                                        block.lang(),
                                        Some(hover.clone()),
                                        w,
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(measure_width(width)),
            )
            .when(!streaming && !text.trim().is_empty(), |d| {
                // `.cmsg-tools`: 2px apart, 22px high, 2px under the answer; shown on hover,
                // and kept in view while Read aloud speaks or shows its note.
                let note = crate::reader::Reader::note_for(cx, &format!("{}:{id}", self.pane_id));
                let reading = note.is_some()
                    || crate::reader::Reader::is_playing(cx, &format!("{}:{id}", self.pane_id));
                let faint = crate::theme::faint(cx);
                d.child(
                    div()
                        .flex()
                        .h(px(22.))
                        .mt(px(2.))
                        .map(|d| {
                            if reading {
                                d
                            } else {
                                d.opacity(0.).group_hover(group, |d| d.opacity(1.))
                            }
                        })
                        .items_center()
                        .gap(px(2.))
                        .child(
                            self.answer_tool(format!("copy-{id}"), "Copy answer", "", false, cx)
                                .when(copied, |d| {
                                    d.child(crate::motion::pop_in(
                                        super::ic::ic("Check", 14., theme.success),
                                        SharedString::from(format!("copied-{id}")),
                                        300,
                                    ))
                                })
                                .when(!copied, |d| d.child(super::ic::ic("Copy", 14., faint)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(whole.clone()));
                                    this.flash_copied(key.clone(), cx);
                                })),
                        )
                        .child(self.read_aloud_button(id, text, cx))
                        .child(self.fork_button(id, cx))
                        .child(self.remember_button(id, text, cx))
                        .child(self.export_button(id, text, cx))
                        // `.cmsg-note`: inline, 6px after the buttons, 12px `--fa`.
                        .children(note.map(|n| {
                            div()
                                .id(SharedString::from(format!("rnote-{id}")))
                                .role(Role::Status)
                                .aria_label(n)
                                .ml(px(6.))
                                .text_size(px(12.))
                                .text_color(faint)
                                .whitespace_nowrap()
                                .child(n)
                        })),
                )
            })
            .children(message_time_el(id, at, cx))
            .into_any_element()
    }

    /// A small icon button under an answer (`.md-copy`: 24px, radius 6, `--fa`; hover `--tx`
    /// on `--hover`; on = `--acc`). With `icon` empty the caller adds the icon.
    pub(super) fn answer_tool(
        &self,
        id: String,
        label: &'static str,
        icon: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let color = if on {
            crate::theme::accent(cx)
        } else {
            crate::theme::faint(cx)
        };
        div()
            .id(SharedString::from(id))
            .a11y_button(label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|d| d.bg(theme.secondary))
            .tooltip(move |window, cx| {
                // The title says more than the label where 2.16's did.
                let tip = match label {
                    "Fork from here" => {
                        "Fork from here: a new chat that knows the conversation up to this reply"
                    }
                    "Remember for this folder" => {
                        "Remember for this folder: its start becomes a note new chats here begin with"
                    }
                    l => l,
                };
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .when(!icon.is_empty(), |d| {
                d.child(super::ic::ic(icon, 14., color))
            })
    }

    /// Read aloud, Stop while it reads (`ReadAloudButton`).
    fn read_aloud_button(&self, id: &str, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("{}:{id}", self.pane_id);
        let playing = crate::reader::Reader::is_playing(cx, &key);
        let (label, icon) = if playing {
            ("Stop", "Stop")
        } else {
            ("Read aloud", "Speaker")
        };
        let md = text.to_string();
        self.answer_tool(format!("read-{id}"), label, icon, playing, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.read_aloud(key.clone(), &md, cx);
            }))
            .into_any_element()
    }

    pub(super) fn read_aloud(&mut self, key: String, md: &str, cx: &mut Context<Self>) {
        cx.emit(super::ChatViewEvent::ReadAloud(key, md.to_string()));
    }

    /// Fork from here: a new chat that knows the conversation up to this reply.
    fn fork_button(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let reply = id.to_string();
        self.answer_tool(format!("fork-{id}"), "Fork from here", "Fork", false, cx)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(super::ChatViewEvent::Fork(Some(reply.clone())));
            }))
            .into_any_element()
    }

    /// Remember: the answer's start as a note in the folder's project memory.
    fn remember_button(&self, id: &str, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let md = text.to_string();
        self.answer_tool(
            format!("remember-{id}"),
            "Remember for this folder",
            "Bookmark",
            false,
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.remember(&md, cx)))
        .into_any_element()
    }

    /// The Copy button shows a tick for a moment.
    pub(super) fn flash_copied(&mut self, id: String, cx: &mut Context<Self>) {
        self.x.copied = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.x.copied.as_deref() == Some(id.as_str()) {
                    this.x.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The cell a text view's width is kept in for its code blocks' heads (`code_copy`).
    pub(super) fn md_width(&mut self, key: &str) -> std::rc::Rc<std::cell::Cell<f32>> {
        self.x.md_widths.entry(key.to_string()).or_default().clone()
    }

    /// A running step's clock was drawn: redraw once a second while one is (#236). The tick
    /// stops by itself once no running step was drawn since the last one (off screen, done).
    fn keep_step_clock(&mut self, cx: &mut Context<Self>) {
        self.x.step_clock = true;
        if self.x.step_ticking {
            return;
        }
        self.x.step_ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let go = this.update(cx, |this, cx| {
                let seen = std::mem::take(&mut this.x.step_clock);
                if seen {
                    cx.notify();
                } else {
                    this.x.step_ticking = false;
                }
                seen
            });
            if !go.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// A notice: a line across the chat, or a boxed note (`cnote`).
    fn notice(
        &self,
        ix: usize,
        level: ItemLevel,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let marked = self.marked(ix, 0, text.to_string(), cx);
        let faint = crate::theme::faint(cx);
        let theme = cx.theme();
        match level {
            // `.cdiv`: 11.5px `--fa`, hairlines 10px either side.
            ItemLevel::Divider => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(11.5))
                .text_color(faint)
                .child(div().flex_1().h(px(1.)).bg(theme.border))
                .child(marked)
                .child(div().flex_1().h(px(1.)).bg(theme.border))
                .into_any_element(),
            // `.cnote.error`: across the column, radius 10, 8px 12px, a 35% red edge on 8%.
            ItemLevel::Error => div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(theme.danger.opacity(0.35))
                .bg(theme.danger.opacity(0.08))
                .text_size(px(11.5))
                .text_color(theme.danger)
                .child(marked)
                .into_any_element(),
            // `.cnote`: a centred pill, 3px 10px, 11.5px `--fa` on `--panel`, 1px `--line`.
            ItemLevel::Info => div()
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w_full()
                        .px(px(10.))
                        .py(px(3.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_size(px(11.5))
                        .text_color(faint)
                        .child(marked),
                )
                .into_any_element(),
        }
    }

    /// A tool's input, as the card (and the approval bar) shows it, in a box that scrolls
    /// past a height.
    fn preview(&self, key: &str, p: &ToolPreview, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = crate::terminal::mono(cx);
        let boxed = |id: String| {
            div()
                .id(SharedString::from(id))
                .max_h(px(320.))
                .overflow_y_scroll()
                .rounded_md()
                .font_family(mono.clone())
                .text_size(px(super::ic::code_size(12.)))
        };
        match p {
            ToolPreview::Code { text } => boxed(format!("code-{key}"))
                .px_3()
                .py_2()
                .bg(crate::theme::chat_colors(cx).code_block)
                .child(text.clone())
                .into_any_element(),
            ToolPreview::Diff {
                path,
                before,
                after,
            } => {
                // Lines wrap rather than run out of the card.
                let lines = before
                    .lines()
                    .map(|l| (false, l))
                    .chain(after.lines().map(|l| (true, l)))
                    .map(|(add, l)| {
                        div()
                            .px_2()
                            .flex()
                            .gap_1()
                            .bg(if add {
                                theme.success.opacity(0.12)
                            } else {
                                theme.danger.opacity(0.12)
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme.muted_foreground)
                                    .child(if add { "+" } else { "-" }),
                            )
                            .child(div().flex_1().min_w_0().child(l.to_string()))
                    });
                boxed(format!("diff-{key}"))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .text_color(theme.muted_foreground)
                            .child(path.clone()),
                    )
                    .children(lines)
                    .into_any_element()
            }
            // `.ct-todos` (refresh.css): 2px 6px 6px, 13.5px rows 2.5px apart, a 10px gap;
            // done: `IconCheck` in `--ok` with the text in `--fa` (no strike); the one in
            // progress `--tx` at 500; the rest `--mu` with a 4px `--fa` dot.
            ToolPreview::Todos { items } => {
                let fa = crate::theme::faint(cx);
                div()
                    .pt(px(2.))
                    .px(px(6.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .text_size(px(13.5))
                    .children(items.iter().map(|i| {
                        use wraithgrid_chat::TodoStatus as S;
                        div()
                            .py(px(2.5))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .map(|d| match i.status {
                                S::Done => d.text_color(fa),
                                S::Active => d
                                    .text_color(theme.foreground)
                                    .font_weight(FontWeight::MEDIUM),
                                S::Pending => d.text_color(theme.muted_foreground),
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(14.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|d| {
                                        if i.status == S::Done {
                                            d.child(super::ic::ic("Check", 13., theme.success))
                                        } else {
                                            d.child(div().size(px(4.)).rounded_full().bg(fa))
                                        }
                                    }),
                            )
                            .child(i.text.clone())
                    }))
                    .into_any_element()
            }
        }
    }

    /// A step's first word as its row says it (`stepVerb`): "Failed", "Run", "Running", "Ran".
    fn step_verb(kind: ToolKind, state: ToolState) -> &'static str {
        use ToolKind as K;
        if state == ToolState::Error {
            return "Failed";
        }
        match (state, kind) {
            (ToolState::Running, K::Shell) => "Running",
            (ToolState::Running, K::Edit) => "Editing",
            (ToolState::Running, K::Read) => "Reading",
            (ToolState::Running, K::Search) => "Searching",
            (ToolState::Running, K::Web) => "Fetching",
            (ToolState::Running, K::Other) => "Using",
            (ToolState::Waiting, K::Shell) => "Run",
            (ToolState::Waiting, K::Edit) => "Edit",
            (ToolState::Waiting, K::Search) => "Search",
            (ToolState::Waiting, K::Web) => "Fetch",
            (ToolState::Waiting, K::Other) => "Use",
            (_, K::Shell) => "Ran",
            (_, K::Edit) => "Edited",
            (_, K::Read) => "Read",
            (_, K::Search) => "Searched",
            (_, K::Web) => "Fetched",
            (_, K::Agent) => "Agent",
            (_, K::Todo) => "Tasks",
            (_, K::Other) => "Used",
        }
    }

    /// One tool call (`ToolCard`): a line (mark, verb, path, state, chevron) that opens to its
    /// input and output. Closed by default, except the task list.
    fn tool_card(
        &mut self,
        ix: usize,
        t: &ToolItem,
        live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::find::{TOOL_OUTPUT, TOOL_SUBTITLE, TOOL_VERB};
        let theme = cx.theme().clone();
        let state = tool_state(t, live);
        // Claude's questions (#127): one quiet line; the questions are in the card below.
        if let Some(asked) = t
            .approval
            .as_ref()
            .and_then(|a| a.questions.as_ref().map(|q| q.len()))
            .filter(|n| *n > 0)
        {
            let waiting = state == ToolState::Waiting;
            let word = match t.approval.as_ref().and_then(|a| a.decided) {
                _ if waiting => "waiting for you",
                Some(ApprovalDecision::Deny) => "skipped",
                Some(_) => "answered",
                None => "",
            };
            // `.ct-ask`: the usual row (4px × `--dens` 8px, 13px/20px `--mu`); the state word
            // 12px, 12px from the text, amber while it waits (`--fa` after).
            let dens = crate::theme::density(cx);
            return div()
                .py(px(4. * dens))
                .px(px(8.))
                .flex()
                .items_baseline()
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(theme.muted_foreground)
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "Claude {} {asked} {}",
                    if waiting { "asks" } else { "asked" },
                    if asked == 1 { "question" } else { "questions" }
                )))
                .child(
                    div()
                        .flex_none()
                        .ml(px(12.))
                        .text_size(px(12.))
                        .text_color(if waiting {
                            theme.warning
                        } else {
                            crate::theme::faint(cx)
                        })
                        .child(word),
                )
                .child(div().flex_none().w(px(18.)))
                .into_any_element();
        }
        let key = format!("tool:{}", t.id);
        let has_body = t.preview.is_some()
            || t.output.as_ref().is_some_and(|o| !o.trim().is_empty())
            || t.result.is_some();
        // A task list starts open, and every card with Settings → Tool calls: Open; "opened"
        // then means closed.
        let open = has_body
            && (self.x.opened.contains(&key)
                != (t.tool_kind == ToolKind::Todo || super::prefs::tools_open()));
        let cwd = self.setup.cwd.to_string_lossy().into_owned();
        let home = wraithgrid_core::paths::home_dir();
        // `stepText`: a shell step's own description, else its command without a leading
        // `cd` (the folder goes to "in <dir>"); all of it as the title.
        let words = step_text(t, &cwd, &home.to_string_lossy());
        let subtitle = words.text.clone();
        let verb = Self::step_verb(t.tool_kind, state);
        let name = verb.to_string();
        let _ = tool_verb;
        let fa = crate::theme::faint(cx);
        let dens = crate::theme::density(cx);
        let fill = theme.foreground.opacity(0.06);
        let full: SharedString = words.full.clone().into();
        let running = state == ToolState::Running;
        // Step details (#236): where it ran, what an edit changed, why it failed, the
        // command while it runs, and how long it took (from 2s).
        let dir = self
            .plan
            .rows
            .get(ix)
            .map(|r| r.dir.clone())
            .unwrap_or_default();
        let counts = super::files::edit_counts(t).filter(|(a, d)| *a > 0 || *d > 0);
        let failed = (state == ToolState::Error).then(|| failure(t));
        let tail = if running && t.tool_kind == ToolKind::Shell {
            let cmd = split_cd(&words.full).map_or(words.full.as_str(), |c| c.1);
            let line = cmd.trim_start().lines().next().unwrap_or("").to_string();
            (!line.is_empty() && line != words.text).then_some(line)
        } else {
            None
        };
        let took = match state {
            ToolState::Done | ToolState::Error => step_ms(t),
            ToolState::Running => t.at.map_or(0, |at| {
                // The clock ticks once a second while it is drawn (`keep_step_clock`).
                self.keep_step_clock(cx);
                (wraithgrid_chat::now_ms() - at).max(0)
            }),
            _ => 0,
        };
        let time = (took >= SHOW_TIME_MS).then(|| {
            // `.ct-time`: 12px `--fa`, tabular figures, 12px from what comes before.
            div()
                .flex_none()
                .ml(px(12.))
                .text_size(px(12.))
                .text_color(fa)
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .child(format_duration(took as f64))
        });
        let state_el = {
            // `ToolCard.tsx`: only what needs a look says something; done says nothing.
            // `.ct-state`: 12px, 12px from the text, `--fa`; red when it failed or was denied,
            // amber while it waits; a failed step says its exit code ("exit 1").
            let failed_label = failed.as_ref().map(|f| f.0.clone()).unwrap_or_default();
            let (text, color) = match state {
                ToolState::Running => ("", fa),
                ToolState::Waiting => ("Needs approval", theme.warning),
                ToolState::Stopped => ("stopped", fa),
                ToolState::Denied => ("denied", theme.danger),
                ToolState::Error => (failed_label.as_str(), theme.danger),
                ToolState::Done => ("", fa),
            };
            // A mark is an icon (`IconCheck` / `IconClose`), a state is a word.
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .when(!text.is_empty(), |d| d.ml(px(12.)))
                .text_size(px(12.))
                .text_color(color)
                .child(text.to_string())
        };
        let decided = match t.approval.as_ref().and_then(|a| a.decided) {
            Some(ApprovalDecision::Allow) => Some("allowed"),
            Some(ApprovalDecision::Always) => Some("always allowed"),
            _ => None,
        };
        let head_key = key.clone();
        let head_group = SharedString::from(format!("toolg-{}", t.id));
        let header = div()
            .id(SharedString::from(format!("toolh-{}", t.id)))
            .group(head_group.clone())
            .role(Role::Button)
            .aria_label(format!("{name} {subtitle}"))
            .when(has_body, |d| d.aria_expanded(open))
            // `.ct-h`: 4px × `--dens` 8px, 13px/20px, radius 7; hover `--fill`; the whole
            // command or path as its title.
            .py(px(4. * dens))
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .text_size(px(13.))
            .line_height(px(20.))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)
            })
            .when(has_body, |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(fill))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&head_key, cx)))
            })
            // `--verb`: the step's word in a 68px column, so the subjects line up; the
            // timeline's dot is the step's mark (no kind icon, `ToolCard.tsx`).
            .child(
                div()
                    .flex_none()
                    .w(px(68.))
                    .truncate()
                    .text_color(if state == ToolState::Error {
                        theme.danger
                    } else {
                        fa
                    })
                    // `.ct-name.sweep`: light passes over the running step's word.
                    .map(|d| {
                        if state == ToolState::Running && !self.has_hits(ix, TOOL_VERB) {
                            d.child(super::working::shimmer_label(
                                verb,
                                SharedString::from(format!("verb-{}", t.id)),
                                cx,
                            ))
                        } else {
                            d.child(self.marked(ix, TOOL_VERB, name, cx))
                        }
                    }),
            )
            // `.ct-what`: the text, "in <dir>" and `+N −M`, 10px apart.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            // `.ct-sub`: 12px mono in `--mu`; `--tx` while it runs or is open.
                            .when(t.tool_kind != ToolKind::Todo, |d| {
                                d.font_family(crate::fonts::MONO).text_size(px(12.))
                            })
                            .text_color(if open || running {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .child(self.marked(ix, TOOL_SUBTITLE, subtitle, cx)),
                    )
                    // `.ct-dir`: 12px `--fa`, at most 45% of the row.
                    .when(!dir.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink(1.)
                                .min_w_0()
                                .max_w(relative(0.45))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(fa)
                                .child(format!("in {dir}")),
                        )
                    })
                    // `.ct-dif`: 12px/20px mono, 6px apart; added `--dadd`, removed `--ddel`.
                    .when_some(counts, |d, (add, del)| {
                        d.child(
                            div()
                                .flex_none()
                                .flex()
                                .gap(px(6.))
                                .font_family(crate::fonts::MONO)
                                .text_size(px(12.))
                                .line_height(px(20.))
                                .when(add > 0, |d| {
                                    d.child(
                                        div().text_color(theme.success).child(format!("+{add}")),
                                    )
                                })
                                .when(del > 0, |d| {
                                    d.child(div().text_color(theme.danger).child(format!("−{del}")))
                                }),
                        )
                    }),
            )
            .when_some(decided, |d, s| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(s),
                )
            })
            .child(state_el)
            .children(time)
            // Something to open: the chevron (`IconChevron`), turned while open.
            // `.ct-chev`: shown while the row is pointed at or open.
            .when(has_body, |d| {
                d.child(
                    div()
                        .flex_none()
                        .ml(px(6.))
                        .opacity(if open { 1. } else { 0. })
                        .group_hover(head_group.clone(), |s| s.opacity(1.))
                        .child(super::ic::chevron(
                            format!("{}-toolchev-{}", self.pane_id, t.id),
                            open,
                            12.,
                            fa,
                        )),
                )
            })
            // `.ct-nochev`: rows with nothing to open keep the chevron's 18px.
            .when(!has_body, |d| d.child(div().flex_none().w(px(18.))));
        // `.ct-live` / `.ct-why`: under the verb column (8px + 68px), one line, while closed:
        // the running command (11.5px/18px mono `--fa`, fading in) and why a step failed
        // (12px/18px mono `--err`).
        let under = |id: String, text: String, size: f32, color: Hsla| {
            div()
                .id(SharedString::from(id))
                .pl(px(8. + 68.))
                .pr(px(8.))
                .pb(px(4. * dens))
                .mt(px(-2.))
                .truncate()
                .font_family(crate::fonts::MONO)
                .text_size(px(size))
                .line_height(px(18.))
                .text_color(color)
                .child(text)
        };
        let live_line = tail.filter(|_| !open).map(|line| {
            crate::motion::fade_in(
                under(format!("toollive-{}", t.id), format!("$ {line}"), 11.5, fa),
                SharedString::from(format!("toollive-in-{}", t.id)),
                300,
            )
        });
        let why = failed
            .as_ref()
            .map(|f| f.1.clone())
            .filter(|w| !w.is_empty() && !open)
            .map(|w| under(format!("toolwhy-{}", t.id), w, 12., theme.danger));
        // A task's result, closed: its first line, which opens the card.
        let peek = t.result.as_ref().filter(|_| !open).map(|r| {
            let open_key = key.clone();
            div()
                .id(SharedString::from(format!("toolr-{}", t.id)))
                // `.ct-res`: under the verb column (8px + 68px), 12px/18px `--fa`.
                .pl(px(8. + 68.))
                .pr(px(8.))
                .pb(px(4.))
                .mt(px(-2.))
                .truncate()
                .text_size(px(12.))
                .line_height(px(18.))
                .cursor_pointer()
                .text_color(if r.ok {
                    crate::theme::faint(cx)
                } else {
                    theme.danger
                })
                .child(plain_first_line(&r.text))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&open_key, cx)))
        });
        // Kept while the body folds shut (`motion::reveal`).
        let fold = format!("{}-tool-{}", self.pane_id, t.id);
        // What "Copy step" copies: the command, then what it printed.
        let copy_text = [
            match (&t.preview, t.tool_kind) {
                (Some(ToolPreview::Code { text }), ToolKind::Shell) => text.clone(),
                _ => String::new(),
            },
            t.output
                .clone()
                .filter(|_| t.tool_kind != ToolKind::Todo || t.is_error)
                .unwrap_or_default(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
        let body = crate::motion::folding(fold.clone(), open).then(|| {
            let preview = t.preview.as_ref().map(|p| self.preview(&t.id, p, cx));
            // A task list's own answer says nothing the list doesn't.
            let output = t
                .output
                .as_ref()
                .filter(|o| !o.trim().is_empty())
                .filter(|_| t.tool_kind != ToolKind::Todo || t.is_error)
                .map(|o| {
                    div()
                        .id(SharedString::from(format!("out-{}", t.id)))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .bg(theme.secondary)
                        .font_family(crate::terminal::mono(cx))
                        .text_size(px(super::ic::code_size(12.)))
                        .when(t.is_error, |d| d.text_color(theme.danger))
                        .child(self.marked(ix, TOOL_OUTPUT, o.clone(), cx))
                });
            let result = t.result.as_ref().map(|r| {
                let state = self.markdown(&format!("res:{}", t.id), &r.text, cx);
                let width = self.md_width(&format!("res:{}", t.id));
                div()
                    .relative()
                    .text_sm()
                    .when(!r.ok, |d| d.text_color(theme.danger))
                    .child(
                        super::ic::md(TextView::new(&state), &r.text, cx)
                            .selectable(true)
                            .code_block_actions({
                                let hover = SharedString::from(format!("toold-{}", t.id));
                                let w = width.get();
                                move |block, _, cx| {
                                    code_copy(
                                        block.code(),
                                        block.lang(),
                                        Some(hover.clone()),
                                        w,
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(measure_width(width))
            });
            // `.ct-det > .md-copy`: "Copy step" in the details' top corner (5px, 6px) on
            // their fill, shown while they are pointed at; a tick once copied.
            let group = SharedString::from(format!("toold-{}", t.id));
            let copy_key = format!("step:{}", t.id);
            let copied = self.x.copied.as_deref() == Some(copy_key.as_str());
            let copy = (!copy_text.is_empty()).then(|| {
                self.answer_tool(format!("copystep-{}", t.id), "Copy step", "", false, cx)
                    .absolute()
                    .top(px(5.))
                    .right(px(6.))
                    .bg(crate::theme::chat_colors(cx).code_block)
                    .when(!copied, |d| {
                        d.opacity(0.).group_hover(group.clone(), |d| d.opacity(1.))
                    })
                    .when(copied, |d| {
                        d.child(crate::motion::pop_in(
                            super::ic::ic("Check", 14., theme.success),
                            SharedString::from(format!("copiedstep-{}", t.id)),
                            300,
                        ))
                    })
                    .when(!copied, |d| d.child(super::ic::ic("Copy", 14., fa)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        this.flash_copied(copy_key.clone(), cx);
                    }))
            });
            div()
                .group(group.clone())
                .relative()
                .px_2()
                .pb_2()
                .flex()
                .flex_col()
                .gap_2()
                .children(preview)
                .children(output)
                .children(result)
                .children(copy)
        });
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(live_line)
            .children(why)
            .children(peek)
            .children(crate::motion::reveal(fold, open, move || {
                div().children(body.map(|b| b.pl(px(30.))))
            }))
            .into_any_element()
    }

    /// The question over the box while the agent waits to run a tool (`ApprovalBar`).
    pub(super) fn approval_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.pending_tool()?;
        let a = t.approval.clone()?;
        let theme = cx.theme().clone();
        // A proposed plan: the plan card above shows it; approving it leaves plan mode.
        let is_plan = super::plan::is_plan_tool(&t.name);
        let preview = t
            .preview
            .as_ref()
            .filter(|p| !is_plan && !matches!(p, ToolPreview::Todos { .. }))
            .map(|p| self.preview(&format!("ask-{}", t.id), p, cx));
        let (verb, what, sub, yes, no) = if is_plan {
            (
                "Approve the ",
                "plan?".to_string(),
                "It leaves plan mode and starts on it.".to_string(),
                "Approve",
                "Keep planning",
            )
        } else {
            (
                "Allow ",
                format!("{}?", t.name),
                t.subtitle.clone(),
                "Allow",
                "Deny",
            )
        };
        let button = |id: String, label: &'static str, primary: bool| {
            div()
                .id(SharedString::from(id))
                .a11y_button(label)
                .h(px(32.))
                .px_3()
                .flex()
                .items_center()
                .rounded_lg()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                // The solid button: near-white on dark, near-black on light (`--solid`).
                .when(primary, |d| {
                    d.bg(theme.foreground)
                        .text_color(theme.background)
                        .hover(|d| d.opacity(0.9))
                })
                .when(!primary, |d| {
                    d.text_color(theme.muted_foreground)
                        .hover(|d| d.bg(theme.secondary).text_color(theme.foreground))
                })
                .child(label)
        };
        let (allow, always, deny) = (a.req_id.clone(), a.req_id.clone(), a.req_id.clone());
        Some(
            div()
                .id(SharedString::from(format!("ask-{}", self.pane_id)))
                .role(Role::AlertDialog)
                .aria_label(format!("{verb}{what}"))
                .mb_2()
                .p_3()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(16.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(div().flex_none().child(super::ic::ic(
                            if is_plan {
                                "List"
                            } else {
                                super::ic::tool_icon(t.tool_kind)
                            },
                            15.,
                            theme.warning,
                        )))
                        .child(
                            div()
                                .flex_none()
                                .child(verb)
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(what))
                                .flex(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(sub),
                        ),
                )
                .children(preview)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(button(format!("allow-{}", a.req_id), yes, true).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.approve(allow.clone(), ApprovalDecision::Allow, cx)
                            }),
                        ))
                        .when(a.can_always, |d| {
                            d.child(
                                button(format!("always-{}", a.req_id), "Always allow", false)
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "Allow, and remember it the way the agent suggests",
                                        )
                                        .build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.approve(always.clone(), ApprovalDecision::Always, cx)
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .child(button(format!("deny-{}", a.req_id), no, false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.approve(deny.clone(), ApprovalDecision::Deny, cx)
                            }),
                        )),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::message_time;
    use chrono::TimeZone as _;

    #[test]
    fn a_message_time_says_the_day_only_when_it_was_not_today() {
        let tz = chrono::FixedOffset::east_opt(0).unwrap();
        let ms = |y, mo, d, h, mi| {
            tz.with_ymd_and_hms(y, mo, d, h, mi, 5)
                .unwrap()
                .timestamp_millis()
        };
        let now = ms(2026, 12, 14, 18, 0);
        let (label, title) = message_time(&tz, ms(2026, 12, 14, 14, 32), now, "locale").unwrap();
        assert_eq!(label, "14:32");
        assert_eq!(title, "Monday, 14 December 2026, 14:32:05");
        let (l12, _) = message_time(&tz, ms(2026, 12, 14, 14, 32), now, "12h").unwrap();
        assert_eq!(l12, "02:32 PM");
        let (day, _) = message_time(&tz, ms(2026, 12, 3, 9, 5), now, "24h").unwrap();
        assert_eq!(day, "Dec 3, 09:05");
        let (year, _) = message_time(&tz, ms(2025, 1, 2, 9, 5), now, "24h").unwrap();
        assert_eq!(year, "Jan 2, 2025, 09:05");
    }
}
