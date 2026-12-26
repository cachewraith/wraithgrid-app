//! The window's side of the project page's sections (`store.ts` `saveProjectAction`,
//! `removeProjectAction`, `runProjectAction`, `setWorktreeSetup`, `openCliSession`): saving
//! them in the config, running an action in a new terminal in the project's folder, and opening
//! a CLI's session as a chat that resumes it.

use beekumi_i18n::t;
use std::time::Duration;

use beekumi_core::config::{ProjectAction, WorktreeSetup};
use beekumi_core::paths::home_dir;
use gpui_kit::*;

use super::Shell;
use crate::project_sections::{
    action_input, cli_account, project_folders, upsert_action, SectionEvent,
};
use crate::project_view::ProjectView;

/// How long a new terminal may take to start before its action is typed anyway.
const START_WAIT: Duration = Duration::from_secs(10);

impl Shell {
    /// Hooks the page's actions, worktree setup and CLI sessions to the window.
    pub(super) fn wire_project_page(
        &mut self,
        view: &Entity<ProjectView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (actions, worktrees, cli) = view.read(cx).sections();
        let on = |this: &mut Self,
                  e: &SectionEvent,
                  window: &mut Window,
                  cx: &mut Context<Self>| { this.on_section(e, window, cx) };
        cx.subscribe_in(&actions, window, move |this, _, e, window, cx| {
            on(this, e, window, cx)
        })
        .detach();
        cx.subscribe_in(&worktrees, window, move |this, _, e, window, cx| {
            on(this, e, window, cx)
        })
        .detach();
        cx.subscribe_in(&cli, window, move |this, _, e, window, cx| {
            on(this, e, window, cx)
        })
        .detach();
    }

