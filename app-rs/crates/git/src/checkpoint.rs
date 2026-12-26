//! Checkpoints for rewinding a chat turn (#170), for every CLI: before a turn is sent, the
//! repo's working tree (tracked and untracked, ignored files left out) is written as a commit
//! under `refs/wraithgrid/checkpoints/<pane>/<turn>`, built in a temporary index
//! (`GIT_INDEX_FILE`), so the user's branch, index and stash list are never touched. At the
//! end of each turn the tree is saved again as `<turn>.end`: changes between an end and the
//! next checkpoint (or now) were made outside the agent, and a rewind warns about them.
//!
//! A rewind writes the checkpoint's files back with `checkout-index` from another temporary
//! index (the same filters git itself checks out with) and deletes what the checkpoint did
//! not have; the tree as it was just before is kept at `refs/wraithgrid/undo/<pane>`. These
//! refs are outside refs/heads and refs/tags, so a plain `git push` (and `--all`, `--tags`)
//! never sends them; only `--mirror` or a user's own `refs/*` push refspec would.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};
use wraithgrid_i18n::t;

use serde::Serialize;

use crate::git::{diff_args, read_patch};
use crate::review::SourceDiff;
use crate::runner::{GitCli, GitError, GitRunner};

/// Where checkpoints live: `<NS>/<pane>/<turn>` and `<NS>/<pane>/<turn>.end`.
pub const CHECKPOINT_NS: &str = "refs/wraithgrid/checkpoints";
/// The tree as it was before the last rewind of a pane: `<UNDO_NS>/<pane>`.
pub const UNDO_NS: &str = "refs/wraithgrid/undo";
/// Checkpoints kept per chat; older ones are deleted after each new one.
pub const CHECKPOINTS_KEPT: usize = 50;
/// Untracked files bigger than this are left out of a checkpoint (and a rewind leaves them be).
pub const CHECKPOINT_FILE_MAX: u64 = 50 << 20;
/// More untracked files than this and no checkpoint is made: they belong in .gitignore.
pub const CHECKPOINT_UNTRACKED_MAX: usize = 20_000;
const END: &str = ".end";
/// Paths per `checkout-index` call: well under Windows' command-line limit.
const PATHS_PER_CALL: usize = 100;

/// A pane or turn id as the IPC contract allows them: `[A-Za-z0-9_-]{1,64}`.
pub fn is_checkpoint_key(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The ref of a pane's checkpoint before `turn`, or None for a name that isn't an id.
pub fn checkpoint_ref(pane: &str, turn: &str) -> Option<String> {
    (is_checkpoint_key(pane) && is_checkpoint_key(turn))
        .then(|| format!("{CHECKPOINT_NS}/{pane}/{turn}"))
}

/// What a snapshot did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Snapshot {
    /// Saved as this commit; `skipped`: untracked files too big to keep.
    Saved {
        commit: String,
        skipped: Vec<String>,
    },
    /// The folder is not in a git work tree: there is nothing to rewind with.
    NotGit,
}

/// What a rewind does to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileChange {
    /// The file is gone now and comes back.
    Add,
    Modify,
    /// The file is new since the checkpoint and is deleted.
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindFile {
    /// Relative to the repo's top folder, `/`-separated.
    pub path: String,
    pub change: FileChange,
}

/// What rewinding to a checkpoint would change, shown before the user confirms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindPlan {
    pub files: Vec<RewindFile>,
    /// Files in `files` that were changed outside the agent (between its turns, or since the
    /// last one ended): the rewind overwrites those changes too.
    pub outside: Vec<String>,
    /// HEAD is not the commit it was at the checkpoint (a commit or a branch switch since):
    /// files go back, the branch stays where it is.
    pub head_moved: bool,
    /// When the checkpoint was made (Unix seconds).
    pub at: i64,
}

/// Why a rewind can't be offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unavailable {
    NotGit,
    /// No checkpoint for that turn (sent before checkpoints, pruned, or its snapshot failed).
    Missing,
    Failed(String),
}

impl From<String> for Unavailable {
    fn from(e: String) -> Self {
        Unavailable::Failed(e)
    }
}

