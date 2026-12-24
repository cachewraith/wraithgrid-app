//! Search over every saved chat (#278): the text of each chat's saved view, held in memory and
//! scanned. No word index, so a match is any run of characters: Khmer, Thai and Lao, which put
//! no spaces between words, are found like any other text. Read in the background from the app's
//! own `chats/` folder (never a CLI's files); a chat is read again only when its file changed.
//! Nothing is written to disk, so a deleted chat leaves nothing behind.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use serde::Deserialize;

use crate::plain::plain_markdown;
use crate::thread::{ChatItem, ChatThread};
use crate::views::view_file;

/// Between two messages: never typed, so no match runs from one into the next.
const SEP: char = '\0';
/// How much of a line is shown before a match and in all (characters).
const BEFORE: usize = 36;
const LINE_MAX: usize = 220;
/// Threads that read the saved chats the first time.
const READERS: usize = 3;

/// What a saved view's file was when it was read.
type Stamp = (u64, Option<SystemTime>);

/// One saved chat's messages, packed: `text` holds them one after the other, `ids` their ids.
#[derive(Debug, Default, PartialEq)]
struct ChatText {
    text: String,
    ids: String,
    /// Where each message ends in `text` and its id in `ids`.
    ends: Vec<(usize, usize)>,
    /// When its newest message was sent (ms), when the view says.
    at: Option<i64>,
    stamp: Stamp,
}

impl ChatText {
    fn push(&mut self, id: &str, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.text.push_str(text);
        self.text.push(SEP);
        self.ids.push_str(id);
        self.ends.push((self.text.len(), self.ids.len()));
    }

    fn seen(&mut self, at: Option<i64>) {
        self.at = self.at.max(at);
    }

    /// The id of the message at byte `pos` of `text`.
    fn id_at(&self, pos: usize) -> &str {
        let i = self.ends.partition_point(|(end, _)| *end <= pos);
        let from = if i == 0 { 0 } else { self.ends[i - 1].1 };
        self.ends.get(i).map_or("", |(_, to)| &self.ids[from..*to])
    }

    fn file_ms(&self) -> Option<i64> {
        let since = self.stamp.1?.duration_since(UNIX_EPOCH).ok()?;
        i64::try_from(since.as_millis()).ok()
    }
}

/// The fields searched; the rest of a view (tool output, images) is skipped as it is read.
#[derive(Deserialize)]
struct Saved {
    items: Vec<SavedItem>,
}

#[derive(Deserialize)]
struct SavedItem {
    kind: String,
    id: String,
    text: Option<String>,
    at: Option<i64>,
}

/// The messages of a saved view: what was sent, answered, and carried over from another CLI.
fn read_view(raw: &str) -> ChatText {
    let mut out = ChatText::default();
    match serde_json::from_str::<Saved>(raw) {
        Ok(saved) => {
            for it in saved.items {
                let text = it.text.unwrap_or_default();
                match it.kind.as_str() {
                    "assistant" => out.push(&it.id, &plain_markdown(&text)),
                    "user" | "handoff" => out.push(&it.id, &text),
                    _ => continue,
                }
                out.seen(it.at);
            }
        }
        // An item that is no item: read it as the chat view does, which drops only that one.
        Err(_) => {
            for it in ChatThread::parse(Some(raw)).items {
                match &it {
                    ChatItem::Assistant { id, text, at } => {
                        out.push(id, &plain_markdown(text));
                        out.seen(*at);
                    }
                    ChatItem::User { id, text, at, .. } => {
                        out.push(id, text);
                        out.seen(*at);
                    }
                    ChatItem::Handoff { id, text, .. } => out.push(id, text),
                    _ => {}
                }
            }
        }
    }
    out.text.shrink_to_fit();
    out.ids.shrink_to_fit();
    out.ends.shrink_to_fit();
    out
}

/// A chat to look in, as the app's config has it now: one per row, so a chat that was deleted
/// or moved to another account is never shown as it was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    /// Its saved views: its own first, then the chats it was continued from in another CLI.
    pub views: Vec<String>,
    pub title: String,
    /// When it was last used (ms) as far as the config knows; its messages know better.
    pub used_at: i64,
}

