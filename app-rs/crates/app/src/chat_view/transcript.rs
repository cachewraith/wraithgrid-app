//! The conversation itself (`Item` and the first screen of ChatView.tsx): messages with
//! their chips and images, answers with Copy, notices and turn footers. Tool calls, the
//! approval over the box and Claude's questions are the shared cards (`cards.rs`). How each
//! row is worded is the chat crate's `present` module.

use std::sync::Arc;

use gpui_kit::base::SelectableText;
use gpui_kit::component::text::TextView;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::split_quotes;
use wraithgrid_chat::present::turn_footer;
use wraithgrid_chat::{ChatItem, ItemLevel};

use super::cards::CardHost as _;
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
        .tooltip(|window, cx| crate::tooltip::tip("Copy code").build(window, cx))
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
            .tooltip(move |window, cx| crate::tooltip::tip(title.clone()).build(window, cx))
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
                ChatItem::Tool(t) => {
                    let live = self.plan.rows.get(ix).is_some_and(|r| r.current);
                    Some(match super::plan::plan_of(t) {
                        Some(plan) => self.plan_card(ix, t, &plan, live, cx),
                        None => super::cards::tool_card(self, ix, t, live, cx),
                    })
                }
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
        let group = SharedString::from(format!("um-{id}"));
        // With Markdown in it, one view draws the whole text (#271); find counts it as the
        // first of the parts.
        let known = self.sent_md.get(id, &split_quotes(text).1);
        // A code block says nothing of its width to the bubble around it (its lines would wrap
        // at the words' width): the bubble takes all it may have.
        let wide = known.as_ref().is_some_and(|s| s.wide);
        let sent = known.map(|sent| {
            let md = super::sent::tinted(&sent, cx);
            let state = self.markdown(id, &md, cx);
            self.mark_markdown(ix, quotes.len() + 1, id, &state, cx);
            let width = self.md_width(id);
            super::sent::sent_view(&state, &md, group.clone(), width, cx)
        });
        let (cmd, text_parts) = match sent {
            Some(_) => (None, Vec::new()),
            None => (cmd, text_parts),
        };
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
        // A path is one long word: `min_w_0` lets its chip shrink to the bubble and break
        // anywhere, on its tint, instead of running past the edge (#262).
        let chip = |k: usize, label: String, mention: bool| {
            let tip = SharedString::from(label.clone());
            div()
                .id(SharedString::from(format!("uchip-{id}-{k}")))
                .min_w_0()
                .max_w_full()
                .px_1()
                .rounded_sm()
                .bg(if mention {
                    theme.info.opacity(0.15)
                } else {
                    theme.primary.opacity(0.15)
                })
                .font_family(crate::terminal::mono(cx))
                // As the words beside it, also when the window is zoomed.
                .text_size(px(14.))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(label)
        };
        // The texts' places as find counts them: the quotes, the command, then the parts.
        let q = quotes.len();
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(c) = cmd {
            parts.push(chip(0, c, false).into_any_element());
        }
        for (k, (mention, part)) in text_parts.into_iter().enumerate() {
            let field = q + 1 + k;
            parts.push(if mention {
                chip(k + 1, part, true).into_any_element()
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
        let bubble = (!parts.is_empty()
            || sent.is_some()
            || tiles.is_some()
            || count.is_some()
            || cards.is_none())
        .then(|| {
            div()
                .min_w_0()
                .max_w_full()
                .when(wide, |d| d.w_full())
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
                .children(sent)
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
            .tooltip(|window, cx| crate::tooltip::tip("Rewind to here").build(window, cx))
            .child(super::ic::ic("Rewind", 14., crate::theme::faint(cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_rewind(rw_id.clone(), rw_text.clone(), window, cx)
            }));
        // `.cmsg.user`: Rewind at the bubble's foot, 4px from it; the time (#234) before it.
        div()
            .group(group.clone())
            .flex()
            .justify_end()
            .items_end()
            .gap_1()
            .children(message_time_el(id, at, cx))
            .child(
                div()
                    .mb(px(2.))
                    .child(self.save_prompt_button(id, text, group, cx)),
            )
            .child(div().mb(px(2.)).child(rewind))
            .child(
                // `.cmsg-col`: max-width min(85%, 600px).
                div()
                    .min_w_0()
                    .max_w(relative(0.85))
                    .when(wide, |d| d.flex_1())
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .min_w_0()
                            .when(wide, |d| d.flex_1())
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
        // Streaming: a word at a time (#240); the thread keeps all of it.
        let shown = self.paced(id, text, streaming, cx);
        let linked = super::file_links::with_links(shown, text, streaming);
        let state = self.markdown(id, &linked, cx);
        self.mark_markdown(ix, 0, id, &state, cx);
        let size = super::prefs::chat_size(cx);
        let theme = cx.theme().clone();
        let copied = self.x.cards.copied.as_deref() == Some(id);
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
                        super::file_links::on_links(
                            super::ic::md(TextView::new(&state), text, cx),
                            cx,
                        )
                        .selectable(true)
                        .code_block_actions({
                            let (hover, w) = (group.clone(), width.get());
                            move |block, _, cx| {
                                code_copy(block.code(), block.lang(), Some(hover.clone()), w, cx)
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
        super::cards::answer_tool(id, label, icon, on, cx)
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
                        // A pill on one line; a note of more keeps its corners.
                        .rounded(px(13.))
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
}

/// The chat draws the shared cards (`cards.rs`) with its Find marks, its runs' folders and
/// its box's width.
impl super::cards::CardHost for ChatView {
    fn card_key(&self) -> &str {
        &self.pane_id
    }
    fn card_thread(&self) -> &wraithgrid_chat::ChatThread {
        &self.thread
    }
    fn card_session(&self) -> Option<&wraithgrid_chat::ChatSession> {
        self.session.as_ref()
    }
    fn answered(&mut self) {
        self.save();
    }
    fn card_cwd(&self) -> String {
        self.setup.cwd.to_string_lossy().into_owned()
    }
    fn card_cli(&self, _: &App) -> (String, String) {
        let name = self
            .current_choice()
            .map_or_else(|| self.setup.cli.clone(), |a| a.name.clone());
        (self.setup.cli.clone(), name)
    }
    fn cards(&self) -> &super::cards::CardState {
        &self.x.cards
    }
    fn cards_mut(&mut self) -> &mut super::cards::CardState {
        &mut self.x.cards
    }
    const FULL_ACCESS_NOTE: &'static str = "Full access lets agy run every command and edit without asking in this chat, new conversations here included, until you pick another mode.";
    fn card_setup(&self) -> &super::ChatSetup {
        &self.setup
    }
    fn access(&self) -> &super::denied::Access {
        &self.access
    }
    fn access_mut(&mut self) -> &mut super::denied::Access {
        &mut self.access
    }
    fn retry_denied(&mut self, text: String, full: bool, cx: &mut Context<Self>) {
        self.retry_with(text, full, cx);
    }
    fn dismiss_denied(&mut self, cx: &mut Context<Self>) {
        self.thread.denied.clear();
        self.turn_end_waiting(cx);
        cx.notify();
    }
    fn card_markdown(
        &mut self,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Entity<gpui_kit::component::text::TextViewState> {
        self.markdown(id, text, cx)
    }
    fn card_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }
    fn card_marked(&self, ix: usize, field: usize, text: String, cx: &App) -> AnyElement {
        self.marked(ix, field, text, cx)
    }
    fn card_has_hits(&self, ix: usize, field: usize) -> bool {
        self.has_hits(ix, field)
    }
    fn card_dir(&self, ix: usize) -> String {
        self.plan
            .rows
            .get(ix)
            .map(|r| r.dir.clone())
            .unwrap_or_default()
    }
    fn card_width(&self) -> f32 {
        self.box_w.get()
    }
    fn open_file(
        &mut self,
        target: wraithgrid_files::link::Target,
        near: Option<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(super::ChatViewEvent::OpenFile { target, near });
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
