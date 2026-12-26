//! What the settings rows decide, apart from drawing: the keymap's groups and what a changed
//! key saves (`app/shortcuts.ts`), settings as a file (`lib/settings-backup.ts`), the snooze
//! menu's entries (`lib/snooze.ts`), the values of a `prefs` option, the dropdown's keys
//! (`Select.tsx`), the Model row's choices and auto-fill grid columns.

use beekumi_core::config::{parse_settings, Settings, ShortcutSetting};
use beekumi_core::prefs::{Pref, PREFS};
use beekumi_core::shortcuts::{chord_keys, default_entry, format_binding, same_chord, Entry};
use beekumi_core::types::{ShortcutId, ShortcutWhen};
use beekumi_i18n::{mark, t};
use serde_json::{json, Map, Value};

// ---- prefs ---------------------------------------------------------------------------------

/// An option's values in order (a pick), or None when it isn't one of several.
pub(crate) fn pref_values(key: &str) -> Option<Vec<Value>> {
    match PREFS.iter().find(|(k, _)| *k == key)?.1 {
        Pref::One(of) => Some(of.iter().map(|v| json!(v)).collect()),
        Pref::Num(_, of) => Some(of.iter().map(|v| json!(v)).collect()),
        _ => None,
    }
}

/// An int option's lowest and highest.
pub(crate) fn pref_range(key: &str) -> Option<(i64, i64)> {
    match PREFS.iter().find(|(k, _)| *k == key)?.1 {
        Pref::Int(min, max, _) => Some((min, max)),
        _ => None,
    }
}

/// A text option's default.
pub(crate) fn pref_default_text(key: &str) -> &'static str {
    match PREFS.iter().find(|(k, _)| *k == key).map(|(_, p)| *p) {
        Some(Pref::Text(_, d)) => d,
        _ => "",
    }
}

/// A text option's longest (UTF-16 units, as the schema counts).
pub(crate) fn pref_max_text(key: &str) -> usize {
    match PREFS.iter().find(|(k, _)| *k == key).map(|(_, p)| *p) {
        Some(Pref::Text(max, _)) => max,
        _ => 0,
    }
}

/// What a pick shows for value `i`: its label, else the value itself.
pub(crate) fn pick_label(labels: &[&'static str], values: &[Value], i: usize) -> String {
    labels
        .get(i)
        .map(|l| beekumi_i18n::tr(l).to_string())
        .unwrap_or_else(|| match &values[i] {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        })
}

/// A typed time for quiet hours: "7:05" → "07:05"; None when it isn't a time of day.
pub(crate) fn clock_time(text: &str) -> Option<String> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.trim().len() <= 5).then(|| format!("{h:02}:{m:02}"))
}

// ---- keymap --------------------------------------------------------------------------------

pub(crate) const SHORTCUT_GROUPS: &[&str] = &[
    mark!("App"),
    mark!("Chat"),
    mark!("Terminal"),
    mark!("Panels"),
];

/// Where a command is listed (`COMMANDS[id].group`).
pub(crate) fn shortcut_group(id: ShortcutId) -> &'static str {
    use ShortcutId as I;
    match id {
        I::Palette
        | I::SearchChats
        | I::NewPane
        | I::NewChat
        | I::ClosePane
        | I::NextApproval
        | I::Settings
        | I::Shortcuts
        | I::Feedback
        | I::MoveProjectUp
        | I::MoveProjectDown => mark!("App"),
        I::Find
        | I::Stash
        | I::Voice
        | I::Reply
        | I::PinChat
        | I::SettleChat
        | I::ForkChat
        | I::SideChat
        | I::ReadAloud => "Chat",
        I::Drawer | I::DrawerAlt => "Terminal",
        I::Diff
        | I::ToggleSidebar
        | I::ToggleZoom
        | I::NextTab
        | I::PrevTab
        | I::FocusNext
        | I::FocusPrev
        | I::Projects
        | I::Scheduled
        | I::Running
        | I::Usage => mark!("Panels"),
    }
}

