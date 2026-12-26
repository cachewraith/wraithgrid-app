//! New, rename and delete in the tree. Each works only on a path inside the project's folder,
//! links on the way followed, and never over something that is there.

use std::fs;
use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use crate::place;

/// Why `name` can't name a file or folder here; `windows` has more rules.
pub fn name_problem(name: &str, windows: bool) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some(t!("Type a name."));
    }
    if name.contains('/') || name.contains('\0') || (windows && name.contains('\\')) {
        return Some(t!("A name can\u{2019}t have a slash in it."));
    }
    if matches!(name, "." | "..") || name.eq_ignore_ascii_case(".git") {
        return Some(t!("That name is taken."));
    }
    if name.len() > 255 {
        return Some(t!("That name is too long."));
    }
    if windows {
        if name.contains(['<', '>', ':', '"', '|', '?', '*']) || name.chars().any(char::is_control)
        {
            return Some(t!("Windows doesn’t allow <>:\"|?* in a name."));
        }
        if name.ends_with(['.', ' ']) {
            return Some(t!(
                "On Windows a name can\u{2019}t end with a dot or a space."
            ));
        }
        let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
        let numbered = |p: &str| {
            stem.strip_prefix(p)
                .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
        };
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || numbered("COM")
            || numbered("LPT")
        {
            return Some(t!("Windows keeps that name for itself."));
        }
    }
    None
}

/// The folder `rel` as it really is, still inside the project.
fn folder(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let dir = place::join(root, rel).ok_or(t!("That is not in this project."))?;
    let real = place::real(root, &dir).map_err(|_| t!("That folder is not there any more."))?;
    if real.outside {
        return Err(t!("That folder is a link out of this project.").into());
    }
    if !real.path.is_dir() {
        return Err(t!("That is not a folder.").into());
    }
    Ok(real.path)
}

/// Where the entry `rel` itself is (a link: the link, not what it leads to).
fn entry(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() {
        return Err(t!("That is the project\u{2019}s own folder.").into());
    }
    let path = folder(root, place::parent(rel))?.join(place::name(rel));
    fs::symlink_metadata(&path).map_err(|_| t!("This is not there any more."))?;
    Ok(path)
}

/// Makes an empty file, or a folder, in `dir`; its path from the project's folder.
pub fn create(root: &Path, dir: &str, name: &str, as_dir: bool) -> Result<String, String> {
    if let Some(p) = name_problem(name, cfg!(windows)) {
        return Err(p.into());
    }
    let path = folder(root, dir)?.join(name);
    let made = if as_dir {
        fs::create_dir(&path)
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map(drop)
    };
    made.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => t!("{name} is there already.", name = name),
        _ => t!("Could not make {name}: {e}", name = name, e = e),
    })?;
    Ok(place::child(dir, name))
}

