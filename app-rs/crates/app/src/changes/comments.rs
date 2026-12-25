//! Comments on diff lines (#272): the + beside a line and the lines chosen with it (by dragging
//! or with the arrow keys), the comments under their lines, and the bar that puts them all in a
//! chat's message box as one message. What a comment is, where its lines went and the message
//! are `wraithgrid_git::comments`; this only draws and keeps the choice. They belong to the
//! folder: a chat, its account or its CLI may change, the comments stay.

use std::collections::HashMap;
use wraithgrid_i18n::t;

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_core::paths::{current_user_data_dir, home_dir};
use wraithgrid_git::comments::{
    lines_label, load, message, on_side, pick, place_of, plain_path, save, spot, track, widen, At,
    Comment, Side, State, Track, View,
};
use wraithgrid_git::{DiffLineKind, GitCli};

use super::diff::{push_card, FileView, Row, RowKind, SplitRow, Src};
use super::ui::{self, z, Btn, Pal};
use super::{ChangesPanel, Source, Tab};
use crate::a11y::A11y as _;
use crate::shell::hand_over::HandOver;

/// Lines of the diff being chosen on one side of one file: `a` where it began, `b` where it is.
#[derive(Clone, Debug, PartialEq)]
struct Sel {
    src: Src,
    file: usize,
    path: String,
    side: Side,
    a: usize,
    b: usize,
    /// The numbers it covers.
    range: (u32, u32),
}

/// The comment being written: a new one, or (`edit`) one of the list.
struct Draft {
    comment: Comment,
    edit: bool,
    input: Entity<TextareaState>,
    _sub: Subscription,
}

pub struct Comments {
    /// The folder they are kept under.
    folder: String,
    list: Vec<Comment>,
    tracks: HashMap<String, Track>,
    sel: Option<Sel>,
    pub(super) dragging: bool,
    draft: Option<Draft>,
    /// Scroll to the box at the next build of the rows.
    reveal: bool,
    /// The lines take the keyboard (Tab): arrows choose, Enter comments.
    focus: FocusHandle,
    /// Which chat, asked when several are open on the folder: id and title.
    choose: Option<Vec<(String, String)>>,
    busy: bool,
    error: Option<String>,
    /// The last save failed: the file is behind the list.
    unsaved: bool,
}

fn home() -> String {
    home_dir().to_string_lossy().into_owned()
}

impl Comments {
    pub fn new(cwd: &std::path::Path, cx: &mut Context<ChangesPanel>) -> Comments {
        let mut c = Comments {
            folder: String::new(),
            list: vec![],
            tracks: HashMap::new(),
            sel: None,
            dragging: false,
            draft: None,
            reveal: false,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            choose: None,
            busy: false,
            error: None,
            unsaved: false,
        };
        c.open(cwd, cx);
        // Closing the panel keeps what was being typed.
        cx.on_release(|this: &mut ChangesPanel, cx| {
            this.comments.keep_draft(cx);
        })
        .detach();
        c
    }

