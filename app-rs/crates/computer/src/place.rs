//! Where things are (#289): an app's own coordinates against the screen's pixels. Password fields
//! are blacked out by these, so when the two don't fit together there is no picture.

/// In pixels; may lie partly outside.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn meets(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    /// The part inside a `w`×`h` picture.
    pub fn within(&self, w: i32, h: i32) -> Option<Rect> {
        let (x, y) = (self.x.max(0), self.y.max(0));
        let r = Rect::new(
            x,
            y,
            (self.x + self.w).min(w) - x,
            (self.y + self.h).min(h) - y,
        );
        (!r.is_empty()).then_some(r)
    }

    pub fn grown(&self, by: i32) -> Rect {
        Rect::new(self.x - by, self.y - by, self.w + 2 * by, self.h + 2 * by)
    }

    pub fn middle(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// From an app's coordinates to pixels in its window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map {
    scale: f64,
    dx: f64,
    dy: f64,
}

/// An app that draws its own shadow has a window larger than what it calls its window: by this
/// much on the left, right, top and bottom (`_GTK_FRAME_EXTENTS`).
pub type Shadow = [i32; 4];

const OFF: f64 = 3.0;

impl Map {
    /// `app`: the window as the app says; `real`: as the system says, both on the screen.
    /// `inside` when the app counts from its window's corner rather than the screen's. None
    /// when no scale makes them the same window.
    pub fn fit(app: Rect, real: Rect, shadow: Shadow, inside: bool) -> Option<Map> {
        if app.is_empty() || real.is_empty() {
            return None;
        }
        let [l, r, t, b] = shadow;
        let bare = Rect::new(real.x + l, real.y + t, real.w - l - r, real.h - t - b);
        [real, bare].into_iter().find_map(|win| {
            let scale = win.w as f64 / app.w as f64;
            let near = |a: f64, b: f64| (a - b).abs() <= OFF;
            if !(0.9..=4.1).contains(&scale) || !near(app.h as f64 * scale, win.h as f64) {
                return None;
            }
            // A size off by a pixel or two is rounding, not a scale.
            let scale = if (scale - scale.round()).abs() * app.w as f64 <= OFF {
                scale.round()
            } else {
                scale
            };
            let (ox, oy) = ((win.x - real.x) as f64, (win.y - real.y) as f64);
            if inside {
                return Some(Map {
                    scale,
                    dx: ox - app.x as f64 * scale,
                    dy: oy - app.y as f64 * scale,
                });
            }
            (near(app.x as f64 * scale, win.x as f64) && near(app.y as f64 * scale, win.y as f64))
                .then_some(Map {
                    scale,
                    dx: -real.x as f64,
                    dy: -real.y as f64,
                })
        })
    }

    pub fn put(&self, r: Rect) -> Rect {
        let x = (r.x as f64 * self.scale + self.dx).floor();
        let y = (r.y as f64 * self.scale + self.dy).floor();
        Rect::new(
            x as i32,
            y as i32,
            (r.w as f64 * self.scale).ceil() as i32,
            (r.h as f64 * self.scale).ceil() as i32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Shadow = [0; 4];

    #[test]
    fn plain_scaled_and_shadowed_windows_fit() {
        let field = Rect::new(112, 230, 50, 20);
        let real = Rect::new(100, 200, 400, 300);
        let m = Map::fit(real, real, NONE, false).unwrap();
        assert_eq!(m.put(field), Rect::new(12, 30, 50, 20));

        // Drawn at twice the size.
        let m = Map::fit(Rect::new(50, 100, 200, 150), real, NONE, false).unwrap();
        assert_eq!(m.put(Rect::new(56, 115, 25, 10)), Rect::new(12, 30, 50, 20));

        // Counted from its own corner, with a shadow of 26 around it.
        let m = Map::fit(Rect::new(0, 0, 348, 248), real, [26, 26, 20, 32], true).unwrap();
        assert_eq!(m.put(Rect::new(10, 10, 5, 5)), Rect::new(36, 30, 5, 5));
        // The same, on the screen's coordinates.
        let m = Map::fit(Rect::new(126, 220, 348, 248), real, [26, 26, 20, 32], false).unwrap();
        assert_eq!(m.put(Rect::new(136, 230, 5, 5)), Rect::new(36, 30, 5, 5));
    }

    #[test]
    fn what_does_not_fit_is_not_guessed() {
        let real = Rect::new(100, 200, 400, 300);
        for wrong in [
            Rect::new(100, 200, 400, 200),
            Rect::new(0, 0, 400, 300),
            Rect::new(100, 200, 0, 0),
            Rect::new(100, 200, 40, 30),
        ] {
            assert_eq!(Map::fit(wrong, real, NONE, false), None, "{wrong:?}");
        }
    }

    #[test]
    fn only_the_part_in_the_picture_counts() {
        assert_eq!(
            Rect::new(-5, 90, 20, 20).within(100, 100),
            Some(Rect::new(0, 90, 15, 10))
        );
        assert_eq!(Rect::new(100, 0, 5, 5).within(100, 100), None);
        assert!(Rect::new(0, 0, 10, 10).meets(&Rect::new(9, 9, 1, 1)));
        assert!(!Rect::new(0, 0, 10, 10).meets(&Rect::new(10, 0, 1, 1)));
    }
}
