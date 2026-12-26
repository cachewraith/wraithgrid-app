//! One conversation, two views: Beekumi's chat, or the CLI's own screen in a terminal tab. A
//! pane moves between them from its ⋯ menu, for the CLIs that resume a conversation by its id
//! and whose files can be read (claude, codex). Only one of the two runs at a time.

use std::collections::HashSet;

use beekumi_chat::cli_sessions::{
    claude_session_saved, read_transcript, scan_account, view_with, CliAccount, ProjectFolder,
    TranscriptEntry,
};
use beekumi_chat::views::{load_view, save_view, saved_at};
use beekumi_core::agent_cli::{picks_session, with_session_args, AgentCli};
use beekumi_core::config::Pane;
use beekumi_core::paths::{current_user_data_dir, home_dir, resolve_user_path};
use beekumi_core::spawn::SpawnSpec;
use beekumi_core::types::PaneView;
use beekumi_i18n::t;
use gpui_kit::*;

use super::{auto_title, title_from_message, Shell};
use crate::project_sections::cli_account;

/// The id a new claude terminal begins its conversation under; None for the other CLIs, or when
/// its arguments pick a conversation themselves.
pub(super) fn fresh_session(cli: AgentCli, args: &[String]) -> Option<String> {
    (cli == AgentCli::Claude && !picks_session(args))
        .then(beekumi_core::ids::uuid)
        .flatten()
}

/// Puts what a CLI wrote in its own screen into the pane's saved chat view.
pub(super) fn add_to_view(pane_id: &str, entries: &[TranscriptEntry], session: &str) {
    let dir = current_user_data_dir().join("chats");
    let raw = load_view(&dir, pane_id);
    let at = saved_at(&dir, pane_id);
    if let Some(view) = view_with(raw.as_deref(), at, entries, session) {
        if let Err(e) = save_view(&dir, pane_id, &view) {
            eprintln!("[beekumi] could not save chat {pane_id}: {e}");
        }
    }
}

/// The conversation in a pane's terminal: its own id's, else the newest one in its folder that
/// no other pane has.
fn conversation(
    account: &CliAccount,
    folder: ProjectFolder,
    own: Option<String>,
    taken: &HashSet<String>,
) -> Option<(String, Vec<TranscriptEntry>)> {
    let folders = [folder];
    let read = |id: String| {
        let (entries, _) = read_transcript(account, &folders, &id).ok()?;
        Some((id, entries))
    };
    match own {
        Some(id) => read(id),
        None => scan_account(account, &folders)
            .into_iter()
            .find(|s| !taken.contains(&s.session_id))
            .and_then(|s| read(s.session_id)),
    }
}

impl Shell {
    /// Whether the pane's conversation can move between the chat and the CLI's own screen.
    pub(super) fn can_switch_view(&self, pane: &Pane) -> bool {
        let c = self.config();
        !pane.shell
            && matches!(pane.view, PaneView::Chat | PaneView::Terminal)
            && pane.team_agent_id.is_none()
            && self.machine_of_pane(&pane.id).is_none()
            && (pane.account_id.as_deref())
                .and_then(|id| c.account(id))
                .is_some_and(|a| {
                    a.signed_in
                        && c.opens_chat(a.cli)
                        && matches!(a.cli, AgentCli::Claude | AgentCli::Codex)
                })
    }

    /// What starts an agent's terminal: its own conversation, not the folder's last one.
    pub(super) fn with_own_session(&self, pane: &Pane, spec: SpawnSpec) -> SpawnSpec {
        let Some(id) = pane.chat_session_id.as_deref().filter(|_| !spec.shell) else {
            return spec;
        };
        let saved = match (&spec.config_dir, spec.cli) {
            (Some(dir), AgentCli::Claude) => {
                claude_session_saved(&resolve_user_path(dir, &home_dir()), id)
            }
            _ => pane.has_conversation,
        };
        // "Continue conversation on restore: off": a saved one is not opened again.
        if saved && !pane.resume {
            return spec;
        }
        match with_session_args(spec.cli, &spec.args, id, saved) {
            Some(args) => SpawnSpec {
                args,
                resume: false,
                ..spec
            },
            None => spec,
        }
    }

    fn wait_first(&mut self, pane: &Pane, cx: &mut Context<Self>) {
        let body = t!("Wait for the answer to finish, or stop it first.").to_string();
        self.show_toast(&pane.id, self.tab_label(pane), body, cx);
    }

    fn works(&self, pane_id: &str) -> bool {
        matches!(
            self.pane_status(pane_id),
            Some("running" | "approval" | "background")
        )
    }

