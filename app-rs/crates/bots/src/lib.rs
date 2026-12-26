//! Agents reached from a messenger (#288): a message to the user's own Telegram bot or Slack app
//! goes to a chat here, and the chat's answer goes back. This computer asks the messenger for
//! messages, so nothing listens and there is no server of ours between; but the messages do pass
//! through Telegram's or Slack's servers, readable to them.
//!
//! - `Messenger` is what one service must do (`telegram`, `slack`); all else is the same for all.
//! - `book` keeps on disk what came in and what goes out, so a restart or a dropped network
//!   neither loses a message nor acts on it twice, and says who may use the bot.
//! - `Desk` is what the window does for a bot (open a chat, send to it, stop it…).
//! - `brain` connects the two; `bots` runs one of each per connected service, on threads of
//!   their own.
//!
//! What a chat is known by here is its id from `core::chats`, which stays when the chat goes on
//! under another account or CLI.

use std::path::PathBuf;
use std::time::Duration;
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use wraithgrid_chat::ChatItem;

mod book;
mod bots;
mod brain;
mod commands;
mod files;
mod net;
mod news;
mod slack;
mod stop;
mod telegram;
mod text;

pub use book::{
    Approvals, Arrived, Attached, Attempt, AttemptKind, Book, Group, Heard, Person, Setup,
};
pub use bots::{Bots, Tokens, View};
pub use net::{ureq_http, Body, Fail, Http, NoAnswer, Request, Response};
pub use slack::{new_app_url, Slack};
pub use stop::Stop;
pub use telegram::Telegram;

/// The largest file taken from or sent to a messenger (Telegram gives bots no larger one).
pub const FILE_MAX: u64 = 20 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Telegram,
    Slack,
}

impl Platform {
    pub const ALL: [Platform; 2] = [Platform::Telegram, Platform::Slack];

    /// As in file names and secrets' names.
    pub fn id(self) -> &'static str {
        match self {
            Platform::Telegram => "telegram",
            Platform::Slack => "slack",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Platform::Telegram => "Telegram",
            Platform::Slack => "Slack",
        }
    }

    /// What a command starts with there.
    pub(crate) fn bang(self) -> char {
        match self {
            Platform::Telegram => '/',
            // Slack keeps `/` for its own.
            Platform::Slack => '!',
        }
    }

    /// The most UTF-16 units in one message.
    pub(crate) fn text_max(self) -> usize {
        match self {
            Platform::Telegram => 4096,
            // It takes 12,000.
            Platform::Slack => 11_000,
        }
    }

    /// A user id of this service as typed: Telegram's are numbers. Never a username, which its
    /// owner can give up and someone else can take.
    pub fn user_id(self, typed: &str) -> Result<String, String> {
        let t = typed.trim();
        match self {
            Platform::Telegram => (!t.is_empty() && t.len() <= 16 && t.bytes().all(|b| b.is_ascii_digit()))
                .then(|| t.trim_start_matches('0').to_string())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| t!("A Telegram user ID is a number, like 123456789. A username won\u{2019}t do: it can change hands.").into()),
            Platform::Slack => Some(t.to_ascii_uppercase())
                .filter(|t| t.len() >= 8 && t.len() <= 16 && t.starts_with(['U', 'W']))
                .filter(|t| t.bytes().all(|b| b.is_ascii_alphanumeric()))
                .ok_or_else(|| t!("A Slack member ID looks like U012AB3CD. A display name won\u{2019}t do: anyone can take one.").into()),
        }
    }
}

/// Someone, or a bot itself, as the service names them. The id counts; the name is only shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Who {
    pub id: String,
    pub name: String,
    /// Its username (Telegram) or workspace (Slack).
    pub at: String,
}

/// A conversation there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    /// Between one person and the bot.
    pub private: bool,
    /// A group's or channel's name.
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    pub data: String,
}

/// A pressed button: what the service needs to be told that it was heard.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Press {
    pub data: String,
    /// Telegram's callback query.
    pub callback: String,
    /// The message the button is on.
    pub message: String,
}

