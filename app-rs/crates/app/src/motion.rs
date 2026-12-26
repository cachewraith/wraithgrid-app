//! The React app's motion, in GPUI (`styles/*.css` keyframes): the same eases and timings.
//! New chat rows rise (`chat-rise` 0.22s), pages rise (`refresh-rise`, `--ui-time` 180ms),
//! popovers and dialogs pop up (`pol-up` 0.2s, `pol-pop` 0.22s), menus fade in (`cm-in`
//! 110ms). Opacity and a few px of travel only; no scaling or bouncing (#25 "calm motion").
//!
//! Everything here follows Settings → Appearance → Animations (`uiMotion`) and the theme's
//! motion (#201, `--motion-x`): Faster halves every duration, Off (or a theme's reduced/off)
//! shows the end state at once. Folds turn their chevron and reveal what they open; hovers
//! fade their fill (a hover never changes display or visibility, see the test below).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use gpui_kit::*;
use wraithgrid_themes::ThemeMotion;

/// `--motion-x` as f32 bits: 1 on, 0.5 faster, 0 off.
static MOTION_X: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// The duration factor now (0: no motion).
pub fn x() -> f32 {
    f32::from_bits(MOTION_X.load(Ordering::Relaxed))
}

/// The factor for the `uiMotion` option (`theme`, `on`, `faster`, `off`) and the theme's own
/// motion (App.tsx: reduced and off both stop motion).
pub fn factor(pref: &str, theme: ThemeMotion) -> f32 {
    let motion = match pref {
        "on" => "on",
        "faster" => "faster",
        "off" => "off",
        _ => theme.as_str(),
    };
    match motion {
        "on" => 1.,
        "faster" => 0.5,
        _ => 0.,
    }
}

/// The theme's motion as last applied (`theme::apply`) and the option, so either can change.
static THEME_MOTION: AtomicU32 = AtomicU32::new(0);
static PREF_MOTION: AtomicU32 = AtomicU32::new(0);

const PREFS: [&str; 4] = ["theme", "on", "faster", "off"];

fn recompute() {
    let theme = match THEME_MOTION.load(Ordering::Relaxed) {
        1 => ThemeMotion::Reduced,
        2 => ThemeMotion::Off,
        _ => ThemeMotion::On,
    };
    let pref = PREFS[PREF_MOTION.load(Ordering::Relaxed) as usize % PREFS.len()];
    MOTION_X.store(factor(pref, theme).to_bits(), Ordering::Relaxed);
}

pub fn set_theme_motion(m: ThemeMotion) {
    let v = match m {
        ThemeMotion::On => 0,
        ThemeMotion::Reduced => 1,
        ThemeMotion::Off => 2,
    };
    THEME_MOTION.store(v, Ordering::Relaxed);
    recompute();
}

/// Takes the `uiMotion` option into account (called whenever the config changes).
pub fn sync(prefs: &serde_json::Map<String, serde_json::Value>) {
    let pref = wraithgrid_core::prefs::text(prefs, "uiMotion");
    let at = PREFS.iter().position(|p| *p == pref).unwrap_or(0);
    PREF_MOTION.store(at as u32, Ordering::Relaxed);
    recompute();
}

/// `ms` under the Animations speed; None with motion off.
pub fn ms(base: u64) -> Option<Duration> {
    let x = x();
    (x > 0.).then(|| Duration::from_millis(((base as f32 * x).round() as u64).max(1)))
}

/// `el` animated by `f` over `base_ms` (eased); with motion off, its end state at once.
pub fn animate<E: IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    base_ms: u64,
    ease: impl Fn(f32) -> f32 + 'static,
    f: impl Fn(E, f32) -> E + 'static,
) -> AnyElement {
    match ms(base_ms) {
        Some(d) => el
            .with_animation(id, Animation::new(d).with_easing(ease), f)
            .into_any_element(),
        None => f(el, 1.).into_any_element(),
    }
}

/// A looping animation (the Working logo, a running dot); still at `rest` with motion off.
pub fn looping<E: IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    base_ms: u64,
    rest: f32,
    ease: impl Fn(f32) -> f32 + 'static,
    f: impl Fn(E, f32) -> E + 'static,
) -> AnyElement {
    match ms(base_ms) {
        Some(d) => el
            .with_animation(id, Animation::new(d).repeat().with_easing(ease), f)
            .into_any_element(),
        None => f(el, rest).into_any_element(),
    }
}

