//! What a paired web app and this desktop say inside the relay's sealed frames (v1; port of
//! src/shared/relay/messages.ts; spec: wraithgrid-protocol docs/RELAY-APP.md). Every sealed
//! frame is one envelope `{"v":1,"n":…,"m":…}`; `n` only ever grows per direction, so the server
//! can't replay or reorder frames (a stale or repeated one is dropped).
//!
//! Parsing follows the zod schemas: unknown keys are ignored, `.optional()` fields refuse null,
//! `.nullable()` ones must be there, string limits count code points (zod 4.6 does, not UTF-16
//! units), `.trim()` fields come back trimmed (JS's whitespace set), and integers are JS safe
//! integers (`1.0` counts). Use [`parse`] (or [`decode`]), not serde alone: serde does the shapes,
//! [`Schema::check`] the limits and refinements. ts_vectors.rs checks this against zod itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto::{self, Channel, CryptoError};
use crate::js;

pub const RELAY_APP_VERSION: i64 = 1;

pub const ID_MAX: usize = 200;
/// A request's own id, echoed in its `ack`.
pub const REQ_MAX: usize = 64;
pub const TEXT_MAX: usize = 20_000;
pub const MESSAGE_MAX: usize = 20_000;
/// A tool's details (command, each side of a diff) past this are cut.
pub const PREVIEW_MAX: usize = 6_000;
/// Base64 characters of an image per `chat.image` frame.
pub const IMAGE_CHUNK: usize = 45_000;
/// Frames one image may take (about 6.7 MB of base64).
pub const IMAGE_PARTS_MAX: i64 = 150;
/// Images one message may carry (the desktop's own limit).
pub const IMAGES_MAX: usize = 4;
pub const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// Frames one thumbnail may take (`chat.thumb`, IMAGE_CHUNK characters each).
pub const THUMB_PARTS_MAX: i64 = 24;

/// What a paired desktop can do beyond 2.5.0, in `state.features`; the web app offers a control
/// only when its desktop lists it. `approve` is listed only while that is turned on here.
pub const RELAY_FEATURES: [&str; 9] = [
    "icons",
    "commands",
    "answer",
    "settings",
    "images",
    "preview",
    "thumbs",
    "background",
    "approve",
];

/// A tool approval older than this (since it was asked, `WireItem.approve.at`) is answered at the
/// desktop only.
pub const APPROVE_MAX_AGE_MS: i64 = 60 * 60 * 1000;
/// Frames older than this are refused even with a growing `n` (a replay after a restart).
pub const MAX_AGE_MS: i64 = 10 * 60 * 1000;
/// `ms` of a background task: at most 30 days.
pub const TASK_MS_MAX: i64 = 30 * 24 * 3_600_000;

/// `THUMB_URL`: a base64 data URL of an image kind,
/// `/^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+={0,2}$/`.
pub fn is_thumb_url(url: &str) -> bool {
    ["png", "jpeg", "gif", "webp"].iter().any(|kind| {
        url.strip_prefix("data:image/")
            .and_then(|r| r.strip_prefix(kind))
            .and_then(|r| r.strip_prefix(";base64,"))
            .is_some_and(|b64| js::is_b64(b64, 1))
    })
}

// ---- checks -----------------------------------------------------------------------------------

/// The limits and refinements zod checks beyond the shape (and its `.trim()` transforms).
pub trait Schema: Sized {
    /// Trims what zod trims, then checks the limits; false: zod would refuse it.
    fn check(&mut self) -> bool;
}

/// `T.safeParse(value)`: the shape by serde, then [`Schema::check`].
pub fn parse<T: Schema + for<'de> Deserialize<'de>>(value: Value) -> Option<T> {
    let mut v: T = serde_json::from_value(value).ok()?;
    v.check().then_some(v)
}

pub(crate) fn max(s: &str, n: usize) -> bool {
    s.chars().count() <= n
}
pub(crate) fn between(s: &str, lo: usize, hi: usize) -> bool {
    (lo..=hi).contains(&s.chars().count())
}
fn id(s: &str) -> bool {
    between(s, 1, ID_MAX)
}
fn req(s: &str) -> bool {
    between(s, 1, REQ_MAX)
}
/// `/^[A-Za-z0-9_-]{43}$/`: a 32-byte key, base64url.
pub fn is_key(s: &str) -> bool {
    s.len() == 43 && js::is_b64u(s)
}
pub(crate) fn opt<T>(v: &Option<T>, f: impl FnOnce(&T) -> bool) -> bool {
    v.as_ref().is_none_or(f)
}
pub(crate) fn all<T>(v: &[T], n: usize, f: impl FnMut(&T) -> bool) -> bool {
    v.len() <= n && v.iter().all(f)
}
pub(crate) fn all_mut<T>(v: &mut [T], n: usize, f: impl FnMut(&mut T) -> bool) -> bool {
    v.len() <= n && v.iter_mut().all(f)
}
/// `z.string().trim()`: trims in place.
pub(crate) fn trim(s: &mut String) {
    let t = js::trim(s);
    if t.len() != s.len() {
        *s = t.to_owned();
    }
}

// ---- items, chats, projects ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TodoStatus {
    Pending,
    Active,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTodo {
    pub text: String,
    pub status: TodoStatus,
}

