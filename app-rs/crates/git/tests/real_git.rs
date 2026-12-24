//! The git functions against real repositories (port of the real-git suites in
//! `tests/unit/git.test.ts`): worktrees, commit/push/pull, branches and history, through
//! `GitCli` with an empty global config so the user's own config can't change results.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::{NamedTempFile, TempDir};
use wraithgrid_git::*;

/// A real git with a fixed identity and an empty global config. Not /dev/null for the config:
/// on Windows that is `\\.\nul`, which git refuses to open. Timeouts are long: these spawn
/// many git processes and Windows runners can be slow (see docs/CONTEXT.md).
struct Git {
    cli: GitCli,
    _config: NamedTempFile,
}

impl Git {
    fn new() -> Self {
        let config = NamedTempFile::new().unwrap();
        let env = [
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@t"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@t"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([(
            "GIT_CONFIG_GLOBAL".to_string(),
            config.path().to_string_lossy().into_owned(),
        )])
        .collect();
        let cli = GitCli {
            timeout: Duration::from_secs(30),
            slow_timeout: Duration::from_secs(60),
            env,
            ..GitCli::default()
        };
        Self {
            cli,
            _config: config,
        }
    }

    /// Runs git for the test's own setup; a failure fails the test.
    fn run(&self, args: &[&str], cwd: &Path) -> String {
        self.cli
            .run(args, cwd, true)
            .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
    }
}

/// A temp folder by its real path (macOS /var → /private/var), as git prints it. dunce keeps
/// Windows paths plain (C:\…): git cannot use the \\?\ form std's canonicalize returns.
fn temp() -> (TempDir, PathBuf) {
    let t = TempDir::new().unwrap();
    let p = dunce::canonicalize(t.path()).unwrap();
    (t, p)
}

fn name(p: &Path) -> &std::ffi::OsStr {
    p.file_name().unwrap()
}

/// A repo on `main` with one commit of a.txt, and an empty folder for worktrees.
struct Repo {
    git: Git,
    dir: PathBuf,
    wt: PathBuf,
    _tmp: (TempDir, TempDir),
}

fn repo() -> Repo {
    let git = Git::new();
    let (t1, dir) = temp();
    let (t2, wt) = temp();
    git.run(&["init", "-q", "-b", "main"], &dir);
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    git.run(&["add", "."], &dir);
    git.run(&["commit", "-qm", "init"], &dir);
    Repo {
        git,
        dir,
        wt,
        _tmp: (t1, t2),
    }
}

fn listed(changes: &[GitChange]) -> Vec<String> {
    changes
        .iter()
        .map(|c| format!("{} {}", c.status, c.path))
        .collect()
}

#[test]
fn reads_status_and_diff_and_adds_a_worktree_on_a_new_branch() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    fs::write(dir.join("a.txt"), "two\n").unwrap();
    fs::write(dir.join("new.txt"), "n\n").unwrap();
    assert_eq!(
        git_status(run, dir),
        GitStatus {
            repo: true,
            branch: Some("main".into()),
            ahead: 0,
            behind: 0,
            changed: 2
        }
    );
    let d = git_diff(run, dir, false).unwrap();
    assert_eq!(listed(&d.changes), ["M a.txt", "? new.txt"]);
    let files = parse_patch(&d.patch);
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].path.as_str(), files[0].added, files[0].removed),
        ("a.txt", 1, 1)
    );

    let want = wt.join(name(dir)).join("feat-x");
    let r = add_worktree(run, dir, "feat/x", wt, false, WorktreeFrom::New);
    assert_eq!(r, Ok(want.clone()));
    assert_eq!(git_status(run, &want).branch.as_deref(), Some("feat/x"));
    // The same branch twice is git's error, passed on.
    let again = add_worktree(run, dir, "feat/x", wt, false, WorktreeFrom::New).unwrap_err();
    assert!(again.contains("already exists"), "{again}");
    // A team agent (#79) takes the same folder again, or its branch once the folder is gone.
    assert_eq!(
        add_worktree(run, dir, "feat/x", wt, true, WorktreeFrom::New),
        Ok(want.clone())
    );
    fs::remove_dir_all(&want).unwrap();
    git.run(&["worktree", "prune"], dir);
    assert_eq!(
        add_worktree(run, dir, "feat/x", wt, true, WorktreeFrom::New),
        Ok(want)
    );
}

#[test]
fn opens_an_existing_local_or_remote_branch_in_a_worktree_next_to_the_repo() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    git.run(&["branch", "feat/old"], dir);
    let old = wt.join(name(dir)).join("feat-old");
    assert_eq!(
        add_worktree(run, dir, "feat/old", wt, false, WorktreeFrom::Local),
        Ok(old.clone())
    );
    assert_eq!(git_status(run, &old).branch.as_deref(), Some("feat/old"));
    // The main checkout stays where it was.
    assert_eq!(git_status(run, dir).branch.as_deref(), Some("main"));
    // Checked out there already: said plainly, with the folder.
    let twice = add_worktree(run, dir, "feat/old", wt, false, WorktreeFrom::Local).unwrap_err();
    assert!(
        twice.starts_with("feat/old is already checked out in ") && twice.contains("feat-old."),
        "{twice}"
    );
    let main = add_worktree(run, dir, "main", wt, false, WorktreeFrom::Local).unwrap_err();
    assert!(
        main.starts_with("main is already checked out in "),
        "{main}"
    );

    // A worktree made from a worktree goes with the repo's others, not inside its folder name.
    assert_eq!(
        add_worktree(run, &old, "feat/next", wt, false, WorktreeFrom::New),
        Ok(wt.join(name(dir)).join("feat-next"))
    );

    // A remote branch nobody has locally: a new local branch tracking it.
    let bare = wt.join("remote.git");
    git.run(&["init", "-q", "--bare", &bare.to_string_lossy()], wt);
    git.run(&["remote", "add", "origin", &bare.to_string_lossy()], dir);
    git.run(&["push", "-q", "origin", "main:feat/remote"], dir);
    git.run(&["fetch", "-q", "origin"], dir);
    let rem = wt.join(name(dir)).join("feat-remote");
    assert_eq!(
        add_worktree(
            run,
            dir,
            "origin/feat/remote",
            wt,
            false,
            WorktreeFrom::Remote
        ),
        Ok(rem.clone())
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "@{u}"], &rem).trim(),
        "origin/feat/remote"
    );
    assert_eq!(
        add_worktree(run, dir, "origin/nope", wt, false, WorktreeFrom::Remote),
        Err("No branch origin/nope here any more.".into())
    );
}

