//! Race this prompt (#195, the Tauri app's #168: `lib/race.ts`, `worktree-setup.ts`, the
//! store's `startRace` / `keepRaceRunner` / `discardRaceRunners`, desktop-rs `ipc/git.rs`): one
//! prompt to 2–4 runners, each a chat in a `race/<slug>-<n>` worktree from the same commit; the
//! Race page compares them and keeps one. The race record is the config's `races` entry (kept
//! as JSON there, so the Tauri app reads the same).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use wraithgrid_i18n::{t, tn};

use serde::{Deserialize, Serialize};
use wraithgrid_chat::ChatItem;
use wraithgrid_git::{snapshot_tree, GitCli};

pub const RUNNERS_MIN: usize = 2;
pub const RUNNERS_MAX: usize = 4;
pub const RACES_MAX: usize = 4;
pub const PROMPT_MAX: usize = 4000;
/// How often the page reads each runner's files.
pub const STATS_POLL: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceBase {
    pub cwd: String,
    pub branch: Option<String>,
    pub sha: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Runner {
    pub id: String,
    pub pane_id: String,
    pub account_id: String,
    pub model: Option<String>,
    pub branch: String,
    pub dir: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Race {
    pub id: String,
    pub prompt: String,
    pub created_at: i64,
    pub base: RaceBase,
    pub runners: Vec<Runner>,
    pub kept_id: Option<String>,
}

impl Race {
    pub fn from_value(v: &serde_json::Value) -> Option<Race> {
        serde_json::from_value(v.clone()).ok()
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    pub fn runner(&self, id: &str) -> Option<&Runner> {
        self.runners.iter().find(|r| r.id == id)
    }
}

/// The project's races, newest last.
pub fn races_of(values: &[serde_json::Value]) -> Vec<Race> {
    values.iter().filter_map(Race::from_value).collect()
}

/// The race still to decide (`openRace`): the newest without a kept runner.
pub fn open_race(races: &[Race]) -> Option<&Race> {
    races.iter().rev().find(|r| r.kept_id.is_none())
}

/// `raceSlug`: the prompt's first words for its branches, `race` when nothing is left.
pub fn race_slug(prompt: &str) -> String {
    match crate::chat_view::chat_slug(prompt).as_str() {
        "chat" => "race".into(),
        s => s.to_string(),
    }
}

pub fn race_branch(slug: &str, n: usize) -> String {
    format!("race/{slug}-{n}")
}

/// The commit message for what a kept runner left uncommitted (`keepMessage`).
pub fn keep_message(prompt: &str) -> String {
    let line = prompt.trim().lines().next().unwrap_or("").trim();
    let line = if line.chars().count() > 60 {
        format!("{}…", line.chars().take(59).collect::<String>())
    } else if line.is_empty() {
        "kept runner".into()
    } else {
        line.to_string()
    };
    format!("Race: {line}")
}

/// `assignWorktreePort`: the smallest free `base + n` (n ≥ 1); None when ports are off.
pub fn assign_port(base: i64, taken: &[u16]) -> Option<u16> {
    if base <= 0 {
        return None;
    }
    (1..=64)
        .map(|n| base + n)
        .filter(|p| *p <= u16::MAX as i64)
        .map(|p| p as u16)
        .find(|p| !taken.contains(p))
}

/// What a runner's turns cost and took (`runnerStats`): dollars, ms (None: nothing reported).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunnerStats {
    pub cost: Option<f64>,
    pub ms: Option<f64>,
}

pub fn runner_stats(items: &[ChatItem], live_ms: Option<f64>) -> RunnerStats {
    let mut s = RunnerStats::default();
    for it in items {
        if let ChatItem::Turn {
            cost_usd,
            duration_ms,
            ..
        } = it
        {
            if let Some(c) = cost_usd {
                s.cost = Some(s.cost.unwrap_or(0.) + c);
            }
            if let Some(d) = duration_ms {
                s.ms = Some(s.ms.unwrap_or(0.) + d);
            }
        }
    }
    if let Some(live) = live_ms {
        s.ms = Some(s.ms.unwrap_or(0.) + live.max(0.));
    }
    s
}

/// `costLine`: `$0.42`, `$<0.01`, `–`.
pub fn cost_line(cost: Option<f64>) -> String {
    match cost {
        None => "–".into(),
        Some(c) if c > 0. && c < 0.01 => "$<0.01".into(),
        Some(c) => format!("${c:.2}"),
    }
}

/// `clockTime`: `0:42`, `12:05`, `1:02:09`; `–` when nothing was reported.
pub fn time_line(ms: Option<f64>) -> String {
    let Some(ms) = ms else {
        return "–".into();
    };
    let s = (ms.max(0.) / 1000.).floor() as i64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{h}:{m:02}:{:02}", s % 60)
    } else {
        format!("{m}:{:02}", s % 60)
    }
}

/// What the cleanup after a keep offers for one runner (`CleanupRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct CleanupRow {
    pub runner: String,
    /// The kept one: merged already, so its folder can go too.
    pub kept: bool,
    /// Uncommitted files; None while checking (or it is gone).
    pub changed: Option<usize>,
    /// Ticked at first: only when nothing would be lost.
    pub checked: bool,
}

