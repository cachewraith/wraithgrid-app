//! "From claude and codex" on the project page: the sessions the accounts' CLIs keep for the
//! project's folders that are no chat here yet (`chat:cliSessions`), and one of them read as
//! entries for the view when it is opened (`chat:cliTranscript`). Folders and accounts come
//! from the config, never from the window; the reading is wraithgrid-chat's `cli_sessions`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{json, Value};
use tauri::AppHandle;
use wraithgrid_chat::cli_sessions::{
    merge_sessions, read_transcript, CliAccount, ProjectFolder, SessionCache, SessionCli,
};
use wraithgrid_chat::is_valid_session_id;
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::{Account, Config, Workspace};
use wraithgrid_core::paths::{home_dir, resolve_user_path};

use super::super::fail;
use super::{config, id};

const REMOTE: &str = "Only on this computer for now";
/// A project's folders looked in: its own, its worktrees', its chats'.
const FOLDERS_MAX: usize = 32;

static CACHE: LazyLock<SessionCache> = LazyLock::new(SessionCache::new);

/// The project's folder, its worktrees' (with a port) and its chats' folders, open or closed.
fn project_folders(ws: &Workspace, home: &Path) -> Vec<ProjectFolder> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let configured = std::iter::once(ws.folder.as_str())
        .chain(ws.worktree_ports.iter().map(|w| w.dir.as_str()))
        .chain(ws.panes.iter().map(|p| p.cwd.as_str()))
        .chain(ws.history.iter().map(|h| h.pane.cwd.as_str()));
    configured
        .filter(|c| !c.trim().is_empty())
        .filter_map(|c| {
            let path = resolve_user_path(c, home);
            seen.insert(path.clone()).then(|| ProjectFolder {
                configured: c.to_string(),
                path,
            })
        })
        .take(FOLDERS_MAX)
        .collect()
}

fn session_cli(a: &Account) -> Option<SessionCli> {
    match a.cli {
        AgentCli::Claude => Some(SessionCli::Claude),
        AgentCli::Codex => Some(SessionCli::Codex),
        _ => None,
    }
}

fn cli_account(a: &Account, home: &Path) -> Option<CliAccount> {
    Some(CliAccount {
        id: a.id.clone(),
        cli: session_cli(a)?,
        dir: resolve_user_path(&a.config_dir, home),
    })
}

/// Every claude and codex account, the project's own first (a session two accounts share
/// through the same folder is listed once, under it).
fn cli_accounts(cfg: &Config, ws: &Workspace, home: &Path) -> Vec<CliAccount> {
    let mut list: Vec<&Account> = cfg.accounts.iter().collect();
    list.sort_by_key(|a| Some(&a.id) != ws.account_id.as_ref());
    list.into_iter()
        .filter_map(|a| cli_account(a, home))
        .collect()
}

/// Session ids that already are a chat, open or in History, in any project.
fn known_ids(cfg: &Config) -> HashSet<String> {
    cfg.workspaces
        .iter()
        .flat_map(|w| w.panes.iter().chain(w.history.iter().map(|h| &h.pane)))
        .filter_map(|p| p.chat_session_id.clone())
        .collect()
}

fn workspace<'a>(cfg: &'a Config, p: &Value) -> Result<&'a Workspace, Value> {
    let ws_id = id(p, "workspaceId").ok_or_else(|| fail("Invalid request"))?;
    let ws = cfg
        .workspaces
        .iter()
        .find(|w| w.id == ws_id)
        .ok_or_else(|| fail("That project is gone."))?;
    if ws.machine_id.is_some() {
        return Err(fail(REMOTE));
    }
    Ok(ws)
}

pub(super) async fn list(app: &AppHandle, p: &Value) -> Value {
    let cfg = config(app);
    let ws = match workspace(&cfg, p) {
        Ok(ws) => ws,
        Err(e) => return e,
    };
    let home = home_dir();
    let folders = project_folders(ws, &home);
    let accounts = cli_accounts(&cfg, ws, &home);
    let known = known_ids(&cfg);
    tauri::async_runtime::spawn_blocking(move || {
        let per_account = accounts.iter().map(|a| CACHE.scan(a, &folders)).collect();
        json!({ "ok": true, "sessions": merge_sessions(per_account, &known) })
    })
    .await
    .unwrap_or_else(|_| fail("Could not read the sessions."))
}

pub(super) async fn transcript(app: &AppHandle, p: &Value) -> Value {
    let cfg = config(app);
    let ws = match workspace(&cfg, p) {
        Ok(ws) => ws,
        Err(e) => return e,
    };
    let (Some(account_id), Some(session_id)) = (
        id(p, "accountId"),
        p.get("sessionId")
            .and_then(Value::as_str)
            .filter(|s| is_valid_session_id(s))
            .map(String::from),
    ) else {
        return fail("Invalid request");
    };
    let home = home_dir();
    let Some(account) = cfg
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .and_then(|a| cli_account(a, &home))
    else {
        return fail("That account is gone.");
    };
    let folders = project_folders(ws, &home);
    tauri::async_runtime::spawn_blocking(move || {
        match read_transcript(&account, &folders, &session_id) {
            Ok((entries, cwd)) => json!({ "ok": true, "entries": entries, "cwd": cwd }),
            Err(e) => fail(e),
        }
    })
    .await
    .unwrap_or_else(|_| fail("Could not read the conversation."))
}
