//! Comments on diff lines (#272): what a comment is about, where its lines are now, how they
//! are kept, and the one message they become. A comment keeps the text of its lines and a
//! window of the file around them; where it belongs is worked out from those against the file
//! as it is, so an edit elsewhere moves it with its lines, and lines that were edited or
//! deleted make it Outdated, never a guess at other lines. What was stored is not changed by
//! that, so a comment comes back when its lines do (an undo, another branch).
//!
//! Kept in `<userData>/diff-comments/<hash>.json`, one file per folder as project memory: not
//! in the repository, and not tied to an account or a chat.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use wraithgrid_core::memory::{file_stem, normalize_folder};
use wraithgrid_core::store::write_file_atomic;

use crate::diff::{DiffFile, DiffLine, DiffLineKind, LineNos};
use crate::runner::GitRunner;

/// Lines kept on each side of the commented ones, and the most bytes they may take.
const AROUND: usize = 40;
const WINDOW_BYTES: usize = 64 * 1024;
/// A file larger than this is not read: its comments keep the lines the diff showed.
const FILE_BYTES: u64 = 4 * 1024 * 1024;
/// New files looked into for a file that is gone (a rename git was not told of).
const RENAMES_MAX: usize = 60;
const RENAME_BYTES: u64 = 1024 * 1024;
/// Quoted lines in the message, per comment, and the characters of each.
const QUOTE_LINES: usize = 80;
const QUOTE_CHARS: usize = 400;

/// Which column of a diff a line is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    New,
}

/// The version of the file a comment's lines are in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum At {
    /// The file in the folder: followed as it changes.
    Work,
    /// The last commit's (a line the uncommitted changes remove).
    Head,
    /// The version before the last turn, or before the branch: removed since, never moves.
    Before,
    /// A commit's diff, its old or new side: never moves.
    Commit { sha: String, side: Side },
}

impl At {
    pub fn side(&self) -> Side {
        match self {
            At::Work => Side::New,
            At::Head | At::Before => Side::Old,
            At::Commit { side, .. } => *side,
        }
    }
}

/// The diff a comment is made on or looked for in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Uncommitted,
    /// Last turn, or the branch.
    Since,
    Commit(String),
}

impl View {
    /// What a line on `side` of this diff belongs to.
    pub fn at(&self, side: Side) -> At {
        match (self, side) {
            (View::Commit(sha), side) => At::Commit {
                sha: sha.clone(),
                side,
            },
            (_, Side::New) => At::Work,
            (View::Uncommitted, Side::Old) => At::Head,
            (View::Since, Side::Old) => At::Before,
        }
    }

    fn shows(&self, at: &At) -> bool {
        match (self, at) {
            (_, At::Work) => !matches!(self, View::Commit(_)),
            (View::Uncommitted, At::Head) | (View::Since, At::Before) => true,
            (View::Commit(sha), At::Commit { sha: of, .. }) => sha == of,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Open,
    /// Put in a chat's message box.
    Sent,
    Resolved,
}

/// The commented lines with the file around them, as they were.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Anchor {
    pub lines: Vec<String>,
    /// The commented ones among `lines`: `from..to`.
    pub from: usize,
    pub to: usize,
    /// The number (from 1) of the first of `lines` in the file.
    pub first: u32,
    /// `lines` reach the file's end.
    pub to_end: bool,
    /// The commented lines were in the file only here (known when the file was read).
    pub only: bool,
}

impl Anchor {
    pub fn quote(&self) -> &[String] {
        self.lines.get(self.from..self.to).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub at: At,
    /// From the repository's top, `/` between folders.
    pub path: String,
    /// The lines' numbers as commented, both included.
    pub start: u32,
    pub end: u32,
    pub text: String,
    #[serde(default)]
    pub state: State,
    #[serde(default)]
    pub anchor: Anchor,
    /// The commit checked out then: files added since are where a renamed one may be.
    #[serde(default)]
    pub head: Option<String>,
}

/// Where a comment's lines are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Track {
    Here { path: String, start: u32, end: u32 },
    Outdated,
}

impl Comment {
    /// Where its lines were when it was made.
    pub fn made(&self) -> Track {
        Track::Here {
            path: self.path.clone(),
            start: self.start,
            end: self.end,
        }
    }
}

// ---- Choosing lines in a diff ---------------------------------------------------------------

/// Lines chosen on one side of a file's diff: always of one hunk, so none are hidden between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub start: u32,
    pub end: u32,
    /// The hunk's lines on that side, until the file itself is read ([`widen`]).
    pub anchor: Anchor,
}

