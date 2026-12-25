//! The pane grid's motion (#209): a split or a new pane grows in from its side while its
//! neighbours make room, a closed pane fades as its space goes to the neighbours, and zoom
//! grows the pane to the whole grid while the others fade (un-zoom: back). Each layout change
//! tweens every pane's box from where it was drawn to where the new layout puts it, over
//! `GRID_MS` on the app's ease (`crate::motion`; instant with motion off). The boxes are the
//! flex layout's own math, so the last tween frame hands over to the grid without a jump.
//! While the grid moves (a tween, a divider drag) terminals keep their grid size and resize
//! the pty once when it stops (`crate::terminal::hold_resizes`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use wraithgrid_core::config::LayoutNode;
use wraithgrid_core::types::SplitDir;

/// `--ui-time` and a bit: the grid's moves.
pub(super) const GRID_MS: u64 = 200;

/// A pane's box (relative to the grid) and opacity.
pub(super) type Boxes = HashMap<String, (Bounds<Pixels>, f32)>;

/// The id a layout slot ("New pane here") goes by among the panes.
pub(super) fn slot_key(slot_id: &str) -> String {
    format!("slot:{slot_id}")
}

/// Every pane's (and slot's) box in a layout laid out in `rect`, as the grid's flex rows do
/// it: each child's basis is its share of the extent, 1px hairlines between, and the
/// overflow (or room left) shared out as `flex-shrink: 1` / `flex-grow: 1` do.
pub(super) fn layout_boxes(
    node: &LayoutNode,
    rect: Bounds<Pixels>,
    out: &mut Vec<(String, Bounds<Pixels>)>,
) {
    match node {
        LayoutNode::Pane { pane_id, .. } => out.push((pane_id.clone(), rect)),
        LayoutNode::Empty { slot_id } => out.push((slot_key(slot_id), rect)),
        LayoutNode::Split {
            dir,
            sizes,
            children,
        } => {
            let row = *dir == SplitDir::Row;
            let extent = f32::from(if row {
                rect.size.width
            } else {
                rect.size.height
            });
            let n = children.len();
            if n == 0 {
                return;
            }
            let basis: Vec<f32> = children
                .iter()
                .enumerate()
                .map(|(i, _)| extent * sizes.get(i).copied().unwrap_or(0.) as f32 / 100.)
                .collect();
            let sum: f32 = basis.iter().sum();
            let free = extent - sum - (n - 1) as f32;
            let mut at = 0f32;
            for (i, child) in children.iter().enumerate() {
                let len = if free >= 0. {
                    basis[i] + free / n as f32
                } else if sum > 0. {
                    basis[i] + free * basis[i] / sum
                } else {
                    0.
                }
                .max(0.);
                let b = if row {
                    Bounds::new(
                        point(rect.origin.x + px(at), rect.origin.y),
                        size(px(len), rect.size.height),
                    )
                } else {
                    Bounds::new(
                        point(rect.origin.x, rect.origin.y + px(at)),
                        size(rect.size.width, px(len)),
                    )
                };
                layout_boxes(child, b, out);
                at += len + 1.;
            }
        }
    }
}

/// Where a pane that wasn't drawn before starts: its box folded flat against the grid edge it
/// opens from (the right or bottom one when it touches none).
fn folded(b: Bounds<Pixels>, grid: Size<Pixels>) -> Bounds<Pixels> {
    let near = |a: Pixels, c: Pixels| (f32::from(a) - f32::from(c)).abs() < 2.;
    let (l, t, r, btm) = (b.left(), b.top(), b.right(), b.bottom());
    if near(r, grid.width) && !near(l, px(0.)) {
        Bounds::new(point(r, t), size(px(0.), b.size.height))
    } else if near(btm, grid.height) && !near(t, px(0.)) {
        Bounds::new(point(l, btm), size(b.size.width, px(0.)))
    } else if near(l, px(0.)) && !near(r, grid.width) {
        Bounds::new(point(l, t), size(px(0.), b.size.height))
    } else {
        Bounds::new(point(l, t), size(b.size.width, px(0.)))
    }
}