#[test]
fn commits_everything_then_pushes_with_an_upstream_on_the_first_push() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    assert_eq!(
        commit_all(run, dir, "  "),
        Err("Write a commit message first.".into())
    );
    assert_eq!(
        commit_all(run, dir, &"x".repeat(COMMIT_MESSAGE_MAX + 1)),
        Err("The message is too long.".into())
    );
    assert_eq!(
        push_branch(run, dir),
        Err("This repository has no remote to push to.".into())
    );
    fs::write(dir.join("a.txt"), "two\n").unwrap();
    fs::write(dir.join("b.txt"), "b\n").unwrap();
    let c = commit_all(run, dir, "feat: two files").unwrap();
    let hash = c.strip_prefix("Committed ").unwrap();
    assert!(!hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(git_status(run, dir).changed, 0);
    assert_eq!(
        git.run(&["log", "-1", "--format=%s"], dir).trim(),
        "feat: two files"
    );

    let bare = wt.join("remote.git");
    git.run(&["init", "-q", "--bare", &bare.to_string_lossy()], wt);
    git.run(&["remote", "add", "origin", &bare.to_string_lossy()], dir);
    assert_eq!(push_branch(run, dir), Ok("Pushed main to origin".into()));
    fs::write(dir.join("c.txt"), "c\n").unwrap();
    commit_all(run, dir, "more").unwrap();
    assert_eq!(push_branch(run, dir), Ok("Pushed main".into()));
    assert_eq!(
        git.run(&["log", "-1", "--format=%s", "main"], &bare).trim(),
        "more"
    );

    // The remote is a local folder, not GitHub or GitLab.
    assert_eq!(
        pull_request_link(run, dir),
        Err("Pull requests open for GitHub and GitLab remotes only.".into())
    );
}

#[test]
fn lists_branches_newest_first_and_switches_local_remote_and_new_ones() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    let bare = wt.join("remote.git");
    git.run(&["init", "-q", "--bare", &bare.to_string_lossy()], wt);
    git.run(&["remote", "add", "origin", &bare.to_string_lossy()], dir);
    git.run(&["push", "-q", "-u", "origin", "main"], dir);
    // A branch only the remote has (pushed from another checkout).
    git.run(&["push", "-q", "origin", "main:refs/heads/theirs"], dir);
    git.run(&["fetch", "-q", "origin"], dir);
    git.run(&["branch", "-q", "older"], dir);

    let list = list_branches(run, dir).unwrap();
    assert_eq!(list.current.as_deref(), Some("main"));
    let mut local: Vec<&str> = list.local.iter().map(|b| b.name.as_str()).collect();
    local.sort();
    assert_eq!(local, ["main", "older"]);
    let main = list.local.iter().find(|b| b.name == "main").unwrap();
    assert_eq!(main.upstream.as_deref(), Some("origin/main"));
    let remote: Vec<&str> = list.remote.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(remote, ["origin/theirs"]);

    let switch = |to| switch_branch(run, dir, &to);
    assert_eq!(
        switch(SwitchTarget::Local("older".into())),
        Ok("Switched to older".into())
    );
    assert_eq!(
        switch(SwitchTarget::Remote("origin/theirs".into())),
        Ok("Switched to theirs".into())
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "@{u}"], dir).trim(),
        "origin/theirs"
    );
    assert_eq!(
        switch(SwitchTarget::Create("feat/new".into())),
        Ok("Switched to feat/new".into())
    );
    assert_eq!(
        switch(SwitchTarget::Local("feat/new".into())),
        Ok("Already on feat/new".into())
    );
}

#[test]
fn refuses_unlisted_names_bad_new_names_and_a_switch_that_would_lose_changes() {
    let Repo { git, dir, .. } = &repo();
    let run = &git.cli;
    assert_eq!(
        switch_branch(run, dir, &SwitchTarget::Local("--orphan=x".into())),
        Err("No branch --orphan=x here any more.".into())
    );
    assert_eq!(
        switch_branch(run, dir, &SwitchTarget::Create("-x".into())),
        Err("Not a valid branch name.".into())
    );
    git.run(&["switch", "-qc", "other"], dir);
    fs::write(dir.join("a.txt"), "other\n").unwrap();
    git.run(&["commit", "-qam", "other"], dir);
    git.run(&["switch", "-q", "main"], dir);
    fs::write(dir.join("a.txt"), "uncommitted\n").unwrap();
    let r = switch_branch(run, dir, &SwitchTarget::Local("other".into())).unwrap_err();
    assert!(r.contains("local changes"), "{r}");
    assert_eq!(git_status(run, dir).branch.as_deref(), Some("main"));
}

#[test]
fn removes_only_linked_worktrees_and_dirty_ones_only_when_forced() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    assert_eq!(
        check_worktree(run, dir),
        Err("Not a linked worktree.".into())
    );
    let w = add_worktree(run, dir, "feat/y", wt, false, WorktreeFrom::New).unwrap();
    assert_eq!(
        check_worktree(run, &w),
        Ok(WorktreeCheck {
            branch: Some("feat/y".into()),
            changed: 0,
            main_root: dir.clone(),
        })
    );
    fs::write(w.join("wip.txt"), "w\n").unwrap();
    let refused = remove_worktree(run, &w, false).unwrap_err();
    assert!(refused.starts_with("1 uncommitted files"), "{refused}");
    assert_eq!(
        remove_worktree(run, &w, true),
        Ok("Kept branch feat/y".into())
    );
    let list = git.run(&["worktree", "list"], dir);
    assert_eq!(list.split('\n').filter(|l| !l.is_empty()).count(), 1);
    // The branch stays.
    assert_eq!(
        git.run(&["branch", "--list", "feat/y"], dir).trim(),
        "feat/y"
    );
}

