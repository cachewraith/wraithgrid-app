//! What a new Wraithgrid worktree gets before its agent starts (#168, port of
//! `src/shared/worktree-setup.ts` + `src/main/worktree-setup.ts`): files the repo never commits
//! (`.env*`) copied over from the main checkout, and the install command its lockfile suggests.
//! The command itself runs in the app (desktop-rs ipc/git.rs), like a preview's dev server.

use std::fs;
use std::path::Path;

/// Files copied per worktree, and the size of each: secrets and config, not build output.
pub const SETUP_FILES_MAX: usize = 100;
pub const SETUP_FILE_BYTES_MAX: u64 = 1024 * 1024;

/// Relative, `/`-separated, no `..` or empty parts, never `.git`, globs only in the file name:
/// a pattern can't reach outside the checkout or copy the repository itself.
pub fn valid_copy_pattern(p: &str) -> bool {
    if !(1..=200).contains(&p.len()) || p.starts_with('/') || p.contains(['\\', ':', '\0']) {
        return false;
    }
    let parts: Vec<&str> = p.split('/').collect();
    if parts
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == ".." || *s == ".git")
    {
        return false;
    }
    let (last, dirs) = parts.split_last().expect("split gives one part");
    dirs.iter().all(|s| !s.contains(['*', '?', '[', ']'])) && !last.contains(['[', ']'])
}

/// `*` and `?` within one name, the rest literal; `.git` never matches.
pub fn glob_match(glob: &str, name: &str) -> bool {
    fn go(g: &[char], n: &[char]) -> bool {
        match (g.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&g[1..], n) || (!n.is_empty() && go(g, &n[1..])),
            (Some('?'), Some(_)) => go(&g[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&g[1..], &n[1..]),
            _ => false,
        }
    }
    let g: Vec<char> = glob.chars().collect();
    let n: Vec<char> = name.chars().collect();
    name != ".git" && go(&g, &n)
}

/// Lockfiles by ecosystem; the first one found in each wins (bun before pnpm before npm…).
const LOCKFILES: &[&[(&str, &str)]] = &[
    &[
        ("bun.lock", "bun install"),
        ("bun.lockb", "bun install"),
        ("pnpm-lock.yaml", "pnpm install --frozen-lockfile"),
        ("yarn.lock", "yarn install"),
        ("package-lock.json", "npm ci"),
        ("package.json", "npm install"),
    ],
    &[
        ("composer.lock", "composer install"),
        ("composer.json", "composer install"),
    ],
    &[("Gemfile.lock", "bundle install")],
    &[("uv.lock", "uv sync"), ("poetry.lock", "poetry install")],
];

/// The install command for a checkout whose top-level files are `names`; None: nothing found.
pub fn suggest_setup_command(names: &[String]) -> Option<String> {
    let picked: Vec<&str> = LOCKFILES
        .iter()
        .filter_map(|group| {
            group
                .iter()
                .find(|(f, _)| names.iter().any(|n| n == f))
                .map(|(_, c)| *c)
        })
        .collect();
    (!picked.is_empty()).then(|| picked.join(" && "))
}