/// The spring of `chat-pop-in` / `slash-in`: cubic-bezier(0.34, 1.4, 0.64, 1).
pub fn spring() -> impl Fn(f32) -> f32 + 'static {
    bezier(0.34, 1.4, 0.64, 1.)
}

// ---- Things that open, close and hover ------------------------------------------------------

/// Per key: its state, and how many times it changed (so each change animates once).
#[derive(Clone, Copy)]
struct Flip {
    on: bool,
    count: u32,
}

thread_local! {
    static FLIPS: RefCell<HashMap<SharedString, Flip>> = RefCell::new(HashMap::new());
}

/// Records `key`'s state; how many times it changed so far (0: never, nothing to animate).
pub fn track(key: &SharedString, on: bool) -> u32 {
    FLIPS.with(|f| {
        let mut f = f.borrow_mut();
        let e = f.entry(key.clone()).or_insert(Flip { on, count: 0 });
        if e.on != on {
            e.on = on;
            e.count += 1;
        }
        e.count
    })
}

/// The chevron of a fold (`.ct-chev`, `.chev-i`): right when closed, down when open; it turns
/// over `--ui-time` when the fold changes.
pub fn chevron(key: impl Into<SharedString>, open: bool, el: Svg) -> AnyElement {
    turn(key, open, el, 0., std::f32::consts::FRAC_PI_2)
}

/// An icon that turns between two angles (radians) as `key`'s state changes.
pub fn turn(
    key: impl Into<SharedString>,
    open: bool,
    el: Svg,
    closed: f32,
    opened: f32,
) -> AnyElement {
    let key = key.into();
    let count = track(&key, open);
    let angle = move |t: f32| {
        let (from, to) = if open {
            (closed, opened)
        } else {
            (opened, closed)
        };
        radians(from + (to - from) * t)
    };
    if count == 0 {
        return el
            .with_transformation(Transformation::rotate(angle(1.)))
            .into_any_element();
    }
    animate(
        el,
        SharedString::from(format!("{key}-turn-{count}")),
        190,
        ui_ease(),
        move |el, t| el.with_transformation(Transformation::rotate(angle(t))),
    )
}

thread_local! {
    /// Per fold: the change it animates (`track`'s count) and when it happened, and the
    /// height its body last had.
    static FOLDS: RefCell<HashMap<SharedString, (u32, std::time::Instant)>> =
        RefCell::new(HashMap::new());
    static FOLD_H: RefCell<HashMap<SharedString, Pixels>> = RefCell::new(HashMap::new());
}

/// `useFold`'s FOLD_MS: a fold's body grows and shrinks over 190ms.
const FOLD_MS: u64 = 190;

/// `key`'s fold: how many times it changed (0: never) and how far (0–1, linear) its last
/// change has run.
fn fold_progress(key: &SharedString, open: bool) -> (u32, f32) {
    let count = track(key, open);
    if count == 0 {
        return (0, 1.);
    }
    let since = FOLDS.with(|f| {
        let mut f = f.borrow_mut();
        let now = std::time::Instant::now();
        let e = f.entry(key.clone()).or_insert((count, now));
        if e.0 != count {
            *e = (count, now);
        }
        e.1
    });
    let t = match ms(FOLD_MS) {
        Some(d) => (since.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.),
        None => 1.,
    };
    (count, t)
}

/// Whether `key`'s fold has a body to draw: open, or still closing. Build what `reveal` shows
/// when this is true, so a closing fold keeps its content while it shrinks.
pub fn folding(key: impl Into<SharedString>, open: bool) -> bool {
    open || fold_progress(&key.into(), open).1 < 1.
}

