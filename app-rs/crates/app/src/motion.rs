//! The React app's motion, in GPUI (`styles/*.css` keyframes): the same eases and timings.
//! New chat rows rise (`chat-rise` 0.22s), pages rise (`refresh-rise`, `--ui-time` 180ms),
//! popovers and dialogs pop up (`pol-up` 0.2s, `pol-pop` 0.22s), menus fade in (`cm-in`
//! 110ms). Opacity and a few px of travel only; no scaling or bouncing (#25 "calm motion").

use std::time::Duration;

use gpui_kit::*;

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
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(ms)).with_easing(ease),
        move |el, t| el.opacity(t).relative().top(px(dy * (1. - t))),
    )
}

/// Wraps `child` so it rises in (pages, popovers, dialogs).
pub fn rise_in(child: impl IntoElement, id: impl Into<ElementId>, ms: u64, dy: f32) -> AnyElement {
    rise(div().child(child), id, ms, dy, ease_out()).into_any_element()
}

/// Wraps `child` so it fades in over `ms` (menus).
pub fn fade_in(child: impl IntoElement, id: impl Into<ElementId>, ms: u64) -> AnyElement {
    div()
        .child(child)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(ms)).with_easing(ease_out()),
            |el, t| el.opacity(t),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{ease_out, ui_ease};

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
