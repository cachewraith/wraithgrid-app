//! Usage statistics for wraithgrid-server (`UsageReport` in wraithgrid-protocol): per local
//! day, seconds the app was open, times it was started, and event counters. Never content:
//! only counter names the app itself picks (`cli.claude`, `feature.chat.send`, …).
//!
//! Each day carries totals, and the server keeps the larger value of every counter, so a day
//! can be sent again (lost answer, retry) without counting twice. A day is sent while it has
//! changes the server hasn't acknowledged.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chrono::{Duration as Days, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// userData file holding the counters.
pub const STATS_FILE: &str = "usage-stats.json";
/// Days kept and sent (`USAGE_MAX_DAYS`).
pub const MAX_DAYS: i64 = 14;
/// Distinct event names per day (`USAGE_MAX_EVENTS`); new names past it are dropped.
pub const MAX_EVENTS: usize = 200;
/// A gap between ticks longer than this (sleep, a frozen app) adds nothing.
pub const MAX_GAP_SECS: u64 = 120;
const MAX_COUNT: u64 = 1_000_000;
const MAX_OPENS: u64 = 10_000;
const DAY_SECS: u64 = 86_400;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayStats {
    pub seconds: u64,
    pub opens: u64,
    pub events: BTreeMap<String, u64>,
    /// Bumped on every change; `acked` is the revision the server last stored.
    rev: u64,
    acked: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageStats {
    /// `YYYY-MM-DD` (local) → totals.
    pub days: BTreeMap<String, DayStats>,
    /// Unix seconds of the last tick; not saved, so time before a restart never counts.
    #[serde(skip)]
    last_tick: Option<u64>,
}

/// `UsageEventName`: `(cli|feature|screen|error).` then `[a-z0-9][a-z0-9_.-]{0,62}`.
pub fn valid_event(name: &str) -> bool {
    let Some((group, rest)) = name.split_once('.') else {
        return false;
    };
    if !matches!(group, "cli" | "feature" | "screen" | "error") || rest.len() > 63 {
        return false;
    }
    let mut chars = rest.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first_ok
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
}

/// Today's local date as the server expects it.
pub fn local_day() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl UsageStats {
    pub fn load(file: &Path) -> Self {
        fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string(self).map_err(std::io::Error::other)?;
        crate::write_private(file, &text)
    }

    fn day(&mut self, day: &str) -> &mut DayStats {
        let d = self.days.entry(day.to_owned()).or_default();
        d.rev += 1;
        d
    }

    /// The app was started (or signed in for the first time this run).
    pub fn open(&mut self, day: &str) {
        let d = self.day(day);
        d.opens = (d.opens + 1).min(MAX_OPENS);
    }

    /// Called about once a minute while the app runs: the time since the last tick counts
    /// for `day`, unless it's longer than [`MAX_GAP_SECS`] (asleep) or the clock went back.
    pub fn tick(&mut self, day: &str, now: u64) {
        let prev = self.last_tick.replace(now);
        let Some(prev) = prev else { return };
        let gap = now.saturating_sub(prev);
        if gap == 0 || gap > MAX_GAP_SECS {
            return;
        }
        let d = self.day(day);
        d.seconds = (d.seconds + gap).min(DAY_SECS);
    }

    /// Forget the last tick (stats turned off or signed out): the pause doesn't count.
    pub fn pause(&mut self) {
        self.last_tick = None;
    }

    /// Counts one event; false when the name is invalid or the day already has
    /// [`MAX_EVENTS`] other names.
    pub fn track(&mut self, day: &str, name: &str) -> bool {
        if !valid_event(name) {
            return false;
        }
        let full = self
            .days
            .get(day)
            .is_some_and(|d| d.events.len() >= MAX_EVENTS && !d.events.contains_key(name));
        if full {
            return false;
        }
        let d = self.day(day);
        let n = d.events.entry(name.to_owned()).or_default();
        *n = (*n + 1).min(MAX_COUNT);
        true
    }

    /// Drops days older than the server takes (and any unparsable key).
    pub fn prune(&mut self, today: &str) {
        let Ok(today) = NaiveDate::parse_from_str(today, "%Y-%m-%d") else {
            return;
        };
        let oldest = today - Days::days(MAX_DAYS - 1);
        self.days
            .retain(|k, _| NaiveDate::parse_from_str(k, "%Y-%m-%d").is_ok_and(|d| d >= oldest));
    }

    /// Days with changes the server hasn't stored, oldest first, each with its revision
    /// (pass them to [`Self::acked`] once the server answers).
    pub fn pending(&self) -> Vec<(String, u64, Value)> {
        let mut out: Vec<_> = self
            .days
            .iter()
            .filter(|(_, d)| d.rev > d.acked)
            .map(|(k, d)| {
                let body = json!({
                    "day": k,
                    "seconds": d.seconds,
                    "opens": d.opens,
                    "events": d.events,
                });
                (k.clone(), d.rev, body)
            })
            .collect();
        let skip = out.len().saturating_sub(MAX_DAYS as usize);
        out.drain(..skip);
        out
    }

    /// The server stored these days at these revisions; later changes stay pending.
    pub fn acked(&mut self, sent: &[(String, u64)]) {
        for (k, rev) in sent {
            if let Some(d) = self.days.get_mut(k) {
                d.acked = d.acked.max(*rev);
            }
        }
    }
}

/// The `POST /v1/usage` body: pending days plus the agent-account snapshot.
pub fn report(days: &[(String, u64, Value)], accounts: &BTreeMap<String, u64>) -> Value {
    let days: Vec<&Value> = days.iter().map(|(_, _, v)| v).collect();
    json!({ "days": days, "accounts": accounts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_names_follow_the_protocol() {
        for ok in [
            "cli.claude",
            "feature.chat.send",
            "screen.settings.data",
            "error.cli-spawn_1",
        ] {
            assert!(valid_event(ok), "{ok}");
        }
        let long = format!("cli.{}", "a".repeat(64));
        for bad in [
            "claude",
            "other.x",
            "cli.",
            "cli.Claude",
            "feature.a b",
            "cli._x",
            &long,
        ] {
            assert!(!valid_event(bad), "{bad}");
        }
        assert!(valid_event(&format!("cli.{}", "a".repeat(63))));
    }

    #[test]
    fn ticks_count_time_but_not_long_gaps_or_the_first_tick() {
        let mut s = UsageStats::default();
        s.tick("2026-12-05", 1000);
        assert!(s.days.is_empty());
        s.tick("2026-12-05", 1060);
        s.tick("2026-12-05", 1120);
        assert_eq!(s.days["2026-12-05"].seconds, 120);
        // Asleep for an hour: nothing; the next minute counts again.
        s.tick("2026-12-05", 4720);
        s.tick("2026-12-05", 4780);
        assert_eq!(s.days["2026-12-05"].seconds, 180);
        // Clock went back: nothing.
        s.tick("2026-12-05", 100);
        assert_eq!(s.days["2026-12-05"].seconds, 180);
        // Paused: the time until the next tick doesn't count.
        s.pause();
        s.tick("2026-12-05", 160);
        assert_eq!(s.days["2026-12-05"].seconds, 180);
    }

    #[test]
    fn a_new_day_gets_its_own_totals() {
        let mut s = UsageStats::default();
        s.open("2026-12-05");
        s.tick("2026-12-05", 0);
        s.tick("2026-12-05", 60);
        s.tick("2026-12-06", 120);
        s.track("2026-12-06", "cli.codex");
        assert_eq!(s.days["2026-12-05"].seconds, 60);
        assert_eq!(s.days["2026-12-05"].opens, 1);
        assert_eq!(s.days["2026-12-06"].seconds, 60);
        assert_eq!(s.days["2026-12-06"].opens, 0);
        assert_eq!(s.days["2026-12-06"].events["cli.codex"], 1);
    }

    #[test]
    fn events_are_capped_per_day() {
        let mut s = UsageStats::default();
        for i in 0..MAX_EVENTS {
            assert!(s.track("2026-12-05", &format!("feature.f{i}")));
        }
        assert!(!s.track("2026-12-05", "feature.one-more"));
        assert!(s.track("2026-12-05", "feature.f0"));
        assert_eq!(s.days["2026-12-05"].events["feature.f0"], 2);
        assert!(!s.track("2026-12-05", "Bad Name"));
        assert!(s.track("2026-12-06", "feature.one-more"));
    }

    #[test]
    fn keeps_fourteen_days() {
        let mut s = UsageStats::default();
        for d in ["2026-11-21", "2026-11-22", "2026-12-05", "junk"] {
            s.open(d);
        }
        s.prune("2026-12-05");
        assert_eq!(
            s.days.keys().collect::<Vec<_>>(),
            vec!["2026-11-22", "2026-12-05"]
        );
    }

    #[test]
    fn pending_days_stay_until_acked_at_their_revision() {
        let mut s = UsageStats::default();
        s.open("2026-12-04");
        s.open("2026-12-05");
        let sent: Vec<_> = s.pending().into_iter().map(|(k, r, _)| (k, r)).collect();
        assert_eq!(sent.len(), 2);
        // A change while the report was on its way stays pending.
        s.track("2026-12-05", "screen.about");
        s.acked(&sent);
        let left = s.pending();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0, "2026-12-05");
        assert_eq!(left[0].2["events"]["screen.about"], 1);
        assert_eq!(left[0].2["opens"], 1);
        let sent: Vec<_> = left.into_iter().map(|(k, r, _)| (k, r)).collect();
        s.acked(&sent);
        assert!(s.pending().is_empty());
    }

    #[test]
    fn saves_and_loads_without_the_last_tick() {
        let dir = std::env::temp_dir().join(format!("wg-stats-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(STATS_FILE);
        let mut s = UsageStats::default();
        s.open("2026-12-05");
        s.track("2026-12-05", "cli.claude");
        s.tick("2026-12-05", 10);
        s.save(&file).unwrap();
        let back = UsageStats::load(&file);
        assert_eq!(back.days, s.days);
        assert_eq!(back.last_tick, None);
        assert_eq!(
            UsageStats::load(&dir.join("missing.json")),
            UsageStats::default()
        );
        fs::write(&file, "not json").unwrap();
        assert_eq!(UsageStats::load(&file), UsageStats::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn report_has_days_and_accounts() {
        let mut s = UsageStats::default();
        s.open("2026-12-05");
        let accounts = BTreeMap::from([("claude".to_owned(), 2), ("codex".to_owned(), 1)]);
        let body = report(&s.pending(), &accounts);
        assert_eq!(body["days"][0]["day"], "2026-12-05");
        assert_eq!(body["days"][0]["events"], json!({}));
        assert_eq!(body["accounts"], json!({ "claude": 2, "codex": 1 }));
        assert!(body["days"][0].get("rev").is_none());
    }
}
