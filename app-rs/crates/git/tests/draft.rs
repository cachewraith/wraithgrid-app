//! What an agent is given to draft from (#275), read from real repositories.

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;
use wraithgrid_git::draft::{commit_input, pr_input};
use wraithgrid_git::{commit_files, GitCli, GitRunner};

struct Repo {
    git: GitCli,
    dir: PathBuf,
    _tmp: TempDir,
}

impl Repo {
    fn empty() -> Repo {
        let tmp = TempDir::new().unwrap();
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        fs::create_dir(&dir).unwrap();
        let config = tmp.path().join("gitconfig");
        fs::write(&config, "").unwrap();
        let env = [
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@t"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@t"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", &config.to_string_lossy()),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec();
        let r = Repo {
            git: GitCli {
                env,
                timeout: std::time::Duration::from_secs(30),
                ..GitCli::default()
            },
            dir,
            _tmp: tmp,
        };
        r.run(&["init", "-q", "-b", "main"]);
        r
    }

    /// With `a.txt`, `b.txt` and `.env` committed.
    fn new() -> Repo {
        let r = Repo::empty();
        r.write("a.txt", "one\n");
        r.write("b.txt", "bee\n");
        r.write(".env", "KEY=old-secret\n");
        r.commit("first");
        r
    }

    fn run(&self, args: &[&str]) -> String {
        self.git
            .run(args, &self.dir, true)
            .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.dir.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn commit(&self, msg: &str) {
        self.run(&["add", "-A"]);
        self.run(&["commit", "-q", "-m", msg]);
    }
}

fn paths(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn only_the_files_of_the_commit_go_in() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo\n");
    r.write("b.txt", "left out\n");
    r.write("new file.txt", "fresh\n");
    r.write("other.txt", "also left out\n");
    let files = paths(&["a.txt", "new file.txt"]);
    let i = commit_input(&r.git, &r.dir, Some(&files)).unwrap();
    assert!(
        i.text.contains("- changed: a.txt\n- new: new file.txt\n"),
        "{}",
        i.text
    );
    assert!(i.text.contains("+two\n") && i.text.contains("+fresh\n"));
    assert!(!i.text.contains("b.txt") && !i.text.contains("left out"));
    assert_eq!(i.note(), None);
    // Everything, when nothing is left out; from a folder inside the repository too.
    r.write("sub/x.txt", "deep\n");
    let all = commit_input(&r.git, &r.dir.join("sub"), None).unwrap();
    assert!(
        all.text.contains("+left out") && all.text.contains("+two") && all.text.contains("+deep")
    );
    // Reading changed nothing: the commit still takes just those files.
    commit_files(&r.git, &r.dir, "m", &files).unwrap();
    assert_eq!(
        commit_input(&r.git, &r.dir, Some(&files)).unwrap_err(),
        "Nothing to commit."
    );
}

#[test]
fn a_file_that_may_hold_secrets_is_never_sent() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo\n");
    r.write(".env", "KEY=new-secret\n");
    r.write("web/.env.local", "KEY=local-secret\n");
    r.write(
        "notes.txt",
        "-----BEGIN OPENSSH PRIVATE KEY-----\npasted-secret\n",
    );
    let i = commit_input(&r.git, &r.dir, None).unwrap();
    assert!(i.text.contains("+two"));
    assert!(
        !i.text.contains("secret") && !i.text.contains(".env"),
        "{}",
        i.text
    );
    assert_eq!(i.withheld.len(), 3, "{:?}", i.withheld);
    assert!(i.note().unwrap().contains(".env"));
    // Moved to a harmless name, it is still the same file.
    r.run(&["checkout", "-q", "--", "."]);
    r.run(&["mv", ".env", "settings.txt"]);
    let moved = commit_input(&r.git, &r.dir, Some(&paths(&["settings.txt"])));
    assert!(moved.unwrap_err().contains("nothing was sent"));
    // Moved without git, and edited: git sees a deleted file and a new one.
    r.run(&["reset", "-q", "--hard"]);
    fs::remove_file(r.dir.join(".env")).unwrap();
    r.write(
        "settings.txt",
        "# mine now\nA=1\nKEY=old-secret\nB=2\nC=3\n",
    );
    r.write("a.txt", "one\ntwo\n");
    for files in [None, Some(paths(&["a.txt", "settings.txt"]))] {
        let i = commit_input(&r.git, &r.dir, files.as_deref()).unwrap();
        assert!(
            i.text.contains("+two") && !i.text.contains("KEY="),
            "{}",
            i.text
        );
        assert!(i.withheld.contains(&"settings.txt".to_string()));
    }
}

#[test]
fn a_new_file_git_encrypts_is_not_read_as_it_is_on_disk() {
    let r = Repo::new();
    r.write(
        ".gitattributes",
        "vault.yml filter=git-crypt\n*.png filter=lfs\n",
    );
    r.commit("attributes");
    r.write("vault.yml", "plain-text\n");
    r.write("logo.png", "picture\n");
    r.write("a.txt", "one\ntwo\n");
    let i = commit_input(&r.git, &r.dir, None).unwrap();
    assert!(!i.text.contains("plain-text"));
    assert_eq!(i.withheld, ["vault.yml"]);
    assert!(i.text.contains("new: logo.png") && !i.text.contains("picture"));
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed_out_of_the_repository() {
    let r = Repo::new();
    let outside = r.dir.parent().unwrap().join("outside.txt");
    fs::write(&outside, "far away\n").unwrap();
    std::os::unix::fs::symlink(&outside, r.dir.join("link.txt")).unwrap();
    let i = commit_input(&r.git, &r.dir, None).unwrap();
    assert!(i.text.contains("- new: link.txt") && !i.text.contains("far away"));
}

#[test]
fn a_large_diff_is_cut_and_says_so() {
    let r = Repo::new();
    r.write("a.txt", "small change\n");
    r.write("big.txt", &"a long line of text\n".repeat(20_000));
    r.write("Cargo.lock", &"lock line\n".repeat(20_000));
    let i = commit_input(&r.git, &r.dir, None).unwrap();
    assert!(i.shortened && i.note().unwrap().starts_with("Large diff"));
    assert!(i.text.len() < 70_000, "{}", i.text.len());
    // Every file is named, and the small one is whole.
    for want in ["big.txt", "Cargo.lock", "+small change\n", "is left out]"] {
        assert!(i.text.contains(want), "{want}");
    }
    // Many files: named, not all read.
    let many = Repo::new();
    for n in 0..100 {
        many.write(&format!("f/{n:03}.txt"), "x\n");
    }
    let i = commit_input(&many.git, &many.dir, None).unwrap();
    assert!(i.shortened && i.text.contains("f/099.txt"));
}

#[test]
fn the_first_commit_has_what_is_staged_too() {
    let r = Repo::empty();
    r.write("staged.txt", "in the index\n");
    r.run(&["add", "-A"]);
    r.write("loose.txt", "not yet\n");
    r.write(".env", "KEY=secret\n");
    let i = commit_input(&r.git, &r.dir, None).unwrap();
    assert!(
        i.text.contains("+in the index") && i.text.contains("+not yet"),
        "{}",
        i.text
    );
    assert!(!i.text.contains("KEY="));
}

#[test]
fn a_pull_request_has_the_branchs_commits_only() {
    let r = Repo::new();
    r.run(&["remote", "add", "origin", "https://github.com/o/r.git"]);
    r.run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    r.run(&["checkout", "-q", "-b", "feat"]);
    assert!(pr_input(&r.git, &r.dir, "main")
        .unwrap_err()
        .contains("changes nothing"));
    r.write("a.txt", "one\ntwo\n");
    r.write(".env", "KEY=new-secret\n");
    r.commit("feat: two");
    r.write("b.txt", "uncommitted\n");
    let i = pr_input(&r.git, &r.dir, "main").unwrap();
    assert!(
        i.text.starts_with("Commits, oldest first:\n- feat: two\n"),
        "{}",
        i.text
    );
    assert!(i.text.contains("+two\n"));
    assert!(!i.text.contains("uncommitted") && !i.text.contains("KEY="));
    assert_eq!(i.withheld, [".env"]);
    assert!(pr_input(&r.git, &r.dir, "gone").is_err());
}
