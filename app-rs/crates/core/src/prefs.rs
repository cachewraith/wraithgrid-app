//! The options of the settings screen (#174): the same table as src/shared/prefs.ts
//! (tests/unit/prefs.test.ts compares them). An unknown or invalid value falls back to its
//! default, so a config from another version always loads.
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug)]
pub enum Pref {
    Bool(bool),
    /// One of these; the first is the default.
    One(&'static [&'static str]),
    /// The default, and the numbers allowed.
    Num(i64, &'static [i64]),
    /// Lowest, highest, default.
    Int(i64, i64, i64),
    /// Longest (UTF-16 units, as zod counts), default.
    Text(usize, &'static str),
}
use Pref::*;

#[rustfmt::skip]
pub const PREFS: &[(&str, Pref)] = &[
    ("openAtLogin", Bool(false)),
    ("startInTray", Bool(false)),
    // "system", or a code of `wraithgrid_i18n::Lang::ALL` (a test compares them).
    ("language", One(&["system", "en", "km", "pt-BR", "id", "vi", "es", "fr", "de", "ja", "ko", "zh-CN"])),
    ("confirmCloseRunning", Bool(true)),
    ("keepAwake", Bool(false)),
    ("inAppToasts", Bool(false)),
    ("projectOrder", One(&["manual", "recent", "created"])),
    ("chatOrder", One(&["recent", "created"])),
    ("workingSection", Bool(false)),
    ("quitKey", One(&["direct", "hold", "double"])),
    ("confirmDeleteChat", Bool(true)),
    ("usageShows", One(&["used", "left"])),
    ("clock", One(&["locale", "12h", "24h"])),
    ("paneStyle", One(&["sheet", "cards"])),
    ("translucentMenus", Bool(false)),
    ("statusBar", Bool(false)),
    ("uiFont", One(&["theme", "Geist", "System", "Inter", "IBM Plex Sans", "Noto Sans"])),
    ("uiDensity", One(&["theme", "compact", "comfortable", "spacious"])),
    ("uiCorners", One(&["theme", "small", "medium", "large"])),
    ("uiMotion", One(&["theme", "on", "faster", "off"])),
    ("chatLayout", One(&["theme", "lane", "classic"])),
    ("showUsageCard", Bool(true)),
    ("showChatCounts", Bool(true)),
    ("sidebarStyle", One(&["list", "cards", "compact"])),
    ("contrast", Int(50, 200, 100)),
    ("chatWidth", One(&["comfortable", "wide", "full"])),
    ("effortDisplay", One(&["label", "bars"])),
    ("codeFont", One(&["theme", "JetBrains Mono", "System", "IBM Plex Mono", "Fira Code", "Cascadia Code"])),
    ("codeTextSize", Num(0, &[0, 11, 12, 13, 14, 15])),
    ("fontSmoothing", Bool(true)),
    ("notifyFinished", Bool(true)),
    ("notifyApproval", Bool(true)),
    ("notifyLogin", Bool(true)),
    ("notifyLimit", Bool(true)),
    ("notifySound", One(&["warm", "none", "soft", "chime"])),
    ("notifyVolume", Int(0, 100, 60)),
    ("notifyBackgroundOnly", Bool(false)),
    ("quietHours", One(&["off", "on"])),
    ("quietFrom", Text(5, "22:00")),
    ("quietTo", Text(5, "07:00")),
    ("sendWith", One(&["enter", "ctrl-enter", "ctrl-enter-multiline"])),
    ("whileWorking", One(&["steer", "queue"])),
    ("voiceLanguage", One(&["detect", "en", "km", "fr", "de", "es", "ja", "zh"])),
    ("chatTextSize", Num(0, &[0, 13, 14, 15, 16, 17])),
    ("thinkingView", One(&["collapsed", "hidden", "open"])),
    ("toolView", One(&["collapsed", "open"])),
    ("chatToolCalls", One(&["all", "hideSuccessful", "zen", "hideAll"])),
    ("wrapCode", Bool(false)),
    ("showTimes", Bool(false)),
    ("slashSkills", Bool(true)),
    ("projectMemory", Bool(true)),
    ("announce", One(&["status", "messages", "everything"])),
    ("titleStatus", Bool(false)),
    ("switchOrder", One(&["list", "room"])),
    ("warnAt", Num(80, &[0, 70, 80, 90])),
    ("mcpAddTo", One(&["ask", "all"])),
    ("mcpTimeout", Int(5, 120, 60)),
    ("modsAutoUpdate", Bool(false)),
    ("termLineHeight", Int(100, 200, 115)),
    ("termCursor", One(&["block", "bar", "underline"])),
    ("termBlink", Bool(true)),
    ("termScrollback", Num(5000, &[1000, 5000, 20000, 50000])),
    ("termCopyOnSelect", Bool(false)),
    ("termBell", One(&["off", "visual", "sound"])),
    ("branchPrefix", Text(40, "")),
    ("worktreeOnDelete", One(&["ask", "keep", "remove"])),
    ("worktreeFolder", Text(1024, "")),
    ("diffLayout", One(&["unified", "split"])),
    ("diffIgnoreWhitespace", Bool(false)),
    ("confirmPush", Bool(true)),
    ("draftAccount", Text(64, "")),
    ("draftModel", Text(100, "")),
    ("draftStyle", Text(500, "")),
    ("diffColors", One(&["red-green", "blue-orange"])),
    ("diffCollapsed", Bool(false)),
    ("openChangesAfterTurn", Bool(false)),
    ("filesAutosave", Bool(false)),
    ("newChatWhere", One(&["folder", "worktree"])),
    ("worktreeFromRemote", Bool(false)),
    ("worktreeSubmodules", One(&["none", "recursive", "top"])),
    ("worktreeCleanupDays", Num(0, &[0, 7, 30, 90])),
    ("snoozePresets", Text(200, "1h, 18:00, tomorrow 09:00, mon 09:00")),
    ("autoSettleDays", Num(0, &[0, 1, 3, 7, 14, 30])),
    ("atLimitNoAccount", One(&["stop", "resumeAtReset", "snoozeUntilReset"])),
    ("voiceTranslate", Bool(false)),
    ("voiceFillers", Bool(false)),
    ("voiceUnload", One(&["never", "2m", "5m", "15m", "1h"])),
    ("readSpeed", Num(100, &[80, 100, 125, 150])),
    ("readVoice", Text(100, "")),
    ("activity", One(&["balanced", "performance", "battery"])),
    ("cliArgsClaude", Text(1000, "")),
    ("cliArgsCodex", Text(1000, "")),
    ("cliArgsAgy", Text(1000, "")),
    ("cliArgsQwen", Text(1000, "")),
    ("cursorChat", Bool(false)),
    ("unpairIdleDays", Num(0, &[0, 30, 90])),
    ("usageKeepDays", Num(90, &[0, 30, 90, 365])),
    ("checkpointKeepDays", Num(0, &[0, 7, 30])),
    ("shareUsageStats", Bool(true)),
    ("channel", One(&["stable", "beta"])),
    ("backgroundDownload", Bool(false)),
    ("updateAlerts", One(&["notify", "bar", "off"])),
];

impl Pref {
    fn default_value(self) -> Value {
        match self {
            Bool(d) => d.into(),
            One(of) => of[0].into(),
            Num(d, _) | Int(_, _, d) => d.into(),
            Text(_, d) => d.into(),
        }
    }

    fn accepts(self, v: &Value) -> bool {
        match self {
            Bool(_) => v.is_boolean(),
            One(of) => v.as_str().is_some_and(|s| of.contains(&s)),
            Num(_, of) => v.as_i64().is_some_and(|n| of.contains(&n)),
            Int(min, max, _) => v.as_i64().is_some_and(|n| (min..=max).contains(&n)),
            Text(max, _) => v
                .as_str()
                .is_some_and(|s| s.encode_utf16().count() <= max && !s.contains('\0')),
        }
    }
}

/// Every option, with the saved value where it is allowed.
pub fn parse_prefs(raw: Option<&Value>) -> Map<String, Value> {
    PREFS
        .iter()
        .map(|(key, pref)| {
            let v = raw
                .and_then(|r| r.get(*key))
                .filter(|v| pref.accepts(v))
                .cloned()
                .unwrap_or_else(|| pref.default_value());
            ((*key).to_string(), v)
        })
        // Unset, these aren't written: config files without them stay as they were.
        .filter(|(k, v)| k != "cliArgsQwen" || v.as_str() != Some(""))
        .filter(|(k, v)| k != "language" || v.as_str() != Some("system"))
        .filter(|(k, v)| k != "cursorChat" || *v == Value::Bool(true))
        .collect()
}

/// One option that is a yes/no, for the Rust side.
pub fn flag(prefs: &Map<String, Value>, key: &str) -> bool {
    prefs.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// One option that is a number; 0 when missing.
pub fn number(prefs: &Map<String, Value>, key: &str) -> i64 {
    prefs.get(key).and_then(Value::as_i64).unwrap_or(0)
}

/// One option that is text or a choice; empty when missing.
pub fn text<'a>(prefs: &'a Map<String, Value>, key: &str) -> &'a str {
    prefs.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A background poll's interval under the `activity` option (src/shared/background-activity.ts):
/// balanced keeps `base_ms`, performance halves it, battery triples it.
pub fn activity_interval_ms(prefs: &Map<String, Value>, base_ms: u64) -> u64 {
    match text(prefs, "activity") {
        "performance" => base_ms / 2,
        "battery" => base_ms * 3,
        _ => base_ms,
    }
}

/// Battery: background polls wait while the window is hidden.
pub fn activity_pauses_hidden(prefs: &Map<String, Value>) -> bool {
    text(prefs, "activity") == "battery"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_allowed_values_and_defaults_the_rest() {
        let p = parse_prefs(Some(&json!({
            "paneStyle": "cards", "warnAt": 81, "statusBar": "yes", "termLineHeight": 120, "other": 1
        })));
        assert_eq!(p["paneStyle"], "cards");
        assert_eq!(p["warnAt"], 80);
        assert_eq!(p["statusBar"], false);
        assert_eq!(p["termLineHeight"], 120);
        // Without the three that are only written once set: cliArgsQwen, language, cursorChat.
        assert_eq!(p.len(), PREFS.len() - 3);
        assert_eq!(number(&p, "termLineHeight"), 120);
        assert_eq!(text(&p, "paneStyle"), "cards");
        assert_eq!((number(&p, "none"), text(&p, "none")), (0, ""));
        assert_eq!(parse_prefs(None), parse_prefs(Some(&json!([]))));
    }

    #[test]
    fn the_language_is_one_the_app_has_and_unset_is_not_written() {
        use wraithgrid_i18n::Lang;
        let of = |v: &str| {
            let p = parse_prefs(Some(&json!({ "language": v })));
            text(&p, "language").to_string()
        };
        for l in Lang::ALL {
            assert_eq!(of(l.code()), l.code());
        }
        let Some((_, One(values))) = PREFS.iter().find(|(k, _)| *k == "language") else {
            panic!("language is a choice");
        };
        assert_eq!(values.len(), Lang::ALL.len() + 1);
        // The system's: by default, when chosen, and for a language of another version.
        for v in ["system", "th", ""] {
            assert_eq!(of(v), "", "{v}");
        }
        assert!(!parse_prefs(None).contains_key("language"));
    }

    #[test]
    fn activity_scales_the_polls_and_battery_pauses_them_while_hidden() {
        let p = |a: &str| parse_prefs(Some(&json!({ "activity": a })));
        assert_eq!(activity_interval_ms(&parse_prefs(None), 120_000), 120_000);
        assert_eq!(activity_interval_ms(&p("performance"), 120_000), 60_000);
        assert_eq!(activity_interval_ms(&p("battery"), 120_000), 360_000);
        assert_eq!(activity_interval_ms(&p("nonsense"), 5000), 5000);
        assert!(activity_pauses_hidden(&p("battery")));
        assert!(!activity_pauses_hidden(&p("balanced")));
        assert!(!activity_pauses_hidden(&p("performance")));
    }
}
