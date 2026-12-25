//! Reading a project's files for a plugin (`files.read`, ADR 0007 sections 4 and 5). A request
//! names a project and a path in it. What is checked is the file that was *opened*: its real
//! path, its kind and its other names, so a link swapped in between two steps changes nothing.

use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use wraithgrid_git::draft::may_hold_secrets;

pub const FILE_MAX: usize = 1024 * 1024;
pub const NAMES_MAX: usize = 2000;

/// More names that never go to a plugin: sign-ins of tools that sit in a project.
const NEVER: [&str; 12] = [
    ".git",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    ".netrc",
    "_netrc",
    ".mcp.json",
    ".git-credentials",
    ".claude.json",
    "auth.json",
    "credentials",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    pub dir: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum No {
    /// It isn't there, or a plugin can't have it: one answer for both, so a plugin doesn't
    /// learn which secret files there are.
    Missing,
    TooLarge,
}

/// Where the plugin may look: one project's folder, without the places it never gets.
pub struct Root<'a> {
    pub dir: &'a Path,
    pub never: &'a [PathBuf],
}

/// Whether a project can be granted at all: not one that is, holds or lies in a place no
/// plugin gets (the home folder, an account's folder). `open` are folders in such places that
/// are fine all the same: worktrees made for a chosen project.
pub fn may_grant(dir: &Path, never: &[PathBuf], open: &[PathBuf]) -> bool {
    let Ok(dir) = dunce::canonicalize(dir) else {
        return false;
    };
    if !dir.is_dir() || dir.parent().is_none() {
        return false;
    }
    let real = |p: &PathBuf| dunce::canonicalize(p).unwrap_or_else(|_| p.clone());
    let in_open = open
        .iter()
        .map(real)
        .any(|o| dir != o && dir.starts_with(o));
    !never
        .iter()
        .map(real)
        .any(|n| n.starts_with(&dir) || (dir.starts_with(&n) && !in_open))
}

