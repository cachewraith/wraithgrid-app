//! The status line (#291): one quiet 24px line along the bottom of the window. Each account
//! that reports its limits with how much of its 5 hours and week is used (the current chat's
//! account first), then the branch the focused chat is on, how many agents run, and an update
//! when there is one. Colour only where a limit runs low. Settings → Appearance turns it off.

use super::*;
use crate::tokens::{radius, FILL, PRESS, R1, STATUS, TEXT_META};
use wraithgrid_i18n::t;
use wraithgrid_usage::format::{shown_pct, side_account};
use wraithgrid_usage::model::{live_window, UsageWindow};

/// What a window `width` CSS px wide has room for: accounts, their weeks, the branch.
fn room(width: f32) -> (usize, bool, bool) {
    // The right end (branch, running, update) keeps about 420px; an account takes about 150.
    let accounts = (((width - 420.) / 150.) as usize).max(1);
    (accounts, width >= 1000., width >= 520.)
}

/// How low a limit is: 0 fine, 1 from 80%, 2 from 95% used.
fn low(pct: i64) -> u8 {
    match pct {
        95.. => 2,
        80.. => 1,
        _ => 0,
    }
}

/// "work: 38% of 5 hours, opens again 14:00; 61% of the week".
fn limits_tip(
    name: &str,
    five: Option<UsageWindow>,
    week: Option<UsageWindow>,
    now: i64,
) -> String {
    let part = |w: UsageWindow, of: &str| {
        t!(
            "{pct}% of {of}, opens again {at}",
            pct = pct_of(w),
            of = of,
            at = reset_label(w.resets_at, now)
        )
    };
    let parts: Vec<String> = [
        five.map(|w| part(w, t!("5 hours"))),
        week.map(|w| part(w, t!("the week"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("{name}: {}", parts.join("; "))
}

fn pct_of(w: UsageWindow) -> i64 {
    (w.utilization * 100.0).round() as i64
}

impl Shell {
    pub(in crate::shell) fn status_line_on(&self) -> bool {
        wraithgrid_core::prefs::flag(&self.config().settings.prefs, "statusLine")
    }

    /// Shows Settings → About (what's new and the updater).
    pub(in crate::shell) fn show_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(view) = self.settings_view.clone() {
            view.update(cx, |s, cx| s.show_tab(t!("About"), cx));
        }
    }

    /// The accounts whose limits are known, the current one first: the chat's under the
    /// pointer, else the focused one's, else the one new chats use.
    fn status_accounts(&self) -> (Option<String>, Vec<wraithgrid_core::config::Account>) {
        let c = self.config();
        let of = |pane: Option<&str>| -> Option<&str> {
            let pane = c
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|x| Some(x.id.as_str()) == pane)?;
            let id = pane.account_id.as_deref().filter(|_| !pane.shell)?;
            c.account(id).map(|a| a.id.as_str())
        };
        let default = c
            .settings
            .default_account_id
            .as_deref()
            .or(c.accounts.first().map(|a| a.id.as_str()));
        let (current, _) = side_account(
            of(self.hover_pane.as_deref()),
            of(self.focused.as_deref()),
            default,
        );
        let now = wraithgrid_usage::now_ms();
        let mut all: Vec<_> = c
            .accounts
            .iter()
            .filter(|a| {
                a.cli.spec().reports_limits
                    && self.limits.get(&a.id).is_some_and(|l| {
                        live_window(l.five_hour, now).is_some()
                            || live_window(l.seven_day, now).is_some()
                    })
            })
            .cloned()
            .collect();
        all.sort_by_key(|a| Some(a.id.as_str()) != current);
        (current.map(str::to_string), all)
    }

    /// Where auto-switch (#61) goes from this account: "At 90% it switches to personal".
    fn switches_to(&self, id: &str) -> Option<String> {
        let c = self.config();
        if c.settings.auto_switch_mode == AutoSwitchMode::Off {
            return None;
        }
        let accounts = self.usage_accounts();
        let from = accounts.iter().find(|u| u.id == id)?.clone();
        let at = c.settings.auto_switch_at;
        let next = wraithgrid_usage::next_account_in(
            &accounts,
            &from,
            &self.limits.read(),
            wraithgrid_usage::now_ms(),
            at,
            self.switch_order(),
        )?;
        Some(t!(
            "At {at}% it switches to {name}",
            at = at,
            name = next.name
        ))
    }

    pub(in crate::shell) fn status_line(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let fa = crate::theme::faint(cx);
        let r1 = radius(R1);
        let zoom = self.config().settings.ui_zoom as f32;
        let (fit, weeks, branch_fits) = room(f32::from(window.viewport_size().width) / zoom);
        let left =
            wraithgrid_core::prefs::text(&self.config().settings.prefs, "usageShows") == "left";
        let usage_on = self
            .config()
            .settings
            .prefs
            .get("showUsageCard")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let button = |id: SharedString, name: String, tip: String| {
            let el = div()
                .id(id.clone())
                .tab_ring(p.acct)
                .a11y_button(name)
                .flex_none()
                .h(z(20.))
                .px(z(7.))
                .flex()
                .items_center()
                .gap(z(6.))
                .rounded(r1)
                .cursor_pointer()
                .active(move |s| s.bg(p.tx.opacity(PRESS)))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx));
            crate::motion::hover_fill(el, id, None, p.tx.opacity(FILL))
        };
        let now = wraithgrid_usage::now_ms();
        let mut accounts: Vec<AnyElement> = vec![];
        if usage_on {
            let (current, all) = self.status_accounts();
            let several = all.len() > 1;
            for a in all.iter().take(fit) {
                let Some(l) = self.limits.get(&a.id) else {
                    continue;
                };
                let (five, week) = (live_window(l.five_hour, now), live_window(l.seven_day, now));
                let here = several && current.as_deref() == Some(a.id.as_str());
                let mut tip = limits_tip(&a.name, five, week, now);
                if let Some(to) = self.switches_to(&a.id) {
                    tip = format!("{tip}. {to}");
                }
                let number = |w: UsageWindow, unit: &str| {
                    let pct = pct_of(w);
                    div()
                        .flex_none()
                        .text_color(match low(pct) {
                            2 => p.err,
                            1 => p.warn,
                            _ => fa,
                        })
                        .child(format!(
                            "{}%{}{unit}",
                            shown_pct(pct, left),
                            if left {
                                format!(" {}", t!("left"))
                            } else {
                                String::new()
                            }
                        ))
                };
                accounts.push(
                    button(
                        SharedString::from(format!("status-acct-{}", a.id)),
                        tip.clone(),
                        tip,
                    )
                    .child(provider_logo(a.cli.as_str(), &a.name, 12., &p))
                    .child(
                        div()
                            .max_w(z(120.))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if here { p.tx } else { p.mu })
                            .child(a.name.clone()),
                    )
                    .children(five.map(|w| number(w, "")))
                    // Without a session window the week is what counts: always shown then.
                    .children(
                        week.filter(|w| weeks || five.is_none() || low(pct_of(*w)) > 0)
                            .map(|w| number(w, &format!(" {}", t!("wk")))),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_usage(window, cx)))
                    .into_any_element(),
                );
            }
        }

        let branch = (branch_fits && self.side_view() == "grid")
            .then(|| self.git_button(true, window, cx))
            .flatten();
        let running = self.at_work_count(cx);
        let running = (running > 0).then(|| {
            button(
                "status-running".into(),
                t!("{n} running", n = running),
                t!("What runs in the background, with Stop").into(),
            )
            .child(t!("{n} running", n = running))
            .on_click(cx.listener(|this, _, window, cx| this.open_running(window, cx)))
        });
        let update = self.side_update(cx);
        div()
            .id("status-line")
            .role(Role::Group)
            .aria_label(t!("Status"))
            .flex_none()
            .h(z(STATUS))
            .px(z(8.))
            .flex()
            .items_center()
            .gap(z(2.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(z(TEXT_META))
            .text_color(fa)
            .children(accounts)
            .child(div().flex_1())
            .children(branch)
            .children(running)
            .children(update)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{limits_tip, low, room};
    use core::prelude::v1::test;
    use wraithgrid_usage::model::UsageWindow;

    #[test]
    fn a_narrow_window_keeps_the_current_account() {
        assert_eq!(room(420.), (1, false, false));
        assert_eq!(room(620.), (1, false, true));
        assert_eq!(room(1000.), (3, true, true));
        assert!(room(1920.).0 >= 9);
    }

    #[test]
    fn colour_only_when_a_limit_runs_low() {
        assert_eq!(
            [low(79), low(80), low(94), low(95), low(120)],
            [0, 1, 1, 2, 2]
        );
    }

    #[test]
    fn the_tip_says_both_limits() {
        let w = |utilization| UsageWindow {
            utilization,
            resets_at: 0,
        };
        let tip = limits_tip("work", Some(w(0.38)), Some(w(0.61)), 0);
        assert!(tip.starts_with("work: 38% of 5 hours, opens again "));
        assert!(tip.contains("; 61% of the week, opens again "));
        assert!(!limits_tip("work", None, Some(w(0.61)), 0).contains("5 hours"));
    }
}
