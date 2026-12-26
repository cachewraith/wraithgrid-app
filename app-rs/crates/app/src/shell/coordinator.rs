//! A team with a coordinator in the window (#282): one project's run is a `wraithgrid_team`
//! board; this looks at the chats for it, opens and stops them as it says, and passes the
//! coordinator's `wraithgrid team` commands to it. Chats are found by their stable id
//! (`core::chats`), so a chat continued as another account stays in the run.
//!
//! Commands need the run's secret, which only the coordinator's process gets, in its
//! environment. They come as a named request of the agent tools' channel (`agent_tools.rs`),
//! so a run never turns Settings → Command line on, nor needs it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use gpui_kit::*;
use serde_json::Value;
use wraithgrid_core::chats::{find, Refusal};
use wraithgrid_core::config::{Config, TeamAgent, Workspace};
use wraithgrid_core::paths::{contract_home, home_dir, new_worktrees_root, resolve_user_path};
use wraithgrid_core::types::{AutoSwitchMode, PaneView};
use wraithgrid_git::{add_worktree, GitCli, WorktreeFrom};
use wraithgrid_team::{coordinator_brief, Act, Board, End, Eyes, Key, Limits, Now, Setup, Worker};
use wraithgrid_usage::auto_switch::peak_use;

use super::coordinator_dialog::{MergeDialog, RunAnswer, RunDialog, RunRow};
use super::{Modal, Shell};
use crate::team_section::{team_branch, team_pane_ids};

const TICK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Teams {
    /// Each project's latest run.
    boards: BTreeMap<String, Board>,
    /// As last shown and saved.
    shown: BTreeMap<String, Arc<Board>>,
    tick: Option<Task<()>>,
    /// Keeps the host joined during a run.
    host: Option<Task<()>>,
    /// Saves go one after another.
    save: Option<Task<()>>,
}

impl Teams {
    /// A run is on: the app stays in the tray for it.
    pub(super) fn on(&self) -> bool {
        self.boards.values().any(Board::on)
    }

    /// A secret for this chat's environment: only a running coordinator's.
    pub(super) fn hand_key(&mut self, chat: &str) -> Option<String> {
        self.boards.values_mut().find_map(|b| b.hand_key(chat))
    }

    pub(super) fn busy_in(&self, ws: &str) -> bool {
        self.boards.get(ws).is_some_and(Board::busy)
    }

    pub(super) fn is_on(&self, ws: &str) -> bool {
        self.boards.get(ws).is_some_and(Board::on)
    }
}

/// The board's clock. It stands still while the computer sleeps (Linux, macOS), so waking up
/// doesn't make every worker late.
fn running_ms() -> i64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as i64
}

fn dir() -> PathBuf {
    wraithgrid_core::paths::current_user_data_dir().join("team")
}

/// How the coordinator types the command: its name when that finds this very program, else
/// this program's path, quoted.
fn command_name(path: Option<&std::ffi::OsStr>, exe: &std::path::Path, windows: bool) -> String {
    let file = if windows {
        "wraithgrid.exe"
    } else {
        "wraithgrid"
    };
    let real = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    let found = path
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join(file))
        .find(|p| p.is_file());
    if found.is_some_and(|f| real(&f).is_some() && real(&f) == real(exe)) {
        return "wraithgrid".into();
    }
    match windows {
        true => format!("\"{}\"", exe.display()),
        false => format!("'{}'", exe.display().to_string().replace('\'', r"'\''")),
    }
}

/// `name`, or `name-2`, `name-3`… when another has it.
fn unique(name: String, taken: &[String], sep: &str) -> String {
    let has = |n: &String| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if !has(&name) {
        return name;
    }
    (2..)
        .map(|i| format!("{name}{sep}{i}"))
        .find(|n| !has(n))
        .unwrap_or(name)
}

