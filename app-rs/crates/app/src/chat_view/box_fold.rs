//! The message box opening to the full box and folding to one row (#265). `with_animation`
//! always starts from 0, so the box keeps its own progress (0 folded, 1 open): turned round
//! half way it goes on from where it is. At both ends the box is drawn at its ordinary
//! layout; in between it is a column whose button row is pulled up over the text by what is
//! left, so nothing is a fixed height and the text, attach, stop and send stay the same
//! elements throughout.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::ChatView;

/// A fold's time (`useFold`'s FOLD_MS).
const BOX_MS: u64 = 190;
/// The controls show over the last part of the way open, once they are clear of the text.
const FADE_FROM: f32 = 0.5;
/// The box's round buttons (attach, stop, send).
pub(super) const BTN: f32 = 28.;

/// A value on its way from `from` to `to` since `at`, eased; a zero duration (motion off) is
/// there at once.
#[derive(Clone, Copy, Debug)]
struct Tween {
    from: f32,
    to: f32,
    at: Instant,
}

impl Tween {
    fn rest(v: f32, now: Instant) -> Self {
        Tween {
            from: v,
            to: v,
            at: now,
        }
    }

    /// How far (0–1, linear) the way has run.
    fn run(&self, now: Instant, dur: Duration) -> f32 {
        if self.from == self.to || dur.is_zero() {
            return 1.;
        }
        (now.saturating_duration_since(self.at).as_secs_f32() / dur.as_secs_f32()).min(1.)
    }

    fn value(&self, now: Instant, dur: Duration) -> f32 {
        let t = self.run(now, dur);
        if t >= 1. {
            return self.to;
        }
        self.from + (self.to - self.from) * crate::motion::ui_ease()(t)
    }

    /// Heads for `to` from wherever it is now; the same target again changes nothing.
    fn aim(&mut self, to: f32, now: Instant, dur: Duration) {
        if self.to != to {
            *self = Tween {
                from: self.value(now, dur),
                to,
                at: now,
            };
        }
    }
}

/// The box this frame: how far open it is, and which way it is headed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fold {
    p: f32,
    open: bool,
}

impl Fold {
    /// One row, at rest.
    pub(super) fn folded(self) -> bool {
        !self.open && self.p <= 0.
    }

    fn moving(self) -> bool {
        !self.folded() && !(self.open && self.p >= 1.)
    }

    /// The controls' opacity.
    fn fade(self) -> f32 {
        ((self.p - FADE_FROM) / (1. - FADE_FROM)).clamp(0., 1.)
    }
}

