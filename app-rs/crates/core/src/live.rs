//! Live checks while the app runs (src/shared/live-alerts.ts has the same rule): the update
//! check, the server's minimum version and its announcements, every 30 minutes and when the
//! window comes back to the front if the last ones are at least 10 minutes old. Battery (the
//! `activity` option) doubles both waits.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};

use crate::update::{compare_versions, parse_version};

/// The timer's wait between two rounds.
pub const EVERY_MS: i64 = 30 * 60 * 1000;
/// The least time between two rounds started by the window coming to the front (or the start).
pub const FOCUS_GAP_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The renderer is up (its listeners are in place).
    Start,
    /// The window came back to the front.
    Focus,
    /// The background timer.
    Timer,
}

impl Trigger {
    /// What the renderer may ask for (`live:poll`); the timer is main's own.
    pub fn from_renderer(reason: &str) -> Option<Self> {
        match reason {
            "start" => Some(Self::Start),
            "focus" => Some(Self::Focus),
            _ => None,
        }
    }
}

/// A wait under the `activity` option: battery doubles it.
pub fn stretch(activity: &str, ms: i64) -> i64 {
    if activity == "battery" {
        ms * 2
    } else {
        ms
    }
}

/// Whether a round runs now: never one yet, or the trigger's wait has passed since the last.
/// A clock that went back counts as due (else it would wait for the old time to come again).
pub fn due(trigger: Trigger, last: Option<i64>, now: i64, activity: &str) -> bool {
    let Some(last) = last else { return true };
    let since = now - last;
    let wait = match trigger {
        Trigger::Timer => EVERY_MS,
        Trigger::Start | Trigger::Focus => FOCUS_GAP_MS,
    };
    since < 0 || since >= stretch(activity, wait)
}

/// This version is older than the server's `minAppVersion`. Anything that doesn't parse is
/// left alone: a typo on the server must not lock everyone out.
pub fn below_min(current: &str, min: &str) -> bool {
    match (parse_version(current), parse_version(min)) {
        (Some(c), Some(m)) => compare_versions(&c, &m) == Ordering::Less,
        _ => false,
    }
}

// ---- Announcements (lib/live-alerts.ts) ---------------------------------------------------

/// On a user's first answer, update/info notes older than this count as already seen.
pub const FIRST_RUN_NEW_MS: i64 = 3 * 24 * 60 * 60 * 1000;
/// Ids kept per user in the seen file.
const KEEP_SEEN: usize = 200;

/// One announcement as `wraithgrid_cloud::parse_announcements` hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub id: String,
    pub title: String,
    pub body: String,
    pub created_at: Option<String>,
    /// https only (checked by the parser).
    pub url: Option<String>,
    /// `important` (a bar until dismissed), `update` or `info` (a quiet note in the corner).
    pub level: String,
}

impl Announcement {
    pub fn from_value(v: &Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().map(str::to_owned);
        Some(Self {
            id: s("id").filter(|id| !id.is_empty())?,
            title: s("title").unwrap_or_default(),
            body: s("body").unwrap_or_default(),
            created_at: s("createdAt"),
            url: s("url").filter(|u| u.starts_with("https://")),
            level: s("level").unwrap_or_else(|| "info".into()),
        })
    }

    pub fn important(&self) -> bool {
        self.level == "important"
    }
}

/// What an answer turns into (`sortAnnouncements`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AnnouncementSort {
    /// Important ones not dismissed yet: a bar each until dismissed (marked seen then).
    pub important: Vec<Announcement>,
    /// New update/info ones: a quiet note once (marked seen at once).
    pub notes: Vec<Announcement>,
    /// Ids to remember as seen now: the notes, and on a first answer the old ones too.
    pub seen: Vec<String>,
}

/// Splits an answer (newest first) by what was seen. On the user's very first answer
/// (`seen` None), update and info notes older than FIRST_RUN_NEW_MS (or undated) are taken as
/// seen, so a new install doesn't get months of them at once; important ones still show.
pub fn sort_announcements(
    list: &[Announcement],
    seen: Option<&HashSet<String>>,
    now: i64,
) -> AnnouncementSort {
    let mut out = AnnouncementSort::default();
    for a in list {
        if seen.is_some_and(|s| s.contains(&a.id)) {
            continue;
        }
        if a.important() {
            out.important.push(a.clone());
            continue;
        }
        out.seen.push(a.id.clone());
        let at = a.created_at.as_deref().and_then(iso_ms);
        let old = seen.is_none() && at.is_none_or(|at| now - at > FIRST_RUN_NEW_MS);
        if !old {
            out.notes.push(a.clone());
        }
    }
    out
}

