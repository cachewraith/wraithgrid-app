//! The window's part of the Files tab (#277): a file named in a chat opens there, and a file of
//! the tree goes into a chat's message box as a mention.

use std::path::Path;

use gpui_kit::*;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_files::link::Target;

use super::hand_over::HandOver;
use super::Shell;

impl Shell {
    /// A path clicked in a chat: the Files tab on the chat's folder, at that file and line.
    /// `near`: text to go to when no line is known (what an edit wrote).
    pub(super) fn open_chat_file(
        &mut self,
        pane_id: &str,
        target: &Target,
        near: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, pane)) = self.pane_by_id(pane_id) else {
            return;
        };
        let cwd = resolve_user_path(&pane.cwd, &home_dir());
        let away = self.machine_of_pane(pane_id).is_some();
        let Some(panel) = self.show_changes(pane_id, window, cx) else {
            return;
        };
        // The path is on the chat's machine: the tab says it can't show it.
        if !away {
            crate::files_view::for_folder(&cwd, window, cx)
                .update(cx, |v, cx| v.open_target(target, near, window, cx));
        }
        panel.update(cx, |p, cx| p.show_files(cx));
        cx.notify();
    }

    /// The keys go to the Files tab: Ctrl+F finds in the file and Ctrl+S saves it, not the
    /// chat's Find and stash.
    pub(super) fn files_have_focus(&self, window: &Window, cx: &App) -> bool {
        let tab = |id: &String| self.file_tabs.get(id);
        self.changes
            .as_ref()
            .is_some_and(|p| p.read(cx).files_have_focus(window, cx))
            || (self.focused.as_ref().and_then(tab))
                .is_some_and(|v| v.read(cx).has_focus(window, cx))
    }

    /// Mentions a file in the message box of the chat on `folder`.
    pub(crate) fn mention_file(
        &mut self,
        folder: &str,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let what = HandOver {
            folder: folder.to_string(),
            pane: None,
            text: crate::chat_view::mention_of(Path::new(folder), path),
        };
        self.hand_over(&what, window, cx).map(|_| ())
    }

    /// `WRAITHGRID_OPEN=files` or `files:src/a.rs:12` (debugging aid): the tab, at a file.
    pub(super) fn open_files_from_env(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_changes(window, cx);
        if let Some(panel) = self.changes.clone() {
            panel.update(cx, |p, cx| p.show_files(cx));
        }
        let target = what
            .strip_prefix("files:")
            .and_then(wraithgrid_files::link::target);
        if let (Some(t), Some(pane)) = (target, self.changes_pane(cx)) {
            self.open_chat_file(&pane.id, &t, None, window, cx);
        }
    }
}
