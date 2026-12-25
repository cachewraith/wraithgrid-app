//! Which paths belong to the project: a file is named by its path from the project's folder
//! with `/` (as git writes it), and what is on disk may still lead out through a link.

use std::path::{Component, Path, PathBuf};

/// `path` from `root`, with `/`; None when it isn't inside. By name only: links are not
/// followed. `.` and `..` are worked out first.
pub fn rel_of(root: &Path, path: &Path) -> Option<String> {
    let (root, path) = (flat(root)?, flat(path)?);
    let rest = path.strip_prefix(&root).ok()?;
    let parts: Option<Vec<&str>> = rest
        .components()
        .map(|c| match c {
            Component::Normal(n) => n.to_str(),
            _ => None,
        })
        .collect();
    parts.map(|p| p.join("/"))
}

/// The path without `.` and `..`; None when `..` climbs past its start.
fn flat(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    return None;
                }
                out.pop();
            }
            c => out.push(c),
        }
    }
    Some(out)
}

/// `rel` under `root`, part by part; None for one that names something outside (`..`, an
/// absolute path, a drive).
pub fn join(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    if rel.is_empty() {
        return Some(out);
    }
    for part in rel.split('/') {
        let mut parts = Path::new(part).components();
        match (parts.next(), parts.next()) {
            (Some(Component::Normal(p)), None) if p == part => out.push(part),
            _ => return None,
        }
    }
    Some(out)
}

/// Where a path really is, links followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Real {
    pub path: PathBuf,
    /// Not under the project's folder: through a link, or named from outside.
    pub outside: bool,
}

/// Follows every link on the way to `path` (which must exist).
pub fn real(root: &Path, path: &Path) -> std::io::Result<Real> {
    let root = dunce::canonicalize(root)?;
    let path = dunce::canonicalize(path)?;
    let outside = !path.starts_with(&root);
    Ok(Real { path, outside })
}

/// The folder part of `rel` (`src/` of `src/a.rs`), empty at the top.
pub fn parent(rel: &str) -> &str {
    rel.rfind('/').map_or("", |i| &rel[..i])
}

pub fn name(rel: &str) -> &str {
    rel.rfind('/').map_or(rel, |i| &rel[i + 1..])
}

/// `name` in the folder `dir` (empty: the top).
pub fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// `rel` is `dir` or in it.
pub fn within(rel: &str, dir: &str) -> bool {
    dir.is_empty()
        || rel == dir
        || rel
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Every folder above `rel`, the top first (without the top itself).
pub fn above(rel: &str) -> impl Iterator<Item = &str> {
    rel.match_indices('/').map(|(i, _)| &rel[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_from_the_root() {
        let root = Path::new("/p/app");
        assert_eq!(
            rel_of(root, Path::new("/p/app/src/a.rs")).unwrap(),
            "src/a.rs"
        );
        assert_eq!(rel_of(root, Path::new("/p/app/x/../a.rs")).unwrap(), "a.rs");
        assert_eq!(rel_of(root, Path::new("/p/app")).unwrap(), "");
        assert_eq!(rel_of(root, Path::new("/p/apple/a.rs")), None);
        assert_eq!(rel_of(root, Path::new("/p/app/../b.rs")), None);
        assert_eq!(rel_of(root, Path::new("/../../p/app/a")), None);
    }

    #[test]
    fn nothing_joins_its_way_out() {
        let root = Path::new("/p");
        assert_eq!(join(root, "src/a.rs").unwrap(), Path::new("/p/src/a.rs"));
        assert_eq!(join(root, "").unwrap(), Path::new("/p"));
        for bad in ["..", "a/../../b", "/etc/passwd", "a//b", "./a", "a/"] {
            assert_eq!(join(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn names_and_folders() {
        assert_eq!((parent("a/b/c"), name("a/b/c")), ("a/b", "c"));
        assert_eq!((parent("c"), name("c")), ("", "c"));
        assert_eq!(
            (child("", "c"), child("a", "c")),
            ("c".into(), "a/c".into())
        );
        assert_eq!(above("a/b/c").collect::<Vec<_>>(), ["a", "a/b"]);
        assert!(within("a/b", "a") && within("a", "a") && within("a", ""));
        assert!(!within("ab", "a"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        std::fs::create_dir_all(root.join("in")).unwrap();
        std::fs::write(dir.path().join("out.txt"), "x").unwrap();
        std::fs::write(root.join("in/a.txt"), "x").unwrap();
        let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, root.join(at)).unwrap();
        link(&dir.path().join("out.txt"), "leaves.txt");
        link(&root.join("in/a.txt"), "stays.txt");
        link(dir.path(), "up");
        assert!(real(&root, &root.join("leaves.txt")).unwrap().outside);
        assert!(real(&root, &root.join("up/out.txt")).unwrap().outside);
        assert!(!real(&root, &root.join("stays.txt")).unwrap().outside);
        assert!(real(&root, &root.join("gone")).is_err());
    }
}
