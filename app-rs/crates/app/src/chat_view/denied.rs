//! What agy skipped because it can't ask over its pipe (#264): a line before the first message
//! that says so, and after such a turn a card like Claude's approval, with Allow and retry (a
//! rule for exactly what was skipped, for this chat only) and Full access for this chat.
//! Nothing is allowed without a click. Shared by the chat and its side chat, as the cards are.

use crate::tokens::cpx;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use wraithgrid_i18n::{t, tr};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::agy_rules::{self, AgySupport};
use wraithgrid_chat::{ChatItem, ChatMode, ChatThread, DeniedAction, ToolPreview};
use wraithgrid_core::agent_cli::AgentCli;

use super::cards::{card_button, preview, CardHost};
use super::{ChatSetup, ChatView};

/// What the user allowed in this chat, and what its agy can take. Never saved.
#[derive(Default)]
pub(super) struct Access {
    /// The rules allowed by a click, kept while the chat is open.
    rules: Vec<String>,
    /// agy's own saved allow list, which `--settings` would otherwise stand in for; None when
    /// agy didn't say.
    saved: Option<Vec<String>>,
    /// None until asked; then what agy supports, if it answered.
    support: Option<Option<AgySupport>>,
    /// "Full access" was clicked once: the next click turns it on.
    confirm_full: bool,
    /// The card, as last drawn, shows all that Allow covers: nothing cut off by the pane.
    shown: Rc<Cell<bool>>,
    error: Option<&'static str>,
}

impl Access {
    /// The rules for the CLI's next start: none until something was allowed, so agy's own
    /// settings are left as they are.
    pub fn allow(&self) -> Vec<String> {
        if self.rules.is_empty() {
            return Vec::new();
        }
        let saved = self.saved.iter().flatten();
        saved.chain(&self.rules).cloned().collect()
    }

    /// What a click on Allow would add: refused, with a rule, and not refused in spite of it.
    fn offered<'a>(&self, denied: &'a [DeniedAction]) -> Vec<&'a DeniedAction> {
        denied
            .iter()
            .filter(|d| d.rule.as_ref().is_some_and(|r| !self.rules.contains(r)))
            .collect()
    }

    /// Adds the rules offered: the message that has agy try again, or None when there is
    /// nothing to add or they don't fit.
    fn allow_offered(&mut self, denied: &[DeniedAction]) -> Option<String> {
        let offered = self.offered(denied);
        if offered.is_empty() {
            return None;
        }
        let targets: Vec<String> = offered.iter().map(|d| d.target.clone()).collect();
        let before = self.rules.len();
        let new: Vec<String> = offered.iter().filter_map(|d| d.rule.clone()).collect();
        self.rules.extend(new);
        if agy_rules::settings_arg(&self.allow()).is_none() {
            self.rules.truncate(before);
            self.error = Some(t!("Too much is allowed in this chat already to add this."));
            return None;
        }
        Some(format!(
            "I've allowed this now. Try it again, then carry on:\n\n{}",
            targets.join("\n")
        ))
    }

    /// The next turn's card starts fresh.
    fn settle(&mut self) {
        self.confirm_full = false;
        self.shown.set(false);
        self.error = None;
    }
}

/// `--no-server` for an agy that has it: with a shared server its tools aren't the chat's own
/// processes, and Stop couldn't end them (#267).
pub(super) fn own_server(setup: &ChatSetup, program: &std::path::Path) -> bool {
    setup.cli == "agy" && agy_rules::last_support(program).is_some_and(|s| s.no_server)
}

/// The agy a chat would start now (#270), with the environment it gets. None for other CLIs.
pub(super) fn agy_program(setup: &ChatSetup) -> Option<(PathBuf, BTreeMap<String, String>)> {
    if setup.cli != "agy" {
        return None;
    }
    let mut env = setup.env.clone();
    let program = crate::runtime::chat_program(AgentCli::Agy, &mut env).ok()?;
    Some((program, env))
}

