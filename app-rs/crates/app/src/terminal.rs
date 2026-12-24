//! A terminal pane: `alacritty_terminal` keeps the grid, our own GPUI element draws it
//! (Zed's terminal_view is GPL and only read for reference). Panes live in the background
//! host (ADR 0001/0004), so the view only draws and sends input: the host's reader thread
//! parses output straight into the grid (`TermCore::feed`) and wakes the view at most once
//! per frame, and closing a view never stops the agent. Links, OSC notices and copies, mouse
//! reporting, the bell and the Settings → Terminal options as xterm had them in 2.16 (#225).

mod links;
mod mouse;
mod osc;

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config as TermConfig, RenderableContent, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Color, CursorShape, CursorStyle as TermCursorStyle, NamedColor, Processor, Rgb, StdSyncHandler,
};
use futures::StreamExt as _;
use gpui_kit::component::input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::keys::{self, Mods};

/// Settings → Terminal (`termLineHeight`, `termScrollback`, `termCursor`, `termBlink`,
/// `termCopyOnSelect`, `termBell`), synced from the config whenever it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct TermPrefs {
    /// Times the font's own line height (1.15 by default).
    pub line_height: f32,
    pub scrollback: usize,
    pub cursor: CursorShape,
    pub blink: bool,
    pub copy_on_select: bool,
    pub bell: Bell,
    /// `notifyVolume`, for the bell's sound.
    pub volume: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bell {
    Off,
    Visual,
    Sound,
}

const DEFAULT_PREFS: TermPrefs = TermPrefs {
    line_height: 1.15,
    scrollback: 5000,
    cursor: CursorShape::Block,
    blink: true,
    copy_on_select: false,
    bell: Bell::Off,
    volume: 60,
};

static PREFS: RwLock<TermPrefs> = RwLock::new(DEFAULT_PREFS);

/// The terminal options from the config's prefs (missing or invalid ones take their
/// defaults).
pub fn term_prefs_from(prefs: &serde_json::Map<String, serde_json::Value>) -> TermPrefs {
    use wraithgrid_core::prefs::{flag, number, parse_prefs, text};
    let p = &parse_prefs(Some(&serde_json::Value::Object(prefs.clone())));
    TermPrefs {
        line_height: number(p, "termLineHeight") as f32 / 100.,
        scrollback: number(p, "termScrollback").max(0) as usize,
        cursor: match text(p, "termCursor") {
            "bar" => CursorShape::Beam,
            "underline" => CursorShape::Underline,
            _ => CursorShape::Block,
        },
        blink: flag(p, "termBlink"),
        copy_on_select: flag(p, "termCopyOnSelect"),
        bell: match text(p, "termBell") {
            "visual" => Bell::Visual,
            "sound" => Bell::Sound,
            _ => Bell::Off,
        },
        volume: number(p, "notifyVolume"),
    }
}

/// Takes the terminal options from the config's prefs (like `motion::sync`).
pub fn sync_prefs(prefs: &serde_json::Map<String, serde_json::Value>) {
    let next = term_prefs_from(prefs);
    if let Ok(mut p) = PREFS.write() {
        *p = next;
    }
}

fn prefs() -> TermPrefs {
    PREFS.read().map(|p| p.clone()).unwrap_or(DEFAULT_PREFS)
}

/// The grid's options for these prefs: scrollback, and the cursor a program didn't set.
fn term_config(p: &TermPrefs) -> TermConfig {
    TermConfig {
        scrolling_history: p.scrollback,
        default_cursor_style: TermCursorStyle {
            shape: p.cursor,
            blinking: p.blink,
        },
        ..TermConfig::default()
    }
}

/// xterm's cursor blink: half a period on, half off.
const BLINK: Duration = Duration::from_millis(600);
/// The bell rings at most this often (a program can print a stream of BELs).
const BELL_GAP: Duration = Duration::from_millis(200);

/// The terminal font from Settings, at the app's zoom. Set by the window as a global so
/// every pane follows a change at once.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalStyle {
    pub family: String,
    pub size: f32,
}

impl Global for TerminalStyle {}

/// The installed monospace family for code and paths outside terminals: GPUI's generic
/// `monospace` doesn't resolve on Linux. Resolved once at startup.
pub struct MonoFont(pub SharedString);

impl Global for MonoFont {}

/// Picks the first installed of the Settings font and the fallbacks.
pub fn resolve_mono(preferred: &str, cx: &App) -> SharedString {
    let installed = cx.text_system().all_font_names();
    std::iter::once(preferred)
        .chain(MONO_FAMILIES.iter().copied())
        .find(|f| installed.iter().any(|i| i == f))
        .unwrap_or("monospace")
        .to_string()
        .into()
}

pub fn mono(cx: &App) -> SharedString {
    cx.try_global::<MonoFont>()
        .map(|m| m.0.clone())
        .unwrap_or_else(|| "monospace".into())
}

/// A pane's terminal tells the window when something was sent (Enter), so the pane has a
/// conversation to continue next time (`hasConversation`), and what its program asked for.
pub enum TerminalEvent {
    Submitted,
    /// The program asked for a notification (OSC 9 / 777 / 99): the window shows it as a
    /// system notification, as 2.16's `paneNotice` did.
    Notice {
        title: String,
        body: String,
    },
    /// The program rang the bell (BEL). The terminal flashes or sounds it itself (Settings →
    /// Terminal bell); the window does nothing more with it today.
    Bell,
}
/// Fallbacks after the Settings font, until one is bundled (`WRAITHGRID_FONT` overrides).
const MONO_FAMILIES: &[&str] = &[
    "JetBrains Mono",
    "JetBrainsMono Nerd Font Mono",
    "Fira Code",
    "IBM Plex Mono",
    "Source Code Pro",
    "Cascadia Mono",
    "SF Mono",
    "Menlo",
    "Consolas",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

struct GridSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Sends text to the pane's process (through the host).
pub type PaneWriter = Arc<dyn Fn(&str) + Send + Sync>;
/// Tells the pane's process its new size (through the host).
pub type PaneResizer = Arc<dyn Fn(u16, u16) + Send + Sync>;
/// Starts or reattaches the pane once its size is known.
pub type PaneStarter = Box<dyn FnOnce(u16, u16, &mut App)>;

/// Terminal replies (device attributes, cursor reports) go straight back to the process; a
/// copy (OSC 52) and the bell wait for the view. A clipboard read is never answered (alacritty
/// only takes copies by default): a program in a pane must not see what was copied.
#[derive(Clone)]
pub struct Listener {
    writer: PaneWriter,
    title: Arc<Mutex<Option<String>>>,
    copied: Arc<Mutex<Option<String>>>,
    bell: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::PtyWrite(text) => (self.writer)(&text),
            TermEvent::Title(title) => *self.title.lock().unwrap() = Some(title),
            TermEvent::ResetTitle => *self.title.lock().unwrap() = None,
            TermEvent::ClipboardStore(_, text) => {
                if let Some(text) = osc::copy_text(text) {
                    *self.copied.lock().unwrap() = Some(text);
                }
            }
            TermEvent::Bell => self.bell.store(true, Ordering::Release),
            _ => {}
        }
    }
}

