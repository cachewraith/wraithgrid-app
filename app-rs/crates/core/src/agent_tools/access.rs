//! Who may use what (#281): a call names its pane, and reaches only that pane's own project,
//! when the user turned the tools on for it.

use crate::chats;
use crate::config::{pane_owner, Config, Pane, Workspace};
use crate::types::PaneView;

/// The pane a call comes from and its project. A chat goes by the id it keeps when it continues
/// as another account or CLI (`chats.rs`): that is the one its process is given. A side chat's or a drawer's id stands for the
/// chat it belongs to; a closed chat (in History) is no caller.
pub struct Caller<'a> {
    pub project: &'a Workspace,
    pub pane: &'a Pane,
}

pub fn caller<'a>(config: &'a Config, pane_id: &str) -> Option<Caller<'a>> {
    let (project, pane) = chats::find(config, pane_owner(pane_id))?;
    Some(Caller { project, pane })
}

/// The tool sets the project has on. Previews run on this computer only.
pub fn sets_on(project: &Workspace) -> Vec<&'static str> {
    let mut on = vec![];
    if project.preview.agent && project.machine_id.is_none() {
        on.push(super::preview::SET.id);
    }
    on
}

/// Computer use (#289): one switch for the app, since what it reaches is the user's desktop, not a
/// project's; each app is then allowed by chat. Only a chat on this computer, where what the
/// agent does is listed.
pub fn computer_on(config: &Config, project: &Workspace, pane: &Pane) -> bool {
    config.settings.computer_use && project.machine_id.is_none() && pane.view == PaneView::Chat
}

/// Which preview the caller means: the one in its own folder (a race runner's or a worktree's),
/// else the project's.
pub fn preview_pane<'a>(c: &Caller<'a>) -> Option<&'a Pane> {
    let previews = || {
        c.project
            .panes
            .iter()
            .filter(|p| p.view == PaneView::Preview)
    };
    previews()
        .find(|p| p.cwd == c.pane.cwd)
        .or_else(|| previews().find(|p| p.cwd == c.project.folder))
        .or_else(|| previews().next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;
    use serde_json::{json, Value};

    fn pane(id: &str, cwd: &str, view: &str) -> Value {
        json!({ "id": id, "title": "t", "cwd": cwd, "accountId": null, "args": [], "shell": true, "resume": false, "view": view })
    }

    fn config() -> Config {
        let ws = |id: &str, agent: Value, panes: Vec<Value>| {
            json!({ "id": id, "name": id, "layout": null, "folder": "/p",
                "preview": { "command": "x", "url": "", "agent": agent }, "panes": panes })
        };
        let v = json!({ "version": crate::config::CONFIG_VERSION, "accounts": [],
            "activeWorkspace": "a", "workspaces": [
            ws("a", json!(true), vec![
                pane("p-1", "/p", "terminal"), pane("p-2", "/wt", "terminal"),
                pane("v-0", "/other", "preview"), pane("v-1", "/p", "preview"),
                pane("v-2", "/wt", "preview"),
            ]),
            ws("b", json!(false), vec![pane("p-3", "/p", "terminal"), pane("v-3", "/p", "preview")]),
        ] });
        parse_config(&v, true).unwrap()
    }

    #[test]
    fn a_caller_reaches_only_its_own_projects_preview() {
        let c = config();
        let of = |id: &str| caller(&c, id).map(|x| preview_pane(&x).unwrap().id.clone());
        assert_eq!(of("p-1").as_deref(), Some("v-1"));
        // Its own folder's preview first (a worktree's).
        assert_eq!(of("p-2").as_deref(), Some("v-2"));
        assert_eq!(of("p-3").as_deref(), Some("v-3"));
        // A side chat and a drawer stand for their chat; an unknown id is nobody.
        assert_eq!(of("p-1-side").as_deref(), Some("v-1"));
        assert!(caller(&c, "p-9").is_none());
        assert!(caller(&c, "").is_none());
    }

    #[test]
    fn tools_are_on_only_where_the_user_turned_them_on() {
        let mut c = config();
        let on = |c: &Config, id: &str| sets_on(caller(c, id).unwrap().project);
        assert_eq!(on(&c, "p-1"), ["preview"]);
        assert!(on(&c, "p-3").is_empty());
        c.workspaces[0].machine_id = Some("m".into());
        assert!(on(&c, "p-1").is_empty());
    }

    #[test]
    fn computer_use_is_for_chats_on_this_computer_once_switched_on() {
        let mut c = config();
        let on = |c: &Config| {
            let who = caller(c, "p-1").unwrap();
            computer_on(c, who.project, who.pane)
        };
        c.workspaces[0].panes[0].view = PaneView::Chat;
        assert!(!on(&c), "off by default");
        c.settings.computer_use = true;
        assert!(on(&c));
        c.workspaces[0].machine_id = Some("m".into());
        assert!(!on(&c), "another computer's");
        c.workspaces[0].machine_id = None;
        c.workspaces[0].panes[0].view = PaneView::Terminal;
        assert!(!on(&c), "a terminal lists nothing");
    }

    /// Continue as… in another CLI puts a new pane in the old one's place (`shell/handoff.rs`)
    /// and moves the old one to History; the new agent, started under the id the chat keeps,
    /// goes on with the same page. A closed chat is nobody.
    #[test]
    fn after_an_account_switch_the_chat_goes_on_with_the_same_page() {
        let mut c = config();
        let mut old = c.workspaces[0].panes[0].clone();
        let mut next = old.clone();
        next.id = "p-new".into();
        next.account_id = Some("other".into());
        chats::carry_id(&mut old, &mut next);
        c.workspaces[0].panes[0] = next.clone();
        let id = chats::shown_id(&c, &next);
        assert_eq!(id, "p-1");
        for id in ["p-1", "p-new", "p-1-side"] {
            let now = caller(&c, id).unwrap();
            assert_eq!(now.pane.id, "p-new");
            assert_eq!(preview_pane(&now).unwrap().id, "v-1");
            assert_eq!(sets_on(now.project), ["preview"]);
        }
        c.workspaces[0].panes.remove(0);
        assert!(caller(&c, "p-1").is_none());
    }
}
