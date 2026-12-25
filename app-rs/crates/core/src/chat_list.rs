//! Every chat in the config as one list, for the search over all of them (#278): open or in a
//! project's History, each once, with the account it runs as now. A chat continued in another
//! CLI (#78) is a new pane there and its old one goes to History; the new one names the old
//! ([`CONTINUED_FROM`]), so the two are one row here.

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::agent_cli::AgentCli;
use crate::config::{Config, Extra, Pane, Workspace};

/// The pane ids a chat was continued from, newest first. An extra key: 2.19.0 and before keep
/// it without knowing it.
const CONTINUED_FROM: &str = "continuedFrom";
/// More steps back than this are not kept.
const CONTINUED_MAX: usize = 20;

/// The extra keys of a pane that carries `old` on in another CLI.
pub fn continues(old: &Pane) -> Extra {
    let mut ids = vec![old.id.clone()];
    ids.extend(continued_from(old));
    ids.truncate(CONTINUED_MAX);
    let mut extra = old.extra.clone();
    extra.insert(CONTINUED_FROM.into(), json!(ids));
    extra
}

fn continued_from(p: &Pane) -> Vec<String> {
    let list = p.extra.get(CONTINUED_FROM).and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .take(CONTINUED_MAX)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatRow {
    /// Its pane id, then those of the closed chats it was continued from, newest first.
    pub panes: Vec<String>,
    pub title: String,
    pub workspace: String,
    pub project: String,
    /// The account it runs as now; None when that was removed.
    pub account: Option<String>,
    pub account_name: String,
    pub cli: Option<AgentCli>,
    pub open: bool,
    /// When it was last used (ms) as far as the config knows; 0: it doesn't.
    pub used_at: i64,
}

/// Every chat, open ones first.
pub fn all_chats(c: &Config) -> Vec<ChatRow> {
    let open = c
        .workspaces
        .iter()
        .flat_map(|w| w.panes.iter().map(move |p| (w, p, None)));
    let closed = c.workspaces.iter().flat_map(|w| {
        w.history
            .iter()
            .map(move |h| (w, &h.pane, Some(h.closed_at)))
    });
    let closed_ids: HashSet<&str> = closed.clone().map(|(_, p, _)| p.id.as_str()).collect();
    let mut out: Vec<ChatRow> = Vec::new();
    // Chats another one carries on, which then have no row of their own.
    let mut carried: HashSet<String> = HashSet::new();
    let all: Vec<(&Workspace, &Pane, Option<i64>)> = open.chain(closed).collect();
    for (_, p, _) in &all {
        carried.extend(
            continued_from(p)
                .into_iter()
                .filter(|id| *id != p.id && closed_ids.contains(id.as_str())),
        );
    }
    let mut taken: HashSet<String> = HashSet::new();
    let (heads, parts): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|(_, p, _)| !carried.contains(&p.id));
    // After the heads, what none of them took (links in a circle): nothing stays hidden.
    for (w, p, closed_at) in heads.into_iter().chain(parts) {
        if p.shell || !taken.insert(p.id.clone()) {
            continue;
        }
        let mut panes = vec![p.id.clone()];
        for id in continued_from(p) {
            if carried.contains(&id) && taken.insert(id.clone()) {
                panes.push(id);
            }
        }
        let account = p.account_id.as_deref().and_then(|id| c.account(id));
        out.push(ChatRow {
            panes,
            title: p.title.clone(),
            workspace: w.id.clone(),
            project: w.name.clone(),
            account: account.map(|a| a.id.clone()),
            account_name: account.map_or("Removed account".into(), |a| a.name.clone()),
            cli: account.map(|a| a.cli),
            open: closed_at.is_none(),
            used_at: p.last_turn_at.or(closed_at).unwrap_or(0),
        });
    }
    out
}

/// What the list is narrowed to; None: everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatFilter {
    pub workspace: Option<String>,
    pub account: Option<String>,
    pub cli: Option<AgentCli>,
}

