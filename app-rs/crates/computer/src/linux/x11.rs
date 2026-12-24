//! The desktop over X11. Any program may change the focus or put a window in the way at any
//! moment, so each input is sent with the server held still (GrabServer): what is under the
//! pointer or has the keyboard is looked up, its process checked, and the input sent, before any
//! other program gets a word in. The process comes from the server (X-Resource), not from what
//! the window says of itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wraithgrid_core::agent_tools::computer::{Button, Key, Wheel};
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::res::{self, ConnectionExt as _};
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::atspi::Atspi;
use super::input::{devices, raw_mask, Keyboard};
use super::watch::Watch;
use super::Place;
use crate::flow::{Flow, Halt};
use crate::guard::{Guard, ANOTHER};
use crate::place::{Rect, Shadow};
use crate::view::Tree;
use crate::{Ask, Desktop, Pointer, Shot, Window};

const COVERED: &str = "Refused: another window is over that place. Nothing was clicked there.";
const HELD: &str = "Refused: a program holds the mouse or keyboard (an open menu, a password \
    prompt or the lock screen), and X11 doesn't say which. Use the elements by their refs, or \
    ask the user.";
const OUTSIDE: &str = "The place is outside the window now.";

const SHIFT_L: u32 = 0xffe1;
const CONTROL_L: u32 = 0xffe3;
const ALT_L: u32 = 0xffe9;

/// Between two keys, and between two pointer steps.
const KEY_REST: Duration = Duration::from_millis(8);
const STEP_REST: Duration = Duration::from_millis(16);

/// Kinds of input, as X numbers them.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

pub(super) fn gone<E: std::fmt::Display>(e: E) -> String {
    format!("The window or the display went away ({e}).")
}

pub struct X11 {
    pub(super) conn: RustConnection,
    pub(super) screen: usize,
    pub(super) root: xproto::Window,
    flow: Arc<Flow>,
    pub watch: Watch,
    elements: Atspi,
    client_list: u32,
    wm_check: u32,
    active: u32,
    net_name: u32,
    shadow: u32,
}

impl X11 {
    pub(super) fn open(place: &Place, flow: Arc<Flow>, watch: Watch) -> Result<X11, String> {
        let (conn, screen) = x11rb::connect(place.display.as_deref()).map_err(gone)?;
        let root = conn.setup().roots[screen].root;
        if is_xwayland(&conn, root)? {
            return Err(crate::support::WAYLAND.into());
        }
        let need = |ok: bool, what: &str| {
            ok.then_some(())
                .ok_or_else(|| format!("This X server lacks {what}, which computer use needs."))
        };
        need(
            conn.res_query_version(1, 2)
                .map_err(gone)?
                .reply()
                .is_ok_and(|v| (v.server_major, v.server_minor) >= (1, 2)),
            "X-Resource 1.2",
        )?;
        need(
            conn.xtest_get_version(2, 2).map_err(gone)?.reply().is_ok(),
            "XTEST",
        )?;
        need(
            conn.xinput_xi_query_version(2, 2)
                .map_err(gone)?
                .reply()
                .is_ok(),
            "XInput 2.2",
        )?;
        {
            use x11rb::protocol::composite::ConnectionExt as _;
            // Without it the picture comes from the screen.
            let _ = conn.composite_query_version(0, 4).map_err(gone)?.reply();
        }
        let atom = |n: &str| {
            conn.intern_atom(false, n.as_bytes())
                .map_err(gone)?
                .reply()
                .map(|a| a.atom)
                .map_err(gone)
        };
        Ok(X11 {
            client_list: atom("_NET_CLIENT_LIST")?,
            wm_check: atom("_NET_SUPPORTING_WM_CHECK")?,
            active: atom("_NET_ACTIVE_WINDOW")?,
            net_name: atom("_NET_WM_NAME")?,
            shadow: atom("_GTK_FRAME_EXTENTS")?,
            elements: Atspi::open(place)?,
            conn,
            screen,
            root,
            flow,
            watch,
        })
    }

    /// The display still answers.
    pub fn is_alive(&self) -> bool {
        self.conn.get_input_focus().is_ok_and(|c| c.reply().is_ok())
    }

    pub(super) fn children(&self, w: xproto::Window) -> Result<Vec<xproto::Window>, String> {
        let r = self.conn.query_tree(w).map_err(gone)?.reply();
        Ok(r.map_err(gone)?.children)
    }

