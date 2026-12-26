//! What the Tasks tab and a chat's linked issue ask of the window (#276): a chat with an issue
//! in its box, in the project's folder or in a worktree named after the issue; which Linear
//! team or Jira project a project is about; and letting a chat's issue go.

use gpui_kit::*;
use wraithgrid_core::config::Config;
use wraithgrid_core::paths::{contract_home, home_dir, new_worktrees_root, resolve_user_path};
use wraithgrid_core::task_link::{TaskLink, TaskScope, TaskSource};
use wraithgrid_git::{add_worktree, GitCli, WorktreeFrom};
use wraithgrid_i18n::t;

use super::Shell;

/// A chat to start from an issue.
#[derive(Clone)]
pub(crate) struct TaskChat {
    /// Goes in the message box, unsent.
    pub prompt: String,
    /// What the chat shows of the issue from then on.
    pub link: Option<TaskLink>,
    /// A worktree on this branch; None: the pane's own folder.
    pub branch: Option<String>,
}

/// `name`, then `name-2`, `name-3`…: an issue may be started more than once.
fn nth(name: &str, n: usize) -> String {
    if n == 1 {
        name.to_string()
    } else {
        format!("{name}-{n}")
    }
}

/// Links chat `pane_id` to `link`, or lets its issue go.
fn link_pane(c: &mut Config, pane_id: &str, link: Option<TaskLink>) {
    for p in c
        .workspaces
        .iter_mut()
        .flat_map(|w| w.panes.iter_mut())
        .filter(|p| p.id == pane_id)
    {
        p.task = link.clone();
    }
}

impl Shell {
    /// Starts the chat; `done` gets what went wrong, or None.
    pub(crate) fn start_task_chat(
        &mut self,
        pane_id: &str,
        chat: TaskChat,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(Option<String>, &mut App) + 'static,
    ) {
        // Asked before a worktree is made: without an account there would be no chat for it.
        let cwd = match self.new_chat_beside(pane_id) {
            Ok((_, _, cwd)) => cwd,
            Err(e) => return done(Some(e), cx),
        };
        let prefix = wraithgrid_core::prefs::text(&self.config().settings.prefs, "branchPrefix");
        let Some(name) = chat.branch.as_ref().map(|b| format!("{prefix}{b}")) else {
            let err = self.open_task_chat(pane_id, None, &chat, window, cx);
            return done(err, cx);
        };
        let home = home_dir();
        let dir = resolve_user_path(&cwd, &home);
        let (chosen, pane_id) = (self.worktree_folder(), pane_id.to_string());
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_spawn(async move {
                    let (git, root) = (GitCli::default(), new_worktrees_root(&home, &chosen)?);
                    let mut last = Err(t!("Could not create the worktree.").to_string());
                    for n in 1..=20 {
                        let branch = nth(&name, n);
                        last = add_worktree(&git, &dir, &branch, &root, false, WorktreeFrom::New);
                        match &last {
                            Err(e) if e.to_lowercase().contains("exist") => continue,
                            _ => break,
                        }
                    }
                    last.map(|d| contract_home(&d.to_string_lossy(), &home.to_string_lossy()))
                })
                .await;
            let _ = this
                .finish(cx, |this, window, cx| {
                    let err = match made {
                        Ok(dir) => this
                            .open_task_chat(&pane_id, Some(dir.clone()), &chat, window, cx)
                            .map(|e| t!("{e} The worktree is in {dir}.", e = e, dir = dir)),
                        Err(e) => Some(e),
                    };
                    done(err, cx);
                })
                .await;
        })
        .detach();
    }

    fn open_task_chat(
        &mut self,
        pane_id: &str,
        dir: Option<String>,
        chat: &TaskChat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        match self.changes_start_chat(pane_id, dir, &chat.prompt, window, cx) {
            Ok(id) => {
                self.set_task_link(&id, chat.link.clone(), cx);
                None
            }
            Err(e) => Some(e),
        }
    }

    fn set_task_link(&mut self, pane_id: &str, link: Option<TaskLink>, cx: &mut Context<Self>) {
        self.update(cx, |c| link_pane(c, pane_id, link));
        self.show_task_link(pane_id, cx);
    }

    /// The chat's line about its linked issue, from the pane. Also called when a chat's view is
    /// made: after a restart, and after the chat goes on under another account or CLI.
    pub(super) fn show_task_link(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let config = self.config();
        let pane = config
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == pane_id);
        let (Some(pane), Some(view)) = (pane, self.chats.get(pane_id)) else {
            return;
        };
        let cwd = resolve_user_path(&pane.cwd, &home_dir());
        let line = pane.task.clone().map(|link| {
            // Not this window's shell: the line goes on when that closes.
            let (shell, id) = (self.lead().holding(pane_id), pane_id.to_string());
            let unlink = move |window: &mut Window, cx: &mut App| {
                let id = id.clone();
                let shell = shell.clone();
                window.defer(cx, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |s, cx| s.set_task_link(&id, None, cx));
                    }
                });
            };
            cx.new(|_| crate::task_line::TaskLine::new(link, cwd, unlink))
        });
        view.update(cx, |v, cx| v.set_task_line(line, cx));
    }

    /// The project of `pane_id` remembers its team or project in `source` (None: all of them).
    pub(crate) fn set_task_scope(
        &mut self,
        pane_id: &str,
        source: TaskSource,
        scope: Option<TaskScope>,
        cx: &mut Context<Self>,
    ) {
        self.update(cx, |c| {
            let ws = c
                .workspaces
                .iter_mut()
                .find(|w| w.panes.iter().any(|p| p.id == pane_id));
            if let Some(w) = ws {
                w.task_scopes.retain(|s| s.source != source);
                w.task_scopes.extend(scope);
            }
        });
        cx.notify();
    }

    /// Settings → Integrations, from the Tasks tab.
    pub(crate) fn open_integrations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(view) = self.settings_view.clone() {
            view.update(cx, |s, cx| s.show_tab("integrations", cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::nth;

    #[test]
    fn a_second_start_gets_a_branch_of_its_own() {
        assert_eq!(nth("ENG-1-x", 1), "ENG-1-x");
        assert_eq!(nth("ENG-1-x", 3), "ENG-1-x-3");
    }
}
