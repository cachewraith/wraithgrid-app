//! The account chip under the chat (`AccountPicker` in ModelPicker.tsx, #160, redesigned in
//! #215): "Continue as" another account. A quiet search row; providers on a rail at the left
//! (logo, name, count), the chosen one's accounts on the right (current first) with their
//! 5-hour use; typing searches every provider, grouped. ↑↓ move the filled row, Enter chooses,
//! Tab / Shift+Tab change provider, Esc closes (or cancels the confirm first). A switch asks in
//! the footer, not in a second dialog.

use crate::tokens::cpx;
use std::sync::Arc;

use gpui_kit::component::input::{self, Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_i18n::{num, percent, t, t_rich, tn, Clock};

use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;

/// One account the chat can carry on as.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountChoice {
    pub id: String,
    pub cli: String,
    pub name: String,
    /// Five-hour limit used, in %, when the provider has reported one.
    pub session_pct: Option<i64>,
    /// When that window resets, as a clock time ("3:20 PM"), when known.
    pub session_resets: Option<String>,
    pub signed_in: bool,
    /// The plan a status check reported ("pro", "Claude Max"), if any.
    pub plan: Option<String>,
}

pub(super) struct AccountPicker {
    query: Entity<InputState>,
    tab: String,
    active: usize,
    /// The account picked, waiting on "Continue" (`switchChatAccount`'s confirm).
    confirm: Option<AccountChoice>,
    _sub: Subscription,
}

const ORDER: [&str; 8] = [
    "claude", "codex", "agy", "gemini", "cursor", "copilot", "opencode", "qwen",
];

fn provider(cli: &str) -> &'static str {
    AgentCli::parse(cli).map_or("", |c| c.spec().provider_label)
}

/// Another account of the same CLI carries on the conversation itself, where the CLI's can be
/// copied; else a new chat starts from its text.
fn continues(cli: &str, from: &str) -> bool {
    cli == from && AgentCli::parse(cli).is_some_and(AgentCli::can_continue_as)
}

/// What switching to an account of `cli` does, from a chat of `from` (the list heading).
fn switch_hint(cli: &str, from: &str) -> &'static str {
    if continues(cli, from) {
        t!("Continues this chat")
    } else if AgentCli::parse(cli).is_some_and(|c| c.spec().chat) {
        t!("Starts a new chat with a handoff")
    } else {
        t!("Opens in a terminal, without a handoff")
    }
}

/// What the footer asks before a chat of `from` goes on as `a`, with the names to set in bold.
fn switch_question(a: &AccountChoice, from: &str) -> wraithgrid_i18n::Rich {
    if continues(&a.cli, from) {
        return t_rich!("Continue this chat as {account}?", account = a.name);
    }
    let cli = provider(&a.cli);
    if AgentCli::parse(&a.cli).is_some_and(|c| c.spec().chat) {
        t_rich!(
            "Start a new {provider} chat as {account}? The conversation is handed off.",
            provider = cli,
            account = a.name
        )
    } else {
        t_rich!(
            "Open {provider} in a terminal as {account}? The conversation is not handed off.",
            provider = cli,
            account = a.name
        )
    }
}

/// A plan as one word in title case, without the provider's name: "Claude Max" → "Max",
/// "pro" → "Pro". What is not a known plan ("ChatGPT", "API key", "Signed in") is None.
pub(crate) fn plan_label(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_lowercase();
    let word = lower
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
        .filter(|w| !w.is_empty())
        .find(|w| !matches!(*w, "claude" | "chatgpt" | "codex" | "openai" | "plan"))?;
    Some(match word {
        "free" => "Free",
        "pro" => "Pro",
        "plus" => "Plus",
        "max" => "Max",
        "ultra" => "Ultra",
        "team" => "Team",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        _ => return None,
    })
}

/// A reset time as the Clock setting has it: "15:20" for `24h`, "3:20 PM" for `12h`, else as
/// the interface's language writes it.
pub fn clock_text<Tz: chrono::TimeZone>(tz: &Tz, ms: i64, h24: bool) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let clock = if h24 {
        Clock::H24
    } else {
        Clock::parse(&super::prefs::clock())
    };
    tz.timestamp_millis_opt(ms)
        .single()
        .map_or_else(String::new, |t| wraithgrid_i18n::time(&t, clock))
}

