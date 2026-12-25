//! Switching account at the limit (#61, #161; `autoSwitch`/`answerSwitch` in store.ts and
//! `AutoSwitchDialog.tsx`): after a turn, a chat at its account's limit carries on as the next
//! account of its CLI with room, on its own or once the user says so. Questions wait in a queue,
//! oldest first, shown only while no other dialog is open; a pane closed or switched by hand
//! meanwhile drops its question. Answered Stay, it isn't asked again on that account until the
//! limit refuses a message.

use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::types::AutoSwitchMode;
use wraithgrid_usage::auto_switch::{
    decide_switch_in, next_account_in, peak_use, SwitchDecision, SwitchOrder,
};
use wraithgrid_usage::format::reset_label;

use super::{Modal, Shell};
use crate::a11y::A11y as _;
use crate::settings::screen::{
    button, dialog_body, dialog_foot, dialog_head, fa, fill, mu, provider_logo, z, Btn,
};

/// `useTicker(30_000)`: the reset time is worked out again this often while the dialog is up.
const TICK: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(super) struct SwitchAsk {
    pane_id: String,
    from_id: String,
    /// None: no account has room (the dialog just says so).
    to_id: Option<String>,
    reason: String,
    /// The limit refused the last message: it is sent again after the switch.
    resend: bool,
}

/// One account in the dialog: its fuller window now, as a bar.
#[derive(Clone)]
struct Side {
    cli: String,
    name: String,
    pct: Option<i64>,
    window: &'static str,
    label: &'static str,
    /// When its fuller window resets (the account it leaves; the label follows the clock).
    resets_at: Option<i64>,
}

impl Side {
    /// `.as-meta`'s right: the reset (from), else what is left (to).
    fn foot(&self, now: i64) -> String {
        match (self.label, self.resets_at, self.pct) {
            ("now", Some(at), _) => reset_label(at, now),
            ("now", None, _) | (_, _, None) => String::new(),
            (_, _, Some(p)) => t!("{n}% left", n = 100 - p),
        }
    }
}

pub(super) enum SwitchAnswer {
    Switch { dont_ask: bool },
    Stay,
}

pub(super) struct AutoSwitchDialog {
    focus: FocusHandle,
    title: String,
    reason: String,
    where_: String,
    from: Option<Side>,
    to: Option<Side>,
    /// The CLI's name, for "No other Claude account has room."
    cli_label: String,
    resend: bool,
    dont_ask: bool,
    _tick: Task<()>,
}

impl EventEmitter<SwitchAnswer> for AutoSwitchDialog {}

impl Shell {
    /// Settings → Switch order (`switchOrder`): the Accounts list, or most room left.
    pub(super) fn switch_order(&self) -> SwitchOrder {
        SwitchOrder::from_pref(wraithgrid_core::prefs::text(
            &self.config().settings.prefs,
            "switchOrder",
        ))
    }

    /// After a turn: at the account's limit, switch, ask, or say no account has room.
    pub(super) fn maybe_switch(
        &mut self,
        pane_id: &str,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = &self.config().settings;
        let (mode, at) = (s.auto_switch_mode, s.auto_switch_at);
        if mode == AutoSwitchMode::Off || self.switching.contains(pane_id) {
            return;
        }
        let Some(from_id) = self.pane_account(pane_id) else {
            return;
        };
        let accounts = self.usage_accounts();
        let Some(from) = accounts.iter().find(|a| a.id == from_id) else {
            return;
        };
        let decision = decide_switch_in(
            &accounts,
            from,
            &self.limits.read(),
            wraithgrid_usage::now_ms(),
            at,
            error.as_deref(),
            self.switch_order(),
        );
        let ask = mode == AutoSwitchMode::Ask;
        let pane = pane_id.to_string();
        match decision {
            SwitchDecision::Stay => {
                self.told_none_left.remove(pane_id);
                self.switch_declined.remove(pane_id);
            }
            SwitchDecision::NoneLeft { reason } => {
                if !self.told_none_left.insert(pane.clone()) {
                    return;
                }
                if ask {
                    self.ask_switch(
                        SwitchAsk {
                            pane_id: pane,
                            from_id,
                            to_id: None,
                            reason,
                            resend: false,
                        },
                        window,
                        cx,
                    );
                } else if let Some(chat) = self.chats.get(pane_id) {
                    let label = wraithgrid_core::agent_cli::AgentCli::parse(&from.cli)
                        .map_or(from.cli.as_str(), |c| c.spec().label);
                    let text = t!(
                        "{reason}, and no other {label} account has room.",
                        reason = reason,
                        label = label
                    );
                    chat.update(cx, |c, cx| {
                        c.add_notice(wraithgrid_chat::ItemLevel::Error, &text, cx)
                    });
                }
            }
            SwitchDecision::Switch { to, reason, resend } => {
                self.told_none_left.remove(pane_id);
                let to_id = to.id.clone();
                if ask {
                    // Answered Stay on this account: only again when the limit refuses a message.
                    if self.switch_declined.get(pane_id).as_ref() == Some(&from_id) && !resend {
                        return;
                    }
                    self.ask_switch(
                        SwitchAsk {
                            pane_id: pane,
                            from_id,
                            to_id: Some(to_id),
                            reason,
                            resend,
                        },
                        window,
                        cx,
                    );
                } else {
                    self.run_switch(&pane, &to_id, &reason, resend, window, cx);
                }
            }
        }
    }

