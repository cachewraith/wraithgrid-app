//! What a message asks of Wraithgrid itself. `/` as Telegram has it; Slack keeps `/` for its own
//! commands and refuses unknown ones, so `!` does the same (both work in both).

use crate::Platform;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    /// A new chat, with its first message when there is one.
    New(String),
    Stop,
    Status,
    Projects,
    /// Work in this project (its number in the list, or its name).
    Project(String),
    Accounts,
    /// Go on as this account (its number in the list, or its name).
    Account(String),
    /// Send a file of the project here.
    File(String),
}

impl Command {
    /// Answered at once, also while messages before it wait for a turn to end.
    pub fn at_once(&self) -> bool {
        matches!(
            self,
            Command::Help | Command::Stop | Command::Status | Command::Projects | Command::Accounts
        ) || matches!(self, Command::Project(a) | Command::Account(a) | Command::File(a) if a.is_empty())
    }
}

/// The commands with what each does, for Telegram's menu and the help text.
pub const COMMANDS: [(&str, &str); 9] = [
    ("new", "Start a new chat"),
    ("stop", "Stop what the agent is doing"),
    ("status", "What the chat is doing now"),
    ("projects", "List the projects"),
    ("project", "Work in another project: its number or name"),
    ("accounts", "List the accounts"),
    (
        "account",
        "Carry this chat on as another account: its number or name",
    ),
    ("file", "Send a file of the project here: its path"),
    ("help", "What you can do here"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Command(Command),
    Text,
    /// A command to another bot of the group (`/new@other_bot`).
    NotForMe,
}

/// Reads `text`; `me` is this bot's username, when it has one.
pub fn read(text: &str, me: &str) -> Said {
    let t = text.trim();
    let Some(rest) = t.strip_prefix(['/', '!']) else {
        return Said::Text;
    };
    let (word, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let (word, to) = word.split_once('@').unwrap_or((word, ""));
    if !to.is_empty() && !to.eq_ignore_ascii_case(me) {
        return Said::NotForMe;
    }
    let args = args.trim().to_string();
    Said::Command(match word.to_ascii_lowercase().as_str() {
        "help" | "start" => Command::Help,
        "new" => Command::New(args),
        "stop" => Command::Stop,
        "status" => Command::Status,
        "projects" => Command::Projects,
        "project" => Command::Project(args),
        "accounts" => Command::Accounts,
        "account" => Command::Account(args),
        "file" => Command::File(args),
        // The agent's own commands (`/compact`) and plain text.
        _ => return Said::Text,
    })
}

pub fn help(platform: Platform) -> String {
    let bang = platform.bang();
    let list: Vec<String> = COMMANDS
        .iter()
        .map(|(name, does)| format!("{bang}{name}: {does}"))
        .collect();
    format!(
        "Write a message, and an agent on your computer works on it. This conversation is one chat in Wraithgrid; you can go on with it there too.\n\n{}",
        list.join("\n")
    )
}

/// The one of `list` (id, name) the user means: its number in the list as last shown (`shown`),
/// else its name.
pub fn pick(typed: &str, shown: &[String], list: &[(String, String)]) -> Result<String, String> {
    if let Ok(n) = typed.parse::<usize>() {
        let id = n.checked_sub(1).and_then(|i| shown.get(i));
        if let Some((id, _)) = id.and_then(|id| list.iter().find(|(i, _)| i == id)) {
            return Ok(id.clone());
        }
    }
    let same: Vec<&(String, String)> = list
        .iter()
        .filter(|(_, name)| name.to_lowercase() == typed.to_lowercase())
        .collect();
    match same.as_slice() {
        [one] => Ok(one.0.clone()),
        [] => Err(format!(
            "There is no \u{201c}{}\u{201d} in the list.",
            crate::text::line(typed, 60)
        )),
        _ => Err("More than one has that name. Use its number.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(t: &str) -> Said {
        read(t, "my_bot")
    }

    #[test]
    fn commands_are_read_on_both_services() {
        use Command::*;
        assert_eq!(cmd("/new"), Said::Command(New(String::new())));
        assert_eq!(
            cmd("!new fix the login"),
            Said::Command(New("fix the login".into()))
        );
        assert_eq!(cmd("/account@My_Bot 2"), Said::Command(Account("2".into())));
        assert_eq!(cmd("/stop@other_bot"), Said::NotForMe);
        assert_eq!(cmd("/start"), Said::Command(Help));
        assert_eq!(cmd("/compact"), Said::Text);
        assert_eq!(cmd("use /new here"), Said::Text);
        assert_eq!(cmd("!!"), Said::Text);
    }

    #[test]
    fn a_number_means_the_list_as_it_was_shown() {
        let list = vec![
            ("a".to_string(), "Work".to_string()),
            ("b".into(), "Home".into()),
            ("c".into(), "home".into()),
        ];
        let shown = ["b".to_string(), "a".into()];
        assert_eq!(pick("1", &shown, &list), Ok("b".into()));
        assert_eq!(pick("work", &shown, &list), Ok("a".into()));
        assert!(pick("home", &shown, &list).unwrap_err().contains("number"));
        assert!(pick("7", &shown, &list).is_err());
        assert!(pick("0", &shown, &list).is_err());
    }
}
