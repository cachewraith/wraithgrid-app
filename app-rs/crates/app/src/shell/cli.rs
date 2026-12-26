//! Chats for `wraithgrid list|read|send|wait|new --chat` (#283): the host relays each request
//! as a `gui` action and the window answers from the chats it runs, driven as web access drives
//! them (`shell/web.rs`). A refusal goes back in an `ok` reply (`core::chats::Refusal`). There is
//! no way to answer an approval here: the user does that in the window.

use gpui_kit::*;
use serde_json::{json, Value};
use wraithgrid_chat::said::said;
use wraithgrid_chat::{views, ChatThread};
use wraithgrid_core::chats::{find, shown_id, ChatRow, Refusal, CHAT_ACTION};
use wraithgrid_core::config::{Config, Pane, Workspace};
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::types::PaneView;
use wraithgrid_i18n::t;

use super::first::same_folder;
use super::Shell;

type Refused = (Refusal, String);

pub(super) fn about_chats(action: &Value) -> bool {
    action["kind"] == CHAT_ACTION
}

fn text<'a>(action: &'a Value, key: &str) -> Option<&'a str> {
    action.get(key).and_then(Value::as_str)
}

/// The window a request is for: the one with the chat it names or comes from, else the one that
/// shows the project it names, else the one used last.
pub(super) fn window_for(lead: &super::Lead, action: &Value, cx: &mut AsyncApp) -> super::Lead {
    let Some(shell) = lead.upgrade() else {
        return lead.clone();
    };
    let (pane, project) = cx.update(|cx| {
        let c = shell.read(cx).config();
        let named = ["id", "from", "paneId"].iter();
        let pane = (named.filter_map(|k| text(action, k)))
            .find_map(|id| find(c, id))
            .map(|(_, p)| p.id.clone());
        let new = about_chats(action) || action.get("workspace").is_some();
        let project = (new.then(|| project_for(c, action).ok())).flatten();
        (pane, project.map(|w| w.id.clone()))
    });
    let project = project.filter(|_| pane.is_none() || text(action, "workspace").is_some());
    match (project, pane) {
        (Some(ws), _) => lead.clone().showing(&ws),
        (None, Some(pane)) => lead.clone().holding(&pane),
        (None, None) => lead.clone(),
    }
}

/// Answers one request. Sending and opening need the window, so with it closed (the app may
/// still run in the tray) chats can't be reached at all, rather than half.
pub(super) async fn answer(this: &super::Lead, action: &Value, cx: &mut AsyncApp) -> Value {
    let this = window_for(this, action, cx);
    let closed = || Refusal::Unreachable.reply("the Wraithgrid window is closed; open it");
    let done = cx.update(|cx| {
        let (shell, window) = this.open()?;
        let run = |window: &mut Window, cx: &mut App| {
            shell.update(cx, |s, cx| s.chat_request(action, window, cx))
        };
        window.update(cx, |_, window, cx| run(window, cx)).ok()
    });
    match done {
        None => closed(),
        Some(Err((kind, message))) => kind.reply(message),
        Some(Ok(Answer::Now(reply))) => reply,
        // A chat not shown since the app started: its saved view, read off the UI thread, and
        // no agent started just to look at it.
        Some(Ok(Answer::Saved { pane, last, steps })) => {
            cx.background_spawn(async move {
                let dir = wraithgrid_core::paths::current_user_data_dir().join("chats");
                let thread = ChatThread::parse(views::load_view(&dir, &pane).as_deref());
                json!({ "ok": true, "state": "idle", "messages": said(&thread.items, last, steps) })
            })
            .await
        }
    }
}

enum Answer {
    Now(Value),
    Saved {
        pane: String,
        last: usize,
        steps: bool,
    },
}

/// The project a new chat goes to: the one named, else the caller's, else the one on the
/// caller's folder, else the one shown.
fn project_for<'a>(c: &'a Config, action: &Value) -> Result<&'a Workspace, Refused> {
    if let Some(q) = text(action, "workspace") {
        let named = |w: &&Workspace| w.name.to_lowercase() == q.to_lowercase();
        return (c.workspaces.iter().find(|w| w.id == q))
            .or_else(|| c.workspaces.iter().find(named))
            .ok_or((Refusal::NotFound, format!("No workspace \"{q}\".")));
    }
    if let Some((w, _)) = text(action, "from").and_then(|id| find(c, id)) {
        return Ok(w);
    }
    let home = home_dir();
    let on = |dir: &str| {
        let dir = resolve_user_path(dir, &home);
        c.workspaces.iter().find(move |w| {
            w.project_folder()
                .is_some_and(|f| same_folder(&resolve_user_path(&f, &home_dir()), &dir))
        })
    };
    Ok(text(action, "cwd")
        .or(text(action, "here"))
        .and_then(on)
        .unwrap_or_else(|| c.active()))
}

