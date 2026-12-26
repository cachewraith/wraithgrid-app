//! Worktree cleanup (Settings → Git and worktrees → Remove idle worktrees): a worktree
//! Wraithgrid made, whose chats are all closed or settled, goes once nothing in it can be lost
//! and git has not touched it for the chosen days. The app picks the candidates from its chats;
//! everything that could lose work is checked again here, with git, and any doubt keeps it:
//!
//! - only a linked worktree marked as ours, strictly inside the worktree folder (never the main
//!   checkout, never a folder elsewhere);
//! - no uncommitted or untracked file (ignored ones go, as with `git worktree remove`);
//! - no commit only here: HEAD must be on another branch or a remote-tracking branch;
//! - its index, HEAD and HEAD log untouched for the idle time.
//!
//! The removal itself is `git worktree remove` without `--force` (git refuses dirty or locked
//! ones too); the branch and its commits stay.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use wraithgrid_i18n::t;

use crate::git::{
    check_worktree, current_branch, is_own_worktree, remove_worktree, worktree_git_dir,
};
use crate::runner::GitRunner;

/// The newest change git made to the worktree's own files (ms), or None when unreadable.
fn last_git_touch(dir: &Path) -> Option<i64> {
    let git_dir = worktree_git_dir(dir)?;
    ["index", "HEAD", "logs/HEAD"]
        .iter()
        .filter_map(|f| std::fs::metadata(git_dir.join(f)).ok()?.modified().ok())
        .filter_map(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .max()
}

/// Now, ms since the epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Why the cleanup keeps `dir`, or None when it may be removed. `root`: the worktree folder;
/// `idle_ms`: how long git must not have touched it.
pub fn cleanup_keep_reason(
    run: &dyn GitRunner,
    dir: &Path,
    root: &Path,
    idle_ms: i64,
    now: i64,
) -> Option<String> {
    let real = |p: &Path| dunce_like(p);
    let (Some(dir), Some(root)) = (real(dir), real(root)) else {
        return Some(t!("not there").into());
    };
    if dir == root || !dir.starts_with(&root) {
        return Some(t!("outside the worktree folder").into());
    }
    if !is_own_worktree(&dir) {
        return Some(t!("not made by Wraithgrid").into());
    }
    let check = match check_worktree(run, &dir) {
        Ok(c) => c,
        Err(e) => return Some(e),
    };
    // Everything git shows, untracked files one by one, whatever the user's config says.
    match run.run(
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        &dir,
        false,
    ) {
        Ok(out) if out.trim().is_empty() && check.changed == 0 => {}
        Ok(_) => return Some(t!("uncommitted or untracked changes").into()),
        Err(e) => return Some(e.first_line()),
    }
    // HEAD's commits must be on some other ref: another branch, or one pushed to a remote.
    let own = match current_branch(run, &dir) {
        Ok(b) => b.map(|b| format!("refs/heads/{b}")),
        Err(e) => return Some(e.first_line()),
    };
    match run.run(
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            "HEAD",
            "refs/heads",
            "refs/remotes",
        ],
        &dir,
        false,
    ) {
        Ok(out) => {
            let elsewhere = out
                .lines()
                .map(str::trim)
                .any(|r| !r.is_empty() && Some(r) != own.as_deref() && !r.ends_with("/HEAD"));
            if !elsewhere {
                return Some(t!("commits not pushed or on another branch").into());
            }
        }
        Err(e) => return Some(e.first_line()),
    }
    match last_git_touch(&dir) {
        Some(t) if now - t >= idle_ms => None,
        Some(_) => Some(t!("used recently").into()),
        None => Some(t!("not readable").into()),
    }
}

/// The path with links resolved (plain `C:\` on Windows, as git wants), or None when missing.
fn dunce_like(p: &Path) -> Option<std::path::PathBuf> {
    let real = std::fs::canonicalize(p).ok()?;
    #[cfg(windows)]
    {
        let s = real.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if !rest.starts_with("UNC\\") {
                return Some(std::path::PathBuf::from(rest));
            }
        }
    }
    Some(real)
}

/// Removes `dir` when [`cleanup_keep_reason`] finds nothing to keep it for. Ok: removed.
pub fn cleanup_worktree(
    run: &dyn GitRunner,
    dir: &Path,
    root: &Path,
    idle_ms: i64,
    now: i64,
) -> Result<(), String> {
    if let Some(why) = cleanup_keep_reason(run, dir, root, idle_ms, now) {
        return Err(why);
    }
    let real = dunce_like(dir).ok_or(t!("not there"))?;
    remove_worktree(run, &real, false).map(|_| ())
}
