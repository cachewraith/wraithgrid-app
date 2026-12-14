//! What screen readers see (AccessKit through GPUI): an element only shows up with an id and a
//! role, so clickable ones say what they are and what they do here, like Electron's
//! `aria-label`s.

use gpui_kit::*;

pub trait A11y: StatefulInteractiveElement + Sized {
    /// A button, named `label` (the text it shows, or what an icon-only one does).
    fn a11y_button(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Button).aria_label(label)
    }

    /// A button that is on or off (a chip, a toggle).
    fn a11y_toggle(self, label: impl Into<SharedString>, on: bool) -> Self {
        self.role(Role::Button)
            .aria_label(label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
    }

    /// A dialog, named by its title.
    fn a11y_dialog(self, title: impl Into<SharedString>) -> Self {
        self.role(Role::Dialog).aria_label(title)
    }

    /// A Tab stop (#231): Tab and Shift+Tab reach it, Enter and Space click it, and the
    /// keyboard alone shows the 2px `--acct` ring (`:focus-visible`). A click leaves the
    /// keyboard where it was, so a terminal keeps its keys.
    fn tab_ring(self, ring: Hsla) -> Self {
        self.tab_index(0)
            .focus_visible(move |s| s.shadow(ring_shadow(ring)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

/// The focus ring, inside the element's own shape (`box-shadow: inset 0 0 0 2px var(--acct)`,
/// sidebar.css). Also for bar buttons, whose 2.16 ring is an outline outside: GPUI paints an
/// outer shadow under the whole element, which fills a transparent button instead.
pub fn ring_shadow(ring: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: ring,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    }]
}

impl<T: StatefulInteractiveElement> A11y for T {}
