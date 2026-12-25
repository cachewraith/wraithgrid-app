//! `wraithgrid://clone` links (#252), the window's side: a link from argv, a second launch or
//! macOS's open-URL event opens New project on "A Git repository", filled in from it
//! (`wraithgrid_core::deep_link`); its question goes in the new project's first chat box. A
//! link never clones or sends anything by itself: the user presses Clone, then Send.

use gpui_kit::*;

use super::{Modal, Shell};

impl Shell {
    /// A launch carried a link: opened now when there is a window, else once there is one
    /// (`take_link`, from `attach_window`).
    pub(super) fn launched_with_link(
        &mut self,
        link: String,
        had_window: bool,
        cx: &mut Context<Self>,
    ) {
        if !had_window {
            self.notices.write().link = Some(link);
            return;
        }
        let lead = self.lead();
        cx.defer(move |cx| {
            if let Some((shell, w)) = lead.open() {
                let _ = w.update(cx, |_, window, cx| {
                    shell.update(cx, |this, cx| this.open_clone_link(&link, window, cx))
                });
            }
        });
    }

    /// The link a launch brought while there was no window, once there is one again.
    pub(super) fn take_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.notices.write().link.take();
        if let Some(link) = link {
            self.open_clone_link(&link, window, cx);
        }
    }

    /// New project, filled in from the link. A link that isn't one Wraithgrid takes (another
    /// action, a local or plain-http repository, an odd branch) only shows the window.
    fn open_clone_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        let parsed = match wraithgrid_core::deep_link::parse_clone_link(link) {
            Ok(l) => l,
            Err(e) => return eprintln!("[wraithgrid] link not taken: {e:?}"),
        };
        // A clone already running in New project carries on; the new link waits its turn.
        if let Some(Modal::NewProject(d)) = &self.modal {
            if d.read(cx).cloning() {
                return;
            }
        }
        self.open_new_project(window, cx);
        if let Some(Modal::NewProject(d)) = &self.modal {
            d.clone()
                .update(cx, |d, cx| d.fill_from_link(&parsed, window, cx));
        }
    }

    /// The link's question in the new project's first chat box, once its chat view is up
    /// (a few seconds at most; a pane that turned out a terminal gets none).
    pub(super) fn draft_first_message(
        &mut self,
        pane: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let this = self.lead().holding(&pane);
        cx.spawn(async move |_, cx| {
            for _ in 0..100 {
                let Ok(chat) = this.update(cx, |this, _| this.chats.get(&pane)) else {
                    return;
                };
                if let Some(chat) = chat {
                    this.finish(cx, |_, window, cx| {
                        chat.update(cx, |c, cx| c.put_in_box(&text, window, cx))
                    })
                    .await;
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }
}
