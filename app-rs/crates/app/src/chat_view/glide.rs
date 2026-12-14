//! Smooth wheel scrolling for the transcript, as the web view gave it: a mouse wheel notch
//! glides over a few frames instead of jumping 60px at once. A touchpad's pixel deltas are
//! already smooth and pass through to the list untouched. The keys a browser scrolls with
//! (#235) glide the same way.

use std::cell::Cell;
use std::rc::Rc;

use super::ChatView;
use gpui_kit::*;

/// Pixels per wheel line, as the list counts them.
const LINE: f32 = 20.;
/// How much of what is left each frame takes (about 150ms to settle at 60fps).
const EASE: f32 = 0.26;
/// An arrow key's step, as a browser scrolls.
const ARROW: f32 = 40.;
/// A page key's step: this much of the view, so a line of the last page stays in sight.
const PAGE: f32 = 0.875;

/// What is left to scroll (positive: down), shared with the wheel listener.
#[derive(Clone, Default)]
pub(super) struct Glide(Rc<Cell<f32>>);

impl Glide {
    /// Drops what is left of a wheel glide (a smooth jump takes over).
    pub(super) fn stop(&self) {
        self.0.set(0.);
    }
}

/// A key that scrolls the chat (`ChatView.tsx` scroll keys): by a line, a page, or to an end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ScrollKey {
    /// Pixels (lines) or views (pages); negative goes up.
    Lines(f32),
    Pages(f32),
    Top,
    End,
}

impl ScrollKey {
    /// Whether it goes up, which stops following the end.
    pub(super) fn up(self) -> bool {
        matches!(self, ScrollKey::Top)
            || matches!(self, ScrollKey::Lines(n) | ScrollKey::Pages(n) if n < 0.)
    }
}

/// The scroll key `key` is (GPUI's names), with Shift held or not; None for any other key.
/// Shift+Space goes up a page, Space down one.
pub(super) fn scroll_key(key: &str, shift: bool) -> Option<ScrollKey> {
    Some(match key {
        "up" => ScrollKey::Lines(-1.),
        "down" => ScrollKey::Lines(1.),
        "pageup" => ScrollKey::Pages(-1.),
        "pagedown" => ScrollKey::Pages(1.),
        "space" => ScrollKey::Pages(if shift { -1. } else { 1. }),
        "home" => ScrollKey::Top,
        "end" => ScrollKey::End,
        _ => return None,
    })
}

/// How far (px, negative up) a line or page key scrolls a view `view_h` tall.
pub(super) fn scroll_px(k: ScrollKey, view_h: f32) -> f32 {
    match k {
        ScrollKey::Lines(n) => n * ARROW,
        ScrollKey::Pages(n) => n * (view_h * PAGE).max(ARROW),
        ScrollKey::Top | ScrollKey::End => 0.,
    }
}

impl ChatView {
    /// An invisible layer over the thread that takes wheel notches before the list does
    /// (capture phase) when nothing over the thread is in the way (popovers occlude it).
    pub(super) fn glide_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let glide = self.glide.clone();
        let view = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let glide = glide.clone();
                let view = view.clone();
                window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture
                        || e.delta.precise()
                        || e.source != ScrollSource::Pointer
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let dy = e.delta.pixel_delta(px(LINE)).y;
                    // Wheel up (positive) scrolls toward the top.
                    glide.0.set(glide.0.get() - f32::from(dy));
                    cx.stop_propagation();
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |this, cx| {
                            this.cancel_jump();
                            cx.notify()
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    /// One frame of a glide: part of what is left, then the next frame. Reaching the end
    /// follows the answer again, as the list's own scrolling does.
    pub(super) fn glide_step(&mut self, window: &mut Window) {
        let left = self.glide.0.get();
        if left == 0. {
            return;
        }
        let step = if left.abs() < 1. { left } else { left * EASE };
        self.glide.0.set(left - step);
        self.list.scroll_by(px(step));
        if step < 0. {
            self.x.unstuck = true;
        } else if self.glide.0.get() == 0. && self.at_end() {
            self.follow_end();
        }
        window.request_animation_frame();
    }

    /// The last entry's bottom is in view. (`is_scrolled_to_end` says nothing while rows
    /// out of sight were never measured, which in a long chat is almost always.)
    fn at_end(&self) -> bool {
        let last = self.list.item_count().saturating_sub(1);
        let view = self.list.viewport_bounds();
        self.list
            .bounds_for_item(last)
            .is_some_and(|b| b.bottom() <= view.bottom() + px(1.))
    }

    /// PageUp/PageDown, Home/End, the arrows and (Shift+)Space on the transcript scroll it
    /// (#235); going up stops following the end, End jumps back to it.
    pub(super) fn thread_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let Some(k) = scroll_key(&e.keystroke.key, m.shift) else {
            return;
        };
        if k.up() {
            self.x.unstuck = true;
            self.list.pause_following_tail();
        }
        match k {
            ScrollKey::Top => {
                self.glide.stop();
                self.cancel_jump();
                self.list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
            }
            ScrollKey::End => self.start_jump(),
            _ => {
                self.cancel_jump();
                let view_h = f32::from(self.list.viewport_bounds().size.height);
                self.glide.0.set(self.glide.0.get() + scroll_px(k, view_h));
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_browser_scroll_keys() {
        assert_eq!(scroll_key("pageup", false), Some(ScrollKey::Pages(-1.)));
        assert_eq!(scroll_key("pagedown", false), Some(ScrollKey::Pages(1.)));
        assert_eq!(scroll_key("space", true), Some(ScrollKey::Pages(-1.)));
        assert_eq!(scroll_key("space", false), Some(ScrollKey::Pages(1.)));
        assert_eq!(scroll_key("home", false), Some(ScrollKey::Top));
        assert_eq!(scroll_key("end", false), Some(ScrollKey::End));
        assert_eq!(scroll_key("up", false), Some(ScrollKey::Lines(-1.)));
        assert_eq!(scroll_key("a", false), None);
        assert_eq!(scroll_key("enter", false), None);
    }

    #[test]
    fn going_up_stops_following() {
        assert!(ScrollKey::Top.up() && ScrollKey::Lines(-1.).up() && ScrollKey::Pages(-1.).up());
        assert!(!ScrollKey::End.up() && !ScrollKey::Lines(1.).up() && !ScrollKey::Pages(1.).up());
    }

    #[test]
    fn a_page_is_most_of_the_view() {
        assert_eq!(scroll_px(ScrollKey::Pages(-1.), 800.), -700.);
        assert_eq!(scroll_px(ScrollKey::Lines(1.), 800.), 40.);
        // A tiny view still moves a line.
        assert_eq!(scroll_px(ScrollKey::Pages(1.), 10.), 40.);
        assert_eq!(scroll_px(ScrollKey::End, 800.), 0.);
    }
}
