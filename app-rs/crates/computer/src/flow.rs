//! When an action may go on (#289): not after Stop, not once the chat's access ended, not while
//! the user holds it, and not while they use the mouse or keyboard themselves. Asked before each
//! step of an action, so a stop works in the middle of one. Shared by the window, the thread that
//! hears the stop shortcut and the thread that acts; no lock is held while anything happens.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::grants::Grant;

/// How long the user must have left mouse and keyboard alone before the next input.
pub const IDLE: Duration = Duration::from_secs(3);
/// How long an action waits for that, or for Resume. With the action itself under the host's own
/// limit for an answer (120 s).
pub const TURN_WAIT: Duration = Duration::from_secs(45);
/// After this the agent has its answer from the host, a failure: nothing may still happen.
pub const CALL_WAIT: Duration = Duration::from_secs(110);
const TICK: Duration = Duration::from_millis(20);

/// Why an action ended early.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Halt {
    Stopped,
    Ended,
    Over,
    Late,
    Paused,
    User,
}

impl Halt {
    pub const fn why(self) -> &'static str {
        match self {
            Halt::Stopped => {
                "The user stopped computer use. Don't go on by yourself: tell them what is done \
                 and what isn't, and ask."
            }
            Halt::Ended => "This chat's access to the app ended.",
            Halt::Over => "The turn that asked for this is over.",
            Halt::Late => "It took too long, so it was not finished. Read the window again.",
            Halt::Paused => "The user paused computer use. Wait for them, or ask.",
            Halt::User => {
                "The user is using the mouse or keyboard, so the action was not finished. Read \
                 the window again before going on."
            }
        }
    }
}

pub struct Flow {
    zero: Instant,
    /// Goes up at every Stop; an action goes on only under the number it began with.
    stops: AtomicU64,
    paused: AtomicBool,
    /// When the user last used mouse or keyboard, in ms since `zero`, plus one; 0 for never.
    user: AtomicU64,
    /// An action sends input now: input made by a program is its own (`linux::input`).
    acting: AtomicBool,
    acted: AtomicU64,
}

/// How long after an action its last input may still be on its way to the listener.
const LATE: u64 = 150;

impl Default for Flow {
    fn default() -> Self {
        Flow {
            zero: Instant::now(),
            stops: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            user: AtomicU64::new(0),
            acting: AtomicBool::new(false),
            acted: AtomicU64::new(0),
        }
    }
}

impl Flow {
    fn now(&self) -> u64 {
        self.zero.elapsed().as_millis() as u64 + 1
    }

    pub fn stop(&self) {
        self.stops.fetch_add(1, SeqCst);
    }

    pub fn stops(&self) -> u64 {
        self.stops.load(SeqCst)
    }

    pub fn pause(&self, on: bool) {
        self.paused.store(on, SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(SeqCst)
    }

    pub fn user_did(&self) {
        self.user.store(self.now(), SeqCst);
    }

    pub fn set_acting(&self, on: bool) {
        if !on && self.acting.load(SeqCst) {
            self.acted.store(self.now(), SeqCst);
        }
        self.acting.store(on, SeqCst);
    }

    pub fn is_acting(&self) -> bool {
        let last = self.acted.load(SeqCst);
        self.acting.load(SeqCst) || last != 0 && self.now() - last < LATE
    }

    /// The user has left mouse and keyboard alone for `d`.
    pub fn idle(&self, d: Duration) -> bool {
        let last = self.user.load(SeqCst);
        last == 0 || self.now().saturating_sub(last) >= d.as_millis() as u64
    }
}

/// One request of an agent, from when it was made.
#[derive(Clone, Debug)]
pub struct Call {
    /// [`Flow::stops`] then.
    stops: u64,
    /// The turn that made it has ended.
    over: Arc<AtomicBool>,
    until: Instant,
}

impl Call {
    pub fn new(flow: &Flow, over: Arc<AtomicBool>) -> Call {
        Call {
            stops: flow.stops(),
            over,
            until: Instant::now() + CALL_WAIT,
        }
    }
}

/// One action's leave to go on.
pub struct Leave<'a> {
    pub flow: &'a Flow,
    pub grant: &'a Grant,
    call: Call,
    /// Input: it also gives way to the user.
    input: bool,
    from: u64,
}

