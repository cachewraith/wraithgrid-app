//! Chats as the `wraithgrid` command names and sees them (#283): an id that stays the same when
//! a chat continues in another CLI (#78, which gives it a new pane), and what the window says
//! about a chat. Chats live in the window, so the command asks it through the host's `gui`
//! frame, which every host relays as it is: no new frame, no protocol change.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::{is_id, Config, Pane, Workspace};

/// The `kind` of a `gui` action about chats; an older window answers it "Invalid command".
pub const CHAT_ACTION: &str = "chat";

/// The pane key a chat continued in another CLI carries: the id it was first listed under.
/// Kept in `Pane::extra`, so an older app loads and keeps it.
const CHAT_ID: &str = "chatId";

fn first_id(pane: &Pane) -> Option<&str> {
    pane.extra
        .get(CHAT_ID)
        .and_then(Value::as_str)
        .filter(|id| is_id(id))
}

fn panes(config: &Config) -> impl Iterator<Item = (&Workspace, &Pane)> {
    config
        .workspaces
        .iter()
        .flat_map(|w| w.panes.iter().map(move |p| (w, p)))
}

/// The id the command shows for a pane: the one the chat began with, unless the chat it came
/// from was opened again from History and has that id itself.
pub fn shown_id(config: &Config, pane: &Pane) -> String {
    match first_id(pane) {
        Some(id) if !panes(config).any(|(_, p)| p.id == id) => {
            // Only one pane answers to an id (a hand-edited config could name it twice).
            let first = panes(config).find(|(_, p)| first_id(p) == Some(id));
            match first {
                Some((_, p)) if p.id != pane.id => pane.id.clone(),
                _ => id.to_string(),
            }
        }
        _ => pane.id.clone(),
    }
}

/// The open pane an id names: its own id, else the one it is shown under.
pub fn find<'a>(config: &'a Config, id: &str) -> Option<(&'a Workspace, &'a Pane)> {
    panes(config)
        .find(|(_, p)| p.id == id)
        .or_else(|| panes(config).find(|(_, p)| first_id(p) == Some(id)))
}

/// `to` carries on the chat of `from` in a pane of its own: it takes over the id scripts know,
/// and `from`, now in History, goes by its own.
pub fn carry_id(from: &mut Pane, to: &mut Pane) {
    let id = first_id(from).unwrap_or(&from.id).to_string();
    from.extra.remove(CHAT_ID);
    to.extra.insert(CHAT_ID.into(), id.into());
}

/// Only pane `pane_id` keeps the id it carries: a chat opened again from History and continued
/// once more takes it back from the pane it was continued in before.
pub fn claim_id(config: &mut Config, pane_id: &str) {
    let Some(id) = panes(config)
        .find(|(_, p)| p.id == pane_id)
        .and_then(|(_, p)| first_id(p))
        .map(String::from)
    else {
        return;
    };
    for w in &mut config.workspaces {
        let closed = w.history.iter_mut().map(|h| &mut h.pane);
        for p in w.panes.iter_mut().chain(closed) {
            if p.id != pane_id && first_id(p) == Some(&id) {
                p.extra.remove(CHAT_ID);
            }
        }
    }
}

/// A chat, as the window reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatRow {
    pub id: String,
    /// Its pane now: not `id` once the chat continued in another CLI.
    pub pane_id: String,
    pub title: String,
    pub workspace: String,
    pub account: String,
    pub cli: String,
    /// `running`, `idle`, `blocked` or `exited`.
    pub state: String,
    /// Blocked: what waits for the user in the window.
    pub waiting: Option<String>,
    /// Idle, but what it was last sent failed or was not sent.
    pub problem: Option<String>,
    /// Idle, with a task of its own still running in the background.
    pub background: bool,
}

/// Why the window didn't do it. Sent in an `ok` reply: the host passes only a failure's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Failed,
    NotFound,
    Unreachable,
}

impl Refusal {
    pub fn reply(self, message: impl Into<String>) -> Value {
        json!({ "ok": true, "refused": self.word(), "message": message.into() })
    }