/// The matching line of a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The saved view it is in and the message there.
    pub view: String,
    pub item: String,
    /// The line around the match, cut to what a row shows, and the match in it.
    pub line: String,
    pub mark: Range<usize>,
    /// The match as the message has it (its own capitals and invisible spaces).
    pub matched: String,
}

/// A chat that matched: by its title, a message, or both.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Its place among the targets.
    pub target: usize,
    pub at: i64,
    pub title: Option<Range<usize>>,
    pub found: Option<Found>,
    /// How the chat begins, when no message matched ("" while it isn't read).
    pub begins: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    /// Title matches first, then the rest, newest first in each.
    pub hits: Vec<Hit>,
    /// There are more than were asked for.
    pub more: bool,
}

/// The chats read so far, by pane id. Shared: reading and searching run in the background.
#[derive(Default)]
pub struct Index {
    chats: Mutex<HashMap<String, Arc<ChatText>>>,
    /// Held while the folder is read, so two windows don't read it at once.
    reading: Mutex<()>,
}

/// The app's one index.
pub fn index() -> &'static Index {
    static INDEX: LazyLock<Index> = LazyLock::new(Index::default);
    &INDEX
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Index {
    /// Reads the saved views of `ids` that are new or changed and drops every other chat; true
    /// when that changed anything. Blocks: call it off the UI thread. A search meanwhile finds
    /// what was read so far.
    pub fn refresh(&self, dir: &Path, ids: &[String]) -> bool {
        let _one = lock(&self.reading);
        let keep: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let before = self.len();
        lock(&self.chats).retain(|id, _| keep.contains(id.as_str()));
        let dropped = self.len() != before;
        let (next, read) = (AtomicUsize::new(0), AtomicBool::new(dropped));
        std::thread::scope(|s| {
            for _ in 0..READERS.min(ids.len()) {
                s.spawn(|| {
                    while let Some(id) = ids.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if self.read(dir, id) {
                            read.store(true, Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        read.into_inner()
    }

    /// Reads one chat when its file changed; whether the index did.
    fn read(&self, dir: &Path, id: &str) -> bool {
        let Some(file) = view_file(dir, id) else {
            return false;
        };
        let Ok(meta) = fs::metadata(&file) else {
            return lock(&self.chats).remove(id).is_some();
        };
        // Taken before the text: a save in between only means it is read again next time.
        let stamp: Stamp = (meta.len(), meta.modified().ok());
        if lock(&self.chats).get(id).is_some_and(|c| c.stamp == stamp) {
            return false;
        }
        let Ok(raw) = fs::read_to_string(&file) else {
            return false;
        };
        let mut chat = read_view(&raw);
        chat.stamp = stamp;
        let mut chats = lock(&self.chats);
        // Deleted while it was read: `forget` may have run already.
        let there = file.exists();
        if there {
            chats.insert(id.to_string(), Arc::new(chat));
        }
        there
    }

    /// A deleted chat's text goes at once.
    pub fn forget(&self, id: &str) {
        lock(&self.chats).remove(id);
    }

    /// How many chats were read.
    pub fn len(&self) -> usize {
        lock(&self.chats).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The targets used since `since` that have `query` in the title or a message, `max` at
    /// most; an empty query lists them all. None when `stale` said a newer search started.
    pub fn search(
        &self,
        targets: &[Target],
        query: &str,
        since: Option<i64>,
        max: usize,
        stale: impl Fn() -> bool,
    ) -> Option<Results> {
        let finder = pattern(query);
        // The texts are shared, not copied: the lock is held only for this.
        let texts: Vec<Vec<Arc<ChatText>>> = {
            let chats = lock(&self.chats);
            let of = |t: &Target| t.views.iter().map(|v| chats.get(v).cloned()).collect();
            targets
                .iter()
                .map(|t| -> Vec<Option<Arc<ChatText>>> { of(t) })
                .map(|l| l.into_iter().map(Option::unwrap_or_default).collect())
                .collect()
        };
        let mut rows: Vec<Hit> = targets
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let own = texts[i].first();
                let at = own.and_then(|c| c.at).unwrap_or(t.used_at);
                let at = match at {
                    0 => own.and_then(|c| c.file_ms()).unwrap_or(0),
                    at => at,
                };
                let title = finder.as_ref().and_then(|re| re.find(&t.title));
                Hit {
                    target: i,
                    at,
                    title: title.map(|m| whole(&t.title, m.range())),
                    found: None,
                    begins: String::new(),
                }
            })
            .filter(|h| since.is_none_or(|s| h.at >= s))
            .collect();
        rows.sort_by_key(|h| (h.title.is_none(), std::cmp::Reverse(h.at)));
        let mut out = Results::default();
        for mut hit in rows {
            if stale() {
                return None;
            }
            if let Some(re) = &finder {
                let views = &targets[hit.target].views;
                hit.found = texts[hit.target]
                    .iter()
                    .zip(views)
                    .find_map(|(c, view)| find_in(c, view, re));
                if hit.found.is_none() && hit.title.is_none() {
                    continue;
                }
            }
            if out.hits.len() == max {
                out.more = true;
                break;
            }
            if hit.found.is_none() {
                let text = texts[hit.target]
                    .first()
                    .map_or("", |c| c.text.trim_start());
                hit.begins = line_around(text, 0..0).0;
            }
            out.hits.push(hit);
        }
        Some(out)
    }
}

/// Scripts written without spaces between words, where text often has invisible ones (U+200B)
/// to say where a line may break.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}')
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{200C}' | '\u{2060}')
}

/// The query as typed, ignoring case; None when there is nothing to look for.
fn pattern(query: &str) -> Option<Regex> {
    let query = query.trim();
    let mut chars = query.chars().filter(|c| !invisible(*c)).peekable();
    chars.peek()?;
    let mut re = String::new();
    while let Some(c) = chars.next() {
        re.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
        if unspaced(c) && chars.peek().is_some() {
            re.push_str("[\u{200B}\u{200C}\u{2060}]*");
        }
    }
    RegexBuilder::new(&re).case_insensitive(true).build().ok()
}

fn find_in(chat: &ChatText, view: &str, re: &Regex) -> Option<Found> {
    let m = re.find(&chat.text)?;
    let (line, mark) = line_around(&chat.text, m.range());
    Some(Found {
        view: view.to_string(),
        item: chat.id_at(m.start()).to_string(),
        line,
        mark,
        matched: m.as_str().to_string(),
    })
}

/// A sign drawn on the letter before it: a cut or a colour change between the two would draw it
/// alone, on a dotted circle.
fn joins(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'
        | '\u{0EB1}' | '\u{0EB4}'..='\u{0EBC}' | '\u{0EC8}'..='\u{0ECE}'
        | '\u{102B}'..='\u{103E}'
        | '\u{17B4}'..='\u{17D3}' | '\u{17DD}'
        | '\u{200D}' | '\u{FE00}'..='\u{FE0F}')
}

/// Whether `text` may be cut at `at`: not inside a letter with its signs. After a Khmer coeng
/// (U+17D2) comes the letter written under the one before.
fn cuts(text: &str, at: usize) -> bool {
    let next = text[at..].chars().next();
    let prev = text[..at].chars().next_back();
    !next.is_some_and(joins) && !matches!(prev, Some('\u{17D2}' | '\u{200D}'))
}

/// `r` widened to whole letters.
fn whole(text: &str, r: Range<usize>) -> Range<usize> {
    let (mut start, mut end) = (r.start, r.end);
    while start > 0 && !cuts(text, start) {
        start -= text[..start].chars().next_back().map_or(0, char::len_utf8);
    }
    while end < text.len() && !cuts(text, end) {
        end += text[end..].chars().next().map_or(0, char::len_utf8);
    }
    start..end
}

/// The line the match is on, with "…" where it was cut, and the match's place in it.
fn line_around(text: &str, m: Range<usize>) -> (String, Range<usize>) {
    let breaks = |c: char| matches!(c, '\n' | '\r' | SEP);
    let from = text[..m.start].rfind(breaks).map_or(0, |i| i + 1);
    let to = text[m.end..].find(breaks).map_or(text.len(), |i| m.end + i);
    let line = &text[from..to];
    let mark = whole(line, m.start - from..m.end - from);
    // Enough before the match to read it by, then as much after as a row can show.
    let back = line[..mark.start].char_indices().rev().nth(BEFORE - 1);
    let mut start = back.map_or(0, |(i, _)| i);
    while start < mark.start && !cuts(line, start) {
        start += line[start..].chars().next().map_or(1, char::len_utf8);
    }
    // From a word's start when one is near.
    if start > 0 {
        let near = line[start..mark.start].find(' ').filter(|i| *i <= 12);
        start += near.map_or(0, |i| i + 1);
    }
    let mut end = line[start..]
        .char_indices()
        .nth(LINE_MAX)
        .map_or(line.len(), |(i, _)| start + i)
        .max(mark.end);
    while end < line.len() && !cuts(line, end) {
        end += line[end..].chars().next().map_or(1, char::len_utf8);
    }
    let body = &line[start..end];
    let lead = body[..mark.start - start].len() - body[..mark.start - start].trim_start().len();
    let mut out = String::with_capacity(end - start + 6);
    if start > 0 {
        out.push('…');
    }
    let shift = out.len();
    out.push_str(&body[lead..]);
    if end < line.len() {
        out.push('…');
    }
    let base = start + lead;
    (out, mark.start - base + shift..mark.end - base + shift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn view(items: Value) -> String {
        json!({"v": 1, "sessionId": null, "model": null, "seq": 9, "models": [], "items": items})
            .to_string()
    }

    fn user(id: &str, text: &str, at: i64) -> Value {
        json!({"kind": "user", "id": id, "text": text, "images": 0, "at": at})
    }

    fn said(id: &str, text: &str, at: i64) -> Value {
        json!({"kind": "assistant", "id": id, "text": text, "at": at})
    }

    fn target(id: &str, title: &str) -> Target {
        Target {
            views: vec![id.into()],
            title: title.into(),
            used_at: 1,
        }
    }

    struct Chats {
        dir: tempfile::TempDir,
        index: Index,
    }

    impl Chats {
        fn new(list: &[(&str, Value)]) -> Self {
            let c = Chats {
                dir: tempfile::tempdir().unwrap(),
                index: Index::default(),
            };
            for (id, items) in list {
                c.save(id, items.clone());
            }
            c.refresh(&list.iter().map(|(id, _)| *id).collect::<Vec<_>>());
            c
        }
        fn save(&self, id: &str, items: Value) {
            crate::views::save_view(self.dir.path(), id, &view(items)).unwrap();
        }
        fn refresh(&self, ids: &[&str]) -> bool {
            let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
            self.index.refresh(self.dir.path(), &ids)
        }
        fn search(&self, targets: &[Target], q: &str) -> Vec<Hit> {
            self.index
                .search(targets, q, None, 50, || false)
                .unwrap()
                .hits
        }
        fn line(&self, id: &str, q: &str) -> Option<(String, String)> {
            let hits = self.search(&[target(id, "t")], q);
            let f = hits.into_iter().next()?.found?;
            let mark = f.line[f.mark.clone()].to_string();
            Some((f.line, mark))
        }
    }

    #[test]
    fn the_items_of_a_real_view_are_read() {
        let items = vec![
            ChatItem::User {
                id: "u1".into(),
                text: "Deploy the API".into(),
                images: 0,
                thumbs: None,
                at: Some(5),
            },
            ChatItem::Thinking {
                id: "t1".into(),
                text: "secret thought".into(),
            },
            ChatItem::Assistant {
                id: "a1".into(),
                text: "**Done.** See [docs](http://x)".into(),
                at: Some(7),
            },
        ];
        let t = ChatThread {
            items,
            ..ChatThread::default()
        };
        let c = read_view(&t.serialize());
        assert_eq!(c.text, "Deploy the API\0Done. See docs\n\0");
        assert_eq!(c.at, Some(7));
        assert_eq!(c.id_at(0), "u1");
        assert_eq!(c.id_at(c.text.find("docs").unwrap()), "a1");
    }

    #[test]
    fn a_damaged_item_loses_only_itself() {
        let raw = view(json!([user("u1", "kept", 1), {"kind": "user", "id": 4}, 7]));
        assert_eq!(read_view(&raw).text, "kept\0");
        assert_eq!(read_view("not json").text, "");
    }

    #[test]
    fn case_is_ignored_and_the_line_is_marked() {
        let c = Chats::new(&[(
            "p1",
            json!([said("a", "first line\nThe Docker image is ÉNORME\nlast", 1)]),
        )]);
        assert_eq!(
            c.line("p1", "docker IMAGE"),
            Some((
                "The Docker image is ÉNORME".into(),
                "Docker image".to_string()
            ))
        );
        assert_eq!(c.line("p1", "énorme").unwrap().1, "ÉNORME");
        assert_eq!(c.line("p1", "podman"), None);
        // Signs of a pattern are only text.
        assert_eq!(c.line("p1", ".*"), None);
        assert_eq!(c.line("p1", "("), None);
    }

    #[test]
    fn khmer_is_found_inside_a_run_without_spaces() {
        let text = "ខ្ញុំចង់សិក្សានៅសាកលវិទ្យាល័យភ្នំពេញ";
        // The same words with invisible spaces between them, as Khmer keyboards write.
        let split = "ខ្ញុំ\u{200B}ចង់\u{200B}សិក្សា\u{200B}នៅ\u{200B}សាកលវិទ្យាល័យ\u{200B}ភ្នំពេញ";
        let c = Chats::new(&[
            ("p1", json!([user("u", text, 1)])),
            ("p2", json!([user("u", split, 1)])),
        ]);
        for q in ["សិក្សា", "សាកលវិទ្យាល័យ", "សិក្សានៅសាកល", "សិក្សា\u{200B}នៅ"]
        {
            assert!(c.line("p1", q).is_some(), "{q} in p1");
            assert!(c.line("p2", q).is_some(), "{q} in p2");
        }
        let hit = &c.search(&[target("p2", "")], "នៅសាកល")[0];
        assert_eq!(hit.found.as_ref().unwrap().matched, "នៅ\u{200B}សាកល");
        // Found by a bare letter, a letter is marked with the signs drawn on it.
        assert_eq!(c.line("p1", "ខ").unwrap().1, "ខ្ញុំ");
        assert_eq!(c.line("p1", "ឡាន"), None);
    }

    #[test]
    fn a_long_line_is_cut_around_the_match() {
        let long = format!("{}needle{}", "ab ".repeat(100), " cd".repeat(200));
        let c = Chats::new(&[("p1", json!([user("u", &long, 1)]))]);
        let (line, mark) = c.line("p1", "needle").unwrap();
        assert_eq!(mark, "needle");
        assert!(line.starts_with('…') && line.ends_with('…'), "{line}");
        assert!(line.chars().count() <= LINE_MAX + 2);
        assert!(line.find("needle").unwrap() <= BEFORE + 3);
        // Khmer is never cut between a letter and its signs.
        let km = "ខ្ញុំ".repeat(300);
        let c = Chats::new(&[("p1", json!([user("u", &format!("{km}needle{km}"), 1)]))]);
        let (line, _) = c.line("p1", "needle").unwrap();
        let inner = line.trim_matches('…');
        assert!(inner.starts_with("ខ្ញុំ") && inner.ends_with("ខ្ញុំ"), "{line}");
    }

    #[test]
    fn no_match_runs_from_one_message_into_the_next() {
        let c = Chats::new(&[("p1", json!([user("u1", "one", 1), user("u2", "two", 2)]))]);
        assert_eq!(c.line("p1", "onetwo"), None);
        assert_eq!(
            c.search(&[target("p1", "")], "two")[0]
                .found
                .as_ref()
                .unwrap()
                .item,
            "u2"
        );
    }

    #[test]
    fn titles_come_first_then_the_newest() {
        let c = Chats::new(&[
            ("old", json!([user("u", "alpha", 10)])),
            ("new", json!([user("u", "alpha", 30)])),
            ("named", json!([user("u", "beta", 5)])),
        ]);
        let all = [
            target("old", "x"),
            target("new", "y"),
            target("named", "Alpha plan"),
        ];
        let hits = c.search(&all, "alpha");
        assert_eq!(hits.iter().map(|h| h.target).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(hits[0].title, Some(0..5));
        assert!(hits[0].found.is_none());
        assert_eq!(hits[0].begins, "beta");
        // An empty query lists them, newest first; a date leaves out what is older.
        let since = |s| c.index.search(&all, " ", s, 50, || false).unwrap().hits;
        assert_eq!(since(None).len(), 3);
        assert_eq!(since(Some(20)).len(), 1);
        let few = c.index.search(&all, "alpha", None, 2, || false).unwrap();
        assert_eq!((few.hits.len(), few.more), (2, true));
        let all_of = c.index.search(&all, "alpha", None, 3, || false).unwrap();
        assert!(!all_of.more);
    }

    #[test]
    fn a_newer_search_stops_this_one() {
        let c = Chats::new(&[("p1", json!([user("u", "alpha", 1)]))]);
        let r = c
            .index
            .search(&[target("p1", "")], "alpha", None, 5, || true);
        assert_eq!(r, None);
    }

    #[test]
    fn only_changed_chats_are_read_again_and_gone_ones_drop() {
        let c = Chats::new(&[
            ("p1", json!([user("u", "alpha", 1)])),
            ("p2", json!([user("u", "alpha", 1)])),
        ]);
        let before = lock(&c.index.chats).get("p2").cloned().unwrap();
        c.save("p1", json!([user("u", "gamma rays", 1)]));
        assert!(c.refresh(&["p1", "p2"]));
        assert!(!c.refresh(&["p1", "p2"]));
        assert!(c.line("p1", "gamma").is_some());
        assert!(c.line("p1", "alpha").is_none());
        assert!(Arc::ptr_eq(
            &before,
            lock(&c.index.chats).get("p2").unwrap()
        ));
        // No longer in the config, or its file is gone.
        c.refresh(&["p1"]);
        assert_eq!(c.index.len(), 1);
        fs::remove_file(c.dir.path().join("p1.json")).unwrap();
        c.refresh(&["p1"]);
        assert!(c.index.is_empty());
    }

    #[test]
    fn deleting_a_chat_takes_its_text_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let id = "search-delete-test";
        crate::views::save_view(dir.path(), id, &view(json!([user("u", "alpha", 1)]))).unwrap();
        index().read(dir.path(), id);
        let t = [target(id, "")];
        let found = || index().search(&t, "alpha", None, 5, || false).unwrap().hits;
        assert_eq!(found().len(), 1);
        crate::views::delete_view(dir.path(), id).unwrap();
        assert!(found().is_empty());
    }

    #[test]
    fn a_chat_continued_in_another_cli_is_one_row() {
        let c = Chats::new(&[
            ("now", json!([user("u", "gamma", 9)])),
            ("before", json!([user("u", "alpha gamma", 3)])),
        ]);
        let t = Target {
            views: vec!["now".into(), "before".into()],
            ..target("", "Chat")
        };
        let t = [t];
        // Its own messages before those of the chat it came from.
        let view = |q: &str| {
            let hits = c.search(&t, q);
            assert_eq!(hits.len(), 1);
            hits[0].found.clone().unwrap().view
        };
        assert_eq!(view("gamma"), "now");
        assert_eq!(view("alpha"), "before");
    }
}