#[test]
fn a_worktree_in_a_chosen_folder_is_known_as_ours_and_the_users_own_is_not() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    let ours = add_worktree(run, dir, "feat/z", wt, false, WorktreeFrom::New).unwrap();
    assert!(is_own_worktree(&ours));
    assert!(!is_own_worktree(dir));
    let theirs = wt.join("theirs");
    git.run(
        &["worktree", "add", "-b", "own", &theirs.to_string_lossy()],
        dir,
    );
    assert!(!is_own_worktree(&theirs));
    // A folder that holds the project would put the worktree inside the checkout.
    let parent = dir.parent().unwrap();
    let e = add_worktree(run, dir, "feat/in", parent, false, WorktreeFrom::New).unwrap_err();
    assert!(e.contains("Pick another folder"), "{e}");
}

#[test]
fn the_diff_can_leave_whitespace_out() {
    let Repo { git, dir, .. } = &repo();
    fs::write(dir.join("a.txt"), "  one\n").unwrap();
    assert_ne!(git_diff(&git.cli, dir, false).unwrap().patch, "");
    assert_eq!(git_diff(&git.cli, dir, true).unwrap().patch, "");
}

#[test]
fn old_checkpoints_go_and_everything_else_stays() {
    let Repo { git, dir, .. } = &repo();
    let refs = || git.run(&["for-each-ref", "--format=%(refname)"], dir);
    let at = |secs: i64| {
        let mut old = git.cli.clone();
        old.env
            .push(("GIT_COMMITTER_DATE".into(), format!("{secs} +0000")));
        old
    };
    snapshot(&at(1_000_000_000), dir, "p-1", "u-1").unwrap();
    mark_turn_end(&at(1_000_000_000), dir, "p-1", "u-1").unwrap();
    snapshot(&at(2_000_000_000), dir, "p-1", "u-2").unwrap();
    git.run(&["update-ref", "refs/wraithgrid/other/x", "HEAD"], dir);
    git.run(&["branch", "keep"], dir);
    assert_eq!(
        prune_checkpoints_before(&git.cli, dir, 1_500_000_000),
        Ok(2)
    );
    let left = refs();
    let mut left: Vec<&str> = left.lines().collect();
    left.sort_unstable();
    assert_eq!(
        left,
        [
            "refs/heads/keep",
            "refs/heads/main",
            "refs/wraithgrid/checkpoints/p-1/u-2",
            "refs/wraithgrid/other/x"
        ]
    );
    // A folder that is no repository has none.
    let (_t, plain) = temp();
    assert_eq!(prune_checkpoints_before(&git.cli, &plain, i64::MAX), Ok(0));
}

/// A bare remote on `main`, a clone of it with one pushed commit, and a second clone.
struct Pull {
    git: Git,
    dir: PathBuf,
    other: PathBuf,
    _tmp: TempDir,
}

fn pull_repos() -> Pull {
    let git = Git::new();
    let (t, root) = temp();
    let bare = root.join("remote.git").to_string_lossy().into_owned();
    let dir = root.join("mine");
    let other = root.join("theirs");
    git.run(&["init", "-q", "--bare", "-b", "main", &bare], &root);
    git.run(&["clone", "-q", &bare, &dir.to_string_lossy()], &root);
    git.run(&["checkout", "-q", "-b", "main"], &dir);
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    commit_all(&git.cli, &dir, "first").unwrap();
    git.run(&["push", "-q", "-u", "origin", "main"], &dir);
    git.run(&["clone", "-q", &bare, &other.to_string_lossy()], &root);
    Pull {
        git,
        dir,
        other,
        _tmp: t,
    }
}

#[test]
fn says_up_to_date_pulls_new_commits_and_reports_what_git_refuses() {
    let Pull {
        git, dir, other, ..
    } = &pull_repos();
    let run = &git.cli;
    assert_eq!(pull_branch(run, dir), Ok("Up to date".into()));

    for n in ["2", "3"] {
        fs::write(other.join("a.txt"), format!("{n}\n")).unwrap();
        commit_all(run, other, &format!("theirs {n}")).unwrap();
    }
    git.run(&["push", "-q"], other);
    assert_eq!(pull_branch(run, dir), Ok("Pulled 2 commits".into()));
    assert_eq!(
        git.run(&["log", "-1", "--format=%s"], dir).trim(),
        "theirs 3"
    );

    // Ahead of the remote: up to date, with commits to push.
    fs::write(dir.join("b.txt"), "b\n").unwrap();
    commit_all(run, dir, "mine").unwrap();
    assert_eq!(
        pull_branch(run, dir),
        Ok("Up to date · 1 commit to push".into())
    );
    git.run(&["push", "-q"], dir);
    git.run(&["pull", "-q"], other);

    // A local change in the way: git's own error, nothing pulled.
    fs::write(other.join("a.txt"), "4\n").unwrap();
    commit_all(run, other, "theirs 4").unwrap();
    git.run(&["push", "-q"], other);
    fs::write(dir.join("a.txt"), "mine, not committed\n").unwrap();
    let r = pull_branch(run, dir).unwrap_err();
    assert!(
        r.contains("local changes") || r.contains("overwritten"),
        "{r}"
    );
    assert_eq!(git.run(&["log", "-1", "--format=%s"], dir).trim(), "mine");
}

#[test]
fn refuses_to_pull_without_an_upstream_or_on_a_detached_head() {
    let Pull { git, dir, .. } = &pull_repos();
    let run = &git.cli;
    git.run(&["checkout", "-q", "-b", "solo"], dir);
    assert_eq!(
        pull_branch(run, dir),
        Err("solo has no upstream branch to pull from. Push it first.".into())
    );
    git.run(&["checkout", "-q", "--detach"], dir);
    assert_eq!(
        pull_branch(run, dir),
        Err("Not on a branch (detached HEAD).".into())
    );
    assert_eq!(
        push_branch(run, dir),
        Err("Not on a branch (detached HEAD).".into())
    );
}