    pub(super) fn attributes(&self, w: xproto::Window) -> Option<xproto::GetWindowAttributesReply> {
        self.conn.get_window_attributes(w).ok()?.reply().ok()
    }

    pub(super) fn geometry(&self, w: xproto::Window) -> Result<xproto::GetGeometryReply, String> {
        self.conn
            .get_geometry(w)
            .map_err(gone)?
            .reply()
            .map_err(gone)
    }

    /// Where `w`'s corner is in `other`.
    pub(super) fn at_in(
        &self,
        w: xproto::Window,
        other: xproto::Window,
    ) -> Result<(i32, i32), String> {
        let r = self
            .conn
            .translate_coordinates(w, other, 0, 0)
            .map_err(gone)?
            .reply()
            .map_err(gone)?;
        Ok((r.dst_x.into(), r.dst_y.into()))
    }

    /// The process that made the window, as the server saw it connect.
    pub(super) fn pid(&self, w: xproto::Window) -> Option<u32> {
        let spec = res::ClientIdSpec {
            client: w,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        };
        let r = self.conn.res_query_client_ids(&[spec]).ok()?.reply().ok()?;
        r.ids.first()?.value.first().copied()
    }

    fn property(&self, w: xproto::Window, name: u32, max: u32) -> Vec<u8> {
        self.conn
            .get_property(false, w, name, xproto::AtomEnum::ANY, 0, max / 4)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.value)
            .unwrap_or_default()
    }

    fn numbers(&self, w: xproto::Window, name: u32, max: u32) -> Vec<u32> {
        self.conn
            .get_property(false, w, name, xproto::AtomEnum::ANY, 0, max)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| Some(r.value32()?.collect()))
            .unwrap_or_default()
    }

    pub(super) fn title(&self, w: xproto::Window) -> String {
        let mut t = self.property(w, self.net_name, 4_096);
        if t.is_empty() {
            t = self.property(w, xproto::AtomEnum::WM_NAME.into(), 4_096);
        }
        String::from_utf8_lossy(&t).into_owned()
    }

    fn managed(&self) -> bool {
        !self.numbers(self.root, self.wm_check, 1).is_empty()
    }

    fn parent(&self, w: xproto::Window) -> Result<xproto::Window, String> {
        let r = self.conn.query_tree(w).map_err(gone)?.reply();
        Ok(r.map_err(gone)?.parent)
    }

    /// The window right under the root that `w` is in: its frame, or itself.
    pub(super) fn frame_of(&self, w: xproto::Window) -> Result<xproto::Window, String> {
        let mut w = w;
        loop {
            match self.parent(w)? {
                p if p == self.root || p == x11rb::NONE => return Ok(w),
                p => w = p,
            }
        }
    }

    /// Runs `f` with no other program's request handled meanwhile.
    pub(super) fn held_still<R>(&self, f: impl FnOnce() -> Result<R, String>) -> Result<R, String> {
        self.conn.grab_server().map_err(gone)?;
        let r = f();
        let _ = self.conn.ungrab_server();
        let _ = self.conn.flush();
        r
    }

    /// The window that has the keyboard is `w` or in it, and is its program's.
    fn has_keyboard(&self, w: &Window) -> Result<bool, String> {
        let focus = self
            .conn
            .get_input_focus()
            .map_err(gone)?
            .reply()
            .map_err(gone)?
            .focus;
        // 0: none; 1: whatever is under the pointer.
        if focus <= 1 || focus == self.root || self.pid(focus) != Some(w.pid) {
            return Ok(false);
        }
        let mut at = focus;
        while at != w.id {
            at = self.parent(at)?;
            if at == self.root || at == x11rb::NONE {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The windows at a place of the screen, from the outermost in: what a click would reach.
    fn under(&self, x: i32, y: i32) -> Result<Vec<xproto::Window>, String> {
        let mut chain = vec![];
        let mut at = self.root;
        loop {
            let r = self
                .conn
                .translate_coordinates(self.root, at, x as i16, y as i16)
                .map_err(gone)?
                .reply()
                .map_err(gone)?;
            if r.child == x11rb::NONE {
                return Ok(chain);
            }
            chain.push(r.child);
            at = r.child;
        }
    }

    /// Whether another program holds the keyboard or pointer: then the input goes to that one,
    /// wherever the focus is.
    fn is_free(&self, keyboard: bool) -> Result<(), String> {
        let mode = xproto::GrabMode::ASYNC;
        let now = x11rb::CURRENT_TIME;
        let status = if keyboard {
            let r = self.conn.grab_keyboard(true, self.root, now, mode, mode);
            r.map_err(gone)?.reply().map_err(gone)?.status
        } else {
            let none = xproto::EventMask::NO_EVENT;
            let c = &self.conn;
            let r = c.grab_pointer(true, self.root, none, mode, mode, 0u32, 0u32, now);
            r.map_err(gone)?.reply().map_err(gone)?.status
        };
        if status != xproto::GrabStatus::SUCCESS {
            return Err(HELD.into());
        }
        if keyboard {
            self.conn.ungrab_keyboard(now).map_err(gone)?;
        } else {
            self.conn.ungrab_pointer(now).map_err(gone)?;
        }
        Ok(())
    }

    /// Another program listens for this combination everywhere: it would act, not the app.
    fn is_desktops(&self, code: u8, mods: u16) -> Result<bool, String> {
        let mode = xproto::GrabMode::ASYNC;
        let taken = self
            .conn
            .grab_key(false, self.root, mods.into(), code, mode, mode)
            .map_err(gone)?
            .check()
            .is_err();
        if !taken {
            self.conn
                .ungrab_key(code, self.root, mods.into())
                .map_err(gone)?;
        }
        Ok(taken)
    }

    fn fake(&self, kind: u8, detail: u8, x: i32, y: i32) -> Result<(), String> {
        self.conn
            .xtest_fake_input(
                kind,
                detail,
                x11rb::CURRENT_TIME,
                self.root,
                x as i16,
                y as i16,
                0,
            )
            .map_err(gone)?;
        Ok(())
    }

    /// Reads the input the server saw since the last time. More than the `sent` presses, or any
    /// from a real device, is the user's (or a program that acts for one, like a remote desktop).
    fn heard(&self, fake: &[u16], sent: Option<usize>) -> Result<(), String> {
        self.conn.sync().map_err(gone)?;
        let (mut presses, mut real) = (0, false);
        while let Some(e) = self.conn.poll_for_event().map_err(gone)? {
            let mut from = |source: u16, press: bool| {
                if !fake.contains(&source) {
                    real = true;
                } else if press {
                    presses += 1;
                } else {
                    real |= sent.is_none();
                }
            };
            match e {
                Event::XinputRawKeyPress(k) => from(k.sourceid, true),
                Event::XinputRawButtonPress(b) => from(b.sourceid, true),
                Event::XinputRawMotion(m) => from(m.sourceid, false),
                _ => {}
            }
        }
        if real || presses > sent.unwrap_or(0) {
            self.flow.user_did();
        }
        Ok(())
    }

    /// Listens for the user while `f` sends input.
    fn listening<R>(&self, f: impl FnOnce(&[u16]) -> R) -> Result<R, String> {
        // What is still unread is from before.
        while self.conn.poll_for_event().map_err(gone)?.is_some() {}
        let fake = devices(&self.conn)?;
        raw_mask(&self.conn, self.root, true)?;
        let r = f(&fake);
        let _ = raw_mask(&self.conn, self.root, false);
        Ok(r)
    }

    fn point(
        &self,
        w: &Window,
        group: &[Pointer],
        guard: &Guard,
        fake: &[u16],
        down: &mut Option<Button>,
    ) -> Result<(), String> {
        guard.admit(w.pid, &w.class)?;
        self.held_still(|| {
            self.heard(fake, None)?;
            guard.still(w.pid)?;
            let (ox, oy) = self.at_in(w.id, self.root)?;
            for p in group {
                let Pointer::Move(x, y) = p else { continue };
                let chain = self.under(ox + x, oy + y)?;
                let Some(at) = chain.iter().position(|c| *c == w.id) else {
                    let g = self.geometry(w.id)?;
                    let out = *x >= g.width as i32 || *y >= g.height as i32;
                    return Err(if out { OUTSIDE } else { COVERED }.into());
                };
                if chain[at..].iter().any(|c| self.pid(*c) != Some(w.pid)) {
                    return Err(ANOTHER.into());
                }
            }
            if down.is_none() {
                self.is_free(false)?;
            }
            // The last word: a stop between here and the input is impossible to tell from one
            // right after it.
            guard.go()?;
            let mut sent = 0;
            for p in group {
                match p {
                    Pointer::Move(x, y) => self.fake(MOTION, 0, ox + x, oy + y)?,
                    Pointer::Down(b) => {
                        self.fake(BUTTON_PRESS, number(*b), 0, 0)?;
                        *down = Some(*b);
                        sent += 1;
                    }
                    Pointer::Up(b) => {
                        self.fake(BUTTON_RELEASE, number(*b), 0, 0)?;
                        *down = None;
                    }
                    Pointer::Turn(to) => {
                        let n = match to {
                            Wheel::Up => 4,
                            Wheel::Down => 5,
                            Wheel::Left => 6,
                            Wheel::Right => 7,
                        };
                        self.fake(BUTTON_PRESS, n, 0, 0)?;
                        self.fake(BUTTON_RELEASE, n, 0, 0)?;
                        sent += 1;
                    }
                }
            }
            self.heard(fake, Some(sent))
        })
    }

    fn key(
        &self,
        w: &Window,
        key: &Key,
        guard: &Guard,
        board: &Keyboard,
        fake: &[u16],
    ) -> Result<(), String> {
        guard.admit(w.pid, &w.class)?;
        self.held_still(|| {
            self.heard(fake, None)?;
            guard.still(w.pid)?;
            let state = self
                .conn
                .query_pointer(self.root)
                .map_err(gone)?
                .reply()
                .map_err(gone)?
                .mask;
            let state = u16::from(state);
            // The user holds a modifier or a mouse button: the key would mean something else.
            if state & (1 | 4 | 8 | 64) != 0 || state & 0x1f00 != 0 {
                self.flow.user_did();
                return Err(Halt::User.why().into());
            }
            let group = (state >> 13 & 3) as usize;
            let (code, mut shift) = board.find(key.sym, group).ok_or_else(|| {
                format!(
                    "The keyboard layout in use has no key for {:?}. Type into the field by its \
                     ref, or ask the user.",
                    key.label
                )
            })?;
            // Caps Lock turns letters around.
            if state & 2 != 0 && char::from_u32(key.sym).is_some_and(|c| c.is_ascii_alphabetic()) {
                shift = !shift;
            }
            shift |= key.shift;
            if !self.has_keyboard(w)? {
                return Err(ANOTHER.into());
            }
            self.is_free(true)?;
            let mods = shift as u16 | (key.ctrl as u16) << 2 | (key.alt as u16) << 3;
            if self.is_desktops(code, mods)? {
                return Err(format!(
                    "Refused: {} is a shortcut of the desktop or another program.",
                    key.label
                ));
            }
            let mut codes = vec![];
            for (on, sym) in [(key.ctrl, CONTROL_L), (key.alt, ALT_L), (shift, SHIFT_L)] {
                if on {
                    codes.push(board.find(sym, 0).ok_or("The keyboard has no such key.")?.0);
                }
            }
            codes.push(code);
            guard.go()?;
            for c in &codes {
                self.fake(KEY_PRESS, *c, 0, 0)?;
            }
            for c in codes.iter().rev() {
                self.fake(KEY_RELEASE, *c, 0, 0)?;
            }
            self.heard(fake, Some(codes.len()))
        })
    }
}

fn number(b: Button) -> u8 {
    match b {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

/// An X server that is a Wayland desktop's: it sees only its own windows, and none of the
/// user's mouse and keyboard elsewhere.
fn is_xwayland(conn: &RustConnection, root: xproto::Window) -> Result<bool, String> {
    let ext = conn.query_extension(b"XWAYLAND").map_err(gone)?.reply();
    if ext.map_err(gone)?.present {
        return Ok(true);
    }
    // Older ones have no such extension, but name their outputs so.
    let Some(r) = conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return Ok(false);
    };
    Ok(r.outputs.iter().any(|o| {
        conn.randr_get_output_info(*o, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|i| i.name.starts_with(b"XWAYLAND"))
    }))
}

impl Desktop for X11 {
    fn sign(&mut self, app: &str) -> Result<(), String> {
        self.watch.show(app)
    }

    fn windows(&mut self) -> Result<Vec<Window>, String> {
        let mut ids = self.numbers(self.root, self.client_list, 4_096);
        let managed = self.managed() && !ids.is_empty();
        if !managed {
            ids = self.children(self.root)?;
        }
        let mut out = vec![];
        for id in ids {
            let Some(a) = self.attributes(id) else {
                continue;
            };
            if a.map_state != xproto::MapState::VIEWABLE
                || a.class == xproto::WindowClass::INPUT_ONLY
                || a.override_redirect
            {
                continue;
            }
            let (Ok(g), Ok((x, y))) = (self.geometry(id), self.at_in(id, self.root)) else {
                continue;
            };
            if g.width < 2 || g.height < 2 {
                continue;
            }
            let class = self.property(id, xproto::AtomEnum::WM_CLASS.into(), 1_024);
            out.push(Window {
                id,
                title: self.title(id),
                class: String::from_utf8_lossy(&class).into_owned(),
                pid: self.pid(id).unwrap_or(0),
                at: Rect::new(x, y, g.width.into(), g.height.into()),
            });
        }
        Ok(out)
    }

    fn tree(&mut self, w: &Window, guard: &Guard) -> Result<Tree, String> {
        guard.admit(w.pid, &w.class)?;
        let s = self.numbers(w.id, self.shadow, 4);
        let shadow: Shadow = match s[..] {
            [l, r, t, b] if s.iter().all(|n| *n < 500) => [l as i32, r as i32, t as i32, b as i32],
            _ => [0; 4],
        };
        self.elements.tree(w, shadow, guard)
    }

    fn capture(&mut self, w: &Window, guard: &Guard) -> Result<Shot, String> {
        guard.admit(w.pid, &w.class)?;
        self.shoot(w)
    }

    fn activate(&mut self, w: &Window, guard: &Guard) -> Result<(), String> {
        guard.admit(w.pid, &w.class)?;
        let frame = self.frame_of(w.id)?;
        if self.has_keyboard(w)? && !self.covered(w, frame)? {
            return Ok(());
        }
        if self.managed() {
            let e = xproto::ClientMessageEvent::new(32, w.id, self.active, [2u32, 0, 0, 0, 0]);
            let to =
                xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
            self.conn
                .send_event(false, self.root, to, e)
                .map_err(gone)?;
        } else {
            let up = xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE);
            self.conn.configure_window(w.id, &up).map_err(gone)?;
            self.conn
                .set_input_focus(xproto::InputFocus::PARENT, w.id, x11rb::CURRENT_TIME)
                .map_err(gone)?;
        }
        self.conn.flush().map_err(gone)?;
        let until = Instant::now() + Duration::from_millis(1_500);
        while Instant::now() < until {
            guard
                .leave
                .sleep(Duration::from_millis(30))
                .map_err(|h| h.why())?;
            if self.has_keyboard(w)? {
                // The sign goes back over what was raised.
                return self.watch.show(&guard.app());
            }
        }
        Err("The window could not be brought to the front. Ask the user to click it.".into())
    }

    fn element(&mut self, w: &Window, id: &str, ask: &Ask, guard: &Guard) -> Result<bool, String> {
        self.elements.ask(w, id, ask, guard)
    }

    fn pointer(&mut self, w: &Window, steps: &[Vec<Pointer>], guard: &Guard) -> Result<(), String> {
        let start = steps.iter().flatten().find_map(|p| match p {
            Pointer::Move(x, y) => Some((*x, *y)),
            _ => None,
        });
        self.listening(|fake| {
            let mut down = None;
            let mut r = Ok(());
            for (i, group) in steps.iter().enumerate() {
                r = self.point(w, group, guard, fake, &mut down);
                if r.is_ok() && i + 1 < steps.len() {
                    r = guard.leave.sleep(STEP_REST).map_err(|h| h.why().into());
                }
                if r.is_err() {
                    break;
                }
            }
            if let Some(b) = down {
                // Stopped in the middle of a drag: back to where it began, then let go, so
                // nothing is dropped anywhere else.
                if let (Some((x, y)), Ok((ox, oy))) = (start, self.at_in(w.id, self.root)) {
                    let _ = self.fake(MOTION, 0, ox + x, oy + y);
                }
                let _ = self.fake(BUTTON_RELEASE, number(b), 0, 0);
                let _ = self.conn.sync();
            }
            r
        })?
    }

    fn keys(&mut self, w: &Window, keys: &[Key], guard: &Guard) -> (usize, Result<(), String>) {
        let board = match Keyboard::read(&self.conn) {
            Ok(b) => b,
            Err(e) => return (0, Err(e)),
        };
        let mut n = 0;
        let r = self.listening(|fake| {
            for k in keys {
                self.key(w, k, guard, &board, fake)?;
                n += 1;
                guard.leave.sleep(KEY_REST).map_err(|h| h.why())?;
            }
            Ok(())
        });
        (n, r.and_then(|r| r))
    }
}
