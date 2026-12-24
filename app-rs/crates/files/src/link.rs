//! File paths in a chat: what a link or an inline `src/a.rs:12` points at, and the Markdown
//! with those made links, so a click opens the file at its line.

use std::path::{Path, PathBuf};

use crate::place;

/// A place in a file, as written: relative to the chat's folder, absolute, or `~/…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: String,
    /// From 1.
    pub line: Option<u32>,
}

/// The file `named` on disk, seen from `root`: there, or from a folder above it up to the
/// repository's own (git names files from there), else the only file of `all` whose path ends
/// in it. `named` starting with `~` is taken as from `home`. Err: what to look for instead.
pub fn find(
    root: &Path,
    named: &str,
    home: &Path,
    all: impl FnOnce() -> Vec<String>,
) -> Result<PathBuf, String> {
    if let Some(rest) = named.strip_prefix('~') {
        let at = home.join(rest.trim_start_matches(['/', '\\']));
        return if at.is_file() {
            Ok(at)
        } else {
            Err(named.to_string())
        };
    }
    for dir in root.ancestors() {
        let at = dir.join(named);
        if at.is_file() {
            return Ok(at);
        }
        if Path::new(named).is_absolute() || dir.join(".git").exists() {
            break;
        }
    }
    let mut tail = named.replace('\\', "/");
    while let Some(rest) = tail.strip_prefix("./").or(tail.strip_prefix("../")) {
        tail = rest.to_string();
    }
    only_match(&all(), &tail)
        .and_then(|rel| place::join(root, rel))
        .ok_or(tail)
}

/// The file git names `named`: its paths start at the repository's top, wherever in it `root` is.
pub fn find_by_git(root: &Path, named: &str) -> Result<PathBuf, String> {
    let top = root.ancestors().find(|d| d.join(".git").exists());
    let at = top.unwrap_or(root).join(named);
    if at.is_file() {
        Ok(at)
    } else {
        Err(named.to_string())
    }
}

/// The one path that ends in `tail`.
fn only_match<'a>(paths: &'a [String], tail: &str) -> Option<&'a str> {
    let mut hits = paths.iter().filter(|p| {
        p.strip_suffix(tail)
            .is_some_and(|before| before.is_empty() || before.ends_with('/'))
    });
    let first = hits.next()?;
    hits.next().is_none().then_some(first.as_str())
}