/// A line's number on `side`; None when that side does not have it.
pub fn on_side(kind: DiffLineKind, no: LineNos, side: Side) -> Option<u32> {
    match (kind, side) {
        (DiffLineKind::Del | DiffLineKind::Ctx, Side::Old) => no.old,
        (DiffLineKind::Add | DiffLineKind::Ctx, Side::New) => no.new,
        _ => None,
    }
}

/// The hunk line `at` is in: its lines, without the header.
fn hunk_of(lines: &[DiffLine], at: usize) -> std::ops::Range<usize> {
    let is = |l: &DiffLine| l.kind == DiffLineKind::Hunk;
    let start = lines[..at].iter().rposition(is).map_or(0, |i| i + 1);
    let end = lines[at..]
        .iter()
        .position(is)
        .map_or(lines.len(), |i| at + i);
    start..end
}

/// The lines from `a` to `b` (either way round) on `side`, kept inside `a`'s hunk; None when
/// there are none on that side.
pub fn pick(file: &DiffFile, nos: &[LineNos], side: Side, a: usize, b: usize) -> Option<Picked> {
    let lines = &file.lines;
    if lines.get(a)?.kind == DiffLineKind::Hunk {
        return None;
    }
    let hunk = hunk_of(lines, a);
    let b = b.clamp(hunk.start, hunk.end - 1);
    let (lo, hi) = (a.min(b), a.max(b));
    let mut anchor = Anchor::default();
    let (mut start, mut end) = (None, 0);
    for i in hunk {
        let Some(n) = nos.get(i).and_then(|no| on_side(lines[i].kind, *no, side)) else {
            continue;
        };
        if anchor.lines.is_empty() {
            anchor.first = n;
        }
        anchor.lines.push(lines[i].text.clone());
        if (lo..=hi).contains(&i) {
            if start.is_none() {
                start = Some(n);
                anchor.from = anchor.lines.len() - 1;
            }
            anchor.to = anchor.lines.len();
            end = n;
        }
    }
    Some(Picked {
        start: start?,
        end,
        anchor,
    })
}

/// Text is the same but for its whitespace (a diff that hides whitespace shows either side's).
fn alike(a: &str, b: &str) -> bool {
    let squeezed = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    a.trim_end() == b.trim_end() || squeezed(a) == squeezed(b)
}

/// The line of a file's diff that lines `start..=end` end at, when every one of them the diff
/// shows still reads as in `quote`.
fn last_line(
    file: &DiffFile,
    nos: &[LineNos],
    side: Side,
    (start, end): (u32, u32),
    quote: &[String],
) -> Option<usize> {
    let mut last = None;
    for (i, l) in file.lines.iter().enumerate() {
        let Some(n) = nos.get(i).and_then(|no| on_side(l.kind, *no, side)) else {
            continue;
        };
        if (start..=end).contains(&n) {
            if !alike(quote.get((n - start) as usize)?, &l.text) {
                return None;
            }
            last = Some(i);
        }
    }
    last
}

/// Where a comment shows in a view: the file (an index into `files`) and the line it goes
/// under. None when the view does not have its lines.
pub fn spot<'a>(
    c: &Comment,
    track: &Track,
    view: &View,
    files: impl IntoIterator<Item = (&'a DiffFile, &'a [LineNos])>,
) -> Option<(usize, usize)> {
    if !view.shows(&c.at) {
        return None;
    }
    let side = c.at.side();
    let quote = c.anchor.quote();
    // A turn that has ended shows the files as it left them: there the lines may still be
    // where they were commented, though the file has moved on.
    let made = (*view == View::Since).then(|| c.made());
    let files: Vec<_> = files.into_iter().collect();
    for t in [Some(track), made.as_ref()].into_iter().flatten() {
        let Track::Here { path, start, end } = t else {
            continue;
        };
        for (i, (f, nos)) in files.iter().enumerate() {
            let name = match side {
                Side::Old => f.old_path.as_deref().unwrap_or(&f.path),
                Side::New => &f.path,
            };
            if plain_path(name) != *path {
                continue;
            }
            if let Some(l) = last_line(f, nos, side, (*start, *end), quote) {
                return Some((i, l));
            }
        }
    }
    None
}

// ---- Following lines ------------------------------------------------------------------------