/// Records the height `key`'s body is drawn at (and keeps frames coming while it moves).
fn measured(key: SharedString, moving: bool) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            FOLD_H.with(|h| h.borrow_mut().insert(key, bounds.size.height));
            if moving {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// What a fold shows (`useFold`, `.ct-body { grid-template-rows }`): opening, its height
/// grows from 0 to the body's over 190ms on the UI ease as the body fades in, so what is
/// under it glides down; closing, it shrinks back and fades out, then it's gone (build the
/// body while `folding`). Shown at once when it was open from the start, or with motion off.
/// The body is clipped to the moving height; it is measured as drawn, so the list it sits in
/// takes the new height every frame (#210).
pub fn reveal<E: IntoElement>(
    key: impl Into<SharedString>,
    open: bool,
    child: impl FnOnce() -> E,
) -> Option<AnyElement> {
    let key = key.into();
    let (_, t) = fold_progress(&key, open);
    if t >= 1. {
        return open.then(|| {
            div()
                .relative()
                .child(child())
                .child(measured(key, false))
                .into_any_element()
        });
    }
    let e = ui_ease()(t);
    let shown = if open { e } else { 1. - e };
    // Not drawn yet (opened for the first time): it starts from nothing.
    let full = FOLD_H.with(|h| h.borrow().get(&key).copied().unwrap_or_default());
    Some(
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .h(full * shown)
            .opacity(shown)
            .child(
                div()
                    .flex_none()
                    .relative()
                    .child(child())
                    .child(measured(key, true)),
            )
            .into_any_element(),
    )
}

thread_local! {
    /// Per key: on or off, and since when (fills that fade between the two).
    static FILLS: RefCell<HashMap<SharedString, (bool, std::time::Instant)>> =
        RefCell::new(HashMap::new());
}

/// How far (0–1, eased) `key`'s fill is toward `on`, recording a change of `on` now.
fn fill_progress(key: &SharedString, on: Option<bool>) -> (bool, f32) {
    FILLS.with(|f| {
        let mut f = f.borrow_mut();
        let now = std::time::Instant::now();
        let e = match on {
            Some(on) => {
                let e = f
                    .entry(key.clone())
                    .or_insert((on, now - Duration::from_secs(1)));
                if e.0 != on {
                    *e = (on, now);
                }
                *e
            }
            None => match f.get(key) {
                Some(e) => *e,
                None => return (false, 1.),
            },
        };
        let t = match ms(120) {
            Some(d) => (e.1.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.),
            None => 1.,
        };
        (e.0, ui_ease()(t))
    })
}

/// Keeps frames coming while a fade runs (a frame may only be asked for while painting).
fn ticking(on: bool) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            if on {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// Keeps frames coming for a tween drawn by hand (the pane grid's, `shell/grid_motion.rs`).
pub fn keep_ticking() -> impl IntoElement {
    ticking(true)
}

fn faded(el: Stateful<Div>, on: bool, t: f32, rest: Hsla, fill: Hsla) -> Stateful<Div> {
    let (from, to) = if on { (rest, fill) } else { (fill, rest) };
    el.bg(mix(from, to, t)).child(ticking(t < 1.))
}

/// A fill that fades in while `on` and out after (a selected row, a picked option; 120ms).
pub fn fill_fade(
    el: Stateful<Div>,
    key: impl Into<SharedString>,
    on: bool,
    rest: Option<Hsla>,
    fill: Hsla,
) -> Stateful<Div> {
    let (on, t) = fill_progress(&key.into(), Some(on));
    faded(el, on, t, rest.unwrap_or(fill.opacity(0.)), fill)
}

/// A fill that fades in on hover and out after (`:where(.btn, .cm-it, …) { transition }`,
/// 120ms). `rest` is the fill without the pointer (None: clear). Use instead of `.hover(bg)`.
pub fn hover_fill(
    el: Stateful<Div>,
    key: impl Into<SharedString>,
    rest: Option<Hsla>,
    hover: Hsla,
) -> Stateful<Div> {
    let key = key.into();
    let (on, t) = fill_progress(&key, None);
    let k = key.clone();
    faded(el, on, t, rest.unwrap_or(hover.opacity(0.)), hover).on_hover(
        move |hovered, window, _| {
            fill_progress(&k, Some(*hovered));
            window.refresh();
        },
    )
}

/// [`hover_fill`] for the rows of a list: it goes at once when the pointer does, or a sweep down
/// the list leaves a trail of rows still lit.
pub fn row_fill(
    el: Stateful<Div>,
    key: impl Into<SharedString>,
    rest: Option<Hsla>,
    hover: Hsla,
) -> Stateful<Div> {
    let key = key.into();
    let (on, t) = fill_progress(&key, None);
    let k = key.clone();
    faded(el, on, t, rest.unwrap_or(hover.opacity(0.)), hover).on_hover(
        move |hovered, window, _| {
            if *hovered {
                fill_progress(&k, Some(true));
            } else {
                let long_ago = std::time::Instant::now() - Duration::from_secs(1);
                FILLS.with(|f| f.borrow_mut().insert(k.clone(), (false, long_ago)));
            }
            window.refresh();
        },
    )
}

/// The fill under a button's words: `rest`, fading to `lit` while the pointer is on it and
/// back from wherever it got to. The first child of the button, which it covers; its state
/// hangs on the button's id, so it needs no key.
pub struct Glow {
    rest: Hsla,
    lit: Hsla,
    radius: AbsoluteLength,
}

pub fn glow(rest: Option<Hsla>, lit: Hsla, radius: impl Into<AbsoluteLength>) -> Glow {
    Glow {
        rest: rest.unwrap_or(lit.opacity(0.)),
        lit,
        radius: radius.into(),
    }
}

/// Wider than this a [`Glow`] is a row of a list, not a button (160px).
const ROW_REMS: f32 = 10.;

/// A [`Glow`]'s state: hovered or not, since when, and how lit it was then.
#[derive(Clone, Copy)]
struct Lit {
    on: bool,
    at: std::time::Instant,
    from: f32,
}

impl Lit {
    /// How lit it is (0–1) `ran` (0–1 of the fade's time) after the last change.
    fn level(&self, ran: f32) -> f32 {
        let to = if self.on { 1. } else { 0. };
        self.from + (to - self.from) * ui_ease()(ran)
    }

    fn ran(&self) -> f32 {
        ms(120).map_or(1., |d| {
            (self.at.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.)
        })
    }
}

impl IntoElement for Glow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Glow {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("glow".into())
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
    ) -> (LayoutId, ()) {
        let mut style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        style.inset = Edges::all(px(0.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        _: &mut App,
    ) {
        let Some(id) = id else { return };
        let on = hitbox.is_hovered(window);
        let row = bounds.size.width > window.rem_size() * ROW_REMS;
        let (level, moving) = window.with_element_state(id, |was: Option<Lit>, _| {
            let now = std::time::Instant::now();
            let mut lit = was.unwrap_or(Lit {
                on,
                at: now,
                from: if on { 1. } else { 0. },
            });
            if lit.on != on {
                // A row's fill goes at once (`row_fill`), a button's fades out.
                let from = if row && !on { 0. } else { lit.level(lit.ran()) };
                lit = Lit { on, at: now, from };
            }
            let ran = lit.ran();
            let moving = ran < 1. && lit.from != if on { 1. } else { 0. };
            ((lit.level(ran), moving), lit)
        });
        let radius = self.radius.to_pixels(window.rem_size());
        let color = mix(self.rest, self.lit, level);
        let radii = Corners::all(radius).clamp_radii_for_quad_size(bounds.size);
        window.paint_quad(fill(bounds, color).corner_radii(radii));
        if moving {
            window.request_animation_frame();
        }
        let (hitbox, view) = (hitbox.clone(), window.current_view());
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered(window) != on {
                cx.notify(view);
            }
        });
    }
}

/// Where something in a row was last put (x from the row's left edge), and the move under way.
#[derive(Clone)]
struct Slid {
    row: SharedString,
    width: Pixels,
    x: Pixels,
    from: f32,
    at: std::time::Instant,
}

thread_local! {
    static SLIDES: RefCell<HashMap<SharedString, Slid>> = RefCell::new(HashMap::new());
}

/// The things now in `row`: what left it is forgotten, so it doesn't glide in from its old
/// place when it comes back.
pub fn in_row(row: &str, keys: &[String]) {
    SLIDES.with(|s| {
        s.borrow_mut()
            .retain(|k, v| v.row.as_ref() != row || keys.iter().any(|x| x.as_str() == k.as_ref()))
    });
}

/// `child` gliding (160ms) to its new place when the order of its row changes: tabs making
/// room for one that opened, closed or was moved. `frame` is the row's own box, recorded
/// before its children are placed; when the row itself changes size nothing glides.
pub fn glide(
    key: impl Into<SharedString>,
    row: impl Into<SharedString>,
    frame: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    child: impl IntoElement,
) -> Glide {
    Glide {
        key: key.into(),
        row: row.into(),
        frame,
        child: child.into_any_element(),
    }
}

pub struct Glide {
    key: SharedString,
    row: SharedString,
    frame: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    child: AnyElement,
}

/// How far from `to` something still is, `ran` (0-1) into its move from `from` px away.
fn left_to_go(from: f32, ran: f32) -> f32 {
    from * (1. - ui_ease()(ran))
}

impl Glide {
    /// How far from its place it is drawn now, and whether it still moves.
    fn off(&self, x: Pixels) -> (f32, bool) {
        let (now, width) = (std::time::Instant::now(), self.frame.get().size.width);
        let time = ms(crate::tokens::MID);
        SLIDES.with(|s| {
            let mut s = s.borrow_mut();
            let ran = |v: &Slid| {
                time.map_or(1., |d| {
                    (v.at.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.)
                })
            };
            let new = Slid {
                row: self.row.clone(),
                width,
                x,
                from: 0.,
                at: now,
            };
            let v = s.entry(self.key.clone()).or_insert(new.clone());
            if v.row != self.row || v.width != width {
                *v = new;
            } else if v.x != x {
                // From where it is drawn now, also in the middle of a move.
                let from = f32::from(v.x) + left_to_go(v.from, ran(v)) - f32::from(x);
                *v = Slid { from, ..new };
            }
            let t = ran(v);
            (left_to_go(v.from, t), t < 1. && v.from != 0.)
        })
    }
}

impl IntoElement for Glide {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = bool;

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
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let (off, moving) = self.off(bounds.origin.x - self.frame.get().origin.x);
        window.with_element_offset(point(px(off.round()), px(0.)), |window| {
            self.child.prepaint(window, cx);
        });
        moving
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        moving: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if *moving {
            window.request_animation_frame();
        }
    }
}

