//! Saved prompts and commands in a chat (#279): in the `/` menu, in a small menu by the message
//! box, and "Save as prompt" on a sent message. They come from the settings (`sync`), so a chat
//! has the same ones whatever its account or CLI. The window fills in and sends or types the
//! one picked (`shell/saved.rs`).

use crate::tokens::cpx;
use std::sync::RwLock;
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::slash::{saved_item, split_mentions, SlashItem};
use wraithgrid_core::saved::{SavedItem, SavedKind};

use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;

static SAVED: RwLock<Vec<SavedItem>> = RwLock::new(Vec::new());

/// Takes the saved items from the config.
pub fn sync(items: &[SavedItem]) {
    if let Ok(mut s) = SAVED.write() {
        if *s != items {
            *s = items.to_vec();
        }
    }
}

/// What a chat asks of the window.
#[derive(Clone, Debug)]
pub enum SavedAsk {
    /// Use the item with this id.
    Run(String),
    /// Save this text as a prompt, once it has a name.
    New(String),
    Manage,
}

/// A saved item's kind, as said beside its name.
pub fn kind_label(kind: SavedKind) -> &'static str {
    match kind {
        SavedKind::Prompt => t!("saved prompt"),
        SavedKind::Command => t!("saved command"),
    }
}

pub fn kind_icon(kind: SavedKind) -> &'static str {
    match kind {
        SavedKind::Prompt => "Chat",
        SavedKind::Command => "Terminal",
    }
}

