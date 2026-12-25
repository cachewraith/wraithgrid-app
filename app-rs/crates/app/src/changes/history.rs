//! History (`History` in DiffPanel.tsx): every branch and tag as a commit graph, newest first,
//! a page at a time; a commit opens to its files (with the lanes drawn straight through) and
//! View changes shows its diff in the Changes tab.

use crate::tokens::cpx;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::{
    git_log, git_show, layout_graph, parse_patch, ref_labels, GitCli, GitCommit, GraphCommit,
    GraphRow, RefKind,
};

use super::diff::{file_card, file_views, FileView, ListKind, Row, Src};
use super::ui::{self, z, Btn, Pal};
use super::{now_ms, ChangesPanel};

/// `LANE` and `ROW` of the graph, in CSS px.
const LANE: f32 = 14.;
const ROW: f32 = 46.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HRow {
    Pad(u8),
    Commit(usize),
    /// A row of the open commit's files.
    Open(Row),
    /// Under the open commit: loading (0), its error (1), no files (2), cut short (3).
    OpenNote(u8),
    More,
}

pub struct History {
    key: String,
    loaded: bool,
    error: Option<String>,
    commits: Vec<GitCommit>,
    graph: Vec<GraphRow>,
    width: usize,
    more: bool,
    more_loading: bool,
    /// The open commit, and its files (None while loading).
    open: Option<String>,
    files: Option<Result<(Vec<FileView>, bool), String>>,
    rows: Vec<HRow>,
    list: ListState,
}

impl History {
    pub fn new() -> History {
        History {
            key: String::new(),
            loaded: false,
            error: None,
            commits: vec![],
            graph: vec![],
            width: 1,
            more: false,
            more_loading: false,
            open: None,
            files: None,
            rows: vec![],
            list: ListState::new(0, ListAlignment::Top, cpx(600.)),
        }
    }

    pub fn files(&self) -> &[FileView] {
        match &self.files {
            Some(Ok((f, _))) => f,
            _ => &[],
        }
    }

    pub fn file_mut(&mut self, i: usize) -> Option<&mut FileView> {
        match &mut self.files {
            Some(Ok((f, _))) => f.get_mut(i),
            _ => None,
        }
    }

    fn set_commits(&mut self, commits: Vec<GitCommit>) {
        self.graph = layout_graph(&commits.iter().map(GraphCommit::from).collect::<Vec<_>>());
        self.width = self.graph.iter().map(|r| r.width).max().unwrap_or(1).max(1);
        self.commits = commits;
    }

    pub fn rebuild(&mut self, split: bool) {
        let mut rows = vec![HRow::Pad(4)];
        for (i, c) in self.commits.iter().enumerate() {
            rows.push(HRow::Commit(i));
            if self.open.as_ref() != Some(&c.sha) {
                continue;
            }
            match &self.files {
                None => rows.push(HRow::OpenNote(0)),
                Some(Err(_)) => rows.push(HRow::OpenNote(1)),
                Some(Ok((files, _))) if files.is_empty() => rows.push(HRow::OpenNote(2)),
                Some(Ok((files, truncated))) => {
                    let mut card = vec![];
                    for (i, f) in files.iter().enumerate() {
                        file_card(&mut card, Src::Commit, i, f, split, false);
                    }
                    rows.extend(card.into_iter().map(HRow::Open));
                    if *truncated {
                        rows.push(HRow::OpenNote(3));
                    }
                }
            }
        }
        if self.more {
            rows.push(HRow::More);
        }
        rows.push(HRow::Pad(8));
        if let Some((at, removed, added)) = super::diff::splice_of(&self.rows, &rows) {
            self.list.splice(at..at + removed, added);
        }
        let n = rows.len();
        self.rows = rows;
        self.list.remeasure_items(0..n);
    }
}

