//! The Changes panel's other sources against real temp repositories: Last turn (a checkpoint
//! against its end, or the work tree while the turn runs) and Branch (the work tree against
//! the merge-base with the remote's default branch); on Unix also the pull request and issues
//! through a fake `gh` that records its argv. Real git with an empty global config, no network.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::{NamedTempFile, TempDir};
use wraithgrid_git::*;

struct World {
    git: GitCli,
    root: PathBuf,
    dir: PathBuf,
    _keep: (TempDir, NamedTempFile),
}

fn run(git: &GitCli, args: &[&str], cwd: &Path) -> String {
    git.run(args, cwd, true)
        .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
}

/// A repo `app` on `main` with one commit, pushed to a bare `remote.git` as origin.
fn world() -> World {
    let tmp = TempDir::new().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let config = NamedTempFile::new().unwrap();
    let env: Vec<(String, String)> = [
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
    let git = GitCli {
        timeout: Duration::from_secs(30),
        slow_timeout: Duration::from_secs(60),
        env,
        ..GitCli::default()
    };
    let dir = root.join("app");
    let bare = root.join("remote.git");
    fs::create_dir(&dir).unwrap();
    run(
        &git,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &bare.to_string_lossy(),
        ],
        &root,
    );
    run(&git, &["init", "-q", "-b", "main"], &dir);
    run(
        &git,
        &["remote", "add", "origin", &bare.to_string_lossy()],
        &dir,
    );
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    run(&git, &["add", "."], &dir);
    run(&git, &["commit", "-qm", "init"], &dir);
    run(&git, &["push", "-q", "-u", "origin", "main"], &dir);
    World {
        git,
        root,
        dir,
        _keep: (tmp, config),
    }
}

fn files(patch: &str) -> Vec<String> {
    parse_patch(patch).into_iter().map(|f| f.path).collect()
}

#[test]
fn branch_diff_is_committed_and_uncommitted_work_since_the_default_branch() {
    let w = world();
    run(&w.git, &["switch", "-q", "-c", "feat/x"], &w.dir);
    fs::write(w.dir.join("b.txt"), "b\n").unwrap();
    run(&w.git, &["add", "."], &w.dir);
    run(&w.git, &["commit", "-qm", "b"], &w.dir);
    fs::write(w.dir.join("a.txt"), "one\ntwo\n").unwrap();
    // main moves on after the branch left it: not part of this branch's changes.
    let other = w.root.join("other");
    run(
        &w.git,
        &[
            "clone",
            "-q",
            &w.root.join("remote.git").to_string_lossy(),
            &other.to_string_lossy(),
        ],
        &w.root,
    );
    fs::write(other.join("c.txt"), "c\n").unwrap();
    run(&w.git, &["add", "."], &other);
    run(&w.git, &["commit", "-qm", "c"], &other);
    run(&w.git, &["push", "-q"], &other);
    run(&w.git, &["fetch", "-q"], &w.dir);

    let d = branch_diff(&w.git, &w.dir, false).unwrap();
    assert_eq!(d.base, "origin/main");
    assert!(d.live && !d.truncated && d.at.is_none());
    assert_eq!(files(&d.patch), ["a.txt", "b.txt"]);
}

#[test]
fn branch_diff_says_why_it_cannot_compare() {
    let w = world();
    run(&w.git, &["remote", "remove", "origin"], &w.dir);
    assert!(branch_diff(&w.git, &w.dir, false)
        .unwrap_err()
        .contains("no remote"));
    let lone = w.root.join("lone");
    fs::create_dir(&lone).unwrap();
    run(&w.git, &["init", "-q", "-b", "main"], &lone);
    run(
        &w.git,
        &["remote", "add", "origin", "https://example.invalid/x.git"],
        &lone,
    );
    assert!(branch_diff(&w.git, &lone, false)
        .unwrap_err()
        .contains("Fetch it first"));
}

