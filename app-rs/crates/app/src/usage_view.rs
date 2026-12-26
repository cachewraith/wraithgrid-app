//! The Usage screen (`UsageView.tsx`): limits first, as claude words them, for every account
//! whatever its CLI; then the range's totals per account and per model (2.16); then spend: one
//! sentence, a daily chart (hover a day for its cost) and two sortable tables. Only claude
//! reports a cost; codex and agy report tokens, so their cost reads "–", never $0. Quiet on
//! purpose: grey until a limit gets close, color only when it matters. Redrawn every 30 s so
//! the reset times and expired windows stay true (`useTicker(30_000)`).

use crate::tokens::cpx;
use std::collections::HashMap;
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tn, tr};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_core::config::Config;
use wraithgrid_usage::format::{fmt_cost, fmt_tokens, reset_label, severity, Severity};
use wraithgrid_usage::model::{
    live_window, summarize_usage, usage_breakdown, UsageData, UsageRange, UsageRow, UsageTotals,
    UsageWindow,
};
use wraithgrid_usage::sort::{sort_rows, Sort, SortDir, SortValue};

/// `@container main (max-width: 560px)`: the limits in one column, no Tokens column.
const NARROW: f32 = 560.;

/// The projects table's columns.
#[derive(Clone, Copy, PartialEq)]
enum ProjCol {
    Name,
    Turns,
    Tokens,
    Cost,
}

/// The chats table's columns.
#[derive(Clone, Copy, PartialEq)]
enum ChatCol {
    Title,
    Project,
    Cost,
}

