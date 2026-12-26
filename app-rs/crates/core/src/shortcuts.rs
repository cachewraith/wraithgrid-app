//! The keymap (`src/renderer/app/shortcuts.ts`): every command a key can run, its chord and
//! where it works (`when`), the defaults, the rules for a new chord, and which keys belong to
//! the terminal. On macOS `mod` is ⌘ where Linux and Windows use Ctrl; Ctrl then belongs to
//! the terminal (Ctrl+C, Ctrl+R, Ctrl+_ in claude) except the drawer's Ctrl+` (and its second
//! chord, Ctrl+J / ⌘J, #207). Keys arrive as
//! GPUI-style names ("n", "/", "up", "f6"), chords are saved as DOM key codes
//! (`mod+shift+KeyN`, `ctrl+Backquote`, `shift+F6`).

use crate::config::ShortcutSetting;
use crate::types::{ShortcutId, ShortcutWhen};
use wraithgrid_i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Shortcut(ShortcutId),
    Focus(Direction),
    /// Switch to the nth project (0-based).
    Workspace(usize),
    /// +1 / -1 zooms the whole app a step; 0 resets it to 100%.
    UiZoom(i8),
}

/// `mod` is the app modifier (⌘ on macOS, Ctrl elsewhere); `Ctrl` is Ctrl everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Mod,
    Ctrl,
}

/// A chord; no modifier only for function keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub modifier: Option<Modifier>,
    pub shift: bool,
    pub alt: bool,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub chord: Option<Binding>,
    pub when: ShortcutWhen,
}

/// Where a key was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Chat,
    Terminal,
    Other,
}

/// Alt+1 … Alt+4. On macOS Option and a digit type a sign, so ⌘ goes with it there.
fn place_chord(n: usize) -> &'static str {
    const PLAIN: [&str; 4] = ["alt+Digit1", "alt+Digit2", "alt+Digit3", "alt+Digit4"];
    const MAC: [&str; 4] = [
        "mod+alt+Digit1",
        "mod+alt+Digit2",
        "mod+alt+Digit3",
        "mod+alt+Digit4",
    ];
    if cfg!(target_os = "macos") {
        MAC[n - 1]
    } else {
        PLAIN[n - 1]
    }
}

/// The default chord (as saved) and `when`; palette actions start without a chord.
fn default_spec(id: ShortcutId) -> (Option<&'static str>, ShortcutWhen) {
    use ShortcutId as I;
    use ShortcutWhen as W;
    match id {
        I::NewPane => (Some("mod+shift+KeyN"), W::Always),
        I::ClosePane => (Some("mod+shift+KeyW"), W::Always),
        I::ToggleZoom => (Some("mod+shift+KeyZ"), W::Always),
        I::Palette => (Some("mod+shift+KeyP"), W::Always),
        I::SearchChats => (Some("mod+shift+KeyH"), W::Always),
        I::Diff => (Some("mod+shift+KeyD"), W::Always),
        I::Shortcuts => (Some("mod+shift+Slash"), W::Always),
        I::Settings => (Some("mod+shift+Comma"), W::Always),
        I::NextApproval => (Some("mod+shift+KeyA"), W::Always),
        I::Feedback => (Some("mod+shift+KeyF"), W::Always),
        I::Find => (Some("mod+KeyF"), W::Chat),
        I::Stash => (Some("mod+KeyS"), W::Chat),
        I::Voice => (Some("mod+shift+KeyM"), W::Chat),
        I::Reply => (Some("mod+shift+KeyR"), W::NotTerminal),
        I::Drawer => (Some("ctrl+Backquote"), W::Always),
        I::DrawerAlt => (Some("mod+KeyJ"), W::Always),
        I::FocusNext => (Some("F6"), W::Always),
        I::FocusPrev => (Some("shift+F6"), W::Always),
        I::NewChat | I::ToggleSidebar | I::PinChat | I::SettleChat => (None, W::Always),
        I::ForkChat | I::SideChat | I::ReadAloud => (None, W::Chat),
        // Only on a focused project row (the app passes them on elsewhere).
        I::MoveProjectUp => (Some("alt+ArrowUp"), W::Always),
        I::MoveProjectDown => (Some("alt+ArrowDown"), W::Always),
        I::NextTab => (Some("ctrl+Tab"), W::Always),
        I::PrevTab => (Some("ctrl+shift+Tab"), W::Always),
        // The rail's places, down from the top. Alt+1 is a key of the shell's own in a terminal.
        I::Projects => (Some(place_chord(1)), W::NotTerminal),
        I::Scheduled => (Some(place_chord(2)), W::NotTerminal),
        I::Running => (Some(place_chord(3)), W::NotTerminal),
        I::Usage => (Some(place_chord(4)), W::NotTerminal),
    }
}

