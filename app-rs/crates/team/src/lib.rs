//! A project's team with a coordinator (#282): one agent splits a goal into tasks, the others do
//! them on their own branches. The board holds the tasks and decides what happens next; the
//! window shows it, looks at the chats for it and does what it says (`shell/coordinator.rs`).
//! Pure but for `file.rs`: a run can be played through in a test without a window.

mod board;
mod brief;
mod file;
mod orders;
mod setup;

pub use board::{Act, Board, End, Eyes, Now, State, Task, Worker};
pub use brief::{coordinator_brief, quoted};
pub use file::{load_all, save};
pub use setup::{Key, Limits, Setup, MINUTES, STOP_AT, TASKS};
