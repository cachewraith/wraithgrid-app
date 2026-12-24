//! Text handed to a chat from another part of the window (#272–#276, #279): the comments on a
//! diff, a failed check's log, an issue. It lands in the chat's message box or as a chip over it
//! and is never sent by itself: the user adds to it and presses Send. One place decides which
//! chat gets it, so every panel behaves the same.

#![allow(dead_code)] // until every lane that calls it is merged

use std::path::Path;

use gpui_kit::*;
use wraithgrid_core::config::Pane;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::types::PaneView;

use super::first::same_folder;
use super::Shell;

/// How the text shows in the chat, unsent either way.
#[derive(Clone, Debug, PartialEq)]
pub enum HandAs {
    /// In the message box, after what the user already typed there.
    Text,
    /// A removable chip with this label over the box; its text goes out after the message.
    Chip(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct HandOver {
    /// The folder the text is about: its chats are the ones that can take it.
    pub folder: String,
    /// A chat the user chose (`Shell::chats_in_folder`); None: the focused chat there, else the
    /// newest one, else a new one.
    pub pane: Option<String>,
    pub text: String,
    pub how: HandAs,
}

/// `text` after what is in the box already: a blank line between, nothing lost.
pub(crate) fn joined(typed: &str, text: &str) -> String {
    match typed.trim_end() {
        "" => text.to_string(),
        typed => format!("{typed}\n\n{text}"),
    }
}

impl Shell {
    /// The chats open on `folder`, oldest first, in every project: id and title.
    pub(crate) fn chats_in_folder(&self, folder: &str) -> Vec<(String, String)> {
        let home = home_dir();
        let dir = resolve_user_path(folder, &home);
        self.config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|p| self.is_chat_on(p, &dir, &home))
            .map(|p| (p.id.clone(), p.title.clone()))
            .collect()
    }

    fn is_chat_on(&self, p: &Pane, dir: &Path, home: &Path) -> bool {
        p.view == PaneView::Chat
            && !self.as_terminal.contains(&p.id)
            && same_folder(&resolve_user_path(&p.cwd, home), dir)
    }

    /// Puts the text in a chat, unsent, and shows that chat: its pane id, or an error to show.
    pub(crate) fn hand_over(
        &mut self,
        h: &HandOver,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let there = self.chats_in_folder(&h.folder);
        let has = |id: &String| there.iter().any(|(p, _)| p == id);
        let id = match &h.pane {
            Some(id) if has(id) => id.clone(),
            Some(_) => return Err("That chat is closed.".into()),
            None => match self.focused.clone().filter(|f| has(f)) {
                Some(f) => f,
                None => match there.last() {
                    Some((id, _)) => id.clone(),
                    None => self.new_chat_on(&h.folder, cx)?,
                },
            },
        };
        let config = self.config();
        let Some((ws, pane)) = config.workspaces.iter().find_map(|w| {
            let p = w.panes.iter().find(|p| p.id == id)?;
            Some((w.id.clone(), p.clone()))
        }) else {
            return Err("That chat is closed.".into());
        };
        // The chat is open in another window: it takes the text there.
        if let Some((shell, w)) = self.elsewhere(&id).and_then(|w| self.window_named(&w)) {
            let h = HandOver {
                pane: Some(id),
                ..h.clone()
            };
            let done = w.update(cx, |_, window, cx| {
                window.activate_window();
                shell.update(cx, |s, cx| s.hand_over(&h, window, cx))
            });
            return done.unwrap_or_else(|_| Err("That chat is closed.".into()));
        }
        if config.active_workspace != ws {
            self.update(cx, |c| c.active_workspace = ws);
        }
        let chat = self.chat(&pane, window, cx);
        chat.update(cx, |v, cx| match &h.how {
            HandAs::Text => v.append_to_box(&h.text, window, cx),
            HandAs::Chip(label) => v.add_note(label.clone(), &h.text, window, cx),
        });
        self.focused = Some(id.clone());
        cx.notify();
        Ok(id)
    }

    /// A new chat on `folder`, in the project shown, with that project's account.
    fn new_chat_on(&mut self, folder: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let c = self.config();
        let ws = c.active();
        let usable = |id: &str| {
            c.account(id)
                .filter(|a| c.opens_chat(a.cli) && a.signed_in)
                .map(|a| a.id.clone())
        };
        let account = ws
            .account_id
            .as_deref()
            .and_then(usable)
            .or_else(|| c.settings.default_account_id.as_deref().and_then(usable))
            .or_else(|| c.accounts.iter().find_map(|a| usable(&a.id)));
        let (Some(account), None) = (account, &ws.machine_id) else {
            return Err("Add an account to chat with first.".into());
        };
        let ws = ws.id.clone();
        Ok(self.add_pane(
            Some(ws),
            Some(account),
            folder.to_string(),
            vec![],
            false,
            true,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::joined;

    #[test]
    fn text_goes_after_what_was_typed() {
        assert_eq!(joined("", "b"), "b");
        assert_eq!(joined(" \n", "b"), "b");
        assert_eq!(joined("a\n", "b"), "a\n\nb");
    }
}
