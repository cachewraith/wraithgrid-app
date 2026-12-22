//! Qwen Code's headless mode for the chat view. `qwen --input-format stream-json` speaks
//! claude's protocol (stream events, `can_use_tool`, `interrupt`, `set_model`), so this wraps
//! [`ClaudeAdapter`] and rewrites only what differs. Shapes checked against qwen 0.30.6
//! (tests/fixtures/qwen-chat.ndjson, captured with a local stand-in for the model).

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use crate::adapter::{ArgsOptions, ChatAdapter, Decoded};
use crate::attach::{chat_images_dir, private_dir, save_chat_images};
use crate::claude::ClaudeAdapter;
use crate::json::{get, now_ms, objects, s};
use crate::types::{
    ApprovalDecision, ChatAnswers, ChatControls, ChatEvent, ChatImage, ChatMode, ChatModel,
    LiveControls, NoticeLevel,
};

/// The modes qwen has (`--approval-mode`), in menu order.
pub const QWEN_MODES: [ChatMode; 5] = [
    ChatMode::Default,
    ChatMode::AcceptEdits,
    ChatMode::Plan,
    ChatMode::Auto,
    ChatMode::BypassPermissions,
];

/// qwen's longest wait for an approval; without asking for it, it denies after a minute.
const APPROVAL_WAIT_MS: u64 = 600_000;

fn qwen_mode(mode: ChatMode) -> &'static str {
    match mode {
        ChatMode::Default | ChatMode::DontAsk => "default",
        ChatMode::AcceptEdits => "auto-edit",
        ChatMode::Plan => "plan",
        ChatMode::Auto => "auto",
        ChatMode::BypassPermissions => "yolo",
    }
}

fn mode_of(name: &str) -> Option<ChatMode> {
    QWEN_MODES.into_iter().find(|m| qwen_mode(*m) == name)
}

/// qwen's tool names as claude's, so the chat draws them the same way (inputs match).
fn claude_name(name: &str) -> &str {
    match name {
        "run_shell_command" => "Bash",
        "edit" => "Edit",
        "write_file" => "Write",
        "notebook_edit" => "NotebookEdit",
        "read_file" => "Read",
        "grep_search" => "Grep",
        "glob" => "Glob",
        "web_fetch" => "WebFetch",
        "web_search" => "WebSearch",
        "agent" => "Agent",
        "todo_write" => "TodoWrite",
        "exit_plan_mode" => "ExitPlanMode",
        "ask_user_question" => "AskUserQuestion",
        other => other,
    }
}

fn rename(o: &mut Value, key: &str) {
    if let Some(name) = o.get(key).and_then(Value::as_str) {
        o[key] = claude_name(name).to_string().into();
    }
}

