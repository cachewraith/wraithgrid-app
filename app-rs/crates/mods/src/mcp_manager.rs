//! The MCP screen's actions over every account whose CLI has an `mcp` command (#172; the
//! Rust side of `src/main/mcp.ts`): list, add, remove and switch, each through that account's
//! own CLI. Like the mods manager it remembers what it last listed, so a remove or a switch can
//! only name a row the user was shown. A command that carried secrets never has them in the
//! error it returns or in the log.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use crate::mcp::{
    add_args, get_args, list_args, parse_claude_scope, parse_list, remove_args, scrub, toggle_args,
    McpServer, NewServer, CHANGE_TIMEOUT, MCP_CLIS,
};
use crate::mod_manager::{batched, FailedAccount};
use crate::mods::{Env, RunOptions};
use crate::Account;

const NO_LONGER_LISTED: &str = mark!("That server is no longer listed. Refresh the list.");
const PARALLEL: usize = 4;

/// Runs an agent CLI (`claude`, `codex`, `agy`) with these arguments; Ok is its stdout.
pub trait CliRunner: Sync {
    fn run(&self, cli: &str, args: &[String], opts: &RunOptions<'_>) -> Result<String, String>;
}

impl<F> CliRunner for F
where
    F: Fn(&str, &[String], &RunOptions<'_>) -> Result<String, String> + Sync,
{
    fn run(&self, cli: &str, args: &[String], opts: &RunOptions<'_>) -> Result<String, String> {
        self(cli, args, opts)
    }
}

/// What each action needs from the app, fresh each call.
#[derive(Clone, Copy)]
pub struct McpDeps<'a> {
    pub accounts: &'a [Account],
    pub run: &'a dyn CliRunner,
    /// The env an account's CLI runs with (its panes' env: config-dir variable set).
    pub env_for: &'a (dyn Fn(&Account) -> Env + Sync),
    pub log: &'a (dyn Fn(&str) + Sync),
    /// How long a list may take: claude health-checks every server for it (`mcpTimeout`).
    pub list_timeout: Duration,
}

impl<'a> McpDeps<'a> {
    /// The accounts whose CLI is managed here, in config order.
    pub fn mcp_accounts(&self) -> Vec<&'a Account> {
        self.accounts
            .iter()
            .filter(|a| MCP_CLIS.contains(&a.cli.as_str()))
            .collect()
    }

    fn account(&self, id: &str) -> Option<&'a Account> {
        self.mcp_accounts().into_iter().find(|a| a.id == id)
    }
}

/// One account's servers, or why its CLI could not list them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountServers {
    pub account_id: String,
    pub servers: Result<Vec<McpServer>, String>,
}

/// The claude account a project's servers are read and changed with: the project's own when
/// it is a claude one, else the first claude account.
pub fn project_account<'a>(
    accounts: &'a [Account],
    preferred: Option<&str>,
) -> Option<&'a Account> {
    let claude = || accounts.iter().filter(|a| a.cli == "claude");
    claude()
        .find(|a| Some(a.id.as_str()) == preferred)
        .or_else(|| claude().next())
}

#[derive(Default)]
struct State {
    listed: Vec<(String, Vec<McpServer>)>,
    /// Per project folder: the account it was read with and its project-only servers.
    projects: Vec<(PathBuf, String, Vec<McpServer>)>,
}

pub struct McpManager {
    home_dir: PathBuf,
    state: Mutex<State>,
}