impl ChangesPanel {
    /// The first page, again when Refresh or the branch moves.
    pub(super) fn ensure_history(&mut self, cx: &mut Context<Self>) {
        let s = &self.status;
        let key = format!(
            "{}:{}:{:?}:{}:{}",
            self.cwd.display(),
            self.nonce,
            s.branch,
            s.ahead,
            s.behind
        );
        if self.hist.key == key {
            return;
        }
        self.hist.key = key.clone();
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let log = cx
                .background_spawn(async move { git_log(&GitCli::default(), &cwd, 0) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.hist.key != key {
                    return;
                }
                let h = &mut this.hist;
                h.loaded = true;
                match log {
                    Ok(log) => {
                        h.set_commits(log.commits);
                        h.more = log.more;
                        h.error = None;
                    }
                    Err(e) => h.error = Some(e),
                }
                this.touch();
                cx.notify();
            });
        })
        .detach();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.hist.more_loading {
            return;
        }
        self.hist.more_loading = true;
        let (cwd, skip, key) = (
            self.cwd.clone(),
            self.hist.commits.len(),
            self.hist.key.clone(),
        );
        cx.spawn(async move |this, cx| {
            let log = cx
                .background_spawn(async move { git_log(&GitCli::default(), &cwd, skip) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let h = &mut this.hist;
                h.more_loading = false;
                if h.key != key {
                    return;
                }
                match log {
                    Ok(log) => {
                        let mut all = std::mem::take(&mut h.commits);
                        all.extend(log.commits);
                        h.set_commits(all);
                        h.more = log.more;
                    }
                    Err(e) => h.error = Some(e),
                }
                this.touch();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        if self.hist.open.as_ref() == Some(&sha) {
            self.hist.open = None;
            self.hist.files = None;
            self.touch();
            return cx.notify();
        }
        self.hist.open = Some(sha.clone());
        self.hist.files = None;
        let (cwd, collapsed) = (self.cwd.clone(), self.prefs.collapsed);
        let want = sha.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    git_show(&GitCli::default(), &cwd, &sha).map(|s| {
                        let files = parse_patch(&s.patch);
                        (file_views(files, ListKind::Commit, collapsed), s.truncated)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.hist.open.as_ref() == Some(&want) {
                    this.hist.files = Some(r);
                    this.touch();
                    cx.notify();
                }
            });
        })
        .detach();
        self.touch();
        cx.notify();
    }

    pub(super) fn history_body(
        &mut self,
        p: &Pal,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note = |text: String| {
            div()
                .flex_1()
                .p(z(10.))
                .child(ui::empty(text, p))
                .into_any_element()
        };
        if let Some(e) = &self.hist.error {
            return note(e.clone());
        }
        if !self.hist.loaded {
            return note("Loading\u{2026}".into());
        }
        if self.hist.commits.is_empty() {
            return note("No commits yet.".into());
        }
        let view = cx.entity().downgrade();
        list(self.hist.list.clone(), move |ix, window, cx| {
            view.update(cx, |this, cx| this.history_row(ix, window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        .flex_1()
        .min_h(px(0.))
        .into_any_element()
    }

    fn history_row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.hist.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let p = ui::pal(cx);
        match row {
            HRow::Pad(h) => div().h(z(h as f32)).into_any_element(),
            HRow::Commit(i) => self.commit_line(i, &p, cx),
            HRow::More => {
                let loading = self.hist.more_loading;
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .p(z(8.))
                    .child(
                        ui::btn(
                            "gh-more",
                            if loading {
                                "Loading\u{2026}"
                            } else {
                                "Load more"
                            },
                            Btn::Plain,
                            !loading,
                            &p,
                        )
                        .when(!loading, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.load_more(cx)))
                        }),
                    )
                    .into_any_element()
            }
            HRow::OpenNote(n) => {
                let text = match n {
                    0 => "Loading\u{2026}".to_string(),
                    1 => match &self.hist.files {
                        Some(Err(e)) => e.clone(),
                        _ => String::new(),
                    },
                    2 => "No file changes in this commit.".into(),
                    _ => "Too large; only the first part is shown.".into(),
                };
                self.through(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .px(z(8.))
                        .py(z(12.))
                        .text_center()
                        .text_size(z(13.))
                        .text_color(p.fa)
                        .child(text)
                        .into_any_element(),
                    &p,
                )
            }
            HRow::Open(r) => {
                let inner = self.card_row(r, &p, window, cx);
                let first_of_open = matches!(
                    self.hist.rows.get(ix.wrapping_sub(1)),
                    Some(HRow::Commit(_))
                );
                let end_of_open = !matches!(self.hist.rows.get(ix + 1), Some(HRow::Open(_)));
                self.through(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .ml(z(4.))
                        .mr(z(8.))
                        .when(first_of_open, |d| d.pt(z(2.)))
                        .when(r.last && !end_of_open, |d| d.pb(z(6.)))
                        .when(end_of_open, |d| d.pb(z(8.)))
                        .child(inner)
                        .into_any_element(),
                    &p,
                )
            }
        }
    }

    /// `.gh-open`: the open commit's content beside its lanes, drawn straight through.
    fn through(&self, content: AnyElement, p: &Pal) -> AnyElement {
        let row = self
            .hist
            .open
            .as_ref()
            .and_then(|sha| self.hist.commits.iter().position(|c| &c.sha == sha))
            .and_then(|i| self.hist.graph.get(i))
            .cloned();
        let width = self.hist.width;
        let colors = lane_colors(p);
        div()
            .w_full()
            .flex()
            .items_stretch()
            .pl(z(8.))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| {
                        if let Some(row) = &row {
                            draw_through(row, &colors, b, window);
                        }
                    },
                )
                .flex_none()
                .w(z(width as f32 * LANE)),
            )
            .child(content)
            .into_any_element()
    }

    /// `.gh-line`: the graph cell, the subject with its refs, the meta line, View changes.
    fn commit_line(&mut self, i: usize, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let (Some(c), Some(row)) = (self.hist.commits.get(i), self.hist.graph.get(i).cloned())
        else {
            return div().into_any_element();
        };
        let on = self.hist.open.as_ref() == Some(&c.sha);
        let merge = c.parents.len() > 1;
        let width = self.hist.width;
        let colors = lane_colors(p);
        let bg = p.bg;
        let hover = p.hover;
        let sha = c.sha.clone();
        let subject = c.subject.clone();
        let when = {
            use chrono::TimeZone;
            chrono::Local
                .timestamp_millis_opt(c.time)
                .single()
                .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default()
        };
        let tip = format!("{} \u{b7} {when}", c.sha.get(..10).unwrap_or(&c.sha));
        let refs = ref_labels(&c.refs).into_iter().map(|r| {
            div()
                .flex_none()
                .max_w(z(160.))
                .truncate()
                .px(z(6.))
                .py(px(1.))
                .rounded(crate::tokens::r2())
                .bg(p.fill)
                .text_size(z(12.))
                .text_color(if r.kind == RefKind::Head {
                    p.acct
                } else {
                    p.mu
                })
                .child(r.text)
        });
        let meta = div()
            .flex()
            .min_w(px(0.))
            .text_size(z(12.))
            .text_color(p.fa)
            .child(
                div()
                    .flex_none()
                    .font_family(crate::fonts::mono())
                    .child(c.sha.get(..7).unwrap_or(&c.sha).to_string()),
            )
            .child(div().min_w(px(0.)).truncate().child(format!(
                " \u{b7} {} \u{b7} {}",
                c.author,
                ago(c.time, now_ms())
            )));
        let toggle = sha.clone();
        div()
            .w_full()
            .flex()
            .items_stretch()
            .pl(z(8.))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| draw_cell(&row, merge, &colors, bg, b, window),
                )
                .flex_none()
                .w(z(width as f32 * LANE))
                .h(z(ROW)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("gh-{}", c.sha)))
                    .role(Role::Button)
                    .aria_label(c.subject.clone())
                    .aria_expanded(on)
                    .flex_1()
                    .min_w(px(0.))
                    .h(z(ROW))
                    .ml(z(4.))
                    .mr(z(6.))
                    .px(z(8.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(cpx(2.))
                    .rounded(crate::tokens::r2())
                    .cursor_pointer()
                    .when(on, |d| d.bg(hover))
                    .child(crate::motion::glow(None, hover, crate::tokens::r2()))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(z(5.))
                            .min_w(px(0.))
                            .text_size(z(13.))
                            .children(refs)
                            .child(div().min_w(px(0.)).truncate().child(c.subject.clone())),
                    )
                    .child(meta)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_commit(toggle.clone(), cx)),
                    ),
            )
            .when(on, |d| {
                d.child(div().flex_none().flex().items_center().mr(z(8.)).child(
                    ui::btn("gh-view", "View changes", Btn::Ghost, true, p).on_click(cx.listener(
                        move |this, _, _, cx| this.view_commit(sha.clone(), subject.clone(), cx),
                    )),
                ))
            })
            .into_any_element()
    }
}

