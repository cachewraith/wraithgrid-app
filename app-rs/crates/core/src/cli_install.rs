//! Whether an agent CLI is there to run, and what to say when it isn't (#270). Add account,
//! chats and panes share this, so a missing CLI reads the same everywhere.

use std::fmt;
use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use crate::agent_cli::AgentCli;
use crate::config::Config;
use crate::pane_env::Os;
use crate::paths::resolve_user_path;
use crate::platform::find_on_path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliState {
    /// The program to run.
    Found(PathBuf),
    /// Nothing by its name on PATH, and no path set.
    NotInstalled,
    /// Settings has a path for it with no file there.
    SetPathMissing(String),
    /// Settings' path is a file that can't be run; says why.
    SetPathUnrunnable(String),
}

impl CliState {
    /// The program, or what to tell the user.
    pub fn program(self, cli: AgentCli) -> Result<PathBuf, String> {
        match self {
            CliState::Found(path) => Ok(path),
            state => Err(cli_problem(cli, &state).map_or_else(String::new, |p| p.to_string())),
        }
    }
}

/// `set_path` is Settings' path for the CLI ("" for none); it wins over PATH, even when broken.
pub fn cli_state(
    cli: AgentCli,
    set_path: &str,
    env: impl Fn(&str) -> Option<String>,
    os: Os,
    home: &Path,
) -> CliState {
    let set_path = set_path.trim();
    if set_path.is_empty() {
        return find_on_path(cli.spec().bin, env, os)
            .map_or(CliState::NotInstalled, CliState::Found);
    }
    let path = resolve_user_path(set_path, home);
    if !path.is_file() {
        return CliState::SetPathMissing(path.display().to_string());
    }
    match check_program(cli, &path, os) {
        Ok(()) => CliState::Found(path),
        Err(why) => CliState::SetPathUnrunnable(why),
    }
}

/// Whether `path` can be started as `cli` on `os`; else what is wrong with it.
pub fn check_program(cli: AgentCli, path: &Path, os: Os) -> Result<(), String> {
    let bin = cli.spec().bin;
    let shown = path.display();
    if !path.is_file() {
        return Err(t!("There's no program at {shown}.", shown = shown));
    }
    if os == Os::Windows {
        // npm also leaves an extensionless shell script and a .ps1 beside the .cmd.
        let runs = path.extension().is_some_and(|e| {
            ["exe", "cmd", "bat", "com"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        });
        if !runs {
            return Err(t!(
                "Windows can't run {shown}. Pick {bin}.exe or {bin}.cmd instead.",
                shown = shown,
                bin = bin
            ));
        }
    }
    #[cfg(unix)]
    if os != Os::Windows {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 == 0) {
            return Err(t!(
                "{shown} isn't marked as executable. Pick the {bin} program itself.",
                shown = shown,
                bin = bin
            ));
        }
    }
    Ok(())
}

/// Settings' path for `cli`, "" when it is looked up on PATH.
pub fn set_path_of(config: &Config, cli: AgentCli) -> &str {
    if cli == AgentCli::Claude {
        &config.claude_path
    } else {
        config
            .settings
            .cli_paths
            .iter()
            .find(|(c, _)| *c == cli)
            .map_or("", |(_, p)| p)
    }
}

/// The vendor's install command for `os`, when they document one.
pub fn install_command(cli: AgentCli, os: Os) -> Option<&'static str> {
    let spec = cli.spec();
    let command = if os == Os::Windows {
        spec.install_windows
    } else {
        spec.install_unix
    };
    (!command.is_empty()).then_some(command)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliProblem {
    pub title: String,
    pub detail: String,
}

impl fmt::Display for CliProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.title, self.detail)
    }
}

fn bad_path(cli: AgentCli, why: &str) -> CliProblem {
    CliProblem {
        title: t!(
            "{label}'s path in Settings doesn't work.",
            label = cli.spec().label
        ),
        detail: t!(
            "{why} Set its path again, or clear it in Settings → Agent CLIs to look on PATH.",
            why = why
        ),
    }
}

