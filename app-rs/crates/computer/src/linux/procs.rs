//! Processes from /proc.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt as _;

use crate::policy::{Me, Process, Processes};

pub struct Procs;

/// Parent, controlling terminal, start time.
type Stat = (u32, i32, u64);

/// From `/proc/<pid>/stat`: the name before them may hold spaces and brackets.
fn stat(text: &str) -> Option<Stat> {
    let f: Vec<&str> = text
        .get(text.rfind(')')? + 1..)?
        .split_whitespace()
        .collect();
    Some((
        f.get(1)?.parse().ok()?,
        f.get(4)?.parse().ok()?,
        f.get(19)?.parse().ok()?,
    ))
}

fn stat_of(pid: u32) -> Option<Stat> {
    stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn read(pid: u32, (_, tty, started): (u32, i32, u64)) -> Option<Process> {
    let dir = format!("/proc/{pid}");
    let exe = std::fs::read_link(format!("{dir}/exe")).ok();
    let args = std::fs::read(format!("{dir}/cmdline")).unwrap_or_default();
    Some(Process {
        pid,
        started,
        exe: exe.map(|e| e.to_string_lossy().into_owned()),
        args: args
            .strip_suffix(b"\0")
            .unwrap_or(&args)
            .split(|b| *b == 0)
            .skip(1)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
        uid: std::fs::metadata(&dir).ok()?.uid(),
        tty,
    })
}

impl Processes for Procs {
    fn get(&self, pid: u32) -> Option<Process> {
        read(pid, stat_of(pid)?)
    }

    fn below(&self, pid: u32) -> Vec<Process> {
        let mut by_parent: HashMap<u32, Vec<(u32, Stat)>> = HashMap::new();
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(p) = e.file_name().to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            if let Some(s) = stat_of(p) {
                by_parent.entry(s.0).or_default().push((p, s));
            }
        }
        let (mut out, mut next) = (vec![], vec![pid]);
        while let Some(p) = next.pop() {
            for (c, s) in by_parent.remove(&p).unwrap_or_default() {
                next.push(c);
                out.extend(read(c, s));
            }
        }
        out
    }
}

/// This process.
pub fn me() -> Me {
    let own = std::fs::read_link("/proc/self/exe").unwrap_or_default();
    Me {
        pid: std::process::id(),
        // SAFETY: getuid can't fail and touches no memory.
        uid: unsafe { libc::getuid() },
        exe: own.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_brackets_does_not_shift_the_rest() {
        let line = "42 (a) (b c) S 7 42 42 34817 42 4194304 1 0 0 0 0 0 0 0 20 0 1 0 98765 1 2";
        assert_eq!(stat(line), Some((7, 34817, 98765)));
        assert_eq!(stat("42 (x"), None);
    }

    #[test]
    fn this_process_and_a_child_of_it() {
        let mut child = std::process::Command::new("sleep")
            .arg("20")
            .spawn()
            .unwrap();
        let me = me();
        let p = Procs.get(me.pid).unwrap();
        assert_eq!((p.exe.as_deref(), p.uid), (Some(me.exe.as_str()), me.uid));
        let below = Procs.below(me.pid);
        let _ = child.kill();
        let _ = child.wait();
        assert!(below.iter().any(|c| c.pid == child.id()));
        assert!(Procs.get(child.id()).is_none_or(|c| c.exe.is_none()));
    }
}