/// Asks agy what it supports, off the UI thread; at once for the other CLIs.
pub(super) fn probe(setup: &ChatSetup, cx: &App) -> Task<Option<AgySupport>> {
    let Some((program, env)) = agy_program(setup) else {
        return Task::ready(None);
    };
    let cwd = setup.cwd.clone();
    cx.background_executor()
        .spawn(async move { agy_rules::probe(&program, &cwd, &env) })
}

/// A turn skipped something: finds out whether this agy takes rules for one chat, and which it
/// has saved, for the card's buttons.
pub(super) fn ask_support<V: CardHost>(this: &mut V, cx: &mut Context<V>) {
    this.access_mut().settle();
    this.access_mut().support = None;
    let setup = this.card_setup().clone();
    let support = probe(&setup, cx);
    cx.spawn(async move |this, cx| {
        let support = support.await;
        let mut saved = None;
        let takes_rules = support.is_some_and(|s| s.settings);
        if let Some((program, env)) = agy_program(&setup).filter(|_| takes_rules) {
            saved = cx
                .background_executor()
                .spawn(async move { agy_rules::saved_allow(&program, &setup.cwd, &env) })
                .await;
        }
        let _ = this.update(cx, |this, cx| {
            let a = this.access_mut();
            a.support = Some(support);
            a.saved = saved;
            cx.notify();
        });
    })
    .detach();
}

/// Allow and retry: the click that adds the rules.
pub(super) fn allow_and_retry<V: CardHost>(this: &mut V, cx: &mut Context<V>) {
    let takes_rules = this.access().support.flatten().is_some_and(|s| s.settings);
    if this.card_thread().busy || !takes_rules || !this.access().shown.get() {
        return;
    }
    let denied = this.card_thread().denied.clone();
    if let Some(text) = this.access_mut().allow_offered(&denied) {
        this.retry_denied(text, false, cx);
    }
    cx.notify();
}

/// Full access for this chat: asked twice, as in the mode menu.
pub(super) fn full_access<V: CardHost>(this: &mut V, cx: &mut Context<V>) {
    if this.card_thread().busy || this.card_thread().denied.is_empty() {
        return;
    }
    if std::mem::replace(&mut this.access_mut().confirm_full, true) {
        this.access_mut().settle();
        let text =
            "You have full access in this chat now. Try again what was refused, then carry on.";
        this.retry_denied(text.into(), true, cx);
    }
    cx.notify();
}