/// What to say about `state`; None when the CLI is there.
pub fn cli_problem(cli: AgentCli, state: &CliState) -> Option<CliProblem> {
    let spec = cli.spec();
    match state {
        CliState::Found(_) => None,
        CliState::NotInstalled => Some(CliProblem {
            title: t!("{label} isn't installed.", label = spec.label),
            detail: t!(
                "Wraithgrid runs the {bin} command, which isn't on this computer yet. Install it, \
                 then try again.",
                bin = spec.bin
            ),
        }),
        CliState::SetPathMissing(path) => Some(bad_path(
            cli,
            &t!("There's no program at {path}.", path = path),
        )),
        CliState::SetPathUnrunnable(why) => Some(bad_path(cli, why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_not_installed_and_set_path_missing() {
        let dir = std::env::temp_dir().join(format!("wg-cli-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(if cfg!(windows) { "codex.exe" } else { "codex" });
        std::fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = dir.to_string_lossy().into_owned();
        let env = |k: &str| (k == "PATH").then(|| path.clone());
        let os = Os::current();
        let state = |cli, set: &str| cli_state(cli, set, env, os, &dir);
        if os != Os::Windows {
            assert_eq!(state(AgentCli::Codex, ""), CliState::Found(file.clone()));
        }
        assert_eq!(state(AgentCli::Agy, "  "), CliState::NotInstalled);
        assert_eq!(
            state(AgentCli::Agy, &file.to_string_lossy()),
            CliState::Found(file.clone())
        );
        // A broken set path wins over the one on PATH; a folder is not a program.
        let missing = dir.join("nope").to_string_lossy().into_owned();
        assert_eq!(
            state(AgentCli::Codex, &missing),
            CliState::SetPathMissing(missing.clone())
        );
        assert_eq!(
            state(AgentCli::Codex, &path),
            CliState::SetPathMissing(path.clone())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_set_path_must_be_runnable() {
        let dir = std::env::temp_dir().join(format!("wg-cli-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| {
            let p = dir.join(name);
            std::fs::write(&p, "").unwrap();
            p
        };
        let check = |p: &Path, os| check_program(AgentCli::Codex, p, os);
        for name in ["codex.exe", "codex.CMD", "codex.bat", "codex.com"] {
            assert_eq!(check(&file(name), Os::Windows), Ok(()), "{name}");
        }
        for name in ["codex", "codex.ps1"] {
            let why = check(&file(name), Os::Windows).unwrap_err();
            assert!(
                why.ends_with("Pick codex.exe or codex.cmd instead."),
                "{why}"
            );
        }
        assert!(check(&dir, Os::Linux).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let plain = file("notes.txt");
            let mode = |m| std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(m));
            mode(0o644).unwrap();
            let why = check(&plain, Os::Linux).unwrap_err();
            assert!(why.contains("isn't marked as executable"), "{why}");
            assert!(matches!(
                cli_state(
                    AgentCli::Codex,
                    &plain.to_string_lossy(),
                    |_| None,
                    Os::Mac,
                    &dir
                ),
                CliState::SetPathUnrunnable(_)
            ));
            mode(0o755).unwrap();
            assert_eq!(check(&plain, Os::Mac), Ok(()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn messages() {
        let found = CliState::Found("x".into());
        assert_eq!(cli_problem(AgentCli::Agy, &found), None);
        assert_eq!(
            CliState::NotInstalled.program(AgentCli::Agy).unwrap_err(),
            "Antigravity CLI isn't installed. Wraithgrid runs the agy command, which isn't on \
             this computer yet. Install it, then try again."
        );
        let p = cli_problem(AgentCli::Codex, &CliState::SetPathMissing("/x".into())).unwrap();
        assert_eq!(p.title, "Codex CLI's path in Settings doesn't work.");
        assert!(p.detail.starts_with("There's no program at /x."));
    }

    #[test]
    fn every_cli_has_an_https_page_and_shows_a_command() {
        for cli in AgentCli::ALL {
            assert!(cli.spec().install_page.starts_with("https://"), "{cli:?}");
            for os in [Os::Linux, Os::Mac, Os::Windows] {
                // One line, so a paste can't run a second command unseen.
                let command = install_command(*cli, os).unwrap_or_default();
                assert!(!command.contains('\n'), "{cli:?}");
            }
        }
    }
}