/// The file a link points at; None for the web, mail, or a place in the page itself.
pub fn target(url: &str) -> Option<Target> {
    let url = url.trim();
    let bare = match url.strip_prefix("file://") {
        // `file:///C:/x` and `file:///home/x`; a host (`file://server/x`) is not this computer.
        Some(rest) => {
            let rest = rest.strip_prefix("localhost").unwrap_or(rest);
            let at = rest.strip_prefix('/')?;
            if drive(at) {
                at
            } else {
                rest
            }
        }
        None if url.contains("://") || url.starts_with(['#', '?']) => return None,
        None => url,
    };
    let scheme = bare.split(':').next().unwrap_or_default();
    if ["mailto", "tel", "data", "javascript", "vbscript", "about"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
    {
        return None;
    }
    // A page's own anchor (`guide.md#setup`) is no part of the name; `#L12` is a line.
    let bare = match bare.split_once('#') {
        Some((path, at))
            if !at.starts_with('L') || !at[1..].starts_with(|c: char| c.is_ascii_digit()) =>
        {
            path
        }
        _ => bare,
    };
    let (path, line) = split_line(&unescape(bare));
    (!path.is_empty()).then_some(Target { path, line })
}

/// A path as a tool was given it, no link: only a line at its end is taken off.
pub fn plain(path: &str) -> Target {
    let (path, line) = split_line(path);
    Target { path, line }
}

/// `C:\` or `C:/`.
fn drive(s: &str) -> bool {
    matches!(s.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic())
}

/// Takes `:12`, `:12:5`, `:12-20`, `#L12` or `#L12-L20` off the end.
fn split_line(s: &str) -> (String, Option<u32>) {
    let number = |s: &str| -> Option<u32> {
        let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
        let rest = &s[digits.len()..];
        let more = rest.is_empty()
            || rest.strip_prefix(['-', ':', '\u{2013}']).is_some_and(|r| {
                let r = r.strip_prefix('L').unwrap_or(r);
                !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == ':')
            });
        digits.parse().ok().filter(|n| *n > 0 && more)
    };
    if let Some((path, at)) = s.rsplit_once("#L") {
        if let Some(line) = number(at) {
            return (path.to_string(), Some(line));
        }
    }
    // The first `:` after a drive's own.
    let from = if drive(s) { 2 } else { 0 };
    if let Some(i) = s[from..].find(':') {
        if let Some(line) = number(&s[from + i + 1..]) {
            return (s[..from + i].to_string(), Some(line));
        }
    }
    (s.to_string(), None)
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        // `a.rs#L12` keeps its line.
        let line = c == '#' && s[i..].starts_with("#L");
        match c {
            '#' if !line => out.push_str("%23"),
            '%' | ' ' | '(' | ')' | '<' | '>' | '\\' => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Kinds of file named without a folder (`main.rs`); others need a `/` or a line.
const KNOWN: [&str; 62] = [
    "astro", "bash", "bat", "c", "cc", "cfg", "conf", "cpp", "cs", "css", "csv", "dart", "env",
    "ex", "fish", "go", "gradle", "h", "hpp", "html", "ini", "ipynb", "java", "js", "json",
    "jsonc", "jsx", "kt", "less", "lock", "lua", "md", "mdx", "mjs", "nix", "php", "pdf", "png",
    "prisma", "proto", "ps1", "py", "rb", "rs", "sass", "scss", "sh", "sql", "svelte", "svg",
    "swift", "tf", "toml", "ts", "tsx", "txt", "vue", "xml", "yaml", "yml", "zig", "zsh",
];

/// Frameworks written like a file.
const NOT_FILES: [&str; 8] = [
    "node.js",
    "next.js",
    "vue.js",
    "nuxt.js",
    "react.js",
    "three.js",
    "express.js",
    "d3.js",
];

/// A piece of code (`src/a.rs:12`) that names a file rather than, say, `list.len` or `a/b`.
pub fn looks_like_file(code: &str) -> bool {
    if code.len() > 300
        || code.contains("://")
        || code.starts_with(['-', '@', '#', '.'])
            && !code.starts_with("./")
            && !code.starts_with("../")
            && !code.starts_with(".github/")
        || code
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "*?<>|\"'`{}()=;,$&!^".contains(c))
    {
        return false;
    }
    let (path, line) = split_line(code);
    // `a.rs:foo`: what follows the name is no line.
    if path[if drive(&path) { 2 } else { 0 }..].contains(':') {
        return false;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let ext_ok = (1..=10).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic());
    if stem.is_empty() || !ext_ok || NOT_FILES.contains(&name.to_ascii_lowercase().as_str()) {
        return false;
    }
    path.len() > name.len() || line.is_some() || KNOWN.contains(&ext)
}

/// The Markdown with inline code that names a file made a link to it. Code blocks, and code
/// that is a link's text already, stay as they are.
pub fn link_files(md: &str) -> String {
    let mut out = String::with_capacity(md.len() + 64);
    // The fence a code block opened with: its character and length.
    let mut fence: Option<(char, usize)> = None;
    // `[`s opened and not closed yet: inside a link's text.
    let mut brackets = 0usize;
    for line in md.split_inclusive('\n') {
        let start = line.trim_start().trim_start_matches(['>', ' ']);
        let mark = start.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| start.chars().take_while(|c| *c == m).count());
        if let Some((m, n)) = fence {
            if mark == Some(m) && run >= n && start[run..].trim().is_empty() {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if let Some(m) = mark.filter(|m| run >= 3 && !(*m == '`' && start[run..].contains('`'))) {
            fence = Some((m, run));
            brackets = 0;
            out.push_str(line);
            continue;
        }
        if line.trim().is_empty() {
            brackets = 0;
        }
        let mut rest = line;
        while let Some(at) = rest.find(['`', '[', ']', '\\']) {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            match rest.as_bytes()[0] {
                b'`' => {
                    let ticks = rest.len() - rest.trim_start_matches('`').len();
                    let (open, inner) = rest.split_at(ticks);
                    let Some(end) = closing(inner, ticks) else {
                        out.push_str(open);
                        rest = inner;
                        continue;
                    };
                    let whole = &rest[..2 * ticks + end];
                    let code = &inner[..end];
                    if ticks == 1 && brackets == 0 && looks_like_file(code) {
                        out.push_str(&format!("[{whole}]({})", escape(code)));
                    } else {
                        out.push_str(whole);
                    }
                    rest = &rest[whole.len()..];
                }
                b => {
                    // A backslash takes the next character with it.
                    let n = if b == b'\\' {
                        1 + rest[1..].chars().next().map_or(0, char::len_utf8)
                    } else {
                        1
                    };
                    match b {
                        b'[' => brackets += 1,
                        b']' => brackets = brackets.saturating_sub(1),
                        _ => {}
                    }
                    out.push_str(&rest[..n]);
                    rest = &rest[n..];
                }
            }
        }
        out.push_str(rest);
    }
    out
}

/// Where a run of exactly `ticks` backticks starts in `s`.
fn closing(s: &str, ticks: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(i) = s[at..].find('`') {
        let from = at + i;
        let run = s.len() - from - s[from..].trim_start_matches('`').len();
        if run == ticks {
            return Some(from);
        }
        at = from + run;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(path: &str, line: impl Into<Option<u32>>) -> Option<Target> {
        Some(Target {
            path: path.into(),
            line: line.into(),
        })
    }

    #[test]
    fn a_hash_or_a_percent_in_a_name_is_part_of_it() {
        let t = |path: &str, line| Target {
            path: path.into(),
            line,
        };
        assert_eq!(plain("/p/C#/a%41.cs:7"), t("/p/C#/a%41.cs", Some(7)));
        let md = link_files("`C#/a.cs:7` and `b.rs#L3`");
        assert!(
            md.contains("(C%23/a.cs:7)") && md.contains("(b.rs#L3)"),
            "{md}"
        );
        assert_eq!(target("C%23/a.cs:7"), Some(t("C#/a.cs", Some(7))));
        assert_eq!(target("a.md#License"), Some(t("a.md", None)));
    }

    #[test]
    fn a_short_name_finds_its_only_file() {
        let paths = ["src/", "src/main.rs", "src/a/mod.rs", "src/b/mod.rs"].map(String::from);
        assert_eq!(only_match(&paths, "main.rs"), Some("src/main.rs"));
        assert_eq!(only_match(&paths, "a/mod.rs"), Some("src/a/mod.rs"));
        assert_eq!(only_match(&paths, "mod.rs"), None);
        assert_eq!(only_match(&paths, "ain.rs"), None);
    }

    #[test]
    fn a_named_file_is_found_from_the_folder_or_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().join("top");
        let root = top.join("app");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir(top.join(".git")).unwrap();
        for f in ["app/src/a.rs", "app/b.rs", "c.rs", "../out.rs"] {
            std::fs::write(top.join(f), "").unwrap();
        }
        let none = Vec::new;
        let at = |n: &str| find(&root, n, t.path(), none);
        assert_eq!(at("src/a.rs"), Ok(root.join("src/a.rs")));
        // As git names it, from the top.
        assert_eq!(at("app/b.rs"), Ok(top.join("app/b.rs")));
        assert_eq!(at("c.rs"), Ok(top.join("c.rs")));
        // A diff's path is always from the top, even with one of that name here.
        std::fs::write(top.join("b.rs"), "").unwrap();
        assert_eq!(at("b.rs"), Ok(root.join("b.rs")));
        assert_eq!(find_by_git(&root, "b.rs"), Ok(top.join("b.rs")));
        assert_eq!(find_by_git(&root, "app/b.rs"), Ok(root.join("b.rs")));
        assert!(find_by_git(&root, "src/a.rs").is_err());
        // Not past the repository.
        assert_eq!(at("out.rs"), Err("out.rs".into()));
        assert_eq!(at("~/out.rs"), Ok(t.path().join("out.rs")));
        assert_eq!(
            find(&root, "../a.rs", t.path(), || vec!["src/a.rs".into()]),
            Ok(root.join("src/a.rs"))
        );
    }

    #[test]
    fn a_link_to_a_file_gives_its_path_and_line() {
        assert_eq!(target("src/a.rs"), t("src/a.rs", None));
        assert_eq!(target("src/a.rs:12"), t("src/a.rs", 12));
        assert_eq!(target("src/a.rs:12:5"), t("src/a.rs", 12));
        assert_eq!(target("src/a.rs:12-20"), t("src/a.rs", 12));
        assert_eq!(target("src/a.rs#L12-L20"), t("src/a.rs", 12));
        assert_eq!(target("docs/a.md#usage"), t("docs/a.md", None));
        assert_eq!(target("my%20file.txt"), t("my file.txt", None));
        assert_eq!(target("100%.txt"), t("100%.txt", None));
        assert_eq!(target("file:///home/u/a.rs:3"), t("/home/u/a.rs", 3));
        assert_eq!(target("file:///C:/p/a.rs"), t("C:/p/a.rs", None));
        assert_eq!(target(r"C:\p\a.rs:7"), t(r"C:\p\a.rs", 7));
        assert_eq!(target("a.rs:0"), t("a.rs:0", None));
    }

    #[test]
    fn the_web_is_not_a_file() {
        for u in [
            "https://x.y/a.rs",
            "http://localhost:3000",
            "mailto:a@b.c",
            "#top",
            "",
            "file://server/share/a",
            "JavaScript:alert(1)",
            "ssh://h/x",
        ] {
            assert_eq!(target(u), None, "{u}");
        }
    }

    #[test]
    fn code_that_names_a_file_is_told_from_code() {
        for yes in [
            "src/a.rs",
            "src/a.rs:12",
            "main.rs",
            "Cargo.toml",
            "./x/y.weird",
            "../a.md",
            "/etc/app/x.conf",
            r"C:\p\a.rs:3",
            "x.foo:12",
            ".github/workflows/ci.yml",
            "app/[id]/page.tsx",
        ] {
            assert!(looks_like_file(yes), "{yes}");
        }
        for no in [
            "list.len",
            "a/b",
            "origin/main",
            "cx.notify()",
            "src/*.rs",
            "Node.js",
            "1.2.3",
            "--flag.x",
            "npm run a.js",
            "https://x.y/a.js",
            "std::fs",
            "a.rs:foo",
            ".env.local",
            "@scope/pkg.js",
            "",
        ] {
            assert!(!looks_like_file(no), "{no}");
        }
    }

    #[test]
    fn inline_code_becomes_a_link_and_nothing_else_does() {
        assert_eq!(
            link_files("See `src/a.rs:12` and `x`."),
            "See [`src/a.rs:12`](src/a.rs:12) and `x`."
        );
        let same = [
            "```rs\nsee `src/a.rs`\n```\n",
            "~~~\n`src/a.rs`\n```\n`src/a.rs`\n~~~\n",
            "[`src/a.rs`](https://x.y)",
            "[see `src/a.rs` here](https://x.y)",
            "``src/a.rs``",
            "`src/a.rs",
            "\\`src/a.rs`",
            "> ```\n> `src/a.rs`\n> ```\n",
        ];
        for s in same {
            assert_eq!(link_files(s), s);
        }
        // After the block, and after a bracket that never closed in the paragraph before.
        assert_eq!(
            link_files("```\nx\n```\n`a.rs`"),
            "```\nx\n```\n[`a.rs`](a.rs)"
        );
        assert_eq!(link_files("[x\n\n`a.rs`"), "[x\n\n[`a.rs`](a.rs)");
        assert_eq!(link_files("é `a.rs` é"), "é [`a.rs`](a.rs) é");
        // What was made reads back.
        assert_eq!(target(&escape(r"C:\p(1)\a.rs:3")), t(r"C:\p(1)\a.rs", 3));
    }
}