/// The coordinator and the agents that can work for it (each with a branch no other has).
/// None: no coordinator is set, or it is gone.
fn cast(c: &Config, ws: &Workspace) -> Option<(TeamAgent, Setup, Vec<Worker>)> {
    let setup = Setup::of(&ws.extra)?;
    let lead = ws.team.iter().find(|a| a.id == setup.agent)?.clone();
    let mut roles = vec![lead.role.clone()];
    let mut branches = vec![team_branch(&lead.role)];
    let mut workers = vec![];
    for a in ws.team.iter().filter(|a| a.id != lead.id) {
        let account = a.account_id.as_deref().and_then(|id| c.account(id));
        let Some(account) = account.filter(|a| a.signed_in && c.opens_chat(a.cli)) else {
            continue;
        };
        let role = unique(a.role.clone(), &roles, " ");
        let branch = unique(team_branch(&a.role), &branches, "-");
        roles.push(role.clone());
        branches.push(branch.clone());
        workers.push(Worker {
            agent: a.id.clone(),
            role,
            account: account.name.clone(),
            cli: account.cli.spec().label.to_string(),
            branch,
            prompt: a.prompt.clone(),
            ..Worker::default()
        });
    }
    Some((lead, setup, workers))
}

/// The window's look at the chats of one project's run.
struct Look<'a> {
    shell: &'a Shell,
    cx: &'a App,
    ws: &'a str,
}

impl Look<'_> {
    fn account_of(&self, agent: &str, chat: Option<&str>) -> Option<String> {
        let c = self.shell.config();
        if let Some((_, pane)) = chat.and_then(|id| find(c, id)) {
            return pane.account_id.clone();
        }
        let ws = c.workspaces.iter().find(|w| w.id == self.ws)?;
        let agent = ws.team.iter().find(|a| a.id == agent)?;
        agent.account_id.clone()
    }
}

impl Eyes for Look<'_> {
    fn chat(&self, id: &str) -> Option<Now> {
        let (_, pane) = find(self.shell.config(), id)?;
        if pane.view != PaneView::Chat || self.shell.as_terminal.contains(&pane.id) {
            return Some(Now::Failed(t!("It was opened as a terminal").into()));
        }
        let Some(view) = self.shell.chats.get(&pane.id) else {
            return Some(Now::Asleep);
        };
        let now = view.read(self.cx).team_now();
        // Asked after a turn that went well, it is about the next one.
        match (&now, self.shell.asks_to_switch(&pane.id)) {
            (Now::Failed(_), Some(why)) => Some(Now::NeedsYou(t!(
                "{why}: which account goes on?",
                why = why
            ))),
            _ => Some(now),
        }
    }

    fn answer(&self, id: &str) -> String {
        find(self.shell.config(), id)
            .and_then(|(_, p)| self.shell.chats.get(&p.id))
            .map(|v| v.read(self.cx).team_answer())
            .unwrap_or_default()
    }

    fn full(&self, agent: &str, chat: Option<&str>, stop_at: i64) -> Option<String> {
        let account = self
            .account_of(agent, chat)
            .and_then(|id| self.shell.config().account(&id));
        let Some(account) = account else {
            return Some(t!("Its account is gone").into());
        };
        if !account.signed_in {
            return Some(t!("{name} is not signed in", name = account.name));
        }
        let peak = peak_use(
            self.shell.limits.get(&account.id).as_ref(),
            wraithgrid_usage::now_ms(),
        )?;
        (peak.pct >= stop_at).then(|| {
            t!(
                "{name} is at {pct}% of its {label} limit; the team stops at {stop_at}%",
                name = account.name,
                pct = peak.pct,
                label = peak.window.label(),
                stop_at = stop_at
            )
        })
    }
}

