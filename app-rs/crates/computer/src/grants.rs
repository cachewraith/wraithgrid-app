//! Which chat may use which apps (#289). Kept in memory only: access ends with the chat, with
//! the conversation in it, with a switch to another account or CLI, and with Wraithgrid.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use wraithgrid_core::config::{Config, Pane};

use crate::policy::App;

/// Whose agent runs in the chat now. Another account, another CLI (a new pane) or a new
/// conversation is another one, and is asked for again.
#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub pane: String,
    pub account: Option<String>,
    /// None until the CLI has named its conversation.
    pub session: Option<String>,
}

impl Who {
    pub fn of(pane: &Pane) -> Who {
        Who {
            pane: pane.id.clone(),
            account: pane.account_id.clone(),
            session: pane.chat_session_id.clone(),
        }
    }

    /// The same agent still, now that `now` is known.
    pub fn goes_on_as(&self, now: &Who) -> bool {
        self.pane == now.pane
            && self.account == now.account
            && (self.session.is_none() || self.session == now.session)
    }
}

/// One chat's allowed apps. A copy handed to a running action still ends with it.
#[derive(Clone, Debug)]
pub struct Grant {
    pub who: Who,
    pub apps: Vec<App>,
    live: Arc<AtomicBool>,
}

impl Grant {
    fn new(who: Who) -> Grant {
        Grant {
            who,
            apps: vec![],
            live: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn allows(&self, app: &App) -> bool {
        self.is_live() && self.apps.iter().any(|a| a.id == app.id)
    }

    pub fn is_live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }

    fn end(&self) {
        self.live.store(false, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct Grants(Vec<Grant>);

impl Grants {
    /// The chat's access as it is now; none yet is an empty one.
    pub fn of(&mut self, who: &Who) -> Grant {
        self.settle(who);
        self.0
            .iter()
            .find(|g| g.who.pane == who.pane)
            .cloned()
            .unwrap_or_else(|| Grant::new(who.clone()))
    }

    /// The user allowed `app` for the chat.
    pub fn allow(&mut self, who: &Who, app: App) {
        self.settle(who);
        let at = self.0.iter().position(|g| g.who.pane == who.pane);
        let at = at.unwrap_or_else(|| {
            self.0.push(Grant::new(who.clone()));
            self.0.len() - 1
        });
        let apps = &mut self.0[at].apps;
        if !apps.iter().any(|a| a.id == app.id) {
            apps.push(app);
        }
    }

    /// Ends what was given to another agent in this chat, and learns the conversation's name.
    fn settle(&mut self, now: &Who) {
        self.0.retain_mut(|g| {
            if g.who.pane != now.pane {
                return true;
            }
            if !g.who.goes_on_as(now) {
                g.end();
                return false;
            }
            g.who = now.clone();
            true
        });
    }

    /// After every change of the config: the chats whose access ended (closed, continued as
    /// another account or CLI, started over, or computer use switched off).
    pub fn keep(&mut self, config: &Config) -> Vec<String> {
        let mut over = vec![];
        self.0.retain_mut(|g| {
            let pane = config
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.id == g.who.pane)
                .map(Who::of)
                .filter(|now| config.settings.computer_use && g.who.goes_on_as(now));
            match pane {
                Some(now) => {
                    g.who = now;
                    true
                }
                None => {
                    g.end();
                    over.push(g.who.pane.clone());
                    false
                }
            }
        });
        over
    }

    pub fn end(&mut self, pane: &str) {
        self.0.retain(|g| {
            let gone = g.who.pane == pane;
            if gone {
                g.end();
            }
            !gone
        });
    }

    /// Stop: every chat's.
    pub fn end_all(&mut self) -> Vec<String> {
        self.0
            .drain(..)
            .map(|g| {
                g.end();
                g.who.pane
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wraithgrid_core::config::{parse_config, CONFIG_VERSION};

    fn app(name: &str) -> App {
        App {
            id: format!("/usr/bin/{name}"),
            name: name.into(),
        }
    }

    fn config() -> Config {
        let pane = |id: &str| {
            json!({ "id": id, "title": "t", "cwd": "/p", "accountId": "work", "args": [],
                "shell": false, "resume": false, "view": "chat" })
        };
        let v = json!({ "version": CONFIG_VERSION, "accounts": [], "activeWorkspace": "a",
            "settings": { "computerUse": true },
            "workspaces": [{ "id": "a", "name": "a", "layout": null, "folder": "/p",
                "panes": [pane("p-1"), pane("p-2")] }] });
        parse_config(&v, true).unwrap()
    }

    fn who(c: &Config, ix: usize) -> Who {
        Who::of(&c.workspaces[0].panes[ix])
    }

    #[test]
    fn an_app_is_allowed_for_one_chat_only() {
        let (c, mut g) = (config(), Grants::default());
        g.allow(&who(&c, 0), app("gedit"));
        assert!(g.of(&who(&c, 0)).allows(&app("gedit")));
        assert!(!g.of(&who(&c, 0)).allows(&app("gimp")));
        assert!(!g.of(&who(&c, 1)).allows(&app("gedit")));
    }

    #[test]
    fn a_switch_of_account_or_cli_asks_again() {
        let (mut c, mut g) = (config(), Grants::default());
        g.allow(&who(&c, 0), app("gedit"));
        let running = g.of(&who(&c, 0));
        // Continue as another account of the same CLI: the pane stays (`switch_account`).
        c.workspaces[0].panes[0].account_id = Some("home".into());
        assert_eq!(g.keep(&c), ["p-1"]);
        assert!(!running.is_live(), "an action under way ends too");
        assert!(!g.of(&who(&c, 0)).allows(&app("gedit")));
        // And back: it stays ended.
        c.workspaces[0].panes[0].account_id = Some("work".into());
        assert!(!g.of(&who(&c, 0)).allows(&app("gedit")));

        // Another CLI puts a new pane in its place that keeps the chat's id (`shell/handoff.rs`).
        g.allow(&who(&c, 0), app("gedit"));
        let mut old = c.workspaces[0].panes[0].clone();
        let mut next = old.clone();
        next.id = "p-new".into();
        next.account_id = Some("codex".into());
        wraithgrid_core::chats::carry_id(&mut old, &mut next);
        c.workspaces[0].panes[0] = next;
        assert_eq!(g.keep(&c), ["p-1"]);
        let now = wraithgrid_core::agent_tools::access::caller(&c, "p-1").unwrap();
        assert!(!g.of(&Who::of(now.pane)).allows(&app("gedit")));

        // Also when no change of the config was seen in between.
        g.allow(&who(&c, 1), app("gedit"));
        c.workspaces[0].panes[1].account_id = Some("home".into());
        assert!(!g.of(&who(&c, 1)).allows(&app("gedit")));
    }

    #[test]
    fn it_ends_with_the_chat_and_its_conversation() {
        let (mut c, mut g) = (config(), Grants::default());
        g.allow(&who(&c, 0), app("gedit"));
        // The CLI names the conversation after the first message: still the same one.
        c.workspaces[0].panes[0].chat_session_id = Some("s-1".into());
        assert!(g.keep(&c).is_empty());
        assert!(g.of(&who(&c, 0)).allows(&app("gedit")));
        c.workspaces[0].panes[0].chat_session_id = Some("s-2".into());
        assert_eq!(g.keep(&c), ["p-1"]);

        g.allow(&who(&c, 0), app("gedit"));
        c.workspaces[0].panes.remove(0);
        assert_eq!(g.keep(&c), ["p-1"]);

        g.allow(&who(&c, 0), app("gedit"));
        c.settings.computer_use = false;
        assert_eq!(g.keep(&c).len(), 1);
        assert!(g.is_empty());
    }

    #[test]
    fn stop_ends_every_chats() {
        let (c, mut g) = (config(), Grants::default());
        g.allow(&who(&c, 0), app("gedit"));
        g.allow(&who(&c, 1), app("gimp"));
        let running = g.of(&who(&c, 1));
        assert_eq!(g.end_all(), ["p-1", "p-2"]);
        assert!(!running.is_live() && g.is_empty());
    }
}
