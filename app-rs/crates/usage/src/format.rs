//! How usage reads on screen (`src/renderer/lib/usage-format.ts`): compact costs, token
//! counts, time until a reset, and how full a limit is.

use wraithgrid_i18n::t;

/// `$0`, `<$0.01`, `$3.18`, `$1.2K`.
pub fn fmt_cost(usd: f64) -> String {
    if usd <= 0.0 {
        "$0".into()
    } else if usd < 0.01 {
        "<$0.01".into()
    } else if usd < 1000.0 {
        format!("${usd:.2}")
    } else if usd < 10_000.0 {
        format!("${:.1}K", usd / 1000.0)
    } else {
        format!("${:.0}K", usd / 1000.0)
    }
}

/// `940`, `12.9K`, `1.2M`.
pub fn fmt_tokens(n: u64) -> String {
    let f = n as f64;
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        if n < 10_000 {
            format!("{:.1}K", f / 1000.0)
        } else {
            format!("{:.0}K", f / 1000.0)
        }
    } else if n < 10_000_000 {
        format!("{:.1}M", f / 1_000_000.0)
    } else {
        format!("{:.0}M", f / 1_000_000.0)
    }
}

/// Time until `at`: `2h 14m`, `42m 10s`, `3d 4h`; `now` once it has passed.
pub fn fmt_until(at: i64, now: i64) -> String {
    let s = ((at - now) as f64 / 1000.0).round().max(0.0) as i64;
    if s == 0 {
        return t!("now").into();
    }
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        t!("{d}d {h}h", d = d, h = h)
    } else if h > 0 {
        t!("{h}h {m}m", h = h, m = m)
    } else {
        t!("{m}m {s}s", m = m, s = s % 60)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warn,
    Err,
}

/// How full a limit is: under 70% fine, under 90% a warning, then serious.
pub fn severity(utilization: f64) -> Severity {
    if utilization >= 0.9 {
        Severity::Err
    } else if utilization >= 0.7 {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

/// "resets in 2h 13m" within a day (minutes only under an hour); further off, the weekday
/// and time of the reset in local time.
pub fn reset_label(at: i64, now: i64) -> String {
    let ms = at - now;
    if ms < 3_600_000 {
        return t!(
            "resets in {n}m",
            n = ((ms as f64 / 60_000.0).ceil() as i64).max(1)
        );
    }
    if ms < 86_400_000 {
        return t!("resets in {time}", time = fmt_until(at, now));
    }
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(at).single() {
        Some(t) => t!(
            "resets {when}",
            when = format!("{} {}", wraithgrid_i18n::weekday(&t), t.format("%H:%M"))
        ),
        None => t!("resets in {time}", time = fmt_until(at, now)),
    }
}

/// `14:32` in local time.
pub fn local_hhmm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map_or_else(String::new, |t| t.format("%H:%M").to_string())
}

/// Settings → Usage shows (`usageShows`): a used percentage as the bars and labels show it,
/// or how much of the limit is left (`shownPct`).
pub fn shown_pct(used: i64, left: bool) -> i64 {
    if left {
        (100 - used).max(0)
    } else {
        used
    }
}

/// Whose limit is shown: the chat under the pointer, the focused one, or the account new
/// chats use (`SessionLimit['focused']`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitFrom {
    Hover,
    Focus,
    New,
}

/// `sideAccount`: the sidebar's account is the hovered chat's, else the focused chat's, else
/// the one new chats use. Each argument is that chat's account when it runs one (not a shell).
pub fn side_account<'a>(
    hover: Option<&'a str>,
    focus: Option<&'a str>,
    default: Option<&'a str>,
) -> (Option<&'a str>, LimitFrom) {
    match (hover, focus) {
        (Some(h), _) => (Some(h), LimitFrom::Hover),
        (None, Some(f)) => (Some(f), LimitFrom::Focus),
        (None, None) => (default, LimitFrom::New),
    }
}

/// A limit as a label speaks of it (`SessionLimit`).
pub struct SessionLimit<'a> {
    /// The account's name, when there is one.
    pub account: Option<&'a str>,
    /// More than one account reports limits: say whose it is.
    pub named: bool,
    pub from: LimitFrom,
    /// The weekly limit (the account has no live session one).
    pub week: bool,
    /// Used, in percent; None before the CLI reported any.
    pub pct: Option<i64>,
}