/// What the usage cell says, and how a screen reader reads it.
#[derive(Clone, Debug, PartialEq)]
enum Use {
    SignIn,
    Unknown,
    Limit(Option<String>),
    Pct(i64),
}

impl Use {
    fn of(a: &AccountChoice) -> Use {
        match (a.signed_in, a.session_pct) {
            (false, _) => Use::SignIn,
            (true, None) => Use::Unknown,
            (true, Some(p)) if p >= 100 => Use::Limit(a.session_resets.clone()),
            (true, Some(p)) => Use::Pct(p.max(0)),
        }
    }

    fn text(&self) -> String {
        match self {
            Use::SignIn => t!("Sign in").into(),
            Use::Unknown => t!("Not checked yet").into(),
            Use::Limit(Some(at)) => t!("Limit · resets {time}", time = at),
            Use::Limit(None) => t!("Limit reached").into(),
            Use::Pct(p) => percent(*p),
        }
    }

    fn spoken(&self) -> String {
        match self {
            Use::SignIn => t!("Not signed in, choose to sign in").into(),
            Use::Unknown => t!("Not checked yet").into(),
            Use::Limit(Some(at)) => t!("Limit reached, resets {time}", time = at),
            Use::Limit(None) => t!("Limit reached").into(),
            Use::Pct(p) => t!("{number} percent of 5-hour limit used", number = p),
        }
    }
}

fn matches(a: &AccountChoice, q: &str) -> bool {
    let plan = a.plan.as_deref().and_then(plan_label).unwrap_or("");
    format!("{} {plan} {}", a.name, provider(&a.cli))
        .to_lowercase()
        .contains(q)
}

/// Numbers that line up (`font-variant-numeric: tabular-nums`).
fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

impl ChatView {
    /// The accounts the chip offers, and which one the chat runs as.
    pub fn set_accounts(
        &mut self,
        current: Option<String>,
        choices: Vec<AccountChoice>,
        cx: &mut Context<Self>,
    ) {
        if self.accounts_pinned {
            return;
        }
        if self.current_account != current || self.account_choices != choices {
            self.current_account = current;
            self.account_choices = choices;
            self.report_models(cx);
            cx.notify();
        }
    }

    /// Settings → Chat → Model lists what this chat's CLI reported for its account (#251).
    pub(super) fn report_models(&self, cx: &mut App) {
        let (Some(id), false) = (self.current_account.clone(), self.thread.models.is_empty())
        else {
            return;
        };
        let models: Vec<(String, String)> = self
            .thread
            .models
            .iter()
            .map(|m| (m.value.clone(), m.label.clone()))
            .collect();
        let known = cx
            .try_global::<crate::settings::AccountModels>()
            .and_then(|m| m.0.get(&id));
        if known != Some(&models) {
            cx.default_global::<crate::settings::AccountModels>()
                .0
                .insert(id, models);
        }
    }

    pub(super) fn current_choice(&self) -> Option<&AccountChoice> {
        let id = self.current_account.as_ref()?;
        self.account_choices.iter().find(|a| &a.id == id)
    }

