//! CLIs that speak the Agent Client Protocol (<https://agentclientprotocol.com>, version 1)
//! for the chat view: JSON-RPC lines on stdio. One adapter for all of them; what differs is a
//! row of the table in `acp/clis.rs`. The conversation is a *session*: opened once, then one
//! `session/prompt` request per message, whose answer is the turn's end.
//!
//! We offer no file or terminal methods: the CLI uses its own tools and asks through
//! `session/request_permission`. One turn runs at a time (the CLIs disagree on a second
//! prompt: some cancel the first), so messages and settings wait here for the running one.

pub mod clis;
mod settings;
pub mod tools;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};

use crate::adapter::{ArgsOptions, ChatAdapter, Decoded};
use crate::attach::image_files;
use crate::json::{first_line, get, js_string, now_ms, objects, random_token, s};
use crate::types::{
    ApprovalDecision, ChatAnswers, ChatCommand, ChatControls, ChatEvent, ChatImage, ChatMode,
    ChatQuestion, ChatQuestionOption, LiveControls, NoticeLevel, ToolKind, ToolPreview, TurnUsage,
};
use clis::{ask_first, AcpCli};
use settings::{Change, Settings};
use tools::{result_of, todos, AcpCard, AcpTool};

/// The protocol version spoken here.
const VERSION: u64 = 1;
/// What an agent answers when nobody is signed in.
const AUTH_REQUIRED: i64 = -32000;
const NO_METHOD: i64 = -32601;

/// What a request of ours was, for its answer.
#[derive(Serialize, Deserialize)]
enum Asked {
    Initialize,
    New,
    Load,
    Prompt,
    Change(Change),
}

/// A message not sent yet.
#[derive(Serialize, Deserialize)]
struct Message {
    text: String,
    images: Vec<ChatImage>,
}

#[derive(Serialize, Deserialize)]
struct Turn {
    /// When, in ms: a window opened later can end it.
    began: i64,
    /// Stop was asked.
    stopped: bool,
    /// The error its log lines told.
    error: Option<String>,
}

/// A permission request the agent waits on.
#[derive(Serialize, Deserialize)]
struct Pending {
    id: Value,
    allow: Option<String>,
    always: Option<String>,
    deny: Option<String>,
    /// A question's answers: what each is called, and its option.
    answers: Vec<(String, String)>,
}

/// Input, output, cache read and cache write tokens.
type Tokens = [u64; 4];

/// The adapter for one process.
#[derive(Serialize, Deserialize)]
pub struct AcpAdapter {
    #[serde(serialize_with = "cli_name", deserialize_with = "cli_named")]
    cli: &'static AcpCli,
    cwd: PathBuf,
    /// Ids of ours differ between processes, as a thread outlives them.
    token: String,
    seq: u64,
    asked: HashMap<u64, Asked>,
    /// The conversation to carry on.
    resume: Option<String>,
    memory: Option<String>,
    initialized: bool,
    takes_images: bool,
    session: Option<String>,
    /// `session/new` or `session/load` (or `initialize`) is not answered yet.
    opening: bool,
    settings: Settings,
    queue: VecDeque<Message>,
    /// Stop was asked while messages waited: they are gone, and the view must be told.
    dropped: bool,
    turn: Option<Turn>,
    pending: Vec<(String, Pending)>,
    tools: HashMap<String, AcpTool>,
    /// Tools shown, in order, with the card last shown.
    shown: Vec<(String, AcpCard)>,
    /// The text block being written: reasoning or answer, and the agent's id for it.
    block: Option<(bool, String)>,
    blocks: u64,
    commands: Vec<ChatCommand>,
    /// The process's count so far, for a CLI that adds up.
    used: Tokens,
}

fn cli_name<S: Serializer>(cli: &&'static AcpCli, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(cli.cli)
}

fn cli_named<'de, D: Deserializer<'de>>(d: D) -> Result<&'static AcpCli, D::Error> {
    let name = String::deserialize(d)?;
    clis::acp_cli(&name).ok_or_else(|| serde::de::Error::custom("no such CLI"))
}

impl AcpAdapter {
    pub fn new(cli: &'static AcpCli) -> Self {
        AcpAdapter {
            cli,
            cwd: PathBuf::new(),
            token: random_token(),
            seq: 0,
            asked: HashMap::new(),
            resume: None,
            memory: None,
            initialized: false,
            takes_images: false,
            session: None,
            opening: false,
            settings: Settings::default(),
            queue: VecDeque::new(),
            dropped: false,
            turn: None,
            pending: Vec::new(),
            tools: HashMap::new(),
            shown: Vec::new(),
            block: None,
            blocks: 0,
            commands: Vec::new(),
            used: [0; 4],
        }
    }

    fn request(&mut self, what: Asked, method: &str, params: Value) -> Value {
        self.seq += 1;
        self.asked.insert(self.seq, what);
        json!({ "jsonrpc": "2.0", "id": self.seq, "method": method, "params": params })
    }