pub fn default_entry(id: ShortcutId) -> Entry {
    let (chord, when) = default_spec(id);
    Entry {
        chord: chord.and_then(parse_binding),
        when,
    }
}

pub fn default_keymap() -> Vec<(ShortcutId, Entry)> {
    ShortcutId::ALL
        .iter()
        .map(|id| (*id, default_entry(*id)))
        .collect()
}

pub fn label(id: ShortcutId) -> &'static str {
    use ShortcutId as I;
    match id {
        I::NewPane => t!("New pane"),
        I::ClosePane => t!("Close pane"),
        I::ToggleZoom => t!("Zoom pane / back to grid"),
        I::Palette => t!("Search panes and commands"),
        I::SearchChats => t!("Search in all chats"),
        I::Diff => t!("Show / hide the git diff"),
        I::Shortcuts => t!("Show the shortcuts sheet"),
        I::Settings => t!("Open settings"),
        I::NextApproval => t!("Go to the next chat that needs approval"),
        I::Feedback => t!("Send feedback"),
        I::Find => t!("Find in the chat"),
        I::Stash => t!("Stash the message / list stashed ones"),
        I::Voice => t!("Voice typing: start / done"),
        I::Reply => t!("Reply to the selected chat text"),
        I::Drawer => t!("Show / hide the chat’s terminal"),
        I::DrawerAlt => t!("Show / hide the chat’s terminal (second key)"),
        I::FocusNext => t!("Focus the next area"),
        I::FocusPrev => t!("Focus the previous area"),
        I::NewChat => t!("New chat like the focused one"),
        I::ToggleSidebar => t!("Show / hide the sidebar"),
        I::PinChat => t!("Pin / unpin the focused chat"),
        I::SettleChat => t!("Settle the focused chat / bring it back"),
        I::ForkChat => t!("Fork the focused chat"),
        I::SideChat => t!("Open the side chat"),
        I::ReadAloud => t!("Read the last answer aloud / stop"),
        I::MoveProjectUp => t!("Move the focused project up"),
        I::MoveProjectDown => t!("Move the focused project down"),
        I::NextTab => t!("Next tab"),
        I::PrevTab => t!("Previous tab"),
        I::Projects => t!("Go to the projects"),
        I::Scheduled => t!("Go to the scheduled chats"),
        I::Running => t!("Go to what is running"),
        I::Usage => t!("Go to the usage"),
    }
}

/// `mod+shift+KeyN`, as saved in settings.
pub fn format_binding(b: &Binding) -> String {
    let mut parts = vec![];
    match b.modifier {
        Some(Modifier::Mod) => parts.push("mod"),
        Some(Modifier::Ctrl) => parts.push("ctrl"),
        None => {}
    }
    if b.shift {
        parts.push("shift");
    }
    if b.alt {
        parts.push("alt");
    }
    parts.push(&b.code);
    parts.join("+")
}

/// A saved chord, by its form only (`crate::config::is_shortcut`).
pub fn parse_binding(raw: &str) -> Option<Binding> {
    let (modifier, rest) = if let Some(r) = raw.strip_prefix("mod+") {
        (Some(Modifier::Mod), r)
    } else if let Some(r) = raw.strip_prefix("ctrl+") {
        (Some(Modifier::Ctrl), r)
    } else {
        (None, raw)
    };
    let (shift, rest) = rest
        .strip_prefix("shift+")
        .map_or((false, rest), |r| (true, r));
    let (alt, code) = rest
        .strip_prefix("alt+")
        .map_or((false, rest), |r| (true, r));
    ((1..=24).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric())).then(|| {
        Binding {
            modifier,
            shift,
            alt,
            code: code.into(),
        }
    })
}

/// Alt with an arrow or, but for macOS where that types a sign, a digit: no typing key, so it
/// needs no Ctrl.
fn alt_alone(b: &Binding, mac: bool) -> bool {
    b.alt && (b.code.starts_with("Arrow") || (!mac && b.code.starts_with("Digit")))
}

fn is_f_key(code: &str) -> bool {
    code.strip_prefix('F')
        .is_some_and(|n| (1..=2).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()))
}

/// The modifier key a chord holds on this platform: Some(true) ⌘, Some(false) Ctrl.
fn held(m: Option<Modifier>, mac: bool) -> Option<bool> {
    match m {
        Some(Modifier::Mod) => Some(mac),
        Some(Modifier::Ctrl) => Some(false),
        None => None,
    }
}

pub fn same_chord(a: &Binding, b: &Binding, mac: bool) -> bool {
    held(a.modifier, mac) == held(b.modifier, mac)
        && a.shift == b.shift
        && a.alt == b.alt
        && a.code == b.code
}