impl ChatView {
    /// The saved items for this chat's project.
    fn saved_here(&self) -> Vec<SavedItem> {
        SAVED
            .read()
            .map(|s| {
                s.iter()
                    .filter(|i| i.is_for(&self.setup.workspace))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn saved_slash(&self) -> Vec<SlashItem> {
        self.saved_here()
            .iter()
            .map(|i| saved_item(&i.id, &i.name, i.first_line(), kind_label(i.kind)))
            .collect()
    }

    /// Picked in the `/` menu: the word typed goes, what follows it stays.
    pub(super) fn pick_saved(
        &mut self,
        id: String,
        rest: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_box(rest.trim_start().to_string(), None, window, cx);
        cx.emit(ChatViewEvent::Saved(SavedAsk::Run(id)));
        cx.notify();
    }

    /// `{{file}}`: the last file attached, else the last one named with `@` in the box.
    pub fn file_at_hand(&self, cx: &App) -> Option<String> {
        self.x.files.last().cloned().or_else(|| {
            split_mentions(&self.composer.read(cx).value())
                .into_iter()
                .rfind(|p| p.mention)
                .map(|p| p.text.trim_start_matches('@').to_string())
        })
    }

    /// `{{selection}}`: the text selected in the transcript.
    pub fn selected_text(&self) -> Option<String> {
        self.x.reply_at.as_ref().map(|(_, t)| t.clone())
    }

    /// Sends what is in the box when it is `text` alone (a saved prompt set to send at once):
    /// a draft it was added to, or with quotes, images or files of its own, is left for the
    /// user. A file `text` names (`{{file}}`) goes along.
    pub fn send_if_only(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let alone = self.composer.read(cx).value().trim() == text.trim()
            && self.images.is_empty()
            && !self.attaching()
            && self.x.quotes.is_empty()
            && self.x.notes.is_empty()
            && self.x.files.iter().all(|f| text.contains(f.as_str()));
        if alone {
            self.send(window, cx);
        }
    }

    /// The button by the message box, and its menu while open.
    pub(super) fn saved_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let on = self.saved_menu;
        let fa = crate::theme::faint(cx);
        let list = on.then(|| self.saved_menu_list(cx));
        super::extras::box_btn(
            SharedString::from(format!("saved-{}", self.pane_id)),
            t!("Saved prompts and commands"),
            true,
            cx,
        )
        .relative()
        .aria_expanded(on)
        .when(on, |d| d.bg(theme.selection))
        .tooltip(|window, cx| {
            crate::tooltip::tip(t!("Saved prompts and commands")).build(window, cx)
        })
        .child(super::ic::ic(
            "Bookmark",
            14.,
            if on { theme.foreground } else { fa },
        ))
        .on_click(cx.listener(|this, _, _, cx| {
            let was = this.saved_menu;
            this.close_popovers(cx);
            this.saved_menu = !was;
            cx.notify();
        }))
        .when(on, |d| d.child(self.geo.measure(super::place::Part::Chip)))
        .children(list)
        .into_any_element()
    }

    fn saved_menu_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let fa = crate::theme::faint(cx);
        let items = self.saved_here();
        let typed = self.composer.read(cx).value().trim().to_string();
        let at = self.chip_place(34. * (items.len() + 2) as f32 + 24., 420.);
        let row = |id: String, icon: &'static str, label: String, line: String| {
            div()
                .id(SharedString::from(id))
                .a11y_button(label.clone())
                .flex_none()
                .h(cpx(34.))
                .px(cpx(10.))
                .flex()
                .items_center()
                .gap(cpx(8.))
                .rounded(crate::tokens::r3())
                .text_size(cpx(13.))
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.selection,
                    crate::tokens::r3(),
                ))
                .child(super::ic::ic(icon, 14., fa))
                .child(
                    div()
                        .flex_none()
                        .when(!line.is_empty(), |d| d.max_w(cpx(180.)))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(cpx(12.))
                        .text_color(fa)
                        .child(line),
                )
        };
        let ask = |ask: SavedAsk| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.close_popovers(cx);
                cx.emit(ChatViewEvent::Saved(ask.clone()));
            })
        };
        let (new_label, new_text) = if typed.is_empty() {
            (t!("New prompt…"), String::new())
        } else {
            (t!("Save this message as a prompt…"), typed)
        };
        let rows: Vec<AnyElement> = items
            .iter()
            .map(|i| {
                row(
                    format!("saved-pick-{}", i.id),
                    kind_icon(i.kind),
                    i.name.clone(),
                    i.first_line().to_string(),
                )
                .on_click(ask(SavedAsk::Run(i.id.clone())))
                .into_any_element()
            })
            .collect();
        let list = super::pickers::pop_frame("saved-pop", 340., cx)
            .role(Role::Menu)
            .aria_label(t!("Saved prompts and commands"))
            .max_h(px(at.0.max_h))
            .when(!rows.is_empty(), |d| {
                d.children(rows).child(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .my(cpx(5.))
                        .mx(cpx(10.))
                        .bg(theme.border),
                )
            })
            .child(
                row("saved-new".into(), "Plus", new_label.into(), String::new())
                    .on_click(ask(SavedAsk::New(new_text))),
            )
            .child(
                row(
                    "saved-manage".into(),
                    "List",
                    t!("Manage…").into(),
                    String::new(),
                )
                .on_click(ask(SavedAsk::Manage)),
            );
        super::pickers::pop_at(list, true, at)
    }

    /// "Save as prompt" beside a sent message, shown with its Rewind on hover.
    pub(super) fn save_prompt_button(
        &self,
        id: &str,
        text: &str,
        group: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let hover = theme.secondary;
        let text = text.to_string();
        div()
            .id(SharedString::from(format!("save-prompt-{id}")))
            .a11y_button(t!("Save as prompt"))
            .flex_none()
            .size(cpx(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r2())
            .cursor_pointer()
            .opacity(0.)
            .group_hover(group, |s| s.opacity(1.))
            .child(crate::motion::glow(None, hover, crate::tokens::r2()))
            .tooltip(|window, cx| crate::tooltip::tip(t!("Save as prompt")).build(window, cx))
            .child(super::ic::ic("Bookmark", 14., crate::theme::faint(cx)))
            .on_click(cx.listener(move |_, _, _, cx| {
                // What looks like a placeholder in a message was sent as written.
                let text = wraithgrid_core::saved::escape(&text);
                cx.emit(ChatViewEvent::Saved(SavedAsk::New(text)));
            }))
            .into_any_element()
    }

    /// Debug builds: the box's Saved menu open, for screenshots.
    pub(super) fn debug_saved_menu(&mut self) {
        self.saved_menu = true;
    }
}
