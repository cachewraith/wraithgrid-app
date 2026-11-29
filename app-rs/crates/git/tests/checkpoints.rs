//! Checkpoints and rewinds (#170) against real temp repositories: untracked, deleted and
//! binary files come back byte for byte; the branch, index and stash list are never touched;
//! refs are pruned, deleted with the chat and never pushed. Real git with an empty global
//! config (as tests/real_git.rs), so the user's own config can't change results.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::{NamedTempFile, TempDir};
use wraithgrid_git::checkpoint::{CHECKPOINT_NS, UNDO_NS};
use wraithgrid_git::*;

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

    fn run(&self, args: &[&str], cwd: &Path) -> String {
        self.cli
            .run(args, cwd, true)
            .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
    }
}

fn temp() -> (TempDir, PathBuf) {
    let t = TempDir::new().unwrap();
    let p = dunce::canonicalize(t.path()).unwrap();
    (t, p)
}

/// Every byte value, a NUL and a CR LF: what a text filter would mangle.
fn binary(seed: u8) -> Vec<u8> {
    let mut b: Vec<u8> = (0..=255u8).map(|x| x.wrapping_add(seed)).collect();
    b.extend_from_slice(b"\r\n\0\r\n");
    b
}

struct Repo {
    git: Git,
    dir: PathBuf,
    _tmp: TempDir,
}

impl Repo {
    fn write(&self, rel: &str, data: &[u8]) {
        let p = self.dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        fs::read(self.dir.join(rel)).ok()
    }
    fn git(&self, args: &[&str]) -> String {
        self.git.run(args, &self.dir)
    }
    fn index_bytes(&self) -> Vec<u8> {
        fs::read(self.dir.join(".git/index")).unwrap()
    }
    /// What the user would notice changing: HEAD, branch, index file, stashes, branches.
    fn user_state(&self) -> (String, String, Vec<u8>, String, String) {
        (
            self.git(&["rev-parse", "HEAD"]),
            self.git(&["symbolic-ref", "HEAD"]),
            self.index_bytes(),
            self.git(&["stash", "list"]),
            self.git(&["for-each-ref", "refs/heads", "refs/tags", "refs/stash"]),
        )
    }
    fn refs(&self, ns: &str) -> Vec<String> {
        self.git(&["for-each-ref", "--format=%(refname)", ns])
            .lines()
            .map(String::from)
            .collect()
    }
}

