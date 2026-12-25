//! The chat goes on in another window (#280), or in the one that opened from the tray: a box
//! listens to the window it was made in, so the boxes are made again with what was typed. The
//! CLI, the conversation and what is unsent stay as they are.

use gpui_kit::component::input::TextareaState;
use gpui_kit::*;
use wraithgrid_i18n::t;

use super::{cards, ChatView};

impl ChatView {
    /// The message box, as a chat opens with it.
    pub(super) fn new_box(window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("Starting…"))
                .submit_on_enter(true)
                .auto_grow(1, 10)
        })
    }

    pub fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.composer.read(cx).value().to_string();
        let caret = self.composer.read(cx).selected_range().end;
        self.composer = Self::new_box(window, cx);
        // The new box has yet to be told what it says.
        self.x.placeholder.clear();
        if !typed.is_empty() {
            self.set_box(typed, Some(caret), window, cx);
        }
        self._subscription = Self::composer_events(&self.composer.clone(), window, cx);
        // What was open over the chat belonged to the window it left.
        self.menu = None;
        self.picker = None;
        self.account_picker = None;
        self.saved_menu = false;
        self.x.close_later();
        self.voice_cancel(cx);
        self.drop_find(cx);
        cards::attach_window(self, window, cx);
        if let Some((side, _)) = self.side.take() {
            side.update(cx, |s, cx| s.attach_window(window, cx));
            let sub = Self::side_events(&side, window, cx);
            self.side = Some((side, sub));
        }
        cx.notify();
    }
}