/// Runs `f` in the window, or without one while the app is in the tray. None once it quits.
fn with_window<R>(
    this: &super::Lead,
    cx: &mut AsyncApp,
    f: impl FnOnce(&mut Shell, Option<&mut Window>, &mut Context<Shell>) -> R,
) -> Option<R> {
    cx.update(|cx| {
        let shell = this.upgrade()?;
        if *shell.read(cx).leaving.read() {
            return None;
        }
        match this.open() {
            Some((shell, w)) => w
                .update(cx, |_, window, cx| {
                    shell.update(cx, |s, cx| f(s, Some(window), cx))
                })
                .ok(),
            None => Some(shell.update(cx, |s, cx| f(s, None, cx))),
        }
    })
}

/// Answers one `wraithgrid team …`. Settings → Command line has no say here: the run's secret
/// does, and it opens nothing but its own team's tasks.
pub(super) async fn answer(this: &super::Lead, action: &Value, cx: &mut AsyncApp) -> Value {
    with_window(this, cx, |s, window, cx| s.team_command(action, window, cx))
        .unwrap_or_else(|| Refusal::Unreachable.reply("the Wraithgrid window did not answer"))
}

impl Shell {
    /// The last runs, for the project pages; what a quit cut off is shown as ended.
    pub(super) fn load_teams(&mut self, cx: &mut Context<Self>) {
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let read = cx.background_spawn(async move { wraithgrid_team::load_all(&dir()) });
            let boards = read.await;
            let _ = this.update(cx, |this, cx| {
                for (ws, board) in boards {
                    if this.config().workspaces.iter().any(|w| w.id == ws) {
                        this.teams.write().boards.entry(ws).or_insert(board);
                    }
                }
                this.team_changed(false, cx);
            });
        })
        .detach();
    }

    pub(super) fn team_board(&self, ws: &str) -> Option<Arc<Board>> {
        self.teams.read().shown.get(ws).cloned()
    }

    /// Shows and saves what changed since the last time.
    fn team_changed(&mut self, save: bool, cx: &mut Context<Self>) {
        let new: Vec<(String, Arc<Board>)> = {
            let t = self.teams.read();
            (t.boards.iter())
                .filter(|(ws, b)| t.shown.get(*ws).is_none_or(|s| **s != **b))
                .map(|(ws, b)| (ws.clone(), Arc::new(b.clone())))
                .collect()
        };
        if new.is_empty() {
            return;
        }
        self.teams.write().shown.extend(new.iter().cloned());
        if let Some(view) = &self.project_view {
            let team = view.read(cx).team();
            team.update(cx, |t, cx| {
                for (ws, board) in &new {
                    t.set_board(ws, Some(board.clone()), cx);
                }
            });
        }
        if save {
            let before = self.teams.write().save.take();
            self.teams.write().save = Some(cx.background_spawn(async move {
                if let Some(before) = before {
                    before.await;
                }
                for (ws, board) in new {
                    if let Err(e) = wraithgrid_team::save(&dir(), &ws, &board) {
                        eprintln!("[wraithgrid] could not save the team's tasks: {e}");
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Makes a team agent the project's coordinator, or none.
    pub(super) fn set_coordinator(
        &mut self,
        ws: &str,
        agent: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                let limits = Setup::of(&w.extra).map_or(Limits::default(), |s| s.limits);
                let setup = agent.map(|agent| Setup { agent, limits });
                Setup::put(&mut w.extra, setup.as_ref());
            }
        });
    }

    /// Start team with a coordinator set: asks for the goal, naming every account the run will
    /// use. False: there is none, the team starts as it always did.
    pub(super) fn ask_coordinator(
        &mut self,
        ws_id: &str,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let c = self.config();
        let Some(ws) = c.workspaces.iter().find(|w| w.id == ws_id) else {
            return false;
        };
        let Some((lead, setup, workers)) = cast(c, ws) else {
            return false;
        };
        let now = wraithgrid_usage::now_ms();
        let row = |agent: &TeamAgent, lead: bool| {
            let account = agent.account_id.as_deref().and_then(|id| c.account(id));
            let usable = account.is_some_and(|a| a.signed_in && c.opens_chat(a.cli));
            RunRow {
                role: agent.role.clone(),
                lead,
                cli: account.map_or("", |a| a.cli.as_str()).into(),
                account: account.map_or(t!("Account missing").into(), |a| a.name.clone()),
                usable,
                peak: account
                    .and_then(|a| peak_use(self.limits.get(&a.id).as_ref(), now))
                    .map(|p| p.pct),
            }
        };
        let others = ws.team.iter().filter(|a| a.id != lead.id);
        let rows = std::iter::once(row(&lead, true))
            .chain(others.map(|a| row(a, false)))
            .collect::<Vec<_>>();
        // At its limit a chat may go on as an account that is in no row.
        let switches = c.settings.auto_switch_mode != AutoSwitchMode::Off;
        let mut spare: Vec<String> = vec![];
        for a in c.accounts.iter().filter(|a| switches && a.signed_in) {
            let same = |r: &RunRow| r.usable && r.cli == a.cli.as_str();
            let shown = rows.iter().any(|r| r.account == a.name);
            if a.cli.can_continue_as() && rows.iter().any(same) && !shown {
                spare.push(a.name.clone());
            }
        }
        let problem = if ws.machine_id.is_some() {
            Some(t!("A coordinator works on this computer only."))
        } else if !rows[0].usable {
            Some(t!(
                "The coordinator's account can't chat: check that it is signed in."
            ))
        } else if workers.is_empty() {
            Some(t!(
                "Add another agent: the coordinator needs someone to give tasks to."
            ))
        } else {
            None
        };
        let (ws_id, dir) = (ws_id.to_string(), folder.to_string());
        let limits = setup.limits;
        let dialog = cx.new(|cx| {
            RunDialog::new(
                rows,
                spare,
                limits,
                workers.len() as u32,
                dir,
                problem.map(String::from),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &dialog,
            window,
            move |this, _, e: &RunAnswer, window, cx| {
                this.close_modal(window, cx);
                if let RunAnswer::Start { goal, limits } = e {
                    this.start_run(ws_id.clone(), goal.clone(), *limits, cx);
                }
            },
        )
        .detach();
        self.modal = Some(Modal::Account(dialog.into()));
        cx.notify();
        true
    }

    fn start_run(&mut self, ws_id: String, goal: String, limits: Limits, cx: &mut Context<Self>) {
        if self.teams.read().is_on(&ws_id) {
            return;
        }
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws_id) {
                if let Some(s) = Setup::of(&w.extra) {
                    Setup::put(&mut w.extra, Some(&Setup { limits, ..s }));
                }
            }
        });
        let c = self.config();
        let Some(ws) = c.workspaces.iter().find(|w| w.id == ws_id) else {
            return;
        };
        let (Some((lead, _, workers)), Some(base)) = (cast(c, ws), ws.project_folder()) else {
            return;
        };
        let tree = (lead.folder == "worktree").then(|| team_branch(&lead.role));
        let made = self.team_folder(base, tree, cx);
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let made = made.await;
            let _ = this
                .finish(cx, |this, window, cx| {
                    let opened = made.and_then(|cwd| {
                        this.open_coordinator(&ws_id, goal, limits, &lead, workers, cwd, window, cx)
                    });
                    if let Err(e) = opened {
                        this.show_toast("team", t!("The team did not start").into(), e, cx);
                    }
                })
                .await;
        })
        .detach();
    }

    /// The folder an agent works in: the project's, or the worktree of `branch` (made, or the
    /// one it had before). Off the UI thread.
    fn team_folder(
        &self,
        base: String,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        let chosen = self.worktree_folder();
        cx.background_spawn(async move {
            let Some(branch) = branch else {
                return Ok(base);
            };
            let home = home_dir();
            let root = new_worktrees_root(&home, &chosen)?;
            let dir = resolve_user_path(&base, &home);
            let git = GitCli::default();
            let tree = add_worktree(&git, &dir, &branch, &root, true, WorktreeFrom::New)
                .map_err(|e| t!("No branch folder: {e}", e = e))?;
            Ok(contract_home(
                &tree.to_string_lossy(),
                &home.to_string_lossy(),
            ))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn open_coordinator(
        &mut self,
        ws_id: &str,
        goal: String,
        limits: Limits,
        lead: &TeamAgent,
        workers: Vec<Worker>,
        cwd: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.teams.read().is_on(ws_id) {
            return Err(t!("It is running already.").into());
        }
        let key = Key::new()?;
        let id = self.open_team_chat(ws_id, lead, cwd, cx);
        let me = (lead.id.clone(), lead.role.clone());
        let mut board = Board::new(goal, me, workers, limits, key);
        board.coordinator = id.clone();
        let path = std::env::var_os("PATH");
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = command_name(path.as_deref(), &exe, cfg!(windows));
        let mut brief = coordinator_brief(&board, &lead.prompt, &command);
        if cfg!(windows) {
            // PowerShell runs a quoted path only with `&`, and waits only with a pipe.
            brief += &format!("\n\nIn PowerShell: & {command} team list | Out-Host");
        }
        // Before the chat's view is made: its environment gets the secret from the board.
        self.teams.write().boards.insert(ws_id.to_string(), board);
        let sent = match self.web_chat_view(&id, window, cx) {
            Some(view) => view.update(cx, |v, cx| v.cli_send(&brief, cx)),
            None => Err(t!("The coordinator's chat could not be opened.").into()),
        };
        if let Err(e) = sent {
            self.end_team(ws_id, cx);
            return Err(e);
        }
        self.focused = Some(id);
        self.team_changed(true, cx);
        self.watch_teams(cx);
        Ok(())
    }

    /// A team agent's chat in the project, the user's focus left where it is; the whole team in
    /// a grid when nothing else is shown.
    fn open_team_chat(
        &mut self,
        ws_id: &str,
        agent: &TeamAgent,
        cwd: String,
        cx: &mut Context<Self>,
    ) -> String {
        let (focused, zoomed) = (self.focused.clone(), self.zoomed.clone());
        let slot = self.pending_slot.take();
        let id = self.add_team_pane(ws_id, agent, cwd, cx);
        if focused.is_some() {
            (self.focused, self.zoomed) = (focused, zoomed);
        }
        self.pending_slot = slot;
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws_id) {
                let team = team_pane_ids(&w.team, &w.panes);
                let shown = wraithgrid_core::layout::tab_ids(w.layout.as_ref());
                if shown.iter().all(|p| team.contains(p)) {
                    w.layout = wraithgrid_core::layout::auto_grid(&team);
                }
            }
        });
        id
    }

    /// Looks after the runs once a second until none is on.
    fn watch_teams(&mut self, cx: &mut Context<Self>) {
        // The coordinator's commands come through the host, which chats alone don't keep.
        let host = self.host.clone();
        let this = self.lead();
        self.teams.write().host = Some(cx.spawn(async move |_, cx| {
            while this.update(cx, |s, _| s.teams.read().on()).unwrap_or(false) {
                let host = host.clone();
                let joined = cx.background_spawn(async move { host.connect() });
                if let Err(e) = joined.await {
                    eprintln!("[wraithgrid] host: {e}");
                }
                cx.background_executor().timer(TICK * 2).await;
            }
        }));
        let this = self.lead();
        self.teams.write().tick = Some(cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            let on = with_window(&this, cx, |s, window, cx| s.team_tick(window, cx));
            // None: the window was busy; the next one gets it.
            if on == Some(false) || this.upgrade().is_none() {
                break;
            }
        }));
    }

    fn team_tick(&mut self, mut window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let on: Vec<String> = (self.teams.read().boards.iter())
            .filter(|(_, b)| b.on())
            .map(|(ws, _)| ws.clone())
            .collect();
        for ws in &on {
            // Continued as another account while not on screen, a chat has no view yet. Made
            // with the board in its place: the coordinator's needs the run's secret.
            let chats = self.teams.read().boards.get(ws).map(Board::chats);
            for chat in chats.unwrap_or_default() {
                self.team_view(&chat, window.as_deref_mut(), cx);
            }
            let Some(mut board) = self.teams.write().boards.remove(ws) else {
                continue;
            };
            let look = Look {
                shell: self,
                cx,
                ws,
            };
            let acts = board.step(running_ms(), &look);
            self.teams.write().boards.insert(ws.clone(), board);
            self.team_act(ws, acts, window.as_deref_mut(), cx);
        }
        self.team_changed(true, cx);
        self.teams.read().on()
    }

    /// The chat with this stable id, its view made when there is a window to make it in.
    fn team_view(
        &mut self,
        chat: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::chat_view::ChatView>> {
        let pane = find(self.config(), chat)?.1.id.clone();
        match (self.chats.get(&pane), window) {
            (Some(view), _) => Some(view.clone()),
            (None, Some(window)) => self.web_chat_view(&pane, window, cx),
            (None, None) => None,
        }
    }

    fn team_act(
        &mut self,
        ws: &str,
        acts: Vec<Act>,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        for act in acts {
            match act {
                Act::Stop { chat } => {
                    if let Some(view) = self.team_view(&chat, None, cx) {
                        view.update(cx, |v, cx| v.stop_from_page(cx));
                    }
                }
                Act::Tell { text } => {
                    let Some(lead) = self
                        .teams
                        .read()
                        .boards
                        .get(ws)
                        .map(|b| b.coordinator.clone())
                    else {
                        continue;
                    };
                    let view = self.team_view(&lead, window.as_deref_mut(), cx);
                    let told = view.map(|v| v.update(cx, |v, cx| v.cli_send(&text, cx)));
                    if let (Some(Ok(_)), Some(b)) = (told, self.teams.write().boards.get_mut(ws)) {
                        b.told();
                    }
                }
                Act::Send {
                    task,
                    agent,
                    branch,
                    chat: None,
                    text,
                } => self.open_worker(ws.to_string(), task, agent, branch, text, cx),
                Act::Send {
                    task,
                    chat: Some(chat),
                    text,
                    ..
                } => {
                    let view = self.team_view(&chat, window.as_deref_mut(), cx);
                    self.send_task(ws, &task, &chat, view, &text, cx);
                }
            }
        }
    }

    fn send_task(
        &mut self,
        ws: &str,
        task: &str,
        chat: &str,
        view: Option<Entity<crate::chat_view::ChatView>>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let sent = match view {
            Some(v) => v.update(cx, |v, cx| v.cli_send(text, cx)).map(|_| ()),
            None => Err(t!("Its chat could not be opened").into()),
        };
        if let Some(b) = self.teams.write().boards.get_mut(ws) {
            match sent {
                Ok(()) => b.sent(task, chat),
                Err(e) => b.unsent(task, e),
            }
        }
    }

    /// A worker's first task: its worktree, then its chat, unless the task ended meanwhile.
    /// Without a worktree it doesn't start: two agents never share a folder.
    fn open_worker(
        &mut self,
        ws: String,
        task: String,
        agent: String,
        branch: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let base = (self.config().workspaces.iter())
            .find(|w| w.id == ws)
            .and_then(|w| w.project_folder());
        let Some(base) = base else { return };
        let made = self.team_folder(base, Some(branch), cx);
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let made = made.await;
            // A chat opens in the window: it comes back from the tray for it, as for a
            // scheduled job.
            loop {
                let done = with_window(&this, cx, |s, window, cx| {
                    let wanted =
                        (s.teams.read().boards.get(&ws)).is_some_and(|b| b.wants_chat(&task));
                    let Some(window) = window.filter(|_| wanted) else {
                        if wanted {
                            s.reopen_window(cx);
                        }
                        return !wanted;
                    };
                    let agent = (s.config().workspaces.iter())
                        .find(|w| w.id == ws)
                        .and_then(|w| w.team.iter().find(|a| a.id == agent).cloned());
                    match (&made, agent) {
                        (Ok(cwd), Some(agent)) => {
                            let id = s.open_team_chat(&ws, &agent, cwd.clone(), cx);
                            let view = s.web_chat_view(&id, window, cx);
                            s.send_task(&ws, &task, &id, view, &text, cx);
                        }
                        (made, _) => {
                            let gone = || t!("Its agent was removed from the team").to_string();
                            let why = made.as_ref().err().cloned().unwrap_or_else(gone);
                            if let Some(b) = s.teams.write().boards.get_mut(&ws) {
                                b.unsent(&task, why);
                            }
                        }
                    }
                    s.team_changed(true, cx);
                    true
                });
                if done == Some(true) || this.upgrade().is_none() {
                    break;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    fn team_command(
        &mut self,
        action: &Value,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Value {
        let ws = (self.teams.read().boards.iter())
            .find(|(_, b)| b.allows(action))
            .map(|(ws, _)| ws.clone());
        let ordered = ws.and_then(|ws| {
            let done = (self.teams.write().boards.get_mut(&ws))?.order(action);
            Some((ws, done))
        });
        let Some((ws, (reply, acts))) = ordered else {
            let why = "Only the coordinator of a team can do this, while its run is on.";
            return Refusal::Failed.reply(why);
        };
        self.team_act(&ws, acts, window, cx);
        self.team_changed(true, cx);
        reply
    }

    /// Stop all: the run is over, nothing starts any more. The chats to close, its
    /// coordinator's first; none when no run is on.
    pub(super) fn end_team(&mut self, ws: &str, cx: &mut Context<Self>) -> Vec<String> {
        let ended = (self.teams.write().boards.get_mut(ws))
            .filter(|b| b.on())
            .map(|b| (b.end(End::Stopped), b.chats()));
        let Some((acts, chats)) = ended else {
            return vec![];
        };
        self.team_act(ws, acts, None, cx);
        self.team_changed(true, cx);
        let c = self.config();
        let pane = |id: &String| find(c, id).map(|(_, p)| p.id.clone());
        chats.iter().filter_map(pane).collect()
    }

    /// Shows a chat of the run.
    pub(super) fn reveal_team_chat(
        &mut self,
        chat: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ws, pane)) = find(self.config(), chat) else {
            return;
        };
        let (ws, pane) = (ws.id.clone(), pane.id.clone());
        self.project_view = None;
        self.reveal_chat(&ws, &pane, window, cx);
    }

    /// "Merge…" on a branch: says what it would bring and merges once the user confirms.
    pub(super) fn ask_team_merge(
        &mut self,
        ws_id: &str,
        branch: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = (self.config().workspaces.iter())
            .find(|w| w.id == ws_id)
            .and_then(|w| w.project_folder());
        let Some(folder) = folder else { return };
        let dir = resolve_user_path(&folder, &home_dir());
        let dialog = cx.new(|cx| MergeDialog::new(branch.to_string(), dir, cx));
        let (ws, branch) = (ws_id.to_string(), branch.to_string());
        cx.subscribe_in(
            &dialog,
            window,
            move |this, _, e: &Option<String>, window, cx| {
                this.close_modal(window, cx);
                let Some(line) = e else { return };
                if let Some(b) = this.teams.write().boards.get_mut(&ws) {
                    b.merged(&branch, line.clone());
                }
                this.team_changed(true, cx);
            },
        )
        .detach();
        self.modal = Some(Modal::Account(dialog.into()));
        cx.notify();
    }

    /// Debug builds: `WRAITHGRID_OPEN=team-run[:<goal>]` opens the start dialog of the shown
    /// project's team, or with a goal starts the run and shows the project page.
    pub(super) fn open_team_from_env(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(debug_assertions) {
            return;
        }
        let ws = self.config().active_workspace.clone();
        self.open_project_page(ws.clone(), window, cx);
        match what.split_once(':') {
            Some((_, goal)) => {
                let limits = (self.config().active().extra.get("coordinator").is_some())
                    .then(|| Setup::of(&self.config().active().extra))
                    .flatten()
                    .map_or(Limits::default(), |s| s.limits);
                self.start_run(ws, goal.into(), limits, cx)
            }
            None => self.start_team(ws, None, false, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wraithgrid_core::config::{parse_config, Config};

    use super::{cast, unique};

    fn config() -> Config {
        let account = |id: &str, cli: &str, signed: bool| {
            json!({ "id": id, "name": id, "cli": cli, "configDir": format!("~/{id}"),
                    "color": "#7c5cff", "signedIn": signed })
        };
        let agent = |id: &str, role: &str, account: &str| json!({ "id": id, "role": role, "accountId": account, "prompt": "", "folder": "shared" });
        parse_config(
            &json!({
                "version": 1,
                "accounts": [account("a1", "claude", true), account("a2", "codex", true),
                             account("a3", "claude", false), account("a4", "cursor", true)],
                "workspaces": [{
                    "id": "w1", "name": "App", "folder": "/src/app", "panes": [], "layout": null,
                    "team": [agent("t1", "Lead", "a1"), agent("t2", "Builder", "a2"),
                             agent("t3", "builder!", "a1"), agent("t4", "Out", "a3"),
                             agent("t5", "Terminal", "a4")],
                    "coordinator": { "agent": "t1", "limits": { "workers": 3 } }
                }],
                "activeWorkspace": "w1"
            }),
            true,
        )
        .unwrap()
    }

    #[test]
    fn the_coordinator_gets_workers_that_can_chat_each_on_its_own_branch() {
        let mut c = config();
        let (lead, setup, workers) = cast(&c, &c.workspaces[0]).unwrap();
        assert_eq!((lead.id.as_str(), setup.limits.workers), ("t1", 3));
        let got: Vec<(&str, &str)> = (workers.iter())
            .map(|w| (w.agent.as_str(), w.branch.as_str()))
            .collect();
        assert_eq!(got, [("t2", "team/builder"), ("t3", "team/builder-2")]);
        // Cursor works too once the user turned its chat on (#286).
        let mut on = c.clone();
        on.settings.prefs.insert("cursorChat".into(), json!(true));
        let (_, _, workers) = cast(&on, &on.workspaces[0]).unwrap();
        assert_eq!(workers.last().unwrap().agent, "t5");
        // Off by default, and off again once its agent left the team.
        c.workspaces[0].team.remove(0);
        assert!(cast(&c, &c.workspaces[0]).is_none());
        c.workspaces[0].extra.clear();
        assert!(cast(&c, &c.workspaces[0]).is_none());
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let taken = ["Builder".to_string(), "builder 2".into()];
        assert_eq!(unique("builder".into(), &taken, " "), "builder 3");
        assert_eq!(unique("Tests".into(), &taken, " "), "Tests");
    }

    #[cfg(unix)]
    #[test]
    fn the_command_is_named_only_when_the_name_finds_this_app() {
        use super::command_name;
        use std::path::Path;
        let dir = std::env::temp_dir().join(format!("wg-team-cmd-{}", std::process::id()));
        let (bin, other) = (dir.join("bin"), dir.join("it's other"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for d in [&bin, &other] {
            std::fs::write(d.join("wraithgrid"), "").unwrap();
        }
        let name = |exe: &Path| command_name(Some(bin.as_os_str()), exe, false);
        assert_eq!(name(&bin.join("wraithgrid")), "wraithgrid");
        let quoted = name(&other.join("wraithgrid"));
        assert!(quoted.starts_with('\'') && quoted.contains(r"it'\''s other"));
        assert_eq!(command_name(None, Path::new("/x/w"), true), "\"/x/w\"");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
