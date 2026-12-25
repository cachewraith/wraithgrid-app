//! What the bot's threads wait on: rung when there is something to do, and for good once the
//! bot is disconnected.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    stopped: bool,
    rings: u64,
}

#[derive(Default)]
pub struct Stop {
    state: Mutex<State>,
    bell: Condvar,
}

impl Stop {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        self.lock().stopped = true;
        self.bell.notify_all();
    }

    pub fn stopped(&self) -> bool {
        self.lock().stopped
    }

    /// There is something to do.
    pub fn ring(&self) {
        self.lock().rings += 1;
        self.bell.notify_all();
    }

    pub fn rings(&self) -> u64 {
        self.lock().rings
    }

    /// Waits `time`, whatever rings; true once stopped.
    pub fn sleep(&self, time: Duration) -> bool {
        self.wait(time, None)
    }

    /// Waits until it rang since `seen` (`rings()` before the work), or `time`; true once
    /// stopped.
    pub fn rest(&self, time: Duration, seen: u64) -> bool {
        self.wait(time, Some(seen))
    }

    fn wait(&self, time: Duration, seen: Option<u64>) -> bool {
        let until = Instant::now() + time;
        let mut s = self.lock();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if s.stopped || left.is_zero() || seen.is_some_and(|n| s.rings != n) {
                return s.stopped;
            }
            s = self
                .bell
                .wait_timeout(s, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