    pub fn take_keys(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// The panel shows `cwd` now: its comments, unless they are open already.
    pub fn open(&mut self, cwd: &std::path::Path, cx: &App) {
        let folder = cwd.to_string_lossy().into_owned();
        self.sel = None;
        self.dragging = false;
        self.choose = None;
        if folder == self.folder {
            return;
        }
        self.keep_draft(cx);
        self.list = load(&current_user_data_dir(), &folder, &home());
        self.tracks.clear();
        self.error = None;
        self.unsaved = false;
        self.folder = folder;
    }

    /// The list as the file has it: another window's panel on this folder writes it too (#280).
    /// Read before every change, which then goes by the comment's id. True when it is another.
    pub fn reread(&mut self) -> bool {
        // What could not be written is only here.
        if self.unsaved {
            return false;
        }
        let now = load(&current_user_data_dir(), &self.folder, &home());
        let other = now != self.list;
        self.list = now;
        other
    }

    fn save(&mut self) {
        let r = save(&current_user_data_dir(), &self.folder, &home(), &self.list);
        self.unsaved = r.is_err();
        self.error = r.err().map(|e| t!("Comments not saved: {e}", e = e));
    }

    /// Everything to look up in the files: the list and a new comment being written.
    pub fn to_track(&self) -> Vec<Comment> {
        let new = self.draft.as_ref().filter(|d| !d.edit);
        self.list
            .iter()
            .chain(new.map(|d| &d.comment))
            .cloned()
            .collect()
    }

    /// Where the lines are now; whether anything moved. A comment made since is not in `new`.
    pub fn take_tracks(&mut self, new: HashMap<String, Track>) -> bool {
        let mut moved = false;
        for (id, t) in new {
            moved |= self.tracks.get(&id) != Some(&t);
            self.tracks.insert(id, t);
        }
        moved
    }

    /// Ends the writing: the text (when there is any) becomes the comment's.
    fn keep_draft(&mut self, cx: &App) {
        let Some(d) = self.draft.take() else {
            return;
        };
        let text = d.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.reread();
        match self.list.iter_mut().find(|c| c.id == d.comment.id) {
            // Changed words go out again.
            Some(c) if c.text != text => {
                c.text = text;
                c.state = State::Open;
            }
            Some(_) => return,
            None => self.list.push(Comment { text, ..d.comment }),
        }
        self.save();
    }

    fn open_count(&self) -> usize {
        let open = |c: &&Comment| c.state == State::Open;
        self.list.iter().filter(open).count()
    }

    /// There is something of ours to show even when the diff is empty.
    pub fn any(&self) -> bool {
        !self.list.is_empty() || self.draft.is_some()
    }

    fn spot(&self, c: &Comment, view: &View, files: &[FileView]) -> Option<(usize, usize)> {
        let made = c.made();
        let track = self.tracks.get(&c.id).unwrap_or(&made);
        spot(
            c,
            track,
            view,
            files.iter().map(|f| (&f.file, f.nos.as_slice())),
        )
    }

    /// The panel's rows with the comments in: each under its lines, the others in a card at the
    /// end, and the box where the comment written is.
    pub fn weave(&mut self, rows: Vec<Row>, view: &View, files: &[FileView]) -> Vec<Row> {
        if rows.is_empty() || !self.any() {
            return rows;
        }
        let editing = self.draft.as_ref().map(|d| d.comment.id.as_str());
        let mut under: HashMap<(usize, usize), Vec<RowKind>> = HashMap::new();
        let mut rest = vec![];
        let mut put = |c: &Comment, kind: RowKind| match self.spot(c, view, files) {
            Some(at) if files[at.0].open => under.entry(at).or_default().push(kind),
            // Closed files show how many they have (`count_in`), the box must be reached.
            Some(_) if kind != RowKind::CommentBox => {}
            _ => rest.push(kind),
        };
        for (i, c) in self.list.iter().enumerate() {
            put(
                c,
                if editing == Some(c.id.as_str()) {
                    RowKind::CommentBox
                } else {
                    RowKind::Comment(i)
                },
            );
        }
        if let Some(d) = self.draft.as_ref().filter(|d| !d.edit) {
            put(&d.comment, RowKind::CommentBox);
        }
        let mut out = weave_in(rows, files, under);
        if !rest.is_empty() {
            let end = out.pop();
            let shown = rest.len();
            rest.insert(0, RowKind::CommentRest(shown));
            push_card(&mut out, rest);
            out.extend(end);
        }
        out
    }

    /// The row to scroll to after a build: the box just opened.
    pub fn take_reveal(&mut self, rows: &[Row]) -> Option<usize> {
        if !std::mem::take(&mut self.reveal) {
            return None;
        }
        rows.iter().position(|r| r.kind == RowKind::CommentBox)
    }

    /// How many unresolved comments a file has in this view (its header, when it is closed).
    pub fn count_in(&self, file: usize, view: &View, files: &[FileView]) -> usize {
        self.list
            .iter()
            .filter(|c| c.state != State::Resolved)
            .filter(|c| self.spot(c, view, files).is_some_and(|(f, _)| f == file))
            .count()
    }

    /// The numbers marked on one side of a file: those being chosen, or commented on now.
    fn marked(&self, src: Src, i: usize, f: &FileView, side: Side) -> Option<(u32, u32)> {
        if let Some(d) = self.draft.as_ref().filter(|_| !self.dragging) {
            let (path, a, b) = place_of(&d.comment, self.tracks.get(&d.comment.id));
            let at = d.comment.at.side() == side && path == path_on(f, side);
            return at.then_some((a, b));
        }
        let s = self.sel.as_ref()?;
        (s.src == src && s.file == i && s.side == side && s.path == f.file.path).then_some(s.range)
    }
}

/// The file's name on a side of its diff, as the disk has it.
fn path_on(f: &FileView, side: Side) -> String {
    plain_path(match side {
        Side::Old => f.file.old_path.as_deref().unwrap_or(&f.file.path),
        Side::New => &f.file.path,
    })
}

/// Puts each of `under` after the row that shows its file's line, unified or split.
fn weave_in(
    rows: Vec<Row>,
    files: &[FileView],
    mut under: HashMap<(usize, usize), Vec<RowKind>>,
) -> Vec<Row> {
    let mut out = Vec::with_capacity(rows.len() + under.len());
    for row in rows {
        out.push(row);
        let (file, lines) = match row.kind {
            RowKind::Line(_, i, l) => (i, [Some(l), None]),
            RowKind::Pair(_, i, r) => (i, sides(&files[i], r)),
            _ => continue,
        };
        for l in lines.into_iter().flatten() {
            let kinds = under.remove(&(file, l)).unwrap_or_default();
            out.extend(kinds.into_iter().map(Row::plain));
        }
    }
    out
}

/// The lines a split row has on the left and on the right.
fn sides(f: &FileView, r: usize) -> [Option<usize>; 2] {
    match f.split.get(r) {
        Some(SplitRow::Pair { left, right }) => [left.map(|s| s.line), right.map(|s| s.line)],
        _ => [None, None],
    }
}

/// The side a unified line is commented on: a removed one's old side, else the new.
fn unified_side(f: &FileView, l: usize) -> Option<Side> {
    match f.file.lines.get(l)?.kind {
        DiffLineKind::Del => Some(Side::Old),
        DiffLineKind::Add | DiffLineKind::Ctx => Some(Side::New),
        DiffLineKind::Hunk | DiffLineKind::Meta => None,
    }
}

fn number(f: &FileView, l: usize, side: Side) -> Option<u32> {
    on_side(f.file.lines.get(l)?.kind, *f.nos.get(l)?, side)
}

/// The line a row has for the keyboard: in the unified view whatever side it is on (`only`
/// keeps to one, while more lines are taken in), in the split view the chosen side's.
fn key_line(row: &Row, files: &[FileView], side: Side, only: bool) -> Option<(usize, usize, Side)> {
    match row.kind {
        RowKind::Line(_, i, l) => {
            let f = files.get(i)?;
            if only {
                number(f, l, side).map(|_| (i, l, side))
            } else {
                unified_side(f, l).map(|s| (i, l, s))
            }
        }
        RowKind::Pair(_, i, r) => {
            let [left, right] = sides(files.get(i)?, r);
            let l = if side == Side::Old { left } else { right };
            l.map(|l| (i, l, side))
        }
        _ => None,
    }
}

impl ChangesPanel {
    /// The diff the Changes tab shows, as comments know it.
    pub(super) fn comment_view(&self) -> View {
        match (self.source, &self.picked) {
            (Source::Uncommitted, _) => View::Uncommitted,
            (Source::Commit, Some(p)) => View::Commit(p.sha.clone()),
            _ => View::Since,
        }
    }