/// The ink that goes with [`hover_fill`]'s fade under `key`: `rest`, and `lit` while hovered.
pub fn hover_ink(key: impl Into<SharedString>, rest: Hsla, lit: Hsla) -> Hsla {
    let (on, t) = fill_progress(&key.into(), None);
    mix(rest, lit, if on { t } else { 1. - t })
}

/// The element [`hover_fill`] draws under `key` went away with the pointer on it: nothing tells
/// it that the pointer left.
pub fn hover_gone(key: impl Into<SharedString>) {
    let key = key.into();
    if fill_progress(&key, None).0 {
        fill_progress(&key, Some(false));
    }
}

/// Whether the pointer is on the element [`hover_fill`] draws under `key`: for what its layout
/// needs, as `group_hover` only changes how it paints.
pub fn hovered(key: impl Into<SharedString>) -> bool {
    fill_progress(&key.into(), None).0
}

/// `a` → `b` at `t`, in RGB (as CSS transitions blend colors).
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    }
    .into()
}

/// `cubic-bezier(x1, y1, x2, y2)` as an easing for `Animation::with_easing`.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + 'static {
    move |x: f32| {
        if x <= 0. {
            return 0.;
        }
        if x >= 1. {
            return 1.;
        }
        // B(t) = ((a t + b) t + c) t, per axis, with c = 3p1, b = 3(p2 − p1) − c, a = 1 − c − b.
        let cx = 3. * x1;
        let bx = 3. * (x2 - x1) - cx;
        let ax = 1. - cx - bx;
        let cy = 3. * y1;
        let by = 3. * (y2 - y1) - cy;
        let ay = 1. - cy - by;
        let sx = |t: f32| ((ax * t + bx) * t + cx) * t;
        let dx = |t: f32| (3. * ax * t + 2. * bx) * t + cx;
        // Newton steps, then bisection when the slope is flat.
        let mut t = x;
        for _ in 0..8 {
            let err = sx(t) - x;
            if err.abs() < 1e-4 {
                break;
            }
            let d = dx(t);
            if d.abs() < 1e-6 {
                break;
            }
            t -= err / d;
        }
        if !(0. ..=1.).contains(&t) || (sx(t) - x).abs() > 1e-3 {
            let (mut lo, mut hi) = (0f32, 1f32);
            t = x;
            for _ in 0..30 {
                if sx(t) < x {
                    lo = t;
                } else {
                    hi = t;
                }
                t = (lo + hi) / 2.;
            }
        }
        ((ay * t + by) * t + cy) * t
    }
}

