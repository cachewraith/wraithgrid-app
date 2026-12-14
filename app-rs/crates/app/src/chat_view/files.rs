//! A finished turn's files changed (`TurnFiles.tsx`, `lib/turn-edits.ts`, `editCounts` of
//! `lib/chat-steps.ts`): "3 files changed +40 −12" under a turn that edited files, the files on
//! a click, and a file's diff under it on another, from the turn's own edit steps.

use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{ApprovalDecision, ChatItem, ToolItem, ToolKind, ToolPreview};

use super::cards::CardHost as _;
use super::ChatView;
use crate::a11y::A11y as _;

/// What a clipped preview ends with: its counts can't be trusted.
fn clipped(s: &str) -> bool {
    let Some(i) = s.rfind("\n… (") else {
        return false;
    };
    let tail = &s[i + "\n… (".len()..];
    tail.ends_with(" more characters)")
        && tail
            .trim_end_matches(" more characters)")
            .chars()
            .all(|c| c.is_ascii_digit())
}

fn unclip(s: &str) -> &str {
    if clipped(s) {
        &s[..s.rfind("\n… (").unwrap_or(s.len())]
    } else {
        s
    }
}

/// Past this many cells the lines are counted whole rather than diffed.
const MAX_CELLS: usize = 250_000;

fn lines_of(s: &str) -> Vec<&str> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.strip_suffix('\n').unwrap_or(s).split('\n').collect()
    }
}

/// One line of a diff: kept, added or removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Same,
    Add,
    Del,
}