    /// The next step to an open session.
    fn open(&mut self) -> Value {
        self.opening = true;
        if !self.initialized {
            // `fs` and `terminal` stay off: the agent then reads, writes and runs by itself,
            // under its own permission rules.
            let mut caps = json!({
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false,
            });
            if let Ok(meta) = serde_json::from_str::<Value>(self.cli.meta) {
                caps["_meta"] = meta;
            }
            let params = json!({
                "protocolVersion": VERSION,
                "clientCapabilities": caps,
                "clientInfo": {
                    "name": "wraithgrid",
                    "title": "Wraithgrid",
                    "version": "1",
                },
            });
            return self.request(Asked::Initialize, "initialize", params);
        }
        let mut params = json!({ "cwd": self.cwd.to_string_lossy(), "mcpServers": [] });
        match self.resume.clone() {
            Some(id) => {
                params["sessionId"] = id.into();
                self.request(Asked::Load, "session/load", params)
            }
            None => self.request(Asked::New, "session/new", params),
        }
    }

    /// What can go now: a changed setting, else the next message. Nothing while a turn runs or
    /// an answer that decides it is out.
    fn next(&mut self) -> Option<Value> {
        let session = self.session.clone()?;
        if self.opening || self.turn.is_some() || self.settings.waiting() {
            return None;
        }
        if let Some((change, method, mut params)) = self.settings.next() {
            params["sessionId"] = session.into();
            return Some(self.request(Asked::Change(change), method, params));
        }
        let m = self.queue.pop_front()?;
        let prompt = self.prompt(m);
        self.turn = Some(Turn {
            began: now_ms(),
            stopped: false,
            error: None,
        });
        self.block = None;
        let params = json!({ "sessionId": session, "prompt": prompt });
        Some(self.request(Asked::Prompt, "session/prompt", params))
    }

    /// [`next`](Self::next) from the output side, where the view can be told too.
    fn go_on(&mut self, out: &mut Decoded) {
        for notice in self.settings.take_notices() {
            out.events.push(notice);
        }
        if std::mem::take(&mut self.dropped) && self.turn.is_none() {
            out.events.extend(crate::session::interrupted_events());
        }
        if let Some(line) = self.next() {
            out.replies.push(line);
            if self.turn.is_some() {
                // A message that waited: its turn starts now.
                out.events.push(ChatEvent::Busy { busy: true });
            }
        }
        for notice in self.settings.take_notices() {
            out.events.push(notice);
        }
    }

    fn prompt(&mut self, m: Message) -> Vec<Value> {
        let mut text = m.text;
        // A slash command must lead its message; the memory waits for the next one.
        if !text.trim_start().starts_with('/') {
            if let Some(memory) = self.memory.take() {
                text = [memory, text]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
            }
        }
        let mut blocks = Vec::new();
        if self.takes_images {
            blocks.extend(m.images.iter().map(
                |i| json!({ "type": "image", "mimeType": i.media_type.as_str(), "data": i.data }),
            ));
        } else {
            for f in image_files(&m.images, now_ms()) {
                text.push_str(&format!("\n{}", f.display()));
            }
        }
        if !text.is_empty() || blocks.is_empty() {
            blocks.insert(0, json!({ "type": "text", "text": text }));
        }
        blocks
    }

    fn capabilities(&self) -> ChatEvent {
        ChatEvent::Capabilities {
            models: self.settings.models(),
            account: None,
            commands: Some(self.commands.clone()),
        }
    }

    fn sign_in(&self) -> String {
        t!("{cli} is not signed in for this account. Use Login on the Accounts page, then Restart in this chat's menu.", cli = self.cli.label)
    }

    /// An answer to one of our requests.
    fn answered(&mut self, msg: &Value, out: &mut Decoded) {
        let id = get(msg, "id").as_u64();
        let Some(what) = id.and_then(|id| self.asked.remove(&id)) else {
            return;
        };
        let r = get(msg, "result");
        let error = get(msg, "error");
        let error = error.is_object().then(|| {
            let auth = get(error, "code").as_i64() == Some(AUTH_REQUIRED);
            (
                auth,
                if auth {
                    self.sign_in()
                } else {
                    error_text(error, self.cli.label)
                },
            )
        });
        match (what, error) {
            (Asked::Initialize, None) => {
                self.initialized = true;
                let caps = get(r, "agentCapabilities");
                self.takes_images =
                    get(get(caps, "promptCapabilities"), "image") == &Value::Bool(true);
                if get(caps, "loadSession") != &Value::Bool(true) && self.resume.is_some() {
                    self.resume = None;
                    out.events.push(info(t!(
                        "{cli} can't carry on a conversation here; started a new one.",
                        cli = self.cli.label
                    )));
                }
                out.replies.push(self.open());
            }
            (Asked::Load, Some((false, why))) => {
                // A conversation it no longer has: start a new one rather than fail.
                out.events.push(info(t!(
                    "Could not resume ({why}); started a new conversation.",
                    why = first_line(&why)
                )));
                self.resume = None;
                out.replies.push(self.open());
            }
            (Asked::Initialize | Asked::New | Asked::Load, Some((_, why))) => {
                self.opening = false;
                self.dropped = false;
                if self.queue.is_empty() {
                    out.events.push(ChatEvent::Notice {
                        level: NoticeLevel::Error,
                        text: why,
                    });
                } else {
                    // What was asked can't be: said as its turn's end. The next message tries
                    // again.
                    self.queue.clear();
                    self.turn_end(out, Some(why), None, None);
                }
            }
            (what @ (Asked::New | Asked::Load), None) => self.opened(what, r, out),
            (Asked::Change(change), error) => {
                let failed = error.map(|(_, why)| why);
                out.events.extend(self.settings.answered(change, r, failed));
                out.events.push(self.capabilities());
            }
            (Asked::Prompt, error) => self.prompt_done(r, error.map(|(_, why)| why), out),
        }
    }

