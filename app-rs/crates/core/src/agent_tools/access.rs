//! Who may use what (#281): a call names its pane, and reaches only that pane's own project,
//! when the user turned the tools on for it.

use crate::config::{pane_owner, Config, Pane, Workspace};
use crate::types::PaneView;

/// The pane a call comes from and its project. A side chat's or a drawer's id stands for the
/// chat it belongs to; a closed chat (in History) is no caller.
pub struct Caller<'a> {
    pub project: &'a Workspace,
    pub pane: &'a Pane,
}

pub fn caller<'a>(config: &'a Config, pane_id: &str) -> Option<Caller<'a>> {
    let id = pane_owner(pane_id);
    config.workspaces.iter().find_map(|project| {
        let pane = project.panes.iter().find(|p| p.id == id)?;
        Some(Caller { project, pane })
    })
}

/// The tool sets the project has on. Previews run on this computer only.
pub fn sets_on(project: &Workspace) -> Vec<&'static str> {
    let mut on = vec![];
    if project.preview.agent && project.machine_id.is_none() {
        on.push(super::preview::SET.id);
    }
    on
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

    /// Continue as… in another CLI puts a new pane in the old one's place (`shell/handoff.rs`)
    /// and moves the old one to History; the new agent goes on with the same page.
    #[test]
    fn after_an_account_switch_the_new_pane_has_the_page_and_the_old_one_nothing() {
        let mut c = config();
        let secret = [3u8; 32];
        let old_key = super::super::key::pane_key(&secret, "p-1");
        let mut next = c.workspaces[0].panes[0].clone();
        next.id = "p-new".into();
        next.account_id = Some("other".into());
        c.workspaces[0].panes[0] = next;
        assert!(caller(&c, "p-1").is_none());
        let now = caller(&c, "p-new").unwrap();
        assert_eq!(preview_pane(&now).unwrap().id, "v-1");
        assert_eq!(sets_on(now.project), ["preview"]);
        // The old pane's key says nothing about the new one.
        assert!(!super::super::key::fits(&secret, "p-new", &old_key));
    }
}
