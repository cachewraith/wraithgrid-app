//! The desktop's projects and chats as the relay sends them to a paired web app (port of the pure
//! parts of src/renderer/lib/relay/wire.ts): ChatItem → WireItem, snapshots and updates sized so
//! every message fits one sealed frame, thumbnails cut into frames, settings, commands, the
//! `state` message's fitting.
//!
//! The inputs are this crate's own copies of the chat's shapes ([`ChatItem`], [`SlashItem`], …),
//! with the same JSON as the TS ones (so a chat item can also come over as JSON). What needs the
//! app's config (which panes are chats, a project's folder and account, `newChatAccount`, icons,
//! `buildSlashItems`) is left to the caller: it hands in the projects and the slash menu built.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::crypto::PLAINTEXT_MAX;
use crate::js;
use crate::messages::{
    is_thumb_url, ApprovalDecision, ChatSnapshot, ChatThumb, ChatUpdate, ItemKind, NoticeLevel,
    Sigil, State, TaskKind, ToWeb, ToolState, WireAnswered, WireApprove, WireAsk, WireCommand,
    WireItem, WireModel, WireOption, WirePreview, WireProject, WireQuestion, WireSettings,
    WireTask, WireTodo, WireTool, IMAGE_CHUNK, PREVIEW_MAX, RELAY_FEATURES, TASK_MS_MAX,
    THUMB_PARTS_MAX,
};

/// Item text past this is cut (a frame is 64 KiB; 4 bytes per character at worst).
pub const ITEM_TEXT_CAP: usize = 12_000;
/// Room left in a frame for the envelope (`{"v":1,"n":…,"m":…}`).
pub const FRAME_BUDGET: usize = PLAINTEXT_MAX - 256;
/// Items a snapshot starts from (newest); older ones are left for the desktop.
pub const SNAPSHOT_ITEMS: usize = 120;
/// At most this much of a frame goes to the CLI's commands; the rest is left out.
pub const COMMANDS_BUDGET: usize = 16_000;
/// A command's description past this is cut.
pub const COMMAND_TEXT_CAP: usize = 160;
/// An item over this many bytes drops its details, so it still fits one frame.
pub const ITEM_BUDGET: usize = FRAME_BUDGET - 2048;

// ---- inputs: the chat as the desktop has it ----------------------------------------------------

/// How a tool call is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Shell,
    Edit,
    Read,
    Search,
    Web,
    Agent,
    Todo,
    Other,
}

/// Tool approvals from paired browsers (Settings → General → Web access), per computer: never
/// (the default), every tool, or only reading and editing files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebApprovals {
    #[default]
    Off,
    Files,
    All,
}

/// What `files` lets the web answer.
pub const WEB_FILE_TOOLS: [ToolKind; 3] = [ToolKind::Read, ToolKind::Edit, ToolKind::Search];

/// A tool call's approval (the renderer's `ToolApproval`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApproval {
    pub req_id: String,
    pub can_always: bool,
    /// None while it waits for the user.
    pub decided: Option<ApprovalDecision>,
    /// AskUserQuestion: the questions, answered in the chat rather than allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub questions: Option<Vec<WireQuestion>>,
    /// When it was asked (ms): a browser's answer must name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// Where it was answered: Some(Some(name)) a browser, Some(None) this window, None never
    /// answered (settled, older views).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub on: Option<Option<String>>,
}

impl ToolApproval {
    fn has_questions(&self) -> bool {
        self.questions.as_ref().is_some_and(|q| !q.is_empty())
    }
}

mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Option<String>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().and_then(|x| x.as_ref()).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(d).map(Some)
    }
}

/// What the task a tool started reported when it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskResult {
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolItem {
    pub id: String,
    pub name: String,
    pub tool_kind: ToolKind,
    pub subtitle: String,
    /// Same shape as the wire's (the desktop's ToolPreview), uncut.
    pub preview: Option<WirePreview>,
    /// None until the tool returns.
    pub output: Option<String>,
    pub is_error: bool,
    pub approval: Option<ToolApproval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskResult>,
}

/// One item of a chat (the renderer's `ChatItem`; fields the wire doesn't use are left out).
// Same shape as the chat crate's ChatItem (tool calls inline); items live in a Vec either way.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatItem {
    /// The first prompt of a cross-CLI chat; `divider` is the line shown.
    Handoff {
        id: String,
        divider: String,
    },
    User {
        id: String,
        text: String,
        images: u32,
        /// The images as small data URLs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thumbs: Option<Vec<String>>,
    },
    Assistant {
        id: String,
        text: String,
    },
    Thinking {
        id: String,
        text: String,
    },
    Tool(ToolItem),
    Notice {
        id: String,
        level: NoticeLevel,
        text: String,
    },
    Turn {
        id: String,
        duration_ms: Option<f64>,
        error: Option<String>,
    },
}

/// Work still running after its turn (the chat's `ChatBackgroundTask`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    pub id: String,
    pub kind: TaskKind,
    pub label: String,
    /// When it was first seen running (ms).
    pub since: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlashGroup {
    App,
    Skill,
    Builtin,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlashSigil {
    #[serde(rename = "/")]
    Slash,
    #[serde(rename = "$")]
    Dollar,
    #[serde(rename = "@")]
    At,
}

/// One entry of the desktop's `/` menu (`buildSlashItems(thread.commands, thread.terminalOnly)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashItem {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
    pub group: SlashGroup,
    pub sigil: SlashSigil,
}

