//! Pinned, settled and snoozed chats, and the sidebar's styles (2.16): the rules of
//! `src/renderer/lib/snooze.ts`, `side-order.ts` and `sidebar-style.ts`, pure so they are
//! tested apart from the sidebar. A settled chat is done for now and sits in its project's
//! "Settled" group; a snoozed one is hidden in "Snoozed" until its wake time. Both come back on
//! new activity, and a chat that needs you (approval, sign-in) is never hidden. Wake times are
//! local wall-clock maths (`TimeZone`), so 09:00 stays 09:00 across a clock change.
//!
//! Statuses are Electron's `PaneStatus` words, as `Shell::pane_status` gives them.

use chrono::{Datelike, TimeZone, Timelike};
use wraithgrid_core::config::Pane;

// ---- Snooze presets (Settings → Chats → Snooze presets) ---------------------------------

/// `snoozePresets`' default, as the menu has always been.
pub const DEFAULT_SNOOZE_PRESETS: &str = "1h, 18:00, tomorrow 09:00, mon 09:00";
pub const SNOOZE_PRESETS_MAX: usize = 8;

const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// One preset: after a while, or at a time today, tomorrow or on the next such weekday.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnoozePreset {
    After {
        ms: i64,
        n: i64,
        minutes: bool,
    },
    Today {
        h: u32,
        m: u32,
    },
    Tomorrow {
        h: u32,
        m: u32,
    },
    /// `day`: 0 = Sunday.
    Day {
        day: u32,
        h: u32,
        m: u32,
    },
}

/// `HH:MM` (one- or two-digit hour, 0–23).
fn parse_time(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    if !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h <= 23 && m <= 59).then_some((h, m))
}

/// One entry, or None when it isn't one of the forms (up to a week ahead).
pub fn parse_snooze_preset(raw: &str) -> Option<SnoozePreset> {
    let s = raw.trim().to_lowercase();
    // `1h`, `30 m`: a number of minutes or hours.
    if let Some(unit) = s.chars().last().filter(|c| *c == 'm' || *c == 'h') {
        let num = s[..s.len() - 1].trim_end();
        if !num.is_empty() && num.len() <= 4 && num.bytes().all(|b| b.is_ascii_digit()) {
            let n: i64 = num.parse().ok()?;
            let ms = n * if unit == 'm' { 60_000 } else { 3_600_000 };
            return (n >= 1 && ms <= 7 * 86_400_000).then_some(SnoozePreset::After {
                ms,
                n,
                minutes: unit == 'm',
            });
        }
    }
    if let Some((h, m)) = parse_time(&s) {
        return Some(SnoozePreset::Today { h, m });
    }
    let (head, rest) = s.split_once(char::is_whitespace)?;
    let (h, m) = parse_time(rest.trim_start())?;
    if head == "tomorrow" {
        return Some(SnoozePreset::Tomorrow { h, m });
    }
    let day = DAYS.iter().position(|d| *d == head)? as u32;
    Some(SnoozePreset::Day { day, h, m })
}

/// The comma-separated entries: the valid ones (at most 8, with their tidied text) and the
/// ones left out.
pub fn parse_snooze_presets(text: &str) -> (Vec<(String, SnoozePreset)>, Vec<String>) {
    let mut presets = Vec::new();
    let mut ignored = Vec::new();
    for raw in text.split(',') {
        let id = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if id.is_empty() {
            continue;
        }
        match parse_snooze_preset(&id) {
            Some(p) if presets.len() < SNOOZE_PRESETS_MAX => presets.push((id, p)),
            _ => ignored.push(raw.trim().to_string()),
        }
    }
    (presets, ignored)
}

/// Local `h`:`m` on the day `days` after `now`'s (ms).
fn local_at<Tz: TimeZone>(tz: &Tz, now: i64, days: i64, h: u32, m: u32) -> i64 {
    let Some(d) = tz.timestamp_millis_opt(now).earliest() else {
        return now;
    };
    let date = d.date_naive() + chrono::Duration::days(days);
    let Some(naive) = date.and_hms_opt(h, m, 0) else {
        return now;
    };
    // A time skipped by a clock change: the first valid one after it.
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(naive + chrono::Duration::hours(1)))
                .earliest()
        })
        .map_or(now, |t| t.timestamp_millis())
}