    /// Debug builds: `WRAITHGRID_OPEN=switch[:resend|:none]` asks about the project's first
    /// pane with demo limits (its account at 97%, another account of the CLI at 22%), for
    /// headless screenshots.
    pub(super) fn open_switch_from_env(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(debug_assertions) {
            return;
        }
        let c = self.config();
        let Some((pane_id, from_id)) = c
            .active()
            .panes
            .iter()
            .find_map(|p| Some((p.id.clone(), p.account_id.clone()?)))
        else {
            return;
        };
        let cli = c.account(&from_id).map(|a| a.cli);
        let to_id = c
            .accounts
            .iter()
            .find(|a| a.id != from_id && Some(a.cli) == cli)
            .map(|a| a.id.clone());
        let now = wraithgrid_usage::now_ms();
        let window_of = |pct: f64, resets_in: i64| wraithgrid_usage::model::AccountLimits {
            five_hour: Some(wraithgrid_usage::model::UsageWindow {
                utilization: pct,
                resets_at: now + resets_in,
            }),
            seven_day: None,
            at: now,
        };
        self.limits.insert(
            from_id.clone(),
            window_of(0.97, 2 * 3_600_000 + 13 * 60_000),
        );
        if let Some(to) = &to_id {
            self.limits
                .insert(to.clone(), window_of(0.22, 4 * 3_600_000));
        }
        let none = what.ends_with(":none");
        self.ask_switch(
            SwitchAsk {
                pane_id,
                from_id,
                to_id: to_id.filter(|_| !none),
                reason: t!("At 97% of the 5-hour limit").into(),
                resend: what.ends_with(":resend"),
            },
            window,
            cx,
        );
    }

    /// The question whether this chat goes on as another account is open: why it came up.
    pub(super) fn asks_to_switch(&self, pane_id: &str) -> Option<String> {
        let asks = self.switch_asks.read();
        let ask = asks.iter().find(|a| a.pane_id == pane_id)?;
        ask.to_id.is_some().then(|| ask.reason.clone())
    }