fn lerp_box(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let l = |x: Pixels, y: Pixels| px(f32::from(x) + (f32::from(y) - f32::from(x)) * t);
    Bounds::new(
        point(l(a.origin.x, b.origin.x), l(a.origin.y, b.origin.y)),
        size(
            l(a.size.width, b.size.width),
            l(a.size.height, b.size.height),
        ),
    )
}

struct Tween {
    from: Boxes,
    start: Instant,
    dur: Duration,
}

/// What the grid showed last frame, and the tween under way.
#[derive(Default)]
pub(super) struct GridMotion {
    /// The project and its layout (and zoom) last drawn.
    key: Option<(String, String)>,
    /// Each pane's box as drawn last frame.
    shown: Boxes,
    tween: Option<Tween>,
    /// The grid area's bounds last frame.
    pub(super) bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// One frame of the grid: each pane's box and opacity, the closed panes still fading out,
/// and whether frames must keep coming.
pub(super) struct Frame {
    pub(super) panes: Vec<(String, Bounds<Pixels>, f32)>,
    pub(super) ghosts: Vec<(Bounds<Pixels>, f32)>,
}

impl GridMotion {
    /// The boxes a layout (zoomed or not) gives in a grid of `grid`; `pad` insets a zoomed pane.
    pub(super) fn target(
        layout: Option<&LayoutNode>,
        zoomed: Option<&str>,
        grid: Size<Pixels>,
        pad: Pixels,
    ) -> Boxes {
        let mut boxes = vec![];
        if let Some(l) = layout {
            layout_boxes(l, Bounds::new(Point::default(), grid), &mut boxes);
        }
        let zoom = zoomed.filter(|z| boxes.iter().any(|(id, _)| id == z));
        let full = Bounds::new(
            point(pad, pad),
            size(grid.width - pad * 2., grid.height - pad * 2.),
        );
        boxes
            .into_iter()
            .map(|(id, b)| match zoom {
                Some(z) if z == id => (id, (full, 1.)),
                Some(_) => (id, (b, 0.)),
                None => (id, (b, 1.)),
            })
            .collect()
    }

    /// Takes this frame's layout: a change of layout or zoom in the same project starts a
    /// tween from what was drawn (unless `still`: a divider drag, or motion off). Returns the
    /// frame to draw while a tween runs, None when the grid draws as it is.
    pub(super) fn frame(
        &mut self,
        ws: &str,
        key: String,
        target: Boxes,
        grid: Size<Pixels>,
        still: bool,
    ) -> Option<Frame> {
        let key = (ws.to_string(), key);
        let changed = self.key.as_ref() != Some(&key);
        let same_project = self.key.as_ref().is_some_and(|(w, _)| w == ws);
        self.key = Some(key);
        if changed {
            match crate::motion::ms(GRID_MS) {
                Some(dur) if same_project && !still && !self.shown.is_empty() => {
                    self.tween = Some(Tween {
                        from: std::mem::take(&mut self.shown),
                        start: Instant::now(),
                        dur,
                    });
                }
                _ => self.tween = None,
            }
        }
        let Some(tween) = &self.tween else {
            self.shown = target;
            return None;
        };
        let raw = (tween.start.elapsed().as_secs_f32() / tween.dur.as_secs_f32()).min(1.);
        if raw >= 1. {
            self.tween = None;
            self.shown = target;
            return None;
        }
        let t = crate::motion::ui_ease()(raw);
        let mut panes = vec![];
        let mut shown = Boxes::new();
        for (id, (to, to_o)) in &target {
            let (from, from_o) = tween
                .from
                .get(id)
                .copied()
                .unwrap_or((folded(*to, grid), *to_o));
            let b = lerp_box(from, *to, t);
            let o = from_o + (to_o - from_o) * t;
            shown.insert(id.clone(), (b, o));
            panes.push((id.clone(), b, o));
        }
        let ghosts = tween
            .from
            .iter()
            .filter(|(id, _)| !target.contains_key(*id))
            .map(|(_, (b, o))| (*b, o * (1. - t)))
            .collect();
        // Drawn last, on top: the pane that grows (zoom) over the ones that fade.
        panes.sort_by(|a, b| a.2.total_cmp(&b.2));
        // An interrupted tween starts the next one from here.
        self.shown = shown;
        Some(Frame { panes, ghosts })
    }

