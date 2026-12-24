//! How a CLI hears about `wraithgrid mcp` (#281): by arguments of the process Wraithgrid
//! starts, so nothing is written into an account's folder and a chat continued under another
//! account or CLI gets it again at its own start. Checked on the installed CLIs: claude 2.1.355
//! and qwen 0.30.6 take a file (`--mcp-config`; the `=` form, since claude's is a list that
//! would swallow the next word), codex 0.164.0 takes `-c mcp_servers…` overrides. agy, gemini
//! and the rest keep MCP servers only in files of their own: they have `wraithgrid preview`.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{KEY_VAR, PANE_VAR};
use crate::agent_cli::AgentCli;

/// The server's name in the CLIs (claude shows `mcp__wraithgrid__preview_click`).
const NAME: &str = "wraithgrid";
const FILE: &str = "agent-tools-mcp.json";
/// Longer than the host waits for the window, so its answer arrives.
const TIMEOUT_S: u32 = 130;
/// What the server reads: codex hands its MCP servers only the variables it is told to.
const VARS: &[&str] = &[
    PANE_VAR,
    KEY_VAR,
    "WRAITHGRID_USER_DATA_DIR",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
    "APPDATA",
    "USERNAME",
];

/// The command to start again as `… mcp`: the AppImage itself rather than its mount, which goes
/// away with the app, and never the name Linux gives a binary replaced by an update.
pub fn server_exe(exe: &Path, appimage: Option<&str>) -> PathBuf {
    if let Some(a) = appimage.filter(|a| !a.is_empty()) {
        return a.into();
    }
    let s = exe.to_string_lossy();
    match s.strip_suffix(" (deleted)") {
        Some(real) => real.into(),
        None => exe.into(),
    }
}

/// The file `--mcp-config` names, written when it isn't there as it should be. It holds no
/// secret: the pane's key goes to the server through the environment it inherits.
pub fn config_file(user_data: &Path, exe: &Path) -> std::io::Result<PathBuf> {
    let file = user_data.join(FILE);
    let text = json!({ "mcpServers": { NAME: {
        "type": "stdio",
        "command": exe.to_string_lossy(),
        "args": ["mcp"],
    } } })
    .to_string();
    if std::fs::read_to_string(&file).ok().as_deref() != Some(&text) {
        crate::store::write_file_atomic(&file, &text)?;
    }
    Ok(file)
}

/// The arguments that give this process of `cli` the server; none for a CLI that can't.
pub fn args(cli: AgentCli, exe: &Path, config_file: &Path) -> Vec<String> {
    match cli {
        AgentCli::Claude | AgentCli::Qwen => {
            vec![format!("--mcp-config={}", config_file.display())]
        }
        AgentCli::Codex => {
            // TOML's literal strings: no escapes, and none of the characters cmd.exe reads.
            let exe = exe.to_string_lossy();
            if exe.contains(['\'', '\n']) {
                return vec![];
            }
            let vars: Vec<String> = VARS.iter().map(|v| format!("'{v}'")).collect();
            [
                format!("command='{exe}'"),
                "args=['mcp']".into(),
                format!("env_vars=[{}]", vars.join(",")),
                format!("tool_timeout_sec={TIMEOUT_S}"),
            ]
            .into_iter()
            .flat_map(|kv| ["-c".to_string(), format!("mcp_servers.{NAME}.{kv}")])
            .collect()
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cli_gets_it_by_its_own_arguments_or_not_at_all() {
        let (exe, file) = (Path::new("/a b/wraithgrid"), Path::new("/d/x.json"));
        for cli in [AgentCli::Claude, AgentCli::Qwen] {
            assert_eq!(args(cli, exe, file), ["--mcp-config=/d/x.json"]);
        }
        let codex = args(AgentCli::Codex, exe, file);
        assert_eq!(codex[1], "mcp_servers.wraithgrid.command='/a b/wraithgrid'");
        assert_eq!(codex.iter().filter(|a| *a == "-c").count() * 2, codex.len());
        assert!(codex[5].contains("'WRAITHGRID_TOOL_KEY'"));
        // Nothing here that a Windows `.cmd` shim refuses.
        assert!(!codex.iter().any(|a| a.contains(['"', '&', '|', '%'])));
        assert!(args(AgentCli::Codex, Path::new("/it's/x"), file).is_empty());
        for cli in AgentCli::ALL {
            let has = matches!(cli, AgentCli::Claude | AgentCli::Qwen | AgentCli::Codex);
            assert_eq!(!args(*cli, exe, file).is_empty(), has, "{cli:?}");
        }
    }

    #[test]
    fn the_file_names_the_app_and_holds_no_secret() {
        let dir = std::env::temp_dir().join(format!("wg-reg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = config_file(&dir, Path::new("/x/wraithgrid")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("/x/wraithgrid") && !text.contains("KEY"));
        // An app that moved (an update, another build) is named anew.
        config_file(&dir, Path::new("/y/wraithgrid")).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("/y/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_server_is_a_program_that_stays() {
        let exe = Path::new("/tmp/.mount_x/wraithgrid");
        assert_eq!(
            server_exe(exe, Some("/a.AppImage")),
            Path::new("/a.AppImage")
        );
        assert_eq!(server_exe(exe, Some("")), exe);
        assert_eq!(
            server_exe(Path::new("/usr/bin/wraithgrid (deleted)"), None),
            Path::new("/usr/bin/wraithgrid")
        );
    }
}
