//! Sent messages with Markdown in them (#271), drawn as the answers are, in the chat and the
//! side chat. What counts as Markdown is the chat crate's `sent` module; a message without
//! any is still drawn as plain text by its row.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use wraithgrid_chat::sent::{sent_markdown, Sent, COMMAND_TINT, MENTION_TINT};

/// A message's text and its Markdown (None: it has none).
type Known = (String, Option<Rc<Sent>>);

/// Each message's Markdown by its id: rows are drawn every frame, their text is parsed once.
#[derive(Default)]
pub(super) struct SentCache(RefCell<HashMap<String, Known>>);

impl SentCache {
    /// `body`: the message without its reply quotes.
    pub(super) fn get(&self, id: &str, body: &str) -> Option<Rc<Sent>> {
        let mut known = self.0.borrow_mut();
        if let Some((_, sent)) = known.get(id).filter(|(text, _)| text == body) {
            return sent.clone();
        }
        let sent = sent_markdown(body).map(Rc::new);
        known.insert(id.to_string(), (body.to_string(), sent.clone()));
        sent
    }
}

/// The Markdown with the theme's tints on its chips.
pub(super) fn tinted(sent: &Sent, cx: &App) -> String {
    let theme = cx.theme();
    let hex = |c: Hsla| format!("#{:08x}", u32::from(Rgba::from(c.opacity(0.15))));
    sent.markdown
        .replace(MENTION_TINT, &hex(theme.info))
        .replace(COMMAND_TINT, &hex(theme.primary))
}

/// `text` (the Markdown `state` shows) in a bubble. `group`: the row, whose hover shows Copy
/// on its code blocks; `width`: the view's width as last laid out, which their heads span.
pub(super) fn sent_view(
    state: &Entity<TextViewState>,
    text: &str,
    group: SharedString,
    width: Rc<Cell<f32>>,
    cx: &App,
) -> AnyElement {
    let w = width.get();
    div()
        .relative()
        .min_w_0()
        .child(
            super::ic::md_chips(TextView::new(state), text, cx)
                .selectable(true)
                .code_block_actions(move |block, _, cx| {
                    super::transcript::code_copy(
                        block.code(),
                        block.lang(),
                        Some(group.clone()),
                        w,
                        cx,
                    )
                }),
        )
        .child(super::transcript::measure_width(width))
        .into_any_element()
}
