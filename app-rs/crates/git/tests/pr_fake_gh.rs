//! Pull requests end to end with real git and a fake `gh` (a shell script that records its
//! argv and prints a link): the form's draft, the push of a branch without an upstream, and
//! `gh pr create`'s arguments. No network: the GitHub remote pushes to a local bare repo
//! (`pushInsteadOf`), so `remote get-url` still says github.com.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::{NamedTempFile, TempDir};
use wraithgrid_git::*;

const FAKE_GH: &str = r#"#!/bin/sh
case "$1" in
  auth) [ -e "$FAKE_GH_DIR/signed-out" ] && { echo "You are not logged into any GitHub hosts." >&2; exit 1; }
        echo "Logged in to github.com account t (keyring)" >&2; exit 0 ;;
  pr) printf '%s\0' "$@" > "$FAKE_GH_DIR/args"
      [ -e "$FAKE_GH_DIR/exists" ] && {
        echo 'a pull request for branch "feat/x" into branch "main" already exists:' >&2
        echo "https://github.com/acme/app/pull/3" >&2; exit 1; }
      echo "https://github.com/acme/app/pull/7" ;;
  *) exit 2 ;;
esac
"#;

struct World {
    git: GitCli,
    gh: GitCli,
    dir: PathBuf,
    bare: PathBuf,
    ghdir: PathBuf,
    _keep: (TempDir, NamedTempFile),
}

fn run(git: &GitCli, args: &[&str], cwd: &Path) -> String {
    git.run(args, cwd, true)
        .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
}

fn world() -> World {
    let tmp = TempDir::new().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let config = NamedTempFile::new().unwrap();
    let mut env: Vec<(String, String)> = [
        ("GIT_AUTHOR_NAME", "t"),
        ("GIT_AUTHOR_EMAIL", "t@t"),
        ("GIT_COMMITTER_NAME", "t"),
        ("GIT_COMMITTER_EMAIL", "t@t"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    env.push((
        "GIT_CONFIG_GLOBAL".into(),
        config.path().to_string_lossy().into_owned(),
    ));
    let git = GitCli {
        timeout: Duration::from_secs(30),
        slow_timeout: Duration::from_secs(60),
        env,
        ..GitCli::default()
    };

    let ghdir = root.join("gh");
    fs::create_dir(&ghdir).unwrap();
    let script = ghdir.join("gh");
    fs::write(&script, FAKE_GH).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    // The app's own gh runner, with the fake first on its PATH.
    let path = format!(
        "{}:{}",
        ghdir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut gh = gh_cli(Some(path));
    gh.env
        .push(("FAKE_GH_DIR".into(), ghdir.to_string_lossy().into_owned()));

    let dir = root.join("app");
    let bare = root.join("remote.git");
    fs::create_dir(&dir).unwrap();
    run(
        &git,
        &["init", "-q", "--bare", &bare.to_string_lossy()],
        &root,
    );
    run(&git, &["init", "-q", "-b", "main"], &dir);
    let url = "https://github.com/acme/app.git";
    run(&git, &["remote", "add", "origin", url], &dir);
    let key = format!("url.{}.pushInsteadOf", bare.display());
    run(&git, &["config", &key, url], &dir);
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    run(&git, &["add", "."], &dir);
    run(&git, &["commit", "-qm", "init"], &dir);
    run(&git, &["push", "-q", "-u", "origin", "main"], &dir);
    run(&git, &["remote", "set-head", "origin", "main"], &dir);
    run(&git, &["switch", "-q", "-c", "feat/x"], &dir);
    for (f, msg) in [("b.txt", "feat: b"), ("c.txt", "fix: c")] {
        fs::write(dir.join(f), "x\n").unwrap();
        run(&git, &["add", "."], &dir);
        run(&git, &["commit", "-qm", msg], &dir);
    }
    World {
        git,
        gh,
        dir,
        bare,
        ghdir,
        _keep: (tmp, config),
    }
}

#[test]
fn drafts_pushes_and_creates_through_gh() {
    let w = world();
    let d = pr_draft(&w.git, &w.gh, &w.dir).unwrap();
    assert_eq!(
        d,
        PrDraft {
            gh: GhState::Ready,
            branch: "feat/x".into(),
            base: "main".into(),
            bases: vec!["main".into()],
            title: "fix: c".into(),
            body: "- feat: b\n- fix: c".into(),
        }
    );

    let req = PrRequest {
        title: "Fix c".into(),
        body: "- feat: b\n- fix: c".into(),
        base: "main".into(),
        draft: true,
    };
    let made = create_pull_request(&w.git, &w.gh, &w.dir, &req).unwrap();
    assert_eq!(made.url, "https://github.com/acme/app/pull/7");
    assert!(!made.existed);
    // The branch had no upstream: it was pushed first.
    assert_eq!(
        run(&w.git, &["log", "-1", "--format=%s", "feat/x"], &w.bare).trim(),
        "fix: c"
    );
    let args = fs::read_to_string(w.ghdir.join("args")).unwrap();
    let args: Vec<&str> = args.trim_end_matches('\0').split('\0').collect();
    assert_eq!(
        args,
        [
            "pr",
            "create",
            "--title=Fix c",
            "--body=- feat: b\n- fix: c",
            "--base=main",
            "--draft"
        ]
    );

    fs::write(w.ghdir.join("exists"), "").unwrap();
    let again = create_pull_request(&w.git, &w.gh, &w.dir, &req).unwrap();
    assert_eq!(
        again,
        PrCreated {
            url: "https://github.com/acme/app/pull/3".into(),
            existed: true
        }
    );
}

#[test]
fn falls_back_when_gh_is_signed_out_or_missing() {
    let w = world();
    fs::write(w.ghdir.join("signed-out"), "").unwrap();
    assert_eq!(
        pr_draft(&w.git, &w.gh, &w.dir).unwrap().gh,
        GhState::SignedOut
    );
    let missing = GitCli {
        program: w.ghdir.join("no-such-gh").to_string_lossy().into_owned(),
        ..w.gh.clone()
    };
    assert_eq!(
        pr_draft(&w.git, &missing, &w.dir).unwrap().gh,
        GhState::Missing
    );
}