/// Each range: its short label, the words a screen reader says, the sentence it ends and its
/// tooltip. Turns are kept per local day, so "24h" reads today's.
const RANGES: &[(UsageRange, &str, &str, &str, &str)] = &[
    (
        UsageRange::Today,
        "24h",
        mark!("24 hours"),
        "today",
        mark!("Today (usage is kept per day)"),
    ),
    (
        UsageRange::Days7,
        "7d",
        mark!("7 days"),
        mark!("in the last 7 days"),
        mark!("The last 7 days"),
    ),
    (
        UsageRange::Days30,
        "30d",
        mark!("30 days"),
        mark!("in the last 30 days"),
        mark!("The last 30 days"),
    ),
    (
        UsageRange::Days90,
        "90d",
        mark!("90 days"),
        mark!("in the last 90 days"),
        mark!("The last 90 days"),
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
    proj_sort: Sort<ProjCol>,
    chat_sort: Sort<ChatCol>,
    /// The chart's day under the pointer (its index in the series).
    hover: Option<usize>,
    _tick: Task<()>,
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
    tn!(n, "{n} turn", "{n} turns")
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

/// A hovered day in the chart's caption ("Tue, Nov 3"), or in its tooltip ("Nov 3").
fn day_label(day: &str, weekday: bool) -> String {
    match chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(d) if weekday => d.format("%a, %b %-d").to_string(),
        Ok(d) => d.format("%b %-d").to_string(),
        Err(_) => day.to_string(),
    }
}

/// The Tokens cell's tooltip: the four kinds apart.
fn tokens_tip(r: &UsageRow) -> String {
    t!(
        "{input} in · {output} out · {cache_read} cache read · {cache_write} cache write",
        input = fmt_tokens(r.input),
        output = fmt_tokens(r.output),
        cache_read = fmt_tokens(r.cache_read),
        cache_write = fmt_tokens(r.cache_write)
    )
}

/// The cell indexes a table shows: narrow, a middle column (Tokens, the third) goes, never a
/// table's last one (the chats' Cost).
fn shown_columns(n: usize, narrow: bool) -> Vec<usize> {
    (0..n).filter(|&i| !(narrow && i == 2 && n > 3)).collect()
}

/// "1 pane open", "3 panes open".
fn panes_open(n: usize) -> String {
    tn!(n, "{n} pane open", "{n} panes open")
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
            proj_sort: Sort::new(ProjCol::Cost, SortDir::Desc),
            chat_sort: Sort::new(ChatCol::Cost, SortDir::Desc),
            hover: None,
            _tick: cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }),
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
            .map_or_else(|| t!("Deleted project").into(), |w| w.name.clone())
    }

    /// One limit window: a thin bar, how much of it is used, and when it opens again.
    fn limit_cell(
        &self,
        account: &str,
        label: &'static str,
        w: Option<UsageWindow>,
        now: i64,
        cx: &App,
    ) -> Div {
        let p = crate::page::pal(cx);
        let cell = div().flex_1().min_w(px(0.)).flex().flex_col().gap(z(4.));
        let Some(w) = w else {
            return cell.text_color(p.fa).child("–");
        };
        let pct = (w.utilization * 100.0).round() as i64;
        let (color, ink) = match severity(w.utilization) {
            Severity::Ok => (p.mu, p.tx),
            Severity::Warn => (p.warn, p.warn),
            Severity::Err => (p.err, p.err),
        };
        let share = (w.utilization as f32).clamp(0.0, 1.0);
        // The bar grows to its share.
        let bar = crate::motion::animate(
            div().h_full().rounded_full().bg(color),
            SharedString::from(format!("ubar-{account}-{label}")),
            200,
            crate::motion::ui_ease(),
            move |d, t| d.w(relative(share * t)),
        );
        cell.child(
            div()
                .id(SharedString::from(format!("u-{account}-{label}")))
                .role(Role::Meter)
                .aria_label(format!("{label}: {pct}%"))
                .flex()
                .items_center()
                .gap(z(10.))
                .child(
                    div()
                        .flex_1()
                        .max_w(z(120.))
                        .h(z(3.))
                        .rounded_full()
                        .bg(p.fill2)
                        .overflow_hidden()
                        .child(bar),
                )
                .child(div().flex_none().text_color(ink).child(format!("{pct}%"))),
        )
        .child(
            div()
                .truncate()
                .text_size(z(12.))
                .text_color(p.fa)
                .child(reset_label(w.resets_at, now)),
        )
    }

    fn section(&self, id: &'static str, title: String, cx: &App) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .child(crate::page::section_head(title, None, None, cx))
    }

    /// A row's cells: the first takes the room, the others are right-aligned numbers.
    fn cells(cells: Vec<AnyElement>, dim: &[usize], narrow: bool, cx: &App) -> Vec<Div> {
        let faint = cx.theme().muted_foreground.opacity(0.8);
        let n = cells.len();
        let shown = shown_columns(n, narrow);
        cells
            .into_iter()
            .enumerate()
            .filter(|(i, _)| shown.contains(i))
            .map(|(i, c)| {
                div()
                    .when(i == 0, |d| d.flex_1().min_w(px(0.)))
                    .when(i > 0, |d| {
                        d.w(relative(if n > 4 { 0.14 } else { 0.16 })).text_right()
                    })
                    .when(dim.contains(&i), |d| d.text_color(faint))
                    .truncate()
                    .child(c)
            })
            .collect()
    }

    /// `.u-tbl th`: 12px in `--fa`, 12px above and below, a hairline under.
    fn head_row(cells: Vec<AnyElement>, narrow: bool, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .flex()
            .items_center()
            .py(z(9.))
            .border_b_1()
            .border_color(theme.foreground.opacity(0.08))
            .text_size(z(12.))
            .text_color(theme.muted_foreground.opacity(0.8))
            .children(Self::cells(cells, &[], narrow, cx))
    }

    /// `.u-tbl td`: 13px, a hairline under, `--hover` under the pointer.
    fn body_row(
        id: SharedString,
        cells: Vec<AnyElement>,
        dim: &[usize],
        narrow: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let row = div()
            .id(id.clone())
            .flex()
            .items_center()
            .py(z(9.))
            .border_b_1()
            .border_color(theme.foreground.opacity(0.08))
            .text_size(z(13.))
            .children(Self::cells(cells, dim, narrow, cx));
        crate::motion::hover_fill(row, id, None, theme.foreground.opacity(0.06))
    }

    /// A sortable header (`SortTh`): the name and a chevron (down: largest or Z first, up: the
    /// other way), hidden until the pointer is over it or the table is sorted by it.
    #[allow(clippy::too_many_arguments)]
    fn sort_head<K: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        label: &'static str,
        k: K,
        first: SortDir,
        lead: bool,
        sort: fn(&mut Self) -> &mut Sort<K>,
        cur: Sort<K>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (tx, fa) = (theme.foreground, theme.muted_foreground.opacity(0.8));
        let on = cur.of(k);
        let group = SharedString::from(format!("{id}-g"));
        let chev =
            crate::icons::named("Chevron", z(10.), if on.is_some() { tx } else { fa }).map(|svg| {
                crate::motion::turn(
                    SharedString::from(format!("{id}-chev")),
                    on == Some(SortDir::Asc),
                    svg,
                    std::f32::consts::FRAC_PI_2,
                    -std::f32::consts::FRAC_PI_2,
                )
            });
        let button = div()
            .id(id)
            .group(group.clone())
            .role(Role::Button)
            .aria_label(match on {
                Some(SortDir::Asc) => t!("{label}, sorted ascending", label = label),
                Some(SortDir::Desc) => t!("{label}, sorted descending", label = label),
                None => t!("Sort by {label}", label = label),
            })
            .flex()
            .items_center()
            .gap(z(2.))
            // Number columns read right to left: the chevron before the name.
            .when(!lead, |d| d.flex_row_reverse())
            .cursor_pointer()
            .text_color(if on.is_some() { tx } else { fa })
            .hover(move |s| s.text_color(tx))
            .child(label)
            .child(
                div()
                    .flex()
                    .opacity(if on.is_some() { 1. } else { 0. })
                    .when(on.is_none(), |d| d.group_hover(group, |s| s.opacity(0.5)))
                    .children(chev),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let s = sort(this);
                *s = s.click(k, first);
                cx.notify();
            }));
        div()
            .flex()
            .when(!lead, |d| d.justify_end())
            .child(button)
            .into_any_element()
    }

    /// Per account or per model in the range: turns, tokens, cache hits, cost.
    fn breakdown(
        &self,
        head: &str,
        rows: &[UsageRow],
        name: impl Fn(&Option<String>) -> String,
        narrow: bool,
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
                .child(Self::head_row(
                    [
                        head,
                        t!("Turns"),
                        t!("Tokens"),
                        t!("Cache hits"),
                        t!("Cost"),
                    ]
                    .iter()
                    .map(|h| h.to_string().into_any_element())
                    .collect(),
                    narrow,
                    cx,
                ))
                .children(rows.iter().map(|r| {
                    // A model not recorded reads quieter (`u-dim`).
                    let dim: &[usize] = if r.key.is_none() && head == t!("Model") {
                        &[0]
                    } else {
                        &[]
                    };
                    let key = format!("u-bd-{head}-{}", r.key.as_deref().unwrap_or("-"));
                    let tip = tokens_tip(r);
                    Self::body_row(
                        SharedString::from(key.clone()),
                        vec![
                            name(&r.key).into_any_element(),
                            r.turns.to_string().into_any_element(),
                            div()
                                .id(SharedString::from(format!("{key}-tok")))
                                .tooltip(move |window, cx| {
                                    crate::tooltip::tip(tip.clone()).build(window, cx)
                                })
                                .child(fmt_tokens(r.tokens))
                                .into_any_element(),
                            pct_of(r.cache_hit_rate()).into_any_element(),
                            row_cost(r).into_any_element(),
                        ],
                        dim,
                        narrow,
                        cx,
                    )
                })),
        )
    }
}