/// A notification's words from an announcement (`announcementNotice`; the OS shows a few
/// lines): its title (else "Wraithgrid"), the body on one line.
pub fn announcement_notice(a: &Announcement) -> (String, String) {
    let title = if a.title.is_empty() {
        "Wraithgrid".to_string()
    } else {
        a.title.chars().take(120).collect()
    };
    let body = a.body.split_whitespace().collect::<Vec<_>>().join(" ");
    (title, body.chars().take(300).collect())
}

/// `2026-12-14T08:30:00.123Z` (or without the fraction, or with an offset) → ms since 1970.
pub fn iso_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| -> Option<i64> {
        let part = s.get(a..b)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let sep = |i: usize, c: u8| s.as_bytes().get(i) == Some(&c);
    let tee = sep(10, b'T') || sep(10, b't') || sep(10, b' ');
    if !(sep(4, b'-') && sep(7, b'-') && tee && sep(13, b':') && sep(16, b':')) {
        return None;
    }
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut rest = &s[19..];
    let mut ms = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let n = frac.bytes().take_while(u8::is_ascii_digit).count();
        let digits = &frac[..n];
        ms = format!("{digits:0<3}").get(..3)?.parse().ok()?;
        rest = &frac[n..];
    }
    let offset = match rest {
        "Z" | "z" | "" => 0,
        o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) && &o[3..4] == ":" => {
            let hh: i64 = o[1..3].parse().ok()?;
            let mm: i64 = o[4..6].parse().ok()?;
            let m = (hh * 60 + mm) * 60_000;
            if o.starts_with('+') {
                m
            } else {
                -m
            }
        }
        _ => return None,
    };
    // Days since 1970-01-01 from a civil date (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms - offset)
}

/// Ids already shown to `user` (`<userData>/announcements-seen.json`: user id → ids); None
/// before an answer was ever kept for them.
pub fn read_seen(file: &Path, user: &str) -> Option<HashSet<String>> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let list = v.get(user)?.as_array()?;
    Some(
        list.iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
    )
}

