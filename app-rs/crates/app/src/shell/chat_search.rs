//! "Search in all chats" (#278): the window's side of `dialogs/chat_search.rs`. A result opens
//! its chat, from History when it was closed, with find on the match.

use gpui_kit::*;
use wraithgrid_core::types::PaneView;

use super::{Modal, Shell};
use crate::dialogs::{ChatSearch, ChatSearchEvent};

impl Shell {
    pub(super) fn open_chat_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked.is_some() {
            return;
        }
        let config = self.config().clone();
        let open: std::collections::HashMap<String, i64> = config
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .filter_map(|p| Some((p.id.clone(), self.chat_active_at(p)?)))
            .collect();
        let active_at = |id: &str| open.get(id).copied();
        let dialog = cx.new(|cx| ChatSearch::new(&config, active_at, query, window, cx));
        cx.subscribe_in(
            &dialog,
            window,
            |this, _, e: &ChatSearchEvent, window, cx| match e {
                ChatSearchEvent::Cancel => this.close_modal(window, cx),
                ChatSearchEvent::Open { pane, at } => {
                    this.open_found(pane, at.as_ref(), window, cx)
                }
            },
        )
        .detach();
        self.modal = Some(Modal::ChatSearch(dialog));
        cx.notify();
    }

    /// Shows chat `pane`, wherever it is now, at a message and the text found in it.
    fn open_found(
        &mut self,
        pane: &str,
        at: Option<&(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has = |w: &&wraithgrid_core::config::Workspace| {
            w.panes.iter().any(|p| p.id == pane) || w.history.iter().any(|h| h.pane.id == pane)
        };
        let (id, found) = (pane.to_string(), at.cloned());
        if self.over_there(pane, cx, move |s, window, cx| {
            s.open_found(&id, found.as_ref(), window, cx)
        }) {
            return self.close_modal(window, cx);
        }
        // Deleted meanwhile (from a paired browser): nothing to open.
        let Some(ws) = self.config().workspaces.iter().find(has) else {
            return self.close_modal(window, cx);
        };
        let ws = ws.id.clone();
        self.reveal_chat(&ws, pane, window, cx);
        let Some((item, text)) = at else {
            return;
        };
        let open = self.config().workspaces.iter().flat_map(|w| &w.panes);
        let Some(p) = open.into_iter().find(|p| p.id == pane).cloned() else {
            return;
        };
        if p.view != PaneView::Chat || self.as_terminal.contains(&p.id) {
            return;
        }
        let chat = self.chat(&p, window, cx);
        chat.update(cx, |c, cx| c.show_match(item, text, window, cx));
    }
}