    fn on_section(&mut self, e: &SectionEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            SectionEvent::SaveAction(ws, a) => self.save_project_action(ws, a, cx),
            SectionEvent::RemoveAction(ws, id) => {
                let (ws, id) = (ws.clone(), id.clone());
                self.update(cx, |c| {
                    if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                        w.actions.retain(|a| a.id != id);
                    }
                });
            }
            SectionEvent::RunAction(ws, id) => self.run_project_action(ws, id, window, cx),
            SectionEvent::SetWorktreeSetup(ws, setup) => self.set_worktree_setup(ws, setup, cx),
            SectionEvent::OpenCliSession(ws, row) => {
                self.open_cli_session(ws.clone(), row.clone(), window, cx)
            }
        }
        self.refresh_project_view(cx);
    }

    fn save_project_action(&mut self, ws_id: &str, a: &ProjectAction, cx: &mut Context<Self>) {
        let (ws, a) = (ws_id.to_string(), a.clone());
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                upsert_action(&mut w.actions, &a);
            }
        });
    }

    fn set_worktree_setup(&mut self, ws_id: &str, setup: &WorktreeSetup, cx: &mut Context<Self>) {
        let (ws, setup) = (ws_id.to_string(), setup.clone());
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                w.worktree_setup = setup;
            }
        });
    }

    /// `runProjectAction`: a new terminal in the project's folder, titled with the action,
    /// which types the command once its shell runs.
    pub(super) fn run_project_action(
        &mut self,
        ws_id: &str,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.id == ws_id)
            .cloned()
        else {
            return;
        };
        let Some(action) = ws.actions.iter().find(|a| a.id == action_id).cloned() else {
            return;
        };
        if self.config().active_workspace != ws.id {
            self.select_workspace(ws.id.clone(), cx);
        }
        let cwd = ws
            .project_folder()
            .unwrap_or_else(|| self.config().settings.default_cwd.clone());
        let id = self.add_pane(Some(ws.id.clone()), None, cwd, vec![], true, false, cx);
        let (pid, title) = (id.clone(), action.name.clone());
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == pid)
            {
                p.title = title;
            }
        });
        self.project_view = None;
        self.reveal_chat(&ws.id, &id, window, cx);
        let input = action_input(&action.command);
        self.type_when_ready(id, input, cx);
    }

    /// Types `input` into a terminal just opened, once its shell runs.
    pub(super) fn type_when_ready(&mut self, id: String, input: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let start = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let Ok(ready) = this.update(cx, |this, _| this.states.contains_key(&id)) else {
                    return;
                };
                if ready || start.elapsed() > START_WAIT {
                    break;
                }
            }
            // A moment for the shell's prompt, as `typeWhenReady` waits for output.
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| match this.terminals.get(&id) {
                Some(view) => view.update(cx, |v, _| v.type_input(&input)),
                None => this.host_for(&id).write(&id, &input),
            });
        })
        .detach();
    }

    /// `openCliSession`: the session as a chat in the project (shown if it already is one),
    /// in the folder it ran in, resuming it.
    /// Why a CLI session didn't open, in the section's note (not only the log).
    fn cli_session_failed(&mut self, error: String, cx: &mut Context<Self>) {
        eprintln!("beekumi: couldn't open the session: {error}");
        if let Some(view) = self.project_view.clone() {
            let (_, _, cli) = view.read(cx).sections();
            cli.update(cx, |s, cx| s.open_failed(error, cx));
        }
    }

    fn open_cli_session(
        &mut self,
        ws_id: String,
        row: beekumi_chat::cli_sessions::CliSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.config().workspaces.iter().find_map(|w| {
            w.panes
                .iter()
                .chain(w.history.iter().map(|h| &h.pane))
                .find(|p| p.chat_session_id.as_deref() == Some(row.session_id.as_str()))
                .map(|p| (w.id.clone(), p.id.clone()))
        });
        if let Some((ws, pane)) = known {
            self.project_view = None;
            return self.reveal_chat(&ws, &pane, window, cx);
        }
        let config = self.config().clone();
        let Some(ws) = config.workspaces.iter().find(|w| w.id == ws_id).cloned() else {
            return self.cli_session_failed(t!("That project is gone.").into(), cx);
        };
        if ws.machine_id.is_some() {
            return self.cli_session_failed(t!("Only on this computer for now").into(), cx);
        }
        let Some(account) = config.account(&row.account_id).cloned() else {
            return self.cli_session_failed(t!("That account is gone.").into(), cx);
        };
        let home = home_dir();
        let Some(cli) = cli_account(&account, &home) else {
            return self.cli_session_failed(
                t!("Only claude and codex sessions can be opened here.").into(),
                cx,
            );
        };
        let folders = project_folders(&ws, &home);
        let session = row.session_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    beekumi_chat::cli_sessions::read_transcript(&cli, &folders, &session)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (entries, cwd) = match found {
                    Ok(found) => found,
                    Err(e) => {
                        this.refresh_project_view(cx);
                        return this.cli_session_failed(e.to_string(), cx);
                    }
                };
                if !this.config().workspaces.iter().any(|w| w.id == ws_id) {
                    return this.cli_session_failed(t!("That project is gone.").into(), cx);
                }
                if this.config().active_workspace != ws_id {
                    this.select_workspace(ws_id.clone(), cx);
                }
                let id = this.add_pane(
                    Some(ws_id.clone()),
                    Some(account.id.clone()),
                    cwd,
                    vec![],
                    false,
                    true,
                    cx,
                );
                super::as_cli::add_to_view(&id, &entries, &row.session_id);
                let (pid, title, sid) = (id.clone(), row.title.clone(), row.session_id.clone());
                this.update(cx, |c| {
                    if let Some(p) = c
                        .workspaces
                        .iter_mut()
                        .flat_map(|w| w.panes.iter_mut())
                        .find(|p| p.id == pid)
                    {
                        if !title.is_empty() {
                            p.title = title;
                        }
                        p.chat_session_id = Some(sid);
                        p.resume = true;
                        p.has_conversation = true;
                    }
                });
                this.project_view = None;
                this.reveal_chat(&ws_id, &id, window, cx);
            });
        })
        .detach();
    }
}