    fn set_view(
        &mut self,
        pane_id: &str,
        view: PaneView,
        session: Option<String>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // The new view says its own state.
        self.chat_states.remove(pane_id);
        self.states.remove(pane_id);
        let id = pane_id.to_string();
        let auto = (self.pane_by_id(pane_id))
            .map(|(_, p)| auto_title(p.shell, &p.cwd))
            .unwrap_or_default();
        self.update(cx, |c| {
            for p in c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .filter(|p| p.id == id)
            {
                p.view = view;
                p.chat_session_id = session.clone();
                p.resume = true;
                if view == PaneView::Chat {
                    p.has_conversation = session.is_some();
                    if let Some(title) = title.clone().filter(|_| p.title == auto) {
                        p.title = title;
                    }
                }
            }
        });
        self.focused = Some(pane_id.to_string());
        cx.notify();
    }

    /// The chat goes on in its CLI's own screen, in the same tab.
    pub(super) fn open_in_cli(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.pane_by_id(pane_id).map(|(_, p)| p.clone()) else {
            return;
        };
        if !self.can_switch_view(&pane) || pane.view != PaneView::Chat {
            return;
        }
        let chat = self.chats.get(pane_id);
        if self.works(pane_id) || chat.as_ref().is_some_and(|c| c.read(cx).is_busy()) {
            return self.wait_first(&pane, cx);
        }
        let session = chat
            .as_ref()
            .and_then(|c| c.read(cx).session_id())
            .or_else(|| pane.chat_session_id.clone());
        let cli = (pane.account_id.as_deref())
            .and_then(|id| self.config().account(id))
            .map(|a| a.cli);
        let session = session.or_else(|| fresh_session(cli?, &pane.args));
        if let Some(chat) = self.chats.remove(pane_id) {
            chat.update(cx, |c, _| c.stop_session());
        } else {
            // Not opened yet since the launch: the host may still run it.
            let (host, id) = (self.host.clone(), pane_id.to_string());
            cx.background_spawn(async move { host.chat_kill_pane(&id) })
                .detach();
        }
        self.set_view(pane_id, PaneView::Terminal, session, None, cx);
    }

    /// The conversation in the CLI's own screen goes on as a chat, with what was said there.
    pub(super) fn open_as_chat(&mut self, pane_id: String, cx: &mut Context<Self>) {
        let Some(pane) = self.pane_by_id(&pane_id).map(|(_, p)| p.clone()) else {
            return;
        };
        if !self.can_switch_view(&pane) || pane.view != PaneView::Terminal {
            return;
        }
        if self.works(&pane_id) {
            return self.wait_first(&pane, cx);
        }
        let home = home_dir();
        let account = (pane.account_id.as_deref())
            .and_then(|id| self.config().account(id))
            .and_then(|a| cli_account(a, &home));
        let Some(account) = account else {
            return;
        };
        let own = (pane.chat_session_id.clone()).filter(|_| pane.resume);
        let mut taken = crate::project_sections::known_ids(self.config());
        if let Some(id) = &pane.chat_session_id {
            taken.remove(id);
        }
        let folder = ProjectFolder {
            configured: pane.cwd.clone(),
            path: resolve_user_path(&pane.cwd, &home),
        };
        let used = pane.has_conversation;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    // Nothing typed: the folder's newest conversation is somebody else's.
                    (own.is_some() || used)
                        .then(|| conversation(&account, folder, own, &taken))
                        .flatten()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let still = this
                    .pane_by_id(&pane_id)
                    .is_some_and(|(_, p)| p.view == PaneView::Terminal);
                if !still {
                    return;
                }
                if this.works(&pane_id) {
                    return this.wait_first(&pane, cx);
                }
                this.host_for(&pane_id).kill(&pane_id);
                this.router.unregister(&pane_id);
                this.terminals.remove(&pane_id);
                this.ended_at.remove(&pane_id);
                this.login_started.remove(&pane_id);
                // Named after its first message, like a chat begun here.
                let title = found.as_ref().and_then(|(_, entries)| {
                    entries.iter().find_map(|e| match e {
                        TranscriptEntry::User { user, .. } => Some(title_from_message(user)),
                        _ => None,
                    })
                });
                let session = found.map(|(id, entries)| {
                    add_to_view(&pane_id, &entries, &id);
                    id
                });
                this.set_view(&pane_id, PaneView::Chat, session, title, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::fresh_session;
    use beekumi_core::agent_cli::AgentCli;

    #[test]
    fn only_a_plain_claude_terminal_gets_an_id() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(fresh_session(AgentCli::Claude, &args(&["--model", "opus"])).is_some());
        assert!(fresh_session(AgentCli::Claude, &args(&["-c"])).is_none());
        assert!(fresh_session(AgentCli::Codex, &[]).is_none());
    }
}