/// Gives a file or folder another name in the same folder; its new path.
pub fn rename(root: &Path, rel: &str, name: &str) -> Result<String, String> {
    if let Some(p) = name_problem(name, cfg!(windows)) {
        return Err(p.into());
    }
    let from = entry(root, rel)?;
    let to = from.with_file_name(name);
    if from == to {
        return Ok(rel.to_string());
    }
    // On a disk that ignores case, `Readme` is there under its old name `README`.
    let old = place::name(rel);
    let only_case = old != name && old.to_lowercase() == name.to_lowercase() && same(&from, &to);
    if !only_case && fs::symlink_metadata(&to).is_ok() {
        return Err(t!("{name} is there already.", name = name));
    }
    fs::rename(&from, &to).map_err(|e| t!("Could not rename {old}: {e}", old = old, e = e))?;
    Ok(place::child(place::parent(rel), name))
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((dunce::canonicalize(a), dunce::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Moves a file or folder to the system's trash with `bin` ([`system_trash`]). Never deletes
/// it for good: with no trash to take it, it stays.
pub fn trash(
    root: &Path,
    rel: &str,
    bin: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let path = entry(root, rel)?;
    bin(&path).map_err(|e| {
        t!(
            "Could not move {name} to the trash: {e}",
            name = place::name(rel),
            e = e
        )
    })
}

pub fn system_trash(path: &Path) -> Result<(), String> {
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut bin = trash::TrashContext::default();
    // Asking Finder instead needs the user's permission to control it, and plays a sound.
    #[cfg(target_os = "macos")]
    trash::macos::TrashContextExtMacos::set_delete_method(
        &mut bin,
        trash::macos::DeleteMethod::NsFileManager,
    );
    bin.delete(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "a").unwrap();
        (dir, root)
    }

    #[test]
    fn names_are_checked_as_each_system_wants() {
        for bad in ["", "  ", "a/b", ".", "..", ".git", ".GIT", "a\0"] {
            assert!(name_problem(bad, false).is_some(), "{bad:?}");
        }
        for ok in ["a.rs", ".env", ".gitignore", "a:b", "nul", "x ", "a\\b"] {
            assert_eq!(name_problem(ok, false), None, "{ok:?}");
        }
        for bad in ["a:b", "nul", "NUL.txt", "com1", "x ", "x.", "a?", "a\\b"] {
            assert!(name_problem(bad, true).is_some(), "{bad:?}");
        }
        for ok in ["a.rs", "console.rs", "com10", "community", ".env"] {
            assert_eq!(name_problem(ok, true), None, "{ok:?}");
        }
    }

    #[test]
    fn new_files_and_folders_never_replace_one() {
        let (_d, root) = project();
        assert_eq!(create(&root, "src", "b.rs", false).unwrap(), "src/b.rs");
        assert_eq!(create(&root, "", "docs", true).unwrap(), "docs");
        assert!(root.join("docs").is_dir());
        assert!(create(&root, "src", "a.rs", false).is_err());
        assert_eq!(fs::read_to_string(root.join("src/a.rs")).unwrap(), "a");
        assert!(create(&root, "gone", "x", false).is_err());
        assert!(create(&root, "..", "x", false).is_err());
    }

    #[test]
    fn a_rename_stays_in_its_folder_and_never_over_a_file() {
        let (_d, root) = project();
        fs::write(root.join("src/b.rs"), "b").unwrap();
        assert!(rename(&root, "src/a.rs", "b.rs").is_err());
        assert!(rename(&root, "src/a.rs", "../a.rs").is_err());
        assert!(rename(&root, "", "x").is_err());
        assert_eq!(rename(&root, "src/a.rs", "A.rs").unwrap(), "src/A.rs");
        assert_eq!(rename(&root, "src", "lib").unwrap(), "lib");
        assert_eq!(fs::read_to_string(root.join("lib/b.rs")).unwrap(), "b");
    }

    #[test]
    fn delete_goes_to_the_trash_and_stays_when_there_is_none() {
        let (d, root) = project();
        let bin = d.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let take =
            |p: &Path| fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string());
        trash(&root, "src/a.rs", &take).unwrap();
        assert!(bin.join("a.rs").exists() && !root.join("src/a.rs").exists());
        assert!(trash(&root, "src", &|_| Err("no trash".into())).is_err());
        assert!(root.join("src").exists());
        assert!(trash(&root, "", &take).is_err());
        assert!(trash(&root, "../bin", &take).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_done_through_a_link_out_of_the_project() {
        let (d, root) = project();
        let out = d.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("x"), "x").unwrap();
        std::os::unix::fs::symlink(&out, root.join("link")).unwrap();
        let none = |_: &Path| -> Result<(), String> { panic!("reached the trash") };
        assert!(create(&root, "link", "y", false).is_err());
        assert!(rename(&root, "link/x", "y").is_err());
        assert!(trash(&root, "link/x", &none).is_err());
        // The link itself is the project's own.
        assert_eq!(rename(&root, "link", "link2").unwrap(), "link2");
        assert!(out.join("x").exists());
    }
}