fn same(a: &str, b: &str) -> bool {
    a.trim_end() == b.trim_end()
}

/// Where `block` is in `lines`: the first two places, enough to know whether it is one.
fn places(block: &[String], lines: &[&str]) -> Vec<usize> {
    if block.is_empty() || block.len() > lines.len() {
        return vec![];
    }
    lines
        .windows(block.len())
        .enumerate()
        .filter(|(_, w)| w.iter().zip(block).all(|(a, b)| same(a, b)))
        .map(|(i, _)| i)
        .take(2)
        .collect()
}

/// Pairs the lines of `old` with those of `new` they became (patience diff): the common start
/// and end, then the lines that are in both exactly once, then the same between those. Lines
/// it can't tell apart stay unpaired. `ends`: the start (end) of both is the same place.
fn pair(
    old: &[&str],
    new: &[&str],
    (o, n): (usize, usize),
    ends: (bool, bool),
    out: &mut [Option<usize>],
) {
    let (mut a, mut b) = (0, 0);
    let (mut a1, mut b1) = (old.len(), new.len());
    while ends.0 && a < a1 && b < b1 && old[a] == new[b] {
        out[o + a] = Some(n + b);
        a += 1;
        b += 1;
    }
    while ends.1 && a < a1 && b < b1 && old[a1 - 1] == new[b1 - 1] {
        a1 -= 1;
        b1 -= 1;
        out[o + a1] = Some(n + b1);
    }
    if a == a1 || b == b1 {
        return;
    }
    // How often each line is in both, and where.
    let mut seen: HashMap<&str, (usize, usize, usize, usize)> = HashMap::new();
    for (i, l) in old[a..a1].iter().enumerate() {
        let e = seen.entry(l).or_default();
        (e.0, e.1) = (e.0 + 1, a + i);
    }
    for (i, l) in new[b..b1].iter().enumerate() {
        if let Some(e) = seen.get_mut(l) {
            (e.2, e.3) = (e.2 + 1, b + i);
        }
    }
    let mut once: Vec<(usize, usize)> = seen
        .into_values()
        .filter(|e| e.0 == 1 && e.2 == 1)
        .map(|e| (e.1, e.3))
        .collect();
    once.sort_unstable();
    let anchors = rising(&once);
    if anchors.is_empty() {
        return;
    }
    let (mut from, mut start) = ((a, b), ends.0);
    for (i, j) in anchors {
        pair(
            &old[from.0..i],
            &new[from.1..j],
            (o + from.0, n + from.1),
            (start, true),
            out,
        );
        out[o + i] = Some(n + j);
        (from, start) = ((i + 1, j + 1), true);
    }
    pair(
        &old[from.0..a1],
        &new[from.1..b1],
        (o + from.0, n + from.1),
        (true, ends.1),
        out,
    );
}

/// The longest run of pairs whose second numbers rise too (the first are sorted).
fn rising(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = vec![];
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (i, p) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&t| pairs[t].1 < p.1);
        before[i] = at.checked_sub(1).map(|k| tails[k]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut out = vec![];
    let mut at = tails.last().copied();
    while let Some(i) = at {
        out.push(pairs[i]);
        at = before[i];
    }
    out.reverse();
    out
}

