//! The Changes panel's pure diff work (`lib/diff.ts`): line numbers from the hunk headers, the
//! split view's rows, which files start open, and the flat row list the panel's virtual list
//! draws (file cards made of rows, so a long diff only lays out what is on screen).

use wraithgrid_git::{DiffFile, DiffLine, DiffLineKind};

/// Where a line is in the file before and after; None on a side that does not have it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineNos {
    pub old: Option<u32>,
    pub new: Option<u32>,
}

/// `@@ -12,3 +12,4 @@` → (12, 12).
fn hunk_start(text: &str) -> (u32, u32) {
    let rest = text.strip_prefix("@@ -").unwrap_or("");
    let num = |s: &str| -> u32 {
        s.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    };
    let old = num(rest);
    let new = rest
        .split_once(" +")
        .map(|(_, r)| num(r))
        .unwrap_or_default();
    (old, new)
}

/// Each line's numbers, counted from its hunk's header (`lineNumbers`).
pub fn line_numbers(lines: &[DiffLine]) -> Vec<LineNos> {
    let (mut before, mut after) = (0u32, 0u32);
    lines
        .iter()
        .map(|l| match l.kind {
            DiffLineKind::Hunk => {
                (before, after) = hunk_start(&l.text);
                LineNos::default()
            }
            DiffLineKind::Meta => LineNos::default(),
            DiffLineKind::Add => {
                after += 1;
                LineNos {
                    old: None,
                    new: Some(after - 1),
                }
            }
            DiffLineKind::Del => {
                before += 1;
                LineNos {
                    old: Some(before - 1),
                    new: None,
                }
            }
            DiffLineKind::Ctx => {
                before += 1;
                after += 1;
                LineNos {
                    old: Some(before - 1),
                    new: Some(after - 1),
                }
            }
        })
        .collect()
}

/// One side of a split row: the line (an index into the file's lines) and its number there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitSide {
    pub line: usize,
    pub n: Option<u32>,
    /// Removed (left) or added (right); false for context, which both sides show.
    pub changed: bool,
}

/// A row of the split view: old on the left, new on the right, or a full-width header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitRow {
    Pair {
        left: Option<SplitSide>,
        right: Option<SplitSide>,
    },
    /// A hunk header or a `\ No newline` note: the line, full width.
    Full(usize),
}

/// The split view's rows (`splitRows`): context on both sides with their own numbers; a run of
/// removed lines and the added lines after it line up row by row (the longer run leaves the
/// other side empty), so a changed line sits beside what replaced it.
pub fn split_rows(lines: &[DiffLine], nos: &[LineNos]) -> Vec<SplitRow> {
    let mut rows = Vec::with_capacity(lines.len());
    let (mut del, mut add): (Vec<SplitSide>, Vec<SplitSide>) = (vec![], vec![]);
    let flush = |rows: &mut Vec<SplitRow>, del: &mut Vec<SplitSide>, add: &mut Vec<SplitSide>| {
        for i in 0..del.len().max(add.len()) {
            rows.push(SplitRow::Pair {
                left: del.get(i).copied(),
                right: add.get(i).copied(),
            });
        }
        del.clear();
        add.clear();
    };
    for (i, l) in lines.iter().enumerate() {
        let no = nos.get(i).copied().unwrap_or_default();
        match l.kind {
            DiffLineKind::Del => del.push(SplitSide {
                line: i,
                n: no.old,
                changed: true,
            }),
            DiffLineKind::Add => add.push(SplitSide {
                line: i,
                n: no.new,
                changed: true,
            }),
            DiffLineKind::Hunk | DiffLineKind::Meta => {
                flush(&mut rows, &mut del, &mut add);
                rows.push(SplitRow::Full(i));
            }
            DiffLineKind::Ctx => {
                flush(&mut rows, &mut del, &mut add);
                rows.push(SplitRow::Pair {
                    left: Some(SplitSide {
                        line: i,
                        n: no.old,
                        changed: false,
                    }),
                    right: Some(SplitSide {
                        line: i,
                        n: no.new,
                        changed: false,
                    }),
                });
            }
        }
    }
    flush(&mut rows, &mut del, &mut add);
    rows
}