/// The parts of a chat thread the wire reads.
#[derive(Debug, Clone, Copy, Default)]
pub struct Thread<'a> {
    pub items: &'a [ChatItem],
    pub busy: bool,
    /// The `/` menu built from the CLI's commands (`buildSlashItems`).
    pub slash: &'a [SlashItem],
    pub background: &'a [BackgroundTask],
}

// ---- items -------------------------------------------------------------------------------------

/// Cuts long text: messages keep their start, tool output its end (where errors are).
fn cap(text: &str, keep_end: bool, max: usize) -> (String, Option<bool>) {
    if js::len(text) <= max {
        return (text.to_owned(), None);
    }
    let cut = if keep_end {
        js::suffix(text, max)
    } else {
        js::prefix(text, max)
    };
    (cut.to_owned(), Some(true))
}

fn secs(ms: Option<f64>) -> String {
    match ms {
        None => String::new(),
        Some(ms) if ms < 60_000.0 => format!("{}s", js::round(ms / 1000.0) as i64),
        Some(ms) => format!("{}m", js::round(ms / 60_000.0) as i64),
    }
}

fn cut(s: &str, n: usize) -> String {
    js::prefix(s, n).to_owned()
}

/// A tool's details, each text cut to PREVIEW_MAX.
pub fn wire_preview(p: &WirePreview) -> WirePreview {
    match p {
        WirePreview::Code { text } => WirePreview::Code {
            text: cut(text, PREVIEW_MAX),
        },
        WirePreview::Diff {
            path,
            before,
            after,
        } => WirePreview::Diff {
            path: cut(path, 1000),
            before: cut(before, PREVIEW_MAX),
            after: cut(after, PREVIEW_MAX),
        },
        WirePreview::Todos { items } => WirePreview::Todos {
            items: items
                .iter()
                .take(100)
                .map(|t| WireTodo {
                    text: cut(&t.text, 500),
                    status: t.status,
                })
                .collect(),
        },
    }
}

/// Whether a paired browser may answer this tool call's approval: it waits, isn't one of claude's
/// questions (`chat.answer`), says when it was asked, and `approvals` covers its kind.
pub fn web_approvable(it: &ToolItem, approvals: WebApprovals) -> bool {
    let Some(a) = &it.approval else { return false };
    if a.decided.is_some() || a.has_questions() || a.at.unwrap_or(0) == 0 {
        return false;
    }
    match approvals {
        WebApprovals::Off => false,
        WebApprovals::All => true,
        WebApprovals::Files => WEB_FILE_TOOLS.contains(&it.tool_kind),
    }
}

/// A sent message's thumbnails the web can be sent: data URLs of an image kind, at most 20.
pub fn wire_thumbs(thumbs: Option<&[String]>) -> Vec<&str> {
    thumbs
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .filter(|t| is_thumb_url(t))
        .take(20)
        .collect()
}

/// A user message's thumbnails as `chat.thumb` frames, each data URL cut in IMAGE_CHUNK pieces;
/// one that isn't a data URL of an image kind, or needs over THUMB_PARTS_MAX frames, is left out
/// (the others keep their index).
pub fn thumb_frames(pane_id: &str, item: &str, thumbs: &[impl AsRef<str>]) -> Vec<ChatThumb> {
    let mut frames = Vec::new();
    for (index, url) in thumbs.iter().take(20).enumerate() {
        let url = url.as_ref();
        if !is_thumb_url(url) {
            continue;
        }
        // ASCII only (checked above): bytes are UTF-16 units.
        let parts = url.len().div_ceil(IMAGE_CHUNK);
        if parts as i64 > THUMB_PARTS_MAX {
            continue;
        }
        for part in 0..parts {
            let end = ((part + 1) * IMAGE_CHUNK).min(url.len());
            frames.push(ChatThumb {
                pane_id: pane_id.to_owned(),
                item: item.to_owned(),
                index: index as i64,
                part: part as i64,
                parts: parts as i64,
                data: url[part * IMAGE_CHUNK..end].to_owned(),
            });
        }
    }
    frames
}

/// One chat item as the web shows it.
pub fn wire_item(it: &ChatItem, approvals: WebApprovals) -> WireItem {
    let with = |id: &str, kind, (text, cut): (String, Option<bool>)| WireItem {
        cut,
        ..WireItem::new(id, kind, text)
    };
    match it {
        ChatItem::User {
            id,
            text,
            images,
            thumbs,
        } => {
            let n = wire_thumbs(thumbs.as_deref()).len();
            WireItem {
                images: (*images > 0).then(|| (*images).min(20) as i64),
                thumbs: (n > 0).then_some(n as i64),
                ..with(id, ItemKind::User, cap(text, false, ITEM_TEXT_CAP))
            }
        }
        ChatItem::Assistant { id, text } => {
            with(id, ItemKind::Assistant, cap(text, false, ITEM_TEXT_CAP))
        }
        ChatItem::Thinking { id, text } => {
            with(id, ItemKind::Thinking, cap(text, false, ITEM_TEXT_CAP))
        }
        ChatItem::Handoff { id, divider } => WireItem {
            level: Some(NoticeLevel::Divider),
            ..with(id, ItemKind::Notice, cap(divider, false, 500))
        },
        ChatItem::Notice { id, level, text } => WireItem {
            level: Some(*level),
            ..with(id, ItemKind::Notice, cap(text, false, ITEM_TEXT_CAP))
        },
        ChatItem::Turn {
            id,
            duration_ms,
            error,
        } => {
            let took = secs(*duration_ms);
            let text = match error {
                Some(e) => e.clone(),
                None if !took.is_empty() => format!("Done in {took}"),
                None => "Done".to_owned(),
            };
            with(id, ItemKind::Turn, cap(&text, false, 500))
        }
        ChatItem::Tool(t) => wire_tool(t, approvals),
    }
}

