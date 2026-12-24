//! How long the tree takes on a repository of 50,000 files (#277). Makes one, so run by hand:
//! `cargo test --release -p wraithgrid-files --test big_repo -- --ignored --nocapture`, with
//! `BIG_REPO=<dir>` to keep it for a look in the window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use wraithgrid_files::{dir, state, tree::Tree};
use wraithgrid_git::GitCli;

fn git(root: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(ok.status.success(), "{args:?}");
}

/// 500 folders of 100 files, 10,000 ignored ones in `target/`, and a flat folder of 5,000.
fn make(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    for i in 0..450 {
        let d = root.join(format!("part{:02}/mod{:03}", i / 20, i));
        std::fs::create_dir_all(&d).unwrap();
        for f in 0..100 {
            std::fs::write(
                d.join(format!("file{f:03}.rs")),
                format!("fn f{f}() {{}}\n"),
            )
            .unwrap();
        }
    }
    for (name, n) in [("flat", 5_000), ("target", 10_000)] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        for f in 0..n {
            std::fs::write(root.join(format!("{name}/f{f:05}.txt")), "x\n").unwrap();
        }
    }
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "all"]);
    for f in 0..200 {
        std::fs::write(
            root.join(format!("part00/mod000/file{:03}.rs", f % 100)),
            "new\n",
        )
        .unwrap();
        std::fs::write(root.join(format!("flat/new{f}.txt")), "new\n").unwrap();
    }
}

#[test]
#[ignore = "makes 60,000 files"]
fn fifty_thousand_files() {
    let kept = std::env::var_os("BIG_REPO").map(PathBuf::from);
    let tmp = tempfile::tempdir().unwrap();
    let root = kept.unwrap_or_else(|| tmp.path().join("big"));
    if !root.join(".git").exists() {
        make(&root);
    }
    let git = GitCli::default();
    let mut tree = Tree::default();
    let time = |what: &str, f: &mut dyn FnMut()| {
        let at = Instant::now();
        f();
        println!("{what:<34} {:>8.2} ms", at.elapsed().as_secs_f64() * 1e3);
    };
    let kept = dir::tracked_ignored(&git, &root);
    time("top folder", &mut || {
        tree.set("", dir::list(&root, "", &kept).unwrap());
    });
    time("a folder of 5,200", &mut || {
        tree.toggle("flat");
        tree.set("flat", dir::list(&root, "flat", &kept).unwrap());
    });
    let mut rows = vec![];
    time("the rows of it", &mut || rows = tree.rows());
    assert!(rows.len() > 5_200);
    assert!(rows.iter().all(|r| r.rel != "target"));
    time("git's state", &mut || {
        let states = state::read(&git, &root);
        assert!(states.of("flat/new1.txt").is_some());
    });
    time("tracked but ignored", &mut || {
        dir::tracked_ignored(&git, &root);
    });
}

/// A long file's colours: the first one also builds its language's rules.
#[test]
#[ignore = "a measurement"]
fn colours_of_a_long_file() {
    use wraithgrid_files::syntax::{colour, Lang};
    let text = include_str!("../src/doc.rs").repeat(20);
    let stop = std::sync::atomic::AtomicBool::new(false);
    for (name, text) in [("a.rs", text.as_str()), ("a.rs", &text), ("a.ts", &text)] {
        let at = Instant::now();
        let lang = Lang::of(Path::new(name), text).unwrap();
        let n = colour(lang, text, &stop).unwrap().len();
        println!(
            "{name}: {} lines, {n} pieces, {:.0} ms",
            text.lines().count(),
            at.elapsed().as_secs_f64() * 1e3
        );
    }
}
