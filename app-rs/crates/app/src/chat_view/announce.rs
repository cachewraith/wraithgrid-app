//! Settings → "Screen readers hear" (`announce`, #240; 2.16 `ChatAnnouncer`): a live region per
//! chat. Only changes after the view opened are said (`wraithgrid_chat::announce::heard`);
//! nothing is drawn.

use gpui_kit::*;
use wraithgrid_chat::announce::{heard, Announce, ChatState, Since};

use super::ChatView;

#[derive(Default)]
pub(super) struct Announcer {
    /// The state and place of the last look; None before the first frame.
    last: Option<(ChatState, Since)>,
    said: SharedString,
}

impl ChatView {
    /// Before the frame: what changed since the last look, in words.
    pub(super) fn sync_announce(&mut self) {
        let state = ChatState {
            busy: self.thread.busy,
            asking: self.thread.busy && self.thread.pending_approval().is_some(),
        };
        let items = &self.thread.items;
        let Some((was, since)) = &self.ann.last else {
            self.ann.last = Some((state, Since::now(items)));
            return;
        };
        let current = items
            .last()
            .is_none_or(|i| *since == Since::After(i.id().to_string()));
        if *was == state && current {
            return;
        }
        let mode = Announce::parse(&super::prefs::get().announce);
        let cwd = self.setup.cwd.to_string_lossy();
        let home = wraithgrid_core::paths::home_dir();
        let (say, since) = heard(
            *was,
            state,
            items,
            since,
            mode,
            &cwd,
            &home.to_string_lossy(),
            &crate::reader::speakable_text,
        );
        self.ann.last = Some((state, since));
        if !say.is_empty() {
            self.ann.said = say.join(". ").into();
        }
    }

    /// The live region (`.sr-only[aria-live=polite]`).
    pub(super) fn announcer(&self) -> AnyElement {
        crate::a11y::live_region(
            SharedString::from(format!("say-{}", self.pane_id)),
            Role::Status,
            self.ann.said.clone(),
        )
        .into_any_element()
    }
}
