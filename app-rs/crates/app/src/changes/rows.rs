//! One row of the Changes panel's lists: file cards (`.df`) made of a header, the discard
//! confirm, and the body's lines (unified, or split old | new, with line numbers drawn beside
//! the code), the plain lists of files without a diff, and the notes between.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::t;

use wraithgrid_git::{DiffLineKind, DiffStatus};

use super::diff::{expand_tabs, FileView, Plain, Row, RowKind, SplitRow, SplitSide, Src};
use super::ui::{self, z, Btn, Pal};
use super::{can_discard, is_new, ChangesPanel};
use crate::a11y::A11y as _;

/// `.df-body`: 11.5 px JetBrains Mono at 1.55.
fn code() -> f32 {
    crate::chat_view::ic::code_size(11.5)
}
fn line() -> f32 {
    code() * 1.55
}
/// One `ch` of the code font (JetBrains Mono advances 0.6 em).
fn ch() -> f32 {
    code() * 0.6
}

/// The card a row belongs to, drawn: the code fill, rounded at the card's ends.
fn card(row: Row, p: &Pal) -> Div {
    let r = crate::tokens::radius(crate::tokens::R2);
    // A file's name and the plain lists sit on the panel itself; only code has a ground.
    let flat = matches!(
        row.kind,
        RowKind::Head(..)
            | RowKind::Ask(..)
            | RowKind::PlainHead(_)
            | RowKind::PlainItem(..)
            | RowKind::PlainAsk(..)
            | RowKind::PlainEnd(_)
    );
    let top = matches!(row.kind, RowKind::BodyPad(_, _, true) | RowKind::Binary(..));
    div()
        .w_full()
        .when(!flat, |d| d.bg(p.code).overflow_hidden())
        .when(top, |d| d.rounded_t(r))
        .when(row.last && !flat, |d| d.rounded_b(r))
}

/// A changed file's row: a quiet fill under the pointer.
fn file_row(group: &SharedString, p: &Pal) -> Div {
    div()
        .group(group.clone())
        .relative()
        .h(z(crate::tokens::ROW))
        .flex()
        .items_center()
        .min_w(px(0.))
        .text_size(z(crate::tokens::TEXT_UI))
        .child(crate::motion::glow(
            None,
            p.fill,
            crate::tokens::radius(crate::tokens::R2),
        ))
}

/// A row's buttons, at its end over what it says there.
fn row_tools(tools: Vec<AnyElement>) -> Div {
    div()
        .absolute()
        .right(z(2.))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .gap(z(2.))
        .children(tools)
}

/// The file's name, then its folder, faint: the name stays when there is no room for both.
fn name_and_dir(name: String, dir: String, p: &Pal) -> Div {
    // A renamed file reads "old → new": the icon is the new name's.
    let kind = name.rsplit([' ', '/']).next().unwrap_or(&name);
    let icon = crate::file_icons::file(kind, 16., p.mu);
    let words = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_baseline()
        .gap(z(8.))
        .child(div().flex_none().max_w_full().truncate().child(name))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(z(crate::tokens::TEXT_META))
                .text_color(p.fa)
                .child(dir),
        );
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap(z(6.))
        .child(icon)
        .child(words)
}

/// Git's letter for what happened to a file.
fn letter_mark(letter: &str, p: &Pal) -> Div {
    let color = match letter {
        "A" | "U" => p.dadd,
        "D" => p.ddel,
        _ => p.warn,
    };
    div()
        .flex_none()
        .w(z(12.))
        .text_center()
        .font_family(crate::fonts::mono())
        .text_size(z(12.))
        .text_color(color)
        .child(letter.to_string())
}

