//! git's state of each file in the tree: `git status` in one call, by path from the project's
//! folder, and carried up so a closed folder says something in it changed.

use std::collections::HashMap;
use std::path::Path;

use wraithgrid_git::GitRunner;

use crate::place;

/// What the tree marks a file with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    /// Not tracked yet.
    New,
    Changed,
    Conflict,
}

impl Mark {
    pub fn letter(self) -> &'static str {
        match self {
            Mark::New => "U",
            Mark::Changed => "M",
            Mark::Conflict => "!",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Mark::New => "new",
            Mark::Changed => "changed",
            Mark::Conflict => "in conflict",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct States {
    files: HashMap<String, Mark>,
    folders: HashMap<String, Mark>,
    /// Untracked folders, listed by git as one: everything in them is new.
    whole: Vec<String>,
}

impl States {
    /// The mark of the file or folder `rel`.
    pub fn of(&self, rel: &str) -> Option<Mark> {
        self.files
            .get(rel)
            .or_else(|| self.folders.get(rel))
            .copied()
            .or_else(|| {
                self.whole
                    .iter()
                    .any(|d| place::within(rel, d))
                    .then_some(Mark::New)
            })
    }

    fn add(&mut self, rel: &str, mark: Mark) {
        for dir in place::above(rel) {
            let at = self.folders.entry(dir.to_string()).or_insert(mark);
            *at = (*at).max(mark);
        }
        self.files.insert(rel.to_string(), mark);
    }
}

/// `git status --porcelain -z`: paths from the repository's top, of which `prefix` (`app/`, or
/// empty) is the project's folder.
pub fn parse(out: &str, prefix: &str) -> States {
    let mut s = States::default();
    let mut parts = out.split('\0');
    while let Some(line) = parts.next().filter(|l| l.len() > 3) {
        let (Some(xy), Some(path)) = (line.get(..2), line.get(3..)) else {
            continue;
        };
        if xy.contains(['R', 'C']) {
            // Where a renamed file was: it isn't there any more.
            parts.next();
        }
        let mark = match xy {
            "??" => Mark::New,
            "!!" => continue,
            "DD" | "AA" => Mark::Conflict,
            _ if xy.contains('U') => Mark::Conflict,
            _ => Mark::Changed,
        };
        match path.strip_prefix(prefix) {
            Some("") => s.whole.push(String::new()),
            Some(rel) => match rel.strip_suffix('/') {
                Some(dir) => {
                    s.add(dir, mark);
                    s.whole.push(dir.to_string());
                }
                None => s.add(rel, mark),
            },
            // The project is inside a folder that is new as a whole.
            None if path.ends_with('/') && prefix.starts_with(path) => s.whole.push(String::new()),
            None => {}
        }
    }
    s
}

/// The state of every changed file under `root`; none when it is not in a repository.
pub fn read(git: &dyn GitRunner, root: &Path) -> States {
    let Ok(prefix) = git.run(&["rev-parse", "--show-prefix"], root, false) else {
        return States::default();
    };
    let args = ["status", "--porcelain", "-z", "-unormal", "--", "."];
    let out = match git.run(&args, root, false) {
        Ok(out) => out,
        // Past the runner's buffer: the marks that came first are still right.
        Err(e) => match e.overflow_output() {
            Some(part) => part[..part.rfind('\0').map_or(0, |i| i + 1)].to_string(),
            None => return States::default(),
        },
    };
    parse(&out, prefix.trim_end_matches(['\n', '\r']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_files_and_the_folders_above_them() {
        let s = parse(
            " M src/a.rs\0?? src/new/\0R  b.rs\0old/b.rs\0UU src/deep/c.rs\0D  gone.rs\0",
            "",
        );
        assert_eq!(s.of("src/a.rs"), Some(Mark::Changed));
        assert_eq!(s.of("src/new"), Some(Mark::New));
        assert_eq!(s.of("src/new/x/y.rs"), Some(Mark::New));
        assert_eq!(s.of("b.rs"), Some(Mark::Changed));
        assert_eq!(s.of("old"), None);
        assert_eq!(s.of("src/deep/c.rs"), Some(Mark::Conflict));
        assert_eq!(s.of("src"), Some(Mark::Conflict));
        assert_eq!(s.of("README.md"), None);
        // Something new under a name that starts the same is not in the new folder.
        assert_eq!(s.of("src/newer.rs"), None);
    }

    #[test]
    fn a_project_inside_the_repository_reads_its_own_paths() {
        let s = parse(" M app/a.rs\0 M lib/b.rs\0?? app/c/\0", "app/");
        assert_eq!(s.of("a.rs"), Some(Mark::Changed));
        assert_eq!(s.of("c/d.rs"), Some(Mark::New));
        assert_eq!(s.of("b.rs"), None);
        assert_eq!(parse("?? app/\0", "app/").of("x"), Some(Mark::New));
        assert_eq!(parse("?? app/\0", "app/web/").of("x"), Some(Mark::New));
    }
}
