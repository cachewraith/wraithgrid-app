//! What the settings rows decide, apart from drawing: the keymap's groups and what a changed
//! key saves (`app/shortcuts.ts`), settings as a file (`lib/settings-backup.ts`), the snooze
//! menu's entries (`lib/snooze.ts`) and the values of a `prefs` option.

use serde_json::{json, Map, Value};
use wraithgrid_core::config::{parse_settings, Settings, ShortcutSetting};
use wraithgrid_core::prefs::{Pref, PREFS};
use wraithgrid_core::shortcuts::{chord_keys, default_entry, format_binding, same_chord, Entry};
use wraithgrid_core::types::{ShortcutId, ShortcutWhen};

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
pub(crate) fn pick_label(labels: &[&str], values: &[Value], i: usize) -> String {
    labels
        .get(i)
        .map(|l| l.to_string())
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

pub(crate) const SHORTCUT_GROUPS: &[&str] = &["App", "Chat", "Terminal", "Panels"];

/// Where a command is listed (`COMMANDS[id].group`).
pub(crate) fn shortcut_group(id: ShortcutId) -> &'static str {
    use ShortcutId as I;
    match id {
        I::Palette
        | I::NewPane
        | I::NewChat
        | I::ClosePane
        | I::NextApproval
        | I::Settings
        | I::Shortcuts
        | I::Feedback
        | I::MoveProjectUp
        | I::MoveProjectDown => "App",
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
        I::Diff | I::ToggleSidebar | I::ToggleZoom | I::FocusNext | I::FocusPrev => "Panels",
    }
}

/// The order commands are listed in (`COMMANDS`).
pub(crate) const SHORTCUT_ORDER: &[ShortcutId] = &[
    ShortcutId::Palette,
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
    ShortcutId::ToggleZoom,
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
        ShortcutWhen::Always => "Anywhere",
        ShortcutWhen::Chat => "In a chat",
        ShortcutWhen::Terminal => "In a terminal",
        ShortcutWhen::NotTerminal => "Not in a terminal",
    }
}

/// Keys no setting changes (`fixedRows`).
pub(crate) fn fixed_rows(mac: bool) -> Vec<(&'static str, &'static str, Vec<String>)> {
    vec![
        (
            "Focus pane left / up / right / down",
            "Panels",
            chord_keys(&["mod", "alt", "←", "↑", "→", "↓"], mac),
        ),
        (
            "Switch project",
            "Panels",
            chord_keys(&["mod", "shift", "1", "…", "9"], mac),
        ),
        (
            "Move the focused project up / down",
            "Panels",
            chord_keys(&["alt", "↑", "/", "↓"], mac),
        ),
        (
            "Zoom the app in / out / reset",
            "App",
            chord_keys(&["mod", "+", "-", "0"], mac),
        ),
        (
            "New line in claude",
            "Terminal",
            vec!["Shift".into(), "Enter".into()],
        ),
        (
            "Copy / paste in a terminal",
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
    "prefs",
];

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
    let doc = json!({ "wraithgridSettings": 1, "settings": pick(&settings_value(s), None) });
    format!(
        "{}\n",
        serde_json::to_string_pretty(&doc).unwrap_or_default()
    )
}

/// The settings a backup holds over the current ones, or what is wrong with it.
pub(crate) fn import_settings(text: &str, current: &Settings) -> Result<Settings, String> {
    let not_backup = || "That file is not a settings backup.".to_string();
    let raw: Value = serde_json::from_str(text).map_err(|_| not_backup())?;
    let from = match (&raw["wraithgridSettings"], &raw["settings"]) {
        (v, Value::Object(from)) if v == &json!(1) => from,
        _ => return Err(not_backup()),
    };
    let mut next = settings_value(current);
    next.extend(pick(from, Some(current)));
    parse_settings(&Value::Object(next))
        .map_err(|_| "Some settings in that file are not valid.".to_string())
}

/// Every option back to its default; accounts, folders, projects, paths and permissions stay.
pub(crate) fn reset_settings(current: &Settings) -> Settings {
    let fresh = settings_value(&Settings::default());
    let mut next = settings_value(current);
    next.extend(pick(&fresh, Some(current)));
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

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;
    use wraithgrid_core::shortcuts::parse_binding;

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
        let bad = r#"{"wraithgridSettings":1,"settings":{"fontSize":99}}"#;
        assert_eq!(
            import_settings(bad, &here).unwrap_err(),
            "Some settings in that file are not valid."
        );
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
