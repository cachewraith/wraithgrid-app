//! A new chat's first screen, the window's side (#199, `FirstScreen.tsx` + the store's
//! `chatMove` / `chatSendInWorktree`): the facts it shows (other chats at work in the same
//! folder, earlier chats there, where a moved chat came from, a used-up limit) and what its
//! rows do (move the chat to another folder, clone a repository as a project, reopen a chat,
//! send the first message in a worktree of its own).

use std::collections::HashMap;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_core::paths::{contract_home, home_dir, new_worktrees_root, resolve_user_path};
use wraithgrid_core::types::PaneView;
use wraithgrid_git::{add_worktree, GitCli, WorktreeFrom};
use wraithgrid_usage::format::{fmt_until, local_hhmm};
use wraithgrid_usage::model::live_window;

use super::{auto_title, Modal, Shell};
use crate::chat_view::{ChatViewEvent, FirstChat, FirstCtx, LimitSay};
use crate::folder_picker::{FolderPicker, FolderPickerEvent};

/// Statuses that count as "working in this folder now".
const BUSY: [&str; 3] = ["running", "background", "approval"];

/// Two folders are the same one (`sameFolder`): as resolved, a trailing separator aside.
pub(super) fn same_folder(a: &std::path::Path, b: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        p.to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_string()
    };
    norm(a) == norm(b)
}

/// `isUnder`: `path` is `top` or inside it.
fn is_under(path: &std::path::Path, top: &std::path::Path) -> bool {
    path.starts_with(top)
}

/// The day and clock a limit comes back: "18:00" today, else "13 Dec 18:00".
fn back_at(at: i64, now: i64) -> String {
    use chrono::TimeZone;
    let local = |ms: i64| chrono::Local.timestamp_millis_opt(ms).single();
    let clock = local_hhmm(at);
    match (local(at), local(now)) {
        (Some(a), Some(n)) if a.date_naive() != n.date_naive() => {
            format!("{} {clock}", a.format("%-d %b"))
        }
        _ => clock,
    }
}