/// Which list a file is in, for `file_starts_open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Uncommitted,
    Source,
    Commit,
}

/// Whether a file starts open (`fileStartsOpen`): Settings → Files start collapsed closes them
/// all; else uncommitted ones all open, Last turn / Branch up to 30 files, a commit's only when
/// it is the one file.
pub fn file_starts_open(list: ListKind, count: usize, collapsed: bool) -> bool {
    if collapsed {
        return false;
    }
    match list {
        ListKind::Uncommitted => true,
        ListKind::Source => count <= 30,
        ListKind::Commit => count == 1,
    }
}

/// Tabs to the next stop of 8 columns (a `<pre>`'s `tab-size`), from `col`.
pub fn expand_tabs(text: &str, col: usize) -> String {
    if !text.contains('\t') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut c = col;
    for ch in text.chars() {
        if ch == '\t' {
            let n = 8 - c % 8;
            out.extend(std::iter::repeat_n(' ', n));
            c += n;
        } else {
            out.push(ch);
            c += 1;
        }
    }
    out
}

/// Bounds a paint callback writes and the next frame reads (files are parsed off the UI
/// thread, so `Send`).
#[derive(Clone, Debug, Default)]
pub struct BarBounds(std::sync::Arc<std::sync::Mutex<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>);

impl BarBounds {
    pub fn get(&self) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.0.lock().ok().and_then(|b| *b)
    }

    pub fn set(&self, b: Option<gpui_kit::Bounds<gpui_kit::Pixels>>) {
        if let Ok(mut at) = self.0.lock() {
            *at = b;
        }
    }
}

/// A parsed file as the panel draws it: its numbers, split rows and digit width worked out once.
#[derive(Clone, Debug)]
pub struct FileView {
    pub file: DiffFile,
    pub nos: Vec<LineNos>,
    pub split: Vec<SplitRow>,
    /// Digits of the file's last line number (`--dl-ch`).
    pub digits: usize,
    pub open: bool,
    /// The folder part of the path (`src/`), shown faint before the name.
    pub dir: String,
    pub name: String,
    /// The longest unified line in columns (its sign included), and how far the unified body
    /// is scrolled sideways (px): its lines don't wrap, as in a `<pre>`.
    pub cols: usize,
    pub hscroll: f32,
    /// Where its sideways scrollbar was drawn last frame (the track), for the thumb and drags.
    pub bar: BarBounds,
}

impl FileView {
    pub fn new(file: DiffFile, open: bool) -> FileView {
        let nos = line_numbers(&file.lines);
        let split = split_rows(&file.lines, &nos);
        let last = nos
            .iter()
            .map(|n| n.old.unwrap_or(0).max(n.new.unwrap_or(0)))
            .max()
            .unwrap_or(0);
        let name = file
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&file.path)
            .to_string();
        let dir = file.path[..file.path.len() - name.len()].to_string();
        let cols = file
            .lines
            .iter()
            .map(|l| expand_tabs(&l.text, 1).chars().count() + 1)
            .max()
            .unwrap_or(0);
        FileView {
            cols,
            hscroll: 0.,
            bar: Default::default(),
            digits: last.to_string().len(),
            nos,
            split,
            open,
            dir,
            name,
            file,
        }
    }

    /// The rows the file's body takes in the chosen layout.
    pub fn body_len(&self, split: bool) -> usize {
        if split {
            self.split.len()
        } else {
            self.file.lines.len()
        }
    }
}

/// Every file of a patch, open as `file_starts_open` says.
pub fn file_views(files: Vec<DiffFile>, list: ListKind, collapsed: bool) -> Vec<FileView> {
    let open = file_starts_open(list, files.len(), collapsed);
    files.into_iter().map(|f| FileView::new(f, open)).collect()
}

/// Total lines added and removed.
pub fn totals(files: &[FileView]) -> (usize, usize) {
    files
        .iter()
        .fold((0, 0), |(a, r), f| (a + f.file.added, r + f.file.removed))
}