/// A pane's screen state, shared by the host's reader thread (which parses into it) and
/// the view (which draws it).
/// `WRAITHGRID_TERM_TIMING=1` (#208): prints each key's path to stderr, `term-timing: write
/// W echo E paint P ms` (from the key press to `host.write`, to the echo's `feed`, to the
/// frame that drew it), every frame's layout time as `term-frame: layout L ms`, and the
/// window's whole frame as `shell-frame: work W ms` (`shell/bench.rs`).
static TIMING: LazyLock<bool> =
    LazyLock::new(|| std::env::var("WRAITHGRID_TERM_TIMING").is_ok_and(|v| v == "1"));
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
/// The pane grid is moving (a divider drag, a split / close / zoom tween, #209).
static HOLD: AtomicBool = AtomicBool::new(false);
/// Pty resizes sent, for `shell/bench.rs`.
static RESIZES: AtomicU64 = AtomicU64::new(0);

pub fn resizes_sent() -> u64 {
    RESIZES.load(Ordering::Relaxed)
}

/// While the grid moves, terminals keep drawing at their grid size (clipped or padded) and
/// resize the grid and the pty once, on the first frame after it stops.
pub fn hold_resizes(on: bool) {
    HOLD.store(on, Ordering::Relaxed);
}

/// `WRAITHGRID_TERM_TIMING=1` is on.
pub fn timing() -> bool {
    *TIMING
}

/// Milliseconds since the first timing line, to line up the timing lines.
pub fn stamp() -> f64 {
    EPOCH.elapsed().as_secs_f64() * 1e3
}

/// One key's timestamps while `TIMING` is on.
#[derive(Default)]
struct Probe {
    key: Option<Instant>,
    sent: Option<Instant>,
    fed: Option<Instant>,
}

pub struct TermCore {
    term: FairMutex<Term<Listener>>,
    parser: Mutex<Processor<StdSyncHandler>>,
    dirty: AtomicBool,
    wake: futures::channel::mpsc::UnboundedSender<()>,
    wake_rx: Mutex<Option<futures::channel::mpsc::UnboundedReceiver<()>>>,
    title: Arc<Mutex<Option<String>>>,
    /// Why the pane stopped: its exit, or an error starting it.
    ended: Mutex<Option<String>>,
    bytes: AtomicU64,
    probe: Mutex<Probe>,
    /// OSC 52: text the program copied, for the view to put on the clipboard.
    copied: Arc<Mutex<Option<String>>>,
    /// BEL since the view last looked.
    bell: Arc<AtomicBool>,
    /// OSC 9 / 777 / 99 found in the output, and notices waiting for the view.
    scanner: Mutex<osc::OscScanner>,
    notices: Mutex<Vec<osc::TermNotice>>,
    /// Something may be typed at the prompt and not entered (#279).
    line_open: AtomicBool,
}

/// Whether a prompt line holds text after `data` was typed; `was`: it did before.
fn line_left_open(was: bool, data: &str) -> bool {
    match data.rfind(['\r', '\x03']) {
        Some(at) => at + 1 < data.len(),
        None => was || !data.is_empty(),
    }
}

impl TermCore {
    pub fn new(writer: PaneWriter) -> Arc<TermCore> {
        let title = Arc::new(Mutex::new(None));
        let copied = Arc::new(Mutex::new(None));
        let bell = Arc::new(AtomicBool::new(false));
        let listener = Listener {
            writer,
            title: title.clone(),
            copied: copied.clone(),
            bell: bell.clone(),
        };
        let config = term_config(&prefs());
        let (wake, wake_rx) = futures::channel::mpsc::unbounded();
        Arc::new(TermCore {
            term: FairMutex::new(Term::new(
                config,
                &GridSize { cols: 80, rows: 24 },
                listener,
            )),
            parser: Mutex::new(Processor::new()),
            dirty: AtomicBool::new(false),
            wake,
            wake_rx: Mutex::new(Some(wake_rx)),
            title,
            ended: Mutex::new(None),
            bytes: AtomicU64::new(0),
            probe: Mutex::default(),
            copied,
            bell,
            scanner: Mutex::default(),
            notices: Mutex::default(),
            line_open: AtomicBool::new(false),
        })
    }

    /// Parses output into the grid. Called on the host's reader thread.
    pub fn feed(&self, data: &str) {
        let found = self.scanner.lock().unwrap().feed(data.as_bytes());
        if !found.is_empty() {
            let mut notices = self.notices.lock().unwrap();
            // A program can't pile them up while the view isn't looking.
            if notices.len() < 8 {
                notices.extend(found);
            }
        }
        let mut parser = self.parser.lock().unwrap();
        // Small slices, so the view never waits on a whole read for the lock (ADR 0005).
        for slice in data.as_bytes().chunks(4096) {
            parser.advance(&mut *self.term.lock(), slice);
        }
        self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        if *TIMING {
            let mut probe = self.probe.lock().unwrap();
            if probe.sent.is_some() && probe.fed.is_none() {
                probe.fed = Some(Instant::now());
            }
        }
        self.wake();
    }

