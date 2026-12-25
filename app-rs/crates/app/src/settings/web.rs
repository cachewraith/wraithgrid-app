//! Settings → Web access (#194, #245, `RelayAccessRow.tsx`): the on switch, tool approvals from
//! paired browsers (off by default: a switch with its warning, then which tools), the paired
//! browsers as cards with Remove (a second click: their keys go on the server too), and Pair a
//! browser, whose one-time link shows in a dialog until a browser claims it or it runs out.
//! Hidden while signed out. The host is `shell/web.rs`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::{mark, t, tr};
use wraithgrid_relay::wire::WebApprovals;

use super::screen::{dialog_foot, dialog_layer, seg_item, seg_track};
use super::{error_text, hint_owned, row, z};
use super::{SettingsEvent, SettingsView};
use crate::page::{btn, icon_btn, pal, Btn};
use crate::switch::Switch;
use crate::web_access::{WebAction, WebStatus};

/// The tools a paired browser may approve, as the scope's choices say them.
const SCOPES: [(WebApprovals, &str); 2] = [
    (WebApprovals::All, mark!("Every tool")),
    (WebApprovals::Files, mark!("Only file reads and edits")),
];

/// The row's explanation; its last words say where tool approvals are answered.
fn explain(a: WebApprovals) -> &'static str {
    if a == WebApprovals::Off {
        t!("Work on this computer's projects from app.wraithgrid.cachewraith.com in any browser: their folders and chats, while Wraithgrid runs here. End to end encrypted: our server passes messages on but can't read them. Tool approvals stay on this computer.")
    } else {
        t!("Work on this computer's projects from app.wraithgrid.cachewraith.com in any browser: their folders and chats, while Wraithgrid runs here. End to end encrypted: our server passes messages on but can't read them. Paired browsers can answer tool approvals too.")
    }
}

