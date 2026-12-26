//! One folder's files and folders, read when it is opened: never the whole project at once, so
//! a repository of any size opens as fast as its biggest folder. Ignored files are left out the
//! way git does (`.gitignore` here and above, `.git/info/exclude`, the user's own), but a file
//! git tracks shows even when a rule matches it.

use std::collections::BTreeSet;
use std::path::Path;
use wraithgrid_i18n::t;

use wraithgrid_git::GitRunner;

use crate::place;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub link: Option<Link>,
}

/// Where a symbolic link leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Inside,
    /// Out of the project's folder: writing through it asks first.
    Outside,
    Broken,
}

/// The folder `rel` of `root`: folders first, then by name. `kept`: paths git tracks though a
/// rule ignores them ([`tracked_ignored`]).
pub fn list(root: &Path, rel: &str, kept: &BTreeSet<String>) -> Result<Vec<Entry>, String> {
    let folder = place::join(root, rel).ok_or(t!("That folder is not in this project."))?;
    std::fs::read_dir(&folder).map_err(|e| e.to_string())?;
    let mut out: Vec<Entry> = ignore::WalkBuilder::new(&folder)
        .max_depth(Some(1))
        .hidden(false)
        .ignore(false)
        .follow_links(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build()
        .flatten()
        .filter(|e| e.depth() == 1)
        .filter_map(|e| entry(root, &folder, e.file_name().to_str()?))
        .collect();
    let inside = if rel.is_empty() {
        String::new()
    } else {
        format!("{rel}/")
    };
    let mut last = "";
    for path in kept.range(inside.clone()..) {
        let Some(rest) = path.strip_prefix(&inside) else {
            break;
        };
        let name = rest.split('/').next().unwrap_or(rest);
        if name != last && !out.iter().any(|e| e.name == name) {
            out.extend(entry(root, &folder, name));
        }
        last = name;
    }
    out.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase(), e.name.clone()));
    Ok(out)
}

fn entry(root: &Path, folder: &Path, name: &str) -> Option<Entry> {
    let path = folder.join(name);
    let ty = std::fs::symlink_metadata(&path).ok()?.file_type();
    let (dir, link) = if ty.is_symlink() {
        match place::real(root, &path) {
            Ok(r) if r.outside => (r.path.is_dir(), Some(Link::Outside)),
            Ok(r) => (r.path.is_dir(), Some(Link::Inside)),
            Err(_) => (false, Some(Link::Broken)),
        }
    } else {
        (ty.is_dir(), None)
    };
    Some(Entry {
        name: name.to_string(),
        dir,
        link,
    })
}

/// Files git tracks although an ignore rule matches them, from `root`. Usually none.
pub fn tracked_ignored(git: &dyn GitRunner, root: &Path) -> BTreeSet<String> {
    let args = ["ls-files", "-c", "-i", "--exclude-standard", "-z"];
    git.run(&args, root, false)
        .unwrap_or_default()
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn names(e: &[Entry]) -> Vec<&str> {
        e.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn a_folder_lists_folders_first_without_ignored_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in [".git", "src", "target", "Docs", "src/gen"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join(".gitignore"), "/target\n*.log\n/src/gen/*.rs\n").unwrap();
        for f in [
            "b.rs",
            "A.md",
            "x.log",
            "src/a.rs",
            "src/y.log",
            "src/gen/k.rs",
            "src/gen/n.txt",
        ] {
            fs::write(root.join(f), "").unwrap();
        }
        let none = BTreeSet::new();
        let top = list(root, "", &none).unwrap();
        assert_eq!(names(&top), ["Docs", "src", ".gitignore", "A.md", "b.rs"]);
        assert!(top[0].dir && !top[3].dir);
        // The rules of the folders above hold in a folder below.
        assert_eq!(names(&list(root, "src", &none).unwrap()), ["gen", "a.rs"]);
        assert_eq!(names(&list(root, "src/gen", &none).unwrap()), ["n.txt"]);
        // Tracked all the same: shown, with the folder it is in.
        let kept = ["src/gen/k.rs", "target/keep/a"].map(String::from).into();
        assert_eq!(
            names(&list(root, "src/gen", &kept).unwrap()),
            ["k.rs", "n.txt"]
        );
        assert!(names(&list(root, "", &kept).unwrap()).contains(&"target"));
    }

    #[test]
    fn a_folder_outside_or_gone_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let none = BTreeSet::new();
        assert!(list(dir.path(), "../..", &none).is_err());
        assert!(list(dir.path(), "gone", &none).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_say_where_they_lead() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("in")).unwrap();
        for (to, at) in [
            (dir.path().to_path_buf(), "out"),
            (root.join("in"), "same"),
            (root.join("nope"), "broken"),
        ] {
            std::os::unix::fs::symlink(to, root.join(at)).unwrap();
        }
        let l = list(&root, "", &BTreeSet::new()).unwrap();
        let of = |n: &str| {
            l.iter()
                .find(|e| e.name == n)
                .map(|e| (e.dir, e.link))
                .unwrap()
        };
        assert_eq!(of("out"), (true, Some(Link::Outside)));
        assert_eq!(of("same"), (true, Some(Link::Inside)));
        assert_eq!(of("broken"), (false, Some(Link::Broken)));
        assert_eq!(of("in"), (true, None));
    }
}