/// The repo a folder is in: its top folder and its own index file.
struct Repo {
    top: PathBuf,
    index: PathBuf,
}

fn git_err(e: GitError) -> String {
    e.first_line()
}

/// The same git with more environment (a temporary index, an identity).
fn with_env(git: &GitCli, extra: &[(&str, &str)]) -> GitCli {
    let mut g = git.clone();
    g.env
        .extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    g
}

/// The work tree `cwd` is in, or None when it is not in one (not a repo, a bare repo).
fn open(git: &GitCli, cwd: &Path) -> Result<Option<Repo>, String> {
    let inside = match git.run(&["rev-parse", "--is-inside-work-tree"], cwd, false) {
        Ok(out) => out.trim() == "true",
        Err(e) if e.first_line().contains("not a git repository") => false,
        Err(e) => return Err(git_err(e)),
    };
    if !inside {
        return Ok(None);
    }
    let out = git
        .run(
            &["rev-parse", "--show-toplevel", "--git-path", "index"],
            cwd,
            false,
        )
        .map_err(git_err)?;
    let mut lines = out.lines().map(str::trim);
    let (Some(top), Some(index)) = (lines.next(), lines.next()) else {
        return Err(t!("git did not say where the repository is").into());
    };
    Ok(Some(Repo {
        top: PathBuf::from(top),
        index: cwd.join(index),
    }))
}

/// A temporary index next to the repo's own (same disk; a split index finds its shared
/// part), removed when dropped.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new(repo: &Repo, seed: bool) -> Result<Self, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let name = format!(
            "{}.wraithgrid-{}-{}-{nanos}",
            repo.index
                .file_name()
                .map_or("index".into(), |n| n.to_string_lossy()),
            std::process::id(),
            N.fetch_add(1, AtomicOrdering::Relaxed)
        );
        let path = repo.index.with_file_name(name);
        // A copy of the real index keeps its stat cache: `add -A` then hashes only what changed.
        // It keeps the index's time too: git re-reads files changed in the same second as the
        // index was written ("racily clean"), and a newer copy would hide those edits.
        if seed && repo.index.is_file() {
            let copied = (|| -> std::io::Result<()> {
                let modified = fs::metadata(&repo.index)?.modified()?;
                fs::copy(&repo.index, &path)?;
                fs::File::options()
                    .write(true)
                    .open(&path)?
                    .set_modified(modified)
            })();
            let tmp = Self(path);
            copied.map_err(|e| t!("Could not copy the git index: {e}", e = e))?;
            return Ok(tmp);
        }
        Ok(Self(path))
    }

    fn git(&self, git: &GitCli) -> GitCli {
        with_env(git, &[("GIT_INDEX_FILE", &self.0.to_string_lossy())])
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = fs::remove_file(lock);
    }
}

fn nul_list(out: &str) -> impl Iterator<Item = &str> {
    out.split('\0').filter(|s| !s.is_empty())
}

/// The work tree as a tree object: tracked files as they are now, untracked ones that aren't
/// ignored, minus untracked files over the size cap (returned as `skipped`).
fn tree_of_work_tree(git: &GitCli, repo: &Repo) -> Result<(String, Vec<String>), String> {
    let tmp = TempIndex::new(repo, true)?;
    let g = tmp.git(git);
    let untracked = match g.run(
        &["ls-files", "-z", "--others", "--exclude-standard"],
        &repo.top,
        true,
    ) {
        Ok(out) => out,
        Err(e) if e.overflowed => {
            return Err(
                t!("Too many untracked files for a checkpoint: add them to .gitignore").into(),
            )
        }
        Err(e) => return Err(git_err(e)),
    };
    let untracked: Vec<&str> = nul_list(&untracked).collect();
    if untracked.len() > CHECKPOINT_UNTRACKED_MAX {
        return Err(t!(
            "Too many untracked files for a checkpoint ({n}): add them to .gitignore",
            n = untracked.len()
        ));
    }
    let skipped: Vec<String> = untracked
        .iter()
        .filter(|p| {
            fs::symlink_metadata(repo.top.join(p))
                .is_ok_and(|m| m.is_file() && m.len() > CHECKPOINT_FILE_MAX)
        })
        .map(|p| p.to_string())
        .collect();
    let excludes: Vec<String> = skipped
        .iter()
        .map(|p| format!(":(exclude,literal){p}"))
        .collect();
    let mut args = vec!["add", "-A", "--", "."];
    args.extend(excludes.iter().map(String::as_str));
    g.run(&args, &repo.top, true).map_err(git_err)?;
    let tree = g
        .run(&["write-tree"], &repo.top, true)
        .map_err(git_err)?
        .trim()
        .to_string();
    Ok((tree, skipped))
}

