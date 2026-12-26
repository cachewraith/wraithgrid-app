//! A race (#168): one prompt to several agents, each on its own worktree branch `race/…` from
//! the same commit; then what each wrote, compared with the base or with each other, and the
//! one kept merged (or cherry-picked) into the branch it started from. Port of the race part of
//! `src/main/git.ts`.
//!
//! A runner's work is read as a tree written from a throwaway index (`snapshot_tree`), so
//! uncommitted and new files count and the runner's own index is never touched.

use std::path::Path;
use wraithgrid_i18n::{t, tn};

use serde::{Deserialize, Serialize};

use crate::git::{
    check_worktree, commit_all, current_branch, remove_worktree, valid_commit_id, DIFF_MAX_BYTES,
};
use crate::runner::{GitError, GitRunner};

/// One file's lines added and removed (`-1` both for a binary file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffStat {
    pub path: String,
    pub added: i64,
    pub removed: i64,
}

/// What changed from one tree to another: per-file counts, and the patch when asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaceDiff {
    pub files: Vec<DiffStat>,
    pub patch: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeepHow {
    Merge,
    CherryPick,
}

/// The folder's branch (None when detached) and its HEAD commit: where a race starts from.
pub fn head_commit(run: &dyn GitRunner, cwd: &Path) -> Result<(Option<String>, String), String> {
    let read = || -> Result<(Option<String>, String), GitError> {
        let sha = run.run(&["rev-parse", "HEAD"], cwd, false)?;
        Ok((current_branch(run, cwd)?, sha.trim().to_string()))
    };
    match read() {
        Ok((b, sha)) if valid_commit_id(&sha) => Ok((b, sha)),
        Ok(_) => Err(t!("This folder has no commit to start from yet.").into()),
        Err(e) => Err(e.first_line()),
    }
}

/// The worktree's files as they are now (committed, changed and new, minus ignored ones) as a
/// tree id. `indexed` is git with `GIT_INDEX_FILE` set to `index_file`, a throwaway copy of the
/// worktree's own index, so `add -A` never stages anything for real.
pub fn snapshot_tree(
    run: &dyn GitRunner,
    indexed: &dyn GitRunner,
    dir: &Path,
    index_file: &Path,
) -> Result<String, String> {
    let snap = || -> Result<String, GitError> {
        let real = run.run(
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            dir,
            false,
        )?;
        // A copy keeps the stat info: only changed files are read again.
        if std::fs::copy(real.trim(), index_file).is_err() {
            indexed.run(&["read-tree", "HEAD"], dir, false)?;
        }
        indexed.run(&["add", "-A"], dir, true)?;
        Ok(indexed.run(&["write-tree"], dir, false)?.trim().to_string())
    };
    let tree = snap().map_err(|e| e.first_line())?;
    if valid_commit_id(&tree) {
        Ok(tree)
    } else {
        Err(t!("Could not read the worktree.").into())
    }
}

/// `git diff --numstat` lines: `added<TAB>removed<TAB>path` (`-` counts for binary files).
pub fn parse_numstat(out: &str) -> Vec<DiffStat> {
    out.split('\n')
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let (a, r, p) = (it.next()?, it.next()?, it.next()?);
            let n = |s: &str| s.parse::<i64>().unwrap_or(-1);
            Some(DiffStat {
                path: p.to_string(),
                added: n(a),
                removed: n(r),
            })
        })
        .collect()
}

/// From one commit or tree to another (both ids), read in `cwd` (any checkout of the repo).
pub fn compare_trees(
    run: &dyn GitRunner,
    cwd: &Path,
    from: &str,
    to: &str,
    with_patch: bool,
) -> Result<RaceDiff, String> {
    if !valid_commit_id(from) || !valid_commit_id(to) {
        return Err(t!("Not a commit to compare.").into());
    }
    let stat = run
        .run(
            &[
                "diff",
                "--numstat",
                "--no-renames",
                "--no-ext-diff",
                from,
                to,
            ],
            cwd,
            false,
        )
        .map_err(|e| e.first_line())?;
    let mut d = RaceDiff {
        files: parse_numstat(&stat),
        ..RaceDiff::default()
    };
    if with_patch {
        let (patch, over) = match run.run(
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-renames",
                from,
                to,
            ],
            cwd,
            false,
        ) {
            Ok(p) => (p, false),
            Err(e) if e.overflowed => (e.stdout, true),
            Err(e) => return Err(e.first_line()),
        };
        d.truncated = over || patch.len() > DIFF_MAX_BYTES;
        d.patch = Some(if d.truncated {
            crate::git::cut(&patch, DIFF_MAX_BYTES).to_string()
        } else {
            patch
        });
    }
    Ok(d)
}

fn race_branch(run: &dyn GitRunner, dir: &Path) -> Result<String, String> {
    match current_branch(run, dir).map_err(|e| e.first_line())? {
        Some(b) if b.starts_with("race/") => Ok(b),
        _ => Err(t!("Not a race branch.").into()),
    }
}