    fn opened(&mut self, what: Asked, r: &Value, out: &mut Decoded) {
        let id = match what {
            Asked::Load => self.resume.clone().unwrap_or_default(),
            _ => s(r, "sessionId").to_string(),
        };
        self.opening = false;
        let resumed = matches!(what, Asked::Load);
        if resumed {
            // The conversation knows it already.
            self.memory = None;
        }
        self.settings.opened(r, resumed);
        self.resume = Some(id.clone());
        self.session = Some(id.clone());
        out.events.push(ChatEvent::Session {
            id,
            model: self.settings.model(),
            terminal_only: None,
        });
        out.events.push(ChatEvent::Controls {
            controls: ChatControls {
                live: LiveControls {
                    interrupt: true,
                    model: true,
                    mode: self.modes_live(),
                },
                modes: self.settings.modes(),
                approvals: true,
            },
        });
        // One it doesn't have (another CLI's "Auto") became the careful one.
        out.events.push(ChatEvent::Mode {
            mode: self.settings.mode(),
        });
        out.events.push(self.capabilities());
    }

    fn prompt_done(&mut self, r: &Value, error: Option<String>, out: &mut Decoded) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        let stop = s(r, "stopReason");
        let cancelled = stop == "cancelled" || turn.stopped;
        self.end_open_steps(cancelled, out);
        if cancelled {
            out.events.push(info(if turn.stopped {
                "Interrupted".into()
            } else {
                // opencode ends a turn at a refused step.
                t!("{cli} ended its turn.", cli = self.cli.label)
            }));
        }
        let error = error.or(turn.error).or_else(|| {
            Some(match stop {
                "max_tokens" => t!("The answer reached the model's length limit.").to_string(),
                "max_turn_requests" => {
                    t!("{cli} reached its limit of steps.", cli = self.cli.label)
                }
                "refusal" => t!("The model refused to go on.").to_string(),
                _ => return None,
            })
        });
        let usage = self.usage(get(r, "usage"));
        let took = (now_ms() - turn.began).max(0) as f64;
        // A stop that shows as an error ("aborted") is still a stop.
        let error = error.filter(|_| !turn.stopped);
        self.turn_end(out, error, Some(took), usage);
    }

    fn turn_end(
        &mut self,
        out: &mut Decoded,
        error: Option<String>,
        duration_ms: Option<f64>,
        usage: Option<TurnUsage>,
    ) {
        out.events.push(ChatEvent::TurnEnd {
            cost_usd: None,
            duration_ms,
            error,
            usage,
        });
        out.events.push(ChatEvent::Busy { busy: false });
    }

    /// What the turn leaves open: not every agent says a stopped tool's end, and a request
    /// dropped by Stop must not stay answerable.
    fn end_open_steps(&mut self, cancelled: bool, out: &mut Decoded) {
        self.block = None;
        for (req_id, _) in self.pending.drain(..) {
            out.events.push(ChatEvent::ApprovalDone {
                req_id,
                decision: ApprovalDecision::Deny,
                answers: None,
            });
        }
        for (id, _) in self.shown.drain(..) {
            if self.tools.get(&id).is_some_and(|t| !t.done) {
                out.events.push(ChatEvent::ToolResult {
                    id,
                    output: if cancelled { "Stopped" } else { "" }.into(),
                    is_error: cancelled,
                });
            }
        }
        self.tools.clear();
    }

    /// The turn's tokens. Agents count cached input inside the input or beside it; the total
    /// says which.
    fn usage(&mut self, u: &Value) -> Option<TurnUsage> {
        let n = |key: &str| get(u, key).as_u64().unwrap_or(0);
        let (input, answer) = (n("inputTokens"), n("outputTokens"));
        let (read, write) = (n("cachedReadTokens"), n("cachedWriteTokens"));
        let beside = n("totalTokens") >= input + answer + read + write;
        // Reasoning is output the model generated, told beside the answer's.
        let output = answer + n("thoughtTokens");
        let mut now = [input, output, read, write];
        if !beside {
            now[0] = input.saturating_sub(read + write);
        }
        if self.cli.usage_adds_up && u.is_object() {
            let before = std::mem::replace(&mut self.used, now);
            for (x, b) in now.iter_mut().zip(before) {
                *x = x.saturating_sub(b);
            }
        }
        (now != [0; 4]).then(|| TurnUsage {
            model: self.settings.model(),
            cost_usd: None,
            input: now[0],
            output: now[1],
            cache_read: now[2],
            cache_write: now[3],
        })
    }

    /// Shows a tool's card when it says something new.
    fn show(&mut self, id: &str, out: &mut Decoded) {
        let Some(card) = self.tools.get(id).map(AcpTool::card) else {
            return;
        };
        self.block = None;
        match self.shown.iter_mut().find(|(x, _)| x == id) {
            Some((_, last)) if *last == card => return,
            Some((_, last)) => *last = card.clone(),
            None => self.shown.push((id.into(), card.clone())),
        }
        out.events.push(ChatEvent::Tool {
            id: id.into(),
            name: card.name,
            kind: card.kind,
            subtitle: card.subtitle,
            preview: card.preview,
        });
    }

    /// Something happened in the session.
    fn update(&mut self, u: &Value, out: &mut Decoded) {
        match s(u, "sessionUpdate") {
            "available_commands_update" => {
                self.commands = commands_of(objects(u, "availableCommands"));
                if self.session.is_some() {
                    out.events.push(self.capabilities());
                }
                return;
            }
            "config_option_update" | "current_mode_update" => {
                let mode = self.settings.told(u);
                if self.session.is_some() {
                    out.events.extend(mode);
                    out.events.push(self.capabilities());
                }
                return;
            }
            _ => {}
        }
        if self.session.is_none() {
            // A resumed conversation told again: the view has it.
            return;
        }
        match s(u, "sessionUpdate") {
            "agent_message_chunk" => self.text(u, false, out),
            "agent_thought_chunk" => self.text(u, true, out),
            "tool_call" => {
                let id = s(u, "toolCallId").to_string();
                self.tools.entry(id.clone()).or_default().update(u);
                self.show(&id, out);
                self.finish(&id, u, out);
            }
            "tool_call_update" => {
                let id = s(u, "toolCallId").to_string();
                // Told after its turn ended: that card is closed.
                if self.turn.is_none() && !self.tools.contains_key(&id) {
                    return;
                }
                self.tools.entry(id.clone()).or_default().update(u);
                self.show(&id, out);
                self.finish(&id, u, out);
            }
            "plan" => {
                let items = todos(objects(u, "entries"));
                if !items.is_empty() {
                    self.block = None;
                    // One card a turn, kept up to date.
                    let id = format!("plan-{}-{}", self.token, self.seq);
                    out.events.push(ChatEvent::Tool {
                        id: id.clone(),
                        name: "Todo".into(),
                        kind: ToolKind::Todo,
                        subtitle: String::new(),
                        preview: Some(ToolPreview::Todos { items }),
                    });
                    out.events.push(ChatEvent::ToolResult {
                        id,
                        output: String::new(),
                        is_error: false,
                    });
                }
            }
            "usage_update" => {
                if let Some(tokens) = get(u, "used").as_u64().filter(|n| *n > 0) {
                    let window = get(u, "size").as_u64().filter(|n| *n > 0);
                    out.events.push(ChatEvent::Context { tokens, window });
                }
            }
            _ => {}
        }
    }

    /// A call that says it ended gets its result, once.
    fn finish(&mut self, id: &str, u: &Value, out: &mut Decoded) {
        let Some(tool) = self.tools.get_mut(id) else {
            return;
        };
        if tool.done || !matches!(s(u, "status"), "completed" | "failed") {
            return;
        }
        tool.done = true;
        let (mut output, is_error) = result_of(u);
        if tool.card().kind == ToolKind::Todo && !is_error {
            // The list again, as JSON.
            output.clear();
        }
        out.events.push(ChatEvent::ToolResult {
            id: id.into(),
            output,
            is_error,
        });
    }

    fn text(&mut self, u: &Value, thinking: bool, out: &mut Decoded) {
        let content = get(u, "content");
        let (text, message) = (s(content, "text"), s(u, "messageId"));
        if text.is_empty() {
            return;
        }
        let mode = text.strip_prefix("[MODE_UPDATE] ");
        if let (true, false, Some(mode)) = (self.cli.modes_in_text, thinking, mode) {
            let told = self.settings.told(&json!({ "currentModeId": mode.trim() }));
            out.events.extend(told);
            return;
        }
        if self.cli.logs_in_text && !thinking && message.is_empty() {
            if let Some(why) = text.strip_prefix("Error: ") {
                match &mut self.turn {
                    Some(t) => t.error = Some(why.trim().into()),
                    None => out.events.push(ChatEvent::Notice {
                        level: NoticeLevel::Error,
                        text: why.trim().into(),
                    }),
                }
                return;
            }
            let note = ["Info: ", "Warning: "]
                .into_iter()
                .find_map(|p| text.strip_prefix(p));
            if let Some(note) = note {
                let note = note.trim();
                // "Interrupted" says it; so does the card of a file it names.
                let known = self.turn.as_ref().is_some_and(|t| t.stopped)
                    || self.shown.iter().any(|(_, c)| c.subtitle == note);
                if !known {
                    out.events.push(info(note.into()));
                }
                return;
            }
        }
        let block = (thinking, message.to_string());
        if self.block.as_ref() != Some(&block) {
            self.block = Some(block);
            self.blocks += 1;
        }
        let id = format!("{}-{}", self.token, self.blocks);
        let delta = text.to_string();
        out.events.push(if thinking {
            ChatEvent::Thinking { id, delta }
        } else {
            ChatEvent::Text { id, delta }
        });
    }

    /// A request the agent waits on.
    fn asks(&mut self, method: &str, msg: &Value, out: &mut Decoded) {
        let id = get(msg, "id").clone();
        if method != "session/request_permission" {
            // Something we didn't offer: say no, or it waits for ever.
            out.replies.push(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": NO_METHOD, "message": "Not supported by Wraithgrid" }
            }));
            return;
        }
        if self.turn.as_ref().is_none_or(|t| t.stopped) {
            out.replies.push(choose(&id, None));
            return;
        }
        let p = get(msg, "params");
        let (call, options) = (get(p, "toolCall"), objects(p, "options"));
        let of_kind = |kind: &str| {
            let mut same = options.iter().filter(|o| s(o, "kind") == kind);
            same.next().map(|o| s(o, "optionId").to_string())
        };
        let picks: Vec<&&Value> = options
            .iter()
            .filter(|o| s(o, "kind") == "allow_once")
            .collect();
        let (allow, always) = (of_kind("allow_once"), of_kind("allow_always"));
        let deny = of_kind("reject_once").or_else(|| of_kind("reject_always"));
        // Several ways to say yes: a question, which only the user can answer.
        let question = picks.len() > 1;

        let tool_id = s(call, "toolCallId").to_string();
        let tool = self.tools.entry(tool_id.clone()).or_default();
        tool.fill(call);
        let alone = match self.settings.mode() {
            ChatMode::BypassPermissions => !question && !tool.switches_mode(),
            ChatMode::AcceptEdits => !question && tool.edits_inside(call, &self.cwd),
            _ => false,
        };
        let card = tool.card();
        self.show(&tool_id, out);
        if let (true, Some(option)) = (alone, &allow) {
            out.replies.push(choose(&id, Some(option)));
            return;
        }
        let title = Some(s(call, "title"))
            .filter(|t| !t.is_empty())
            .unwrap_or(&card.name)
            .to_string();
        let questions = question.then(|| {
            vec![ChatQuestion {
                question: title,
                header: String::new(),
                multi_select: false,
                options: picks
                    .iter()
                    .map(|o| ChatQuestionOption {
                        label: s(o, "name").into(),
                        description: String::new(),
                    })
                    .collect(),
            }]
        });
        let answers = if question {
            picks
                .iter()
                .map(|o| (s(o, "name").into(), s(o, "optionId").into()))
                .collect()
        } else {
            Vec::new()
        };
        let req_id = format!("{}-{}", self.token, js_string(Some(&id)));
        out.events.push(ChatEvent::Approval {
            req_id: req_id.clone(),
            tool_id: Some(tool_id).filter(|t| !t.is_empty()),
            name: card.name,
            subtitle: card.subtitle,
            preview: card.preview,
            can_always: always.is_some() && !question,
            questions,
        });
        self.pending.push((
            req_id,
            Pending {
                id,
                allow,
                always,
                deny,
                answers,
            },
        ));
    }
}

