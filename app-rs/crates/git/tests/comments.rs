//! Comments on diff lines (#272) against real temp repositories: they follow their lines
//! through edits, commits and renames, and say Outdated instead of moving to other lines.
//! Real git with an empty global config (as tests/real_git.rs).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::{NamedTempFile, TempDir};
use wraithgrid_git::comments::*;
use wraithgrid_git::*;

struct Repo {
    cli: GitCli,
    dir: PathBuf,
    _config: NamedTempFile,
    _tmp: TempDir,
}

impl Repo {
    fn new(files: &[(&str, &str)]) -> Repo {
        let config = NamedTempFile::new().unwrap();
        let mut cli = GitCli::default();
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@t"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@t"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", &config.path().to_string_lossy()),
        ] {
            cli.env.push((k.into(), v.into()));
        }
        let tmp = TempDir::new().unwrap();
        let dir = dunce::canonicalize(tmp.path()).unwrap();
        let r = Repo {
            cli,
            dir,
            _config: config,
            _tmp: tmp,
        };
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "core.autocrlf", "false"]);
        for (p, text) in files {
            r.write(p, text);
        }
        r.commit();
        r
    }

    fn git(&self, args: &[&str]) -> String {
        self.cli
            .run(args, &self.dir, true)
            .unwrap_or_else(|e| panic!("git {args:?}: {}", e.first_line()))
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "x"]);
    }

    fn write(&self, p: &str, text: &str) {
        let p = self.dir.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn files(&self) -> Vec<DiffFile> {
        parse_patch(&git_diff(&self.cli, &self.dir, false).unwrap().patch)
    }

    /// A comment on the shown line reading `from` to the one reading `to`.
    fn comment(&self, path: &str, side: Side, from: &str, to: &str) -> Comment {
        let files = self.files();
        let f = files.iter().find(|f| f.path == path).expect(path);
        let nos = line_numbers(&f.lines);
        let kind = match side {
            Side::Old => DiffLineKind::Add,
            Side::New => DiffLineKind::Del,
        };
        let at = |text: &str| {
            f.lines
                .iter()
                .position(|l| l.text == text && l.kind != kind)
                .expect(text)
        };
        let p = pick(f, &nos, side, at(from), at(to)).unwrap();
        let mut c = Comment {
            id: format!("{path}:{from}"),
            at: View::Uncommitted.at(side),
            path: match side {
                Side::Old => f.old_path.clone().unwrap_or(f.path.clone()),
                Side::New => f.path.clone(),
            },
            start: p.start,
            end: p.end,
            text: format!("about {from}"),
            state: State::Open,
            anchor: p.anchor,
            head: None,
        };
        widen(&self.cli, &self.dir, &mut c);
        c
    }

    fn track(&self, c: &Comment) -> Track {
        track(&self.cli, &self.dir, std::slice::from_ref(c))[&c.id].clone()
    }

    /// The text a comment shows under in the uncommitted diff.
    fn under(&self, c: &Comment) -> Option<String> {
        let files = self.files();
        let nos: Vec<_> = files.iter().map(|f| line_numbers(&f.lines)).collect();
        let all = files.iter().zip(nos.iter().map(Vec::as_slice));
        spot(c, &self.track(c), &View::Uncommitted, all)
            .map(|(f, l)| files[f].lines[l].text.clone())
    }
}

fn here(path: &str, start: u32, end: u32) -> Track {
    Track::Here {
        path: path.into(),
        start,
        end,
    }
}

/// Three functions that look alike, so many lines are in the file more than once.
fn code() -> String {
    ["one", "two", "three"]
        .map(|n| format!("fn {n}() {{\n    let v = {n}_value();\n    if v {{\n        return None;\n    }}\n    done()\n}}\n\n"))
        .concat()
}

fn changed() -> (Repo, String) {
    let r = Repo::new(&[("src/a.rs", &code())]);
    let text = code().replace("two_value()", "two_value(1)");
    r.write("src/a.rs", &text);
    (r, text)
}