/// The pairing link's time left as `m:ss`.
fn left_text(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

impl SettingsView {
    fn web(&mut self, a: WebAction, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::Web(a));
    }

    /// Debug builds (`WRAITHGRID_OPEN=web-pair`): the pairing dialog, as after Pair.
    pub fn show_web_pairing(&mut self) {
        self.web_pairing = true;
    }

    /// The pairing dialog closed: its link is cancelled (`cancelPair`).
    pub(super) fn web_close_pairing(&mut self, cx: &mut Context<Self>) {
        self.web_pairing = false;
        self.web_copied = false;
        self.web(WebAction::CancelLink, cx);
    }

    pub(super) fn web_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let s = cx.try_global::<WebStatus>().cloned().unwrap_or_default();
        if !s.signed_in {
            self.web_pairing = false;
            return div().into_any_element();
        }
        // Pair asked and the server said no: no dialog, the error shows under the button.
        if self.web_pairing && !s.pairing && s.link.is_none() && s.claimed.is_none() {
            self.web_pairing = false;
        }
        let p = pal(cx);
        let accent = crate::theme::accent(cx);
        let on = s.enabled;
        let base = row(t!("Web access"), explain(s.approvals), cx);
        let enable = Switch::new("web-on")
            .color(accent)
            .checked(on)
            .label(t!("Allow paired browsers"))
            .on_click(cx.listener(|this, v: &bool, _, cx| this.web(WebAction::Enable(*v), cx)));

        // `.relay-approve`: the opt-in, what it means, then which tools.
        let approve_on = s.approvals != WebApprovals::Off;
        let approvals = div()
            .id("web-approve")
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(z(8.))
            .pt(z(10.))
            .border_t_1()
            .border_color(p.hair)
            .child(
                Switch::new("web-approve-on")
                    .color(accent)
                    .checked(approve_on)
                    .label(t!("Allow tool approvals from the web"))
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        let a = if *v {
                            WebApprovals::All
                        } else {
                            WebApprovals::Off
                        };
                        this.web(WebAction::Approvals(a), cx)
                    })),
            )
            .child(
                // `.relay-warn` (`.on`: a warning box).
                div()
                    .id("web-approve-warn")
                    .max_w(z(420.))
                    .text_size(z(13.))
                    .line_height(relative(1.45))
                    .text_color(if approve_on { p.tx } else { p.mu })
                    .when(approve_on, |d| {
                        d.py(z(8.))
                            .px(z(10.))
                            .rounded(crate::tokens::r2())
                            .border_1()
                            .border_color(p.warn.opacity(0.45))
                            .bg(p.warn.opacity(0.09))
                    })
                    .child(
                        t!("Allow in a paired browser runs that command or edit on this computer, as if you pressed it here. Turn this on only if you trust every browser paired below. Full access and Auto can still be switched on only here."),
                    ),
            )
            .when(approve_on, |d| {
                d.child(
                    seg_track(cx)
                        .id("web-approve-scope")
                        .role(Role::RadioGroup)
                        .aria_label(t!("Tools the web may approve"))
                        .children(SCOPES.iter().map(|&(a, label)| {
                            seg_item(
                                SharedString::from(format!("web-scope-{label}")), tr(label),
                                s.approvals == a,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.web(WebAction::Approvals(a), cx)
                            }))
                        })),
                )
            })
            .when(s.approvals == WebApprovals::Files, |d| {
                d.child(hint_owned(
                    t!("Commands, web fetches and agents still ask here.").into(),
                    cx,
                ))
            });

        // `.relay-list li`: each paired browser on a bordered card.
        let paired: Vec<AnyElement> = s
            .paired
            .iter()
            .map(|b| {
                let live = b.online && s.connected;
                let asking = self.web_confirm.as_deref() == Some(b.id.as_str());
                let id = b.id.clone();
                let state = if !b.confirmed {
                    t!("Confirming…")
                } else if live {
                    t!("Online")
                } else {
                    t!("Offline")
                };
                // Its keys are revoked on the server too: a second click, no Undo. A click
                // anywhere else takes the first one back.
                let remove = btn(
                    SharedString::from(format!("web-rm-{id}")),
                    if asking {
                        t!("Click to remove")
                    } else {
                        t!("Remove")
                    },
                    None,
                    if asking { Btn::Danger } else { Btn::Ghost },
                    false,
                    true,
                    cx,
                )
                .when(asking, |d| {
                    d.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.web_confirm = None;
                        cx.notify();
                    }))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.web_confirm.as_deref() == Some(id.as_str()) {
                        this.web_confirm = None;
                        this.web(WebAction::Unpair(id.clone()), cx);
                    } else {
                        this.web_confirm = Some(id.clone());
                        cx.notify();
                    }
                }));
                div()
                    .id(SharedString::from(format!("web-paired-{}", b.id)))
                    .role(Role::ListItem)
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .py(z(6.))
                    .px(z(10.))
                    .rounded(crate::tokens::r2())
                    .border_1()
                    .border_color(p.line)
                    .child(div().size(z(8.)).rounded_full().flex_none().bg(if live {
                        p.ok
                    } else {
                        p.fa
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(z(13.))
                            .child(b.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(z(13.))
                            .text_color(p.fa)
                            .child(state),
                    )
                    .child(remove)
                    .into_any_element()
            })
            .collect();

        let busy = s.pairing;
        let can_pair = on && !busy;
        let pair = btn(
            "web-pair",
            if busy {
                t!("Getting a code…")
            } else {
                t!("Pair a browser")
            },
            None,
            Btn::Plain,
            false,
            can_pair,
            cx,
        )
        .when(can_pair, |b| {
            b.on_click(cx.listener(|this, _, _, cx| {
                this.web_copied = false;
                this.web_pairing = true;
                this.web(WebAction::Pair, cx)
            }))
        });
        let dialog = (self.web_pairing && !busy)
            .then(|| self.web_pair_dialog(&s, window, cx))
            .flatten();

        base.child(
            // `.ctl.relay`: one column, 10 between its parts.
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(z(10.))
                .child(enable)
                .when(on, |d| d.child(approvals))
                .when(!paired.is_empty(), |d| {
                    d.child(
                        div()
                            .id("web-paired")
                            .role(Role::List)
                            .aria_label(t!("Paired browsers"))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(z(6.))
                            .children(paired),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(10.))
                        .child(pair)
                        .when(on && !s.connected && !s.paired.is_empty(), |d| {
                            d.child(hint_owned(t!("Connecting to the relay…").into(), cx))
                        }),
                )
                .when_some(s.error.clone(), |d, e| d.child(error_text(e, cx))),
        )
        .children(dialog)
        .into_any_element()
    }

    /// `PairDialog`: the one-time link (open it, or copy it from its read-only field) and its
    /// countdown; once a browser claims it, who; or that it ran out.
    fn web_pair_dialog(
        &mut self,
        s: &WebStatus,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = pal(cx);
        let claimed = s.claimed.clone().filter(|_| s.link.is_none());
        let link = s.link.clone().and_then(|(url, until)| {
            let left = until.map(|t| t - wraithgrid_relay::messages::now_ms());
            (left.is_none_or(|l| l > 0)).then_some((url, left))
        });
        if claimed.is_none() && link.is_none() && s.link.is_none() {
            return None;
        }
        let text = |t: String| div().text_size(z(13.)).line_height(relative(1.5)).child(t);
        let mut body = div()
            .id("pair-body")
            .pt(z(16.))
            .px(z(24.))
            .pb(z(24.))
            .flex()
            .flex_col()
            .items_start()
            .gap(z(12.));
        if let Some(name) = &claimed {
            let confirming = s.paired.iter().any(|b| &b.name == name && !b.confirmed);
            body = body.child(text(if confirming {
                t!("Paired with {name}… confirming. It can chat with this computer's projects now.", name = name)
            } else {
                t!("Paired with {name}. It can chat with this computer's projects now.", name = name)
            }));
        } else if let Some((url, left)) = link {
            let (open_url, copy_url) = (url.clone(), url.clone());
            let countdown =
                left.map_or_else(String::new, |l| t!(", for {time}", time = left_text(l)));
            body = body
                .child(div().text_size(z(13.)).text_color(p.mu).child(
                    t!("Open this link in the browser where you're signed in to the same Wraithgrid account, then press Pair there."),
                ))
                .child(
                    btn("pair-open", t!("Open in browser"), Some("Globe"), Btn::Primary, false, true, cx)
                        .on_click(move |_, _, cx| cx.open_url(&open_url)),
                )
                .child(
                    // `.pair-link`: the link in a read-only field, and Copy link.
                    div()
                        .w_full()
                        .flex()
                        .gap(z(8.))
                        .child(
                            div()
                                .id("pair-link")
                                .role(Role::TextInput)
                                .aria_label(t!("Pairing link"))
                                .flex_1()
                                .min_w(px(0.))
                                .h(z(32.))
                                .px(z(10.))
                                .flex()
                                .items_center()
                                .rounded(crate::tokens::r2())
                                .bg(p.fill)
                                .text_size(z(13.))
                                .text_color(p.mu)
                                .child(div().min_w(px(0.)).truncate().child(url)),
                        )
                        .child(
                            btn(
                                "pair-copy",
                                if self.web_copied { t!("Copied") } else { t!("Copy link") },
                                Some("Copy"),
                                Btn::Plain,
                                false,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                this.web_copied = true;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .id("pair-wait")
                        .role(Role::Status)
                        .text_size(z(13.))
                        .line_height(relative(1.5))
                        .text_color(p.fa)
                        .child(t!("Waiting for the browser… the code works once{countdown}. Anyone with it could pair while signed in to your account: don't share it.", countdown = countdown)),
                );
        } else {
            body = body.child(text(
                t!("This code has expired. Close and pair again for a new one.").into(),
            ));
        }
        let head = div()
            .pt(z(24.))
            .pb(z(8.))
            .px(z(24.))
            .flex()
            .items_center()
            .gap(z(8.))
            .child(
                div()
                    .flex_1()
                    .text_size(z(16.))
                    .line_height(relative(1.4))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("Pair a browser")),
            )
            .child(
                icon_btn("pair-x", t!("Close"), "Close", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.web_close_pairing(cx))),
            );
        let foot = dialog_foot().child(
            btn(
                "pair-done",
                if claimed.is_some() {
                    t!("Done")
                } else {
                    t!("Close")
                },
                None,
                Btn::Primary,
                false,
                true,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.web_close_pairing(cx))),
        );
        Some(dialog_layer(
            "pair-dlg",
            t!("Pair a browser"),
            440.,
            vec![
                head.into_any_element(),
                body.into_any_element(),
                foot.into_any_element(),
            ],
            cx.listener(|this, _, _, cx| this.web_close_pairing(cx)),
            window,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{explain, left_text};
    use wraithgrid_relay::wire::WebApprovals;

    #[test]
    fn the_row_says_where_approvals_are_answered() {
        assert!(explain(WebApprovals::Off).ends_with("Tool approvals stay on this computer."));
        assert!(explain(WebApprovals::Files)
            .ends_with("Paired browsers can answer tool approvals too."));
        assert!(explain(WebApprovals::All).ends_with("answer tool approvals too."));
    }

    #[test]
    fn the_link_counts_down_in_minutes_and_seconds() {
        assert_eq!(left_text(600_000), "10:00");
        assert_eq!(left_text(61_500), "1:01");
        assert_eq!(left_text(-5), "0:00");
    }
}