/// A row's place in the list: the body's side padding, and the gap under a card or note.
pub fn place(row: Row, inner: impl IntoElement) -> Div {
    let gap = (row.last && !matches!(row.kind, RowKind::Head(..)))
        || matches!(
            row.kind,
            RowKind::What | RowKind::Note(_) | RowKind::FootNote
        );
    div()
        .w_full()
        .px(z(8.))
        .when(gap, |d| d.pb(z(8.)))
        .child(inner)
}

/// How far a unified body scrolls sideways (px at `scale`): until the longest line's end is
/// in view.
fn hscroll_max(f: &FileView, scale: f32) -> f32 {
    ((f.cols as f32 + 2. * f.digits as f32) * ch() + 26. - 160.).max(0.) * scale
}

/// The sideways scrollbar's thumb on a `track` px wide track, for a body that scrolls `max` px
/// and is at `at`: its left edge and width (at least 24 px).
fn hbar_thumb(track: f32, max: f32, at: f32) -> (f32, f32) {
    if track <= 0. || max <= 0. {
        return (0., track.max(0.));
    }
    let w = (track * track / (track + max)).clamp(24_f32.min(track), track);
    ((track - w) * (at / max).clamp(0., 1.), w)
}

/// A drag of a unified body's scrollbar thumb: where it started and how far one px moves the body.
#[derive(Clone, Copy)]
pub(super) struct HDrag {
    src: Src,
    file: usize,
    x0: f32,
    at0: f32,
    per_px: f32,
}

