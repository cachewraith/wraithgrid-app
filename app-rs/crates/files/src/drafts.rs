//! Text typed and not saved when the app quits: kept in one file in the app's own folder and
//! there again the next time its folder is shown. What the disk had is kept with it, so a file
//! that changed in between still asks before anything is written over.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One file's unsaved text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub path: PathBuf,
    pub text: String,
    /// The disk content it was typed over, a byte a character (`\u{0}`\u{2013}`\u{ff}`).
    base: String,
}

impl Draft {
    pub fn new(path: &Path, text: String, base: &[u8]) -> Draft {
        Draft {
            path: path.to_path_buf(),
            text,
            base: base.iter().map(|b| char::from(*b)).collect(),
        }
    }

    pub fn base(&self) -> Vec<u8> {
        self.base.chars().map(|c| c as u8).collect()
    }
}

type All = BTreeMap<PathBuf, Vec<Draft>>;

fn read(file: &Path) -> All {
    fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// What was left unsaved in `root`.
pub fn of(file: &Path, root: &Path) -> Vec<Draft> {
    read(file).remove(root).unwrap_or_default()
}

/// Keeps the drafts of the folders shown in this run (`now`; an empty list for one with none
/// left); those of other folders stay as they are.
pub fn keep(file: &Path, now: Vec<(PathBuf, Vec<Draft>)>) -> std::io::Result<()> {
    let before = read(file);
    let mut all = before.clone();
    for (root, drafts) in now {
        if drafts.is_empty() {
            all.remove(&root);
        } else {
            all.insert(root, drafts);
        }
    }
    if all == before {
        return Ok(());
    }
    if all.is_empty() {
        return fs::remove_file(file);
    }
    // The user's only copy, and maybe a secret: whole or not at all, and theirs alone.
    let tmp = file.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(&serde_json::to_vec(&all)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_text_is_there_the_next_time() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("unsaved.json");
        let (a, b) = (PathBuf::from("/a"), PathBuf::from("/b"));
        // Nothing unsaved, nothing written.
        keep(&file, vec![(a.clone(), vec![])]).unwrap();
        assert!(!file.exists());
        let bytes: Vec<u8> = (0..=255).collect();
        let one = Draft::new(Path::new("/a/x"), "mine \u{1780}".into(), &bytes);
        keep(&file, vec![(a.clone(), vec![one.clone()])]).unwrap();
        assert_eq!(of(&file, &a), std::slice::from_ref(&one));
        assert_eq!(of(&file, &a)[0].base(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Another folder's stay until that folder is shown and has none.
        let two = Draft::new(Path::new("/b/y"), String::new(), b"");
        keep(&file, vec![(b.clone(), vec![two.clone()])]).unwrap();
        assert_eq!(of(&file, &a), [one]);
        keep(&file, vec![(a.clone(), vec![])]).unwrap();
        assert_eq!((of(&file, &a), of(&file, &b)), (vec![], vec![two]));
        keep(&file, vec![(b, vec![])]).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_broken_file_is_no_drafts() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("unsaved.json");
        fs::write(&file, "{").unwrap();
        assert!(of(&file, Path::new("/a")).is_empty());
    }
}
