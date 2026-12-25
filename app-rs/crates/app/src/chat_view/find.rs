//! Find in chat (Ctrl+F / ⌘F; `FindBar.tsx`, `lib/chat-find.ts`): a small bar at the chat's
//! top right; Enter goes to the next match, Shift+Enter the one before, Esc closes it.
//!
//! The transcript is virtualized, so the matches are looked for in the items' text, not in what
//! is drawn: what a row shows (its words, an opened step's output; a folded step shows none).
//! An answer is markdown: it is counted in its text as it reads, and once drawn, marked in what
//! its view rendered, by the match's place among the answer's matches.

use crate::tokens::cpx;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use gpui_kit::component::input::{self, Input, InputEvent, InputState};
use gpui_kit::component::text::{RangeHighlight, RenderedText, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::compose::split_quotes;
pub use wraithgrid_chat::plain::plain_markdown;
use wraithgrid_chat::present::{step_text, tool_verb, turn_footer};
use wraithgrid_chat::slash::{leading_command, split_mentions};
use wraithgrid_chat::ChatItem;

use super::steps::RowPlan;
use super::ChatView;
use crate::a11y::A11y as _;

/// More matches than this are not marked (a one-letter query in a long chat).
pub const FIND_MAX: usize = 999;
/// How long the transcript must be still before the matches are looked for again.
const RESEARCH: Duration = Duration::from_millis(250);
/// A sent text longer than this may not fit the view: the line is scrolled to, not the row.
const LONG: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Index of the text it is in.
    pub node: usize,
    pub start: usize,
    pub end: usize,
}

/// Lower case that keeps each character's length, so offsets found in it hold in the original
/// (a character whose lower case is longer, e.g. "İ", is searched as written).
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

/// Every place `query` occurs in `texts`, ignoring case, in order. A match never spans two
/// texts.
pub fn find_in_texts<S: AsRef<str>>(texts: &[S], query: &str, max: usize) -> Vec<Hit> {
    let q = fold(query);
    let mut hits = Vec::new();
    if q.trim().is_empty() {
        return hits;
    }
    for (node, text) in texts.iter().enumerate() {
        if hits.len() >= max {
            break;
        }
        let hay = fold(text.as_ref());
        let mut from = 0;
        while let Some(at) = hay[from..].find(&q) {
            let start = from + at;
            hits.push(Hit {
                node,
                start,
                end: start + q.len(),
            });
            if hits.len() >= max {
                break;
            }
            from = start + q.len();
        }
    }
    hits
}

/// The next (`forward`) or previous match, wrapping around; None when there are none.
pub fn step_find(cur: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match cur {
        Some(c) if c < total => {
            if forward {
                (c + 1) % total
            } else {
                (c + total - 1) % total
            }
        }
        _ if forward => 0,
        _ => total - 1,
    })
}

/// "3 of 12", "No results", "999+" past the cap.
pub fn find_count(cur: Option<usize>, total: usize) -> String {
    if total == 0 {
        return t!("No results").into();
    }
    let n = if total >= FIND_MAX {
        format!("{FIND_MAX}+")
    } else {
        total.to_string()
    };
    t!(
        "{at} of {n}",
        at = cur.map_or(1, |c| c.min(total - 1) + 1),
        n = n
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Markdown,
}

/// A match in the transcript: the item, which of its texts, where, and its place among that
/// text's matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindHit {
    pub item: usize,
    pub field: usize,
    pub start: usize,
    pub end: usize,
    pub ord: usize,
}

/// Every match of `query` in the items' texts, in reading order, `max` at most.
pub fn search_fields(
    fields: impl IntoIterator<Item = (usize, Vec<(Kind, String)>)>,
    query: &str,
    max: usize,
) -> Vec<FindHit> {
    let mut out = Vec::new();
    if query.trim().is_empty() {
        return out;
    }
    for (item, texts) in fields {
        if out.len() >= max {
            break;
        }
        let plain: Vec<String> = texts
            .into_iter()
            .map(|(k, t)| match k {
                Kind::Plain => t,
                Kind::Markdown => plain_markdown(&t),
            })
            .collect();
        let mut ord = (usize::MAX, 0);
        for h in find_in_texts(&plain, query, max - out.len()) {
            ord = if ord.0 == h.node {
                (h.node, ord.1 + 1)
            } else {
                (h.node, 0)
            };
            out.push(FindHit {
                item,
                field: h.node,
                start: h.start,
                end: h.end,
                ord: ord.1,
            });
        }
    }
    out
}

