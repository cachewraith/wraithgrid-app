//! Everything Beekumi knows about each agent CLI, in one table (`src/shared/agent-clis.ts`),
//! so supporting a new CLI is one entry here instead of branches across the app.

use std::sync::OnceLock;

use regex::Regex;

use crate::types::str_enum;

str_enum!(
    /// The agent CLI an account's panes run.
    AgentCli {
        Claude = "claude",
        Gemini = "gemini",
        Agy = "agy",
        Codex = "codex",
        Opencode = "opencode",
        Cursor = "cursor",
        Copilot = "copilot",
        Qwen = "qwen",
    }
);

/// Where an account's sign-in lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignIn {
    /// In the config dir, so every account signs in on its own (checked for this CLI).
    Dir,
    /// The config dir moves the CLI's files, but its sign-in may be in the system keyring.
    DirUnchecked,
    /// No per-account dir at all; every account of this CLI uses the same login.
    Shared,
}

/// How a pasted image file is typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagePaste {
    Path,
    AtPath,
}

pub struct AgentCliSpec {
    pub label: &'static str,
    /// Short provider name for the account picker and cross-CLI handoffs.
    pub provider_label: &'static str,
    /// The command it is found by on PATH.
    pub bin: &'static str,
    /// The variable that points it at an account's config dir, or None when it has none.
    pub config_dir_var: Option<&'static str>,
    pub sign_in: SignIn,
    pub image_paste: ImagePaste,
    /// Bytes Shift+Enter sends for "new line", or None to leave the key alone.
    pub new_line: Option<&'static str>,
    /// Args that continue the folder's last conversation, or None when the CLI has none.
    pub resume_args: Option<&'static [&'static str]>,
    /// Output that means "waiting for the user to approve something" (case-insensitive).
    pub approval: &'static str,
    /// Has a chat-view adapter; without one its panes are terminals only.
    pub chat: bool,
    /// Its chats report plan limits; chats without them report tokens only.
    pub reports_limits: bool,
    /// Accounts screen hint shown when adding an account.
    pub note: &'static str,
    /// The vendor's own install command on macOS and Linux, and on Windows (PowerShell);
    /// "" when they document none. Shown and copied, never run.
    pub install_unix: &'static str,
    pub install_windows: &'static str,
    /// The vendor's install page (https).
    pub install_page: &'static str,
}

// claude's prompts; the others are what their docs and screenshots show, until fixtures from
// real output replace them.
const CLAUDE_APPROVAL: &str =
    r"Do you want to (?:proceed|make this edit|create|allow|run)[^\n]{0,160}\?";
const GEMINI_APPROVAL: &str = r"(?:Allow execution|Apply this change|Do you want to proceed|Allow (?:once|always))[^\n]{0,160}\?";
const CODEX_APPROVAL: &str = r"(?:Would you like to (?:run|make|apply)|Allow command|Approve)[^\n]{0,160}\?|\[y/N\]|Yes, proceed";
// qwen 0.30.6's dialogs; the spinner line is under every one of them, questions included.
const QWEN_APPROVAL: &str = r"Waiting for user confirmation|Yes, allow once|Apply this change\?|Allow execution of[^\n]{0,160}\?";
const GENERIC_APPROVAL: &str = r"(?:Do you want to (?:proceed|run|allow|apply)|Allow (?:this|command|execution)|Run this command)[^\n]{0,160}\?|\[y/N\]";

static CLAUDE: AgentCliSpec = AgentCliSpec {
    provider_label: "Claude",
    label: "Claude Code",
    bin: "claude",
    config_dir_var: Some("CLAUDE_CONFIG_DIR"),
    sign_in: SignIn::Dir,
    image_paste: ImagePaste::Path,
    // claude's only "new line" key is ESC CR (what /terminal-setup configures elsewhere).
    new_line: Some("\x1b\r"),
    resume_args: Some(&["--continue"]),
    approval: CLAUDE_APPROVAL,
    chat: true,
    reports_limits: true,
    note: "After saving, use Login to open a pane running claude under this account and run /login there.",
    install_unix: "curl -fsSL https://claude.ai/install.sh | bash",
    install_windows: "irm https://claude.ai/install.ps1 | iex",
    install_page: "https://code.claude.com/docs/en/setup",
};