/// The card over the box while something skipped waits for a decision.
pub(super) fn denied_bar<V: CardHost>(this: &V, cx: &mut Context<V>) -> Option<AnyElement> {
    let thread = this.card_thread();
    if thread.busy || thread.denied.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let a = this.access();
    let key = this.card_key().to_string();
    let takes_rules = a.support.map(|s| s.is_some_and(|s| s.settings));
    let offered = a.offered(&thread.denied);
    let can_allow = takes_rules == Some(true) && !offered.is_empty();
    let shown = a.shown.get();
    // All that Allow covers, whole: no height limit here and no scrolling. The pane can still
    // cut it off, so it is measured, and Allow waits until all of it shows.
    let covered = (!offered.is_empty()).then(|| {
        let was = a.shown.clone();
        div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .children(offered.iter().map(|d| {
                div()
                    .px_3()
                    .py_2()
                    .rounded(crate::tokens::r2())
                    .bg(crate::theme::chat_colors(cx).code_block)
                    .font_family(crate::terminal::mono(cx))
                    .text_size(cpx(super::ic::code_size(12.)))
                    .child(d.target.clone())
            }))
            .child(
                canvas(
                    move |b, window, _| {
                        let fits = whole(&window.content_mask().bounds, &b);
                        if was.replace(fits) != fits {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    });
    let rest: Vec<AnyElement> = thread
        .denied
        .iter()
        .filter(|d| !offered.contains(d))
        .enumerate()
        .map(|(ix, d)| {
            let why = match &d.rule {
                Some(_) => t!("Allowed in this chat, but agy refused it again.").to_string(),
                None => d.why_not.clone().unwrap_or_default(),
            };
            let what = if d.target.is_empty() {
                div()
                    .text_size(cpx(13.))
                    .child(d.name.clone())
                    .into_any_element()
            } else {
                let code = ToolPreview::Code {
                    text: d.target.clone(),
                };
                preview(&format!("denied-{key}-{ix}"), &code, cx)
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(what)
                .child(
                    div()
                        .text_size(cpx(13.))
                        .text_color(theme.muted_foreground)
                        .child(why),
                )
                .into_any_element()
        })
        .collect();
    let mut notes: Vec<&str> = Vec::new();
    if a.confirm_full {
        notes.push(tr(V::FULL_ACCESS_NOTE));
    } else if can_allow {
        notes.push(if rest.is_empty() {
            t!("Allow and retry is for exactly this, from any folder, in or out of agy's sandbox, in this chat only. It ends when you close the chat or start a new conversation; nothing is saved in agy's settings.")
        } else {
            t!("Allow and retry is for the commands and files above without a note, exactly as shown, from any folder, in or out of agy's sandbox, in this chat only. It ends when you close the chat or start a new conversation; nothing is saved in agy's settings.")
        });
        if a.saved.is_none() {
            notes.push(
                t!("agy's own saved allow rules couldn't be read, so they won't apply here after this."),
            );
        }
    } else if takes_rules == Some(false) && !offered.is_empty() {
        notes.push(t!("This version of agy can't allow something for one chat. Update agy, or use Full access for this chat."));
    }
    notes.extend(a.error);
    let names: Vec<&str> = thread.denied.iter().fold(Vec::new(), |mut n, d| {
        if !n.contains(&d.name.as_str()) {
            n.push(&d.name);
        }
        n
    });
    let title = t!("agy skipped {names}", names = names.join(", "));
    let mut buttons = div().flex().flex_wrap().gap_2();
    if takes_rules.is_none() && !offered.is_empty() {
        buttons = buttons.child(
            div()
                .h(cpx(32.))
                .flex()
                .items_center()
                .text_size(cpx(13.))
                .text_color(theme.muted_foreground)
                .child(t!("Checking agy…")),
        );
    }
    if can_allow {
        buttons = buttons.child(
            card_button(
                format!("denied-allow-{key}"),
                t!("Allow and retry"),
                true,
                cx,
            )
            .when(!shown, |d| d.opacity(0.5))
            .on_click(cx.listener(|this, _, _, cx| allow_and_retry(this, cx))),
        );
    }
    let full = if a.confirm_full {
        t!("Turn on full access and retry")
    } else {
        t!("Full access for this chat")
    };
    buttons = buttons
        .child(
            card_button(format!("denied-full-{key}"), full, false, cx)
                .on_click(cx.listener(|this, _, _, cx| full_access(this, cx))),
        )
        .child(div().flex_1())
        .child(
            card_button(format!("denied-x-{key}"), t!("Dismiss"), false, cx)
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_denied(cx))),
        );
    Some(
        div()
            .id(SharedString::from(format!("denied-{key}")))
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .mb_2()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .child(div().flex_none().child(super::ic::ic(
                        super::ic::tool_icon(thread.denied[0].kind),
                        15.,
                        theme.warning,
                    )))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(if can_allow && !shown {
                                t!("Make the pane bigger to see it all, then allow it.")
                            } else {
                                t!("It can't ask while it works.")
                            }),
                    ),
            )
            .children(covered)
            .when(!rest.is_empty(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("denied-list-{key}")))
                        .max_h(cpx(200.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(rest),
                )
            })
            .children(notes.into_iter().map(|n| {
                div()
                    .text_size(cpx(13.))
                    .text_color(theme.muted_foreground)
                    .child(n.to_string())
            }))
            .child(buttons)
            .into_any_element(),
    )
}

/// Whether all of `area` lies in what is drawn (half a pixel of rounding aside).
fn whole(drawn: &Bounds<Pixels>, area: &Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    area.top() + slack >= drawn.top()
        && area.left() + slack >= drawn.left()
        && area.bottom() <= drawn.bottom() + slack
        && area.right() <= drawn.right() + slack
}

/// Whether the chat should say, before its first message, that its CLI can't ask.
fn says_cant_ask(thread: &ChatThread, mode: ChatMode) -> bool {
    !thread.controls.as_ref().is_none_or(|c| c.approvals)
        && mode != ChatMode::BypassPermissions
        && !thread
            .items
            .iter()
            .any(|i| matches!(i, ChatItem::User { .. }))
}

