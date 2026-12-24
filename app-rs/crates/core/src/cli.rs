//! `wraithgrid <command>` (H6, `src/main/cli.ts`): a client of the background host, so a
//! script, or an agent in a pane, can list panes and chats, read them, type into them, wait for
//! them and open new ones. Runs in the app's own binary before any window exists, and exits.
//! Pane titles and accounts come from config.json (read only); live state from the host, and
//! everything about chats from the window (`cli/chat.rs`).

mod chat;
mod team;

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use self::chat::Chats;
use crate::agent_cli::AgentCli;
use crate::chats::shown_id;
use crate::config::Config;
use crate::host::client::{HostConnection, Reader, Writer};
use crate::host::protocol::{ClientFrame, HostFrame, PaneSummary};
use crate::types::PaneView;

pub use self::team::{TEAM_ACTION, TEAM_ENV};

pub const CLI_COMMANDS: &[&str] = &[
    "list", "read", "send", "wait", "new", "split", "attach", "stop", "team", "help",
];
const PANE_STATES: &[&str] = &["running", "idle", "blocked", "exited"];

const OFF: &str = "Command-line access is off. Turn it on in Wraithgrid: Settings → Command line.";

/// Exit codes, the same for every command (documented in the help).
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_NOT_FOUND: i32 = 3;
pub const EXIT_UNREACHABLE: i32 = 4;
pub const EXIT_TIMEOUT: i32 = 5;

/// True when the app was started as `wraithgrid <command>` rather than to open its window.
pub fn is_cli_command(arg: Option<&str>) -> bool {
    arg.is_some_and(|a| CLI_COMMANDS.contains(&a) || a == "--help")
}

/// Ctrl+]: leaves `attach`, the pane keeps running (as telnet does).
pub const DETACH_KEY: char = '\x1d';

/// Undoes what a pane's program may have switched on in the terminal it was drawn in.
const TTY_RESET: &str =
    "\x1b[?1049l\x1b[?2004l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[?25h\x1b[0m";

pub const CLI_HELP: &str = "Usage: wraithgrid <command> [options]

Talks to the agents Wraithgrid runs. Turn it on first: Settings → Command line.
A pane or chat is named by its id or its title; inside one, $WRAITHGRID_PANE is its own id.
A chat keeps its id when it continues as another account or CLI. Chats live in the window:
with it closed, only terminals answer. Tools are allowed by the user in the window, never here.

  list                              panes and chats: kind (terminal, chat), account, state
                                    (running, idle, blocked, exited; stopped, unreachable)
  read <pane> [--lines N]           a terminal's screen as text (N: last N lines, scrollback too)
  read <chat> [--last N]            a chat's last N messages (10) as text; with 1, only its text
  send <pane> <text…> [--no-enter]  types the text into the terminal, then Enter
  send <chat> <text…>               sends the message; while the chat works it follows
                                    Settings → Chats → Message sent while it works
  wait <pane> [--until STATE] [--quiet MS] [--timeout S]
                                    waits until it is idle (default; quiet for MS, 1500),
                                    running, blocked (asking for approval) or exited
                                    (S: seconds, 600). A chat whose turn failed, or that
                                    kept a queued message back, ends an idle wait with 1
  new [--account A] [--cwd DIR] [--workspace W] [--shell] [-- ARGS…]
                                    opens a terminal in the window and prints its id
  new --chat [--account A] [--cwd DIR] [--workspace W] [TEXT…]
                                    opens a chat, sends TEXT as its first message and
                                    prints its id
  split <pane> [--account A] [--cwd DIR] [--shell] [-- ARGS…]
                                    opens a terminal beside another, same account and folder
  attach <pane>                     shows the terminal in this one and types into it;
                                    Ctrl+] leaves, the pane keeps running (ssh -t works)
  stop                              stops every terminal agent and the background host
  team <list|give|read|answer|done|fail>
                                    the coordinator of a running team hands out its tasks;
                                    works only in its chat, also with this setting off

--json works with every command but attach and prints one JSON value: list an array of
{id, kind, title, workspace, account, cli, state, pid}; read {id, kind, state, text} for a
terminal or {id, kind, state, messages: [{role, text, at, steps}]} for a chat; send {id, kind,
queued}; wait {id, kind, state}; new and split {id, kind}; stop {stopped}; a failure
{error: {code, message}}. Put -- before text that starts with --.

Exit status: 0 done, 1 failed, 2 wrong usage, 3 no such pane, chat, account or workspace (or a
title several have), 4 can't be reached (Wraithgrid or its window is closed, or command-line
access is off), 5 timed out.
On Windows a shell doesn't wait for a windowed program by itself: in PowerShell add | Out-Host
(or capture the output), at cmd.exe's prompt use start /wait; a .cmd file waits.";

/// The local terminal, for `wraithgrid attach` (H7).
pub trait Tty: Send {
    fn size(&self) -> (u16, u16);
    fn write(&mut self, data: &str);
    /// Raw mode on: every key goes to the pane.
    fn raw(&mut self, on: bool);
    /// Starts delivering keyboard input; returns the receiver.
    fn input(&mut self) -> mpsc::Receiver<String>;
}

pub type Connect = Box<dyn Fn() -> std::io::Result<(Reader, Writer)>>;

pub struct CliDeps {
    pub connect: Connect,
    pub read_token: Box<dyn Fn() -> std::io::Result<String>>,
    pub read_config: Box<dyn Fn() -> Option<Config>>,
    pub app_version: String,
    pub cwd: std::path::PathBuf,
    /// The pane or chat the command runs in ($WRAITHGRID_PANE).
    pub pane: Option<String>,
    /// The running team's secret, in its coordinator's chat only ($WRAITHGRID_TEAM_RUN).
    pub team: Option<String>,
    pub out: Box<dyn FnMut(&str)>,
    pub err: Box<dyn FnMut(&str)>,
    pub sleep: Box<dyn Fn(Duration)>,
    /// Absent when stdin/stdout is not a terminal.
    pub tty: Option<Box<dyn Tty>>,
}

enum CliError {
    Usage(String),
    /// With its exit code.
    Failed(i32, String),
    Unreachable(String),
}

