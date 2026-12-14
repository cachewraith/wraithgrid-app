//! Projects in order (#212): Settings → Project order (`side-order.ts`'s `orderProjects`), and
//! arranging them by hand (#179, `useReorder.ts`, `lib/reorder.ts`). Press a project row (in
//! the list or the folded rail) and move it 6px: it lifts and follows the pointer while the
//! others slide aside to show where it lands; letting go drops it there, Esc or letting go
//! outside the sidebar puts it back. The menu's Move to top / up / down and Alt+↑/↓ glide the
//! rows the same way. Only with Project order on Manual; the order is `config.workspaces`.
//!
//! Positions are "content" px: a row's window y minus the list's scroll offset, so scrolling
//! under a held row changes nothing.

use std::time::Instant;

use super::*;

/// The pointer moves this far before a press is a drag, like a pane's.
const START_PX: f32 = 6.;
const GLIDE_MS: u64 = 190;
const EDGE_PX: f32 = 40.;
const EDGE_MAX: f32 = 14.;

/// The projects as the sidebar lists them (`orderProjects`). manual: as arranged; recent:
/// latest activity first; created: oldest first, those from before creation times were kept
/// first, as arranged. Ties keep the arranged order.
pub(super) fn order_projects<'a>(
    ws: &'a [Workspace],
    order: &str,
    activity: impl Fn(&Workspace) -> i64,
) -> Vec<&'a Workspace> {
    let mut out: Vec<(&Workspace, i64)> = match order {
        "recent" => ws.iter().map(|w| (w, -activity(w))).collect(),
        "created" => ws
            .iter()
            .map(|w| (w, w.created_at().unwrap_or(-1)))
            .collect(),
        _ => return ws.iter().collect(),
    };
    // Stable: ties keep their order.
    out.sort_by_key(|(_, k)| *k);
    out.into_iter().map(|(w, _)| w).collect()
}

/// A row's place: top and height (content px).
pub(super) type RowBox = (f32, f32);

/// Where the row at `from` lands with its top at `top` (`dropIndex`): past a row above once
/// over its middle, past one below the same way.
fn drop_index(rows: &[RowBox], from: usize, top: f32) -> usize {
    let h = rows[from].1;
    let mut at = from;
    let mut i = from;
    while i > 0 && top < rows[i - 1].0 + rows[i - 1].1 / 2. {
        i -= 1;
        at = i;
    }
    let mut i = from + 1;
    while i < rows.len() && top + h > rows[i].0 + rows[i].1 / 2. {
        at = i;
        i += 1;
    }
    at
}

/// How far each row gives way for the gap at `to` (`makeRoom`; the dragged one: 0).
fn make_room(rows: &[RowBox], from: usize, to: usize) -> Vec<f32> {
    let me = rows[from];
    let gap = match (rows.get(from + 1), from.checked_sub(1).map(|i| rows[i])) {
        (Some(next), _) => next.0 - (me.0 + me.1),
        (None, Some(prev)) => me.0 - (prev.0 + prev.1),
        _ => 0.,
    };
    let step = me.1 + gap;
    (0..rows.len())
        .map(|i| {
            if i > from && i <= to {
                -step
            } else if i < from && i >= to {
                step
            } else {
                0.
            }
        })
        .collect()
}

/// Px per frame the list scrolls with the pointer at `y` in a box this tall (`edgeScroll`):
/// faster at the edge.
fn edge_scroll(y: f32, height: f32) -> f32 {
    let edge = EDGE_PX.min(height / 4.);
    let into = if y < edge {
        y - edge
    } else if y > height - edge {
        y - (height - edge)
    } else {
        0.
    };
    (into / edge).clamp(-1., 1.) * EDGE_MAX
}

/// Rows of these heights one under another from `top`, `gap` apart.
fn stack(top: f32, heights: impl IntoIterator<Item = f32>, gap: f32) -> Vec<f32> {
    let mut at = top;
    heights
        .into_iter()
        .map(|h| {
            let t = at;
            at += h + gap;
            t
        })
        .collect()
}

/// A row on its way: its offset goes from `from` to `to` (px) over the glide.
#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    at: Instant,
}

impl Glide {
    fn x(&self) -> f32 {
        match crate::motion::ms(GLIDE_MS) {
            Some(d) => (self.at.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.),
            None => 1.,
        }
    }

    fn now(&self) -> f32 {
        let x = self.x();
        if x >= 1. {
            self.to
        } else {
            self.from + (self.to - self.from) * (crate::motion::glide_ease())(x)
        }
    }
}

