//! Files that came with a message: kept in a private folder of the user-data folder, within a
//! limit, under names of our own; and the files of a project a conversation may be sent.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::FILE_MAX;

/// All received files together; the oldest go first.
const TOTAL_MAX: u64 = 500 * 1024 * 1024;
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The sender's name for a file as one that is safe here: no folders, no hidden file, nothing a
/// system gives a meaning.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches('.');
    // The end has the extension.
    let skip = clean.chars().count().saturating_sub(60);
    let short: String = clean.chars().skip(skip).collect();
    if short.is_empty() {
        "file".into()
    } else {
        short
    }
}

/// Saves a received file, readable only to the user.
pub fn keep(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(dir)?;
    prune(dir, bytes.len() as u64, SystemTime::now());
    let path = dir.join(format!("{}-{}", crate::text::random_id(), safe_name(name)));
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let mut f = open.open(&path)?;
    io::Write::write_all(&mut f, bytes)?;
    f.sync_all()?;
    Ok(path)
}

/// Old files go, then the oldest until `coming` more bytes fit.
fn prune(dir: &Path, coming: u64, now: SystemTime) {
    let Ok(list) = fs::read_dir(dir) else { return };
    let mut all: Vec<(SystemTime, u64, PathBuf)> = list
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    all.sort();
    let mut total: u64 = all.iter().map(|f| f.1).sum::<u64>() + coming;
    for (at, size, path) in all {
        let old = now.duration_since(at).is_ok_and(|d| d > KEPT_FOR);
        if (old || total > TOTAL_MAX) && fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

/// The file at `path` in the project folder `root`: links are followed first, and what is not
/// inside then, or not a plain file, or too large, is refused.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let gone = || {
        format!(
            "There is no file \u{201c}{}\u{201d} in this project.",
            crate::text::line(path, 200)
        )
    };
    let root = fs::canonicalize(root).map_err(|_| gone())?;
    let file = fs::canonicalize(root.join(path.trim())).map_err(|_| gone())?;
    if !file.starts_with(&root) {
        return Err("Only files inside the chat\u{2019}s project folder can be sent.".into());
    }
    let m = fs::metadata(&file).map_err(|_| gone())?;
    if !m.is_file() {
        return Err("That is a folder. Name one file.".into());
    }
    if m.len() > FILE_MAX {
        return Err("That file is over 20 MB, too large to send here.".into());
    }
    if m.len() == 0 {
        return Err("That file is empty.".into());
    }
    Ok(file)
}

const IMAGES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

pub fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| IMAGES.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// The project's images an answer shows (`![…](shot.png)`), at most four.
pub fn images_in(root: &Path, markdown: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for part in markdown.split("![").skip(1) {
        let Some(path) = part
            .split_once("](")
            .filter(|(alt, _)| !alt.contains('\n'))
            .and_then(|(_, rest)| rest.split_once(')'))
            .map(|(p, _)| p.trim().trim_matches(['<', '>']))
        else {
            continue;
        };
        if !is_image(path) || path.contains("://") {
            continue;
        }
        if let Ok(f) = inside(root, path) {
            if out.len() < 4 && !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_senders_name_cannot_choose_the_folder() {
        assert_eq!(safe_name("../../.bashrc"), "bashrc");
        assert_eq!(safe_name("C:\\x\\con:a b?.txt"), "con_a_b_.txt");
        assert_eq!(safe_name("..."), "file");
        assert!(safe_name(&("a".repeat(300) + ".pdf")).ends_with("a.pdf"));
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("files");
        let p = keep(&folder, "../evil.sh", b"x").unwrap();
        assert_eq!(p.parent().unwrap(), folder);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&folder), mode(&p)), (0o700, 0o600));
        }
    }

    #[test]
    fn old_files_go() {
        let dir = tempfile::tempdir().unwrap();
        let p = keep(dir.path(), "a.txt", b"x").unwrap();
        prune(dir.path(), 0, SystemTime::now() + Duration::from_secs(60));
        assert!(p.exists());
        prune(dir.path(), 0, SystemTime::now() + KEPT_FOR * 2);
        assert!(!p.exists());
        let p = keep(dir.path(), "a.txt", b"x").unwrap();
        prune(dir.path(), TOTAL_MAX, SystemTime::now());
        assert!(!p.exists());
    }

    #[test]
    fn only_files_of_the_project_are_sent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/a.png"), b"x").unwrap();
        fs::write(dir.path().join("secret.png"), b"x").unwrap();
        assert!(inside(&root, "out/a.png").is_ok());
        assert!(inside(&root, "../secret.png")
            .unwrap_err()
            .contains("inside"));
        let outside = dir.path().join("secret.png");
        assert!(inside(&root, &outside.to_string_lossy()).is_err());
        assert!(inside(&root, "out").unwrap_err().contains("folder"));
        assert!(inside(&root, "nope").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link.png")).unwrap();
            assert!(inside(&root, "link.png").is_err());
        }
        let said = "See ![a](out/a.png), ![b](../secret.png) ![c](https://x.example/c.png) ![a](out/a.png)";
        assert_eq!(images_in(&root, said).len(), 1);
    }
}
