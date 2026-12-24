//! Chats in the background host as the window counts, opens and leaves them (ADR 0006, #285).

use gpui_kit::*;
use wraithgrid_core::host::chats::Running;

use super::Shell;

/// What a quit has to wait for, off the UI thread.
pub(super) type Waits = Vec<Box<dyn FnOnce() + Send>>;

/// The chats of `r` that run without a view here. `shown`: the panes with one.
fn unseen(r: &Running, shown: impl Fn(&str) -> bool) -> usize {
    (r.chats.iter())
        .filter(|c| !c.exited && !c.ending && !shown(&c.pane_id))
        .count()
}

impl Shell {
    /// Agents that run: terminals and chats together, for the close dialog and the tray. A chat
    /// that only waits for its next message is not one.
    pub(super) fn agents_running(&self, r: &Running, cx: &App) -> usize {
        let working: usize = self.chats.values().map(|c| c.read(cx).agents(cx)).sum();
        r.panes + working + unseen(r, |p| self.chats.contains_key(p))
    }

    /// Those of them that end when this app does, whatever the user chooses.
    pub(super) fn agents_tied(&self, cx: &App) -> usize {
        self.chats
            .values()
            .map(|c| c.read(cx).tied_to_app(cx))
            .sum()
    }

    /// At launch: the chats that went on without a window get their views, so their turns' ends,
    /// approvals and limits count as if it had never been closed. One whose pane was closed is
    /// stopped.
    pub(super) fn open_host_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let host = self.host.clone();
        cx.spawn_in(window, async move |this, cx| {
            let ask = host.clone();
            let running = cx.background_spawn(async move { ask.running() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                for c in running.chats.into_iter().filter(|c| !c.ending) {
                    let spaces = &this.config().workspaces;
                    let pane = (spaces.iter().flat_map(|w| &w.panes)).find(|p| p.id == c.pane_id);
                    if let Some(pane) = pane.cloned() {
                        this.chat(&pane, window, cx);
                    } else if spaces.iter().any(|w| !w.panes.is_empty()) {
                        let host = host.clone();
                        cx.background_spawn(async move { host.chat_kill(&c.chat, true) })
                            .detach();
                    }
                }
            });
        })
        .detach();
    }

    /// The chats' part in quitting ([`crate::chat_view::ChatView::leave`]); run what comes back
    /// before the link to the host goes.
    pub(super) fn leave_chats(&mut self, keep: bool, cx: &mut Context<Self>) -> Waits {
        let chats: Vec<_> = self.chats.values().cloned().collect();
        let mut waits: Waits = chats
            .iter()
            .flat_map(|c| c.update(cx, |c, cx| c.leave(keep, cx)))
            .collect();
        // Those closed just before may still be ending.
        waits.extend(wraithgrid_chat::ChatSession::ending_for_quit());
        waits
    }
}

#[cfg(test)]
mod tests {
    use super::unseen;
    use wraithgrid_core::host::chats::{ChatSummary, Running};

    #[test]
    fn a_chat_is_counted_once_by_its_view_or_by_the_host() {
        let chat = |pane: &str, exited, ending| ChatSummary {
            chat: format!("{pane}-1"),
            pane_id: pane.into(),
            exited,
            ending,
        };
        let r = Running {
            panes: 2,
            chats: vec![
                chat("shown", false, false),
                chat("alone", false, false),
                chat("over", true, false),
                chat("stopping", false, true),
            ],
        };
        assert_eq!(unseen(&r, |p| p == "shown"), 1);
    }
}