/// What the menu calls a preset; the wake time itself is shown beside it.
pub fn snooze_label(p: SnoozePreset) -> String {
    let plural = |n: i64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match p {
        SnoozePreset::After { n, minutes, .. } => {
            plural(n, if minutes { "minute" } else { "hour" })
        }
        SnoozePreset::Today { h, .. } if h >= 17 => "This evening".into(),
        SnoozePreset::Today { h, .. } if h >= 12 => "This afternoon".into(),
        SnoozePreset::Today { .. } => "This morning".into(),
        SnoozePreset::Tomorrow { .. } => "Tomorrow".into(),
        // Monday starts the next week.
        SnoozePreset::Day { day: 1, .. } => "Next week".into(),
        SnoozePreset::Day { day, .. } => DAY_NAMES[day as usize % 7].into(),
    }
}

/// When a preset wakes from `now`; None for a time today that has passed.
pub fn snooze_at<Tz: TimeZone>(tz: &Tz, p: SnoozePreset, now: i64) -> Option<i64> {
    match p {
        SnoozePreset::After { ms, .. } => Some(now + ms),
        SnoozePreset::Today { h, m } => Some(local_at(tz, now, 0, h, m)).filter(|at| *at > now),
        SnoozePreset::Tomorrow { h, m } => Some(local_at(tz, now, 1, h, m)),
        SnoozePreset::Day { day, h, m } => {
            // The next such day, never today: a Monday's "mon 09:00" is the one after.
            let today = tz
                .timestamp_millis_opt(now)
                .earliest()?
                .weekday()
                .num_days_from_sunday();
            let days = match (day + 7 - today) % 7 {
                0 => 7,
                d => d,
            };
            Some(local_at(tz, now, days as i64, h, m))
        }
    }
}

/// One choice of the Snooze menu: its label and wake time (ms).
#[derive(Clone, Debug, PartialEq)]
pub struct SnoozeChoice {
    pub label: String,
    pub at: i64,
}

/// The presets from `now`, in Settings' order (default: in an hour; this evening at 18:00,
/// only while that is still ahead; tomorrow at 09:00; next week's Monday at 09:00).
pub fn snooze_choices<Tz: TimeZone>(tz: &Tz, now: i64, text: &str) -> Vec<SnoozeChoice> {
    parse_snooze_presets(text)
        .0
        .into_iter()
        .filter_map(|(_, p)| {
            snooze_at(tz, p, now).map(|at| SnoozeChoice {
                label: snooze_label(p),
                at,
            })
        })
        .collect()
}

/// A wake time as the sidebar says it: "18:00", "Tomorrow 09:00", "Mon 09:00", "21 Dec 09:00".
pub fn wake_label<Tz: TimeZone>(tz: &Tz, at: i64, now: i64) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(d) = tz.timestamp_millis_opt(at).earliest() else {
        return String::new();
    };
    let time = format!("{:02}:{:02}", d.hour(), d.minute());
    let days = ((local_at(tz, at, 0, 12, 0) - local_at(tz, now, 0, 12, 0)) as f64 / 86_400_000.0)
        .round() as i64;
    match days {
        ..=0 => time,
        1 => format!("Tomorrow {time}"),
        2..=6 => format!("{} {time}", d.format("%a")),
        _ => format!("{} {time}", d.format("%-d %b")),
    }
}

/// `Date#toISOString`: what `snoozeUntil` holds (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
pub fn iso_ms(at: i64) -> String {
    chrono::Utc
        .timestamp_millis_opt(at)
        .single()
        .map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default()
}

/// The wake time in ms, or None when not snoozed (or the value is unreadable).
pub fn snoozed_until(pane: &Pane) -> Option<i64> {
    let s = pane.snooze_until.as_deref()?;
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp_millis())
}

// ---- Where a chat is listed ------------------------------------------------------------