fn head(git: &GitCli, top: &Path) -> Option<String> {
    git.run(
        &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
        top,
        false,
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

/// A commit of `tree` on top of HEAD (when there is one), by Wraithgrid, never signed.
fn commit_tree(git: &GitCli, top: &Path, tree: &str, message: &str) -> Result<String, String> {
    let g = with_env(
        git,
        &[
            ("GIT_AUTHOR_NAME", "Wraithgrid"),
            ("GIT_AUTHOR_EMAIL", "checkpoint@wraithgrid.invalid"),
            ("GIT_COMMITTER_NAME", "Wraithgrid"),
            ("GIT_COMMITTER_EMAIL", "checkpoint@wraithgrid.invalid"),
        ],
    );
    let parent = head(git, top);
    let mut args = vec![
        "-c",
        "commit.gpgSign=false",
        "commit-tree",
        tree,
        "-m",
        message,
    ];
    if let Some(p) = &parent {
        args.extend(["-p", p.as_str()]);
    }
    Ok(g.run(&args, top, true).map_err(git_err)?.trim().to_string())
}

/// Points `name` at `commit`, without a reflog (a deleted checkpoint leaves nothing behind).
fn set_ref(git: &GitCli, top: &Path, name: &str, commit: &str) -> Result<(), String> {
    git.run(
        &[
            "-c",
            "core.logAllRefUpdates=false",
            "update-ref",
            "-m",
            "wraithgrid checkpoint",
            name,
            commit,
        ],
        top,
        false,
    )
    .map(drop)
    .map_err(git_err)
}

fn delete_ref(git: &GitCli, top: &Path, name: &str) {
    let _ = git.run(&["update-ref", "-d", name], top, false);
}

fn save_work_tree(
    git: &GitCli,
    repo: &Repo,
    name: &str,
    message: &str,
) -> Result<Snapshot, String> {
    let (tree, skipped) = tree_of_work_tree(git, repo)?;
    let commit = commit_tree(git, &repo.top, &tree, message)?;
    set_ref(git, &repo.top, name, &commit)?;
    Ok(Snapshot::Saved { commit, skipped })
}

/// Saves the work tree as the checkpoint before `turn` (replacing one by that name) and
/// prunes the pane's oldest beyond [`CHECKPOINTS_KEPT`].
pub fn snapshot(git: &GitCli, cwd: &Path, pane: &str, turn: &str) -> Result<Snapshot, String> {
    let name = checkpoint_ref(pane, turn).ok_or("Not a checkpoint name.")?;
    let Some(repo) = open(git, cwd)? else {
        return Ok(Snapshot::NotGit);
    };
    // A newer checkpoint by this name: its old end no longer follows it.
    delete_ref(git, &repo.top, &format!("{name}{END}"));
    let msg = format!("Wraithgrid checkpoint\n\npane: {pane}\nturn: {turn}\n");
    match save_work_tree(git, &repo, &name, &msg) {
        Ok(saved) => {
            let _ = prune(git, &repo.top, pane, CHECKPOINTS_KEPT);
            Ok(saved)
        }
        Err(e) => {
            // An older conversation's checkpoint by this name must not stand in for this one.
            delete_ref(git, &repo.top, &name);
            Err(e)
        }
    }
}

/// The turn that followed checkpoint `turn` ended: saves the tree as `<turn>.end`, so later
/// changes made outside the agent can be told apart. Nothing when there is no checkpoint.
pub fn mark_turn_end(git: &GitCli, cwd: &Path, pane: &str, turn: &str) -> Result<(), String> {
    let name = checkpoint_ref(pane, turn).ok_or("Not a checkpoint name.")?;
    let Some(repo) = open(git, cwd)? else {
        return Ok(());
    };
    if resolve(git, &repo.top, &name).is_none() {
        return Ok(());
    }
    let msg = format!("Wraithgrid turn end\n\npane: {pane}\nturn: {turn}\n");
    save_work_tree(git, &repo, &format!("{name}{END}"), &msg).map(drop)
}

fn resolve(git: &GitCli, top: &Path, rev: &str) -> Option<String> {
    git.run(&["rev-parse", "-q", "--verify", rev], top, false)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// One checkpoint of a pane, with its turn's end when saved.
#[derive(Debug, Clone)]
struct Entry {
    turn: String,
    commit: String,
    time: i64,
    end: Option<String>,
}

/// `u-9` before `u-10`: ids end in a counter.
fn turn_order(a: &str, b: &str) -> Ordering {
    let num = |s: &str| {
        s.rsplit('-')
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .map(|n| (s[..s.len() - n.to_string().len()].to_string(), n))
    };
    match (num(a), num(b)) {
        (Some((pa, na)), Some((pb, nb))) if pa == pb => na.cmp(&nb),
        _ => a.cmp(b),
    }
}

/// The pane's checkpoints, oldest first.
fn list(git: &GitCli, top: &Path, pane: &str) -> Result<Vec<Entry>, String> {
    let out = git
        .run(
            &[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(creatordate:unix)",
                &format!("{CHECKPOINT_NS}/{pane}"),
            ],
            top,
            false,
        )
        .map_err(git_err)?;
    let prefix = format!("{CHECKPOINT_NS}/{pane}/");
    let mut starts = Vec::new();
    let mut ends = std::collections::HashMap::new();
    for line in out.lines() {
        let mut f = line.split('\0');
        let (Some(name), Some(commit), Some(time)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let Some(key) = name.strip_prefix(&prefix) else {
            continue;
        };
        if let Some(turn) = key.strip_suffix(END) {
            ends.insert(turn.to_string(), commit.to_string());
        } else if is_checkpoint_key(key) {
            starts.push(Entry {
                turn: key.to_string(),
                commit: commit.to_string(),
                time: time.trim().parse().unwrap_or(0),
                end: None,
            });
        }
    }
    for e in &mut starts {
        e.end = ends.remove(&e.turn);
    }
    starts.sort_by(|a, b| {
        a.time
            .cmp(&b.time)
            .then_with(|| turn_order(&a.turn, &b.turn))
    });
    Ok(starts)
}

/// Deletes the pane's oldest checkpoints beyond `keep`; returns how many went.
fn prune(git: &GitCli, top: &Path, pane: &str, keep: usize) -> Result<usize, String> {
    let all = list(git, top, pane)?;
    let extra = all.len().saturating_sub(keep);
    for e in &all[..extra] {
        let name = format!("{CHECKPOINT_NS}/{pane}/{}", e.turn);
        delete_ref(git, top, &format!("{name}{END}"));
        delete_ref(git, top, &name);
    }
    Ok(extra)
}

/// Keeps a pane's newest `keep` checkpoints in the repo `cwd` is in.
pub fn prune_checkpoints(
    git: &GitCli,
    cwd: &Path,
    pane: &str,
    keep: usize,
) -> Result<usize, String> {
    if !is_checkpoint_key(pane) {
        return Err("Not a checkpoint name.".into());
    }
    match open(git, cwd)? {
        Some(repo) => prune(git, &repo.top, pane, keep),
        None => Ok(0),
    }
}

/// One of our refs: `<CHECKPOINT_NS>/<pane>/<turn>[.end]` or `<UNDO_NS>/<pane>`, nothing else.
fn is_our_ref(name: &str) -> bool {
    if let Some(pane) = name.strip_prefix(UNDO_NS).and_then(|r| r.strip_prefix('/')) {
        return is_checkpoint_key(pane);
    }
    name.strip_prefix(CHECKPOINT_NS)
        .and_then(|r| r.strip_prefix('/'))
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(pane, turn)| {
            is_checkpoint_key(pane) && is_checkpoint_key(turn.strip_suffix(END).unwrap_or(turn))
        })
}

/// Deletes every chat's checkpoints and undo refs made before `before` (Unix seconds) in the
/// repo `cwd` is in (settings, `checkpointKeepDays`); returns how many refs went. Only refs of
/// ours, each only while it still points at the old commit.
pub fn prune_checkpoints_before(git: &GitCli, cwd: &Path, before: i64) -> Result<usize, String> {
    let Some(repo) = open(git, cwd)? else {
        return Ok(0);
    };
    let out = git
        .run(
            &[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(creatordate:unix)",
                CHECKPOINT_NS,
                UNDO_NS,
            ],
            &repo.top,
            false,
        )
        .map_err(git_err)?;
    let mut gone = 0;
    for line in out.lines() {
        let mut f = line.split('\0');
        let (Some(name), Some(commit), Some(time)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        // A date git could not give is never old.
        if !is_our_ref(name) || time.trim().parse::<i64>().map_or(true, |t| t >= before) {
            continue;
        }
        if git
            .run(&["update-ref", "-d", name, commit], &repo.top, false)
            .is_ok()
        {
            gone += 1;
        }
    }
    Ok(gone)
}

/// The chat was deleted: all its checkpoints and its undo ref go.
pub fn delete_checkpoints(git: &GitCli, cwd: &Path, pane: &str) -> Result<usize, String> {
    if !is_checkpoint_key(pane) {
        return Err("Not a checkpoint name.".into());
    }
    let Some(repo) = open(git, cwd)? else {
        return Ok(0);
    };
    let out = git
        .run(
            &[
                "for-each-ref",
                "--format=%(refname)",
                &format!("{CHECKPOINT_NS}/{pane}"),
                &format!("{UNDO_NS}/{pane}"),
            ],
            &repo.top,
            false,
        )
        .map_err(git_err)?;
    let names: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for name in &names {
        delete_ref(git, &repo.top, name);
    }
    Ok(names.len())
}

/// One changed path between two trees: (status letter, path). Submodules are left out.
fn diff_trees(
    git: &GitCli,
    top: &Path,
    from: &str,
    to: &str,
) -> Result<Vec<(char, String)>, String> {
    let out = git
        .run(
            &[
                "diff-tree",
                "-r",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                from,
                to,
            ],
            top,
            true,
        )
        .map_err(git_err)?;
    let mut parts = out.split('\0');
    let mut changes = Vec::new();
    while let Some(meta) = parts.next() {
        let meta = meta.trim_start_matches('\n');
        if meta.is_empty() {
            continue;
        }
        let Some(path) = parts.next() else { break };
        // `:old_mode new_mode old_sha new_sha status`
        let f: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        if f.len() < 5 {
            continue;
        }
        if f[0] == "160000" || f[1] == "160000" {
            continue;
        }
        let status = f[4].chars().next().unwrap_or('M');
        changes.push((status, path.to_string()));
    }
    Ok(changes)
}

fn tree_of(git: &GitCli, top: &Path, commit: &str) -> Result<String, String> {
    resolve(git, top, &format!("{commit}^{{tree}}"))
        .ok_or_else(|| t!("Checkpoint is damaged").into())
}

/// The path git gave, inside `top`, or None for anything that could leave it.
fn inside(top: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    (!rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_))))
        .then(|| top.join(p))
}

/// What rewinding to `turn` changes, from `now` (the work tree's tree) to `target`.
fn file_changes(changes: &[(char, String)]) -> Vec<RewindFile> {
    changes
        .iter()
        .map(|(status, path)| RewindFile {
            path: path.clone(),
            change: match status {
                'A' => FileChange::Add,
                'D' => FileChange::Delete,
                _ => FileChange::Modify,
            },
        })
        .collect()
}

struct Target {
    repo: Repo,
    entries: Vec<Entry>,
    at: usize,
}

fn find(git: &GitCli, cwd: &Path, pane: &str, turn: &str) -> Result<Target, Unavailable> {
    if checkpoint_ref(pane, turn).is_none() {
        return Err(Unavailable::Missing);
    }
    let repo = open(git, cwd)?.ok_or(Unavailable::NotGit)?;
    let entries = list(git, &repo.top, pane)?;
    let at = entries
        .iter()
        .position(|e| e.turn == turn)
        .ok_or(Unavailable::Missing)?;
    Ok(Target { repo, entries, at })
}

/// Paths changed between each turn's end and what came next (the next checkpoint, or now),
/// from the target turn on: what the agent did not do.
fn outside_changes(git: &GitCli, t: &Target, now_tree: &str) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    let entries = &t.entries[t.at..];
    for (i, e) in entries.iter().enumerate() {
        let Some(end) = &e.end else { continue };
        let next = match entries.get(i + 1) {
            Some(n) => tree_of(git, &t.repo.top, &n.commit)?,
            None => now_tree.to_string(),
        };
        let end_tree = tree_of(git, &t.repo.top, end)?;
        out.extend(
            diff_trees(git, &t.repo.top, &end_tree, &next)?
                .into_iter()
                .map(|(_, p)| p),
        );
    }
    Ok(out)
}