/// What a tool call ran, for its details on the web (the desktop's ToolPreview, capped). 2.5.3+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WirePreview {
    Code {
        text: String,
    },
    Diff {
        path: String,
        before: String,
        after: String,
    },
    Todos {
        items: Vec<WireTodo>,
    },
}

impl Schema for WirePreview {
    fn check(&mut self) -> bool {
        match self {
            WirePreview::Code { text } => max(text, PREVIEW_MAX),
            WirePreview::Diff {
                path,
                before,
                after,
            } => max(path, 1000) && max(before, PREVIEW_MAX) && max(after, PREVIEW_MAX),
            WirePreview::Todos { items } => all(items, 100, |t| max(&t.text, 500)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Shell,
    Agent,
    Other,
}

/// Work the agent left running after its turn: a command, an agent. 2.5.4+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTask {
    pub id: String,
    pub kind: TaskKind,
    pub label: String,
    /// How long it had been running when sent (ms); the web counts on from there.
    #[serde(deserialize_with = "js::int")]
    pub ms: i64,
}

impl Schema for WireTask {
    fn check(&mut self) -> bool {
        id(&self.id) && max(&self.label, 300) && (0..=TASK_MS_MAX).contains(&self.ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireOption {
    pub label: String,
    pub description: String,
}

/// One of claude's AskUserQuestion questions, waiting for `chat.answer`. 2.5.3+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireQuestion {
    pub question: String,
    pub header: String,
    pub multi_select: bool,
    pub options: Vec<WireOption>,
}

impl Schema for WireQuestion {
    fn check(&mut self) -> bool {
        max(&self.question, 1000)
            && max(&self.header, 100)
            && all(&self.options, 12, |o| {
                max(&o.label, 300) && max(&o.description, 1000)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    User,
    Assistant,
    Thinking,
    Tool,
    Notice,
    Turn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolState {
    Running,
    Done,
    Error,
    Approval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    Info,
    Error,
    Divider,
}

/// A tool approval's answer: run it once, run it and remember (as the agent suggests), or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalDecision {
    Allow,
    Always,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTool {
    pub name: String,
    pub subtitle: String,
    pub state: ToolState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireAsk {
    pub id: String,
    pub questions: Vec<WireQuestion>,
}

/// A tool call waiting for approval that a browser may answer (`chat.approve`, feature `approve`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireApprove {
    pub id: String,
    /// When it was asked (the desktop's clock, ms).
    #[serde(deserialize_with = "js::int")]
    pub at: i64,
    /// Always allow is offered.
    pub can_always: bool,
}

/// How a tool call's approval was answered, and where: `on` a browser's name, None the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireAnswered {
    pub decision: ApprovalDecision,
    #[serde(deserialize_with = "js::nullable")]
    pub on: Option<String>,
}

/// One chat item as the web shows it (the desktop's ChatItem, flattened).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireItem {
    pub id: String,
    pub kind: ItemKind,
    /// Notices only (fields are in the order the TS writes them, so the JSON is byte-identical).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub level: Option<NoticeLevel>,
    pub text: String,
    /// The text was cut to fit (the start is kept for messages, the end for tool output).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub cut: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub tool: Option<WireTool>,
    /// A tool call's details: its command, diff or task list (2.5.3+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub preview: Option<WirePreview>,
    /// claude asks (AskUserQuestion) and waits: answered with `chat.answer {ask: id}` (2.5.3+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub ask: Option<WireAsk>,
    /// A user message's attached images, counted (2.5.3+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some_int"
    )]
    pub images: Option<i64>,
    /// Thumbnails the desktop has of them, sent on `chat.thumbs` (2.5.4+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some_int"
    )]
    pub thumbs: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub approve: Option<WireApprove>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub answered: Option<WireAnswered>,
}

impl WireItem {
    /// An item with only the required fields.
    pub fn new(id: impl Into<String>, kind: ItemKind, text: impl Into<String>) -> Self {
        WireItem {
            id: id.into(),
            kind,
            text: text.into(),
            cut: None,
            tool: None,
            level: None,
            preview: None,
            ask: None,
            images: None,
            thumbs: None,
            approve: None,
            answered: None,
        }
    }
}

impl Schema for WireItem {
    fn check(&mut self) -> bool {
        id(&self.id)
            && max(&self.text, TEXT_MAX)
            && opt(&self.tool, |t| max(&t.name, 200) && max(&t.subtitle, 500))
            && self.preview.as_mut().is_none_or(Schema::check)
            && self.ask.as_mut().is_none_or(|a| {
                id(&a.id)
                    && (1..=8).contains(&a.questions.len())
                    && a.questions.iter_mut().all(Schema::check)
            })
            && opt(&self.images, |n| (0..=20).contains(n))
            && opt(&self.thumbs, |n| (0..=20).contains(n))
            && opt(&self.approve, |a| id(&a.id) && a.at > 0)
            && opt(&self.answered, |a| opt(&a.on, |on| max(on, 64)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireModel {
    pub value: String,
    pub label: String,
    pub description: String,
    pub efforts: Vec<String>,
}

/// A chat's model, effort and permission mode, and what the web may switch them to (2.5.3+).
/// `modes` never has Full access or Auto: those are switched on at the computer only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSettings {
    /// None: the account's default.
    #[serde(deserialize_with = "js::nullable")]
    pub model: Option<String>,
    pub models: Vec<WireModel>,
    /// None: the CLI's default.
    #[serde(deserialize_with = "js::nullable")]
    pub effort: Option<String>,
    pub mode: String,
    pub modes: Vec<String>,
}

impl Schema for WireSettings {
    fn check(&mut self) -> bool {
        opt(&self.model, |m| max(m, 100))
            && all(&self.models, 40, |m| {
                max(&m.value, 100)
                    && max(&m.label, 100)
                    && max(&m.description, 300)
                    && all(&m.efforts, 10, |e| max(e, 20))
            })
            && opt(&self.effort, |e| max(e, 20))
            && max(&self.mode, 40)
            && all(&self.modes, 10, |m| max(m, 40))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireChat {
    pub pane_id: String,
    pub title: String,
    /// The agent CLI: claude, codex, gemini…
    pub cli: String,
    pub account: String,
    pub busy: bool,
    /// A tool call waits for approval on the desktop.
    pub waiting: bool,
    #[serde(
        serialize_with = "js::ser_number",
        deserialize_with = "js::nullable_number"
    )]
    pub active_at: Option<f64>,
    /// Not busy, but work it started is still running. 2.5.4+
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub background: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireProject {
    pub id: String,
    pub name: String,
    /// The project's folder on the desktop (`~/…` for the home folder); None when it has none.
    #[serde(deserialize_with = "js::nullable")]
    pub folder: Option<String>,
    /// A new chat can start here (the project has a folder and an account to use).
    pub can_chat: bool,
    /// Its icon, `<set>:<name>`; left out for the plain folder. 2.5.2+
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub icon: Option<String>,
    pub chats: Vec<WireChat>,
}

impl Schema for WireProject {
    fn check(&mut self) -> bool {
        id(&self.id)
            && max(&self.name, 100)
            && opt(&self.folder, |f| max(f, 4096))
            && all(&self.chats, 200, |c| {
                id(&c.pane_id) && max(&c.title, 200) && max(&c.cli, 40) && max(&c.account, 100)
            })
            && opt(&self.icon, |i| max(i, 64))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sigil {
    #[serde(rename = "/")]
    Slash,
    #[serde(rename = "$")]
    Dollar,
}

/// A slash command or skill the chat's CLI offers, for the web's `/` menu. 2.5.2+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCommand {
    pub name: String,
    pub description: String,
    /// What goes after the name, e.g. `<topic>`; '' when it takes nothing.
    pub hint: String,
    /// `$` for a skill named in the text (codex) rather than run as `/name`.
    pub sigil: Sigil,
    /// Part of the CLI itself, not a plugin, skill or the user's own file.
    pub builtin: bool,
}

impl Schema for WireCommand {
    fn check(&mut self) -> bool {
        between(&self.name, 1, 100) && max(&self.description, 300) && max(&self.hint, 100)
    }
}

// ---- web → desktop ---------------------------------------------------------------------------

/// The first message on a new pairing (protocol `PairingConfirm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairConfirm {
    pub code: String,
    pub phone_key: String,
    /// Trimmed, 1–64.
    pub phone_name: String,
}

/// `sync`: send `state` now (and whenever it changes while connected).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncState {}

/// `chat.open`, `chat.close` (web → desktop) and `chat.gone` (desktop → web).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneRef {
    pub pane_id: String,
}

/// `chat.send`: `images` are uploads sent before as `chat.image` (2.5.3+); then `text` may be
/// empty, else it may not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSend {
    pub req: String,
    pub pane_id: String,
    /// Trimmed.
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub images: Option<Vec<String>>,
}

/// `chat.new`: a chat in a project with the project's account; `text` is its first message
/// (may be empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatNew {
    pub req: String,
    pub ws_id: String,
    /// Trimmed.
    pub text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub images: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStop {
    pub req: String,
    pub pane_id: String,
}

/// One frame of an image for a later `chat.send`/`chat.new` (`upload` names it). 2.5.3+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatImage {
    pub upload: String,
    #[serde(deserialize_with = "js::int")]
    pub part: i64,
    #[serde(deserialize_with = "js::int")]
    pub parts: i64,
    /// One of IMAGE_TYPES.
    pub media_type: String,
    /// Base64, at most IMAGE_CHUNK characters.
    pub data: String,
}

/// A `z.record` of strings, in the order sent (a repeated key keeps its place, last value wins,
/// as JSON.parse does).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StrMap(pub Vec<(String, String)>);

/// Claude's questions answered by question text (several picks joined with ", ").
pub type Answers = StrMap;

impl Serialize for StrMap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for StrMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = StrMap;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object of strings")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<StrMap, A::Error> {
                let mut out: Vec<(String, String)> = Vec::new();
                while let Some((k, v)) = a.next_entry::<String, String>()? {
                    // JSON.parse: a repeated key keeps its place and takes the last value.
                    match out.iter_mut().find(|(q, _)| *q == k) {
                        Some(e) => e.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(StrMap(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// Answers claude's questions (`WireItem.ask`); `skip`: no answer. Exactly one of the two. 2.5.3+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAnswer {
    pub req: String,
    pub pane_id: String,
    pub ask: String,
    /// 1–8 answers; values trimmed, 1–2000.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub answers: Option<Answers>,
    /// Only ever `true` when there.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub skip: Option<bool>,
}

/// Switches the chat's model (Some(None): default), effort (Some(None): default) or mode: exactly
/// one of the three. 2.5.3+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSet {
    pub req: String,
    pub pane_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::tristate"
    )]
    pub model: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::tristate"
    )]
    pub effort: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub mode: Option<String>,
}

/// Send this open chat's user message's thumbnails as `chat.thumb` frames. 2.5.4+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatThumbs {
    pub pane_id: String,
    pub item: String,
}