/// A repo on `main`: a.txt, b.txt, bin.dat and sub/deep.txt committed, a stash entry, a
/// staged change (index ≠ HEAD), an untracked notes.txt and an ignored build.log.
fn repo() -> Repo {
    let git = Git::new();
    let (tmp, dir) = temp();
    git.run(&["init", "-q", "-b", "main"], &dir);
    let r = Repo {
        git,
        dir,
        _tmp: tmp,
    };
    r.write("a.txt", b"alpha\n");
    r.write("b.txt", b"bravo\n");
    r.write("bin.dat", &binary(0));
    r.write("sub/deep.txt", b"deep\n");
    r.write("staged.txt", b"one\n");
    r.write(".gitignore", b"build.log\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    r.write("a.txt", b"alpha stashed\n");
    r.git(&["stash", "-q"]);
    r.write("staged.txt", b"two\n");
    r.git(&["add", "staged.txt"]);
    r.write("notes.txt", b"my notes\n");
    r.write("build.log", b"ignored\n");
    r
}

fn saved(s: Snapshot) -> String {
    match s {
        Snapshot::Saved { commit, .. } => commit,
        Snapshot::NotGit => panic!("not a repo?"),
    }
}

/// An agent's turn: edits a tracked file, deletes one, deletes a whole folder, writes a new
/// binary and a new nested file, and changes an untracked file.
fn agent_turn(r: &Repo) {
    r.write("a.txt", b"alpha by agent\n");
    fs::remove_file(r.dir.join("b.txt")).unwrap();
    fs::remove_dir_all(r.dir.join("sub")).unwrap();
    r.write("new.bin", &binary(7));
    r.write("made/by/agent.txt", b"x\n");
    r.write("bin.dat", &binary(3));
    r.write("notes.txt", b"notes edited by agent\n");
}

fn sorted(mut v: Vec<RewindFile>) -> Vec<(String, FileChange)> {
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v.into_iter().map(|f| (f.path, f.change)).collect()
}

#[test]
fn rewind_restores_files_byte_for_byte_and_leaves_branch_index_and_stash_alone() {
    let r = repo();
    let before = r.user_state();
    let files = [
        "a.txt",
        "b.txt",
        "bin.dat",
        "sub/deep.txt",
        "staged.txt",
        "notes.txt",
        "build.log",
    ];
    let original: Vec<_> = files.iter().map(|f| r.read(f)).collect();

    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    assert_eq!(r.user_state(), before, "a snapshot touches nothing");
    assert_eq!(
        r.refs("refs/wraithgrid"),
        vec![format!("{CHECKPOINT_NS}/p1/u-1")]
    );

    agent_turn(&r);
    mark_turn_end(&r.git.cli, &r.dir, "p1", "u-1").unwrap();

    let plan = rewind_preview(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    use FileChange::*;
    assert_eq!(
        sorted(plan.files.clone()),
        vec![
            ("a.txt".into(), Modify),
            ("b.txt".into(), Add),
            ("bin.dat".into(), Modify),
            ("made/by/agent.txt".into(), Delete),
            ("new.bin".into(), Delete),
            ("notes.txt".into(), Modify),
            ("sub/deep.txt".into(), Add),
        ]
    );
    assert!(plan.outside.is_empty(), "{:?}", plan.outside);
    assert!(!plan.head_moved);
    assert!(plan.at > 0);
    let state = r.user_state();

    let done = rewind_files(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert_eq!(sorted(done), sorted(plan.files));
    for (f, want) in files.iter().zip(&original) {
        assert_eq!(&r.read(f), want, "{f}");
    }
    assert_eq!(r.read("new.bin"), None);
    assert!(!r.dir.join("made").exists(), "emptied folders go too");
    assert_eq!(r.user_state(), state, "index, branch and stash untouched");
    assert_eq!(r.user_state().2, before.2);
    // Nothing left to do now, and the files from before the rewind were kept.
    let again = rewind_preview(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert!(again.files.is_empty(), "{:?}", again.files);
    assert_eq!(r.refs(UNDO_NS), vec![format!("{UNDO_NS}/p1")]);
    let undo = r.git(&["show", &format!("{UNDO_NS}/p1:new.bin")]);
    assert!(!undo.is_empty());
    // No temporary index left behind.
    let leftovers: Vec<_> = fs::read_dir(r.dir.join(".git"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("wraithgrid"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn a_rewind_from_a_subfolder_covers_the_whole_repo() {
    let r = repo();
    let sub = r.dir.join("sub");
    saved(snapshot(&r.git.cli, &sub, "p1", "u-1").unwrap());
    r.write("a.txt", b"changed at the top\n");
    rewind_files(&r.git.cli, &sub, "p1", "u-1").unwrap();
    assert_eq!(r.read("a.txt").unwrap(), b"alpha\n");
}

#[cfg(unix)]
#[test]
fn modes_and_symlinks_come_back() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let r = repo();
    r.write("run.sh", b"#!/bin/sh\n");
    fs::set_permissions(r.dir.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("a.txt", r.dir.join("link")).unwrap();
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    fs::set_permissions(r.dir.join("run.sh"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(r.dir.join("link")).unwrap();
    symlink("b.txt", r.dir.join("link")).unwrap();
    rewind_files(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    let mode = fs::metadata(r.dir.join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111);
    assert_eq!(
        fs::read_link(r.dir.join("link")).unwrap(),
        Path::new("a.txt")
    );
}

#[test]
fn a_repo_without_commits_works_too() {
    let git = Git::new();
    let (_t, dir) = temp();
    git.run(&["init", "-q", "-b", "main"], &dir);
    fs::write(dir.join("first.txt"), b"1").unwrap();
    saved(snapshot(&git.cli, &dir, "p1", "u-1").unwrap());
    fs::write(dir.join("first.txt"), b"2").unwrap();
    fs::write(dir.join("second.txt"), b"2").unwrap();
    let plan = rewind_preview(&git.cli, &dir, "p1", "u-1").unwrap();
    assert!(!plan.head_moved);
    rewind_files(&git.cli, &dir, "p1", "u-1").unwrap();
    assert_eq!(fs::read(dir.join("first.txt")).unwrap(), b"1");
    assert!(!dir.join("second.txt").exists());
    assert!(
        !dir.join(".git/index").exists(),
        "no index made for the user"
    );
}

#[test]
fn a_folder_that_is_not_a_repo_has_no_checkpoints() {
    let git = Git::new();
    let (_t, dir) = temp();
    fs::write(dir.join("f.txt"), b"x").unwrap();
    assert_eq!(
        snapshot(&git.cli, &dir, "p1", "u-1").unwrap(),
        Snapshot::NotGit
    );
    assert_eq!(
        rewind_preview(&git.cli, &dir, "p1", "u-1").unwrap_err(),
        Unavailable::NotGit
    );
    assert_eq!(
        rewind_files(&git.cli, &dir, "p1", "u-1").unwrap_err(),
        Unavailable::NotGit
    );
    mark_turn_end(&git.cli, &dir, "p1", "u-1").unwrap();
    assert_eq!(delete_checkpoints(&git.cli, &dir, "p1").unwrap(), 0);
    assert!(!dir.join(".git").exists());
}

#[test]
fn unknown_turns_and_bad_names_are_missing() {
    let r = repo();
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    for (pane, turn) in [("p1", "u-2"), ("p2", "u-1"), ("p1", "../x"), ("p/1", "u-1")] {
        assert_eq!(
            rewind_preview(&r.git.cli, &r.dir, pane, turn).unwrap_err(),
            Unavailable::Missing,
            "{pane} {turn}"
        );
    }
    assert!(snapshot(&r.git.cli, &r.dir, "p1", "u.end").is_err());
}

#[test]
fn changes_made_outside_the_agent_are_named() {
    let r = repo();
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    r.write("a.txt", b"turn 1\n");
    mark_turn_end(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    // Between turns the user edits notes.txt.
    r.write("notes.txt", b"user, between turns\n");
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-3").unwrap());
    r.write("b.txt", b"turn 2\n");
    mark_turn_end(&r.git.cli, &r.dir, "p1", "u-3").unwrap();
    // After the last turn the user edits staged.txt and writes mine.txt.
    r.write("staged.txt", b"user, after\n");
    r.write("mine.txt", b"user file\n");

    let plan = rewind_preview(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert_eq!(plan.outside, vec!["mine.txt", "notes.txt", "staged.txt"]);
    // From the second turn on, the change between the turns is before the checkpoint.
    let plan = rewind_preview(&r.git.cli, &r.dir, "p1", "u-3").unwrap();
    assert_eq!(plan.outside, vec!["mine.txt", "staged.txt"]);
    assert_eq!(
        sorted(plan.files),
        vec![
            ("b.txt".into(), FileChange::Modify),
            ("mine.txt".into(), FileChange::Delete),
            ("staged.txt".into(), FileChange::Modify),
        ]
    );
}

#[test]
fn a_commit_since_the_checkpoint_is_reported() {
    let r = repo();
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    r.write("a.txt", b"committed by agent\n");
    r.git(&["commit", "-q", "-am", "agent"]);
    let plan = rewind_preview(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert!(plan.head_moved);
    rewind_files(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert_eq!(r.read("a.txt").unwrap(), b"alpha\n");
    assert_eq!(r.git(&["log", "-1", "--format=%s"]).trim(), "agent");
}

#[test]
fn big_untracked_files_are_left_out_and_left_alone() {
    let r = repo();
    let big = vec![b'x'; (checkpoint::CHECKPOINT_FILE_MAX + 1) as usize];
    r.write("huge.bin", &big);
    let Snapshot::Saved { skipped, .. } = snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap() else {
        panic!()
    };
    assert_eq!(skipped, vec!["huge.bin"]);
    r.write("a.txt", b"edit\n");
    let plan = rewind_preview(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert_eq!(
        sorted(plan.files),
        vec![("a.txt".into(), FileChange::Modify)]
    );
    rewind_files(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    assert_eq!(r.read("huge.bin").unwrap().len(), big.len());
}

#[test]
fn old_checkpoints_are_pruned_and_a_deleted_chat_takes_its_own() {
    let r = repo();
    for i in 1..=5 {
        saved(snapshot(&r.git.cli, &r.dir, "p1", &format!("u-{i}")).unwrap());
        mark_turn_end(&r.git.cli, &r.dir, "p1", &format!("u-{i}")).unwrap();
    }
    saved(snapshot(&r.git.cli, &r.dir, "p2", "u-1").unwrap());
    assert_eq!(prune_checkpoints(&r.git.cli, &r.dir, "p1", 2).unwrap(), 3);
    let ns = format!("{CHECKPOINT_NS}/p1");
    assert_eq!(
        r.refs(&ns),
        vec![
            format!("{ns}/u-4"),
            format!("{ns}/u-4.end"),
            format!("{ns}/u-5"),
            format!("{ns}/u-5.end"),
        ]
    );
    // A new checkpoint by an old name drops that name's stale end.
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-5").unwrap());
    assert!(!r.refs(&ns).contains(&format!("{ns}/u-5.end")));
    rewind_files(&r.git.cli, &r.dir, "p1", "u-4").unwrap();
    assert_eq!(delete_checkpoints(&r.git.cli, &r.dir, "p1").unwrap(), 4);
    assert_eq!(
        r.refs("refs/wraithgrid"),
        vec![format!("{CHECKPOINT_NS}/p2/u-1")]
    );
}

#[test]
fn snapshots_keep_at_most_the_kept_number() {
    let r = repo();
    for i in 1..=(CHECKPOINTS_KEPT + 2) {
        saved(snapshot(&r.git.cli, &r.dir, "p1", &format!("u-{i}")).unwrap());
    }
    let left = r.refs(&format!("{CHECKPOINT_NS}/p1"));
    assert_eq!(left.len(), CHECKPOINTS_KEPT);
    assert!(!left.contains(&format!("{CHECKPOINT_NS}/p1/u-1")));
    assert!(!left.contains(&format!("{CHECKPOINT_NS}/p1/u-2")));
}

#[test]
fn checkpoints_are_never_pushed() {
    let r = repo();
    let (_t, remote) = temp();
    r.git.run(&["init", "-q", "--bare"], &remote);
    r.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
    saved(snapshot(&r.git.cli, &r.dir, "p1", "u-1").unwrap());
    r.write("a.txt", b"edit\n");
    rewind_files(&r.git.cli, &r.dir, "p1", "u-1").unwrap();
    r.git(&["tag", "v1"]);
    // Our own push (first push sets the upstream, then a plain push), and --all/--tags.
    push_branch(&r.git.cli, &r.dir).unwrap();
    push_branch(&r.git.cli, &r.dir).unwrap();
    r.git(&["push", "-q", "--all", "origin"]);
    r.git(&["push", "-q", "--tags", "origin"]);
    let theirs = r.git.run(&["for-each-ref", "--format=%(refname)"], &remote);
    assert!(theirs.contains("refs/heads/main"), "{theirs}");
    assert!(!theirs.contains("wraithgrid"), "{theirs}");
}

/// An edit of the same size in the same second the index was written is "racily clean" to
/// git's stat cache: the copied index must keep the index's time so git still reads it.
#[test]
fn same_size_edits_right_after_a_commit_are_seen() {
    for i in 0..5 {
        let git = Git::new();
        let (_t, dir) = temp();
        git.run(&["init", "-q", "-b", "main"], &dir);
        fs::write(dir.join("f.txt"), b"aaaa").unwrap();
        git.run(&["add", "-A"], &dir);
        git.run(&["commit", "-q", "-m", "c"], &dir);
        fs::write(dir.join("f.txt"), b"bbbb").unwrap();
        saved(snapshot(&git.cli, &dir, "p1", "u-1").unwrap());
        fs::write(dir.join("f.txt"), b"cccc").unwrap();
        let plan = rewind_preview(&git.cli, &dir, "p1", "u-1").unwrap();
        assert_eq!(plan.files.len(), 1, "round {i}");
        rewind_files(&git.cli, &dir, "p1", "u-1").unwrap();
        assert_eq!(fs::read(dir.join("f.txt")).unwrap(), b"bbbb", "round {i}");
    }
}
