//! The processes a CLI started, so Stop can end them with it (#267). A signal to the CLI's
//! process group isn't enough: a tool run in a terminal of its own leads another group. Each
//! process is kept with its start time, so a pid used again by another program is left alone.
//! Unix only; Windows ends a tree with `taskkill /T`.

use std::collections::{BTreeMap, HashMap};

/// One running process.
struct Proc {
    parent: i32,
    group: i32,
    /// When it started, as the system says it: with the pid, its identity.
    start: String,
    /// Its command line, for [`is_shared_server`].
    args: Vec<String>,
}

/// agy's shared local server (`agy server run`), which other sessions use too: never ended with
/// a chat, nor what it runs.
fn is_shared_server(args: &[String]) -> bool {
    let bin = args
        .first()
        .map_or("", |a| a.rsplit('/').next().unwrap_or(a));
    bin == "agy" && args.get(1).is_some_and(|a| a == "server")
}

/// `root`'s descendants and the rest of its group, without it and without a shared server.
fn members(all: &HashMap<i32, Proc>, root: i32) -> Vec<i32> {
    let mut found = Vec::new();
    let mut next: Vec<i32> = vec![root];
    let mut from_group = false;
    loop {
        while let Some(at) = next.pop() {
            for (pid, p) in all {
                if p.parent == at
                    && *pid != root
                    && !found.contains(pid)
                    && !is_shared_server(&p.args)
                {
                    found.push(*pid);
                    next.push(*pid);
                }
            }
        }
        if from_group {
            return found;
        }
        from_group = true;
        for (pid, p) in all {
            if p.group == root && *pid != root && !found.contains(pid) && !is_shared_server(&p.args)
            {
                found.push(*pid);
                next.push(*pid);
            }
        }
    }
}

/// `/proc/<pid>/stat`: parent, group and start time. The name (in parentheses) may hold
/// anything, so the fields are read after its last `)`.
#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &str) -> Option<(i32, i32, String)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // A zombie is dead already.
    if *f.first()? == "Z" {
        return None;
    }
    Some((
        f.get(1)?.parse().ok()?,
        f.get(2)?.parse().ok()?,
        f.get(19)?.to_string(),
    ))
}

#[cfg(target_os = "linux")]
fn processes() -> HashMap<i32, Proc> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return HashMap::new();
    };
    dir.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read(e.path().join("stat")).ok()?;
            let (parent, group, start) = parse_stat(&String::from_utf8_lossy(&stat))?;
            let args = std::fs::read(e.path().join("cmdline")).unwrap_or_default();
            let args = args
                .split(|b| *b == 0)
                .take(2)
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            Some((
                pid,
                Proc {
                    parent,
                    group,
                    start,
                    args,
                },
            ))
        })
        .collect()
}

/// `ps -A -o pid=,ppid=,pgid=,stat=,lstart=,args=` (macOS, the BSDs): lstart is five words.
#[cfg(any(not(target_os = "linux"), test))]
fn parse_ps(out: &str) -> HashMap<i32, Proc> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 9 || f[3].starts_with('Z') {
                return None;
            }
            Some((
                f[0].parse().ok()?,
                Proc {
                    parent: f[1].parse().ok()?,
                    group: f[2].parse().ok()?,
                    start: f[4..9].join(" "),
                    args: f[9..].iter().take(2).map(|a| a.to_string()).collect(),
                },
            ))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn processes() -> HashMap<i32, Proc> {
    std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,ppid=,pgid=,stat=,lstart=,args="])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| parse_ps(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// What a process has started, gathered while it ends.
pub(crate) struct Tree {
    root: i32,
    seen: BTreeMap<i32, String>,
}

impl Tree {
    pub(crate) fn of(root: u32) -> Tree {
        let mut t = Tree {
            root: root as i32,
            seen: BTreeMap::new(),
        };
        t.look();
        t
    }

    /// Adds what was started since.
    pub(crate) fn look(&mut self) {
        let all = processes();
        for pid in members(&all, self.root) {
            self.seen.insert(pid, all[&pid].start.clone());
        }
    }

    /// Sends `sig` to every process gathered that still runs (not to the root).
    pub(crate) fn signal(&self, sig: libc::c_int) {
        if self.seen.is_empty() {
            return;
        }
        let all = processes();
        for (pid, start) in &self.seen {
            if all.get(pid).is_some_and(|p| &p.start == start) {
                // SAFETY: kill(2) on a process our CLI started, checked by its start time; it
                // only sends a signal.
                unsafe { libc::kill(*pid, sig) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(parent: i32, group: i32, args: &[&str]) -> Proc {
        Proc {
            parent,
            group,
            start: "1".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[test]
    fn finds_children_in_other_groups_but_not_a_shared_server() {
        let all = HashMap::from([
            (10, proc(1, 10, &["agy", "--print="])),
            (11, proc(10, 11, &["bash", "-c"])),
            (12, proc(11, 11, &["sleep", "9"])),
            // Its parent is gone, but it is in the group.
            (13, proc(1, 10, &["sleep", "9"])),
            (20, proc(10, 20, &["/usr/bin/agy", "server", "run"])),
            (21, proc(20, 21, &["bash"])),
            (30, proc(1, 30, &["bash"])),
        ]);
        let mut got = members(&all, 10);
        got.sort();
        assert_eq!(got, [11, 12, 13]);
    }

    #[test]
    fn reads_proc_stat_whatever_the_name_holds() {
        let stat = "42 (a) b (c)) S 7 8 8 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 9876 1 2";
        assert_eq!(parse_stat(stat), Some((7, 8, "9876".into())));
        assert_eq!(parse_stat("42 (x) Z 7 8 8 0"), None);
        assert_eq!(parse_stat("junk"), None);
    }

    #[test]
    fn reads_ps_lines() {
        let out = "  12     1    12 Ss   Mon Dec 21 10:00:00 2026 /usr/bin/agy server run\n  13 12 12 Z Mon Dec 21 10:00:00 2026 (x)\nbad\n";
        let all = parse_ps(out);
        assert_eq!(all.len(), 1);
        let p = &all[&12];
        assert_eq!((p.parent, p.group), (1, 12));
        assert_eq!(p.start, "Mon Dec 21 10:00:00 2026");
        assert!(is_shared_server(&p.args));
    }
}