/// What a rewind to the checkpoint before `turn` would change, and what to warn about.
pub fn rewind_preview(
    git: &GitCli,
    cwd: &Path,
    pane: &str,
    turn: &str,
) -> Result<RewindPlan, Unavailable> {
    let t = find(git, cwd, pane, turn)?;
    let entry = &t.entries[t.at];
    let (now_tree, _) = tree_of_work_tree(git, &t.repo)?;
    let target_tree = tree_of(git, &t.repo.top, &entry.commit)?;
    let files = file_changes(&diff_trees(git, &t.repo.top, &now_tree, &target_tree)?);
    let outside = outside_changes(git, &t, &now_tree)?;
    let outside = files
        .iter()
        .filter(|f| outside.contains(&f.path))
        .map(|f| f.path.clone())
        .collect();
    let parent = resolve(git, &t.repo.top, &format!("{}^1", entry.commit));
    Ok(RewindPlan {
        files,
        outside,
        head_moved: parent != head(git, &t.repo.top),
        at: entry.time,
    })
}

/// Removes a file (or symlink) git listed, then the folders it leaves empty, up to `top`.
fn remove_path(top: &Path, rel: &str) -> Result<(), String> {
    let Some(path) = inside(top, rel) else {
        return Err(t!(
            "Refused a path outside the repository: {rel}",
            rel = rel
        ));
    };
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_dir() => return Ok(()),
        Ok(_) => fs::remove_file(&path)
            .map_err(|e| t!("Could not delete {rel}: {e}", rel = rel, e = e))?,
        Err(_) => return Ok(()),
    }
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == top || !d.starts_with(top) || fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Puts the work tree back as it was at the checkpoint before `turn`: changed and deleted
/// files are written back, files made since are deleted. Branch, index and stashes stay as
/// they are; the tree from just before is kept at `refs/wraithgrid/undo/<pane>`.
pub fn rewind_files(
    git: &GitCli,
    cwd: &Path,
    pane: &str,
    turn: &str,
) -> Result<Vec<RewindFile>, Unavailable> {
    let t = find(git, cwd, pane, turn)?;
    let top = t.repo.top.clone();
    let target = &t.entries[t.at].commit;
    let (now_tree, _) = tree_of_work_tree(git, &t.repo)?;
    let undo = commit_tree(
        git,
        &top,
        &now_tree,
        &format!("Wraithgrid: before rewinding to {turn}\n\npane: {pane}\n"),
    )?;
    set_ref(git, &top, &format!("{UNDO_NS}/{pane}"), &undo)?;
    let target_tree = tree_of(git, &top, target)?;
    let changes = diff_trees(git, &top, &now_tree, &target_tree)?;

    // Deletions first: a file may give way to a folder of the same name, or the reverse.
    for (status, path) in &changes {
        if *status == 'D' || *status == 'T' {
            remove_path(&top, path)?;
        }
    }
    let writes: Vec<&str> = changes
        .iter()
        .filter(|(s, _)| *s != 'D')
        .map(|(_, p)| p.as_str())
        .collect();
    if !writes.is_empty() {
        for p in &writes {
            if inside(&top, p).is_none() {
                return Err(Unavailable::Failed(t!(
                    "Refused a path outside the repository: {p}",
                    p = p
                )));
            }
        }
        let tmp = TempIndex::new(&t.repo, false)?;
        let g = tmp.git(git);
        g.run(&["read-tree", &target_tree], &top, true)
            .map_err(git_err)?;
        for chunk in writes.chunks(PATHS_PER_CALL) {
            let mut args = vec!["checkout-index", "-f", "--"];
            args.extend(chunk.iter().copied());
            g.run(&args, &top, true).map_err(git_err)?;
        }
    }
    Ok(file_changes(&changes))
}

