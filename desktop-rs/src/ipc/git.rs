//! `git:*` and `project:suggestIcons` (src/main/ipc.ts + git.ts) over the wraithgrid-git
//! crate. Git runs in the pane's folder as this process's config has it, never a renderer
//! path; every git call is blocking, so it runs on the blocking pool. `git:clone` is the one
//! that takes a folder from the renderer: the parent the user picked for a new project.
//! Worktree setup and races (#168) touch only worktrees Wraithgrid made (under
//! ~/.wraithgrid/worktrees, or marked as ours elsewhere; checked here), plus the race's own source folder for Keep; the setup command is the project's,
//! from this process's config.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use wraithgrid_core::config::Config;
use wraithgrid_core::paths::{
    contract_home, home_dir, is_strictly_inside, new_worktrees_root, resolve_user_path,
    worktrees_root,
};
use wraithgrid_core::prefs;
use wraithgrid_git::{
    add_worktree_with, branch_diff, check_worktree, cleanup_worktree, clone_repo, commit_all,
    commit_files, compare_trees, copy_setup_files, create_pull_request, discard_file,
    discard_runner, folder_facts, gh_cli, git_diff, git_log, git_show, git_status, head_commit,
    is_own_worktree, issue_list, issue_view, keep_runner, list_branches, pr_draft, pr_view,
    pull_branch, pull_request_link, push_branch, remove_worktree, snapshot_tree,
    suggest_setup_command, switch_branch, top_level_names, turn_diff, valid_commit_id, FolderFacts,
    GitCli, GitStatus, KeepHow, PrRequest, Submodules, SwitchTarget, Unavailable, WorktreeFrom,
    WorktreeOptions, PR_BODY_MAX, PR_TITLE_MAX,
};

use super::fail;

pub fn setup(_app: &AppHandle) {}

fn config(app: &AppHandle) -> Config {
    app.state::<super::config::Store>()
        .0
        .lock()
        .unwrap()
        .get()
        .clone()
}

/// The pane's folder, resolved, from this process's own config.
fn pane_cwd(cfg: &Config, pane_id: &str) -> Option<PathBuf> {
    cfg.workspaces
        .iter()
        .flat_map(|w| w.panes.iter())
        .find(|p| p.id == pane_id)
        .map(|p| resolve_user_path(&p.cwd, &home_dir()))
}

fn machine_of_pane(cfg: &Config, pane_id: &str) -> Option<String> {
    cfg.workspaces
        .iter()
        .find(|w| w.panes.iter().any(|p| p.id == pane_id))
        .and_then(|w| w.machine_id.clone())
}

fn str_arg<'a>(payload: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= max)
}

const NO_REMOTE_FILES: &str =
    "Files of panes on another machine can\u{2019}t be chosen from here yet.";
/// Bytes of a repository path (the contract counts 4096 characters).
const FILE_PATH_MAX: usize = 4 * 4096;

/// The files to commit, as the diff lists them (`gitCommitArgs`).
fn file_list(list: &Value) -> Option<Vec<String>> {
    let list = list.as_array().filter(|l| (1..=5000).contains(&l.len()))?;
    list.iter()
        .map(|f| {
            f.as_str()
                .filter(|s| !s.is_empty() && s.len() <= FILE_PATH_MAX)
        })
        .map(|f| f.map(String::from))
        .collect()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .expect("git task panicked")
}

fn action(r: Result<String, String>) -> Value {
    match r {
        Ok(detail) => json!({ "ok": true, "detail": detail }),
        Err(e) => fail(e),
    }
}

/// gh on the login shell's PATH, like the panes' CLIs. Blocks until that PATH is known: call
/// inside `blocking`.
fn gh() -> GitCli {
    gh_cli(Some(crate::sys::env::process_path()))
}

/// A Wraithgrid worktree folder (real path under ~/.wraithgrid/worktrees, or one made in the
/// folder chosen in Settings, which git's own dir says we made), or None. The path goes to git, so dunce keeps it plain on Windows (git cannot use std's \\?\C:\ form).
fn own_worktree(cwd: &str) -> Option<PathBuf> {
    let home = home_dir();
    let dir = dunce::canonicalize(resolve_user_path(cwd, &home)).ok()?;
    let inside = dunce::canonicalize(worktrees_root(&home))
        .is_ok_and(|root| is_strictly_inside(&dir, &root));
    (inside || is_own_worktree(&dir)).then_some(dir)
}