#[test]
fn an_edit_above_moves_a_comment_with_its_lines() {
    let (r, text) = changed();
    let c = r.comment(
        "src/a.rs",
        Side::New,
        "    let v = two_value(1);",
        "        return None;",
    );
    assert_eq!((c.start, c.end), (10, 12));
    assert_eq!(r.track(&c), here("src/a.rs", 10, 12));
    r.write("src/a.rs", &format!("use x;\nuse y;\n{text}"));
    assert_eq!(r.track(&c), here("src/a.rs", 12, 14));
    assert_eq!(r.under(&c).as_deref(), Some("        return None;"));
    // An edit below changes nothing; a commit neither (the file is the same).
    r.write("src/a.rs", &format!("{text}// end\n"));
    r.commit();
    assert_eq!(r.track(&c), here("src/a.rs", 10, 12));
    assert_eq!(r.under(&c), None);
}

#[test]
fn an_edited_line_is_outdated_until_it_is_back() {
    let (r, text) = changed();
    let c = r.comment(
        "src/a.rs",
        Side::New,
        "    let v = two_value(1);",
        "    if v {",
    );
    r.write("src/a.rs", &text.replace("two_value(1)", "two_value(2)"));
    assert_eq!(r.track(&c), Track::Outdated);
    assert_eq!(r.under(&c), None);
    r.write("src/a.rs", &format!("\n{text}"));
    assert_eq!(r.track(&c), here("src/a.rs", 11, 12));
    // Something put between its lines splits what was commented.
    r.write(
        "src/a.rs",
        &text.replace("two_value(1);\n", "two_value(1);\n    log();\n"),
    );
    assert_eq!(r.track(&c), Track::Outdated);
}

#[test]
fn a_deleted_line_is_outdated_not_another_like_it() {
    let (r, text) = changed();
    // `return None;` is in all three functions.
    let c = r.comment(
        "src/a.rs",
        Side::New,
        "        return None;",
        "        return None;",
    );
    assert_eq!(c.start, 12);
    let without = |n: usize| {
        let mut l: Vec<&str> = text.split('\n').collect();
        l.remove(n - 1);
        l.join("\n")
    };
    r.write("src/a.rs", &without(12));
    assert_eq!(r.track(&c), Track::Outdated);
    // The same line of another function going leaves this one's.
    r.write("src/a.rs", &without(4));
    assert_eq!(r.track(&c), here("src/a.rs", 11, 11));
    // The whole function goes, the ones beside it stay.
    let l: Vec<&str> = text.split('\n').collect();
    r.write("src/a.rs", &[&l[..8], &l[16..]].concat().join("\n"));
    assert_eq!(r.track(&c), Track::Outdated);
    fs::remove_file(r.dir.join("src/a.rs")).unwrap();
    assert_eq!(r.track(&c), Track::Outdated);
}

#[test]
fn a_function_moved_past_another_takes_its_comment() {
    let (r, text) = changed();
    let c = r.comment(
        "src/a.rs",
        Side::New,
        "    let v = two_value(1);",
        "    let v = two_value(1);",
    );
    let l: Vec<&str> = text.split('\n').collect();
    let moved = [&l[8..16], &l[..8], &l[16..]].concat().join("\n");
    r.write("src/a.rs", &moved);
    assert_eq!(r.track(&c), here("src/a.rs", 2, 2));
}

#[test]
fn a_renamed_file_keeps_its_comments() {
    let (r, text) = changed();
    let c = r.comment(
        "src/a.rs",
        Side::New,
        "    let v = two_value(1);",
        "    if v {",
    );
    // As an agent moves it (git is not told), changed a little on the way.
    fs::remove_file(r.dir.join("src/a.rs")).unwrap();
    r.write("lib/caf\u{e9}.rs", &format!("// moved\n{text}"));
    r.write("lib/other.rs", "fn other() {}\n");
    assert_eq!(r.track(&c), here("lib/caf\u{e9}.rs", 11, 12));
    // Staged, git's diff shows it as a rename (its name quoted): under its line there.
    r.git(&["add", "-A"]);
    assert_eq!(r.under(&c).as_deref(), Some("    if v {"));
    r.commit();
    assert_eq!(r.track(&c), here("lib/caf\u{e9}.rs", 11, 12));
    // Two copies: which one it went to is not known.
    r.write("lib/copy.rs", &format!("// moved\n{text}"));
    fs::rename(r.dir.join("lib/caf\u{e9}.rs"), r.dir.join("lib/b.rs")).unwrap();
    assert_eq!(r.track(&c), Track::Outdated);
}

