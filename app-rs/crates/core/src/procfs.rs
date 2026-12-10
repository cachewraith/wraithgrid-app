//! What Linux's /proc says about a terminal's shell, for the Running page: whether a job runs
//! in front of it (the terminal's foreground process group is not the shell's own). Elsewhere,
//! and for any pid that can't be read, the answer is "unknown".

/// From one `/proc/<pid>/stat` line: `Some(true)` when the terminal's foreground process group
/// (`tpgid`) is set and is not the process's own group (a job runs in front of the shell),
/// `Some(false)` when the shell itself is in front, `None` when the line can't be read.
pub fn foreground_job(stat: &str) -> Option<bool> {
    // `pid (comm) state ppid pgrp session tty_nr tpgid …`; comm may hold spaces and ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let pgrp: i64 = f.get(2)?.parse().ok()?;
    let tpgid: i64 = f.get(5)?.parse().ok()?;
    if pgrp <= 0 {
        return None;
    }
    Some(tpgid > 0 && tpgid != pgrp)
}

/// [`foreground_job`] for a running process on this computer; `None` off Linux.
pub fn read_foreground_job(pid: i64) -> Option<bool> {
    if pid <= 0 || !cfg!(target_os = "linux") {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    foreground_job(&stat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_at_its_prompt_has_no_job_in_front() {
        let s = "4242 (bash) S 4000 4242 4242 34816 4242 4194304 1 2 0 0 0 0 0 0 20 0 1 0 1 1 1";
        assert_eq!(foreground_job(s), Some(false));
    }

    #[test]
    fn a_job_in_front_of_the_shell_counts() {
        let s = "4242 (bash) S 4000 4242 4242 34816 5100 4194304 1 2 0 0 0 0 0 0 20 0 1 0 1 1 1";
        assert_eq!(foreground_job(s), Some(true));
    }

    #[test]
    fn a_name_with_spaces_and_parens_still_parses() {
        let s = "77 (my (odd) shell) S 1 77 77 34817 99 0";
        assert_eq!(foreground_job(s), Some(true));
    }

    #[test]
    fn no_terminal_or_bad_lines_say_nothing_or_no() {
        assert_eq!(foreground_job("77 (sh) S 1 77 77 0 -1 0"), Some(false));
        assert_eq!(foreground_job("77 (sh) S 1"), None);
        assert_eq!(foreground_job("garbage"), None);
        assert_eq!(foreground_job("77 (sh) S 1 x 77 0 -1"), None);
        assert_eq!(read_foreground_job(0), None);
        assert_eq!(read_foreground_job(-3), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_this_process() {
        // The test runner itself: readable, whatever the answer.
        assert!(read_foreground_job(std::process::id() as i64).is_some());
    }
}
