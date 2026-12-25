//! Icons, drawn crisp. Every interface icon comes from one set (`icons_svg.rs`, Lucide at a
//! 1.5 stroke in 16×16, #291) and goes through GPUI's `svg()` element: rasterized at the exact pixel size and tinted with the
//! text colour, like text. They used to be SVG *images* declared at 64px, which GPUI draws
//! at twice that and then shrinks 8× into a 16px box: thin, jagged strokes.
//!
//! `AppAssets` serves each stroke body under `wg/s/<hash>.svg` (registered on first use) and
//! hands every other path to gpui-kit's bundled assets.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

use gpui_kit::*;

fn bodies() -> &'static Mutex<HashMap<String, String>> {
    static BODIES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    BODIES.get_or_init(Default::default)
}

/// The asset path of a stroke body, registered for `AppAssets`.
fn path_of(body: &str) -> SharedString {
    let mut h = DefaultHasher::new();
    body.hash(&mut h);
    let path = format!("wg/s/{:016x}.svg", h.finish());
    let mut map = bodies().lock().unwrap();
    if !map.contains_key(&path) {
        map.insert(
            path.clone(),
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
            ),
        );
    }
    path.into()
}

/// A stroke icon from its SVG body, at `size`, in `color`.
pub fn stroke(body: &str, size: impl Into<Length> + Clone, color: Hsla) -> Svg {
    svg()
        .path(path_of(body))
        .size(size)
        .flex_none()
        .text_color(color)
}

/// The icon called `name` (`icons_svg.rs`), at `size`, in `color`; None for an unknown name.
pub fn named(name: &str, size: impl Into<Length> + Clone, color: Hsla) -> Option<Svg> {
    crate::icons_svg::icon_body(name).map(|b| stroke(b, size, color))
}

/// [`named`] for names known to be in the set (tests check them); draws nothing otherwise.
pub fn named_or_blank(name: &str, size: impl Into<Length> + Clone, color: Hsla) -> Svg {
    stroke(
        crate::icons_svg::icon_body(name).unwrap_or_default(),
        size,
        color,
    )
}

pub struct AppAssets(gpui_kit::assets::Assets);

impl AppAssets {
    pub fn new() -> Self {
        AppAssets(gpui_kit::assets::Assets::new(""))
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("wg/s/") {
            let map = bodies().lock().unwrap();
            return Ok(map.get(path).map(|s| Cow::Owned(s.clone().into_bytes())));
        }
        self.0.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        self.0.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::{bodies, path_of};

    #[test]
    fn every_icon_is_valid_svg() {
        for name in crate::icons_svg::NAMES {
            let body = crate::icons_svg::icon_body(name).unwrap();
            let p = path_of(body);
            let svg = bodies().lock().unwrap().get(p.as_ref()).cloned().unwrap();
            assert!(
                usvg::Tree::from_str(&svg, &usvg::Options::default()).is_ok(),
                "{name}: {svg}"
            );
        }
    }

    /// A path goes on after `z` only with a command letter: a body mangled to `z-m8 7v3` still
    /// parses, and the rest of the icon is silently not drawn (7 icons were, before #291).
    #[test]
    fn no_icon_path_is_cut_short() {
        for name in crate::icons_svg::NAMES {
            let body = crate::icons_svg::icon_body(name).unwrap();
            for d in body
                .split(" d=\"")
                .skip(1)
                .filter_map(|x| x.split('"').next())
            {
                for (i, _) in d.match_indices(['z', 'Z']) {
                    let next = d[i + 1..].trim_start().chars().next();
                    assert!(next.is_none_or(|c| c.is_ascii_alphabetic()), "{name}: {d}");
                }
            }
        }
    }
}