    /// The pane stopped (`message` says why); its screen stays.
    pub fn end(&self, message: String) {
        *self.ended.lock().unwrap() = Some(message);
        self.wake();
    }

    /// Reattached to a shell that ran before: what stands at its prompt isn't known.
    pub fn reattached(&self) {
        self.line_open.store(true, Ordering::Relaxed);
    }

    fn wake(&self) {
        // One wake-up per frame at most: the view clears the flag when it draws.
        if !self.dirty.swap(true, Ordering::AcqRel) {
            let _ = self.wake.unbounded_send(());
        }
    }

    pub fn title(&self) -> Option<String> {
        self.title.lock().unwrap().clone()
    }

    pub fn ended(&self) -> Option<String> {
        self.ended.lock().unwrap().clone()
    }
}

pub struct TerminalView {
    focus: FocusHandle,
    core: Arc<TermCore>,
    writer: PaneWriter,
    resizer: PaneResizer,
    starter: Option<PaneStarter>,
    /// What the pane runs, shown until the program sets a title.
    command: String,
    /// Bytes Shift+Enter sends for "new line" in this pane's CLI (claude's ESC CR).
    new_line: Option<&'static str>,
    /// The resolved family for the Settings font, cached until the Settings font changes.
    family: Option<(String, String)>,
    size: (usize, usize),
    cell: Size<Pixels>,
    origin: Point<Pixels>,
    cursor_bounds: Option<Bounds<Pixels>>,
    marked: Option<String>,
    selecting: bool,
    /// Scrolled back or text selected since the last key: the next key undoes both.
    moved: bool,
    scroll_px: Pixels,
    /// An agent CLI's pane (not a shell): Ctrl+V pastes a clipboard image as a file path.
    agent: bool,
    /// A chat's terminal drawer, not a pane: no well of its own (the drawer is one).
    drawer: bool,
    /// The link under the mouse: its screen row, columns and address.
    hover: Option<(usize, Range<usize>, String)>,
    /// The link a left press went down on: a release there without a drag opens it.
    pressed_link: Option<String>,
    /// The button held for mouse reporting, and the cell last reported.
    report_button: Option<mouse::Button>,
    report_cell: Option<(usize, usize)>,
    /// The options last given to the grid (scrollback, cursor), so they're set on a change.
    applied: Option<(usize, CursorShape, bool)>,
    /// The cursor blinks from here (a key restarts it), and blinked in the last frame.
    blink_from: Instant,
    blinking: bool,
    /// The visual bell: how many times it flashed (its animation's key), and the last ring.
    bells: u32,
    rang_at: Option<Instant>,
    /// The background as last drawn: the well around the grid is the same.
    background: Option<Hsla>,
    _pump: Task<()>,
    _blink: Task<()>,
}

