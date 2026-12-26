//! The only way out of the sandbox (ADR 0007, section 4): a plugin's request comes here as
//! JSON, is checked against what the user agreed to *as it is now*, and is answered. The app
//! makes the `Session`; a plugin never says who it is. What a reply holds is put together here
//! from `World`, which has no field for an account, a token or a settings folder.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::data::{self, now_ms, Storage};
use crate::files::{may_grant, No, Root};
use crate::manifest::{Event, Manifest, API};
use crate::net;
use crate::panel::{self, Node};
use crate::permission::{Grant, Permission};
use crate::text::{line, lines};

const REQUEST_MAX: usize = 256 * 1024;
const REQUESTS_A_SECOND: usize = 100;
const PANELS_A_SECOND: usize = 10;
const NOTICES_A_MINUTE: usize = 6;
const FETCHES_A_MINUTE: usize = 60;
const DRAFT_MAX: usize = 8 * 1024;
const MESSAGES_MAX: usize = 200;
const TITLE_MAX: usize = 200;
/// A draft or a link comes from a click on the plugin, and this soon after it.
const CLICK: Duration = Duration::from_secs(2);
/// Lines a plugin and its refused calls put in the log while it handles one message.
const LINES_MAX: usize = 50;

/// A project as a plugin may know it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// Its folder; None on another machine, whose files no plugin gets.
    pub dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chat {
    pub id: String,
    pub project: String,
    pub title: String,
    /// `idle`, `running` or `approval`.
    pub state: &'static str,
}

/// What the window shows, for the plugins: a copy the app keeps fresh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct World {
    pub app: String,
    pub language: String,
    pub dark: bool,
    pub projects: Vec<Project>,
    pub chats: Vec<Chat>,
    /// Places no plugin gets: account folders, the CLIs' own, our data, keys.
    pub never: Vec<PathBuf>,
    /// Folders in those whose own folders are fine: worktrees.
    pub open: Vec<PathBuf>,
}

impl World {
    /// Whether the user can let a plugin read this project's files.
    pub fn may_grant_files(&self, p: &Project) -> bool {
        (p.dir.as_deref()).is_some_and(|d| may_grant(d, &self.never, &self.open))
    }
}

/// One message of a chat.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Message {
    /// `user` or `assistant`.
    pub role: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Tool {
    pub name: String,
    pub what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// What a plugin tells the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Panel(Vec<Node>),
    Notify(String),
    /// `known`: its host was agreed to, so it opens without showing the address first.
    OpenLink {
        url: String,
        known: bool,
    },
    /// Text for the open chat's box; the window shows whose it is and never sends it.
    Draft(String),
    /// A click on it could not be done, in words for the user.
    Refused(String),
    /// What Settings shows of it changed: it started, stopped or was turned off.
    Changed,
}

/// The window, as the plugins' threads see it. Neither call may wait for the UI thread.
pub trait Desk: Send + Sync {
    /// The last messages of a chat, without the app's own lines (they name accounts).
    fn said(&self, chat: &str, last: usize) -> Vec<Message>;
    fn tell(&self, plugin: &str, out: Out);
}

/// Something that happened in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Happened {
    pub event: Event,
    /// The chat it is about; None for `project.changed`.
    pub chat: Option<String>,
    pub project: String,
    pub at: i64,
}

/// Counts what happened in the last `span`.
struct Rate {
    span: Duration,
    most: usize,
    seen: VecDeque<Instant>,
}

impl Rate {
    fn new(most: usize, span: Duration) -> Rate {
        Rate {
            span,
            most,
            seen: VecDeque::new(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        while self.seen.front().is_some_and(|t| now - *t >= self.span) {
            self.seen.pop_front();
        }
        let room = self.seen.len() < self.most;
        if room {
            self.seen.push_back(now);
        }
        room
    }
}

/// The refusals a plugin can tell apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// The user didn't agree to it, or took it back.
    Denied,
    /// This version doesn't know the request.
    Unsupported,
    Invalid,
    NotFound,
    TooOften,
    TooLarge,
    Failed,
}

impl Code {
    fn name(self) -> &'static str {
        match self {
            Code::Denied => "denied",
            Code::Unsupported => "unsupported",
            Code::Invalid => "invalid",
            Code::NotFound => "not_found",
            Code::TooOften => "too_often",
            Code::TooLarge => "too_large",
            Code::Failed => "failed",
        }
    }
}

type Reply = Result<Value, (Code, String)>;

fn no<T>(code: Code, why: impl Into<String>) -> Result<T, (Code, String)> {
    Err((code, why.into()))
}

