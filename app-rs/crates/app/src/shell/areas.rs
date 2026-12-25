//! F6 / Shift+F6 (#231, `lib/focus-cycle.ts`): the keyboard moves between the window's areas
//! (sidebar → focused pane → Changes → the chat's terminal drawer), skipping hidden ones. The
//! order is `wraithgrid_core::focus_cycle`; this finds the areas and focuses one. The side
//! chat (`side` in 2.16) isn't an area here yet: its box is inside the chat view.

use gpui_kit::*;
use wraithgrid_core::config::drawer_pane_id;
use wraithgrid_core::focus_cycle::{next_area, FocusArea};

use super::Shell;

/// Focus handles of areas that have no view of their own.
#[derive(Default)]
pub(super) struct Areas {
    /// The Changes panel's frame (`aside.dp`).
    pub changes: Option<FocusHandle>,
}

impl Shell {
    pub(super) fn changes_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.areas
            .changes
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The focused pane's drawer terminal, when its drawer is open.
    fn open_drawer(&self, cx: &App) -> Option<FocusHandle> {
        let chat = self.focused_chat()?;
        chat.drawer.as_ref().filter(|d| d.open)?;
        let view = self.terminals.get(&drawer_pane_id(&chat.id))?;
        Some(view.focus_handle(cx))
    }

    /// The focused pane's own view (terminal or chat), as `focus_pane_view` gives it the keys.
    fn pane_handle(&self, cx: &App) -> Option<FocusHandle> {
        if self.side_view() != "grid" {
            return None;
        }
        let id = self.focused.as_ref()?;
        if let Some(v) = self.terminals.get(id) {
            return Some(v.focus_handle(cx));
        }
        self.chats.get(id).map(|c| c.read(cx).composer_focus(cx))
    }

    /// The area holding the keyboard: the drawer sits inside a pane, so it comes first.
    fn area_of_focus(&self, window: &Window, cx: &App) -> Option<FocusArea> {
        if self.drawer_has_focus(window, cx) {
            return Some(FocusArea::Drawer);
        }
        let within =
            |h: &Option<FocusHandle>| h.as_ref().is_some_and(|h| h.contains_focused(window, cx));
        if within(&self.areas.changes) {
            return Some(FocusArea::Changes);
        }
        if within(&self.sidebar_area()) {
            return Some(FocusArea::Sidebar);
        }
        let in_pane = self
            .terminals
            .values()
            .iter()
            .any(|v| v.focus_handle(cx).contains_focused(window, cx))
            || self
                .chats
                .values()
                .iter()
                .any(|v| v.focus_handle(cx).contains_focused(window, cx));
        in_pane.then_some(FocusArea::Pane)
    }

    /// F6 (`forward`) or Shift+F6: the next or previous area shown takes the keyboard.
    pub(super) fn cycle_focus(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = self
            .panel_place(window)
            .is_some()
            .then(|| self.areas.changes.clone())
            .flatten();
        let pane = self.pane_handle(cx);
        let drawer = self.open_drawer(cx);
        let mut shown = vec![FocusArea::Sidebar];
        shown.extend(pane.is_some().then_some(FocusArea::Pane));
        shown.extend(changes.is_some().then_some(FocusArea::Changes));
        shown.extend(drawer.is_some().then_some(FocusArea::Drawer));
        let current = self.area_of_focus(window, cx);
        match next_area(&shown, current, forward) {
            Some(FocusArea::Sidebar) => self.focus_sidebar(window, cx),
            Some(FocusArea::Pane) => {
                if let Some(id) = self.focused.clone() {
                    self.focus_pane_view(&id, window, cx);
                }
            }
            Some(FocusArea::Changes) => {
                if let Some(h) = changes {
                    // Its first Tab stop, else the panel itself.
                    window.focus(&h, cx);
                    window.focus_next(cx);
                    if !h.contains_focused(window, cx) {
                        window.focus(&h, cx);
                    }
                }
            }
            Some(FocusArea::Drawer) => {
                if let Some(h) = drawer {
                    window.focus(&h, cx);
                }
            }
            Some(FocusArea::Side) | None => {}
        }
        cx.notify();
    }
}