/// What the pane's latest turn changed, for the Changes panel's Last turn: its checkpoint
/// against its end, or against the work tree as it is now while the turn runs (no end yet).
/// Read-only: the work tree is read through a temporary index, refs are only listed.
pub fn turn_diff(
    git: &GitCli,
    cwd: &Path,
    pane: &str,
    ignore_whitespace: bool,
) -> Result<SourceDiff, Unavailable> {
    if !is_checkpoint_key(pane) {
        return Err(Unavailable::Missing);
    }
    let repo = open(git, cwd)?.ok_or(Unavailable::NotGit)?;
    let entries = list(git, &repo.top, pane)?;
    let last = entries.last().ok_or(Unavailable::Missing)?;
    let (to, live) = match &last.end {
        Some(end) => (end.clone(), false),
        None => (tree_of_work_tree(git, &repo)?.0, true),
    };
    let mut args = vec!["diff"];
    args.extend(diff_args(ignore_whitespace));
    args.extend([last.commit.as_str(), to.as_str(), "--"]);
    let (patch, truncated) = read_patch(git, &args, &repo.top).map_err(git_err)?;
    Ok(SourceDiff {
        patch,
        truncated,
        base: last.turn.clone(),
        live,
        at: Some(last.time),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_ids() {
        assert_eq!(
            checkpoint_ref("p-1", "u-3").as_deref(),
            Some("refs/wraithgrid/checkpoints/p-1/u-3")
        );
        for bad in ["", "a/b", "..", "u.end", "a b", "x:y", &"x".repeat(65)] {
            assert_eq!(checkpoint_ref("p", bad), None, "{bad}");
            assert_eq!(checkpoint_ref(bad, "u-1"), None, "{bad}");
        }
    }

    #[test]
    fn only_our_own_refs_are_ours() {
        for ok in [
            "refs/wraithgrid/checkpoints/p-1/u-3",
            "refs/wraithgrid/checkpoints/p-1/u-3.end",
            "refs/wraithgrid/undo/p-1",
        ] {
            assert!(is_our_ref(ok), "{ok}");
        }
        for no in [
            "refs/heads/main",
            "refs/tags/v1",
            "refs/wraithgrid/checkpoints",
            "refs/wraithgrid/checkpoints/p-1",
            "refs/wraithgrid/checkpoints/p-1/u-3/x",
            "refs/wraithgrid/checkpointsx/p-1/u-3",
            "refs/wraithgrid/undo/p-1/x",
            "refs/wraithgrid/other/p-1",
        ] {
            assert!(!is_our_ref(no), "{no}");
        }
    }

    #[test]
    fn turns_sort_by_their_counter() {
        assert_eq!(turn_order("u-9", "u-10"), Ordering::Less);
        assert_eq!(turn_order("u-10", "u-10"), Ordering::Equal);
        assert_eq!(turn_order("a", "b"), Ordering::Less);
    }

    #[test]
    fn paths_must_stay_inside_the_repo() {
        let top = Path::new("/r");
        assert_eq!(inside(top, "a/b.txt"), Some(PathBuf::from("/r/a/b.txt")));
        for bad in ["../x", "/etc/passwd", "a/../../x", "./a", ""] {
            assert!(inside(top, bad).is_none(), "{bad}");
        }
    }
}