impl ChatFilter {
    pub fn takes(&self, r: &ChatRow) -> bool {
        self.workspace.as_ref().is_none_or(|w| *w == r.workspace)
            && (self.account.is_none() || self.account == r.account)
            && (self.cli.is_none() || self.cli == r.cli)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{parse_config, ArchivedChat};

    fn pane(id: &str, account: &str) -> Value {
        json!({"id": id, "accountId": account, "cwd": "~/p", "args": [], "shell": false,
            "title": format!("Chat {id}"), "resume": false, "hasConversation": true, "view": "chat"})
    }

    fn config(panes: Vec<Value>, history: Vec<Value>) -> Config {
        let mut base = serde_json::to_value(crate::config::default_config()).unwrap();
        base["accounts"] = json!([
            {"id": "work", "name": "Work", "configDir": "~/a", "color": "#112233",
             "signedIn": true, "cli": "claude"},
            {"id": "cx", "name": "Codex one", "configDir": "~/b", "color": "#112233",
             "signedIn": true, "cli": "codex"},
        ]);
        base["workspaces"][0]["panes"] = json!(panes);
        base["workspaces"][0]["layout"] = Value::Null;
        base["workspaces"][0]["history"] = json!(history
            .into_iter()
            .map(|p| json!({"pane": p, "closedAt": 50}))
            .collect::<Vec<_>>());
        parse_config(&base, false).unwrap()
    }

    fn row(c: &Config, id: &str) -> ChatRow {
        let all = all_chats(c);
        let hits: Vec<_> = all.iter().filter(|r| r.panes[0] == id).collect();
        assert_eq!(hits.len(), 1, "{id} in {all:?}");
        hits[0].clone()
    }

    #[test]
    fn open_and_closed_chats_are_listed_but_no_shells() {
        let mut shell = pane("s", "work");
        shell["shell"] = json!(true);
        let c = config(vec![pane("a", "work"), shell], vec![pane("b", "cx")]);
        assert_eq!(all_chats(&c).len(), 2);
        assert!(row(&c, "a").open);
        let b = row(&c, "b");
        assert_eq!((b.open, b.used_at), (false, 50));
        assert_eq!(
            (b.account_name.as_str(), b.cli),
            ("Codex one", Some(AgentCli::Codex))
        );
    }

    #[test]
    fn a_chat_moved_to_another_account_shows_it() {
        // Within a CLI the pane stays and only its account changes (#29).
        let mut c = config(vec![pane("a", "work")], vec![]);
        c.workspaces[0].panes[0].account_id = Some("cx".into());
        assert_eq!(all_chats(&c).len(), 1);
        assert_eq!(row(&c, "a").account.as_deref(), Some("cx"));
    }

    /// As `Shell::continue_in_cli` does it (#78).
    fn hand_off(c: &mut Config, to: &str, account: &str) {
        let w = &mut c.workspaces[0];
        let old = w.panes[0].clone();
        w.panes[0] = Pane {
            id: to.into(),
            account_id: Some(account.into()),
            extra: continues(&old),
            ..old.clone()
        };
        w.history.insert(
            0,
            ArchivedChat {
                pane: old,
                closed_at: 60,
            },
        );
    }

    #[test]
    fn a_chat_continued_in_another_cli_shows_once_with_its_current_account() {
        let mut c = config(vec![pane("a", "work")], vec![pane("z", "work")]);
        hand_off(&mut c, "b", "cx");
        hand_off(&mut c, "d", "work");
        // Through the file, as after a restart.
        let c = parse_config(&serde_json::from_str(&c.to_json()).unwrap(), false).unwrap();
        assert_eq!(all_chats(&c).len(), 2);
        let r = row(&c, "d");
        assert_eq!(r.panes, ["d", "b", "a"]);
        assert_eq!(r.account.as_deref(), Some("work"));
        // The middle one deleted from History: still one row.
        let mut fewer = c.clone();
        fewer.workspaces[0].history.retain(|h| h.pane.id != "b");
        assert_eq!(row(&fewer, "d").panes, ["d", "a"]);
        // The new one deleted: the old chat is on its own again.
        let mut gone = c.clone();
        gone.workspaces[0].panes.clear();
        assert_eq!(row(&gone, "b").panes, ["b", "a"]);
        // The old one reopened is a chat of its own.
        let mut back = c;
        let old = back.workspaces[0].history.remove(0).pane;
        assert_eq!(old.id, "b");
        back.workspaces[0].panes.push(old);
        assert!(row(&back, "b").open);
        assert_eq!(row(&back, "d").panes, ["d", "a"]);
    }

    #[test]
    fn a_damaged_link_hides_nothing() {
        let mut a = pane("a", "work");
        a["continuedFrom"] = json!(["a", 7, "gone"]);
        let mut b = pane("b", "work");
        b["continuedFrom"] = json!("a");
        let c = config(vec![], vec![a, b]);
        assert_eq!(all_chats(&c).len(), 2);
        // Two closed chats naming each other still show.
        let mut a = pane("a", "work");
        a["continuedFrom"] = json!(["b"]);
        let mut b = pane("b", "work");
        b["continuedFrom"] = json!(["a"]);
        assert_eq!(all_chats(&config(vec![], vec![a, b])).len(), 1);
    }

    #[test]
    fn filters_narrow_the_list() {
        let c = config(vec![pane("a", "work"), pane("b", "cx")], vec![]);
        let ids = |f: &ChatFilter| -> Vec<String> {
            let all = all_chats(&c);
            let kept = all.into_iter().filter(|r| f.takes(r));
            kept.map(|r| r.panes[0].clone()).collect()
        };
        let mut f = ChatFilter::default();
        assert_eq!(ids(&f), ["a", "b"]);
        f.account = Some("cx".into());
        assert_eq!(ids(&f), ["b"]);
        f.cli = Some(AgentCli::Claude);
        assert!(ids(&f).is_empty());
        let other = ChatFilter {
            workspace: Some("other".into()),
            ..Default::default()
        };
        assert!(ids(&other).is_empty());
    }
}