static GEMINI: AgentCliSpec = AgentCliSpec {
    provider_label: "Gemini",
    label: "Gemini CLI",
    bin: "gemini",
    config_dir_var: Some("GEMINI_CLI_HOME"),
    sign_in: SignIn::Dir,
    image_paste: ImagePaste::AtPath,
    new_line: None,
    resume_args: Some(&["--resume", "latest"]),
    approval: GEMINI_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run gemini with GEMINI_CLI_HOME set to this config dir; it asks you to sign in on first launch.",
    install_unix: "npm install -g @google/gemini-cli",
    install_windows: "npm install -g @google/gemini-cli",
    install_page: "https://github.com/google-gemini/gemini-cli",
};

static AGY: AgentCliSpec = AgentCliSpec {
    provider_label: "Antigravity",
    label: "Antigravity CLI",
    bin: "agy",
    config_dir_var: None,
    sign_in: SignIn::Shared,
    image_paste: ImagePaste::AtPath,
    new_line: None,
    resume_args: Some(&["--continue"]),
    approval: GEMINI_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run agy. It keeps its sign-in in the system keyring, so every Antigravity account on this machine uses the same Google login; it asks on first launch.",
    install_unix: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
    install_windows: "irm https://antigravity.google/cli/install.ps1 | iex",
    install_page: "https://antigravity.google/docs/getting-started/?tab=cli",
};

static CODEX: AgentCliSpec = AgentCliSpec {
    provider_label: "Codex",
    label: "Codex CLI",
    bin: "codex",
    config_dir_var: Some("CODEX_HOME"),
    sign_in: SignIn::DirUnchecked,
    image_paste: ImagePaste::Path,
    new_line: None,
    resume_args: Some(&["resume", "--last"]),
    approval: CODEX_APPROVAL,
    chat: true,
    reports_limits: true,
    note: "Panes run codex with CODEX_HOME set to this config dir. Its sign-in stays separate per account only while codex stores credentials in a file (cli_auth_credentials_store = \"file\"); with the keyring, accounts share one login.",
    install_unix: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
    install_windows: "powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\"",
    install_page: "https://github.com/openai/codex",
};

static OPENCODE: AgentCliSpec = AgentCliSpec {
    provider_label: "OpenCode",
    label: "opencode",
    bin: "opencode",
    // OPENCODE_CONFIG_DIR adds agents and commands but not auth.json, which lives in the
    // XDG data dir; moving that would move every tool the agent runs too.
    config_dir_var: None,
    sign_in: SignIn::Shared,
    image_paste: ImagePaste::AtPath,
    new_line: None,
    resume_args: Some(&["--continue"]),
    approval: GENERIC_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run opencode. It keeps provider keys in one place for your user (~/.local/share/opencode), so every opencode account on this machine shares them.",
    install_unix: "curl -fsSL https://opencode.ai/v2/install | bash",
    install_windows: "npm install -g @opencode/cli",
    install_page: "https://opencode.ai/docs/",
};

static CURSOR: AgentCliSpec = AgentCliSpec {
    provider_label: "Cursor",
    label: "Cursor Agent",
    bin: "cursor-agent",
    config_dir_var: Some("CURSOR_CONFIG_DIR"),
    sign_in: SignIn::DirUnchecked,
    image_paste: ImagePaste::AtPath,
    new_line: None,
    resume_args: Some(&["--continue"]),
    approval: GENERIC_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run cursor-agent with CURSOR_CONFIG_DIR set to this config dir. Cursor does not document where it keeps the sign-in, so accounts may share one login; run cursor-agent login in a pane to check.",
    install_unix: "curl https://cursor.com/install -fsS | bash",
    install_windows: "irm 'https://cursor.com/install?win32=true' | iex",
    install_page: "https://cursor.com/cli",
};

static COPILOT: AgentCliSpec = AgentCliSpec {
    provider_label: "Copilot",
    label: "Copilot CLI",
    bin: "copilot",
    config_dir_var: Some("COPILOT_HOME"),
    sign_in: SignIn::DirUnchecked,
    image_paste: ImagePaste::AtPath,
    new_line: None,
    resume_args: Some(&["--continue"]),
    approval: GENERIC_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run copilot with COPILOT_HOME set to this config dir. Copilot may keep its GitHub token in the system keychain, so accounts may share one login; use /login in a pane to check.",
    install_unix: "curl -fsSL https://gh.io/copilot-install | bash",
    install_windows: "winget install GitHub.Copilot",
    install_page: "https://github.com/github/copilot-cli",
};

