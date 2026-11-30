//! Keeps the computer awake while agents work (`keepAwake` in Settings). Held only while the
//! window says some chat is running, and given back by the system itself if this process dies:
//! logind's inhibitor is a file descriptor, caffeinate watches our pid, and Windows' request
//! belongs to one of our threads. Only idle sleep is held off; the screen may still turn off.

use std::sync::Mutex;

/// Holds sleep off until dropped.
#[derive(Default)]
pub struct Awake(Mutex<Option<Hold>>);

impl Awake {
    /// Blocks for a moment (D-Bus, a process): call off the main thread.
    pub fn set(&self, on: bool) {
        let mut held = self.0.lock().unwrap();
        if on == held.is_some() {
            return;
        }
        *held = if on {
            let hold = Hold::new();
            if hold.is_none() {
                eprintln!("[wraithgrid] could not keep the computer awake");
            }
            hold
        } else {
            None
        };
    }
}

#[cfg(target_os = "linux")]
struct Hold {
    _fd: std::os::fd::OwnedFd,
}

#[cfg(target_os = "linux")]
impl Hold {
    /// logind's inhibitor lock (`systemd-inhibit`), over the GLib D-Bus the window already uses.
    fn new() -> Option<Hold> {
        use gtk::gio::prelude::*;
        use gtk::{gio, glib};
        use std::os::fd::{FromRawFd, OwnedFd};
        let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()?;
        let (reply, fds) = bus
            .call_with_unix_fd_list_sync(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "Inhibit",
                Some(&("sleep:idle", "Wraithgrid", "Agents are working", "block").to_variant()),
                Some(glib::VariantTy::new("(h)").ok()?),
                gio::DBusCallFlags::NONE,
                5000,
                gio::UnixFDList::NONE,
                gio::Cancellable::NONE,
            )
            .ok()?;
        let at = reply.child_value(0).get::<glib::variant::Handle>()?.0;
        let fd = fds.get(at).ok()?;
        // SAFETY: `get` gives a duplicate of the descriptor, ours to close.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        Some(Hold { _fd: fd })
    }
}

#[cfg(target_os = "macos")]
struct Hold(std::process::Child);

#[cfg(target_os = "macos")]
impl Hold {
    /// `caffeinate -i`: no idle sleep; `-w`: it ends with this process.
    fn new() -> Option<Hold> {
        std::process::Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .spawn()
            .ok()
            .map(Hold)
    }
}

#[cfg(target_os = "macos")]
impl Drop for Hold {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(windows)]
struct Hold {
    _stop: std::sync::mpsc::Sender<()>,
}

#[cfg(windows)]
impl Hold {
    /// The request belongs to the thread that made it: one that waits until this is dropped.
    fn new() -> Option<Hold> {
        use windows_sys::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || {
                // SAFETY: plain flags.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                let _ = wait.recv();
                // SAFETY: as above; clears the request.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })
            .ok()?;
        Some(Hold { _stop: stop })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
struct Hold;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
impl Hold {
    fn new() -> Option<Hold> {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Asks this computer's logind, for a moment: `cargo test --no-default-features
    /// awake::tests::live -- --ignored`.
    #[test]
    #[ignore]
    fn live() {
        let held = || {
            let list = std::process::Command::new("systemd-inhibit")
                .args(["--list", "--no-legend", "--no-pager"])
                .output()
                .expect("systemd-inhibit");
            String::from_utf8_lossy(&list.stdout).contains("Agents are working")
        };
        let awake = Awake::default();
        awake.set(true);
        assert!(held());
        awake.set(false);
        assert!(!held());
    }
}