/// `--ease-out`: cubic-bezier(0.2, 0.8, 0.2, 1).
pub fn ease_out() -> impl Fn(f32) -> f32 + 'static {
    bezier(0.2, 0.8, 0.2, 1.)
}

/// cubic-bezier(0.22, 1, 0.36, 1): rows gliding to a new place (`useReorder`).
pub fn glide_ease() -> impl Fn(f32) -> f32 + 'static {
    bezier(0.22, 1., 0.36, 1.)
}

/// `--ui-ease`: cubic-bezier(0.2, 0, 0, 1).
pub fn ui_ease() -> impl Fn(f32) -> f32 + 'static {
    bezier(0.2, 0., 0., 1.)
}

/// Fades in and rises `dy` px into place over `ms`.
pub fn rise<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    ms: u64,
    dy: f32,
    ease: impl Fn(f32) -> f32 + 'static,
) -> AnyElement {
    animate(el, id, ms, ease, move |el, t| {
        el.opacity(t).relative().top(px(dy * (1. - t)))
    })
}

/// Wraps `child` so it rises in (pages, popovers, dialogs).
pub fn rise_in(child: impl IntoElement, id: impl Into<ElementId>, ms: u64, dy: f32) -> AnyElement {
    rise(div().child(child), id, ms, dy, ease_out())
}

