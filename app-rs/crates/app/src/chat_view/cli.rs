//! A chat as `wraithgrid send|read|wait` (#283, `shell/cli.rs`) drives it: a message goes the
//! way a typed one does (into the running turn, or waiting for its end, by the user's setting),
//! but past the box, so a draft the user is writing stays. Approvals are never answered here.

use std::sync::Arc;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_chat::composer::turn_failed;
use wraithgrid_chat::said::said;
use wraithgrid_chat::slash::leading_command;
use wraithgrid_chat::{ChatImage, ChatItem, ChatStatus, CHAT_TEXT_MAX};

use super::{ChatView, ChatViewEvent};

/// Commands of the app itself, not the agent's: they act on the window (or start the chat over).
const APP_COMMANDS: [&str; 10] = [
    "new",
    "clear",
    "model",
    "effort",
    "mode",
    "permissions",
    "usage",
    "remember",
    "side",
    "btw",
];

/// The app command a message starts with. Like in the box, `/new` with more text after it is
/// the agent's; `/remember` and the side chat take text.
fn app_command(text: &str) -> Option<String> {
    let c = leading_command(text)?;
    let takes_text = matches!(c.name.as_str(), "remember" | "side" | "btw");
    (APP_COMMANDS.contains(&c.name.as_str()) && (takes_text || c.rest.trim().is_empty()))
        .then_some(c.name)
}

impl ChatView {
    /// The state, as the command line names it.
    pub fn cli_state(&self) -> &'static str {
        match self.status() {
            // What it did without a window isn't all read yet.
            _ if self.catching_up() => "running",
            ChatStatus::Approval => "blocked",
            ChatStatus::Running => "running",
            _ if self.crashed() => "exited",
            // A background task doesn't hold the answer back.
            ChatStatus::Background | ChatStatus::Idle => "idle",
        }
    }

    /// What waits for the user: the tool and what it wants to do.
    pub fn cli_waiting(&self) -> Option<String> {
        if self.status() != ChatStatus::Approval || self.catching_up() {
            return None;
        }
        let t = self.thread.pending_approval()?;
        Some(match t.subtitle.as_str() {
            "" => t.name.clone(),
            what => format!("{}: {what}", t.name),
        })
    }

    /// Why an idle chat may not have done what it was sent: messages held after a turn that
    /// failed or was stopped (only the user sends those), or the last turn's failure.
    pub fn cli_problem(&self) -> Option<String> {
        if self.is_busy() {
            return None;
        }
        if !self.waiting.is_empty() {
            return Some("a queued message was not sent; send or cancel it in Wraithgrid".into());
        }
        if !turn_failed(self.items()) {
            return None;
        }
        let last = said(self.items(), 1, false).pop();
        let why = last.filter(|m| m.role == "error").map(|m| m.text);
        Some(match why {
            Some(e) => format!("its last turn failed: {e}"),
            None => "its last turn failed".into(),
        })
    }

    /// Sends `text`; true when it waits for the running turn to end.
    pub fn cli_send(&mut self, text: &str, cx: &mut Context<Self>) -> Result<bool, String> {
        let sent = self.outside_send(text, vec![], vec![], true, cx)?;
        Ok(sent.is_none())
    }

    /// A message from outside the window with what goes with it: its item id. None: the running
    /// turn takes no more, so it waits here for its end (`queue`), or nothing was done.
    pub(super) fn outside_send(
        &mut self,
        text: &str,
        images: Vec<(ChatImage, Arc<Image>)>,
        files: Vec<String>,
        queue: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, String> {
        let text = text.trim();
        if text.is_empty() && images.is_empty() && files.is_empty() {
            return Err("There is nothing to send.".into());
        }
        if self.has_left() {
            return Err("Wraithgrid is closing.".into());
        }
        if text.chars().count() > CHAT_TEXT_MAX {
            return Err(t!("The message is too long to send.").into());
        }
        if let Some(name) = app_command(text) {
            return Err(format!("/{name} works only in the Wraithgrid window."));
        }
        // Making it sends what is in the box too, and may fail after the command is done.
        if self.starts_worktree() {
            return Err("The user set this chat to start in a new worktree. Send its first message in the window, or open another with new --chat.".into());
        }
        // A chat that still catches up with its CLI in the host takes nothing yet either (#285).
        let later = self.waits_its_turn() || self.catching_up();
        if later && !queue {
            return Ok(None);
        }
        self.first_leave(cx);
        if later {
            self.keep_waiting(text.to_string(), images, files, cx);
            cx.notify();
            return Ok(None);
        }
        // `deliver` gives a failed message's attachments back to the box: keep the draft's.
        let draft = std::mem::take(&mut self.images);
        let draft_files = std::mem::take(&mut self.x.files);
        let sent = self.deliver(text.to_string(), images, files, cx);
        self.images = draft;
        self.x.files = draft_files;
        cx.notify();
        if !sent {
            let why = self.exit.as_ref().and_then(|e| e.message.clone());
            return Err(why.unwrap_or_else(|| "The chat's agent could not start.".into()));
        }
        cx.emit(ChatViewEvent::Submitted { text: text.into() });
        let id = (self.items().iter().rev())
            .find(|i| matches!(i, ChatItem::User { .. }))
            .map_or_else(String::new, |i| i.id().to_string());
        Ok(Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::app_command;

    #[test]
    fn the_apps_own_commands_stay_in_the_window() {
        assert_eq!(app_command("/new").as_deref(), Some("new"));
        assert_eq!(app_command("/mode ").as_deref(), Some("mode"));
        assert_eq!(
            app_command("/remember use bun").as_deref(),
            Some("remember")
        );
        // The agent's own, and plain text.
        assert_eq!(app_command("/compact"), None);
        assert_eq!(app_command("/new parser please"), None);
        assert_eq!(app_command("use /new"), None);
    }
}
