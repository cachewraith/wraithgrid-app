//! The Usage screen (`UsageView.tsx`): limits first, as claude words them, for every account
//! whatever its CLI; then the range's totals per account and per model (2.16); then spend: one
//! sentence, a daily chart and two tables. Only claude reports a cost; codex and agy report
//! tokens, so their cost reads "–", never $0. Quiet on purpose: grey until a limit gets close,
//! color only when it matters.

use std::collections::HashMap;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_core::config::Config;
use wraithgrid_usage::format::{fmt_cost, fmt_tokens, reset_label, severity, Severity};
use wraithgrid_usage::model::{
    live_window, summarize_usage, usage_breakdown, UsageData, UsageRange, UsageRow, UsageTotals,
    UsageWindow,
};

/// Each range: its short label, the words a screen reader says, the sentence it ends and its
/// tooltip. Turns are kept per local day, so "24h" reads today's.
const RANGES: &[(UsageRange, &str, &str, &str, &str)] = &[
    (
        UsageRange::Today,
        "24h",
        "24 hours",
        "today",
        "Today (usage is kept per day)",
    ),
    (
        UsageRange::Days7,
        "7d",
        "7 days",
        "in the last 7 days",
        "The last 7 days",
    ),
    (
        UsageRange::Days30,
        "30d",
        "30 days",
        "in the last 30 days",
        "The last 30 days",
    ),
    (
        UsageRange::Days90,
        "90d",
        "90 days",
        "in the last 90 days",
        "The last 90 days",
    ),
];

pub enum UsageViewEvent {
    Close,
}

pub struct UsageView {
    focus: FocusHandle,
    data: UsageData,
    config: Config,
    range: UsageRange,
    scroll: ScrollHandle,
    /// Debug builds: `WRAITHGRID_USAGE_SCROLL=<px>` scrolls down once laid out (screenshots).
    start_scroll: Option<f32>,
    /// Each account's plan as its running CLI reports it ("Claude Max"; `accountInfo`).
    plans: HashMap<String, String>,
    width: crate::page::PageWidth,
}

/// CSS px that follow the app zoom.
fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

/// A cost, or "–" when none of it was reported (codex, agy: tokens only).
fn cost_of(t: &UsageTotals) -> String {
    if t.has_cost() {
        fmt_cost(t.cost_usd)
    } else {
        "–".into()
    }
}

fn row_cost(r: &UsageRow) -> String {
    if r.has_cost() {
        fmt_cost(r.cost_usd)
    } else {
        "–".into()
    }
}

fn turns(n: u64) -> String {
    format!("{n} {}", if n == 1 { "turn" } else { "turns" })
}

/// "62%", or "–" with no prompt tokens to measure.
fn pct_of(r: Option<f64>) -> String {
    r.map_or("–".into(), |r| format!("{}%", (r * 100.0).round()))
}

/// A day under the chart: its weekday's letter ("M"), or "Nov 1" under a long range.
fn axis_label(day: &str, long: bool) -> String {
    match chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(d) if long => d.format("%b %-d").to_string(),
        Ok(d) => d.format("%a").to_string().chars().take(1).collect(),
        Err(_) => day.to_string(),
    }
}

/// "1 pane open", "3 panes open".
fn panes_open(n: usize) -> String {
    format!("{n} {} open", if n == 1 { "pane" } else { "panes" })
}

/// Chat panes per account (`panesPerAccount`).
fn panes_per_account(c: &Config) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for p in c.workspaces.iter().flat_map(|w| &w.panes) {
        if let Some(a) = p.account_id.as_ref().filter(|_| !p.shell) {
            *out.entry(a.clone()).or_default() += 1;
        }
    }
    out
}

/// Every account: open panes first, most used first (#49), then the one new chats use.
fn ordered_accounts(c: &Config) -> Vec<wraithgrid_core::config::Account> {
    let in_use = panes_per_account(c);
    let default = c.settings.default_account_id.clone();
    let mut a = c.accounts.clone();
    a.sort_by_key(|x| {
        (
            std::cmp::Reverse(in_use.get(&x.id).copied().unwrap_or(0)),
            Some(&x.id) != default.as_ref(),
        )
    });
    a
}