    fn comment_src(&self) -> Src {
        match self.source {
            Source::Uncommitted => Src::Work,
            _ => Src::Source,
        }
    }

    /// The rows with the comments in (`rebuild`).
    pub(super) fn weave_comments(&mut self, rows: Vec<Row>) -> Vec<Row> {
        let view = self.comment_view();
        let src = self.comment_src();
        let files: &[FileView] = match src {
            Src::Work => &self.work,
            _ => match self.src.as_ref().and_then(|l| l.value.as_ref()) {
                Some(Ok(d)) => &d.files,
                _ => &[],
            },
        };
        // Files that changed under a choice may have other lines there.
        if let Some(s) = &self.comments.sel {
            let same = s.src == src
                && files.get(s.file).is_some_and(|f| {
                    f.file.path == s.path
                        && pick(&f.file, &f.nos, s.side, s.a, s.b)
                            .is_some_and(|p| (p.start, p.end) == s.range)
                });
            if !same {
                self.comments.sel = None;
                self.comments.dragging = false;
            }
        }
        self.comments.weave(rows, &view, files)
    }

    /// The comments a closed file hides; None when it is open or has none.
    pub(super) fn comments_in(&self, src: Src, i: usize, open: bool) -> Option<usize> {
        if open || src == Src::Commit {
            return None;
        }
        let files = self.files_of(src);
        let n = self.comments.count_in(i, &self.comment_view(), files);
        (n > 0).then_some(n)
    }

