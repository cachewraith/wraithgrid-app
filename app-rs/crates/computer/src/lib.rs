//! Computer use (#289, ADR 0010): an agent looks at and controls a desktop app the user allowed
//! for its chat. The rules are here and pure: which apps are never allowed (`policy`), who was
//! allowed what (`grants`), when an action must stop (`flow`), what is asked of the system
//! (`engine`, over the [`Desktop`] trait). A system is one implementation of that trait: Linux on
//! X11 (`linux`). The others say so (`support`).
//!
//! A rule the system can't guarantee refuses the action, with the reason.

pub mod engine;
pub mod flow;
pub mod grants;
pub mod guard;
pub mod hands;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod place;
pub mod policy;
pub mod support;
pub mod view;

use std::sync::Arc;

use wraithgrid_core::agent_tools::computer::{Button, Key, Wheel};

use guard::Guard;
use place::Rect;
use view::Tree;

/// An open window, as the system tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The system's own id.
    pub id: u32,
    pub title: String,
    /// What the window says its program is: only ever a reason to refuse.
    pub class: String,
    /// The process that owns it, as the system knows it (not as the window says).
    pub pid: u32,
    /// On the screen, in pixels.
    pub at: Rect,
}

/// What a window shows, opaque, one RGB triple a pixel.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Move(i32, i32),
    Down(Button),
    Up(Button),
    Turn(Wheel),
}

/// What can be asked of an element itself, without pointer or keyboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Its own action: a button's click, a checkbox's toggle.
    Act,
    Focus,
    Insert(String),
    Replace(String),
}

/// The sign as a picture.
pub struct Painted {
    pub w: u16,
    pub h: u16,
    /// Blue, green, red and one unused byte a pixel.
    pub bgrx: Vec<u8>,
}

/// Draws the sign's words at a scale. The window has the fonts; this crate has none.
pub type Painter = Arc<dyn Fn(&str, f64) -> Option<Painted> + Send + Sync>;

/// One system's way to look at windows and use them. Every input goes through the [`Guard`],
/// which the implementation asks again right before each step, so that what it checked is still
/// so when the input arrives.
pub trait Desktop {
    /// Shows on the screen that an agent uses `app`, and how to stop it. Nothing is looked at
    /// or done without it.
    fn sign(&mut self, app: &str) -> Result<(), String>;
    fn windows(&mut self) -> Result<Vec<Window>, String>;
    /// The elements on show in the window. Never the value of a password field.
    fn tree(&mut self, w: &Window, guard: &Guard) -> Result<Tree, String>;
    /// This window's own pixels and nothing else's.
    fn capture(&mut self, w: &Window, guard: &Guard) -> Result<Shot, String>;
    /// Brings the window to the front, with the keyboard.
    fn activate(&mut self, w: &Window, guard: &Guard) -> Result<(), String>;
    /// False when the element doesn't offer that.
    fn element(&mut self, w: &Window, id: &str, ask: &Ask, guard: &Guard) -> Result<bool, String>;
    /// Pointer steps in the window's pixels; each group happens as one. A button still down at
    /// the end, also of a stopped action, is let go.
    fn pointer(&mut self, w: &Window, steps: &[Vec<Pointer>], guard: &Guard) -> Result<(), String>;
    /// Keys to the window, one at a time. How many went in, with why it ended early.
    fn keys(&mut self, w: &Window, keys: &[Key], guard: &Guard) -> (usize, Result<(), String>);
}
