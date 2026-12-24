//! The chats' half of `wraithgrid <command>` (#283). Chats run in the window, so every request
//! goes to it through the host; with the window closed the command says which chats that leaves
//! out. Nothing here can answer an approval: the user does that in the window.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{failed, CliDeps, CliError, PaneRow, EXIT_FAILED, EXIT_NOT_FOUND, EXIT_TIMEOUT};
use crate::chats::{ChatRow, Refusal, CHAT_ACTION};
use crate::host::client::HostConnection;
use crate::host::protocol::ClientFrame;

const POLL: Duration = Duration::from_millis(250);
/// Messages `read` shows of a chat unless told.
pub(super) const LAST: u32 = 10;
/// The state of a chat the window can't be asked about.
pub(super) const UNREACHABLE: &str = "unreachable";

/// What the window said about its chats.
pub(super) enum Chats {
    Live(Vec<ChatRow>),
    /// It couldn't be asked, and why.
    Unreachable(String),
}

/// The host's reasons for no answer from the window, in the command's words.
fn why(error: &str) -> String {
    if error == "Invalid command" {
        "the open Wraithgrid window is an older version; restart Wraithgrid".into()
    } else if error.contains("not open") || error.contains("window closed") {
        "the Wraithgrid window is closed; open it".into()
    } else if error.contains("did not answer") {
        "the Wraithgrid window did not answer".into()
    } else {
        error.trim_end_matches('.').to_string()
    }
}

/// One request to the window about chats: its reply, or the refusal.
fn ask(c: &HostConnection, op: &str, fields: Value) -> Result<Value, (Refusal, String)> {
    ask_window(c, CHAT_ACTION, op, fields)
}

pub(super) fn ask_window(
    c: &HostConnection,
    kind: &str,
    op: &str,
    mut fields: Value,
) -> Result<Value, (Refusal, String)> {
    fields["kind"] = json!(kind);
    fields["op"] = json!(op);
    let r = c.request(|id| ClientFrame::Gui { id, action: fields });
    if !r.ok() {
        return Err((Refusal::Unreachable, why(&r.error())));
    }
    let reply = r.0.get("result").cloned().unwrap_or_default();
    match Refusal::of(&reply) {
        Some(refused) => Err(refused),
        None => Ok(reply),
    }
}

pub(super) fn list(c: &HostConnection) -> Chats {
    match ask(c, "list", json!({})) {
        Ok(r) => Chats::Live(
            r.get("chats")
                .and_then(|l| serde_json::from_value(l.clone()).ok())
                .unwrap_or_default(),
        ),
        Err((_, reason)) => Chats::Unreachable(reason),
    }
}

/// How messages name a chat: its id, and its title when it has one.
pub(super) fn named(id: &str, title: &str) -> String {
    match title {
        "" => id.to_string(),
        t => format!("{id} \"{t}\""),
    }
}

pub(super) fn out_of_reach(row: &PaneRow, reason: &str) -> CliError {
    CliError::Unreachable(format!(
        "Chat {} can't be reached: {reason}.",
        named(&row.id, &row.title)
    ))
}

fn refused(row: &PaneRow, (kind, message): (Refusal, String)) -> CliError {
    match kind {
        Refusal::Unreachable => out_of_reach(row, &message),
        Refusal::NotFound => CliError::Failed(EXIT_NOT_FOUND, message),
        Refusal::Failed => CliError::Failed(EXIT_FAILED, message),
    }
}

/// `read`: the chat's last messages, as the window's reply (JSON) or as text.
pub(super) fn read(
    c: &HostConnection,
    row: &PaneRow,
    last: u32,
    json: bool,
) -> Result<Value, CliError> {
    ask(
        c,
        "read",
        json!({ "id": row.id, "last": last, "steps": json }),
    )
    .map_err(|e| refused(row, e))
}