/// Needs the user now: shown in the main list whatever else it is.
pub fn needs_you(status: Option<&str>) -> bool {
    matches!(status, Some("approval" | "login"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatPlace {
    Main,
    Settled,
    Snoozed,
}

/// Where a chat is listed in its project. A snooze that has passed counts as over.
pub fn chat_place(pane: &Pane, status: Option<&str>, now: i64) -> ChatPlace {
    if needs_you(status) {
        return ChatPlace::Main;
    }
    if snoozed_until(pane).is_some_and(|until| until > now) {
        return ChatPlace::Snoozed;
    }
    if pane.settled {
        ChatPlace::Settled
    } else {
        ChatPlace::Main
    }
}

/// A project's chats split into the main list and its two groups, each in the given order;
/// Snoozed with the one waking first on top.
pub struct Grouped<'a> {
    pub main: Vec<&'a Pane>,
    pub settled: Vec<&'a Pane>,
    pub snoozed: Vec<&'a Pane>,
}

pub fn group_chats<'a>(
    panes: &[&'a Pane],
    status_of: impl Fn(&str) -> Option<&'static str>,
    now: i64,
) -> Grouped<'a> {
    let mut out = Grouped {
        main: vec![],
        settled: vec![],
        snoozed: vec![],
    };
    for p in panes {
        match chat_place(p, status_of(&p.id), now) {
            ChatPlace::Main => out.main.push(p),
            ChatPlace::Settled => out.settled.push(p),
            ChatPlace::Snoozed => out.snoozed.push(p),
        }
    }
    out.snoozed
        .sort_by_key(|p| snoozed_until(p).unwrap_or_default());
    out
}

/// A change of status that is new activity: a turn starting, a question for the user. Not a
/// process starting up, nor background work turning back into the turn it belongs to.
pub fn is_wake_change(from: Option<&str>, to: Option<&str>) -> bool {
    if to == from {
        return false;
    }
    if needs_you(to) {
        return true;
    }
    to == Some("running") && !matches!(from, Some("background" | "starting"))
}

/// The pane is settled or snoozed: waking it changes something.
pub fn is_hidden_flagged(pane: &Pane) -> bool {
    pane.settled || pane.snooze_until.is_some()
}

/// Panes whose snooze has run out at `now` (also an unreadable one), to clear.
pub fn due_snoozes<'a>(panes: impl IntoIterator<Item = &'a Pane>, now: i64) -> Vec<String> {
    panes
        .into_iter()
        .filter(|p| p.snooze_until.is_some() && snoozed_until(p).unwrap_or(0) <= now)
        .map(|p| p.id.clone())
        .collect()
}

// ---- Order (Settings → Chat order) and the Working section ------------------------------

/// A project's chats in the sidebar. recent: most recently active first, never-active ones in
/// their own order; created: the order they were made in.
pub fn order_chats<'a>(
    panes: &'a [Pane],
    order: &str,
    active_at: impl Fn(&Pane) -> Option<i64>,
) -> Vec<&'a Pane> {
    let mut out: Vec<(&Pane, i64)> = panes
        .iter()
        .map(|p| (p, active_at(p).unwrap_or(-1)))
        .collect();
    if order != "created" {
        // Stable: ties keep their order.
        out.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    }
    out.into_iter().map(|(p, _)| p).collect()
}

/// Busy, or waiting for an approval: what the Working section lists.
pub fn is_working_status(st: Option<&str>) -> bool {
    matches!(st, Some("running" | "background" | "approval"))
}

// ---- Sidebar styles (Settings → Appearance → Sidebar) -------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarStyle {
    List,
    Cards,
    Compact,
}

impl SidebarStyle {
    pub const ALL: [(SidebarStyle, &'static str); 3] = [
        (SidebarStyle::List, "List"),
        (SidebarStyle::Cards, "Cards"),
        (SidebarStyle::Compact, "Compact"),
    ];

    pub fn parse(s: &str) -> Self {
        match s {
            "cards" => SidebarStyle::Cards,
            "compact" => SidebarStyle::Compact,
            _ => SidebarStyle::List,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SidebarStyle::List => "list",
            SidebarStyle::Cards => "cards",
            SidebarStyle::Compact => "compact",
        }
    }

    /// From `settings.prefs.sidebarStyle`.
    pub fn of(prefs: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self::parse(wraithgrid_core::prefs::text(prefs, "sidebarStyle"))
    }
}

/// How a state looks: its color. Always shown with its word (never color alone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowTone {
    Working,
    Warn,
    Done,
    Bad,
}