struct Pressed {
    id: String,
    rail: bool,
    at: Point<Pixels>,
}

struct Drag {
    id: String,
    rail: bool,
    /// The rows at pick up, in order, at rest with the dragged one's chats folded away.
    ids: Vec<String>,
    rows: Vec<RowBox>,
    /// Their heights before (the dragged row's chats come back when it lands).
    heights: Vec<f32>,
    from: usize,
    to: usize,
    /// The pointer below the row's top, and the pointer (window px).
    grab: f32,
    y: f32,
}

/// The drag, the glides and the rows' last places, kept on the sidebar.
#[derive(Default)]
pub(in crate::shell) struct Reorder {
    /// Each row as last drawn (content px, at rest): list and rail apart.
    boxes: Rc<RefCell<HashMap<(bool, String), RowBox>>>,
    glides: HashMap<(bool, String), Glide>,
    press: Option<Pressed>,
    drag: Option<Drag>,
    /// The click that ends a drag opens nothing.
    eat_click: bool,
    /// What a screen reader hears after a move ("Moved alpha to 3 of 7").
    pub(super) said: String,
    pub(super) list_scroll: ScrollHandle,
    pub(super) rail_scroll: ScrollHandle,
}

use std::cell::RefCell;
use std::rc::Rc;

impl Reorder {
    fn scroll(&self, rail: bool) -> &ScrollHandle {
        if rail {
            &self.rail_scroll
        } else {
            &self.list_scroll
        }
    }

    /// Window y → content y in the list or the rail.
    fn content_y(&self, rail: bool, y: Pixels) -> f32 {
        f32::from(y - self.scroll(rail).offset().y)
    }

    /// The offset a row is drawn at now, and whether it is the one in the hand.
    pub(super) fn offset(&self, rail: bool, id: &str) -> (f32, bool) {
        if let Some(d) = self.drag.as_ref().filter(|d| d.rail == rail && d.id == id) {
            return (self.held_top(d) - d.rows[d.from].0, true);
        }
        let dy = self
            .glides
            .get(&(rail, id.to_string()))
            .map_or(0., Glide::now);
        (dy, false)
    }

    /// The held row's top: under the pointer, kept inside the list.
    fn held_top(&self, d: &Drag) -> f32 {
        let want = self.content_y(d.rail, px(d.y)) - d.grab;
        let first = d.rows[0].0;
        let end = d.rows.last().map_or(first, |r| r.0 + r.1);
        want.clamp(first, (end - d.rows[d.from].1).max(first))
    }