/// The names of a folder's entries (files and folders), for the suggestion.
pub fn top_level_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Copies the files matching `patterns` from the main checkout `from` into the worktree `to`,
/// at the same relative paths. Regular files only (no links, no folders), at most
/// SETUP_FILES_MAX of up to SETUP_FILE_BYTES_MAX each; a file the worktree already has is
/// left alone (git checked it out, or it was copied before). Returns what was copied.
pub fn copy_setup_files(from: &Path, to: &Path, patterns: &[String]) -> Vec<String> {
    let mut copied = Vec::new();
    for pat in patterns.iter().filter(|p| valid_copy_pattern(p)) {
        let (dir, glob) = match pat.rfind('/') {
            Some(i) => (&pat[..i], &pat[i + 1..]),
            None => ("", pat.as_str()),
        };
        let src_dir = if dir.is_empty() {
            from.to_path_buf()
        } else {
            from.join(dir)
        };
        let Ok(rd) = fs::read_dir(&src_dir) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .flatten()
            .filter(|e| {
                // symlink_metadata: a link is never followed out of the checkout.
                e.path()
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= SETUP_FILE_BYTES_MAX)
            })
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| glob_match(glob, n))
            .collect();
        names.sort();
        for name in names {
            if copied.len() >= SETUP_FILES_MAX {
                return copied;
            }
            let rel = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            let dest = to.join(&rel);
            if dest.symlink_metadata().is_ok() || copied.contains(&rel) {
                continue;
            }
            if let Some(parent) = dest.parent() {
                if fs::create_dir_all(parent).is_err() {
                    continue;
                }
            }
            if fs::copy(src_dir.join(&name), &dest).is_ok() {
                copied.push(rel);
            }
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn suggests_the_install_of_each_ecosystem_from_its_lockfile() {
        let s = |n: &[&str]| suggest_setup_command(&names(n));
        assert_eq!(
            s(&["package.json", "bun.lock"]).as_deref(),
            Some("bun install")
        );
        assert_eq!(
            s(&["package.json", "package-lock.json"]).as_deref(),
            Some("npm ci")
        );
        assert_eq!(
            s(&["pnpm-lock.yaml", "package.json"]).as_deref(),
            Some("pnpm install --frozen-lockfile")
        );
        assert_eq!(s(&["yarn.lock"]).as_deref(), Some("yarn install"));
        assert_eq!(s(&["package.json"]).as_deref(), Some("npm install"));
        // Laravel: PHP and JS both.
        assert_eq!(
            s(&["composer.lock", "package-lock.json"]).as_deref(),
            Some("npm ci && composer install")
        );
        assert_eq!(s(&["Gemfile.lock"]).as_deref(), Some("bundle install"));
        assert_eq!(s(&["uv.lock"]).as_deref(), Some("uv sync"));
        assert_eq!(s(&["Cargo.lock", "README.md"]), None);
    }

    #[test]
    fn patterns_stay_inside_the_checkout() {
        for ok in [".env*", ".env", "apps/web/.env.local", "config/*.local.php"] {
            assert!(valid_copy_pattern(ok), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            ".git/config",
            "C:\\x",
            "*/x",
            "[ab]",
        ] {
            assert!(!valid_copy_pattern(bad), "{bad}");
        }
        assert!(glob_match(".env*", ".env") && glob_match(".env*", ".env.local"));
        assert!(glob_match("?.txt", "a.txt") && !glob_match("?.txt", "ab.txt"));
        assert!(!glob_match("*", ".git") && !glob_match(".env*", "x.env"));
    }

    #[test]
    fn copies_matching_files_once_and_never_overwrites() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("main"), t.path().join("wt"));
        fs::create_dir_all(from.join("apps/web")).unwrap();
        fs::create_dir_all(from.join(".env.d")).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join(".env"), "A=1\n").unwrap();
        fs::write(from.join(".env.local"), "B=2\n").unwrap();
        fs::write(from.join("apps/web/.env"), "C=3\n").unwrap();
        fs::write(from.join("README"), "r\n").unwrap();
        fs::write(to.join(".env.local"), "mine\n").unwrap();
        fs::write(
            from.join("big.env"),
            vec![b'x'; SETUP_FILE_BYTES_MAX as usize + 1],
        )
        .unwrap();
        let pats = names(&[
            ".env*",
            "apps/web/.env*",
            "*.env",
            "../escape",
            "missing/.env",
        ]);
        let copied = copy_setup_files(&from, &to, &pats);
        // The folder `.env.d`, the worktree's own .env.local and the too-big file are skipped.
        assert_eq!(copied, [".env", "apps/web/.env"]);
        assert_eq!(fs::read_to_string(to.join(".env")).unwrap(), "A=1\n");
        assert_eq!(fs::read_to_string(to.join(".env.local")).unwrap(), "mine\n");
        assert_eq!(
            fs::read_to_string(to.join("apps/web/.env")).unwrap(),
            "C=3\n"
        );
        assert!(!to.join("big.env").exists() && !to.join("README").exists());
        // Again: nothing new.
        assert!(copy_setup_files(&from, &to, &pats).is_empty());
    }
}
