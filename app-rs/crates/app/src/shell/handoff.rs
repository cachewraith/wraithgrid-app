//! A chat continued in another CLI (#78, `chatSwitchAccount` across CLIs): the conversation
//! can't move between CLIs, so its visible text goes as the first message of a new chat in the
//! same place; the old chat is kept in the project's History. A CLI without a chat view gets a
//! terminal with that account instead.

use gpui_kit::*;
use wraithgrid_chat::compose::build_handoff;
use wraithgrid_chat::ItemLevel;
use wraithgrid_core::config::{ArchivedChat, Pane};
use wraithgrid_core::ids::new_id;
use wraithgrid_core::types::{PaneView, HISTORY_MAX};
use wraithgrid_i18n::t;

use super::Shell;

/// The chat's pane under another CLI: a new conversation; its folder, title, place in the
/// sidebar and linked issue (#276) stay.
fn continued(pane: &Pane, id: String, to_account: &str) -> Pane {
    Pane {
        id,
        account_id: Some(to_account.to_string()),
        args: vec![],
        view: PaneView::Chat,
        resume: false,
        has_conversation: true,
        chat_session_id: None,
        model: None,
        effort: None,
        chat_mode: None,
        // The search over all chats shows the two as one (#278).
        extra: wraithgrid_core::chat_list::continues(pane),
        ..pane.clone()
    }
}

impl Shell {
    pub(super) fn continue_in_cli(
        &mut self,
        pane_id: &str,
        to_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = self.config().clone();
        let Some((ws_id, pane)) = c.workspaces.iter().find_map(|w| {
            w.panes
                .iter()
                .find(|p| p.id == pane_id)
                .map(|p| (w.id.clone(), p.clone()))
        }) else {
            return;
        };
        let from = pane.account_id.as_deref().and_then(|id| c.account(id));
        let (Some(from), Some(to)) = (from, c.account(to_id)) else {
            return self.chat_notice(pane_id, t!("That account is gone."), cx);
        };
        if !to.signed_in {
            return self.chat_notice(
                pane_id,
                &t!("{name} is not signed in yet.", name = to.name),
                cx,
            );
        }
        let chat = self.chats.get(pane_id);
        if chat.as_ref().is_some_and(|v| v.read(cx).is_busy()) {
            return self.chat_notice(
                pane_id,
                t!("Wait for the answer to finish, or stop it first."),
                cx,
            );
        }
        // No chat view in that CLI: a terminal with the account, beside the chat.
        if !to.cli.spec().chat {
            self.add_pane(
                Some(ws_id),
                Some(to.id.clone()),
                pane.cwd.clone(),
                vec![],
                false,
                false,
                cx,
            );
            return;
        }
        let items = chat
            .as_ref()
            .map(|v| v.read(cx).items().to_vec())
            .unwrap_or_default();
        let (text, messages) = build_handoff(
            &items,
            from.cli.spec().provider_label,
            &from.name,
            20_000,
            60,
        );
        let id = new_id("p");
        let mut next = continued(&pane, id.clone(), &to.id);
        // The old chat keeps its saved view and session under its own id, in History.
        if let Some(v) = self.chats.remove(pane_id) {
            v.update(cx, |v, _| {
                v.save();
                v.stop_session();
            });
        }
        let now = wraithgrid_usage::now_ms();
        let mut old = pane.clone();
        // `wraithgrid` commands go on naming the chat by the id it had (#283).
        wraithgrid_core::chats::carry_id(&mut old, &mut next);
        let fresh = next.clone();
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws_id) {
                if let Some(p) = w.panes.iter_mut().find(|p| p.id == old.id) {
                    *p = fresh.clone();
                }
                w.history.insert(
                    0,
                    ArchivedChat {
                        pane: old.clone(),
                        closed_at: now,
                    },
                );
                w.history.truncate(HISTORY_MAX);
            }
            // In whichever window it is: this one may only be passing on an answer (a bot).
            wraithgrid_core::windows::replace_pane(c, &ws_id, &old.id, &fresh.id);
            wraithgrid_core::chats::claim_id(c, &fresh.id);
        });
        if self.focused.as_deref() == Some(pane_id) {
            self.focused = Some(id.clone());
        }
        if self.zoomed.as_deref() == Some(pane_id) {
            self.zoomed = Some(id.clone());
        }
        let divider = t!(
            "continued in {provider_label} as {name} · {chrono_like_time}",
            provider_label = to.cli.spec().provider_label,
            name = to.name,
            chrono_like_time = super::chrono_like_time()
        );
        let (from_cli, to_cli) = (from.cli.as_str(), to.cli.as_str());
        let view = self.chat(&next, window, cx);
        view.update(cx, |v, cx| {
            v.start_handoff(&text, messages, from_cli, to_cli, &divider, cx)
        });
        cx.notify();
    }

    fn chat_notice(&mut self, pane_id: &str, text: &str, cx: &mut Context<Self>) {
        if let Some(v) = self.chats.get(pane_id) {
            v.update(cx, |v, cx| v.add_notice(ItemLevel::Error, text, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::continued;
    use serde_json::json;

    #[test]
    fn a_chat_in_another_cli_keeps_its_linked_issue() {
        let task = json!({ "source": "linear", "key": "ENG-12", "title": "Fix login", "url": "https://linear.app/acme/issue/ENG-12" });
        let config = json!({
            "version": 1,
            "accounts": [],
            "workspaces": [{ "id": "w", "name": "p", "layout": null, "panes": [{
                "id": "p1", "accountId": null, "cwd": "~/x", "view": "chat", "title": "Fix login",
                "chatSessionId": "0b7f1a52-0000-4000-8000-000000000000", "model": "opus", "task": task,
            }] }],
            "activeWorkspace": "w",
        });
        let c = wraithgrid_core::config::parse_config(&config, false).unwrap();
        let old = &c.workspaces[0].panes[0];
        let next = continued(old, "p2".into(), "codex-1");
        assert_eq!(serde_json::to_value(&next).unwrap()["task"], task);
        assert_eq!(
            (next.cwd.as_str(), next.title.as_str()),
            ("~/x", "Fix login")
        );
        assert_eq!(next.account_id.as_deref(), Some("codex-1"));
        assert_eq!((next.chat_session_id, next.model), (None, None));
    }
}