#[test]
fn a_removed_line_is_followed_in_the_last_commit() {
    let (r, text) = changed();
    let c = r.comment(
        "src/a.rs",
        Side::Old,
        "    let v = two_value();",
        "    let v = two_value();",
    );
    assert_eq!((c.at.clone(), c.start), (At::Head, 10));
    // More edits to the file leave the last commit as it is.
    r.write("src/a.rs", &format!("use x;\n{text}"));
    assert_eq!(r.under(&c).as_deref(), Some("    let v = two_value();"));
    // Committed: the line is in no version any more.
    r.commit();
    assert_eq!(r.track(&c), Track::Outdated);
}

#[test]
fn a_commit_s_lines_never_move() {
    let (r, _) = changed();
    r.commit();
    let sha = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    let files = parse_patch(&git_show(&r.cli, &r.dir, &sha).unwrap().patch);
    let nos = line_numbers(&files[0].lines);
    let view = View::Commit(sha.clone());
    let at = files[0]
        .lines
        .iter()
        .position(|l| l.kind == DiffLineKind::Add)
        .unwrap();
    let p = pick(&files[0], &nos, Side::New, at, at).unwrap();
    let c = Comment {
        id: "c".into(),
        at: view.at(Side::New),
        path: files[0].path.clone(),
        start: p.start,
        end: p.end,
        text: "why".into(),
        state: State::Open,
        anchor: p.anchor,
        head: None,
    };
    fs::remove_file(r.dir.join("src/a.rs")).unwrap();
    let t = r.track(&c);
    assert_eq!(t, here("src/a.rs", 10, 10));
    let all = || files.iter().map(|f| (f, nos.as_slice()));
    assert_eq!(spot(&c, &t, &view, all()), Some((0, at)));
    assert_eq!(spot(&c, &t, &View::Uncommitted, all()), None);
    assert_eq!(spot(&c, &t, &View::Commit("other".into()), all()), None);
    let m = message(&[&c], &HashMap::from([("c".to_string(), t)]));
    assert!(m.contains(&format!("(as in commit {})", &sha[..8])), "{m}");
}

#[test]
fn three_comments_in_two_files_are_one_message_with_todays_lines() {
    let r = Repo::new(&[("src/a.rs", &code()), ("b.md", "one\n```sh\nold\n```\n")]);
    let text = code().replace("two_value()", "two_value(1)");
    r.write("src/a.rs", &text);
    r.write("b.md", "one\n```sh\nnew\n```\n");
    let mut list = vec![
        r.comment(
            "src/a.rs",
            Side::New,
            "    let v = two_value(1);",
            "    if v {",
        ),
        r.comment(
            "src/a.rs",
            Side::Old,
            "    let v = two_value();",
            "    let v = two_value();",
        ),
        r.comment("b.md", Side::New, "```sh", "new"),
    ];
    for (c, text) in list
        .iter_mut()
        .zip(["Why 1?", "Keep this one.", " Say which shell. \n"])
    {
        c.text = text.into();
    }
    // A line put above since: the agent gets the numbers of the file it will open.
    r.write("src/a.rs", &format!("use x;\n{text}"));
    let tracks = track(&r.cli, &r.dir, &list);
    let all: Vec<&Comment> = list.iter().collect();
    assert_eq!(
        message(&all, &tracks),
        "Comments on the changes in this folder:\n\
         \n1. b.md, lines 2\u{2013}3\n````\n```sh\nnew\n````\nSay which shell.\n\
         \n2. src/a.rs, line 10 (removed; numbered as in the last commit)\n```\n    let v = two_value();\n```\nKeep this one.\n\
         \n3. src/a.rs, lines 11\u{2013}12\n```\n    let v = two_value(1);\n    if v {\n```\nWhy 1?"
    );
    r.write("src/a.rs", "gone\n");
    let m = message(&all[..1], &track(&r.cli, &r.dir, &list));
    assert!(m.starts_with("A comment on"), "{m}");
    assert!(m.contains("lines 10\u{2013}11 (as numbered when I commented; these lines have changed since)\n```\n    let v = two_value(1);"), "{m}");
}

