//! The changed files one by one, for the Changes panel: the list, a commit of only the chosen
//! ones, and one file's changes thrown away (port of the same part of `src/main/git.ts`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};

use crate::git::message_problem;
use crate::runner::{GitError, GitRunner};

/// Untracked files listed at most; past it the panel shows only these.
const UNTRACKED_MAX: usize = 500;

/// Paths go as arguments: Windows takes 32K characters of them.
const PATHS_MAX: usize = if cfg!(windows) { 24_000 } else { 200_000 };

/// A changed file, by its path from the repo's top.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitChange {
    pub path: String,
    /// Where a renamed file was.
    pub from: Option<String>,
    /// git's letter (M, A, D, R, T, U), or `?` for an untracked file.
    pub status: String,
    /// What the file on disk looked like when listed; `gone` or `dir` when it is not a file.
    pub stamp: String,
}

/// Parses `git diff --name-status -z`: the status, then a path (a rename: old, then new).
/// The stamps are still empty.
pub fn parse_name_status(out: &str) -> Vec<GitChange> {
    let mut files: Vec<GitChange> = Vec::new();
    let mut parts = out.split('\0');
    while let Some(status) = parts.next().and_then(|s| s.chars().next()) {
        let from = match status {
            'R' | 'C' => parts.next().map(String::from),
            _ => None,
        };
        let Some(path) = parts.next().filter(|p| !p.is_empty()) else {
            break;
        };
        files.push(GitChange {
            path: path.into(),
            from,
            status: status.into(),
            stamp: String::new(),
        });
    }
    // An unmerged file is listed as conflicted, then again as modified: the conflict stands.
    let conflicted: HashSet<String> = files
        .iter()
        .filter(|f| f.status == "U")
        .map(|f| f.path.clone())
        .collect();
    files.retain(|f| f.status == "U" || !conflicted.contains(&f.path));
    files
}

/// What a file on disk looks like now; a discard goes ahead only if it still does.
fn file_stamp(file: &Path) -> String {
    let Ok(meta) = std::fs::symlink_metadata(file) else {
        return "gone".into();
    };
    if meta.is_dir() {
        return "dir".into();
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        format!("{}.{}", meta.ctime(), meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let changed = "";
    format!("{}-{modified}-{changed}", meta.len())
}

pub(crate) struct Listed {
    pub(crate) root: PathBuf,
    /// No commit yet.
    pub(crate) unborn: bool,
    pub(crate) changes: Vec<GitChange>,
}

/// Every changed file of the repo (whole repo, wherever the pane's folder is in it).
pub(crate) fn list_changes(run: &dyn GitRunner, cwd: &Path) -> Result<Listed, GitError> {
    let top = run.run(&["rev-parse", "--show-toplevel"], cwd, false)?;
    let top = top.strip_suffix('\n').unwrap_or(&top);
    let root = PathBuf::from(top.strip_suffix('\r').unwrap_or(top));
    let (out, unborn) = match run.run(&["diff", "HEAD", "--name-status", "-z", "-M"], cwd, false) {
        Ok(out) => (out, false),
        Err(e) => {
            let head = ["rev-parse", "--verify", "-q", "HEAD"];
            if run.run(&head, cwd, false).is_ok() {
                return Err(e);
            }
            // No commits yet: there is no HEAD to compare against.
            let index = ["diff", "--name-status", "-z", "-M"];
            (run.run(&index, cwd, false)?, true)
        }
    };
    let others = run.run(
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "--full-name",
            "-z",
            "--",
            ":/",
        ],
        cwd,
        false,
    )?;
    let mut changes = parse_name_status(&out);
    changes.extend(
        others
            .split('\0')
            .filter(|p| !p.is_empty())
            .take(UNTRACKED_MAX)
            .map(|p| GitChange {
                path: p.into(),
                from: None,
                status: "?".into(),
                stamp: String::new(),
            }),
    );
    for c in &mut changes {
        c.stamp = file_stamp(&root.join(&c.path));
    }
    Ok(Listed {
        root,
        unborn,
        changes,
    })
}

/// Exactly this path from the repo's top: no globs. Not `--literal-pathspecs`, which hooks
/// inherit.
pub(crate) fn literal(path: &str) -> String {
    format!(":(top,literal){}", path.strip_suffix('/').unwrap_or(path))
}

fn with_paths<'a>(args: &[&'a str], paths: &'a [String]) -> Vec<&'a str> {
    args.iter()
        .copied()
        .chain(paths.iter().map(String::as_str))
        .collect()
}

