//! Fork a chat (#196, the store's `forkChat`) and Read aloud's window side: the new chat gets
//! the conversation up to a reply as its view, a divider where its own begins, and a seed its
//! first message carries; the original is not changed.

use gpui_kit::*;
use wraithgrid_chat::views::save_view;
use wraithgrid_chat::{ChatItem, ChatThread, ItemLevel};
use wraithgrid_core::types::PaneView;
use wraithgrid_i18n::t;

use super::Shell;
use crate::chat_view::{
    fork_divider, fork_items, fork_seed, fork_title, has_message, settle_approvals,
    with_seed_field, FORK_SEED_HEADER,
};

impl Shell {
    /// Forks chat `pane_id` from `reply` (None: its end) into a new chat beside it; its id.
    pub(super) fn fork_chat(
        &mut self,
        pane_id: &str,
        reply: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let c = self.config();
        let (ws, pane) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))?;
        if pane.view != PaneView::Chat {
            return None;
        }
        let view = self.chats.get(pane_id)?;
        let notice = |text: &str, cx: &mut Context<Self>| {
            view.update(cx, |v, cx| v.add_notice(ItemLevel::Info, text, cx));
        };
        let (items, busy, seq) = {
            let v = view.read(cx);
            (v.items().to_vec(), v.is_busy(), v.thread().seq)
        };
        if reply.is_none() && busy {
            notice(
                t!("Wait for the answer to finish, or fork from an earlier reply."),
                cx,
            );
            return None;
        }
        let Some(items) = fork_items(&items, reply).filter(|i| has_message(i)) else {
            let missing = fork_items(&items, reply).is_none();
            notice(
                if missing {
                    t!("That reply is no longer in this chat.")
                } else {
                    t!("Nothing to fork yet.")
                },
                cx,
            );
            return None;
        };
        let (ws_id, account, cwd, args) = (
            ws.id.clone(),
            pane.account_id.clone(),
            pane.cwd.clone(),
            pane.args.clone(),
        );
        let (title, model, effort, mode) = (
            pane.title.clone(),
            pane.model.clone(),
            pane.effort,
            pane.chat_mode,
        );
        // The view it starts with, saved before its chat view opens and reads it.
        let mut thread = ChatThread {
            items: settle_approvals(items.clone()),
            seq,
            ..ChatThread::default()
        };
        thread.add_notice(
            ItemLevel::Divider,
            &fork_divider(
                &title,
                &wraithgrid_usage::format::local_hhmm(wraithgrid_usage::now_ms()),
            ),
        );
        let seed = fork_seed(&items, FORK_SEED_HEADER);
        if self.config().active_workspace != ws_id {
            self.select_workspace(ws_id.clone(), cx);
        }
        let id = self.add_pane(Some(ws_id), account, cwd, args, false, true, cx);
        let views = wraithgrid_core::paths::current_user_data_dir().join("chats");
        let saved = with_seed_field(
            &thread.serialize(),
            Some(seed.as_str()).filter(|s| !s.is_empty()),
        );
        if let Err(e) = save_view(&views, &id, &saved) {
            eprintln!("[wraithgrid] could not save the fork's view: {e}");
        }
        let fid = id.clone();
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == fid)
            {
                p.title = fork_title(&title);
                p.view = PaneView::Chat;
                p.model = model;
                p.effort = effort;
                p.chat_mode = mode;
            }
        });
        cx.notify();
        Some(id)
    }

    /// "Start fresh with memory": a new chat beside `pane_id`, same folder, account, model,
    /// effort and mode, with no transcript; it starts with the folder's project memory (what
    /// the old chat learned was saved to it first). The old chat stays as it is.
    pub(super) fn start_fresh(&mut self, pane_id: &str, cx: &mut Context<Self>) -> Option<String> {
        let c = self.config();
        let (ws, pane) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))?;
        if pane.view != PaneView::Chat {
            return None;
        }
        let (ws_id, account, cwd, args) = (
            ws.id.clone(),
            pane.account_id.clone(),
            pane.cwd.clone(),
            pane.args.clone(),
        );
        let (model, effort, mode) = (pane.model.clone(), pane.effort, pane.chat_mode);
        if self.config().active_workspace != ws_id {
            self.select_workspace(ws_id.clone(), cx);
        }
        let id = self.add_pane(Some(ws_id), account, cwd, args, false, true, cx);
        let fid = id.clone();
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == fid)
            {
                p.view = PaneView::Chat;
                p.model = model;
                p.effort = effort;
                p.chat_mode = mode;
            }
        });
        cx.notify();
        Some(id)
    }

    /// Read aloud for a chat's answer, at Settings' speed and in its voice.
    pub(super) fn read_aloud(&mut self, key: String, md: &str, cx: &mut Context<Self>) {
        let prefs = &self.config().settings.prefs;
        let (rate, voice) = (
            crate::reader::read_rate(prefs),
            crate::reader::read_voice(prefs),
        );
        crate::reader::Reader::toggle(key, md, rate, voice, cx);
    }

    /// The Read aloud shortcut: the focused chat's last finished answer, or Stop.
    pub(super) fn read_last_answer(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.focused.clone() else {
            return;
        };
        let Some(view) = self.chats.get(&id) else {
            return;
        };
        let answer = {
            let v = view.read(cx);
            let items = v.items();
            // The one still streaming is skipped.
            let streaming = v.is_busy() && matches!(items.last(), Some(ChatItem::Assistant { .. }));
            items[..items.len() - usize::from(streaming)]
                .iter()
                .rev()
                .find_map(|it| match it {
                    ChatItem::Assistant { id, text, .. } => Some((id.clone(), text.clone())),
                    _ => None,
                })
        };
        if let Some((item, text)) = answer {
            self.read_aloud(format!("{id}:{item}"), &text, cx);
        }
    }
}