/// Kept per folder, whoever is signed in: nothing of an account or a chat is in the file, so
/// they are there after Continue as… (#29, #78), a restart, and in another chat.
#[test]
fn comments_are_kept_by_folder() {
    let (r, _) = changed();
    let data = TempDir::new().unwrap();
    let c = r.comment("src/a.rs", Side::New, "    if v {", "    if v {");
    let get = |f: &str| load(data.path(), f, "/home/u");
    assert_eq!(get("/home/u/p"), vec![]);
    save(data.path(), "~/p", "/home/u", std::slice::from_ref(&c)).unwrap();
    assert_eq!(get("/home/u/p/"), vec![c]);
    assert_eq!(get("/home/u/q"), vec![]);
    let file = comments_file(data.path(), "~/p", "/home/u");
    let text = fs::read_to_string(&file).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&text).unwrap();
    let keys: Vec<&String> = kept["comments"][0].as_object().unwrap().keys().collect();
    assert!(!keys
        .iter()
        .any(|k| k.contains("account") || k.contains("pane")));
    // One that can't be read is set aside.
    fs::write(&file, "{").unwrap();
    assert_eq!(get("~/p"), vec![]);
    assert!(file.with_extension("json.bad").exists());
    save(data.path(), "~/p", "/home/u", &[]).unwrap();
}

#[test]
fn a_choice_stays_in_its_hunk_and_on_its_side() {
    let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,3 +1,3 @@\n x\n-old\n+new\n y\n@@ -20,2 +20,2 @@\n p\n-q\n+r\n";
    let f = &parse_patch(patch)[0];
    let nos = line_numbers(&f.lines);
    let of = |side, a, b| {
        pick(f, &nos, side, a, b).map(|p| (p.start, p.end, p.anchor.quote().join("|")))
    };
    // Dragged up or down is the same; into the next hunk stops at this one's end.
    assert_eq!(of(Side::New, 1, 4), Some((1, 3, "x|new|y".into())));
    assert_eq!(of(Side::New, 4, 1), of(Side::New, 1, 4));
    assert_eq!(of(Side::New, 3, 7), Some((2, 3, "new|y".into())));
    assert_eq!(of(Side::New, 6, 1), Some((20, 20, "p".into())));
    // Split view's left side has the old lines and numbers.
    assert_eq!(of(Side::Old, 1, 4), Some((1, 3, "x|old|y".into())));
    assert_eq!(of(Side::Old, 3, 3), None);
    assert_eq!(of(Side::New, 0, 3), None);
    assert_eq!(of(Side::New, 99, 3), None);
}

#[test]
fn paths_outside_the_repository_are_not_read() {
    let (r, _) = changed();
    let secret = r.dir.parent().unwrap().join("wg-comments-secret");
    fs::write(&secret, "    if v {\n").unwrap();
    let mut c = r.comment("src/a.rs", Side::New, "    if v {", "    if v {");
    let near = |p: &Path| p.to_string_lossy().into_owned();
    for path in ["../wg-comments-secret".to_string(), near(&secret)] {
        c.path = path;
        assert_eq!(r.track(&c), Track::Outdated);
    }
    fs::remove_file(secret).unwrap();
}

#[test]
fn git_s_quoted_names_are_read() {
    assert_eq!(plain_path("src/a.rs"), "src/a.rs");
    assert_eq!(plain_path("caf\\303\\251.txt"), "caf\u{e9}.txt");
    assert_eq!(plain_path("a\\tb\\\"c\\\\"), "a\tb\"c\\");
}