/// Answers a tool approval (`WireItem.approve`, feature `approve`): `approval` and `at` as sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatApprove {
    pub req: String,
    pub pane_id: String,
    pub approval: String,
    #[serde(deserialize_with = "js::int")]
    pub at: i64,
    pub decision: ApprovalDecision,
}

/// From the web app to the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ToDesktop {
    #[serde(rename = "pair.confirm")]
    PairConfirm(PairConfirm),
    #[serde(rename = "sync")]
    Sync(SyncState),
    #[serde(rename = "chat.open")]
    ChatOpen(PaneRef),
    #[serde(rename = "chat.close")]
    ChatClose(PaneRef),
    #[serde(rename = "chat.send")]
    ChatSend(ChatSend),
    #[serde(rename = "chat.new")]
    ChatNew(ChatNew),
    #[serde(rename = "chat.stop")]
    ChatStop(ChatStop),
    #[serde(rename = "chat.image")]
    ChatImage(ChatImage),
    #[serde(rename = "chat.answer")]
    ChatAnswer(ChatAnswer),
    #[serde(rename = "chat.set")]
    ChatSet(ChatSet),
    #[serde(rename = "chat.thumbs")]
    ChatThumbs(ChatThumbs),
    #[serde(rename = "chat.approve")]
    ChatApprove(ChatApprove),
}