// ---- The flat row list --------------------------------------------------------------------

/// Which set of files a row's card belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Src {
    /// The working tree's changes (Changes → Uncommitted).
    Work,
    /// Last turn, Branch or a picked commit (Changes, read-only).
    Source,
    /// A commit opened in History.
    Commit,
}

/// The two lists of changed files without a diff: past the cut, and untracked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plain {
    NotShown,
    Untracked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    /// Space above or below the list (`.dp-bd` padding).
    Pad(u8),
    /// A read-only source's "what it compares" line (`.dp-what`).
    What,
    /// A file's header (`.df-top`).
    Head(Src, usize),
    /// The discard confirm under a file's header (`.df-ask`).
    Ask(Src, usize),
    /// `Binary file`.
    Binary(Src, usize),
    /// The body's padding above (`top`) or below its lines.
    BodyPad(Src, usize, bool),
    /// A unified line: file, line.
    Line(Src, usize, usize),
    /// A split row: file, row.
    Pair(Src, usize, usize),
    /// A plain list's header, item, and the confirm under an item.
    PlainHead(Plain),
    PlainItem(Plain, usize),
    PlainAsk(Plain, usize),
    PlainEnd(Plain),
    /// A centred note (`.dp-empty`), by number: see the panel's `note_text`.
    Note(u8),
    /// The hint under a branch diff (`.dp-foot-note`).
    FootNote,
}

/// One row: what it draws, and whether it starts or ends its card (rounded corners there).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Row {
    pub kind: RowKind,
    pub first: bool,
    pub last: bool,
}

impl Row {
    pub fn plain(kind: RowKind) -> Row {
        Row {
            kind,
            first: false,
            last: false,
        }
    }
}

/// Appends a card's rows, marking its first and last.
pub fn push_card(rows: &mut Vec<Row>, card: impl IntoIterator<Item = RowKind>) {
    let start = rows.len();
    rows.extend(card.into_iter().map(Row::plain));
    if rows.len() > start {
        rows[start].first = true;
        let end = rows.len() - 1;
        rows[end].last = true;
    }
}

/// A file's card: header, its confirm, then its body when open.
pub fn file_card(rows: &mut Vec<Row>, src: Src, i: usize, f: &FileView, split: bool, asking: bool) {
    let mut card = vec![RowKind::Head(src, i)];
    if asking {
        card.push(RowKind::Ask(src, i));
    }
    if f.open {
        if f.file.binary {
            card.push(RowKind::Binary(src, i));
        } else {
            card.push(RowKind::BodyPad(src, i, true));
            let n = f.body_len(split);
            if split {
                card.extend((0..n).map(|r| RowKind::Pair(src, i, r)));
            } else {
                card.extend((0..n).map(|l| RowKind::Line(src, i, l)));
            }
            card.push(RowKind::BodyPad(src, i, false));
        }
    }
    push_card(rows, card);
}