#[test]
fn lists_history_with_merges_and_refs_a_page_at_a_time_and_shows_a_commit() {
    let Pull { git, dir, .. } = &pull_repos();
    let run = &git.cli;
    git.run(&["checkout", "-q", "-b", "feat"], dir);
    fs::write(dir.join("f.txt"), "f\n").unwrap();
    commit_all(run, dir, "feature").unwrap();
    git.run(&["checkout", "-q", "main"], dir);
    fs::write(dir.join("m.txt"), "m\n").unwrap();
    commit_all(run, dir, "on main").unwrap();
    git.run(&["merge", "-q", "--no-ff", "-m", "Merge feat", "feat"], dir);
    git.run(&["tag", "v1"], dir);

    let log = git_log(run, dir, 0).unwrap();
    assert!(!log.more);
    let subjects: Vec<&str> = log.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, ["Merge feat", "on main", "feature", "first"]);
    assert_eq!(log.commits[0].parents.len(), 2);
    for r in ["HEAD -> main", "tag: v1"] {
        assert!(log.commits[0].refs.iter().any(|x| x == r), "{r}");
    }
    let rest = git_log(run, dir, 3).unwrap();
    let subjects: Vec<&str> = rest.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, ["first"]);

    // The graph lays the page out: the merge opens a second lane.
    let graph: Vec<GraphCommit> = log.commits.iter().map(GraphCommit::from).collect();
    let rows = layout_graph(&graph);
    assert_eq!(rows.iter().map(|r| r.width).max(), Some(2));

    let feature = log.commits.iter().find(|c| c.subject == "feature").unwrap();
    let shown = git_show(run, dir, &feature.sha).unwrap();
    let paths: Vec<String> = parse_patch(&shown.patch)
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(paths, ["f.txt"]);
    assert_eq!(git_show(run, dir, "--all"), Err("Not a commit id.".into()));
}

#[test]
fn an_empty_repository_has_no_history() {
    let git = Git::new();
    let (_t, dir) = temp();
    git.run(&["init", "-q", "-b", "main"], &dir);
    assert_eq!(git_log(&git.cli, &dir, 0), Ok(GitLog::default()));
    // No HEAD yet: the diff falls back to the unstaged one.
    fs::write(dir.join("a.txt"), "a\n").unwrap();
    let d = git_diff(&git.cli, &dir, false).unwrap();
    assert_eq!(listed(&d.changes), ["? a.txt"]);
}

#[test]
fn the_runner_keeps_what_came_first_past_its_buffer_and_reports_git_errors() {
    let git = Git::new();
    let (_t, dir) = temp();
    let small = GitCli {
        max_buffer: 10,
        ..git.cli.clone()
    };
    let e = small.run(&["--version"], &dir, false).unwrap_err();
    assert!(e.overflowed);
    assert_eq!(e.overflow_output(), Some("git versio"));
    // Not a repository (git may not look above the temp folder): git's fatal line, without
    // its prefix.
    let mut outside = git.cli.clone();
    let ceiling = dir.parent().unwrap().to_string_lossy().into_owned();
    outside
        .env
        .push(("GIT_CEILING_DIRECTORIES".into(), ceiling));
    let e = outside.run(&["status"], &dir, false).unwrap_err();
    assert!(!e.overflowed);
    assert!(e.first_line().starts_with("not a git repository"), "{e}");
    assert!(!git_status(&outside, &dir).repo);
}

#[test]
fn clones_a_repo_for_a_new_project_and_reuses_it_when_insteadof_rewrites_its_url() {
    // An https URL that git's `insteadOf` maps to a local bare repo: no network, and the
    // reuse check must read the configured URL, not the rewritten one.
    let r = repo();
    let (_t, root) = temp();
    let bare = root.join("demo.git");
    r.git
        .run(&["init", "--bare", &bare.to_string_lossy()], &root);
    r.git
        .run(&["push", &bare.to_string_lossy(), "main"], &r.dir);
    let url = "https://git.example.test/team/demo.git";
    let config = r.git._config.path();
    let bare_url = bare.to_string_lossy().replace('\\', "/");
    fs::write(
        config,
        format!("[url \"{bare_url}\"]\n\tinsteadOf = {url}\n"),
    )
    .unwrap();
    let parent = root.join("projects");
    fs::create_dir(&parent).unwrap();

    let c = clone_repo(&r.git.cli, &parent, url, Some("main")).unwrap();
    assert_eq!(c.dir, parent.join("demo"));
    assert!(!c.existing);
    assert!(c.dir.join("a.txt").exists());
    let again = clone_repo(
        &r.git.cli,
        &parent,
        "https://git.example.test/team/demo/",
        None,
    );
    assert!(again.unwrap().existing);
    let e = clone_repo(&r.git.cli, &root, url, Some("nope")).unwrap_err();
    assert_eq!(e, "Remote branch nope not found in upstream origin");
    assert!(!root.join("demo").exists());
}

/// git for one runner's throwaway index (snapshot_tree).
fn indexed(git: &Git, index: &Path) -> GitCli {
    let mut cli = git.cli.clone();
    cli.env.push((
        "GIT_INDEX_FILE".into(),
        index.to_string_lossy().into_owned(),
    ));
    cli
}

#[test]
fn a_race_starts_from_one_commit_compares_runners_and_keeps_one() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    let (branch, base) = head_commit(run, dir).unwrap();
    assert_eq!(branch.as_deref(), Some("main"));
    // main moves on after the race began: the runners still start at `base`.
    fs::write(dir.join("later.txt"), "l\n").unwrap();
    git.run(&["add", "."], dir);
    git.run(&["commit", "-qm", "later"], dir);
    let add = |b: &str| {
        add_worktree_from(run, dir, b, wt, false, WorktreeFrom::New, Some(&base)).unwrap()
    };
    let (one, two) = (add("race/fix-1"), add("race/fix-2"));
    assert!(!one.join("later.txt").exists());
    assert!(add_worktree_from(
        run,
        dir,
        "race/x",
        wt,
        false,
        WorktreeFrom::New,
        Some("HEAD~1")
    )
    .is_err());

    // Runner 1 edits a.txt and adds a new file, nothing committed; runner 2 only edits.
    fs::write(one.join("a.txt"), "one\nfrom one\n").unwrap();
    fs::write(one.join("new.txt"), "n\n").unwrap();
    fs::write(two.join("a.txt"), "two\n").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let snap = |d: &Path, n: &str| {
        let idx = tmp.path().join(n);
        snapshot_tree(run, &indexed(git, &idx), d, &idx).unwrap()
    };
    let (t1, t2) = (snap(&one, "i1"), snap(&two, "i2"));
    // Its real index is untouched: the new file is still untracked.
    assert_eq!(git_status(run, &one).changed, 2);
    assert!(git
        .run(&["diff", "--cached", "--name-only"], &one)
        .is_empty());

    let d = compare_trees(run, &one, &base, &t1, false).unwrap();
    let stat: Vec<_> = d
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.added, f.removed))
        .collect();
    assert_eq!(stat, [("a.txt", 1, 0), ("new.txt", 1, 0)]);
    assert!(d.patch.is_none());
    let vs = compare_trees(run, &one, &t2, &t1, true).unwrap();
    assert_eq!(vs.files.len(), 2);
    assert!(vs.patch.unwrap().contains("+from one"));

    // Keep runner 1: its work is committed on its branch, then merged into main.
    let r = keep_runner(
        run,
        &one,
        dir,
        "develop",
        &base,
        KeepHow::Merge,
        "Race: fix",
    )
    .unwrap_err();
    assert!(r.contains("switch it back to develop"), "{r}");
    let kept = keep_runner(run, &one, dir, "main", &base, KeepHow::Merge, "Race: fix").unwrap();
    assert_eq!(kept, "Merged race/fix-1 into main (1 commit)");
    assert_eq!(fs::read_to_string(dir.join("new.txt")).unwrap(), "n\n");
    assert!(dir.join("later.txt").exists());
    assert_eq!(git_status(run, &one).changed, 0);

    // Runner 2 has uncommitted work: not deleted until the user says so.
    let e = discard_runner(run, &two, false).unwrap_err();
    assert!(e.contains("1 uncommitted"), "{e}");
    assert_eq!(
        discard_runner(run, &two, true).unwrap(),
        "Deleted race/fix-2"
    );
    assert!(!two.exists());
    assert!(!git.run(&["branch", "--list"], dir).contains("race/fix-2"));
    // Only race branches are deleted this way.
    let other = add_worktree(run, dir, "feat/y", wt, false, WorktreeFrom::New).unwrap();
    assert_eq!(
        discard_runner(run, &other, true).unwrap_err(),
        "Not a race branch."
    );
}

