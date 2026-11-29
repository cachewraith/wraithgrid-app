//! The environment child processes (claude for mods, dev servers for the preview) start with:
//! this process's env with the usual bin dirs added to PATH (a launcher's PATH often lacks
//! ~/.local/bin and friends), and an account's claude env as its panes get it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::Config;
use wraithgrid_core::pane_env::{build_pane_env, Os, PaneEnvInput};
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::platform::find_on_path;

pub fn spawn_env() -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    let key = if cfg!(windows) { "Path" } else { "PATH" };
    // The login shell's PATH once the startup probe answered, else the inherited one plus
    // the common bin dirs.
    env.insert(key.into(), crate::sys::env::path_now());
    env
}

/// The claude binary: the Settings override, else the first on PATH.
pub fn claude_binary(config: &Config, env: &BTreeMap<String, String>) -> Option<PathBuf> {
    if !config.claude_path.trim().is_empty() {
        return Some(resolve_user_path(config.claude_path.trim(), &home_dir()));
    }
    find_on_path("claude", |k| env.get(k).cloned(), Os::current())
}

pub fn accounts(config: &Config) -> Vec<wraithgrid_mods::Account> {
    config
        .accounts
        .iter()
        .map(|a| wraithgrid_mods::Account {
            id: a.id.clone(),
            name: a.name.clone(),
            cli: a.cli.as_str().into(),
            config_dir: a.config_dir.clone(),
        })
        .collect()
}

/// The environment an account's claude runs with, as its panes get it.
pub fn account_env(
    config: &Config,
    base: &BTreeMap<String, String>,
    account: &wraithgrid_mods::Account,
) -> wraithgrid_mods::mods::Env {
    let home = home_dir();
    build_pane_env(PaneEnvInput {
        base,
        shell: false,
        cli: AgentCli::parse(&account.cli).unwrap_or(AgentCli::Claude),
        config_dir: Some(&account.config_dir),
        home: &home,
        mod_dirs: &config.settings.mod_dirs,
        os: Os::current(),
    })
    .into_iter()
    .collect()
}

/// An agent CLI's binary (MCP servers, #172): claude as above; the others from the Settings
/// override (`cliPaths`), else the first on PATH.
pub fn cli_binary(config: &Config, env: &BTreeMap<String, String>, cli: &str) -> Option<PathBuf> {
    let cli = AgentCli::parse(cli)?;
    if cli == AgentCli::Claude {
        return claude_binary(config, env);
    }
    let home = home_dir();
    let custom = config
        .settings
        .cli_paths
        .iter()
        .find(|(c, _)| *c == cli)
        .map(|(_, p)| p.trim())
        .filter(|p| !p.is_empty());
    if let Some(p) = custom {
        return Some(resolve_user_path(p, &home));
    }
    find_on_path(cli.spec().bin, |k| env.get(k).cloned(), Os::current())
}
