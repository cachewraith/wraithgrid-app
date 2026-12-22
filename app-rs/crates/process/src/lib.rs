//! Background programs (#269). The app has no console on Windows, so a console program it
//! starts gets a window of its own unless asked not to. Its own crate, with no dependencies:
//! `core`, `chat`, `mods` and `cloud` all start programs and share nothing lower.

use std::ffi::OsStr;
use std::process::Command;

/// A `Command` for a program run behind the app: no console window on Windows. Not for one
/// that must show a window or outlive the app. A later `creation_flags` replaces the flag.
pub fn background(program: impl AsRef<OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, CREATE_NO_WINDOW);
    }
    cmd
}