impl Shell {
    /// `chatMove`: a chat that has not started its conversation goes to work in `cwd`; its CLI
    /// starts again there. Refused for a remote project, a busy chat or one with messages.
    pub(super) fn chat_move(&mut self, pane_id: &str, cwd: &str, cx: &mut Context<Self>) -> bool {
        let c = self.config();
        let Some((ws, pane)) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))
        else {
            return false;
        };
        if ws.machine_id.is_some() || pane.view != PaneView::Chat || pane.has_conversation {
            return false;
        }
        if let Some(v) = self.chats.get(pane_id) {
            let v = v.read(cx);
            if v.is_busy() || !v.items().is_empty() {
                return false;
            }
        }
        let home = home_dir();
        let home_s = home.to_string_lossy().into_owned();
        let cwd = contract_home(&resolve_user_path(cwd, &home).to_string_lossy(), &home_s);
        let from = self
            .chat_from
            .get(pane_id)
            .unwrap_or_else(|| pane.cwd.clone());
        let named = pane.title != auto_title(false, &pane.cwd);
        let id = pane_id.to_string();
        if let Some(v) = self.chats.remove(pane_id) {
            v.update(cx, |v, _| v.stop_session());
        }
        let to = cwd.clone();
        self.update(cx, |c| {
            for p in c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .filter(|p| p.id == id)
            {
                p.cwd = to.clone();
                p.chat_session_id = None;
                if !named {
                    p.title = auto_title(false, &to);
                }
            }
        });
        self.chat_from.insert(pane_id.to_string(), from);
        cx.notify();
        true
    }

    /// The first screen's events (`ChatViewEvent::MoveTo` and the rest).
    pub(super) fn first_event(
        &mut self,
        pane_id: &str,
        event: &ChatViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ChatViewEvent::MoveTo(dir) => {
                if self.chat_move(pane_id, dir, cx) {
                    self.focus_chat_box(pane_id.to_string(), window, cx);
                }
            }
            ChatViewEvent::ChooseFolder => self.choose_chat_folder(pane_id, window, cx),
            ChatViewEvent::CloneRepo => {
                self.open_new_project(window, cx);
                if let Some(Modal::NewProject(d)) = &self.modal {
                    d.clone().update(cx, |d, cx| d.use_git(window, cx));
                }
            }
            ChatViewEvent::Reopen(ws, id) => {
                self.reopen_chat(ws, id, true, cx);
            }
            ChatViewEvent::OpenProject(ws) => self.open_project_page(ws.clone(), window, cx),
            ChatViewEvent::Reveal(id) => {
                let ws = self
                    .config()
                    .workspaces
                    .iter()
                    .find(|w| w.panes.iter().any(|p| &p.id == id))
                    .map(|w| w.id.clone());
                if let Some(ws) = ws {
                    self.select_workspace(ws, cx);
                    self.focused = Some(id.clone());
                }
            }
            ChatViewEvent::SendInWorktree(text) => self.send_in_worktree(pane_id, text.clone(), cx),
            ChatViewEvent::ChooseCliPath => {
                self.open_settings(window, cx);
                if let Some(view) = self.settings_view.clone() {
                    view.update(cx, |s, cx| s.show_tab("clis", cx));
                }
            }
            _ => {}
        }
    }

    /// The chat view is made again in its new folder on the next frame: focus its box then.
    fn focus_chat_box(&mut self, pane_id: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            if let Some(v) = this.chats.get(&pane_id) {
                let focus = v.read(cx).composer_focus(cx);
                window.focus(&focus, cx);
            }
        });
    }

    /// "Choose another folder…": the folder picker; the pick moves the chat there.
    fn choose_chat_folder(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let c = self.config();
        let Some(pane) = c
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == pane_id)
        else {
            return;
        };
        let home = home_dir().to_string_lossy().into_owned();
        let recent = c
            .recent_folders
            .iter()
            .map(|f| contract_home(f, &home))
            .collect();
        let (start, pinned) = (pane.cwd.clone(), c.settings.pinned_folders.clone());
        let picker = cx.new(|cx| FolderPicker::new(start, recent, pinned, window, cx));
        let id = pane_id.to_string();
        cx.subscribe_in(
            &picker,
            window,
            move |this, picker, e, window, cx| match e {
                FolderPickerEvent::Pick(dir) => {
                    this.close_modal(window, cx);
                    if this.chat_move(&id, dir, cx) {
                        this.focus_chat_box(id.clone(), window, cx);
                    }
                }
                FolderPickerEvent::Close => this.close_modal(window, cx),
                FolderPickerEvent::TogglePin(dir) => {
                    let pins = wraithgrid_core::folders::toggle_pin(
                        &this.config().settings.pinned_folders,
                        dir,
                    );
                    picker.update(cx, |p, cx| p.set_pinned(pins.clone(), cx));
                    this.update(cx, |c| c.settings.pinned_folders = pins);
                }
            },
        )
        .detach();
        self.modal = Some(Modal::Folder(picker));
        cx.notify();
    }

    /// `chatSendInWorktree`: a worktree on `chat/<first words>` from the chat's folder, the
    /// chat moved into it, then the message sent there. On failure it goes back in the box.
    fn send_in_worktree(&mut self, pane_id: &str, text: String, cx: &mut Context<Self>) {
        let Some(cwd) = self
            .config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == pane_id)
            .map(|p| p.cwd.clone())
        else {
            return;
        };
        let home = home_dir();
        let dir = resolve_user_path(&cwd, &home);
        let slug = crate::chat_view::chat_slug(&text);
        let id = pane_id.to_string();
        let chosen = self.worktree_folder();
        let this = self.lead().holding(pane_id);
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let (git, root) = (GitCli::default(), new_worktrees_root(&home, &chosen)?);
                    let mut last = Err(t!("Could not create the worktree.").to_string());
                    for n in 1..=20 {
                        let branch = if n == 1 {
                            format!("chat/{slug}")
                        } else {
                            format!("chat/{slug}-{n}")
                        };
                        last = add_worktree(&git, &dir, &branch, &root, false, WorktreeFrom::New);
                        match &last {
                            Err(e) if e.to_lowercase().contains("exist") => continue,
                            _ => break,
                        }
                    }
                    last
                })
                .await;
            let _ = this
                .finish(cx, |this, window, cx| {
                    let failed = match made {
                        Ok(dir) => {
                            if this.chat_move(&id, &dir.to_string_lossy(), cx) {
                                let pane = id.clone();
                                let text = text.clone();
                                cx.on_next_frame(window, move |this, window, cx| {
                                    if let Some(chat) = this.chats.get(&pane) {
                                        chat.update(cx, |c, cx| c.send_now(&text, window, cx));
                                    }
                                });
                                None
                            } else {
                                Some(t!("This chat already has a message.").to_string())
                            }
                        }
                        Err(e) => Some(e),
                    };
                    if let Some(e) = failed {
                        if let Some(chat) = this.chats.get(&id) {
                            chat.update(cx, |c, cx| c.worktree_failed(&text, e, window, cx));
                        }
                    }
                })
                .await;
        })
        .detach();
    }

    /// What the first screen of `pane_id` shows from the window's state (`FirstRows`, `Says`).
    pub(super) fn first_ctx(&self, pane_id: &str, now: i64) -> FirstCtx {
        let c = self.config();
        let Some((ws, pane)) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))
        else {
            return FirstCtx::default();
        };
        let home = home_dir();
        let home_s = home.to_string_lossy().into_owned();
        let here = resolve_user_path(&pane.cwd, &home);
        let remote = ws.machine_id.is_some();
        let who = |account: Option<&str>| {
            account
                .and_then(|id| c.account(id))
                .map_or((String::new(), String::new()), |a| {
                    (a.cli.as_str().to_string(), a.name.clone())
                })
        };
        let others = if remote {
            vec![]
        } else {
            c.workspaces
                .iter()
                .filter(|w| w.machine_id.is_none())
                .flat_map(|w| &w.panes)
                .filter(|p| {
                    p.id != pane_id
                        && !p.shell
                        && p.view != PaneView::Preview
                        && self.pane_status(&p.id).is_some_and(|s| BUSY.contains(&s))
                        && same_folder(&resolve_user_path(&p.cwd, &home), &here)
                })
                .map(|p| {
                    let (cli, name) = who(p.account_id.as_deref());
                    FirstChat {
                        id: p.id.clone(),
                        title: p.title.clone(),
                        cli,
                        name,
                        at: self.sidebar.active_at.get(&p.id).copied().unwrap_or(0),
                    }
                })
                .collect()
        };
        let earlier = ws
            .history
            .iter()
            .filter(|h| !h.pane.shell && same_folder(&resolve_user_path(&h.pane.cwd, &home), &here))
            .take(3)
            .map(|h| {
                let (cli, name) = who(h.pane.account_id.as_deref());
                FirstChat {
                    id: h.pane.id.clone(),
                    title: h.pane.title.clone(),
                    cli,
                    name,
                    at: h.closed_at,
                }
            })
            .collect();
        // Where it moved from; else the project's own folder when that is above it.
        let back = self.chat_from.get(pane_id).or_else(|| {
            let top = resolve_user_path(&ws.folder, &home);
            (!ws.folder.is_empty() && is_under(&here, &top) && !same_folder(&here, &top))
                .then(|| contract_home(&top.to_string_lossy(), &home_s))
        });
        FirstCtx {
            ws_id: ws.id.clone(),
            remote,
            others,
            earlier,
            back,
            limit: self.limit_say(pane.account_id.as_deref(), now),
        }
    }

    /// The account's used-up window (the later one when both are), and who could carry on.
    fn limit_say(&self, account: Option<&str>, now: i64) -> Option<LimitSay> {
        let c = self.config();
        let a = c.account(account?)?;
        let lim = self.limits.get(&a.id)?;
        let (word, w) = [
            (t!("5-hour"), live_window(lim.five_hour, now)),
            (t!("weekly"), live_window(lim.seven_day, now)),
        ]
        .into_iter()
        .filter_map(|(word, w)| w.filter(|w| w.utilization >= 1.0).map(|w| (word, w)))
        .max_by_key(|(_, w)| w.resets_at)?;
        let accounts = self.usage_accounts();
        let from = accounts.iter().find(|u| u.id == a.id)?;
        let to = wraithgrid_usage::auto_switch::next_account_in(
            &accounts,
            from,
            &self.limits.read(),
            now,
            c.settings.auto_switch_at,
            self.switch_order(),
        )
        .map(|t| {
            let used =
                wraithgrid_usage::auto_switch::peak_use(self.limits.get(&t.id).as_ref(), now)
                    .map_or(0, |p| p.pct);
            (t.id.clone(), t.name.clone(), (100 - used).max(0))
        });
        Some(LimitSay {
            account: a.name.clone(),
            word,
            day: back_at(w.resets_at, now),
            until: fmt_until(w.resets_at, now),
            to,
        })
    }
}

/// Pushes each empty chat's first-screen facts (called with the rest of the per-chat sync).
pub(super) fn first_ctxs(shell: &Shell, cx: &App) -> HashMap<String, FirstCtx> {
    let now = wraithgrid_usage::now_ms();
    shell
        .chats
        .entries()
        .into_iter()
        .filter(|(_, v)| v.read(cx).items().is_empty())
        .map(|(id, _)| (id.clone(), shell.first_ctx(&id, now)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_under, same_folder};
    use std::path::Path;

    #[test]
    fn folders_compare_as_resolved() {
        assert!(same_folder(Path::new("/a/b/"), Path::new("/a/b")));
        assert!(!same_folder(Path::new("/a/b"), Path::new("/a/bc")));
        assert!(is_under(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(!is_under(Path::new("/a/bc"), Path::new("/a/b")));
    }
}
