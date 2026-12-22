//! The message box opening to the full box and folding to one row (#265). `with_animation`
//! always starts from 0, so the box keeps its own progress (0 folded, 1 open): turned round
//! half way it goes on from where it is. At both ends the box is drawn as before; in between
//! it is a column whose button row is pulled up over the text by what is left, so nothing is
//! a fixed height and the text, attach and send stay the same elements throughout.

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
const BTN: f32 = 30.;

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

/// The box's progress, and the heights and width last drawn that the way between needs.
#[derive(Default)]
pub(super) struct BoxFold {
    tween: Option<Tween>,
    now: Option<Fold>,
    text_h: Rc<Cell<f32>>,
    row_h: Rc<Cell<f32>>,
    /// Send later, race and mic, at their own width.
    extra_w: Rc<Cell<f32>>,
}

/// Notes the size of what it is laid over.
fn measure(cell: Rc<Cell<f32>>, width: bool) -> impl IntoElement {
    canvas(
        move |b, _, _| cell.set(f32::from(if width { b.size.width } else { b.size.height })),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Controls fading out take no click.
fn inert() -> Div {
    div().absolute().inset_0().occlude()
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
        let tween = match self.box_fold.tween {
            Some(mut t) if !fresh && !dur.is_zero() => {
                if folded && t.to != 0. {
                    // The chips' lists go with their chips.
                    self.picker = None;
                    self.account_picker = None;
                    self.x.close_later();
                }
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

    /// The box's padding on the way (`py 2, pl 6, pr 8` folded; `pt_1 pb_2 px_2` open).
    pub(super) fn fold_box(&self, d: Stateful<Div>, window: &Window) -> Stateful<Div> {
        let f = self.fold();
        if !f.moving() {
            return d;
        }
        let rem = f32::from(window.rem_size());
        d.pt(px(lerp(2., rem * 0.25, f.p)))
            .pb(px(lerp(2., rem * 0.5, f.p)))
            .pl(px(lerp(6., rem * 0.5, f.p)))
            .pr(px(lerp(8., rem * 0.5, f.p)))
    }

    /// The text on the way: room on its right for the buttons beside it, and the first
    /// screen's taller box grown with it (`textarea` lines are 1.25rem).
    pub(super) fn fold_text(&self, text: Div, window: &Window) -> Div {
        let f = self.fold();
        if !f.moving() {
            return text.child(measure(self.box_fold.text_h.clone(), false));
        }
        let rem = f32::from(window.rem_size());
        let gap = rem * 0.25;
        let n = if self.thread.busy { 3. } else { 2. };
        let beside = n * BTN + (n - 1.) * gap + gap;
        let (top, _, _) = overlap(
            f.p,
            self.box_fold.text_h.get(),
            self.box_fold.row_h.get(),
            gap,
        );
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
            .child(measure(self.box_fold.text_h.clone(), false))
    }

    /// The button row on the way, pulled up over the text.
    pub(super) fn fold_row(&self, row: Div, window: &Window) -> Div {
        let row = row
            .relative()
            .child(measure(self.box_fold.row_h.clone(), false));
        let f = self.fold();
        if !f.moving() {
            return row;
        }
        let gap = f32::from(window.rem_size()) * 0.25;
        let (_, top, bottom) = overlap(
            f.p,
            self.box_fold.text_h.get(),
            self.box_fold.row_h.get(),
            gap,
        );
        row.mt(px(top)).mb(px(bottom))
    }

    /// A control only the open box has, faded on the way; `shrinks` as the chips and the
    /// folder do.
    pub(super) fn fold_control(&self, el: AnyElement, shrinks: bool) -> AnyElement {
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
            .when(!f.open, |d| d.child(inert()))
            .into_any_element()
    }

    /// Send later, race and mic, between attach and send: their room opens from send's side,
    /// so send and mic stay put and attach slides along.
    pub(super) fn fold_extras(
        &self,
        buttons: impl IntoIterator<Item = AnyElement>,
        window: &Window,
    ) -> AnyElement {
        let f = self.fold();
        let group = div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .children(buttons)
            .child(measure(self.box_fold.extra_w.clone(), true));
        if !f.moving() {
            return group.into_any_element();
        }
        let gap = f32::from(window.rem_size()) * 0.25;
        div()
            .relative()
            .flex_none()
            .flex()
            .justify_end()
            .overflow_hidden()
            .w(px(f.p * self.box_fold.extra_w.get()))
            .mr(px(-(1. - f.p) * gap))
            .opacity(f.fade())
            .when(f.fade() <= 0., |d| d.invisible())
            .child(group)
            .when(!f.open, |d| d.child(inert()))
            .into_any_element()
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
    fn the_rows_meet_as_one_row_and_part_as_two() {
        for (text, row) in [(34., 30.), (26., 30.), (90., 30.)] {
            let gap = 4.;
            let height = |p| {
                let (a, b, c) = overlap(p, text, row, gap);
                let top = a + text + gap + b;
                // The text's top, the buttons' top, and the column's height.
                (a, top, top + row + c)
            };
            let (t, b, h) = height(0.);
            assert_eq!(h, f32::max(text, row));
            assert_eq!((t, b), ((h - text) / 2., (h - row) / 2.));
            assert_eq!(height(1.), (0., text + gap, text + gap + row));
        }
    }
}