    fn pane_account(&self, pane_id: &str) -> Option<String> {
        self.config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == pane_id)
            .and_then(|p| p.account_id.clone())
    }

    /// The chat carries on as `to_id` via Continue as… (the whole conversation goes with it);
    /// a turn the limit refused is sent again there, once.
    fn run_switch(
        &mut self,
        pane_id: &str,
        to_id: &str,
        reason: &str,
        resend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.chats.get(pane_id);
        let to_name = self
            .config()
            .account(to_id)
            .map_or_else(|| to_id.to_string(), |a| a.name.clone());
        let resend_text = if resend {
            chat.as_ref().and_then(|c| c.read(cx).last_user_text())
        } else {
            None
        };
        if let Some(chat) = &chat {
            let text = t!(
                "{reason}: switching to {to_name}",
                reason = reason,
                to_name = to_name
            );
            chat.update(cx, |c, cx| {
                c.add_notice(wraithgrid_chat::ItemLevel::Info, &text, cx)
            });
        }
        self.switching.insert(pane_id.to_string());
        self.continue_as(pane_id, to_id, resend_text, window, cx);
        self.switching.remove(pane_id);
    }

    /// Queues a question for a pane, replacing any it already had.
    fn ask_switch(&mut self, ask: SwitchAsk, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_asks
            .write()
            .retain(|a| a.pane_id != ask.pane_id);
        let there = self.elsewhere(&ask.pane_id);
        self.switch_asks.write().push(ask);
        if let Some((shell, window)) = there.and_then(|id| self.window_named(&id)) {
            // The chat is another window's: it asks, without coming forward.
            return cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    shell.update(cx, |s, cx| s.show_switch_ask(window, cx))
                });
            });
        }
        self.show_switch_ask(window, cx);
    }

    /// Shows the oldest question when no other dialog is open; stale ones are dropped.
    pub(super) fn show_switch_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.modal.is_none() {
            // The window that has the chat asks.
            let mine = |a: &&SwitchAsk| self.elsewhere(&a.pane_id).is_none();
            let Some(ask) = self.switch_asks.read().iter().find(mine).cloned() else {
                break;
            };
            if self.pane_account(&ask.pane_id).as_ref() != Some(&ask.from_id) {
                self.switch_asks
                    .write()
                    .retain(|a| a.pane_id != ask.pane_id);
                continue;
            }
            let dialog = self.switch_dialog(&ask, cx);
            let focus = dialog.read(cx).focus.clone();
            cx.subscribe_in(
                &dialog,
                window,
                move |this, _, e: &SwitchAnswer, window, cx| {
                    let (switch, dont_ask) = match e {
                        SwitchAnswer::Switch { dont_ask } => (true, *dont_ask),
                        SwitchAnswer::Stay => (false, false),
                    };
                    this.modal = None;
                    this.answer_switch(&ask.pane_id, switch, dont_ask, window, cx);
                    this.close_modal(window, cx);
                },
            )
            .detach();
            self.modal = Some(Modal::Switch(dialog));
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    fn answer_switch(
        &mut self,
        pane_id: &str,
        switch: bool,
        dont_ask: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = (self.switch_asks.read().iter()).position(|a| a.pane_id == pane_id);
        let Some(at) = at else {
            return;
        };
        let ask = self.switch_asks.write().remove(at);
        let from_id = self.pane_account(pane_id);
        // A pane closed or switched by hand meanwhile: nothing to do.
        if from_id.as_ref() != Some(&ask.from_id) || ask.to_id.is_none() {
            return;
        }
        if !switch {
            self.switch_declined
                .insert(pane_id.to_string(), ask.from_id.clone());
            return;
        }
        if dont_ask {
            self.update(cx, |c| c.settings.auto_switch_mode = AutoSwitchMode::Auto);
        }
        if self.switching.contains(pane_id) {
            return;
        }
        // The asked account may have filled up or signed out while the question was open.
        let threshold = self.config().settings.auto_switch_at;
        let now = wraithgrid_usage::now_ms();
        let accounts = self.usage_accounts();
        let room = |a: &wraithgrid_usage::UsageAccount| {
            a.signed_in
                && peak_use(self.limits.get(&a.id).as_ref(), now).map_or(0, |p| p.pct) < threshold
        };
        let asked = accounts.iter().find(|a| Some(&a.id) == ask.to_id.as_ref());
        let to = match asked {
            Some(a) if room(a) => Some(a.id.clone()),
            _ => accounts
                .iter()
                .find(|a| a.id == ask.from_id)
                .and_then(|from| {
                    let order = self.switch_order();
                    next_account_in(&accounts, from, &self.limits.read(), now, threshold, order)
                })
                .map(|a| a.id.clone()),
        };
        match to {
            Some(to) => self.run_switch(pane_id, &to, &ask.reason, ask.resend, window, cx),
            None => self
                .switch_asks
                .write()
                .push(SwitchAsk { to_id: None, ..ask }),
        }
    }

    fn switch_dialog(&self, ask: &SwitchAsk, cx: &mut Context<Self>) -> Entity<AutoSwitchDialog> {
        let c = self.config();
        let now = wraithgrid_usage::now_ms();
        let side = |id: &str, label: &'static str| -> Option<Side> {
            let a = c.account(id)?;
            let limits = self.limits.get(id);
            let limits = limits.as_ref();
            let peak = peak_use(limits, now);
            let pct = peak.map(|p| p.pct);
            let win = match peak.map(|p| p.window) {
                Some(wraithgrid_usage::auto_switch::LimitWindow::Weekly) => {
                    limits.and_then(|l| l.seven_day)
                }
                _ => limits.and_then(|l| l.five_hour),
            };
            Some(Side {
                cli: a.cli.as_str().to_string(),
                name: a.name.clone(),
                pct,
                window: peak.map_or("", |p| p.window.label()),
                label,
                resets_at: win.map(|w| w.resets_at),
            })
        };
        let from = side(&ask.from_id, "now");
        let to = ask.to_id.as_deref().and_then(|id| side(id, "next"));
        let where_ = c
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == ask.pane_id)
            .map(|p| p.title.clone())
            .unwrap_or_default();
        let cli_label = from.as_ref().map_or_else(String::new, |f| {
            wraithgrid_core::agent_cli::AgentCli::parse(&f.cli)
                .map_or(f.cli.clone(), |c| c.spec().label.to_string())
        });
        let title = match &to {
            Some(t) => t!("Switch to {name}?", name = t.name),
            None => t!("No account has room").into(),
        };
        let reason = ask.reason.clone();
        let resend = ask.resend;
        cx.new(|cx| AutoSwitchDialog {
            focus: cx.focus_handle(),
            title,
            reason,
            where_,
            from,
            to,
            cli_label,
            resend,
            dont_ask: false,
            _tick: cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }),
        })
    }
}