/// `cleanupRows`: the others always, and the kept one when its branch was merged or
/// cherry-picked (kept as a pane, it stays). Uncommitted work is never ticked by default.
pub fn cleanup_rows(
    runners: &[String],
    kept: &str,
    as_pane: bool,
    changed: &std::collections::HashMap<String, Option<usize>>,
) -> Vec<CleanupRow> {
    runners
        .iter()
        .filter(|r| r.as_str() != kept || !as_pane)
        .map(|r| {
            let n = changed.get(r).copied().flatten();
            CleanupRow {
                runner: r.clone(),
                kept: r == kept,
                changed: n,
                checked: n == Some(0),
            }
        })
        .collect()
}

/// `1 file`, `3 files`.
pub fn files_word(n: usize) -> String {
    tn!(n, "{n} file", "{n} files")
}

/// Files, lines added and removed (`diffTotals`; binary files count as files only).
pub fn diff_totals(files: &[wraithgrid_git::DiffStat]) -> (usize, i64, i64) {
    let add = files.iter().map(|f| f.added.max(0)).sum();
    let del = files.iter().map(|f| f.removed.max(0)).sum();
    (files.len(), add, del)
}

/// A worktree's files as a tree id, through a throwaway index (never its real one).
pub fn snapshot(dir: &Path) -> Result<String, String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let index = std::env::temp_dir().join(format!("wg-race-{}-{n}.index", std::process::id()));
    let mut indexed = GitCli::default();
    indexed.env.push((
        "GIT_INDEX_FILE".into(),
        index.to_string_lossy().into_owned(),
    ));
    let r = snapshot_tree(&GitCli::default(), &indexed, dir, &index);
    let _ = std::fs::remove_file(&index);
    r
}

/// The setup command's last lines kept, for its error.
const SETUP_TAIL: usize = 12;
const SETUP_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Runs a worktree's setup command in `dir` with its PORT, waiting for it to end; Some(error)
/// when it failed (desktop-rs `run_setup_command`).
pub fn run_setup_command(command: &str, dir: &Path, port: Option<u16>) -> Option<String> {
    use wraithgrid_core::preview::{shell_launch, DevServer, PreviewEvent};
    let mut env: BTreeMap<String, String> = crate::runtime::spawn_env_now();
    env.insert("BROWSER".into(), "none".into());
    if let Some(p) = port {
        env.insert("PORT".into(), p.to_string());
    }
    let (file, args) = shell_launch(
        command,
        cfg!(windows),
        env.get("ComSpec").map(String::as_str),
    );
    let tail: Arc<Mutex<Vec<String>>> = Arc::default();
    let (tx, rx) = mpsc::channel::<(Option<i32>, Option<String>)>();
    let lines = tail.clone();
    let server = DevServer::start(&file, &args, dir, &env, move |e| match e {
        PreviewEvent::Log(l) => {
            let mut t = lines.lock().unwrap();
            t.push(l);
            let over = t.len().saturating_sub(SETUP_TAIL);
            t.drain(..over);
        }
        PreviewEvent::Url(_) => {}
        PreviewEvent::Exit { code, error } => {
            let _ = tx.send((code, error));
        }
    });
    let server = match server {
        Ok(s) => s,
        Err(e) => return Some(t!("{command} did not start: {e}", command = command, e = e)),
    };
    let last = || tail.lock().unwrap().join("\n");
    match rx.recv_timeout(SETUP_TIMEOUT) {
        Ok((Some(0), _)) => None,
        Ok((_, Some(error))) => Some(t!(
            "{command} failed: {error}",
            command = command,
            error = error
        )),
        Ok((code, None)) => Some(t!(
            "{command} exited with {how}:\n{last}",
            how = code.map_or(t!("a signal").into(), |c| t!("code {c}", c = c)),
            last = last(),
            command = command
        )),
        Err(_) => {
            server.stop();
            Some(t!(
                "{command} was still running after 15 minutes and was stopped.",
                command = command
            ))
        }
    }
}

