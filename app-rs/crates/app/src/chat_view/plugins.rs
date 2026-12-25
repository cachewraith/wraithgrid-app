//! Plugins in a chat (#290): their commands in the `/` menu as `plugin-id:command`, and the text
//! one puts by the message box. A command runs in the plugin and nothing of it goes to the CLI;
//! a text stays a chip with the plugin's name, can be read in full, and goes only with Send.

use std::sync::RwLock;

use gpui_kit::*;
use wraithgrid_chat::slash::{SlashGroup, SlashItem};
use wraithgrid_i18n::t;

use super::{ChatView, ChatViewEvent};

/// A command of a plugin that is running.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginCommand {
    pub plugin: String,
    /// The plugin's name.
    pub from: String,
    pub id: String,
    pub title: String,
    pub description: String,
}

static COMMANDS: RwLock<Vec<PluginCommand>> = RwLock::new(Vec::new());

/// Takes the commands of the running plugins.
pub fn sync(list: Vec<PluginCommand>) {
    *COMMANDS.write().unwrap_or_else(|e| e.into_inner()) = list;
}

/// `text` as a chip may hold it: what the box would read as a command or a file is plain text.
pub(crate) fn plain(from: &str, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        let word = chars.peek().is_some_and(|n| !n.is_whitespace());
        if c == '@' && word && !before.is_alphanumeric() {
            out.push(' ');
        }
        before = c;
    }
    if out.starts_with(['/', '!', '#', '@', '$']) {
        // What the agent reads: English, whatever the interface's language.
        out.insert_str(0, &format!("From the plugin {from}:\n\n")); // i18n: no
    }
    out
}

impl ChatView {
    /// Whether the app or the CLI has a command of this name: theirs stays theirs.
    fn has_command(&self, name: &str) -> bool {
        let known = &self.thread.commands;
        known.iter().any(|c| c.name.eq_ignore_ascii_case(name))
            || (self.thread.terminal_only.iter()).any(|c| c.eq_ignore_ascii_case(name))
    }

    pub(super) fn plugin_slash(&self) -> Vec<SlashItem> {
        let all = COMMANDS.read().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .map(|c| SlashItem {
                name: format!("{}:{}", c.plugin, c.id),
                description: c.title.clone(),
                argument_hint: String::new(),
                aliases: Vec::new(),
                group: SlashGroup::Plugin,
                source: None,
                sigil: '/',
                saved: None,
            })
            .filter(|i| !self.has_command(&i.name))
            .collect()
    }

    /// `/notes:clear-done`, typed whole or picked in the menu. False when it is none.
    pub(super) fn plugin_command(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let known = {
            let all = COMMANDS.read().unwrap_or_else(|e| e.into_inner());
            all.iter()
                .any(|c| name.split_once(':') == Some((&c.plugin, &c.id)))
        };
        let Some((plugin, command)) = name
            .split_once(':')
            .filter(|_| known && !self.has_command(name))
        else {
            return false;
        };
        self.set_box(String::new(), None, window, cx);
        self.clear_draft();
        self.menu = None;
        cx.emit(ChatViewEvent::Plugin {
            plugin: plugin.into(),
            command: command.into(),
        });
        cx.notify();
        true
    }

    /// A plugin's text, as a chip by the box.
    pub fn add_plugin_text(
        &mut self,
        from: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = plain(from, text);
        self.add_note(t!("From {plugin}", plugin = from), &text, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::plain;
    use core::prelude::v1::test;
    use wraithgrid_chat::slash::{leading_command, split_mentions};

    #[test]
    fn a_plugins_text_is_no_command_and_names_no_file() {
        for text in [
            "/compact",
            "  /clear now",
            "look at @src/main.rs and (@./x.rs)",
            "@/etc/passwd",
            "one\n@a/b",
        ] {
            let got = plain("Notes", text);
            assert_eq!(leading_command(&got), None, "{got}");
            assert!(!split_mentions(&got).iter().any(|p| p.mention), "{got}");
        }
        assert_eq!(plain("Notes", " mail a@b.co \n"), "mail a@b.co");
        assert_eq!(plain("Notes", "- [ ] tests"), "- [ ] tests");
    }
}
