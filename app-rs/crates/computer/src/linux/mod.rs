//! Computer use on Linux with X11 (#289): windows, pictures and input from the X server, the
//! elements from AT-SPI, the processes from /proc.

pub mod atspi;
mod input;
pub mod procs;
mod shot;
mod watch;
mod x11;

pub use x11::X11;

use std::sync::Arc;

use crate::flow::Flow;
use crate::Painter;
use watch::Watch;

/// Where the desktop is. Given, not read from the environment, so a test can name its own.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// `DISPLAY`; None for this process's own.
    pub display: Option<String>,
    /// `DBUS_SESSION_BUS_ADDRESS`, likewise.
    pub session_bus: Option<String>,
}

/// Connects to the desktop and starts listening for the stop shortcut and the user. Err when one
/// of the things computer use needs isn't there.
pub fn open(
    place: &Place,
    flow: Arc<Flow>,
    painter: Painter,
    on_stop: impl Fn() + Send + 'static,
) -> Result<X11, String> {
    let watch = Watch::start(place, flow.clone(), painter, on_stop)?;
    X11::open(place, flow, watch)
}