/// The line over the box before the first message.
pub(super) fn cant_ask_line<V: CardHost>(this: &V, cx: &App) -> Option<AnyElement> {
    let thread = this.card_thread();
    let mode = thread.mode.or(this.card_setup().mode);
    says_cant_ask(thread, mode.unwrap_or(ChatMode::Default)).then(|| {
        div()
            .id(SharedString::from(format!("cant-ask-{}", this.card_key())))
            .role(Role::Status)
            .px_2()
            .pb_2()
            .text_size(cpx(13.))
            .text_color(cx.theme().muted_foreground)
            .child(t!("agy can't ask for approval in a chat. It skips what needs it, and you can allow it here afterwards."))
            .into_any_element()
    })
}

impl ChatView {
    /// The CLI again with what was just allowed, told to try again in the same conversation.
    pub(super) fn retry_with(&mut self, text: String, full: bool, cx: &mut Context<Self>) {
        if full {
            self.choose_mode(ChatMode::BypassPermissions, cx);
        } else {
            self.end_cli();
        }
        if self.deliver(text.clone(), Vec::new(), Vec::new(), cx) {
            cx.emit(super::ChatViewEvent::Submitted { text });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{says_cant_ask, whole, Access};
    use gpui_kit::{point, px, size, Bounds};
    use wraithgrid_chat::{
        ChatControls, ChatMode, ChatThread, DeniedAction, LiveControls, ToolKind,
    };

    fn denied(target: &str, rule: Option<&str>) -> DeniedAction {
        DeniedAction {
            name: "Bash".into(),
            kind: ToolKind::Shell,
            target: target.into(),
            rule: rule.map(String::from),
            why_not: rule.is_none().then(|| "No.".into()),
        }
    }

    #[test]
    fn nothing_is_allowed_before_the_click_and_then_only_what_was_offered() {
        let mut a = Access {
            saved: Some(vec!["command(ls)".into()]),
            ..Access::default()
        };
        assert!(a.allow().is_empty());
        let list = [denied("make", Some("r1")), denied("https://x", None)];
        let text = a.allow_offered(&list).expect("a retry");
        assert!(text.contains("make") && !text.contains("https://x"));
        // agy's own rules stay in force beside it.
        assert_eq!(a.allow(), ["command(ls)", "r1"]);
        // Refused again although allowed: not offered a second time.
        assert!(a.offered(&list).is_empty());
        assert_eq!(a.allow_offered(&list), None);
    }

    #[test]
    fn what_allow_covers_must_be_drawn_whole() {
        let at = |y: f32, h: f32| Bounds::new(point(px(10.), px(y)), size(px(100.), px(h)));
        let pane = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(300.)));
        assert!(whole(&pane, &at(20., 280.)));
        assert!(!whole(&pane, &at(20., 290.)));
        assert!(!whole(&pane, &at(-5., 50.)));
        // Not drawn yet, or drawn anew: Allow waits.
        let mut a = Access::default();
        assert!(!a.shown.get());
        a.shown.set(true);
        a.settle();
        assert!(!a.shown.get());
    }

    #[test]
    fn a_rule_that_does_not_fit_is_not_kept() {
        let mut a = Access::default();
        assert_eq!(
            a.allow_offered(&[denied("x", Some(&"y".repeat(20_000)))]),
            None
        );
        assert!(a.allow().is_empty() && a.error.is_some());
    }

    #[test]
    fn says_it_cant_ask_only_before_the_first_message_of_a_cli_that_cant() {
        let mut t = ChatThread::new();
        assert!(!says_cant_ask(&t, ChatMode::Default));
        t.controls = Some(ChatControls {
            live: LiveControls {
                interrupt: false,
                model: false,
                mode: false,
            },
            modes: Vec::new(),
            approvals: false,
        });
        assert!(says_cant_ask(&t, ChatMode::Default));
        assert!(!says_cant_ask(&t, ChatMode::BypassPermissions));
        t.add_user_message("hi", 0, 0);
        assert!(!says_cant_ask(&t, ChatMode::Default));
    }
}
