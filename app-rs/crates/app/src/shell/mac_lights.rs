//! The macOS window buttons (#217). AppKit's traffic lights didn't show in the GPUI window on a
//! MacBook, so by default we draw macOS's three dots where they go (12px, 8px apart, the system
//! colours, symbols on hover, grey while the window is in the background) and hide AppKit's;
//! `WRAITHGRID_MAC_LIGHTS=native` keeps AppKit's instead (`core::window_buttons`). They sit
//! above everything, as AppKit's do, so a dialog's scrim never covers them.

use gpui_kit::*;
use wraithgrid_core::platform::Chrome;
use wraithgrid_core::window_buttons::{self as wb, GreenAction};
use wraithgrid_i18n::t;

use super::{sidebar, Shell};
use crate::a11y::A11y as _;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dot {
    Close,
    Minimize,
    Green,
}

/// A dot's fill, edge and symbol colour (macOS's own).
fn colours(dot: Dot) -> (u32, u32, u32) {
    match dot {
        Dot::Close => (0xff5f57, 0xe0443e, 0x4d0000),
        Dot::Minimize => (0xfebc2e, 0xdea123, 0x985712),
        Dot::Green => (0x28c840, 0x1aab29, 0x0b650d),
    }
}

impl Shell {
    /// The dots at the window's top-left, centred in a title strip `strip_h` high; also keeps
    /// AppKit's own buttons hidden or shown to match. None off macOS, in full screen and with
    /// AppKit's lights.
    pub(super) fn mac_lights_layer(
        &self,
        strip_h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.chrome != Chrome::Mac {
            return None;
        }
        let buttons = self.window_buttons(window);
        #[cfg(target_os = "macos")]
        {
            // Logged before we touch them: AppKit's own state.
            log_native_once(window);
            crate::mac_window::sync_native_buttons(window, buttons.hide_native);
        }
        if !buttons.mac_dots {
            return None;
        }
        let dark = sidebar::pal(cx).side.l < 0.5;
        let lit = wb::dots_lit(window.is_window_active(), false);
        let alt = window.modifiers().alt;
        let group = SharedString::from("mac-lights");
        let dot = |d: Dot, cx: &mut Context<Self>| {
            let (fill, edge, ink) = colours(d);
            let (off_fill, off_edge) = if dark {
                (0x48484b, 0x5c5c60)
            } else {
                (0xd6d6d6, 0xc2c2c2)
            };
            let (id, label, icon) = match d {
                Dot::Close => ("mac-close", t!("Close window"), "MacClose"),
                Dot::Minimize => ("mac-minimize", t!("Minimize"), "MacMinimize"),
                Dot::Green if alt => ("mac-green", t!("Zoom"), "MacZoom"),
                Dot::Green => ("mac-green", t!("Enter full screen"), "MacFullScreen"),
            };
            let symbol = crate::icons::named(icon, px(wb::MAC_DOT), rgb(ink).into())
                .map(|s| s.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)));
            div()
                .id(id)
                .a11y_button(label)
                .size(px(wb::MAC_DOT))
                .flex_none()
                .rounded_full()
                .border(px(0.5))
                .bg(rgb(if lit { fill } else { off_fill }))
                .border_color(rgb(if lit { edge } else { off_edge }))
                .group_hover(group.clone(), move |s| {
                    s.bg(rgb(fill)).border_color(rgb(edge))
                })
                .children(symbol)
                .on_click(
                    cx.listener(move |this, e: &ClickEvent, window, cx| match d {
                        Dot::Close => this.request_close(window, cx),
                        Dot::Minimize => window.minimize_window(),
                        Dot::Green => match wb::green_action(e.modifiers().alt) {
                            GreenAction::FullScreen => window.toggle_fullscreen(),
                            GreenAction::Zoom => window.zoom_window(),
                        },
                    }),
                )
        };
        let lights = div()
            .id("mac-lights")
            .group(group.clone())
            // The strip under it doesn't see these clicks; between the dots this moves the
            // window and answers a double-click as the strip does.
            .occlude()
            .h(px(strip_h))
            .flex()
            .items_center()
            .gap(px(wb::MAC_DOT_SPACING))
            .on_mouse_down(MouseButton::Left, move |e, window, _| {
                let at = e.position;
                if wb::mac_dot_at(f32::from(at.x), f32::from(at.y), strip_h).is_some() {
                    return;
                }
                if e.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            // ⌥ turns the green dot's arrows into a +.
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .child(dot(Dot::Close, cx))
            .child(dot(Dot::Minimize, cx))
            .child(dot(Dot::Green, cx));
        Some(
            deferred(
                anchored()
                    .position(point(px(wb::MAC_DOT_LEFT), px(0.)))
                    .child(lights),
            )
            // Above dialogs, menus and toasts, as AppKit's buttons are.
            .with_priority(20)
            .into_any_element(),
        )
    }
}

/// With `WRAITHGRID_MAC_LIGHTS` set, what AppKit says about its buttons, once per window.
#[cfg(target_os = "macos")]
fn log_native_once(window: &Window) {
    use std::cell::RefCell;
    use std::collections::HashSet;
    thread_local! {
        static LOGGED: RefCell<HashSet<WindowId>> = RefCell::new(HashSet::new());
    }
    if std::env::var_os(wb::MAC_LIGHTS_ENV).is_none() {
        return;
    }
    let id = window.window_handle().window_id();
    if LOGGED.with(|l| l.borrow_mut().insert(id)) {
        eprintln!(
            "[wraithgrid] macOS window buttons: {}",
            crate::mac_window::describe_native_buttons(window)
        );
    }
}