/// A path the plugin wrote, as parts; None when it leaves the folder or names a secret.
fn parts(rel: &str) -> Option<PathBuf> {
    if rel.len() > 4096 || rel.contains(['\0', '\\', ':']) {
        return None;
    }
    let mut out = PathBuf::new();
    for c in Path::new(rel).components() {
        match c {
            Component::CurDir => {}
            Component::Normal(n) => {
                if secret(n.to_str()?) {
                    return None;
                }
                out.push(n);
            }
            _ => return None,
        }
    }
    (!may_hold_secrets(&slashes(&out))).then_some(out)
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn secret(name: &str) -> bool {
    // Windows opens `.git.` and `.git ` as `.git`, and macOS doesn't look at capitals.
    let n = name.trim_end_matches(['.', ' ']).to_lowercase();
    NEVER.contains(&n.as_str())
}

impl Root<'_> {
    fn real(&self) -> Result<PathBuf, No> {
        dunce::canonicalize(self.dir).map_err(|_| No::Missing)
    }

    /// Whether git would leave the path out, by the rules of every folder above it.
    fn ignored(&self, root: &Path, rel: &Path) -> bool {
        if rel.as_os_str().is_empty() {
            return false;
        }
        let want = root.join(rel);
        let on_the_way = want.clone();
        !ignore::WalkBuilder::new(root)
            .hidden(false)
            .require_git(false)
            .follow_links(false)
            .max_depth(Some(rel.components().count()))
            .filter_entry(move |e| on_the_way.starts_with(e.path()))
            .build()
            .flatten()
            .any(|e| e.path() == want)
    }

    /// The real path of something under the root, if a plugin may have it.
    fn allowed(&self, real: &Path) -> bool {
        let Ok(root) = self.real() else {
            return false;
        };
        let Ok(rel) = real.strip_prefix(&root) else {
            return false;
        };
        let never = |n: &PathBuf| {
            let n = dunce::canonicalize(n).unwrap_or_else(|_| n.clone());
            // A chosen worktree lies in one of these; nothing under the root may.
            !root.starts_with(&n) && real.starts_with(n)
        };
        let named = rel.iter().all(|n| n.to_str().is_some_and(|n| !secret(n)));
        named && !may_hold_secrets(&slashes(rel)) && !self.never.iter().any(never)
    }

    /// The files and folders in one folder, and whether there were more.
    pub fn list(&self, rel: &str) -> Result<(Vec<Name>, bool), No> {
        let rel = parts(rel).ok_or(No::Missing)?;
        let root = self.real()?;
        let folder = dunce::canonicalize(root.join(&rel)).map_err(|_| No::Missing)?;
        if !folder.is_dir()
            || (folder != root && !self.allowed(&folder))
            || self.ignored(&root, folder.strip_prefix(&root).map_err(|_| No::Missing)?)
        {
            return Err(No::Missing);
        }
        let mut out = Vec::new();
        let mut more = false;
        let walk = ignore::WalkBuilder::new(&folder)
            .max_depth(Some(1))
            .hidden(false)
            .require_git(false)
            .follow_links(false)
            .build();
        for e in walk.flatten().filter(|e| e.depth() == 1) {
            // Links are left out: where they lead may change.
            let Some(ty) = e.file_type().filter(|t| t.is_dir() || t.is_file()) else {
                continue;
            };
            let (Some(name), true) = (e.file_name().to_str(), self.allowed(e.path())) else {
                continue;
            };
            if out.len() == NAMES_MAX {
                more = true;
                break;
            }
            out.push(Name {
                name: name.to_string(),
                dir: ty.is_dir(),
            });
        }
        out.sort_by(|a, b| (!a.dir, &a.name).cmp(&(!b.dir, &b.name)));
        Ok((out, more))
    }

    /// The bytes of one regular file.
    pub fn read(&self, rel: &str) -> Result<Vec<u8>, No> {
        let rel = parts(rel).ok_or(No::Missing)?;
        let root = self.real()?;
        let file = open(&root.join(rel)).map_err(|_| No::Missing)?;
        let meta = file.metadata().map_err(|_| No::Missing)?;
        // From here on only the open file counts, not the path that led to it.
        let real = path_of(&file).ok_or(No::Missing)?;
        let inside = real.strip_prefix(&root).map_err(|_| No::Missing)?;
        // A second name could be one outside the project, of a file it never gets.
        if !meta.is_file()
            || links(&file, &meta) != Some(1)
            || !self.allowed(&real)
            || self.ignored(&root, inside)
        {
            return Err(No::Missing);
        }
        if meta.len() > FILE_MAX as u64 {
            return Err(No::TooLarge);
        }
        let mut out = Vec::new();
        file.take(FILE_MAX as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|_| No::Missing)?;
        if out.len() > FILE_MAX {
            return Err(No::TooLarge);
        }
        Ok(out)
    }
}

#[cfg(unix)]
fn open(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    // A pipe or a device would hold the thread at `open`.
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(path)
}

#[cfg(not(unix))]
fn open(path: &Path) -> std::io::Result<File> {
    // `CON`, `COM1` and pipes are no files of a folder.
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    File::open(path)
}

#[cfg(unix)]
fn links(_: &File, meta: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt as _;
    Some(meta.nlink())
}

#[cfg(windows)]
fn links(file: &File, _: &std::fs::Metadata) -> Option<u64> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open for as long as `file` lives, and `info` is ours to fill.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    Some(u64::from(info.nNumberOfLinks))
}

#[cfg(target_os = "linux")]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd as _;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(target_os = "macos")]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::ffi::OsStringExt as _;
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes, a zero at their end, into `buf`.
    let r = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if r != 0 {
        return None;
    }
    buf.truncate(buf.iter().position(|b| *b == 0)?);
    dunce::canonicalize(PathBuf::from(std::ffi::OsString::from_vec(buf))).ok()
}