impl Schema for ToDesktop {
    fn check(&mut self) -> bool {
        match self {
            ToDesktop::PairConfirm(m) => {
                trim(&mut m.phone_name);
                is_key(&m.code) && is_key(&m.phone_key) && between(&m.phone_name, 1, 64)
            }
            ToDesktop::Sync(_) => true,
            ToDesktop::ChatOpen(m) | ToDesktop::ChatClose(m) => id(&m.pane_id),
            ToDesktop::ChatSend(m) => {
                trim(&mut m.text);
                req(&m.req)
                    && id(&m.pane_id)
                    && max(&m.text, MESSAGE_MAX)
                    && opt(&m.images, |i| all(i, IMAGES_MAX, |u| req(u)))
                    && (!m.text.is_empty() || m.images.as_ref().is_some_and(|i| !i.is_empty()))
            }
            ToDesktop::ChatNew(m) => {
                trim(&mut m.text);
                req(&m.req)
                    && id(&m.ws_id)
                    && max(&m.text, MESSAGE_MAX)
                    && opt(&m.images, |i| all(i, IMAGES_MAX, |u| req(u)))
            }
            ToDesktop::ChatStop(m) => req(&m.req) && id(&m.pane_id),
            ToDesktop::ChatImage(m) => {
                req(&m.upload)
                    && (0..IMAGE_PARTS_MAX).contains(&m.part)
                    && (1..=IMAGE_PARTS_MAX).contains(&m.parts)
                    && IMAGE_TYPES.contains(&m.media_type.as_str())
                    && max(&m.data, IMAGE_CHUNK)
                    && js::is_b64(&m.data, 0)
            }
            ToDesktop::ChatAnswer(m) => {
                let answers_ok = m.answers.as_mut().is_none_or(|a| {
                    all_mut(&mut a.0, usize::MAX, |(q, v)| {
                        trim(v);
                        max(q, 1000) && between(v, 1, 2000)
                    })
                });
                let one = match m.skip {
                    Some(true) => m.answers.is_none(),
                    Some(false) => false,
                    None => m
                        .answers
                        .as_ref()
                        .is_some_and(|a| (1..=8).contains(&a.0.len())),
                };
                req(&m.req) && id(&m.pane_id) && id(&m.ask) && answers_ok && one
            }
            ToDesktop::ChatSet(m) => {
                req(&m.req)
                    && id(&m.pane_id)
                    && opt(&m.model, |v| opt(v, |s| max(s, 100)))
                    && opt(&m.effort, |v| opt(v, |s| max(s, 20)))
                    && opt(&m.mode, |s| max(s, 40))
                    && [m.model.is_some(), m.effort.is_some(), m.mode.is_some()]
                        .iter()
                        .filter(|&&b| b)
                        .count()
                        == 1
            }
            ToDesktop::ChatThumbs(m) => id(&m.pane_id) && id(&m.item),
            ToDesktop::ChatApprove(m) => {
                req(&m.req) && id(&m.pane_id) && id(&m.approval) && m.at > 0
            }
        }
    }
}

// ---- desktop → web ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub device: String,
    pub projects: Vec<WireProject>,
    /// Some chats were left out to fit one frame.
    pub more: bool,
    /// What this desktop can do beyond 2.5.0 (RELAY_FEATURES; unknown ones are ignored).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub features: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSnapshot {
    pub pane_id: String,
    pub items: Vec<WireItem>,
    pub busy: bool,
    /// Older items were left out.
    pub more: bool,
    /// The CLI's commands, once it has said (2.5.2+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub commands: Option<Vec<WireCommand>>,
    /// Model, effort and mode, and what the web may pick (2.5.3+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub settings: Option<WireSettings>,
    /// Work still running after its turn, the whole list (2.5.4+).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub background: Option<Vec<WireTask>>,
}