#[test]
fn cherry_pick_takes_the_runners_commits_and_undoes_a_conflict() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    let (_, base) = head_commit(run, dir).unwrap();
    let one = add_worktree_from(
        run,
        dir,
        "race/c-1",
        wt,
        false,
        WorktreeFrom::New,
        Some(&base),
    )
    .unwrap();
    fs::write(one.join("b.txt"), "b\n").unwrap();
    git.run(&["add", "."], &one);
    git.run(&["commit", "-qm", "b"], &one);
    let r = keep_runner(run, &one, dir, "main", &base, KeepHow::CherryPick, "x").unwrap();
    assert_eq!(r, "Cherry-picked 1 commit of race/c-1 onto main");
    assert!(dir.join("b.txt").exists());

    // A runner whose change clashes with main's: nothing is left half-merged.
    let two = add_worktree_from(
        run,
        dir,
        "race/c-2",
        wt,
        false,
        WorktreeFrom::New,
        Some(&base),
    )
    .unwrap();
    fs::write(two.join("a.txt"), "theirs\n").unwrap();
    fs::write(dir.join("a.txt"), "ours\n").unwrap();
    git.run(&["commit", "-qam", "ours"], dir);
    let e = keep_runner(run, &two, dir, "main", &base, KeepHow::Merge, "Race: c").unwrap_err();
    assert!(e.contains("nothing was changed"), "{e}");
    assert_eq!(git_status(run, dir).changed, 0);
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "ours\n");
    // Nothing new on a runner: said so.
    let three = add_worktree_from(
        run,
        dir,
        "race/c-3",
        wt,
        false,
        WorktreeFrom::New,
        Some(&base),
    )
    .unwrap();
    let e = keep_runner(run, &three, dir, "main", &base, KeepHow::Merge, "m").unwrap_err();
    assert!(e.contains("nothing to keep"), "{e}");
}

fn status(git: &Git, dir: &Path) -> Vec<String> {
    git.run(
        &["status", "--porcelain", "-z", "--untracked-files=all"],
        dir,
    )
    .split('\0')
    .filter(|l| !l.is_empty())
    .map(String::from)
    .collect()
}

/// a.txt edited, b partly staged, c.txt → d.txt, gone.txt deleted, two new files.
fn messy() -> Repo {
    let r = repo();
    let (git, dir) = (&r.git, &r.dir);
    let write = |f: &str, text: &str| fs::write(dir.join(f), text).unwrap();
    fs::create_dir(dir.join("sub")).unwrap();
    for f in ["b.txt", "gone.txt", "sub/t[1].txt", "sub/t1.txt"] {
        write(f, "x\n");
    }
    write("c.txt", "c1\nc2\nc3\n");
    commit_all(&git.cli, dir, "base").unwrap();
    write("a.txt", "two\n");
    write("b.txt", "staged\n");
    git.run(&["add", "b.txt"], dir);
    write("b.txt", "unstaged\n");
    git.run(&["mv", "c.txt", "d.txt"], dir);
    fs::remove_file(dir.join("gone.txt")).unwrap();
    write("sub/t[1].txt", "y\n");
    write("sub/t1.txt", "y\n");
    write("n ü.txt", "new\n");
    write("other.txt", "other\n");
    r
}

fn discard(r: &Repo, file: &str) -> Result<String, String> {
    let changes = git_diff(&r.git.cli, &r.dir, false).unwrap().changes;
    let stamp = changes
        .iter()
        .find(|c| c.path == file)
        .map_or("", |c| c.stamp.as_str());
    discard_file(&r.git.cli, &r.dir.join("sub"), file, stamp)
}

#[test]
fn commits_only_the_chosen_files_and_leaves_the_others_as_they_were() {
    let r = messy();
    let (git, dir) = (&r.git, &r.dir);
    let changes = git_diff(&git.cli, dir, false).unwrap().changes;
    assert_eq!(
        listed(&changes),
        [
            "M a.txt",
            "M b.txt",
            "R d.txt",
            "D gone.txt",
            "M sub/t1.txt",
            "M sub/t[1].txt",
            "? n ü.txt",
            "? other.txt"
        ]
    );
    assert_eq!(changes[2].from.as_deref(), Some("c.txt"));
    // From a subfolder too: paths are the repo's. `t[1].txt` is a name, not a pattern.
    let files = ["d.txt", "gone.txt", "sub/t[1].txt", "n ü.txt"].map(String::from);
    let done = commit_files(&git.cli, &dir.join("sub"), "some", &files).unwrap();
    assert!(done.starts_with("Committed "), "{done}");
    let shown = git.run(
        &["show", "--name-status", "-M", "-z", "--format=", "HEAD"],
        dir,
    );
    let shown: Vec<&str> = shown.split('\0').filter(|p| !p.is_empty()).collect();
    assert_eq!(
        shown,
        [
            "R100",
            "c.txt",
            "d.txt",
            "D",
            "gone.txt",
            "A",
            "n ü.txt",
            "M",
            "sub/t[1].txt"
        ]
    );
    assert_eq!(
        status(git, dir),
        [" M a.txt", "MM b.txt", " M sub/t1.txt", "?? other.txt"]
    );
    assert_eq!(git.run(&["show", ":b.txt"], dir), "staged\n");
    assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "unstaged\n");
}

