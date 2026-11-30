//! Rewinding a chat turn (#170): a checkpoint of the pane's repo before each message is sent
//! and at the end of each turn (wraithgrid-git's `checkpoint`), and the rewind itself. Every
//! git job runs on one worker thread, in the order it was asked for: a turn's end is saved
//! before the next message's checkpoint, and a rewind never overlaps a snapshot. Chats in a
//! folder that is not a git repository simply get none (the Rewind dialog says so).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use wraithgrid_git::{
    delete_checkpoints, mark_turn_end, prune_checkpoints_before, rewind_files, rewind_preview,
    snapshot, GitCli, Snapshot, Unavailable,
};

type Job = Box<dyn FnOnce(&GitCli) + Send>;

/// A pane's folder and the turn its newest checkpoint is for (None: that snapshot failed).
#[derive(Default)]
struct Mark {
    cwd: PathBuf,
    turn: Option<String>,
}

pub struct Checkpoints {
    jobs: Mutex<mpsc::Sender<Job>>,
    marks: Arc<Mutex<HashMap<String, Mark>>>,
}

pub const NOT_GIT: &str =
    "This folder isn’t a git repository, so its files can’t be rewound. The conversation can.";
const MISSING: &str =
    "There is no checkpoint for this message: it was sent before checkpoints, or too long ago.";

impl Checkpoints {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        // Snapshots wait in front of a message being sent: a minute at most per git call.
        let git = GitCli {
            slow_timeout: Duration::from_secs(60),
            ..GitCli::default()
        };
        thread::Builder::new()
            .name("chat-checkpoints".into())
            .spawn(move || {
                for job in rx {
                    job(&git);
                }
            })
            .expect("checkpoint thread");
        Self {
            jobs: Mutex::new(tx),
            marks: Arc::default(),
        }
    }

    fn queue<T: Send + 'static>(
        &self,
        f: impl FnOnce(&GitCli) -> T + Send + 'static,
    ) -> tokio::sync::oneshot::Receiver<T> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |git| {
            let _ = tx.send(f(git));
        });
        let _ = self.jobs.lock().unwrap().send(job);
        rx
    }

    /// Where a pane's chat runs, so a later delete finds its repo.
    pub fn remember(&self, pane_id: &str, cwd: &Path) {
        let mut marks = self.marks.lock().unwrap();
        let mark = marks.entry(pane_id.to_string()).or_default();
        if mark.cwd != cwd {
            *mark = Mark {
                cwd: cwd.to_path_buf(),
                turn: None,
            };
        }
    }

    /// Saves the checkpoint before message `turn` is sent; returns once it is on disk.
    pub async fn before_turn(&self, pane_id: &str, cwd: PathBuf, turn: &str) {
        let (pane, t) = (pane_id.to_string(), turn.to_string());
        let marks = self.marks.clone();
        let done = self.queue(move |git| {
            let saved = snapshot(git, &cwd, &pane, &t);
            if let Err(e) = &saved {
                eprintln!("[wraithgrid] no checkpoint for {pane}/{t}: {e}");
            }
            let ok = matches!(saved, Ok(Snapshot::Saved { .. }));
            marks.lock().unwrap().insert(
                pane,
                Mark {
                    cwd,
                    turn: ok.then_some(t),
                },
            );
        });
        let _ = done.await;
    }

    /// A turn ended (`turnEnd`): the tree is saved as its end, queued in event order.
    pub fn turn_ended(&self, pane_id: &str) {
        let pane = pane_id.to_string();
        let marks = self.marks.clone();
        drop(self.queue(move |git| {
            let mark = marks
                .lock()
                .unwrap()
                .get(&pane)
                .and_then(|m| m.turn.clone().map(|t| (m.cwd.clone(), t)));
            if let Some((cwd, turn)) = mark {
                if let Err(e) = mark_turn_end(git, &cwd, &pane, &turn) {
                    eprintln!("[wraithgrid] could not save the end of {pane}/{turn}: {e}");
                }
            }
        }));
    }

    /// What rewinding to `turn` would change (`RewindPreview` of ipc-contract.ts).
    pub async fn preview(&self, pane_id: &str, cwd: PathBuf, turn: &str) -> Value {
        let (pane, t) = (pane_id.to_string(), turn.to_string());
        let plan = self.queue(move |git| rewind_preview(git, &cwd, &pane, &t));
        match plan.await {
            Ok(Ok(plan)) => {
                let mut v = serde_json::to_value(plan).unwrap_or_else(|_| json!({}));
                v["ok"] = Value::Bool(true);
                v
            }
            Ok(Err(e)) => unavailable(e),
            Err(_) => unavailable(Unavailable::Failed("Could not read the checkpoint".into())),
        }
    }

    /// Puts the files back as they were before `turn` (`RewindResult`).
    pub async fn rewind(&self, pane_id: &str, cwd: PathBuf, turn: &str) -> Value {
        let (pane, t) = (pane_id.to_string(), turn.to_string());
        let marks = self.marks.clone();
        let done = self.queue(move |git| {
            let done = rewind_files(git, &cwd, &pane, &t);
            // The rewind was ours: the newest turn's end moves along, so it isn't later
            // taken for a change made outside the agent.
            let latest = marks
                .lock()
                .unwrap()
                .get(&pane)
                .and_then(|m| m.turn.clone());
            if let (Ok(_), Some(latest)) = (&done, latest) {
                let _ = mark_turn_end(git, &cwd, &pane, &latest);
            }
            done
        });
        match done.await {
            Ok(Ok(files)) => json!({ "ok": true, "files": files }),
            Ok(Err(e)) => {
                let v = unavailable(e);
                json!({ "ok": false, "error": v["error"] })
            }
            Err(_) => json!({ "ok": false, "error": "Could not rewind the files" }),
        }
    }

    /// Deletes checkpoints made before `before` (Unix seconds) in these folders' repos, one
    /// folder per job so a message being sent never waits for all of them.
    pub fn prune_before(&self, cwds: Vec<PathBuf>, before: i64) {
        for cwd in cwds {
            drop(self.queue(
                move |git| match prune_checkpoints_before(git, &cwd, before) {
                    Ok(0) => {}
                    Ok(n) => eprintln!(
                        "[wraithgrid] deleted {n} old checkpoints in {}",
                        cwd.display()
                    ),
                    Err(e) => eprintln!(
                        "[wraithgrid] could not delete old checkpoints in {}: {e}",
                        cwd.display()
                    ),
                },
            ));
        }
    }

    /// The chat was deleted: its checkpoints go. `cwd`: from the config, else remembered.
    pub fn forget(&self, pane_id: &str, cwd: Option<PathBuf>) {
        let mark = self.marks.lock().unwrap().remove(pane_id);
        let Some(cwd) = cwd.or(mark.map(|m| m.cwd)) else {
            return;
        };
        let pane = pane_id.to_string();
        drop(self.queue(move |git| {
            let _ = delete_checkpoints(git, &cwd, &pane);
        }));
    }
}

fn unavailable(e: Unavailable) -> Value {
    let (reason, error) = match e {
        Unavailable::NotGit => ("notGit", NOT_GIT.to_string()),
        Unavailable::Missing => ("missing", MISSING.to_string()),
        Unavailable::Failed(e) => ("error", e),
    };
    json!({ "ok": false, "reason": reason, "error": error })
}