#[test]
fn turn_diff_is_the_latest_turn_against_its_end_or_the_work_tree() {
    let w = world();
    assert!(matches!(
        turn_diff(&w.git, &w.dir, "p-1", false),
        Err(Unavailable::Missing)
    ));
    // Turn 1: the agent edits a.txt and adds n.txt; the turn ends.
    snapshot(&w.git, &w.dir, "p-1", "u-1").unwrap();
    fs::write(w.dir.join("a.txt"), "one\nturn one\n").unwrap();
    fs::write(w.dir.join("n.txt"), "new\n").unwrap();
    mark_turn_end(&w.git, &w.dir, "p-1", "u-1").unwrap();
    // Edited by hand after the turn ended: not the turn's change.
    fs::write(w.dir.join("h.txt"), "by hand\n").unwrap();
    let d = turn_diff(&w.git, &w.dir, "p-1", false).unwrap();
    assert_eq!((d.base.as_str(), d.live), ("u-1", false));
    assert!(d.at.is_some());
    assert_eq!(files(&d.patch), ["a.txt", "n.txt"]);

    // Turn 2 is running: its diff is against the work tree as it is now.
    snapshot(&w.git, &w.dir, "p-1", "u-2").unwrap();
    fs::remove_file(w.dir.join("n.txt")).unwrap();
    let d = turn_diff(&w.git, &w.dir, "p-1", false).unwrap();
    assert_eq!((d.base.as_str(), d.live), ("u-2", true));
    let parsed = parse_patch(&d.patch);
    assert_eq!(parsed.len(), 1);
    assert_eq!(
        (parsed[0].path.as_str(), parsed[0].status),
        ("n.txt", DiffStatus::Deleted)
    );
    // Reading it changed nothing: the index still has no h.txt.
    assert_eq!(run(&w.git, &["ls-files", "h.txt"], &w.dir).trim(), "");
    // Another pane's turns are its own.
    assert!(matches!(
        turn_diff(&w.git, &w.dir, "p-2", false),
        Err(Unavailable::Missing)
    ));
    let not_git = w.root.join("plain");
    fs::create_dir(&not_git).unwrap();
    assert!(matches!(
        turn_diff(&w.git, &not_git, "p-1", false),
        Err(Unavailable::NotGit)
    ));
}

#[cfg(unix)]
mod gh {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const FAKE_GH: &str = r#"#!/bin/sh
printf '%s\0' "$@" > "$FAKE_GH_DIR/args"
case "$1" in
  auth) [ -e "$FAKE_GH_DIR/signed-out" ] && { echo "You are not logged into any GitHub hosts." >&2; exit 1; }
        exit 0 ;;
  pr) [ -e "$FAKE_GH_DIR/no-pr" ] && { echo 'no pull requests found for branch "feat/x"' >&2; exit 1; }
      echo '{"number":9,"title":"Feat","body":"Body","state":"OPEN","isDraft":false,"url":"https://github.com/acme/app/pull/9","headRefName":"feat/x","baseRefName":"main","reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","name":"ci","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://github.com/acme/app/actions/runs/1"}],"reviews":[],"comments":[],"mergeable":"MERGEABLE"}' ;;
  issue) if [ "$2" = list ]; then
           echo '[{"number":3,"title":"Bug","labels":[{"name":"bug"}],"author":{"login":"ann"},"updatedAt":"2026-12-01T00:00:00Z","url":"https://github.com/acme/app/issues/3"}]'
         else
           echo '{"number":3,"title":"Bug","body":"It breaks","author":{"login":"ann"},"labels":[],"comments":[{"author":{"login":"bo"},"body":"+1","createdAt":"2026-12-02T00:00:00Z"}],"url":"https://github.com/acme/app/issues/3"}'
         fi ;;
  *) exit 2 ;;
esac
"#;

    fn args(dir: &Path) -> Vec<String> {
        fs::read_to_string(dir.join("args"))
            .unwrap()
            .trim_end_matches('\0')
            .split('\0')
            .map(String::from)
            .collect()
    }

    #[test]
    fn pull_request_and_issues_through_a_fake_gh() {
        let w = world();
        run(
            &w.git,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/acme/app.git",
            ],
            &w.dir,
        );
        run(&w.git, &["switch", "-q", "-c", "feat/x"], &w.dir);
        let ghdir = w.root.join("gh");
        fs::create_dir(&ghdir).unwrap();
        let script = ghdir.join("gh");
        fs::write(&script, FAKE_GH).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            ghdir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut gh = gh_cli(Some(path));
        gh.env
            .push(("FAKE_GH_DIR".into(), ghdir.to_string_lossy().into_owned()));

        let r = pr_view(&w.git, &gh, &w.dir).unwrap();
        assert_eq!(r.gh, GhState::Ready);
        let pr = r.pr.unwrap();
        assert_eq!((pr.number, pr.state), (9, PrState::Open));
        assert_eq!(pr.checks[0].state, CheckState::Pass);
        let a = args(&ghdir);
        assert_eq!(&a[..3], ["pr", "view", "--repo=acme/app"]);
        assert_eq!(&a[a.len() - 2..], ["--", "feat/x"]);

        fs::write(ghdir.join("no-pr"), "").unwrap();
        assert_eq!(pr_view(&w.git, &gh, &w.dir).unwrap().pr, None);

        let list = issue_list(&w.git, &gh, &w.dir, false, false).unwrap();
        assert_eq!(list.issues[0].title, "Bug");
        assert!(args(&ghdir).contains(&"--state=open".to_string()));
        let one = issue_view(&w.git, &gh, &w.dir, 3).unwrap();
        assert_eq!(one.comments[0].body, "+1");
        assert_eq!(&args(&ghdir)[..3], ["issue", "view", "3"]);

        fs::write(ghdir.join("signed-out"), "").unwrap();
        assert_eq!(
            issue_list(&w.git, &gh, &w.dir, false, false).unwrap().gh,
            GhState::SignedOut
        );
        assert!(issue_view(&w.git, &gh, &w.dir, 3).is_err());
    }
}