/// Keeps a runner's work: commits what it left uncommitted (as `message`) on its branch, then
/// merges that branch (or cherry-picks its commits since `base`) into `target`, the folder the
/// race started from, which must still be on `branch`. A conflict is undone, nothing half-done
/// is left behind.
pub fn keep_runner(
    run: &dyn GitRunner,
    winner: &Path,
    target: &Path,
    branch: &str,
    base: &str,
    how: KeepHow,
    message: &str,
) -> Result<String, String> {
    if !valid_commit_id(base) {
        return Err(t!("Not a commit to start from.").into());
    }
    let race = race_branch(run, winner)?;
    let check = check_worktree(run, winner)?;
    match current_branch(run, target).map_err(|e| e.first_line())? {
        Some(b) if b == branch => {}
        Some(b) => {
            return Err(t!(
                "{target} is on {b} now: switch it back to {branch} first.",
                target = target.display(),
                b = b,
                branch = branch
            ))
        }
        None => {
            return Err(t!(
                "{target} has no branch checked out.",
                target = target.display()
            ))
        }
    }
    if check.changed > 0 {
        commit_all(run, winner, message)?;
    }
    let range = format!("{base}..{race}");
    let count = run
        .run(&["rev-list", "--count", &range], target, false)
        .map_err(|e| e.first_line())?;
    let n: usize = count.trim().parse().unwrap_or(0);
    if n == 0 {
        return Err(t!(
            "{race} has nothing to keep: no changes since the race began.",
            race = race
        ));
    }
    let commits = tn!(n, "{n} commit", "{n} commits");
    match how {
        KeepHow::Merge => {
            merge_into(run, target, &race, branch)?;
            Ok(t!(
                "Merged {race} into {branch} ({commits})",
                race = race,
                branch = branch,
                commits = commits
            ))
        }
        KeepHow::CherryPick => {
            if let Err(e) = run.run(&["cherry-pick", &range], target, true) {
                let _ = run.run(&["cherry-pick", "--abort"], target, false);
                return Err(t!(
                    "Could not cherry-pick {race} onto {branch} ({why}); nothing was changed.",
                    race = race,
                    branch = branch,
                    why = e.first_line()
                ));
            }
            Ok(t!(
                "Cherry-picked {commits} of {race} onto {branch}",
                commits = commits,
                race = race,
                branch = branch
            ))
        }
    }
}

/// Merges branch `from` into `into`, checked out in `target`; a conflict is undone.
pub(crate) fn merge_into(
    run: &dyn GitRunner,
    target: &Path,
    from: &str,
    into: &str,
) -> Result<(), String> {
    // git refuses, and the abort below would throw away what the user resolved so far.
    let theirs = ["rev-parse", "--verify", "--quiet", "MERGE_HEAD"];
    if run.run(&theirs, target, false).is_ok() {
        return Err(t!(
            "A merge is not finished in the project folder. Commit or abort it, then merge {from}.",
            from = from
        ));
    }
    let msg = format!("Merge {from}");
    let args = ["merge", "--no-ff", "--no-edit", "-m", &msg, from];
    if let Err(e) = run.run(&args, target, true) {
        let _ = run.run(&["merge", "--abort"], target, false);
        return Err(t!(
            "Could not merge {from} into {into} ({why}); nothing was changed.",
            from = from,
            into = into,
            why = e.first_line()
        ));
    }
    Ok(())
}

/// Removes a runner's worktree and deletes its `race/…` branch. Uncommitted files are only
/// thrown away with `force` (the user said so after seeing how many).
pub fn discard_runner(run: &dyn GitRunner, dir: &Path, force: bool) -> Result<String, String> {
    let race = race_branch(run, dir)?;
    let check = check_worktree(run, dir)?;
    remove_worktree(run, dir, force)?;
    run.run(&["branch", "-D", &race], &check.main_root, false)
        .map_err(|e| e.first_line())?;
    Ok(format!("Deleted {race}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_reads_text_and_binary_files() {
        let s = parse_numstat("3\t1\tsrc/a.ts\n-\t-\timg.png\n0\t2\tsp ace.txt\n");
        assert_eq!(
            s,
            [
                DiffStat {
                    path: "src/a.ts".into(),
                    added: 3,
                    removed: 1
                },
                DiffStat {
                    path: "img.png".into(),
                    added: -1,
                    removed: -1
                },
                DiffStat {
                    path: "sp ace.txt".into(),
                    added: 0,
                    removed: 2
                },
            ]
        );
        assert!(parse_numstat("").is_empty());
    }

    #[test]
    fn refuses_ids_that_are_not_commits_before_running_git() {
        let run = |_: &[&str], _: &Path, _: bool| -> Result<String, GitError> { panic!("git ran") };
        let p = Path::new("/x");
        assert!(compare_trees(&run, p, "--output=/tmp/x", "abcdef1", false).is_err());
        assert!(compare_trees(&run, p, "abcdef1", "HEAD", false).is_err());
        let e = keep_runner(&run, p, p, "main", "-x", KeepHow::Merge, "m").unwrap_err();
        assert_eq!(e, "Not a commit to start from.");
    }
}