    /// Something still moves: frames are needed.
    pub(super) fn moving(&mut self) -> bool {
        // A row made room for the held one stays there until the drop.
        self.glides.retain(|_, g| g.x() < 1. || g.to != 0.);
        self.drag.is_some() || !self.glides.is_empty()
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn listening(&self) -> bool {
        self.press.is_some() || self.drag.is_some()
    }

    /// The click on a row right after a drag: eaten.
    pub(super) fn eat_click(&mut self) -> bool {
        std::mem::take(&mut self.eat_click)
    }

    /// A canvas filling a row that notes where it was drawn (at rest, without `dy`).
    pub(super) fn measure(&self, rail: bool, id: &str, dy: f32) -> impl IntoElement {
        let (boxes, scroll, key) = (
            self.boxes.clone(),
            self.scroll(rail).clone(),
            (rail, id.to_string()),
        );
        canvas(
            move |b, _, _| {
                let top = f32::from(b.origin.y - scroll.offset().y) - dy;
                boxes
                    .borrow_mut()
                    .insert(key, (top, f32::from(b.size.height)));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// The rows of `ids` as last drawn, or None if one wasn't.
    fn rows(&self, rail: bool, ids: &[String]) -> Option<Vec<RowBox>> {
        let boxes = self.boxes.borrow();
        ids.iter()
            .map(|id| boxes.get(&(rail, id.clone())).copied())
            .collect()
    }

    /// The gap between rows (from the first two), 0 for one row.
    fn gap(rows: &[RowBox]) -> f32 {
        match rows {
            [a, b, ..] => b.0 - (a.0 + a.1),
            _ => 0.,
        }
    }

    /// Glides every row of `ids` from where it is drawn now (`now`, content px) to its rest
    /// place in the new order `after` (heights `heights`, in `ids` order; the first from `top`,
    /// `gap` apart).
    fn glide_to(
        &mut self,
        rail: bool,
        ids: &[String],
        now: &[f32],
        heights: &[f32],
        (top, gap): (f32, f32),
        after: &[String],
    ) {
        let h_of = |id: &String| ids.iter().position(|x| x == id).map_or(0., |i| heights[i]);
        let rest = stack(top, after.iter().map(h_of), gap);
        let at = Instant::now();
        for (k, id) in after.iter().enumerate() {
            let Some(i) = ids.iter().position(|x| x == id) else {
                continue;
            };
            let dy = now[i] - rest[k];
            if dy.abs() > 0.5 {
                self.glides.insert(
                    (rail, id.clone()),
                    Glide {
                        from: dy,
                        to: 0.,
                        at,
                    },
                );
            } else {
                self.glides.remove(&(rail, id.clone()));
            }
        }
    }
}

impl Shell {
    /// Projects can be arranged: Manual order and more than one.
    pub(super) fn manual_order(&self) -> bool {
        let c = self.config();
        wraithgrid_core::prefs::text(&c.settings.prefs, "projectOrder") == "manual"
            && c.workspaces.len() > 1
    }

    /// The projects show as the folded rail (not the full list, nor the narrow window's drawer).
    fn rail_shown(&self) -> bool {
        self.sidebar.was_collapsed == Some(true) && !self.sidebar.drawer
    }

    /// The projects in Settings → Project order.
    pub(super) fn ordered_projects(&self) -> Vec<Workspace> {
        let c = self.config();
        let order = wraithgrid_core::prefs::text(&c.settings.prefs, "projectOrder");
        order_projects(&c.workspaces, order, |w| {
            // History is newest first.
            let closed = w.history.first().map_or(-1, |h| h.closed_at);
            w.panes
                .iter()
                .filter_map(|p| self.chat_active_at(p))
                .fold(closed, i64::max)
        })
        .into_iter()
        .cloned()
        .collect()
    }

    /// Moves a project to `index` (menu, keys) with the glide, and says so.
    pub(super) fn move_project(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        if !self.manual_order() || self.sidebar.reorder.drag.is_some() {
            return;
        }
        let rail = self.rail_shown();
        let ids: Vec<String> = self
            .config()
            .workspaces
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let before = self.sidebar.reorder.rows(rail, &ids);
        let mut at = None;
        self.update(cx, |c| at = c.move_workspace(id, index));
        let Some(at) = at else { return };
        if let Some(rows) = before {
            let r = &mut self.sidebar.reorder;
            let now: Vec<f32> = ids
                .iter()
                .zip(&rows)
                .map(|(id, b)| b.0 + r.offset(rail, id).0)
                .collect();
            let heights: Vec<f32> = rows.iter().map(|b| b.1).collect();
            let after: Vec<String> = self
                .config()
                .workspaces
                .iter()
                .map(|w| w.id.clone())
                .collect();
            let gap = Reorder::gap(&rows);
            let r = &mut self.sidebar.reorder;
            r.glide_to(rail, &ids, &now, &heights, (rows[0].0, gap), &after);
        }
        self.say_moved(id, at);
        cx.notify();
    }

    /// Alt+↑ / Alt+↓: the project whose row has the keyboard, else the one whose page is open;
    /// false for neither (the key goes on to a chat or a terminal).
    pub(in crate::shell) fn move_focused_project(
        &mut self,
        by: isize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let row = self
            .sidebar
            .row_focus
            .iter()
            .find(|(_, f)| f.is_focused(window))
            .map(|(id, _)| id.clone());
        let page = (self.side_view() == "project").then(|| self.config().active_workspace.clone());
        let Some(id) = row.or(page) else {
            return false;
        };
        if let Some(i) = self.config().workspaces.iter().position(|w| w.id == id) {
            if let Some(to) = i.checked_add_signed(by) {
                self.move_project(&id, to, cx);
            }
        }
        true
    }

    fn say_moved(&mut self, id: &str, at: usize) {
        let c = self.config();
        if let Some(w) = c.workspaces.iter().find(|w| w.id == id) {
            self.sidebar.reorder.said =
                format!("Moved {} to {} of {}", w.name, at + 1, c.workspaces.len());
        }
    }

    /// A row pressed with the left button: it may become a drag.
    pub(super) fn reorder_press(&mut self, id: &str, rail: bool, at: Point<Pixels>) {
        let r = &mut self.sidebar.reorder;
        r.eat_click = false;
        if r.drag.is_none() && self.manual_order() {
            self.sidebar.reorder.press = Some(Pressed {
                id: id.into(),
                rail,
                at,
            });
        }
    }

    fn reorder_pointer(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let r = &mut self.sidebar.reorder;
        if e.pressed_button != Some(MouseButton::Left) {
            // A release the window never saw.
            r.press = None;
            if r.drag.is_some() {
                self.reorder_release(None, cx);
            }
            return;
        }
        if let Some(d) = r.drag.as_mut() {
            d.y = f32::from(e.position.y);
            self.reorder_track();
            return cx.notify();
        }
        let Some(p) = r.press.as_ref() else { return };
        let moved = e.position - p.at;
        if f32::from(moved.x).hypot(f32::from(moved.y)) < START_PX {
            return;
        }
        let p = r.press.take().unwrap();
        self.reorder_start(p, f32::from(e.position.y), window, cx);
    }

    fn reorder_start(&mut self, p: Pressed, y: f32, window: &Window, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .config()
            .workspaces
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let Some(from) = ids.iter().position(|x| *x == p.id) else {
            return;
        };
        let r = &mut self.sidebar.reorder;
        let Some(rows) = r.rows(p.rail, &ids) else {
            return;
        };
        if ids.len() < 2 || self.sidebar.rename.as_ref().is_some_and(|x| x.ws == p.id) {
            return;
        }
        let r = &mut self.sidebar.reorder;
        let now: Vec<f32> = ids
            .iter()
            .zip(&rows)
            .map(|(id, b)| b.0 + r.offset(p.rail, id).0)
            .collect();
        let heights: Vec<f32> = rows.iter().map(|b| b.1).collect();
        // Its chats fold away (only the row's head is held); what was under them glides up.
        let mut held = heights.clone();
        if !p.rail {
            held[from] = held[from].min(f32::from(z(33.).to_pixels(window.rem_size())));
        }
        let gap = Reorder::gap(&rows);
        let tops = stack(rows[0].0, held.iter().copied(), gap);
        r.glide_to(p.rail, &ids, &now, &held, (rows[0].0, gap), &ids);
        let grab = r.content_y(p.rail, p.at.y) - rows[from].0;
        r.drag = Some(Drag {
            id: p.id,
            rail: p.rail,
            rows: tops.iter().zip(&held).map(|(t, h)| (*t, *h)).collect(),
            heights,
            ids,
            from,
            to: from,
            grab,
            y,
        });
        r.glides
            .remove(&(p.rail, r.drag.as_ref().unwrap().id.clone()));
        self.reorder_track();
        cx.notify();
    }

    /// The held row's landing place; the others make room for it.
    fn reorder_track(&mut self) {
        let r = &mut self.sidebar.reorder;
        let Some(d) = r.drag.as_ref() else { return };
        let to = drop_index(&d.rows, d.from, r.held_top(d));
        if to == d.to {
            return;
        }
        let (rail, from) = (d.rail, d.from);
        let room = make_room(&d.rows, from, to);
        let ids = d.ids.clone();
        let at = Instant::now();
        for (i, id) in ids.iter().enumerate() {
            if i == from {
                continue;
            }
            let key = (rail, id.clone());
            let now = r.glides.get(&key).map_or(0., Glide::now);
            r.glides.insert(
                key,
                Glide {
                    from: now,
                    to: room[i],
                    at,
                },
            );
        }
        r.drag.as_mut().unwrap().to = to;
    }

    /// Lets go: at its landing place (`drop`), or back where it came from.
    fn reorder_release(&mut self, drop: Option<()>, cx: &mut Context<Self>) {
        let r = &mut self.sidebar.reorder;
        let Some(d) = r.drag.take() else { return };
        r.eat_click = true;
        let held = r.held_top(&d);
        let now: Vec<f32> = d
            .ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                if i == d.from {
                    held
                } else {
                    d.rows[i].0 + r.glides.get(&(d.rail, id.clone())).map_or(0., Glide::now)
                }
            })
            .collect();
        let gap = Reorder::gap(&d.rows);
        let mut moved = None;
        if drop.is_some() && d.to != d.from {
            self.update(cx, |c| moved = c.move_workspace(&d.id, d.to));
        }
        let after: Vec<String> = self
            .config()
            .workspaces
            .iter()
            .map(|w| w.id.clone())
            .collect();
        self.sidebar
            .reorder
            .glide_to(d.rail, &d.ids, &now, &d.heights, (d.rows[0].0, gap), &after);
        if let Some(at) = moved {
            self.say_moved(&d.id, at);
        }
        cx.notify();
    }

    /// Esc while a row is held: it goes back.
    pub(super) fn reorder_cancel(&mut self, cx: &mut Context<Self>) -> bool {
        self.sidebar.reorder.press = None;
        if self.sidebar.reorder.drag.is_none() {
            return false;
        }
        self.reorder_release(None, cx);
        true
    }

    /// Per frame: a drag ends if the rows changed under it (made, deleted, renamed); the list
    /// scrolls with the pointer at its edge; frames while anything glides; and, while a press
    /// or a drag is on, the pointer is followed wherever it goes.
    pub(super) fn reorder_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ids: Vec<String> = self
            .config()
            .workspaces
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let stale = self.sidebar.reorder.drag.as_ref().is_some_and(|d| {
            let mut a = d.ids.clone();
            let mut b = ids.clone();
            a.sort();
            b.sort();
            a != b || !self.manual_order() || d.rail != self.rail_shown()
        });
        if stale {
            self.reorder_release(None, cx);
        }
        let r = &mut self.sidebar.reorder;
        if let Some(d) = r.drag.as_ref() {
            let scroll = r.scroll(d.rail).clone();
            let b = scroll.bounds();
            let step = edge_scroll(d.y - f32::from(b.origin.y), f32::from(b.size.height));
            if step != 0. {
                let o = scroll.offset();
                let max = scroll.max_offset().y;
                let y = (o.y - px(step)).clamp(-max, px(0.));
                if y != o.y {
                    scroll.set_offset(point(o.x, y));
                    self.reorder_track();
                }
            }
        }
        if self.sidebar.reorder.moving() {
            window.request_animation_frame();
        }
        if !self.sidebar.reorder.listening() {
            return None;
        }
        let this = cx.weak_entity();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let t = this.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = t.update(cx, |this, cx| this.reorder_pointer(e, window, cx));
                        }
                    });
                    let t = this.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                            return;
                        }
                        let _ = t.update(cx, |this, cx| {
                            this.sidebar.reorder.press = None;
                            let Some(d) = this.sidebar.reorder.drag.as_ref() else {
                                return;
                            };
                            // Dropped on the sidebar lands; anywhere else puts it back.
                            let side = this.sidebar.reorder.scroll(d.rail).bounds();
                            let inside = e.position.x >= side.left() - px(8.)
                                && e.position.x <= side.right() + px(8.);
                            this.reorder_release(inside.then_some(()), cx);
                            window.refresh();
                        });
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn landing_place_and_room() {
        let rows = [(0., 30.), (31., 30.), (62., 90.), (153., 30.)];
        assert_eq!(drop_index(&rows, 0, 0.), 0);
        assert_eq!(drop_index(&rows, 0, 20.), 1);
        assert_eq!(drop_index(&rows, 0, 80.), 2);
        assert_eq!(drop_index(&rows, 3, 0.), 0);
        assert_eq!(drop_index(&rows, 3, 140.), 3);
        assert_eq!(drop_index(&rows, 3, 100.), 2);
        assert_eq!(make_room(&rows, 0, 2), vec![0., -31., -31., 0.]);
        assert_eq!(make_room(&rows, 3, 1), vec![0., 31., 31., 0.]);
        assert_eq!(make_room(&rows, 1, 1), vec![0.; 4]);
        assert_eq!(stack(10., [30., 90., 30.], 1.), vec![10., 41., 132.]);
    }

    #[test]
    fn the_edge_scrolls() {
        assert_eq!(edge_scroll(200., 400.), 0.);
        assert_eq!(edge_scroll(0., 400.), -EDGE_MAX);
        assert_eq!(edge_scroll(400., 400.), EDGE_MAX);
        assert!(edge_scroll(390., 400.) > 0. && edge_scroll(390., 400.) < EDGE_MAX);
    }

    #[test]
    fn project_orders() {
        let w = |id: &str, created: Option<i64>| Workspace {
            id: id.into(),
            extra: created
                .map(|c| ("createdAt".to_string(), serde_json::json!(c)))
                .into_iter()
                .collect(),
            ..wraithgrid_core::config::default_workspace()
        };
        let ws = [
            w("a", Some(30)),
            w("b", None),
            w("c", Some(10)),
            w("d", Some(20)),
        ];
        let ids = |v: Vec<&Workspace>| v.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(order_projects(&ws, "manual", |_| 0)),
            ["a", "b", "c", "d"]
        );
        assert_eq!(
            ids(order_projects(&ws, "created", |_| 0)),
            ["b", "c", "d", "a"]
        );
        let act = |w: &Workspace| match w.id.as_str() {
            "c" => 500,
            "a" => 100,
            _ => -1,
        };
        assert_eq!(
            ids(order_projects(&ws, "recent", act)),
            ["c", "a", "b", "d"]
        );
    }
}