impl McpManager {
    pub fn new(home_dir: impl Into<PathBuf>) -> Self {
        McpManager {
            home_dir: home_dir.into(),
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run_list(
        &self,
        deps: &McpDeps<'_>,
        acc: &Account,
        cwd: &Path,
    ) -> Result<Vec<McpServer>, String> {
        let env = (deps.env_for)(acc);
        let opts = RunOptions {
            env: &env,
            cwd,
            timeout: deps.list_timeout,
        };
        let out = deps.run.run(&acc.cli, &list_args(&acc.cli), &opts)?;
        parse_list(&acc.cli, &out)
    }

    /// Asks each account's CLI for its servers. agy has one config for the whole machine, so
    /// it is asked once and its answer stands for every agy account.
    pub fn list(&self, deps: &McpDeps<'_>) -> Vec<AccountServers> {
        let accounts = deps.mcp_accounts();
        let first_agy = accounts
            .iter()
            .find(|a| a.cli == "agy")
            .map(|a| a.id.clone());
        let asked: Vec<&Account> = accounts
            .iter()
            .copied()
            .filter(|a| a.cli != "agy" || Some(&a.id) == first_agy.as_ref())
            .collect();
        let read = batched(&asked, PARALLEL, |acc| {
            self.run_list(deps, acc, &self.home_dir)
        });
        let answer = |id: &str| -> Result<Vec<McpServer>, String> {
            let i = asked.iter().position(|a| a.id == id).expect("asked");
            read[i].clone()
        };
        let mut out = Vec::new();
        let mut st = self.state();
        st.listed.clear();
        for acc in accounts {
            let id = if acc.cli == "agy" {
                first_agy.clone().expect("an agy account")
            } else {
                acc.id.clone()
            };
            let servers = answer(&id);
            if let Ok(list) = &servers {
                st.listed.push((acc.id.clone(), list.clone()));
            }
            out.push(AccountServers {
                account_id: acc.id.clone(),
                servers,
            });
        }
        out
    }

    fn change(
        &self,
        deps: &McpDeps<'_>,
        acc: &Account,
        args: &[String],
        cwd: &Path,
        secrets: &[&str],
    ) -> Result<(), String> {
        let env = (deps.env_for)(acc);
        let opts = RunOptions {
            env: &env,
            cwd,
            timeout: CHANGE_TIMEOUT,
        };
        deps.run
            .run(&acc.cli, args, &opts)
            .map(|_| ())
            .map_err(|e| scrub(&e, secrets))
    }

    /// Adds a server at user scope for each named account, one at a time; Ok names the
    /// accounts whose CLI refused it. agy accounts share one config: it is added there once.
    pub fn add(
        &self,
        deps: &McpDeps<'_>,
        server: &NewServer,
        account_ids: &[String],
    ) -> Result<Vec<FailedAccount>, String> {
        let mut targets: Vec<&Account> = Vec::new();
        for id in account_ids {
            let acc = deps
                .account(id)
                .ok_or(t!("That account is no longer here."))?;
            let shared = acc.cli == "agy" && targets.iter().any(|t| t.cli == "agy");
            if !shared && !targets.iter().any(|t| t.id == acc.id) {
                targets.push(acc);
            }
        }
        if targets.is_empty() {
            return Err(t!("Pick at least one account.").into());
        }
        let secrets = server.secrets();
        let mut failed = Vec::new();
        for acc in targets {
            let step = add_args(&acc.cli, server, "user")
                .and_then(|args| self.change(deps, acc, &args, &self.home_dir, &secrets));
            match step {
                Ok(()) => (deps.log)(&format!(
                    "added MCP server {} for {}",
                    server.name, acc.name
                )),
                Err(error) => failed.push(FailedAccount {
                    account: acc.name.clone(),
                    error,
                }),
            }
        }
        Ok(failed)
    }

    /// Removes a listed server from one account through its CLI.
    pub fn remove(&self, deps: &McpDeps<'_>, account_id: &str, name: &str) -> Result<(), String> {
        let acc = deps.account(account_id).ok_or(tr(NO_LONGER_LISTED))?;
        let row = self.listed_row(account_id, name).filter(|r| r.removable);
        let row = row.ok_or(tr(NO_LONGER_LISTED))?;
        let args = remove_args(&acc.cli, &row.name, &row.scope)
            .ok_or(t!("That server cannot be removed from here."))?;
        self.change(deps, acc, &args, &self.home_dir, &[])?;
        (deps.log)(&format!("removed MCP server {name} from {}", acc.name));
        Ok(())
    }

    /// Switches a listed server on or off, where its CLI has a command for it (agy).
    pub fn set_enabled(
        &self,
        deps: &McpDeps<'_>,
        account_id: &str,
        name: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let acc = deps.account(account_id).ok_or(tr(NO_LONGER_LISTED))?;
        let row = self.listed_row(account_id, name).filter(|r| r.toggleable);
        let row = row.ok_or(tr(NO_LONGER_LISTED))?;
        let args = toggle_args(&acc.cli, &row.name, enabled)
            .ok_or(t!("That server cannot be switched from here."))?;
        self.change(deps, acc, &args, &self.home_dir, &[])?;
        let did = if enabled { "enabled" } else { "disabled" };
        (deps.log)(&format!("{did} MCP server {name} for {}", acc.name));
        Ok(())
    }

    fn listed_row(&self, account_id: &str, name: &str) -> Option<McpServer> {
        let st = self.state();
        let (_, list) = st.listed.iter().find(|(k, _)| k == account_id)?;
        list.iter().find(|s| s.name == name).cloned()
    }

    /// The servers only a project has (`.mcp.json`, or claude's local scope for that folder):
    /// what claude lists in the folder minus what it lists in the home dir, each with the
    /// scope `claude mcp get` names.
    pub fn project(
        &self,
        deps: &McpDeps<'_>,
        account_id: &str,
        dir: &Path,
    ) -> Result<Vec<McpServer>, String> {
        let acc = deps
            .account(account_id)
            .filter(|a| a.cli == "claude")
            .ok_or(t!("No claude account yet."))?;
        let (here, home) = thread::scope(|s| {
            let home = s.spawn(|| self.run_list(deps, acc, &self.home_dir));
            (
                self.run_list(deps, acc, dir),
                home.join().expect("no panic"),
            )
        });
        let home = home?;
        let only: Vec<McpServer> = here?
            .into_iter()
            .filter(|s| matches!(s.scope.as_str(), "user" | "project"))
            .filter(|s| !home.iter().any(|h| h.name == s.name))
            .collect();
        let scoped = batched(&only, PARALLEL, |row| {
            let env = (deps.env_for)(acc);
            let opts = RunOptions {
                env: &env,
                cwd: dir,
                timeout: deps.list_timeout,
            };
            // Only the Scope line is read; the rest (env values too) is dropped here.
            let scope = get_args(&row.name)
                .and_then(|args| deps.run.run("claude", &args, &opts).ok())
                .and_then(|out| parse_claude_scope(&out))
                .unwrap_or_else(|| "project".into());
            let removable = row.removable && matches!(scope.as_str(), "project" | "local");
            McpServer {
                scope,
                removable,
                ..row.clone()
            }
        });
        let mut st = self.state();
        st.projects.retain(|(d, _, _)| d != dir);
        st.projects
            .push((dir.to_path_buf(), acc.id.clone(), scoped.clone()));
        Ok(scoped)
    }

    /// Adds a project-scoped server (`claude mcp add-json -s project`, in the folder).
    pub fn add_project(
        &self,
        deps: &McpDeps<'_>,
        server: &NewServer,
        account_id: &str,
        dir: &Path,
    ) -> Result<(), String> {
        let acc = deps
            .account(account_id)
            .filter(|a| a.cli == "claude")
            .ok_or(t!("No claude account yet."))?;
        let args = add_args("claude", server, "project")?;
        self.change(deps, acc, &args, dir, &server.secrets())?;
        (deps.log)(&format!(
            "added project MCP server {} with {}",
            server.name, acc.name
        ));
        Ok(())
    }

    /// Removes a server the last project list showed, from that folder.
    pub fn remove_project(&self, deps: &McpDeps<'_>, dir: &Path, name: &str) -> Result<(), String> {
        let (account_id, row) = {
            let st = self.state();
            let (_, acc, list) = st
                .projects
                .iter()
                .find(|(d, _, _)| d == dir)
                .ok_or(tr(NO_LONGER_LISTED))?;
            let row = list.iter().find(|s| s.name == name && s.removable);
            (acc.clone(), row.cloned().ok_or(tr(NO_LONGER_LISTED))?)
        };
        let acc = deps.account(&account_id).ok_or(tr(NO_LONGER_LISTED))?;
        let args = remove_args("claude", &row.name, &row.scope)
            .ok_or(t!("That server cannot be removed from here."))?;
        self.change(deps, acc, &args, dir, &[])?;
        (deps.log)(&format!("removed project MCP server {name}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type Call = (String, String, String, PathBuf);

    /// Fake CLIs: answers by CLI, account dir and command line; records each call.
    struct Fake {
        calls: Mutex<Vec<Call>>,
        answer: fn(&str, &str, &str, &Path) -> Result<String, String>,
    }

    impl Fake {
        fn new(answer: fn(&str, &str, &str, &Path) -> Result<String, String>) -> Self {
            Fake {
                calls: Mutex::new(Vec::new()),
                answer,
            }
        }
        fn lines(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .map(|(cli, acc, line, _)| format!("{cli} {acc}: {line}"))
                .collect()
        }
    }

    impl CliRunner for Fake {
        fn run(&self, cli: &str, args: &[String], opts: &RunOptions<'_>) -> Result<String, String> {
            let acc = opts.env.get("DIR").cloned().unwrap_or_default();
            let line = args.join(" ");
            self.calls.lock().unwrap().push((
                cli.into(),
                acc.clone(),
                line.clone(),
                opts.cwd.to_path_buf(),
            ));
            (self.answer)(cli, &acc, &line, opts.cwd)
        }
    }

    fn account(id: &str, cli: &str) -> Account {
        Account {
            id: id.into(),
            name: format!("{id}-name"),
            cli: cli.into(),
            config_dir: format!("~/.wraithgrid/accounts/{id}"),
        }
    }

    fn env_for(acc: &Account) -> Env {
        Env::from([("DIR".to_string(), acc.id.clone())])
    }

    fn with<R>(fake: &Fake, accounts: &[Account], f: impl FnOnce(&McpDeps<'_>) -> R) -> R {
        let log = |_: &str| {};
        f(&McpDeps {
            accounts,
            run: fake,
            env_for: &env_for,
            log: &log,
            list_timeout: Duration::from_secs(60),
        })
    }

    fn lists(cli: &str, _acc: &str, line: &str, _cwd: &Path) -> Result<String, String> {
        match (cli, line) {
            ("claude", "mcp list") => Ok("files: npx -y fs - ✓ Connected\n".into()),
            ("codex", "mcp list --json") => Ok(r#"[{"name":"files","enabled":true,"transport":{"type":"stdio","command":"npx","args":[],"env":{"K":"v"}}}]"#.into()),
            ("agy", "mcp list") => Ok("NAME  TYPE  STATUS  COMMAND/URL\nweb  http  enabled  https://x.example/mcp\n".into()),
            (_, l) if l.starts_with("mcp add") && l.contains("FAILME") => {
                Err("Command failed: cli mcp add FAILME-sekrit".into())
            }
            _ => Ok(String::new()),
        }
    }

    #[test]
    fn list_asks_each_account_and_agy_once() {
        let fake = Fake::new(lists);
        let accounts = [
            account("c1", "claude"),
            account("x1", "codex"),
            account("g1", "agy"),
            account("g2", "agy"),
            account("gem", "gemini"),
        ];
        let out = with(&fake, &accounts, |d| McpManager::new("/home").list(d));
        let ids: Vec<_> = out.iter().map(|a| a.account_id.as_str()).collect();
        assert_eq!(ids, ["c1", "x1", "g1", "g2"]);
        assert_eq!(out[2].servers, out[3].servers);
        let mut calls = fake.lines();
        calls.sort();
        assert_eq!(
            calls,
            [
                "agy g1: mcp list",
                "claude c1: mcp list",
                "codex x1: mcp list --json"
            ]
        );
    }

    #[test]
    fn add_runs_each_cli_in_turn_and_never_returns_a_secret() {
        let fake = Fake::new(lists);
        let accounts = [
            account("c1", "claude"),
            account("x1", "codex"),
            account("g1", "agy"),
            account("g2", "agy"),
        ];
        let server = NewServer::from_json(&json!({
            "name": "files", "transport": "stdio", "command": "npx",
            "env": [{ "key": "TOKEN", "value": "FAILME-sekrit" }]
        }))
        .unwrap();
        let ids: Vec<String> = ["c1", "x1", "g1", "g2"].map(String::from).to_vec();
        let failed = with(&fake, &accounts, |d| {
            McpManager::new("/home").add(d, &server, &ids)
        })
        .unwrap();
        // agy's two accounts share a config: one add.
        assert_eq!(fake.lines().len(), 3);
        assert_eq!(failed.len(), 3);
        for f in &failed {
            assert!(!f.error.contains("sekrit"), "{}", f.error);
        }
        let err = with(&fake, &accounts, |d| {
            McpManager::new("/home").add(d, &server, &["nope".into()])
        });
        assert!(err.is_err());
    }

    #[test]
    fn add_reports_a_cli_that_cannot_take_the_server() {
        let fake = Fake::new(lists);
        let accounts = [account("c1", "claude"), account("x1", "codex")];
        let server = NewServer::from_json(&json!({
            "name": "s", "transport": "sse", "url": "https://x.example/sse"
        }))
        .unwrap();
        let ids = vec!["c1".to_string(), "x1".to_string()];
        let failed = with(&fake, &accounts, |d| {
            McpManager::new("/home").add(d, &server, &ids)
        })
        .unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].account, "x1-name");
        assert!(failed[0].error.contains("SSE"));
        assert_eq!(fake.lines(), ["claude c1: mcp add-json -s user s {\"type\":\"sse\",\"url\":\"https://x.example/sse\",\"headers\":{}}"]);
    }

    #[test]
    fn remove_and_switch_only_listed_rows() {
        let fake = Fake::new(lists);
        let accounts = [account("c1", "claude"), account("g1", "agy")];
        let m = McpManager::new("/home");
        assert!(with(&fake, &accounts, |d| m.remove(d, "c1", "files")).is_err());
        with(&fake, &accounts, |d| m.list(d));
        with(&fake, &accounts, |d| m.remove(d, "c1", "files")).unwrap();
        assert!(with(&fake, &accounts, |d| m.remove(d, "c1", "other")).is_err());
        // claude has no enable/disable command; agy does.
        assert!(with(&fake, &accounts, |d| m.set_enabled(d, "c1", "files", false)).is_err());
        with(&fake, &accounts, |d| m.set_enabled(d, "g1", "web", false)).unwrap();
        let calls = fake.lines();
        assert!(calls.contains(&"claude c1: mcp remove files".to_string()));
        assert!(calls.contains(&"agy g1: mcp disable web".to_string()));
    }

    fn project_lists(_cli: &str, _acc: &str, line: &str, cwd: &Path) -> Result<String, String> {
        let in_project = cwd == Path::new("/proj");
        match line {
            "mcp list" if in_project => Ok("files: npx - ✓ Connected\ndb: pg - ⏸ Pending approval\nmine: x - ✓ Connected\n".into()),
            "mcp list" => Ok("files: npx - ✓ Connected\n".into()),
            "mcp get db" => Ok("db:\n  Scope: Project config (shared via .mcp.json)\n  Environment:\n    PW=sekrit\n".into()),
            "mcp get mine" => Ok("mine:\n  Scope: Local config (private to you in this project)\n".into()),
            _ => Ok(String::new()),
        }
    }

    #[test]
    fn project_lists_what_only_the_folder_has_with_its_scope() {
        let fake = Fake::new(project_lists);
        let accounts = [
            account("x1", "codex"),
            account("c1", "claude"),
            account("c2", "claude"),
        ];
        assert_eq!(project_account(&accounts, Some("c2")).unwrap().id, "c2");
        assert_eq!(project_account(&accounts, Some("x1")).unwrap().id, "c1");
        let m = McpManager::new("/home");
        let rows = with(&fake, &accounts, |d| m.project(d, "c1", Path::new("/proj"))).unwrap();
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.scope.as_str()))
            .collect();
        assert_eq!(got, [("db", "project"), ("mine", "local")]);
        assert!(!serde_json::to_string(&rows).unwrap().contains("sekrit"));
        with(&fake, &accounts, |d| {
            m.remove_project(d, Path::new("/proj"), "mine")
        })
        .unwrap();
        assert!(fake
            .lines()
            .contains(&"claude c1: mcp remove mine -s local".to_string()));
        assert!(with(&fake, &accounts, |d| m.remove_project(
            d,
            Path::new("/proj"),
            "files"
        ))
        .is_err());
        assert!(with(&fake, &accounts, |d| m.project(d, "x1", Path::new("/proj"))).is_err());
    }
}