impl CliError {
    fn parts(&self) -> (i32, &str) {
        match self {
            CliError::Usage(m) => (EXIT_USAGE, m),
            CliError::Failed(code, m) => (*code, m),
            CliError::Unreachable(m) => (EXIT_UNREACHABLE, m),
        }
    }
}

fn usage<T>(msg: impl Into<String>) -> Result<T, CliError> {
    Err(CliError::Usage(msg.into()))
}

fn failed<T>(msg: impl Into<String>) -> Result<T, CliError> {
    Err(CliError::Failed(EXIT_FAILED, msg.into()))
}

const FLAGS: &[&str] = &["--json", "--no-enter", "--shell", "--chat"];
const VALUE_FLAGS: &[&str] = &[
    "--lines",
    "--last",
    "--until",
    "--quiet",
    "--timeout",
    "--account",
    "--cwd",
    "--workspace",
];

#[derive(Default)]
struct Parsed {
    positional: Vec<String>,
    flags: Vec<(String, Option<String>)>,
    /// Everything after `--`: the new pane's launch args, or more of a message.
    rest: Vec<String>,
}

impl Parsed {
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == flag)
    }

    fn str(&self, flag: &str) -> Option<String> {
        self.flags
            .iter()
            .rev()
            .find(|(f, _)| f == flag)
            .and_then(|(_, v)| v.clone())
    }

    fn num(&self, flag: &str, fallback: f64) -> Result<f64, CliError> {
        match self.str(flag) {
            None => Ok(fallback),
            Some(v) => match v.parse::<f64>() {
                Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
                _ => usage(format!("{flag} must be a number")),
            },
        }
    }
}

fn parse(args: &[String]) -> Result<Parsed, CliError> {
    let mut p = Parsed::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            p.rest = args[i + 1..].to_vec();
            break;
        }
        if a.starts_with("--") {
            let (name, inline) = match a.find('=') {
                Some(eq) if eq > 0 => (a[..eq].to_string(), Some(a[eq + 1..].to_string())),
                _ => (a.clone(), None),
            };
            if VALUE_FLAGS.contains(&name.as_str()) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        match args.get(i) {
                            Some(v) => v.clone(),
                            None => return usage(format!("{name} needs a value")),
                        }
                    }
                };
                p.flags.push((name, Some(value)));
            } else if FLAGS.contains(&a.as_str()) {
                p.flags.push((name, None));
            } else {
                // Not dropped quietly: it may be a word of the message.
                return usage(format!(
                    "Unknown option {a} (put -- before text that starts with --)"
                ));
            }
        } else {
            p.positional.push(a.clone());
        }
        i += 1;
    }
    Ok(p)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PaneRow {
    pub id: String,
    /// terminal, chat or preview.
    pub kind: &'static str,
    pub title: String,
    pub workspace: String,
    pub account: String,
    pub cli: String,
    /// running, idle, blocked, exited, stopped (in the config but not in the host), or
    /// unreachable (a chat, with the window closed).
    pub state: String,
    pub pid: Option<i64>,
    /// A chat: what waits for the user in the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// An idle chat: what it was last sent failed, or was not sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// An idle chat with a background task still running.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// The pane itself: `id` stays with a chat that continued in another CLI, this doesn't.
    #[serde(skip)]
    pub pane: String,
}

impl PaneRow {
    fn is_chat(&self) -> bool {
        self.kind == "chat"
    }
}

fn chat_row(c: &crate::chats::ChatRow) -> PaneRow {
    PaneRow {
        id: c.id.clone(),
        kind: "chat",
        title: c.title.clone(),
        workspace: c.workspace.clone(),
        account: c.account.clone(),
        cli: c.cli.clone(),
        state: c.state.clone(),
        pid: None,
        waiting: c.waiting.clone(),
        problem: c.problem.clone(),
        background: c.background,
        pane: c.pane_id.clone(),
    }
}

/// The config's panes in order with their live state. The window knows which panes are chats;
/// without it the config says, and those are unreachable.
fn rows(config: Option<&Config>, live: &[PaneSummary], chats: &Chats) -> Vec<PaneRow> {
    let mut remaining: Vec<&PaneSummary> = live.iter().collect();
    let mut chats_left: Vec<&crate::chats::ChatRow> = match chats {
        Chats::Live(l) => l.iter().collect(),
        Chats::Unreachable(_) => vec![],
    };
    let mut out = Vec::new();
    for ws in config.map(|c| c.workspaces.as_slice()).unwrap_or_default() {
        for pane in &ws.panes {
            if let Some(i) = chats_left.iter().position(|c| c.pane_id == pane.id) {
                out.push(chat_row(chats_left.remove(i)));
                continue;
            }
            let in_host = remaining.iter().any(|l| l.pane_id == pane.id);
            let chat = pane.view == PaneView::Chat && !in_host && ws.machine_id.is_none();
            if chat && matches!(chats, Chats::Live(_)) {
                // Closed a moment ago: the window is ahead of the saved config.
                continue;
            }
            let account =
                config.and_then(|c| pane.account_id.as_deref().and_then(|id| c.account(id)));
            let l = remaining
                .iter()
                .position(|l| l.pane_id == pane.id)
                .map(|i| remaining.remove(i));
            out.push(PaneRow {
                id: config.map_or(pane.id.clone(), |c| shown_id(c, pane)),
                kind: match pane.view {
                    _ if chat => "chat",
                    PaneView::Preview => "preview",
                    _ => "terminal",
                },
                title: pane.title.clone(),
                workspace: ws.name.clone(),
                account: if pane.shell {
                    String::new()
                } else {
                    account.map(|a| a.name.clone()).unwrap_or_default()
                },
                cli: if pane.shell {
                    "shell".into()
                } else {
                    account.map_or(AgentCli::Claude, |a| a.cli).as_str().into()
                },
                state: match l {
                    Some(l) => l.state.clone(),
                    None if chat => chat::UNREACHABLE.into(),
                    None => "stopped".into(),
                },
                pid: l.map(|l| l.pid),
                waiting: None,
                problem: None,
                background: false,
                pane: pane.id.clone(),
            });
        }
    }
    // Opened a moment ago: not in the saved config yet.
    out.extend(chats_left.into_iter().map(chat_row));
    // Running in the host but not in the config (e.g. a pane closed from another window).
    for l in remaining {
        out.push(PaneRow {
            id: l.pane_id.clone(),
            kind: "terminal",
            title: String::new(),
            workspace: String::new(),
            account: String::new(),
            cli: String::new(),
            state: l.state.clone(),
            pid: Some(l.pid),
            waiting: None,
            problem: None,
            background: false,
            pane: l.pane_id.clone(),
        });
    }
    out
}