    /// The place drawn at a point of the grid, and its box.
    pub(super) fn over(&self, at: Point<Pixels>) -> Option<(String, Bounds<Pixels>)> {
        (self.shown.iter())
            .filter(|(_, (_, o))| *o > 0.5)
            .find(|(_, (b, _))| b.contains(&at))
            .map(|(id, (b, _))| (id.clone(), *b))
    }

    pub(super) fn moving(&self) -> bool {
        self.tween.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{folded, layout_boxes, GridMotion, GRID_MS};
    use gpui_kit::{px, size, Bounds, Point};
    use wraithgrid_core::config::LayoutNode;
    use wraithgrid_core::types::SplitDir;

    fn pane(id: &str) -> LayoutNode {
        LayoutNode::Pane {
            pane_id: id.into(),
            tabs: vec![],
        }
    }

    #[test]
    fn boxes_follow_the_flex_rows() {
        let l = LayoutNode::Split {
            dir: SplitDir::Row,
            sizes: vec![50., 50.],
            children: vec![pane("a"), pane("b")],
        };
        let mut out = vec![];
        layout_boxes(
            &l,
            Bounds::new(Point::default(), size(px(1001.), px(500.))),
            &mut out,
        );
        let a = out[0].1;
        let b = out[1].1;
        // 1001px less the 1px hairline, shared by share.
        assert_eq!(f32::from(a.size.width), 500.);
        assert_eq!(f32::from(b.origin.x), 501.);
        assert_eq!(f32::from(b.size.width), 500.);
        assert_eq!(f32::from(b.size.height), 500.);
    }

    #[test]
    fn a_new_pane_grows_from_its_edge_and_zoom_fades_the_rest() {
        let grid = size(px(1000.), px(600.));
        let one = GridMotion::target(Some(&pane("a")), None, grid, px(6.));
        let two_l = LayoutNode::Split {
            dir: SplitDir::Row,
            sizes: vec![50., 50.],
            children: vec![pane("a"), pane("b")],
        };
        let two = GridMotion::target(Some(&two_l), None, grid, px(6.));
        let b = two["b"].0;
        let f = folded(b, grid);
        assert_eq!(f32::from(f.size.width), 0.);
        assert_eq!(f.right(), b.right());
        let zoomed = GridMotion::target(Some(&two_l), Some("a"), grid, px(6.));
        assert_eq!(zoomed["b"].1, 0.);
        assert_eq!(f32::from(zoomed["a"].0.size.width), 988.);
        assert_eq!(one["a"].1, 1.);
    }

    #[test]
    fn a_change_tweens_and_settles() {
        let grid = size(px(1000.), px(600.));
        let mut m = GridMotion::default();
        let one = GridMotion::target(Some(&pane("a")), None, grid, px(6.));
        assert!(m.frame("w", "1".into(), one.clone(), grid, false).is_none());
        let two_l = LayoutNode::Split {
            dir: SplitDir::Row,
            sizes: vec![50., 50.],
            children: vec![pane("a"), pane("b")],
        };
        let two = GridMotion::target(Some(&two_l), None, grid, px(6.));
        let prefs = |v: &str| {
            let mut m = serde_json::Map::new();
            m.insert("uiMotion".into(), v.into());
            m
        };
        crate::motion::sync(&prefs("on"));
        assert!(crate::motion::ms(GRID_MS).is_some());
        assert!(m.frame("w", "2".into(), two.clone(), grid, false).is_some());
        // Reduced motion (Animations off): the new layout at once.
        crate::motion::sync(&prefs("off"));
        let mut off = GridMotion::default();
        off.frame("w", "1".into(), one.clone(), grid, false);
        assert!(off
            .frame("w", "2".into(), two.clone(), grid, false)
            .is_none());
        crate::motion::sync(&prefs("theme"));
        // A divider drag never tweens; another project neither.
        let mut d = GridMotion::default();
        d.frame("w", "1".into(), one.clone(), grid, false);
        assert!(d.frame("w", "2".into(), two.clone(), grid, true).is_none());
        assert!(d.frame("x", "3".into(), one, grid, false).is_none());
    }
}
