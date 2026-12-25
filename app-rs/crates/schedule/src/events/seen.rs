//! Which events a job knows already (#284). The first look only notes what is there: a new job
//! starts nothing for old pull requests. After it an event is new when its key is, and it is
//! younger than what the first look saw; something older that only now comes into view (an old
//! pull request that got a comment) is not an event.

use serde::{Deserialize, Serialize};

/// Keys kept. Past it the oldest go, and nothing as old as they were counts as new again.
const KEYS_MAX: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Seen {
    /// The first look was taken.
    pub started: bool,
    /// The newest order the first look (or a dropped key) had.
    high: u64,
    keys: Vec<(String, u64)>,
    /// The last look's newest change, GitHub's clock.
    pub since: String,
}

impl Seen {
    fn has(&self, key: &str) -> bool {
        self.keys.iter().any(|(k, _)| k == key)
    }

    /// `group`: what the keys of one thing (a pull request) start with; empty: none.
    pub fn knows_group(&self, group: &str) -> bool {
        !group.is_empty() && self.keys.iter().any(|(k, _)| k.starts_with(group))
    }

    pub fn is_new(&self, key: &str, group: &str, order: u64) -> bool {
        self.started && !self.has(key) && (order > self.high || self.knows_group(group))
    }

    /// The first look: all of it is known, `high` the newest of it.
    pub fn start(&mut self, all: impl Iterator<Item = (String, u64)>, high: u64) {
        *self = Seen {
            started: true,
            high,
            ..Seen::default()
        };
        all.for_each(|(k, order)| self.mark(k, order));
    }

    /// Known from now on (or still: a key in view stays among the newest).
    pub fn mark(&mut self, key: String, order: u64) {
        self.keys.retain(|(k, _)| *k != key);
        self.keys.push((key, order));
        let over = self.keys.len().saturating_sub(KEYS_MAX);
        for (_, order) in self.keys.drain(..over) {
            self.high = self.high.max(order);
        }
    }

    /// Marks it again when it is known already.
    pub fn refresh(&mut self, key: &str, order: u64) {
        if self.has(key) {
            self.mark(key.to_string(), order);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_look_starts_nothing_and_old_things_coming_into_view_neither() {
        let mut s = Seen::default();
        assert!(!s.is_new("pr:9:a", "pr:9:", 9));
        s.start([("pr:9:a".to_string(), 9)].into_iter(), 9);
        assert!(!s.is_new("pr:9:a", "pr:9:", 9));
        // Pushed to: known, with a new commit.
        assert!(s.is_new("pr:9:b", "pr:9:", 9));
        assert!(!s.is_new("pr:3:x", "pr:3:", 3), "an old one with a comment");
        assert!(s.is_new("pr:10:x", "pr:10:", 10));
        s.mark("pr:10:x".into(), 10);
        assert!(!s.is_new("pr:10:x", "pr:10:", 10));
    }

    #[test]
    fn a_dropped_key_never_counts_as_new_again() {
        let mut s = Seen::default();
        s.start(std::iter::empty(), 0);
        for i in 1..=(KEYS_MAX as u64 + 5) {
            s.mark(format!("issue:{i}"), i);
        }
        assert_eq!(s.keys.len(), KEYS_MAX);
        assert!(!s.is_new("issue:3", "", 3));
        assert!(s.is_new("issue:9999", "", 9999));
    }
}
