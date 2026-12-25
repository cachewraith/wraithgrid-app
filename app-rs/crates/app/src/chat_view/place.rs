//! Where the pop-ups anchored to the message box open (#260): the `/` / `@` menu, the stash list
//! and the chips' lists. On a new chat's first screen the box sits high in the pane, so a list
//! opened upwards ran past the pane's top; now each one opens under the box when there is more
//! room there, and is cut to the room on its side otherwise (`wraithgrid_chat::composer::
//! place_popup`). The pane, the box and the open chip are measured as they are drawn; a change
//! while a pop-up is open draws again.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::composer::{place_popup, PopupPlace};

use super::ChatView;

/// The gap between the box (or a chip) and a list.
pub(super) const GAP: f32 = 6.;
/// What a list keeps clear of the pane's edges.
const MARGIN: f32 = 8.;
/// The box's own space over its ring (`pt_2` on its outer row): the `/` menu's bottom sits there.
pub(super) const BOX_TOP_PAD: f32 = 8.;

/// The rectangles a placement needs, as last drawn (window coordinates).
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Rects {
    pub pane: Bounds<Pixels>,
    pub boxed: Bounds<Pixels>,
    pub chip: Bounds<Pixels>,
    /// The box's text row: the voice recorder lies from its top to the box's bottom.
    pub text: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
pub(super) enum Part {
    Pane,
    Box,
    Chip,
    Text,
}

/// Shared with the canvases that measure; `watch` is set while a pop-up is open.
#[derive(Clone, Default)]
pub(super) struct Geo {
    rects: Rc<Cell<Rects>>,
    pub watch: Rc<Cell<bool>>,
}

impl Geo {
    pub fn get(&self) -> Rects {
        self.rects.get()
    }

    /// An invisible layer over `part` that records its bounds once laid out; while a pop-up is
    /// open, a change draws the window again so the list follows.
    pub fn measure(&self, part: Part) -> impl IntoElement {
        let (rects, watch) = (self.rects.clone(), self.watch.clone());
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let mut r = rects.get();
                let slot = match part {
                    Part::Pane => &mut r.pane,
                    Part::Box => &mut r.boxed,
                    Part::Chip => &mut r.chip,
                    Part::Text => &mut r.text,
                };
                if *slot != bounds {
                    *slot = bounds;
                    rects.set(r);
                    if watch.get() {
                        window.refresh();
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

/// Room over the edge at `top` and under the box, inside the pane, less the gap and margin.
pub(super) fn room(r: &Rects, top: f32) -> (f32, f32) {
    if r.pane.size.height <= px(0.) || r.boxed.size.height <= px(0.) {
        return (0., 0.);
    }
    let above = top - f32::from(r.pane.top()) - GAP - MARGIN;
    let below = f32::from(r.pane.bottom()) - f32::from(r.boxed.bottom()) - GAP - MARGIN;
    (above, below)
}

/// A list's sizes are CSS px; the room for it is measured on the window.
fn scaled(want: f32, most: f32) -> (f32, f32) {
    let zoom = crate::tokens::zoom();
    (want * zoom, most * zoom)
}

impl ChatView {
    /// The `/` / `@` menu's place: over or under the whole box.
    pub(super) fn menu_place(&self, want: f32, most: f32) -> PopupPlace {
        let r = self.geo.get();
        let (want, most) = scaled(want, most);
        let (above, below) = room(&r, f32::from(r.boxed.top()) - BOX_TOP_PAD + GAP);
        place_popup(above, below, want, most)
    }

    /// A chip's list's place: over the chip or under the box. Also how far under the chip's top
    /// a dropped list starts.
    pub(super) fn chip_place(&self, want: f32, most: f32) -> (PopupPlace, f32) {
        let r = self.geo.get();
        let (want, most) = scaled(want, most);
        // Not measured yet (the chip opened this frame): the old upward way.
        if r.chip.size.height <= px(0.) {
            return (place_popup(0., 0., want, most), 0.);
        }
        let (above, below) = room(&r, f32::from(r.chip.top()));
        let dy = f32::from(r.boxed.bottom()) - f32::from(r.chip.top()) + GAP;
        (place_popup(above, below, want, most), dy)
    }
}

impl ChatView {
    /// A pop-up over the whole box (`/` menu, the set-aside list): its bottom over the box's
    /// top, or its top under the box's bottom. Drawn after the rest of the chat, so the first
    /// screen's rows under the box never cover it and the pane never clips it.
    pub(super) fn box_popup(
        &self,
        list: impl IntoElement,
        place: PopupPlace,
        wide: bool,
    ) -> AnyElement {
        let r = self.geo.get();
        let pop = div()
            .absolute()
            .left_0()
            .when(wide, |d| d.right_0())
            .px_2()
            .child(deferred(list).with_priority(2));
        if place.below {
            pop.top(px(BOX_TOP_PAD + f32::from(r.boxed.size.height) + GAP))
                .into_any_element()
        } else {
            pop.bottom(relative(1.)).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn b(y: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(y)), size(px(400.), px(h)))
    }

    #[test]
    fn room_is_measured_inside_the_pane() {
        let r = Rects {
            pane: b(40., 600.),
            boxed: b(160., 100.),
            chip: b(220., 28.),
            text: b(170., 30.),
        };
        // Over the box's top: 160 − 40 − 6 − 8; under it: 640 − 260 − 6 − 8.
        assert_eq!(room(&r, 160.), (106., 366.));
        assert_eq!(room(&Rects::default(), 0.), (0., 0.));
    }
}