/// The git for a new worktree: one that fetches first (Settings → from the remote) must fail
/// rather than wait for an ssh host-key or passphrase answer nobody can type.
fn worktree_git(fetches: bool) -> GitCli {
    let mut git = GitCli::default();
    if fetches
        && std::env::var_os("GIT_SSH_COMMAND").is_none()
        && std::env::var_os("GIT_SSH").is_none()
    {
        git.env
            .push(("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()));
    }
    git
}

/// Idle worktree cleanup (`git:worktreeCleanup`): the window names worktrees whose chats are
/// all closed or settled; each must also be in this process's own view of things (no open,
/// unsettled pane on it) and pass every git check in `cleanup_worktree`. Days come from the
/// config, never the window.
fn cleanup_worktrees(cfg: &Config, dirs: Vec<String>) -> Value {
    let days = prefs::number(&cfg.settings.prefs, "worktreeCleanupDays");
    if days <= 0 {
        return json!({ "ok": true, "removed": [], "kept": [] });
    }
    let home = home_dir();
    let mut roots = vec![worktrees_root(&home)];
    if let Ok(chosen) =
        new_worktrees_root(&home, prefs::text(&cfg.settings.prefs, "worktreeFolder"))
    {
        roots.push(chosen);
    }
    let real = |p: &std::path::Path| dunce::canonicalize(p).ok();
    let in_use: Vec<PathBuf> = cfg
        .workspaces
        .iter()
        .flat_map(|w| w.panes.iter())
        .filter(|p| !p.settled)
        .filter_map(|p| real(&resolve_user_path(&p.cwd, &home)))
        .collect();
    let idle_ms = days * 86_400_000;
    let now = wraithgrid_git::now_ms();
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    for d in dirs {
        let dir = resolve_user_path(&d, &home);
        let Some(real_dir) = real(&dir) else {
            kept.push(json!({ "dir": d, "why": "not there" }));
            continue;
        };
        if in_use
            .iter()
            .any(|u| u == &real_dir || u.starts_with(&real_dir))
        {
            kept.push(json!({ "dir": d, "why": "a chat is open on it" }));
            continue;
        }
        let Some(root) = roots
            .iter()
            .find(|r| real(r).is_some_and(|r| is_strictly_inside(&real_dir, &r)))
        else {
            kept.push(json!({ "dir": d, "why": "outside the worktree folder" }));
            continue;
        };
        match cleanup_worktree(&GitCli::default(), &real_dir, root, idle_ms, now) {
            Ok(()) => {
                eprintln!(
                    "wraithgrid: removed idle worktree {}",
                    contract_home(&real_dir.to_string_lossy(), &home.to_string_lossy())
                );
                removed.push(d);
            }
            Err(why) => kept.push(json!({ "dir": d, "why": why })),
        }
    }
    json!({ "ok": true, "removed": removed, "kept": kept })
}

/// The git for a clone: a big repository takes far longer than a push, and ssh must fail
/// rather than wait for a host-key or passphrase answer nobody can type (unless the user set
/// their own ssh command).
fn clone_git() -> GitCli {
    let mut git = GitCli {
        slow_timeout: Duration::from_secs(30 * 60),
        ..GitCli::default()
    };
    if std::env::var_os("GIT_SSH_COMMAND").is_none() && std::env::var_os("GIT_SSH").is_none() {
        git.env
            .push(("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()));
    }
    git
}

/// A worktree's files as a tree id, through a throwaway index (never its real one).
fn snapshot(dir: &std::path::Path) -> Result<String, String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let index = std::env::temp_dir().join(format!("wg-race-{}-{n}.index", std::process::id()));
    let mut indexed = GitCli::default();
    indexed.env.push((
        "GIT_INDEX_FILE".into(),
        index.to_string_lossy().into_owned(),
    ));
    let r = snapshot_tree(&GitCli::default(), &indexed, dir, &index);
    let _ = std::fs::remove_file(&index);
    r
}

/// The worktree setup command's last lines, for the chat's notice when it fails.
const SETUP_TAIL: usize = 12;

/// Runs a worktree's setup command (the project's, never the renderer's) in `dir` with its
/// PORT, waiting up to SETUP_TIMEOUT for it to end; Some(error) when it failed.
fn run_setup_command(command: &str, dir: &std::path::Path, port: Option<u16>) -> Option<String> {
    use std::sync::{mpsc, Arc, Mutex};
    use wraithgrid_core::preview::{shell_launch, DevServer, PreviewEvent};
    const SETUP_TIMEOUT: Duration = Duration::from_secs(15 * 60);
    let mut env = crate::panels::env::spawn_env();
    env.insert("BROWSER".into(), "none".into());
    if let Some(p) = port {
        env.insert("PORT".into(), p.to_string());
    }
    let (file, args) = shell_launch(
        command,
        cfg!(windows),
        env.get("ComSpec").map(String::as_str),
    );
    let tail: Arc<Mutex<Vec<String>>> = Arc::default();
    let (tx, rx) = mpsc::channel::<(Option<i32>, Option<String>)>();
    let lines = tail.clone();
    let server = DevServer::start(&file, &args, dir, &env, move |e| match e {
        PreviewEvent::Log(l) => {
            let mut t = lines.lock().unwrap();
            t.push(l);
            let over = t.len().saturating_sub(SETUP_TAIL);
            t.drain(..over);
        }
        PreviewEvent::Url(_) => {}
        PreviewEvent::Exit { code, error } => {
            let _ = tx.send((code, error));
        }
    });
    let server = match server {
        Ok(s) => s,
        Err(e) => return Some(format!("{command} did not start: {e}")),
    };
    let last = || tail.lock().unwrap().join("\n");
    match rx.recv_timeout(SETUP_TIMEOUT) {
        Ok((Some(0), _)) => None,
        Ok((_, Some(error))) => Some(format!("{command} failed: {error}")),
        Ok((code, None)) => Some(format!(
            "{command} exited with {}:\n{}",
            code.map_or("a signal".into(), |c| format!("code {c}")),
            last()
        )),
        Err(_) => {
            server.stop();
            Some(format!(
                "{command} was still running after 15 minutes and was stopped."
            ))
        }
    }
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    let gone = || fail("That pane is gone.");
    let invalid = |rejected: Value| {
        eprintln!("wraithgrid: refused {channel}: invalid arguments");
        Some(Ok(rejected))
    };
    let answer = match channel {
        "project:suggestIcons" => {
            let Some(ws_id) = str_arg(&payload, "wsId", 200) else {
                return invalid(json!([]));
            };
            let cfg = config(app);
            let Some(ws) = cfg.workspaces.iter().find(|w| w.id == ws_id) else {
                return Some(Ok(Value::Null));
            };
            if ws.machine_id.is_some() {
                return Some(Ok(json!([])));
            }
            let dir = if ws.folder.is_empty() {
                ws.panes.first().map(|p| p.cwd.clone()).unwrap_or_default()
            } else {
                ws.folder.clone()
            };
            if dir.is_empty() {
                return Some(Ok(json!([])));
            }
            let root = resolve_user_path(&dir, &home_dir());
            let icons = blocking(move || {
                crate::panels::project_icons::suggest(&crate::panels::project_icons::read_markers(
                    &root,
                ))
            })
            .await;
            json!(icons)
        }
        "git:status" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(json!(GitStatus::default()));
            };
            match pane_cwd(&config(app), pane) {
                None => json!(GitStatus::default()),
                Some(cwd) => json!(blocking(move || git_status(&GitCli::default(), &cwd)).await),
            }
        }
        "git:folder" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(json!(FolderFacts::none()));
            };
            let cfg = config(app);
            match pane_cwd(&cfg, pane).filter(|_| machine_of_pane(&cfg, pane).is_none()) {
                None => json!(FolderFacts::none()),
                Some(cwd) => {
                    let quick = GitCli {
                        timeout: Duration::from_secs(4),
                        ..GitCli::default()
                    };
                    json!(blocking(move || folder_facts(&GitCli::default(), &quick, &cwd)).await)
                }
            }
        }
        "git:diff" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(fail("Could not read the diff"));
            };
            let cfg = config(app);
            let plain = prefs::flag(&cfg.settings.prefs, "diffIgnoreWhitespace");
            match pane_cwd(&cfg, pane) {
                None => gone(),
                Some(cwd) => {
                    match blocking(move || git_diff(&GitCli::default(), &cwd, plain)).await {
                        Ok(d) => {
                            json!({ "ok": true, "patch": d.patch, "truncated": d.truncated, "changes": d.changes })
                        }
                        Err(e) => fail(e),
                    }
                }
            }
        }
        "git:worktreeAdd" => {
            let (Some(cwd_arg), Some(branch)) = (
                str_arg(&payload, "cwd", 4096),
                str_arg(&payload, "branch", 100),
            ) else {
                return invalid(fail("Could not create the worktree"));
            };
            let reuse = payload
                .get("reuse")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let from = match payload.get("from").and_then(Value::as_str).unwrap_or("new") {
                "new" => WorktreeFrom::New,
                "local" => WorktreeFrom::Local,
                "remote" => WorktreeFrom::Remote,
                _ => return invalid(fail("Could not create the worktree")),
            };
            let base = match payload.get("base") {
                None | Some(Value::Null) => None,
                Some(Value::String(b)) if valid_commit_id(b) => Some(b.clone()),
                Some(_) => return invalid(fail("Could not create the worktree")),
            };
            let home = home_dir();
            let cfg = config(app);
            let opts = WorktreeOptions {
                from_remote: prefs::flag(&cfg.settings.prefs, "worktreeFromRemote"),
                submodules: Submodules::parse(prefs::text(
                    &cfg.settings.prefs,
                    "worktreeSubmodules",
                )),
            };
            let chosen = prefs::text(&cfg.settings.prefs, "worktreeFolder");
            let root = match new_worktrees_root(&home, chosen) {
                Ok(root) => root,
                Err(e) => return Some(Ok(fail(e))),
            };
            let cwd = resolve_user_path(cwd_arg, &home);
            match std::fs::metadata(&cwd) {
                Err(_) => fail(format!("Folder not found: {cwd_arg}")),
                Ok(m) if !m.is_dir() => fail(format!("Not a folder: {cwd_arg}")),
                Ok(_) => {
                    let branch = branch.to_string();
                    let b = branch.clone();
                    let r = blocking(move || {
                        add_worktree_with(
                            &worktree_git(opts.from_remote),
                            &cwd,
                            &b,
                            &root,
                            reuse,
                            from,
                            base.as_deref(),
                            opts,
                        )
                    })
                    .await;
                    match r {
                        Ok(made) => {
                            let (dir, note) = (made.dir, made.note);
                            let dir =
                                contract_home(&dir.to_string_lossy(), &home.to_string_lossy());
                            let new = if from == WorktreeFrom::New {
                                "new "
                            } else {
                                ""
                            };
                            eprintln!("wraithgrid: created worktree {dir} on {new}branch {branch}");
                            match note {
                                Some(note) => json!({ "ok": true, "dir": dir, "note": note }),
                                None => json!({ "ok": true, "dir": dir }),
                            }
                        }
                        Err(e) => fail(e),
                    }
                }
            }
        }
        "git:head" => {
            let Some(cwd) = str_arg(&payload, "cwd", 4096) else {
                return invalid(fail("Could not read the branch"));
            };
            let cwd = resolve_user_path(cwd, &home_dir());
            match blocking(move || head_commit(&GitCli::default(), &cwd)).await {
                Ok((branch, sha)) => json!({ "ok": true, "branch": branch, "sha": sha }),
                Err(e) => fail(e),
            }
        }
        "git:setupSuggest" => {
            let Some(cwd) = str_arg(&payload, "cwd", 4096) else {
                return invalid(Value::Null);
            };
            let dir = resolve_user_path(cwd, &home_dir());
            json!(blocking(move || suggest_setup_command(&top_level_names(&dir))).await)
        }
        "git:worktreeSetup" => {
            let (Some(ws_id), Some(cwd)) = (
                str_arg(&payload, "wsId", 200),
                str_arg(&payload, "cwd", 4096),
            ) else {
                return invalid(fail("Could not set up the worktree"));
            };
            let port = match payload.get("port") {
                None | Some(Value::Null) => None,
                Some(p) => match p.as_u64().filter(|p| (1..=65535).contains(p)) {
                    Some(p) => Some(p as u16),
                    None => return invalid(fail("Could not set up the worktree")),
                },
            };
            let cfg = config(app);
            let Some(ws) = cfg.workspaces.iter().find(|w| w.id == ws_id) else {
                return Some(Ok(fail("That project is gone.")));
            };
            let setup = ws.worktree_setup.clone();
            let cwd = cwd.to_string();
            blocking(move || {
                let Some(dir) = own_worktree(&cwd) else {
                    return fail("Not a Wraithgrid worktree.");
                };
                let main = match check_worktree(&GitCli::default(), &dir) {
                    Ok(c) => c.main_root,
                    Err(e) => return fail(e),
                };
                let copied = copy_setup_files(&main, &dir, &setup.copy);
                let command = match setup.command.as_deref().map(str::trim) {
                    Some(c) => c.to_string(),
                    None => suggest_setup_command(&top_level_names(&dir)).unwrap_or_default(),
                };
                let shown = contract_home(&dir.to_string_lossy(), &home_dir().to_string_lossy());
                eprintln!(
                    "wraithgrid: set up worktree {shown}: {} copied{}",
                    copied.len(),
                    if command.is_empty() {
                        String::new()
                    } else {
                        format!(", running {command}")
                    }
                );
                let error = (!command.is_empty())
                    .then(|| run_setup_command(&command, &dir, port))
                    .flatten();
                json!({ "ok": true, "copied": copied, "command": command, "error": error })
            })
            .await
        }
        "git:raceCompare" => {
            let cwd = str_arg(&payload, "cwd", 4096).map(String::from);
            let base = str_arg(&payload, "base", 64).filter(|b| valid_commit_id(b));
            let against = match payload.get("against") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(a)) if !a.is_empty() && a.len() <= 4096 => Ok(Some(a.clone())),
                Some(_) => Err(()),
            };
            let patch = payload
                .get("patch")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (Some(cwd), Some(base), Ok(against)) = (cwd, base.map(String::from), against)
            else {
                return invalid(fail("Could not compare"));
            };
            blocking(move || {
                let Some(dir) = own_worktree(&cwd) else {
                    return fail("Not a Wraithgrid worktree.");
                };
                let to = match snapshot(&dir) {
                    Ok(t) => t,
                    Err(e) => return fail(e),
                };
                let from = match against {
                    None => base,
                    Some(other) => match own_worktree(&other).map(|o| snapshot(&o)) {
                        None => return fail("Not a Wraithgrid worktree."),
                        Some(Err(e)) => return fail(e),
                        Some(Ok(t)) => t,
                    },
                };
                match compare_trees(&GitCli::default(), &dir, &from, &to, patch) {
                    Ok(d) => {
                        json!({ "ok": true, "files": d.files, "patch": d.patch, "truncated": d.truncated })
                    }
                    Err(e) => fail(e),
                }
            })
            .await
        }
        "git:raceKeep" => {
            let cwd = str_arg(&payload, "cwd", 4096).map(String::from);
            let target = str_arg(&payload, "target", 4096).map(String::from);
            let branch = str_arg(&payload, "branch", 255).map(String::from);
            let base = str_arg(&payload, "base", 64).map(String::from);
            let message = str_arg(&payload, "message", 5000).map(String::from);
            let how = match payload.get("how").and_then(Value::as_str) {
                Some("merge") => Some(KeepHow::Merge),
                Some("cherry-pick") => Some(KeepHow::CherryPick),
                _ => None,
            };
            let (Some(cwd), Some(target), Some(branch), Some(base), Some(message), Some(how)) =
                (cwd, target, branch, base, message, how)
            else {
                return invalid(fail("Could not keep it"));
            };
            blocking(move || {
                let Some(dir) = own_worktree(&cwd) else {
                    return fail("Not a Wraithgrid worktree.");
                };
                let target = resolve_user_path(&target, &home_dir());
                let target = dunce::canonicalize(&target).unwrap_or(target);
                let r = keep_runner(
                    &GitCli::default(),
                    &dir,
                    &target,
                    &branch,
                    &base,
                    how,
                    &message,
                );
                if let Ok(d) = &r {
                    eprintln!("wraithgrid: race kept: {d}");
                }
                action(r)
            })
            .await
        }
        "git:raceDiscard" => {
            let (Some(cwd), Some(force)) = (
                str_arg(&payload, "cwd", 4096),
                payload.get("force").and_then(Value::as_bool),
            ) else {
                return invalid(fail("Could not delete it"));
            };
            let cwd = cwd.to_string();
            blocking(move || match own_worktree(&cwd) {
                None => fail("Not a Wraithgrid worktree."),
                Some(dir) => {
                    let r = discard_runner(&GitCli::default(), &dir, force);
                    if let Ok(d) = &r {
                        eprintln!("wraithgrid: race runner removed: {d}");
                    }
                    action(r)
                }
            })
            .await
        }
        "git:clone" => {
            let (Some(url), Some(parent_arg)) = (
                str_arg(&payload, "url", wraithgrid_git::CLONE_URL_MAX),
                str_arg(&payload, "parent", 4096),
            ) else {
                return invalid(fail("Could not clone the repository"));
            };
            let branch = match payload.get("branch") {
                None | Some(Value::Null) => None,
                Some(Value::String(b)) if b.is_empty() => None,
                Some(Value::String(b)) => Some(b.clone()),
                Some(_) => return invalid(fail("Could not clone the repository")),
            };
            let home = home_dir();
            let parent = resolve_user_path(parent_arg, &home);
            if let Err(e) = std::fs::create_dir_all(&parent) {
                return Some(Ok(fail(format!("Could not make {parent_arg}: {e}"))));
            }
            if !parent.is_dir() {
                return Some(Ok(fail(format!("Not a folder: {parent_arg}"))));
            }
            // Plain path for git on Windows (no \\?\ prefix).
            let parent = dunce::canonicalize(&parent).unwrap_or(parent);
            let url = url.to_string();
            match blocking(move || clone_repo(&clone_git(), &parent, &url, branch.as_deref())).await
            {
                Ok(c) => {
                    let dir = contract_home(&c.dir.to_string_lossy(), &home.to_string_lossy());
                    let how = if c.existing { "reused" } else { "cloned into" };
                    eprintln!("wraithgrid: {how} {dir}");
                    json!({ "ok": true, "dir": dir, "existing": c.existing })
                }
                Err(e) => fail(e),
            }
        }
        "git:worktreeCheck" => {
            let Some(cwd) = str_arg(&payload, "cwd", 4096) else {
                return invalid(fail("Could not check the worktree"));
            };
            let cwd = cwd.to_string();
            blocking(move || match own_worktree(&cwd) {
                None => fail("Not a Wraithgrid worktree."),
                Some(dir) => match check_worktree(&GitCli::default(), &dir) {
                    Ok(c) => json!({
                        "ok": true,
                        "branch": c.branch,
                        "changed": c.changed,
                        "mainRoot": c.main_root.to_string_lossy(),
                    }),
                    Err(e) => fail(e),
                },
            })
            .await
        }
        "git:worktreeCleanup" => {
            let Some(dirs) = payload
                .get("dirs")
                .and_then(Value::as_array)
                .filter(|a| a.len() <= 200)
                .and_then(|a| {
                    a.iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| !s.is_empty() && s.len() <= 4 * 4096)
                                .map(String::from)
                        })
                        .collect::<Option<Vec<_>>>()
                })
            else {
                return invalid(fail("Could not clean up worktrees"));
            };
            let cfg = config(app);
            blocking(move || cleanup_worktrees(&cfg, dirs)).await
        }
        "git:worktreeRemove" => {
            let (Some(cwd), Some(force)) = (
                str_arg(&payload, "cwd", 4096),
                payload.get("force").and_then(Value::as_bool),
            ) else {
                return invalid(fail("Could not remove the worktree"));
            };
            let cwd = cwd.to_string();
            blocking(move || match own_worktree(&cwd) {
                None => fail("Not a Wraithgrid worktree."),
                Some(dir) => {
                    let r = remove_worktree(&GitCli::default(), &dir, force);
                    if r.is_ok() {
                        let shown =
                            contract_home(&dir.to_string_lossy(), &home_dir().to_string_lossy());
                        let forced = if force { " (forced)" } else { "" };
                        eprintln!("wraithgrid: removed worktree {shown}{forced}");
                    }
                    action(r)
                }
            })
            .await
        }
        "git:branches" | "git:switch" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(fail("Invalid request"));
            };
            let cfg = config(app);
            let Some(cwd) = pane_cwd(&cfg, pane) else {
                return Some(Ok(gone()));
            };
            if machine_of_pane(&cfg, pane).is_some() {
                return Some(Ok(fail(
                    "Branches of panes on another machine can\u{2019}t be switched from here yet.",
                )));
            }
            if channel == "git:branches" {
                match blocking(move || list_branches(&GitCli::default(), &cwd)).await {
                    Ok(b) => {
                        let mut v = json!(b);
                        v["ok"] = json!(true);
                        v
                    }
                    Err(e) => fail(e),
                }
            } else {
                let Some(name) = str_arg(&payload, "name", 255).map(String::from) else {
                    return invalid(fail("Invalid request"));
                };
                let to = match payload.get("kind").and_then(Value::as_str) {
                    Some("local") => SwitchTarget::Local(name),
                    Some("remote") => SwitchTarget::Remote(name),
                    Some("create") => SwitchTarget::Create(name),
                    _ => return invalid(fail("Invalid request")),
                };
                action(blocking(move || switch_branch(&GitCli::default(), &cwd, &to)).await)
            }
        }
        "git:commit" => {
            let (Some(pane), Some(message)) = (
                str_arg(&payload, "paneId", 200),
                str_arg(&payload, "message", 5000),
            ) else {
                return invalid(fail("Could not commit"));
            };
            let files: Option<Vec<String>> = match payload.get("files") {
                None | Some(Value::Null) => None,
                Some(list) => match file_list(list) {
                    Some(files) => Some(files),
                    None => return invalid(fail("Could not commit")),
                },
            };
            let message = message.to_string();
            let cfg = config(app);
            let Some(cwd) = pane_cwd(&cfg, pane) else {
                return Some(Ok(gone()));
            };
            match files {
                None => {
                    action(blocking(move || commit_all(&GitCli::default(), &cwd, &message)).await)
                }
                Some(_) if machine_of_pane(&cfg, pane).is_some() => fail(NO_REMOTE_FILES),
                Some(files) => action(
                    blocking(move || commit_files(&GitCli::default(), &cwd, &message, &files))
                        .await,
                ),
            }
        }
        "git:discard" => {
            let (Some(pane), Some(path), Some(stamp)) = (
                str_arg(&payload, "paneId", 200),
                str_arg(&payload, "path", FILE_PATH_MAX),
                str_arg(&payload, "stamp", 100),
            ) else {
                return invalid(fail("Could not discard it"));
            };
            let cfg = config(app);
            let Some(cwd) = pane_cwd(&cfg, pane) else {
                return Some(Ok(gone()));
            };
            if machine_of_pane(&cfg, pane).is_some() {
                return Some(Ok(fail(NO_REMOTE_FILES)));
            }
            let (path, stamp) = (path.to_string(), stamp.to_string());
            let shown = contract_home(&cwd.to_string_lossy(), &home_dir().to_string_lossy());
            let r = blocking(move || discard_file(&GitCli::default(), &cwd, &path, &stamp)).await;
            if r.is_ok() {
                eprintln!("wraithgrid: discarded a file's changes in {shown}");
            }
            action(r)
        }
        "git:push" | "git:pull" | "git:openPr" => {
            let rejected = match channel {
                "git:push" => "Could not push",
                "git:pull" => "Could not pull",
                _ => "Could not open the pull request page",
            };
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(fail(rejected));
            };
            let Some(cwd) = pane_cwd(&config(app), pane) else {
                return Some(Ok(gone()));
            };
            match channel {
                "git:push" => action(blocking(move || push_branch(&GitCli::default(), &cwd)).await),
                "git:pull" => action(blocking(move || pull_branch(&GitCli::default(), &cwd)).await),
                _ => match blocking(move || pull_request_link(&GitCli::default(), &cwd)).await {
                    Ok(url) => {
                        crate::panels::open_external(&url);
                        json!({ "ok": true, "detail": "Opened in your browser" })
                    }
                    Err(e) => fail(e),
                },
            }
        }
        // Pull requests through gh (wraithgrid-git's pr.rs).
        "git:prDraft" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(fail("Could not read the branch"));
            };
            let Some(cwd) = pane_cwd(&config(app), pane) else {
                return Some(Ok(gone()));
            };
            match blocking(move || pr_draft(&GitCli::default(), &gh(), &cwd)).await {
                Ok(d) => json!({ "ok": true, "draft": d }),
                Err(e) => fail(e),
            }
        }
        "git:createPr" => {
            let text = |key: &str, max: usize| {
                payload
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|s| s.chars().count() <= max)
                    .map(String::from)
            };
            let (Some(pane), Some(title), Some(body), Some(base), Some(draft)) = (
                str_arg(&payload, "paneId", 200),
                text("title", PR_TITLE_MAX),
                text("body", PR_BODY_MAX),
                str_arg(&payload, "base", 255),
                payload.get("draft").and_then(Value::as_bool),
            ) else {
                return invalid(fail("Could not create the pull request"));
            };
            let Some(cwd) = pane_cwd(&config(app), pane) else {
                return Some(Ok(gone()));
            };
            let req = PrRequest {
                title,
                body,
                base: base.to_string(),
                draft,
            };
            match blocking(move || create_pull_request(&GitCli::default(), &gh(), &cwd, &req)).await
            {
                Ok(c) => json!({ "ok": true, "url": c.url, "existed": c.existed }),
                Err(e) => fail(e),
            }
        }
        // The Changes panel's read-only sources: the chat's last turn, the whole branch.
        "git:sourceDiff" => {
            let (Some(pane), Some(source)) = (
                str_arg(&payload, "paneId", 200),
                str_arg(&payload, "source", 10).filter(|s| matches!(*s, "turn" | "branch")),
            ) else {
                return invalid(fail("Could not read the diff"));
            };
            let cfg = config(app);
            let plain = prefs::flag(&cfg.settings.prefs, "diffIgnoreWhitespace");
            let Some(cwd) = pane_cwd(&cfg, pane) else {
                return Some(Ok(gone()));
            };
            let (pane, turn) = (pane.to_string(), source == "turn");
            let r = blocking(move || {
                let git = GitCli::default();
                if !turn {
                    return branch_diff(&git, &cwd, plain);
                }
                turn_diff(&git, &cwd, &pane, plain).map_err(|e| match e {
                    Unavailable::NotGit => "This folder isn\u{2019}t a git repository.".into(),
                    Unavailable::Missing => {
                        "No turn of this chat has a checkpoint yet: send a message first.".into()
                    }
                    Unavailable::Failed(e) => e,
                })
            })
            .await;
            match r {
                Ok(d) => {
                    let mut v = json!(d);
                    v["ok"] = json!(true);
                    v
                }
                Err(e) => fail(e),
            }
        }
        // Pull request review and issues through gh (wraithgrid-git's review.rs).
        "git:prView" | "git:issues" | "git:issue" => {
            let Some(pane) = str_arg(&payload, "paneId", 200) else {
                return invalid(fail("Could not ask GitHub"));
            };
            let closed = match payload.get("state").and_then(Value::as_str) {
                Some("closed") => true,
                Some("open") => false,
                _ if channel == "git:issues" => return invalid(fail("Could not list the issues")),
                _ => false,
            };
            let number = payload
                .get("number")
                .and_then(Value::as_u64)
                .filter(|n| (1..=1_000_000_000).contains(n));
            if channel == "git:issue" && number.is_none() {
                return invalid(fail("Could not read the issue"));
            }
            let Some(cwd) = pane_cwd(&config(app), pane) else {
                return Some(Ok(gone()));
            };
            let channel = channel.to_string();
            blocking(move || {
                let git = GitCli::default();
                let answer = match channel.as_str() {
                    "git:prView" => pr_view(&git, &gh(), &cwd).map(|r| json!(r)),
                    "git:issues" => issue_list(&git, &gh(), &cwd, closed).map(|r| json!(r)),
                    _ => issue_view(&git, &gh(), &cwd, number.unwrap_or(0))
                        .map(|issue| json!({ "issue": issue })),
                };
                match answer {
                    Ok(mut v) => {
                        v["ok"] = json!(true);
                        v
                    }
                    Err(e) => fail(e),
                }
            })
            .await
        }
        "git:log" => {
            let pane = str_arg(&payload, "paneId", 200);
            let skip = payload
                .get("skip")
                .and_then(Value::as_u64)
                .filter(|s| *s <= 100_000);
            let (Some(pane), Some(skip)) = (pane, skip) else {
                return invalid(fail("Could not read the history"));
            };
            match pane_cwd(&config(app), pane) {
                None => gone(),
                Some(cwd) => {
                    match blocking(move || git_log(&GitCli::default(), &cwd, skip as usize)).await {
                        Ok(l) => json!({ "ok": true, "commits": l.commits, "more": l.more }),
                        Err(e) => fail(e),
                    }
                }
            }
        }
        "git:show" => {
            let pane = str_arg(&payload, "paneId", 200);
            let sha = str_arg(&payload, "sha", 40).filter(|s| {
                s.len() >= 7
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            });
            let (Some(pane), Some(sha)) = (pane, sha) else {
                return invalid(fail("Could not read the commit"));
            };
            let sha = sha.to_string();
            match pane_cwd(&config(app), pane) {
                None => gone(),
                Some(cwd) => match blocking(move || git_show(&GitCli::default(), &cwd, &sha)).await
                {
                    Ok(s) => json!({ "ok": true, "patch": s.patch, "truncated": s.truncated }),
                    Err(e) => fail(e),
                },
            }
        }
        _ => return None,
    };
    Some(Ok(answer))
}