static QWEN: AgentCliSpec = AgentCliSpec {
    provider_label: "Qwen",
    label: "Qwen Code",
    bin: "qwen",
    // Moves all of ~/.qwen, the sign-in included (checked, 0.30.6).
    config_dir_var: Some("QWEN_HOME"),
    sign_in: SignIn::Dir,
    image_paste: ImagePaste::AtPath,
    new_line: Some("\x1b\r"),
    resume_args: Some(&["--continue"]),
    approval: QWEN_APPROVAL,
    chat: true,
    reports_limits: false,
    note: "Panes run qwen with QWEN_HOME set to this config dir; sign in there with /auth. API keys in your environment, ~/.env or ~/.qwen/.env still apply to every account.",
    install_unix: "curl -fsSL https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.sh | bash",
    install_windows: "irm https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.ps1 | iex",
    install_page: "https://github.com/QwenLM/qwen-code",
};

impl AgentCli {
    pub fn spec(self) -> &'static AgentCliSpec {
        match self {
            AgentCli::Claude => &CLAUDE,
            AgentCli::Gemini => &GEMINI,
            AgentCli::Agy => &AGY,
            AgentCli::Codex => &CODEX,
            AgentCli::Opencode => &OPENCODE,
            AgentCli::Cursor => &CURSOR,
            AgentCli::Copilot => &COPILOT,
            AgentCli::Qwen => &QWEN,
        }
    }

    /// The approval pattern, compiled once (case-insensitive like the TS `/i`).
    pub fn approval_regex(self) -> &'static Regex {
        static CACHE: OnceLock<Vec<Regex>> = OnceLock::new();
        let all = CACHE.get_or_init(|| {
            AgentCli::ALL
                .iter()
                .map(|c| Regex::new(&format!("(?i){}", c.spec().approval)).expect("approval regex"))
                .collect()
        });
        &all[AgentCli::ALL.iter().position(|c| *c == self).unwrap()]
    }

    /// CLIs whose Login opens the sign-in dialog; the rest sign in in a terminal.
    pub fn dialog_login(self) -> bool {
        matches!(self, AgentCli::Claude | AgentCli::Codex)
    }

    /// CLIs whose chats can carry on as another account of the same CLI (#29, #60).
    pub fn can_continue_as(self) -> bool {
        matches!(self, AgentCli::Claude | AgentCli::Codex)
    }
}

/// Every config-dir variable any CLI reads; an agent pane gets only its own one.
pub fn config_dir_vars() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for cli in AgentCli::ALL {
        if let Some(var) = cli.spec().config_dir_var {
            if !out.contains(&var) {
                out.push(var);
            }
        }
    }
    out
}

/// Prepends the CLI's resume args to a pane's args, unless the pane already resumes.
pub fn with_resume_args(cli: AgentCli, args: &[String]) -> Vec<String> {
    let Some(resume) = cli.spec().resume_args else {
        return args.to_vec();
    };
    // A pane started with its own resume/continue flag or subcommand is left as it is.
    let resumes = ["-c", "-r", "--continue", "--resume", "resume"];
    if args.iter().any(|a| resumes.contains(&a.as_str())) {
        return args.to_vec();
    }
    resume
        .iter()
        .map(|s| s.to_string())
        .chain(args.iter().cloned())
        .collect()
}

/// Whether args say themselves which conversation runs, or run something else (a subcommand,
/// a prompt): no session id is put beside them.
pub fn picks_session(args: &[String]) -> bool {
    let own = [
        "-c",
        "-r",
        "-p",
        "--print",
        "--continue",
        "--resume",
        "--session-id",
        "--fork-session",
        "--from-pr",
        "--teleport",
    ];
    args.first().is_some_and(|a| !a.starts_with('-'))
        || args
            .iter()
            .any(|a| a == "resume" || own.contains(&a.split('=').next().unwrap_or(a)))
}