#[test]
fn refuses_paths_git_does_not_list_and_puts_new_files_back_when_a_commit_fails() {
    let r = messy();
    let (git, dir) = (&r.git, &r.dir);
    let before = status(git, dir);
    for bad in ["../x", "/etc/passwd", "--amend", ":/", ".", ".git/config"] {
        let files = ["a.txt", bad].map(String::from);
        assert_eq!(
            commit_files(&git.cli, dir, "m", &files),
            Err(format!("{bad} has no changes any more."))
        );
    }
    assert!(commit_files(&git.cli, dir, "m", &[]).is_err());
    assert!(commit_files(&git.cli, dir, " ", &["a.txt".into()]).is_err());
    let hook = dir.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let files = ["a.txt", "other.txt"].map(String::from);
    assert!(commit_files(&git.cli, dir, "m", &files).is_err());
    assert_eq!(status(git, dir), before);
}

#[test]
fn discards_one_file_of_any_kind_and_touches_nothing_else() {
    let r = messy();
    let (git, dir) = (&r.git, &r.dir);
    fs::write(dir.join("added.txt"), "a\n").unwrap();
    git.run(&["add", "added.txt"], dir);
    let kinds = [
        "a.txt",
        "b.txt",
        "d.txt",
        "gone.txt",
        "sub/t[1].txt",
        "added.txt",
    ];
    for f in kinds {
        assert_eq!(discard(&r, f), Ok(format!("Discarded {f}")));
    }
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
    assert_eq!(
        fs::read_to_string(dir.join("c.txt")).unwrap(),
        "c1\nc2\nc3\n"
    );
    assert_eq!(discard(&r, "n ü.txt"), Ok("Deleted n ü.txt".into()));
    assert_eq!(status(git, dir), [" M sub/t1.txt", "?? other.txt"]);
}

#[test]
fn discards_nothing_that_was_not_shown() {
    let r = messy();
    let (git, dir) = (&r.git, &r.dir);
    let changes = git_diff(&git.cli, dir, false).unwrap().changes;
    fs::write(dir.join("a.txt"), "six\n").unwrap();
    fs::write(dir.join("other.txt"), "more\n").unwrap();
    for f in ["a.txt", "other.txt"] {
        let stamp = &changes.iter().find(|c| c.path == f).unwrap().stamp;
        assert_eq!(
            discard_file(&git.cli, dir, f, stamp),
            Err(format!("{f} changed just now. Look at it again first."))
        );
    }
    for bad in ["../x", "/etc/passwd", "--", ".git/config", "sub", ""] {
        assert!(discard_file(&git.cli, dir, bad, "gone").is_err(), "{bad}");
    }
    // A new file where the renamed one was, or a deleted one put back, is not overwritten.
    fs::write(dir.join("c.txt"), "mine\n").unwrap();
    assert!(discard(&r, "d.txt").is_err());
    git.run(&["rm", "-q", "--cached", "a.txt"], dir);
    assert!(discard(&r, "a.txt").is_err());
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "six\n");
    assert_eq!(fs::read_to_string(dir.join("c.txt")).unwrap(), "mine\n");
}

#[test]
fn leaves_a_conflicted_file_alone() {
    let r = repo();
    let (git, dir) = (&r.git, &r.dir);
    git.run(&["checkout", "-qb", "feat"], dir);
    fs::write(dir.join("a.txt"), "feat\n").unwrap();
    commit_all(&git.cli, dir, "feat").unwrap();
    git.run(&["checkout", "-q", "main"], dir);
    fs::write(dir.join("a.txt"), "main\n").unwrap();
    commit_all(&git.cli, dir, "main").unwrap();
    assert!(git.cli.run(&["merge", "feat"], dir, true).is_err());
    let stamp = git_diff(&git.cli, dir, false).unwrap().changes[0]
        .stamp
        .clone();
    assert_eq!(
        discard_file(&git.cli, dir, "a.txt", &stamp),
        Err("a.txt is in conflict: resolve it first.".into())
    );
}

#[cfg(unix)]
#[test]
fn never_follows_a_symlink_out_of_the_repo() {
    use std::os::unix::fs::symlink;
    let r = repo();
    let (git, dir, out) = (&r.git, &r.dir, &r.wt);
    fs::write(out.join("f.txt"), "outside\n").unwrap();
    fs::create_dir(dir.join("sub")).unwrap();
    for f in ["sub/f.txt", "sub/g.txt"] {
        fs::write(dir.join(f), "in\n").unwrap();
    }
    commit_all(&git.cli, dir, "sub").unwrap();
    // An untracked link goes; what it points at stays.
    symlink(out.join("f.txt"), dir.join("link")).unwrap();
    assert!(discard(&r, "link").is_ok());
    // A tracked folder swapped for a link: its files are listed as deleted.
    fs::remove_dir_all(dir.join("sub")).unwrap();
    symlink(out, dir.join("sub")).unwrap();
    let changes = git_diff(&git.cli, dir, false).unwrap().changes;
    for f in ["sub/f.txt", "sub/g.txt"] {
        let stamp = &changes.iter().find(|c| c.path == f).unwrap().stamp;
        assert!(discard_file(&git.cli, dir, f, stamp).is_err(), "{f}");
    }
    assert_eq!(fs::read_to_string(out.join("f.txt")).unwrap(), "outside\n");
    assert!(!out.join("g.txt").exists());
}

/// `repo()` with a bare `origin` that has `main` (with origin/HEAD set, as a clone has it).
fn repo_with_origin() -> (Repo, PathBuf) {
    let r = repo();
    let bare = r.wt.join("origin.git");
    r.git.run(
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &bare.to_string_lossy(),
        ],
        &r.wt,
    );
    r.git.run(
        &["remote", "add", "origin", &bare.to_string_lossy()],
        &r.dir,
    );
    r.git.run(&["push", "-q", "-u", "origin", "main"], &r.dir);
    r.git.run(&["remote", "set-head", "origin", "main"], &r.dir);
    (r, bare)
}