fn wire_tool(it: &ToolItem, approvals: WebApprovals) -> WireItem {
    let a = it.approval.as_ref();
    let waiting = a.is_some_and(|a| a.decided.is_none());
    let state = if waiting {
        ToolState::Approval
    } else if it.output.is_none() {
        ToolState::Running
    } else if it.is_error {
        ToolState::Error
    } else {
        ToolState::Done
    };
    let out = it
        .result
        .as_ref()
        .map(|r| r.text.as_str())
        .or(it.output.as_deref())
        .unwrap_or("");
    let (text, cut_) = cap(out, true, ITEM_TEXT_CAP);
    let ask = a.filter(|a| waiting && a.has_questions()).map(|a| WireAsk {
        id: a.req_id.clone(),
        questions: a
            .questions
            .iter()
            .flatten()
            .take(8)
            .map(|q| WireQuestion {
                question: cut(&q.question, 1000),
                header: cut(&q.header, 100),
                multi_select: q.multi_select,
                options: q
                    .options
                    .iter()
                    .take(12)
                    .map(|o| WireOption {
                        label: cut(&o.label, 300),
                        description: cut(&o.description, 1000),
                    })
                    .collect(),
            })
            .collect(),
    });
    let approve = a
        .filter(|_| web_approvable(it, approvals))
        .map(|a| WireApprove {
            id: a.req_id.clone(),
            at: a.at.unwrap_or(0),
            can_always: a.can_always,
        });
    let answered = a.and_then(|a| match (&a.decided, &a.on) {
        (Some(decision), Some(on)) if !a.has_questions() => Some(WireAnswered {
            decision: *decision,
            on: on.as_deref().map(|s| cut(s, 64)),
        }),
        _ => None,
    });
    let mut w = WireItem {
        cut: cut_,
        tool: Some(WireTool {
            name: cut(&it.name, 200),
            subtitle: cut(&it.subtitle, 500),
            state,
        }),
        preview: it.preview.as_ref().map(wire_preview),
        ask,
        approve,
        answered,
        ..WireItem::new(&it.id, ItemKind::Tool, text)
    };
    if w.preview.is_some() && js::json_size(&w) > ITEM_BUDGET {
        w.preview = None;
    }
    w
}

// ---- commands, background, settings ---------------------------------------------------------------

/// The CLI's commands for the web's `/` menu: what the desktop's own menu lists from the CLI
/// (without Wraithgrid's own and files), cut to fit COMMANDS_BUDGET. (The TS memoises this per
/// command list; callers here can cache it the same way.)
pub fn wire_commands(slash: &[SlashItem]) -> Vec<WireCommand> {
    let mut out: Vec<WireCommand> = Vec::new();
    let mut size = 2;
    for c in slash {
        if c.group == SlashGroup::App || c.sigil == SlashSigil::At || out.len() >= 200 {
            continue;
        }
        let w = WireCommand {
            name: cut(&c.name, 100),
            description: if js::len(&c.description) > COMMAND_TEXT_CAP {
                format!("{}…", js::prefix(&c.description, COMMAND_TEXT_CAP - 1))
            } else {
                c.description.clone()
            },
            hint: cut(&c.argument_hint, 100),
            sigil: if c.sigil == SlashSigil::Dollar {
                Sigil::Dollar
            } else {
                Sigil::Slash
            },
            builtin: c.group == SlashGroup::Builtin,
        };
        let s = js::json_size(&w) + 1;
        if size + s > COMMANDS_BUDGET {
            break;
        }
        size += s;
        out.push(w);
    }
    out
}

/// Work still running after its turn, as the web shows it: ages, not this clock's times.
pub fn wire_background(background: &[BackgroundTask], now_ms: i64) -> Vec<WireTask> {
    background
        .iter()
        .take(20)
        .map(|t| WireTask {
            id: cut(&t.id, 200),
            kind: t.kind,
            label: cut(&t.label, 300),
            ms: (now_ms - t.since).clamp(0, TASK_MS_MAX),
        })
        .collect()
}

/// What tells one background list from another (not the ages, which change every tick):
/// `JSON.stringify([[id, kind, label], …])` of the first 20.
pub fn background_key(background: &[BackgroundTask]) -> String {
    let rows: Vec<(&str, TaskKind, &str)> = background
        .iter()
        .take(20)
        .map(|t| (t.id.as_str(), t.kind, t.label.as_str()))
        .collect();
    serde_json::to_string(&rows).unwrap_or_default()
}

/// The modes the web may pick: never Full access (`bypassPermissions`) or Auto, which run any
/// tool without asking.
pub const WEB_MODES: [&str; 4] = ["default", "acceptEdits", "plan", "dontAsk"];
/// Every permission mode a chat has (`CHAT_MODES`).
pub const CHAT_MODES: [&str; 6] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
];