/// Items new or changed since the last snapshot/update, by `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatUpdate {
    pub pane_id: String,
    pub items: Vec<WireItem>,
    pub busy: bool,
    /// Sent when the CLI's commands changed since the snapshot or the last update.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub commands: Option<Vec<WireCommand>>,
    /// Sent when the settings (or what may be picked) changed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub settings: Option<WireSettings>,
    /// Sent when the background work changed: the whole list, [] when it all ended.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub background: Option<Vec<WireTask>>,
}

impl ChatUpdate {
    pub fn new(pane_id: impl Into<String>, items: Vec<WireItem>, busy: bool) -> Self {
        ChatUpdate {
            pane_id: pane_id.into(),
            items,
            busy,
            commands: None,
            settings: None,
            background: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ack {
    pub req: String,
    pub ok: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub error: Option<String>,
    /// `chat.new`: the chat it made.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub pane_id: Option<String>,
}

/// One frame of a user message's thumbnail `index`: its data URL, cut in IMAGE_CHUNK pieces.
/// Joined, the parts must match THUMB_URL. 2.5.4+
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatThumb {
    pub pane_id: String,
    pub item: String,
    #[serde(deserialize_with = "js::int")]
    pub index: i64,
    #[serde(deserialize_with = "js::int")]
    pub part: i64,
    #[serde(deserialize_with = "js::int")]
    pub parts: i64,
    pub data: String,
}

/// From the desktop to the web app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ToWeb {
    #[serde(rename = "state")]
    State(State),
    #[serde(rename = "chat.snapshot")]
    ChatSnapshot(ChatSnapshot),
    #[serde(rename = "chat.update")]
    ChatUpdate(ChatUpdate),
    #[serde(rename = "ack")]
    Ack(Ack),
    /// The chat is gone (closed or deleted on the desktop).
    #[serde(rename = "chat.gone")]
    ChatGone(PaneRef),
    #[serde(rename = "chat.thumb")]
    ChatThumb(ChatThumb),
}

fn extras_ok(
    commands: &mut Option<Vec<WireCommand>>,
    settings: &mut Option<WireSettings>,
    background: &mut Option<Vec<WireTask>>,
) -> bool {
    commands
        .as_mut()
        .is_none_or(|c| all_mut(c, 200, Schema::check))
        && settings.as_mut().is_none_or(Schema::check)
        && background
            .as_mut()
            .is_none_or(|b| all_mut(b, 20, Schema::check))
}

impl Schema for ToWeb {
    fn check(&mut self) -> bool {
        match self {
            ToWeb::State(m) => {
                max(&m.device, 100)
                    && all_mut(&mut m.projects, 100, Schema::check)
                    && opt(&m.features, |f| all(f, 40, |s| max(s, 40)))
            }
            ToWeb::ChatSnapshot(m) => {
                id(&m.pane_id)
                    && all_mut(&mut m.items, 500, Schema::check)
                    && extras_ok(&mut m.commands, &mut m.settings, &mut m.background)
            }
            ToWeb::ChatUpdate(m) => {
                id(&m.pane_id)
                    && all_mut(&mut m.items, 500, Schema::check)
                    && extras_ok(&mut m.commands, &mut m.settings, &mut m.background)
            }
            ToWeb::Ack(m) => {
                req(&m.req) && opt(&m.error, |e| max(e, 500)) && opt(&m.pane_id, |p| id(p))
            }
            ToWeb::ChatGone(m) => id(&m.pane_id),
            ToWeb::ChatThumb(m) => {
                id(&m.pane_id)
                    && id(&m.item)
                    && (0..=19).contains(&m.index)
                    && (0..THUMB_PARTS_MAX).contains(&m.part)
                    && (1..=THUMB_PARTS_MAX).contains(&m.parts)
                    && between(&m.data, 1, IMAGE_CHUNK)
                    && m.part < m.parts
            }
        }
    }
}

// ---- the envelope ------------------------------------------------------------------------------

/// Milliseconds since 1970 (`Date.now()`).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// One direction's counter: `next()` for sending, `accept(n)` for receiving. `last` is what to
/// keep across restarts for the sending side (relay.json's `out`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counter {
    pub last: i64,
}

impl Counter {
    pub fn new(last: i64) -> Self {
        Counter { last }
    }

    /// Microseconds since 1970, or last + 1.
    pub fn next(&mut self, now_ms: i64) -> i64 {
        self.last = (now_ms * 1000).max(self.last + 1);
        self.last
    }

    /// Takes `n` only if above the last one and not older than MAX_AGE_MS.
    pub fn accept(&mut self, n: i64, now_ms: i64) -> bool {
        if n <= self.last || n < (now_ms - MAX_AGE_MS) * 1000 {
            return false;
        }
        self.last = n;
        true
    }
}

#[derive(Serialize)]
struct EnvelopeOut<'a, T> {
    v: i64,
    n: i64,
    m: &'a T,
}

#[derive(Deserialize)]
struct EnvelopeIn {
    #[serde(deserialize_with = "js::int")]
    v: i64,
    #[serde(deserialize_with = "js::int")]
    n: i64,
    #[serde(default)]
    m: Value,
}

/// Seals one message for the other end (`ToWeb` from the desktop, `ToDesktop` from the web).
pub fn encode<T: Serialize>(
    ch: &Channel,
    out: &mut Counter,
    message: &T,
    now_ms: i64,
) -> Result<String, CryptoError> {
    crypto::seal(&ch.send, &ch.pairing_id, &envelope(out, message, now_ms))
}

