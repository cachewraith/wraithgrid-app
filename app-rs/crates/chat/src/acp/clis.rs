//! The CLIs that speak the Agent Client Protocol, and the few things each does its own way
//! (checked against the real binaries; see tests/acp.rs for what was recorded).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::types::ChatMode;

/// One CLI of the table.
pub struct AcpCli {
    /// As `AgentCli` names it.
    pub cli: &'static str,
    /// As its notices name it.
    pub label: &'static str,
    /// What starts it as an ACP agent on stdio.
    pub args: &'static [&'static str],
    /// See [`ChatAdapter::config_dir_var`](crate::adapter::ChatAdapter::config_dir_var).
    pub config_dir_var: Option<&'static str>,
    /// The `_meta` it reads in our capabilities, as JSON ("" for none).
    pub meta: &'static str,
    /// A turn's `usage` counts the whole process so far, not the turn.
    pub usage_adds_up: bool,
    /// Its own log lines ("Info: …", "Error: …") arrive as answer text without a message id.
    pub logs_in_text: bool,
    /// It tells a mode change as answer text: "[MODE_UPDATE] plan".
    pub modes_in_text: bool,
    /// It asks only where its config says so: the chat's mode goes in with its environment
    /// ([`ask_first`]), so changing the mode restarts it.
    pub asks_by_config: bool,
}

const PLAIN: AcpCli = AcpCli {
    cli: "",
    label: "",
    args: &[],
    config_dir_var: None,
    meta: "",
    usage_adds_up: false,
    logs_in_text: false,
    modes_in_text: false,
    asks_by_config: false,
};

pub static ACP_CLIS: [AcpCli; 4] = [
    // gemini 0.74.1.
    AcpCli {
        cli: "gemini",
        label: "Gemini CLI",
        args: &["--acp"],
        config_dir_var: Some("GEMINI_CLI_HOME"),
        modes_in_text: true,
        ..PLAIN
    },
    // copilot 1.0.129. A client that doesn't say so is taken for a script.
    AcpCli {
        cli: "copilot",
        label: "Copilot CLI",
        args: &["--acp"],
        config_dir_var: Some("COPILOT_HOME"),
        meta: r#"{"github.com/copilot":{"interactive":true}}"#,
        usage_adds_up: true,
        logs_in_text: true,
        ..PLAIN
    },
    // opencode 1.19.6 and 2.6.7.
    AcpCli {
        cli: "opencode",
        label: "opencode",
        args: &["acp"],
        asks_by_config: true,
        ..PLAIN
    },
    // cursor-agent 2026.12.23: only its handshake is recorded, the rest is read from its code.
    // With the picker flag it lists models by plain id, their effort as an option of its own.
    AcpCli {
        cli: "cursor",
        label: "Cursor Agent",
        args: &["acp"],
        config_dir_var: Some("CURSOR_CONFIG_DIR"),
        meta: r#"{"parameterizedModelPicker":true}"#,
        ..PLAIN
    },
];

/// The table's row for a CLI.
pub fn acp_cli(cli: &str) -> Option<&'static AcpCli> {
    ACP_CLIS.iter().find(|c| c.cli == cli)
}

/// The variable opencode reads more config from, after the user's and the project's files.
pub const OPENCODE_CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

/// opencode runs commands and edits without asking unless its config says "ask": what the
/// mode promises, added for this process only. "Accept edits" and "Plan" leave edits to the
/// user's own rules (and to the plan agent's, which refuses them); "Full access" adds nothing,
/// so what the user's config denies stays denied. Under "Ask before edits" a rule of theirs
/// for edits or commands can end up asked instead.
pub fn ask_first(env: &mut BTreeMap<String, String>, mode: ChatMode) {
    let what: &[&str] = match mode {
        ChatMode::BypassPermissions => return,
        ChatMode::AcceptEdits | ChatMode::Plan => &["bash"],
        _ => &["edit", "bash"],
    };
    let mut config = env
        .get(OPENCODE_CONFIG)
        .and_then(|c| serde_json::from_str::<Value>(c).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if !config["permission"].is_object() {
        // A single word ("allow") is the same as a rule for everything.
        config["permission"] = match &config["permission"] {
            Value::String(all) => json!({ "*": all }),
            _ => json!({}),
        };
    }
    for tool in what {
        config["permission"][tool] = json!({ "*": "ask" });
    }
    env.insert(OPENCODE_CONFIG.into(), config.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(before: Option<&str>, mode: ChatMode) -> Option<Value> {
        let mut env = BTreeMap::new();
        if let Some(b) = before {
            env.insert(OPENCODE_CONFIG.to_string(), b.to_string());
        }
        ask_first(&mut env, mode);
        env.get(OPENCODE_CONFIG)
            .map(|c| serde_json::from_str(c).unwrap())
    }

    #[test]
    fn opencode_asks_as_the_mode_says() {
        let ask = json!({ "*": "ask" });
        assert_eq!(
            asked(None, ChatMode::Default),
            Some(json!({ "permission": { "edit": ask, "bash": ask } }))
        );
        for mode in [ChatMode::AcceptEdits, ChatMode::Plan] {
            assert_eq!(
                asked(None, mode),
                Some(json!({ "permission": { "bash": ask } }))
            );
        }
        assert_eq!(asked(None, ChatMode::BypassPermissions), None);
    }

    #[test]
    fn a_config_already_in_the_environment_is_kept() {
        let got = asked(
            Some(r#"{"model":"a/b","permission":{"webfetch":"deny","bash":"allow"}}"#),
            ChatMode::AcceptEdits,
        );
        let want =
            json!({ "model": "a/b", "permission": { "webfetch": "deny", "bash": { "*": "ask" } } });
        assert_eq!(got, Some(want));
        let word = asked(Some(r#"{"permission":"allow"}"#), ChatMode::Plan).unwrap();
        assert_eq!(word["permission"]["*"], "allow");
        assert_eq!(word["permission"]["bash"]["*"], "ask");
    }
}
