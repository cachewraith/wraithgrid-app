//! `mcp:*` (#172; the MCP handlers of src/main/ipc.ts, mcp.ts) over the wraithgrid-mods crate's
//! `McpManager`: each account's own claude, codex or agy `mcp` command, run with that account's
//! env. Accounts, project folders and binaries come from this process's config, never from
//! the payload; a server's env and header values pass through to the CLI and nowhere else.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use wraithgrid_core::config::Config;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::prefs;
use wraithgrid_mods::mcp_manager::project_account;
use wraithgrid_mods::mods::{ClaudeCli, ClaudeRunner, RunOptions};
use wraithgrid_mods::{CliRunner, FailedAccount, McpDeps, McpManager, NewServer};

use super::{fail, ok};
use crate::panels::env;

pub struct Mcp(Arc<McpManager>);

pub fn setup(app: &AppHandle) {
    app.manage(Mcp(Arc::new(McpManager::new(home_dir()))));
}

fn config(app: &AppHandle) -> Config {
    app.state::<super::config::Store>()
        .0
        .lock()
        .unwrap()
        .get()
        .clone()
}

/// The CLIs' binaries as this config resolves them; a missing one says so per run.
struct Clis(Vec<(&'static str, Option<ClaudeCli>)>);

impl CliRunner for Clis {
    fn run(&self, cli: &str, args: &[String], opts: &RunOptions<'_>) -> Result<String, String> {
        match self.0.iter().find(|(c, _)| *c == cli) {
            Some((_, Some(bin))) => bin.run(args, opts),
            _ => Err(format!(
                "{cli} was not found on PATH. Set its path in Settings."
            )),
        }
    }
}

fn with_deps<R>(config: &Config, f: impl FnOnce(&McpDeps<'_>) -> R) -> R {
    let base = env::spawn_env();
    let clis = Clis(
        wraithgrid_mods::mcp::MCP_CLIS
            .iter()
            .map(|c| (*c, env::cli_binary(config, &base, c).map(ClaudeCli::new)))
            .collect(),
    );
    let accounts = env::accounts(config);
    let env_for = |a: &wraithgrid_mods::Account| env::account_env(config, &base, a);
    let log = |m: &str| eprintln!("wraithgrid: {m}");
    f(&McpDeps {
        accounts: &accounts,
        run: &clis,
        env_for: &env_for,
        log: &log,
        list_timeout: Duration::from_secs(
            prefs::number(&config.settings.prefs, "mcpTimeout").unsigned_abs(),
        ),
    })
}

/// A project's folder, from the config: its own, else the one folder all its chats use.
fn project_dir(config: &Config, ws_id: &str) -> Result<(PathBuf, Option<String>), String> {
    let ws = config
        .workspaces
        .iter()
        .find(|w| w.id == ws_id)
        .ok_or("That project is no longer here.")?;
    if ws.machine_id.is_some() {
        return Err("MCP servers of a project on another machine are not managed here yet.".into());
    }
    let mut folder = ws.folder.trim().to_string();
    if folder.is_empty() {
        let mut cwds: Vec<&str> = ws
            .panes
            .iter()
            .chain(ws.history.iter().map(|h| &h.pane))
            .map(|p| p.cwd.as_str())
            .collect();
        cwds.sort_unstable();
        cwds.dedup();
        if let [one] = cwds[..] {
            folder = one.to_string();
        }
    }
    if folder.is_empty() {
        return Err("This project has no folder yet.".into());
    }
    let dir = resolve_user_path(&folder, &home_dir());
    match std::fs::metadata(&dir) {
        Ok(m) if m.is_dir() => Ok((dir, ws.account_id.clone())),
        _ => Err(format!("Project folder not found: {folder}")),
    }
}

fn str_arg(payload: &Value, key: &str, max: usize) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= max)
        .map(String::from)
}

fn done(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => ok(),
        Err(e) => fail(e),
    }
}