/// An `@path` reference as qwen reads it: spaces escaped. On Windows it takes backslashes as
/// part of the path, so nothing is escaped there.
fn at_ref(path: &str, windows: bool) -> String {
    if windows {
        return format!("@{path}");
    }
    let mut out = String::from("@");
    for c in path.chars() {
        if c.is_whitespace() || "\\()[]{};|*?$`'\"#&<>!~,".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// One turn's tokens, summed from its model calls: qwen's `result` has the session's running
/// total instead.
#[derive(Default)]
struct Tokens {
    input: u64,
    output: u64,
    cache_read: u64,
}

pub struct QwenAdapter {
    inner: ClaudeAdapter,
    seq: u64,
    models_id: String,
    /// Mode switches not answered yet.
    mode_reqs: HashMap<String, ChatMode>,
    /// The questions of each pending `ask_user_question`: qwen wants answers by position.
    questions: HashMap<String, Vec<String>>,
    /// The current message arrives as deltas, so its full copies are left out.
    streaming: bool,
    /// qwen numbers every block of a message 0; this tells them apart.
    block: u64,
    model: String,
    windows_of: HashMap<String, u64>,
    turn: Tokens,
    /// Project memory, ahead of a new conversation's first message.
    memory: Option<String>,
}

impl Default for QwenAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl QwenAdapter {
    pub fn new() -> Self {
        QwenAdapter {
            inner: ClaudeAdapter::new(),
            seq: 0,
            models_id: String::new(),
            mode_reqs: HashMap::new(),
            questions: HashMap::new(),
            streaming: false,
            block: 0,
            model: String::new(),
            windows_of: HashMap::new(),
            turn: Tokens::default(),
            memory: None,
        }
    }

    /// Our own request ids; the wrapped adapter's are `wg-…`.
    fn req_id(&mut self) -> String {
        self.seq += 1;
        format!("qw-{}", self.seq)
    }

    fn control(&mut self, request: Value) -> (String, Value) {
        let id = self.req_id();
        let line = json!({ "type": "control_request", "request_id": id, "request": request });
        (id, line)
    }

    fn stream_event(&mut self, msg: &mut Value) {
        match s(get(msg, "event"), "type") {
            "message_start" => self.streaming = false,
            "content_block_start" => self.block += 1,
            "content_block_delta" => {
                self.streaming = true;
                msg["event"]["index"] = self.block.into();
            }
            _ => {}
        }
    }

    fn assistant(&mut self, msg: &mut Value) {
        let Some(m) = msg.get_mut("message") else {
            return;
        };
        if let Some(u) = m.get_mut("usage").filter(|u| u.is_object()) {
            let n = |key: &str| get(u, key).as_u64().unwrap_or(0);
            let (prompt, output) = (n("input_tokens"), n("output_tokens"));
            // qwen counts cached tokens inside the input; claude counts them beside it.
            let cached = n("cache_read_input_tokens").min(prompt);
            self.turn.input += prompt - cached;
            self.turn.output += output;
            self.turn.cache_read += cached;
            u["input_tokens"] = (prompt - cached).into();
        }
        if let Some(Value::Array(blocks)) = m.get_mut("content") {
            if self.streaming {
                blocks.retain(|b| !matches!(s(b, "type"), "text" | "thinking"));
            }
            for b in blocks {
                if s(b, "type") == "tool_use" {
                    rename(b, "name");
                }
            }
        }
    }

    /// The `result` line in claude's shape; true when the user stopped the turn.
    fn result(&mut self, msg: &mut Value) -> bool {
        self.streaming = false;
        let turn = std::mem::take(&mut self.turn);
        msg["usage"] = json!({
            "input_tokens": turn.input,
            "output_tokens": turn.output,
            "cache_read_input_tokens": turn.cache_read,
        });
        if !self.model.is_empty() {
            let mut one = Map::new();
            let window = self.windows_of.get(&self.model).copied().unwrap_or(0);
            one.insert(self.model.clone(), json!({ "contextWindow": window }));
            msg["modelUsage"] = one.into();
        }
        let stopped = s(msg, "terminal_reason") == "cancelled";
        if stopped {
            msg["is_error"] = false.into();
        } else if get(msg, "is_error") == &Value::Bool(true) {
            let why = s(get(msg, "error"), "message").to_string();
            msg["result"] = why.into();
        }
        stopped
    }

    fn control_request(&mut self, msg: &mut Value) {
        let id = s(msg, "request_id").to_string();
        let Some(r) = msg.get_mut("request").filter(|r| r.is_object()) else {
            return;
        };
        rename(r, "tool_name");
        // qwen takes no saved rules back, so "Always allow" is not offered.
        r["permission_suggestions"] = Value::Null;
        if s(r, "tool_name") == "AskUserQuestion" {
            let asked = objects(get(r, "input"), "questions")
                .into_iter()
                .map(|q| s(q, "question").to_string())
                .collect();
            self.questions.insert(id, asked);
        }
    }

    /// The answer to our mode switch or model list; false for anything else.
    fn control_response(&mut self, msg: &Value, out: &mut Decoded) -> bool {
        let r = get(msg, "response");
        let id = s(r, "request_id");
        if let Some(mode) = self.mode_reqs.remove(id) {
            out.events.push(if s(r, "subtype") == "success" {
                ChatEvent::Mode { mode }
            } else {
                ChatEvent::Notice {
                    level: NoticeLevel::Error,
                    text: format!("Couldn't change mode: {}", s(r, "error")),
                }
            });
            return true;
        }
        if id != self.models_id || s(r, "subtype") != "success" {
            return false;
        }
        let models: Vec<ChatModel> = objects(get(r, "response"), "models")
            .into_iter()
            .filter(|m| !s(m, "id").is_empty())
            .map(|m| {
                let value = s(m, "id").to_string();
                if let Some(w) = get(m, "contextWindowSize").as_u64() {
                    self.windows_of.insert(value.clone(), w);
                }
                let label = s(m, "label");
                ChatModel {
                    label: if label.is_empty() { &value } else { label }.to_string(),
                    value,
                    description: String::new(),
                    efforts: Vec::new(),
                    auto_mode: true,
                }
            })
            .collect();
        out.events.push(ChatEvent::Capabilities {
            models,
            account: None,
            commands: None,
        });
        true
    }
}

impl ChatAdapter for QwenAdapter {
    fn config_dir_var(&self) -> Option<&'static str> {
        Some("QWEN_HOME")
    }

    fn args(&mut self, o: &ArgsOptions) -> Vec<String> {
        // Always named: without it qwen starts in its own setting, which can be `auto`.
        let mode = qwen_mode(o.mode.unwrap_or(ChatMode::Default));
        let mut args: Vec<String> = [
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--approval-mode",
            mode,
        ]
        .map(String::from)
        .to_vec();
        if let Some(id) = &o.session_id {
            args.extend(["--resume".into(), id.clone()]);
        } else if o.continue_last {
            args.push("--continue".into());
        }
        if let Some(model) = &o.model {
            args.extend(["--model".into(), model.clone()]);
        }
        // Pasted images are files there; qwen reads `@path` only inside its workspace.
        let images = chat_images_dir();
        if private_dir(&images).is_ok() {
            args.extend([
                "--include-directories".into(),
                images.to_string_lossy().into_owned(),
            ]);
        }
        // Not `--append-system-prompt`: Windows' qwen.cmd refuses some characters.
        if o.is_new() {
            self.memory = o.memory.clone();
        }
        args
    }

    fn hello(&mut self) -> Vec<Value> {
        let (_, init) = self.control(json!({
            "subtype": "initialize",
            "timeout": { "canUseTool": APPROVAL_WAIT_MS },
        }));
        let (id, models) = self.control(json!({ "subtype": "get_available_models" }));
        self.models_id = id;
        vec![init, models]
    }

    fn user(&mut self, text: &str, images: &[ChatImage]) -> Option<Value> {
        // Image blocks would reach the model as their JSON text; one that can't be written is
        // left out rather than failing the message.
        let refs = images
            .iter()
            .filter_map(|img| {
                save_chat_images(std::slice::from_ref(img), &chat_images_dir(), now_ms()).ok()
            })
            .flatten()
            .map(|f| at_ref(&f.to_string_lossy(), cfg!(windows)))
            .collect::<Vec<_>>()
            .join(" ");
        let memory = self.memory.take().unwrap_or_default();
        let content = [memory.as_str(), text, refs.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        self.inner.user(&content, &[])
    }

    fn interrupt(&mut self) -> Option<Value> {
        self.inner.interrupt()
    }

    fn set_model(&mut self, model: &str) -> Option<Value> {
        self.model = model.to_string();
        self.inner.set_model(model)
    }

    fn set_mode(&mut self, mode: ChatMode) -> Option<Value> {
        if !QWEN_MODES.contains(&mode) {
            return None;
        }
        let (id, line) = self.control(json!({
            "subtype": "set_permission_mode",
            "mode": qwen_mode(mode),
        }));
        self.mode_reqs.insert(id, mode);
        Some(line)
    }

    fn answer(
        &mut self,
        req_id: &str,
        decision: ApprovalDecision,
        answers: Option<&ChatAnswers>,
    ) -> Option<Value> {
        let asked = self.questions.remove(req_id);
        let by_position: Option<ChatAnswers> = answers.zip(asked).map(|(a, asked)| {
            asked
                .iter()
                .enumerate()
                .filter_map(|(i, q)| a.get(q).map(|v| (i.to_string(), v.clone())))
                .collect()
        });
        self.inner.answer(req_id, decision, by_position.as_ref())
    }

    fn decode(&mut self, msg: &Value) -> Decoded {
        let mut msg = msg.clone();
        let sub_agent = !get(&msg, "parent_tool_use_id").is_null();
        let mut stopped = false;
        match s(&msg, "type") {
            "system" if s(&msg, "subtype") == "init" => {
                self.model = s(&msg, "model").to_string();
                if let Some(mode) = mode_of(s(&msg, "permission_mode")) {
                    msg["permissionMode"] = mode.as_str().into();
                }
            }
            "stream_event" if !sub_agent => self.stream_event(&mut msg),
            "assistant" if !sub_agent => self.assistant(&mut msg),
            "result" => stopped = self.result(&mut msg),
            "control_request" => self.control_request(&mut msg),
            "control_response" => {
                let mut out = Decoded::default();
                if self.control_response(&msg, &mut out) {
                    return out;
                }
                // `initialize`: qwen says nothing about its controls, so we do.
                if s(get(get(&msg, "response"), "response"), "subtype") == "initialize" {
                    out.events.push(ChatEvent::Controls {
                        controls: ChatControls {
                            live: LiveControls {
                                interrupt: true,
                                model: true,
                                mode: true,
                            },
                            modes: QWEN_MODES.to_vec(),
                            approvals: true,
                        },
                    });
                    return out;
                }
            }
            _ => {}
        }
        let mut out = self.inner.decode(&msg);
        for e in &mut out.events {
            // qwen reports tokens, never money.
            if let ChatEvent::TurnEnd { usage, .. } = e {
                match usage {
                    Some(u) if u.input + u.output + u.cache_read > 0 => u.cost_usd = None,
                    _ => *usage = None,
                }
            }
        }
        if stopped {
            out.events.insert(
                0,
                ChatEvent::Notice {
                    level: NoticeLevel::Info,
                    text: "Interrupted".into(),
                },
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_refs_escape_spaces_off_windows() {
        assert_eq!(at_ref("/tmp/a b.png", false), "@/tmp/a\\ b.png");
        assert_eq!(at_ref("C:\\Temp\\a.png", true), "@C:\\Temp\\a.png");
    }

    #[test]
    fn every_mode_names_one_qwen_has() {
        for m in QWEN_MODES {
            assert_eq!(mode_of(qwen_mode(m)), Some(m));
        }
        assert_eq!(qwen_mode(ChatMode::DontAsk), "default");
        assert!(QwenAdapter::new().set_mode(ChatMode::DontAsk).is_none());
    }

    #[test]
    fn answers_go_by_position() {
        let mut a = QwenAdapter::new();
        a.decode(&json!({
            "type": "control_request", "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": "ask_user_question",
                "input": { "questions": [{ "question": "Which color?",
                    "options": [{ "label": "Blue" }] }] } }
        }));
        let picks = ChatAnswers::from([("Which color?".into(), "Blue".into())]);
        let line = a
            .answer("r1", ApprovalDecision::Allow, Some(&picks))
            .unwrap();
        assert_eq!(
            line["response"]["response"]["updatedInput"]["answers"],
            json!({ "0": "Blue" })
        );
    }

    #[test]
    fn memory_leads_a_new_conversation_only() {
        let o = ArgsOptions {
            memory: Some("remember this".into()),
            ..ArgsOptions::default()
        };
        let mut a = QwenAdapter::new();
        a.args(&o);
        let first = a.user("hi", &[]).unwrap();
        assert_eq!(first["message"]["content"], "remember this\n\nhi");
        assert_eq!(a.user("again", &[]).unwrap()["message"]["content"], "again");

        let mut b = QwenAdapter::new();
        let args = b.args(&ArgsOptions {
            session_id: Some("abc".into()),
            ..o
        });
        assert!(args.windows(2).any(|w| w == ["--resume", "abc"]));
        assert!(args.windows(2).any(|w| w == ["--approval-mode", "default"]));
        assert_eq!(b.user("hi", &[]).unwrap()["message"]["content"], "hi");
    }
}