/// [`fade_in`] of a box the caller made, so it can say how that box is laid out.
pub fn fade(el: Div, id: impl Into<ElementId>, ms: u64) -> AnyElement {
    animate(el, id, ms, ease_out(), |el, t| el.opacity(t))
}

/// Wraps `child` so it fades in over `ms` (menus, the dialog scrim).
pub fn fade_in(child: impl IntoElement, id: impl Into<ElementId>, ms: u64) -> AnyElement {
    fade(div().child(child), id, ms)
}

/// Pops in on the spring (`chat-pop-in` 0.25s, `chat-pop`): a fade and 3px of travel, as
/// GPUI has no scale for elements.
pub fn pop_in(child: impl IntoElement, id: impl Into<ElementId>, ms: u64) -> AnyElement {
    rise(div().child(child), id, ms, 3., spring())
}

// ---- The state word's light (`.sch-st.working`, `sch-sweep`) -------------------------------

/// How lit a point `p` (0 left … 1 right of the word) is at `t` (0..1) of `sch-sweep`: the
/// text's gradient is 2.5 words wide (`background-size: 250%`), its bright band 35%–65% of
/// that, and it moves from `background-position: 100%` to `-150%`, repeating; so the band's
/// centre runs from −0.25 to 3.5 words, with a copy 2.5 words behind it.
#[cfg(test)]
fn sweep_at(p: f32, t: f32) -> f32 {
    band_at(p, t, 0.375)
}

/// `sweep_at` for a bright band `half` words wide on each side of its centre (`sch-sweep`'s
/// 35%–65% of the gradient: 0.375; `ab-sweep`'s 40%–60%: 0.25).
fn band_at(p: f32, t: f32, half: f32) -> f32 {
    let center = -0.25 + 3.75 * t;
    [center - 2.5, center, center + 2.5]
        .iter()
        .map(|c| (1. - (p - c).abs() / half).max(0.))
        .fold(0., f32::max)
}

/// `word` lit by the band at `t`: one colour per character, from `base` to `lit`.
fn lit_word(word: &SharedString, t: f32, half: f32, base: Hsla, lit: Hsla) -> StyledText {
    let n = word.chars().count().max(1);
    let mut at = 0;
    let runs = word
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let r = at..at + c.len_utf8();
            at = r.end;
            let k = band_at((i as f32 + 0.5) / n as f32, t, half);
            let style = HighlightStyle {
                color: Some(mix(base, lit, k)),
                ..Default::default()
            };
            (r, style)
        })
        .collect::<Vec<_>>();
    StyledText::new(word.clone()).with_highlights(runs)
}

/// A status word with the light passing over it (`.ab-sweep`: `--fa` with a `--tx` band,
/// `chat-shimmer` 2s linear, forever): About while it checks, downloads or installs. With
/// motion off the word stands still in `--fa`, as the stopped gradient leaves it.
pub fn shimmer<E>(
    el: E,
    id: impl Into<ElementId>,
    word: impl Into<SharedString>,
    fa: Hsla,
    tx: Hsla,
) -> AnyElement
where
    E: ParentElement + Styled + IntoElement + 'static,
{
    let word: SharedString = word.into();
    if ms(2000).is_none() {
        return el.text_color(fa).child(word).into_any_element();
    }
    looping(
        el.text_color(fa),
        id,
        2000,
        0.,
        |t| t,
        move |el, t| el.child(lit_word(&word, t, 0.25, fa, tx)),
    )
}