    fn toggle_account_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account_picker.take().is_some() {
            return cx.notify();
        }
        let Some(cur) = self.current_choice().cloned() else {
            return;
        };
        self.picker = None;
        self.x.close_later();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search accounts")));
        let sub = cx.subscribe(&query, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                if let Some(p) = &mut this.account_picker {
                    p.active = 0;
                    p.confirm = None;
                }
                cx.notify();
            }
        });
        window.focus(&query.focus_handle(cx), cx);
        self.account_picker = Some(AccountPicker {
            query,
            tab: cur.cli,
            active: 0,
            confirm: None,
            _sub: sub,
        });
        cx.notify();
    }

    fn close_account_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_picker = None;
        window.focus(&self.composer.focus_handle(cx), cx);
        cx.notify();
    }

    /// The providers shown (in ORDER), and the accounts listed now, grouped by provider.
    fn account_view(&self, cx: &App) -> (Vec<String>, Vec<AccountChoice>, String) {
        let Some(cur) = self.current_choice() else {
            return (vec![], vec![], String::new());
        };
        let Some(p) = &self.account_picker else {
            return (vec![], vec![], String::new());
        };
        let q = p.query.read(cx).value().trim().to_lowercase();
        let of = |cli: &str| -> Vec<AccountChoice> {
            self.account_choices
                .iter()
                .filter(|a| a.cli == cli)
                .cloned()
                .collect()
        };
        let tabs: Vec<String> = ORDER
            .iter()
            .filter(|cli| **cli == cur.cli || !of(cli).is_empty())
            .map(|s| s.to_string())
            .collect();
        let shown: Vec<AccountChoice> = if q.is_empty() {
            let mut v = of(&p.tab);
            v.sort_by_key(|a| a.id != cur.id);
            v
        } else {
            tabs.iter()
                .flat_map(|t| of(t).into_iter().filter(|a| matches(a, &q)))
                .collect()
        };
        (tabs, shown, q)
    }

    fn pick_account(&mut self, a: &AccountChoice, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.thread.busy;
        let current = self.current_account.clone();
        if busy && current.as_ref() != Some(&a.id) {
            return;
        }
        if current.as_ref() == Some(&a.id) {
            return self.close_account_picker(window, cx);
        }
        if !a.signed_in {
            self.close_account_picker(window, cx);
            return cx.emit(ChatViewEvent::SignIn(a.id.clone()));
        }
        // Carrying the chat on as another account asks first, in the footer.
        if let Some(p) = &mut self.account_picker {
            p.confirm = Some(a.clone());
        }
        cx.notify();
    }

    /// "Continue" on the confirm: the chat goes on as that account.
    fn confirm_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.account_picker.as_mut().and_then(|p| p.confirm.take()) else {
            return;
        };
        self.close_account_picker(window, cx);
        cx.emit(ChatViewEvent::ContinueAs(a.id));
    }

    fn account_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (_, shown, _) = self.account_view(cx);
        let Some(p) = &mut self.account_picker else {
            return;
        };
        let n = shown.len().max(1);
        if p.confirm.is_some() {
            match e.keystroke.key.as_str() {
                "escape" => p.confirm = None,
                "enter" => self.confirm_account(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        match e.keystroke.key.as_str() {
            "escape" => self.close_account_picker(window, cx),
            "down" => p.active = (p.active + 1) % n,
            "up" => p.active = (p.active + n - 1) % n,
            "enter" => {
                if let Some(a) = shown.get(p.active).cloned() {
                    self.pick_account(&a, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Tab / Shift+Tab: the next or previous provider. The search box binds them as actions.
    fn account_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let (tabs, _, q) = self.account_view(cx);
        let Some(p) = &mut self.account_picker else {
            return;
        };
        if q.is_empty() && tabs.len() > 1 {
            let at = tabs.iter().position(|t| *t == p.tab).unwrap_or(0) as isize;
            let len = tabs.len() as isize;
            p.tab = tabs[((at + step + len) % len) as usize].clone();
            p.active = 0;
            p.confirm = None;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Debug builds only (`WRAITHGRID_OPEN=account-picker:<state>`): the mockup's accounts and
    /// one of its states (default, codex, search, limit, switch), for screenshots.
    pub fn demo_account_picker(
        &mut self,
        state: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(debug_assertions) {
            return;
        }
        let a = |id: &str, cli: &str, name: &str, plan: &str, pct: Option<i64>, ok: bool| {
            AccountChoice {
                id: id.into(),
                cli: cli.into(),
                name: name.into(),
                session_pct: pct,
                session_resets: Some(clock_text(&chrono::Utc, 1_800_026_400_000, false)),
                signed_in: ok,
                plan: (!plan.is_empty()).then(|| plan.into()),
            }
        };
        let cap = if state == "limit" { 100 } else { 34 };
        self.account_choices = vec![
            a("c1", "claude", "org-info", "Claude Max", Some(cap), true),
            a("c2", "claude", "somonorhong", "", None, true),
            a("c3", "claude", "org-cambodia", "pro", Some(86), true),
            a("x1", "codex", "org-info", "plus", Some(12), true),
            a("x2", "codex", "team-shared", "team", None, false),
        ];
        self.current_account = Some("c1".into());
        self.accounts_pinned = true;
        self.account_picker = None;
        self.toggle_account_picker(window, cx);
        let codex = self.account_choices[3].clone();
        if let Some(p) = &mut self.account_picker {
            match state {
                "codex" => p.tab = "codex".into(),
                "limit" => p.active = 1,
                "switch" => {
                    p.tab = "codex".into();
                    p.confirm = Some(codex);
                }
                "search" => p.query.update(cx, |q, cx| q.set_value("org", window, cx)),
                _ => {}
            }
        }
        cx.notify();
    }

    /// The chip, first in the row under the thread.
    pub(super) fn account_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cur = self.current_choice()?.clone();
        // Over the chip, or under the box when there is more room there (#260).
        let at = self.chip_place(380., 380.);
        let list = self.account_list(at.0.max_h, cx);
        let theme = cx.theme();
        let open = self.account_picker.is_some();
        let faint = crate::theme::faint(cx);
        let named = self.box_w.get() <= 0. || self.box_w.get() > 480.;
        Some(
            div()
                .id("pick-account")
                .relative()
                .flex_none()
                .role(Role::Button)
                .aria_label(t!(
                    "Account: {name}. Continue as another account",
                    name = cur.name
                ))
                .aria_expanded(open)
                .h(cpx(super::pickers::CHIP_H))
                .px(cpx(7.))
                .flex()
                .items_center()
                .gap(cpx(6.))
                .rounded(crate::tokens::radius(crate::tokens::R2))
                .text_size(cpx(13.))
                .cursor_pointer()
                .text_color(theme.foreground)
                .child(super::pickers::chip_fill(open, cx))
                .child(crate::shell::provider_mark(&cur.cli, &cur.name, 14., cx))
                // The name while there is room; its logo always.
                .when(named, |d| {
                    d.child(div().max_w(cpx(150.)).truncate().child(cur.name.clone()))
                        .child(super::ic::ic("ChevronDown", 11., faint))
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_account_picker(window, cx)))
                .when(open, |d| {
                    d.child(self.geo.measure(super::place::Part::Chip))
                })
                .children(list.map(|l| super::pickers::pop_at(l, false, at)))
                .into_any_element(),
        )
    }

    fn account_list(&self, max_h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.account_picker.as_ref()?;
        let cur = self.current_choice()?.clone();
        let (tabs, shown, q) = self.account_view(cx);
        let pal = crate::page::pal(cx);
        let theme = cx.theme().clone();
        let (sel, hover, hair) = (pal.fill2, pal.fill, pal.hair);
        let bar = theme.muted_foreground.opacity(0.8);
        let busy = self.thread.busy;
        // The plan, as the running CLI reports it for its own account.
        let plan = self.thread.account.as_ref().and_then(|i| i.plan.clone());
        let row = |i: usize, a: &AccountChoice, cx: &mut Context<Self>| {
            let on = a.id == cur.id;
            let active = i == p.active;
            let pick = a.clone();
            let disabled = busy && !on;
            let plan = plan
                .as_deref()
                .filter(|_| on)
                .and_then(plan_label)
                .or_else(|| a.plan.as_deref().and_then(plan_label));
            let usage = Use::of(a);
            let label = [Some(a.name.as_str()), plan, Some(&usage.spoken())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ");
            let cell = match &usage {
                Use::SignIn => div()
                    .text_size(cpx(12.))
                    .text_color(pal.tx)
                    .underline()
                    .text_decoration_color(theme.border)
                    .child(usage.text())
                    .into_any_element(),
                Use::Unknown => div()
                    .text_size(cpx(12.))
                    .text_color(pal.fa)
                    .child(usage.text())
                    .into_any_element(),
                Use::Limit(_) => div()
                    .text_size(cpx(12.))
                    .text_color(pal.err)
                    .child(usage.text())
                    .into_any_element(),
                Use::Pct(pct) => {
                    let hi = *pct >= 80;
                    div()
                        .flex()
                        .items_center()
                        .gap(cpx(8.))
                        .text_size(cpx(12.))
                        .font_features(tabular())
                        .child(
                            div()
                                .w(cpx(30.))
                                .flex()
                                .justify_end()
                                .text_color(if hi { pal.warn } else { pal.mu })
                                .child(usage.text()),
                        )
                        .child(
                            div()
                                .w(cpx(44.))
                                .h(cpx(3.))
                                .rounded(cpx(2.))
                                .bg(pal.tx.opacity(0.12))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .rounded(cpx(2.))
                                        .bg(if hi { pal.warn } else { bar })
                                        .w(relative((*pct).min(100) as f32 / 100.)),
                                ),
                        )
                        .into_any_element()
                }
            };
            let el = div()
                .id(SharedString::from(format!("acct-opt-{}", a.id)))
                .role(Role::ListBoxOption)
                .aria_label(label)
                .aria_selected(on)
                .when(active, |d| d.aria_active_descendant())
                .h(cpx(34.))
                .flex_none()
                .px(cpx(8.))
                .flex()
                .items_center()
                .gap(cpx(9.))
                .rounded(crate::tokens::r2())
                .text_size(cpx(13.))
                .when(disabled, |d| d.opacity(0.5))
                .when(!disabled, |d| d.cursor_pointer());
            crate::motion::fill_fade(el, format!("acct-fill-{}", a.id), active, None, sel)
                .child(crate::shell::provider_mark(&a.cli, &a.name, 14., cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .when(!a.signed_in, |d| d.text_color(pal.mu))
                        .child(a.name.clone()),
                )
                .when_some(plan, |d, plan| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(cpx(12.))
                            .text_color(pal.fa)
                            .child(plan),
                    )
                })
                .child(div().flex_1())
                .child(div().flex_none().child(cell))
                .child(
                    div()
                        .w(cpx(14.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .when(on, |d| d.child(super::ic::ic("Check", 12., pal.tx))),
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(p) = &mut this.account_picker {
                        if p.active != i {
                            p.active = i;
                            cx.notify();
                        }
                    }
                }))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.pick_account(&pick, window, cx)),
                )
                .into_any_element()
        };
        // "Claude · Continues this chat", and over the first group the column's name.
        let heading = |t: &str, first: bool| {
            div()
                .flex_none()
                .flex()
                .items_baseline()
                .gap(cpx(6.))
                .px(cpx(8.))
                .pt(cpx(4.))
                .pb(cpx(6.))
                .text_size(cpx(12.))
                .text_color(pal.fa)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.mu)
                        .child(provider(t)),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("· {}", switch_hint(t, &cur.cli))),
                )
                .when(first, |d| {
                    d.child(div().flex_1())
                        .child(div().flex_none().pr(cpx(22.)).child(t!("5-hour use")))
                })
                .into_any_element()
        };
        let mut list: Vec<AnyElement> = vec![];
        let mut i = 0;
        let groups: Vec<String> = if q.is_empty() {
            vec![p.tab.clone()]
        } else {
            tabs.clone()
        };
        for t in &groups {
            let group: Vec<_> = shown.iter().filter(|a| &a.cli == t).collect();
            if group.is_empty() {
                continue;
            }
            list.push(heading(t, i == 0));
            for a in group {
                list.push(row(i, a, cx));
                i += 1;
            }
        }
        if shown.is_empty() {
            list.push(
                div()
                    .px(cpx(8.))
                    .py(cpx(22.))
                    .text_color(pal.fa)
                    .child(if q.is_empty() {
                        t!("No accounts here yet.").to_string()
                    } else {
                        t!(
                            "No accounts match “{query}”.",
                            query = p.query.read(cx).value().trim()
                        )
                    })
                    .into_any_element(),
            );
        }
        if busy {
            list.push(
                div()
                    .px(cpx(8.))
                    .pt(cpx(6.))
                    .text_size(cpx(12.))
                    .text_color(pal.fa)
                    .child(t!("Wait for the answer to finish, or stop it first."))
                    .into_any_element(),
            );
        }
        let rail = (tabs.len() > 1).then(|| {
            div()
                .id("acct-rail")
                .role(Role::TabList)
                .aria_label(t!("Providers"))
                .w(cpx(132.))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(1.))
                .p(cpx(6.))
                .border_r_1()
                .border_color(hair)
                .children(tabs.iter().map(|t| {
                    let n = self.account_choices.iter().filter(|a| &a.cli == t).count();
                    let on = q.is_empty() && *t == p.tab;
                    let tab = t.clone();
                    let el = div()
                        .id(SharedString::from(format!("acct-tab-{t}")))
                        .role(Role::Tab)
                        .aria_label(format!(
                            "{}, {}",
                            provider(t),
                            tn!(n, "{n} account", "{n} accounts")
                        ))
                        .aria_selected(on)
                        .h(cpx(30.))
                        .flex_none()
                        .px(cpx(8.))
                        .flex()
                        .items_center()
                        .gap(cpx(8.))
                        .rounded(crate::tokens::r2())
                        .cursor_pointer()
                        .text_size(cpx(13.))
                        .text_color(if on { pal.tx } else { pal.mu });
                    let el = if on {
                        el.bg(sel)
                    } else {
                        crate::motion::hover_fill(el, format!("acct-tab-hover-{t}"), None, hover)
                    };
                    el.child(crate::shell::provider_mark(t, t, 14., cx))
                        .child(div().flex_1().min_w_0().truncate().child(provider(t)))
                        .child(
                            div()
                                .flex_none()
                                .text_size(cpx(12.))
                                .text_color(pal.fa)
                                .font_features(tabular())
                                .child(num(n as i64)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(p) = &mut this.account_picker {
                                p.tab = tab.clone();
                                p.active = 0;
                                p.confirm = None;
                                p.query.update(cx, |q, cx| q.set_value("", window, cx));
                            }
                            cx.notify();
                        }))
                }))
        });
        let typed = !q.is_empty();
        let search = div()
            .h(cpx(38.))
            .flex_none()
            .px(cpx(12.))
            .flex()
            .items_center()
            .gap(cpx(8.))
            .border_b_1()
            .border_color(hair)
            .child(super::ic::ic("Search", 14., pal.fa))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&p.query)
                        .appearance(false)
                        .px_0()
                        .text_size(cpx(13.))
                        .aria_label(t!("Search accounts")),
                ),
            )
            .when(typed, |d| {
                d.child(
                    div()
                        .id("acct-clear")
                        .a11y_button(t!("Clear the search"))
                        .flex_none()
                        .text_size(cpx(12.))
                        .text_color(pal.fa)
                        .cursor_pointer()
                        .hover(|d| d.text_color(pal.tx))
                        .child(t!("Clear"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(p) = &mut this.account_picker {
                                p.query.update(cx, |q, cx| {
                                    q.set_value("", window, cx);
                                    q.focus(window, cx);
                                });
                            }
                            cx.notify();
                        })),
                )
            });
        let kbd = |key: &'static str, what: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(cpx(4.))
                .child(
                    div()
                        .px(cpx(4.))
                        .rounded(crate::tokens::r1())
                        .border_1()
                        .border_color(theme.border)
                        .font_family(crate::fonts::mono())
                        .text_size(cpx(12.))
                        .text_color(pal.mu)
                        .child(key),
                )
                .child(what)
        };
        let foot = match p.confirm.clone() {
            Some(a) => {
                // "Start a new **Codex** chat as **org-info**? The conversation is handed off."
                let strong = HighlightStyle {
                    color: Some(pal.tx),
                    font_weight: Some(FontWeight::MEDIUM),
                    ..Default::default()
                };
                let asked = switch_question(&a, &cur.cli);
                let bold: Vec<_> = asked.ranges().map(|r| (r, strong)).collect();
                let text = asked.text;
                let btn = |id: &'static str, label: &'static str| {
                    div()
                        .id(id)
                        .a11y_button(label)
                        .flex_none()
                        .h(cpx(26.))
                        .px(cpx(10.))
                        .flex()
                        .items_center()
                        .rounded(crate::tokens::r2())
                        .text_size(cpx(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .child(label)
                };
                div()
                    .id("acct-confirm")
                    .role(Role::AlertDialog)
                    .aria_label(text.clone())
                    .flex_none()
                    .px(cpx(12.))
                    .py(cpx(10.))
                    .flex()
                    .items_center()
                    .gap(cpx(10.))
                    .border_t_1()
                    .border_color(hair)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(cpx(13.))
                            .text_color(pal.mu)
                            .child(StyledText::new(text).with_highlights(bold)),
                    )
                    .child(
                        crate::motion::hover_fill(
                            btn("acct-confirm-no", t!("Cancel")),
                            "acct-no",
                            None,
                            hover,
                        )
                        .text_color(pal.mu)
                        .hover(|d| d.text_color(pal.tx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(p) = &mut this.account_picker {
                                p.confirm = None;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        btn("acct-confirm-yes", t!("Continue"))
                            .bg(pal.solid)
                            .text_color(pal.on_solid)
                            .hover(|d| d.bg(pal.solid_hover))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.confirm_account(window, cx)),
                            ),
                    )
                    .into_any_element()
            }
            None => div()
                .h(cpx(32.))
                .flex_none()
                .px(cpx(12.))
                .flex()
                .items_center()
                .gap(cpx(12.))
                .border_t_1()
                .border_color(hair)
                .text_size(cpx(12.))
                .text_color(pal.fa)
                .child(kbd("↑↓", t!("move")))
                .child(kbd("↵", t!("choose")))
                .when(tabs.len() > 1, |d| d.child(kbd("Tab", t!("provider"))))
                .child(kbd("Esc", t!("close")))
                .into_any_element(),
        };
        let width = if tabs.len() > 1 { 468. } else { 360. };
        Some(
            div()
                .id("acct-picker")
                .role(Role::Dialog)
                .aria_label(t!("Continue as"))
                .occlude()
                .w(px(width))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .shadow_lg()
                .rounded(crate::tokens::r3())
                .overflow_hidden()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .flex()
                .flex_col()
                .capture_key_down(cx.listener(Self::account_key))
                .capture_action(
                    cx.listener(|this, _: &input::IndentInline, _, cx| this.account_tab(1, cx)),
                )
                .capture_action(
                    cx.listener(|this, _: &input::OutdentInline, _, cx| this.account_tab(-1, cx)),
                )
                .child(search)
                .child(
                    div()
                        .flex()
                        // Its search row and foot take about 80px of the room it has.
                        .min_h(px(184f32.min(max_h - 80.).max(60.)))
                        .max_h(px(300f32.min(max_h - 80.).max(60.)))
                        .children(rail)
                        .child(
                            div()
                                .id("acct-list")
                                .role(Role::ListBox)
                                .aria_label(t!("Accounts"))
                                .flex_1()
                                .min_w_0()
                                .p(cpx(6.))
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .children(list),
                        ),
                )
                .child(foot)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn every_chat_cli_has_an_adapter() {
        for cli in AgentCli::ALL {
            let adapter = wraithgrid_chat::chat_adapter_for(cli.as_str());
            assert_eq!(adapter.is_some(), cli.spec().chat, "{}", cli.as_str());
            // The account's folder reaches it by the same variable as a terminal's.
            if let Some(a) = adapter {
                assert_eq!(a.config_dir_var(), cli.spec().config_dir_var);
            }
        }
    }

    #[test]
    fn says_what_a_switch_does() {
        assert_eq!(switch_hint("claude", "claude"), "Continues this chat");
        assert_eq!(
            switch_hint("codex", "claude"),
            "Starts a new chat with a handoff"
        );
        for other in ["cursor", "copilot", "opencode", "gemini"] {
            for (to, from) in [(other, "claude"), ("claude", other), (other, other)] {
                assert_eq!(switch_hint(to, from), "Starts a new chat with a handoff");
            }
        }
    }

    #[test]
    fn the_switch_is_asked_in_every_language_with_the_names_in_it() {
        use wraithgrid_i18n::{with, Lang};
        let to = |cli: &str| AccountChoice {
            id: "a".into(),
            cli: cli.into(),
            name: "org-info".into(),
            session_pct: None,
            session_resets: None,
            signed_in: true,
            plan: None,
        };
        let en = with(Lang::En, || switch_question(&to("codex"), "claude"));
        assert_eq!(
            en.text,
            "Start a new Codex chat as org-info? The conversation is handed off."
        );
        for l in Lang::ALL {
            for (cli, names) in [
                ("claude", vec!["org-info"]),
                ("codex", vec!["Codex", "org-info"]),
                ("cursor", vec!["Cursor", "org-info"]),
            ] {
                let asked = with(l, || switch_question(&to(cli), "claude"));
                let mut bold: Vec<&str> = asked.ranges().map(|r| &asked.text[r]).collect();
                bold.sort();
                assert_eq!(bold, names, "{l:?} {cli}");
                if l != Lang::En {
                    let english = with(Lang::En, || switch_question(&to(cli), "claude"));
                    assert_ne!(asked.text, english.text, "{l:?} {cli}");
                }
            }
        }
    }

    #[test]
    fn writes_plans_one_way() {
        assert_eq!(plan_label("Claude Max"), Some("Max"));
        assert_eq!(plan_label("Claude Ultra"), Some("Ultra"));
        assert_eq!(plan_label("pro"), Some("Pro"));
        assert_eq!(plan_label("max_20x"), Some("Max"));
        assert_eq!(plan_label("ChatGPT Plus"), Some("Plus"));
        assert_eq!(plan_label(" team "), Some("Team"));
        assert_eq!(plan_label("ChatGPT"), None);
        assert_eq!(plan_label("API key"), None);
        assert_eq!(plan_label("Signed in"), None);
        assert_eq!(plan_label(""), None);
    }

    #[test]
    fn the_usage_cell_says_what_it_is() {
        let a = |pct: Option<i64>, ok: bool| AccountChoice {
            id: "a".into(),
            cli: "claude".into(),
            name: "work".into(),
            session_pct: pct,
            session_resets: Some("3:20 PM".into()),
            signed_in: ok,
            plan: None,
        };
        assert_eq!(Use::of(&a(Some(34), true)).text(), "34%");
        assert_eq!(
            Use::of(&a(Some(34), true)).spoken(),
            "34 percent of 5-hour limit used"
        );
        assert_eq!(Use::of(&a(None, true)).text(), "Not checked yet");
        assert_eq!(
            Use::of(&a(Some(100), true)).text(),
            "Limit · resets 3:20 PM"
        );
        assert_eq!(
            Use::of(&a(Some(100), true)).spoken(),
            "Limit reached, resets 3:20 PM"
        );
        assert_eq!(Use::of(&a(Some(100), false)), Use::SignIn);
        assert_eq!(Use::of(&a(None, false)).text(), "Sign in");
    }

    #[test]
    fn search_reads_name_plan_and_provider() {
        let a = AccountChoice {
            id: "a".into(),
            cli: "codex".into(),
            name: "org-info".into(),
            session_pct: None,
            session_resets: None,
            signed_in: true,
            plan: Some("plus".into()),
        };
        assert!(matches(&a, "org"));
        assert!(matches(&a, "plus"));
        assert!(matches(&a, "codex"));
        assert!(!matches(&a, "claude"));
    }

    #[test]
    fn reset_times_follow_the_clock_setting() {
        let utc = chrono::Utc;
        // 2027-01-15 15:20 UTC.
        let ms = 1_800_026_400_000;
        assert_eq!(clock_text(&utc, ms, false), "3:20 PM");
        assert_eq!(clock_text(&utc, ms, true), "15:20");
    }
}
