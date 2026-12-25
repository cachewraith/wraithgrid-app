//! One window's own pixels. Where a compositor keeps each window's picture, from that; else from
//! the screen, and only when nothing lies over the window: another app's pixels must not show.

use x11rb::connection::Connection as _;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};

use super::x11::{gone, X11};
use crate::place::Rect;
use crate::{Shot, Window};

/// Windows inside a window looked through for another program's.
const INNER: usize = 1_000;

impl X11 {
    pub(super) fn shoot(&self, w: &Window) -> Result<Shot, String> {
        let foreign = self.foreign_parts(w)?;
        let frame = self.frame_of(w.id)?;
        let kept = self.conn.generate_id().map_err(gone)?;
        let named = self
            .conn
            .composite_name_window_pixmap(frame, kept)
            .map_err(gone)?
            .check()
            .is_ok();
        let mut shot = if named {
            let at = self.at_in(w.id, frame);
            let r = at.and_then(|(x, y)| {
                let border = self.geometry(frame)?.border_width as i32;
                self.pixels(kept, x + border, y + border, w)
            });
            let _ = self.conn.free_pixmap(kept);
            r?
        } else {
            self.visible(w, frame)?
        };
        crate::view::black_out(&mut shot, &foreign);
        Ok(shot)
    }

    /// From the screen, when all of it is in view and stays so meanwhile.
    fn visible(&self, w: &Window, frame: xproto::Window) -> Result<Shot, String> {
        self.held_still(|| {
            let screen = &self.conn.setup().roots[self.screen];
            let (sw, sh) = (
                screen.width_in_pixels as i32,
                screen.height_in_pixels as i32,
            );
            if w.at.within(sw, sh) != Some(w.at) {
                return Err("No picture: part of the window is off the screen.".into());
            }
            if self.covered(w, frame)? {
                return Err(
                    "No picture: another window covers part of it. Read it instead, or ask the \
                     user to bring it to the front."
                        .into(),
                );
            }
            self.pixels(w.id, 0, 0, w)
        })
    }

    /// Something lies over the window, other than the sign.
    pub(super) fn covered(&self, w: &Window, frame: xproto::Window) -> Result<bool, String> {
        let all = self.children(self.root)?;
        let above = all.iter().skip_while(|c| **c != frame).skip(1);
        for c in above {
            let Some(a) = self.attributes(*c) else {
                continue;
            };
            if a.map_state != xproto::MapState::VIEWABLE
                || a.class == xproto::WindowClass::INPUT_ONLY
                || self.pid(*c) == Some(std::process::id()) && self.title(*c) == SIGN
            {
                continue;
            }
            let g = self.geometry(*c)?;
            let b = 2 * g.border_width as i32;
            let at = Rect::new(
                g.x.into(),
                g.y.into(),
                g.width as i32 + b,
                g.height as i32 + b,
            );
            if at.meets(&w.at) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Windows of other programs set into this one, in its pixels.
    fn foreign_parts(&self, w: &Window) -> Result<Vec<Rect>, String> {
        let (mut out, mut next, mut n) = (vec![], vec![w.id], 0);
        while let Some(p) = next.pop() {
            for c in self.children(p)? {
                n += 1;
                if n > INNER {
                    return Err("No picture: the window has too many parts to look through.".into());
                }
                let shown = self
                    .attributes(c)
                    .is_some_and(|a| a.map_state == xproto::MapState::VIEWABLE);
                if !shown {
                    continue;
                }
                if self.pid(c) == Some(w.pid) {
                    next.push(c);
                    continue;
                }
                let (x, y) = self.at_in(c, w.id)?;
                let g = self.geometry(c)?;
                out.push(Rect::new(x, y, g.width.into(), g.height.into()).grown(1));
            }
        }
        Ok(out)
    }

    fn pixels(&self, from: u32, x: i32, y: i32, w: &Window) -> Result<Shot, String> {
        const NO: &str = "The window's picture could not be taken.";
        let (ww, wh) = (w.at.w as usize, w.at.h as usize);
        let setup = self.conn.setup();
        let mut rgb = Vec::with_capacity(ww * wh * 3);
        // In parts: an answer has a largest size too.
        const ROWS: usize = 256;
        for top in (0..wh).step_by(ROWS) {
            let rows = ROWS.min(wh - top);
            let r = self
                .conn
                .get_image(
                    xproto::ImageFormat::Z_PIXMAP,
                    from,
                    x as i16,
                    (y + top as i32) as i16,
                    ww as u16,
                    rows as u16,
                    !0,
                )
                .map_err(gone)?
                .reply()
                .map_err(|_| NO)?;
            let four = setup
                .pixmap_formats
                .iter()
                .any(|f| f.depth == r.depth && f.bits_per_pixel == 32);
            if !four || !matches!(r.depth, 24 | 32) || r.data.len() < ww * rows * 4 {
                return Err("The window's picture has a format Wraithgrid can't read.".into());
            }
            let msb = setup.image_byte_order == xproto::ImageOrder::MSB_FIRST;
            rgb.extend(
                r.data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .take(ww * rows)
                    .flat_map(|p| {
                        if msb {
                            [p[1], p[2], p[3]]
                        } else {
                            [p[2], p[1], p[0]]
                        }
                    }),
            );
        }
        Ok(Shot {
            w: ww as u32,
            h: wh as u32,
            rgb,
        })
    }
}

/// The sign's own name (`watch`).
const SIGN: &str = "Wraithgrid computer use";