/// Commits only the chosen files, as they are on disk; every other file keeps its staged and
/// unstaged state. A path must be one git lists as changed, so nothing outside the repo and no
/// option reaches git.
pub fn commit_files(
    run: &dyn GitRunner,
    cwd: &Path,
    message: &str,
    files: &[String],
) -> Result<String, String> {
    let msg = message.trim();
    if let Some(problem) = message_problem(msg) {
        return Err(problem.into());
    }
    if files.is_empty() {
        return Err(t!("Choose a file to commit first.").into());
    }
    let changes = list_changes(run, cwd).map_err(|e| e.first_line())?.changes;
    if let Some(gone) = files
        .iter()
        .find(|f| !changes.iter().any(|c| c.path == **f))
    {
        return Err(t!("{gone} has no changes any more.", gone = gone));
    }
    let picked: HashSet<&String> = files.iter().collect();
    let chosen: Vec<&GitChange> = changes
        .iter()
        .filter(|c| picked.contains(&c.path))
        .collect();
    let paths: Vec<String> = chosen
        .iter()
        .flat_map(|c| c.from.iter().chain([&c.path]))
        .map(|p| literal(p))
        .collect();
    if paths.iter().map(|p| p.len() + 3).sum::<usize>() > PATHS_MAX {
        return Err(t!("Too many files to choose at once. Commit all, or in two parts.").into());
    }
    // commit --only takes files git knows: new ones are only named to it, not staged.
    let added: Vec<String> = chosen
        .iter()
        .filter(|c| c.status == "?")
        .map(|c| literal(&c.path))
        .collect();
    let commit = || -> Result<String, GitError> {
        if !added.is_empty() {
            let add = with_paths(&["add", "--intent-to-add", "--"], &added);
            run.run(&add, cwd, false)?;
        }
        let only = with_paths(&["commit", "--only", "-m", msg, "--"], &paths);
        run.run(&only, cwd, true)?;
        let hash = run.run(&["rev-parse", "--short", "HEAD"], cwd, false)?;
        Ok(format!("Committed {}", hash.trim()))
    };
    commit().map_err(|e| {
        // Refused (a hook, a merge): the new files go back to untracked.
        if !added.is_empty() {
            let back = ["reset", "-q", "--"];
            let _ = run.run(&with_paths(&back, &added), cwd, false);
        }
        e.first_line()
    })
}

/// No symlink (or file) on the way to `rel` under `root`, and no way out of it.
pub(crate) fn plain_path(root: &Path, rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    if Path::new(rel).is_absolute()
        || parts
            .iter()
            .any(|p| matches!(*p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
    {
        return false;
    }
    let mut dir = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        dir.push(part);
        match std::fs::symlink_metadata(&dir) {
            Err(_) => return true,
            Ok(m) if !m.is_dir() => return false,
            Ok(_) => {}
        }
    }
    true
}

/// Throws away one file's changes: a tracked file goes back to the last commit (a new or renamed
/// one leaves its new place), an untracked one is deleted. `stamp` is what the panel listed; a
/// file changed since, or one whose discard would overwrite something not shown, is left alone.
pub fn discard_file(
    run: &dyn GitRunner,
    cwd: &Path,
    file: &str,
    stamp: &str,
) -> Result<String, String> {
    let l = list_changes(run, cwd).map_err(|e| e.first_line())?;
    let Some(c) = l.changes.iter().find(|c| c.path == file) else {
        return Err(t!("{file} has no changes any more.", file = file));
    };
    if !plain_path(&l.root, &c.path) || c.from.as_ref().is_some_and(|f| !plain_path(&l.root, f)) {
        return Err(t!(
            "{file} is not a plain file of this repository.",
            file = file
        ));
    }
    if c.stamp == "dir" {
        return Err(t!("{file} is a folder.", file = file));
    }
    if c.stamp != stamp {
        return Err(t!(
            "{file} changed just now. Look at it again first.",
            file = file
        ));
    }
    if c.status == "?" {
        return std::fs::remove_file(l.root.join(&c.path))
            .map(|()| format!("Deleted {file}"))
            .map_err(|e| t!("Could not delete {file}: {e}", file = file, e = e));
    }
    // A file in conflict is listed as modified too, by some gits.
    let unmerged = run
        .run(&["ls-files", "-u", "--", &literal(&c.path)], cwd, false)
        .map_err(|e| e.first_line())?;
    if c.status == "U" || !unmerged.is_empty() {
        return Err(t!("{file} is in conflict: resolve it first.", file = file));
    }
    if l.unborn && c.status == "A" {
        return Err(t!("There is no commit to go back to yet.").into());
    }
    // git would write over a file that is on disk where the old one goes back to.
    let back = if c.status == "D" {
        Some(&c.path)
    } else {
        c.from.as_ref()
    };
    if let Some(back) = back.filter(|b| file_stamp(&l.root.join(b)) != "gone") {
        return Err(t!(
            "{file} is on disk again: move it away first.",
            file = back
        ));
    }
    let spec: Vec<String> = [Some(&c.path), c.from.as_ref()]
        .into_iter()
        .flatten()
        .map(|p| literal(p))
        .collect();
    let restore: &[&str] = if l.unborn {
        &["restore", "--worktree", "--"]
    } else {
        &["restore", "--source=HEAD", "--staged", "--worktree", "--"]
    };
    run.run(&with_paths(restore, &spec), cwd, true)
        .map(|_| format!("Discarded {file}"))
        .map_err(|e| e.first_line())
}