impl ChatAdapter for AcpAdapter {
    fn config_dir_var(&self) -> Option<&'static str> {
        self.cli.config_dir_var
    }

    /// `continue_last` is not told apart from a new conversation: the protocol resumes by id
    /// only, and the app always has the id.
    fn args(&mut self, o: &ArgsOptions) -> Vec<String> {
        self.resume = o.session_id.clone();
        self.memory = o.memory.clone();
        self.settings = Settings::wanted(self.cli.label, o.model.clone(), o.effort.clone(), o.mode);
        self.cli.args.iter().map(|a| a.to_string()).collect()
    }

    fn prepare(&mut self, cwd: &Path, env: &mut BTreeMap<String, String>) {
        // The protocol wants it absolute.
        self.cwd = std::path::absolute(cwd).unwrap_or_else(|_| cwd.into());
        if self.cli.asks_by_config {
            ask_first(env, self.settings.mode());
        }
    }

    fn modes_live(&self) -> bool {
        !self.cli.asks_by_config
    }

    fn leaves_tools(&self) -> bool {
        true
    }

    fn hello(&mut self) -> Vec<Value> {
        vec![self.open()]
    }

    fn user(&mut self, text: &str, images: &[ChatImage]) -> Option<Value> {
        self.queue.push_back(Message {
            text: text.into(),
            images: images.to_vec(),
        });
        if self.session.is_none() && !self.opening {
            // Opening failed before (not signed in?): once more.
            return Some(self.open());
        }
        self.next()
    }

    fn interrupt(&mut self) -> Option<Value> {
        self.dropped = !self.queue.is_empty() && self.turn.is_none();
        self.queue.clear();
        let turn = self.turn.as_mut()?;
        turn.stopped = true;
        let mut lines = vec![json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": { "sessionId": self.session },
        })];
        // The protocol wants these answered; the view hears of them at the turn's end.
        lines.extend(
            self.pending
                .iter()
                .filter(|(_, p)| !p.id.is_null())
                .map(|(_, p)| choose(&p.id, None)),
        );
        for (_, p) in &mut self.pending {
            p.id = Value::Null;
        }
        Some(Value::Array(lines))
    }

    fn set_model(&mut self, model: &str) -> Option<Value> {
        self.settings.want_model(model);
        Some(self.next().unwrap_or(Value::Null))
    }

    fn set_mode(&mut self, mode: ChatMode) -> Option<Value> {
        if !self.settings.modes().contains(&mode) {
            return None;
        }
        if self.cli.asks_by_config {
            // It starts again for it. Meanwhile a stricter one counts at once; a looser one
            // not, as this process asks where the user's own rules may say no.
            if matches!(mode, ChatMode::Default | ChatMode::Plan) {
                self.settings.want_mode(mode);
            }
            return None;
        }
        self.settings.want_mode(mode);
        Some(self.next().unwrap_or(Value::Null))
    }

    fn answer(
        &mut self,
        req_id: &str,
        decision: ApprovalDecision,
        answers: Option<&ChatAnswers>,
    ) -> Option<Value> {
        let at = self
            .pending
            .iter()
            .position(|(id, p)| id == req_id && !p.id.is_null())?;
        let (_, p) = self.pending.remove(at);
        let option = match decision {
            ApprovalDecision::Deny => p.deny,
            ApprovalDecision::Always => p.always.or(p.allow),
            ApprovalDecision::Allow if p.answers.is_empty() => p.allow,
            ApprovalDecision::Allow => {
                let said = answers.and_then(|a| a.values().next()).cloned();
                let said = said.unwrap_or_default();
                match p.answers.iter().find(|(label, _)| *label == said) {
                    Some((_, option)) => Some(option.clone()),
                    None => {
                        // An answer of their own: none of the options, so it goes as the next
                        // message.
                        if !said.is_empty() {
                            self.queue.push_back(Message {
                                text: said,
                                images: Vec::new(),
                            });
                        }
                        p.deny
                    }
                }
            }
        };
        Some(choose(&p.id, option.as_deref()))
    }

    fn decode(&mut self, msg: &Value) -> Decoded {
        let mut out = Decoded::default();
        let method = s(msg, "method");
        let asks = msg.get("id").is_some();
        if method.is_empty() {
            self.answered(msg, &mut out);
        } else if asks {
            self.asks(method, msg, &mut out);
        } else if method == "session/update" {
            let p = get(msg, "params");
            // opencode tells of its sub-agents' sessions too.
            let ours = self
                .session
                .as_deref()
                .or(self.resume.as_deref())
                .is_none_or(|id| id == s(p, "sessionId"));
            if ours {
                self.update(get(p, "update"), &mut out);
            }
        }
        self.go_on(&mut out);
        out
    }

    fn holds_message(&self) -> bool {
        !self.queue.is_empty()
    }

    fn save(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) -> bool {
        let Ok(mut a) = Self::deserialize(saved) else {
            return false;
        };
        // Another CLI's state: this process isn't it.
        if a.cli.cli != self.cli.cli {
            return false;
        }
        a.settings.of_cli(a.cli.label);
        *self = a;
        true
    }
}