/// The account a new chat runs as: the one named, else the project's, the default, the first.
fn account_for(c: &Config, ws: &Workspace, named: Option<&str>) -> Result<String, Refused> {
    let usable = |id: &str| {
        c.account(id)
            .is_some_and(|a| a.signed_in && c.opens_chat(a.cli))
    };
    if let Some(q) = named {
        let a = (c.accounts.iter().find(|a| a.id == q))
            .or_else(|| {
                c.accounts
                    .iter()
                    .find(|a| a.name.to_lowercase() == q.to_lowercase())
            })
            .ok_or((Refusal::NotFound, format!("No account \"{q}\".")))?;
        if usable(&a.id) {
            return Ok(a.id.clone());
        }
        let why = match a.signed_in {
            false => "is not signed in yet",
            true => "has no chat view; open a terminal with new --account",
        };
        return Err((Refusal::Failed, format!("{} {why}.", a.name)));
    }
    ws.account_id
        .iter()
        .chain(&c.settings.default_account_id)
        .chain(c.accounts.iter().map(|a| &a.id))
        .find(|id| usable(id))
        .cloned()
        .ok_or((
            Refusal::Failed,
            t!("Add an account to chat with first.").into(),
        ))
}

impl Shell {
    fn chat_request(
        &mut self,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Answer, Refused> {
        // The host keeps the command out while it is off; checked again where it matters.
        if !self.config().settings.cli_access {
            let off = "command-line access is off (Settings → Command line)";
            return Err((Refusal::Unreachable, off.into()));
        }
        if !self.cloud.signed_in() {
            return Err((
                Refusal::Unreachable,
                "Wraithgrid asks you to sign in".into(),
            ));
        }
        let op = text(action, "op").unwrap_or_default();
        let reply = match op {
            "list" => {
                let c = self.config();
                let chats: Vec<ChatRow> = c
                    .workspaces
                    .iter()
                    .flat_map(|w| w.panes.iter().map(move |p| (w, p)))
                    .filter(|(w, p)| self.is_local_chat(w, p))
                    .map(|(w, p)| self.cli_row(w, p, cx))
                    .collect();
                json!({ "ok": true, "chats": chats })
            }
            "new" => self.cli_new_chat(action, window, cx)?,
            "state" | "read" | "send" => {
                let id = text(action, "id").unwrap_or_default();
                let gone = || (Refusal::NotFound, format!("Chat {id} is closed."));
                let c = self.config();
                let (ws, pane) = find(c, id)
                    .filter(|(w, p)| self.is_local_chat(w, p))
                    .ok_or_else(gone)?;
                let pane_id = pane.id.clone();
                let row = self.cli_row(ws, pane, cx);
                match op {
                    "state" => json!({ "ok": true, "chat": row }),
                    "read" => {
                        let last = action["last"].as_u64().unwrap_or(1) as usize;
                        let steps = action["steps"] == true;
                        let Some(view) = self.chats.get(&pane_id) else {
                            return Ok(Answer::Saved {
                                pane: pane_id,
                                last,
                                steps,
                            });
                        };
                        let messages = said(view.read(cx).items(), last, steps);
                        json!({ "ok": true, "state": row.state, "messages": messages })
                    }
                    _ => {
                        let words = text(action, "text").unwrap_or_default();
                        let view = self.web_chat_view(&pane_id, window, cx).ok_or_else(gone)?;
                        let queued = view
                            .update(cx, |v, cx| v.cli_send(words, cx))
                            .map_err(|e| (Refusal::Failed, e))?;
                        json!({ "ok": true, "queued": queued })
                    }
                }
            }
            _ => return Err((Refusal::Failed, t!("Invalid command").into())),
        };
        Ok(Answer::Now(reply))
    }

    pub(super) fn is_local_chat(&self, ws: &Workspace, p: &Pane) -> bool {
        ws.machine_id.is_none() && p.view == PaneView::Chat && !self.as_terminal.contains(&p.id)
    }

    fn cli_row(&self, ws: &Workspace, p: &Pane, cx: &App) -> ChatRow {
        let c = self.config();
        let account = p.account_id.as_deref().and_then(|id| c.account(id));
        // No view yet: not shown since the app started, so nothing runs in it.
        let view = self.chats.get(&p.id).map(|v| v.read(cx));
        ChatRow {
            id: shown_id(c, p),
            pane_id: p.id.clone(),
            title: p.title.clone(),
            workspace: ws.name.clone(),
            account: account.map_or_else(String::new, |a| a.name.clone()),
            cli: account.map_or("claude", |a| a.cli.as_str()).into(),
            state: view.map_or("idle", |v| v.cli_state()).into(),
            waiting: view.and_then(|v| v.cli_waiting()),
            problem: view.and_then(|v| v.cli_problem()),
            background: view.is_some_and(|v| v.status() == wraithgrid_chat::ChatStatus::Background),
        }
    }

    /// `new --chat`: a chat in the project, with its first message when there is one. What the
    /// user has open and is typing in stays as it is.
    pub(super) fn cli_new_chat(
        &mut self,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, Refused> {
        let fail = |e: &str| (Refusal::Failed, e.to_string());
        let c = self.config();
        let ws = project_for(c, action)?;
        if ws.machine_id.is_some() {
            return Err(fail("That project runs on another machine."));
        }
        let account = account_for(c, ws, text(action, "account"))?;
        let folder = (text(action, "cwd").map(String::from))
            .or_else(|| ws.project_folder())
            .or_else(|| text(action, "here").map(String::from))
            .ok_or_else(|| fail("That project has no folder."))?;
        if !resolve_user_path(&folder, &home_dir()).is_dir() {
            return Err(fail(&t!("Folder not found: {folder}", folder = folder)));
        }
        let ws = ws.id.clone();
        let (focused, zoomed) = (self.focused.clone(), self.zoomed.clone());
        let slot = self.pending_slot.take();
        let id = self.add_pane(Some(ws), Some(account), folder, vec![], false, true, cx);
        if focused.is_some() {
            (self.focused, self.zoomed) = (focused, zoomed);
        }
        self.pending_slot = slot;
        let words = text(action, "text").unwrap_or_default();
        if !words.trim().is_empty() {
            let view = self
                .web_chat_view(&id, window, cx)
                .ok_or_else(|| fail(t!("The chat could not be opened.")))?;
            view.update(cx, |v, cx| v.cli_send(words, cx))
                .map_err(|e| {
                    let e = format!("Chat {id} is open, but its message was not sent: {e}");
                    (Refusal::Failed, e)
                })?;
        }
        cx.notify();
        Ok(json!({ "ok": true, "id": id }))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use wraithgrid_core::chats::Refusal;
    use wraithgrid_core::config::{parse_config, Config};

    use super::{account_for, project_for};

    fn config() -> Config {
        let account = |id: &str, name: &str, cli: &str, signed: bool| {
            json!({ "id": id, "name": name, "cli": cli, "configDir": format!("~/{id}"),
                    "color": "#7c5cff", "signedIn": signed })
        };
        let ws = |id: &str, name: &str, folder: &str, panes: Value| json!({ "id": id, "name": name, "folder": folder, "panes": panes, "layout": null });
        parse_config(
            &json!({
                "version": 1,
                "accounts": [
                    account("a1", "Work", "claude", true),
                    account("a2", "Codex", "codex", true),
                    account("a3", "Out", "claude", false),
                    account("a4", "Cur", "cursor", true)
                ],
                "workspaces": [
                    ws("w1", "App", "/src/app", json!([])),
                    ws("w2", "Docs", "/src/docs", json!([
                        { "id": "p2", "accountId": "a2", "cwd": "/x", "view": "chat", "chatId": "p1" }
                    ]))
                ],
                "activeWorkspace": "w1"
            }),
            true,
        )
        .unwrap()
    }

    #[test]
    fn a_new_chat_lands_in_the_project_it_was_asked_from() {
        let c = config();
        let id = |a: Value| project_for(&c, &a).map(|w| w.id.clone());
        assert_eq!(
            id(json!({ "workspace": "docs", "here": "/src/app" })).unwrap(),
            "w2"
        );
        // From a chat, by the id it had before it changed CLI.
        assert_eq!(
            id(json!({ "from": "p1", "here": "/src/app" })).unwrap(),
            "w2"
        );
        assert_eq!(id(json!({ "here": "/src/docs/" })).unwrap(), "w2");
        assert_eq!(id(json!({ "here": "/elsewhere" })).unwrap(), "w1");
        assert_eq!(
            id(json!({ "workspace": "nope" })).unwrap_err().0,
            Refusal::NotFound
        );
    }

    #[test]
    fn a_new_chat_needs_an_account_that_can_chat() {
        let c = config();
        let get = |q: Option<&str>| account_for(&c, &c.workspaces[0], q);
        assert_eq!(get(None).unwrap(), "a1");
        assert_eq!(get(Some("codex")).unwrap(), "a2");
        assert_eq!(get(Some("nope")).unwrap_err().0, Refusal::NotFound);
        assert!(get(Some("Out")).unwrap_err().1.contains("not signed in"));
        assert!(get(Some("Cur")).unwrap_err().1.contains("no chat view"));
    }
}
