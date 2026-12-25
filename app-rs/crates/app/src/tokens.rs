//! The design tokens every screen uses (#291, `docs/ui-291/TOKENS.md`): one 4px step for space,
//! five text sizes, three radii, three times. Sizes are CSS px at zoom 1; rows and controls
//! follow Density, radii follow Corners, times follow Animations (`motion::ms`).

use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::*;

/// One-line and two-line rows, times density.
pub const ROW: f32 = 28.;
pub const ROW2: f32 = 44.;
/// A button or field, and the larger one of dialogs and pages.
pub const CTL: f32 = 28.;
pub const CTL_L: f32 = 32.;
/// The status line.
pub const STATUS: f32 = 24.;
/// The icon rail.
pub const RAIL: f32 = 44.;

pub const TEXT_META: f32 = 12.;
pub const TEXT_UI: f32 = 13.;
pub const TEXT_BODY: f32 = 14.;
pub const TEXT_TITLE: f32 = 16.;
pub const TEXT_PAGE: f32 = 20.;

/// Controls; rows, buttons and menus; panels and dialogs (times corners: [`radius`]).
pub const R1: f32 = 4.;
pub const R2: f32 = 6.;
pub const R3: f32 = 10.;

/// Folds, tabs, the list sliding (ms).
pub const MID: u64 = 160;

/// Fills as alphas of the text colour: at rest or hovered, current or hovered, pressed.
pub const FILL: f32 = 0.06;
pub const FILL2: f32 = 0.105;
pub const PRESS: f32 = 0.15;

/// `--rs`: Appearance → Corners, else the theme's (f32 bits; 1).
static CORNERS: AtomicU32 = AtomicU32::new(0x3f80_0000);

pub fn set_corners(scale: f32) {
    CORNERS.store(scale.to_bits(), Ordering::Relaxed);
}

/// Settings → Zoom (f32 bits; 1).
static ZOOM: AtomicU32 = AtomicU32::new(0x3f80_0000);

pub fn set_zoom(scale: f32) {
    ZOOM.store(scale.to_bits(), Ordering::Relaxed);
}

pub fn zoom() -> f32 {
    f32::from_bits(ZOOM.load(Ordering::Relaxed))
}

/// CSS px as window px: `rems` for where only pixels will do.
pub fn cpx(v: f32) -> Pixels {
    px(v * zoom())
}

/// A radius token at the chosen corners.
pub fn radius(r: f32) -> Rems {
    rems(r * f32::from_bits(CORNERS.load(Ordering::Relaxed)) / 16.)
}

/// Controls; rows, buttons and menus; panels and dialogs, at the chosen corners.
pub fn r1() -> Rems {
    radius(R1)
}
pub fn r2() -> Rems {
    radius(R2)
}
pub fn r3() -> Rems {
    radius(R3)
}

/// `uiDensity` and `uiCorners` as scales; None keeps the theme's.
pub fn density_of(pref: &str) -> Option<f32> {
    match pref {
        "compact" => Some(0.85),
        "comfortable" => Some(1.),
        "spacious" => Some(1.15),
        _ => None,
    }
}

pub fn corners_of(pref: &str) -> Option<f32> {
    match pref {
        "small" => Some(0.6),
        "medium" => Some(1.),
        "large" => Some(1.4),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    #[test]
    fn every_density_and_corner_choice_has_a_scale() {
        for (key, of) in [
            ("uiDensity", super::density_of as fn(&str) -> Option<f32>),
            ("uiCorners", super::corners_of),
        ] {
            let known = wraithgrid_core::prefs::PREFS;
            let Some((_, wraithgrid_core::prefs::Pref::One(all))) =
                known.iter().find(|(k, _)| *k == key)
            else {
                panic!("{key} is a choice");
            };
            for v in all.iter() {
                assert_eq!(of(v).is_none(), *v == "theme", "{key}: {v}");
            }
        }
    }
}