/// `sessionLimitLabel`: "Usage: work: 42% of the current session limit (the focused chat’s
/// account)", "… 58% of … left …" when Usage shows Left, or why there is no number.
pub fn session_limit_label(l: &SessionLimit, left: bool) -> String {
    let name = l.account.filter(|_| l.named);
    let limit = if l.week {
        t!("the weekly limit")
    } else {
        t!("the current session limit")
    };
    let Some(pct) = l.pct else {
        return match name {
            Some(n) => t!(
                "Usage: no limits from {account} yet (they show after its first chat turn)",
                account = n
            ),
            None => t!("Usage").into(),
        };
    };
    let text = if left {
        t!(
            "{n}% of {limit} left",
            n = shown_pct(pct, true),
            limit = limit
        )
    } else {
        t!("{n}% of {limit}", n = pct, limit = limit)
    };
    match (name, l.from) {
        (None, _) => t!("Usage: {text}", text = text),
        (Some(n), LimitFrom::Hover) => t!(
            "Usage: {account}: {text} (the pointed-at chat’s account)",
            account = n,
            text = text
        ),
        (Some(n), LimitFrom::Focus) => t!(
            "Usage: {account}: {text} (the focused chat’s account)",
            account = n,
            text = text
        ),
        (Some(n), LimitFrom::New) => t!(
            "Usage: {account}: {text} (the account new chats use)",
            account = n,
            text = text
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn sidebar_follows_the_hovered_then_focused_chat_then_new_chats() {
        assert_eq!(
            side_account(Some("h"), Some("f"), Some("d")),
            (Some("h"), LimitFrom::Hover)
        );
        assert_eq!(
            side_account(None, Some("f"), Some("d")),
            (Some("f"), LimitFrom::Focus)
        );
        assert_eq!(
            side_account(None, None, Some("d")),
            (Some("d"), LimitFrom::New)
        );
        assert_eq!(side_account(None, None, None), (None, LimitFrom::New));
    }

    #[test]
    fn limit_label_says_used_or_left_and_whose() {
        let mut l = SessionLimit {
            account: Some("work"),
            named: true,
            from: LimitFrom::Hover,
            week: false,
            pct: Some(42),
        };
        assert_eq!(
            session_limit_label(&l, false),
            "Usage: work: 42% of the current session limit (the pointed-at chat’s account)"
        );
        l.from = LimitFrom::New;
        l.week = true;
        assert_eq!(
            session_limit_label(&l, true),
            "Usage: work: 58% of the weekly limit left (the account new chats use)"
        );
        l.named = false;
        assert_eq!(
            session_limit_label(&l, false),
            "Usage: 42% of the weekly limit"
        );
        l.pct = None;
        assert_eq!(session_limit_label(&l, false), "Usage");
        l.named = true;
        assert_eq!(
            session_limit_label(&l, false),
            "Usage: no limits from work yet (they show after its first chat turn)"
        );
        assert_eq!(shown_pct(30, true), 70);
        assert_eq!(shown_pct(130, true), 0);
        assert_eq!(shown_pct(30, false), 30);
    }

    #[test]
    fn reads_compactly() {
        assert_eq!(fmt_cost(0.0), "$0");
        assert_eq!(fmt_cost(0.004), "<$0.01");
        assert_eq!(fmt_cost(3.184), "$3.18");
        assert_eq!(fmt_cost(1234.0), "$1.2K");
        assert_eq!(fmt_tokens(940), "940");
        assert_eq!(fmt_tokens(12_900), "13K");
        assert_eq!(fmt_tokens(1_234_567), "1.2M");
        assert_eq!(fmt_until(NOW + (2 * 3600 + 14 * 60) * 1000, NOW), "2h 14m");
        assert_eq!(fmt_until(NOW + (42 * 60 + 10) * 1000, NOW), "42m 10s");
        assert_eq!(fmt_until(NOW + (3 * 86400 + 4 * 3600) * 1000, NOW), "3d 4h");
        assert_eq!(fmt_until(NOW - 5, NOW), "now");
        assert_eq!(
            [0.3, 0.75, 0.95].map(severity),
            [Severity::Ok, Severity::Warn, Severity::Err]
        );
        assert_eq!(reset_label(NOW + 90_000, NOW), "resets in 2m");
        assert_eq!(reset_label(NOW + 2 * 3_600_000, NOW), "resets in 2h 0m");
        assert!(reset_label(NOW + 3 * 86_400_000, NOW).starts_with("resets "));
    }
}