/// The order commands are listed in (`COMMANDS`).
pub(crate) const SHORTCUT_ORDER: &[ShortcutId] = &[
    ShortcutId::Palette,
    ShortcutId::SearchChats,
    ShortcutId::NewPane,
    ShortcutId::NewChat,
    ShortcutId::ClosePane,
    ShortcutId::NextApproval,
    ShortcutId::Settings,
    ShortcutId::Shortcuts,
    ShortcutId::Feedback,
    ShortcutId::MoveProjectUp,
    ShortcutId::MoveProjectDown,
    ShortcutId::Find,
    ShortcutId::Stash,
    ShortcutId::Voice,
    ShortcutId::Reply,
    ShortcutId::PinChat,
    ShortcutId::SettleChat,
    ShortcutId::ForkChat,
    ShortcutId::SideChat,
    ShortcutId::ReadAloud,
    ShortcutId::Drawer,
    ShortcutId::DrawerAlt,
    ShortcutId::Diff,
    ShortcutId::ToggleSidebar,
    ShortcutId::Projects,
    ShortcutId::Scheduled,
    ShortcutId::Running,
    ShortcutId::Usage,
    ShortcutId::ToggleZoom,
    ShortcutId::NextTab,
    ShortcutId::PrevTab,
    ShortcutId::FocusNext,
    ShortcutId::FocusPrev,
];

pub(crate) const WHENS: &[ShortcutWhen] = &[
    ShortcutWhen::Always,
    ShortcutWhen::Chat,
    ShortcutWhen::Terminal,
    ShortcutWhen::NotTerminal,
];

pub(crate) fn when_label(w: ShortcutWhen) -> &'static str {
    match w {
        ShortcutWhen::Always => t!("Anywhere"),
        ShortcutWhen::Chat => t!("In a chat"),
        ShortcutWhen::Terminal => t!("In a terminal"),
        ShortcutWhen::NotTerminal => t!("Not in a terminal"),
    }
}

/// Keys no setting changes (`fixedRows`).
pub(crate) fn fixed_rows(mac: bool) -> Vec<(&'static str, &'static str, Vec<String>)> {
    vec![
        (
            t!("Focus pane left / up / right / down"),
            mark!("Panels"),
            chord_keys(&["mod", "alt", "←", "↑", "→", "↓"], mac),
        ),
        (
            t!("Switch project"),
            mark!("Panels"),
            chord_keys(&["mod", "shift", "1", "…", "9"], mac),
        ),
        (
            t!("Move the focused project up / down"),
            mark!("Panels"),
            chord_keys(&["alt", "↑", "/", "↓"], mac),
        ),
        (
            t!("Zoom the app in / out / reset"),
            mark!("App"),
            chord_keys(&["mod", "+", "-", "0"], mac),
        ),
        (
            t!("New line in claude"),
            "Terminal",
            vec!["Shift".into(), "Enter".into()],
        ),
        (
            t!("Copy / paste in a terminal"),
            "Terminal",
            if mac {
                ["⌘", "C", "/", "V"].map(String::from).to_vec()
            } else {
                ["Ctrl", "Shift", "C", "/", "V"].map(String::from).to_vec()
            },
        ),
    ]
}

/// Every word of the query somewhere in the text, any order, any case (`matches`).
pub(crate) fn matches(query: &str, text: &str) -> bool {
    let hay = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| hay.contains(w))
}

/// What `settings.shortcuts` keeps for a command (`settingFor`): nothing when it is its
/// default, the plain chord when only the keys changed, else `{ chord, when }`.
pub(crate) fn setting_for(id: ShortcutId, entry: &Entry, mac: bool) -> Option<ShortcutSetting> {
    let d = default_entry(id);
    let same_keys = match (&entry.chord, &d.chord) {
        (Some(a), Some(b)) => same_chord(a, b, mac),
        (None, None) => true,
        _ => false,
    };
    if same_keys && entry.when == d.when {
        return None;
    }
    let chord = if same_keys {
        d.chord
    } else {
        entry.chord.clone()
    };
    match (&chord, entry.when == d.when) {
        (Some(c), true) => Some(ShortcutSetting::Chord(format_binding(c))),
        _ => Some(ShortcutSetting::Entry {
            chord: chord.as_ref().map(format_binding),
            when: entry.when,
        }),
    }
}

// ---- settings as a file --------------------------------------------------------------------