    /// A diff line's row with what comments need over it: the marked lines, and the + that
    /// starts one. Only where the diff is the panel's own (History opens a commit's here).
    pub(super) fn commentable(
        &self,
        row: RowKind,
        inner: AnyElement,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (src, i, zones) = match row {
            RowKind::Line(src, i, l) => {
                let side = self.files_of(src).get(i).and_then(|f| unified_side(f, l));
                (src, i, vec![(side, Some(l), 0., 1.)])
            }
            RowKind::Pair(src, i, r) => {
                let Some(f) = self.files_of(src).get(i) else {
                    return inner;
                };
                let [left, right] = sides(f, r);
                (
                    src,
                    i,
                    vec![
                        (Some(Side::Old), left, 0., 0.5),
                        (Some(Side::New), right, 0.5, 0.5),
                    ],
                )
            }
            _ => return inner,
        };
        let Some(f) = self.files_of(src).get(i).filter(|_| src != Src::Commit) else {
            return inner;
        };
        let zones: Vec<AnyElement> = zones
            .into_iter()
            .filter_map(|(side, l, left, width)| {
                let (side, l) = (side?, l?);
                let n = number(f, l, side)?;
                let on = self
                    .comments
                    .marked(src, i, f, side)
                    .is_some_and(|(a, b)| (a..=b).contains(&n));
                let id = format!("dc-{src:?}-{i}-{l}-{side:?}");
                let group = SharedString::from(id.clone());
                let mark = p.tx.opacity(0.09);
                Some(
                    div()
                        .id(group.clone())
                        .group(group.clone())
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(left))
                        .w(relative(width))
                        .when(on, |d| {
                            d.bg(mark).border_l_2().border_color(p.tx.opacity(0.5))
                        })
                        .when(self.comments.dragging, |d| {
                            d.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    this.choose_to(src, i, l, cx);
                                }
                            }))
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-add")))
                                .a11y_button(t!("Comment on {n}", n = lines_label(n, n)))
                                .absolute()
                                .left(z(1.))
                                .top(z(1.))
                                .size(z(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(crate::tokens::r1())
                                .bg(p.solid)
                                .opacity(0.)
                                .cursor_pointer()
                                .group_hover(group, |s| s.opacity(1.))
                                .child(match crate::icons::named("Plus", z(12.), p.on_solid) {
                                    Some(svg) => svg.into_any_element(),
                                    None => div().into_any_element(),
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        window.prevent_default();
                                        this.choose_from(src, i, l, side, cx);
                                        this.comments.dragging = this.comments.sel.is_some();
                                    }),
                                ),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        div()
            .relative()
            .w_full()
            .child(inner)
            .children(zones)
            .into_any_element()
    }

    /// Lines `a` to `b` of a file are the ones chosen (when that side has any there).
    fn choose_lines(
        &mut self,
        src: Src,
        file: usize,
        side: Side,
        (a, b): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        let sel = self.files_of(src).get(file).and_then(|f| {
            let p = pick(&f.file, &f.nos, side, a, b)?;
            Some(Sel {
                src,
                file,
                path: f.file.path.clone(),
                side,
                a,
                b,
                range: (p.start, p.end),
            })
        });
        if sel.is_some() && sel != self.comments.sel {
            self.comments.sel = sel;
            cx.notify();
        }
    }

    fn choose_from(&mut self, src: Src, i: usize, l: usize, side: Side, cx: &mut Context<Self>) {
        self.comments.sel = None;
        self.choose_lines(src, i, side, (l, l), cx);
    }

    /// The pointer, held since the +, is over another line: up to there, in the same file.
    fn choose_to(&mut self, src: Src, i: usize, l: usize, cx: &mut Context<Self>) {
        let Some(s) = self.comments.sel.clone() else {
            return;
        };
        if s.src == src && s.file == i && s.b != l {
            self.choose_lines(src, i, s.side, (s.a, l), cx);
        }
    }

    /// The pointer let go: the box opens under the lines.
    pub(super) fn choose_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.comments.dragging) {
            self.write_comment(window, cx);
        }
    }