impl TerminalView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        core: Arc<TermCore>,
        writer: PaneWriter,
        resizer: PaneResizer,
        starter: PaneStarter,
        command: String,
        new_line: Option<&'static str>,
        (agent, drawer): (bool, bool),
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rx = core
            .wake_rx
            .lock()
            .unwrap()
            .take()
            .expect("one view per pane core");
        let pump_core = core.clone();
        // Output is drawn on the next frame: GPUI folds every notify before a frame into
        // that frame, so a stream never draws more often than the display does, and the
        // first echo after a quiet spell waits for no timer (#208).
        let pump = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                pump_core.dirty.store(false, Ordering::Release);
                if this
                    .update(cx, |this, cx| {
                        this.take_requests(cx);
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        // A blinking cursor is drawn again at each half period, only while it blinks.
        let blink = cx.spawn(async move |this, cx| loop {
            let Ok(wait) = this.update(cx, |this, cx| {
                if this.blinking {
                    cx.notify();
                }
                let into = this.blink_from.elapsed().as_millis() % BLINK.as_millis();
                BLINK - Duration::from_millis(into as u64)
            }) else {
                break;
            };
            cx.background_executor()
                .timer(wait.max(Duration::from_millis(20)))
                .await;
        });
        Self {
            focus: cx.focus_handle(),
            core,
            writer,
            resizer,
            starter: Some(starter),
            command,
            new_line,
            family: None,
            size: (0, 0),
            cell: size(px(8.), px(17.)),
            origin: Point::default(),
            cursor_bounds: None,
            marked: None,
            selecting: false,
            moved: false,
            scroll_px: px(0.),
            agent,
            drawer,
            hover: None,
            pressed_link: None,
            report_button: None,
            report_cell: None,
            applied: None,
            blink_from: Instant::now(),
            blinking: false,
            bells: 0,
            rang_at: None,
            background: None,
            _pump: pump,
            _blink: blink,
        }
    }

    /// What the program asked for since the last frame: a copy (OSC 52), notifications
    /// (OSC 9 / 777 / 99) and the bell.
    fn take_requests(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.core.copied.lock().unwrap().take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        let notices = std::mem::take(&mut *self.core.notices.lock().unwrap());
        for n in notices {
            cx.emit(TerminalEvent::Notice {
                title: n.title,
                body: n.body,
            });
        }
        if self.core.bell.swap(false, Ordering::AcqRel) {
            self.ring(cx);
        }
    }

    /// The bell (`onBell`): a flash or a soft sound by Settings → Terminal bell, at most every
    /// `BELL_GAP`; the window hears of it either way.
    fn ring(&mut self, cx: &mut Context<Self>) {
        if self.rang_at.is_some_and(|t| t.elapsed() < BELL_GAP) {
            return;
        }
        self.rang_at = Some(Instant::now());
        let p = prefs();
        match p.bell {
            Bell::Visual => self.bells = self.bells.wrapping_add(1),
            Bell::Sound => crate::sounds::play("soft", crate::sounds::SoundEvent::Done, p.volume),
            Bell::Off => {}
        }
        cx.emit(TerminalEvent::Bell);
    }

    pub fn title(&self) -> String {
        self.core.title().unwrap_or_else(|| self.command.clone())
    }

    pub fn ended(&self) -> Option<String> {
        self.core.ended()
    }

    /// Its width in columns as last laid out (0 before its first layout).
    pub fn cols(&self) -> usize {
        self.size.0
    }

    fn write(&mut self, bytes: &[u8]) {
        // A key shows the cursor at once; it blinks again from here.
        self.blink_from = Instant::now();
        // Typing goes back to the bottom and drops a selection; the grid is locked for that
        // only when the view was scrolled or text selected, not on every key (#208).
        if std::mem::take(&mut self.moved) {
            let mut term = self.core.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        // Valid UTF-8 (every key) passes as is; only a stray byte is replaced.
        let data = String::from_utf8_lossy(bytes);
        let open = &self.core.line_open;
        open.store(
            line_left_open(open.load(Ordering::Relaxed), &data),
            Ordering::Relaxed,
        );
        (self.writer)(&data);
        if *TIMING {
            let mut probe = self.core.probe.lock().unwrap();
            if probe.key.is_some() && probe.sent.is_none() {
                probe.sent = Some(Instant::now());
            }
        }
    }

    /// Types `input` as if from the keyboard (a saved command, #279).
    pub fn type_input(&mut self, input: &str) {
        self.write(input.as_bytes());
    }

    /// Something may stand at the prompt, typed and not entered.
    pub fn line_open(&self) -> bool {
        self.core.line_open.load(Ordering::Relaxed)
    }

    /// A full-screen program (an editor, a pager) has the terminal.
    pub fn full_screen(&self) -> bool {
        let term = self.core.term.lock();
        term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn selected_text(&self) -> Option<String> {
        self.core.term.lock().selection_to_string()
    }

    fn copy(&self, cx: &mut App) {
        if let Some(text) = self.core.term.lock().selection_to_string() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Text pastes as text; in an agent pane an image (a Wayland screenshot) is saved to a
    /// file and its path pasted, as 2.16 did (`pasteImage`).
    fn paste(&mut self, cx: &mut Context<Self>) {
        if self.paste_image(cx) {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(&text);
        }
    }

    /// An agent pane with an image on the clipboard: its path pasted; false otherwise.
    fn paste_image(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.agent {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry {
                let path = std::env::temp_dir().join(format!(
                    "wraithgrid-paste-{}.{}",
                    image.id,
                    image.format.extension()
                ));
                if std::fs::write(&path, &image.bytes).is_ok() {
                    let text = path.to_string_lossy().into_owned();
                    self.paste_text(&text);
                    return true;
                }
                return false;
            }
        }
        false
    }

    fn paste_text(&mut self, text: &str) {
        let bracketed = self
            .core
            .term
            .lock()
            .mode()
            .contains(TermMode::BRACKETED_PASTE);
        self.write(&keys::paste_bytes(text, bracketed));
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if *TIMING {
            *self.core.probe.lock().unwrap() = Probe {
                key: Some(Instant::now()),
                ..Probe::default()
            };
        }
        let k = &event.keystroke;
        let m = k.modifiers;
        let shortcut = |key: &str| {
            (m.control && m.shift && k.key == key) || (m.platform && !m.control && k.key == key)
        };
        if shortcut("c") {
            self.copy(cx);
        } else if shortcut("v") {
            self.paste(cx);
        } else if m.control && !m.shift && !m.alt && !m.platform && k.key == "v" {
            // Ctrl+V reaches the program (`\x16`, quoted insert in a shell; claude reads the
            // clipboard itself), unless an agent pane has an image to paste as a path (not on
            // a Mac, where Ctrl is all the terminal's).
            let pasted = !cfg!(target_os = "macos") && self.paste_image(cx);
            if !pasted {
                self.write(b"\x16");
            }
        } else if let (true, Some(new_line)) = (
            k.key == "enter" && m.shift && !m.control && !m.alt,
            self.new_line,
        ) {
            self.write(new_line.as_bytes());
        } else if m.shift && (k.key == "pageup" || k.key == "pagedown") {
            self.moved = true;
            let page = self.size.1 as i32;
            self.core
                .term
                .lock()
                .scroll_display(Scroll::Delta(if k.key == "pageup" { page } else { -page }));
            cx.notify();
        } else {
            let mods = Mods {
                ctrl: m.control,
                alt: m.alt,
                shift: m.shift,
                platform: m.platform,
            };
            let app_cursor = self.core.term.lock().mode().contains(TermMode::APP_CURSOR);
            let Some(bytes) = keys::to_bytes(&k.key, k.key_char.as_deref(), mods, app_cursor)
            else {
                return;
            };
            self.write(&bytes);
            if k.key == "enter" {
                cx.emit(TerminalEvent::Submitted);
            }
        }
        cx.stop_propagation();
    }

    /// The screen cell under `position`: column, row from the top of the view, and side.
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, Side) {
        let x = (position.x - self.origin.x).max(px(0.)) / self.cell.width;
        let y = (position.y - self.origin.y).max(px(0.)) / self.cell.height;
        let col = (x.floor() as usize).min(self.size.0.saturating_sub(1));
        let row = (y.floor() as usize).min(self.size.1.saturating_sub(1));
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (col, row, side)
    }

    fn grid_point(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let (col, row, side) = self.cell_at(position);
        let offset = self.core.term.lock().grid().display_offset() as i32;
        (GridPoint::new(Line(row as i32 - offset), Column(col)), side)
    }

    /// What the program asked of the mouse, unless Shift keeps the terminal's selection.
    fn report_modes(&self, shift: bool) -> Option<mouse::Modes> {
        if shift {
            return None;
        }
        let mode = *self.core.term.lock().mode();
        let m = mouse::Modes {
            click: mode.contains(TermMode::MOUSE_REPORT_CLICK),
            drag: mode.contains(TermMode::MOUSE_DRAG),
            motion: mode.contains(TermMode::MOUSE_MOTION),
            sgr: mode.contains(TermMode::SGR_MOUSE),
            utf8: mode.contains(TermMode::UTF8_MOUSE),
        };
        m.any().then_some(m)
    }

    /// Sends one mouse event to the program (`mouse::report`); the cell is remembered so a
    /// drag reports each cell once.
    fn report(
        &mut self,
        button: mouse::Button,
        action: mouse::Action,
        mods: &Modifiers,
        position: Point<Pixels>,
        m: mouse::Modes,
    ) {
        let (col, row, _) = self.cell_at(position);
        self.report_cell = Some((col, row));
        let mods = mouse::Mods {
            shift: mods.shift,
            alt: mods.alt,
            ctrl: mods.control,
        };
        if let Some(bytes) = mouse::report(button, action, mods, (col, row), m) {
            (self.writer)(&String::from_utf8_lossy(&bytes));
        }
    }

    /// The link at a screen cell: an OSC 8 link's address, else a web address in the row's
    /// text; with the columns it spans. Only http(s) ones (`links::web_link`).
    fn link_at(&self, col: usize, row: usize) -> Option<(Range<usize>, String)> {
        let term = self.core.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let line = Line(row as i32 - grid.display_offset() as i32);
        if col >= cols || line.0 >= grid.screen_lines() as i32 {
            return None;
        }
        let r = &grid[line];
        if let Some(link) = r[Column(col)].hyperlink() {
            let uri = links::web_link(link.uri())?;
            let same = |c: usize| r[Column(c)].hyperlink().as_ref() == Some(&link);
            let (mut a, mut b) = (col, col + 1);
            while a > 0 && same(a - 1) {
                a -= 1;
            }
            while b < cols && same(b) {
                b += 1;
            }
            return Some((a..b, uri));
        }
        let (mut chars, mut at) = (Vec::with_capacity(cols), Vec::with_capacity(cols));
        for c in 0..cols {
            let cell = &r[Column(c)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            chars.push(cell.c);
            at.push(c);
        }
        let i = at.iter().rposition(|&c| c <= col)?;
        let (range, url) = links::url_at(&chars, i)?;
        let end = at.get(range.end).copied().unwrap_or(cols);
        Some((at[range.start]..end, url))
    }

    /// The link under the mouse, underlined, with the pointing hand (`WebLinksAddon` hover).
    fn hover_link(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (col, row, _) = self.cell_at(position);
        let hover = self.link_at(col, row).map(|(cols, url)| (row, cols, url));
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let button = match event.button {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            _ => return,
        };
        // A program that asked for the mouse gets the press (Shift keeps the selection).
        if let Some(m) = self.report_modes(event.modifiers.shift) {
            self.report_button = Some(button);
            self.report(
                button,
                mouse::Action::Press,
                &event.modifiers,
                event.position,
                m,
            );
            return cx.notify();
        }
        let (point, side) = self.grid_point(event.position);
        if button == mouse::Button::Right {
            // Right-click selects the word under it (`rightClickSelectsWord`).
            self.core.term.lock().selection =
                Some(Selection::new(SelectionType::Semantic, point, side));
            self.moved = true;
            self.selected(cx);
            return cx.notify();
        }
        if button != mouse::Button::Left {
            return;
        }
        self.pressed_link = (event.click_count == 1)
            .then(|| self.hover.as_ref().map(|(_, _, url)| url.clone()))
            .flatten();
        let ty = match event.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.core.term.lock().selection = Some(Selection::new(ty, point, side));
        self.selecting = true;
        self.moved = true;
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.report_modes(event.modifiers.shift) {
            let (col, row, _) = self.cell_at(event.position);
            if self.report_cell != Some((col, row)) {
                let button = self.report_button.unwrap_or(mouse::Button::None);
                self.report(
                    button,
                    mouse::Action::Motion,
                    &event.modifiers,
                    event.position,
                    m,
                );
            }
            return;
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            self.hover_link(event.position, cx);
            return;
        }
        let (point, side) = self.grid_point(event.position);
        if let Some(selection) = self.core.term.lock().selection.as_mut() {
            selection.update(point, side);
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(button) = self.report_button.take() {
            if let Some(m) = self.report_modes(event.modifiers.shift) {
                self.report(
                    button,
                    mouse::Action::Release,
                    &event.modifiers,
                    event.position,
                    m,
                );
                return;
            }
        }
        if event.button != MouseButton::Left {
            return;
        }
        self.selecting = false;
        // A click on a link (no drag) opens it in the browser.
        if let Some(url) = self.pressed_link.take() {
            let empty = self
                .core
                .term
                .lock()
                .selection
                .as_ref()
                .is_none_or(|s| s.is_empty());
            let still = self.hover.as_ref().is_some_and(|(_, _, u)| *u == url);
            if empty && still {
                self.core.term.lock().selection = None;
                cx.open_url(&url);
                return cx.notify();
            }
        }
        self.selected(cx);
    }

    /// Text was selected: the primary selection on Linux, and the clipboard with Settings →
    /// Copy on select.
    fn selected(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self
            .core
            .term
            .lock()
            .selection_to_string()
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        #[cfg(target_os = "linux")]
        cx.write_to_primary(ClipboardItem::new_string(text.clone()));
        if prefs().copy_on_select {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_px += event.delta.pixel_delta(self.cell.height).y;
        let lines = (self.scroll_px / self.cell.height) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_px -= self.cell.height * lines as f32;
        // A program that asked for the mouse gets the wheel.
        if let Some(m) = self.report_modes(event.modifiers.shift) {
            let button = if lines > 0 {
                mouse::Button::WheelUp
            } else {
                mouse::Button::WheelDown
            };
            for _ in 0..lines.unsigned_abs().min(10) {
                self.report(
                    button,
                    mouse::Action::Press,
                    &event.modifiers,
                    event.position,
                    m,
                );
            }
            return;
        }
        let mode = *self.core.term.lock().mode();
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let key: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            (self.writer)(&String::from_utf8_lossy(
                &key.repeat(lines.unsigned_abs() as usize),
            ));
        } else {
            self.core.term.lock().scroll_display(Scroll::Delta(lines));
            self.moved = true;
        }
        self.hover = None;
        cx.notify();
    }

    /// Lays out one frame: resizes the grid to the bounds, then batches cells into
    /// background rects and shaped text runs placed on the cell grid.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Frame {
        let started = TIMING.then(Instant::now);
        let style = cx
            .try_global::<TerminalStyle>()
            .cloned()
            .unwrap_or(TerminalStyle {
                family: "JetBrains Mono".into(),
                size: 13.0,
            });
        let font_size = px(style.size);
        let text_system = window.text_system();
        if self
            .family
            .as_ref()
            .is_none_or(|(wanted, _)| *wanted != style.family)
        {
            let resolved = std::env::var("WRAITHGRID_FONT").unwrap_or_else(|_| {
                let installed = text_system.all_font_names();
                std::iter::once(style.family.as_str())
                    .chain(MONO_FAMILIES.iter().copied())
                    .find(|f| installed.iter().any(|i| i == f))
                    .unwrap_or("monospace")
                    .to_string()
            });
            self.family = Some((style.family.clone(), resolved));
        }
        let family = self
            .family
            .as_ref()
            .map(|(_, f)| f.clone())
            .unwrap_or_default();
        let font = font(family.clone());
        let font_id = text_system.resolve_font(&font);
        let cell_width = text_system
            .advance(font_id, font_size, 'm')
            .map(|s| s.width)
            .unwrap_or(px(8.));
        // Settings → Line height times the font's own (ascent + descent), as xterm sizes a
        // row; never under the font size.
        let p = prefs();
        let natural =
            text_system.ascent(font_id, font_size) + text_system.descent(font_id, font_size).abs();
        let line_height = px((f32::from(natural).max(style.size) * p.line_height).round());
        self.cell = size(cell_width, line_height);
        self.origin = bounds.origin;
        // Scrollback and the cursor a program didn't set follow Settings.
        let want = (p.scrollback, p.cursor, p.blink);
        if self.applied != Some(want) {
            self.applied = Some(want);
            self.core.term.lock().set_options(term_config(&p));
        }

        let cols = ((bounds.size.width / cell_width).floor() as usize).max(2);
        let rows = ((bounds.size.height / line_height).floor() as usize).max(2);
        // A moving grid resizes nothing (a reflow of the whole scrollback and a pty resize per
        // frame); a pane that never started waits to start at its final size.
        if (cols, rows) != self.size && !HOLD.load(Ordering::Relaxed) {
            self.size = (cols, rows);
            self.core.term.lock().resize(GridSize { cols, rows });
            if *TIMING {
                eprintln!("term-resize: {cols}x{rows} t={:.1}", stamp());
            }
            match self.starter.take() {
                // The first size known: start the pane, or reattach to it, at this size.
                Some(start) => start(cols as u16, rows as u16, cx),
                None => {
                    RESIZES.fetch_add(1, Ordering::Relaxed);
                    (self.resizer)(cols as u16, rows as u16)
                }
            }
        }

        let focused = self.focus.is_focused(window);
        let palette = cx.try_global::<crate::theme::TerminalColors>().cloned();
        let term = self.core.term.lock();
        let RenderableContent {
            display_iter,
            selection,
            cursor,
            display_offset,
            colors,
            mode,
        } = term.renderable_content();
        let background = color(
            Color::Named(NamedColor::Background),
            colors,
            palette.as_ref(),
        );
        let selection_bg: Hsla = palette
            .as_ref()
            .map_or(rgba(0x3d5a8acc).into(), |p| p.selection);
        let cell_origin = |row: usize, col: usize| {
            point(
                bounds.left() + cell_width * col as f32,
                bounds.top() + line_height * row as f32,
            )
        };

        let mut frame = Frame {
            background,
            line_height,
            rects: Vec::new(),
            lines: Vec::new(),
            cursor: Vec::new(),
        };
        let mut bg_run: Option<(usize, usize, usize, Hsla)> = None;
        let mut text_run: Option<TextBatch> = None;
        let flush_bg = |run: Option<(usize, usize, usize, Hsla)>, frame: &mut Frame| {
            if let Some((row, start, end, color)) = run {
                let origin = cell_origin(row, start);
                frame.rects.push(fill(
                    Bounds::new(origin, size(cell_width * (end - start) as f32, line_height)),
                    color,
                ));
            }
        };
        let flush_text = |batch: Option<TextBatch>, frame: &mut Frame| {
            let Some(batch) = batch else { return };
            if batch.text.trim().is_empty() && !batch.style.underline && !batch.style.strike {
                return;
            }
            let run = TextRun {
                len: batch.text.len(),
                font: Font {
                    weight: if batch.style.bold {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                    style: if batch.style.italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    },
                    ..font.clone()
                },
                color: batch.style.fg,
                background_color: None,
                underline: batch.style.underline.then(|| UnderlineStyle {
                    color: Some(batch.style.fg),
                    thickness: px(1.),
                    wavy: false,
                }),
                strikethrough: batch.style.strike.then(|| StrikethroughStyle {
                    color: Some(batch.style.fg),
                    thickness: px(1.),
                }),
            };
            let force_width = (!batch.style.wide).then_some(cell_width);
            let shaped =
                window
                    .text_system()
                    .shape_line(batch.text.into(), font_size, &[run], force_width);
            frame
                .lines
                .push((cell_origin(batch.row, batch.col), shaped));
        };

        for indexed in display_iter {
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let row = (indexed.point.line.0 + display_offset as i32) as usize;
            let col = indexed.point.column.0;
            let (mut fg, mut bg) = (
                color(cell.fg, colors, palette.as_ref()),
                color(cell.bg, colors, palette.as_ref()),
            );
            let default_bg = matches!(cell.bg, Color::Named(NamedColor::Background));
            let mut paint_bg = !default_bg;
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
                paint_bg = true;
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            if selection.is_some_and(|s| s.contains(indexed.point)) {
                bg = selection_bg;
                paint_bg = true;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let width = if wide { 2 } else { 1 };

            let bg_continues =
                matches!(bg_run, Some((r, _, end, c)) if r == row && end == col && c == bg);
            if paint_bg && bg_continues {
                if let Some(run) = bg_run.as_mut() {
                    run.2 = col + width;
                }
            } else {
                flush_bg(bg_run.take(), &mut frame);
                if paint_bg {
                    bg_run = Some((row, col, col + width, bg));
                }
            }

            let style = CellStyle {
                fg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
                wide,
            };
            let continues = matches!(&text_run, Some(b) if !wide && b.row == row && b.col + b.cols == col && b.style == style);
            if !continues {
                flush_text(text_run.take(), &mut frame);
                text_run = Some(TextBatch {
                    row,
                    col,
                    cols: 0,
                    text: String::new(),
                    style,
                });
            }
            let batch = text_run.as_mut().unwrap();
            batch.text.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                batch.text.extend(extra);
            }
            batch.cols += width;
        }
        flush_bg(bg_run.take(), &mut frame);
        flush_text(text_run.take(), &mut frame);

        // The link under the mouse is underlined.
        if let Some((row, link, _)) = &self.hover {
            let fg = color(
                Color::Named(NamedColor::Foreground),
                colors,
                palette.as_ref(),
            );
            let at = cell_origin(*row, link.start);
            frame.rects.push(fill(
                Bounds::new(
                    point(at.x, at.y + line_height - px(2.)),
                    size(cell_width * link.len() as f32, px(1.)),
                ),
                fg,
            ));
        }

        // Cursor, and the IME's uncommitted text over it. Focused, it blinks with Settings →
        // Cursor blink (or what the program set); a key shows it again at once.
        let cursor_row = cursor.point.line.0 + display_offset as i32;
        self.cursor_bounds = None;
        let blinks = focused && self.marked.is_none() && term.cursor_style().blinking;
        self.blinking = blinks;
        let lit = !blinks
            || (self.blink_from.elapsed().as_millis() / BLINK.as_millis()).is_multiple_of(2);
        if !lit && (0..term.screen_lines() as i32).contains(&cursor_row) {
            // Off for half a period, still where the IME puts its window.
            let origin = cell_origin(cursor_row as usize, cursor.point.column.0);
            self.cursor_bounds = Some(Bounds::new(origin, size(cell_width, line_height)));
        }
        if (0..term.screen_lines() as i32).contains(&cursor_row)
            && mode.contains(TermMode::SHOW_CURSOR)
            && lit
        {
            let origin = cell_origin(cursor_row as usize, cursor.point.column.0);
            let cell_bounds = Bounds::new(origin, size(cell_width, line_height));
            self.cursor_bounds = Some(cell_bounds);
            let cursor_color = color(Color::Named(NamedColor::Cursor), colors, palette.as_ref());
            if let Some(marked) = self.marked.clone().filter(|m| !m.is_empty()) {
                let run = TextRun {
                    len: marked.len(),
                    font: font.clone(),
                    color: color(
                        Color::Named(NamedColor::Foreground),
                        colors,
                        palette.as_ref(),
                    ),
                    background_color: None,
                    underline: Some(UnderlineStyle {
                        color: None,
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                let shaped =
                    window
                        .text_system()
                        .shape_line(marked.into(), font_size, &[run], None);
                frame.cursor.push(fill(
                    Bounds::new(origin, size(shaped.width, line_height)),
                    background,
                ));
                frame.lines.push((origin, shaped));
            } else if !focused {
                let edge = px(1.);
                let b = cell_bounds;
                for r in [
                    Bounds::new(b.origin, size(b.size.width, edge)),
                    Bounds::new(point(b.left(), b.bottom() - edge), size(b.size.width, edge)),
                    Bounds::new(b.origin, size(edge, b.size.height)),
                    Bounds::new(point(b.right() - edge, b.top()), size(edge, b.size.height)),
                ] {
                    frame.cursor.push(fill(r, cursor_color));
                }
            } else {
                let shape = match cursor.shape {
                    CursorShape::Beam => Bounds::new(origin, size(px(2.), line_height)),
                    CursorShape::Underline => Bounds::new(
                        point(origin.x, cell_bounds.bottom() - px(2.)),
                        size(cell_width, px(2.)),
                    ),
                    CursorShape::Hidden => Bounds::default(),
                    _ => cell_bounds,
                };
                let mut c = cursor_color;
                c.a = 0.75;
                frame.cursor.push(fill(shape, c));
            }
        }
        drop(term);
        self.background = Some(background);
        let _ = cx;
        if let Some(started) = started {
            eprintln!(
                "term-frame: layout {:.2} ms bytes {} t={:.1}",
                started.elapsed().as_secs_f64() * 1e3,
                self.core.bytes.load(Ordering::Relaxed),
                stamp()
            );
        }
        frame
    }
}

/// The frame that drew a key's echo: prints the key's path (`TIMING`).
fn report_probe(core: &TermCore) {
    let mut probe = core.probe.lock().unwrap();
    let (Some(key), Some(sent), Some(fed)) = (probe.key, probe.sent, probe.fed) else {
        return;
    };
    let ms = |t: Instant| (t - key).as_secs_f64() * 1e3;
    eprintln!(
        "term-timing: write {:.2} echo {:.2} paint {:.2} ms t={:.1}",
        ms(sent),
        ms(fed),
        ms(Instant::now()),
        stamp()
    );
    *probe = Probe::default();
}

#[derive(Clone, Copy, PartialEq)]
struct CellStyle {
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    wide: bool,
}

struct TextBatch {
    row: usize,
    col: usize,
    cols: usize,
    text: String,
    style: CellStyle,
}

pub struct Frame {
    background: Hsla,
    line_height: Pixels,
    rects: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Vec<PaintQuad>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        let core = self.core.clone();
        // The grid's background, as last drawn (a program may set its own), around it too.
        let bg = self
            .background
            .or_else(|| {
                cx.try_global::<crate::theme::TerminalColors>()
                    .map(|p| p.background)
            })
            .unwrap_or_else(|| hsla(default_color(257)));
        let drawer = self.drawer;
        let grid = div().size_full().overflow_hidden().bg(bg).map(|d| {
            if drawer {
                // `.pdrawer-term`: 0 4px 6px 14px, 8 of the left the drawer's own.
                d.pr(px(4.)).pb(px(6.)).pl(px(6.))
            } else {
                // `.term-host`: 8px 4px 6px 12px, in a darker well (radius 7).
                d.pt(px(8.))
                    .pr(px(4.))
                    .pb(px(6.))
                    .pl(px(12.))
                    .rounded(px(7.))
            }
        });
        let grid = grid.child(
            canvas(
                {
                    let view = view.clone();
                    move |bounds, window, cx| {
                        view.update(cx, |pane, cx| pane.layout(bounds, window, cx))
                    }
                },
                move |bounds, frame: Frame, window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                    window.paint_quad(fill(bounds, frame.background));
                    for rect in frame.rects {
                        window.paint_quad(rect);
                    }
                    for (origin, line) in &frame.lines {
                        let _ = line.paint(
                            *origin,
                            frame.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                    for quad in frame.cursor {
                        window.paint_quad(quad);
                    }
                    if *TIMING {
                        report_probe(&core);
                    }
                },
            )
            .size_full(),
        );
        // The visual bell: the grid dims to 45% and comes back over 160ms (`host.animate`).
        let grid = if self.bells > 0 {
            crate::motion::animate(
                grid,
                SharedString::from(format!("term-bell-{}", self.bells)),
                160,
                crate::motion::ease_out(),
                |el, t| el.opacity(0.45 + 0.55 * t),
            )
        } else {
            grid.into_any_element()
        };
        div()
            .id("terminal")
            .size_full()
            .track_focus(&self.focus)
            .key_context("Terminal")
            .cursor(if self.hover.is_some() {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            // `.pane > .term-host`: margin 0 8px 8px.
            .when(!drawer, |d| d.px(px(8.)).pb(px(8.)))
            .on_key_down(cx.listener(Self::key_down))
            // The macOS menu bar's Edit items (mac_menu.rs); no key is bound to them here.
            .on_action(cx.listener(|this, _: &input::Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(grid)
    }
}

/// IME: the platform's composition is kept as marked text and drawn at the cursor; a
/// commit (or plain typed text) is written to the pty.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        self.write(text.as_bytes());
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

/// The 16 ANSI colours, then foreground, background and cursor: a dark default until the
/// theme format is ported.
const ANSI: [u32; 16] = [
    0x1d2027, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4, 0x5c6370,
    0xf0838c, 0xb0d68f, 0xf0d197, 0x82c0f5, 0xd59ae6, 0x76cdd8, 0xffffff,
];
const FOREGROUND: u32 = 0xd6dae0;
const BACKGROUND: u32 = 0x0f1115;
const CURSOR: u32 = 0xe6e6e6;

fn default_color(index: usize) -> Rgb {
    let hex = |v: u32| Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    };
    match index {
        0..=15 => hex(ANSI[index]),
        16..=231 => {
            let i = index - 16;
            let level = |x: usize| if x == 0 { 0 } else { (55 + 40 * x) as u8 };
            Rgb {
                r: level(i / 36),
                g: level(i / 6 % 6),
                b: level(i % 6),
            }
        }
        232..=255 => {
            let v = (8 + 10 * (index - 232)) as u8;
            Rgb { r: v, g: v, b: v }
        }
        256 | 267 => hex(FOREGROUND),
        257 => hex(BACKGROUND),
        258 => hex(CURSOR),
        // Dim black..white, then dim foreground.
        259..=266 => {
            let c = hex(ANSI[index - 259]);
            Rgb {
                r: c.r / 3 * 2,
                g: c.g / 3 * 2,
                b: c.b / 3 * 2,
            }
        }
        _ => {
            let c = hex(FOREGROUND);
            Rgb {
                r: c.r / 3 * 2,
                g: c.g / 3 * 2,
                b: c.b / 3 * 2,
            }
        }
    }
}

/// A cell color: what the program set (OSC 4/10/11), else the theme's palette, else the
/// built-in one. Dim colors are the palette's at two thirds.
fn color(color: Color, colors: &Colors, palette: Option<&crate::theme::TerminalColors>) -> Hsla {
    let index = match color {
        Color::Spec(rgb) => return hsla(rgb),
        Color::Named(named) => named as usize,
        Color::Indexed(i) => i as usize,
    };
    if let Some(set) = colors[index] {
        return hsla(set);
    }
    if let Some(p) = palette {
        let dim = |mut c: Hsla| {
            c.l *= 0.67;
            c
        };
        match index {
            0..=15 => return p.ansi[index],
            256 | 267 => return p.foreground,
            257 => return p.background,
            258 => return p.cursor,
            259..=266 => return dim(p.ansi[index - 259]),
            268 => return dim(p.foreground),
            _ => {}
        }
    }
    hsla(default_color(index))
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn a_line_typed_and_not_entered_is_known() {
        assert!(line_left_open(false, "rm -rf build"));
        assert!(line_left_open(true, ""));
        assert!(!line_left_open(false, ""));
        assert!(!line_left_open(true, "\r"));
        assert!(!line_left_open(true, "\x03"));
        assert!(line_left_open(false, "a\rb"));
        assert!(!line_left_open(false, "ls\r"));
    }

    #[test]
    fn the_terminal_options_and_their_defaults() {
        let none = term_prefs_from(&serde_json::Map::new());
        assert_eq!(none, DEFAULT_PREFS);
        let set: serde_json::Map<String, serde_json::Value> = serde_json::from_str(
            r#"{"termLineHeight":130,"termScrollback":20000,"termCursor":"bar",
                "termBlink":false,"termCopyOnSelect":true,"termBell":"sound","notifyVolume":40}"#,
        )
        .unwrap();
        let p = term_prefs_from(&set);
        assert_eq!(p.line_height, 1.3);
        assert_eq!(p.scrollback, 20000);
        assert_eq!(p.cursor, CursorShape::Beam);
        assert!(!p.blink && p.copy_on_select);
        assert_eq!((p.bell, p.volume), (Bell::Sound, 40));
        // Out of range or unknown: the default.
        let bad: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(r#"{"termScrollback":123,"termBell":"loud"}"#).unwrap();
        let p = term_prefs_from(&bad);
        assert_eq!((p.scrollback, p.bell), (5000, Bell::Off));
        let c = term_config(&DEFAULT_PREFS);
        assert_eq!(c.scrolling_history, 5000);
        assert_eq!(c.default_cursor_style.shape, CursorShape::Block);
        assert!(c.default_cursor_style.blinking);
    }
}