/// Looks, options and shortcuts; never logins, accounts, projects, paths or permissions.
const BACKUP_KEYS: &[&str] = &[
    "fontFamily",
    "fontSize",
    "uiZoom",
    "theme",
    "themeDark",
    "themeLight",
    "accent",
    "terminalPalette",
    "checkUpdatesOnLaunch",
    "notifyPanes",
    "autoSwitchMode",
    "autoSwitchAt",
    "gpuTerminal",
    "onWindowClose",
    "chatModel",
    "chatEffort",
    "shortcuts",
    SAVED,
    "prefs",
];

/// Saved prompts and commands (#279): the user's own texts, so an import adds to them and a
/// reset leaves them.
const SAVED: &str = "savedPrompts";

/// Of `prefs`: a path, and what changes the computer's own start.
const OWN_PREFS: &[&str] = &["worktreeFolder", "openAtLogin", "startInTray"];

fn settings_value(s: &Settings) -> Map<String, Value> {
    match serde_json::to_value(s) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// The keys a backup carries; `keep`: this computer's own options come from there.
fn pick(from: &Map<String, Value>, keep: Option<&Settings>) -> Map<String, Value> {
    let mut out: Map<String, Value> = BACKUP_KEYS
        .iter()
        .filter_map(|k| from.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect();
    if let Some(Value::Object(prefs)) = out.get_mut("prefs") {
        for k in OWN_PREFS {
            match keep.and_then(|s| s.prefs.get(*k)) {
                Some(v) => {
                    prefs.insert(k.to_string(), v.clone());
                }
                None => {
                    prefs.remove(*k);
                }
            }
        }
    }
    out
}

pub(crate) fn export_settings(s: &Settings) -> String {
    let doc = json!({ "beekumiSettings": 1, "settings": pick(&settings_value(s), None) });
    format!(
        "{}\n",
        serde_json::to_string_pretty(&doc).unwrap_or_default()
    )
}

/// The settings a backup holds over the current ones, or what is wrong with it.
pub(crate) fn import_settings(text: &str, current: &Settings) -> Result<Settings, String> {
    let not_backup = || t!("That file is not a settings backup.").to_string();
    let raw: Value = serde_json::from_str(text).map_err(|_| not_backup())?;
    // `wraithgridSettings`: a backup from when the app had that name.
    let mark = raw
        .get("beekumiSettings")
        .unwrap_or(&raw["wraithgridSettings"]);
    let from = match (mark, &raw["settings"]) {
        (v, Value::Object(from)) if v == &json!(1) => from,
        _ => return Err(not_backup()),
    };
    let mut next = settings_value(current);
    next.extend(pick(from, Some(current)));
    let mut next = parse_settings(&Value::Object(next))
        .map_err(|_| t!("Some settings in that file are not valid.").to_string())?;
    let imported = std::mem::take(&mut next.saved_prompts);
    next.saved_prompts = beekumi_core::saved::merge(current.saved_prompts.clone(), imported)?;
    Ok(next)
}

/// Every option back to its default; accounts, folders, projects, paths and permissions stay.
pub(crate) fn reset_settings(current: &Settings) -> Settings {
    let fresh = settings_value(&Settings::default());
    let mut next = settings_value(current);
    next.extend(pick(&fresh, Some(current)));
    next.insert(SAVED.into(), json!(current.saved_prompts));
    parse_settings(&Value::Object(next)).unwrap_or_else(|_| current.clone())
}

// ---- snooze menu ---------------------------------------------------------------------------

pub(crate) const SNOOZE_PRESETS_MAX: usize = 8;

fn snooze_entry_ok(s: &str) -> bool {
    let time = |t: &str| clock_time(t).is_some() && t.contains(':');
    if let Some(n) = s.strip_suffix('m').or_else(|| s.strip_suffix('h')) {
        let n = n.trim_end();
        if !n.is_empty() && n.len() <= 4 && n.chars().all(|c| c.is_ascii_digit()) {
            let n: u64 = n.parse().unwrap_or(0);
            let ms = n * if s.ends_with('m') { 60_000 } else { 3_600_000 };
            return n >= 1 && ms <= 7 * 86_400_000;
        }
    }
    if time(s) {
        return true;
    }
    match s.split_once(' ') {
        Some((day, t)) => {
            ["tomorrow", "sun", "mon", "tue", "wed", "thu", "fri", "sat"].contains(&day)
                && time(t.trim_start())
        }
        None => false,
    }
}

/// The entries the snooze menu leaves out (`parseSnoozePresets().ignored`): not one of the
/// forms, or past the first eight.
pub(crate) fn snooze_ignored(text: &str) -> Vec<String> {
    let mut kept = 0;
    let mut ignored = vec![];
    for raw in text.split(',') {
        let id = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if id.is_empty() {
            continue;
        }
        if snooze_entry_ok(&id) && kept < SNOOZE_PRESETS_MAX {
            kept += 1;
        } else {
            ignored.push(raw.trim().to_string());
        }
    }
    ignored
}

// ---- The dropdown's keys (`Select.tsx`) ---------------------------------------------------

/// What a key does to a dropdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickStep {
    /// Open it (if shut) with this option lit.
    Show(usize),
    /// Choose this option and shut it.
    Choose(usize),
    /// Shut it, choosing nothing.
    Close,
}

/// A key pressed on a dropdown (`Select.tsx` onKeyDown): ↑/↓ open it on the chosen option,
/// then move round the list; Home/End go to the ends; Enter or Space opens it, then chooses
/// the lit one; Esc and Tab shut it; a letter lights the next option starting with it after
/// the lit one (the chosen one while shut), round the list. `key` is GPUI's key name, `typed`
/// what it types (`key_char`), `plain` no Ctrl/Alt/Cmd held. None: the key is not the
/// dropdown's (Esc while shut closes the page; Tab still moves on).
pub(crate) fn pick_key(
    key: &str,
    typed: Option<&str>,
    plain: bool,
    open: bool,
    active: usize,
    chosen: Option<usize>,
    labels: &[String],
) -> Option<PickStep> {
    let n = labels.len();
    if n == 0 {
        return (open && matches!(key, "escape" | "tab")).then_some(PickStep::Close);
    }
    let start = chosen.unwrap_or(0).min(n - 1);
    let active = active.min(n - 1);
    match key {
        "escape" | "tab" => open.then_some(PickStep::Close),
        "down" | "up" if !open => Some(PickStep::Show(start)),
        "down" => Some(PickStep::Show((active + 1) % n)),
        "up" => Some(PickStep::Show((active + n - 1) % n)),
        "home" => Some(PickStep::Show(0)),
        "end" => Some(PickStep::Show(n - 1)),
        "enter" | "space" if !plain => None,
        "enter" | "space" if open => Some(PickStep::Choose(active)),
        "enter" | "space" => Some(PickStep::Show(start)),
        _ => {
            let mut chars = typed?.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            if !plain || c.is_control() || c.is_whitespace() {
                return None;
            }
            let from = if open {
                active + 1
            } else {
                chosen.map_or(0, |c| c + 1)
            };
            let want: String = c.to_lowercase().collect();
            (0..n)
                .map(|i| (from + i) % n)
                .find(|&i| labels[i].to_lowercase().starts_with(&want))
                .map(PickStep::Show)
        }
    }
}

/// The Model row's choices (`ModelRow`): Account default, then the account's own models as its
/// CLI reported them (else claude's aliases), never its `default` entry; a model saved that
/// is not among them stays at the end. (value, label) pairs; None is the account default.
pub(crate) fn model_options(
    reported: Option<&[(String, String)]>,
    saved: Option<&str>,
) -> Vec<(Option<String>, String)> {
    const FALLBACK: [(&str, &str); 3] =
        [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];
    let models: Vec<(String, String)> = match reported {
        Some(r) if !r.is_empty() => r.to_vec(),
        _ => FALLBACK
            .iter()
            .map(|(v, l)| (v.to_string(), l.to_string()))
            .collect(),
    };
    let mut out = vec![(None, t!("Account default").to_string())];
    for (v, l) in models {
        if v != "default" && !out.iter().any(|(x, _)| x.as_deref() == Some(v.as_str())) {
            out.push((Some(v), l));
        }
    }
    if let Some(m) = saved.filter(|m| !out.iter().any(|(x, _)| x.as_deref() == Some(*m))) {
        out.push((Some(m.to_string()), m.to_string()));
    }
    out
}

/// Columns of a CSS grid `repeat(auto-fill, minmax(min, 1fr))` with `gap` in `width`; with
/// `items` (auto-fit) no more than there are items, so a few stretch across.
pub(crate) fn grid_cols(width: f32, min: f32, gap: f32, items: Option<usize>) -> u16 {
    let fit = ((width + gap) / (min + gap)).floor().max(1.) as usize;
    let fit = items.map_or(fit, |n| fit.min(n.max(1)));
    fit.min(u16::MAX as usize) as u16
}

#[cfg(test)]
mod pick_tests {
    use super::*;

    #[test]
    fn dropdown_keys_move_choose_and_type_ahead_as_select_tsx() {
        let l: Vec<String> = [
            "Ask each time",
            "Keep agents running",
            "Stop agents and quit",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let k = |key: &str, open: bool, active: usize, chosen: Option<usize>| {
            pick_key(key, None, true, open, active, chosen, &l)
        };
        // Shut: arrows and Enter open it on the chosen option; Esc and Tab are not its own.
        assert_eq!(k("down", false, 0, Some(1)), Some(PickStep::Show(1)));
        assert_eq!(k("up", false, 0, None), Some(PickStep::Show(0)));
        assert_eq!(k("enter", false, 0, Some(2)), Some(PickStep::Show(2)));
        assert_eq!(k("escape", false, 0, Some(2)), None);
        assert_eq!(k("tab", false, 0, Some(2)), None);
        // Open: round the list, the ends, choose, shut.
        assert_eq!(k("down", true, 2, None), Some(PickStep::Show(0)));
        assert_eq!(k("up", true, 0, None), Some(PickStep::Show(2)));
        assert_eq!(k("home", true, 2, None), Some(PickStep::Show(0)));
        assert_eq!(k("end", false, 0, None), Some(PickStep::Show(2)));
        assert_eq!(k("enter", true, 1, Some(0)), Some(PickStep::Choose(1)));
        assert_eq!(k("space", true, 2, Some(0)), Some(PickStep::Choose(2)));
        assert_eq!(k("escape", true, 1, None), Some(PickStep::Close));
        assert_eq!(k("tab", true, 1, None), Some(PickStep::Close));
        assert_eq!(k("left", true, 1, None), None);
        // Ctrl+Enter is not a pick.
        assert_eq!(pick_key("enter", None, false, true, 1, None, &l), None);
    }

    #[test]
    fn type_ahead_finds_the_next_option_with_that_letter() {
        let l: Vec<String> = ["Default", "Sonnet", "Opus", "Sonnet 1M", "Haiku"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t = |c: &str, open: bool, active: usize, chosen: Option<usize>| {
            pick_key(c, Some(c), true, open, active, chosen, &l)
        };
        // Shut: after the chosen one, round the list; any case.
        assert_eq!(t("s", false, 0, Some(0)), Some(PickStep::Show(1)));
        assert_eq!(t("S", false, 0, Some(1)), Some(PickStep::Show(3)));
        assert_eq!(t("s", false, 0, Some(3)), Some(PickStep::Show(1)));
        assert_eq!(t("d", false, 0, None), Some(PickStep::Show(0)));
        // Open: after the lit one.
        assert_eq!(t("s", true, 1, Some(0)), Some(PickStep::Show(3)));
        assert_eq!(t("h", true, 4, None), Some(PickStep::Show(4)));
        // No option with it, more than one character, or a modifier held: not taken.
        assert_eq!(t("z", true, 0, None), None);
        assert_eq!(pick_key("a", Some("ab"), true, true, 0, None, &l), None);
        assert_eq!(pick_key("s", Some("s"), false, true, 0, None, &l), None);
        // An empty list takes nothing but closing.
        assert_eq!(pick_key("down", None, true, false, 0, None, &[]), None);
        assert_eq!(
            pick_key("escape", None, true, true, 0, None, &[]),
            Some(PickStep::Close)
        );
        // Out-of-range positions stay in the list.
        assert_eq!(
            pick_key("down", None, true, true, 9, Some(9), &l),
            Some(PickStep::Show(0))
        );
    }

    #[test]
    fn models_are_the_accounts_own_else_claudes_aliases() {
        let fallback = model_options(None, None);
        let values: Vec<_> = fallback.iter().map(|(v, _)| v.as_deref()).collect();
        assert_eq!(
            values,
            vec![None, Some("opus"), Some("sonnet"), Some("haiku")]
        );
        assert_eq!(fallback[0].1, "Account default");
        assert_eq!(model_options(Some(&[]), None), fallback);
        let reported = vec![
            ("default".to_string(), "Default (recommended)".to_string()),
            ("opus".to_string(), "Opus 4.5".to_string()),
            ("sonnet[1m]".to_string(), "Sonnet (1M context)".to_string()),
            ("opus".to_string(), "Opus again".to_string()),
        ];
        let got = model_options(Some(&reported), Some("my-model"));
        assert_eq!(
            got,
            vec![
                (None, "Account default".to_string()),
                (Some("opus".to_string()), "Opus 4.5".to_string()),
                (
                    Some("sonnet[1m]".to_string()),
                    "Sonnet (1M context)".to_string()
                ),
                (Some("my-model".to_string()), "my-model".to_string()),
            ]
        );
        // A saved model that is listed is not added twice.
        assert_eq!(model_options(Some(&reported), Some("opus")).len(), 3);
    }

    #[test]
    fn grid_columns_follow_auto_fill_and_auto_fit() {
        // `minmax(150px, 1fr)`, gap 14, in a 720px column: 4 (4×150 + 3×14 = 642 ≤ 720).
        assert_eq!(grid_cols(720., 150., 14., None), 4);
        assert_eq!(grid_cols(600., 150., 14., None), 3);
        assert_eq!(grid_cols(100., 150., 14., None), 1);
        assert_eq!(grid_cols(0., 220., 12., None), 1);
        // auto-fit: never more columns than items.
        assert_eq!(grid_cols(720., 128., 6., Some(3)), 3);
        assert_eq!(grid_cols(720., 128., 6., Some(9)), 5);
        assert_eq!(grid_cols(720., 128., 6., Some(0)), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use beekumi_core::shortcuts::parse_binding;
    use core::prelude::v1::test;

    fn entry(chord: Option<&str>, when: ShortcutWhen) -> Entry {
        Entry {
            chord: chord.and_then(parse_binding),
            when,
        }
    }

    #[test]
    fn a_changed_key_saves_only_what_differs() {
        let d = default_entry(ShortcutId::NewPane);
        assert_eq!(setting_for(ShortcutId::NewPane, &d, false), None);
        assert_eq!(
            setting_for(
                ShortcutId::NewPane,
                &entry(Some("mod+shift+KeyY"), ShortcutWhen::Always),
                false
            ),
            Some(ShortcutSetting::Chord("mod+shift+KeyY".into()))
        );
        assert_eq!(
            setting_for(
                ShortcutId::NewPane,
                &entry(Some("mod+shift+KeyN"), ShortcutWhen::Chat),
                false
            ),
            Some(ShortcutSetting::Entry {
                chord: Some("mod+shift+KeyN".into()),
                when: ShortcutWhen::Chat
            })
        );
        // No key at all.
        assert_eq!(
            setting_for(
                ShortcutId::NewPane,
                &entry(None, ShortcutWhen::Always),
                false
            ),
            Some(ShortcutSetting::Entry {
                chord: None,
                when: ShortcutWhen::Always
            })
        );
        // A palette action without a default key, given one.
        assert_eq!(
            setting_for(
                ShortcutId::PinChat,
                &entry(Some("mod+shift+KeyK"), ShortcutWhen::Always),
                false
            ),
            Some(ShortcutSetting::Chord("mod+shift+KeyK".into()))
        );
    }

    #[test]
    fn every_command_is_listed_once_in_a_known_group() {
        assert_eq!(SHORTCUT_ORDER.len(), ShortcutId::ALL.len());
        for id in ShortcutId::ALL {
            assert_eq!(SHORTCUT_ORDER.iter().filter(|i| *i == id).count(), 1);
            assert!(SHORTCUT_GROUPS.contains(&shortcut_group(*id)));
        }
        assert!(fixed_rows(false)
            .iter()
            .all(|(_, g, _)| SHORTCUT_GROUPS.contains(g)));
        assert!(matches("zoom APP", "Zoom the app in / out"));
        assert!(!matches("zoom chat", "Zoom the app in / out"));
    }

    #[test]
    fn backups_carry_looks_and_options_but_not_paths() {
        let mut s = Settings {
            font_size: 15,
            default_cwd: "~/work".into(),
            ..Settings::default()
        };
        s.prefs.insert("clock".into(), json!("24h"));
        s.prefs.insert("worktreeFolder".into(), json!("~/wt"));
        let text = export_settings(&s);
        assert!(text.contains("\"fontSize\": 15"));
        assert!(!text.contains("defaultCwd"));
        assert!(!text.contains("worktreeFolder"));

        let mut here = Settings {
            default_cwd: "~/here".into(),
            ..Settings::default()
        };
        here.prefs.insert("worktreeFolder".into(), json!("~/mine"));
        let back = import_settings(&text, &here).unwrap();
        assert_eq!(back.font_size, 15);
        assert_eq!(back.default_cwd, "~/here");
        assert_eq!(back.prefs["clock"], "24h");
        assert_eq!(back.prefs["worktreeFolder"], "~/mine");

        assert!(import_settings("{}", &here).is_err());
        assert!(import_settings("nope", &here).is_err());
        let bad = r#"{"beekumiSettings":1,"settings":{"fontSize":99}}"#;
        assert_eq!(
            import_settings(bad, &here).unwrap_err(),
            "Some settings in that file are not valid."
        );
    }

    #[test]
    fn saved_prompts_are_in_a_backup_added_by_an_import_and_kept_by_a_reset() {
        use beekumi_core::saved::{SavedItem, SavedKind};
        let item = |id: &str, text: &str| SavedItem {
            id: id.into(),
            name: id.into(),
            kind: SavedKind::Prompt,
            text: text.into(),
            project: None,
            send: true,
        };
        let with = |list| Settings {
            saved_prompts: list,
            ..Settings::default()
        };
        let text = export_settings(&with(vec![item("a", "new {{branch}}"), item("b", "b")]));
        let here = with(vec![item("a", "old"), item("mine", "m")]);
        let back = import_settings(&text, &here).unwrap();
        assert_eq!(
            back.saved_prompts,
            [
                item("a", "new {{branch}}"),
                item("mine", "m"),
                item("b", "b")
            ]
        );
        // A backup from before there were any changes nothing.
        let old = r#"{"beekumiSettings":1,"settings":{"fontSize":15}}"#;
        let back = import_settings(old, &here).unwrap();
        assert_eq!(back.saved_prompts, here.saved_prompts);
        assert_eq!(reset_settings(&here).saved_prompts, here.saved_prompts);
    }

    #[test]
    fn reset_keeps_paths_and_this_computers_own_options() {
        let mut s = Settings {
            font_size: 18,
            default_cwd: "~/x".into(),
            ..Settings::default()
        };
        s.prefs.insert("clock".into(), json!("12h"));
        s.prefs.insert("openAtLogin".into(), json!(true));
        let r = reset_settings(&s);
        assert_eq!(r.font_size, Settings::default().font_size);
        assert_eq!(r.default_cwd, "~/x");
        assert_eq!(r.prefs["clock"], "locale");
        assert_eq!(r.prefs["openAtLogin"], true);
    }

    #[test]
    fn snooze_entries_outside_the_forms_are_left_out() {
        assert!(snooze_ignored("1h, 18:00, tomorrow 09:00, mon 09:00").is_empty());
        assert_eq!(
            snooze_ignored("30m, soon, 25:00, fri 9:30, 9999h"),
            vec!["soon", "25:00", "9999h"]
        );
        let many = "1m, 2m, 3m, 4m, 5m, 6m, 7m, 8m, 9m";
        assert_eq!(snooze_ignored(many), vec!["9m"]);
    }

    #[test]
    fn picks_and_times() {
        let v = pref_values("clock").unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(pick_label(&["System"], &v, 0), "System");
        assert_eq!(pick_label(&["System"], &v, 2), "24h");
        assert_eq!(pref_values("contrast"), None);
        assert_eq!(pref_range("contrast"), Some((50, 200)));
        assert_eq!(clock_time("7:05").as_deref(), Some("07:05"));
        assert_eq!(clock_time("24:00"), None);
        assert_eq!(clock_time("ab"), None);
        assert_eq!(pref_max_text("branchPrefix"), 40);
    }
}
