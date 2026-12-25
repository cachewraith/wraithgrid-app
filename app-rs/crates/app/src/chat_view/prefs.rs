//! The Settings → Chat options the chat view reads, synced from the config whenever it
//! changes (like `motion::sync`): Send with, Skills in the / menu, Thinking and Text size.

use std::sync::RwLock;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChatPrefs {
    /// `sendWith`: `enter`, `ctrl-enter` or `ctrl-enter-multiline`.
    pub send_with: String,
    /// `slashSkills`: skills in the `/` menu.
    pub slash_skills: bool,
    /// `thinkingView`: `collapsed`, `hidden` or `open`.
    pub thinking_view: String,
    /// `toolView`: `collapsed` (runs fold) or `open` (no run folds, cards start open).
    pub tool_view: String,
    /// `chatToolCalls`: `all`, `hideSuccessful`, `zen` or `hideAll` (#235).
    pub tool_calls: String,
    /// `chatTextSize` in px; 0 follows the theme.
    pub text_size: f32,
    /// `chatWidth`: the messages' column in px; None is the whole pane.
    pub lane: Option<f32>,
    /// `showTimes`: a time under each message and answer (#234).
    pub show_times: bool,
    /// `clock`: `locale`, `12h` or `24h`.
    pub clock: String,
    /// `codeTextSize` in px; 0 follows the theme (12.5px in code blocks).
    pub code_size: f32,
    /// `projectMemory`: new chats start with the folder's project memory.
    pub project_memory: bool,
    /// `whileWorking`: `steer` (a message joins the running turn) or `queue` (it waits).
    pub while_working: String,
    /// `effortDisplay`: `bars` shows the effort chip as its bars alone.
    pub effort_bars: bool,
    /// `announce`: what screen readers hear (`status`, `messages`, `everything`; #240).
    pub announce: String,
}

const DEFAULTS: ChatPrefs = ChatPrefs {
    send_with: String::new(),
    slash_skills: true,
    thinking_view: String::new(),
    tool_view: String::new(),
    tool_calls: String::new(),
    text_size: 0.,
    lane: Some(720.),
    show_times: false,
    clock: String::new(),
    code_size: 0.,
    project_memory: true,
    while_working: String::new(),
    effort_bars: false,
    announce: String::new(),
};

static PREFS: RwLock<ChatPrefs> = RwLock::new(DEFAULTS);

/// Takes the chat options from the config's prefs.
pub fn sync(prefs: &serde_json::Map<String, serde_json::Value>) {
    use wraithgrid_core::prefs::{flag, number, parse_prefs, text};
    // Missing options take their defaults (Skills in the / menu is on unless turned off).
    let prefs = &parse_prefs(Some(&serde_json::Value::Object(prefs.clone())));
    let next = ChatPrefs {
        send_with: text(prefs, "sendWith").to_string(),
        slash_skills: flag(prefs, "slashSkills"),
        thinking_view: text(prefs, "thinkingView").to_string(),
        tool_view: text(prefs, "toolView").to_string(),
        tool_calls: text(prefs, "chatToolCalls").to_string(),
        text_size: number(prefs, "chatTextSize") as f32,
        lane: match text(prefs, "chatWidth") {
            "wide" => Some(960.),
            "full" => None,
            _ => Some(720.),
        },
        show_times: flag(prefs, "showTimes"),
        clock: text(prefs, "clock").to_string(),
        code_size: number(prefs, "codeTextSize") as f32,
        project_memory: flag(prefs, "projectMemory"),
        while_working: text(prefs, "whileWorking").to_string(),
        effort_bars: text(prefs, "effortDisplay") == "bars",
        announce: text(prefs, "announce").to_string(),
    };
    if let Ok(mut p) = PREFS.write() {
        *p = next;
    }
}

/// Settings → Chat width: the column the messages are read in, and the box under them, whose
/// text starts where theirs does.
pub(super) fn lane() -> gpui_kit::Pixels {
    crate::tokens::cpx(get().lane.unwrap_or(1e6))
}

pub(super) fn lane_box() -> gpui_kit::Pixels {
    lane() + crate::tokens::cpx(super::BOX_OVER)
}

/// Settings → Clock: `locale`, `12h` or `24h`.
pub(crate) fn clock() -> String {
    get().clock
}

pub(super) fn get() -> ChatPrefs {
    PREFS.read().map(|p| p.clone()).unwrap_or(DEFAULTS)
}

/// Settings → Tool calls: Open, so a tool card starts open (`ToolCard` `openByDefault`).
pub(super) fn tools_open() -> bool {
    get().tool_view == "open"
}

/// `--chat-size`: Settings → Text size, or the theme's (14.5px by default); answers, plans and
/// the box's text.
pub(super) fn chat_size(cx: &gpui_kit::App) -> f32 {
    let pick = get().text_size;
    if pick > 0. {
        pick
    } else {
        crate::theme::chat_colors(cx).text_size
    }
}

/// Whether this Enter sends (`lib/send-key.ts` `enterSends`). enter: Enter (Shift+Enter is a
/// new line); ctrl-enter: Ctrl/⌘+Enter; ctrl-enter-multiline: Enter while the message is one
/// line, Ctrl/⌘+Enter once it has more. `ctrl` is Ctrl (⌘ on a Mac).
pub(super) fn enter_sends(mode: &str, shift: bool, ctrl: bool, text: &str) -> bool {
    if mode == "ctrl-enter" {
        return ctrl;
    }
    if mode == "ctrl-enter-multiline" && text.contains('\n') {
        return ctrl;
    }
    ctrl || !shift
}

#[cfg(test)]
mod tests {
    use super::enter_sends;

    #[test]
    fn enter_sends_as_in_send_key_ts() {
        assert!(enter_sends("enter", false, false, "a"));
        assert!(!enter_sends("enter", true, false, "a"));
        assert!(enter_sends("enter", false, true, "a"));
        assert!(!enter_sends("ctrl-enter", false, false, "a"));
        assert!(enter_sends("ctrl-enter", false, true, "a"));
        assert!(enter_sends(
            "ctrl-enter-multiline",
            false,
            false,
            "one line"
        ));
        assert!(!enter_sends(
            "ctrl-enter-multiline",
            false,
            false,
            "two\nlines"
        ));
        assert!(enter_sends(
            "ctrl-enter-multiline",
            false,
            true,
            "two\nlines"
        ));
    }

    #[test]
    fn sync_reads_the_options() {
        let mut m = serde_json::Map::new();
        m.insert("sendWith".into(), "ctrl-enter".into());
        m.insert("slashSkills".into(), false.into());
        m.insert("thinkingView".into(), "open".into());
        m.insert("chatTextSize".into(), 16.into());
        m.insert("toolView".into(), "open".into());
        m.insert("chatToolCalls".into(), "zen".into());
        let prefs = wraithgrid_core::prefs::parse_prefs(Some(&serde_json::Value::Object(m)));
        super::sync(&prefs);
        let p = super::get();
        assert_eq!(p.send_with, "ctrl-enter");
        assert!(!p.slash_skills);
        assert_eq!(p.thinking_view, "open");
        assert_eq!(p.text_size, 16.);
        assert_eq!(
            (p.tool_view.as_str(), p.tool_calls.as_str()),
            ("open", "zen")
        );
        super::sync(&wraithgrid_core::prefs::parse_prefs(None));
        let p = super::get();
        assert_eq!(p.send_with, "enter");
        assert_eq!(
            (p.tool_view.as_str(), p.tool_calls.as_str()),
            ("collapsed", "all")
        );
    }
}