    fn word(self) -> &'static str {
        match self {
            Refusal::Failed => "failed",
            Refusal::NotFound => "not-found",
            Refusal::Unreachable => "unreachable",
        }
    }

    /// The refusal in a window's reply and its message; None when it did what was asked.
    pub fn of(reply: &Value) -> Option<(Refusal, String)> {
        let kind = match reply.get("refused")?.as_str()? {
            "not-found" => Refusal::NotFound,
            "unreachable" => Refusal::Unreachable,
            _ => Refusal::Failed,
        };
        let message = reply.get("message").and_then(Value::as_str);
        Some((kind, message.unwrap_or("The window refused it.").into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;

    fn config(panes: Value) -> Config {
        parse_config(
            &json!({
                "version": 1,
                "accounts": [{ "id": "a1", "name": "Work", "configDir": "~/a", "color": "#7c5cff" }],
                "workspaces": [{ "id": "w", "name": "proj", "panes": panes, "layout": null }],
                "activeWorkspace": "w"
            }),
            true,
        )
        .unwrap()
    }

    fn pane(id: &str) -> Value {
        json!({ "id": id, "accountId": "a1", "cwd": "~", "view": "chat" })
    }

    /// The chat moves to pane `to`, as `continue_in_cli` does; the old pane is returned.
    fn hand_off(c: &mut Config, to: &str) -> Pane {
        let mut old = c.workspaces[0].panes[0].clone();
        let mut next = old.clone();
        next.id = to.into();
        carry_id(&mut old, &mut next);
        c.workspaces[0].panes[0] = next;
        // Through the file, as after a restart.
        *c = parse_config(&serde_json::from_str(&c.to_json()).unwrap(), true).unwrap();
        old
    }

    #[test]
    fn a_chat_keeps_its_id_through_switches_to_other_clis() {
        let mut c = config(json!([pane("p1")]));
        assert_eq!(shown_id(&c, &c.workspaces[0].panes[0]), "p1");
        hand_off(&mut c, "p2");
        let old = hand_off(&mut c, "p3");
        assert_eq!(shown_id(&c, &c.workspaces[0].panes[0]), "p1");
        assert_eq!(find(&c, "p1").unwrap().1.id, "p3");
        assert_eq!(find(&c, "p3").unwrap().1.id, "p3");
        assert!(find(&c, "p2").is_none());
        // The one left behind goes by its own id.
        assert_eq!((old.id.as_str(), first_id(&old)), ("p2", None));
    }

    #[test]
    fn the_first_chat_opened_again_has_its_id_back() {
        let mut c = config(json!([pane("p1")]));
        let old = hand_off(&mut c, "p2");
        c.workspaces[0].panes.push(old);
        let p = &c.workspaces[0].panes;
        assert_eq!(shown_id(&c, &p[0]), "p2");
        assert_eq!(shown_id(&c, &p[1]), "p1");
        assert_eq!(find(&c, "p1").unwrap().1.id, "p1");
    }

    #[test]
    fn a_chat_continued_twice_answers_as_its_newest() {
        let mut c = config(json!([pane("p1")]));
        let old = hand_off(&mut c, "p2");
        c.workspaces[0].panes.insert(0, old);
        hand_off(&mut c, "p3");
        claim_id(&mut c, "p3");
        assert_eq!(find(&c, "p1").unwrap().1.id, "p3");
        let ids: Vec<String> = (c.workspaces[0].panes.iter())
            .map(|p| shown_id(&c, p))
            .collect();
        assert_eq!(ids, ["p1", "p2"]);
    }

    #[test]
    fn a_bad_or_repeated_saved_id_is_not_used() {
        let with = |id: &str, chat: &str| {
            let mut p = pane(id);
            p["chatId"] = chat.into();
            p
        };
        let c = config(json!([
            with("p2", "../x"),
            with("p3", "p1"),
            with("p4", "p1")
        ]));
        let ids: Vec<String> = (c.workspaces[0].panes.iter())
            .map(|p| shown_id(&c, p))
            .collect();
        assert_eq!(ids, ["p2", "p1", "p4"]);
    }

    #[test]
    fn a_refusal_reads_back() {
        let r = Refusal::NotFound.reply("gone");
        assert_eq!(Refusal::of(&r), Some((Refusal::NotFound, "gone".into())));
        assert_eq!(Refusal::of(&json!({ "ok": true })), None);
    }
}
