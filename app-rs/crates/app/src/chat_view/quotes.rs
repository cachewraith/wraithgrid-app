//! Reply quote cards (#164, #184; `Composer.tsx` `cc-quote`, ChatView.tsx `QuoteCard`): the
//! text a message replies to as small "Selection" cards in the box, and, once sent, as quiet
//! lines above the bubble that open whole and can show where they came from.

use crate::tokens::cpx;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::ChatItem;

use super::working::{icon, Icon};
use super::ChatView;
use crate::a11y::A11y as _;

/// Lines of a sent quote shown before it opens.
const QUOTE_LINES: usize = 2;
const HIT: Duration = Duration::from_millis(1600);

/// A quote that is one fenced code block: its code and language.
pub fn quoted_code(text: &str) -> Option<(String, String)> {
    let t = text.trim();
    let ticks = t.len() - t.trim_start_matches('`').len();
    if ticks < 3 {
        return None;
    }
    let fence = &t[..ticks];
    let (head, rest) = t[ticks..].split_once('\n')?;
    if !head
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
    {
        return None;
    }
    let code = rest.strip_suffix(fence)?.strip_suffix('\n')?;
    Some((code.to_string(), head.to_string()))
}

/// A quote's words to look for in the messages above: its first line of text, squeezed.
pub fn quote_snippet(text: &str, max: usize) -> String {
    let line = text
        .split('\n')
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|l| !l.is_empty() && !l.starts_with("```") && l != "[…trimmed]")
        .unwrap_or_default();
    line.chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The message a quote came from: the latest one above `from` whose text has its snippet.
pub fn quote_source(items: &[ChatItem], from: usize, text: &str) -> Option<usize> {
    let snippet = quote_snippet(text, 60).to_lowercase();
    if snippet.is_empty() {
        return None;
    }
    let squeeze = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    (0..from.min(items.len())).rev().find(|&i| match &items[i] {
        ChatItem::Assistant { text, .. } => {
            squeeze(&super::find::plain_markdown(text)).contains(&snippet)
                || squeeze(text).contains(&snippet)
        }
        ChatItem::User { text, .. } => squeeze(text).contains(&snippet),
        _ => false,
    })
}