/// A chat's model, effort and mode, and what the web may switch them to. `controls_modes`: the
/// CLI's own list when it limits them (`thread.controls?.modes`), else every mode.
pub fn wire_settings(
    model: Option<&str>,
    effort: Option<&str>,
    chat_mode: Option<&str>,
    models: &[WireModel],
    controls_modes: Option<&[String]>,
) -> WireSettings {
    let has = |m: &str| match controls_modes {
        Some(list) => list.iter().any(|x| x == m),
        None => CHAT_MODES.contains(&m),
    };
    WireSettings {
        model: model.map(|m| cut(m, 100)),
        models: models
            .iter()
            .take(40)
            .map(|m| WireModel {
                value: cut(&m.value, 100),
                label: cut(&m.label, 100),
                description: cut(&m.description, 300),
                efforts: m.efforts.iter().take(10).map(|e| cut(e, 20)).collect(),
            })
            .collect(),
        effort: effort.map(str::to_owned),
        mode: chat_mode.unwrap_or("default").to_owned(),
        modes: WEB_MODES
            .iter()
            .filter(|m| has(m))
            .map(|m| (*m).to_owned())
            .collect(),
    }
}

// ---- snapshots and updates -----------------------------------------------------------------------

/// Item id → its last sent JSON, per open chat and pairing.
pub type Sent = HashMap<String, String>;

fn item_json(w: &WireItem) -> String {
    serde_json::to_string(w).unwrap_or_default()
}

/// A chat's snapshot: its newest items that fit one frame, oldest first, `more` when older ones
/// were left out. The CLI's commands come along once it has said them; background always.
pub fn snapshot(
    pane_id: &str,
    thread: &Thread,
    settings: Option<WireSettings>,
    now_ms: i64,
    approvals: WebApprovals,
) -> ChatSnapshot {
    let commands = wire_commands(thread.slash);
    let mut snap = ChatSnapshot {
        pane_id: pane_id.to_owned(),
        items: Vec::new(),
        busy: thread.busy,
        more: true,
        commands: (!commands.is_empty()).then_some(commands),
        settings,
        background: Some(wire_background(thread.background, now_ms)),
    };
    let mut size = js::json_size(&ToWeb::ChatSnapshot(snap.clone()));
    let mut items = Vec::new();
    for it in thread.items.iter().rev() {
        if items.len() >= SNAPSHOT_ITEMS {
            break;
        }
        let w = wire_item(it, approvals);
        let s = js::json_size(&w) + 1;
        if size + s > FRAME_BUDGET {
            break;
        }
        size += s;
        items.push(w);
    }
    items.reverse();
    snap.more = items.len() < thread.items.len();
    snap.items = items;
    snap
}

/// What changed since `sent`, in frames that each fit; `sent` is updated. Only the newest
/// SNAPSHOT_ITEMS are compared: older ones don't change. Nothing when nothing changed and `busy`
/// is as last sent.
pub fn updates(
    pane_id: &str,
    thread: &Thread,
    sent: &mut Sent,
    last_busy: Option<bool>,
    approvals: WebApprovals,
) -> Vec<ChatUpdate> {
    let from = thread.items.len().saturating_sub(SNAPSHOT_ITEMS);
    let mut changed = Vec::new();
    for it in &thread.items[from..] {
        let w = wire_item(it, approvals);
        let json = item_json(&w);
        if sent.get(&w.id) == Some(&json) {
            continue;
        }
        sent.insert(w.id.clone(), json);
        changed.push(w);
    }
    if changed.is_empty() && last_busy == Some(thread.busy) {
        return Vec::new();
    }
    let base = js::json_size(&ToWeb::ChatUpdate(ChatUpdate::new(
        pane_id,
        Vec::new(),
        thread.busy,
    )));
    let mut frames = Vec::new();
    let mut cur: Vec<WireItem> = Vec::new();
    let mut size = base;
    for w in changed {
        let s = js::json_size(&w) + 1;
        if !cur.is_empty() && size + s > FRAME_BUDGET {
            frames.push(ChatUpdate::new(
                pane_id,
                std::mem::take(&mut cur),
                thread.busy,
            ));
            size = base;
        }
        cur.push(w);
        size += s;
    }
    frames.push(ChatUpdate::new(pane_id, cur, thread.busy));
    frames
}

/// Remembers a snapshot's items as sent, so the next `updates` only sends what changed.
pub fn mark_sent(sent: &mut Sent, items: &[WireItem]) {
    sent.clear();
    for w in items {
        sent.insert(w.id.clone(), item_json(w));
    }
}

// ---- state ---------------------------------------------------------------------------------------

