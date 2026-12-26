//! The sign-in screen's bee: the app's mark, drawn live, as one cell of a comb whose other
//! cells are the agents Beekumi runs. It looks at the pointer, or at the form while you type
//! (an antenna twitches per key), shuts its eyes for a password and shakes at a mistake;
//! rings go out through the comb while the server is asked. Follows the Animations setting:
//! with motion off it is a still picture, and it draws no frame while nothing moves.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::motion::{mix, x};

/// How often the underscore of its `>_` blinks, as a terminal's cursor.
pub const BEAT: Duration = Duration::from_millis(530);
/// A ring's life in seconds, and how far it goes in one.
const RING_LIFE: f32 = 1.7;
const RING_SPEED: f32 = 520.;

/// The agents beside it: their cells (`q`, `r`) and marks (`provider-logos.json`).
const AGENTS: [((i32, i32), &str); 6] = [
    ((-1, 0), "claude"),
    ((1, 0), "codex"),
    ((-1, 1), "gemini"),
    ((0, 1), "cursor"),
    ((-1, -1), "opencode"),
    ((2, -1), "qwen"),
];

/// What the form is doing, as far as the bee cares.
#[derive(Clone, Copy, Default)]
pub struct Mood {
    /// 0: eyes open, 1: shut.
    pub shut: f32,
    /// Where the form is from the bee, for when the pointer rests.
    pub form: (f32, f32),
}

pub struct Bee {
    /// The box it was last drawn in, in the window.
    area: Bounds<Pixels>,
    pointer: Option<Point<Pixels>>,
    look: (f32, f32),
    shut: f32,
    /// The last key's twitch of the left and the right antenna.
    twitch: [Option<Instant>; 2],
    left: bool,
    shook: Option<Instant>,
    winked: Option<Instant>,
    rings: Vec<(Instant, f32)>,
    /// Cells the pointer went over, still fading.
    lit: HashMap<(i32, i32), f32>,
    cursor: bool,
    beats: u32,
    born: Instant,
    last: Instant,
}

/// The centre of cell (`q`, `r`) from the middle one, for cells of radius `size`.
fn cell_at((q, r): (i32, i32), size: f32) -> (f32, f32) {
    let (q, r) = (q as f32, r as f32);
    (3f32.sqrt() * size * (q + r / 2.), 1.5 * size * r)
}

/// The cell under a point `(dx, dy)` from the middle.
fn cell_under(dx: f32, dy: f32, size: f32) -> (i32, i32) {
    let q = (3f32.sqrt() / 3. * dx - dy / 3.) / size;
    let r = (2. / 3. * dy) / size;
    let s = -q - r;
    let (mut rq, mut rr, rs) = (q.round(), r.round(), s.round());
    let (dq, dr, ds) = ((rq - q).abs(), (rr - r).abs(), (rs - s).abs());
    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }
    (rq as i32, rr as i32)
}

/// How much a ring of this `age` lights what is `far` px from the middle.
fn ring_light(age: f32, far: f32) -> f32 {
    if !(0. ..RING_LIFE).contains(&age) {
        return 0.;
    }
    let off = (far - age * RING_SPEED) / 70.;
    (-off * off).exp() * (1. - age / RING_LIFE)
}

/// A swing that dies out: an antenna after a key, `t` seconds on.
fn swing(t: f32) -> f32 {
    (t * 26.).sin() * (-t * 7.).exp()
}

fn hexagon(p: &mut PathBuilder, (cx, cy): (f32, f32), size: f32) {
    let (w, h) = (size * 3f32.sqrt() / 2., size / 2.);
    let at = [(0., -size), (w, -h), (w, h), (0., size), (-w, h), (-w, -h)];
    p.add_polygon(&at.map(|(x, y)| point(px(cx + x), px(cy + y))), true);
}

impl Bee {
    pub fn new() -> Self {
        let now = Instant::now();
        Bee {
            area: Bounds::default(),
            pointer: None,
            look: (0., 0.),
            shut: 0.,
            twitch: [None; 2],
            left: false,
            shook: None,
            winked: None,
            rings: vec![(now, 1.)],
            lit: HashMap::new(),
            cursor: true,
            beats: 0,
            born: now,
            last: now,
        }
    }

    /// Seconds since `at`, as the Animations speed counts them (forever with motion off).
    fn since(&self, at: Instant) -> f32 {
        self.last.saturating_duration_since(at).as_secs_f32() / x()
    }

    pub fn point_at(&mut self, at: Point<Pixels>) {
        self.pointer = Some(at);
    }