/// What the text and the button row overlap by at `p`: the text's top margin, and the
/// buttons' top and bottom margins. At 0 the two are one row, each centred in it; at 1 the
/// buttons are under the text with the column's gap.
fn overlap(p: f32, text_h: f32, row_h: f32, gap: f32) -> (f32, f32, f32) {
    let q = 1. - p;
    (
        q * (row_h - text_h).max(0.) / 2.,
        -q * ((text_h + row_h) / 2. + gap),
        q * (text_h - row_h).max(0.) / 2.,
    )
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The height the button row takes at `p`: one button's at 0, its own (`row_h`, taller when
/// the chips wrap) at 1.
fn row_room(p: f32, row_h: f32) -> f32 {
    lerp(BTN * crate::tokens::zoom(), row_h, p)
}

/// The box's progress, and the heights last drawn that the way between needs.
#[derive(Default)]
pub(super) struct BoxFold {
    tween: Option<Tween>,
    now: Option<Fold>,
    text_h: Rc<Cell<f32>>,
    row_h: Rc<Cell<f32>>,
}

/// Notes the height of what it is laid over.
fn measure(cell: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |b, _, _| cell.set(f32::from(b.size.height)),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl ChatView {
    /// Once a frame, before the box is built: heads for folded or open. A chat that was not
    /// drawn the frame before (just opened, switched to, back from another page) is there at
    /// once.
    pub(super) fn step_box(&mut self, folded: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut fresh = false;
        let key = SharedString::from(format!("box-fold-{}", self.pane_id));
        window.use_keyed_state(key, cx, |_, _| fresh = true);
        let (now, to) = (Instant::now(), if folded { 0. } else { 1. });
        let dur = crate::motion::ms(BOX_MS).unwrap_or_default();
        // The chips' lists go with their chips, moving or not.
        if folded && self.box_fold.now.is_some_and(|f| f.open) {
            self.picker = None;
            self.account_picker = None;
            self.x.close_later();
        }
        let tween = match self.box_fold.tween {
            Some(mut t) if !fresh && !dur.is_zero() => {
                t.aim(to, now, dur);
                t
            }
            _ => Tween::rest(to, now),
        };
        self.box_fold.tween = Some(tween);
        self.box_fold.now = Some(Fold {
            p: tween.value(now, dur),
            open: !folded,
        });
        if tween.run(now, dur) < 1. {
            window.request_animation_frame();
        }
    }

    pub(super) fn fold(&self) -> Fold {
        self.box_fold.now.unwrap_or(Fold { p: 1., open: true })
    }

    /// The box's padding on the way (`py 2, pl 6, pr 8` folded; 4 top, 6 else open).
    pub(super) fn fold_box(&self, d: Stateful<Div>, window: &Window) -> Stateful<Div> {
        let f = self.fold();
        if !f.moving() {
            return d;
        }
        let rem = f32::from(window.rem_size());
        d.pt(px(lerp(2., rem * 0.25, f.p)))
            .pb(px(lerp(2., rem * 0.375, f.p)))
            .pl(px(lerp(6., rem * 0.375, f.p)))
            .pr(px(lerp(8., rem * 0.375, f.p)))
    }

    /// The text on the way: room on its right for the buttons beside it, and the first
    /// screen's taller box grown with it (`textarea` lines are 1.25rem).
    pub(super) fn fold_text(&self, text: Div, window: &Window) -> Div {
        let f = self.fold();
        if !f.moving() {
            return text.child(measure(self.box_fold.text_h.clone()));
        }
        let rem = f32::from(window.rem_size());
        let gap = rem * 0.25;
        let n = if self.thread.busy { 3. } else { 2. };
        let beside = n * BTN * crate::tokens::zoom() + (n - 1.) * gap + gap;
        let room = row_room(f.p, self.box_fold.row_h.get());
        let (top, _, _) = overlap(f.p, self.box_fold.text_h.get(), room, gap);
        let extra = if self.first.tall { 2. * 1.25 * rem } else { 0. };
        // The wrapper is measured as clipped, so the clip goes around the text alone.
        div()
            .relative()
            .mt(px(top))
            .mr(px((1. - f.p) * beside))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(text.flex_none().mb(px(-(1. - f.p) * extra)))
            .child(measure(self.box_fold.text_h.clone()))
    }

    /// The button row on the way, pulled up over the text. It sits on the bottom of the room
    /// it has so far, so its buttons stay down while a second line of chips comes in above.
    pub(super) fn fold_row(&self, row: Div, window: &Window) -> Div {
        let row = row.relative().child(measure(self.box_fold.row_h.clone()));
        let f = self.fold();
        if !f.moving() {
            return row;
        }
        let gap = f32::from(window.rem_size()) * 0.25;
        let room = row_room(f.p, self.box_fold.row_h.get());
        let (_, top, bottom) = overlap(f.p, self.box_fold.text_h.get(), room, gap);
        div()
            .relative()
            .h(px(room))
            .mt(px(top))
            .mb(px(bottom))
            .overflow_hidden()
            .child(row.absolute().bottom_0().left_0().right_0())
    }

    /// A control only the open box has, faded on the way; `shrinks` as the chips and the
    /// folder do. While it folds away, a press on it goes to the text, as one on the folded
    /// box does.
    pub(super) fn fold_control(
        &self,
        el: AnyElement,
        shrinks: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let f = self.fold();
        if !f.moving() {
            return el;
        }
        div()
            .relative()
            .flex()
            .min_w_0()
            .when(!shrinks, |d| d.flex_none())
            .opacity(f.fade())
            .when(f.fade() <= 0., |d| d.invisible())
            .child(el)
            .when(!f.open, |d| {
                // Capture, not a cover: a cover would hide the press from the pane too,
                // which notes there which pane has the keyboard.
                d.capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                    this.composer.update(cx, |c, cx| c.focus(window, cx));
                    // Not the control's click, nor the chat behind taking the focus back.
                    window.prevent_default();
                    cx.stop_propagation();
                }))
            })
            .into_any_element()
    }

    /// Send later, race and mic, before attach: attach, stop and send keep their place.
    pub(super) fn fold_extras(
        &self,
        buttons: impl IntoIterator<Item = AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let group = div().flex().items_center().gap_1().children(buttons);
        let group = self.fold_control(group.into_any_element(), false, cx);
        div().flex().flex_none().self_end().child(group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const DUR: Duration = Duration::from_millis(200);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn it_runs_to_its_target_and_stays() {
        let t0 = Instant::now();
        let mut t = Tween::rest(0., t0);
        assert_eq!((t.value(t0, DUR), t.run(t0, DUR)), (0., 1.));
        t.aim(1., t0, DUR);
        assert_eq!(t.value(t0, DUR), 0.);
        let mid = t.value(t0 + ms(100), DUR);
        assert!(mid > 0. && mid < 1.);
        assert_eq!(t.value(t0 + DUR, DUR), 1.);
        assert_eq!(t.value(t0 + ms(5000), DUR), 1.);
        assert_eq!(t.run(t0 + DUR, DUR), 1.);
    }

    #[test]
    fn turned_round_half_way_it_goes_on_from_there() {
        let t0 = Instant::now();
        let mut t = Tween::rest(0., t0);
        t.aim(1., t0, DUR);
        let at = t0 + ms(60);
        let here = t.value(at, DUR);
        t.aim(0., at, DUR);
        assert_eq!(t.value(at, DUR), here);
        assert!(t.value(at + ms(30), DUR) < here);
        // The same target again does not start it over.
        t.aim(0., at + ms(100), DUR);
        assert_eq!(t.at, at);
        assert_eq!(t.value(at + DUR, DUR), 0.);
        // And back once more, again without a jump.
        let later = at + ms(20);
        let mut u = Tween {
            from: here,
            to: 0.,
            at,
        };
        let there = u.value(later, DUR);
        u.aim(1., later, DUR);
        assert_eq!(u.value(later, DUR), there);
    }

    #[test]
    fn with_no_duration_it_is_there_at_once() {
        let t0 = Instant::now();
        let mut t = Tween::rest(1., t0);
        t.aim(0., t0, Duration::ZERO);
        assert_eq!(t.value(t0, Duration::ZERO), 0.);
        assert_eq!(t.run(t0, Duration::ZERO), 1.);
    }

    #[test]
    fn the_box_is_at_rest_only_at_its_ends() {
        let f = |p, open| Fold { p, open };
        assert!(f(0., false).folded() && !f(0., false).moving());
        assert!(!f(1., true).folded() && !f(1., true).moving());
        // The first frame of each way is already on it.
        assert!(f(0., true).moving() && f(1., false).moving());
        assert_eq!(f(FADE_FROM, true).fade(), 0.);
        assert_eq!(f(1., true).fade(), 1.);
    }

    #[test]
    fn the_box_runs_from_the_folded_height_to_the_open_one() {
        let gap = 4.;
        // One line of chips and two; an empty box, a small one and several lines of text.
        for row in [BTN, 60.] {
            for text in [34., 26., 45., 90.] {
                let at = |p| {
                    let room = row_room(p, row);
                    let (a, b, c) = overlap(p, text, room, gap);
                    let top = a + text + gap + b;
                    // The text's top, the buttons' bottom, and the column's height.
                    (a, top + room, top + room + c)
                };
                let (t, bottom, h) = at(0.);
                assert_eq!(h, f32::max(text, BTN), "folded {text} {row}");
                assert_eq!((t, h - bottom), ((h - text) / 2., (h - BTN) / 2.));
                assert_eq!(at(1.), (0., text + gap + row, text + gap + row));
                let mut last = h;
                for i in 1..=100 {
                    let h = at(i as f32 / 100.).2;
                    assert!(h >= last - 1e-3, "{text} {row} at {i}: {h} < {last}");
                    // No step is more than its share of the way.
                    assert!(h - last <= (text + gap + row) / 100. + 1e-3);
                    last = h;
                }
            }
        }
    }
}