/// The `state` message: projects and their chats (built by the caller from its config: `folder`,
/// `canChat`, `icon`, each chat's `busy`/`waiting`/`activeAt`/`background`), cut to the limits,
/// with the least recently active chats dropped until it fits one frame (`more`). Feature
/// `approve` is listed only while approvals from the web are on.
pub fn state(device: &str, projects: Vec<WireProject>, approvals: WebApprovals) -> State {
    let projects = projects
        .into_iter()
        .take(100)
        .map(|mut p| {
            p.name = cut(&p.name, 100);
            p.folder = p.folder.map(|f| cut(&f, 4096));
            p.chats.truncate(200);
            for c in &mut p.chats {
                c.title = cut(&c.title, 200);
                c.account = cut(&c.account, 100);
            }
            p
        })
        .collect();
    let features = RELAY_FEATURES
        .iter()
        .filter(|&&f| f != "approve" || approvals != WebApprovals::Off)
        .map(|f| (*f).to_owned())
        .collect();
    let mut msg = State {
        device: cut(device, 100),
        projects,
        more: false,
        features: Some(features),
    };
    // Too big: drop the least recently active chats until it fits.
    // `{"kind":"state",…}`: the struct's JSON plus `"kind":"state",`.
    let tag = r#""kind":"state","#.len();
    while js::json_size(&msg) + tag > FRAME_BUDGET {
        let mut worst: Option<(usize, usize, f64)> = None;
        for (pi, p) in msg.projects.iter().enumerate() {
            for (ci, c) in p.chats.iter().enumerate() {
                let at = c.active_at.unwrap_or(0.0);
                if worst.is_none_or(|(_, _, w)| at < w) {
                    worst = Some((pi, ci, at));
                }
            }
        }
        let Some((pi, ci, _)) = worst else { break };
        msg.projects[pi].chats.remove(ci);
        msg.more = true;
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{parse, WireChat};

    fn size<T: Serialize>(m: &T) -> usize {
        js::json_size(m)
    }
    fn envelope_size(m: &ToWeb) -> usize {
        // {"v":1,"n":<16 digits>,"m":…}
        size(&serde_json::json!({"v": 1, "n": 1_765_000_000_000_000_i64, "m": m}))
    }
    fn valid(m: ToWeb) -> bool {
        parse::<ToWeb>(serde_json::to_value(m).unwrap()).is_some()
    }
    fn tool(f: impl FnOnce(&mut ToolItem)) -> ChatItem {
        let mut t = ToolItem {
            id: "t1".into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: "ls".into(),
            preview: None,
            output: None,
            is_error: false,
            approval: None,
            result: None,
        };
        f(&mut t);
        ChatItem::Tool(t)
    }
    fn tool_item(c: ChatItem) -> ToolItem {
        match c {
            ChatItem::Tool(t) => t,
            _ => unreachable!(),
        }
    }
    fn assistant(id: impl Into<String>, text: impl Into<String>) -> ChatItem {
        ChatItem::Assistant {
            id: id.into(),
            text: text.into(),
        }
    }
    fn big(n: usize) -> Vec<ChatItem> {
        (0..n)
            .map(|i| assistant(format!("a{i}"), "😀".repeat(6000)))
            .collect()
    }
    fn waiting_approval(at: Option<i64>) -> ToolApproval {
        ToolApproval {
            req_id: "r".into(),
            at,
            ..Default::default()
        }
    }
    const OFF: WebApprovals = WebApprovals::Off;

    #[test]
    fn names_a_tool_calls_state_and_keeps_the_end_of_long_output() {
        let st = |c: ChatItem| wire_item(&c, OFF).tool.unwrap().state;
        assert_eq!(st(tool(|_| {})), ToolState::Running);
        assert_eq!(st(tool(|t| t.output = Some("ok".into()))), ToolState::Done);
        assert_eq!(
            st(tool(|t| {
                t.output = Some("no".into());
                t.is_error = true;
            })),
            ToolState::Error
        );
        assert_eq!(
            st(tool(|t| t.approval = Some(waiting_approval(None)))),
            ToolState::Approval
        );
        let long = wire_item(
            &tool(|t| t.output = Some(format!("{}END", "a".repeat(ITEM_TEXT_CAP)))),
            OFF,
        );
        assert_eq!(long.cut, Some(true));
        assert!(long.text.ends_with("END"));
        assert_eq!(js::len(&long.text), ITEM_TEXT_CAP);
        let msg = wire_item(
            &assistant("a", format!("START{}", "b".repeat(ITEM_TEXT_CAP))),
            OFF,
        );
        assert!(msg.text.starts_with("START"));
        let turn = |ms, error: Option<&str>| {
            wire_item(
                &ChatItem::Turn {
                    id: "x".into(),
                    duration_ms: ms,
                    error: error.map(str::to_owned),
                },
                OFF,
            )
            .text
        };
        assert_eq!(turn(Some(4200.0), None), "Done in 4s");
        assert_eq!(turn(Some(4500.0), None), "Done in 5s");
        assert_eq!(turn(Some(150_000.0), None), "Done in 3m");
        assert_eq!(turn(Some(0.0), None), "Done in 0s");
        assert_eq!(turn(None, None), "Done");
        assert_eq!(turn(Some(1.0), Some("")), "");
        // A task's result wins over the tool's own output.
        let r = wire_item(
            &tool(|t| {
                t.output = Some("started".into());
                t.result = Some(TaskResult {
                    ok: true,
                    text: "answer".into(),
                });
            }),
            OFF,
        );
        assert_eq!(r.text, "answer");
    }

    #[test]
    fn fits_a_snapshot_of_a_huge_chat_into_one_frame_newest_first_marked_more() {
        let items = big(50);
        let s = snapshot(
            "p",
            &Thread {
                items: &items,
                ..Default::default()
            },
            None,
            0,
            OFF,
        );
        let m = ToWeb::ChatSnapshot(s.clone());
        assert!(envelope_size(&m) <= PLAINTEXT_MAX);
        assert!(s.more);
        assert_eq!(s.items.last().unwrap().id, "a49");
        assert!(valid(m));
    }

    #[test]
    fn sends_only_what_changed_split_into_frames_that_fit() {
        let items = big(3);
        let t = Thread {
            items: &items,
            ..Default::default()
        };
        let mut sent = Sent::new();
        mark_sent(
            &mut sent,
            &snapshot("p", &Thread::default(), None, 0, OFF).items,
        );
        let frames = updates("p", &t, &mut sent, Some(false), OFF);
        assert!(frames.len() > 1);
        for f in &frames {
            assert!(envelope_size(&ToWeb::ChatUpdate(f.clone())) <= PLAINTEXT_MAX);
        }
        let ids: Vec<_> = frames
            .iter()
            .flat_map(|f| f.items.iter().map(|i| i.id.as_str()))
            .collect();
        assert_eq!(ids, ["a0", "a1", "a2"]);
        assert!(updates("p", &t, &mut sent, Some(false), OFF).is_empty());
        // Only busy changed: one frame with no items.
        let busy = Thread { busy: true, ..t };
        assert_eq!(
            updates("p", &busy, &mut sent, Some(false), OFF),
            vec![ChatUpdate::new("p", vec![], true)]
        );
        // Never sent busy before: one frame too.
        assert_eq!(updates("p", &t, &mut sent, None, OFF).len(), 1);
    }

    fn cmd(name: &str, group: SlashGroup, sigil: SlashSigil, hint: &str) -> SlashItem {
        SlashItem {
            name: name.into(),
            description: format!("Does {name}"),
            argument_hint: hint.into(),
            group,
            sigil,
        }
    }

    #[test]
    fn lists_the_clis_commands_without_ours_or_files() {
        use SlashGroup::*;
        use SlashSigil::*;
        let slash = [
            cmd("new", App, Slash, ""),
            cmd("review", Skill, Slash, "<pr>"),
            cmd("plan-ideas", Skill, Dollar, ""),
            cmd("compact", Builtin, Slash, ""),
            cmd("src/main.rs", File, At, ""),
        ];
        let list = wire_commands(&slash);
        let wc = |name: &str, hint: &str, sigil, builtin| WireCommand {
            name: name.into(),
            description: format!("Does {name}"),
            hint: hint.into(),
            sigil,
            builtin,
        };
        assert_eq!(
            list,
            vec![
                wc("review", "<pr>", Sigil::Slash, false),
                wc("plan-ideas", "", Sigil::Dollar, false),
                wc("compact", "", Sigil::Slash, true),
            ]
        );
    }

    #[test]
    fn keeps_the_command_list_within_budget_and_a_snapshot_within_one_frame() {
        let slash: Vec<SlashItem> = (0..400)
            .map(|i| SlashItem {
                description: "😀".repeat(400),
                ..cmd(
                    &format!("skill-{i}"),
                    SlashGroup::Skill,
                    SlashSigil::Slash,
                    "",
                )
            })
            .collect();
        let list = wire_commands(&slash);
        assert!(list.len() > 10 && list.len() <= 200);
        assert!(size(&list) <= COMMANDS_BUDGET);
        // 159 units then "…": the emoji pair that would split at 159 is left out whole.
        assert_eq!(js::len(&list[0].description), 159);
        let items = big(50);
        let t = Thread {
            items: &items,
            slash: &slash,
            ..Default::default()
        };
        let snap = snapshot("p", &t, None, 0, OFF);
        assert_eq!(snap.commands.as_ref(), Some(&list));
        let m = ToWeb::ChatSnapshot(snap);
        assert!(envelope_size(&m) <= PLAINTEXT_MAX);
        assert!(valid(m));
        assert_eq!(
            snapshot("p", &Thread::default(), None, 0, OFF).commands,
            None
        );
    }

    #[test]
    fn sends_a_tools_details_cut_and_drops_them_when_it_would_not_fit() {
        let w = wire_item(
            &tool(|t| {
                t.preview = Some(WirePreview::Code {
                    text: "x".repeat(10_000),
                })
            }),
            OFF,
        );
        assert_eq!(
            w.preview,
            Some(WirePreview::Code {
                text: "x".repeat(6000)
            })
        );
        let huge = wire_item(
            &tool(|t| {
                t.output = Some("€".repeat(ITEM_TEXT_CAP));
                t.preview = Some(WirePreview::Diff {
                    path: "a".into(),
                    before: "€".repeat(6000),
                    after: "€".repeat(6000),
                });
            }),
            OFF,
        );
        assert_eq!(huge.preview, None);
        assert!(
            envelope_size(&ToWeb::ChatUpdate(ChatUpdate::new("p", vec![huge], false)))
                <= PLAINTEXT_MAX
        );
    }

    #[test]
    fn counts_a_user_messages_images_and_its_thumbnails() {
        let png = |n: usize| format!("data:image/png;base64,{}", "A".repeat(n));
        let user = |images, thumbs: Option<Vec<String>>| {
            wire_item(
                &ChatItem::User {
                    id: "u".into(),
                    text: "hi".into(),
                    images,
                    thumbs,
                },
                OFF,
            )
        };
        assert_eq!(user(2, None).images, Some(2));
        assert_eq!(user(0, None).images, None);
        assert_eq!(user(25, None).images, Some(20));
        assert_eq!(user(2, Some(vec![png(8), png(12)])).thumbs, Some(2));
        assert_eq!(
            user(
                2,
                Some(vec![
                    png(8),
                    "https://evil.example/x.png".into(),
                    "data:image/svg+xml;base64,AAAA".into()
                ])
            )
            .thumbs,
            Some(1)
        );
        assert_eq!(user(2, None).thumbs, None);
        assert_eq!(user(2, Some(vec![])).thumbs, None);
    }

    #[test]
    fn offers_only_modes_that_still_ask_of_those_the_cli_has() {
        let s = wire_settings(
            Some("haiku"),
            Some("high"),
            Some("bypassPermissions"),
            &[],
            None,
        );
        assert_eq!(s.model.as_deref(), Some("haiku"));
        assert_eq!(s.effort.as_deref(), Some("high"));
        assert_eq!(s.mode, "bypassPermissions");
        assert_eq!(s.modes, ["default", "acceptEdits", "plan", "dontAsk"]);
        let agy_modes = ["default".to_owned(), "plan".to_owned()];
        let agy = wire_settings(None, None, None, &[], Some(&agy_modes));
        assert_eq!(agy.modes, ["default", "plan"]);
        assert_eq!(agy.mode, "default");
        assert_eq!(agy.model, None);
    }

    #[test]
    fn cuts_each_thumbnail_into_frames_that_fit_keeping_its_index() {
        let png = |n: usize| format!("data:image/png;base64,{}", "A".repeat(n));
        let bigp = png(IMAGE_CHUNK * 2);
        let frames = thumb_frames(
            "p1",
            "u1",
            &[png(100), "javascript:alert(1)".into(), bigp.clone()],
        );
        assert_eq!(frames.iter().filter(|f| f.index == 0).count(), 1);
        assert!(!frames.iter().any(|f| f.index == 1));
        let parts: Vec<_> = frames.iter().filter(|f| f.index == 2).collect();
        assert_eq!(parts.iter().map(|f| f.part).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(parts.iter().all(|f| f.parts == 3));
        assert_eq!(
            parts.iter().map(|f| f.data.as_str()).collect::<String>(),
            bigp
        );
        for f in frames {
            let m = ToWeb::ChatThumb(f);
            // The envelope `{"v":1,"n":…,"m":…}` adds well under 256 bytes.
            assert!(size(&m) + 256 <= PLAINTEXT_MAX);
            assert!(valid(m));
        }
        let too_big = png(IMAGE_CHUNK * THUMB_PARTS_MAX as usize);
        assert!(thumb_frames("p1", "u1", &[too_big]).is_empty());
    }

    #[test]
    fn sends_each_background_tasks_age_with_long_labels_cut() {
        let tasks = [
            BackgroundTask {
                id: "b1".into(),
                kind: TaskKind::Shell,
                label: "bun run dev".into(),
                since: 1_000,
            },
            BackgroundTask {
                id: "b2".into(),
                kind: TaskKind::Agent,
                label: "x".repeat(400),
                since: 9_000,
            },
        ];
        let w = wire_background(&tasks, 10_000);
        assert_eq!(
            w[0],
            WireTask {
                id: "b1".into(),
                kind: TaskKind::Shell,
                label: "bun run dev".into(),
                ms: 9_000
            }
        );
        assert_eq!(w[1].label.len(), 300);
        assert_eq!(w[1].ms, 1_000);
        let t = Thread {
            background: &tasks,
            ..Default::default()
        };
        let snap = snapshot("p1", &t, None, 10_000, OFF);
        assert_eq!(snap.background.as_ref(), Some(&w));
        assert!(valid(ToWeb::ChatSnapshot(snap)));
        assert_eq!(
            snapshot("p1", &Thread::default(), None, 10_000, OFF).background,
            Some(vec![])
        );
        // Lists told apart by their tasks, not their ages.
        let older: Vec<_> = tasks
            .iter()
            .cloned()
            .map(|mut x| {
                x.since -= 500;
                x
            })
            .collect();
        assert_eq!(background_key(&older), background_key(&tasks));
        assert_ne!(background_key(&tasks[1..]), background_key(&tasks));
        assert_eq!(
            background_key(&tasks[..1]),
            r#"[["b1","shell","bun run dev"]]"#
        );
    }

    fn waiting(kind: ToolKind) -> ToolItem {
        tool_item(tool(|t| {
            t.tool_kind = kind;
            t.preview = Some(WirePreview::Code {
                text: "rm -rf build".into(),
            });
            t.approval = Some(ToolApproval {
                req_id: "req-1".into(),
                can_always: true,
                at: Some(5_000),
                ..Default::default()
            });
        }))
    }

    #[test]
    fn offers_a_waiting_request_only_when_this_computer_allows_it_for_that_tool() {
        let w = |kind, a| wire_item(&ChatItem::Tool(waiting(kind)), a);
        assert_eq!(w(ToolKind::Shell, OFF).approve, None);
        let all = w(ToolKind::Shell, WebApprovals::All);
        assert_eq!(
            all.approve,
            Some(WireApprove {
                id: "req-1".into(),
                at: 5_000,
                can_always: true
            })
        );
        assert_eq!(all.tool.as_ref().unwrap().state, ToolState::Approval);
        assert_eq!(
            all.preview,
            Some(WirePreview::Code {
                text: "rm -rf build".into()
            })
        );
        assert!(valid(ToWeb::ChatUpdate(ChatUpdate::new(
            "p1",
            vec![all],
            true
        ))));
        // Files only: reads and edits, never a command, a fetch or an agent.
        assert!(w(ToolKind::Edit, WebApprovals::Files).approve.is_some());
        assert!(w(ToolKind::Read, WebApprovals::Files).approve.is_some());
        for k in [
            ToolKind::Shell,
            ToolKind::Web,
            ToolKind::Agent,
            ToolKind::Other,
        ] {
            assert!(!web_approvable(&waiting(k), WebApprovals::Files));
        }
    }

    #[test]
    fn never_offers_a_question_an_answered_request_or_one_with_no_time() {
        let q = tool(|t| {
            t.approval = Some(ToolApproval {
                questions: Some(vec![WireQuestion {
                    question: "Which?".into(),
                    header: "H".into(),
                    multi_select: false,
                    options: vec![],
                }]),
                ..waiting_approval(Some(1))
            })
        });
        assert_eq!(wire_item(&q, WebApprovals::All).approve, None);
        assert!(wire_item(&q, WebApprovals::All).ask.is_some());
        let old = tool(|t| t.approval = Some(waiting_approval(None)));
        assert_eq!(wire_item(&old, WebApprovals::All).approve, None);
        let done = tool(|t| {
            t.approval = Some(ToolApproval {
                decided: Some(ApprovalDecision::Allow),
                on: Some(None),
                ..waiting_approval(Some(1))
            })
        });
        assert_eq!(wire_item(&done, WebApprovals::All).approve, None);
    }

    #[test]
    fn says_where_an_approval_was_answered() {
        let on = |o: Option<Option<&str>>, decided| {
            wire_item(
                &tool(|t| {
                    t.output = Some("ok".into());
                    t.approval = Some(ToolApproval {
                        decided: Some(decided),
                        on: o.map(|x| x.map(str::to_owned)),
                        ..waiting_approval(Some(1))
                    });
                }),
                OFF,
            )
            .answered
        };
        assert_eq!(
            on(Some(None), ApprovalDecision::Allow),
            Some(WireAnswered {
                decision: ApprovalDecision::Allow,
                on: None
            })
        );
        assert_eq!(
            on(Some(Some("My phone")), ApprovalDecision::Deny),
            Some(WireAnswered {
                decision: ApprovalDecision::Deny,
                on: Some("My phone".into())
            })
        );
        assert_eq!(on(None, ApprovalDecision::Deny), None);
    }

    fn chat(id: usize, at: Option<f64>) -> WireChat {
        WireChat {
            pane_id: format!("c{id}"),
            title: "😀".repeat(300),
            cli: "claude".into(),
            account: "me".into(),
            busy: false,
            waiting: false,
            active_at: at,
            background: None,
        }
    }

    #[test]
    fn lists_feature_approve_only_while_approvals_from_the_web_are_on() {
        let f = |a| state("Laptop", vec![], a).features.unwrap();
        assert!(!f(OFF).contains(&"approve".to_owned()));
        assert!(f(WebApprovals::Files).contains(&"approve".to_owned()));
        assert!(f(WebApprovals::All).contains(&"answer".to_owned()));
    }

    #[test]
    fn drops_the_least_recently_active_chats_until_state_fits() {
        let projects = vec![WireProject {
            id: "w".into(),
            name: "p".into(),
            folder: Some("~/p".into()),
            chats: (0..200).map(|i| chat(i, Some(i as f64))).collect(),
            can_chat: true,
            icon: None,
        }];
        let s = state("pc", projects, OFF);
        assert!(s.more);
        let m = ToWeb::State(s.clone());
        assert!(size(&m) <= FRAME_BUDGET);
        // The newest survive; titles are cut to 200 units.
        assert_eq!(s.projects[0].chats.last().unwrap().pane_id, "c199");
        assert_eq!(s.projects[0].chats[0].title.chars().count(), 100);
        let kept = s.projects[0].chats.len();
        assert_eq!(s.projects[0].chats[0].pane_id, format!("c{}", 200 - kept));
        assert!(valid(m));
        let small = state("pc", vec![], OFF);
        assert!(!small.more);
    }

    #[test]
    fn chat_items_read_the_renderers_json() {
        let it: ChatItem = serde_json::from_value(serde_json::json!({
            "kind": "tool", "id": "t", "name": "Edit", "toolKind": "edit", "subtitle": "a.rs",
            "preview": {"type": "diff", "path": "a.rs", "before": "a", "after": "b"},
            "output": null, "isError": false,
            "approval": {"reqId": "r", "canAlways": true, "decided": "allow", "at": 7, "on": null}
        }))
        .unwrap();
        let w = wire_item(&it, WebApprovals::Files);
        assert_eq!(
            w.answered,
            Some(WireAnswered {
                decision: ApprovalDecision::Allow,
                on: None
            })
        );
        let turn: ChatItem = serde_json::from_value(serde_json::json!({
            "kind": "turn", "id": "x", "costUsd": null, "durationMs": 4200, "error": null
        }))
        .unwrap();
        assert_eq!(wire_item(&turn, OFF).text, "Done in 4s");
    }
}