/// The icon beside a state word; working has its sweeping word instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowIcon {
    Approve,
    Login,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowState {
    pub word: &'static str,
    pub tone: RowTone,
    pub icon: Option<RowIcon>,
}

/// A chat's state as a word, or None when there is nothing to say (idle, seen). `exit_code`:
/// how an exited one ended (a clean exit is "Stopped", anything else "Failed").
pub fn row_state(status: Option<&str>, exit_code: Option<i64>) -> Option<RowState> {
    let s = |word, tone, icon| Some(RowState { word, tone, icon });
    match status? {
        "running" | "starting" => s("Working", RowTone::Working, None),
        "background" => s("Background", RowTone::Working, None),
        "approval" => s("Needs you", RowTone::Warn, Some(RowIcon::Approve)),
        "login" => s("Sign in", RowTone::Warn, Some(RowIcon::Login)),
        "done" => s("Done", RowTone::Done, Some(RowIcon::Done)),
        "exited" if exit_code == Some(0) => s("Stopped", RowTone::Done, None),
        "exited" => s("Failed", RowTone::Bad, Some(RowIcon::Failed)),
        _ => None,
    }
}

// ---- The Cards row (#266) -----------------------------------------------------------------

/// From this row width (CSS px) line 2 also says how many files changed.
pub const CARD_CHANGES_W: f32 = 230.;
/// From this row width a branch also fits beside a machine or project name.
pub const CARD_BRANCH_W: f32 = 250.;