/// One running plugin, as the app made it.
pub struct Session {
    pub id: String,
    pub manifest: Arc<Manifest>,
    /// `data/` of this plugin.
    pub dir: PathBuf,
    /// Makes this plugin's own names for chats and projects.
    pub salt: String,
    pub grant: Arc<RwLock<Grant>>,
    pub world: Arc<RwLock<World>>,
    pub desk: Arc<dyn Desk>,
    storage: Storage,
    clicked: Option<Instant>,
    /// One of each per click.
    drafted: bool,
    linked: bool,
    lines: Vec<String>,
    cut: bool,
    requests: Rate,
    panels: Rate,
    notices: Rate,
    fetches: Rate,
}

#[derive(Deserialize)]
struct Head {
    op: String,
}

fn args<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, (Code, String)> {
    serde_json::from_slice(bytes).or_else(|e| no(Code::Invalid, line(&e.to_string(), 200)))
}

/// Text as it is, anything else as base64.
fn body(bytes: Vec<u8>) -> (Value, &'static str) {
    match String::from_utf8(bytes) {
        Ok(s) => (s.into(), "utf8"),
        Err(e) => {
            let b = base64::engine::general_purpose::STANDARD.encode(e.as_bytes());
            (b.into(), "base64")
        }
    }
}

impl Session {
    pub fn new(
        manifest: Arc<Manifest>,
        dir: PathBuf,
        salt: String,
        grant: Arc<RwLock<Grant>>,
        world: Arc<RwLock<World>>,
        desk: Arc<dyn Desk>,
    ) -> Session {
        let minute = Duration::from_secs(60);
        let second = Duration::from_secs(1);
        Session {
            id: manifest.id.clone(),
            storage: Storage::open(&dir),
            manifest,
            dir,
            salt,
            grant,
            world,
            desk,
            clicked: None,
            drafted: false,
            linked: false,
            lines: vec![],
            cut: false,
            requests: Rate::new(REQUESTS_A_SECOND, second),
            panels: Rate::new(PANELS_A_SECOND, second),
            notices: Rate::new(NOTICES_A_MINUTE, minute),
            fetches: Rate::new(FETCHES_A_MINUTE, minute),
        }
    }

    /// The user clicked something of this plugin just now.
    pub fn click(&mut self, at: Instant) {
        (self.clicked, self.drafted, self.linked) = (Some(at), false, false);
    }

    fn click_is_fresh(&self) -> bool {
        self.clicked.is_some_and(|t| t.elapsed() <= CLICK)
    }

    /// After each message: what it stored and logged goes to disk, once.
    pub fn settle(&mut self) {
        if let Err(e) = self.storage.flush() {
            self.note(e);
        }
        data::log(&self.dir, &std::mem::take(&mut self.lines));
        self.cut = false;
    }

    pub fn note(&mut self, text: impl Into<String>) {
        if self.lines.len() < LINES_MAX {
            self.lines.push(text.into());
        } else if !std::mem::replace(&mut self.cut, true) {
            self.lines.push("(more lines were left out)".into());
        }
    }

    fn allows(&self, p: &Permission) -> bool {
        let g = self.grant.read().unwrap_or_else(PoisonError::into_inner);
        g.allows(p)
    }

    fn need(&self, p: Permission, name: &str) -> Result<(), (Code, String)> {
        if self.allows(&p) {
            return Ok(());
        }
        no(Code::Denied, format!("the user has not allowed {name}"))
    }

