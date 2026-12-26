//! Who drafts a commit message or a pull request's text (#275), from Settings → Git and
//! worktrees: the account and its model chosen there, else the account the chat runs as right now
//! (after a "Continue as…" that is the new one) with a small model; and a style note.

use crate::agent_cli::AgentCli;
use crate::config::{is_chat_model, Account, Config};
use crate::prefs::text;
use wraithgrid_i18n::t;

pub const ACCOUNT_PREF: &str = "draftAccount";
pub const MODEL_PREF: &str = "draftModel";
pub const STYLE_PREF: &str = "draftStyle";

#[derive(Debug, Clone, PartialEq)]
pub struct DraftWriter<'a> {
    pub account: &'a Account,
    /// None: a small one of the account's CLI.
    pub model: Option<String>,
    pub style: String,
}

/// The writer for the chat `pane_id`, or what to change in Settings. `can`: the CLIs that can
/// answer without tools. Another account is never picked by itself: a draft sends code to it.
pub fn draft_writer<'a>(
    config: &'a Config,
    pane_id: &str,
    can: impl Fn(AgentCli) -> bool,
) -> Result<DraftWriter<'a>, String> {
    let prefs = &config.settings.prefs;
    let account = match text(prefs, ACCOUNT_PREF) {
        "" => {
            let pane = config
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.id == pane_id);
            pane.and_then(|p| p.account_id.as_deref())
                .or(config.settings.default_account_id.as_deref())
                .and_then(|id| config.account(id))
                .ok_or_else(|| {
                    t!(
                        "No account to write it with. Choose one in Settings \u{2192} Git and worktrees."
                    )
                })?
        }
        id => config.account(id).ok_or_else(|| {
            t!(
                "The account chosen for drafts is gone. Choose another in Settings \u{2192} Git and worktrees."
            )
        })?,
    };
    if !can(account.cli) {
        return Err(t!("{label} can\u{2019}t write drafts: it always has its tools. Choose a Claude or Codex account in Settings \u{2192} Git and worktrees.", label = account.cli.spec().label));
    }
    // A model's name is one CLI's own, so it goes with a chosen account only: the chat's may be
    // another CLI's after a switch.
    let model = Some(text(prefs, MODEL_PREF).trim().to_string())
        .filter(|m| is_chat_model(m) && !text(prefs, ACCOUNT_PREF).is_empty());
    Ok(DraftWriter {
        account,
        model,
        style: text(prefs, STYLE_PREF).trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(prefs: serde_json::Value) -> Config {
        let account = |id: &str, cli: &str| json!({ "id": id, "name": id, "cli": cli, "configDir": format!("~/{id}"), "color": "#7c5cff", "signedIn": true });
        crate::config::parse_config(
            &json!({
                "version": 1,
                "accounts": [account("a", "claude"), account("b", "codex"), account("c", "agy")],
                "workspaces": [{
                    "id": "w", "name": "w", "layout": null,
                    "panes": [
                        { "id": "p", "accountId": "a", "cwd": "~/x", "title": "x" },
                        { "id": "sh", "accountId": null, "shell": true, "cwd": "~/x", "title": "x" }
                    ]
                }],
                "activeWorkspace": "w",
                "settings": { "defaultAccountId": "b", "prefs": prefs }
            }),
            false,
        )
        .expect("a config")
    }

    fn can(cli: AgentCli) -> bool {
        matches!(cli, AgentCli::Claude | AgentCli::Codex)
    }

    #[test]
    fn follows_the_chats_account_through_a_switch() {
        let mut c = config(json!({}));
        let w = draft_writer(&c, "p", can).unwrap();
        assert_eq!(
            (w.account.id.as_str(), w.model, w.style),
            ("a", None, String::new())
        );
        // "Continue as…" another account, of another CLI too: the next draft is its.
        c.workspaces[0].panes[0].account_id = Some("b".into());
        assert_eq!(draft_writer(&c, "p", can).unwrap().account.id, "b");
        c.workspaces[0].panes[0].account_id = Some("c".into());
        assert!(draft_writer(&c, "p", can)
            .unwrap_err()
            .contains("Claude or Codex"));
        // A terminal has no account: the default one.
        assert_eq!(draft_writer(&c, "sh", can).unwrap().account.id, "b");
    }

    #[test]
    fn the_account_chosen_in_settings_wins() {
        let c = config(
            json!({ "draftAccount": "b", "draftModel": "gpt-6-luna", "draftStyle": " short " }),
        );
        let w = draft_writer(&c, "p", can).unwrap();
        assert_eq!(w.account.id, "b");
        assert_eq!(w.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(w.style, "short");
        // Not swapped for another when it is gone.
        let gone = config(json!({ "draftAccount": "zz" }));
        assert!(draft_writer(&gone, "p", can)
            .unwrap_err()
            .contains("is gone"));
        // A model that could be read as an option is not passed on, nor one without its account.
        for prefs in [
            json!({ "draftAccount": "a", "draftModel": "--help" }),
            json!({ "draftModel": "haiku" }),
        ] {
            let c = config(prefs);
            assert_eq!(draft_writer(&c, "p", can).unwrap().model, None);
        }
    }
}