    /// A key went into the form.
    pub fn typed(&mut self) {
        self.pointer = None;
        self.cursor = true;
        self.twitch[usize::from(self.left)] = Some(Instant::now());
        self.left = !self.left;
    }

    pub fn shake(&mut self) {
        self.shook = Some(Instant::now());
    }

    pub fn ring(&mut self, strength: f32) {
        self.rings.push((Instant::now(), strength));
    }

    /// Every [`BEAT`]: the cursor blinks, now and then the eyes do, and a faint ring goes out
    /// (a strong one, more often, while `busy`). False when there is nothing to draw.
    pub fn beat(&mut self, busy: bool) -> bool {
        if x() == 0. {
            return !std::mem::replace(&mut self.cursor, true);
        }
        self.beats += 1;
        self.cursor = !self.beats.is_multiple_of(3);
        if self.beats.is_multiple_of(9) {
            self.winked = Some(Instant::now());
        }
        if busy && self.beats.is_multiple_of(2) {
            self.ring(1.);
        } else if self.beats.is_multiple_of(14) {
            self.ring(0.45);
        }
        true
    }

    fn middle(&self) -> (f32, f32) {
        let c = self.area.center();
        (c.x.into(), c.y.into())
    }

    /// The comb's cell size in its area.
    fn cell(&self) -> f32 {
        let s = self.area.size;
        (f32::from(s.width.min(s.height)) * 0.115).clamp(56., 108.)
    }