/// One name on the left of a card's line 2; each has its own icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardPart {
    Machine(String),
    Project(String),
    Branch(String),
    Folder(String),
    /// A snoozed chat's wake time.
    Wakes(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardLine2 {
    /// Never empty.
    pub parts: Vec<CardPart>,
    /// "3 changed".
    pub changes: Option<String>,
}

/// What a card's line 2 says at this width. A remote chat names its machine, a chat in Pinned
/// or Working its project, and a local one its branch (or folder), so the line is never empty.
/// The branch beside a name and the changed files join only when there is room; the tooltip
/// has them always. A snoozed chat's wake time takes the branch's or folder's place when
/// there is none.
pub fn card_line2(
    row_px: f32,
    machine: Option<&str>,
    project: Option<&str>,
    branch: Option<&str>,
    folder: &str,
    wakes: Option<&str>,
    changed: usize,
) -> CardLine2 {
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    let mut parts = Vec::new();
    parts.extend(machine.map(|m| CardPart::Machine(m.to_string())));
    parts.extend(project.map(|p| CardPart::Project(p.to_string())));
    parts.extend(wakes.map(|t| CardPart::Wakes(t.to_string())));
    let named = parts.len();
    if named == 0 || (wakes.is_some() && named == 1 && row_px >= CARD_BRANCH_W) {
        parts.push(match branch {
            Some(b) => CardPart::Branch(b.to_string()),
            None => CardPart::Folder(folder.to_string()),
        });
    } else if wakes.is_none() && named == 1 && row_px >= CARD_BRANCH_W {
        parts.extend(branch.map(|b| CardPart::Branch(b.to_string())));
    }
    let changes = (branch.is_some() && changed > 0 && row_px >= CARD_CHANGES_W)
        .then(|| format!("{changed} changed"));
    CardLine2 { parts, changes }
}

/// Under this row width a state shows its icon alone, to leave the title room.
pub const CARD_STATE_WORD_W: f32 = 180.;

/// Whether a card's line 1 spells the state out. Narrow, the states with an icon drop the
/// word, and so does the long "Background"; "Working" and "Stopped" are short and stay.
pub fn card_state_word(row_px: f32, state: &RowState) -> bool {
    row_px >= CARD_STATE_WORD_W || (state.icon.is_none() && state.word != "Background")
}

/// A card's title is dimmed once its chat is finished or idle, or set aside (settled, snoozed).
pub fn card_dim(state: Option<&RowState>, place: ChatPlace) -> bool {
    place != ChatPlace::Main || state.is_none_or(|s| s.tone == RowTone::Done)
}

/// How many hover buttons a row shows (`side-styles.css`' container widths): narrow cards and
/// compact rows show fewer so the title keeps ~60% of the row; the rest stay in its menu. List
/// shows only the first beside a state word. `list_px`: the chat list's width (CSS px).
pub fn hover_buttons(style: SidebarStyle, list_px: f32, all: usize, has_state: bool) -> usize {
    let n = match style {
        SidebarStyle::List if has_state => 1,
        SidebarStyle::List => all,
        SidebarStyle::Cards if list_px < 161. => 1,
        SidebarStyle::Cards if list_px < 224. => 2,
        SidebarStyle::Compact if list_px < 228. => 1,
        SidebarStyle::Compact if list_px < 285. => 2,
        _ => all,
    };
    n.min(all)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn tz() -> FixedOffset {
        FixedOffset::east_opt(7 * 3600).unwrap()
    }

    /// Local (UTC+7) wall-clock time as ms.
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        tz().with_ymd_and_hms(y, mo, d, h, mi, 0)
            .unwrap()
            .timestamp_millis()
    }

    pub(crate) fn pane(id: &str) -> Pane {
        Pane {
            id: id.into(),
            account_id: None,
            cwd: "~".into(),
            args: vec![],
            shell: false,
            title: id.into(),
            resume: true,
            has_conversation: false,
            view: wraithgrid_core::types::PaneView::Chat,
            chat_session_id: None,
            model: None,
            effort: None,
            chat_mode: None,
            team_agent_id: None,
            pinned: false,
            drawer: None,
            settled: false,
            snooze_until: None,
            last_turn_at: None,
            task: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn parses_presets() {
        assert_eq!(
            parse_snooze_preset("1h"),
            Some(SnoozePreset::After {
                ms: 3_600_000,
                n: 1,
                minutes: false
            })
        );
        assert!(matches!(
            parse_snooze_preset(" 30 M "),
            Some(SnoozePreset::After {
                n: 30,
                minutes: true,
                ..
            })
        ));
        assert_eq!(parse_snooze_preset("0m"), None);
        assert_eq!(parse_snooze_preset("200h"), None, "over a week");
        assert_eq!(
            parse_snooze_preset("9:05"),
            Some(SnoozePreset::Today { h: 9, m: 5 })
        );
        assert_eq!(parse_snooze_preset("24:00"), None);
        assert_eq!(
            parse_snooze_preset("Tomorrow  09:00"),
            Some(SnoozePreset::Tomorrow { h: 9, m: 0 })
        );
        assert_eq!(
            parse_snooze_preset("fri 17:30"),
            Some(SnoozePreset::Day {
                day: 5,
                h: 17,
                m: 30
            })
        );
        assert_eq!(parse_snooze_preset("someday"), None);
        let (ok, bad) = parse_snooze_presets("1h, nope, 18:00,, mon 09:00");
        assert_eq!(ok.len(), 3);
        assert_eq!(bad, vec!["nope".to_string()]);
    }

    #[test]
    fn default_choices_and_labels() {
        // Wednesday 2026-12-09 10:00 local.
        let now = at(2026, 12, 9, 10, 0);
        let c = snooze_choices(&tz(), now, DEFAULT_SNOOZE_PRESETS);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["1 hour", "This evening", "Tomorrow", "Next week"]);
        assert_eq!(c[0].at, now + 3_600_000);
        assert_eq!(c[1].at, at(2026, 12, 9, 18, 0));
        assert_eq!(c[2].at, at(2026, 12, 10, 9, 0));
        assert_eq!(c[3].at, at(2026, 12, 14, 9, 0), "next Monday");
        // After 18:00 the evening is gone.
        let late = at(2026, 12, 9, 19, 0);
        assert_eq!(snooze_choices(&tz(), late, DEFAULT_SNOOZE_PRESETS).len(), 3);
        // On a Monday, "mon 09:00" is the one a week later.
        let monday = at(2026, 12, 14, 8, 0);
        let p = parse_snooze_preset("mon 09:00").unwrap();
        assert_eq!(snooze_at(&tz(), p, monday), Some(at(2026, 12, 21, 9, 0)));
    }

    #[test]
    fn wake_labels() {
        let now = at(2026, 12, 9, 10, 0);
        assert_eq!(wake_label(&tz(), at(2026, 12, 9, 18, 0), now), "18:00");
        assert_eq!(
            wake_label(&tz(), at(2026, 12, 10, 9, 0), now),
            "Tomorrow 09:00"
        );
        assert_eq!(wake_label(&tz(), at(2026, 12, 14, 9, 0), now), "Mon 09:00");
        assert_eq!(
            wake_label(&tz(), at(2026, 12, 21, 9, 0), now),
            "21 Dec 09:00"
        );
    }

    #[test]
    fn iso_round_trip() {
        let t = 1_765_000_000_123;
        let s = iso_ms(t);
        assert_eq!(s.len(), 24);
        assert!(s.ends_with('Z'));
        let mut p = pane("a");
        p.snooze_until = Some(s);
        assert_eq!(snoozed_until(&p), Some(t));
    }

    #[test]
    fn places_and_groups() {
        let now = 1_000_000;
        let mut snoozed = pane("s");
        snoozed.snooze_until = Some(iso_ms(now + 60_000));
        let mut early = pane("e");
        early.snooze_until = Some(iso_ms(now + 1_000));
        let mut settled = pane("t");
        settled.settled = true;
        let mut over = pane("o");
        over.snooze_until = Some(iso_ms(now - 1));
        let plain = pane("p");
        assert_eq!(chat_place(&snoozed, None, now), ChatPlace::Snoozed);
        assert_eq!(chat_place(&settled, Some("idle"), now), ChatPlace::Settled);
        assert_eq!(chat_place(&over, None, now), ChatPlace::Main);
        // Needing you beats both.
        assert_eq!(chat_place(&snoozed, Some("approval"), now), ChatPlace::Main);
        assert_eq!(chat_place(&settled, Some("login"), now), ChatPlace::Main);
        let all = [&snoozed, &settled, &plain, &early];
        let g = group_chats(&all, |_| None, now);
        let ids = |v: &[&Pane]| v.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&g.main), ["p"]);
        assert_eq!(ids(&g.settled), ["t"]);
        assert_eq!(ids(&g.snoozed), ["e", "s"], "waking first on top");
        assert_eq!(due_snoozes([&snoozed, &over, &plain], now), ["o"]);
    }

    #[test]
    fn wake_changes() {
        assert!(is_wake_change(Some("idle"), Some("running")));
        assert!(is_wake_change(None, Some("approval")));
        assert!(is_wake_change(Some("running"), Some("login")));
        assert!(!is_wake_change(Some("starting"), Some("running")));
        assert!(!is_wake_change(Some("background"), Some("running")));
        assert!(!is_wake_change(Some("running"), Some("idle")));
        assert!(!is_wake_change(Some("running"), Some("running")));
    }

    #[test]
    fn chat_order_and_working() {
        let panes = vec![pane("a"), pane("b"), pane("c")];
        let at = |p: &Pane| match p.id.as_str() {
            "b" => Some(5),
            "c" => Some(9),
            _ => None,
        };
        let ids = |v: Vec<&Pane>| v.into_iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(order_chats(&panes, "recent", at)), ["c", "b", "a"]);
        assert_eq!(ids(order_chats(&panes, "created", at)), ["a", "b", "c"]);
        assert!(is_working_status(Some("approval")));
        assert!(!is_working_status(Some("login")));
    }

    #[test]
    fn row_states_and_styles() {
        assert_eq!(row_state(Some("idle"), None), None);
        assert_eq!(row_state(Some("starting"), None).unwrap().word, "Working");
        assert_eq!(
            row_state(Some("approval"), None).unwrap().tone,
            RowTone::Warn
        );
        assert_eq!(row_state(Some("exited"), Some(0)).unwrap().word, "Stopped");
        assert_eq!(row_state(Some("exited"), Some(2)).unwrap().word, "Failed");
        assert_eq!(SidebarStyle::parse("cards"), SidebarStyle::Cards);
        assert_eq!(SidebarStyle::parse("weird"), SidebarStyle::List);
    }

    #[test]
    fn card_second_line() {
        use CardPart::*;
        let line = |w, m, pj, b, n| card_line2(w, m, pj, b, "app", None, n);
        // Local: the branch, main too; else the folder. Changes only when wide, on a branch.
        assert_eq!(
            line(180., None, None, Some("main"), 3),
            CardLine2 {
                parts: vec![Branch("main".into())],
                changes: None
            }
        );
        assert_eq!(
            line(CARD_CHANGES_W, None, None, Some("main"), 3).changes,
            Some("3 changed".into())
        );
        assert_eq!(line(400., None, None, Some("main"), 0).changes, None);
        let l = line(400., None, None, Some("  "), 3);
        assert_eq!((l.parts, l.changes), (vec![Folder("app".into())], None));
        // Remote and Pinned rows name the machine or project; the branch joins when wide.
        assert_eq!(
            line(200., Some("vps"), None, Some("x"), 0).parts,
            vec![Machine("vps".into())]
        );
        assert_eq!(
            line(CARD_BRANCH_W, None, Some("api"), Some("x"), 0).parts,
            vec![Project("api".into()), Branch("x".into())]
        );
        assert_eq!(
            line(400., Some("vps"), Some("api"), Some("x"), 0).parts,
            vec![Machine("vps".into()), Project("api".into())]
        );
        assert_eq!(
            line(150., Some("vps"), None, None, 0).parts,
            vec![Machine("vps".into())]
        );
    }

    #[test]
    fn a_wake_time_takes_the_branch_or_folder_place_when_narrow() {
        use CardPart::*;
        let line = |w, m| card_line2(w, m, None, Some("x"), "app", Some("Tomorrow 09:00"), 0);
        let wakes = || Wakes("Tomorrow 09:00".into());
        assert_eq!(line(198., None).parts, vec![wakes()]);
        assert_eq!(
            line(CARD_BRANCH_W, None).parts,
            vec![wakes(), Branch("x".into())]
        );
        assert_eq!(
            line(400., Some("vps")).parts,
            vec![Machine("vps".into()), wakes()]
        );
    }

    #[test]
    fn finished_and_idle_cards_are_dimmed() {
        let st = |s| row_state(Some(s), Some(2));
        let dim = |s: Option<RowState>| card_dim(s.as_ref(), ChatPlace::Main);
        assert!(dim(None) && dim(st("done")));
        assert!(!dim(st("running")) && !dim(st("approval")) && !dim(st("exited")));
        assert!(card_dim(st("running").as_ref(), ChatPlace::Settled));
    }

    #[test]
    fn narrow_cards_show_the_state_icon_alone() {
        let st = |s| row_state(Some(s), Some(2)).unwrap();
        assert!(!card_state_word(150., &st("approval")));
        assert!(card_state_word(CARD_STATE_WORD_W, &st("approval")));
        assert!(card_state_word(150., &st("running")));
        assert!(!card_state_word(150., &st("background")));
        assert!(card_state_word(198., &st("background")));
    }

    #[test]
    fn hover_button_room() {
        use SidebarStyle::*;
        assert_eq!(hover_buttons(List, 300., 3, false), 3);
        assert_eq!(hover_buttons(List, 300., 3, true), 1);
        assert_eq!(hover_buttons(Cards, 300., 3, true), 3);
        assert_eq!(hover_buttons(Cards, 200., 3, false), 2);
        assert_eq!(hover_buttons(Cards, 150., 2, false), 1);
        assert_eq!(hover_buttons(Compact, 260., 3, false), 2);
        assert_eq!(hover_buttons(Compact, 220., 3, false), 1);
        assert_eq!(hover_buttons(Compact, 400., 2, false), 2);
    }
}