/// "Working" / "Background" with a light sweeping across it (`.sch-st.working`: the word in
/// `color-mix(--ok 60%, --fa)`, a band of `color-mix(--ok 35%, #fff)`, 1.8s linear, forever):
/// sidebar rows, a folded project and the pane header. With motion off a still word in `--mu`
/// (`.sweep` in refresh.css).
pub fn sweep<E>(
    el: E,
    id: impl Into<ElementId>,
    word: impl Into<SharedString>,
    ok: Hsla,
    fa: Hsla,
    mu: Hsla,
) -> AnyElement
where
    E: ParentElement + Styled + IntoElement + 'static,
{
    let word: SharedString = word.into();
    if ms(1800).is_none() {
        return el.text_color(mu).child(word).into_any_element();
    }
    let base = mix(fa, ok, 0.6);
    let lit = mix(white(), ok, 0.35);
    looping(
        el.text_color(base),
        id,
        1800,
        0.,
        |t| t,
        move |el, t| el.child(lit_word(&word, t, 0.375, base, lit)),
    )
}

// ---- The microphone's orbit (`.cc-btn.mic.on::before`, `cc-mic-orbit`) ---------------------

/// How strong the orbit's arc is at `a` (0..1 of a turn from the top, clockwise): the conic
/// gradient's stops, clear to 50%, 35% at 70%, full at 92%, clear again at 100%.
pub fn orbit_alpha(a: f32) -> f32 {
    let lerp = |a0: f32, a1: f32, v0: f32, v1: f32| v0 + (v1 - v0) * (a - a0) / (a1 - a0);
    match a {
        a if !(0.5..1.).contains(&a) => 0.,
        a if a < 0.7 => lerp(0.5, 0.7, 0., 0.35),
        a if a < 0.92 => lerp(0.7, 0.92, 0.35, 1.),
        _ => lerp(0.92, 1., 1., 0.),
    }
}

/// An arc of light going round a `size` px ring `width` px thick (`cc-mic-orbit`, a turn every
/// `ms`): GPUI has no conic gradient, so the arc is drawn as short segments, each at the
/// gradient's strength in its middle, turning together. It fades in over 0.3s (`cc-mic-in`);
/// with motion off it stands still.
pub fn orbit(id: &str, size: f32, width: f32, color: Hsla, ms: u64) -> AnyElement {
    const SEGMENTS: usize = 14;
    // In the icons' 16-unit box: the ring's middle and its width.
    let unit = 16. / size;
    let r = (size / 2. - width / 2.) * unit;
    let w = width * unit;
    let at = |a: f32| {
        let th = a * std::f32::consts::TAU;
        (8. + r * th.sin(), 8. - r * th.cos())
    };
    let layers = (0..SEGMENTS).filter_map(|i| {
        // The lit half of the turn, 0.5..1, in equal steps (a hair of overlap hides seams).
        let (a0, a1) = (
            0.5 + 0.5 * i as f32 / SEGMENTS as f32,
            0.5 + 0.5 * (i + 1) as f32 / SEGMENTS as f32,
        );
        let alpha = orbit_alpha((a0 + a1) / 2.);
        if alpha <= 0.01 {
            return None;
        }
        let ((x0, y0), (x1, y1)) = (at(a0), at((a1 + 0.004).min(1.)));
        let body = format!(
            r#"<path d="M{x0:.3} {y0:.3}A{r:.3} {r:.3} 0 0 1 {x1:.3} {y1:.3}" stroke-width="{w:.3}" stroke-linecap="butt" />"#
        );
        let seg = crate::icons::stroke(&body, px(size), color.opacity(color.a * alpha))
            .absolute()
            .top_0()
            .left_0();
        Some(looping(
            seg,
            SharedString::from(format!("{id}-{i}")),
            ms,
            0.,
            |t| t,
            |svg, t| svg.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
        ))
    });
    fade_in(
        div().relative().size(px(size)).children(layers),
        SharedString::from(format!("{id}-in")),
        300,
    )
}

#[cfg(test)]
mod tests {
    use super::{ease_out, ui_ease};