/// Messages as text: `role: text` with a blank line between, the bare text when one was asked
/// for (so a script gets just the answer).
pub(super) fn plain(messages: &[Value], last: u32) -> String {
    let text = |m: &Value, k: &str| m[k].as_str().unwrap_or("").to_string();
    if last == 1 {
        return messages.last().map(|m| text(m, "text")).unwrap_or_default();
    }
    messages
        .iter()
        .map(|m| format!("{}: {}", text(m, "role"), text(m, "text")))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `send`: true when the message waits for the running turn to end (the user's setting).
pub(super) fn send(c: &HostConnection, row: &PaneRow, text: &str) -> Result<bool, CliError> {
    if text.trim().is_empty() {
        return super::usage("send needs text");
    }
    let r = ask(c, "send", json!({ "id": row.id, "text": text })).map_err(|e| refused(row, e))?;
    Ok(r["queued"] == json!(true))
}

/// `new --chat`: the new chat's id.
pub(super) fn open(c: &HostConnection, fields: Value) -> Result<String, CliError> {
    let r = ask(c, "new", fields).map_err(|(kind, message)| match kind {
        Refusal::Unreachable => {
            CliError::Unreachable(format!("A chat can't be opened: {message}."))
        }
        Refusal::NotFound => CliError::Failed(EXIT_NOT_FOUND, message),
        Refusal::Failed => CliError::Failed(EXIT_FAILED, message),
    })?;
    Ok(r["id"].as_str().unwrap_or("").to_string())
}

/// `wait`: asks the window until the chat is in `until` (for `quiet` when idle).
pub(super) fn wait(
    c: &HostConnection,
    deps: &CliDeps,
    row: &PaneRow,
    until: &str,
    quiet: Duration,
    timeout: Duration,
) -> Result<(), CliError> {
    let end = Instant::now() + timeout;
    let mut idle_since: Option<Instant> = None;
    loop {
        let chat: ChatRow = match ask(c, "state", json!({ "id": row.id })) {
            Ok(r) => serde_json::from_value(r["chat"].clone()).unwrap_or_default(),
            // Closed by the user while the command waited.
            Err((Refusal::NotFound, _)) if until == "exited" => return Ok(()),
            Err((Refusal::NotFound, _)) => {
                return failed(format!("Chat {} was closed.", named(&row.id, &row.title)))
            }
            Err(e) => return Err(refused(row, e)),
        };
        let now = Instant::now();
        let met = if until == "idle" {
            idle_since = (chat.state == "idle").then(|| idle_since.unwrap_or(now));
            idle_since.is_some_and(|t| now.duration_since(t) >= quiet)
        } else {
            chat.state == until
        };
        if met {
            // Idle, though not because the work got done.
            return match chat.problem.filter(|_| until == "idle") {
                Some(p) => failed(format!("The chat is idle, but {p}.")),
                None => Ok(()),
            };
        }
        if chat.state == "exited" {
            return failed("The chat's agent stopped with an error; see it in Wraithgrid.");
        }
        if now >= end {
            let on = match &chat.waiting {
                Some(w) => format!(" (the user has to answer it in Wraithgrid: {w})"),
                None => String::new(),
            };
            return Err(CliError::Failed(
                EXIT_TIMEOUT,
                format!("Timed out; the chat is {}{on}.", chat.state),
            ));
        }
        (deps.sleep)(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_the_window_cannot_be_asked() {
        assert!(why("Invalid command").contains("older version"));
        assert!(why("Wraithgrid is not open. Start it to add panes.").contains("is closed"));
        assert!(why("The Wraithgrid window closed.").contains("is closed"));
        assert!(why("The Wraithgrid window did not answer.").contains("did not answer"));
        assert_eq!(why("Host connection closed"), "Host connection closed");
    }

    #[test]
    fn one_message_is_bare_text() {
        let m = [
            json!({ "role": "user", "text": "hi" }),
            json!({ "role": "assistant", "text": "yes" }),
        ];
        assert_eq!(plain(&m, 10), "user: hi\n\nassistant: yes");
        assert_eq!(plain(&m[1..], 1), "yes");
        assert_eq!(plain(&[], 1), "");
    }
}
