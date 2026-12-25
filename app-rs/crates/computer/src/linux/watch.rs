//! The part that is always listening while a chat may use an app: the stop shortcut, the user's
//! own mouse and keyboard, and the sign on the screen. On a thread and an X connection of its
//! own, so it hears a stop while an action is under way or an app hangs.

use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::input::{devices, raw_mask, Keyboard};
use super::Place;
use crate::flow::Flow;
use crate::Painter;

/// How long the sign stays after the last thing done.
const STAY: Duration = Duration::from_secs(12);
const TICK: Duration = Duration::from_millis(8);
const ESCAPE: u32 = 0xff1b;

/// The first that no other program holds is the stop shortcut.
const SHORTCUTS: &[(&str, u32, u16)] = &[
    ("Ctrl+Alt+Esc", ESCAPE, CTRL | ALT),
    ("Ctrl+Alt+Shift+Esc", ESCAPE, CTRL | ALT | SHIFT),
    ("Ctrl+Shift+Esc", ESCAPE, CTRL | SHIFT),
];
const SHIFT: u16 = 1;
const LOCK: u16 = 2;
const CTRL: u16 = 4;
const ALT: u16 = 8;
const NUM: u16 = 16;

enum Cmd {
    Show(String, SyncSender<Result<(), String>>),
    Hide,
}

pub struct Watch {
    tx: Sender<Cmd>,
    pub shortcut: &'static str,
}

fn lost<E: std::fmt::Display>(e: E) -> String {
    format!("The X display went away ({e}).")
}

impl Watch {
    pub fn start(
        place: &Place,
        flow: Arc<Flow>,
        painter: Painter,
        on_stop: impl Fn() + Send + 'static,
    ) -> Result<Watch, String> {
        let (conn, screen) = x11rb::connect(place.display.as_deref()).map_err(lost)?;
        let root = conn.setup().roots[screen].root;
        let mut w = Listener {
            root,
            screen,
            keys: Keyboard::read(&conn)?,
            fake: vec![],
            stop: (0, 0),
            sign: None,
            flow,
            painter,
            on_stop: Box::new(on_stop),
            conn,
        };
        w.conn
            .xinput_xi_query_version(2, 2)
            .map_err(lost)?
            .reply()
            .map_err(|_| "This X server doesn't tell when you use the mouse (no XInput 2.2).")?;
        raw_mask(&w.conn, root, true)?;
        w.fake = devices(&w.conn)?;
        let shortcut = w.take_shortcut()?;
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("computer-watch".into())
            .spawn(move || w.run(rx))
            .map_err(lost)?;
        Ok(Watch { tx, shortcut })
    }

    /// The sign is on the screen when this is Ok.
    pub fn show(&self, app: &str) -> Result<(), String> {
        const GONE: &str = "The stop shortcut is no longer listened for: computer use ended.";
        let text = format!(
            "Wraithgrid: an agent is using {app}. {} stops it.",
            self.shortcut
        );
        let (tx, rx) = sync_channel(1);
        self.tx.send(Cmd::Show(text, tx)).map_err(|_| GONE)?;
        rx.recv_timeout(Duration::from_secs(3)).map_err(|_| GONE)?
    }

    pub fn hide(&self) {
        let _ = self.tx.send(Cmd::Hide);
    }
}

struct Sign {
    window: xproto::Window,
    text: String,
    until: Instant,
    raised: Instant,
}

struct Listener {
    conn: RustConnection,
    root: xproto::Window,
    screen: usize,
    keys: Keyboard,
    /// XTEST's own devices: what comes from them a program sent.
    fake: Vec<u16>,
    /// The stop shortcut's key and modifiers.
    stop: (u8, u16),
    sign: Option<Sign>,
    flow: Arc<Flow>,
    painter: Painter,
    on_stop: Box<dyn Fn() + Send>,
}