    /// Moves everything on to now; whether it needs another frame.
    fn step(&mut self, mood: Mood) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let still = x() == 0.;
        let part = |speed: f32| {
            if still {
                1.
            } else {
                1. - (-dt * speed / x()).exp()
            }
        };
        let (cx, cy) = self.middle();
        let to = match self.pointer.filter(|_| !still) {
            Some(p) => {
                let (dx, dy) = (f32::from(p.x) - cx, f32::from(p.y) - cy);
                let far = dx.hypot(dy) + 160.;
                (dx / far, dy / far)
            }
            None => mood.form,
        };
        let mut moving = false;
        let mut ease = |v: &mut f32, to: f32, speed: f32| {
            *v += (to - *v) * part(speed);
            if (to - *v).abs() < 0.004 {
                *v = to;
            } else {
                moving = true;
            }
        };
        ease(&mut self.look.0, to.0, 11.);
        ease(&mut self.look.1, to.1, 11.);
        ease(&mut self.shut, mood.shut, 18.);
        let over = self
            .pointer
            .filter(|p| !still && self.area.contains(p))
            .map(|p| cell_under(f32::from(p.x) - cx, f32::from(p.y) - cy, self.cell()));
        if let Some(c) = over {
            self.lit.entry(c).or_insert(0.);
        }
        for (c, v) in &mut self.lit {
            let on = over == Some(*c);
            ease(v, f32::from(u8::from(on)), if on { 16. } else { 3.5 });
        }
        self.lit.retain(|c, v| *v > 0. || over == Some(*c));
        let last = self.last;
        let age = |at: Instant| last.saturating_duration_since(at).as_secs_f32() / x();
        self.rings.retain(|(at, _)| age(*at) < RING_LIFE);
        let recent = |at: Option<Instant>, secs: f32| at.is_some_and(|at| age(at) < secs);
        moving
            || !self.rings.is_empty()
            || recent(Some(self.born), 1.6)
            || recent(self.shook, 0.45)
            || recent(self.winked, 0.2)
            || self.twitch.iter().any(|t| recent(*t, 0.7))
    }

    /// 0..1: how lit the cell `c` is, by the pointer and the rings.
    fn light(&self, c: (i32, i32), far: f32) -> f32 {
        let rings: f32 = self
            .rings
            .iter()
            .map(|(at, s)| s * ring_light(self.since(*at), far))
            .sum();
        (self.lit.get(&c).copied().unwrap_or(0.) + rings).min(1.)
    }

    /// 0..1: how far a cell has come in; the comb grows out from the bee once.
    fn grown(&self, far: f32) -> f32 {
        ((self.since(self.born) - far / 900.) / 0.4).clamp(0., 1.)
    }

    /// The bee in its comb, filling `area` (where the window puts it) over `ground`.
    pub fn comb(&mut self, area: Bounds<Pixels>, mood: Mood, ground: Hsla, cx: &App) -> AnyElement {
        self.area = area;
        let moving = self.step(mood);
        let ink = cx.theme().foreground;
        let size = self.cell();
        let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
        let reach = (w / 2.).hypot(h / 2.);
        // Cells of one strength are drawn as one path.
        let mut lines: BTreeMap<u32, Vec<(f32, f32)>> = BTreeMap::new();
        let mut fills: BTreeMap<u32, Vec<(f32, f32)>> = BTreeMap::new();
        let rows = (h / 2. / (1.5 * size)).ceil() as i32 + 1;
        let cols = (w / 2. / (3f32.sqrt() * size)).ceil() as i32 + 1;
        for r in -rows..=rows {
            for col in -cols..=cols {
                let c = (col - r.div_euclid(2), r);
                if c == (0, 0) {
                    continue;
                }
                let at = cell_at(c, size);
                let far = at.0.hypot(at.1);
                let near = (1. - far / reach).clamp(0., 1.).powf(1.5);
                let (light, grown) = (self.light(c, far), self.grown(far));
                let level = |v: f32| (v * grown * 200.).round() as u32;
                lines
                    .entry(level(0.02 + 0.14 * near + 0.24 * light))
                    .or_default()
                    .push(at);
                fills.entry(level(0.07 * light)).or_default().push(at);
            }
        }
        let bee = self.drawing(size * 0.95 / 176., ink, ground);
        let marks = AGENTS.map(|(c, cli)| {
            let at = cell_at(c, size);
            let far = at.0.hypot(at.1);
            let mark = size * 0.36;
            div()
                .absolute()
                .left(relative(0.5))
                .top(relative(0.5))
                .ml(px(at.0 - mark / 2.))
                .mt(px(at.1 - mark / 2.))
                .opacity((0.62 + 0.38 * self.light(c, far)) * self.grown(far))
                .child(crate::settings::screen::provider_logo(
                    cli,
                    cli,
                    mark / crate::tokens::zoom(),
                    cx,
                ))
        });
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, (), window, _| {
                        let c = b.center();
                        let mid = (f32::from(c.x), f32::from(c.y));
                        for (cells, fill) in [(&fills, true), (&lines, false)] {
                            for (level, at) in cells {
                                if *level == 0 {
                                    continue;
                                }
                                let mut p = if fill {
                                    PathBuilder::fill()
                                } else {
                                    PathBuilder::stroke(px(1.))
                                };
                                for (x, y) in at {
                                    hexagon(&mut p, (mid.0 + x, mid.1 + y), size * 0.95);
                                }
                                if let Ok(p) = p.build() {
                                    window.paint_path(p, ink.opacity(*level as f32 / 200.));
                                }
                            }
                        }
                        bee(mid, window);
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(marks)
            .when(moving, |d| d.child(crate::motion::keep_ticking()))
            .into_any_element()
    }

    /// The bee alone, `size` px tall: over the form when the window has no room for the comb.
    pub fn alone(
        &mut self,
        size: Pixels,
        at: Point<Pixels>,
        mood: Mood,
        ground: Hsla,
        cx: &App,
    ) -> AnyElement {
        self.area = Bounds::new(at, gpui_kit::size(size, size));
        let moving = self.step(mood);
        let s = f32::from(size) / 470.;
        let bee = self.drawing(s, cx.theme().foreground, ground);
        div()
            .size(size)
            .flex_none()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, (), window, _| {
                        // The antennae reach higher than the body goes down.
                        let c = b.center();
                        bee((f32::from(c.x), f32::from(c.y) + 26. * s), window);
                    },
                )
                .size_full(),
            )
            .when(moving, |d| d.child(crate::motion::keep_ticking()))
            .into_any_element()
    }

    /// The mark as it is now, in `ink` on `ground`, `s` px per unit of its 512-unit drawing
    /// (`build/beekumi-mark-for-dark.svg`); called with where its body's middle goes.
    fn drawing(&self, s: f32, ink: Hsla, ground: Hsla) -> impl Fn((f32, f32), &mut Window) {
        let shake = self.shook.map_or(0., |at| {
            super::shake_x((self.since(at) / 0.4).min(1.)) * 2.2
        });
        let blink = self.winked.map_or(0., |at| {
            let t = (self.since(at) / 0.18).min(1.);
            1. - (2. * t - 1.).abs()
        });
        let shut = self.shut.max(blink);
        let (lx, ly) = self.look;
        let tips = self.twitch.map(|t| {
            let t = t.map_or(0., |at| swing(self.since(at).min(2.)));
            (lx * 7. + t * 12., ly * 5.)
        });
        // The cursor rests while the eyes are shut.
        let cursor = self.cursor || shut > 0.5;
        move |(mx, my), window| {
            let at =
                |x: f32, y: f32| point(px(mx + (x - 256.) * s + shake), px(my + (y - 294.) * s));
            let mut fill = |pts: &[(f32, f32)], color: Hsla| {
                let mut p = PathBuilder::fill();
                let pts: Vec<_> = pts.iter().map(|(x, y)| at(*x, *y)).collect();
                p.add_polygon(&pts, true);
                if let Ok(p) = p.build() {
                    window.paint_path(p, color);
                }
            };
            for ((fx, tx), (dx, dy)) in [(208., 164.), (304., 348.)].into_iter().zip(tips) {
                let (tx, ty) = (tx + dx, 62. + dy);
                // The stalk, 25 units wide, and the square at its tip.
                let (vx, vy) = (tx - fx, ty - 166.);
                let n = 12.5 / f32::hypot(vx, vy);
                let (nx, ny) = (-vy * n, vx * n);
                fill(
                    &[
                        (fx + nx, 166. + ny),
                        (tx + nx, ty + ny),
                        (tx - nx, ty - ny),
                        (fx - nx, 166. - ny),
                    ],
                    ink,
                );
                fill(
                    &[
                        (tx - 23., ty - 23.),
                        (tx + 23., ty - 23.),
                        (tx + 23., ty + 23.),
                        (tx - 23., ty + 23.),
                    ],
                    ink,
                );
            }
            fill(
                &[(103.6, 382.), (256., 470.), (256., 498.), (103.6, 410.)],
                mix(ground, ink, 0.5),
            );
            fill(
                &[(256., 470.), (408.4, 382.), (408.4, 410.), (256., 498.)],
                mix(ground, ink, 0.24),
            );
            fill(
                &[
                    (256., 118.),
                    (408.4, 206.),
                    (408.4, 382.),
                    (256., 470.),
                    (103.6, 382.),
                    (103.6, 206.),
                ],
                ink,
            );
            // The face, `>_`: shut, the `>` flattens to a second `_`. Its corners are around its
            // own middle line, which goes down to the cursor's as it does.
            let (ex, ey) = (lx * 15., ly * 14.);
            const OPEN: [(f32, f32); 7] = [
                (174.3, -67.2),
                (246.4, 0.),
                (246.4, 0.),
                (174.3, 67.2),
                (149.7, 40.8),
                (193.6, 0.),
                (149.7, -40.8),
            ];
            const SHUT: [(f32, f32); 7] = [
                (149.7, -18.),
                (240., -18.),
                (240., 18.),
                (149.7, 18.),
                (149.7, 9.),
                (149.7, 0.),
                (149.7, -9.),
            ];
            let line = 288. + (337.2 - 288.) * shut + ey;
            let mut eye = OPEN;
            for (o, c) in eye.iter_mut().zip(SHUT) {
                *o = (
                    o.0 + (c.0 - o.0) * shut + ex,
                    o.1 + (c.1 - o.1) * shut + line,
                );
            }
            fill(&eye, ground);
            if cursor {
                let (x0, y0) = (262. + ex, 319.2 + ey);
                fill(
                    &[
                        (x0, y0),
                        (x0 + 98., y0),
                        (x0 + 98., y0 + 36.),
                        (x0, y0 + 36.),
                    ],
                    ground,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cell_at, cell_under, ring_light, AGENTS, RING_LIFE, RING_SPEED};

    #[test]
    fn the_cell_under_a_cells_middle_is_that_cell() {
        for q in -4..=4 {
            for r in -4..=4 {
                let (x, y) = cell_at((q, r), 80.);
                assert_eq!(cell_under(x + 20., y - 20., 80.), (q, r));
            }
        }
    }

    #[test]
    fn a_ring_moves_out_and_ends() {
        assert!(ring_light(0.5, 260.) > 0.6);
        assert!(ring_light(0.5, 0.) < 0.01);
        assert_eq!(ring_light(RING_LIFE, RING_SPEED * RING_LIFE), 0.);
        assert_eq!(ring_light(f32::INFINITY, 100.), 0.);
    }

    #[test]
    fn every_agent_has_its_own_cell_and_a_mark() {
        let logos: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/provider-logos.json")).unwrap();
        for (i, (c, cli)) in AGENTS.iter().enumerate() {
            assert!(*c != (0, 0) && AGENTS[..i].iter().all(|(o, _)| o != c));
            assert!(logos.get(cli).is_some(), "{cli}");
        }
    }
}
