//! A coordinated team's branches (#282): what a worker's `team/…` branch has that the project's
//! branch doesn't, and merging it once the user confirmed that. Nothing else merges them.

use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use crate::git::{commit_all, current_branch, is_own_worktree, parse_status, STATUS_ARGS};
use crate::race::merge_into;
use crate::runner::{GitError, GitRunner};

/// What merging a branch would bring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamWork {
    /// The project folder's branch, which it goes into.
    pub into: String,
    pub commits: usize,
    /// Files its agent left uncommitted: they are committed on its branch first.
    pub changed: usize,
}

fn team_branch(branch: &str) -> Result<(), String> {
    match branch.starts_with("team/") && wraithgrid_core::git_url::valid_branch_name(branch) {
        true => Ok(()),
        false => Err(t!("Not a team branch.").into()),
    }
}

/// The worktree of ours that has `branch` checked out, from `git worktree list --porcelain`.
fn worktree_on(list: &str, branch: &str) -> Option<PathBuf> {
    let head = format!("branch refs/heads/{branch}");
    list.split("\n\n")
        .find(|w| w.lines().any(|l| l == head))
        .and_then(|w| w.lines().find_map(|l| l.strip_prefix("worktree ")))
        .map(PathBuf::from)
}

fn look(
    run: &dyn GitRunner,
    project: &Path,
    branch: &str,
) -> Result<(TeamWork, Option<PathBuf>), String> {
    team_branch(branch)?;
    let into = current_branch(run, project)
        .map_err(|e| e.first_line())?
        .ok_or(t!("The project folder has no branch checked out."))?;
    if into == branch {
        return Err(t!(
            "The project folder is on {branch} itself.",
            branch = branch
        ));
    }
    let read = || -> Result<(usize, usize, Option<PathBuf>), GitError> {
        let range = format!("HEAD..refs/heads/{branch}");
        let count = run.run(&["rev-list", "--count", &range, "--"], project, false)?;
        let list = run.run(&["worktree", "list", "--porcelain"], project, false)?;
        let dir = worktree_on(&list, branch).filter(|d| is_own_worktree(d));
        let changed = match &dir {
            Some(d) => parse_status(&run.run(&STATUS_ARGS, d, false)?).changed,
            None => 0,
        };
        Ok((count.trim().parse().unwrap_or(0), changed, dir))
    };
    let (commits, changed, dir) = read().map_err(|e| e.first_line())?;
    let work = TeamWork {
        into,
        commits,
        changed,
    };
    Ok((work, dir))
}

/// What there is to merge, for the user to decide on.
pub fn team_work(run: &dyn GitRunner, project: &Path, branch: &str) -> Result<TeamWork, String> {
    look(run, project, branch).map(|(w, _)| w)
}

/// Merges `branch` into the project folder's branch, which must still be `into`, as the user
/// saw it. A conflict is undone.
pub fn merge_team_branch(
    run: &dyn GitRunner,
    project: &Path,
    branch: &str,
    into: &str,
) -> Result<String, String> {
    let (work, dir) = look(run, project, branch)?;
    if work.into != into {
        return Err(t!(
            "The project folder is on {work} now, not {into}.",
            work = work.into,
            into = into
        ));
    }
    if work.commits == 0 && work.changed == 0 {
        return Err(t!(
            "{branch} has nothing that {into} doesn't.",
            branch = branch,
            into = into
        ));
    }
    if let Some(dir) = dir.filter(|_| work.changed > 0) {
        commit_all(run, &dir, &format!("Work on {branch}"))?;
    }
    merge_into(run, project, branch, into)?;
    Ok(format!("Merged into {into}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_team_branches_and_nothing_that_looks_like_an_option() {
        let run = |_: &[&str], _: &Path, _: bool| -> Result<String, GitError> { panic!("git ran") };
        for bad in [
            "main", "--force", "team/", "team/..", "race/x-1", "team/a b",
        ] {
            assert!(team_work(&run, Path::new("/x"), bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_the_worktree_of_a_branch() {
        let list = "worktree /p\nHEAD a\nbranch refs/heads/main\n\n\
                    worktree /w/team-b 1\nHEAD b\nbranch refs/heads/team/b\n\n\
                    worktree /w/x\nHEAD c\ndetached\n";
        assert_eq!(worktree_on(list, "team/b"), Some("/w/team-b 1".into()));
        assert_eq!(worktree_on(list, "team"), None);
    }
}