#[cfg(windows)]
fn path_of(file: &File) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED};
    let mut buf = vec![0u16; 32_768];
    // SAFETY: the handle is open for as long as `file` lives; the call writes into `buf` only.
    let n = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, FILE_NAME_NORMALIZED)
    } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let long = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    Some(dunce::simplified(&long).to_path_buf())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn path_of(_: &File) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_project_is_read_without_its_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in [".git", "src", "target", "secrets"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join(".gitignore"), "/target\n*.log\n").unwrap();
        for f in [
            "a.rs",
            "src/b.rs",
            ".env",
            ".env.local",
            "id.pem",
            ".npmrc",
            ".mcp.json",
            "x.log",
            "target/out.rs",
            "secrets/db.yml",
            ".git/config",
            "src/.netrc",
        ] {
            fs::write(root.join(f), f).unwrap();
        }
        let r = Root {
            dir: root,
            never: &[],
        };
        let names = |rel: &str| -> Vec<String> {
            r.list(rel).unwrap().0.into_iter().map(|n| n.name).collect()
        };
        assert_eq!(names(""), ["src", ".gitignore", "a.rs"]);
        assert_eq!(names("src"), ["b.rs"]);
        assert_eq!(r.read("src/b.rs").unwrap(), b"src/b.rs");
        assert_eq!(r.read("./a.rs").unwrap(), b"a.rs");
        for bad in [
            ".env",
            ".env.local",
            "id.pem",
            ".npmrc",
            ".mcp.json",
            "x.log",
            "target/out.rs",
            "secrets/db.yml",
            ".git/config",
            ".GIT/config",
            ".git./config",
            "src/.netrc",
            "../a.rs",
            "/etc/passwd",
            "src",
            "src/../../x",
            "missing",
            "a.rs:stream",
            "",
        ] {
            assert_eq!(r.read(bad), Err(No::Missing), "{bad}");
        }
        assert!(r.list("target").is_err() && r.list(".git").is_err() && r.list("..").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_and_other_names_lead_nowhere() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let (root, out) = (dir.path().join("p"), dir.path().join("out"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("key"), "secret").unwrap();
        fs::write(root.join(".env"), "secret").unwrap();
        symlink(out.join("key"), root.join("a")).unwrap();
        symlink(&out, root.join("folder")).unwrap();
        symlink(root.join(".env"), root.join("inside")).unwrap();
        fs::hard_link(out.join("key"), root.join("hard")).unwrap();
        let fifo = std::ffi::CString::new(root.join("pipe").to_str().unwrap()).unwrap();
        // SAFETY: a path of ours, ended with a zero.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let r = Root {
            dir: &root,
            never: &[],
        };
        for bad in ["a", "folder/key", "inside", "hard", "pipe"] {
            assert_eq!(r.read(bad), Err(No::Missing), "{bad}");
        }
        assert!(r.list("folder").is_err());
        // A place no plugin gets, inside the project.
        fs::create_dir_all(root.join("accounts")).unwrap();
        fs::write(root.join("accounts/x"), "x").unwrap();
        let never = [root.join("accounts")];
        let r = Root {
            dir: &root,
            never: &never,
        };
        assert_eq!(r.read("accounts/x"), Err(No::Missing));
        assert!(r.list("accounts").is_err());
    }

    #[test]
    fn a_large_file_is_not_cut_in_silence() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("big"), vec![b'x'; FILE_MAX + 1]).unwrap();
        let r = Root {
            dir: dir.path(),
            never: &[],
        };
        assert_eq!(r.read("big"), Err(No::TooLarge));
    }

    #[test]
    fn the_home_folder_is_no_project_to_grant() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        for d in [
            ".claude",
            "code/app",
            ".wraithgrid/worktrees/app/one",
            ".wraithgrid/accounts",
        ] {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        let never = [home.join(".claude"), home.join(".wraithgrid")];
        let open = [home.join(".wraithgrid/worktrees")];
        let may = |d: &str| may_grant(&home.join(d), &never, &open);
        assert!(may("code/app") && may("code") && may(".wraithgrid/worktrees/app/one"));
        assert!(!may("") && !may(".claude") && !may(".wraithgrid"));
        assert!(!may(".wraithgrid/accounts") && !may(".wraithgrid/worktrees") && !may("gone"));
    }
}
