//! The Running page (2.16, `RunningView.tsx`, `RunPeek.tsx`, `lib/running.ts`,
//! `styles/running.css`): everything Wraithgrid keeps running (chat CLIs, side chats,
//! terminals, dev servers), one plain row each with what, where, since when and Stop; Stop
//! idle and Stop all at the top. A row opens a viewer on this page showing what runs there;
//! only its Open button leaves the page. Rows are split by hairlines; a state is a word in its
//! color, never color alone.
//!
//! The rules (groups, order, words, what asks first) are pure and tested here; the window
//! (`shell/running.rs`) gathers what runs, does the stops and fills the viewer.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::config::{drawer_owner, Config, Pane, Workspace};
use wraithgrid_core::types::PaneView;

use crate::a11y::A11y as _;

// ---- The rules (`lib/running.ts`) --------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunKind {
    Chat,
    Side,
    Terminal,
    Server,
}

/// What exactly runs: a chat CLI, a side chat, a shell (a terminal pane or a project action),
/// a chat's drawer shell, an agent CLI in a terminal, or a dev server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunShape {
    Chat,
    Side,
    Shell,
    Drawer,
    Agent,
    Server,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Approval,
    Login,
    Working,
    Idle,
    Command,
    Prompt,
    Running,
    Starting,
}