/// Adds `ids` to what `user` has seen (the newest KEEP_SEEN kept). Worst case on a write
/// failure, the same note shows once more.
pub fn mark_seen(file: &Path, user: &str, ids: &[String]) {
    let mut all: Value = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let mut list: Vec<String> = all[user]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    for id in ids {
        if !list.contains(id) {
            list.push(id.clone());
        }
    }
    let keep = list.len().saturating_sub(KEEP_SEEN);
    all[user] = json!(list[keep..]);
    let _ = crate::store::write_file_atomic(file, &(all.to_string() + "\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;

    #[test]
    fn timer_every_30_minutes_focus_at_most_every_10() {
        let t0 = 1_000_000_000;
        for trigger in [Trigger::Start, Trigger::Focus, Trigger::Timer] {
            assert!(due(trigger, None, t0, "balanced"));
        }
        assert!(!due(Trigger::Focus, Some(t0), t0 + 9 * MIN, "balanced"));
        assert!(due(Trigger::Focus, Some(t0), t0 + 10 * MIN, "balanced"));
        assert!(!due(Trigger::Timer, Some(t0), t0 + 29 * MIN, "balanced"));
        assert!(due(Trigger::Timer, Some(t0), t0 + 30 * MIN, "balanced"));
        assert!(!due(Trigger::Start, Some(t0), t0 + MIN, "performance"));
        // Battery stretches both waits twice over.
        assert!(!due(Trigger::Focus, Some(t0), t0 + 19 * MIN, "battery"));
        assert!(due(Trigger::Focus, Some(t0), t0 + 20 * MIN, "battery"));
        assert!(!due(Trigger::Timer, Some(t0), t0 + 59 * MIN, "battery"));
        assert!(due(Trigger::Timer, Some(t0), t0 + 60 * MIN, "battery"));
        // A clock set back does not stop the checks.
        assert!(due(Trigger::Focus, Some(t0), t0 - MIN, "balanced"));
    }

    #[test]
    fn renderer_reasons() {
        assert_eq!(Trigger::from_renderer("start"), Some(Trigger::Start));
        assert_eq!(Trigger::from_renderer("focus"), Some(Trigger::Focus));
        assert_eq!(Trigger::from_renderer("timer"), None);
        assert_eq!(Trigger::from_renderer(""), None);
    }

    #[test]
    fn minimum_version() {
        assert!(below_min("2.15.0", "2.16.0"));
        assert!(below_min("2.16.0-beta.1", "2.16.0"));
        assert!(!below_min("2.16.0", "2.16.0"));
        assert!(!below_min("2.17.0", "v2.16.0"));
        assert!(!below_min("2.15.0", "soon"));
        assert!(!below_min("2.15.0", ""));
    }

    fn ann(id: &str, level: &str, at: Option<&str>) -> Announcement {
        Announcement::from_value(&json!({
            "id": id, "title": format!("T {id}"), "body": "", "createdAt": at, "level": level,
        }))
        .unwrap()
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_ms("2026-11-12T12:40:24.123Z"), Some(1_794_487_224_123));
        assert_eq!(iso_ms("2026-11-12T12:40:24Z"), Some(1_794_487_224_000));
        assert_eq!(iso_ms("2026-11-12T14:40:24+02:00"), Some(1_794_487_224_000));
        assert_eq!(iso_ms("2000-02-29T00:00:00.5Z"), Some(951_782_400_500));
        assert_eq!(iso_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(iso_ms("yesterday"), None);
        assert_eq!(iso_ms("2026-11-12T12:40:24Q"), None);
    }

    #[test]
    fn announcements_by_level_and_seen() {
        let now = iso_ms("2026-12-14T12:00:00Z").unwrap();
        let list = [
            ann("imp", "important", Some("2026-01-01T00:00:00Z")),
            ann("new", "info", Some("2026-12-13T00:00:00Z")),
            ann("old", "update", Some("2026-10-01T00:00:00Z")),
            ann("undated", "info", None),
        ];
        // First answer: old and undated notes count as seen without showing.
        let first = sort_announcements(&list, None, now);
        assert_eq!(first.important, vec![list[0].clone()]);
        assert_eq!(first.notes, vec![list[1].clone()]);
        assert_eq!(first.seen, vec!["new", "old", "undated"]);
        // Later: what was seen stays away, any new note shows whatever its age.
        let seen: HashSet<String> = ["new", "imp"].into_iter().map(String::from).collect();
        let later = sort_announcements(&list, Some(&seen), now);
        assert!(later.important.is_empty());
        assert_eq!(later.notes.len(), 2);
        // An unknown level is info; a link that isn't https is dropped.
        let a = Announcement::from_value(&json!({ "id": "x", "url": "http://e.com" })).unwrap();
        assert_eq!((a.level.as_str(), a.url), ("info", None));
        assert!(Announcement::from_value(&json!({ "title": "no id" })).is_none());
    }

    #[test]
    fn announcement_notification_words() {
        let a = Announcement::from_value(&json!({ "id": "a", "body": "Two\n\nlines  here" }));
        assert_eq!(
            announcement_notice(&a.unwrap()),
            ("Wraithgrid".into(), "Two lines here".into())
        );
        let long = Announcement::from_value(&json!({ "id": "b", "title": "t".repeat(200) }));
        assert_eq!(announcement_notice(&long.unwrap()).0.len(), 120);
    }

    #[test]
    fn seen_ids_per_user() {
        let dir = std::env::temp_dir().join(format!("wg-live-seen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("announcements-seen.json");
        assert_eq!(read_seen(&file, "u1"), None);
        mark_seen(&file, "u1", &["a".into(), "b".into()]);
        mark_seen(&file, "u1", &["b".into(), "c".into()]);
        mark_seen(&file, "u2", &[]);
        let u1 = read_seen(&file, "u1").unwrap();
        assert_eq!(u1.len(), 3);
        assert_eq!(read_seen(&file, "u2"), Some(HashSet::new()));
        let many: Vec<String> = (0..250).map(|i| i.to_string()).collect();
        mark_seen(&file, "u1", &many);
        let u1 = read_seen(&file, "u1").unwrap();
        assert_eq!(u1.len(), KEEP_SEEN);
        assert!(u1.contains("249") && !u1.contains("a"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