    fn write_box(
        &mut self,
        comment: Comment,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.comments.keep_draft(cx);
        let text = comment.text.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("What should change here?"))
                .auto_grow(2, 10)
                .default_value(text)
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut ChangesPanel, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.end_comment(true, window, cx),
                // The box grows with its text: its row is measured again.
                InputEvent::Change => {
                    this.touch();
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |s, cx| s.focus(window, cx));
        self.comments.draft = Some(Draft {
            comment,
            edit,
            input,
            _sub: sub,
        });
        self.comments.reveal = true;
        self.touch();
        cx.notify();
    }

    /// Opens the box for the chosen lines.
    fn write_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.comments.sel.take() else {
            return;
        };
        let view = self.comment_view();
        let Some((path, picked)) = self.files_of(s.src).get(s.file).and_then(|f| {
            let p = pick(&f.file, &f.nos, s.side, s.a, s.b)?;
            Some((path_on(f, s.side), p))
        }) else {
            return;
        };
        let comment = Comment {
            id: wraithgrid_core::ids::new_id("dc"),
            at: view.at(s.side),
            path,
            start: picked.start,
            end: picked.end,
            text: String::new(),
            state: State::Open,
            anchor: picked.anchor,
            head: None,
        };
        // The file around the lines, read while the comment is typed.
        let (cwd, mut c) = (self.cwd.clone(), comment.clone());
        cx.spawn(async move |this, cx| {
            let c = cx
                .background_spawn(async move {
                    widen(&GitCli::default(), &cwd, &mut c);
                    c
                })
                .await;
            let _ = this.update(cx, |this, _| this.comments.widened(c));
        })
        .detach();
        self.write_box(comment, false, window, cx);
    }

    fn edit_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.comments.list.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        self.write_box(c, true, window, cx);
    }

    /// The box closes, with its text kept or not; the lines take the keyboard back.
    fn end_comment(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if keep {
            self.comments.keep_draft(cx);
        } else {
            self.comments.draft = None;
        }
        window.focus(&self.comments.focus, cx);
        self.touch();
        cx.notify();
    }

    fn set_comment(&mut self, id: &str, state: Option<State>, cx: &mut Context<Self>) {
        self.comments.reread();
        match state {
            None => self.comments.list.retain(|c| c.id != id),
            Some(state) => {
                for c in self.comments.list.iter_mut().filter(|c| c.id == id) {
                    c.state = state;
                }
            }
        }
        self.comments.save();
        self.touch();
        cx.notify();
    }

    /// The keyboard on the lines: arrows move (Shift takes more in), left and right change side
    /// in the split view, Enter or C writes, Escape lets go.
    fn lines_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if !self.comments.focus.is_focused(window) || m.control || m.alt || m.platform {
            return;
        }
        let side = self.comments.sel.as_ref().map_or(Side::New, |s| s.side);
        match e.keystroke.key.as_str() {
            "up" => self.step_line(false, m.shift, side, cx),
            "down" => self.step_line(true, m.shift, side, cx),
            "left" if self.prefs.split => self.other_side(Side::Old, cx),
            "right" if self.prefs.split => self.other_side(Side::New, cx),
            "enter" | "c" if self.comments.sel.is_some() => self.write_comment(window, cx),
            "escape" if self.comments.sel.is_some() => {
                self.comments.sel = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn step_line(&mut self, down: bool, more: bool, side: Side, cx: &mut Context<Self>) {
        let src = self.comment_src();
        let sel = self.comments.sel.clone();
        let files = self.files_of(src);
        let more = more && sel.is_some();
        let line = |ix: usize| {
            let l = key_line(self.rows.get(ix)?, files, side, more)?;
            Some((ix, l))
        };
        // From where it is; the first time, from the top of what is on screen.
        let from = sel.as_ref().and_then(|s| {
            self.rows.iter().position(|r| match r.kind {
                RowKind::Line(_, i, l) => (i, l) == (s.file, s.b),
                RowKind::Pair(_, i, r) => i == s.file && sides(&files[i], r).contains(&Some(s.b)),
                _ => false,
            })
        });
        let next = match (from, down) {
            (None, _) => (self.list.logical_scroll_top().item_ix..self.rows.len()).find_map(line),
            (Some(ix), true) => (ix + 1..self.rows.len()).find_map(line),
            (Some(ix), false) => (0..ix).rev().find_map(line),
        };
        let Some((ix, (file, l, side))) = next else {
            return;
        };
        match sel.filter(|_| more) {
            // Past the file's end, or its hunk's (`pick` stops there): as far as it goes.
            Some(s) if s.file != file => return,
            Some(s) => {
                let before = s.range;
                self.choose_lines(src, file, s.side, (s.a, l), cx);
                if self
                    .comments
                    .sel
                    .as_ref()
                    .is_some_and(|n| n.range == before)
                {
                    self.comments.sel = Some(s);
                    return;
                }
            }
            None => self.choose_lines(src, file, side, (l, l), cx),
        }
        self.list.scroll_to_reveal_item(ix);
    }

    /// The same row's line on the other side of the split view.
    fn other_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(s) = self.comments.sel.clone().filter(|s| s.side != side) else {
            return;
        };
        let line = self.files_of(s.src).get(s.file).and_then(|f| {
            let row = (0..f.split.len()).find(|r| sides(f, *r).contains(&Some(s.b)))?;
            sides(f, row)[usize::from(side == Side::New)]
        });
        if let Some(l) = line {
            self.choose_lines(s.src, s.file, side, (l, l), cx);
        }
    }

    /// The list of lines as one Tab stop.
    pub(super) fn comment_keys(&self, list: AnyElement, p: &Pal, cx: &mut Context<Self>) -> Div {
        let ring = p.tx.opacity(0.5);
        div().flex_1().min_h(px(0.)).flex().flex_col().child(
            div()
                .id("dp-lines")
                .role(Role::Group)
                .aria_label(t!(
                    "Changed lines. Arrow keys choose lines, Enter comments on them"
                ))
                .track_focus(&self.comments.focus)
                .focus_visible(move |s| s.shadow(crate::a11y::ring_shadow(ring)))
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .on_key_down(cx.listener(Self::lines_key))
                .child(list),
        )
    }

    /// Send: the chat is asked for when several are open on the folder; the comments' lines are
    /// looked up once more, and the message lands in the chat's box.
    fn send_comments(&mut self, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.comments.busy {
            return;
        }
        self.comments.keep_draft(cx);
        self.comments.error = None;
        self.touch();
        let folder = match &self.pane {
            Some(p) => p.cwd.clone(),
            None => self.cwd.display().to_string(),
        };
        let panel = cx.entity().downgrade();
        let shown = self.pane.as_ref().map(|p| p.id.clone());
        if to.is_none() {
            return self.with_shell_window(window, cx, move |s, window, cx| {
                let mut there = s.chats_in_folder(&folder);
                // The chat in front first.
                there.sort_by_key(|(id, _)| shown.as_ref() != Some(id));
                let _ = panel.update(cx, |this, cx| {
                    if there.len() > 1 {
                        this.comments.choose = Some(there);
                        cx.notify();
                    } else {
                        // One chat, or none yet (a new one opens): nothing to ask.
                        let to = there.pop().map(|(id, _)| id);
                        this.hand_comments(folder, to, window, cx);
                    }
                });
            });
        }
        self.hand_comments(folder, to, window, cx);
    }

    fn hand_comments(
        &mut self,
        folder: String,
        to: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = |c: &&Comment| c.state == State::Open;
        let list: Vec<Comment> = self.comments.list.iter().filter(open).cloned().collect();
        self.comments.choose = None;
        cx.notify();
        if list.is_empty() {
            return;
        }
        self.comments.busy = true;
        let cwd = self.cwd.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (list, tracks) = cx
                .background_spawn(async move {
                    let t = track(&GitCli::default(), &cwd, &list);
                    (list, t)
                })
                .await;
            let text = message(&list.iter().collect::<Vec<_>>(), &tracks);
            let _ = this.update_in(cx, |this, window, cx| {
                this.comments.busy = false;
                cx.notify();
                let panel = cx.entity().downgrade();
                this.with_shell_window(window, cx, move |s, window, cx| {
                    let what = HandOver {
                        folder,
                        pane: to,
                        text,
                    };
                    let r = s.hand_over(&what, window, cx);
                    let _ = panel.update(cx, |this, cx| this.comments_handed(&list, r, cx));
                });
            });
        })
        .detach();
    }

    fn comments_handed(
        &mut self,
        list: &[Comment],
        r: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        match r {
            Ok(_) => {
                self.comments.reread();
                for c in &mut self.comments.list {
                    // One changed meanwhile did not go out as it reads now.
                    if list.iter().any(|s| s.id == c.id && s.text == c.text) {
                        c.state = State::Sent;
                    }
                }
                self.comments.save();
            }
            Err(e) => self.comments.error = Some(e),
        }
        self.touch();
        cx.notify();
    }

    /// The bar over the footer: how many go out, which chat, and clearing the ones done.
    pub(super) fn comments_bar(&self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let c = &self.comments;
        if self.tab != Tab::Changes || (c.list.is_empty() && c.error.is_none()) {
            return None;
        }
        let (open, ring) = (c.open_count(), p.tx.opacity(0.5));
        let done = c.list.len() - open;
        let bar = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(z(6.))
            .px(z(10.))
            .py(z(8.))
            .border_t_1()
            .border_color(p.line)
            .children(c.error.clone().map(|e| ui::hint(e, true, p)));
        if let Some(chats) = &c.choose {
            let rows = chats.iter().map(|(id, title)| {
                let (id, hover) = (id.clone(), p.fill);
                div()
                    .id(SharedString::from(format!("dc-to-{id}")))
                    .a11y_button(t!("Send to {title}", title = title))
                    .tab_ring(ring)
                    .flex_none()
                    .h(z(30.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(crate::tokens::r2())
                    .text_size(z(13.))
                    .cursor_pointer()
                    .child(crate::motion::glow(None, hover, crate::tokens::r2()))
                    .child(ui::icon("Chat", true, p.mu))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(title.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.send_comments(Some(id.clone()), window, cx)
                    }))
            });
            return Some(
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .px(z(8.))
                                .text_size(z(13.))
                                .text_color(p.mu)
                                .child(t!("Which chat on this folder?")),
                        )
                        .child(
                            ui::btn("dc-to-none", t!("Cancel"), Btn::Ghost, true, p)
                                .tab_ring(ring)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.comments.choose = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("dc-to")
                        .role(Role::Group)
                        .aria_label(t!("Chats on this folder"))
                        .max_h(z(180.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(rows),
                ),
            );
        }
        let can = open > 0 && !c.busy;
        let label = match open {
            1 => t!("Send 1 comment to chat").to_string(),
            n => t!("Send {n} comments to chat", n = n),
        };
        Some(
            bar.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .when(open > 0, |d| {
                        d.child(
                            ui::btn("dc-send", label, Btn::Plain, can, p).when(can, |b| {
                                b.tab_ring(ring)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_comments(None, window, cx)
                                    }))
                            }),
                        )
                    })
                    .child(div().flex_1())
                    .when(done > 0, |d| {
                        let label = t!("Clear {done} sent or resolved", done = done);
                        d.child(
                            ui::btn("dc-clear", label, Btn::Ghost, true, p)
                                .tab_ring(ring)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.comments.reread();
                                    this.comments.list.retain(|c| c.state == State::Open);
                                    this.comments.save();
                                    this.touch();
                                    cx.notify();
                                })),
                        )
                    }),
            ),
        )
    }

    /// A comment (or the card's title for those that are not in this diff).
    pub(super) fn comment_row(&self, kind: RowKind, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        match kind {
            RowKind::CommentBox => self.comment_box(p, cx),
            RowKind::CommentRest(n) => div()
                .h(z(36.))
                .px(z(12.))
                .flex()
                .items_center()
                .text_size(z(13.))
                .child(div().flex_1().child(t!("Comments not in this diff")))
                .child(n.to_string())
                .into_any_element(),
            RowKind::Comment(i) => match self.comments.list.get(i) {
                Some(c) => {
                    // One hairline between comments that follow each other.
                    let at = self.rows.iter().position(|r| r.kind == kind);
                    let next = at.and_then(|at| self.rows.get(at + 1)).map(|r| r.kind);
                    let more = matches!(next, Some(RowKind::Comment(_) | RowKind::CommentBox));
                    self.one_comment(c, !more, p, cx)
                }
                None => div().into_any_element(),
            },
            _ => div().into_any_element(),
        }
    }

    fn one_comment(&self, c: &Comment, ends: bool, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let track = self.comments.tracks.get(&c.id);
        let outdated = track == Some(&Track::Outdated);
        let (path, start, end) = place_of(c, track);
        let files = self.files_of(self.comment_src());
        let shown = self.comments.spot(c, &self.comment_view(), files).is_some();
        let lines = lines_label(start, end);
        let place = if shown {
            let mut l = lines.clone();
            l[..1].make_ascii_uppercase();
            l
        } else {
            let of = match &c.at {
                At::Work => String::new(),
                At::Head | At::Before => t!(", removed").into(),
                At::Commit { sha, .. } => t!(", commit {sha}", sha = sha.get(..7).unwrap_or(sha)),
            };
            format!("{path}, {lines}{of}")
        };
        let resolved = c.state == State::Resolved;
        let tag = |text: &'static str, ink: Hsla| div().flex_none().text_color(ink).child(text);
        let ring = p.tx.opacity(0.5);
        let button = |what: &str, icon: &str, label: &str| {
            ui::icon_btn(
                SharedString::from(format!("dc-{what}-{}", c.id)),
                icon,
                label.to_string(),
                true,
                p,
            )
            .tab_ring(ring)
        };
        type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
        let set = |state: Option<State>, cx: &mut Context<Self>| -> Click {
            let id = c.id.clone();
            Box::new(cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.set_comment(&id, state, cx)
            }))
        };
        let quote = c.anchor.quote();
        div()
            .id(SharedString::from(format!("dc-{}", c.id)))
            .role(Role::Comment)
            .aria_label(t!("Comment on {place}", place = place))
            .w_full()
            .px(z(12.))
            .py(z(6.))
            .border_t_1()
            .when(ends, |d| d.border_b_1())
            .border_color(p.hair)
            .flex()
            .flex_col()
            .gap(z(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(div().min_w(px(0.)).truncate().child(place))
                    .when(outdated, |d| d.child(tag(t!("Outdated"), p.warn)))
                    .when(c.state == State::Sent, |d| {
                        d.child(tag(t!("In chat"), p.mu))
                    })
                    .when(resolved, |d| d.child(tag(t!("Resolved"), p.ok)))
                    .child(div().flex_1())
                    .when(c.state != State::Open, |d| {
                        let label = if resolved {
                            t!("Reopen")
                        } else {
                            t!("Send again")
                        };
                        d.child(
                            button("again", "Restart", label).on_click(set(Some(State::Open), cx)),
                        )
                    })
                    .when(!resolved, |d| {
                        let id = c.id.clone();
                        d.child(
                            button("edit", "Pencil", t!("Edit comment")).on_click(cx.listener(
                                move |this, _, window, cx| this.edit_comment(&id, window, cx),
                            )),
                        )
                        .child(
                            button("done", "Check", t!("Mark resolved"))
                                .on_click(set(Some(State::Resolved), cx)),
                        )
                    })
                    .child(button("del", "Trash", t!("Delete comment")).on_click(set(None, cx))),
            )
            // Away from its lines, the comment shows what they were.
            .when(!shown && !resolved, |d| {
                d.child(
                    div()
                        .font_family(crate::fonts::mono())
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .children(quote.iter().take(3).map(|l| {
                            let l = super::diff::expand_tabs(l, 0);
                            div()
                                .truncate()
                                .child(if l.trim().is_empty() { " ".into() } else { l })
                        }))
                        .when(quote.len() > 3, |d| d.child("\u{2026}")),
                )
            })
            .child(
                div()
                    .text_size(z(13.))
                    .line_height(z(19.))
                    .when(resolved, |d| d.text_color(p.fa).truncate())
                    .child(if resolved {
                        c.text.lines().next().unwrap_or_default().to_string()
                    } else {
                        c.text.clone()
                    }),
            )
            .into_any_element()
    }

    /// The box a comment is written in.
    fn comment_box(&self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.comments.draft else {
            return div().into_any_element();
        };
        let text = d.input.read(cx).value().trim().to_string();
        let can = !text.is_empty();
        let ring = p.tx.opacity(0.5);
        let was = d.comment.text.clone();
        let save = if d.edit { t!("Save") } else { t!("Comment") };
        let (path, start, end) = place_of(&d.comment, self.comments.tracks.get(&d.comment.id));
        let name = t!(
            "Comment on {path}, {end}",
            path = path,
            end = lines_label(start, end)
        );
        div()
            .id("dc-box")
            .w_full()
            .px(z(12.))
            .py(z(8.))
            .border_t_1()
            .border_b_1()
            .border_color(p.hair)
            .flex()
            .flex_col()
            .gap(z(6.))
            // Escape closes it, unless words would be lost.
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                if text.is_empty() || text == was {
                    this.end_comment(false, window, cx);
                }
            }))
            .child(
                div()
                    .text_size(z(13.))
                    .child(Textarea::new(&d.input).small().aria_label(name)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(z(6.))
                    .child(
                        ui::btn("dc-cancel", t!("Cancel"), Btn::Ghost, true, p)
                            .tab_ring(ring)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.end_comment(false, window, cx)
                            })),
                    )
                    .child(ui::btn("dc-save", save, Btn::Pri, can, p).when(can, |b| {
                        b.tab_ring(ring).on_click(
                            cx.listener(|this, _, window, cx| this.end_comment(true, window, cx)),
                        )
                    })),
            )
            .into_any_element()
    }
}