/// The lines from `before` to `after`: the common head and tail kept, the middle diffed
/// (longest common subsequence), or removed and added whole when it is too big.
pub fn diff_lines<'a>(before: &'a str, after: &'a str) -> Vec<(Line, &'a str)> {
    let a = lines_of(before);
    let b = lines_of(after);
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<(Line, &str)> = a[..head].iter().map(|l| (Line::Same, *l)).collect();
    if ma.is_empty() || mb.is_empty() || ma.len() * mb.len() > MAX_CELLS {
        out.extend(ma.iter().map(|l| (Line::Del, *l)));
        out.extend(mb.iter().map(|l| (Line::Add, *l)));
    } else {
        // lcs[i][j]: the common lines of ma[i..] and mb[j..].
        let (n, m) = (ma.len(), mb.len());
        let mut lcs = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * (m + 1) + j] = if ma[i] == mb[j] {
                    lcs[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    lcs[(i + 1) * (m + 1) + j].max(lcs[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && ma[i] == mb[j] {
                out.push((Line::Same, ma[i]));
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[(i + 1) * (m + 1) + j] >= lcs[i * (m + 1) + j + 1]) {
                out.push((Line::Del, ma[i]));
                i += 1;
            } else {
                out.push((Line::Add, mb[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - tail..].iter().map(|l| (Line::Same, *l)));
    out
}

/// A unified diff's lines (codex's patches) by their first character.
fn patch_lines(text: &str) -> Vec<(Line, &str)> {
    unclip(text)
        .split('\n')
        .filter(|l| !l.starts_with("+++") && !l.starts_with("---"))
        .map(|l| match l.as_bytes().first() {
            Some(b'+') => (Line::Add, &l[1..]),
            Some(b'-') => (Line::Del, &l[1..]),
            _ => (Line::Same, l.strip_prefix(' ').unwrap_or(l)),
        })
        .collect()
}

/// Lines added and removed by one edit step, from its preview; None when it can't say.
pub fn edit_counts(t: &ToolItem) -> Option<(usize, usize)> {
    if t.tool_kind != ToolKind::Edit {
        return None;
    }
    match t.preview.as_ref()? {
        ToolPreview::Code { text } => {
            // codex: the files' unified diffs.
            if clipped(text) || !text.lines().any(|l| l.starts_with("@@ ")) {
                return None;
            }
            Some(plus_minus(text))
        }
        ToolPreview::Diff { before, after, .. } => {
            if clipped(before) || clipped(after) {
                return None;
            }
            let d = diff_lines(before, after);
            Some((
                d.iter().filter(|(k, _)| *k == Line::Add).count(),
                d.iter().filter(|(k, _)| *k == Line::Del).count(),
            ))
        }
        ToolPreview::Todos { .. } => None,
    }
}

fn plus_minus(text: &str) -> (usize, usize) {
    let (mut add, mut del) = (0, 0);
    for l in unclip(text).split('\n') {
        if l.starts_with('+') && !l.starts_with("+++") {
            add += 1;
        } else if l.starts_with('-') && !l.starts_with("---") {
            del += 1;
        }
    }
    (add, del)
}

/// `edit_counts`, else an estimate: a diff's lines, a patch's +/− lines.
fn counts_of(t: &ToolItem) -> Option<(usize, usize)> {
    edit_counts(t).or_else(|| match t.preview.as_ref()? {
        ToolPreview::Diff { before, after, .. } => Some((
            lines_of(unclip(after)).len(),
            lines_of(unclip(before)).len(),
        )),
        ToolPreview::Code { text } => Some(plus_minus(text)).filter(|(a, d)| a + d > 0),
        ToolPreview::Todos { .. } => None,
    })
}

/// The files a step changed: claude's one path, codex's comma-separated list.
fn paths_of(t: &ToolItem) -> Vec<String> {
    if let Some(ToolPreview::Diff { path, .. }) = &t.preview {
        if !path.is_empty() {
            return vec![path.clone()];
        }
    }
    t.subtitle
        .split(", ")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// Changed nothing: refused, failed, or never came back.
fn missed(t: &ToolItem) -> bool {
    t.is_error
        || t.output.is_none()
        || t.approval
            .as_ref()
            .is_some_and(|a| a.decided == Some(ApprovalDecision::Deny))
}

fn trim_dir(dir: &str) -> &str {
    dir.trim_end_matches(['/', '\\'])
}

/// Inside `dir`.
fn inside(path: &str, dir: &str) -> bool {
    let base = trim_dir(dir);
    !base.is_empty()
        && path.len() > base.len()
        && path.starts_with(base)
        && matches!(path.as_bytes()[base.len()], b'/' | b'\\')
}

/// Relative to the pane's folder when inside it.
fn shown(path: &str, cwd: &str) -> String {
    if inside(path, cwd) {
        path[trim_dir(cwd).len() + 1..].to_string()
    } else {
        path.to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnFile {
    pub path: String,
    pub add: usize,
    pub del: usize,
    /// The counts cover every edit to it (false: a step's preview couldn't say).
    pub counted: bool,
    /// The edit steps that changed it, by item index.
    pub steps: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnEdits {
    pub files: Vec<TurnFile>,
    pub add: usize,
    pub del: usize,
}

/// The files the edit steps among `items[range]` changed, with their lines; None when none
/// did. `agent_dir`: the account's own folder, where claude writes its plan (not a change to
/// the project).
pub fn summarize_turn_edits(
    items: &[ChatItem],
    range: std::ops::Range<usize>,
    cwd: &str,
    agent_dir: &str,
) -> Option<TurnEdits> {
    let mut out = TurnEdits::default();
    for i in range {
        let Some(ChatItem::Tool(t)) = items.get(i) else {
            continue;
        };
        if t.tool_kind != ToolKind::Edit || missed(t) {
            continue;
        }
        let paths: Vec<String> = paths_of(t)
            .into_iter()
            .filter(|p| !inside(p, agent_dir))
            .map(|p| shown(&p, cwd))
            .collect();
        if paths.is_empty() {
            continue;
        }
        let c = counts_of(t);
        out.add += c.map_or(0, |c| c.0);
        out.del += c.map_or(0, |c| c.1);
        // Several files in one step (codex): its lines can't be split between them.
        let each = if paths.len() == 1 { c } else { None };
        for path in paths {
            let at = match out.files.iter().position(|f| f.path == path) {
                Some(at) => at,
                None => {
                    out.files.push(TurnFile {
                        path,
                        add: 0,
                        del: 0,
                        counted: true,
                        steps: Vec::new(),
                    });
                    out.files.len() - 1
                }
            };
            let f = &mut out.files[at];
            f.add += each.map_or(0, |c| c.0);
            f.del += each.map_or(0, |c| c.1);
            f.counted &= each.is_some();
            f.steps.push(i);
        }
    }
    (!out.files.is_empty()).then_some(out)
}

/// The steps of the turn whose footer is item `turn`: back to the turn before it.
pub fn turn_range(items: &[ChatItem], turn: usize) -> std::ops::Range<usize> {
    let start = items[..turn]
        .iter()
        .rposition(|i| matches!(i, ChatItem::Turn { .. }))
        .map_or(0, |p| p + 1);
    start..turn
}

impl ChatView {
    /// The edits of the turn whose footer is item `ix`, worked out once (a turn that ended
    /// doesn't change).
    fn turn_edits(&mut self, ix: usize) -> Option<Rc<TurnEdits>> {
        let id = self.thread.items.get(ix)?.id().to_string();
        if let Some(e) = self.turn_files.get(&id) {
            return e.clone();
        }
        let cwd = self.setup.cwd.to_string_lossy().into_owned();
        let agent = self
            .setup
            .config_dir
            .as_ref()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        let range = turn_range(&self.thread.items, ix);
        let edits = summarize_turn_edits(&self.thread.items, range, &cwd, &agent).map(Rc::new);
        self.turn_files.insert(id, edits.clone());
        edits
    }

    /// The files of the turn whose footer is item `ix` (the debug script opens them).
    pub(super) fn debug_turn_paths(&mut self, ix: usize) -> Vec<String> {
        self.turn_edits(ix)
            .map(|e| e.files.iter().map(|f| f.path.clone()).collect())
            .unwrap_or_default()
    }

    /// Under a finished turn: the documents it wrote (#204), then its files changed.
    pub(super) fn turn_files(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let docs = self.turn_docs(ix, cx);
        let edits = self.turn_edits_card(ix, cx);
        match (docs, edits) {
            (None, edits) => edits,
            (docs, edits) => Some(
                div()
                    .flex()
                    .flex_col()
                    .children(docs)
                    .children(edits)
                    .into_any_element(),
            ),
        }
    }

    /// "3 files changed +40 −12" with View diff; open, the files, each opening its diff.
    fn turn_edits_card(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edits = self.turn_edits(ix)?;
        let theme = cx.theme().clone();
        let mono = crate::terminal::mono(cx);
        let id = self.thread.items[ix].id().to_string();
        let key = format!("files:{id}");
        let open = self.x.cards.opened.contains(&key);
        let n = edits.files.len();
        let counts = |add: usize, del: usize| {
            div()
                .flex()
                .gap_1()
                .font_family(mono.clone())
                .text_size(px(12.))
                .when(add > 0, |d| {
                    d.child(div().text_color(theme.success).child(format!("+{add}")))
                })
                .when(del > 0, |d| {
                    d.child(div().text_color(theme.danger).child(format!("−{del}")))
                })
        };
        let toggle = key.clone();
        let sum = div()
            .id(SharedString::from(format!("cfiles-{id}")))
            .role(Role::Button)
            .aria_label(format!(
                "{n} {} changed",
                if n == 1 { "file" } else { "files" }
            ))
            .aria_expanded(open)
            .min_h(px(24.))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|d| d.text_color(theme.foreground))
            .child(super::ic::chevron(
                format!("{}-fileschev-{id}", self.pane_id),
                open,
                12.,
                theme.muted_foreground,
            ))
            .child(format!(
                "{n} {} changed",
                if n == 1 { "file" } else { "files" }
            ))
            .when(edits.add + edits.del > 0, |d| {
                d.child(counts(edits.add, edits.del))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_opened(&toggle, cx);
                this.list.remeasure_items(ix..ix + 1);
            }));
        let all: Vec<String> = edits
            .files
            .iter()
            .map(|f| format!("file:{id}:{}", f.path))
            .collect();
        let (all_key, all_open) = (
            key.clone(),
            all.iter().all(|k| self.x.cards.opened.contains(k)),
        );
        let go = div()
            .id(SharedString::from(format!("cfiles-go-{id}")))
            .a11y_button("View diff")
            .min_h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .underline()
            .hover(|d| d.text_color(theme.foreground))
            .child(if open && all_open {
                "Hide diff"
            } else {
                "View diff"
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let show = !(this.x.cards.opened.contains(&all_key)
                    && all.iter().all(|k| this.x.cards.opened.contains(k)));
                for k in all.iter().chain(std::iter::once(&all_key)) {
                    if show {
                        this.x.cards.opened.insert(k.clone());
                    } else {
                        this.x.cards.opened.remove(k);
                    }
                }
                this.list.remeasure_items(ix..ix + 1);
                cx.notify();
            }));
        let fold = format!("{}-files-{id}", self.pane_id);
        let list = crate::motion::folding(fold.clone(), open).then(|| {
            div()
                .ml(px(20.))
                .mt(px(2.))
                .pl(px(10.))
                .border_l_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .children(edits.files.iter().map(|f| {
                    let fkey = format!("file:{id}:{}", f.path);
                    let fopen = self.x.cards.opened.contains(&fkey);
                    let fold = format!("{}-{fkey}", self.pane_id);
                    let row = div()
                        .id(SharedString::from(format!("cfile-{id}-{}", f.path)))
                        .role(Role::Button)
                        .aria_label(format!("{}: show its diff", f.path))
                        .aria_expanded(fopen)
                        .min_h(px(24.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme.foreground))
                        // The whole path as its title (a long one is cut short in the row).
                        .tooltip({
                            let tip: SharedString = format!("{}: show its diff", f.path).into();
                            move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            }
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .child(f.path.clone()),
                        )
                        .when(f.counted && f.add + f.del > 0, |d| {
                            d.child(counts(f.add, f.del))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_opened(&fkey, cx);
                            this.list.remeasure_items(ix..ix + 1);
                        }));
                    div().flex().flex_col().child(row).children({
                        let diff = crate::motion::folding(fold.clone(), fopen)
                            .then(|| self.file_diff(&f.steps, cx));
                        crate::motion::reveal(fold, fopen, move || div().children(diff))
                    })
                }))
        });
        Some(
            div()
                .mb(px(6.))
                .flex()
                .flex_col()
                .text_size(px(12.))
                .text_color(theme.muted_foreground)
                .child(div().flex().items_center().gap_3().child(sum).child(go))
                .children(crate::motion::reveal(fold, open, move || {
                    div().children(list)
                }))
                .into_any_element(),
        )
    }

    /// A file's changes in this turn: each of its edit steps' lines, removed red, added green.
    fn file_diff(&self, steps: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (k, &i) in steps.iter().enumerate() {
            let Some(ChatItem::Tool(t)) = self.thread.items.get(i) else {
                continue;
            };
            let lines = match &t.preview {
                Some(ToolPreview::Diff { before, after, .. }) => {
                    diff_lines(unclip(before), unclip(after))
                }
                Some(ToolPreview::Code { text }) => patch_lines(text),
                _ => Vec::new(),
            };
            if k > 0 {
                rows.push(div().h(px(1.)).my_1().bg(theme.border).into_any_element());
            }
            rows.extend(lines.into_iter().map(|(kind, l)| {
                let (mark, bg, fg) = match kind {
                    Line::Add => ("+", theme.success.opacity(0.12), theme.foreground),
                    Line::Del => ("−", theme.danger.opacity(0.12), theme.foreground),
                    Line::Same => (" ", theme.transparent, theme.muted_foreground),
                };
                div()
                    .px_2()
                    .flex()
                    .gap_2()
                    .bg(bg)
                    .text_color(fg)
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.))
                            .text_color(theme.muted_foreground)
                            .child(mark),
                    )
                    .child(div().flex_1().min_w_0().child(l.to_string()))
                    .into_any_element()
            }));
        }
        div()
            .id(SharedString::from(format!(
                "fdiff-{}",
                steps.first().copied().unwrap_or(0)
            )))
            .my_1()
            .py_1()
            .max_h(px(360.))
            .overflow_y_scroll()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .font_family(crate::terminal::mono(cx))
            .text_size(px(12.))
            .children(rows)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    fn edit(id: &str, path: &str, before: &str, after: &str) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: id.into(),
            name: "Edit".into(),
            tool_kind: ToolKind::Edit,
            subtitle: path.into(),
            preview: Some(ToolPreview::Diff {
                path: path.into(),
                before: before.into(),
                after: after.into(),
            }),
            output: Some("ok".into()),
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        })
    }
    fn turn(id: &str) -> ChatItem {
        ChatItem::Turn {
            id: id.into(),
            cost_usd: None,
            duration_ms: None,
            error: None,
        }
    }

    #[test]
    fn edit_counts_diff_the_changed_lines() {
        let ChatItem::Tool(t) = edit("a", "/p/x.ts", "a\nb\nc\n", "a\nB\nc\nd\n") else {
            unreachable!()
        };
        assert_eq!(edit_counts(&t), Some((2, 1)));
        let ChatItem::Tool(new) = edit("b", "/p/y.ts", "", "one\ntwo") else {
            unreachable!()
        };
        assert_eq!(edit_counts(&new), Some((2, 0)));
        let ChatItem::Tool(cut) = edit("c", "/p/z.ts", "a\n… (40 more characters)", "b") else {
            unreachable!()
        };
        assert_eq!(edit_counts(&cut), None);
        assert_eq!(counts_of(&cut), Some((1, 1)));
    }

    #[test]
    fn a_patch_counts_its_lines() {
        let t = ToolItem {
            id: "p".into(),
            name: "apply_patch".into(),
            tool_kind: ToolKind::Edit,
            subtitle: "a.rs, b.rs".into(),
            preview: Some(ToolPreview::Code {
                text: "--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,2 @@\n-x\n+y\n+z".into(),
            }),
            output: Some("ok".into()),
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        };
        assert_eq!(edit_counts(&t), Some((2, 1)));
        assert_eq!(paths_of(&t), ["a.rs", "b.rs"]);
    }

    #[test]
    fn a_turn_sums_its_files_and_leaves_out_plans_and_failures() {
        let mut failed = edit("f", "/p/bad.ts", "a", "b");
        if let ChatItem::Tool(t) = &mut failed {
            t.is_error = true;
        }
        let items = vec![
            turn("t0"),
            edit("a", "/p/src/x.ts", "a\n", "b\n"),
            edit("b", "/p/src/x.ts", "", "c\nd\n"),
            edit("c", "/home/u/.claude/plans/p.md", "", "# plan\n"),
            failed,
            edit("d", "/elsewhere/y.ts", "q\n", ""),
            turn("t1"),
        ];
        let r = turn_range(&items, 6);
        assert_eq!(r, 1..6);
        let e = summarize_turn_edits(&items, r, "/p", "/home/u/.claude").unwrap();
        assert_eq!(e.files.len(), 2);
        assert_eq!(e.files[0].path, "src/x.ts");
        assert_eq!((e.files[0].add, e.files[0].del), (3, 1));
        assert_eq!(e.files[0].steps, [1, 2]);
        assert_eq!(e.files[1].path, "/elsewhere/y.ts");
        assert_eq!((e.add, e.del), (3, 2));
        assert!(summarize_turn_edits(&items, 0..0, "/p", "").is_none());
    }

    #[test]
    fn diff_lines_keep_the_context() {
        let d = diff_lines("a\nb\nc", "a\nx\nc");
        assert_eq!(
            d,
            [
                (Line::Same, "a"),
                (Line::Del, "b"),
                (Line::Add, "x"),
                (Line::Same, "c")
            ]
        );
    }
}