/// The splice that turns `old` into `new`: (start, removed, inserted), keeping the common
/// head and tail, so the list keeps its scroll position and measured rows.
pub fn splice_of<T: PartialEq>(old: &[T], new: &[T]) -> Option<(usize, usize, usize)> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if head == old.len() && head == new.len() {
        return None;
    }
    let max_tail = old.len().min(new.len()) - head;
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max_tail)
        .take_while(|(a, b)| a == b)
        .count();
    Some((head, old.len() - head - tail, new.len() - head - tail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wraithgrid_git::parse_patch;

    const PATCH: &str = "diff --git a/src/a.ts b/src/a.ts\nindex 1..2 100644\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -10,4 +10,5 @@ fn\n ctx one\n-old two\n-old three\n+new two\n+new three\n+new four\n ctx five\n\\ No newline at end of file\n";

    fn lines() -> Vec<DiffLine> {
        parse_patch(PATCH).remove(0).lines
    }

    #[test]
    fn numbers_count_from_the_hunk_header() {
        let nos = line_numbers(&lines());
        let pairs: Vec<(Option<u32>, Option<u32>)> = nos.iter().map(|n| (n.old, n.new)).collect();
        assert_eq!(
            pairs,
            vec![
                (None, None),
                (Some(10), Some(10)),
                (Some(11), None),
                (Some(12), None),
                (None, Some(11)),
                (None, Some(12)),
                (None, Some(13)),
                (Some(13), Some(14)),
                (None, None),
            ]
        );
        assert_eq!(hunk_start("@@ -1 +1 @@"), (1, 1));
        assert_eq!(hunk_start("@@ -0,0 +1,3 @@"), (0, 1));
    }

    #[test]
    fn split_rows_line_up_a_run_of_changes() {
        let l = lines();
        let rows = split_rows(&l, &line_numbers(&l));
        let side = |s: Option<SplitSide>| s.map(|s| (s.line, s.n, s.changed));
        assert_eq!(rows[0], SplitRow::Full(0));
        let pairs: Vec<_> = rows
            .iter()
            .filter_map(|r| match r {
                SplitRow::Pair { left, right } => Some((side(*left), side(*right))),
                SplitRow::Full(_) => None,
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                (Some((1, Some(10), false)), Some((1, Some(10), false))),
                (Some((2, Some(11), true)), Some((4, Some(11), true))),
                (Some((3, Some(12), true)), Some((5, Some(12), true))),
                (None, Some((6, Some(13), true))),
                (Some((7, Some(13), false)), Some((7, Some(14), false))),
            ]
        );
        assert_eq!(rows.last(), Some(&SplitRow::Full(8)));
    }

    #[test]
    fn files_start_open_as_the_react_panel_says() {
        assert!(file_starts_open(ListKind::Uncommitted, 500, false));
        assert!(file_starts_open(ListKind::Source, 30, false));
        assert!(!file_starts_open(ListKind::Source, 31, false));
        assert!(file_starts_open(ListKind::Commit, 1, false));
        assert!(!file_starts_open(ListKind::Commit, 2, false));
        assert!(!file_starts_open(ListKind::Uncommitted, 1, true));
    }

    #[test]
    fn a_file_view_knows_its_name_dir_and_width() {
        let f = FileView::new(parse_patch(PATCH).remove(0), true);
        assert_eq!((f.dir.as_str(), f.name.as_str()), ("src/", "a.ts"));
        assert_eq!(f.digits, 2);
        assert_eq!(totals(&[f]), (3, 2));
    }

    #[test]
    fn tabs_go_to_the_next_stop_of_eight() {
        assert_eq!(expand_tabs("a\tb", 0), "a       b");
        assert_eq!(expand_tabs("\tx", 1), "       x");
        assert_eq!(expand_tabs("plain", 0), "plain");
    }

    #[test]
    fn a_card_marks_its_ends_and_follows_the_layout() {
        let f = FileView::new(parse_patch(PATCH).remove(0), true);
        let mut rows = vec![];
        file_card(&mut rows, Src::Work, 0, &f, false, true);
        assert_eq!(rows.len(), 1 + 1 + 1 + 9 + 1);
        assert!(rows[0].first && !rows[0].last);
        assert_eq!(rows[1].kind, RowKind::Ask(Src::Work, 0));
        assert!(rows.last().unwrap().last);
        let mut split = vec![];
        file_card(&mut split, Src::Work, 0, &f, true, false);
        assert_eq!(split.len(), 1 + 1 + f.split.len() + 1);
        let mut closed = vec![];
        let mut c = f.clone();
        c.open = false;
        file_card(&mut closed, Src::Work, 0, &c, false, false);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].first && closed[0].last);
    }

    #[test]
    fn a_splice_keeps_the_common_head_and_tail() {
        assert_eq!(splice_of(&[1, 2, 3], &[1, 2, 3]), None);
        assert_eq!(splice_of(&[1, 2, 3], &[1, 9, 9, 3]), Some((1, 1, 2)));
        assert_eq!(splice_of(&[1, 2, 3], &[1, 2]), Some((2, 1, 0)));
        assert_eq!(splice_of(&[] as &[u8], &[1]), Some((0, 0, 1)));
        assert_eq!(splice_of(&[1, 1], &[1]), Some((1, 1, 0)));
    }
}
