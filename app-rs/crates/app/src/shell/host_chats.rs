//! Chats in the background host as the window counts, opens and leaves them (ADR 0006, #285).

use gpui_kit::*;
use wraithgrid_core::host::chats::Running;
use wraithgrid_i18n::t;

use super::Shell;

/// What a quit has to wait for, off the UI thread.
pub(super) type Waits = Vec<Box<dyn FnOnce() + Send>>;

/// The chats of `r` that run without a view here. `shown`: the panes with one.
fn unseen(r: &Running, shown: impl Fn(&str) -> bool) -> usize {
    (r.chats.iter())
        .filter(|c| !c.exited && !c.ending && !shown(&c.pane_id))
        .count()
}

/// A chat (`own`) and its side chat, as the close dialog names them.
fn tied_names(name: &str, (own, side): (bool, bool)) -> Vec<String> {
    let own = own.then(|| format!("“{name}”"));
    let side = side.then(|| t!("the side chat of “{name}”", name = name));
    own.into_iter().chain(side).collect()
}

/// How often a host that doesn't answer is asked for its chats at launch, and the pause between.
const ASK_TRIES: usize = 3;
const ASK_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

/// The pane id of the note about an older host: no pane's.
const OLDER_NOTE: &str = "older-host";

impl Shell {
    /// Agents that run: terminals and chats together, for the close dialog and the tray. A chat
    /// that only waits for its next message is not one.
    pub(super) fn agents_running(&self, r: &Running, cx: &App) -> usize {
        let working: usize = self
            .chats
            .values()
            .into_iter()
            .map(|c| c.read(cx).agents(cx))
            .sum();
        r.panes + working + unseen(r, |p| self.chats.contains_key(p))
    }

    /// Those of them that end when this app does, whatever the user chooses, by name.
    pub(super) fn agents_tied(&self, cx: &App) -> Vec<String> {
        let config = self.config();
        let panes = config.workspaces.iter().flat_map(|w| &w.panes);
        panes
            .filter_map(|p| {
                let tied = self.chats.get(&p.id)?.read(cx).tied_to_app(cx);
                Some(tied_names(&super::pane_label(config, p), tied))
            })
            .flatten()
            .collect()
    }

    /// At launch: the chats that went on without a window get their views, so their turns' ends,
    /// approvals and limits count as if it had never been closed. One whose pane was closed is
    /// stopped.
    pub(super) fn open_host_chats(&mut self, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let host = self.host.clone();
        let opening = self.opening_host_chats.clone();
        opening.set(true);
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let ask = host.clone();
            let running = cx.background_spawn(async move {
                for _ in 1..ASK_TRIES {
                    if let Ok(r) = ask.try_running() {
                        return r;
                    }
                    std::thread::sleep(ASK_PAUSE);
                }
                ask.running()
            });
            let running = running.await;
            // Also when the window went meanwhile: jobs wait for this.
            opening.set(false);
            let _ = this
                .finish(cx, |this, window, cx| {
                    // Nor were the scheduled runs in them cut off by the quit (#284).
                    let jobs = this.config().schedules.clone();
                    let went_on =
                        wraithgrid_schedule::runs_that_went_on(&jobs, |p| running.has_chat(p));
                    this.live_runs.write().extend(went_on);
                    if host.is_older() {
                        let title = t!("The background host is from an older version").into();
                        let how = t!("To update it, stop all agents and quit.").into();
                        this.show_toast(OLDER_NOTE, title, how, cx);
                    }
                    for c in running.chats.into_iter().filter(|c| !c.ending) {
                        let spaces = &this.config().workspaces;
                        let pane =
                            (spaces.iter().flat_map(|w| &w.panes)).find(|p| p.id == c.pane_id);
                        if let Some(pane) = pane.cloned() {
                            this.chat(&pane, window, cx);
                        } else if spaces.iter().any(|w| !w.panes.is_empty()) {
                            let host = host.clone();
                            cx.background_spawn(async move { host.chat_kill(&c.chat, true) })
                                .detach();
                        }
                    }
                })
                .await;
        })
        .detach();
    }

    /// The chats' part in quitting ([`crate::chat_view::ChatView::leave`]); run what comes back
    /// before the link to the host goes.
    pub(super) fn leave_chats(&mut self, keep: bool, cx: &mut Context<Self>) -> Waits {
        let chats: Vec<_> = self.chats.values().into_iter().collect();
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
    use super::{tied_names, unseen};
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

    #[test]
    fn what_stops_with_the_window_is_named() {
        assert!(tied_names("Docs", (false, false)).is_empty());
        assert_eq!(
            tied_names("Docs", (true, true)),
            ["“Docs”", "the side chat of “Docs”"]
        );
    }
}