impl UsageView {
    pub fn new(data: UsageData, config: Config, cx: &mut Context<Self>) -> Self {
        let start_scroll = std::env::var("WRAITHGRID_USAGE_SCROLL")
            .ok()
            .and_then(|y| y.parse::<f32>().ok())
            .filter(|_| cfg!(debug_assertions));
        UsageView {
            focus: cx.focus_handle(),
            data,
            config,
            range: UsageRange::Days7,
            scroll: ScrollHandle::new(),
            start_scroll,
            plans: HashMap::new(),
            width: crate::page::PageWidth::default(),
        }
    }

    /// The plans the window's chats report, by account.
    pub fn set_plans(&mut self, plans: HashMap<String, String>, cx: &mut Context<Self>) {
        if self.plans != plans {
            self.plans = plans;
            cx.notify();
        }
    }

    /// New data from the store (a poll or a finished turn).
    pub fn set_data(&mut self, data: UsageData, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }

    fn ws_name(&self, id: &Option<String>) -> String {
        id.as_ref()
            .and_then(|id| self.config.workspaces.iter().find(|w| &w.id == id))
            .map_or_else(|| "Deleted project".into(), |w| w.name.clone())
    }

    /// One limit window as the headline: a big number, a thin bar, the reset beside it.
    fn limit_row(&self, label: &'static str, w: UsageWindow, now: i64, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let pct = (w.utilization * 100.0).round() as i64;
        let sev = severity(w.utilization);
        let color = match sev {
            // `.sev-ok { --sev: var(--mu) }`.
            Severity::Ok => theme.muted_foreground,
            Severity::Warn => theme.warning,
            Severity::Err => theme.danger,
        };
        let num = if sev == Severity::Ok {
            theme.foreground
        } else {
            color
        };
        div()
            .id(label)
            .role(Role::Meter)
            .aria_label(format!("{label}: {pct}%"))
            .flex_1()
            .min_w(px(0.))
            .pt(z(8.))
            .pb(z(16.))
            .flex()
            .flex_col()
            .gap(z(12.))
            .child(
                div()
                    .text_size(z(13.))
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .child(
                        // `.ul-pct`: 22px (`refresh.css` over `ui.css`'s 32), weight 400.
                        div()
                            .text_size(z(22.))
                            .line_height(relative(1.))
                            .text_color(num)
                            .child(pct.to_string()),
                    )
                    .child(
                        div()
                            .ml(px(1.))
                            .text_size(z(14.))
                            .text_color(if sev == Severity::Ok {
                                theme.muted_foreground
                            } else {
                                color
                            })
                            .child("%"),
                    ),
            )
            .child(
                // `.ul-bar`: 4px, radius 2 (`parts.css`).
                div()
                    .h(z(4.))
                    .rounded(z(2.))
                    .bg(theme.border)
                    .overflow_hidden()
                    // `u-grow`: the bar grows to its share.
                    .child({
                        let share = (w.utilization as f32).clamp(0.0, 1.0);
                        crate::motion::animate(
                            div().h_full().rounded(z(2.)).bg(color),
                            SharedString::from(format!("ubar-{label}")),
                            250,
                            crate::motion::ui_ease(),
                            move |d, t| d.w(relative(share * t)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .text_size(z(12.))
                    .text_color(theme.muted_foreground.opacity(0.8))
                    .child(reset_label(w.resets_at, now))
                    .when(sev == Severity::Err, |d| {
                        d.child(div().text_color(color).child(" · almost out"))
                    }),
            )
    }

    fn section(&self, id: &'static str, title: String, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(title.clone())
            .mt(z(24.))
            .pt(z(32.))
            .pb(z(6.))
            .border_t_1()
            .border_color(theme.foreground.opacity(0.08))
            .flex()
            .flex_col()
            // `.u-sec h2` (parts.css): sentence case, the text colour, semibold.
            .child(crate::page::heading(title, None, cx).mb(z(6.)))
    }

    /// One table row: the first cell takes the room, the others are right-aligned numbers.
    fn table_row(cells: Vec<String>, head: bool, dim: &[usize], cx: &App) -> Div {
        let theme = cx.theme();
        let n = cells.len();
        div()
            .flex()
            .items_center()
            // `.u-tbl td, .u-tbl th`: 12px above and below.
            .py(z(12.))
            .border_b_1()
            .border_color(theme.border)
            .text_size(z(if head { 12. } else { 13. }))
            .when(head, |d| d.text_color(theme.muted_foreground.opacity(0.8)))
            .children(cells.into_iter().enumerate().map(|(i, c)| {
                div()
                    .when(i == 0, |d| d.flex_1().min_w(px(0.)))
                    .when(i > 0, |d| {
                        d.w(relative(if n > 4 { 0.14 } else { 0.16 })).text_right()
                    })
                    .when(dim.contains(&i), |d| {
                        d.text_color(theme.muted_foreground.opacity(0.8))
                    })
                    .truncate()
                    .child(c)
            }))
    }

    /// Per account or per model in the range: turns, tokens, cache hits, cost.
    fn breakdown(
        &self,
        head: &str,
        rows: &[UsageRow],
        name: impl Fn(&Option<String>) -> String,
        cx: &App,
    ) -> Option<Div> {
        if rows.is_empty() {
            return None;
        }
        Some(
            div()
                .mb(z(18.))
                .flex()
                .flex_col()
                .child(Self::table_row(
                    ["", "Turns", "Tokens", "Cache hits", "Cost"]
                        .iter()
                        .enumerate()
                        .map(|(i, h)| {
                            if i == 0 {
                                head.to_string()
                            } else {
                                h.to_string()
                            }
                        })
                        .collect(),
                    true,
                    &[],
                    cx,
                ))
                .children(rows.iter().map(|r| {
                    // A model not recorded reads quieter (`u-dim`).
                    let dim: &[usize] = if r.key.is_none() && head == "Model" {
                        &[0]
                    } else {
                        &[]
                    };
                    Self::table_row(
                        vec![
                            name(&r.key),
                            r.turns.to_string(),
                            fmt_tokens(r.tokens),
                            pct_of(r.cache_hit_rate()),
                            row_cost(r),
                        ],
                        false,
                        dim,
                        cx,
                    )
                })),
        )
    }
}

impl EventEmitter<UsageViewEvent> for UsageView {}

impl Focusable for UsageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UsageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if let Some(y) = self.start_scroll {
            let max = self.scroll.max_offset().y;
            if max > px(0.) {
                self.scroll.set_offset(point(px(0.), -max.min(px(y))));
            }
            if max >= px(y) {
                self.start_scroll = None;
            }
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let now = wraithgrid_usage::now_ms();
        let pad = crate::page::side_pad(self.width.get());
        let sum = summarize_usage(&self.data, self.range, now);
        let bd = usage_breakdown(&self.data, self.range, now);
        let tot = bd.total.clone();
        let sentence = RANGES
            .iter()
            .find(|r| r.0 == self.range)
            .map_or("", |r| r.3);
        let faint = theme.muted_foreground.opacity(0.8);
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.1),
        );
        let ranges = RANGES.iter().map(|(r, label, name, _, title)| {
            let r = *r;
            let on = self.range == r;
            let title = *title;
            div()
                .id(SharedString::from(format!("range-{label}")))
                .role(Role::RadioButton)
                .aria_label(*name)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .min_h(z(28.))
                .min_w(z(32.))
                .px(z(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(6.5))
                .text_size(z(13.))
                .cursor_pointer()
                .when(on, |d| d.bg(fill2).text_color(theme.foreground))
                .when(!on, |d| {
                    d.text_color(theme.muted_foreground)
                        .hover(|s| s.text_color(theme.foreground))
                })
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(title).build(window, cx)
                })
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.range = r;
                    cx.notify();
                }))
        });

        // ---- Plan limits ----
        let in_use = panes_per_account(&self.config);
        let accounts = ordered_accounts(&self.config);
        let mut limits = self.section("u-lim", "Plan limits".into(), cx);
        if accounts.is_empty() {
            limits = limits.child(
                div()
                    .text_size(z(12.5))
                    .text_color(faint)
                    .child("Add an account to see its usage."),
            );
        }
        for (i, a) in accounts.iter().enumerate() {
            let spec = a.cli.spec();
            let l = spec
                .reports_limits
                .then(|| self.data.limits.get(&a.id))
                .flatten();
            let five = l.and_then(|l| live_window(l.five_hour, now));
            let week = l.and_then(|l| live_window(l.seven_day, now));
            let none = if spec.reports_limits {
                "Shows after this account’s next chat turn.".to_string()
            } else if spec.chat {
                format!("{} doesn’t report usage limits.", spec.label)
            } else {
                format!(
                    "Usage isn’t available for {}: its panes run as terminals.",
                    spec.label
                )
            };
            let open = in_use.get(&a.id).copied().unwrap_or(0);
            let used = sum.accounts.get(&a.id).map(|u| u.totals);
            limits = limits.child(
                div()
                    .id(SharedString::from(format!("u-acct-{}", a.id)))
                    .role(Role::Group)
                    .aria_label(format!("Account {}", a.name))
                    .when(i > 0, |d| d.mt(z(32.)))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(z(10.))
                            .flex()
                            .items_center()
                            .gap(z(8.))
                            .text_size(z(14.))
                            .child(crate::page::account_avatar(
                                a.cli.as_str(),
                                &a.name,
                                18.,
                                cx,
                            ))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(a.name.clone()),
                            )
                            .when_some(self.plans.get(&a.id).cloned(), |d, plan| {
                                d.child(div().text_size(z(12.)).text_color(faint).child(plan))
                            })
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_color(if open > 0 {
                                        theme.muted_foreground
                                    } else {
                                        faint
                                    })
                                    .child(if open > 0 {
                                        panes_open(open)
                                    } else {
                                        "No panes open".into()
                                    }),
                            ),
                    )
                    .when(five.is_some() || week.is_some(), |d| {
                        d.child(
                            div()
                                .mt(z(16.))
                                .flex()
                                // `.u-lims`: 32 between the limits.
                                .gap(z(32.))
                                .when_some(five, |d, w| {
                                    d.child(self.limit_row("Current session", w, now, cx))
                                })
                                .when_some(week, |d, w| {
                                    d.child(self.limit_row("Weekly", w, now, cx))
                                }),
                        )
                    })
                    .when(five.is_none() && week.is_none(), |d| {
                        d.child(div().text_size(z(12.5)).text_color(faint).child(none))
                    })
                    .when_some(used.filter(|u| u.turns > 0), |d, u| {
                        d.child(
                            div()
                                .mt(z(8.))
                                .text_size(z(12.))
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} tokens over {} {sentence}{}",
                                    fmt_tokens(u.tokens),
                                    turns(u.turns),
                                    if u.has_cost() {
                                        format!(" · {}", fmt_cost(u.cost_usd))
                                    } else {
                                        String::new()
                                    }
                                )),
                        )
                    }),
            );
        }

        // ---- Totals (2.16) ----
        let cell = |label: &'static str, value: String, note: Option<String>| {
            div()
                .min_w(z(112.))
                .flex_1()
                .pt(z(11.))
                .pb(z(12.))
                .flex()
                .flex_col()
                .gap(z(3.))
                .child(
                    div()
                        .text_size(z(12.))
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(z(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.15))
                        .child(value),
                )
                .when_some(note, |d, n| {
                    d.child(
                        div()
                            .text_size(z(11.5))
                            .text_color(faint)
                            .truncate()
                            .child(n),
                    )
                })
        };
        let names: HashMap<String, String> = self
            .config
            .accounts
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let totals = self
            .section("u-tot", format!("Totals {sentence}"), cx)
            .when(tot.turns == 0, |d| {
                d.child(
                    div()
                        .text_size(z(12.5))
                        .text_color(faint)
                        .child(format!("No chat turns {sentence}.")),
                )
            })
            .when(tot.turns > 0, |d| {
                let cost_note = if !tot.has_cost() {
                    Some("not reported by these CLIs".to_string())
                } else if tot.unpriced > 0 {
                    Some(format!("{} without a cost", turns(tot.unpriced)))
                } else {
                    None
                };
                d.child(
                    div()
                        .id("u-tot-cells")
                        .role(Role::Group)
                        .aria_label("Totals")
                        .mb(z(18.))
                        .flex()
                        .flex_wrap()
                        .gap_x(z(16.))
                        .border_t_1()
                        .border_b_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .child(cell("Cost", row_cost(&tot), cost_note))
                        .child(cell("Turns", tot.turns.to_string(), None))
                        .child(cell("Input", fmt_tokens(tot.input), None))
                        .child(cell("Output", fmt_tokens(tot.output), None))
                        .child(cell("Cache read", fmt_tokens(tot.cache_read), None))
                        .child(cell("Cache write", fmt_tokens(tot.cache_write), None))
                        .child(cell(
                            "Cache hit rate",
                            pct_of(tot.cache_hit_rate()),
                            Some("of prompt tokens".into()),
                        )),
                )
                .children(self.breakdown(
                    "Account",
                    &bd.accounts,
                    |id| {
                        match id {
                            None => "No account".into(),
                            Some(id) => names
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| "Removed account".into()),
                        }
                    },
                    cx,
                ))
                .children(self.breakdown(
                    "Model",
                    &bd.models,
                    |m| m.clone().unwrap_or_else(|| "Not recorded".into()),
                    cx,
                ))
            });

        // ---- Spend ----
        // Daily cost of all accounts together, oldest first; the range's days darker.
        let mut daily: Vec<(String, f64)> = Vec::new();
        for acct in sum.accounts.values() {
            for (i, d) in acct.daily.iter().enumerate() {
                if daily.len() <= i {
                    daily.push((d.day.clone(), 0.0));
                }
                daily[i].1 += d.cost_usd;
            }
        }
        let top = daily.iter().map(|d| d.1).fold(0.0_f64, f64::max);
        let max = top.max(0.0001);
        let in_range = self.range.days() as usize;
        let n = daily.len();
        let bars = daily.iter().enumerate().map(|(i, (_, cost))| {
            let on = i + in_range >= n;
            let h = if *cost > 0.0 {
                (*cost / max).max(0.03) as f32
            } else {
                0.0
            };
            div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .w_full()
                        .rounded_t(px(2.))
                        .bg(theme.foreground.opacity(if on { 0.6 } else { 0.22 }))
                        .h(relative(h)),
                )
        });
        let axis = if n > 10 {
            vec![
                daily
                    .first()
                    .map(|d| axis_label(&d.0, true))
                    .unwrap_or_default(),
                "Today".to_string(),
            ]
        } else {
            daily
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    if i + 1 == n {
                        "Today".into()
                    } else {
                        axis_label(&d.0, false)
                    }
                })
                .collect()
        };
        let projects: Vec<Div> = sum
            .projects
            .iter()
            .map(|p| {
                Self::table_row(
                    vec![
                        self.ws_name(&p.workspace_id),
                        p.totals.turns.to_string(),
                        fmt_tokens(p.totals.tokens),
                        cost_of(&p.totals),
                    ],
                    false,
                    &[],
                    cx,
                )
            })
            .collect();
        let chats: Vec<Div> = sum
            .chats
            .iter()
            .map(|c| {
                let cost = if c.has_cost() {
                    fmt_cost(c.cost_usd)
                } else {
                    "–".into()
                };
                Self::table_row(
                    vec![
                        if c.title.is_empty() {
                            "Untitled chat".into()
                        } else {
                            c.title.clone()
                        },
                        self.ws_name(&c.workspace_id),
                        cost,
                    ],
                    false,
                    &[1],
                    cx,
                )
            })
            .collect();
        let spend = self
            .section("u-spend", "Spend".into(), cx)
            .child(
                div()
                    .mb(z(16.))
                    .flex()
                    .items_baseline()
                    .gap(z(4.))
                    .text_size(z(13.))
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .text_size(z(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(cost_of(&sum.total)),
                    )
                    .child(format!(
                        "over {} and {} tokens {sentence}.",
                        turns(sum.total.turns),
                        fmt_tokens(sum.total.tokens)
                    )),
            )
            .when(!daily.is_empty(), |d| {
                d.child(
                    div()
                        .mb(z(22.))
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(z(12.))
                                .text_color(faint)
                                .child("Cost per day")
                                .when(top > 0.0, |d| d.child(format!("{} top", fmt_cost(top)))),
                        )
                        .child(
                            div()
                                .h(z(90.))
                                .flex()
                                .gap(px(3.))
                                .border_b_1()
                                .border_color(theme.foreground.opacity(0.08))
                                .children(bars),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(z(11.))
                                .text_color(faint)
                                .children(axis.into_iter().map(|a| div().child(a))),
                        ),
                )
            })
            .when(projects.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(z(12.5))
                        .text_color(faint)
                        .child(format!("No chat turns {sentence}.")),
                )
            })
            .when(!projects.is_empty(), |d| {
                d.child(
                    div()
                        .mb(z(18.))
                        .child(Self::table_row(
                            vec![
                                "Project".into(),
                                "Turns".into(),
                                "Tokens".into(),
                                "Cost".into(),
                            ],
                            true,
                            &[],
                            cx,
                        ))
                        .children(projects),
                )
            })
            .when(!chats.is_empty(), |d| {
                d.child(
                    div()
                        .mb(z(18.))
                        .child(Self::table_row(
                            vec!["Chat".into(), "Project".into(), "Cost".into()],
                            true,
                            &[],
                            cx,
                        ))
                        .children(chats),
                )
            });

        div()
            .id("usage")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .relative()
            .bg(theme.background)
            .line_height(relative(1.5))
            .child(self.width.measure())
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(UsageViewEvent::Close);
                }
            }))
            .child(
                // `.page.u-page` / `.page-in`: left-aligned, 760px.
                div()
                    .w_full()
                    .max_w(z(crate::page::PAGE_WIDTH + 2. * pad))
                    .pt(z(30.))
                    .px(z(pad))
                    .pb(z(64.))
                    .flex()
                    .flex_col()
                    .gap(z(30.))
                    .child(
                        div()
                            .mb(z(8.))
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(z(16.))
                            .child(
                                div()
                                    .text_size(z(22.))
                                    .line_height(relative(1.25))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Usage"),
                            )
                            .child(
                                div()
                                    .id("u-range")
                                    .role(Role::RadioGroup)
                                    .aria_label("Range")
                                    .p(z(3.))
                                    .flex()
                                    .gap(z(2.))
                                    .rounded(z(9.))
                                    .bg(fill)
                                    .children(ranges),
                            ),
                    )
                    .child(limits)
                    .child(totals)
                    .child(spend)
                    .child(
                        div()
                            .mt(z(8.))
                            .text_size(z(12.))
                            .line_height(relative(1.5))
                            .text_color(faint)
                            .child("Limits are what each CLI reported after its last turn. Cost comes only from claude, at API prices (on Pro or Max you pay your plan, not this); Codex and Antigravity report tokens, so their cost shows as –. Turns are kept per day, so 24h is today. Turns recorded before models were kept show as “Not recorded”. Terminal panes are not measured."),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn words_for_shares_and_panes() {
        assert_eq!(pct_of(None), "–");
        assert_eq!(pct_of(Some(0.624)), "62%");
        assert_eq!(panes_open(1), "1 pane open");
        assert_eq!(panes_open(3), "3 panes open");
        assert_eq!(turns(1), "1 turn");
        assert_eq!(RANGES.len(), 4);
        assert_eq!(RANGES[3].0.days(), 90);
        assert_eq!(axis_label("2026-11-01", true), "Nov 1");
        assert_eq!(axis_label("2026-11-02", false), "M");
    }

    #[test]
    fn accounts_with_open_panes_come_first_then_the_default() {
        let acct = |id: &str| {
            serde_json::json!({
                "id": id, "name": id, "configDir": format!("~/.{id}"),
                "color": "#7c5cff", "signedIn": true, "imported": false
            })
        };
        let c = wraithgrid_core::config::parse_config(
            &serde_json::json!({
                "version": 1,
                "claudePath": "",
                "recentFolders": [],
                "accounts": [acct("a"), acct("b"), acct("c")],
                "workspaces": [{ "id": "w", "name": "w", "layout": null, "panes": [
                    { "id": "p1", "accountId": "b", "cwd": "~", "args": [], "shell": false, "title": "" }
                ] }],
                "activeWorkspace": "w",
                "settings": { "defaultAccountId": "c" }
            }),
            false,
        )
        .unwrap();
        let ids: Vec<String> = ordered_accounts(&c).into_iter().map(|a| a.id).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
    }
}