    #[test]
    fn the_orbit_is_lit_like_the_conic_gradient() {
        use super::orbit_alpha;
        assert_eq!(orbit_alpha(0.2), 0.);
        assert_eq!(orbit_alpha(0.5), 0.);
        assert!((orbit_alpha(0.7) - 0.35).abs() < 1e-4);
        assert!((orbit_alpha(0.92) - 1.).abs() < 1e-4);
        assert!(orbit_alpha(0.99) < 0.2);
        assert!(orbit_alpha(0.6) > 0.1 && orbit_alpha(0.6) < 0.35);
    }

    #[test]
    fn motion_follows_the_option_and_the_theme() {
        use wraithgrid_themes::ThemeMotion as M;
        assert_eq!(super::factor("theme", M::On), 1.);
        assert_eq!(super::factor("theme", M::Reduced), 0.);
        assert_eq!(super::factor("theme", M::Off), 0.);
        assert_eq!(super::factor("faster", M::Off), 0.5);
        assert_eq!(super::factor("on", M::Off), 1.);
        assert_eq!(super::factor("off", M::On), 0.);
    }

    #[test]
    fn the_sweep_crosses_the_word_then_rests() {
        use super::sweep_at;
        // A fifth of the way in, the band's centre is mid-word.
        assert!((sweep_at(0.5, 0.2) - 1.).abs() < 1e-4);
        assert!(sweep_at(0.0, 0.2) < 0.1 && sweep_at(1.0, 0.2) < 0.1);
        // Half way, both copies of the band are off the word.
        for i in 0..=10 {
            assert_eq!(sweep_at(i as f32 / 10., 0.5), 0.);
        }
        // Never brighter than the band.
        for i in 0..=100 {
            let k = sweep_at(0.3, i as f32 / 100.);
            assert!((0. ..=1.).contains(&k));
        }
        // About's `ab-sweep` band is narrower: dark 0.3 words off its centre, where the
        // sidebar's is still lit.
        assert!((super::band_at(0.5, 0.2, 0.25) - 1.).abs() < 1e-4);
        assert_eq!(super::band_at(0.8, 0.2, 0.25), 0.);
        assert!(sweep_at(0.8, 0.2) > 0.);
    }

    #[test]
    fn a_change_is_counted_once() {
        let k = gpui_kit::SharedString::from("t-key");
        assert_eq!(super::track(&k, false), 0);
        assert_eq!(super::track(&k, false), 0);
        assert_eq!(super::track(&k, true), 1);
        assert_eq!(super::track(&k, true), 1);
        assert_eq!(super::track(&k, false), 2);
    }

    #[test]
    fn eases_run_from_0_to_1_like_css() {
        for f in [
            Box::new(ease_out()) as Box<dyn Fn(f32) -> f32>,
            Box::new(ui_ease()),
        ] {
            assert_eq!(f(0.), 0.);
            assert_eq!(f(1.), 1.);
            let mut last = 0.;
            for i in 1..100 {
                let y = f(i as f32 / 100.);
                assert!(y >= last - 1e-3, "monotonic");
                last = y;
            }
        }
        // ease-out is front-loaded: well past half way at a quarter of the time.
        assert!(ease_out()(0.25) > 0.6);
        // ui-ease (0.2, 0, 0, 1) starts slow and lands soft.
        assert!(ui_ease()(0.1) < 0.2 && ui_ease()(0.6) > 0.85);
    }

    /// GPUI lays out with the style before hover and paints with the hovered one: an element
    /// hidden by `visibility` that a hover shows gets painted without its layout and the app
    /// aborts ("must call prepaint before paint"). Hover may change opacity, never visibility.
    #[test]
    fn hover_never_toggles_visibility() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        let pat = regex_lite_free();
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    for (i, line) in text.lines().enumerate() {
                        assert!(!pat(line), "{}:{}: {line}", p.display(), i + 1);
                    }
                }
            }
        }
    }

    /// `hover(...|x| x.visible())`-like lines, without a regex dependency.
    fn regex_lite_free() -> impl Fn(&str) -> bool {
        |line: &str| {
            let hover = line.contains("hover(");
            let vis = [
                ".visible()",
                ".invisible()",
                ".flex()",
                ".block()",
                ".grid()",
            ]
            .iter()
            .any(|v| line.contains(&format!("| d{v}")) || line.contains(&format!("| s{v}")));
            hover && vis
        }
    }
}