pub fn table(list: &[PaneRow]) -> String {
    let head = [
        "ID",
        "KIND",
        "TITLE",
        "WORKSPACE",
        "ACCOUNT",
        "CLI",
        "STATE",
        "PID",
    ];
    let cells: Vec<Vec<String>> = list
        .iter()
        .map(|r| {
            vec![
                r.id.clone(),
                r.kind.into(),
                r.title.clone(),
                r.workspace.clone(),
                r.account.clone(),
                r.cli.clone(),
                r.state.clone(),
                r.pid
                    .filter(|p| *p != 0)
                    .map(|p| p.to_string())
                    .unwrap_or_default(),
            ]
        })
        .collect();
    let width = |i: usize| {
        cells
            .iter()
            .map(|c| c[i].chars().count())
            .chain([head[i].len()])
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..head.len()).map(width).collect();
    std::iter::once(head.iter().map(|h| h.to_string()).collect::<Vec<_>>())
        .chain(cells)
        .map(|c| {
            c.iter()
                .enumerate()
                .map(|(i, v)| {
                    format!(
                        "{v}{}",
                        " ".repeat(widths[i].saturating_sub(v.chars().count()))
                    )
                })
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A pane or chat by id, else by a title only one has (case-insensitive).
fn resolve_pane<'a>(r: &str, list: &'a [PaneRow]) -> Result<&'a PaneRow, CliError> {
    let exact = |p: &&PaneRow| p.id == r;
    if let Some(row) = (list.iter().find(exact)).or_else(|| list.iter().find(|p| p.pane == r)) {
        return Ok(row);
    }
    let titled: Vec<&PaneRow> = list
        .iter()
        .filter(|p| p.title.to_lowercase() == r.to_lowercase())
        .collect();
    let no = |msg: String| Err(CliError::Failed(EXIT_NOT_FOUND, msg));
    match titled.len() {
        1 => Ok(titled[0]),
        0 => no(format!(
            "No pane or chat \"{r}\" (wraithgrid list shows them)."
        )),
        n => no(format!(
            "{n} panes are titled \"{r}\"; use an id (wraithgrid list)."
        )),
    }
}

pub fn run_cli(argv: &[String], mut deps: CliDeps) -> i32 {
    let command = argv.first().map(String::as_str);
    let Some(command) = command.filter(|c| *c != "help" && *c != "--help") else {
        (deps.out)(CLI_HELP);
        return 0;
    };
    let (frames_tx, frames_rx) = mpsc::channel::<Option<HostFrame>>();
    let result = run(command, &argv[1..], &mut deps, frames_tx, frames_rx);
    let error = match result {
        Ok(code) => return code,
        Err(e) => e,
    };
    let (code, msg) = error.parts();
    // Before any `--`: what follows it is a message or another program's arguments.
    let json = argv
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--json");
    if json {
        (deps.out)(&json!({ "error": { "code": code, "message": msg } }).to_string());
    } else if code == EXIT_USAGE {
        (deps.err)(&format!("wraithgrid: {msg}\n\n{CLI_HELP}"));
    } else {
        (deps.err)(&format!("wraithgrid: {msg}"));
    }
    code
}

/// No host at all: what that leaves out of reach, when the user lets commands in.
fn nothing_runs(config: Option<&Config>) -> CliError {
    let mut msg =
        "Wraithgrid is not running any agents (no background host). Open Wraithgrid first."
            .to_string();
    let list = config
        .filter(|c| c.settings.cli_access)
        .map(|c| rows(Some(c), &[], &Chats::Unreachable(String::new())))
        .unwrap_or_default();
    if let Some(chats) = chat_names(&list) {
        msg += &format!(" Chats it can't reach until then: {chats}.");
    }
    CliError::Unreachable(msg)
}

/// The unreachable chats in `list` by name; None when there are none.
fn chat_names(list: &[PaneRow]) -> Option<String> {
    let names: Vec<String> = list
        .iter()
        .filter(|r| r.state == chat::UNREACHABLE)
        .map(|r| chat::named(&r.id, &r.title))
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

fn run(
    command: &str,
    args: &[String],
    deps: &mut CliDeps,
    frames_tx: mpsc::Sender<Option<HostFrame>>,
    frames_rx: mpsc::Receiver<Option<HostFrame>>,
) -> Result<i32, CliError> {
    let config = (deps.read_config)();
    let close_tx = frames_tx.clone();
    let connect = |deps: &CliDeps| -> Result<HostConnection, CliError> {
        let stream = (deps.connect)().map_err(|_| nothing_runs(config.as_ref()))?;
        let token = (deps.read_token)().map_err(|e| CliError::Unreachable(e.to_string()))?;
        HostConnection::open(
            stream,
            token.trim(),
            &deps.app_version,
            "cli",
            Box::new(move |f| {
                let _ = frames_tx.send(Some(f));
            }),
            Box::new(move || {
                let _ = close_tx.send(None);
            }),
            Duration::from_secs(5),
        )
        .map_err(CliError::Unreachable)
    };
    if command == "team" {
        return team::run(connect, args, deps);
    }
    let p = parse(args)?;
    let json = p.has("--json");
    let c = Arc::new(connect(deps)?);
    // While a team's run is on the host lets commands in, for its coordinator's (#282): the
    // user's setting still decides about all others.
    if !config.as_ref().is_some_and(|c| c.settings.cli_access) {
        c.close();
        return Err(CliError::Unreachable(OFF.into()));
    }
    let host_panes = || -> Result<Vec<PaneSummary>, CliError> {
        let r = c.request(|id| ClientFrame::List { id });
        if !r.ok() {
            return failed(r.error());
        }
        Ok(r.0
            .get("panes")
            .and_then(|p| serde_json::from_value(p.clone()).ok())
            .unwrap_or_default())
    };
    let list_all = || -> Result<(Vec<PaneRow>, Chats), CliError> {
        let live = host_panes()?;
        let chats = chat::list(&c);
        Ok((rows(config.as_ref(), &live, &chats), chats))
    };
    let need = |i: usize, what: &str| -> Result<String, CliError> {
        match p.positional.get(i) {
            Some(v) => Ok(v.clone()),
            None => usage(format!("{command} needs {what}")),
        }
    };
    // The pane or chat a command names. One the host runs under that id needs no window.
    let target = || -> Result<PaneRow, CliError> {
        let name = need(0, "a pane")?;
        let live = host_panes()?;
        if live.iter().any(|l| l.pane_id == name) {
            let list = rows(config.as_ref(), &live, &Chats::Unreachable(String::new()));
            return resolve_pane(&name, &list).cloned();
        }
        let chats = chat::list(&c);
        let list = rows(config.as_ref(), &live, &chats);
        let row = resolve_pane(&name, &list)?.clone();
        match chats {
            Chats::Unreachable(why) if row.is_chat() => Err(chat::out_of_reach(&row, &why)),
            _ => Ok(row),
        }
    };
    let terminal = |row: &PaneRow| match row.is_chat() {
        true => usage(format!(
            "{command} is for terminals; {} is a chat",
            chat::named(&row.id, &row.title)
        )),
        false => Ok(()),
    };
    // The text after the name, with what stands after `--`.
    let text_from = |at: usize| -> String {
        let words = p.positional.iter().skip(at).chain(&p.rest);
        words.cloned().collect::<Vec<_>>().join(" ")
    };
    let code = match command {
        "list" => {
            let (list, chats) = list_all()?;
            let text = if json {
                serde_json::to_string_pretty(&list).unwrap()
            } else {
                table(&list)
            };
            (deps.out)(&text);
            if let (Chats::Unreachable(why), Some(names), false) = (chats, chat_names(&list), json)
            {
                (deps.err)(&format!(
                    "wraithgrid: Chats that can't be reached ({why}): {names}."
                ));
            }
            0
        }
        "read" => {
            let pane = target()?;
            let lines = if p.has("--lines") {
                Some(p.num("--lines", 0.0)? as u32).filter(|n| *n > 0)
            } else {
                None
            };
            if pane.is_chat() {
                if lines.is_some() {
                    return usage("--lines is for terminals; a chat takes --last");
                }
                let last = (p.num("--last", chat::LAST.into())? as u32).max(1);
                let r = chat::read(&c, &pane, last, json)?;
                let messages = r["messages"].as_array().cloned().unwrap_or_default();
                let text = if json {
                    json!({
                        "id": pane.id, "kind": pane.kind, "state": r["state"], "messages": messages
                    })
                    .to_string()
                } else {
                    chat::plain(&messages, last)
                };
                (deps.out)(&text);
                return Ok(0);
            }
            if p.has("--last") {
                return usage("--last is for chats; a terminal takes --lines");
            }
            let r = c.request(|id| ClientFrame::Read {
                id,
                pane_id: pane.pane.clone(),
                lines,
            });
            if !r.ok() {
                return failed(r.error());
            }
            let text = r.0.get("text").and_then(Value::as_str).unwrap_or("");
            if json {
                (deps.out)(
                    &json!({ "id": pane.id, "kind": pane.kind, "state": pane.state, "text": text })
                        .to_string(),
                );
            } else {
                (deps.out)(text);
            }
            0
        }
        "send" => {
            let pane = target()?;
            let text = text_from(1);
            let sent = |queued: bool| {
                json!({ "id": pane.id, "kind": pane.kind, "queued": queued }).to_string()
            };
            if pane.is_chat() {
                if p.has("--no-enter") {
                    return usage("--no-enter is for terminals; a chat's message is always sent");
                }
                let queued = chat::send(&c, &pane, &text)?;
                if json {
                    (deps.out)(&sent(queued));
                }
                return Ok(0);
            }
            if text.is_empty() && p.has("--no-enter") {
                return usage("send needs text");
            }
            if pane.state == "stopped" || pane.state == "exited" {
                return failed(format!("Pane {} is not running.", pane.id));
            }
            // A line break inside the text is the CLI's "new line" key, not Enter.
            let new_line = AgentCli::parse(&pane.cli).and_then(|cli| cli.spec().new_line);
            let typed = match new_line {
                Some(nl) => text.replace("\r\n", "\n").replace('\n', nl),
                None => text,
            };
            if !typed.is_empty() {
                c.send(&ClientFrame::Write {
                    pane_id: pane.pane.clone(),
                    data: typed,
                });
            }
            if !p.has("--no-enter") {
                // Text and Enter in one chunk would read as a paste to some CLIs, and not submit.
                (deps.sleep)(Duration::from_millis(120));
                c.send(&ClientFrame::Write {
                    pane_id: pane.pane.clone(),
                    data: "\r".into(),
                });
            }
            // Make sure the writes left before the connection closes.
            c.request(|id| ClientFrame::List { id });
            // The window marks the pane as having a conversation, so a restart resumes it.
            if !p.has("--no-enter") {
                c.request(|id| ClientFrame::Gui {
                    id,
                    action: json!({ "kind": "sent", "paneId": pane.pane }),
                });
            }
            if json {
                (deps.out)(&sent(false));
            }
            0
        }
        "wait" => {
            need(0, "a pane")?;
            let until = p.str("--until").unwrap_or_else(|| "idle".into());
            if !PANE_STATES.contains(&until.as_str()) {
                return usage(format!("--until is one of {}", PANE_STATES.join(", ")));
            }
            let quiet_ms = p.num("--quiet", 1500.0)?.round() as u64;
            let timeout_ms = ((p.num("--timeout", 600.0)? * 1000.0).round() as u64).max(1);
            let pane = target()?;
            let print = |state: &str| match json {
                true => json!({ "id": pane.id, "kind": pane.kind, "state": state }).to_string(),
                false => state.to_string(),
            };
            if pane.is_chat() {
                let (quiet, timeout) = (
                    Duration::from_millis(quiet_ms),
                    Duration::from_millis(timeout_ms),
                );
                chat::wait(&c, deps, &pane, &until, quiet, timeout)?;
                (deps.out)(&print(&until));
                return Ok(0);
            }
            let r = c.request(|id| ClientFrame::Wait {
                id,
                pane_id: pane.pane.clone(),
                until: until.clone(),
                quiet_ms,
                timeout_ms,
            });
            if !r.ok() {
                let (code, e) = (EXIT_TIMEOUT, r.error());
                return match e.starts_with("Timed out") {
                    true => Err(CliError::Failed(code, e)),
                    false => failed(e),
                };
            }
            let state = r.0.get("state").and_then(Value::as_str);
            (deps.out)(&print(state.unwrap_or(&until)));
            0
        }
        "new" if p.has("--chat") => {
            if p.has("--shell") {
                return usage("--shell and --chat don't go together");
            }
            let mut fields = json!({ "text": text_from(0) });
            for (flag, key) in [("--account", "account"), ("--workspace", "workspace")] {
                if let Some(v) = p.str(flag) {
                    fields[key] = json!(v);
                }
            }
            // Without a folder: the project's, found by the caller's chat or this folder.
            match p.str("--cwd") {
                Some(d) => fields["cwd"] = json!(deps.cwd.join(d).to_string_lossy()),
                None => fields["here"] = json!(deps.cwd.to_string_lossy()),
            }
            if let Some(from) = &deps.pane {
                fields["from"] = json!(from);
            }
            let id = chat::open(&c, fields)?;
            if json {
                (deps.out)(&json!({ "id": id, "kind": "chat" }).to_string());
            } else {
                (deps.out)(&id);
            }
            0
        }
        "new" | "split" => {
            if command == "split" && p.has("--chat") {
                return usage("split opens a terminal; use new --chat");
            }
            if command == "new" && !p.positional.is_empty() {
                return usage("a first message needs a chat: new --chat <text>");
            }
            let mut action = serde_json::Map::new();
            if command == "split" {
                let pane = target()?;
                action.insert("kind".into(), json!("split"));
                action.insert("paneId".into(), json!(pane.pane));
            } else {
                action.insert("kind".into(), json!("new"));
            }
            if let Some(a) = p.str("--account") {
                action.insert("account".into(), json!(a));
            }
            let cwd = p
                .str("--cwd")
                .map(|d| deps.cwd.join(d))
                .or_else(|| (command == "new").then(|| deps.cwd.clone()));
            if let Some(cwd) = cwd {
                action.insert("cwd".into(), json!(cwd.to_string_lossy()));
            }
            if let (Some(w), "new") = (p.str("--workspace"), command) {
                action.insert("workspace".into(), json!(w));
            }
            if p.has("--shell") {
                action.insert("shell".into(), json!(true));
            }
            if !p.rest.is_empty() {
                action.insert("args".into(), json!(p.rest));
            }
            let r = c.request(|id| ClientFrame::Gui {
                id,
                action: Value::Object(action),
            });
            if !r.ok() {
                let e = r.error();
                return match e.starts_with("No account") || e.starts_with("No workspace") {
                    true => Err(CliError::Failed(EXIT_NOT_FOUND, e)),
                    false if e.contains("not open") => Err(CliError::Unreachable(e)),
                    false => failed(e),
                };
            }
            let pane_id =
                r.0.pointer("/result/paneId")
                    .map(|v| {
                        v.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| v.to_string())
                    })
                    .unwrap_or_default();
            // The window starts the pane a moment later; return once the host runs it.
            for _ in 0..100 {
                let l = c.request(|id| ClientFrame::List { id });
                if l.0
                    .get("panes")
                    .and_then(Value::as_array)
                    .is_some_and(|ps| ps.iter().any(|x| x["paneId"] == json!(pane_id)))
                {
                    break;
                }
                (deps.sleep)(Duration::from_millis(100));
            }
            if json {
                (deps.out)(&json!({ "id": pane_id, "kind": "terminal" }).to_string());
            } else {
                (deps.out)(&pane_id);
            }
            0
        }
        "attach" => {
            let pane = target()?;
            terminal(&pane)?;
            let Some(tty) = deps.tty.as_mut() else {
                return failed("attach needs a terminal (over ssh, use ssh -t).");
            };
            if pane.state == "stopped" {
                return failed(format!("Pane {} is not running.", pane.id));
            }
            attach(&c, &pane.pane, tty.as_mut(), frames_rx)?
        }
        "stop" => {
            let live = host_panes()?.iter().filter(|l| l.state != "exited").count();
            let r = c.request(|id| ClientFrame::Shutdown { id, exit: true });
            if !r.ok() {
                return failed(r.error());
            }
            let text = match json {
                true => json!({ "stopped": live }).to_string(),
                false => format!("Stopped {live} agent{}.", if live == 1 { "" } else { "s" }),
            };
            (deps.out)(&text);
            0
        }
        other => return usage(format!("Unknown command \"{other}\"")),
    };
    c.close();
    Ok(code)
}

/// Mirrors one pane in the terminal until Ctrl+], the pane's exit or the host's.
fn attach(
    c: &Arc<HostConnection>,
    pane_id: &str,
    tty: &mut dyn Tty,
    frames: mpsc::Receiver<Option<HostFrame>>,
) -> Result<i32, CliError> {
    enum Ev {
        Frame(Option<HostFrame>),
        Input(String),
        Size(u16, u16),
        Reply(crate::host::protocol::Reply),
    }
    let (tx, rx) = mpsc::channel::<Ev>();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for f in frames {
                if tx.send(Ev::Frame(f)).is_err() {
                    break;
                }
            }
        });
    }
    let input = tty.input();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for data in input {
                if tx.send(Ev::Input(data)).is_err() {
                    break;
                }
            }
        });
    }
    tty.raw(true);
    let (cols, rows) = tty.size();
    {
        let (tx, c, id) = (tx.clone(), c.clone(), pane_id.to_string());
        std::thread::spawn(move || {
            let _ = tx.send(Ev::Reply(c.request(|rid| ClientFrame::Attach {
                id: rid,
                pane_id: id,
                cols,
                rows,
            })));
        });
    }
    let mut size = (cols, rows);
    // The screen comes first as replay frames (one or several, #134), then live output, both in
    // stream order: clear once, before the first piece.
    let mut cleared = false;
    let (code, note) = loop {
        let ev = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(ev) => ev,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let now = tty.size();
                if now != size {
                    size = now;
                    let _ = tx.send(Ev::Size(now.0, now.1));
                }
                continue;
            }
            Err(_) => break (1, "the background host stopped".to_string()),
        };
        match ev {
            Ev::Frame(Some(HostFrame::Data {
                pane_id: id,
                data,
                replay,
            })) if id == pane_id => {
                if replay && !cleared {
                    cleared = true;
                    tty.write(&format!("\x1b[H\x1b[2J{data}"));
                } else {
                    tty.write(&data);
                }
            }
            Ev::Frame(Some(HostFrame::Exit {
                pane_id: id,
                exit_code,
                ..
            })) if id == pane_id => {
                break (0, format!("pane exited with code {exit_code}"));
            }
            Ev::Frame(None) => break (1, "the background host stopped".into()),
            Ev::Frame(_) => {}
            Ev::Input(data) => match data.find(DETACH_KEY) {
                Some(cut) => {
                    if cut > 0 {
                        c.send(&ClientFrame::Write {
                            pane_id: pane_id.into(),
                            data: data[..cut].into(),
                        });
                    }
                    break (0, format!("detached from {pane_id}; it keeps running"));
                }
                None => c.send(&ClientFrame::Write {
                    pane_id: pane_id.into(),
                    data,
                }),
            },
            Ev::Size(cols, rows) => c.send(&ClientFrame::Resize {
                pane_id: pane_id.into(),
                cols,
                rows,
            }),
            Ev::Reply(r) => {
                if !r.ok() {
                    break (1, r.error());
                }
                if let Some(exit) = r.0.get("exit").filter(|e| !e.is_null()) {
                    break (0, format!("pane exited with code {}", exit["exitCode"]));
                }
            }
        }
    };
    tty.raw(false);
    tty.write(&format!("{TTY_RESET}\r\n[{note}]\r\n"));
    c.close();
    Ok(code)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::config::parse_config;
    use std::io::{BufRead, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::Mutex;

    /// The window's answer to a `gui` frame about chats: None is no window.
    type Window = fn(&Value) -> Option<Value>;

    /// A host that answers `list` with one running pane and records what it was sent.
    fn fake_host(sent: Arc<Mutex<Vec<Value>>>, window: Window) -> (Reader, Writer) {
        let (client, server) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let mut out = server.try_clone().unwrap();
            for line in std::io::BufReader::new(server)
                .lines()
                .map_while(Result::ok)
            {
                let v: Value = serde_json::from_str(&line).unwrap();
                sent.lock().unwrap().push(v.clone());
                let reply = match v["t"].as_str().unwrap() {
                    "hello" => {
                        json!({ "t": "welcome", "protocol": 1, "appVersion": "x", "pid": 1 })
                    }
                    "list" => {
                        json!({ "t": "reply", "id": v["id"], "reply": { "ok": true, "panes": [
                        { "paneId": "p1", "pid": 42, "exit": null, "state": "idle" },
                        { "paneId": "orphan", "pid": 7, "exit": null, "state": "running" }
                    ] } })
                    }
                    "read" => {
                        json!({ "t": "reply", "id": v["id"], "reply": { "ok": true, "text": "screen" } })
                    }
                    "wait" => {
                        json!({ "t": "reply", "id": v["id"], "reply": { "ok": true, "state": "idle" } })
                    }
                    "gui" if v["action"]["kind"] == "chat" || v["action"]["kind"] == "team" => {
                        let reply = match window(&v["action"]) {
                            Some(r) => json!({ "ok": true, "result": r }),
                            None => {
                                json!({ "ok": false, "error": "Wraithgrid is not open. Start it to add panes." })
                            }
                        };
                        json!({ "t": "reply", "id": v["id"], "reply": reply })
                    }
                    "gui" => {
                        json!({ "t": "reply", "id": v["id"], "reply": { "ok": true, "result": { "paneId": "p1" } } })
                    }
                    _ => continue,
                };
                writeln!(out, "{reply}").unwrap();
            }
        });
        (Box::new(client.try_clone().unwrap()), Box::new(client))
    }

    fn config() -> Config {
        parse_config(&json!({
            "version": 1,
            "accounts": [{ "id": "a1", "name": "Work", "configDir": "~/a", "color": "#7c5cff" }],
            "workspaces": [{ "id": "w", "name": "proj", "panes": [
                { "id": "p1", "accountId": "a1", "cwd": "~", "title": "builder" },
                // Was `c1`, continued in another CLI as pane `c2` (#78).
                { "id": "c2", "accountId": "a1", "cwd": "~", "title": "Planner", "view": "chat", "chatId": "c1" }
            ], "layout": null }],
            "activeWorkspace": "w",
            "settings": { "cliAccess": true, "chatOnlyMigrated": true }
        }), true).unwrap()
    }

    /// A window with the chat of `config()`, idle, and one just opened.
    fn window(a: &Value) -> Option<Value> {
        let row = json!({
            "id": "c1", "paneId": "c2", "title": "Planner", "workspace": "proj",
            "account": "Codex home", "cli": "codex", "state": "idle"
        });
        Some(match a["op"].as_str().unwrap() {
            "list" => json!({ "ok": true, "chats": [
                row,
                { "id": "new1", "paneId": "new1", "title": "Fresh", "state": "blocked", "waiting": "Bash: ls" }
            ] }),
            "read" => json!({ "ok": true, "state": "idle", "messages": [
                { "role": "user", "text": "hi" }, { "role": "assistant", "text": "done" }
            ] }),
            "send" => json!({ "ok": true, "queued": true }),
            "new" => json!({ "ok": true, "id": "c9" }),
            "state" if a["id"] == "new1" => {
                json!({ "ok": true, "chat": { "id": "new1", "state": "blocked", "waiting": "Bash: ls" } })
            }
            _ => json!({ "ok": true, "chat": row }),
        })
    }

    fn run_with(args: &[&str]) -> (i32, String, String, Vec<Value>) {
        run_in(window, args)
    }

    fn run_in(window: Window, args: &[&str]) -> (i32, String, String, Vec<Value>) {
        run_as(config, None, window, args)
    }

    fn run_as(
        config: fn() -> Config,
        team: Option<&str>,
        window: Window,
        args: &[&str],
    ) -> (i32, String, String, Vec<Value>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (out, err) = (
            Arc::new(Mutex::new(String::new())),
            Arc::new(Mutex::new(String::new())),
        );
        let (o, e, s) = (out.clone(), err.clone(), sent.clone());
        let deps = CliDeps {
            connect: Box::new(move || Ok(fake_host(s.clone(), window))),
            read_token: Box::new(|| Ok("t".into())),
            read_config: Box::new(move || Some(config())),
            app_version: "2.0.0".into(),
            cwd: "/work".into(),
            pane: Some("c1".into()),
            team: team.map(String::from),
            out: Box::new(move |t| o.lock().unwrap().push_str(t)),
            err: Box::new(move |t| e.lock().unwrap().push_str(t)),
            sleep: Box::new(|_| {}),
            tty: None,
        };
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let code = run_cli(&argv, deps);
        std::thread::sleep(Duration::from_millis(50));
        let sent = sent.lock().unwrap().clone();
        let (out, err) = (out.lock().unwrap().clone(), err.lock().unwrap().clone());
        (code, out, err, sent)
    }

    #[test]
    fn list_joins_config_and_host() {
        let (code, out, _, sent) = run_with(&["list"]);
        assert_eq!(code, 0);
        assert!(
            out.starts_with(
                "ID      KIND      TITLE    WORKSPACE  ACCOUNT     CLI     STATE    PID"
            ),
            "{out}"
        );
        assert!(
            out.contains("p1      terminal  builder  proj       Work        claude  idle     42")
        );
        assert!(out.contains("orphan"));
        assert_eq!(sent[0]["role"], "cli");
    }

    #[test]
    fn send_uses_the_new_line_key_then_enter() {
        let (code, _, _, sent) = run_with(&["send", "builder", "line1\nline2"]);
        assert_eq!(code, 0);
        let writes: Vec<&Value> = sent.iter().filter(|v| v["t"] == "write").collect();
        assert_eq!(writes[0]["data"], "line1\x1b\rline2");
        assert_eq!(writes[1]["data"], "\r");
        assert!(sent
            .iter()
            .any(|v| v["t"] == "gui" && v["action"]["kind"] == "sent"));
    }

    #[test]
    fn usage_and_failures() {
        let (code, _, err, _) = run_with(&["read"]);
        assert_eq!(code, 2);
        assert!(err.starts_with("wraithgrid: read needs a pane\n\nUsage:"));
        let (code, _, err, _) = run_with(&["read", "nope"]);
        assert_eq!(code, EXIT_NOT_FOUND);
        assert_eq!(
            err,
            "wraithgrid: No pane or chat \"nope\" (wraithgrid list shows them)."
        );
        let (code, _, err, _) = run_with(&["wait", "p1", "--until", "soon"]);
        assert_eq!(code, 2);
        assert!(err.contains("--until is one of running, idle, blocked, exited"));
        let (code, out, _, _) = run_with(&["help"]);
        assert_eq!((code, out.starts_with("Usage: wraithgrid")), (0, true));
    }

    #[test]
    fn new_resolves_cwd_and_waits_for_the_pane() {
        let (code, out, _, sent) = run_with(&["new", "--cwd", "sub", "--shell", "--", "-x"]);
        assert_eq!((code, out.as_str()), (0, "p1"));
        let gui = sent.iter().find(|v| v["t"] == "gui").unwrap();
        assert_eq!(
            gui["action"],
            json!({ "kind": "new", "cwd": "/work/sub", "shell": true, "args": ["-x"] })
        );
    }

    fn json_of(out: &str) -> Value {
        serde_json::from_str(out).unwrap_or_else(|e| panic!("{e}: {out}"))
    }

    #[test]
    fn list_shows_chats_under_the_id_they_began_with() {
        let (code, out, err, _) = run_with(&["list", "--json"]);
        assert_eq!((code, err.as_str()), (0, ""));
        let list = json_of(&out);
        let ids: Vec<&str> = (list.as_array().unwrap().iter())
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["p1", "c1", "new1", "orphan"]);
        // The account it continued as, though the saved config still says the old one.
        assert_eq!(list[1]["account"], "Codex home");
        assert_eq!(
            (&list[1]["kind"], &list[0]["kind"]),
            (&json!("chat"), &json!("terminal"))
        );
        assert_eq!(list[2]["waiting"], "Bash: ls");
    }

    #[test]
    fn a_chat_is_driven_through_the_window() {
        // By its first id, its pane's own and its title.
        for name in ["c1", "c2", "planner"] {
            let (code, out, err, sent) = run_with(&["send", name, "do", "it", "--", "--now"]);
            assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
            let asked = sent.iter().find(|v| v["action"]["op"] == "send").unwrap();
            assert_eq!(
                asked["action"],
                json!({ "kind": "chat", "op": "send", "id": "c1", "text": "do it --now" })
            );
            assert!(!sent.iter().any(|v| v["t"] == "write"));
        }
        let (_, out, _, _) = run_with(&["send", "c1", "x", "--json"]);
        assert_eq!(
            json_of(&out),
            json!({ "id": "c1", "kind": "chat", "queued": true })
        );
        let (code, out, _, _) = run_with(&["wait", "c1", "--quiet", "0"]);
        assert_eq!((code, out.as_str()), (0, "idle"));
        let (_, out, _, _) = run_with(&["read", "c1"]);
        assert_eq!(out, "user: hi\n\nassistant: done");
        let (_, out, _, sent) = run_with(&["read", "c1", "--last", "1"]);
        assert_eq!(out, "done");
        let asked = sent.iter().find(|v| v["action"]["op"] == "read").unwrap();
        assert_eq!(asked["action"]["steps"], false);
        let (_, out, _, _) = run_with(&["read", "c1", "--json"]);
        assert_eq!(json_of(&out)["messages"][1]["role"], "assistant");
    }

    #[test]
    fn a_blocked_chat_times_out_naming_what_waits() {
        let (code, out, _, _) = run_with(&["wait", "new1", "--until", "blocked"]);
        assert_eq!((code, out.as_str()), (0, "blocked"));
        let (code, _, err, _) = run_with(&["wait", "new1", "--timeout", "0"]);
        assert_eq!(code, EXIT_TIMEOUT);
        assert!(
            err.contains("the chat is blocked") && err.contains("Bash: ls"),
            "{err}"
        );
    }

    #[test]
    fn an_idle_wait_fails_when_the_work_was_not_done() {
        let window = |a: &Value| {
            let mut r = window(a)?;
            r["chat"]["problem"] = json!("its last turn failed: Limit reached");
            Some(r)
        };
        let (code, _, err, _) = run_in(window, &["wait", "c1", "--quiet", "0"]);
        assert_eq!(code, EXIT_FAILED);
        assert!(err.contains("its last turn failed: Limit reached"), "{err}");
    }

    #[test]
    fn new_opens_a_chat_with_a_first_message() {
        let (code, out, _, sent) = run_with(&["new", "--chat", "--account", "Work", "fix", "it"]);
        assert_eq!((code, out.as_str()), (0, "c9"));
        let gui = sent.iter().find(|v| v["t"] == "gui").unwrap();
        assert_eq!(
            gui["action"],
            json!({
                "kind": "chat", "op": "new", "text": "fix it", "account": "Work",
                "here": "/work", "from": "c1"
            })
        );
        // Without --chat the message would be lost.
        assert_eq!(run_with(&["new", "fix it"]).0, EXIT_USAGE);
    }

    #[test]
    fn with_the_window_closed_chats_are_named_and_terminals_still_work() {
        let (code, out, err, _) = run_in(|_| None, &["list"]);
        assert_eq!(code, 0);
        assert!(
            out.contains("Planner") && out.contains("unreachable"),
            "{out}"
        );
        assert!(
            err.contains("window is closed") && err.contains("c1 \"Planner\""),
            "{err}"
        );
        for args in [
            &["send", "c1", "x"][..],
            &["read", "planner"],
            &["wait", "c2"],
        ] {
            let (code, _, err, _) = run_in(|_| None, args);
            assert_eq!(code, EXIT_UNREACHABLE, "{args:?}");
            assert!(
                err.contains("Chat c1 \"Planner\" can't be reached"),
                "{err}"
            );
        }
        assert_eq!(
            run_in(|_| None, &["new", "--chat", "x"]).0,
            EXIT_UNREACHABLE
        );
        // A terminal is not the window's business.
        let (code, out, _, sent) = run_in(|_| None, &["read", "p1"]);
        assert_eq!((code, out.as_str()), (0, "screen"));
        assert!(!sent.iter().any(|v| v["t"] == "gui"));
    }

    #[test]
    fn json_says_every_answer_and_failure() {
        let get = |args: &[&str]| {
            let (code, out, err, _) = run_with(args);
            assert_eq!(err, "", "{args:?}");
            (code, json_of(&out))
        };
        assert_eq!(
            get(&["read", "p1", "--json"]).1,
            json!({ "id": "p1", "kind": "terminal", "state": "idle", "text": "screen" })
        );
        assert_eq!(
            get(&["wait", "p1", "--json"]).1,
            json!({ "id": "p1", "kind": "terminal", "state": "idle" })
        );
        assert_eq!(get(&["send", "p1", "x", "--json"]).1["queued"], false);
        assert_eq!(get(&["new", "--shell", "--json"]).1["id"], "p1");
        let (code, v) = get(&["read", "nope", "--json"]);
        assert_eq!((code, &v["error"]["code"]), (3, &json!(3)));
        assert_eq!(get(&["read", "--json"]).0, EXIT_USAGE);
        // In a message it is text.
        let (_, out, _, _) = run_with(&["send", "p1", "--", "--json"]);
        assert_eq!(out, "");
    }

    #[test]
    fn wrong_options_are_refused_not_dropped() {
        for args in [
            &["send", "c1", "add", "--force"][..],
            &["send", "c1"],
            &["send", "c1", "x", "--no-enter"],
            &["read", "c1", "--lines", "3"],
            &["read", "p1", "--last", "3"],
            &["attach", "c1"],
        ] {
            assert_eq!(run_with(args).0, EXIT_USAGE, "{args:?}");
        }
    }

    /// With the setting off the host still lets commands in while a team's run is on.
    #[test]
    fn without_the_setting_only_the_coordinator_gets_through() {
        let off = || {
            let mut c = config();
            c.settings.cli_access = false;
            c
        };
        let answers: Window = |a| {
            assert_eq!(a["kind"], "team");
            Some(match a["key"] == "s3cret" && a["from"] == "c1" {
                true => json!({ "ok": true, "id": "t1" }),
                false => crate::chats::Refusal::Failed.reply("not yours"),
            })
        };
        for command in [
            &["list"][..],
            &["read", "p1"],
            &["send", "p1", "x"],
            &["stop"],
        ] {
            let (code, out, err, sent) = run_as(off, Some("s3cret"), answers, command);
            assert_eq!((code, out.as_str()), (EXIT_UNREACHABLE, ""));
            assert!(err.contains("access is off"));
            assert!(sent.iter().all(|f| f["t"] == "hello"), "{sent:?}");
        }
        let give = &["team", "give", "Builder", "go"];
        let (code, out, _, _) = run_as(off, Some("s3cret"), answers, give);
        assert_eq!((code, out.as_str()), (0, "t1"));
        let (code, _, err, _) = run_as(off, Some("guess"), answers, give);
        assert_eq!((code, err.as_str()), (EXIT_FAILED, "wraithgrid: not yours"));
        // Any other chat or terminal has no secret: nothing is even asked.
        let (code, _, err, sent) = run_as(off, None, answers, give);
        assert_eq!((code, sent.len()), (EXIT_FAILED, 0));
        assert!(err.contains("only in the chat of a running team's coordinator"));
    }

    #[test]
    fn no_host() {
        let deps = CliDeps {
            connect: Box::new(|| Err(std::io::Error::other("nope"))),
            read_token: Box::new(|| Ok("t".into())),
            read_config: Box::new(|| Some(config())),
            app_version: "x".into(),
            cwd: "/".into(),
            pane: None,
            team: None,
            out: Box::new(|_| {}),
            err: Box::new(|e| {
                assert!(e.contains("not running any agents"));
                assert!(
                    e.contains("Chats it can't reach until then: c1 \"Planner\""),
                    "{e}"
                );
            }),
            sleep: Box::new(|_| {}),
            tty: None,
        };
        assert_eq!(run_cli(&["list".into()], deps), EXIT_UNREACHABLE);
    }
}