/// One messenger. Every call blocks, on a thread of the bot's own.
pub trait Messenger: Send + Sync {
    fn platform(&self) -> Platform;
    /// Asks who the token belongs to, and that messages can be read with it.
    fn check(&self) -> Result<Who, Fail>;
    /// Hands what comes in to `heard` until `stop`, or until something fails: then it is called
    /// again after a pause. A message `heard` did not write down (`Err`) is not confirmed to the
    /// service, which gives it again.
    fn listen(&self, book: &Book, stop: &Stop, heard: &dyn Heard) -> Result<(), Fail>;
    fn send_text(&self, place: &str, text: &str, buttons: &[Button]) -> Result<(), Fail>;
    fn send_file(&self, place: &str, name: &str, bytes: &[u8]) -> Result<(), Fail>;
    /// A button was heard: its message becomes `text`, without buttons.
    fn pressed(&self, place: &str, press: &Press, text: &str) -> Result<(), Fail>;
    /// The bytes of a file someone sent.
    fn fetch(&self, id: &str) -> Result<Vec<u8>, Fail>;
    /// "typing…", where the service has it.
    fn typing(&self, _place: &str) {}
}

/// Why the window did not do it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It can't now, and nothing was done (no window, signed out): try again later.
    NotNow,
    /// The chat is in a turn that takes no more messages: once it ends.
    Busy,
    /// What to tell the sender.
    No(String),
}

/// A chat as it is now, with what is new in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// Its pane: another one once it goes on in another CLI, with a conversation of its own.
    pub pane: String,
    pub title: String,
    pub project: String,
    pub account: String,
    pub cli: String,
    pub folder: PathBuf,
    /// In a turn.
    pub busy: bool,
    /// Its agent went on without a window and not all it said is read yet (ADR 0006): how its
    /// turn went isn't known, and `items` is empty.
    pub behind: bool,
    /// The items after the one asked for; all of them when that is not there (`found` false).
    pub items: Vec<ChatItem>,
    pub found: bool,
}

/// How much of a chat to look at.
#[derive(Clone, Copy, Debug)]
pub enum Want<'a> {
    /// Not its items.
    State,
    /// The items after `item`, one of pane `pane`. `saved`: a chat that isn't loaded is read
    /// from its saved view; else it has nothing new.
    News {
        pane: &'a str,
        item: Option<&'a str>,
        saved: bool,
    },
}

impl Look {
    /// The items `want` asks for, of a chat that has `all`.
    pub fn take(&mut self, all: &[ChatItem], want: Want) {
        let Want::News { pane, item, .. } = want else {
            return;
        };
        let at = item
            .filter(|_| pane == self.pane)
            .and_then(|id| all.iter().rposition(|i| i.id() == id));
        self.found = at.is_some() || item.is_none();
        self.items = all[at.map_or(0, |i| i + 1)..].to_vec();
    }
}

/// What a bot asks of the window. Calls block until the window did it.
pub trait Desk: Send + Sync {
    /// The local projects (id, name).
    fn projects(&self) -> Result<Vec<(String, String)>, Refused>;
    /// The accounts a chat can go on as (id, name), and the one `chat` runs as.
    #[allow(clippy::type_complexity)]
    fn accounts(
        &self,
        chat: Option<&str>,
    ) -> Result<(Vec<(String, String)>, Option<String>), Refused>;
    /// Opens a chat and gives its id. `account` None: the project's own.
    fn open(&self, project: &str, account: Option<&str>, setup: &Setup) -> Result<String, Refused>;
    /// Hands a message to the chat's agent and gives the message's item id.
    fn send(&self, chat: &str, text: &str, files: &[PathBuf]) -> Result<String, Refused>;
    /// The chat now; None once it is closed.
    fn look(&self, chat: &str, want: Want) -> Result<Option<Look>, Refused>;
    fn stop(&self, chat: &str) -> Result<(), Refused>;
    /// Goes on as another account, as the chip under the chat does. The chat keeps its id.
    fn switch(&self, chat: &str, account: &str, setup: &Setup) -> Result<(), Refused>;
    /// Answers the tool approval `req`, asked at `at`.
    fn approve(
        &self,
        chat: &str,
        req: &str,
        at: i64,
        allow: bool,
        may: Approvals,
    ) -> Result<(), Refused>;
    /// Answers the agent's questions of the tool item `ask` (question, answer).
    fn answer(&self, chat: &str, ask: &str, answers: Vec<(String, String)>) -> Result<(), Refused>;
    /// Someone not on the list wrote to the bot: the user should see it.
    fn stranger(&self, platform: Platform, who: &Attempt);
}

/// Waits between tries: 1 s doubling to a minute.
pub(crate) fn backoff(tries: u32) -> Duration {
    Duration::from_secs((1u64 << tries.min(6)).min(60))
}

/// Now, in Unix ms.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