impl Render for AutoSwitchDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = wraithgrid_usage::now_ms();
        let (mu, fa, fill) = (mu(cx), fa(cx), fill(cx));
        let mono = crate::terminal::mono(cx);
        // `.as-side`: the account, its use, a 5px bar (`.account-bar.as-bar`), now/next and
        // the reset or what is left (`.as-use`, `.as-meta`: 11px mono in `--fa`).
        let side = |s: &Side| {
            let pct = s.pct.unwrap_or(0).clamp(0, 100) as f32;
            let bar = match s.pct {
                Some(n) if n >= 95 => theme.danger,
                Some(n) if n >= 80 => theme.warning,
                _ => theme.ring,
            };
            let meta = || {
                div()
                    .text_size(z(12.))
                    .text_color(fa)
                    .font_family(mono.clone())
            };
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(z(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(z(8.))
                        .child(provider_logo(&s.cli, &s.name, 16., cx))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(s.name.clone()),
                        ),
                )
                .child(meta().child(match s.pct {
                    None => t!("usage not known yet").to_string(),
                    Some(n) => format!("{n}% \u{b7} {}", s.window),
                }))
                .child(
                    div()
                        .h(z(5.))
                        .w_full()
                        .rounded(z(2.))
                        .bg(theme.border)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .rounded(z(2.))
                                .bg(bar)
                                .w(relative(pct / 100.)),
                        ),
                )
                .child(
                    meta()
                        .flex()
                        .justify_between()
                        .gap(z(8.))
                        .child(s.label)
                        .child(s.foot(now)),
                )
        };
        // `.sw-notes`: a real list, each bullet hanging in the 18px indent.
        let note = |text: &'static str| {
            div()
                .flex()
                .child(div().flex_none().w(z(18.)).pl(z(4.)).child("\u{2022}"))
                .child(div().flex_1().min_w_0().child(text))
        };
        let sides = self.from.as_ref().zip(self.to.as_ref());
        let has_to = sides.is_some();
        let body = match sides {
            Some((from, to)) => dialog_body()
                .child(
                    // `.as-flow`: one box on `--fill`, the two accounts either side of the arrow.
                    div()
                        .mb(z(14.))
                        .p(z(12.))
                        .rounded(crate::tokens::r3())
                        .bg(fill)
                        .flex()
                        .items_center()
                        .gap(z(6.))
                        .child(div().flex_1().min_w_0().child(side(from)))
                        .child(
                            div()
                                .flex_none()
                                .w(z(24.))
                                .flex()
                                .justify_center()
                                .text_color(fa)
                                .child("\u{2192}"),
                        )
                        .child(div().flex_1().min_w_0().child(side(to))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .text_size(z(13.))
                        .line_height(relative(1.45))
                        .text_color(mu)
                        .child(note(t!("The whole conversation is copied over.")))
                        .child(note(if self.resend {
                            t!("Your last message is sent again.")
                        } else {
                            t!("Nothing is sent again: the last answer finished.")
                        }))
                        .child(note(t!("Same model and settings."))),
                ),
            None => {
                let resets = self
                    .from
                    .as_ref()
                    .map(|f| (f.name.clone(), f.foot(now)))
                    .filter(|(_, r)| !r.is_empty())
                    .map_or_else(String::new, |(name, r)| format!(" {name} {r}."));
                dialog_body().child(div().line_height(relative(1.6)).child(t!(
                    "No other {cli_label} account has room.{resets}",
                    cli_label = self.cli_label,
                    resets = resets
                )))
            }
        };
        let foot = if has_to {
            dialog_foot()
                .child(
                    // `.as-dont`: pushed left, 12.5px in `--mu`; the words tick it too.
                    div()
                        .mr_auto()
                        .flex()
                        .items_center()
                        .gap(z(7.))
                        .child(
                            Checkbox::new("as-dont")
                                .cursor_pointer()
                                .checked(self.dont_ask)
                                .accessibility_label(t!("Don\u{2019}t ask again"))
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.dont_ask = *on;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("as-dont-label")
                                .text_size(z(13.))
                                .text_color(mu)
                                .cursor_pointer()
                                .child(t!("Don\u{2019}t ask again"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dont_ask = !this.dont_ask;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    button("as-stay", t!("Stay"), None, Btn::Ghost, false, true, cx)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SwitchAnswer::Stay))),
                )
                .child(
                    button(
                        "as-switch",
                        if self.resend {
                            t!("Switch & resend")
                        } else {
                            t!("Switch")
                        },
                        None,
                        Btn::Solid,
                        false,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.emit(SwitchAnswer::Switch {
                            dont_ask: this.dont_ask,
                        })
                    })),
                )
        } else {
            dialog_foot().child(
                button("as-ok", "OK", None, Btn::Solid, false, true, cx)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SwitchAnswer::Stay))),
            )
        };
        // `.as-dlg .dlg-hd`: the title, the reason under it (`.as-lead`: 13px `--mu`), where
        // it happened in `--fa`.
        let lead = div()
            .mt(z(4.))
            .flex()
            .flex_wrap()
            .text_size(z(13.))
            .text_color(mu)
            .child(self.reason.clone())
            .when(!self.where_.is_empty(), |d| {
                d.child(div().text_color(fa).child(format!(
                    "\u{a0}{}",
                    t!("\u{b7} in \u{201c}{place}\u{201d}", place = self.where_)
                )))
            });
        div()
            .id("auto-switch")
            .a11y_dialog(self.title.clone())
            .track_focus(&self.focus)
            // `.dlg.w4`: 440 wide, radius 12, the 10% edge.
            .w(z(440.))
            .max_w(crate::page::fit(window))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.foreground.opacity(0.1))
            .bg(theme.popover)
            .shadow_lg()
            .text_size(z(14.))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(SwitchAnswer::Stay),
                    "enter" if has_to => cx.emit(SwitchAnswer::Switch {
                        dont_ask: this.dont_ask,
                    }),
                    "enter" => cx.emit(SwitchAnswer::Stay),
                    _ => {}
                }
            }))
            .child(dialog_head(None, self.title.clone()).child(lead))
            .child(body)
            .child(foot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    fn side(label: &'static str, pct: Option<i64>, resets_at: Option<i64>) -> Side {
        Side {
            cli: "claude".into(),
            name: "work".into(),
            pct,
            window: "5h",
            label,
            resets_at,
        }
    }

    #[test]
    fn the_foot_follows_the_clock_on_the_account_it_leaves() {
        let now = 1_000_000_000;
        let from = side("now", Some(97), Some(now + 2 * 3_600_000 + 13 * 60_000));
        assert_eq!(from.foot(now), "resets in 2h 13m");
        // Worked out again as time passes (the dialog redraws every 30 s).
        assert_eq!(from.foot(now + 90 * 60_000), "resets in 43m");
        assert_eq!(side("now", Some(97), None).foot(now), "");
        assert_eq!(side("next", Some(22), None).foot(now), "78% left");
        assert_eq!(side("next", None, None).foot(now), "");
    }
}