fn info(text: String) -> ChatEvent {
    ChatEvent::Notice {
        level: NoticeLevel::Info,
        text,
    }
}

/// The answer to a permission request; None: it was not answered.
fn choose(id: &Value, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(o) => json!({ "outcome": "selected", "optionId": o }),
        None => json!({ "outcome": "cancelled" }),
    };
    json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": outcome } })
}

/// An error answer for people: the part that says what happened.
fn error_text(error: &Value, label: &str) -> String {
    let message = s(error, "message").trim();
    // Gemini passes on the service's own JSON.
    if let Ok(inner) = serde_json::from_str::<Value>(message) {
        let said = s(get(&inner, "error"), "message");
        if !said.is_empty() {
            return said.into();
        }
    }
    let data = get(error, "data");
    let said = message
        .strip_prefix("Internal error")
        .map_or(message, |rest| rest.trim_start_matches(':').trim());
    [said, s(data, "details"), s(data, "message"), message]
        .into_iter()
        .find(|t| !t.is_empty())
        .map_or_else(
            || t!("{label} refused a request.", label = label),
            String::from,
        )
}

/// The agent's commands for the `/` menu. A sub-command ("memory show") is told in its
/// parent's hint, as a name has no spaces.
fn commands_of(list: Vec<&Value>) -> Vec<ChatCommand> {
    let mut subs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for c in list {
        let name = s(c, "name").trim_start_matches('/');
        match name.split_once(' ') {
            Some((parent, sub)) => subs.entry(parent).or_default().push(sub),
            None if name.is_empty() || !seen.insert(name) => {}
            None => out.push(ChatCommand {
                name: name.into(),
                description: s(c, "description").into(),
                argument_hint: s(get(c, "input"), "hint").into(),
                ..ChatCommand::default()
            }),
        }
    }
    for c in &mut out {
        if let (true, Some(subs)) = (c.argument_hint.is_empty(), subs.get(c.name.as_str())) {
            c.argument_hint = format!("[{}]", subs.join("|"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Gemini chat in `mode`, a turn running.
    fn chat(mode: ChatMode, cwd: &Path) -> AcpAdapter {
        let mut a = AcpAdapter::new(clis::acp_cli("gemini").unwrap());
        a.args(&ArgsOptions {
            mode: Some(mode),
            ..ArgsOptions::default()
        });
        a.prepare(cwd, &mut BTreeMap::new());
        a.hello();
        a.decode(&json!({ "id": 1, "result": { "agentCapabilities": { "loadSession": true } } }));
        a.decode(&json!({ "id": 2, "result": { "sessionId": "s" } }));
        a.user("go", &[]).unwrap();
        a
    }

    fn ask(a: &mut AcpAdapter, call: Value, kinds: &[&str]) -> Decoded {
        let options: Vec<Value> = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| json!({ "optionId": format!("{k}{i}"), "name": k, "kind": k }))
            .collect();
        a.decode(
            &json!({ "id": 9, "method": "session/request_permission", "params": {
            "sessionId": "s", "toolCall": call, "options": options
        } }),
        )
    }

    fn edit(path: &Path) -> Value {
        json!({ "toolCallId": "t", "title": "x", "kind": "edit", "content": [
            { "type": "diff", "path": path, "oldText": "a", "newText": "b" }
        ] })
    }

    const YES_NO: [&str; 2] = ["allow_once", "reject_once"];

    #[test]
    fn only_what_the_mode_allows_goes_unasked() {
        let dir = tempfile::tempdir().unwrap();
        let (here, there) = (dir.path().join("a.rs"), dir.path().join("../a.rs"));
        let run = json!({ "toolCallId": "t", "title": "ls", "kind": "execute" });
        let leave_plan = json!({ "toolCallId": "t", "title": "Go", "kind": "switch_mode" });
        for (mode, call, unasked) in [
            (ChatMode::Default, edit(&here), false),
            (ChatMode::Plan, edit(&here), false),
            (ChatMode::AcceptEdits, edit(&here), true),
            (ChatMode::AcceptEdits, edit(&there), false),
            (ChatMode::AcceptEdits, run.clone(), false),
            (ChatMode::BypassPermissions, run, true),
            (ChatMode::BypassPermissions, edit(&there), true),
            (ChatMode::BypassPermissions, leave_plan, false),
        ] {
            let out = ask(&mut chat(mode, dir.path()), call.clone(), &YES_NO);
            let asked = out
                .events
                .iter()
                .any(|e| matches!(e, ChatEvent::Approval { .. }));
            assert_eq!(
                (asked, out.replies.len()),
                (!unasked, unasked as usize),
                "{mode:?} {call}"
            );
        }
        // A question is never answered for the user.
        let q = json!({ "toolCallId": "q", "title": "Which?", "kind": "other" });
        let two = ["allow_once", "allow_once", "reject_once"];
        let out = ask(&mut chat(ChatMode::BypassPermissions, dir.path()), q, &two);
        assert!(out.replies.is_empty());
    }

    #[test]
    fn a_request_that_offers_no_yes_is_not_answered_with_one() {
        let dir = tempfile::tempdir().unwrap();
        let call = edit(&dir.path().join("a.rs"));
        let mut a = chat(ChatMode::BypassPermissions, dir.path());
        let out = ask(&mut a, call, &["reject_once"]);
        let Some(ChatEvent::Approval { req_id, .. }) = out.events.last() else {
            panic!("{:?}", out.events);
        };
        let line = a.answer(req_id, ApprovalDecision::Allow, None).unwrap();
        assert_eq!(line["result"]["outcome"]["outcome"], "cancelled");
        assert_eq!(a.answer(req_id, ApprovalDecision::Allow, None), None);
    }

    #[test]
    fn a_mode_that_needs_a_restart_only_tightens_the_running_process() {
        let run = json!({ "toolCallId": "t", "title": "ls", "kind": "execute" });
        for (from, to, unasked) in [
            (ChatMode::Default, ChatMode::BypassPermissions, false),
            (ChatMode::BypassPermissions, ChatMode::Default, false),
            (
                ChatMode::BypassPermissions,
                ChatMode::BypassPermissions,
                true,
            ),
        ] {
            let mut a = AcpAdapter::new(clis::acp_cli("opencode").unwrap());
            a.args(&ArgsOptions {
                mode: Some(from),
                ..ArgsOptions::default()
            });
            a.hello();
            a.decode(&json!({ "id": 1, "result": {} }));
            a.decode(&json!({ "id": 2, "result": { "sessionId": "s" } }));
            a.user("go", &[]).unwrap();
            assert_eq!(a.set_mode(to), None);
            let out = ask(&mut a, run.clone(), &YES_NO);
            assert_eq!(!out.replies.is_empty(), unasked, "{from:?} to {to:?}");
        }
    }

    #[test]
    fn tokens_are_counted_once() {
        let usage = |cli: &str, u: Value| {
            let u = AcpAdapter::new(clis::acp_cli(cli).unwrap())
                .usage(&u)
                .unwrap();
            (u.input, u.output, u.cache_read)
        };
        // Cached input inside the input, reasoning in neither (gemini); all beside (opencode).
        let gemini = json!({ "inputTokens": 1200, "outputTokens": 30, "thoughtTokens": 5,
            "cachedReadTokens": 200, "totalTokens": 1230 });
        assert_eq!(usage("gemini", gemini), (1000, 35, 200));
        let opencode = json!({ "inputTokens": 1000, "outputTokens": 30, "thoughtTokens": 5,
            "cachedReadTokens": 200, "totalTokens": 1235 });
        assert_eq!(usage("opencode", opencode), (1000, 35, 200));
    }

    #[test]
    fn stop_drops_what_waits() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = chat(ChatMode::Default, dir.path());
        let out = ask(&mut a, edit(&dir.path().join("a.rs")), &YES_NO);
        let Some(ChatEvent::Approval { req_id, .. }) = out.events.last().cloned() else {
            panic!("{:?}", out.events);
        };
        assert_eq!(a.user("next", &[]), None);
        let lines = a.interrupt().unwrap();
        assert_eq!(lines[0]["method"], "session/cancel");
        assert_eq!(lines[1]["result"]["outcome"]["outcome"], "cancelled");
        // Too late for an answer, and one asked after it is refused.
        assert_eq!(a.answer(&req_id, ApprovalDecision::Allow, None), None);
        let late = ask(&mut a, edit(&dir.path().join("a.rs")), &YES_NO);
        assert_eq!(late.replies[0]["result"]["outcome"]["outcome"], "cancelled");
        let end = a.decode(&json!({ "id": 3, "result": { "stopReason": "cancelled" } }));
        assert!(end.replies.is_empty(), "the waiting message is gone");
        assert!(end
            .events
            .iter()
            .any(|e| matches!(e, ChatEvent::ApprovalDone { req_id: r, .. } if *r == req_id)));
    }

    #[test]
    fn stop_before_the_session_is_open() {
        let mut a = AcpAdapter::new(clis::acp_cli("gemini").unwrap());
        a.args(&ArgsOptions::default());
        a.hello();
        assert_eq!(a.user("go", &[]), None);
        assert_eq!(a.interrupt(), None);
        let out = a.decode(&json!({ "id": 1, "result": {} }));
        assert!(out
            .events
            .iter()
            .any(|e| matches!(e, ChatEvent::Busy { busy: false })));
        let out = a.decode(&json!({ "id": 2, "result": { "sessionId": "s" } }));
        assert!(out.replies.is_empty());
    }

    #[test]
    fn unknown_requests_are_refused_and_other_sessions_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = chat(ChatMode::Default, dir.path());
        for method in [
            "fs/write_text_file",
            "terminal/create",
            "elicitation/create",
        ] {
            let out = a.decode(&json!({ "id": 5, "method": method, "params": {} }));
            assert_eq!(out.replies[0]["error"]["code"], NO_METHOD);
        }
        let chunk = |session: &str| {
            json!({ "method": "session/update", "params": { "sessionId": session, "update": {
                "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "x" }
            } } })
        };
        assert!(a.decode(&chunk("child")).events.is_empty());
        assert_eq!(a.decode(&chunk("s")).events.len(), 1);
    }

    #[test]
    fn a_model_it_no_longer_has_is_said() {
        let mut a = AcpAdapter::new(clis::acp_cli("copilot").unwrap());
        a.args(&ArgsOptions {
            model: Some("gone".into()),
            ..ArgsOptions::default()
        });
        a.hello();
        a.decode(&json!({ "id": 1, "result": {} }));
        let out = a.decode(
            &json!({ "id": 2, "result": { "sessionId": "s", "configOptions": [
            { "id": "model", "category": "model", "currentValue": "m",
              "options": [{ "value": "m", "name": "M" }] },
            { "id": "allow_all", "category": "permissions", "currentValue": "on",
              "options": [{ "value": "off", "name": "Off" }, { "value": "on", "name": "On" }] }
        ] } }),
        );
        assert!(out.events.iter().any(
            |e| matches!(e, ChatEvent::Notice { text, .. } if text.contains("Copilot CLI has no model gone"))
        ));
        // The user's own "approve everything" is not what this chat's mode says.
        assert_eq!(out.replies[0]["params"]["configId"], "allow_all");
        assert_eq!(out.replies[0]["params"]["value"], "off");
        // A refusal is told with what is in force, and not tried for ever.
        let out = a.decode(&json!({ "id": 3, "error": { "code": -1, "message": "no" } }));
        assert!(out.events.contains(&ChatEvent::Mode {
            mode: ChatMode::BypassPermissions
        }));
        assert!(out.replies.is_empty());
    }

    /// opencode keeps a conversation's model and effort (checked on 2.6.7).
    #[test]
    fn a_resumed_conversation_goes_by_the_chats_choices() {
        let resume = |model: Option<&str>| {
            let mut a = AcpAdapter::new(clis::acp_cli("opencode").unwrap());
            a.args(&ArgsOptions {
                session_id: Some("s".into()),
                model: model.map(String::from),
                ..ArgsOptions::default()
            });
            a.hello();
            a.decode(
                &json!({ "id": 1, "result": { "agentCapabilities": { "loadSession": true } } }),
            );
            let out = a.decode(&json!({ "id": 2, "result": { "configOptions": [
                { "id": "model", "category": "model", "currentValue": "m2", "options": [
                    { "value": "m1", "name": "One" }, { "value": "m2", "name": "Two" }] },
                { "id": "effort", "category": "thought_level", "currentValue": "high", "options": [
                    { "value": "high", "name": "High" }, { "value": "default", "name": "Default" }] }
            ] } }));
            let models = a.settings.models().into_iter().map(|m| m.value);
            (out.replies[0]["params"].clone(), models.collect::<Vec<_>>())
        };
        // "Auto effort" is told; "Default" is not offered where it would be the user's choice.
        let (set, models) = resume(Some("m2"));
        assert_eq!(
            (&set["configId"], &set["value"]),
            (&json!("effort"), &json!("default"))
        );
        assert_eq!(models, ["m1", "m2"]);
        assert_eq!(resume(None).1, ["default", "m1", "m2"]);
    }

    #[test]
    fn errors_say_what_happened() {
        let e = |v: Value| error_text(&v, "X");
        let gemini = json!({ "message": "{\"error\":{\"message\":\"Out of quota.\"}}" });
        assert_eq!(e(gemini), "Out of quota.");
        assert_eq!(e(json!({ "message": "Internal error: boom" })), "boom");
        let details = json!({ "message": "Internal error", "data": { "details": "Bad id" } });
        assert_eq!(e(details), "Bad id");
        assert_eq!(e(json!({ "message": "Internal error" })), "Internal error");
        assert_eq!(e(json!({})), "X refused a request.");
    }
}