impl RunState {
    pub fn word(self) -> &'static str {
        match self {
            RunState::Approval => "Needs you",
            RunState::Login => "Waiting for sign-in",
            RunState::Working => "Working",
            RunState::Idle => "Idle",
            RunState::Command => "Running a command",
            RunState::Prompt => "At the prompt",
            RunState::Running => "Running",
            RunState::Starting => "Starting",
        }
    }

    /// Needs you, then working, then the rest.
    fn rank(self) -> u8 {
        match self {
            RunState::Approval | RunState::Login => 0,
            RunState::Working | RunState::Command => 1,
            RunState::Starting | RunState::Running => 2,
            RunState::Prompt | RunState::Idle => 3,
        }
    }

    /// Its word's color: amber when it waits for you, green while it works.
    pub fn tone(self) -> Option<bool> {
        match self {
            RunState::Approval | RunState::Login => Some(true),
            RunState::Working | RunState::Command | RunState::Running | RunState::Starting => {
                Some(false)
            }
            RunState::Idle | RunState::Prompt => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    pub kind: RunKind,
    pub shape: RunShape,
    /// The process's id: what Stop ends (a pane id, `<id>-side`, `<id>-drawer`).
    pub id: String,
    /// The pane "Open in project" reveals, only when that pane shows this very process.
    pub open_id: Option<String>,
    /// Opening also opens the chat's terminal drawer (the row is that drawer's shell).
    pub open_drawer: bool,
    /// The pane it belongs to, when it is in a project.
    pub pane_id: Option<String>,
    pub title: String,
    /// What it is, in words: "Chat", "Terminal in a chat", "Agent CLI in a terminal"…
    pub what: &'static str,
    /// Said before the project under the title when the group's name alone would mislead.
    pub note: String,
    /// Its project's name, or '' when unknown.
    pub place: String,
    /// The CLI's mark (`claude`, `codex`…); None for shells and servers.
    pub cli: Option<String>,
    pub state: RunState,
    pub since: Option<i64>,
    /// A Stop asks first: a turn or a command would be cut short.
    pub confirm: bool,
    /// "Stop idle" takes it: an idle chat, or a shell with nothing running in front.
    pub idle: bool,
}

impl RunRow {
    /// A row's identity across polls (the selected row).
    pub fn key(&self) -> String {
        row_key(self.kind, &self.id)
    }
}

pub fn row_key(kind: RunKind, id: &str) -> String {
    let k = match kind {
        RunKind::Chat => "chat",
        RunKind::Side => "side",
        RunKind::Terminal => "terminal",
        RunKind::Server => "server",
    };
    format!("{k}:{id}")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunGroups {
    pub chats: Vec<RunRow>,
    pub side: Vec<RunRow>,
    pub terminals: Vec<RunRow>,
    pub servers: Vec<RunRow>,
}

impl RunGroups {
    pub fn all(&self) -> Vec<RunRow> {
        [&self.chats, &self.side, &self.terminals, &self.servers]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    /// The sidebar's count beside Running.
    pub fn count(&self) -> usize {
        self.chats.len() + self.side.len() + self.terminals.len() + self.servers.len()
    }

    /// What "Stop idle" stops.
    pub fn idle(&self) -> Vec<RunRow> {
        self.all().into_iter().filter(|r| r.idle).collect()
    }
}

/// A chat whose CLI runs (`chat:alive`).
pub struct AliveChat {
    pub pane_id: String,
    pub busy: bool,
}

/// A pty the host keeps, with its state (running, idle, blocked, exited).
pub struct HostPane {
    pub pane_id: String,
    pub state: String,
    /// Something runs in front of its shell; None when the host doesn't say.
    pub foreground: Option<bool>,
}

/// A dev server that is starting or running.
pub struct LiveServer {
    pub pane_id: String,
    pub starting: bool,
}

/// What the window knows, for [`running_groups`].
pub struct RunningInput<'a> {
    pub config: &'a Config,
    pub chats: Vec<AliveChat>,
    pub host: Vec<HostPane>,
    pub servers: Vec<LiveServer>,
    /// How a pane shows now (a chat pane opened as a terminal shows a terminal).
    pub view_of: &'a dyn Fn(&Pane) -> PaneView,
    /// A pane's status, as `Shell::pane_status` says it.
    pub status_of: &'a dyn Fn(&str) -> Option<&'static str>,
    /// When a process was first seen running, by its row key.
    pub since_of: &'a dyn Fn(&str) -> Option<i64>,
}

fn sort_rows(rows: &mut [RunRow]) {
    rows.sort_by(|a, b| {
        a.state
            .rank()
            .cmp(&b.state.rank())
            .then(
                a.since
                    .unwrap_or(i64::MAX)
                    .cmp(&b.since.unwrap_or(i64::MAX)),
            )
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn chat_state(status: Option<&str>, busy: bool) -> RunState {
    match status {
        Some("approval") => RunState::Approval,
        Some("login") => RunState::Login,
        _ if busy => RunState::Working,
        Some("running" | "starting" | "background") => RunState::Working,
        _ => RunState::Idle,
    }
}

/// A shell: by its foreground job when known; else running, which Stop idle leaves alone.
fn shell_state(foreground: Option<bool>) -> RunState {
    match foreground {
        Some(true) => RunState::Command,
        Some(false) => RunState::Prompt,
        None => RunState::Running,
    }
}

pub fn running_groups(input: &RunningInput) -> RunGroups {
    let c = input.config;
    let pane_by_id: HashMap<&str, (&Pane, &Workspace)> = c
        .workspaces
        .iter()
        .flat_map(|w| w.panes.iter().map(move |p| (p.id.as_str(), (p, w))))
        .collect();
    let cli_of = |p: &Pane| {
        p.account_id
            .as_deref()
            .and_then(|a| c.account(a))
            .map(|a| a.cli.as_str().to_string())
    };
    let mut g = RunGroups::default();

    for chat in &input.chats {
        let owner = wraithgrid_core::config::pane_owner(&chat.pane_id);
        let found = pane_by_id.get(owner).copied();
        // The pane shows this chat only while it is a chat.
        let shown = found.is_some_and(|(p, _)| (input.view_of)(p) == PaneView::Chat);
        let place = found.map_or(String::new(), |(_, w)| w.name.clone());
        let since = (input.since_of)(&row_key(RunKind::Chat, &chat.pane_id));
        if owner != chat.pane_id {
            // A side chat: only ever stopped one by one (it is never saved).
            g.side.push(RunRow {
                kind: RunKind::Side,
                shape: RunShape::Side,
                id: chat.pane_id.clone(),
                open_id: None,
                open_drawer: false,
                pane_id: found.map(|_| owner.to_string()),
                title: found.map_or("Side chat".into(), |(p, _)| {
                    format!("Side chat in “{}”", p.title)
                }),
                what: "Side chat",
                note: String::new(),
                place,
                cli: found.and_then(|(p, _)| cli_of(p)),
                state: if chat.busy {
                    RunState::Working
                } else {
                    RunState::Idle
                },
                since,
                confirm: chat.busy,
                idle: false,
            });
            continue;
        }
        let state = chat_state(
            if shown {
                (input.status_of)(&chat.pane_id)
            } else {
                None
            },
            chat.busy,
        );
        g.chats.push(RunRow {
            kind: RunKind::Chat,
            shape: RunShape::Chat,
            id: chat.pane_id.clone(),
            open_id: shown.then(|| chat.pane_id.clone()),
            open_drawer: false,
            pane_id: found.map(|_| chat.pane_id.clone()),
            title: found.map_or("A closed chat".into(), |(p, _)| p.title.clone()),
            what: "Chat",
            note: if found.is_some() && !shown {
                "Not shown: its pane is a terminal now".into()
            } else {
                String::new()
            },
            place,
            cli: found.and_then(|(p, _)| cli_of(p)),
            state,
            since,
            confirm: state != RunState::Idle,
            idle: state == RunState::Idle,
        });
    }

    let mut seen = std::collections::HashSet::new();
    for h in &input.host {
        if h.state == "exited" || !seen.insert(h.pane_id.clone()) {
            continue;
        }
        let id = h.pane_id.as_str();
        let owner = drawer_owner(id);
        let drawer = owner != id;
        let found = pane_by_id.get(owner).copied();
        let agent = !drawer && found.is_some_and(|(p, _)| !p.shell && p.account_id.is_some());
        // The pane shows this pty only as a terminal (a drawer: only under a chat).
        let want = if drawer {
            PaneView::Chat
        } else {
            PaneView::Terminal
        };
        let shown = found.is_some_and(|(p, _)| (input.view_of)(p) == want);
        let state = if agent {
            let st = if shown { (input.status_of)(id) } else { None };
            match st {
                Some("approval") => RunState::Approval,
                Some("login") => RunState::Login,
                Some("running" | "starting" | "background") => RunState::Working,
                _ if h.state == "running" => RunState::Working,
                _ if h.state == "blocked" => RunState::Approval,
                _ => RunState::Idle,
            }
        } else {
            shell_state(h.foreground)
        };
        let action = !drawer
            && found.is_some_and(|(p, w)| p.shell && w.actions.iter().any(|a| a.name == p.title));
        let chat_title = found.map_or("a closed chat".to_string(), |(p, _)| p.title.clone());
        g.terminals.push(RunRow {
            kind: RunKind::Terminal,
            shape: if drawer {
                RunShape::Drawer
            } else if agent {
                RunShape::Agent
            } else {
                RunShape::Shell
            },
            id: id.to_string(),
            open_id: shown.then(|| owner.to_string()),
            open_drawer: shown && drawer,
            pane_id: found.map(|_| owner.to_string()),
            title: if drawer {
                format!("Terminal in “{chat_title}”")
            } else {
                found.map_or("A closed terminal".into(), |(p, _)| p.title.clone())
                    + if action { " (project action)" } else { "" }
            },
            what: if drawer {
                "Terminal in a chat"
            } else if agent {
                "Agent CLI in a terminal"
            } else if action {
                "Terminal (project action)"
            } else {
                "Terminal"
            },
            note: if agent {
                if shown {
                    "Agent CLI in a terminal".into()
                } else {
                    "Agent CLI in a terminal, in no pane: its pane is a chat now".into()
                }
            } else if found.is_some() && !shown {
                if drawer {
                    "Not shown: its pane is no chat now".into()
                } else {
                    "Not shown in its pane".into()
                }
            } else {
                String::new()
            },
            place: found.map_or(String::new(), |(_, w)| w.name.clone()),
            cli: if agent {
                found.and_then(|(p, _)| cli_of(p))
            } else {
                None
            },
            state,
            since: if drawer || !shown {
                None
            } else {
                (input.since_of)(&row_key(RunKind::Terminal, id))
            },
            // A shell asks only when a job is known to run; an agent when it works or waits.
            confirm: if agent {
                state != RunState::Idle
            } else {
                state == RunState::Command
            },
            idle: !agent && state == RunState::Prompt,
        });
    }

    for s in &input.servers {
        let found = pane_by_id.get(s.pane_id.as_str()).copied();
        let shown = found.is_some_and(|(p, _)| (input.view_of)(p) == PaneView::Preview);
        g.servers.push(RunRow {
            kind: RunKind::Server,
            shape: RunShape::Server,
            id: s.pane_id.clone(),
            open_id: shown.then(|| s.pane_id.clone()),
            open_drawer: false,
            pane_id: found.map(|_| s.pane_id.clone()),
            title: found.map_or("Preview".into(), |(p, _)| p.title.clone()),
            what: "Dev server",
            note: String::new(),
            place: found.map_or(String::new(), |(_, w)| w.name.clone()),
            cli: None,
            state: if s.starting {
                RunState::Starting
            } else {
                RunState::Running
            },
            since: (input.since_of)(&row_key(RunKind::Server, &s.pane_id)),
            confirm: false,
            idle: false,
        });
    }

    sort_rows(&mut g.chats);
    sort_rows(&mut g.side);
    sort_rows(&mut g.terminals);
    sort_rows(&mut g.servers);
    g
}

/// The Open button's words, naming where it lands; None when no pane shows the process.
pub fn open_label(r: &RunRow) -> Option<String> {
    r.open_id.as_ref()?;
    Some(if r.place.is_empty() {
        "Open in its project".into()
    } else {
        format!("Open in “{}”", r.place)
    })
}

/// What the viewer says about a row no pane shows, or '' when one does.
pub fn unshown_text(r: &RunRow) -> &'static str {
    if r.open_id.is_some() {
        return "";
    }
    if r.pane_id.is_none() {
        return match (r.kind, r.shape) {
            (RunKind::Server, _) => "Its preview pane was closed.",
            (RunKind::Terminal, s) if s != RunShape::Drawer => {
                "Its terminal was closed; the process still runs."
            }
            _ => "Its chat was closed; the process still runs.",
        };
    }
    match r.shape {
        RunShape::Agent => {
            "Its pane shows as a chat now, so no pane shows this terminal. It is left over: stop it unless you need it."
        }
        RunShape::Side => "The side chat isn’t open in its chat any more.",
        RunShape::Chat => "Its pane shows a terminal now, so no pane shows this chat.",
        RunShape::Drawer => "Its pane isn’t a chat any more, so the drawer isn’t shown.",
        _ => "No pane shows it.",
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn join_and(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "3 chats, 2 terminals and 1 dev server" (side chats count as chats); '' when nothing.
pub fn count_text(rows: &[RunRow]) -> String {
    let n = |f: &dyn Fn(RunKind) -> bool| rows.iter().filter(|r| f(r.kind)).count();
    let chats = n(&|k| matches!(k, RunKind::Chat | RunKind::Side));
    let terms = n(&|k| k == RunKind::Terminal);
    let servers = n(&|k| k == RunKind::Server);
    let parts: Vec<String> = [
        (chats, "chat", "chats"),
        (terms, "terminal", "terminals"),
        (servers, "dev server", "dev servers"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| plural(n, one, many))
    .collect();
    join_and(&parts)
}

/// The question before Stop all: what goes, and that it can't be undone.
pub fn stop_many_text(rows: &[RunRow]) -> (String, String) {
    let working = rows.iter().any(|r| r.confirm);
    (
        format!("Stop {}?", count_text(rows)),
        format!(
            "{}This can’t be undone; chats stay in the sidebar and start again on their next message.",
            if working {
                "Working turns and running commands are cancelled. "
            } else {
                ""
            }
        ),
    )
}

/// The question before stopping one row, or None when it may stop at once.
pub fn stop_one_text(r: &RunRow) -> Option<(String, String)> {
    if !r.confirm {
        return None;
    }
    let body = if r.kind == RunKind::Terminal && r.cli.is_none() {
        "The command running in it is ended. This can’t be undone."
    } else {
        "The current turn is cancelled. This can’t be undone."
    };
    Some((format!("Stop {}?", r.title), body.into()))
}

/// "since 12:04" today, "since 6 Dec" before; '' when unknown.
pub fn since_label<Tz: chrono::TimeZone>(tz: &Tz, at: Option<i64>, now: i64) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(at) = at.filter(|a| *a > 0) else {
        return String::new();
    };
    let (Some(a), Some(b)) = (
        tz.timestamp_millis_opt(at).earliest(),
        tz.timestamp_millis_opt(now).earliest(),
    ) else {
        return String::new();
    };
    if a.date_naive() == b.date_naive() {
        format!("since {}", a.format("%H:%M"))
    } else {
        format!("since {}", a.format("%-d %b"))
    }
}

// ---- The viewer's content, filled by the window -------------------------------------------

/// One line of a chat's thread in the viewer.
#[derive(Clone, Debug, PartialEq)]
pub enum PeekLine {
    User(String),
    Agent(String),
    /// A tool step (`rp-step`): the kind's icon (`KIND_ICON`), the verb for its state
    /// (`stepVerb`), what it did and all of it for the tooltip; "Needs approval" when it
    /// waits, "denied" / "stopped" when it ended so.
    Step {
        icon: &'static str,
        verb: &'static str,
        text: String,
        full: String,
        waiting: bool,
        ended: Option<&'static str>,
    },
    /// Claude's questions: "Asks 2 questions", "waiting for you" while unanswered.
    Asks {
        n: usize,
        waiting: bool,
    },
    Note {
        text: String,
        error: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Peek {
    None,
    Chat {
        model: Option<String>,
        lines: Vec<PeekLine>,
        total: usize,
        /// "approve “npm test”." while it waits for you.
        waiting: Option<String>,
    },
    /// A pty's screen, or why it couldn't be read; None while reading.
    Screen(Option<Result<String, String>>),
    Server {
        url: Option<String>,
        log: Vec<String>,
    },
}

/// A chat's last items the viewer draws: enough to see what it does, cheap to redraw.
pub const PEEK_ITEMS: usize = 30;
/// A dev server's last log lines shown.
pub const LOG_LINES: usize = 200;

// ---- The page ------------------------------------------------------------------------------

pub enum RunningEvent {
    /// Stop these now (asked already where it had to).
    Stop(Vec<RunRow>),
    /// "Open in project": the only way off the page.
    Open(RunRow),
    /// The viewer now shows this row (or none): fill it.
    Picked,
}

struct Ask {
    rows: Vec<RunRow>,
    title: String,
    body: String,
    confirm: &'static str,
    cancel: &'static str,
}

/// Below this page width the viewer opens under its row instead of beside the list.
const NARROW_PX: f32 = 900.;

pub struct RunningView {
    focus: FocusHandle,
    groups: RunGroups,
    loaded: bool,
    /// The row the viewer shows, as it was when picked (kept once it stops).
    picked: Option<RunRow>,
    peek: Peek,
    ask: Option<Ask>,
    /// What was just stopped, for screen readers.
    said: String,
    /// The page's width last frame (CSS px), for where the viewer goes.
    width: Rc<Cell<f32>>,
    peek_scroll: ScrollHandle,
    /// Each row is a Tab stop (`.run-row` `tabIndex=0`): Enter / Space shows it, Delete stops
    /// it, ↑/↓ go to the row above or below.
    row_focus: HashMap<String, FocusHandle>,
    /// The viewer's answers as Markdown (`.rp-agent`), kept per text while shown.
    markdown: HashMap<String, Entity<TextViewState>>,
}

impl EventEmitter<RunningEvent> for RunningView {}

impl Focusable for RunningView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// CSS px that follow the app zoom.
fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

/// A stroke icon (`icons.tsx`) as an SVG image in `color`.
fn icon(body: &'static str, size: f32, color: Hsla) -> Svg {
    crate::icons::stroke(body, z(size), color)
}

const GLOBE: &str = r#"<circle cx="8" cy="8" r="5.5"/><path d="M2.5 8h11M8 2.5c1.6 1.6 2.3 3.4 2.3 5.5S9.6 11.9 8 13.5C6.4 11.9 5.7 10.1 5.7 8S6.4 4.1 8 2.5z"/>"#;
const SIDE_CHAT: &str = r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M9.5 3v10M11 6h1.5M11 8.5h1.5"/>"#;
const TERMINAL: &str = r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M5 6.5l2 1.5-2 1.5M8.5 10H11"/>"#;
const CLOSE: &str = r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/>"#;
const WARN: &str = r#"<path d="M8 2.5l6 11H2zM8 7v3M8 11.8v.2"/>"#;

/// The theme's colors under the CSS names `running.css` uses.
#[derive(Clone, Copy)]
struct Pal {
    tx: Hsla,
    mu: Hsla,
    fa: Hsla,
    line: Hsla,
    line2: Hsla,
    ok: Hsla,
    warn: Hsla,
    err: Hsla,
    bg: Hsla,
    panel: Hsla,
    /// `--dens`: a button is `calc(32px * var(--dens))` tall at least.
    dens: f32,
}

fn pal(cx: &App) -> Pal {
    let t = cx.theme();
    Pal {
        tx: t.foreground,
        mu: t.muted_foreground,
        fa: t.muted_foreground.opacity(0.72),
        line: t.border,
        line2: t.input,
        ok: t.success,
        warn: t.warning,
        err: t.danger,
        bg: t.background,
        panel: t.popover,
        dens: crate::theme::density(cx),
    }
}

/// `color-mix(in srgb, var(--err) 82%, var(--tx))`.
fn danger_text(p: Pal) -> Hsla {
    let (a, b) = (Rgba::from(p.err), Rgba::from(p.tx));
    let l = |x: f32, y: f32| x + (y - x) * 0.18;
    Hsla::from(Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: 1.,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Plain,
    Ghost,
    Danger,
}

/// `.btn` / `.btn.sm`, plain, ghost or danger; `enabled` false dims it and takes no clicks.
fn btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Btn,
    small: bool,
    enabled: bool,
    p: Pal,
) -> Stateful<Div> {
    let label = label.into();
    let (bg, fg, line) = match kind {
        // `.btn` (parts.css): the quiet fill, no border.
        Btn::Plain => (p.tx.opacity(0.06), p.tx, transparent_black()),
        Btn::Ghost => (transparent_black(), p.mu, transparent_black()),
        // `.btn.dng` (parts.css): a tint of the error color, its text a little deeper.
        Btn::Danger => (p.err.opacity(0.14), danger_text(p), transparent_black()),
    };
    div()
        .id(id)
        .a11y_button(label.clone())
        .flex_none()
        .min_h(z(32. * p.dens))
        .px(z(if small { 9. } else { 13. }))
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(8.))
        .border_1()
        .border_color(line)
        .bg(bg)
        .text_size(z(if small { 12. } else { 13. }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| match kind {
                Btn::Danger => s.bg(p.err.opacity(0.22)),
                Btn::Plain => s.bg(p.tx.opacity(0.105)),
                Btn::Ghost => s.bg(p.tx.opacity(0.06)).text_color(p.tx),
            })
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(label)
}

impl RunningView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        RunningView {
            focus: cx.focus_handle(),
            groups: RunGroups::default(),
            loaded: false,
            picked: None,
            peek: Peek::None,
            ask: None,
            said: String::new(),
            width: Rc::new(Cell::new(1200.)),
            peek_scroll: ScrollHandle::new(),
            row_focus: HashMap::new(),
            markdown: HashMap::new(),
        }
    }

    /// Markdown views for the answers the viewer shows now; the rest let go.
    fn sync_markdown(&mut self, cx: &mut Context<Self>) {
        let texts: Vec<String> = match &self.peek {
            Peek::Chat { lines, .. } => lines
                .iter()
                .filter_map(|l| match l {
                    PeekLine::Agent(t) => Some(t.clone()),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        };
        self.markdown.retain(|k, _| texts.contains(k));
        for t in texts {
            if let std::collections::hash_map::Entry::Vacant(e) = self.markdown.entry(t) {
                let view = cx.new(|cx| TextViewState::markdown(e.key(), cx));
                e.insert(view);
            }
        }
    }

    /// What runs now (the window's poll).
    pub fn set_groups(&mut self, groups: RunGroups, cx: &mut Context<Self>) {
        if !self.loaded || groups != self.groups {
            self.groups = groups;
            self.loaded = true;
            cx.notify();
        }
    }

    /// The row the viewer shows, and whether it still runs (as listed now).
    pub fn picked(&self) -> Option<(RunRow, bool)> {
        let p = self.picked.as_ref()?;
        let key = p.key();
        match self.groups.all().into_iter().find(|r| r.key() == key) {
            Some(now) => Some((now, true)),
            None => Some((p.clone(), false)),
        }
    }

    pub fn set_peek(&mut self, peek: Peek, cx: &mut Context<Self>) {
        if self.peek != peek {
            self.peek = peek;
            cx.notify();
        }
    }

    /// Picks a row (debug hooks and the window's tests): the first one listed.
    pub fn pick_first(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.groups.all().into_iter().next() {
            self.pick(Some(r), cx);
        }
    }

    fn pick(&mut self, row: Option<RunRow>, cx: &mut Context<Self>) {
        if row.as_ref().map(RunRow::key) != self.picked.as_ref().map(RunRow::key) {
            self.peek = match &row {
                Some(r) if r.kind == RunKind::Terminal => Peek::Screen(None),
                _ => Peek::None,
            };
        }
        self.picked = row;
        cx.emit(RunningEvent::Picked);
        cx.notify();
    }

    fn stop(&mut self, rows: Vec<RunRow>, cx: &mut Context<Self>) {
        self.said = match rows.as_slice() {
            [one] => format!("Stopped {}", one.title),
            many => format!("Stopped {}", many.len()),
        };
        cx.emit(RunningEvent::Stop(rows));
        cx.notify();
    }

    fn stop_one(&mut self, row: RunRow, cx: &mut Context<Self>) {
        match stop_one_text(&row) {
            None => self.stop(vec![row], cx),
            Some((title, body)) => {
                self.ask = Some(Ask {
                    rows: vec![row],
                    title,
                    body,
                    confirm: "Stop",
                    cancel: "Keep running",
                });
                cx.notify();
            }
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if self.ask.is_some() {
            if key == "escape" {
                self.ask = None;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        match key {
            "escape" if self.picked.is_some() => {
                self.pick(None, cx);
                cx.stop_propagation();
            }
            "up" | "down" if self.picked.is_some() => {
                let rows = self.groups.all();
                let key = self.picked.as_ref().map(RunRow::key);
                let at = rows.iter().position(|r| Some(r.key()) == key);
                let next = match (at, e.keystroke.key.as_str()) {
                    (Some(i), "down") => rows.get(i + 1),
                    (Some(i), "up") => i.checked_sub(1).and_then(|i| rows.get(i)),
                    (None, _) => rows.first(),
                    _ => None,
                };
                if let Some(next) = next.cloned() {
                    self.pick(Some(next), cx);
                }
                cx.stop_propagation();
            }
            "delete" | "backspace" => {
                if let Some((row, true)) = self.picked() {
                    self.stop_one(row, cx);
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }

    /// A row's own keys (`RunningView.tsx` `onKeyDown`), while it has the keyboard.
    fn row_key(
        &mut self,
        row: &RunRow,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match e.keystroke.key.as_str() {
            "delete" | "backspace" => self.stop_one(row.clone(), cx),
            "enter" | "space" => self.pick(Some(row.clone()), cx),
            dir @ ("down" | "up") => {
                let rows = self.groups.all();
                let Some(at) = rows.iter().position(|r| r.key() == row.key()) else {
                    return;
                };
                let next = if dir == "down" {
                    rows.get(at + 1)
                } else {
                    at.checked_sub(1).and_then(|i| rows.get(i))
                };
                if let Some(next) = next.cloned() {
                    if let Some(h) = self.row_focus.get(&next.key()) {
                        window.focus(h, cx);
                    }
                    // Moving the keyboard moves the viewer, if one is open (`onArrow`).
                    if self.picked.is_some() {
                        self.pick(Some(next), cx);
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&mut self, r: &RunRow, now: i64, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let on = self.picked.as_ref().is_some_and(|x| x.key() == r.key());
        let focus = self
            .row_focus
            .entry(r.key())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let since = since_label(&chrono::Local, r.since, now);
        let sub = [r.note.as_str(), r.place.as_str(), since.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let mark = match (r.kind, &r.cli) {
            (RunKind::Server, _) => icon(GLOBE, 14., p.fa).into_any_element(),
            (RunKind::Side, _) => icon(SIDE_CHAT, 14., p.fa).into_any_element(),
            (_, Some(cli)) => crate::shell::provider_mark(cli, &r.title, 14., cx),
            _ => icon(TERMINAL, 14., p.fa).into_any_element(),
        };
        let word_color = match r.state.tone() {
            Some(true) => p.warn,
            Some(false) => p.ok,
            None => p.mu,
        };
        let label = [
            r.title.as_str(),
            r.state.word(),
            r.note.as_str(),
            r.place.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        let (pick, stop, keyed) = (r.clone(), r.clone(), r.clone());
        // `--acct`: the keyboard ring.
        let ring = cx.theme().link;
        div()
            .id(SharedString::from(format!("run-row-{}", r.key())))
            .a11y_toggle(label, on)
            .track_focus(&focus)
            .focus_visible(move |s| s.shadow(crate::a11y::ring_shadow(ring)))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                this.row_key(&keyed, e, window, cx)
            }))
            .flex()
            .items_center()
            .gap(z(12.))
            .min_h(z(52.))
            .px(z(10.))
            .py(z(8.))
            .border_b_1()
            .border_color(p.line)
            .when(on, |d| {
                // Picked: a fill and a bar at its start (a shape, not a color alone).
                d.bg(p.tx.opacity(0.08)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(p.tx),
                )
            })
            .relative()
            .when(!on, |d| d.hover(|s| s.bg(p.tx.opacity(0.04))))
            .child(
                div()
                    .w(z(18.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(z(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.tx)
                            .child(r.title.clone()),
                    )
                    .when(!sub.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(z(12.))
                                .text_color(p.fa)
                                .child(sub),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(z(12.5))
                    .text_color(word_color)
                    .child(r.state.word()),
            )
            .child(
                btn(
                    SharedString::from(format!("run-stop-{}", r.key())),
                    "Stop",
                    Btn::Plain,
                    true,
                    true,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.stop_one(stop.clone(), cx);
                })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                // The row keeps the keyboard, so Delete and ↑/↓ work after a click too.
                match this.row_focus.get(&pick.key()) {
                    Some(h) => window.focus(h, cx),
                    None => window.focus(&this.focus, cx),
                }
                this.pick(Some(pick.clone()), cx);
            }))
            .into_any_element()
    }

    /// The viewer: what runs there, Open, Stop and Close.
    fn viewer(&self, inline: bool, now: i64, p: Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (row, live) = self.picked()?;
        let since = since_label(&chrono::Local, row.since, now);
        let sub = [
            if row.place.is_empty() {
                "In no project"
            } else {
                row.place.as_str()
            },
            since.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let word_color = match row.state.tone().filter(|_| live) {
            Some(true) => p.warn,
            Some(false) => p.ok,
            None => p.mu,
        };
        let pad = if inline { 10. } else { 18. };
        let open = live.then(|| open_label(&row)).flatten();
        let unshown = if live { unshown_text(&row) } else { "" };
        let note = |text: String| {
            div()
                .px(z(pad))
                .py(z(10.))
                .border_b_1()
                .border_color(p.line)
                .text_size(z(12.5))
                .line_height(relative(1.5))
                .text_color(p.mu)
                .child(text)
        };
        let foot = |text: String| {
            div()
                .flex_none()
                .px(z(pad))
                .py(z(8.))
                .border_t_1()
                .border_color(p.line)
                .text_size(z(12.))
                .text_color(p.fa)
                .child(text)
        };
        let meta = |left: AnyElement, right: Option<String>| {
            div()
                .flex_none()
                .flex()
                .justify_between()
                .gap(z(12.))
                .px(z(pad))
                .py(z(8.))
                .border_b_1()
                .border_color(p.line)
                .text_size(z(12.))
                .text_color(p.fa)
                .child(left)
                .children(right)
        };
        let mono = crate::terminal::mono(cx);
        let body: Vec<AnyElement> = if !live {
            vec![]
        } else {
            match &self.peek {
                Peek::Chat {
                    model,
                    lines,
                    total,
                    waiting,
                } => {
                    let md = |text: &str| -> AnyElement {
                        match self.markdown.get(text) {
                            Some(state) => TextView::new(state).selectable(true).into_any_element(),
                            None => div().child(text.to_string()).into_any_element(),
                        }
                    };
                    let items: Vec<AnyElement> = lines
                        .iter()
                        .enumerate()
                        .map(|(i, l)| match l {
                            PeekLine::User(text) => div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .py(z(8.))
                                .when(i > 0, |d| d.border_t_1().border_color(p.line))
                                .child(
                                    div()
                                        .text_size(z(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fa)
                                        .child("You"),
                                )
                                .child(div().text_color(p.tx).line_clamp(6).child(text.clone()))
                                .into_any_element(),
                            // `.rp-agent`: the answer as Markdown.
                            PeekLine::Agent(text) => div()
                                .text_size(z(13.))
                                .text_color(p.tx)
                                .child(md(text))
                                .into_any_element(),
                            PeekLine::Step {
                                icon,
                                verb,
                                text,
                                full,
                                waiting,
                                ended,
                            } => {
                                let tip = SharedString::from(full.clone());
                                div()
                                    .id(("rp-step", i))
                                    .flex()
                                    .items_center()
                                    .gap(z(6.))
                                    .min_w(px(0.))
                                    .text_size(z(12.5))
                                    .text_color(if *waiting { p.warn } else { p.fa })
                                    .tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                            .build(window, cx)
                                    })
                                    .children(crate::icons::react(
                                        icon,
                                        z(14.),
                                        if *waiting { p.warn } else { p.fa },
                                    ))
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if *waiting { p.warn } else { p.mu })
                                            .child(*verb),
                                    )
                                    .child(
                                        div().flex_1().min_w(px(0.)).truncate().child(text.clone()),
                                    )
                                    .when(*waiting, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .text_color(p.warn)
                                                .child("Needs approval"),
                                        )
                                    })
                                    .children(ended.map(|w| div().flex_none().child(w)))
                                    .into_any_element()
                            }
                            PeekLine::Asks { n, waiting } => div()
                                .flex()
                                .items_center()
                                .gap(z(6.))
                                .text_size(z(12.5))
                                .text_color(if *waiting { p.warn } else { p.fa })
                                .child(format!(
                                    "Asks {n} {}",
                                    if *n == 1 { "question" } else { "questions" }
                                ))
                                .when(*waiting, |d| {
                                    d.child(div().flex_none().child("waiting for you"))
                                })
                                .into_any_element(),
                            PeekLine::Note { text, error } => div()
                                .text_size(z(12.))
                                .text_color(if *error { p.err } else { p.fa })
                                .child(text.clone())
                                .into_any_element(),
                        })
                        .collect();
                    let empty = items.is_empty();
                    vec![
                        meta(
                            div()
                                .child(format!(
                                    "Model: {}",
                                    model.as_deref().unwrap_or("the account’s default")
                                ))
                                .into_any_element(),
                            (*total > lines.len())
                                .then(|| format!("Last {} of {}", lines.len(), total)),
                        )
                        .into_any_element(),
                        div()
                            .id("rp-thread")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.peek_scroll)
                            .px(z(pad))
                            .py(z(12.))
                            .flex()
                            .flex_col()
                            .gap(z(10.))
                            .text_size(z(13.))
                            .when(empty, |d| {
                                d.child(div().text_color(p.fa).child("Nothing said yet."))
                            })
                            .children(items)
                            .into_any_element(),
                    ]
                    .into_iter()
                    .chain(waiting.clone().map(|w| {
                        div()
                            .flex_none()
                            .flex()
                            .items_start()
                            .gap(z(8.))
                            .px(z(pad))
                            .py(z(10.))
                            .border_t_1()
                            .border_color(p.line)
                            .text_size(z(12.5))
                            .text_color(p.tx)
                            .child(div().mt(px(2.)).child(icon(WARN, 14., p.warn)))
                            .child(div().flex_1().min_w(px(0.)).child(format!(
                                "Needs you: {w}{}",
                                if row.open_id.is_some() {
                                    " Answer it in its project."
                                } else {
                                    ""
                                }
                            )))
                            .into_any_element()
                    }))
                    .chain(std::iter::once(
                        foot("Read-only. Viewing doesn’t start or resume it.".into())
                            .into_any_element(),
                    ))
                    .collect()
                }
                Peek::Screen(screen) => {
                    let (text, miss) = match screen {
                        None => ("Reading its screen…".to_string(), true),
                        Some(Err(e)) => (e.clone(), true),
                        Some(Ok(t)) if t.trim().is_empty() => ("(an empty screen)".into(), true),
                        Some(Ok(t)) => (t.trim_end().to_string(), false),
                    };
                    vec![
                        div()
                            .id("rp-screen")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_scroll()
                            .track_scroll(&self.peek_scroll)
                            .px(z(if inline { 10. } else { 14. }))
                            .py(z(10.))
                            .bg(p.bg)
                            .child(
                                div()
                                    .when(!miss, |d| {
                                        d.font_family(mono.clone()).whitespace_nowrap()
                                    })
                                    .when(miss, |d| d.opacity(0.7))
                                    .text_size(z(12.))
                                    .line_height(relative(1.35))
                                    .text_color(p.tx)
                                    .children(
                                        text.lines()
                                            .map(|l| div().min_h(z(16.)).child(l.to_string())),
                                    ),
                            )
                            .into_any_element(),
                        foot(format!(
                            "A read-only copy of its screen, read again every second.{}",
                            if row.open_id.is_some() {
                                " Live view and typing in its project."
                            } else {
                                ""
                            }
                        ))
                        .into_any_element(),
                    ]
                }
                Peek::Server { url, log } => vec![
                    meta(
                        match url {
                            Some(u) => {
                                let u2 = u.clone();
                                div()
                                    .id("rp-url")
                                    .a11y_button(u.clone())
                                    .truncate()
                                    .text_color(p.tx)
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .child(u.clone())
                                    .on_click(move |_, _, cx| cx.open_url(&u2))
                                    .into_any_element()
                            }
                            None => div().child("No address yet").into_any_element(),
                        },
                        None,
                    )
                    .into_any_element(),
                    div()
                        .id("rp-log")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .track_scroll(&self.peek_scroll)
                        .px(z(pad))
                        .py(z(10.))
                        .font_family(mono.clone())
                        .text_size(z(12.))
                        .line_height(relative(1.35))
                        .text_color(p.mu)
                        .when(log.is_empty(), |d| d.child("No output yet."))
                        .children(log.iter().map(|l| div().child(l.clone())))
                        .into_any_element(),
                ],
                Peek::None => vec![],
            }
        };
        let (stop, opened) = (row.clone(), row.clone());
        Some(
            div()
                .id("run-peek")
                .role(Role::Region)
                .aria_label(format!("{}: {}", row.what, row.title))
                .flex()
                .flex_col()
                .min_w(px(0.))
                .min_h(px(0.))
                .bg(p.bg)
                .when(inline, |d| d.h(z(460.)).border_b_1().border_color(p.line))
                .when(!inline, |d| {
                    d.flex_1().h_full().border_l_1().border_color(p.line)
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_start()
                        .gap(z(10.))
                        .px(z(pad))
                        .pt(z(if inline { 12. } else { 18. }))
                        .pb(z(if inline { 8. } else { 10. }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_size(z(12.)).text_color(p.fa).child(row.what))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(z(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.tx)
                                        .child(row.title.clone()),
                                )
                                .child(div().text_size(z(12.)).text_color(p.fa).child(sub)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .pt(px(2.))
                                .text_size(z(12.5))
                                .text_color(word_color)
                                .child(if live { row.state.word() } else { "Stopped" }),
                        )
                        .child(
                            div()
                                .id("rp-close")
                                .a11y_button("Close the viewer")
                                .size(z(26.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(z(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.tx.opacity(0.105)))
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Close (Esc)")
                                        .build(window, cx)
                                })
                                .child(icon(CLOSE, 14., p.mu))
                                .on_click(cx.listener(|this, _, _, cx| this.pick(None, cx))),
                        ),
                )
                .when(!live, |d| d.child(note("Not running any more.".into())))
                .when(live, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(z(8.))
                            .px(z(pad))
                            .pb(z(if inline { 10. } else { 12. }))
                            .border_b_1()
                            .border_color(p.line)
                            .when_some(open, |d, label| {
                                d.child(btn("rp-open", label, Btn::Plain, true, true, p).on_click(
                                    cx.listener(move |_, _, _, cx| {
                                        cx.emit(RunningEvent::Open(opened.clone()))
                                    }),
                                ))
                            })
                            .child(btn("rp-stop", "Stop", Btn::Plain, true, true, p).on_click(
                                cx.listener(move |this, _, _, cx| this.stop_one(stop.clone(), cx)),
                            )),
                    )
                    .when(!unshown.is_empty(), |d| d.child(note(unshown.into())))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .flex()
                            .flex_col()
                            .children(body),
                    )
                })
                .into_any_element(),
        )
    }

    /// The question before a Stop that cuts something short (`alertdialog`).
    fn ask_layer(&self, window: &Window, p: Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let size = window.viewport_size();
        let rows = ask.rows.clone();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("run-ask-scrim")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .flex()
                        .justify_center()
                        .pt(px(120.))
                        .bg(hsla(0., 0., 0., 0.45))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.ask = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("run-ask")
                                .role(Role::AlertDialog)
                                .aria_label(ask.title.clone())
                                .occlude()
                                .w(z(400.))
                                .h_auto()
                                .flex()
                                .flex_col()
                                .rounded(z(12.))
                                .border_1()
                                .border_color(p.line2)
                                .bg(p.panel)
                                .text_color(p.tx)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .px(z(18.))
                                        .pt(z(16.))
                                        .pb(z(6.))
                                        .text_size(z(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(ask.title.clone()),
                                )
                                .child(
                                    div()
                                        .px(z(18.))
                                        .pb(z(14.))
                                        .text_size(z(13.))
                                        .text_color(p.mu)
                                        .child(ask.body.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap(z(8.))
                                        .px(z(18.))
                                        .py(z(12.))
                                        .border_t_1()
                                        .border_color(p.line)
                                        .child(
                                            btn(
                                                "run-ask-no",
                                                ask.cancel,
                                                Btn::Ghost,
                                                false,
                                                true,
                                                p,
                                            )
                                            .on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.ask = None;
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                        .child(
                                            btn(
                                                "run-ask-yes",
                                                ask.confirm,
                                                Btn::Danger,
                                                false,
                                                true,
                                                p,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.ask = None;
                                                    this.stop(rows.clone(), cx);
                                                }),
                                            ),
                                        ),
                                ),
                        ),
                ),
            )
            .with_priority(8)
            .into_any_element(),
        )
    }
}

const SECTIONS: [(&str, &str); 4] = [
    ("chats", "Chats"),
    ("side", "Side chats"),
    ("terminals", "Terminals"),
    ("servers", "Dev servers"),
];

impl Render for RunningView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_markdown(cx);
        let p = pal(cx);
        let now = wraithgrid_usage::now_ms();
        let rows = self.groups.all();
        let idle = self.groups.idle();
        let narrow = self.width.get() < NARROW_PX;
        let picked_live = self
            .picked()
            .filter(|(_, live)| *live)
            .map(|(r, _)| r.key());
        // Narrow: under its row; a row that stopped is no longer listed, so above the lists.
        let under = narrow.then(|| picked_live.clone()).flatten();
        let peek_inline = if narrow {
            self.viewer(true, now, p, cx)
        } else {
            None
        };
        let mut peek_inline = peek_inline;
        let peek_top = if under.is_none() {
            peek_inline.take()
        } else {
            None
        };
        let side_peek = if narrow {
            None
        } else {
            self.viewer(false, now, p, cx)
        };
        let ask = self.ask_layer(window, p, cx);
        let pad = if side_peek.is_some() {
            (self.width.get() * 0.03).clamp(18., 36.)
        } else {
            crate::page::side_pad(self.width.get())
        };
        let mut sections: Vec<AnyElement> = vec![];
        for (key, title) in SECTIONS.iter() {
            let list = match *key {
                "chats" => self.groups.chats.clone(),
                "side" => self.groups.side.clone(),
                "terminals" => self.groups.terminals.clone(),
                _ => self.groups.servers.clone(),
            };
            if list.is_empty() {
                continue;
            }
            let mut items: Vec<AnyElement> = vec![];
            for r in &list {
                items.push(self.row(r, now, p, cx));
                if under.as_deref() == Some(r.key().as_str()) {
                    if let Some(peek) = peek_inline.take() {
                        items.push(peek);
                    }
                }
            }
            sections.push(
                div()
                    .id(SharedString::from(format!("run-sec-{key}")))
                    .role(Role::Group)
                    .aria_label(*title)
                    .when(!sections.is_empty(), |d| d.mt(z(52.)))
                    .child(crate::page::heading(*title, Some(list.len()), cx).mb(z(6.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .border_t_1()
                            .border_color(p.line)
                            .children(items),
                    )
                    .into_any_element(),
            );
        }
        let empty = self.loaded && rows.is_empty();
        let all = rows.clone();
        let page = div()
            .id("run-list")
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_y_scroll()
            .child(
                // `.page` / `.pj` (left-aligned, 760px); peeking, the list takes its own
                // column (`.run-page.peeking > .pj`).
                div()
                    .w_full()
                    .when(side_peek.is_none(), |d| d.max_w(z(crate::page::PAGE_WIDTH + 2. * pad)))
                    .px(z(pad))
                    .pt(z(30.))
                    .pb(z(64.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(z(24.))
                            .mb(z(30.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .id("run-h1")
                                            .role(Role::Heading)
                                            .text_size(z(22.))
                                            .line_height(relative(1.25))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.tx)
                                            .child("Running"),
                                    )
                                    .child(
                                        div()
                                            .mt(z(4.))
                                            .text_size(z(13.5))
                                            .line_height(relative(1.5))
                                            .text_color(p.fa)
                                            .child(
                                                "Chats, terminals and dev servers Wraithgrid keeps running in the background.",
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .gap(z(8.))
                                    .child({
                                        let label = if idle.is_empty() {
                                            "Stop idle".to_string()
                                        } else {
                                            format!("Stop idle ({})", idle.len())
                                        };
                                        let enabled = !idle.is_empty();
                                        btn("run-stop-idle", label, Btn::Plain, false, enabled, p)
                                            .tooltip(|window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    "Idle chats and shells at their prompt",
                                                )
                                                .build(window, cx)
                                            })
                                            .when(enabled, |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.stop(idle.clone(), cx)
                                                }))
                                            })
                                    })
                                    .child({
                                        let enabled = !all.is_empty();
                                        btn("run-stop-all", "Stop all…", Btn::Danger, false, enabled, p)
                                            .when(enabled, |d| {
                                                d.on_click(cx.listener(move |this, _, _, cx| {
                                                    let (title, body) = stop_many_text(&all);
                                                    this.ask = Some(Ask {
                                                        rows: all.clone(),
                                                        title,
                                                        body,
                                                        confirm: "Stop all",
                                                        cancel: "Cancel",
                                                    });
                                                    cx.notify();
                                                }))
                                            })
                                    }),
                            ),
                    )
                    .children(peek_top)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .mt(z(8.))
                                .text_size(z(14.))
                                .text_color(p.mu)
                                .child("Nothing is running in the background."),
                        )
                    })
                    .children(sections),
            );
        let width = self.width.clone();
        div()
            .id("running")
            .key_context("RunningView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .flex()
            .bg(p.bg)
            .line_height(relative(1.5))
            .child(
                canvas(
                    move |b, window, _| {
                        let zoom = f32::from(window.rem_size()) / 16.;
                        width.set(f32::from(b.size.width) / zoom.max(0.1));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(page)
            .children(side_peek)
            .child(
                div()
                    .id("run-said")
                    .role(Role::Status)
                    .aria_label(self.said.clone())
                    .absolute()
                    .size(px(0.))
                    .overflow_hidden(),
            )
            .children(ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use chrono::{FixedOffset, TimeZone};
    use core::prelude::v1::test;

    fn config() -> Config {
        use wraithgrid_core::config::{default_config, default_workspace, Account, ProjectAction};
        let pane = |id: &str, title: &str, shell: bool, view: PaneView| {
            let mut p = crate::chat_places::tests::pane(id);
            p.title = title.into();
            p.shell = shell;
            p.account_id = (!shell).then(|| "a1".to_string());
            p.view = view;
            p
        };
        let mut c = default_config();
        c.accounts = vec![Account {
            id: "a1".into(),
            name: "work".into(),
            cli: wraithgrid_core::agent_cli::AgentCli::Claude,
            config_dir: "~/.wg/work".into(),
            color: "#7c5cff".into(),
            signed_in: true,
            imported: false,
            icon: String::new(),
            folder_id: None,
            extra: Default::default(),
        }];
        let mut w = default_workspace();
        w.id = "w1".into();
        w.name = "site".into();
        w.panes = vec![
            pane("c1", "Fix the build", false, PaneView::Chat),
            pane("c2", "Agent in term", false, PaneView::Terminal),
            pane("t1", "dev", true, PaneView::Terminal),
            pane("pv", "Preview", true, PaneView::Preview),
        ];
        w.actions = vec![ProjectAction {
            id: "x".into(),
            name: "dev".into(),
            command: "npm run dev".into(),
            icon: String::new(),
        }];
        c.workspaces = vec![w];
        c.active_workspace = "w1".into();
        c
    }

    fn groups(c: &Config, chats: Vec<AliveChat>, host: Vec<HostPane>) -> RunGroups {
        let view_of = |p: &Pane| p.view;
        let status_of = |id: &str| match id {
            "c1" => Some("running"),
            _ => None,
        };
        let since_of = |_: &str| None;
        running_groups(&RunningInput {
            config: c,
            chats,
            host,
            servers: vec![LiveServer {
                pane_id: "pv".into(),
                starting: false,
            }],
            view_of: &view_of,
            status_of: &status_of,
            since_of: &since_of,
        })
    }

    #[test]
    fn groups_rows_with_their_words() {
        let c = config();
        let g = groups(
            &c,
            vec![
                AliveChat {
                    pane_id: "c1".into(),
                    busy: false,
                },
                AliveChat {
                    pane_id: "gone".into(),
                    busy: false,
                },
                AliveChat {
                    pane_id: "c1-side".into(),
                    busy: true,
                },
            ],
            vec![
                HostPane {
                    pane_id: "t1".into(),
                    state: "idle".into(),
                    foreground: Some(false),
                },
                HostPane {
                    pane_id: "c2".into(),
                    state: "blocked".into(),
                    foreground: None,
                },
                HostPane {
                    pane_id: "old".into(),
                    state: "exited".into(),
                    foreground: None,
                },
            ],
        );
        // Working first, then the idle closed chat.
        assert_eq!(g.chats[0].id, "c1");
        assert_eq!(g.chats[0].state, RunState::Working);
        assert!(g.chats[0].confirm);
        assert_eq!(g.chats[0].open_id.as_deref(), Some("c1"));
        assert_eq!(g.chats[1].title, "A closed chat");
        assert!(g.chats[1].idle);
        assert_eq!(g.side[0].title, "Side chat in “Fix the build”");
        assert!(!g.side[0].idle);
        // The blocked agent asks first; the action's shell is at its prompt.
        assert_eq!(g.terminals[0].id, "c2");
        assert_eq!(g.terminals[0].state, RunState::Approval);
        assert_eq!(g.terminals[0].shape, RunShape::Agent);
        assert_eq!(g.terminals[1].title, "dev (project action)");
        assert_eq!(g.terminals[1].state, RunState::Prompt);
        assert!(g.terminals[1].idle);
        assert_eq!(g.servers[0].state, RunState::Running);
        assert_eq!(g.count(), 6);
        assert_eq!(g.idle().len(), 2);
    }

    #[test]
    fn words_and_questions() {
        let c = config();
        let g = groups(
            &c,
            vec![AliveChat {
                pane_id: "c1".into(),
                busy: true,
            }],
            vec![HostPane {
                pane_id: "t1".into(),
                state: "running".into(),
                foreground: None,
            }],
        );
        let all = g.all();
        assert_eq!(count_text(&all), "1 chat, 1 terminal and 1 dev server");
        let (title, body) = stop_many_text(&all);
        assert_eq!(title, "Stop 1 chat, 1 terminal and 1 dev server?");
        assert!(body.starts_with("Working turns"));
        assert!(stop_one_text(&g.chats[0]).is_some());
        // A shell whose job is unknown stops at once.
        assert_eq!(g.terminals[0].state, RunState::Running);
        assert!(stop_one_text(&g.terminals[0]).is_none());
        assert_eq!(open_label(&g.chats[0]).as_deref(), Some("Open in “site”"));
        assert_eq!(unshown_text(&g.chats[0]), "");
    }

    #[test]
    fn since_words() {
        let tz = FixedOffset::east_opt(0).unwrap();
        let now = tz
            .with_ymd_and_hms(2026, 12, 9, 15, 0, 0)
            .unwrap()
            .timestamp_millis();
        let today = tz
            .with_ymd_and_hms(2026, 12, 9, 9, 4, 0)
            .unwrap()
            .timestamp_millis();
        let before = tz
            .with_ymd_and_hms(2026, 12, 6, 9, 4, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(since_label(&tz, Some(today), now), "since 09:04");
        assert_eq!(since_label(&tz, Some(before), now), "since 6 Dec");
        assert_eq!(since_label(&tz, None, now), "");
    }
}