/// Letters and digits enough to tell a line from the braces and blanks every file repeats.
fn telling(quote: &[String]) -> bool {
    quote
        .iter()
        .flat_map(|l| l.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
        >= 8
}

/// Where the anchor's lines are in the file as it is now (an index), and how many lines of its
/// window are still there. None: they were edited, deleted or split up, or can't be told from
/// others like them.
fn follow(a: &Anchor, now: &[&str]) -> (Option<usize>, usize) {
    let quote = a.quote();
    if quote.is_empty() {
        return (None, 0);
    }
    // Nothing near them changed: the window as it was, in its place or at one other.
    let first = (a.first as usize).saturating_sub(1);
    let in_place = now
        .get(first..first + a.lines.len())
        .is_some_and(|w| w.iter().zip(&a.lines).all(|(x, y)| same(x, y)));
    if in_place {
        return (Some(first + a.from), a.lines.len());
    }
    if let [at] = places(&a.lines, now)[..] {
        return (Some(at + a.from), a.lines.len());
    }
    let old: Vec<&str> = a.lines.iter().map(|l| l.trim_end()).collect();
    let new: Vec<&str> = now.iter().map(|l| l.trim_end()).collect();
    let mut to = vec![None; old.len()];
    let start = a.first == 1;
    pair(&old, &new, (0, 0), (start, a.to_end), &mut to);
    let kept = to.iter().flatten().count();
    let whole = a.only && telling(quote);
    let at = to[a.from].filter(|at| {
        let together = (a.from..a.to).all(|i| to[i] == Some(at + i - a.from));
        // A neighbour came along too, else they may be another copy of the same words.
        let above = match a.from {
            0 => start && *at == 0,
            i => *at > 0 && to[i - 1] == Some(at - 1),
        };
        let end = at + quote.len();
        let below = match to.get(a.to) {
            Some(next) => *next == Some(end),
            None => a.to_end && end == new.len(),
        };
        together && (above || below || (whole && places(quote, now).len() == 1))
    });
    // Moved as a whole past other lines: the only ones like it before and now.
    let at = at.or_else(|| match places(quote, now)[..] {
        [at] if whole => Some(at),
        _ => None,
    });
    (at, kept)
}

fn text_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// The window around `start..start + len` (indexes) of a file.
fn window(lines: &[&str], start: usize, len: usize) -> Anchor {
    let (mut lo, mut hi) = (start, start + len);
    let mut room = WINDOW_BYTES;
    for _ in 0..AROUND {
        if lo > 0 && lines[lo - 1].len() < room {
            lo -= 1;
            room -= lines[lo].len();
        }
        if hi < lines.len() && lines[hi].len() < room {
            room -= lines[hi].len();
            hi += 1;
        }
    }
    let kept: Vec<String> = lines[lo..hi]
        .iter()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    let quote = &kept[start - lo..start - lo + len];
    Anchor {
        only: places(quote, lines).len() == 1,
        from: start - lo,
        to: start - lo + len,
        first: lo as u32 + 1,
        to_end: hi == lines.len(),
        lines: kept,
    }
}

// ---- Reading the files ----------------------------------------------------------------------

/// A path as git prints it, without its quoting: `caf\303\251.txt` is `café.txt`.
pub fn plain_path(p: &str) -> String {
    if !p.contains('\\') {
        return p.to_string();
    }
    let mut out: Vec<u8> = vec![];
    let mut rest = p.as_bytes();
    while let [c, tail @ ..] = rest {
        rest = tail;
        if *c != b'\\' {
            out.push(*c);
            continue;
        }
        let octal = |s: &[u8]| {
            let d = s.get(..3)?;
            let ok = d.iter().all(|c| (b'0'..=b'7').contains(c)) && d[0] < b'4';
            ok.then(|| (d[0] - b'0') * 64 + (d[1] - b'0') * 8 + (d[2] - b'0'))
        };
        if let Some(b) = octal(tail) {
            out.push(b);
            rest = &tail[3..];
        } else if let [e, tail @ ..] = tail {
            out.push(match e {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'a' => 7,
                b'b' => 8,
                b'v' => 11,
                b'f' => 12,
                e => *e,
            });
            rest = tail;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| p.to_string())
}

/// A file of the repository as text; None when it is not there, is a link, is outside it, or
/// is larger than `max`.
fn read(top: &Path, path: &str, max: u64) -> Option<String> {
    let rel = Path::new(path);
    if path.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let file = top.join(rel);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    let bytes = std::fs::read(&file).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn top_of(run: &dyn GitRunner, cwd: &Path) -> Option<PathBuf> {
    let top = run
        .run(&["rev-parse", "--show-toplevel"], cwd, false)
        .ok()?;
    let top = top.trim_end_matches(['\r', '\n']);
    (!top.is_empty()).then(|| PathBuf::from(top))
}

fn at_head(run: &dyn GitRunner, top: &Path, path: &str) -> Option<String> {
    run.run(&["show", &format!("HEAD:{path}")], top, false).ok()
}

/// A new comment's anchor read from the file itself, so it can be followed further than the
/// few lines the diff showed; also the commit checked out. Left as it is when the file no
/// longer has the lines, and for a version that never changes.
pub fn widen(run: &dyn GitRunner, cwd: &Path, c: &mut Comment) {
    let Some(top) = top_of(run, cwd) else {
        return;
    };
    c.head = run
        .run(&["rev-parse", "--verify", "--quiet", "HEAD"], &top, false)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let text = match c.at {
        At::Work => read(&top, &c.path, FILE_BYTES),
        At::Head => at_head(run, &top, &c.path),
        _ => None,
    };
    let Some(text) = text else { return };
    let lines = text_lines(&text);
    let len = c.anchor.quote().len();
    let made = (c.start as usize).saturating_sub(1);
    // The diff may hide whitespace changes: the file's own text counts.
    let in_place = lines
        .get(made..made + len)
        .is_some_and(|w| w.iter().zip(c.anchor.quote()).all(|(a, b)| alike(a, b)));
    let at = if in_place {
        Some(made)
    } else {
        follow(&c.anchor, &lines).0
    };
    if let Some(at) = at.filter(|_| len > 0) {
        c.anchor = window(&lines, at, len);
    }
}

/// Files that were not there at `head`: added since, or not known to git yet.
fn new_files(run: &dyn GitRunner, top: &Path, head: Option<&str>) -> Vec<String> {
    let list = |args: &[&str]| run.run(args, top, false).unwrap_or_default();
    let mut out = list(&["ls-files", "-z", "--others", "--exclude-standard"]);
    if let Some(head) = head.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
        out.push('\0');
        out.push_str(&list(&[
            "diff",
            "--name-only",
            "-z",
            "--no-ext-diff",
            "--no-renames",
            "--diff-filter=A",
            head,
            "--",
        ]));
    }
    out.split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Where a file that is gone went: the new file that kept at least half of the lines around
/// the comment, and the lines themselves. Two as good as each other: not known.
fn renamed(top: &Path, c: &Comment, new: &[String]) -> Track {
    let stem = |p: &str| name_of(p).split('.').next().unwrap_or("").to_string();
    let rank = |p: &String| {
        if name_of(p) == name_of(&c.path) {
            0
        } else if stem(p) == stem(&c.path) {
            1
        } else {
            2
        }
    };
    let mut new: Vec<&String> = new.iter().collect();
    new.sort_by_key(|p| rank(p));
    new.dedup();
    let mut best: Option<((usize, usize), Track)> = None;
    let mut tie = false;
    for path in new.into_iter().take(RENAMES_MAX) {
        let Some(text) = read(top, path, RENAME_BYTES) else {
            continue;
        };
        let (at, kept) = follow(&c.anchor, &text_lines(&text));
        let Some(at) = at.filter(|_| kept * 2 >= c.anchor.lines.len()) else {
            continue;
        };
        let score = (kept, 2 - rank(path));
        let than = best.as_ref().map(|(s, _)| *s);
        if than.is_none_or(|s| score > s) {
            tie = false;
            best = Some((score, here(path, at, c.anchor.quote().len())));
        } else if than == Some(score) {
            tie = true;
        }
    }
    match best {
        Some((_, track)) if !tie => track,
        _ => Track::Outdated,
    }
}

fn here(path: &str, at: usize, len: usize) -> Track {
    Track::Here {
        path: path.to_string(),
        start: at as u32 + 1,
        end: (at + len) as u32,
    }
}

/// Where every comment's lines are now, by comment id. Reads the commented files (and asks git
/// for new ones when one is gone), so not for the UI thread.
pub fn track(run: &dyn GitRunner, cwd: &Path, comments: &[Comment]) -> HashMap<String, Track> {
    let moves = |c: &&Comment| matches!(c.at, At::Work | At::Head);
    let mut out: HashMap<String, Track> = comments
        .iter()
        .filter(|c| !moves(c))
        .map(|c| (c.id.clone(), c.made()))
        .collect();
    let live: Vec<&Comment> = comments.iter().filter(moves).collect();
    if live.is_empty() {
        return out;
    }
    let Some(top) = top_of(run, cwd) else {
        return out;
    };
    let mut texts: HashMap<(bool, &str), Option<String>> = HashMap::new();
    let mut new: HashMap<Option<&str>, Vec<String>> = HashMap::new();
    for c in live {
        let work = c.at == At::Work;
        let text = texts.entry((work, &c.path)).or_insert_with(|| {
            if work {
                read(&top, &c.path, FILE_BYTES)
            } else {
                at_head(run, &top, &c.path)
            }
        });
        let track = match text {
            Some(t) => match follow(&c.anchor, &text_lines(t)).0 {
                Some(at) => here(&c.path, at, c.anchor.quote().len()),
                None => Track::Outdated,
            },
            None if work && !top.join(&c.path).exists() => {
                let new = new
                    .entry(c.head.as_deref())
                    .or_insert_with(|| new_files(run, &top, c.head.as_deref()));
                renamed(&top, c, new)
            }
            None => Track::Outdated,
        };
        out.insert(c.id.clone(), track);
    }
    out
}

// ---- Words ----------------------------------------------------------------------------------

/// `line 4`, `lines 4–9`.
pub fn lines_label(start: u32, end: u32) -> String {
    if start == end {
        format!("line {start}")
    } else {
        format!("lines {start}\u{2013}{end}")
    }
}

/// A comment's file and lines as they are known now.
pub fn place_of<'a>(c: &'a Comment, track: Option<&'a Track>) -> (&'a str, u32, u32) {
    match track {
        Some(Track::Here { path, start, end }) => (path, *start, *end),
        _ => (&c.path, c.start, c.end),
    }
}

/// What the numbers are of, when not of the file as it is.
fn version_note(c: &Comment, track: Option<&Track>) -> String {
    let short = |sha: &str| sha.chars().take(8).collect::<String>();
    match &c.at {
        _ if track == Some(&Track::Outdated) => {
            " (as numbered when I commented; these lines have changed since)".into()
        }
        At::Work => String::new(),
        At::Head => " (removed; numbered as in the last commit)".into(),
        At::Before => " (removed; numbered as before the change)".into(),
        At::Commit {
            sha,
            side: Side::New,
        } => format!(" (as in commit {})", short(sha)),
        At::Commit {
            sha,
            side: Side::Old,
        } => {
            format!(" (removed by commit {}; numbered as before it)", short(sha))
        }
    }
}

/// The comments as one message, by file and line: the place, the quoted lines, the comment.
pub fn message(comments: &[&Comment], tracks: &HashMap<String, Track>) -> String {
    let mut list: Vec<_> = comments
        .iter()
        .map(|c| {
            let track = tracks.get(&c.id);
            (place_of(c, track), track, *c)
        })
        .collect();
    list.sort_by_key(|(place, ..)| *place);
    let mut out = String::from(if list.len() == 1 {
        "A comment on the changes in this folder:"
    } else {
        "Comments on the changes in this folder:"
    });
    for (i, ((path, start, end), track, c)) in list.into_iter().enumerate() {
        // A file name may hold a line break: it stays one name.
        let path = path.replace(|ch: char| ch.is_control(), "?");
        let quote = c.anchor.quote();
        let mut code: Vec<String> = quote
            .iter()
            .take(QUOTE_LINES)
            .map(|l| match l.char_indices().nth(QUOTE_CHARS) {
                Some((cut, _)) => format!("{}\u{2026}", &l[..cut]),
                None => l.clone(),
            })
            .collect();
        if quote.len() > QUOTE_LINES {
            code.push(format!("\u{2026} {} more lines", quote.len() - QUOTE_LINES));
        }
        let code = code.join("\n");
        // Longer than any run of backticks in the code, so the code can't end it.
        let run = code
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat(run.max(2) + 1);
        out.push_str(&format!(
            "\n\n{}. {path}, {}{}\n{fence}\n{code}\n{fence}\n{}",
            i + 1,
            lines_label(start, end),
            version_note(c, track),
            c.text.trim()
        ));
    }
    out
}

// ---- Keeping them ---------------------------------------------------------------------------

#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    folder: String,
    comments: Vec<Comment>,
}

/// `<userData>/diff-comments/<hash>.json` for a folder.
pub fn comments_file(user_data: &Path, folder: &str, home: &str) -> PathBuf {
    let stem = file_stem(&normalize_folder(folder, home));
    user_data.join("diff-comments").join(format!("{stem}.json"))
}

/// A folder's comments. A file that can't be read as such is set aside, not written over.
pub fn load(user_data: &Path, folder: &str, home: &str) -> Vec<Comment> {
    let file = comments_file(user_data, folder, home);
    let Ok(text) = std::fs::read_to_string(&file) else {
        return vec![];
    };
    match serde_json::from_str::<Kept>(&text) {
        Ok(k) => k.comments,
        Err(_) => {
            let _ = std::fs::rename(&file, file.with_extension("json.bad"));
            vec![]
        }
    }
}

/// Writes a folder's comments (atomically); none left removes the file.
pub fn save(
    user_data: &Path,
    folder: &str,
    home: &str,
    comments: &[Comment],
) -> std::io::Result<()> {
    let file = comments_file(user_data, folder, home);
    if comments.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let kept = Kept {
        folder: folder.to_string(),
        comments: comments.to_vec(),
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_file_atomic(&file, &serde_json::to_string_pretty(&kept)?)
}