const FROM_REMOTE: WorktreeOptions = WorktreeOptions {
    from_remote: true,
    submodules: Submodules::None,
};

#[test]
fn a_new_worktree_can_start_from_the_fetched_remote_default_branch_untracked() {
    let (Repo { git, dir, wt, .. }, bare) = &repo_with_origin();
    let run = &git.cli;
    // Someone else pushes to main; this folder is behind and has a local commit of its own.
    let (_t, other) = temp();
    let other = other.join("c");
    git.run(
        &[
            "clone",
            "-q",
            &bare.to_string_lossy(),
            &other.to_string_lossy(),
        ],
        wt,
    );
    fs::write(other.join("b.txt"), "theirs\n").unwrap();
    git.run(&["add", "."], &other);
    git.run(&["commit", "-qm", "theirs"], &other);
    git.run(&["push", "-q", "origin", "main"], &other);
    fs::write(dir.join("local.txt"), "mine\n").unwrap();
    git.run(&["add", "."], dir);
    git.run(&["commit", "-qm", "local only"], dir);
    let remote_tip = git.run(&["rev-parse", "main"], &other).trim().to_string();

    let w = add_worktree_with(
        run,
        dir,
        "feat/r",
        wt,
        false,
        WorktreeFrom::New,
        None,
        FROM_REMOTE,
    )
    .unwrap();
    assert_eq!(w.note, None);
    assert_eq!(git.run(&["rev-parse", "HEAD"], &w.dir).trim(), remote_tip);
    assert!(w.dir.join("b.txt").is_file() && !w.dir.join("local.txt").exists());
    // No upstream: a push makes feat/r on the remote, never main.
    assert!(run
        .run(&["rev-parse", "--abbrev-ref", "@{u}"], &w.dir, false)
        .is_err());

    // Off (the default): from HEAD, as before.
    let plain = add_worktree_with(
        run,
        dir,
        "feat/h",
        wt,
        false,
        WorktreeFrom::New,
        None,
        WorktreeOptions::default(),
    )
    .unwrap();
    assert!(plain.dir.join("local.txt").is_file());

    // Offline (the remote is gone): from HEAD, with a note saying so.
    fs::rename(bare, wt.join("moved.git")).unwrap();
    let off = add_worktree_with(
        run,
        dir,
        "feat/o",
        wt,
        false,
        WorktreeFrom::New,
        None,
        FROM_REMOTE,
    )
    .unwrap();
    assert!(off.dir.join("local.txt").is_file());
    let note = off.note.unwrap();
    assert!(
        note.starts_with("Couldn\u{2019}t fetch origin") && note.contains("this folder's commit"),
        "{note}"
    );
}

#[test]
fn without_an_origin_a_worktree_from_the_remote_starts_from_head_with_a_note() {
    let Repo { git, dir, wt, .. } = &repo();
    let w = add_worktree_with(
        &git.cli,
        dir,
        "feat/n",
        wt,
        false,
        WorktreeFrom::New,
        None,
        FROM_REMOTE,
    )
    .unwrap();
    assert!(w
        .note
        .unwrap()
        .starts_with("This repo has no origin remote"));
    assert_eq!(
        git_status(&git.cli, &w.dir).branch.as_deref(),
        Some("feat/n")
    );
}

#[test]
fn a_new_worktree_checks_out_submodules_when_asked() {
    let Repo { git, dir, wt, .. } = &repo();
    // Local submodules need the file transport, which git turns off for them by default.
    let mut cli = git.cli.clone();
    cli.env.extend(
        [
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "protocol.file.allow"),
            ("GIT_CONFIG_VALUE_0", "always"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string())),
    );
    let (_t, sub) = temp();
    git.run(&["init", "-q", "-b", "main"], &sub);
    fs::write(sub.join("s.txt"), "sub\n").unwrap();
    git.run(&["add", "."], &sub);
    git.run(&["commit", "-qm", "sub"], &sub);
    cli.run(
        &["submodule", "add", "-q", &sub.to_string_lossy(), "lib"],
        dir,
        true,
    )
    .unwrap();
    git.run(&["commit", "-qm", "add lib"], dir);

    let opts = |submodules| WorktreeOptions {
        from_remote: false,
        submodules,
    };
    let none = add_worktree_with(
        &cli,
        dir,
        "feat/s0",
        wt,
        false,
        WorktreeFrom::New,
        None,
        opts(Submodules::None),
    )
    .unwrap();
    assert!(!none.dir.join("lib/s.txt").exists());
    let top = add_worktree_with(
        &cli,
        dir,
        "feat/s1",
        wt,
        false,
        WorktreeFrom::New,
        None,
        opts(Submodules::Top),
    )
    .unwrap();
    assert_eq!(top.note, None);
    assert!(top.dir.join("lib/s.txt").is_file());
    let rec = add_worktree_with(
        &cli,
        dir,
        "feat/s2",
        wt,
        false,
        WorktreeFrom::New,
        None,
        opts(Submodules::Recursive),
    )
    .unwrap();
    assert!(rec.dir.join("lib/s.txt").is_file());
    // A submodule that can't be fetched: the worktree is still made, with a note.
    fs::remove_dir_all(&sub).unwrap();
    let bad = add_worktree_with(
        &cli,
        dir,
        "feat/s3",
        wt,
        false,
        WorktreeFrom::New,
        None,
        opts(Submodules::Top),
    )
    .unwrap();
    assert!(bad.dir.join(".git").exists());
    assert!(bad
        .note
        .unwrap()
        .starts_with("Submodules weren\u{2019}t checked out"));
    assert_eq!(Submodules::parse("recursive"), Submodules::Recursive);
    assert_eq!(Submodules::parse("bogus"), Submodules::None);
}