impl EventEmitter<UsageViewEvent> for UsageView {}

/// Two shares of a row.
fn twice(mut d: Div) -> Div {
    d.style().flex_grow = Some(2.);
    d
}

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
        let narrow = self.width.get() <= NARROW;
        let sum = summarize_usage(&self.data, self.range, now);
        let bd = usage_breakdown(&self.data, self.range, now);
        let tot = bd.total.clone();
        let sentence = RANGES
            .iter()
            .find(|r| r.0 == self.range)
            .map_or("", |r| tr(r.3));
        let faint = theme.muted_foreground.opacity(0.8);
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.1),
        );
        let ranges = RANGES.iter().map(|(r, label, name, _, title)| {
            let r = *r;
            let on = self.range == r;
            let title = tr(title);
            div()
                .id(SharedString::from(format!("range-{label}")))
                .role(Role::RadioButton)
                .aria_label(tr(name))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .min_h(z(28.))
                .min_w(z(32.))
                .px(z(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::radius(crate::tokens::R1))
                .text_size(z(13.))
                .cursor_pointer()
                .when(on, |d| d.bg(fill2).text_color(theme.foreground))
                .when(!on, |d| {
                    d.text_color(theme.muted_foreground)
                        .hover(|s| s.text_color(theme.foreground))
                })
                .tooltip(move |window, cx| crate::tooltip::tip(title).build(window, cx))
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.range = r;
                    cx.notify();
                }))
        });

        // ---- Plan limits ----
        let in_use = panes_per_account(&self.config);
        let accounts = ordered_accounts(&self.config);
        let mut limits = self.section("u-lim", t!("Limits").into(), cx);
        if accounts.is_empty() {
            limits = limits.child(
                div()
                    .py(z(10.))
                    .text_size(z(13.))
                    .text_color(faint)
                    .child(t!("Add an account to see its usage.")),
            );
        } else if !narrow {
            let col = |t: &'static str| div().flex_1().min_w(px(0.)).child(t);
            limits = limits.child(
                div()
                    .py(z(8.))
                    .flex()
                    .gap(z(24.))
                    .text_size(z(12.))
                    .text_color(faint)
                    .child(col(t!("Account")).map(twice))
                    .child(col(t!("5 hours")))
                    .child(col(t!("Week"))),
            );
        }
        for a in accounts.iter() {
            let spec = a.cli.spec();
            let l = spec
                .reports_limits
                .then(|| self.data.limits.get(&a.id))
                .flatten();
            let five = l.and_then(|l| live_window(l.five_hour, now));
            let week = l.and_then(|l| live_window(l.seven_day, now));
            let none = if spec.reports_limits {
                t!("Shows after this account’s next chat turn.").to_string()
            } else if spec.chat {
                t!("{label} doesn’t report usage limits.", label = spec.label)
            } else {
                t!(
                    "Usage isn’t available for {label}: its panes run as terminals.",
                    label = spec.label
                )
            };
            let open = in_use.get(&a.id).copied().unwrap_or(0);
            let used = sum.accounts.get(&a.id).map(|u| u.totals);
            let mut facts: Vec<String> = vec![];
            if let Some(u) = used.filter(|u| u.turns > 0) {
                facts.push(t!("{n} tokens", n = fmt_tokens(u.tokens)));
                facts.push(turns(u.turns));
                if u.has_cost() {
                    facts.push(fmt_cost(u.cost_usd));
                }
            }
            if open > 0 {
                facts.push(panes_open(open));
            }
            let who = div()
                .min_w(px(0.))
                .flex()
                .items_center()
                .gap(z(10.))
                .child(crate::shell::provider_mark(
                    a.cli.as_str(),
                    &a.name,
                    16.,
                    cx,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(z(8.))
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(a.name.clone()),
                                )
                                .when_some(self.plans.get(&a.id).cloned(), |d, plan| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(z(12.))
                                            .text_color(faint)
                                            .child(plan),
                                    )
                                }),
                        )
                        .when(!facts.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(z(12.))
                                    .text_color(faint)
                                    .child(facts.join(" · ")),
                            )
                        }),
                );
            let known = five.is_some() || week.is_some();
            let row = div()
                .id(SharedString::from(format!("u-acct-{}", a.id)))
                .role(Role::Group)
                .aria_label(t!("Account {name}", name = a.name));
            limits = limits.child(
                div()
                    .id(SharedString::from(format!("u-line-{}", a.id)))
                    .child(
                        row.min_h(z(56.))
                            .py(z(8.))
                            .flex()
                            .when(narrow, |d| d.flex_col().gap(z(8.)))
                            .when(!narrow, |d| d.items_center().gap(z(24.)))
                            .border_b_1()
                            .border_color(theme.foreground.opacity(0.08))
                            .text_size(z(13.))
                            .child(if narrow {
                                who.w_full()
                            } else {
                                who.flex_1().map(twice)
                            })
                            .map(|d| {
                                if !known {
                                    return d.child(
                                        div()
                                            .min_w(px(0.))
                                            .when(!narrow, |d| d.flex_1().map(twice))
                                            .text_size(z(12.))
                                            .text_color(faint)
                                            .child(none),
                                    );
                                }
                                let five = self.limit_cell(&a.id, t!("5 hours"), five, now, cx);
                                let week = self.limit_cell(&a.id, t!("Week"), week, now, cx);
                                if narrow {
                                    d.child(
                                        div().w_full().flex().gap(z(16.)).child(five).child(week),
                                    )
                                } else {
                                    d.child(five).child(week)
                                }
                            }),
                    ),
            );
        }

        // ---- Totals (2.16) ----
        let cell = |label: &'static str, value: String, note: Option<String>| {
            div()
                .min_w(z(96.))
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
                        .text_size(z(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.3))
                        .child(value),
                )
                .when_some(note, |d, n| {
                    d.child(
                        div()
                            .text_size(z(12.))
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
            .section("u-tot", t!("Totals {sentence}", sentence = sentence), cx)
            .when(tot.turns == 0, |d| {
                d.child(
                    div()
                        .text_size(z(13.))
                        .text_color(faint)
                        .child(t!("No chat turns {sentence}.", sentence = sentence)),
                )
            })
            .when(tot.turns > 0, |d| {
                let cost_note = if !tot.has_cost() {
                    Some(t!("not reported by these CLIs").to_string())
                } else if tot.unpriced > 0 {
                    Some(t!(
                        "{unpriced} without a cost",
                        unpriced = turns(tot.unpriced)
                    ))
                } else {
                    None
                };
                d.child(
                    div()
                        .id("u-tot-cells")
                        .role(Role::Group)
                        .aria_label(t!("Totals"))
                        .mb(z(18.))
                        .flex()
                        .flex_wrap()
                        .gap_x(z(16.))
                        .border_b_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .child(cell(t!("Cost"), row_cost(&tot), cost_note))
                        .child(cell(t!("Turns"), tot.turns.to_string(), None))
                        .child(cell(t!("Input"), fmt_tokens(tot.input), None))
                        .child(cell(t!("Output"), fmt_tokens(tot.output), None))
                        .child(cell(t!("Cache read"), fmt_tokens(tot.cache_read), None))
                        .child(cell(t!("Cache write"), fmt_tokens(tot.cache_write), None))
                        .child(cell(
                            t!("Cache hit rate"),
                            pct_of(tot.cache_hit_rate()),
                            Some(t!("of prompt tokens").into()),
                        )),
                )
                .children(self.breakdown(
                    t!("Account"),
                    &bd.accounts,
                    |id| {
                        match id {
                            None => t!("No account").into(),
                            Some(id) => names
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| t!("Removed account").into()),
                        }
                    },
                    narrow,
                    cx,
                ))
                .children(self.breakdown(
                    t!("Model"),
                    &bd.models,
                    |m| m.clone().unwrap_or_else(|| t!("Not recorded").into()),
                    narrow,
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
        let hover = self.hover.filter(|&i| i < n);
        // `.uc-bar`: `--line2`, the range's days `--mu`, the hovered one `--tx`.
        let (mu, line2, hair) = (
            theme.muted_foreground,
            theme.foreground.opacity(0.13),
            theme.foreground.opacity(0.08),
        );
        let cols: Vec<AnyElement> = daily
            .iter()
            .enumerate()
            .map(|(i, (day, cost))| {
                let on = hover == Some(i);
                let color = if on {
                    theme.foreground
                } else if i + in_range >= n {
                    mu
                } else {
                    line2
                };
                let h = if *cost > 0.0 {
                    (*cost / max).max(0.03) as f32
                } else {
                    0.0
                };
                let tip = format!("{}: {}", day_label(day, false), fmt_cost(*cost));
                // `.uc-col`: the day's whole height, `--hover` behind it while pointed at.
                let col = div()
                    .id(SharedString::from(format!("uc-col-{day}")))
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_end()
                    .justify_center()
                    .rounded_t(z(4.))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.hover = Some(i);
                        } else if this.hover == Some(i) {
                            this.hover = None;
                        }
                        cx.notify();
                    }))
                    // `u-rise`: the bar grows from the axis (0.25s).
                    .child(crate::motion::animate(
                        div().w_full().max_w(z(22.)).rounded_t(z(2.)).bg(color),
                        SharedString::from(format!("uc-bar-{day}")),
                        250,
                        crate::motion::ease_out(),
                        move |d, t| d.h(relative(h * t)),
                    ));
                crate::motion::fill_fade(
                    col,
                    format!("uc-col-{day}"),
                    on,
                    None,
                    theme.foreground.opacity(0.06),
                )
                .into_any_element()
            })
            .collect();
        let axis = if n > 10 {
            vec![
                daily
                    .first()
                    .map(|d| axis_label(&d.0, true))
                    .unwrap_or_default(),
                t!("Today").to_string(),
            ]
        } else {
            daily
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    if i + 1 == n {
                        t!("Today").into()
                    } else {
                        axis_label(&d.0, false)
                    }
                })
                .collect()
        };
        let two = axis.len() == 2;
        let caption = match hover.map(|i| &daily[i]) {
            Some((day, cost)) => div()
                .flex()
                .gap(z(4.))
                .child(format!("{} ·", day_label(day, true)))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(fmt_cost(*cost)),
                ),
            None => div().child(t!("Cost per day")),
        };

        let mut projects = sum.projects.clone();
        let ps = self.proj_sort;
        sort_rows(
            &mut projects,
            |p| match ps.key {
                ProjCol::Name => SortValue::Text(self.ws_name(&p.workspace_id)),
                ProjCol::Turns => SortValue::Num(p.totals.turns as f64),
                ProjCol::Tokens => SortValue::Num(p.totals.tokens as f64),
                ProjCol::Cost => SortValue::Num(p.totals.cost_usd),
            },
            ps.dir,
        );
        let projects: Vec<Stateful<Div>> = projects
            .iter()
            .map(|p| {
                Self::body_row(
                    SharedString::from(format!(
                        "u-proj-{}",
                        p.workspace_id.as_deref().unwrap_or("-")
                    )),
                    vec![
                        self.ws_name(&p.workspace_id).into_any_element(),
                        p.totals.turns.to_string().into_any_element(),
                        fmt_tokens(p.totals.tokens).into_any_element(),
                        cost_of(&p.totals).into_any_element(),
                    ],
                    &[],
                    narrow,
                    cx,
                )
            })
            .collect();
        let mut chats = sum.chats.clone();
        let cs = self.chat_sort;
        sort_rows(
            &mut chats,
            |c| match cs.key {
                ChatCol::Title if c.title.is_empty() => SortValue::Text(t!("Untitled chat").into()),
                ChatCol::Title => SortValue::Text(c.title.clone()),
                ChatCol::Project => SortValue::Text(self.ws_name(&c.workspace_id)),
                ChatCol::Cost => SortValue::Num(c.cost_usd),
            },
            cs.dir,
        );
        let chats: Vec<Stateful<Div>> = chats
            .iter()
            .map(|c| {
                let cost = if c.has_cost() {
                    fmt_cost(c.cost_usd)
                } else {
                    "–".into()
                };
                Self::body_row(
                    SharedString::from(format!("u-chat-{}", c.pane_id)),
                    vec![
                        if c.title.is_empty() {
                            t!("Untitled chat").to_string()
                        } else {
                            c.title.clone()
                        }
                        .into_any_element(),
                        self.ws_name(&c.workspace_id).into_any_element(),
                        cost.into_any_element(),
                    ],
                    &[1],
                    narrow,
                    cx,
                )
            })
            .collect();
        let proj: fn(&mut Self) -> &mut Sort<ProjCol> = |v| &mut v.proj_sort;
        let proj_head = vec![
            self.sort_head(
                "uth-p-name",
                t!("Project"),
                ProjCol::Name,
                SortDir::Asc,
                true,
                proj,
                ps,
                cx,
            ),
            self.sort_head(
                "uth-p-turns",
                t!("Turns"),
                ProjCol::Turns,
                SortDir::Desc,
                false,
                proj,
                ps,
                cx,
            ),
            self.sort_head(
                "uth-p-tokens",
                t!("Tokens"),
                ProjCol::Tokens,
                SortDir::Desc,
                false,
                proj,
                ps,
                cx,
            ),
            self.sort_head(
                "uth-p-cost",
                t!("Cost"),
                ProjCol::Cost,
                SortDir::Desc,
                false,
                proj,
                ps,
                cx,
            ),
        ];
        let chat: fn(&mut Self) -> &mut Sort<ChatCol> = |v| &mut v.chat_sort;
        let chat_head = vec![
            self.sort_head(
                "uth-c-title",
                t!("Chat"),
                ChatCol::Title,
                SortDir::Asc,
                true,
                chat,
                cs,
                cx,
            ),
            self.sort_head(
                "uth-c-proj",
                t!("Project"),
                ChatCol::Project,
                SortDir::Asc,
                false,
                chat,
                cs,
                cx,
            ),
            self.sort_head(
                "uth-c-cost",
                t!("Cost"),
                ChatCol::Cost,
                SortDir::Desc,
                false,
                chat,
                cs,
                cx,
            ),
        ];
        let spend = self
            .section("u-spend", t!("Spend").into(), cx)
            .child(
                div()
                    .mt(z(12.))
                    .mb(z(16.))
                    .flex()
                    .items_baseline()
                    .gap(z(4.))
                    .text_size(z(13.))
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .text_size(z(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(cost_of(&sum.total)),
                    )
                    .child(t!(
                        "over {turns} and {tokens} tokens {sentence}.",
                        turns = turns(sum.total.turns),
                        tokens = fmt_tokens(sum.total.tokens),
                        sentence = sentence
                    )),
            )
            .when(!daily.is_empty(), |d| {
                // `.uc`: the caption (the hovered day, or what this is), the plot on a dashed
                // hairline grid, the axis.
                d.child(
                    div()
                        .mb(z(22.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(z(18.))
                                .mb(z(8.))
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .gap(z(12.))
                                .text_size(z(12.))
                                .text_color(faint)
                                .child(caption)
                                .when(top > 0.0, |d| {
                                    d.child(
                                        div()
                                            .text_size(z(12.))
                                            .whitespace_nowrap()
                                            .child(t!("{cost} top", cost = fmt_cost(top))),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .relative()
                                // `.uc-plot::before`: dashed hairlines at the top of the scale
                                // and halfway; the axis border is the baseline.
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .right_0()
                                        .h(relative(0.5))
                                        .border_t_1()
                                        .border_b_1()
                                        .border_dashed()
                                        .border_color(hair),
                                )
                                .child(
                                    div()
                                        .h(z(92.))
                                        .flex()
                                        .items_end()
                                        .gap(cpx(3.))
                                        .border_b_1()
                                        .border_color(line2)
                                        .children(cols),
                                ),
                        )
                        .child(
                            div()
                                .mt(z(6.))
                                .flex()
                                .justify_between()
                                .gap(cpx(3.))
                                .text_size(z(12.))
                                .text_color(faint)
                                .children(axis.into_iter().enumerate().map(|(i, a)| {
                                    let d = div().flex_1();
                                    let d = if two && i == 0 {
                                        d.text_left()
                                    } else if two {
                                        d.text_right()
                                    } else {
                                        d.text_center()
                                    };
                                    d.child(a)
                                })),
                        ),
                )
            })
            .when(projects.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(z(13.))
                        .text_color(faint)
                        .child(t!("No chat turns {sentence}.", sentence = sentence)),
                )
            })
            .when(!projects.is_empty(), |d| {
                d.child(
                    div()
                        .mb(z(18.))
                        .child(Self::head_row(proj_head, narrow, cx))
                        .children(projects),
                )
            })
            .when(!chats.is_empty(), |d| {
                d.child(
                    div()
                        .mb(z(18.))
                        .child(Self::head_row(chat_head, narrow, cx))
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
            .child(self.width.measure_at(&[NARROW]))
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
                    .pt(z(crate::page::PAGE_TOP))
                    .px(z(pad))
                    .pb(z(crate::page::PAGE_END))
                    .flex()
                    .flex_col()
                    .gap(z(crate::page::PAGE_GAP))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(z(16.))
                            .child(
                                div()
                                    .text_size(z(crate::tokens::TEXT_PAGE))
                                    .line_height(relative(1.3))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t!("Usage")),
                            )
                            .child(
                                div()
                                    .id("u-range")
                                    .role(Role::RadioGroup)
                                    .aria_label(t!("Range"))
                                    .p(z(2.))
                                    .flex()
                                    .gap(z(2.))
                                    .rounded(crate::tokens::radius(crate::tokens::R2))
                                    .bg(fill)
                                    .children(ranges),
                            ),
                    )
                    .child(limits)
                    .child(totals)
                    .child(spend)
                    .child(
                        div()
                            .text_size(z(12.))
                            .line_height(relative(1.5))
                            .text_color(faint)
                            .child(t!("Limits are what each CLI reported after its last turn. Cost comes only from claude, at API prices (on Pro or Max you pay your plan, not this); Codex and Antigravity report tokens, so their cost shows as –. Turns are kept per day, so 24h is today. Turns recorded before models were kept show as “Not recorded”. Terminal panes are not measured.")),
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
    fn narrow_drops_tokens_never_the_last_column() {
        assert_eq!(shown_columns(4, false), vec![0, 1, 2, 3]);
        // Projects: Project, Turns, Cost.
        assert_eq!(shown_columns(4, true), vec![0, 1, 3]);
        // Breakdowns: Tokens goes, Cache hits stays.
        assert_eq!(shown_columns(5, true), vec![0, 1, 3, 4]);
        // Chats: Chat, Project, Cost; Cost is last, so all stay.
        assert_eq!(shown_columns(3, true), vec![0, 1, 2]);
    }

    #[test]
    fn chart_and_tokens_words() {
        assert_eq!(day_label("2026-11-03", true), "Tue, Nov 3");
        assert_eq!(day_label("2026-11-03", false), "Nov 3");
        assert_eq!(day_label("junk", false), "junk");
        let r = UsageRow {
            input: 1200,
            output: 350,
            cache_read: 2_500_000,
            cache_write: 40_000,
            ..UsageRow::default()
        };
        assert_eq!(
            tokens_tip(&r),
            "1.2K in · 350 out · 2.5M cache read · 40K cache write"
        );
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
