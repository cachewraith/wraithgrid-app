//! What starts a scheduled job that waits for something to happen (#284): a pull request, a
//! failed check, an issue or a webhook call, with its filters and its limits. Its own file, as
//! config.rs only stores it. The defaults are the careful ones: only people with write access,
//! a few runs an hour.

use serde::Serialize;
use serde_json::Value;

/// How often GitHub is asked, in minutes, as the job form offers it.
pub const EVERY_CHOICES: [i64; 5] = [1, 5, 15, 30, 60];
pub const EVERY_DEFAULT: i64 = 5;
/// Runs an hour, at most.
pub const PER_HOUR_DEFAULT: i64 = 5;
pub const PER_HOUR_MAX: i64 = 60;
/// A filter (branch, authors, labels, checks), at most this long.
pub const FILTER_MAX: usize = 200;
pub const PRE_RUN_MAX: usize = 1000;

crate::types::str_enum!(
    /// What the job waits for.
    EventKind {
        PullRequest = "pullRequest",
        CheckFailed = "checkFailed",
        Issue = "issue",
        Webhook = "webhook",
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTrigger {
    pub on: EventKind,
    /// `owner/name` on github.com; empty: the project folder's own.
    pub repo: String,
    /// The branch (`main`, `release/*`): the one a pull request goes into, or a check ran on.
    pub branch: String,
    /// Logins, comma separated; empty: any.
    pub author: String,
    /// Labels, comma separated, any of them.
    pub label: String,
    /// Names of checks (`*` and `?` allowed), comma separated.
    pub check: String,
    /// Minutes between two looks at GitHub.
    pub every: i64,
    /// Also events by people without write access to the repository.
    pub anyone: bool,
    pub per_hour: i64,
    /// The user's own command that must succeed before a run; empty: none.
    pub pre_run: String,
}

impl EventTrigger {
    pub fn new(on: EventKind) -> Self {
        EventTrigger {
            on,
            repo: String::new(),
            branch: String::new(),
            author: String::new(),
            label: String::new(),
            check: String::new(),
            every: EVERY_DEFAULT,
            anyone: false,
            per_hour: PER_HOUR_DEFAULT,
            pre_run: String::new(),
        }
    }

    /// From a saved job's `when`. A bad limit falls back to the default, a bad `anyone` to
    /// "no"; a filter that can't be read makes the job invalid, never a job without it.
    pub fn parse(v: &Value) -> Option<Self> {
        let on = EventKind::parse(v.get("on")?.as_str()?)?;
        let text = |key: &str, max: usize| match v.get(key) {
            None => Some(String::new()),
            Some(s) => s
                .as_str()
                .filter(|s| s.chars().count() <= max && !s.chars().any(char::is_control))
                .map(|s| s.trim().to_string()),
        };
        let int = |key: &str, min: i64, max: i64, or: i64| {
            v.get(key)
                .and_then(Value::as_i64)
                .filter(|n| (min..=max).contains(n))
                .unwrap_or(or)
        };
        Some(EventTrigger {
            on,
            repo: text("repo", FILTER_MAX).filter(|r| r.is_empty() || is_repo(r))?,
            branch: text("branch", FILTER_MAX)?,
            author: text("author", FILTER_MAX)?,
            label: text("label", FILTER_MAX)?,
            check: text("check", FILTER_MAX)?,
            every: int("every", 1, 24 * 60, EVERY_DEFAULT),
            anyone: v.get("anyone").and_then(Value::as_bool).unwrap_or(false),
            per_hour: int("perHour", 1, PER_HOUR_MAX, PER_HOUR_DEFAULT),
            pre_run: text("preRun", PRE_RUN_MAX)?,
        })
    }
}

/// `owner/name` as GitHub allows it, so it can go into an API path as it is.
pub fn is_repo(s: &str) -> bool {
    let part = |p: &str| {
        (1..=100).contains(&p.len())
            && p != "."
            && p != ".."
            && !p.starts_with('-')
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    s.split_once('/').is_some_and(|(o, n)| part(o) && part(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_saved_trigger_reads_back_and_defaults_are_the_careful_ones() {
        let mut t = EventTrigger::new(EventKind::CheckFailed);
        assert!(!t.anyone && t.per_hour == PER_HOUR_DEFAULT);
        t.repo = "o/r.js".into();
        t.check = "build*, lint".into();
        t.anyone = true;
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(v["on"], "checkFailed");
        assert_eq!(EventTrigger::parse(&v), Some(t));
        let bare = EventTrigger::parse(
            &json!({ "on": "issue", "anyone": "yes", "perHour": 9999, "every": 0 }),
        );
        assert_eq!(bare, Some(EventTrigger::new(EventKind::Issue)));
    }

    #[test]
    fn a_filter_that_cant_be_read_never_widens_the_job() {
        for bad in [
            json!({ "on": "moon" }),
            json!({ "on": "issue", "author": 3 }),
            json!({ "on": "issue", "repo": "o/r/../x" }),
            json!({ "on": "issue", "label": "a\nb" }),
        ] {
            assert_eq!(EventTrigger::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn repositories() {
        for ok in ["o/r", "cachewraith/wraithgrid-app", "a-b/c_d.e"] {
            assert!(is_repo(ok), "{ok}");
        }
        for bad in [
            "", "o", "o/", "/r", "o/r/x", "-o/r", "o/..", "o/r?x", "o r/x",
        ] {
            assert!(!is_repo(bad), "{bad}");
        }
    }
}