/// Sets a new worktree up as the project says (`setupWorktree`): files copied from the main
/// checkout, then its command (or the one suggested by the lockfile) with its PORT. The note
/// for the chat: "Worktree ready: …", or a line starting with `!` when something failed.
pub fn setup_worktree(
    from: &Path,
    dir: &Path,
    setup: &wraithgrid_core::config::WorktreeSetup,
    port: Option<u16>,
) -> String {
    let started = std::time::Instant::now();
    let copied = wraithgrid_git::copy_setup_files(from, dir, &setup.copy);
    let command = match &setup.command {
        Some(c) => Some(c.trim().to_string()).filter(|c| !c.is_empty()),
        None => wraithgrid_git::suggest_setup_command(&wraithgrid_git::top_level_names(dir)),
    };
    let error = command
        .as_deref()
        .and_then(|c| run_setup_command(c, dir, port));
    if let Some(e) = error {
        return format!("!{}", t!("Could not set up this worktree: {e}", e = e));
    }
    let mut parts = vec![];
    if !copied.is_empty() {
        parts.push(format!("copied {}", copied.join(", ")));
    }
    if let Some(c) = &command {
        parts.push(format!("ran {c}"));
    }
    if let Some(p) = port {
        parts.push(format!("PORT {p}"));
    }
    if parts.is_empty() {
        return String::new();
    }
    t!(
        "Worktree ready: {parts} ({secs}s)",
        parts = parts.join(" · "),
        secs = started.elapsed().as_secs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn names_as_in_race_ts() {
        assert_eq!(
            race_slug("Add a dark mode toggle please now"),
            "add-a-dark-mode-toggle"
        );
        assert_eq!(race_slug("!!!"), "race");
        assert_eq!(race_branch("x", 2), "race/x-2");
        assert_eq!(keep_message("fix login\nmore"), "Race: fix login");
        assert_eq!(keep_message(""), "Race: kept runner");
        assert!(keep_message(&"y".repeat(80)).ends_with('…'));
    }

    #[test]
    fn ports_skip_taken_ones() {
        assert_eq!(assign_port(3000, &[]), Some(3001));
        assert_eq!(assign_port(3000, &[3001, 3002]), Some(3003));
        assert_eq!(assign_port(0, &[]), None);
    }

    #[test]
    fn stats_and_lines() {
        let turn = |c: Option<f64>, ms: f64| ChatItem::Turn {
            id: "t".into(),
            cost_usd: c,
            duration_ms: Some(ms),
            error: None,
        };
        let s = runner_stats(
            &[turn(Some(0.25), 1000.), turn(Some(0.5), 2000.)],
            Some(500.),
        );
        assert_eq!(s.cost, Some(0.75));
        assert_eq!(s.ms, Some(3500.));
        assert_eq!(runner_stats(&[], None).ms, None);
        assert_eq!(runner_stats(&[], Some(1200.)).ms, Some(1200.));
        assert_eq!(cost_line(Some(0.004)), "$<0.01");
        assert_eq!(cost_line(Some(0.42)), "$0.42");
        assert_eq!(cost_line(None), "–");
        // `clockTime`.
        assert_eq!(time_line(Some(42_000.)), "0:42");
        assert_eq!(time_line(Some(725_900.)), "12:05");
        assert_eq!(time_line(Some(3_729_000.)), "1:02:09");
        assert_eq!(time_line(Some(0.)), "0:00");
        assert_eq!(time_line(None), "–");
        assert_eq!(files_word(1), "1 file");
        assert_eq!(files_word(0), "0 files");
    }

    #[test]
    fn cleanup_follows_how_it_was_kept() {
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let changed: std::collections::HashMap<String, Option<usize>> = [
            ("a".to_string(), Some(0)),
            ("b".to_string(), Some(2)),
            ("c".to_string(), None),
        ]
        .into_iter()
        .collect();
        // Kept as a pane: the kept one isn't offered.
        let rows = cleanup_rows(&ids, "a", true, &changed);
        assert_eq!(
            rows.iter().map(|r| r.runner.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        // Uncommitted work and still-checking ones are never ticked by default.
        assert!(rows.iter().all(|r| !r.checked));
        // Merged: the kept one is offered too, ticked when clean.
        let rows = cleanup_rows(&ids, "a", false, &changed);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].kept && rows[0].checked);
        assert_eq!(rows[1].changed, Some(2));
        assert!(!rows[1].kept && !rows[1].checked);
    }

    #[test]
    fn the_record_reads_as_the_tauri_app_writes_it() {
        let v = serde_json::json!({
            "id": "r1", "prompt": "p", "createdAt": 1,
            "base": { "cwd": "~/p", "branch": "main", "sha": "abc1234" },
            "runners": [
                { "id": "a", "paneId": "p1", "accountId": "x", "model": null, "branch": "race/p-1", "dir": "/w/1" },
                { "id": "b", "paneId": "p2", "accountId": "y", "model": "opus", "branch": "race/p-2", "dir": "/w/2" }
            ],
            "keptId": null
        });
        let r = Race::from_value(&v).unwrap();
        assert_eq!(r.runners[1].model.as_deref(), Some("opus"));
        assert_eq!(r.to_value(), v);
        let races = vec![r.clone()];
        assert!(open_race(&races).is_some());
    }
}
