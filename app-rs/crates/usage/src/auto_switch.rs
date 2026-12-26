//! Switching account at the limit (#61): after a turn, a chat whose account is at (or past) its
//! 5-hour or weekly limit carries on as the next account of the same CLI that still has room.
//! The conversation is copied as with "Continue as…", so the next account has all of it.
//! Pure: the app decides when to ask and does the switch. Port of
//! `src/renderer/lib/auto-switch.ts`.

use std::collections::BTreeMap;
use std::sync::LazyLock;
use wraithgrid_i18n::t;

use regex::Regex;

use crate::model::{live_window, AccountLimits};
use crate::UsageAccount;

/// The CLIs whose conversation can be carried over to another account (`CONTINUE_AS_CLIS`).
pub const CONTINUE_AS_CLIS: [&str; 2] = ["claude", "codex"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitWindow {
    FiveHour,
    Weekly,
}

impl LimitWindow {
    /// As the UI says it: "5-hour" or "weekly".
    pub fn label(self) -> &'static str {
        match self {
            Self::FiveHour => t!("5-hour"),
            Self::Weekly => t!("weekly"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeakUse {
    pub pct: i64,
    pub window: LimitWindow,
}

/// `Math.round`: halves go up, also below zero.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.0
    } else {
        f
    }
}

/// The fullest of an account's windows right now (a window past its reset counts 0).
pub fn peak_use(limits: Option<&AccountLimits>, now: i64) -> Option<PeakUse> {
    let limits = limits?;
    let five = live_window(limits.five_hour, now);
    let week = live_window(limits.seven_day, now);
    if five.is_none() && week.is_none() {
        return None;
    }
    let f = five.map_or(-1.0, |w| w.utilization);
    let w = week.map_or(-1.0, |w| w.utilization);
    Some(if f >= w {
        PeakUse {
            pct: js_round(f * 100.0) as i64,
            window: LimitWindow::FiveHour,
        }
    } else {
        PeakUse {
            pct: js_round(w * 100.0) as i64,
            window: LimitWindow::Weekly,
        }
    })
}

static LIMIT_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)usage limit|hit your (?:usage |session |weekly )?limit|limit reached|usageLimitExceeded|out of (?:credits|quota)",
    )
    .expect("valid regex")
});

/// A turn that failed because the account is out of quota. claude: "Claude AI usage limit
/// reached|…", "You've hit your limit · resets …", "You've hit your session limit · resets …";
/// codex: "You've hit your usage limit…", `usageLimitExceeded`. Rate limits of the API itself
/// (429 "slow down") are not this.
pub fn is_limit_error(error: Option<&str>) -> bool {
    error.is_some_and(|e| !e.is_empty() && LIMIT_ERROR.is_match(e))
}

fn can_continue_as(cli: &str) -> bool {
    CONTINUE_AS_CLIS.contains(&cli)
}

/// Settings → Switch order (`switchOrder`): the next account in the Accounts list, or the one
/// with the most room left (ties keep the list's order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwitchOrder {
    #[default]
    List,
    Room,
}

impl SwitchOrder {
    /// The pref's value (`"list"` or `"room"`); anything else is the list order.
    pub fn from_pref(value: &str) -> Self {
        if value == "room" {
            Self::Room
        } else {
            Self::List
        }
    }
}

/// The account to carry on as: the first account after `from` in the list (wrapping) of the
/// same CLI that is signed in and below `threshold` (percent). Accounts with no known limits
/// yet count as having room.
pub fn next_account<'a>(
    accounts: &'a [UsageAccount],
    from: &UsageAccount,
    limits: &BTreeMap<String, AccountLimits>,
    now: i64,
    threshold: i64,
) -> Option<&'a UsageAccount> {
    next_account_in(accounts, from, limits, now, threshold, SwitchOrder::List)
}

/// `next_account` in a given order: `Room` picks the least used of those with room (stable,
/// so equal ones keep the list's order).
pub fn next_account_in<'a>(
    accounts: &'a [UsageAccount],
    from: &UsageAccount,
    limits: &BTreeMap<String, AccountLimits>,
    now: i64,
    threshold: i64,
    order: SwitchOrder,
) -> Option<&'a UsageAccount> {
    if !can_continue_as(&from.cli) {
        return None;
    }
    let (after, before) = match accounts.iter().position(|a| a.id == from.id) {
        Some(at) => (&accounts[at + 1..], &accounts[..at]),
        None => (accounts, &accounts[..0]),
    };
    let used = |a: &UsageAccount| peak_use(limits.get(&a.id), now).map_or(0, |p| p.pct);
    let mut room = after
        .iter()
        .chain(before)
        .filter(|a| a.id != from.id && a.cli == from.cli && a.signed_in && used(a) < threshold);
    match order {
        SwitchOrder::List => room.next(),
        // `min_by_key` keeps the first of equal ones.
        SwitchOrder::Room => room.min_by_key(|a| used(a)),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SwitchDecision<'a> {
    Stay,
    /// `resend`: the turn failed on the limit, so its message goes again as `to`.
    Switch {
        to: &'a UsageAccount,
        reason: String,
        resend: bool,
    },
    NoneLeft {
        reason: String,
    },
}

/// What to do after a turn of `from` ended (with `error`, or None).
pub fn decide_switch<'a>(
    accounts: &'a [UsageAccount],
    from: &UsageAccount,
    limits: &BTreeMap<String, AccountLimits>,
    now: i64,
    threshold: i64,
    error: Option<&str>,
) -> SwitchDecision<'a> {
    decide_switch_in(
        accounts,
        from,
        limits,
        now,
        threshold,
        error,
        SwitchOrder::List,
    )
}

/// `decide_switch` with Settings → Switch order.
pub fn decide_switch_in<'a>(
    accounts: &'a [UsageAccount],
    from: &UsageAccount,
    limits: &BTreeMap<String, AccountLimits>,
    now: i64,
    threshold: i64,
    error: Option<&str>,
    order: SwitchOrder,
) -> SwitchDecision<'a> {
    if !can_continue_as(&from.cli) {
        return SwitchDecision::Stay;
    }
    let hit_error = is_limit_error(error);
    let peak = peak_use(limits.get(&from.id), now);
    let reason = match (hit_error, peak) {
        (true, _) => t!("{account} hit its usage limit", account = from.name),
        (false, Some(p)) if p.pct >= threshold => t!(
            "{account} reached {n}% of its {limit} limit",
            account = from.name,
            n = p.pct,
            limit = p.window.label()
        ),
        _ => return SwitchDecision::Stay,
    };
    match next_account_in(accounts, from, limits, now, threshold, order) {
        Some(to) => SwitchDecision::Switch {
            to,
            reason,
            resend: hit_error,
        },
        None => SwitchDecision::NoneLeft { reason },
    }
}