    /// This plugin's own name for a chat or project: two plugins can't compare theirs, and it
    /// says nothing about ours.
    pub fn alias(&self, kind: &str, id: &str) -> String {
        let mut h = Sha256::new();
        for part in [&self.salt, kind, id] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        h.finalize()[..10]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Answers a request: the reply as bytes, and how long it waited for the network.
    pub fn answer(&mut self, request: &[u8]) -> (Vec<u8>, Duration) {
        let mut waited = Duration::ZERO;
        let op = serde_json::from_slice::<Head>(request).map(|h| line(&h.op, 40));
        let reply = match &op {
            Ok(op) => self.call(op, request, &mut waited),
            Err(_) => no(Code::Invalid, "a request is an object with op"),
        };
        let v = match reply {
            Ok(v) => json!({ "ok": v }),
            Err((code, why)) => {
                if !matches!(code, Code::NotFound) {
                    let op = op.as_deref().unwrap_or("?");
                    self.note(format!("[{}] {op}: {why}", code.name()));
                }
                json!({ "error": { "code": code.name(), "message": why } })
            }
        };
        (v.to_string().into_bytes(), waited)
    }

    fn call(&mut self, op: &str, req: &[u8], waited: &mut Duration) -> Reply {
        if !self.requests.take() {
            return no(Code::TooOften, "more than 100 requests in a second");
        }
        if req.len() > REQUEST_MAX && op != "net.fetch" {
            return no(Code::TooLarge, "a request is 256 KB at most");
        }
        match op {
            "app.info" => {
                let w = self.world();
                Ok(json!({ "app": w.app, "api": format!("{}.{}", API.0, API.1),
                    "language": w.language, "dark": w.dark, "version": self.manifest.version }))
            }
            "time.now" => Ok(json!({ "ms": now_ms() })),
            "log" => {
                let a: Text = args(req)?;
                self.note(a.text);
                Ok(Value::Null)
            }
            "settings.get" => Ok(Value::Object(data::settings(&self.dir, &self.manifest))),
            "storage.get" => {
                let a: Key = args(req)?;
                Ok(self.storage.get(&a.key).into())
            }
            "storage.set" => {
                let a: KeyValue = args(req)?;
                (self.storage.set(&a.key, a.value.as_deref()))
                    .or_else(|e| no(Code::TooLarge, e))?;
                Ok(Value::Null)
            }
            "storage.keys" => Ok(self.storage.keys().collect::<Vec<_>>().into()),
            "panel.set" => self.panel(args(req)?),
            "notify" => {
                let a: Text = args(req)?;
                let text = line(&a.text, 200);
                if text.is_empty() {
                    return no(Code::Invalid, "there is nothing to say");
                }
                if !self.notices.take() {
                    return no(Code::TooOften, "more than 6 notices in a minute");
                }
                self.desk.tell(&self.id, Out::Notify(text));
                Ok(Value::Null)
            }
            "open_link" => self.open_link(args(req)?),
            "draft" => self.draft(args(req)?),
            "projects.list" => {
                let w = self.world();
                let g = self.grant();
                let all = w.projects.iter().filter(|p| g.in_project(&p.id));
                Ok(all
                    .map(|p| json!({ "id": self.alias("project", &p.id), "name": line(&p.name, TITLE_MAX) }))
                    .collect())
            }
            "chats.list" => {
                self.need(Permission::Chats, "reading chats")?;
                let (w, g) = (self.world(), self.grant());
                let mine = w.chats.iter().filter(|c| g.in_project(&c.project));
                Ok(mine
                    .map(|c| {
                        json!({ "id": self.alias("chat", &c.id), "title": line(&c.title, TITLE_MAX),
                            "project": self.alias("project", &c.project), "state": c.state })
                    })
                    .collect())
            }
            "chats.read" => self.chat(args(req)?),
            "files.list" | "files.read" => self.files(op, args(req)?),
            "net.fetch" => self.fetch(args(req)?, waited),
            _ => no(Code::Unsupported, "this version has no such request"),
        }
    }

    fn world(&self) -> World {
        let w = self.world.read().unwrap_or_else(PoisonError::into_inner);
        w.clone()
    }

    fn grant(&self) -> Grant {
        let g = self.grant.read().unwrap_or_else(PoisonError::into_inner);
        g.clone()
    }

    fn panel(&mut self, a: Body) -> Reply {
        if self.manifest.panel.is_none() {
            return no(Code::Invalid, "the manifest has no panel");
        }
        if !self.panels.take() {
            return no(Code::TooOften, "more than 10 panel updates in a second");
        }
        let nodes = panel::parse(&a.body).or_else(|e| no(Code::Invalid, e))?;
        self.desk.tell(&self.id, Out::Panel(nodes));
        Ok(Value::Null)
    }

    fn open_link(&mut self, a: Link) -> Reply {
        let url = url::Url::parse(&a.url).ok().filter(|u| {
            matches!(u.scheme(), "https" | "http")
                && u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.as_str().len() <= 2000
        });
        let Some(url) = url else {
            return no(Code::Invalid, "that is no web address");
        };
        if !self.click_is_fresh() || std::mem::replace(&mut self.linked, true) {
            return no(
                Code::Denied,
                "a link opens only right after a click, one per click",
            );
        }
        let known = net::host_of(url.as_str()).is_some_and(|h| self.allows(&Permission::Host(h)));
        let url = url.to_string();
        self.desk.tell(&self.id, Out::OpenLink { url, known });
        Ok(Value::Null)
    }

    fn draft(&mut self, a: Text) -> Reply {
        if a.text.len() > DRAFT_MAX {
            return no(Code::TooLarge, "a draft is 8 KB at most");
        }
        let text = lines(&a.text, DRAFT_MAX);
        if text.trim().is_empty() {
            return no(Code::Invalid, "there is no text");
        }
        if !self.click_is_fresh() || std::mem::replace(&mut self.drafted, true) {
            return no(
                Code::Denied,
                "a draft comes only right after a click, one per click",
            );
        }
        self.desk.tell(&self.id, Out::Draft(text));
        Ok(Value::Null)
    }

    fn chat(&mut self, a: ReadChat) -> Reply {
        self.need(Permission::Chats, "reading chats")?;
        let (w, g) = (self.world(), self.grant());
        let found = (w.chats.iter())
            .filter(|c| g.in_project(&c.project))
            .find(|c| self.alias("chat", &c.id) == a.chat);
        let Some(c) = found else {
            return no(Code::NotFound, "there is no such chat");
        };
        let mut all = self
            .desk
            .said(&c.id, a.last.unwrap_or(20).clamp(1, MESSAGES_MAX));
        // The newest are kept when it is too much for one reply.
        let mut size = 0;
        let fits = (all.iter().rev())
            .take_while(|m| {
                size += serde_json::to_string(m).map_or(0, |s| s.len());
                size <= REQUEST_MAX - 1024
            })
            .count();
        let more = fits < all.len();
        all.drain(..all.len() - fits);
        Ok(json!({ "messages": all, "more": more }))
    }

    fn files(&mut self, op: &str, a: ReadFile) -> Reply {
        self.need(Permission::Files, "reading files")?;
        let (w, g) = (self.world(), self.grant());
        let found = (w.projects.iter())
            .filter(|p| g.in_project(&p.id))
            .find(|p| self.alias("project", &p.id) == a.project);
        let dir = match found {
            // Its folder may be another one since the user agreed.
            Some(p) if w.may_grant_files(p) => p.dir.as_deref(),
            Some(_) => return no(Code::Denied, "this project's files can't be read"),
            None => None,
        };
        let Some(dir) = dir else {
            return no(Code::NotFound, "there is no such project");
        };
        let root = Root {
            dir,
            never: &w.never,
        };
        let said = |n: No| match n {
            No::Missing => (Code::NotFound, "there is no such file".to_string()),
            No::TooLarge => (Code::TooLarge, "the file is larger than 1 MB".to_string()),
        };
        if op == "files.list" {
            let (names, more) = root.list(&a.path).map_err(said)?;
            let names: Vec<Value> = (names.iter())
                .map(|n| json!({ "name": n.name, "folder": n.dir }))
                .collect();
            return Ok(json!({ "entries": names, "more": more }));
        }
        let (text, encoding) = body(root.read(&a.path).map_err(said)?);
        Ok(json!({ "body": text, "encoding": encoding }))
    }

    fn fetch(&mut self, a: net::Request, waited: &mut Duration) -> Reply {
        let Some(host) = net::host_of(&a.url) else {
            return no(Code::Invalid, "only https addresses of a public host work");
        };
        self.need(Permission::Host(host.clone()), &host)?;
        if !self.fetches.take() {
            return no(Code::TooOften, "more than 60 network requests in a minute");
        }
        let start = Instant::now();
        let got = net::fetch(&a);
        *waited += start.elapsed();
        let r = got.or_else(|e| no(Code::Failed, e))?;
        let (text, encoding) = body(r.body);
        Ok(json!({ "status": r.status, "headers": r.headers, "body": text, "encoding": encoding }))
    }

    /// An event as this plugin hears it: which chat, what and when. Title, project and the
    /// answer's text only with `chats.read`, and only of the projects chosen for it.
    pub fn event(&self, h: &Happened) -> Value {
        let mut out = json!({ "type": "event", "event": h.event.name(), "time": h.at });
        if let Some(c) = &h.chat {
            out["chat"] = self.alias("chat", c).into();
        }
        let g = self.grant();
        if !g.allows(&Permission::Chats) || !g.in_project(&h.project) {
            return out;
        }
        let w = self.world();
        if let Some(p) = w.projects.iter().find(|p| p.id == h.project) {
            out["project"] =
                json!({ "id": self.alias("project", &p.id), "name": line(&p.name, TITLE_MAX) });
        }
        let Some(id) = &h.chat else {
            return out;
        };
        if let Some(c) = w.chats.iter().find(|c| &c.id == id) {
            out["title"] = line(&c.title, TITLE_MAX).into();
        }
        if h.event == Event::TurnFinished {
            let last = self.desk.said(id, 1).pop();
            if let Some(m) = last.filter(|m| m.role == "assistant") {
                out["text"] = lines(&m.text, 4000).into();
            }
        }
        out
    }
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

#[derive(Deserialize)]
struct Link {
    url: String,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
struct KeyValue {
    key: String,
    /// Null deletes it.
    value: Option<String>,
}

#[derive(Deserialize)]
struct Body {
    body: Value,
}

#[derive(Deserialize)]
struct ReadChat {
    chat: String,
    last: Option<usize>,
}

#[derive(Deserialize)]
struct ReadFile {
    project: String,
    #[serde(default)]
    path: String,
}
