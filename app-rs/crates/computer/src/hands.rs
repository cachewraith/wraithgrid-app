//! What the window calls (#289): the same on every system. Connects to the desktop when an agent
//! first asks, and lets go of it, the stop shortcut included, when no chat may use an app. Its
//! calls block: they belong on a thread of their own.

use std::sync::{Arc, Mutex};

use wraithgrid_core::agent_tools::computer::Action;

use crate::engine::Done;
use crate::flow::{Call, Flow};
use crate::grants::Grant;
use crate::policy::App;
use crate::Painter;

#[cfg(target_os = "linux")]
type Open = crate::engine::Engine<crate::linux::X11>;

pub struct Hands {
    pub flow: Arc<Flow>,
    #[cfg(target_os = "linux")]
    desk: Mutex<Option<Open>>,
    /// The stop shortcut in use, for the chat's line.
    shortcut: Mutex<Option<&'static str>>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    painter: Painter,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    on_stop: Arc<dyn Fn() + Send + Sync>,
}

impl Hands {
    pub fn new(painter: Painter, on_stop: impl Fn() + Send + Sync + 'static) -> Hands {
        Hands {
            flow: Arc::new(Flow::default()),
            #[cfg(target_os = "linux")]
            desk: Mutex::new(None),
            shortcut: Mutex::new(None),
            painter,
            on_stop: Arc::new(on_stop),
        }
    }

    pub fn shortcut(&self) -> Option<&'static str> {
        *self.shortcut.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(target_os = "linux")]
    fn with<R>(&self, f: impl FnOnce(&mut Open) -> R) -> Result<R, String> {
        use crate::linux::{open, procs, Place};
        crate::support::here()?;
        let mut desk = self.desk.lock().unwrap_or_else(|e| e.into_inner());
        if !desk.as_ref().is_some_and(|d| d.desk.is_alive()) {
            // The old one first: it holds the stop shortcut.
            *desk = None;
            let stop = self.on_stop.clone();
            let x = open(
                &Place::default(),
                self.flow.clone(),
                self.painter.clone(),
                move || stop(),
            )?;
            *self.shortcut.lock().unwrap_or_else(|e| e.into_inner()) = Some(x.watch.shortcut);
            *desk = Some(Open::new(x, Arc::new(procs::Procs), procs::me()));
        }
        let desk = desk.as_mut().ok_or("The desktop is not open.")?;
        Ok(f(desk))
    }

    #[cfg(target_os = "linux")]
    pub fn app_named(&self, name: &str) -> Result<App, String> {
        self.with(|d| d.app_named(name))?
    }

    #[cfg(target_os = "linux")]
    pub fn run(&self, action: &Action, grant: &Grant, call: Call) -> Result<Done, String> {
        self.with(|d| d.run(action, grant, &self.flow, call))
    }

    /// Lets go of the desktop, once what runs has ended.
    #[cfg(target_os = "linux")]
    pub fn rest(&self) {
        *self.desk.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.shortcut.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    #[cfg(not(target_os = "linux"))]
    pub fn app_named(&self, _: &str) -> Result<App, String> {
        Err(not_here())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn run(&self, _: &Action, _: &Grant, _: Call) -> Result<Done, String> {
        Err(not_here())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn rest(&self) {}
}

#[cfg(not(target_os = "linux"))]
fn not_here() -> String {
    crate::support::here()
        .err()
        .unwrap_or("Not available on this system yet.")
        .into()
}
