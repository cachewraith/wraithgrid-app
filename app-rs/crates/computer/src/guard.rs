//! Asked before every step of an action (#289): may it still go on, and does the window the step
//! would reach belong to an app this chat was allowed? The focus can change at any moment, so an
//! answer is for the process that has the window now, looked up afresh.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use crate::flow::Leave;
use crate::policy::{judge_pid, Me, Process, Processes};

/// How long the slow part (every process below it) is trusted between two keys of one text.
const FRESH: Duration = Duration::from_millis(200);

pub struct Guard<'a> {
    pub leave: Leave<'a>,
    pub procs: &'a dyn Processes,
    pub me: &'a Me,
    seen: RefCell<Option<(Instant, String, Process)>>,
    app: RefCell<String>,
}

impl<'a> Guard<'a> {
    pub fn new(leave: Leave<'a>, procs: &'a dyn Processes, me: &'a Me) -> Guard<'a> {
        Guard {
            leave,
            procs,
            me,
            seen: RefCell::new(None),
            app: RefCell::default(),
        }
    }

    pub fn go(&self) -> Result<(), String> {
        self.leave.go().map_err(|h| h.why().into())
    }

    /// The name of the app admitted last.
    pub fn app(&self) -> String {
        self.app.borrow().clone()
    }

    /// The whole check: the process behind the window, all it started, the lists, the grant.
    pub fn admit(&self, pid: u32, class: &str) -> Result<(), String> {
        self.go()?;
        if let Some((at, c, p)) = &*self.seen.borrow() {
            if at.elapsed() < FRESH && p.pid == pid && c == class {
                return self.still(pid);
            }
        }
        *self.seen.borrow_mut() = None;
        let (app, p) = judge_pid(pid, class, self.procs, self.me)
            .map_err(|n| format!("Refused: never allowed, {}.", n.why()))?;
        if !self.leave.grant.allows(&app) {
            return Err(format!(
                "Refused: that window is {}'s, which the user has not allowed for this chat.",
                app.name
            ));
        }
        *self.app.borrow_mut() = app.name;
        *self.seen.borrow_mut() = Some((Instant::now(), class.into(), p));
        Ok(())
    }

    /// The quick part, for the moment right before the input: `pid` is the process admitted
    /// last, and still that program.
    pub fn still(&self, pid: u32) -> Result<(), String> {
        self.go()?;
        let seen = self.seen.borrow();
        let known = seen.as_ref().map(|(_, _, p)| p).filter(|p| p.pid == pid);
        let known = known.ok_or(ANOTHER)?;
        let now = self.procs.get(pid).ok_or("The app closed.")?;
        if (now.started, &now.exe, now.uid) != (known.started, &known.exe, known.uid) {
            return Err(ANOTHER.into());
        }
        Ok(())
    }
}

pub const ANOTHER: &str = "Refused: another program's window is there now, not the app's. Read \
    the window again, or ask the user.";