impl Comments {
    /// The file was read around a new comment's lines; the comment may be saved by now.
    fn widened(&mut self, c: Comment) {
        if let Some(d) = self.draft.as_mut().filter(|d| d.comment.id == c.id) {
            (d.comment.anchor, d.comment.head) = (c.anchor, c.head);
            return;
        }
        self.reread();
        if let Some(k) = self.list.iter_mut().find(|k| k.id == c.id) {
            (k.anchor, k.head) = (c.anchor, c.head);
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::diff::{file_card, FileView};
    use super::*;
    use core::prelude::v1::test;
    use wraithgrid_git::parse_patch;

    fn file() -> FileView {
        let patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -10,4 +10,5 @@\n one\n-old two\n-old three\n+new two\n+new three\n+new four\n five\n";
        FileView::new(parse_patch(patch).remove(0), true)
    }

    fn after(split: bool, line: usize) -> RowKind {
        let files = [file()];
        let mut rows = vec![];
        file_card(&mut rows, Src::Work, 0, &files[0], split, false);
        let n = rows.len();
        let under = HashMap::from([((0, line), vec![RowKind::Comment(0), RowKind::CommentBox])]);
        let out = weave_in(rows, &files, under);
        assert_eq!(out.len(), n + 2);
        // The card still ends at its own last row.
        assert!(out[0].first && out.last().unwrap().last);
        let at = out
            .iter()
            .position(|r| r.kind == RowKind::Comment(0))
            .unwrap();
        assert_eq!(out[at + 1].kind, RowKind::CommentBox);
        out[at - 1].kind
    }

    #[test]
    fn a_comment_goes_under_its_line_in_both_layouts() {
        assert_eq!(after(false, 2), RowKind::Line(Src::Work, 0, 2));
        assert_eq!(after(false, 7), RowKind::Line(Src::Work, 0, 7));
        // Split: `old two` (2) and `new two` (4) share a row; `new four` has one to itself.
        assert_eq!(after(true, 2), RowKind::Pair(Src::Work, 0, 2));
        assert_eq!(after(true, 4), RowKind::Pair(Src::Work, 0, 2));
        assert_eq!(after(true, 6), RowKind::Pair(Src::Work, 0, 4));
        assert_eq!(after(true, 7), RowKind::Pair(Src::Work, 0, 5));
    }

    #[test]
    fn the_keyboard_keeps_to_a_side() {
        let files = [file()];
        let line = |l, side, only| {
            let row = Row::plain(RowKind::Line(Src::Work, 0, l));
            key_line(&row, &files, side, only).map(|(_, l, s)| (l, s))
        };
        assert_eq!(line(0, Side::New, false), None);
        assert_eq!(line(2, Side::New, false), Some((2, Side::Old)));
        assert_eq!(line(4, Side::Old, false), Some((4, Side::New)));
        // Taking more in, a removed line is not one of the new side's.
        assert_eq!(line(2, Side::New, true), None);
        assert_eq!(line(1, Side::Old, true), Some((1, Side::Old)));
        let pair = |r, side| {
            let row = Row::plain(RowKind::Pair(Src::Work, 0, r));
            key_line(&row, &files, side, false).map(|(_, l, _)| l)
        };
        assert_eq!(pair(2, Side::Old), Some(2));
        assert_eq!(pair(2, Side::New), Some(4));
        assert_eq!(pair(4, Side::Old), None);
    }
}