/// A sent message's texts in the order its bubble draws them: each quote, the `/command`, then
/// each part of the text (a mention chip is not searched: an empty text keeps the places).
pub fn user_fields(text: &str) -> (Vec<String>, Option<String>, Vec<(bool, String)>) {
    let (quotes, body) = split_quotes(text);
    let cmd = leading_command(&body);
    let rest = cmd.as_ref().map_or(body.as_str(), |c| c.rest.as_str());
    let parts = split_mentions(rest)
        .into_iter()
        .map(|p| {
            if p.mention {
                (true, p.text)
            } else {
                (false, p.text.trim().to_string())
            }
        })
        .collect();
    (quotes, cmd.map(|c| format!("/{}", c.name)), parts)
}

/// The tool step's searched texts: its verb and what it ran on, then its output when open.
pub const TOOL_VERB: usize = 0;
pub const TOOL_SUBTITLE: usize = 1;
pub const TOOL_OUTPUT: usize = 2;

/// The find bar and what it found.
pub(super) struct Find {
    input: Entity<InputState>,
    query: String,
    hits: Vec<FindHit>,
    cur: Option<usize>,
    /// What the matches were found in: the query and the transcript's shape.
    found_for: Option<(String, u64)>,
    found_at: Option<Instant>,
    /// A look again once the transcript has been still a moment.
    again: Option<Task<()>>,
    /// After typing or a step: the current match is brought into view once found.
    aim: bool,
    /// A drawn answer's match to scroll to inside it: (item, field, ord), and since when.
    reveal: Option<(usize, usize, usize, Instant)>,
    /// A message to start at (its id), from the search over all chats (#278): its first match
    /// becomes the current one, and it is shown even when nothing in it could be marked.
    start: Option<String>,
    start_row: Option<usize>,
    /// The current match is in a carried-over or long sent text, one row that can be taller
    /// than the view: since when it is being scrolled to, and where it was last painted.
    block: Option<Instant>,
    block_y: Rc<Cell<Option<Pixels>>>,
    view: EntityId,
    _sub: Subscription,
}

/// Answers marked last, by markdown id: for what query and current match, in which rendering.
type Marks = HashMap<String, (String, Option<usize>, RenderedText)>;

#[derive(Default)]
pub(super) struct FindBox {
    bar: Option<Find>,
    marks: Marks,
}