#[test]
fn cleanup_removes_only_idle_clean_worktrees_with_nothing_only_there() {
    let (Repo { git, dir, wt, .. }, _bare) = &repo_with_origin();
    let run = &git.cli;
    // Long after everything here: only the "used recently" case reads the real clock.
    let now = now_ms() + 10 * 86_400_000;
    let add = |b: &str| add_worktree(run, dir, b, wt, false, WorktreeFrom::New).unwrap();
    let commit = |w: &Path, f: &str| {
        fs::write(w.join(f), "x\n").unwrap();
        git.run(&["add", "."], w);
        git.run(&["commit", "-qm", f], w);
    };

    // Nothing of its own: removed, the branch stays.
    let fresh = add("wt/fresh");
    assert_eq!(cleanup_keep_reason(run, &fresh, wt, 0, now), None);
    assert_eq!(cleanup_worktree(run, &fresh, wt, 0, now), Ok(()));
    assert!(!fresh.exists());
    assert_eq!(
        git.run(&["branch", "--list", "wt/fresh"], dir).trim(),
        "wt/fresh"
    );

    // A changed file, an untracked one, a commit only here: kept.
    let dirty = add("wt/dirty");
    fs::write(dirty.join("a.txt"), "changed\n").unwrap();
    let untracked = add("wt/untracked");
    fs::write(untracked.join("new.txt"), "n\n").unwrap();
    let ahead = add("wt/ahead");
    commit(&ahead, "c.txt");
    for (w, why) in [
        (&dirty, "uncommitted or untracked changes"),
        (&untracked, "uncommitted or untracked changes"),
        (&ahead, "commits not pushed or on another branch"),
    ] {
        assert_eq!(
            cleanup_keep_reason(run, w, wt, 0, now).as_deref(),
            Some(why)
        );
        assert!(cleanup_worktree(run, w, wt, 0, now).is_err());
        assert!(w.join(".git").exists(), "{w:?} must stay");
    }

    // Pushed: removable.
    let pushed = add("wt/pushed");
    commit(&pushed, "p.txt");
    git.run(&["push", "-q", "origin", "wt/pushed"], &pushed);
    assert_eq!(cleanup_keep_reason(run, &pushed, wt, 0, now), None);

    // Used recently: kept until the idle time has passed.
    assert_eq!(
        cleanup_keep_reason(run, &pushed, wt, 3_600_000, now_ms()).as_deref(),
        Some("used recently")
    );

    // The main checkout, a worktree outside the folder, the folder itself: never.
    assert!(cleanup_keep_reason(run, dir, wt, 0, now).is_some());
    assert!(cleanup_keep_reason(run, dir, dir.parent().unwrap(), 0, now).is_some());
    let elsewhere = wt.join(name(dir)).join("wt-pushed");
    assert_eq!(
        cleanup_keep_reason(run, &elsewhere, &wt.join("other"), 0, now).as_deref(),
        Some("not there")
    );
    let (_t2, other_root) = temp();
    assert_eq!(
        cleanup_keep_reason(run, &elsewhere, &other_root, 0, now).as_deref(),
        Some("outside the worktree folder")
    );
    assert_eq!(
        cleanup_keep_reason(run, wt, wt, 0, now).as_deref(),
        Some("outside the worktree folder")
    );

    // The user's own worktree inside the folder: not ours, kept.
    let theirs = wt.join("theirs");
    git.run(
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "own",
            &theirs.to_string_lossy(),
        ],
        dir,
    );
    assert_eq!(
        cleanup_keep_reason(run, &theirs, wt, 0, now).as_deref(),
        Some("not made by Wraithgrid")
    );
    assert!(cleanup_worktree(run, &theirs, wt, 0, now).is_err());
    assert!(theirs.join(".git").exists());

    assert_eq!(cleanup_worktree(run, &pushed, wt, 0, now), Ok(()));
    assert!(!pushed.exists());
}

#[test]
fn a_team_branch_is_merged_with_what_its_agent_left_uncommitted() {
    let Repo { git, dir, wt, .. } = &repo();
    let run = &git.cli;
    let one = add_worktree(run, dir, "team/one", wt, true, WorktreeFrom::New).unwrap();
    assert_eq!(team_work(run, dir, "team/one").unwrap().commits, 0);
    let e = merge_team_branch(run, dir, "team/one", "main").unwrap_err();
    assert_eq!(e, "team/one has nothing that main doesn't.");
    fs::write(one.join("one.txt"), "1\n").unwrap();
    commit_all(run, &one, "one").unwrap();
    fs::write(one.join("left.txt"), "left\n").unwrap();
    let work = team_work(run, dir, "team/one").unwrap();
    assert_eq!(
        (work.into.as_str(), work.commits, work.changed),
        ("main", 1, 1)
    );
    // The user saw another branch than the folder is on now.
    let e = merge_team_branch(run, dir, "team/one", "develop").unwrap_err();
    assert_eq!(e, "The project folder is on main now, not develop.");
    let done = merge_team_branch(run, dir, "team/one", "main").unwrap();
    assert_eq!(done, "Merged into main");
    assert!(dir.join("one.txt").exists() && dir.join("left.txt").exists());

    // A conflict leaves the project as it was.
    fs::write(one.join("one.txt"), "theirs\n").unwrap();
    fs::write(dir.join("one.txt"), "ours\n").unwrap();
    commit_all(run, dir, "ours").unwrap();
    let e = merge_team_branch(run, dir, "team/one", "main").unwrap_err();
    assert!(e.contains("nothing was changed"), "{e}");
    assert_eq!(git_status(run, dir).changed, 0);
    assert_eq!(fs::read_to_string(dir.join("one.txt")).unwrap(), "ours\n");
    // So does a merge the user is still at: what they resolved stays.
    assert!(run.run(&["merge", "team/one"], dir, false).is_err());
    fs::write(dir.join("one.txt"), "resolved\n").unwrap();
    run.run(&["add", "one.txt"], dir, false).unwrap();
    let e = merge_team_branch(run, dir, "team/one", "main").unwrap_err();
    assert!(e.starts_with("A merge is not finished"), "{e}");
    assert_eq!(
        fs::read_to_string(dir.join("one.txt")).unwrap(),
        "resolved\n"
    );
    run.run(&["merge", "--abort"], dir, false).unwrap();
    // Its worktree gone, the branch's commits can still be merged.
    fs::write(dir.join("one.txt"), "theirs\n").unwrap();
    commit_all(run, dir, "as theirs").unwrap();
    remove_worktree(run, &one, true).unwrap();
    assert_eq!(team_work(run, dir, "team/one").unwrap().changed, 0);
    merge_team_branch(run, dir, "team/one", "main").unwrap();
}