impl Listener {
    fn grab(&self, code: u8, mods: u16) -> Result<bool, String> {
        // Also with Caps Lock and Num Lock on.
        let mut free = true;
        for extra in [0, LOCK, NUM, LOCK | NUM] {
            let r = self
                .conn
                .grab_key(
                    false,
                    self.root,
                    (mods | extra).into(),
                    code,
                    xproto::GrabMode::ASYNC,
                    xproto::GrabMode::ASYNC,
                )
                .map_err(lost)?;
            free &= r.check().is_ok();
        }
        if !free {
            self.conn
                .ungrab_key(code, self.root, xproto::ModMask::ANY)
                .map_err(lost)?;
        }
        Ok(free)
    }

    fn take_shortcut(&mut self) -> Result<&'static str, String> {
        for (label, sym, mods) in SHORTCUTS {
            let Some((code, _)) = self.keys.find(*sym, 0) else {
                continue;
            };
            if self.grab(code, *mods)? {
                self.stop = (code, *mods);
                return Ok(label);
            }
        }
        Err(
            "Other programs hold every shortcut that could stop an agent (Ctrl+Alt+Esc), so \
             computer use can't start."
                .into(),
        )
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            let next = match self.conn.poll_for_event() {
                Ok(e) => e,
                Err(_) => {
                    // Without a way to stop it nothing goes on.
                    self.stopped();
                    return;
                }
            };
            if let Some(e) = next {
                self.heard(e);
                continue;
            }
            match rx.recv_timeout(TICK) {
                Ok(Cmd::Show(text, done)) => {
                    let r = self.show(text);
                    let _ = done.send(r);
                }
                Ok(Cmd::Hide) => self.hide(),
                Err(RecvTimeoutError::Timeout) => {
                    if self.sign.as_ref().is_some_and(|s| s.until < Instant::now()) {
                        self.hide();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn stopped(&self) {
        self.flow.stop();
        (self.on_stop)();
    }

    fn heard(&mut self, e: Event) {
        match e {
            Event::KeyPress(k) if k.detail == self.stop.0 => self.stopped(),
            Event::XinputRawKeyPress(k) => {
                self.input(k.sourceid);
                // Also while another program holds the keyboard (an open menu), when the
                // shortcut itself doesn't arrive.
                if k.detail == self.stop.0 as u32 && self.held() == self.stop.1 {
                    self.stopped();
                }
            }
            Event::XinputRawButtonPress(b) => self.input(b.sourceid),
            Event::XinputRawMotion(m) => self.input(m.sourceid),
            Event::XinputHierarchy(_) => {
                self.fake = devices(&self.conn).unwrap_or_default();
            }
            Event::MappingNotify(_) => {
                let Ok(keys) = Keyboard::read(&self.conn) else {
                    return;
                };
                self.keys = keys;
                let _ = self
                    .conn
                    .ungrab_key(self.stop.0, self.root, xproto::ModMask::ANY);
                if self.take_shortcut().is_err() {
                    self.stopped();
                }
            }
            Event::VisibilityNotify(v) if v.state != xproto::Visibility::UNOBSCURED => {
                self.raise();
            }
            _ => {}
        }
    }

    fn held(&self) -> u16 {
        let state = self
            .conn
            .query_pointer(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map_or(0, |p| u16::from(p.mask));
        state & (SHIFT | CTRL | ALT)
    }

    fn input(&self, source: u16) {
        // What a program sends while an action runs is told apart where it is sent (`input`).
        if !(self.fake.contains(&source) && self.flow.is_acting()) {
            self.flow.user_did();
        }
    }

    fn hide(&mut self) {
        if let Some(s) = self.sign.take() {
            let _ = self.conn.destroy_window(s.window);
            let _ = self.conn.flush();
        }
    }

    fn raise(&mut self) {
        let Some(s) = &mut self.sign else { return };
        // Two programs that both want to be on top would take turns for ever.
        if s.raised.elapsed() < Duration::from_millis(300) {
            return;
        }
        s.raised = Instant::now();
        let up = xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE);
        let _ = self.conn.configure_window(s.window, &up);
        let _ = self.conn.flush();
    }

    fn show(&mut self, text: String) -> Result<(), String> {
        if self.sign.as_ref().is_some_and(|s| s.text != text) {
            self.hide();
        }
        if self.sign.is_none() {
            let window = self.draw(&text)?;
            self.sign = Some(Sign {
                window,
                text,
                until: Instant::now(),
                raised: Instant::now(),
            });
        }
        let Some(s) = &mut self.sign else {
            return Err("No sign.".into());
        };
        s.until = Instant::now() + STAY;
        let window = s.window;
        let up = xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE);
        self.conn.configure_window(window, &up).map_err(lost)?;
        let shown = self
            .conn
            .get_window_attributes(window)
            .map_err(lost)?
            .reply()
            .is_ok_and(|a| a.map_state == xproto::MapState::VIEWABLE);
        if !shown {
            self.sign = None;
            return Err("The sign that an agent uses the screen could not be shown.".into());
        }
        Ok(())
    }

    /// A small window on top that clicks go through.
    fn draw(&self, text: &str) -> Result<xproto::Window, String> {
        let screen = &self.conn.setup().roots[self.screen];
        let scale = self.scale();
        let p = (self.painter)(text, scale)
            .filter(|p| p.w > 0 && p.h > 0 && p.bgrx.len() == p.w as usize * p.h as usize * 4)
            .ok_or("The sign that an agent uses the screen could not be drawn.")?;
        let id = || self.conn.generate_id().map_err(lost);
        let (window, pixmap, gc) = (id()?, id()?, id()?);
        let depth = screen.root_depth;
        self.conn
            .create_pixmap(depth, pixmap, self.root, p.w, p.h)
            .map_err(lost)?;
        self.conn
            .create_gc(gc, pixmap, &xproto::CreateGCAux::new())
            .map_err(lost)?;
        // In parts: a request has a largest size.
        let line = p.w as usize * 4;
        for (i, rows) in p.bgrx.chunks(line * 16).enumerate() {
            self.conn
                .put_image(
                    xproto::ImageFormat::Z_PIXMAP,
                    pixmap,
                    gc,
                    p.w,
                    (rows.len() / line) as u16,
                    0,
                    (i * 16) as i16,
                    0,
                    depth,
                    rows,
                )
                .map_err(lost)?;
        }
        let x = (screen.width_in_pixels.saturating_sub(p.w) / 2) as i16;
        let aux = xproto::CreateWindowAux::new()
            .override_redirect(1)
            .background_pixmap(pixmap)
            .event_mask(xproto::EventMask::VISIBILITY_CHANGE);
        self.conn
            .create_window(
                depth,
                window,
                self.root,
                x,
                0,
                p.w,
                p.h,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                0,
                &aux,
            )
            .map_err(lost)?
            .check()
            .map_err(|_| "The sign that an agent uses the screen could not be made.")?;
        self.conn
            .change_property8(
                xproto::PropMode::REPLACE,
                window,
                xproto::AtomEnum::WM_NAME,
                xproto::AtomEnum::STRING,
                b"Wraithgrid computer use",
            )
            .map_err(lost)?;
        self.conn
            .shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                xproto::ClipOrdering::UNSORTED,
                window,
                0,
                0,
                &[],
            )
            .map_err(lost)?
            .check()
            .map_err(|_| "This X server has no Shape extension: the sign would be in the way.")?;
        self.conn.map_window(window).map_err(lost)?;
        self.conn.free_gc(gc).map_err(lost)?;
        self.conn.free_pixmap(pixmap).map_err(lost)?;
        self.conn.sync().map_err(lost)?;
        Ok(window)
    }

    /// The desktop's scale, from the resources toolkits read it from.
    fn scale(&self) -> f64 {
        let text = self
            .conn
            .get_property(
                false,
                self.root,
                xproto::AtomEnum::RESOURCE_MANAGER,
                xproto::AtomEnum::STRING,
                0,
                16_384,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default();
        dpi_scale(&text)
    }
}

fn dpi_scale(resources: &str) -> f64 {
    resources
        .lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:")?.trim().parse::<f64>().ok())
        .map_or(1.0, |d| (d / 96.0).clamp(1.0, 4.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_grows_with_the_desktops_scale() {
        assert_eq!(dpi_scale("Xft.antialias:\t1\nXft.dpi:\t192\n"), 2.0);
        assert_eq!(dpi_scale("Xft.dpi:\t72\n"), 1.0);
        assert_eq!(dpi_scale(""), 1.0);
    }
}