impl ChangesPanel {
    /// The Changes tab's row `ix`.
    pub(super) fn body_row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let p = ui::pal(cx);
        if let RowKind::Pad(h) = row.kind {
            return div().h(z(h as f32)).into_any_element();
        }
        place(row, self.card_row(row, &p, window, cx)).into_any_element()
    }

    /// A row's own drawing, without its place in the list (History indents its cards).
    pub(super) fn card_row(
        &mut self,
        row: Row,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row.kind {
            RowKind::Pad(h) => div().h(z(h as f32)).into_any_element(),
            RowKind::What => self.what_row(p).into_any_element(),
            RowKind::Note(n) => ui::empty(self.note_text(n), p).into_any_element(),
            RowKind::FootNote => div()
                .px(z(2.))
                .child(ui::hint(
                    t!("New files git doesn\u{2019}t track yet are under Uncommitted."),
                    false,
                    p,
                ))
                .into_any_element(),
            RowKind::Head(src, i) => card(row, p)
                .child(self.file_head(src, i, p, cx))
                .into_any_element(),
            RowKind::Ask(_, _) | RowKind::PlainAsk(_, _) => card(row, p)
                .child(self.discard_ask(p, cx))
                .into_any_element(),
            RowKind::Binary(_, _) => card(row, p)
                .child(
                    div()
                        .px(z(12.))
                        .py(z(10.))
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .child(t!("Binary file")),
                )
                .into_any_element(),
            // Under a unified body that runs past the card, its sideways scrollbar.
            RowKind::BodyPad(src, i, false) if !self.prefs.split => {
                let bar = self.hbar(src, i, p, window, cx);
                card(row, p)
                    .h(z(if bar.is_some() { 12. } else { 4. }))
                    .children(bar)
                    .into_any_element()
            }
            RowKind::BodyPad(_, _, _) => card(row, p).h(z(4.)).into_any_element(),
            RowKind::Line(src, i, l) => {
                let inner = self
                    .files_of(src)
                    .get(i)
                    .map(|f| unified_line(f, l, p))
                    .unwrap_or_else(|| div().into_any_element());
                self.line_opens(card(row, p), src, i, l, cx)
                    .child(self.commentable(row.kind, inner, p, cx))
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, window, cx| {
                        this.scroll_sideways(src, i, e, window, cx)
                    }))
                    .into_any_element()
            }
            RowKind::Pair(src, i, r) => {
                let inner = self
                    .files_of(src)
                    .get(i)
                    .map(|f| split_row(f, r, p))
                    .unwrap_or_else(|| div().into_any_element());
                let l = self.files_of(src).get(i).and_then(|f| pair_line(f, r));
                self.line_opens(card(row, p), src, i, l.unwrap_or(usize::MAX), cx)
                    .child(self.commentable(row.kind, inner, p, cx))
                    .into_any_element()
            }
            RowKind::PlainHead(kind) => {
                let (title, n) = match kind {
                    Plain::NotShown => (t!("Not shown"), self.not_shown.len()),
                    Plain::Untracked => (t!("Untracked"), self.untracked.len()),
                };
                card(row, p)
                    .child(
                        div()
                            .h(z(28.))
                            .mt(z(8.))
                            .px(z(8.))
                            .flex()
                            .items_center()
                            .gap(z(6.))
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(title)
                            .child(n.to_string()),
                    )
                    .into_any_element()
            }
            RowKind::PlainItem(kind, i) => card(row, p)
                .child(self.plain_item(kind, i, p, cx))
                .into_any_element(),
            RowKind::PlainEnd(_) => card(row, p).h(z(6.)).into_any_element(),
            kind @ (RowKind::Comment(_) | RowKind::CommentBox | RowKind::CommentRest(_)) => {
                card(row, p)
                    .child(self.comment_row(kind, p, cx))
                    .into_any_element()
            }
        }
    }

    /// A unified body scrolls sideways (a trackpad's sideways swipe, or Shift and the wheel);
    /// an up-and-down wheel is the list's.
    fn scroll_sideways(
        &mut self,
        src: Src,
        i: usize,
        e: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let d = e.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let dx = if e.modifiers.shift && dx == 0. {
            dy
        } else {
            dx
        };
        if dx == 0. || (dx.abs() < dy.abs() && !e.modifiers.shift) {
            return;
        }
        let scale = f32::from(window.rem_size()) / 16.;
        let Some(f) = self.file_mut(src, i) else {
            return;
        };
        cx.stop_propagation();
        // Far enough that the longest line's end comes into view.
        let max = hscroll_max(f, scale);
        let next = (f.hscroll - dx).clamp(0., max);
        if next != f.hscroll {
            f.hscroll = next;
            cx.notify();
        }
    }

    fn file_mut(&mut self, src: Src, i: usize) -> Option<&mut FileView> {
        match src {
            Src::Work => self.work.get_mut(i),
            Src::Source => match self.src.as_mut().and_then(|l| l.value.as_mut()) {
                Some(Ok(d)) => d.files.get_mut(i),
                _ => None,
            },
            Src::Commit => self.hist.file_mut(i),
        }
    }

    /// A unified body's sideways scrollbar (its lines never wrap, as in a `<pre>`): a thin
    /// track with a thumb to drag; a click on the track brings the thumb there. None when the
    /// longest line fits.
    fn hbar(
        &self,
        src: Src,
        i: usize,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let f = self.files_of(src).get(i)?;
        let max = hscroll_max(f, f32::from(window.rem_size()) / 16.);
        if max <= 0. {
            return None;
        }
        let track = f.bar.get().map_or(0., |b| f32::from(b.size.width));
        let (x, w) = hbar_thumb(track, max, f.hscroll);
        let held = self.hdrag.is_some_and(|d| d.src == src && d.file == i);
        let drawn = f.bar.clone();
        Some(
            div()
                .id(SharedString::from(format!("df-hbar-{src:?}-{i}")))
                .group("df-hbar")
                .relative()
                .mx(z(6.))
                .mt(z(3.))
                .h(z(6.))
                .cursor_default()
                .child(
                    canvas(
                        move |b, window, cx| {
                            if drawn.get() != Some(b) {
                                drawn.set(Some(b));
                                // The thumb is sized from this: draw again.
                                crate::page::redraw_soon(window, cx);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(x))
                        .w(px(w))
                        .rounded_full()
                        .bg(p.tx.opacity(if held { 0.32 } else { 0.18 }))
                        .group_hover("df-hbar", |s| s.bg(p.tx.opacity(0.28))),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.hbar_down(src, i, f32::from(e.position.x), window, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// Pressed on a scrollbar: on the thumb it starts a drag; elsewhere on the track the thumb
    /// first centres on the pointer.
    fn hbar_down(
        &mut self,
        src: Src,
        i: usize,
        x: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = f32::from(window.rem_size()) / 16.;
        let Some(f) = self.file_mut(src, i) else {
            return;
        };
        let Some(b) = f.bar.get() else { return };
        let max = hscroll_max(f, scale);
        let (left, track) = (f32::from(b.origin.x), f32::from(b.size.width));
        let (tx, tw) = hbar_thumb(track, max, f.hscroll);
        let room = (track - tw).max(1.);
        let at = x - left;
        if at < tx || at > tx + tw {
            f.hscroll = ((at - tw / 2.) / room * max).clamp(0., max);
        }
        self.hdrag = Some(HDrag {
            src,
            file: i,
            x0: x,
            at0: f.hscroll,
            per_px: max / room,
        });
        cx.notify();
    }

    /// The pointer moved while a scrollbar thumb is held (the panel's `on_mouse_move`).
    pub(super) fn hbar_drag(
        &mut self,
        x: f32,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.hdrag else { return };
        if !pressed {
            self.hdrag = None;
            return cx.notify();
        }
        let scale = f32::from(window.rem_size()) / 16.;
        let Some(f) = self.file_mut(d.src, d.file) else {
            return;
        };
        let max = hscroll_max(f, scale);
        let next = (d.at0 + (x - d.x0) * d.per_px).clamp(0., max);
        if next != f.hscroll {
            f.hscroll = next;
            cx.notify();
        }
    }

    /// `.dp-what`: what a read-only source compares, and its counts.
    fn what_row(&self, p: &Pal) -> Div {
        let Some(Ok(d)) = self.src.as_ref().and_then(|l| l.value.as_ref()) else {
            return div();
        };
        let (a, r) = super::diff::totals(&d.files);
        div()
            .flex()
            .items_center()
            .gap(z(8.))
            .px(z(2.))
            .text_size(z(12.))
            .text_color(p.mu)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .child(d.what.clone()),
            )
            .when(!d.files.is_empty(), |d| d.child(ui::counts(a, r, p)))
    }

    /// `.df-top`: the include box, the header that opens and closes the file, and discard.
    fn file_head(&mut self, src: Src, i: usize, p: &Pal, cx: &mut Context<Self>) -> Div {
        let Some(f) = self.files_of(src).get(i) else {
            return div();
        };
        let path = f.file.path.clone();
        let open = f.open;
        let editable = src == Src::Work && !self.pane.as_ref().is_some_and(|p| p.remote);
        let change = if editable {
            self.change(&path).cloned()
        } else {
            None
        };
        let name = f.name.clone();
        let dir = f.dir.trim_end_matches('/').to_string();
        let title = match &f.file.old_path {
            Some(old) => format!("{old} \u{2192} {path}"),
            None => path.clone(),
        };
        let (letter, what) = match f.file.status {
            DiffStatus::Modified => ("M", t!("changed")),
            DiffStatus::Added => ("A", t!("added")),
            DiffStatus::Deleted => ("D", t!("deleted")),
            DiffStatus::Renamed => ("R", t!("renamed")),
        };
        let (added, removed) = (f.file.added, f.file.removed);
        let comments = self.comments_in(src, i, open);
        let group = SharedString::from(format!("df-{src:?}-{i}"));
        let tools: Vec<AnyElement> = self
            .open_file_button(src, i, &group, p, cx)
            .into_iter()
            .chain(self.open_diff_button(src, i, &group, p, cx))
            .chain(
                change
                    .clone()
                    .filter(can_discard)
                    .map(|c| self.discard_button(&c, &group, i, p, cx)),
            )
            .collect();
        let has_tools = !tools.is_empty();
        let head = div()
            .id(SharedString::from(format!("df-hd-{src:?}-{i}")))
            .role(Role::Button)
            .aria_label(format!("{title}, {what}"))
            .aria_expanded(open)
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .pl(z(4.))
            .pr(z(8.))
            .flex()
            .items_center()
            .gap(z(6.))
            .cursor_pointer()
            .child(crate::motion::chevron(
                format!("df-chev-{src:?}-{path}"),
                open,
                crate::icons::named_or_blank("Chevron", z(12.), p.fa),
            ))
            .child(name_and_dir(name, dir, p))
            .children(comments.map(|n| ui::comment_count(n, p)))
            // The file's own buttons take this place under the pointer.
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .when(has_tools, |d| {
                        d.group_hover(group.clone(), |s| s.opacity(0.))
                    })
                    .child(ui::counts(added, removed, p))
                    .child(letter_mark(letter, p)),
            )
            .tooltip(move |window, cx| crate::tooltip::tip(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(src, i, cx)));
        let on = !self.left_out.contains(&path);
        // In a tab nothing is committed: no boxes there.
        file_row(&group, p)
            .when_some(change.filter(|_| !self.own_tab), |d, c| {
                let path = c.path.clone();
                d.child(
                    div().ml(z(8.)).mr(z(2.)).child(
                        ui::checkbox(
                            SharedString::from(format!("df-inc-{i}")),
                            t!("Include {path} in the commit", path = c.path),
                            on,
                            p,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.include(path.clone(), !on, cx)),
                        ),
                    ),
                )
            })
            .child(head)
            .child(row_tools(tools))
    }

    /// `.df-x`: discard (or delete a new file), shown when the card is hovered.
    fn discard_button(
        &self,
        c: &wraithgrid_git::GitChange,
        group: &SharedString,
        i: usize,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = c.path.clone();
        let (icon, tip) = if is_new(c) {
            ("Trash", t!("Delete file"))
        } else {
            ("Rewind", t!("Discard changes"))
        };
        let label = t!("Discard changes in {path}", path = c.path);
        let fill2 = p.fill2;
        div()
            .id(SharedString::from(format!("df-x-{}-{i}", group)))
            .a11y_button(label)
            .size(z(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r1())
            .cursor_pointer()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(crate::motion::glow(None, fill2, crate::tokens::r1()))
            .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
            .child(ui::icon(icon, true, p.mu))
            .on_click(cx.listener(move |this, _, _, cx| this.ask_discard(&path, cx)))
            .into_any_element()
    }

    /// A plain list's file: its box, its path, and discard.
    fn plain_item(&mut self, kind: Plain, i: usize, p: &Pal, cx: &mut Context<Self>) -> Div {
        let list = match kind {
            Plain::NotShown => &self.not_shown,
            Plain::Untracked => &self.untracked,
        };
        let Some(c) = list.get(i).cloned() else {
            return div();
        };
        let editable = !self.pane.as_ref().is_some_and(|p| p.remote);
        let on = !self.left_out.contains(&c.path);
        let group = SharedString::from(format!("dl-{kind:?}-{i}"));
        let path = c.path.clone();
        let tools: Vec<AnyElement> = self
            .plain_open_button(&c, &group, p, cx)
            .into_iter()
            .chain((editable && can_discard(&c)).then(|| self.discard_button(&c, &group, i, p, cx)))
            .collect();
        let whole = c.path.trim_end_matches('/');
        let (dir, name) = whole.rsplit_once('/').unwrap_or(("", whole));
        let letter = if c.status == "?" {
            "U"
        } else {
            c.status.as_str()
        };
        file_row(&group, p)
            .when(editable && !self.own_tab, |d| {
                d.child(
                    div().ml(z(8.)).mr(z(2.)).child(
                        ui::checkbox(
                            SharedString::from(format!("dl-inc-{kind:?}-{i}")),
                            t!("Include {path} in the commit", path = c.path),
                            on,
                            p,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.include(path.clone(), !on, cx)),
                        ),
                    ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    // Under the names of the files with a diff, past their chevron.
                    .pl(z(22.))
                    .pr(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(name_and_dir(name.to_string(), dir.to_string(), p))
                    .child(
                        div()
                            .flex_none()
                            .when(!tools.is_empty(), |d| {
                                d.group_hover(group.clone(), |s| s.opacity(0.))
                            })
                            .child(letter_mark(letter, p)),
                    ),
            )
            .child(row_tools(tools))
    }

    /// `.dp-ask.df-ask`: names the file before its changes go; a refusal stays to be read.
    fn discard_ask(&mut self, p: &Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(d) = self.discard.as_ref() else {
            return div().id("df-ask");
        };
        let c = &d.change;
        let text = match &d.error {
            Some(e) => e.clone(),
            None if is_new(c) => t!(
                "Delete {path}? It is in no commit, so it cannot be brought back.",
                path = c.path
            ),
            None => t!(
                "Discard the changes in {path}{ignore_ws}? This cannot be undone.",
                path = c.path,
                ignore_ws = if self.prefs.ignore_ws {
                    t!(", hidden whitespace changes too")
                } else {
                    ""
                }
            ),
        };
        let err = d.error.is_some();
        let keep = if err {
            t!("Close")
        } else if is_new(c) {
            t!("Keep file")
        } else {
            t!("Keep changes")
        };
        let go = if is_new(c) {
            t!("Delete file")
        } else {
            t!("Discard changes")
        };
        let busy = d.busy;
        div()
            .id("df-ask")
            .role(Role::Alert)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(z(6.))
            .px(z(10.))
            .py(z(8.))
            .border_b_1()
            .border_color(p.hair)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(z(13.))
                    .text_color(if err { p.err } else { p.tx })
                    .child(text),
            )
            .child(
                ui::btn("df-keep", keep, Btn::Ghost, true, p)
                    .on_click(cx.listener(|this, _, _, cx| this.close_discard(cx))),
            )
            .when(!err, |d| {
                d.child(
                    ui::btn("df-discard", go, Btn::Danger, !busy, p).when(!busy, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.run_discard(cx)))
                    }),
                )
            })
    }
}

/// `.dl-no`: a line number, right-aligned in the file's digit width (`+18px`, or `+8px` for
/// the second column of a unified line).
fn line_no(n: Option<u32>, digits: usize, extra: f32, p: &Pal) -> Div {
    div()
        .flex_none()
        .w(z(digits as f32 * ch() + extra))
        .pr(z(8.))
        .text_right()
        .text_color(p.fa)
        .child(n.map(|n| n.to_string()).unwrap_or_default())
}

fn code_line() -> Div {
    div()
        .w_full()
        .flex()
        .min_h(z(line()))
        .font_family(crate::fonts::mono())
        .text_size(z(code()))
        .line_height(z(line()))
}

/// A header or `\ No newline` line, full width and unwrapped; `shift`: how far the unified
/// body is scrolled sideways.
fn full_line(kind: DiffLineKind, text: &str, shift: f32, p: &Pal) -> AnyElement {
    code_line()
        .pl(z(10.))
        .pr(z(12.))
        .ml(px(-shift))
        .when(kind == DiffLineKind::Hunk, |d| d.pt(z(4.)).text_color(p.fa))
        .when(kind != DiffLineKind::Hunk, |d| d.text_color(p.fa))
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .child(text.to_string()),
        )
        .into_any_element()
}

/// A unified line: old and new numbers, the sign, the code.
pub(crate) fn unified_line(f: &FileView, l: usize, p: &Pal) -> AnyElement {
    let Some(line) = f.file.lines.get(l) else {
        return div().into_any_element();
    };
    let (bg, sign) = match line.kind {
        DiffLineKind::Hunk | DiffLineKind::Meta => {
            return full_line(line.kind, &line.text, f.hscroll, p)
        }
        DiffLineKind::Add => (Some((p.add_bg, p.dadd)), '+'),
        DiffLineKind::Del => (Some((p.del_bg, p.ddel)), '-'),
        DiffLineKind::Ctx => (None, ' '),
    };
    let no = f.nos.get(l).copied().unwrap_or_default();
    let text = format!("{sign}{}", expand_tabs(&line.text, 1));
    // `.dl-add` / `.dl-del`: the line on `--dadd-bg` in `--dadd` (Settings → Diff colors).
    code_line()
        .text_color(p.tx)
        .when_some(bg, |d, (bg, ink)| d.bg(bg).text_color(ink))
        .child(
            div()
                .flex()
                .flex_none()
                .ml(px(-f.hscroll))
                .whitespace_nowrap()
                .child(line_no(no.old, f.digits, 18., p))
                .child(line_no(no.new, f.digits, 8., p))
                .child(div().flex_none().pr(z(12.)).child(text)),
        )
        .into_any_element()
}

/// The line a split row stands for: the new side's, else the old one's.
fn pair_line(f: &FileView, r: usize) -> Option<usize> {
    match f.split.get(r)? {
        SplitRow::Pair { left, right } => right.or(*left).map(|s| s.line),
        SplitRow::Full(l) => Some(*l),
    }
}

/// One side of a split row; None is the side that has no line there (`.dl-gap`).
fn split_side(f: &FileView, side: Option<SplitSide>, del: bool, p: &Pal) -> Div {
    let half = div().w(relative(0.5)).min_w(px(0.)).flex().text_color(p.tx);
    let Some(s) = side else {
        return half.bg(p.tx.opacity(0.03));
    };
    let text = f
        .file
        .lines
        .get(s.line)
        .map(|l| expand_tabs(&l.text, 0))
        .unwrap_or_default();
    half.when(s.changed, |d| {
        if del {
            d.bg(p.del_bg).text_color(p.ddel)
        } else {
            d.bg(p.add_bg).text_color(p.dadd)
        }
    })
    .child(line_no(s.n, f.digits, 18., p))
    .child(div().flex_1().min_w(px(0.)).pr(z(12.)).child(text))
}

fn split_row(f: &FileView, r: usize, p: &Pal) -> AnyElement {
    match f.split.get(r) {
        Some(SplitRow::Full(l)) => f
            .file
            .lines
            .get(*l)
            .map(|line| full_line(line.kind, &line.text, 0., p))
            .unwrap_or_else(|| div().into_any_element()),
        Some(SplitRow::Pair { left, right }) => code_line()
            .child(split_side(f, *left, true, p))
            .child(split_side(f, *right, false, p))
            .into_any_element(),
        None => div().into_any_element(),
    }
}

#[cfg(test)]
mod hbar_tests {
    use super::hbar_thumb;

    #[test]
    fn the_thumb_shows_how_much_is_in_view_and_where() {
        // Twice as wide as the track: half of it, at the start, the middle and the end.
        assert_eq!(hbar_thumb(400., 400., 0.), (0., 200.));
        assert_eq!(hbar_thumb(400., 400., 200.), (100., 200.));
        assert_eq!(hbar_thumb(400., 400., 400.), (200., 200.));
        // Never thinner than 24 px, never past the end.
        assert_eq!(hbar_thumb(100., 100_000., 0.).1, 24.);
        assert_eq!(hbar_thumb(100., 100_000., 1e9), (76., 24.));
        // Nothing to scroll, or not drawn yet.
        assert_eq!(hbar_thumb(300., 0., 0.), (0., 300.));
        assert_eq!(hbar_thumb(0., 50., 10.), (0., 0.));
    }
}
