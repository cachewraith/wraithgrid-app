//! One question and its answer outside any chat (#275: a commit message drafted from a diff):
//! a process of its own with no tools, no MCP servers and no hooks, in a folder of the app's,
//! that keeps no conversation to resume. The text asked about may be anyone's, so it must not
//! be able to make the agent act; should a tool be used all the same, the answer is dropped.
//!
//! claude: `--tools "" --strict-mcp-config --no-session-persistence`, with safe mode in its env
//! (no hooks, plugins or CLAUDE.md; a claude too old for it reads those and still has no tools).
//! codex: an `ephemeral` read-only thread with its tool features and MCP servers off. Checked
//! against the requests claude 2.1.355 and codex-cli 0.164.0 send. agy and qwen can't be started
//! that way: refused.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use crate::adapter::{chat_adapter_for, ArgsOptions};
use crate::session::{ChatLaunch, ChatSession};
use crate::types::{ApprovalDecision, ChatEvent, ChatModel, NoticeLevel, TurnUsage, CHAT_TEXT_MAX};

/// How often a Stop is looked for.
const TICK: Duration = Duration::from_millis(50);
/// How long codex may take to say its models before its own default writes.
const MODELS_WAIT: Duration = Duration::from_secs(8);
const ANSWER_WAIT: Duration = Duration::from_secs(180);

/// Whether the CLI can answer without tools and without keeping the conversation.
pub fn supports(cli: &str) -> bool {
    matches!(cli, "claude" | "codex")
}

/// A small, fast model of the CLI's, or None for its default. claude has a name for it; codex's
/// come from its own list, newest first.
pub fn small_model(cli: &str, models: &[ChatModel]) -> Option<String> {
    if cli == "claude" {
        return Some("haiku".into());
    }
    let small = |m: &&ChatModel| {
        let id = m.value.to_lowercase();
        id.split(['-', '.', '_'])
            .any(|w| matches!(w, "mini" | "nano" | "luna"))
            || m.description.to_lowercase().contains("affordable")
    };
    models.iter().find(small).map(|m| m.value.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    /// What it cost, for the account's usage.
    pub usage: Option<TurnUsage>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OneOffError {
    /// `stop` was set.
    Stopped,
    /// Why, in words to show.
    Failed(String),
}

fn failed(why: impl Into<String>) -> OneOffError {
    OneOffError::Failed(why.into())
}

/// Asks `prompt` and waits (blocking) for the answer. `launch` is the account's program, env and
/// config dir, and the app's folder to run in; `model` None: a small one. Setting `stop` ends
/// the process and all it started.
pub fn ask(
    cli: &str,
    mut launch: ChatLaunch,
    model: Option<String>,
    prompt: &str,
    stop: &AtomicBool,
) -> Result<Answer, OneOffError> {
    let adapter = chat_adapter_for(cli)
        .filter(|_| supports(cli))
        .ok_or_else(|| failed(t!("{cli} can't answer without its tools.", cli = cli)))?;
    if prompt.chars().count() > CHAT_TEXT_MAX {
        return Err(failed(t!("The question is too long to send.")));
    }
    let model = model.or_else(|| small_model(cli, &[]));
    launch.args.clear();
    launch.extra_args.clear();
    launch
        .env
        .insert("CLAUDE_CODE_SAFE_MODE".into(), "1".into());
    launch.options = ArgsOptions {
        model: model.clone(),
        // claude's small model has no effort levels to choose from.
        effort: (cli == "codex").then(|| "low".into()),
        one_off: true,
        ..ArgsOptions::default()
    };
    if stop.load(Ordering::Relaxed) {
        return Err(OneOffError::Stopped);
    }
    let (session, events) =
        ChatSession::start(launch, adapter).map_err(|e| failed(e.to_string()))?;
    let session = Ending(session);
    let begun = Instant::now();
    let mut sent = false;
    // codex says its models once it runs; the question waits for them when one is to be picked.
    let mut ready = model.is_some();
    let mut blocks: Vec<(String, String)> = Vec::new();
    let mut usage = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(OneOffError::Stopped);
        }
        if begun.elapsed() > ANSWER_WAIT {
            return Err(failed(t!("The agent took too long to answer.")));
        }
        if !sent && (ready || begun.elapsed() > MODELS_WAIT) {
            // Not taken when the CLI is gone already: its exit, next, says why.
            session.0.send(prompt, &[], &[]);
            sent = true;
        }
        let event = match events.recv_timeout(TICK) {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(failed(t!("The agent stopped."))),
        };
        match event {
            ChatEvent::Capabilities { models, .. } if !ready && !models.is_empty() => {
                if let Some(m) = small_model(cli, &models) {
                    session.0.set_model(&m);
                }
                ready = true;
            }
            ChatEvent::Text { id, delta } => match blocks.iter_mut().find(|(b, _)| *b == id) {
                Some((_, text)) => text.push_str(&delta),
                None => blocks.push((id, delta)),
            },
            ChatEvent::Approval { req_id, .. } => {
                session.0.approve(&req_id, ApprovalDecision::Deny, None);
                return Err(failed(t!(
                    "The agent tried to use a tool, so it was stopped."
                )));
            }
            ChatEvent::Tool { .. } => {
                return Err(failed(t!(
                    "The agent tried to use a tool, so it was stopped."
                )));
            }
            ChatEvent::Notice {
                level: NoticeLevel::Error,
                text,
            } => return Err(failed(text)),
            ChatEvent::TurnEnd {
                error, usage: used, ..
            } => {
                if let Some(e) = error {
                    return Err(failed(e));
                }
                usage = used;
            }
            ChatEvent::Busy { busy: false } if sent => {
                // The last block: codex may say what it is about to do before it answers.
                let text = blocks.pop().map(|(_, t)| t).unwrap_or_default();
                if !text.trim().is_empty() {
                    return Ok(Answer { text, usage });
                }
                // An exit is said right after the idle it causes, with the reason.
                return Err(match events.recv_timeout(TICK) {
                    Ok(ChatEvent::Exit { error: Some(e), .. }) => failed(e),
                    _ => failed(t!("The agent gave no answer.")),
                });
            }
            ChatEvent::Exit { error, .. } => {
                return Err(failed(
                    error.unwrap_or_else(|| t!("The agent stopped.").into()),
                ))
            }
            _ => {}
        }
    }
}

/// The session, its whole tree ended however [`ask`] returns.
struct Ending(ChatSession);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.stop_tree();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_small_model_by_its_name_or_its_own_words() {
        let m = |value: &str, description: &str| ChatModel {
            value: value.into(),
            label: value.into(),
            description: description.into(),
            efforts: vec![],
            auto_mode: false,
        };
        assert_eq!(small_model("claude", &[]).as_deref(), Some("haiku"));
        let list = [
            m("gpt-6-astra", "Frontier intelligence"),
            m("gpt-6-luna", "Fast and affordable model for easier tasks."),
            m("gpt-5.6-luna", "Older fast and efficient model."),
        ];
        assert_eq!(small_model("codex", &list).as_deref(), Some("gpt-6-luna"));
        assert_eq!(
            small_model("codex", &[m("a", ""), m("gpt-5-mini", "")]).as_deref(),
            Some("gpt-5-mini")
        );
        // "gemini" has "mini" in it, not as a word.
        assert_eq!(small_model("codex", &[m("gemini-pro", "")]), None);
    }
}