/// A pane's args with its own conversation `id`: carried on when it is `saved`, else begun under
/// that id (claude). None when the CLI can't, or the args pick a conversation themselves.
pub fn with_session_args(
    cli: AgentCli,
    args: &[String],
    id: &str,
    saved: bool,
) -> Option<Vec<String>> {
    if picks_session(args) {
        return None;
    }
    let flag = match (cli, saved) {
        (AgentCli::Claude, true) => "--resume",
        (AgentCli::Claude, false) => "--session-id",
        (AgentCli::Codex, true) => "resume",
        _ => return None,
    };
    Some(
        [flag, id]
            .iter()
            .map(|s| s.to_string())
            .chain(args.iter().cloned())
            .collect(),
    )
}

/// Codex falls back to the project's CLAUDE.md when there is no AGENTS.md
/// (`project_doc_fallback_filenames`). A global `-c` override, so it goes before any
/// subcommand and after `with_resume_args`, which reads a leading `-c` as claude's continue.
pub fn with_project_doc_args(cli: AgentCli, args: &[String]) -> Vec<String> {
    if cli != AgentCli::Codex {
        return args.to_vec();
    }
    ["-c", "project_doc_fallback_filenames=[\"CLAUDE.md\"]"]
        .iter()
        .map(|s| s.to_string())
        .chain(args.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_pane_carries_on_its_own_conversation() {
        let with = |cli, args: &[&str], saved| with_session_args(cli, &s(args), "id1", saved);
        assert_eq!(
            with(AgentCli::Claude, &["--model", "x"], true),
            Some(s(&["--resume", "id1", "--model", "x"]))
        );
        assert_eq!(
            with(AgentCli::Claude, &[], false),
            Some(s(&["--session-id", "id1"]))
        );
        assert_eq!(
            with(AgentCli::Codex, &["--search"], true),
            Some(s(&["resume", "id1", "--search"]))
        );
        assert_eq!(with(AgentCli::Codex, &[], false), None);
        assert_eq!(with(AgentCli::Gemini, &[], true), None);
        for own in [
            &["-c"][..],
            &["--resume=abc"],
            &["mcp", "list"],
            &["-r", "x"],
        ] {
            assert_eq!(with(AgentCli::Claude, own, true), None, "{own:?}");
        }
    }

    #[test]
    fn resume_args() {
        assert_eq!(
            with_resume_args(AgentCli::Claude, &s(&["--model", "x"])),
            s(&["--continue", "--model", "x"])
        );
        assert_eq!(with_resume_args(AgentCli::Claude, &s(&["-r"])), s(&["-r"]));
        assert_eq!(
            with_resume_args(AgentCli::Codex, &[]),
            s(&["resume", "--last"])
        );
        assert_eq!(
            with_resume_args(AgentCli::Gemini, &[]),
            s(&["--resume", "latest"])
        );
    }

    #[test]
    fn project_doc_only_for_codex() {
        assert_eq!(
            with_project_doc_args(AgentCli::Claude, &s(&["a"])),
            s(&["a"])
        );
        assert_eq!(with_project_doc_args(AgentCli::Codex, &s(&["a"]))[0], "-c");
    }

    #[test]
    fn approvals() {
        assert!(AgentCli::Claude
            .approval_regex()
            .is_match("Do you want to proceed with this?"));
        assert!(AgentCli::Codex.approval_regex().is_match("continue? [y/N]"));
        assert!(!AgentCli::Claude.approval_regex().is_match("hello"));
        // Lines of qwen 0.30.6's own dialogs, and its idle footer.
        let qwen = AgentCli::Qwen.approval_regex();
        for line in [
            "Allow execution of: 'touch'?",
            "Apply this change?",
            "⠏ Waiting for user confirmation...",
        ] {
            assert!(qwen.is_match(line), "{line}");
        }
        assert!(!qwen.is_match("⏸ Ask permissions (shift + tab to cycle)"));
    }

    #[test]
    fn config_dir_vars_are_unique() {
        let vars = config_dir_vars();
        assert!(vars.contains(&"CLAUDE_CONFIG_DIR") && vars.contains(&"CODEX_HOME"));
        assert!(vars.contains(&"QWEN_HOME"));
        assert_eq!(vars.len(), 6);
    }
}