impl<'a> Leave<'a> {
    pub fn new(flow: &'a Flow, grant: &'a Grant, call: Call, input: bool) -> Leave<'a> {
        Leave {
            flow,
            grant,
            call,
            input,
            from: flow.now(),
        }
    }

    /// Waits for the user to be done, at most `most`; then the action begins.
    pub fn wait_turn(&mut self, idle: Duration, most: Duration) -> Result<(), Halt> {
        let since = Instant::now();
        loop {
            self.held()?;
            let busy = if self.flow.is_paused() {
                Halt::Paused
            } else if self.input && !self.flow.idle(idle) {
                Halt::User
            } else {
                self.from = self.flow.now();
                return Ok(());
            };
            if since.elapsed() >= most {
                return Err(busy);
            }
            std::thread::sleep(TICK);
        }
    }

    fn held(&self) -> Result<(), Halt> {
        if self.flow.stops() != self.call.stops {
            return Err(Halt::Stopped);
        }
        if self.call.over.load(SeqCst) {
            return Err(Halt::Over);
        }
        if !self.grant.is_live() {
            return Err(Halt::Ended);
        }
        if Instant::now() >= self.call.until {
            return Err(Halt::Late);
        }
        Ok(())
    }

    /// Asked before each step.
    pub fn go(&self) -> Result<(), Halt> {
        self.held()?;
        if self.flow.is_paused() {
            return Err(Halt::Paused);
        }
        if self.input && self.flow.user.load(SeqCst) >= self.from {
            return Err(Halt::User);
        }
        Ok(())
    }

    /// Sleeps in short parts, so a stop is heard at once.
    pub fn sleep(&self, d: Duration) -> Result<(), Halt> {
        let until = Instant::now() + d;
        loop {
            self.go()?;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(TICK));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grants::{Grants, Who};
    use crate::policy::App;

    fn call(flow: &Flow) -> Call {
        Call::new(flow, Arc::default())
    }

    fn grants() -> (Grants, Who) {
        let who = Who {
            pane: "p".into(),
            account: None,
            session: None,
        };
        let mut g = Grants::default();
        g.allow(
            &who,
            App {
                id: "/x".into(),
                name: "x".into(),
            },
        );
        (g, who)
    }

    #[test]
    fn a_stop_is_heard_between_two_steps_and_stays() {
        let (mut g, who) = grants();
        let (flow, grant) = (Flow::default(), g.of(&who));
        let leave = Leave::new(&flow, &grant, call(&flow), false);
        assert_eq!(leave.go(), Ok(()));
        flow.stop();
        assert_eq!(leave.go(), Err(Halt::Stopped));
        // Resume is not "go on after a stop".
        flow.pause(false);
        assert_eq!(leave.go(), Err(Halt::Stopped));
        // What the agent asks for next has a leave of its own.
        assert_eq!(Leave::new(&flow, &grant, call(&flow), false).go(), Ok(()));
    }

    #[test]
    fn a_stop_ends_a_wait_too() {
        let (mut g, who) = grants();
        let (flow, grant) = (Flow::default(), g.of(&who));
        let began = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                flow.stop();
            });
            let leave = Leave::new(&flow, &grant, call(&flow), true);
            assert_eq!(leave.sleep(Duration::from_secs(20)), Err(Halt::Stopped));
        });
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_call_ends_with_its_turn_and_its_time() {
        let (mut g, who) = grants();
        let (flow, grant, over) = (
            Flow::default(),
            g.of(&who),
            Arc::new(AtomicBool::new(false)),
        );
        // One that waits for the user, while they stop the chat.
        flow.user_did();
        let mut leave = Leave::new(&flow, &grant, Call::new(&flow, over.clone()), true);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                over.store(true, SeqCst);
            });
            let r = leave.wait_turn(Duration::from_secs(60), Duration::from_secs(20));
            assert_eq!(r, Err(Halt::Over));
        });
        let mut late = call(&flow);
        late.until = Instant::now();
        assert_eq!(Leave::new(&flow, &grant, late, false).go(), Err(Halt::Late));
    }

    #[test]
    fn input_gives_way_to_the_user_and_looking_does_not() {
        let (mut g, who) = grants();
        let (flow, grant) = (Flow::default(), g.of(&who));
        let input = Leave::new(&flow, &grant, call(&flow), true);
        let look = Leave::new(&flow, &grant, call(&flow), false);
        flow.user_did();
        assert_eq!(input.go(), Err(Halt::User));
        assert_eq!(look.go(), Ok(()));
        // The next one waits until they are done, or says that they aren't.
        let mut next = Leave::new(&flow, &grant, call(&flow), true);
        assert_eq!(
            next.wait_turn(Duration::from_secs(60), Duration::from_millis(30)),
            Err(Halt::User)
        );
        assert_eq!(
            next.wait_turn(Duration::from_millis(50), Duration::from_secs(20)),
            Ok(())
        );
        assert_eq!(next.go(), Ok(()));
    }

    #[test]
    fn a_pause_holds_and_ended_access_ends_it() {
        let (mut g, who) = grants();
        let (flow, grant) = (Flow::default(), g.of(&who));
        flow.pause(true);
        let mut leave = Leave::new(&flow, &grant, call(&flow), false);
        assert_eq!(leave.go(), Err(Halt::Paused));
        assert_eq!(
            leave.wait_turn(IDLE, Duration::from_millis(30)),
            Err(Halt::Paused)
        );
        flow.pause(false);
        assert_eq!(leave.wait_turn(IDLE, Duration::ZERO), Ok(()));
        g.end("p");
        assert_eq!(leave.go(), Err(Halt::Ended));
    }
}