impl ChatView {
    /// The quotes waiting in the box: cards in a row, "Selection" at their foot; a click shows
    /// the whole quote under the row, × (on hover) removes it.
    pub(super) fn quote_cards(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.x.quotes.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let cards = self.x.quotes.iter().enumerate().map(|(i, q)| {
            let open = self.x.quote_open == Some(i);
            let group = SharedString::from(format!("ccq-{i}"));
            div()
                .id(SharedString::from(format!("quote-{}-{i}", self.pane_id)))
                .group(group.clone())
                .role(Role::Button)
                .aria_label(t!("Quote {i}", i = i + 1))
                .aria_expanded(open)
                .relative()
                .flex_none()
                .size(cpx(120.))
                .pt(cpx(9.))
                .px(cpx(10.))
                .pb(cpx(8.))
                .flex()
                .flex_col()
                .justify_between()
                .gap(cpx(6.))
                .rounded(crate::tokens::r3())
                .border_1()
                .border_color(if open {
                    theme.muted_foreground
                } else {
                    theme.input
                })
                .bg(theme.secondary)
                .text_size(cpx(12.))
                .line_height(relative(1.4))
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    crate::tooltip::tip(if open {
                        t!("Show less")
                    } else {
                        t!("Show all")
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.x.quote_open = if this.x.quote_open == Some(i) {
                        None
                    } else {
                        Some(i)
                    };
                    cx.notify();
                }))
                .child(
                    div()
                        .min_h_0()
                        .overflow_hidden()
                        .line_clamp(5)
                        .child(q.text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(cpx(5.))
                        .text_size(cpx(12.))
                        .child(icon(Icon::Quote, 11., theme.muted_foreground))
                        .child(t!("Selection"))
                        .when(q.trimmed, |d| d.child(t!("· trimmed"))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("unquote-{}-{i}", self.pane_id)))
                        .a11y_button(t!("Remove quote {i}", i = i + 1))
                        .cursor_pointer()
                        .absolute()
                        .top(cpx(4.))
                        .right(cpx(4.))
                        .size(cpx(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(theme.input)
                        .bg(theme.background)
                        .text_size(cpx(10.))
                        .opacity(0.)
                        .group_hover(group, |d| d.opacity(1.))
                        .hover(|d| d.text_color(theme.foreground))
                        .child(super::ic::ic("Close", 12., theme.muted_foreground))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if i < this.x.quotes.len() {
                                this.x.quotes.remove(i);
                            }
                            this.x.quote_open = None;
                            this.draft_changed(cx);
                            this.composer.update(cx, |c, cx| c.focus(window, cx));
                            cx.notify();
                        })),
                )
        });
        let full = self
            .x
            .quote_open
            .and_then(|i| self.x.quotes.get(i))
            .map(|q| {
                div()
                    .id(SharedString::from(format!("quote-full-{}", self.pane_id)))
                    .role(Role::Region)
                    .aria_label(t!("Quoted text"))
                    .mt_2()
                    .mx(cpx(4.))
                    .py_2()
                    .px(cpx(10.))
                    .max_h(cpx(220.))
                    .overflow_y_scroll()
                    .rounded(crate::tokens::r3())
                    .border_1()
                    .border_color(theme.border)
                    .text_size(cpx(13.))
                    .line_height(relative(1.45))
                    .text_color(theme.muted_foreground)
                    .child(q.text.clone())
            });
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("quotes-{}", self.pane_id)))
                        .aria_label(t!("Quoted"))
                        .pt(cpx(6.))
                        .px(cpx(4.))
                        .flex()
                        .gap_2()
                        .overflow_x_scroll()
                        .children(cards),
                )
                .children(full)
                .into_any_element(),
        )
    }

    /// One quote above a sent message (`cmsg-quote`): two lines until a click opens it whole
    /// (a long one), "Show in chat" on hover scrolls to the message it came from.
    pub(super) fn sent_quote(
        &self,
        ix: usize,
        id: &str,
        k: usize,
        quote: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let code = quoted_code(&quote);
        let shown = code.as_ref().map_or(quote.clone(), |(c, _)| c.clone());
        let long = shown.split('\n').count() > QUOTE_LINES || shown.chars().count() > 240;
        let key = (id.to_string(), k);
        let open = self.x.sent_open.contains(&key);
        let group = SharedString::from(format!("cmq-{id}-{k}"));
        let text = if self.has_hits(ix, k) {
            self.marked(ix, k, shown, cx)
        } else {
            shown.into_any_element()
        };
        let go_text = quote.clone();
        let jump = move |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(src) = quote_source(&this.thread.items, ix, &go_text) {
                this.show_quote_source(src, cx);
            }
        };
        let jump2 = jump.clone();
        div()
            .group(group.clone())
            .max_w_full()
            .flex()
            .flex_row_reverse()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(SharedString::from(format!("cmq-t-{id}-{k}")))
                    .role(Role::Button)
                    .aria_label(if long {
                        if open {
                            t!("Show less of the quote")
                        } else {
                            t!("Show all of the quote")
                        }
                    } else {
                        "Quote"
                    })
                    .when(long, |d| d.aria_expanded(open))
                    .min_w_0()
                    .py(cpx(4.))
                    .px(cpx(10.))
                    .flex()
                    .items_start()
                    .gap(cpx(7.))
                    .rounded(crate::tokens::r3())
                    .border_1()
                    .border_color(theme.border)
                    .text_size(cpx(13.))
                    .line_height(relative(1.45))
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme.foreground))
                    .child(div().flex_none().mt(cpx(3.)).child(icon(
                        Icon::Quote,
                        11.,
                        theme.muted_foreground.opacity(0.8),
                    )))
                    .child(
                        div()
                            .id(SharedString::from(format!("cmq-x-{id}-{k}")))
                            .min_w_0()
                            .when(code.is_some(), |d| {
                                d.font_family(crate::terminal::mono(cx)).text_size(cpx(12.))
                            })
                            .map(|d| {
                                if open {
                                    d.max_h(cpx(320.)).overflow_y_scroll()
                                } else {
                                    d.overflow_hidden().line_clamp(QUOTE_LINES)
                                }
                            })
                            .child(text),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if long {
                            if !this.x.sent_open.remove(&key) {
                                this.x.sent_open.insert(key.clone());
                            }
                            this.list.remeasure_items(ix..ix + 1);
                            cx.notify();
                        } else {
                            jump(this, cx);
                        }
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("cmq-go-{id}-{k}")))
                    .a11y_button(t!("Show in chat"))
                    .flex_none()
                    .text_size(cpx(12.))
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover(group, |d| d.opacity(1.))
                    .hover(|d| d.text_color(theme.foreground).underline())
                    .tooltip(|window, cx| {
                        crate::tooltip::tip(t!("Scroll to where this came from")).build(window, cx)
                    })
                    .child(t!("Show in chat"))
                    .on_click(cx.listener(move |this, _, _, cx| jump2(this, cx))),
            )
            .into_any_element()
    }

    /// Scrolls to the message a quote came from and marks it for a moment.
    fn show_quote_source(&mut self, src: usize, cx: &mut Context<Self>) {
        self.x.unstuck = true;
        self.list.pause_following_tail();
        self.list.scroll_to_reveal_item(src);
        self.x.quote_hit = Some((src, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIT).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .x
                    .quote_hit
                    .is_some_and(|(i, at)| i == src && at.elapsed() >= HIT)
                {
                    this.x.quote_hit = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The row a quote came from, marked (`quote-hit`): a soft wash that fades.
    pub(super) fn quote_flash(&self, ix: usize, row: AnyElement, cx: &App) -> AnyElement {
        let Some((_, at)) = self
            .x
            .quote_hit
            .filter(|(i, at)| *i == ix && at.elapsed() < HIT)
        else {
            return row;
        };
        let tint = cx.theme().ring;
        crate::motion::animate(
            div().rounded(crate::tokens::r3()).child(row),
            SharedString::from(format!("qhit-{ix}-{:?}", at)),
            HIT.as_millis() as u64,
            |t| t,
            move |d, t| {
                // Held for the first third, then gone.
                let k = if t < 0.35 { 1. } else { 1. - (t - 0.35) / 0.65 };
                d.bg(tint.opacity(0.16 * k))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn a_quote_finds_where_it_came_from() {
        let items = vec![
            ChatItem::Assistant {
                id: "a".into(),
                text: "Found it: **every order** loads its items".into(),
                at: None,
            },
            ChatItem::User {
                id: "u".into(),
                text: "> every order loads\n\nwhy?".into(),
                images: 0,
                thumbs: None,
                at: None,
            },
        ];
        assert_eq!(quote_source(&items, 1, "every order loads"), Some(0));
        assert_eq!(quote_source(&items, 1, "nothing like it"), None);
        assert_eq!(quote_snippet("```ts\n  let  x = 1\n```", 60), "let x = 1");
    }

    #[test]
    fn a_fenced_quote_is_code() {
        assert_eq!(
            quoted_code("```rs\nfn a() {}\n```"),
            Some(("fn a() {}".into(), "rs".into()))
        );
        assert_eq!(quoted_code("plain"), None);
    }
}
