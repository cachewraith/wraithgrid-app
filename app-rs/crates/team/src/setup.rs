//! What the user sets for a coordinated team, kept on the project, and the secret of one run.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use wraithgrid_core::types::TEAM_MAX;

/// The choices the start dialog offers.
pub const TASKS: [u32; 5] = [3, 5, 10, 20, 40];
pub const STOP_AT: [i64; 6] = [50, 70, 80, 90, 95, 100];
pub const MINUTES: [u32; 6] = [5, 10, 20, 30, 60, 120];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Limits {
    /// Workers at once.
    pub workers: u32,
    /// Tasks in one run.
    pub tasks: u32,
    /// An account used this much (percent of a limit) gets no more work.
    pub stop_at: i64,
    /// A worker that works longer on one message has hung.
    pub minutes: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            workers: 2,
            tasks: 10,
            stop_at: 90,
            minutes: 30,
        }
    }
}

impl Limits {
    /// Within what the dialog offers, whatever the config says.
    pub fn sane(self) -> Self {
        Limits {
            workers: self.workers.clamp(1, TEAM_MAX as u32 - 1),
            tasks: self.tasks.clamp(1, TASKS[TASKS.len() - 1]),
            stop_at: self.stop_at.clamp(STOP_AT[0], 100),
            minutes: self.minutes.clamp(1, MINUTES[MINUTES.len() - 1]),
        }
    }
}

/// Where a project keeps it: in `Workspace::extra`, which an older app loads and keeps.
const KEY: &str = "coordinator";

/// The project's coordinator: one of its team agents. None set: the team starts as before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub agent: String,
    pub limits: Limits,
}

impl Setup {
    pub fn of(extra: &Map<String, Value>) -> Option<Setup> {
        let v = extra.get(KEY)?;
        let agent = v["agent"].as_str().filter(|a| !a.is_empty())?.to_string();
        let limits = v.get("limits").cloned().unwrap_or_default();
        let limits: Limits = serde_json::from_value(limits).unwrap_or_default();
        Some(Setup {
            agent,
            limits: limits.sane(),
        })
    }

    /// Sets it on a project; None takes it away.
    pub fn put(extra: &mut Map<String, Value>, setup: Option<&Setup>) {
        match setup {
            Some(s) => {
                let v = json!({ "agent": s.agent, "limits": s.limits });
                extra.insert(KEY.into(), v);
            }
            None => {
                extra.remove(KEY);
            }
        }
    }
}

/// The secret of one run: only the coordinator's own process has it, in its environment.
#[derive(Clone, Default, PartialEq)]
pub struct Key(String);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

impl Key {
    pub fn new() -> Result<Key, String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| format!("No random numbers: {e}"))?;
        Ok(Key(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// For the coordinator's environment, nowhere else.
    pub fn text(&self) -> &str {
        &self.0
    }

    /// Whether `other` is this key; an empty one opens nothing.
    pub fn opens(&self, other: &str) -> bool {
        let (a, b) = (self.0.as_bytes(), other.as_bytes());
        let same = a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0;
        !a.is_empty() && same
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_is_kept_in_the_project_and_kept_sane() {
        let mut extra = Map::new();
        assert_eq!(Setup::of(&extra), None);
        let s = Setup {
            agent: "t1".into(),
            limits: Limits::default(),
        };
        Setup::put(&mut extra, Some(&s));
        assert_eq!(Setup::of(&extra), Some(s));
        extra["coordinator"]["limits"] = json!({ "workers": 99, "tasks": 0, "stopAt": 3 });
        let l = Setup::of(&extra).unwrap().limits;
        assert_eq!((l.workers, l.tasks, l.stop_at, l.minutes), (7, 1, 50, 30));
        extra["coordinator"]["limits"] = json!("nonsense");
        assert_eq!(Setup::of(&extra).unwrap().limits, Limits::default());
        extra["coordinator"] = json!({ "limits": {} });
        assert_eq!(Setup::of(&extra), None);
        Setup::put(&mut extra, None);
        assert!(extra.is_empty());
    }

    #[test]
    fn only_the_runs_own_key_opens_it() {
        let (a, b) = (Key::new().unwrap(), Key::new().unwrap());
        assert!(a.opens(a.text()) && a.text().len() == 64);
        assert!(!a.opens(b.text()) && !a.opens("") && !a.opens(&a.text()[1..]));
        assert!(!Key::default().opens(""));
        assert!(!format!("{a:?}").contains(a.text()));
    }
}