/// The lane colours: accent, ok, warn, accent text, muted, faint (`LANE_COLORS`).
fn lane_colors(p: &Pal) -> [Hsla; 6] {
    [p.acc, p.ok, p.warn, p.acct, p.mu, p.fa]
}

fn lane_x(b: &Bounds<Pixels>, scale: f32, i: usize) -> Pixels {
    b.left() + px((i as f32 * LANE + LANE / 2.) * scale)
}

/// CSS px to device-independent px at the app zoom.
fn scale(window: &Window) -> f32 {
    f32::from(window.rem_size()) / 16.
}

/// One line of the graph inside a row half: straight down, or a curve to another lane.
fn edge(
    b: &Bounds<Pixels>,
    s: f32,
    (from, to): (usize, usize),
    (y1, y2): (Pixels, Pixels),
    color: Hsla,
    window: &mut Window,
) {
    let (x1, x2) = (lane_x(b, s, from), lane_x(b, s, to));
    let mut path = PathBuilder::stroke(px(2. * s));
    path.move_to(point(x1, y1));
    if x1 == x2 {
        path.line_to(point(x2, y2));
    } else {
        let ym = (y1 + y2) / 2.;
        path.cubic_bezier_to(point(x2, y2), point(x1, ym), point(x2, ym));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// `GraphCell`: the lines through the row's halves, then its dot (a ring for a merge).
fn draw_cell(
    row: &GraphRow,
    merge: bool,
    colors: &[Hsla; 6],
    bg: Hsla,
    b: Bounds<Pixels>,
    window: &mut Window,
) {
    let s = scale(window);
    let color = |i: usize| colors[i % colors.len()];
    let (top, mid, bottom) = (b.top(), b.top() + px(ROW / 2. * s), b.top() + px(ROW * s));
    for e in &row.top {
        edge(&b, s, (e.from, e.to), (top, mid), color(e.color), window);
    }
    for e in &row.bottom {
        edge(&b, s, (e.from, e.to), (mid, bottom), color(e.color), window);
    }
    // r 4.5 (3.5 for a merge) with a 2 px stroke: the outer edge is 1 px further out.
    let r = px((if merge { 3.5 } else { 4.5 } + 1.) * s);
    let x = lane_x(&b, s, row.col);
    let lane = color(row.color);
    window.paint_quad(
        fill(
            Bounds::new(point(x - r, mid - r), size(r * 2., r * 2.)),
            if merge { bg } else { lane },
        )
        .corner_radii(r)
        .border_widths(px(2. * s))
        .border_color(lane),
    );
}

/// `GraphThrough`: the lanes below the open commit, straight down beside its files.
fn draw_through(row: &GraphRow, colors: &[Hsla; 6], b: Bounds<Pixels>, window: &mut Window) {
    let s = scale(window);
    let mut seen = vec![];
    for e in &row.bottom {
        if seen.contains(&e.to) {
            continue;
        }
        seen.push(e.to);
        let x = lane_x(&b, s, e.to);
        let mut path = PathBuilder::stroke(px(2. * s));
        path.move_to(point(x, b.top()));
        path.line_to(point(x, b.bottom()));
        if let Ok(path) = path.build() {
            window.paint_path(path, colors[e.color % colors.len()]);
        }
    }
}

/// `now`, `5m`, `3h`, `2d`, `4w`: how long ago a commit was made (`ago`).
pub fn ago(ms: i64, now: i64) -> String {
    let s = ((now - ms) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ago_counts_like_the_react_panel() {
        let now = 10_000_000_000;
        assert_eq!(ago(now - 30_000, now), "now");
        assert_eq!(ago(now - 5 * 60_000, now), "5m");
        assert_eq!(ago(now - 3 * 3_600_000, now), "3h");
        assert_eq!(ago(now - 6 * 86_400_000, now), "6d");
        assert_eq!(ago(now - 15 * 86_400_000, now), "2w");
        assert_eq!(ago(now + 1000, now), "now");
    }
}
