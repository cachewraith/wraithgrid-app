//! What a CLI needs to drive the chat view (ADR 0002), ported from `src/main/chat/adapter.ts`:
//! the args that run it headless, the lines it is fed, and a decoder from its output to
//! ChatEvents. One module per CLI next to this one; the session runner (`sessions.rs`) and the
//! UI never branch on the CLI: claude (stream-json with a control protocol), codex (JSON-RPC
//! app-server: its handshake is `hello` plus the replies to each answer) and agy (no live
//! controls, model list from `agy models`), qwen (claude's protocol with a few differences) and
//! acp (gemini, opencode, cursor, copilot).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::acp::{clis::acp_cli, AcpAdapter};
use crate::agy::AgyAdapter;
use crate::claude::ClaudeAdapter;
use crate::codex::CodexAdapter;
use crate::qwen::QwenAdapter;
use crate::types::{ApprovalDecision, ChatAnswers, ChatEvent, ChatImage, ChatMode, ChatModel};

/// What one output line meant.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Decoded {
    pub events: Vec<ChatEvent>,
    /// Lines to write back at once (an answer the CLI waits for).
    pub replies: Vec<Value>,
}

/// How a chat is started: resume `session_id` (or the folder's last conversation), with the
/// chosen model, effort and mode when set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArgsOptions {
    pub session_id: Option<String>,
    pub continue_last: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<ChatMode>,
    /// The project's memory (`wraithgrid_core::memory`), as the block a chat starts with. How
    /// it gets to the CLI is the adapter's: claude in its system prompt (`memory_file`),
    /// codex as the new thread's developer instructions, agy ahead of the first message of a
    /// new conversation. None: no memory, or Settings → Chat turned it off.
    pub memory: Option<String>,
    /// `memory` written to a file, for claude's `--append-system-prompt-file`.
    pub memory_file: Option<String>,
    /// Permission rules in the CLI's own form, for this process only (agy, #264).
    pub allow: Vec<String>,
    /// Keep off a server shared with other sessions (agy's `--no-server`, #267).
    pub own_server: bool,
    /// One short answer outside any chat (`one_off`, #275): no tools, no MCP servers, nothing
    /// saved to resume. Only claude and codex know it.
    pub one_off: bool,
}

impl ArgsOptions {
    /// A new conversation, not a resumed one.
    pub fn is_new(&self) -> bool {
        self.session_id.is_none() && !self.continue_last
    }
}

/// A CLI that doesn't say its models over the pipe: the command (run with the same binary,
/// env and folder) that lists them, and its parser. Sent as `capabilities` after the start.
#[derive(Clone)]
pub struct ListModels {
    pub args: Vec<String>,
    pub parse: fn(&str) -> Vec<ChatModel>,
}

/// One CLI's translation. An adapter keeps per-process state: make a fresh one per start. A
/// line it gives may be several (an array), or null for "done, with nothing to write".
pub trait ChatAdapter: Send {
    /// Args after the pane's own ones. Called once, before `hello`: an adapter may keep the
    /// options (codex sends model, effort and mode with each turn; agy reports its mode).
    fn args(&mut self, o: &ArgsOptions) -> Vec<String>;
    /// The folder and environment the process will have, after `args`: an adapter may keep the
    /// one and add to the other (opencode's rules for asking).
    fn prepare(&mut self, _cwd: &Path, _env: &mut BTreeMap<String, String>) {}
    /// Lines written right after the process starts.
    fn hello(&mut self) -> Vec<Value>;
    /// The line that sends a message, or None when the adapter holds it until it is ready.
    fn user(&mut self, text: &str, images: &[ChatImage]) -> Option<Value>;
    /// The line that stops the running turn, or None when there is nothing to send now.
    fn interrupt(&mut self) -> Option<Value>;
    /// Whether a turn is stopped over the pipe; false: stopping it means ending the process
    /// (agy, #267).
    fn interrupts_live(&self) -> bool {
        true
    }
    /// Its tools don't end with it, so ending it means ending the whole process tree (agy, #267;
    /// opencode leaves a running command behind).
    fn leaves_tools(&self) -> bool {
        !self.interrupts_live()
    }
    /// The line that switches the model of the running session, or None when it can't.
    fn set_model(&mut self, model: &str) -> Option<Value>;
    /// The line that switches the permission mode live, or None when it can't.
    fn set_mode(&mut self, _mode: ChatMode) -> Option<Value> {
        None
    }
    /// Whether a new mode reaches the running process; false: only its next one (agy, opencode).
    fn modes_live(&self) -> bool {
        self.interrupts_live()
    }
    /// The answer to an approval request, or None when it is not pending (any more).
    fn answer(
        &mut self,
        req_id: &str,
        decision: ApprovalDecision,
        answers: Option<&ChatAnswers>,
    ) -> Option<Value>;
    /// One output line, already parsed from JSON.
    fn decode(&mut self, msg: &Value) -> Decoded;
    /// See [`ListModels`]; None for a CLI that lists its models over the pipe.
    fn list_models(&self) -> Option<ListModels> {
        None
    }
    /// The env var that points the CLI at an account's config dir (claude:
    /// `CLAUDE_CONFIG_DIR`, codex: `CODEX_HOME`); None when it has none.
    fn config_dir_var(&self) -> Option<&'static str> {
        None
    }

    /// All it knows of the running process, for the saved view (ADR 0006): a CLI in the
    /// background host is listened to again by another Wraithgrid. Only what was decoded or sent
    /// may change it, so the same lines after a restore mean the same.
    fn save(&self) -> Value;
    /// It keeps a message its CLI hasn't been sent yet.
    fn holds_message(&self) -> bool {
        false
    }
    /// Goes on from [`ChatAdapter::save`]'s value; false when it isn't one.
    fn restore(&mut self, saved: &Value) -> bool;

    /// One raw output line: trimmed, parsed, decoded. A line that is not JSON is a stray log
    /// line and means nothing.
    fn decode_line(&mut self, line: &str) -> Decoded {
        let line = line.trim();
        if line.is_empty() {
            return Decoded::default();
        }
        match serde_json::from_str::<Value>(line) {
            Ok(msg) => self.decode(&msg),
            Err(_) => Decoded::default(),
        }
    }
}

/// A fresh adapter for the CLI (as `AgentCli` names it), or None when the CLI has no chat
/// view.
pub fn chat_adapter_for(cli: &str) -> Option<Box<dyn ChatAdapter>> {
    match cli {
        "claude" => Some(Box::new(ClaudeAdapter::new())),
        "codex" => Some(Box::new(CodexAdapter::new())),
        "agy" => Some(Box::new(AgyAdapter::new())),
        "qwen" => Some(Box::new(QwenAdapter::new())),
        _ => Some(Box::new(AcpAdapter::new(acp_cli(cli)?))),
    }
}