/// The plaintext `encode` seals: `{"v":1,"n":…,"m":…}`.
pub fn envelope<T: Serialize>(out: &mut Counter, message: &T, now_ms: i64) -> String {
    let n = out.next(now_ms);
    serde_json::to_string(&EnvelopeOut {
        v: RELAY_APP_VERSION,
        n,
        m: message,
    })
    .unwrap_or_default()
}

/// Opens and checks one sealed frame: None when it doesn't open, isn't v1, is stale or repeated,
/// or isn't a message `T` knows. A valid envelope moves the counter on even when `m` is refused,
/// as in the TS.
pub fn decode<T: Schema + for<'de> Deserialize<'de>>(
    ch: &Channel,
    incoming: &mut Counter,
    sealed: &str,
    now_ms: i64,
) -> Option<T> {
    let text = crypto::open(&ch.receive, &ch.pairing_id, sealed)?;
    let env: EnvelopeIn = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())?;
    if env.v != RELAY_APP_VERSION || env.n <= 0 || !incoming.accept(env.n, now_ms) {
        return None;
    }
    parse(env.m)
}

// ---- pairing link ------------------------------------------------------------------------------

/// A pairing link: what the desktop gives the browser. The part after `#` never reaches a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingLink {
    #[serde(deserialize_with = "js::int")]
    pub v: i64,
    /// A URL (`z.url()`).
    pub server: String,
    /// `/^pair_[A-Za-z0-9_-]{1,64}$/`
    pub pairing_id: String,
    pub code: String,
    pub desktop_key: String,
    /// 1–100.
    pub device_name: String,
}

/// `z.url()`: the trimmed text parses as a WHATWG URL; tabs and newlines are dropped from it.
fn url_ok(s: &mut String) -> bool {
    let t = js::trim(s);
    if url::Url::parse(t).is_err() {
        return false;
    }
    *s = t
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    true
}

impl Schema for PairingLink {
    fn check(&mut self) -> bool {
        let pid = self
            .pairing_id
            .strip_prefix("pair_")
            .is_some_and(|rest| (1..=64).contains(&rest.len()) && js::is_b64u(rest));
        self.v == 1
            && url_ok(&mut self.server)
            && pid
            && is_key(&self.code)
            && is_key(&self.desktop_key)
            && between(&self.device_name, 1, 100)
    }
}

/// `<app url>/pair#<base64url(JSON link)>`.
pub fn pairing_link_url(app_url: &str, link: &PairingLink) -> String {
    let json = serde_json::to_vec(link).unwrap_or_default();
    format!("{}/pair#{}", app_url.trim_end_matches('/'), js::b64u(&json))
}