fn failed(r: Result<Vec<FailedAccount>, String>) -> Value {
    match r {
        Ok(failed) => json!({ "ok": true, "failed": failed }),
        Err(e) => fail(e),
    }
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    let rejected = match channel {
        "mcp:list" => json!([]),
        "mcp:add" | "mcp:projectAdd" => fail("Could not add the server"),
        "mcp:remove" | "mcp:projectRemove" => fail("Could not remove the server"),
        "mcp:setEnabled" => fail("Could not switch the server"),
        "mcp:project" => fail("Could not list the project's servers"),
        _ => return None,
    };
    let manager = app.state::<Mcp>().0.clone();
    let cfg = config(app);
    // Never echoes the payload: it can hold env and header values.
    let invalid = |why: &str| {
        eprintln!("wraithgrid: refused {channel}: invalid arguments");
        Some(Ok(match channel {
            "mcp:list" => rejected.clone(),
            _ => fail(why),
        }))
    };
    let server = || NewServer::from_json(payload.get("server").unwrap_or(&Value::Null));
    let job: Box<dyn FnOnce() -> Value + Send> = match channel {
        "mcp:list" => Box::new(move || {
            with_deps(&cfg, |d| {
                let rows: Vec<Value> = manager
                    .list(d)
                    .into_iter()
                    .map(|a| match a.servers {
                        Ok(servers) => {
                            json!({ "accountId": a.account_id, "ok": true, "servers": servers })
                        }
                        Err(e) => json!({ "accountId": a.account_id, "ok": false, "error": e }),
                    })
                    .collect();
                json!(rows)
            })
        }),
        "mcp:add" => {
            let server = match server() {
                Ok(s) => s,
                Err(e) => return invalid(&e),
            };
            let ids: Option<Vec<String>> = payload
                .get("accountIds")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty() && a.len() <= 200)
                .and_then(|a| {
                    a.iter()
                        .map(|x| x.as_str().filter(|s| s.len() <= 200).map(String::from))
                        .collect()
                });
            let Some(ids) = ids else {
                return invalid("Pick at least one account.");
            };
            Box::new(move || with_deps(&cfg, |d| failed(manager.add(d, &server, &ids))))
        }
        "mcp:remove" | "mcp:setEnabled" => {
            let (Some(account), Some(name)) = (
                str_arg(&payload, "accountId", 200),
                str_arg(&payload, "name", 200),
            ) else {
                return invalid("Invalid request");
            };
            let enabled = payload.get("enabled").and_then(Value::as_bool);
            if channel == "mcp:setEnabled" && enabled.is_none() {
                return invalid("Invalid request");
            }
            Box::new(move || {
                with_deps(&cfg, |d| match enabled {
                    Some(on) => done(manager.set_enabled(d, &account, &name, on)),
                    None => done(manager.remove(d, &account, &name)),
                })
            })
        }
        "mcp:project" | "mcp:projectAdd" | "mcp:projectRemove" => {
            let Some(ws) = str_arg(&payload, "workspaceId", 200) else {
                return invalid("Invalid request");
            };
            let new = if channel == "mcp:projectAdd" {
                match server() {
                    Ok(s) => Some(s),
                    Err(e) => return invalid(&e),
                }
            } else {
                None
            };
            let name = str_arg(&payload, "name", 200);
            if channel == "mcp:projectRemove" && name.is_none() {
                return invalid("Invalid request");
            }
            let channel = channel.to_string();
            Box::new(move || {
                let (dir, preferred) = match project_dir(&cfg, &ws) {
                    Ok(p) => p,
                    Err(e) => return fail(e),
                };
                with_deps(&cfg, |d| {
                    let Some(acc) = project_account(d.accounts, preferred.as_deref()) else {
                        return fail("No claude account yet.");
                    };
                    match (channel.as_str(), new, name) {
                        ("mcp:projectAdd", Some(server), _) => {
                            done(manager.add_project(d, &server, &acc.id, &dir))
                        }
                        ("mcp:projectRemove", _, Some(name)) => {
                            done(manager.remove_project(d, &dir, &name))
                        }
                        _ => match manager.project(d, &acc.id, &dir) {
                            Ok(servers) => {
                                json!({ "ok": true, "accountId": acc.id, "servers": servers })
                            }
                            Err(e) => fail(e),
                        },
                    }
                })
            })
        }
        _ => return None,
    };
    Some(Ok(tauri::async_runtime::spawn_blocking(job)
        .await
        .unwrap_or(rejected)))
}