impl ChatView {
    /// Ctrl+F (⌘F): the bar opens, or takes the keys again with its text selected.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.thread.items.is_empty() {
            return;
        }
        if self.find.bar.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Find in chat")));
            let sub = cx.subscribe_in(
                &input,
                window,
                |this, input, e: &InputEvent, _, cx| match e {
                    InputEvent::Change => {
                        let q = input.read(cx).value().to_string();
                        // Enter can report a change that changed nothing: the place stays.
                        if let Some(f) = this.find.bar.as_mut().filter(|f| f.query != q) {
                            f.query = q;
                            f.cur = Some(0);
                            f.aim = true;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => this.find_step(!shift, cx),
                    _ => {}
                },
            );
            self.find.bar = Some(Find {
                input,
                query: String::new(),
                hits: Vec::new(),
                cur: None,
                found_for: None,
                found_at: None,
                again: None,
                aim: false,
                reveal: None,
                start: None,
                start_row: None,
                block: None,
                block_y: Default::default(),
                view: cx.entity_id(),
                _sub: sub,
            });
        }
        if let Some(f) = &self.find.bar {
            let input = f.input.clone();
            input.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
        }
        cx.notify();
    }

    /// A match found by the search over all chats (#278): find opens on it, at message `item`.
    pub fn show_match(
        &mut self,
        item: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let carried = |it: &ChatItem| matches!(it, ChatItem::Handoff { id, .. } if id == item);
        if self.thread.items.iter().any(carried) {
            self.x.cards.opened.insert(item.to_string());
        }
        self.open_find(window, cx);
        if let Some(f) = &mut self.find.bar {
            f.query = text.to_string();
            f.cur = Some(0);
            f.aim = true;
            f.found_for = None;
            f.start = Some(item.to_string());
            let input = f.input.clone();
            input.update(cx, |i, cx| i.set_value(text.to_string(), window, cx));
        }
        cx.notify();
    }

    /// Esc or ×: the marks go and the box has the keys again.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_find(cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    pub(super) fn drop_find(&mut self, cx: &mut Context<Self>) {
        self.find.bar = None;
        self.clear_marks(cx);
    }

    fn clear_marks(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.find.marks).into_keys() {
            if let Some(state) = self.markdown.get(&id) {
                state.update(cx, |s, cx| s.clear_range_highlights(cx));
            }
        }
    }

    /// Debug builds' script: the query typed into the bar.
    pub(super) fn debug_find(&mut self, q: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find.bar {
            let input = f.input.clone();
            f.query = q.to_string();
            f.cur = Some(0);
            f.aim = true;
            input.update(cx, |i, cx| i.set_value(q.to_string(), window, cx));
        }
    }

    pub(super) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find.bar {
            let total = f.hits.len();
            f.cur = step_find(
                f.cur.map(|c| c.min(total.saturating_sub(1))),
                total,
                forward,
            );
            f.aim = true;
        }
        cx.notify();
    }

    /// The transcript's shape: when it changes under an open query, the matches are looked
    /// for again.
    fn find_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let items = &self.thread.items;
        items.len().hash(&mut h);
        if let Some(last) = items.last() {
            last.id().hash(&mut h);
            match last {
                ChatItem::Assistant { text, .. } | ChatItem::Thinking { text, .. } => {
                    text.len().hash(&mut h)
                }
                ChatItem::Tool(t) => {
                    t.output.as_ref().map(|o| o.len()).hash(&mut h);
                    t.subtitle.len().hash(&mut h);
                }
                _ => {}
            }
        }
        let mut opened: Vec<&String> = self.x.cards.opened.iter().collect();
        opened.sort();
        opened.hash(&mut h);
        super::prefs::tools_open().hash(&mut h);
        for r in &self.plan.rows {
            (r.folded, r.skip).hash(&mut h);
        }
        h.finish()
    }

    /// The texts of item `ix` that can be found, as its row shows them.
    fn find_fields(&self, ix: usize, row: &RowPlan, open: &HashSet<String>) -> Vec<(Kind, String)> {
        if row.folded || row.skip {
            return Vec::new();
        }
        let Some(item) = self.thread.items.get(ix) else {
            return Vec::new();
        };
        let plain = |t: &str| (Kind::Plain, t.to_string());
        match item {
            ChatItem::User { id, text, .. } => {
                let (quotes, mut cmd, mut parts) = user_fields(text);
                // Drawn as Markdown: one text, as its view shows it (#271).
                if let Some(sent) = self.sent_md.get(id, &split_quotes(text).1) {
                    cmd = None;
                    parts = vec![(false, sent.plain.clone())];
                }
                quotes
                    .iter()
                    .map(|q| match super::quotes::quoted_code(q) {
                        Some((code, _)) => plain(&code),
                        None => plain(q),
                    })
                    .chain(std::iter::once(plain(cmd.as_deref().unwrap_or(""))))
                    .chain(parts.iter().map(|(m, t)| plain(if *m { "" } else { t })))
                    .collect()
            }
            ChatItem::Assistant { text, .. } => vec![(Kind::Markdown, text.clone())],
            ChatItem::Thinking { id, text } if open.contains(id) => vec![plain(text)],
            ChatItem::Tool(t) => {
                if let Some(plan) = super::plan::plan_of(t) {
                    return vec![(Kind::Markdown, plan)];
                }
                if t.approval.as_ref().is_some_and(|a| a.questions.is_some()) {
                    return Vec::new();
                }
                let cwd = self.setup.cwd.to_string_lossy();
                let home = wraithgrid_core::paths::home_dir();
                // The row's words as drawn (#236): a shell step without its leading `cd`.
                let mut out = vec![
                    plain(tool_verb(t.tool_kind).unwrap_or(&t.name)),
                    plain(&step_text(t, &cwd, &home.to_string_lossy()).text),
                ];
                let opened = open.contains(&format!("tool:{}", t.id))
                    != (t.tool_kind == wraithgrid_chat::ToolKind::Todo
                        || super::prefs::tools_open());
                if let (true, Some(o)) = (opened, &t.output) {
                    out.push(plain(o));
                }
                out
            }
            ChatItem::Handoff { id, text, .. } if open.contains(id) => vec![plain(text)],
            ChatItem::Notice { text, .. } => vec![plain(text)],
            ChatItem::Turn {
                cost_usd,
                duration_ms,
                error,
                ..
            } => match error {
                Some(e) => vec![plain(e)],
                None => vec![plain(
                    &turn_footer(*cost_usd, *duration_ms).unwrap_or_default(),
                )],
            },
            _ => Vec::new(),
        }
    }

    /// Before the frame: the matches again when the query or the transcript changed (the
    /// transcript only once it has been still a moment), and the current one into view.
    pub(super) fn sync_find(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.find.bar else {
            return;
        };
        let key = self.find_key();
        let query = f.query.clone();
        let stale = f.found_for.as_ref() != Some(&(query.clone(), key));
        let same_query = f.found_for.as_ref().is_some_and(|(q, _)| *q == query);
        let recent = f.found_at.is_some_and(|t| t.elapsed() < RESEARCH);
        if stale && same_query && recent {
            // Streaming: look again once it is still.
            if f.again.is_none() {
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(RESEARCH).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(f) = &mut this.find.bar {
                            f.again = None;
                        }
                        cx.notify();
                    });
                });
                if let Some(f) = &mut self.find.bar {
                    f.again = Some(task);
                }
            }
        } else if stale {
            let open = self.x.cards.opened.clone();
            let plan = &self.plan.rows;
            let hits = search_fields(
                (0..self.thread.items.len()).map(|ix| {
                    let row = plan.get(ix).cloned().unwrap_or_default();
                    (ix, self.find_fields(ix, &row, &open))
                }),
                &query,
                FIND_MAX,
            );
            if let Some(f) = &mut self.find.bar {
                f.hits = hits;
                f.found_for = Some((query, key));
                f.found_at = Some(Instant::now());
                let total = f.hits.len();
                f.cur = (total > 0).then(|| f.cur.unwrap_or(0).min(total - 1));
                if let Some(id) = f.start.take() {
                    f.start_row = self.thread.items.iter().position(|it| it.id() == id);
                    let first = f.hits.iter().position(|h| Some(h.item) == f.start_row);
                    f.cur = first.or(f.cur);
                }
            }
        }
        self.aim_find();
        self.scroll_block();
    }

    /// The current match in view: its row, then (an answer) the line it is on.
    fn aim_find(&mut self) {
        let Some(f) = &mut self.find.bar else {
            return;
        };
        if !f.aim || f.found_for.as_ref().is_none_or(|(q, _)| *q != f.query) {
            return;
        }
        f.aim = false;
        let hit = f.cur.and_then(|c| f.hits.get(c)).copied();
        let hit = match f.start_row.take() {
            // The message itself, when its match can't be marked (it runs over a formatting
            // sign, or the find bar counts more than it marks).
            Some(ix) if hit.is_none_or(|h| h.item != ix) => return self.bring_row(ix),
            _ => hit,
        };
        let Some(hit) = hit else {
            return;
        };
        let block = match self.thread.items.get(hit.item) {
            Some(ChatItem::Handoff { .. }) => true,
            Some(ChatItem::User { text, .. }) => text.len() > LONG,
            _ => false,
        };
        if let Some(f) = &mut self.find.bar {
            f.block = block.then(Instant::now);
            f.block_y.set(None);
        }
        let markdown = self
            .find_fields_kind(hit.item, hit.field)
            .is_some_and(|k| k == Kind::Markdown);
        if markdown {
            if let Some(f) = &mut self.find.bar {
                f.reveal = Some((hit.item, hit.field, hit.ord, Instant::now()));
            }
        }
        self.bring_row(hit.item);
    }

    /// Row `ix` in view.
    fn bring_row(&mut self, ix: usize) {
        let shown = self
            .list
            .bounds_for_item(ix)
            .zip(Some(self.list.viewport_bounds()))
            .is_some_and(|(b, v)| b.top() >= v.top() && b.bottom() <= v.bottom());
        if !shown {
            self.x.unstuck = true;
            self.list.pause_following_tail();
            self.list.scroll_to_reveal_item(ix);
        }
    }

    /// The current match of a long text in view, once it was painted (a carried-over one is
    /// still opening in the first frames).
    fn scroll_block(&mut self) {
        let Some(f) = &mut self.find.bar else {
            return;
        };
        let (Some(since), Some(y)) = (f.block, f.block_y.take()) else {
            return;
        };
        let view = self.list.viewport_bounds();
        let edge = cpx(24.);
        let shown = y >= view.top() + edge && y <= view.bottom() - edge;
        if shown || since.elapsed() > Duration::from_secs(2) {
            f.block = None;
        } else {
            self.list.scroll_by(y - view.top() - view.size.height / 3.);
        }
    }

    /// A handoff's text with its matches marked.
    pub(super) fn carried_text(&self, id: &str, text: &str, cx: &App) -> AnyElement {
        match self.thread.items.iter().position(|it| it.id() == id) {
            Some(ix) if self.has_hits(ix, 0) => self.marked(ix, 0, text.to_string(), cx),
            _ => text.to_string().into_any_element(),
        }
    }

    fn find_fields_kind(&self, ix: usize, _field: usize) -> Option<Kind> {
        match self.thread.items.get(ix)? {
            ChatItem::Assistant { .. } => Some(Kind::Markdown),
            ChatItem::User { id, text, .. }
                if self.sent_md.get(id, &split_quotes(text).1).is_some() =>
            {
                Some(Kind::Markdown)
            }
            ChatItem::Tool(t) if super::plan::plan_of(t).is_some() => Some(Kind::Markdown),
            _ => Some(Kind::Plain),
        }
    }

    /// The matches in text `field` of item `ix`, and which of them is current.
    fn hits_in(&self, ix: usize, field: usize) -> (Vec<Range<usize>>, Option<usize>) {
        let Some(f) = &self.find.bar else {
            return (Vec::new(), None);
        };
        let from = f.hits.partition_point(|h| h.item < ix);
        let mut out = Vec::new();
        let mut cur = None;
        for (k, h) in f.hits[from..].iter().enumerate() {
            if h.item != ix {
                break;
            }
            if h.field == field {
                if f.cur == Some(from + k) {
                    cur = Some(out.len());
                }
                out.push(h.start..h.end);
            }
        }
        (out, cur)
    }

    /// Plain text with its matches marked (all amber, the current one stronger).
    pub(super) fn marked(&self, ix: usize, field: usize, text: String, cx: &App) -> AnyElement {
        let styled = self.marked_text(ix, field, text, cx);
        let aimed = self.find.bar.as_ref().and_then(|f| {
            f.block?;
            let hit = f.hits.get(f.cur?)?;
            (hit.item == ix && hit.field == field).then_some((f, hit.start))
        });
        let Some((f, at)) = aimed else {
            return styled.into_any_element();
        };
        // Being scrolled to: it tells where the current match is painted.
        let (y, view, layout) = (f.block_y.clone(), f.view, styled.layout().clone());
        let probe = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if let Some(p) = layout.position_for_index(at) {
                    y.set(Some(p.y));
                    window.on_next_frame(move |_, cx| cx.notify(view));
                }
            },
        );
        div()
            .relative()
            .child(styled)
            .child(probe.absolute().size_0())
            .into_any_element()
    }

    fn marked_text(&self, ix: usize, field: usize, text: String, cx: &App) -> StyledText {
        let (ranges, cur) = self.hits_in(ix, field);
        // A text drawn otherwise than searched (it changed since): nothing marked that isn't
        // in it.
        let fits = |r: &Range<usize>| {
            r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end)
        };
        if ranges.is_empty() || !ranges.iter().all(fits) {
            return StyledText::new(text);
        }
        let warn = cx.theme().warning;
        let marks = ranges.into_iter().enumerate().map(|(k, r)| {
            (
                r,
                HighlightStyle {
                    background_color: Some(warn.opacity(if Some(k) == cur { 0.65 } else { 0.3 })),
                    ..Default::default()
                },
            )
        });
        StyledText::new(text).with_highlights(marks)
    }

    /// Whether text `field` of item `ix` has a match (its row draws it marked).
    pub(super) fn has_hits(&self, ix: usize, field: usize) -> bool {
        self.find.bar.as_ref().is_some_and(|f| {
            let from = f.hits.partition_point(|h| h.item < ix);
            f.hits[from..]
                .iter()
                .take_while(|h| h.item == ix)
                .any(|h| h.field == field)
        })
    }

    /// An answer's matches marked in what its view rendered; the current one scrolled to once.
    pub(super) fn mark_markdown(
        &mut self,
        ix: usize,
        field: usize,
        id: &str,
        state: &Entity<TextViewState>,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = &self.find.bar else {
            return;
        };
        let query = f.query.clone();
        let (_, cur) = self.hits_in(ix, field);
        let rendered = state.read(cx).rendered_text();
        let reveal = f
            .reveal
            .filter(|(i, fl, _, at)| {
                *i == ix && *fl == field && at.elapsed() < Duration::from_secs(2)
            })
            .map(|(_, _, ord, _)| ord);
        let want = (query.clone(), cur, rendered.clone());
        let same = self.find.marks.get(id) == Some(&want);
        if same && reveal.is_none() {
            return;
        }
        let hits = find_in_texts(&[rendered.as_str()], &query, FIND_MAX);
        let warn = cx.theme().warning;
        // A match drawn differently than counted: the current mark falls on the nearest one.
        let cur = cur.map(|c| c.min(hits.len().saturating_sub(1)));
        if !same {
            let marks: Vec<RangeHighlight> = hits
                .iter()
                .enumerate()
                .map(|(k, h)| {
                    RangeHighlight::new(
                        h.start..h.end,
                        warn.opacity(if Some(k) == cur { 0.65 } else { 0.3 }),
                    )
                })
                .collect();
            state.update(cx, |s, cx| {
                if marks.is_empty() {
                    s.clear_range_highlights(cx);
                } else {
                    let _ = s.set_range_highlights(marks, cx);
                }
            });
            self.find.marks.insert(id.to_string(), want);
        }
        if let Some(ord) = reveal {
            // Not parsed yet: tried again next frame.
            if let Some(h) = hits.get(ord.min(hits.len().saturating_sub(1))) {
                let range = h.start..h.end;
                state.update(cx, |s, cx| {
                    let _ = s.reveal_range(range, cx);
                });
                if let Some(f) = &mut self.find.bar {
                    f.reveal = None;
                }
            }
        }
    }

    /// The bar at the chat's top right (`chat-find`): the field, "3 of 12", ↑ ↓ ×.
    pub(super) fn find_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.bar.as_ref()?;
        let theme = cx.theme().clone();
        let total = f.hits.len();
        let count = if f.query.trim().is_empty() {
            String::new()
        } else {
            find_count(f.cur, total)
        };
        let focused = f
            .input
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let fa = crate::theme::faint(cx);
        // The label for screen readers, the title with its key (`FindBar.tsx`).
        let button = |id: &'static str,
                      label: &'static str,
                      tip: &'static str,
                      glyph: &'static str,
                      on: bool| {
            div()
                .id(id)
                .a11y_button(label)
                .size(cpx(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(12.))
                .text_color(theme.muted_foreground)
                .when(on, |d| {
                    d.cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            theme.secondary,
                            crate::tokens::r2(),
                        ))
                        .hover(|d| d.text_color(theme.foreground))
                })
                .when(!on, |d| d.opacity(0.4))
                .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                .child(super::ic::ic(glyph, 14., theme.muted_foreground))
        };
        Some(
            div()
                .id(SharedString::from(format!("find-{}", self.pane_id)))
                .role(Role::Search)
                .aria_label(t!("Find in chat"))
                .occlude()
                .absolute()
                .top(cpx(8.))
                .right(cpx(16.))
                .h(cpx(32.))
                .pl(cpx(10.))
                .pr(cpx(4.))
                .flex()
                .items_center()
                .gap(cpx(2.))
                // `.chat-find`: radius `--sheet-r` (12), a `--line2` ring, `--fa` when focused.
                .rounded(crate::tokens::r3())
                .bg(theme.popover)
                .border_1()
                .border_color(if focused { fa } else { theme.input })
                .text_size(cpx(12.))
                .capture_action(cx.listener(|this, _: &input::Escape, window, cx| {
                    this.close_find(window, cx);
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .w(cpx(180.))
                        .child(Input::new(&f.input).appearance(false).text_size(cpx(13.))),
                )
                .child(
                    div()
                        .id("find-n")
                        .min_w(cpx(64.))
                        .px(cpx(6.))
                        // `.chat-find-n`: `--fa`; read out as it changes.
                        .role(Role::Status)
                        .text_color(fa)
                        .text_right()
                        .whitespace_nowrap()
                        .child(count),
                )
                .child(
                    button(
                        "find-prev",
                        t!("Previous match"),
                        t!("Previous (Shift+Enter)"),
                        "ArrowUp",
                        total > 0,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
                )
                .child(
                    button(
                        "find-next",
                        t!("Next match"),
                        t!("Next (Enter)"),
                        "ArrowDown",
                        total > 0,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
                )
                .child(
                    button(
                        "find-close",
                        t!("Close find"),
                        t!("Close (Esc)"),
                        "Close",
                        true,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn finds_every_place_ignoring_case() {
        let hits = find_in_texts(&["Order orders", "no", "ORDER"], "order", FIND_MAX);
        assert_eq!(
            hits,
            vec![
                Hit {
                    node: 0,
                    start: 0,
                    end: 5
                },
                Hit {
                    node: 0,
                    start: 6,
                    end: 11
                },
                Hit {
                    node: 2,
                    start: 0,
                    end: 5
                },
            ]
        );
        assert!(find_in_texts(&["x"], "  ", FIND_MAX).is_empty());
        assert_eq!(find_in_texts(&["aaaa"], "a", 3).len(), 3);
        // Offsets stay in the original even where lower case would grow it.
        let h = find_in_texts(&["İx order"], "order", FIND_MAX);
        assert_eq!(&"İx order"[h[0].start..h[0].end], "order");
    }

    #[test]
    fn steps_wrap_and_count_reads() {
        assert_eq!(step_find(None, 3, true), Some(0));
        assert_eq!(step_find(None, 3, false), Some(2));
        assert_eq!(step_find(Some(2), 3, true), Some(0));
        assert_eq!(step_find(Some(0), 3, false), Some(2));
        assert_eq!(step_find(Some(1), 0, true), None);
        assert_eq!(find_count(Some(2), 12), "3 of 12");
        assert_eq!(find_count(None, 0), "No results");
        assert_eq!(find_count(Some(0), FIND_MAX), "1 of 999+");
    }

    #[test]
    fn markdown_is_searched_as_it_reads() {
        let md = "### Step\n\n**Fixed.** `GET /orders` [the docs](http://x/orders)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```ts\nconst orders = 1\n```\n- one\n1. two";
        let plain = plain_markdown(md);
        assert!(plain.contains("Step\n"));
        assert!(plain.contains("Fixed. GET /orders the docs"));
        assert!(!plain.contains("http"));
        assert!(plain.contains("const orders = 1"));
        assert!(plain.contains("\none\ntwo\n"));
        assert!(!plain.contains("---"));
        let hits = search_fields(
            [
                (0, vec![(Kind::Plain, "orders here".to_string())]),
                (3, vec![(Kind::Markdown, md.to_string())]),
            ],
            "orders",
            FIND_MAX,
        );
        assert_eq!(hits.len(), 3);
        assert_eq!((hits[1].item, hits[1].ord), (3, 0));
        assert_eq!((hits[2].item, hits[2].ord), (3, 1));
    }

    #[test]
    fn a_message_is_searched_as_its_bubble_draws_it() {
        let (quotes, cmd, parts) = user_fields("> quoted\n\n/review look at @src/a.ts now");
        assert_eq!(quotes, ["quoted"]);
        assert_eq!(cmd.as_deref(), Some("/review"));
        assert_eq!(parts[0], (false, "look at".to_string()));
        assert!(parts[1].0);
        assert_eq!(parts[2], (false, "now".to_string()));
    }
}
