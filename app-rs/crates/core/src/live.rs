//! Live checks while the app runs (src/shared/live-alerts.ts has the same rule): the update
//! check, the server's minimum version and its announcements, every 30 minutes and when the
//! window comes back to the front if the last ones are at least 10 minutes old. Battery (the
//! `activity` option) doubles both waits.

use std::cmp::Ordering;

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
}
