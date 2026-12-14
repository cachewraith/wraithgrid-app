//! `position: sticky`, which GPUI lacks (About's version list, `.ab-vl { position: sticky;
//! top: 56px }`): the child is laid out at the top of its box; once the scroll area has carried
//! that point above `top` below the visible edge, it is drawn lower so it stays there, never
//! past its box's bottom. The shift happens at prepaint, so it follows the scroll in the same
//! frame, and clicks land where it is drawn.

use gpui_kit::*;

/// `child` held `top` below the top of the scroll area it is in. Give the box the column's
/// size (a flex row stretches it to the row's height); the child keeps its own height.
pub fn sticky(top: Rems, child: impl IntoElement) -> Sticky {
    Sticky {
        top,
        child: child.into_any_element(),
        style: StyleRefinement::default(),
    }
}

pub struct Sticky {
    top: Rems,
    child: AnyElement,
    style: StyleRefinement,
}

/// How far down to draw a child whose top is at `child_top` (bottom `child_bottom`) in a box
/// ending at `box_bottom`, when the visible area starts at `edge` and it sticks `top` below.
fn shift(edge: f32, top: f32, child_top: f32, child_bottom: f32, box_bottom: f32) -> f32 {
    let room = (box_bottom - child_bottom).max(0.);
    (edge + top - child_top).clamp(0., room)
}

impl IntoElement for Sticky {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Styled for Sticky {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for Sticky {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let mut style = Style::default();
        style.refine(&self.style);
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let inner = window.layout_bounds(*child);
        // A scrolling div masks its children to what it shows: its top is the visible edge.
        let edge = window.content_mask().bounds.top();
        let dy = shift(
            f32::from(edge),
            f32::from(self.top.to_pixels(window.rem_size())),
            f32::from(inner.top()),
            f32::from(inner.bottom()),
            f32::from(bounds.bottom()),
        );
        window.with_element_offset(point(px(0.), px(dy)), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::shift;
    // `gpui_kit::*` brings gpui's `test` attribute; these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn sticks_below_the_edge_within_its_box() {
        // Not scrolled past yet: where it is.
        assert_eq!(shift(0., 56., 300., 500., 1200.), 0.);
        // Scrolled so its top would be at 20: held at 56.
        assert_eq!(shift(0., 56., 20., 220., 1200.), 36.);
        // Near the box's end: stops with its bottom on the box's bottom.
        assert_eq!(shift(0., 56., -900., -700., 0.), 700.);
        // A box no taller than the child never moves it.
        assert_eq!(shift(0., 56., -100., 100., 100.), 0.);
    }
}
