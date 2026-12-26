//! Where Beekumi keeps its files. Until 2026-12 the app was called Wraithgrid; whoever used it then
//! has their files under that name, and they stay there: git worktrees and the accounts' config
//! folders are known by their full path (to git, and to the CLIs' own sign-ins), so moving them
//! would break both. Only someone without the old folders gets the new ones.

use std::path::{Path, PathBuf};

const DIR: &str = ".beekumi";
const OLD_DIR: &str = ".wraithgrid";
const DATA: &str = "beekumi";
const OLD_DATA: &str = "wraithgrid";

/// What makes one of the folders in the home directory somebody's own. `bin` is not here: another
/// computer's Beekumi leaves its host there (remote panes), which says nothing about this one.
const OWN: &[&str] = &[
    "accounts",
    "worktrees",
    "shared",
    "themes",
    "mods",
    "models",
];

/// `.beekumi`, or `.wraithgrid` where only that one is in use.
pub fn dir_name(home: &Path) -> &'static str {
    let used = |dir: &str| OWN.iter().any(|sub| home.join(dir).join(sub).is_dir());
    if !used(DIR) && used(OLD_DIR) {
        OLD_DIR
    } else {
        DIR
    }
}

/// `~/.beekumi`: accounts, worktrees, themes, mods and voice models.
pub fn dir(home: &Path) -> PathBuf {
    home.join(dir_name(home))
}

/// The settings folder in the system's place for them (`~/.config`, `%APPDATA%`…).
pub fn data_dir(app_data: &Path) -> PathBuf {
    let (new, old) = (app_data.join(DATA), app_data.join(OLD_DATA));
    if !new.join("config.json").is_file() && old.is_dir() {
        old
    } else {
        new
    }
}

/// What follows `~/.beekumi/` (or the old name) in a path kept home-relative, `/` or `\`.
pub fn tail(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(['~'])?.strip_prefix(['/', '\\'])?;
    [DIR, OLD_DIR]
        .iter()
        .find_map(|d| rest.strip_prefix(d)?.strip_prefix(['/', '\\']))
}

/// The name in the background host's socket. A host started by a Wraithgrid is found again after
/// the update, so its agents keep running.
pub fn socket_name(user_data: &Path) -> &'static str {
    let old = user_data
        .components()
        .any(|c| c.as_os_str() == OLD_DATA || c.as_os_str() == OLD_DIR);
    if old {
        OLD_DATA
    } else {
        DATA
    }
}

/// `BEEKUMI_<X>` for every `WRAITHGRID_<X>` that has none: people's scripts, and panes a
/// Wraithgrid started. First thing in `main`, before there are other threads.
pub fn adopt_old_env() {
    for (key, value) in std::env::vars_os() {
        let Some(rest) = key.to_str().and_then(|k| k.strip_prefix("WRAITHGRID_")) else {
            continue;
        };
        let new = format!("BEEKUMI_{rest}");
        if std::env::var_os(&new).is_none() {
            std::env::set_var(new, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_folder_in_use_stays_in_use() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        assert_eq!(dir_name(home), ".beekumi");
        // Another computer's host is not a reason to stay with the old name.
        fs::create_dir_all(home.join(".wraithgrid/bin")).unwrap();
        assert_eq!(dir_name(home), ".beekumi");
        fs::create_dir_all(home.join(".wraithgrid/accounts/work")).unwrap();
        assert_eq!(dir(home), home.join(".wraithgrid"));
        // …nor one to leave the old folder behind.
        fs::create_dir_all(home.join(".beekumi/bin")).unwrap();
        assert_eq!(dir_name(home), ".wraithgrid");
        fs::create_dir_all(home.join(".beekumi/worktrees")).unwrap();
        assert_eq!(dir_name(home), ".beekumi");
    }

    #[test]
    fn settings_are_read_where_they_are() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path();
        assert_eq!(data_dir(base), base.join("beekumi"));
        fs::create_dir_all(base.join("wraithgrid")).unwrap();
        assert_eq!(data_dir(base), base.join("wraithgrid"));
        fs::create_dir_all(base.join("beekumi")).unwrap();
        assert_eq!(data_dir(base), base.join("wraithgrid"));
        fs::write(base.join("beekumi/config.json"), "{}").unwrap();
        assert_eq!(data_dir(base), base.join("beekumi"));
    }

    #[test]
    fn paths_under_either_name() {
        assert_eq!(tail("~/.beekumi/worktrees/a/b"), Some("worktrees/a/b"));
        assert_eq!(tail("~\\.wraithgrid\\mods\\m"), Some("mods\\m"));
        for other in ["~/code", "~/.beekumix/a", "/home/a/.beekumi/mods/m", "~"] {
            assert_eq!(tail(other), None, "{other}");
        }
    }

    #[test]
    fn a_wraithgrid_host_is_found_again() {
        let name = |p: &str| socket_name(Path::new(p));
        assert_eq!(name("/home/u/.config/wraithgrid"), "wraithgrid");
        assert_eq!(name("/home/u/.wraithgrid/remote"), "wraithgrid");
        assert_eq!(name("/home/u/.config/beekumi"), "beekumi");
        assert_eq!(name("/tmp/wraithgrid-test"), "beekumi");
    }
}