/// The pairing in a link's `#…` part (or the whole link), or None.
pub fn parse_pairing_link(text: &str) -> Option<PairingLink> {
    let hash = text.split_once('#').map_or(text, |(_, h)| h);
    let hash = js::trim(hash);
    if !(1..=4000).contains(&hash.len()) || !js::is_b64u(hash) {
        return None;
    }
    let bytes = js::from_b64u(hash)?;
    // new TextDecoder(): not fatal, drops a BOM.
    let text = String::from_utf8_lossy(&bytes);
    parse(serde_json::from_str(js::strip_bom(&text)).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::tests::{desktop, web, D_P, P_P};
    use serde_json::json;

    fn to_desktop(v: Value) -> Option<ToDesktop> {
        parse(v)
    }
    fn ok(v: Value) -> bool {
        to_desktop(v).is_some()
    }

    #[test]
    fn carries_a_message_once_in_order_and_drops_repeats_stale_and_unknown() {
        let (d, p) = (desktop(), web());
        let now = now_ms();
        let mut out = Counter::default();
        let mut inc = Counter::default();
        let one = encode(&p, &mut out, &ToDesktop::Sync(SyncState {}), now).unwrap();
        let open = ToDesktop::ChatOpen(PaneRef {
            pane_id: "p1".into(),
        });
        let two = encode(&p, &mut out, &open, now).unwrap();
        assert_eq!(
            decode::<ToDesktop>(&d, &mut inc, &one, now),
            Some(ToDesktop::Sync(SyncState {}))
        );
        assert_eq!(decode::<ToDesktop>(&d, &mut inc, &two, now), Some(open));
        // Replayed or reordered by the server: dropped.
        assert_eq!(decode::<ToDesktop>(&d, &mut inc, &two, now), None);
        assert_eq!(decode::<ToDesktop>(&d, &mut inc, &one, now), None);
        // Valid crypto, but not a message the desktop takes.
        let gone = ToWeb::ChatGone(PaneRef {
            pane_id: "x".into(),
        });
        let bad = encode(&d, &mut Counter::default(), &gone, now).unwrap();
        assert_eq!(
            decode::<ToDesktop>(&p, &mut Counter::default(), &bad, now),
            None
        );
        assert_eq!(
            decode::<ToWeb>(&p, &mut Counter::default(), &bad, now),
            Some(gone)
        );
    }

    #[test]
    fn counts_up_within_one_millisecond_and_refuses_old_frames() {
        let mut c = Counter::default();
        let a = c.next(1000);
        assert_eq!(c.next(1000), a + 1);
        let mut r = Counter::default();
        let now = 10 * MAX_AGE_MS;
        assert!(!r.accept((now - MAX_AGE_MS - 1) * 1000, now));
        assert!(r.accept(now * 1000, now));
    }

    #[test]
    fn envelope_is_what_json_stringify_writes() {
        let mut c = Counter::new(5);
        let env = envelope(
            &mut c,
            &ToDesktop::ChatOpen(PaneRef {
                pane_id: "p1".into(),
            }),
            0,
        );
        assert_eq!(
            env,
            r#"{"v":1,"n":6,"m":{"kind":"chat.open","paneId":"p1"}}"#
        );
    }

    #[test]
    fn decode_needs_v1_and_a_positive_safe_n() {
        let (d, p) = (desktop(), web());
        let now = now_ms();
        let n = now * 1000;
        let try_text = |text: String| {
            let sealed = crypto::seal(&p.send, &p.pairing_id, &text).unwrap();
            decode::<ToDesktop>(&d, &mut Counter::default(), &sealed, now)
        };
        assert!(try_text(format!(r#"{{"v":1,"n":{n},"m":{{"kind":"sync"}}}}"#)).is_some());
        assert!(try_text(format!(r#"{{"v":1.0,"n":{n}.0,"m":{{"kind":"sync"}}}}"#)).is_some());
        assert!(try_text(format!(r#"{{"v":2,"n":{n},"m":{{"kind":"sync"}}}}"#)).is_none());
        assert!(try_text(format!(r#"{{"v":1,"n":{n}.5,"m":{{"kind":"sync"}}}}"#)).is_none());
        assert!(try_text(r#"{"v":1,"n":"1","m":{"kind":"sync"}}"#.into()).is_none());
        assert!(try_text(format!(r#"{{"v":1,"n":{n}}}"#)).is_none());
        assert!(try_text("not json".into()).is_none());
        // A refused message still moves the counter on.
        let mut inc = Counter::default();
        let bad = crypto::seal(
            &p.send,
            &p.pairing_id,
            &format!(r#"{{"v":1,"n":{n},"m":{{"kind":"nope"}}}}"#),
        )
        .unwrap();
        assert!(decode::<ToDesktop>(&d, &mut inc, &bad, now).is_none());
        assert_eq!(inc.last, n);
    }

    #[test]
    fn round_trips_a_pairing_link_and_refuses_junk() {
        let link = PairingLink {
            v: 1,
            server: "https://api.wraithgrid.cachewraith.com".into(),
            pairing_id: "pair_abc".into(),
            code: D_P.into(),
            desktop_key: P_P.into(),
            device_name: "Work laptop".into(),
        };
        let url = pairing_link_url("https://app.wraithgrid.cachewraith.com/", &link);
        assert!(url.starts_with("https://app.wraithgrid.cachewraith.com/pair#"));
        assert_eq!(parse_pairing_link(&url).as_ref(), Some(&link));
        assert_eq!(
            parse_pairing_link(url.split('#').nth(1).unwrap()).as_ref(),
            Some(&link)
        );
        assert_eq!(parse_pairing_link("https://x/pair#nope"), None);
        let v2 = js::b64u(br#"{"v":2}"#);
        assert_eq!(parse_pairing_link(&format!("https://x/pair#{v2}")), None);
        let mut bad = link.clone();
        bad.server = "not a url".into();
        let url = pairing_link_url("https://x", &bad);
        assert_eq!(parse_pairing_link(&url), None);
    }

    #[test]
    fn checks_the_web_messages() {
        assert!(!ok(
            json!({"kind": "chat.send", "req": "r", "paneId": "p", "text": ""})
        ));
        assert!(!ok(
            json!({"kind": "chat.send", "req": "r", "paneId": "p", "text": "  \n"})
        ));
        assert!(ok(
            json!({"kind": "chat.send", "req": "r", "paneId": "p", "text": "", "images": ["u"]})
        ));
        assert!(ok(
            json!({"kind": "chat.send", "req": "r", "paneId": "p", "text": "hi"})
        ));
        assert!(!ok(
            json!({"kind": "chat.send", "req": "r", "paneId": "p", "text": "hi", "images": null})
        ));
        assert!(!ok(
            json!({"kind": "chat.set", "req": "r", "paneId": "p", "model": "a", "mode": "plan"})
        ));
        assert!(ok(
            json!({"kind": "chat.set", "req": "r", "paneId": "p", "effort": null})
        ));
        assert!(!ok(
            json!({"kind": "chat.set", "req": "r", "paneId": "p", "mode": null})
        ));
        assert!(!ok(json!({"kind": "chat.set", "req": "r", "paneId": "p"})));
        assert!(ok(
            json!({"kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q", "skip": true})
        ));
        assert!(!ok(
            json!({"kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q", "skip": false})
        ));
        assert!(!ok(json!({
            "kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q", "skip": true,
            "answers": {"a": "b"}
        })));
        assert!(!ok(
            json!({"kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q", "answers": {}})
        ));
        assert!(!ok(json!({
            "kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q", "answers": {"a": "  "}
        })));
        assert!(!ok(json!({
            "kind": "chat.image", "upload": "u", "part": 0, "parts": 1,
            "mediaType": "image/svg+xml", "data": "AAAA"
        })));
        assert!(!ok(json!({
            "kind": "chat.image", "upload": "u", "part": 0, "parts": 1,
            "mediaType": "image/png", "data": "<>"
        })));
        assert!(ok(json!({
            "kind": "chat.image", "upload": "u", "part": 149, "parts": 150,
            "mediaType": "image/png", "data": "AAAA"
        })));
        assert!(!ok(json!({
            "kind": "chat.image", "upload": "u", "part": 150, "parts": 150,
            "mediaType": "image/png", "data": "AAAA"
        })));
        assert!(ok(
            json!({"kind": "chat.new", "req": "r", "wsId": "w", "text": ""})
        ));
        assert!(!ok(json!({"kind": "chat.open", "paneId": ""})));
        assert!(!ok(json!({"kind": "chat.open", "paneId": "x".repeat(201)})));
        assert!(ok(json!({"kind": "chat.open", "paneId": "😀".repeat(200)})));
        assert!(!ok(
            json!({"kind": "chat.open", "paneId": "😀".repeat(201)})
        ));
        assert!(!ok(json!({"kind": "nope"})));
        assert!(!ok(json!({"paneId": "p"})));
        // Unknown keys are ignored, as zod's objects do.
        assert!(ok(json!({"kind": "sync", "extra": 1})));
    }

    #[test]
    fn trims_what_zod_trims() {
        let m = to_desktop(json!({
            "kind": "pair.confirm", "code": D_P, "phoneKey": P_P, "phoneName": "  My phone\u{FEFF}"
        }));
        match m {
            Some(ToDesktop::PairConfirm(c)) => assert_eq!(c.phone_name, "My phone"),
            other => panic!("{other:?}"),
        }
        assert!(!ok(
            json!({"kind": "pair.confirm", "code": D_P, "phoneKey": P_P, "phoneName": " "})
        ));
        assert!(!ok(
            json!({"kind": "pair.confirm", "code": "short", "phoneKey": P_P, "phoneName": "x"})
        ));
        let m = to_desktop(json!({
            "kind": "chat.answer", "req": "r", "paneId": "p", "ask": "q",
            "answers": {"Which?": " A, B ", "Other?": "C"}
        }));
        match m {
            Some(ToDesktop::ChatAnswer(a)) => assert_eq!(
                a.answers.unwrap().0,
                vec![
                    ("Which?".into(), "A, B".into()),
                    ("Other?".into(), "C".into())
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_chat_approve_with_its_id_time_and_a_known_decision() {
        let base = json!({
            "kind": "chat.approve", "req": "r1", "paneId": "p1", "approval": "req-1",
            "at": 5000, "decision": "allow"
        });
        let with = |k: &str, v: Value| {
            let mut m = base.clone();
            if v.is_null() {
                m.as_object_mut().unwrap().remove(k);
            } else {
                m[k] = v;
            }
            m
        };
        assert!(ok(base.clone()));
        assert!(ok(with("decision", json!("always"))));
        assert!(!ok(with("decision", json!("bypass"))));
        assert!(!ok(with("at", Value::Null)));
        assert!(!ok(with("at", json!(1.5))));
        assert!(!ok(with("at", json!(0))));
        assert!(!ok(with("approval", json!(""))));
    }

    #[test]
    fn to_web_rules() {
        let parse_web = |v: Value| parse::<ToWeb>(v).is_some();
        let thumb = |part: i64, parts: i64| {
            json!({"kind": "chat.thumb", "paneId": "p", "item": "u", "index": 0,
                   "part": part, "parts": parts, "data": "x"})
        };
        assert!(parse_web(thumb(0, 1)));
        assert!(!parse_web(thumb(1, 1)));
        assert!(!parse_web(thumb(24, 25)));
        assert!(parse_web(json!({"kind": "ack", "req": "r", "ok": true})));
        assert!(!parse_web(
            json!({"kind": "ack", "req": "r", "ok": true, "error": null})
        ));
        // A nullable key must be there.
        let chat = json!({"paneId": "c", "title": "t", "cli": "claude", "account": "a",
                          "busy": false, "waiting": false, "activeAt": 1.5});
        let project = |folder: Option<Value>| {
            let mut p = json!({"id": "w", "name": "n", "chats": [chat.clone()], "canChat": true});
            if let Some(f) = folder {
                p["folder"] = f;
            }
            json!({"kind": "state", "device": "pc", "projects": [p], "more": false})
        };
        assert!(parse_web(project(Some(Value::Null))));
        assert!(parse_web(project(Some(json!("~/x")))));
        assert!(!parse_web(project(None)));
        // A JS number keeps its JSON form: 1.5 stays 1.5, 2 stays 2 (not 2.0).
        let mut s = parse::<ToWeb>(project(Some(Value::Null))).unwrap();
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains(r#""activeAt":1.5"#));
        if let ToWeb::State(st) = &mut s {
            st.projects[0].chats[0].active_at = Some(2.0);
        }
        assert!(serde_json::to_string(&s)
            .unwrap()
            .contains(r#""activeAt":2}"#));
    }

    #[test]
    fn thumb_urls() {
        assert!(is_thumb_url("data:image/png;base64,AAAA"));
        assert!(is_thumb_url("data:image/webp;base64,AA=="));
        assert!(!is_thumb_url("data:image/png;base64,"));
        assert!(!is_thumb_url("data:image/svg+xml;base64,AAAA"));
        assert!(!is_thumb_url("https://evil.example/x.png"));
        assert!(!is_thumb_url("data:image/png;base64,AA==="));
    }
}