pub fn when_matches(when: ShortcutWhen, ctx: Context) -> bool {
    match when {
        ShortcutWhen::Always => true,
        ShortcutWhen::Chat => ctx == Context::Chat,
        ShortcutWhen::Terminal => ctx == Context::Terminal,
        ShortcutWhen::NotTerminal => ctx != Context::Terminal,
    }
}

pub fn whens_overlap(a: ShortcutWhen, b: ShortcutWhen) -> bool {
    [Context::Chat, Context::Terminal, Context::Other]
        .into_iter()
        .any(|c| when_matches(a, c) && when_matches(b, c))
}

/// An override as an entry, or None when it is malformed (the default stays).
pub fn entry_from_setting(id: ShortcutId, s: &ShortcutSetting) -> Option<Entry> {
    match s {
        ShortcutSetting::Chord(raw) => Some(Entry {
            chord: Some(parse_binding(raw)?),
            when: default_spec(id).1,
        }),
        ShortcutSetting::Entry { chord: None, when } => Some(Entry {
            chord: None,
            when: *when,
        }),
        ShortcutSetting::Entry {
            chord: Some(raw),
            when,
        } => Some(Entry {
            chord: Some(parse_binding(raw)?),
            when: *when,
        }),
    }
}

/// Why a chord can't run `id` where `when` says, or None when it can (`bindingProblem`).
pub fn binding_problem(
    b: &Binding,
    id: ShortcutId,
    when: ShortcutWhen,
    all: &[(ShortcutId, Entry)],
    mac: bool,
) -> Option<String> {
    let modname = if mac { "⌘" } else { "Ctrl" };
    if b.modifier.is_none() && !is_f_key(&b.code) && !alt_alone(b, mac) {
        return Some(t!(
            "Add {modname}: a key alone is for typing.",
            modname = modname
        ));
    }
    let in_terminal = matches!(when, ShortcutWhen::Always | ShortcutWhen::Terminal);
    // The drawer's keys hide it from inside its own terminal too, so they may be plain chords.
    let drawer = matches!(id, ShortcutId::Drawer | ShortcutId::DrawerAlt);
    if b.modifier.is_some()
        && !b.shift
        && !b.alt
        && in_terminal
        && !drawer
        // A terminal gets the same byte for Ctrl+Tab as for Tab: nothing there waits for it.
        && !matches!(b.code.as_str(), "Backquote" | "Tab")
        && !is_f_key(&b.code)
    {
        return Some(
            t!("Add Shift or Alt: the plain chord belongs to the terminal (or make it work only in a chat).")
                .into(),
        );
    }
    let hold = held(b.modifier, mac);
    if mac && hold == Some(false) && !b.shift && !b.alt && b.code.starts_with("Key") {
        return Some(t!("Reserved for moving the caret in text.").into());
    }
    if hold == Some(mac) {
        let digit = b
            .code
            .strip_prefix("Digit")
            .is_some_and(|d| d.len() == 1 && ('1'..='9').contains(&d.chars().next().unwrap()));
        let reserved = if b.alt && !b.shift && b.code.starts_with("Arrow") {
            Some(t!("Reserved for moving focus."))
        } else if b.shift && !b.alt && digit {
            Some(t!("Reserved for switching projects."))
        } else if b.shift && b.code == "Minus" {
            Some(t!("Reserved for claude's undo."))
        } else if b.shift && b.code == "KeyC" {
            Some(t!("Reserved for copy."))
        } else if b.shift && b.code == "KeyV" {
            Some(t!("Reserved for paste."))
        } else if b.shift && !b.alt && b.code == "KeyR" && id != ShortcutId::Reply {
            Some(t!("Reserved for replying to chat text."))
        } else if b.shift && !b.alt && b.code == "KeyM" && id != ShortcutId::Voice {
            Some(t!("Reserved for voice typing."))
        } else if !b.alt && (b.code == "Equal" || b.code == "NumpadAdd") {
            Some(t!("Reserved for zooming the app."))
        } else if !b.shift && !b.alt {
            let key = b.code.strip_prefix("Key").unwrap_or("");
            if ["Minus", "Digit0", "NumpadSubtract", "Numpad0"].contains(&b.code.as_str()) {
                Some(t!("Reserved for zooming the app."))
            } else if ["A", "C", "V", "X", "Y", "Z"].contains(&key) {
                Some(t!("Reserved for editing text."))
            } else if mac && ["H", "M", "Q"].contains(&key) {
                Some(t!("Reserved by macOS."))
            } else if mac && b.code == "Backquote" {
                Some(t!("Reserved by macOS for switching windows."))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(r) = reserved {
            return Some(r.into());
        }
    }
    all.iter()
        .find(|(other, e)| {
            *other != id
                && e.chord.as_ref().is_some_and(|c| same_chord(c, b, mac))
                && whens_overlap(e.when, when)
        })
        .map(|(other, _)| t!("Already used by {other}.", other = label(*other)))
}

/// The keymap in effect: defaults with the user's overrides on top; an override that is
/// malformed, breaks a rule or clashes drops (its default stays), one at a time.
pub fn keymap(saved: &[(ShortcutId, ShortcutSetting)], mac: bool) -> Vec<(ShortcutId, Entry)> {
    let mut map = default_keymap();
    let mut own: Vec<ShortcutId> = vec![];
    for (id, entry) in map.iter_mut() {
        if let Some(e) = saved
            .iter()
            .find(|(s, _)| s == id)
            .and_then(|(_, s)| entry_from_setting(*id, s))
        {
            *entry = e;
            own.push(*id);
        }
    }
    // New in 2.20: a chord the user gave another command before then stays with that one.
    let new = ShortcutId::SearchChats;
    let taken = |c: &Binding| {
        map.iter()
            .any(|(id, e)| *id != new && e.chord.as_ref().is_some_and(|o| same_chord(o, c, mac)))
    };
    if !own.contains(&new) && default_entry(new).chord.as_ref().is_some_and(taken) {
        for (_, e) in map.iter_mut().filter(|(id, _)| *id == new) {
            e.chord = None;
        }
    }
    loop {
        let bad = map.iter().position(|(id, e)| {
            own.contains(id)
                && e.chord
                    .as_ref()
                    .is_some_and(|c| binding_problem(c, *id, e.when, &map, mac).is_some())
        });
        let Some(i) = bad else { return map };
        let id = map[i].0;
        map[i].1 = default_entry(id);
        own.retain(|x| *x != id);
    }
}

/// The DOM key code a GPUI key name stands for (letters, digits, punctuation, arrows, F-keys).
pub fn code_for_key(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(format!("Key{}", c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
        if let Some(i) = SHIFTED_DIGITS.find(c) {
            return Some(format!("Digit{}", (i + 1) % 10));
        }
        let named = match c {
            '/' | '?' => "Slash",
            '\\' | '|' => "Backslash",
            '.' | '>' => "Period",
            ',' | '<' => "Comma",
            ';' | ':' => "Semicolon",
            '\'' | '"' => "Quote",
            '[' | '{' => "BracketLeft",
            ']' | '}' => "BracketRight",
            '`' | '~' => "Backquote",
            '=' | '+' => "Equal",
            '-' | '_' => "Minus",
            _ => return None,
        };
        return Some(named.into());
    }
    let named = match key {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "tab" => "Tab",
        f if f.starts_with('f') && f[1..].parse::<u8>().is_ok() => return Some(f.to_uppercase()),
        _ => return None,
    };
    Some(named.into())
}

/// What Shift turns 1…9, 0 into on a US layout.
const SHIFTED_DIGITS: &str = "!@#$%^&*()";

/// GPUI on Linux reports Ctrl+Shift+/ as `?` without Shift (it keeps Shift only for
/// letters), so a shifted symbol means Shift was held.
fn shift_held(p: &Press) -> bool {
    let mut chars = p.key.chars();
    p.shift
        || matches!((chars.next(), chars.next()),
            (Some(c), None) if SHIFTED_DIGITS.contains(c) || "~_+{}|:\"<>?".contains(c))
}

/// A key press with its modifiers, as the UI reports it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Press<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// ⌘ on macOS, Super elsewhere.
    pub meta: bool,
}

fn press_matches(p: &Press, code: &str, b: &Binding, mac: bool) -> bool {
    let h = held(b.modifier, mac);
    code == b.code
        && p.ctrl == (h == Some(false))
        && p.meta == (h == Some(true))
        && p.shift == b.shift
        && p.alt == b.alt
}

/// Maps a key press to an app action where it was pressed, or None when the key belongs
/// there (the terminal, a text box). Keymap commands first, then the fixed keys.
pub fn match_shortcut(
    p: Press,
    ctx: Context,
    mac: bool,
    keymap: &[(ShortcutId, Entry)],
) -> Option<Action> {
    let code = code_for_key(p.key)?;
    let p = Press {
        shift: shift_held(&p),
        ..p
    };
    if let Some((id, _)) = keymap.iter().find(|(_, e)| {
        when_matches(e.when, ctx)
            && e.chord
                .as_ref()
                .is_some_and(|c| press_matches(&p, &code, c, mac))
    }) {
        return Some(Action::Shortcut(*id));
    }
    let m = if mac { p.meta } else { p.ctrl };
    if !m || (if mac { p.ctrl } else { p.meta }) {
        return None;
    }
    if p.alt && !p.shift {
        return match code.as_str() {
            "ArrowLeft" => Some(Action::Focus(Direction::Left)),
            "ArrowRight" => Some(Action::Focus(Direction::Right)),
            "ArrowUp" => Some(Action::Focus(Direction::Up)),
            "ArrowDown" => Some(Action::Focus(Direction::Down)),
            _ => None,
        };
    }
    // Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 zoom the app, like a browser. Ctrl+Shift+- stays with
    // the terminal: it is claude's undo (Ctrl+_).
    if !p.alt {
        if code == "Equal" {
            return Some(Action::UiZoom(1));
        }
        if !p.shift && code == "Minus" {
            return Some(Action::UiZoom(-1));
        }
        if !p.shift && code == "Digit0" {
            return Some(Action::UiZoom(0));
        }
    }
    if p.shift && !p.alt {
        if let Some(d) = code
            .strip_prefix("Digit")
            .and_then(|d| d.parse::<usize>().ok())
            .filter(|d| (1..=9).contains(d))
        {
            return Some(Action::Workspace(d - 1));
        }
    }
    None
}

/// The chord a key press asks for while Settings records one (`bindingFromEvent`), or None
/// for a lone modifier, a key that can't be bound, or a plain non-function key.
pub fn binding_from_press(p: Press, mac: bool) -> Option<Binding> {
    if (p.ctrl && p.meta) || (!mac && p.meta) {
        return None;
    }
    let modifier = if mac && p.meta {
        Some(Modifier::Mod)
    } else if p.ctrl {
        Some(if mac { Modifier::Ctrl } else { Modifier::Mod })
    } else {
        None
    };
    let code = code_for_key(p.key)?;
    let bindable = code.strip_prefix("Key").is_some_and(|k| k.len() == 1)
        || code.starts_with("Digit")
        || is_f_key(&code)
        || [
            "Slash",
            "Backslash",
            "Period",
            "Comma",
            "Semicolon",
            "Quote",
            "BracketLeft",
            "BracketRight",
            "Backquote",
        ]
        .contains(&code.as_str());
    let b = Binding {
        modifier,
        shift: shift_held(&p),
        alt: p.alt,
        code,
    };
    // Arrows only as Alt+arrow (with Ctrl they move the focus or the caret).
    let alone = alt_alone(&b, mac) && b.modifier.is_none();
    if !(bindable || alone) || (b.modifier.is_none() && !is_f_key(&b.code) && !alone) {
        return None;
    }
    Some(b)
}

/// What a key code shows as: KeyN → N, Digit3 → 3, Slash → /.
fn key_name(code: &str) -> String {
    let named = match code {
        "Slash" => "/",
        "Backslash" => "\\",
        "Period" => ".",
        "Comma" => ",",
        "Semicolon" => ";",
        "Quote" => "'",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backquote" => "`",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        _ => {
            return code
                .strip_prefix("Key")
                .or_else(|| code.strip_prefix("Digit"))
                .unwrap_or(code)
                .to_string()
        }
    };
    named.into()
}

/// The keys of a chord, one per key cap: `mod`, `shift`, `alt` become Ctrl/Shift/Alt, or
/// ⌘/⇧/⌥ on macOS; anything else stays as it is.
pub fn chord_keys(keys: &[&str], mac: bool) -> Vec<String> {
    keys.iter()
        .map(|k| {
            match (*k, mac) {
                ("mod", false) => "Ctrl",
                ("shift", false) => "Shift",
                ("alt", false) => "Alt",
                ("mod", true) => "⌘",
                ("shift", true) => "⇧",
                ("alt", true) => "⌥",
                (k, _) => k,
            }
            .to_string()
        })
        .collect()
}

/// The keys of a binding, one per key cap: ["Ctrl", "Shift", "N"] or ["⌘", "⇧", "N"].
pub fn binding_keys(b: &Binding, mac: bool) -> Vec<String> {
    let name = key_name(&b.code);
    let mut keys = vec![];
    match b.modifier {
        Some(Modifier::Mod) => keys.push("mod"),
        Some(Modifier::Ctrl) => keys.push(if mac { "⌃" } else { "Ctrl" }),
        None => {}
    }
    if b.shift {
        keys.push("shift");
    }
    if b.alt {
        keys.push("alt");
    }
    keys.push(&name);
    chord_keys(&keys, mac)
}

/// How a binding is written: "Ctrl+Shift+N", or "⌘⇧N" on macOS.
pub fn binding_hint(b: &Binding, mac: bool) -> String {
    binding_keys(b, mac).join(if mac { "" } else { "+" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &str, shift: bool, alt: bool) -> Press<'_> {
        Press {
            key,
            ctrl: true,
            shift,
            alt,
            meta: false,
        }
    }

    fn b(raw: &str) -> Binding {
        parse_binding(raw).unwrap()
    }

    fn entry(map: &[(ShortcutId, Entry)], id: ShortcutId) -> Entry {
        map.iter().find(|(i, _)| *i == id).unwrap().1.clone()
    }

    #[test]
    fn shifted_symbols_mean_shift() {
        let k = keymap(&[], false);
        // GPUI on Linux: Ctrl+Shift+/ arrives as `?`, Ctrl+Shift+3 as `#`, both without Shift.
        assert_eq!(
            match_shortcut(press("?", false, false), Context::Other, false, &k),
            Some(Action::Shortcut(ShortcutId::Shortcuts))
        );
        assert_eq!(
            match_shortcut(press("#", false, false), Context::Other, false, &k),
            Some(Action::Workspace(2))
        );
        // Ctrl+Shift+- (`_`) is claude's undo, not zoom out.
        assert_eq!(
            match_shortcut(press("_", false, false), Context::Terminal, false, &k),
            None
        );
    }

    #[test]
    fn a_chord_the_user_already_had_is_not_taken_by_search_in_all_chats() {
        use ShortcutId as I;
        let k = keymap(&[], false);
        assert_eq!(entry(&k, I::SearchChats).chord, Some(b("mod+shift+KeyH")));
        let saved = [(I::PinChat, ShortcutSetting::Chord("mod+shift+KeyH".into()))];
        let k = keymap(&saved, false);
        assert_eq!(entry(&k, I::PinChat).chord, Some(b("mod+shift+KeyH")));
        assert_eq!(entry(&k, I::SearchChats).chord, None);
        // Every default follows the rules a chord of the user's must.
        for mac in [false, true] {
            let k = keymap(&[], mac);
            let e = entry(&k, I::SearchChats);
            let c = e.chord.unwrap();
            assert_eq!(binding_problem(&c, I::SearchChats, e.when, &k, mac), None);
        }
    }

    #[test]
    fn defaults_and_terminal_keys() {
        let k = keymap(&[], false);
        let m = |p, ctx| match_shortcut(p, ctx, false, &k);
        assert_eq!(
            m(press("n", true, false), Context::Terminal),
            Some(Action::Shortcut(ShortcutId::NewPane))
        );
        // Plain Ctrl+C / Ctrl+R are the terminal's; Ctrl+F is find in a chat only.
        assert_eq!(m(press("c", false, false), Context::Terminal), None);
        assert_eq!(m(press("r", false, false), Context::Terminal), None);
        assert_eq!(m(press("f", false, false), Context::Terminal), None);
        assert_eq!(
            m(press("f", false, false), Context::Chat),
            Some(Action::Shortcut(ShortcutId::Find))
        );
        assert_eq!(
            m(press("r", true, false), Context::Other),
            Some(Action::Shortcut(ShortcutId::Reply))
        );
        assert_eq!(m(press("r", true, false), Context::Terminal), None);
        assert_eq!(
            m(press("`", false, false), Context::Terminal),
            Some(Action::Shortcut(ShortcutId::Drawer))
        );
        // Ctrl+J toggles the drawer from the terminal and the chat alike (#207).
        for ctx in [Context::Terminal, Context::Chat, Context::Other] {
            assert_eq!(
                m(press("j", false, false), ctx),
                Some(Action::Shortcut(ShortcutId::DrawerAlt))
            );
        }
        let f6 = Press {
            key: "f6",
            ..Press::default()
        };
        assert_eq!(
            m(f6, Context::Terminal),
            Some(Action::Shortcut(ShortcutId::FocusNext))
        );
        assert_eq!(
            m(Press { shift: true, ..f6 }, Context::Chat),
            Some(Action::Shortcut(ShortcutId::FocusPrev))
        );
        assert_eq!(m(press("-", true, false), Context::Terminal), None);
        assert_eq!(
            m(press("-", false, false), Context::Other),
            Some(Action::UiZoom(-1))
        );
        assert_eq!(
            m(press("=", true, false), Context::Other),
            Some(Action::UiZoom(1))
        );
        assert_eq!(
            m(press("3", true, false), Context::Other),
            Some(Action::Workspace(2))
        );
        assert_eq!(
            m(press("left", false, true), Context::Other),
            Some(Action::Focus(Direction::Left))
        );
    }

    #[test]
    fn mac_uses_command_and_keeps_ctrl_for_the_terminal_but_the_drawer() {
        let k = keymap(&[], true);
        let cmd = Press {
            key: "n",
            ctrl: false,
            shift: true,
            alt: false,
            meta: true,
        };
        assert_eq!(
            match_shortcut(cmd, Context::Other, true, &k),
            Some(Action::Shortcut(ShortcutId::NewPane))
        );
        assert_eq!(
            match_shortcut(press("n", true, false), Context::Other, true, &k),
            None
        );
        assert_eq!(
            match_shortcut(press("`", false, false), Context::Terminal, true, &k),
            Some(Action::Shortcut(ShortcutId::Drawer))
        );
        let cmd_tick = Press {
            key: "`",
            meta: true,
            ..Press::default()
        };
        assert_eq!(match_shortcut(cmd_tick, Context::Other, true, &k), None);
        // ⌘J is the drawer's second chord; Ctrl+J stays the terminal's there.
        let cmd_j = Press {
            key: "j",
            meta: true,
            ..Press::default()
        };
        assert_eq!(
            match_shortcut(cmd_j, Context::Terminal, true, &k),
            Some(Action::Shortcut(ShortcutId::DrawerAlt))
        );
        assert_eq!(
            match_shortcut(press("j", false, false), Context::Terminal, true, &k),
            None
        );
        assert_eq!(binding_hint(&b("ctrl+Backquote"), true), "⌃`");
    }

    #[test]
    fn the_defaults_never_clash() {
        use ShortcutId as I;
        const MAC: bool = cfg!(target_os = "macos");
        for mac in [false, true] {
            let map = default_keymap();
            for (id, e) in &map {
                // The rail's places have the chord of the system this is built for.
                let place = (I::Projects as u8..=I::Usage as u8).contains(&(*id as u8));
                if let Some(c) = e.chord.as_ref().filter(|_| !place || mac == MAC) {
                    assert_eq!(binding_problem(c, *id, e.when, &map, mac), None, "{id}");
                }
            }
        }
    }

    #[test]
    fn rules_for_a_new_chord() {
        let all = default_keymap();
        let p = |raw: &str, id, when| binding_problem(&b(raw), id, when, &all, false);
        use ShortcutId as I;
        use ShortcutWhen as W;
        assert!(p("mod+KeyK", I::NewPane, W::Always)
            .unwrap()
            .contains("Shift or Alt"));
        assert_eq!(p("mod+KeyK", I::ForkChat, W::Chat), None);
        assert_eq!(
            p("mod+KeyF", I::ForkChat, W::NotTerminal).unwrap(),
            "Already used by Find in the chat."
        );
        assert_eq!(
            p("mod+shift+KeyW", I::Palette, W::Always).unwrap(),
            "Already used by Close pane."
        );
        assert_eq!(
            p("mod+shift+Digit4", I::Palette, W::Always).unwrap(),
            "Reserved for switching projects."
        );
        assert!(p("mod+shift+KeyR", I::NewPane, W::Always)
            .unwrap()
            .contains("replying"));
        assert_eq!(p("mod+shift+KeyR", I::Reply, W::NotTerminal), None);
        assert!(p("mod+KeyC", I::ForkChat, W::Chat)
            .unwrap()
            .contains("editing"));
        assert_eq!(p("F7", I::ToggleSidebar, W::Always), None);
        assert!(p("shift+KeyK", I::ToggleSidebar, W::Chat)
            .unwrap()
            .contains("key alone"));
        assert!(
            binding_problem(&b("mod+KeyQ"), I::ForkChat, W::Chat, &all, true)
                .unwrap()
                .contains("macOS")
        );
    }

    #[test]
    fn alt_and_a_digit_go_to_a_place() {
        use ShortcutId as I;
        let k = keymap(&[], false);
        let alt = |key| Press {
            key,
            alt: true,
            ..Press::default()
        };
        let place = |key, at| match_shortcut(alt(key), at, false, &k);
        if !cfg!(target_os = "macos") {
            for (key, id) in [
                ("1", I::Projects),
                ("2", I::Scheduled),
                ("3", I::Running),
                ("4", I::Usage),
            ] {
                assert_eq!(place(key, Context::Chat), Some(Action::Shortcut(id)));
                // A terminal keeps it.
                assert_eq!(place(key, Context::Terminal), None);
            }
        }
        assert!(binding_from_press(alt("5"), false).is_some());
        assert!(binding_from_press(alt("5"), true).is_none());
    }

    #[test]
    fn alt_arrows_move_projects() {
        use ShortcutId as I;
        let k = keymap(&[], false);
        let alt = |key| Press {
            key,
            alt: true,
            ..Press::default()
        };
        assert_eq!(
            match_shortcut(alt("up"), Context::Chat, false, &k),
            Some(Action::Shortcut(I::MoveProjectUp))
        );
        assert_eq!(
            match_shortcut(alt("down"), Context::Other, false, &k),
            Some(Action::Shortcut(I::MoveProjectDown))
        );
        // Ctrl+Alt+arrows still move the focus.
        assert_eq!(
            match_shortcut(press("up", false, true), Context::Other, false, &k),
            Some(Action::Focus(Direction::Up))
        );
        // Recorded in Settings: Alt+↑ needs no Ctrl; a plain arrow is still typing.
        let rec = binding_from_press(alt("up"), false).unwrap();
        assert_eq!(format_binding(&rec), "alt+ArrowUp");
        assert_eq!(binding_hint(&rec, false), "Alt+↑");
        assert_eq!(binding_hint(&rec, true), "⌥↑");
        assert!(binding_from_press(
            Press {
                key: "up",
                ..Press::default()
            },
            false
        )
        .is_none());
        let all = default_keymap();
        assert_eq!(
            binding_problem(
                &b("alt+ArrowLeft"),
                I::MoveProjectUp,
                ShortcutWhen::Always,
                &all,
                false
            ),
            None
        );
        assert_eq!(
            binding_problem(
                &b("alt+ArrowDown"),
                I::MoveProjectUp,
                ShortcutWhen::Always,
                &all,
                false
            )
            .unwrap(),
            "Already used by Move the focused project down."
        );
        let saved = [(
            I::MoveProjectUp,
            ShortcutSetting::Chord("mod+shift+KeyU".into()),
        )];
        let k = keymap(&saved, false);
        assert_eq!(entry(&k, I::MoveProjectUp).chord, Some(b("mod+shift+KeyU")));
        assert_eq!(match_shortcut(alt("up"), Context::Other, false, &k), None);
    }

    #[test]
    fn saved_keys_old_and_new() {
        use ShortcutId as I;
        let k = keymap(
            &[
                (I::NewPane, ShortcutSetting::Chord("mod+alt+KeyT".into())),
                (I::Diff, ShortcutSetting::Chord("mod+KeyD".into())),
                (
                    I::Stash,
                    ShortcutSetting::Entry {
                        chord: None,
                        when: ShortcutWhen::Chat,
                    },
                ),
                (
                    I::Find,
                    ShortcutSetting::Entry {
                        chord: Some("mod+KeyG".into()),
                        when: ShortcutWhen::NotTerminal,
                    },
                ),
            ],
            false,
        );
        assert_eq!(entry(&k, I::NewPane).chord, Some(b("mod+alt+KeyT")));
        // A plain chord in a terminal is refused: Diff keeps its default.
        assert_eq!(entry(&k, I::Diff), default_entry(I::Diff));
        assert_eq!(entry(&k, I::Stash).chord, None);
        assert_eq!(
            match_shortcut(press("g", false, false), Context::Other, false, &k),
            Some(Action::Shortcut(I::Find))
        );
        assert_eq!(
            match_shortcut(press("s", false, false), Context::Chat, false, &k),
            None
        );
        // Two commands that swapped keys both keep them.
        let k = keymap(
            &[
                (I::Palette, ShortcutSetting::Chord("mod+shift+KeyN".into())),
                (I::NewPane, ShortcutSetting::Chord("mod+shift+KeyP".into())),
            ],
            false,
        );
        assert_eq!(
            match_shortcut(press("n", true, false), Context::Other, false, &k),
            Some(Action::Shortcut(I::Palette))
        );
    }

    #[test]
    fn recording_and_keys() {
        let rec = |key, shift, alt| binding_from_press(press(key, shift, alt), false);
        assert_eq!(rec("t", false, true), Some(b("mod+alt+KeyT")));
        let slash = rec("?", false, false).unwrap();
        assert!(slash.shift && slash.code == "Slash");
        // Arrows (but Alt+arrow), Minus and lone modifiers can't be bound; neither can a
        // plain letter.
        assert_eq!(rec("left", true, false), None);
        assert_eq!(rec("-", true, false), None);
        assert_eq!(rec("shift", true, false), None);
        let plain = Press {
            key: "n",
            shift: true,
            ..Press::default()
        };
        assert_eq!(binding_from_press(plain, false), None);
        let f6 = Press {
            key: "f6",
            shift: true,
            ..Press::default()
        };
        assert_eq!(binding_from_press(f6, false), Some(b("shift+F6")));
        let mac_ctrl = Press {
            key: "`",
            ctrl: true,
            ..Press::default()
        };
        assert_eq!(
            binding_from_press(mac_ctrl, true),
            Some(b("ctrl+Backquote"))
        );
        let s = default_entry(ShortcutId::Shortcuts).chord.unwrap();
        assert_eq!(binding_keys(&s, false), ["Ctrl", "Shift", "/"]);
        assert_eq!(binding_hint(&s, true), "⌘⇧/");
        assert_eq!(format_binding(&b("mod+shift+KeyW")), "mod+shift+KeyW");
        assert_eq!(format_binding(&b("shift+F6")), "shift+F6");
        assert_eq!(parse_binding("alt+shift+KeyK"), None);
        assert_eq!(parse_binding("meta+KeyN"), None);
    }
}
