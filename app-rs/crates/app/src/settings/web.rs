//! Settings → Web access (#194, `RelayAccessRow.tsx`): the on switch, the paired browsers with
//! Remove (a second click: their keys go on the server too), and Pair a browser, whose one-time
//! link shows here until a browser claims it or it runs out. The host is `shell/web.rs`.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{error_text, faint, ghost_button, hair, hint_owned, row, small_button, z};
use super::{SettingsEvent, SettingsView};
use crate::switch::Switch;
use crate::web_access::{WebAction, WebStatus};

impl SettingsView {
    fn web(&mut self, a: WebAction, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::Web(a));
    }

    pub(super) fn web_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = cx.try_global::<WebStatus>().cloned().unwrap_or_default();
        let base = row(
            "Web access",
            "Work on this computer's projects from app.wraithgrid.cachewraith.com in any browser: their folders and chats, while Wraithgrid runs here. End to end encrypted: our server passes messages on but can't read them. Tool approvals stay on this computer.",
            cx,
        );
        if !s.signed_in {
            return base
                .child(hint_owned(
                    "Sign in to Wraithgrid to use web access.".into(),
                    cx,
                ))
                .into_any_element();
        }
        let accent = crate::theme::accent(cx);
        let on = s.enabled;
        let enable = Switch::new("web-on")
            .color(accent)
            .checked(on)
            .label("Allow paired browsers")
            .on_click(cx.listener(|this, v: &bool, _, cx| this.web(WebAction::Enable(*v), cx)));

        let hair = hair(cx);
        let ok = cx.theme().success;
        let faint = faint(cx);
        let paired: Vec<AnyElement> = s
            .paired
            .iter()
            .map(|p| {
                let live = p.online && s.connected;
                let asking = self.web_confirm.as_deref() == Some(p.id.as_str());
                let id = p.id.clone();
                let state = if !p.confirmed {
                    "Confirming…"
                } else if live {
                    "Online"
                } else {
                    "Offline"
                };
                let remove = if asking {
                    small_button(
                        SharedString::from(format!("web-rm-{id}")),
                        "Click to remove",
                        true,
                        cx,
                    )
                    .text_color(cx.theme().danger)
                } else {
                    ghost_button(SharedString::from(format!("web-rm-{id}")), "Remove", cx)
                }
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
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .py(z(6.))
                    .border_t_1()
                    .border_color(hair)
                    .child(div().size(z(7.)).rounded_full().flex_none().bg(if live {
                        ok
                    } else {
                        faint.opacity(0.5)
                    }))
                    .child(div().text_size(z(13.)).child(p.name.clone()))
                    .child(div().flex_1().text_xs().text_color(faint).child(state))
                    .child(remove)
                    .into_any_element()
            })
            .collect();

        let link = s.link.clone().map(|(url, until)| {
            let left = until.map(|t| t - wraithgrid_relay::messages::now_ms());
            if left.is_some_and(|l| l <= 0) {
                return div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(hint_owned(
                        "This code has expired. Pair again for a new one.".into(),
                        cx,
                    ))
                    .child(ghost_button("web-link-close", "Close", cx).on_click(
                        cx.listener(|this, _, _, cx| this.web(WebAction::CancelLink, cx)),
                    ))
                    .into_any_element();
            }
            let open_url = url.clone();
            let copy_url = url.clone();
            let countdown = left.map_or_else(String::new, |l| {
                let secs = l / 1000;
                format!(" for {}:{:02}", secs / 60, secs % 60)
            });
            div()
                .id("web-link")
                .role(Role::Group)
                .aria_label("Pairing link")
                .flex()
                .flex_col()
                .gap(z(8.))
                .p(z(12.))
                .rounded(z(8.))
                .border_1()
                .border_color(hair)
                .child(div().text_size(z(13.)).child(
                    "Open this link in the browser where you're signed in to the same Wraithgrid account, then press Pair there.",
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(z(8.))
                        .child(small_button("web-open", "Open in browser", true, cx).on_click(
                            move |_, _, cx| cx.open_url(&open_url),
                        ))
                        .child(
                            small_button(
                                "web-copy",
                                if self.web_copied { "Copied" } else { "Copy link" },
                                true,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                this.web_copied = true;
                                cx.notify();
                            })),
                        )
                        .child(ghost_button("web-cancel", "Cancel", cx).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.web_copied = false;
                                this.web(WebAction::CancelLink, cx)
                            },
                        ))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(faint)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(url),
                )
                .child(hint_owned(
                    format!(
                        "Waiting for the browser… the code works once{countdown}. Anyone with it could pair while signed in to your account: don't share it."
                    ),
                    cx,
                ))
                .into_any_element()
        });

        let pairing_busy = s.link.is_some();
        base.child(enable)
            .when(!paired.is_empty(), |d| {
                d.child(
                    div()
                        .id("web-paired")
                        .role(Role::List)
                        .aria_label("Paired browsers")
                        .flex()
                        .flex_col()
                        .children(paired),
                )
            })
            .when_some(s.claimed.clone(), |d, name| {
                let confirming = s.paired.iter().any(|p| p.name == name && !p.confirmed);
                d.child(div().text_size(z(13.)).child(if confirming {
                    format!("Paired with {name}… confirming.")
                } else {
                    format!("Paired with {name}. It can chat with this computer's projects now.")
                }))
            })
            .when_some(link, |d, l| d.child(l))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .when(!pairing_busy, |d| {
                        d.child(
                            small_button("web-pair", "Pair a browser", on, cx).when(on, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| {
                                    this.web_copied = false;
                                    this.web(WebAction::Pair, cx)
                                }))
                            }),
                        )
                    })
                    .when(on && !s.connected && !s.paired.is_empty(), |d| {
                        d.child(hint_owned("Connecting to the relay…".into(), cx))
                    }),
            )
            .when_some(s.error.clone(), |d, e| d.child(error_text(e, cx)))
            .into_any_element()
    }
}
