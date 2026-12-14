//! F6 / Shift+F6 (`lib/focus-cycle.ts`, 2.16): the keyboard moves between the window's areas
//! in a fixed order, skipping the ones not shown. Only the order lives here; the window finds
//! the areas and focuses one.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusArea {
    Sidebar,
    Pane,
    Side,
    Changes,
    Drawer,
}

/// Sidebar → the focused pane → its side chat → the Changes panel → its terminal drawer.
pub const FOCUS_ORDER: [FocusArea; 5] = [
    FocusArea::Sidebar,
    FocusArea::Pane,
    FocusArea::Side,
    FocusArea::Changes,
    FocusArea::Drawer,
];

/// The area after (`forward`) or before `current` among those `shown`, wrapping around. From
/// outside every area, forward starts at the first one shown and back at the last. None when
/// none is shown.
pub fn next_area(
    shown: &[FocusArea],
    current: Option<FocusArea>,
    forward: bool,
) -> Option<FocusArea> {
    let order: Vec<FocusArea> = FOCUS_ORDER
        .into_iter()
        .filter(|a| shown.contains(a))
        .collect();
    let Some(at) = current.and_then(|c| FOCUS_ORDER.iter().position(|a| *a == c)) else {
        return if forward {
            order.first().copied()
        } else {
            order.last().copied()
        };
    };
    // Walk the full order from `current`, so an area that just closed still has a place.
    let n = FOCUS_ORDER.len();
    (1..=n)
        .map(|i| {
            let k = if forward { at + i } else { at + n * 2 - i };
            FOCUS_ORDER[k % n]
        })
        .find(|a| shown.contains(a))
}

#[cfg(test)]
mod tests {
    use super::{next_area, FocusArea::*};

    #[test]
    fn walks_the_shown_areas_and_wraps() {
        let shown = [Sidebar, Pane, Changes];
        assert_eq!(next_area(&shown, Some(Sidebar), true), Some(Pane));
        assert_eq!(next_area(&shown, Some(Pane), true), Some(Changes));
        assert_eq!(next_area(&shown, Some(Changes), true), Some(Sidebar));
        assert_eq!(next_area(&shown, Some(Sidebar), false), Some(Changes));
        assert_eq!(next_area(&shown, Some(Pane), false), Some(Sidebar));
    }

    #[test]
    fn from_outside_and_from_a_closed_area() {
        let shown = [Sidebar, Pane, Drawer];
        assert_eq!(next_area(&shown, None, true), Some(Sidebar));
        assert_eq!(next_area(&shown, None, false), Some(Drawer));
        // Changes just closed while focused: its place in the order still counts.
        assert_eq!(next_area(&shown, Some(Changes), true), Some(Drawer));
        assert_eq!(next_area(&shown, Some(Changes), false), Some(Pane));
        // Only one area: it stays there.
        assert_eq!(next_area(&[Pane], Some(Pane), true), Some(Pane));
        assert_eq!(next_area(&[], Some(Pane), true), None);
        assert_eq!(next_area(&[], None, false), None);
    }
}
