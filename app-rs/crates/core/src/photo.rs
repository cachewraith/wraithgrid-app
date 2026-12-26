//! A profile picture's crop step (#247, `photo-crop.ts` + `ProfileDialog.tsx` in 2.16): where
//! the picture sits in the round frame, kept so it always covers it, and the 256 × 256 JPEG
//! (quality 0.9) that is uploaded instead of the file the user picked. Offsets are fractions of
//! the frame, as in 2.16. The window only draws; decoding, cropping, scaling and encoding live
//! here so they can be tested.

use std::io::Cursor;
use wraithgrid_i18n::{mark, tr};

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder as _, ImageReader, Limits, RgbImage};

/// The uploaded picture's side, px (`PHOTO_SIZE`).
pub const PHOTO_SIZE: u32 = 256;
/// The most the picture can be zoomed in (`ZOOM_MAX`).
pub const ZOOM_MAX: f32 = 4.0;
/// `canvas.toDataURL('image/jpeg', 0.9)`.
pub const JPEG_QUALITY: u8 = 90;
/// The crop frame's side on screen, CSS px (`FRAME`).
pub const FRAME: f32 = 240.0;
/// One arrow key moves the picture this much of the frame.
pub const KEY_STEP: f32 = 0.02;
/// The wheel zooms by its delta (CSS px) over this (`zoom - deltaY / 500`).
pub const WHEEL_PER_ZOOM: f32 = 500.0;
/// A wheel "line" in CSS px: a notch is 3 lines in GPUI and about 100px in a browser.
pub const WHEEL_LINE: f32 = 100.0 / 3.0;
/// What the dialog says when the file isn't a picture it can decode.
pub const UNREADABLE: &str = mark!("That image could not be read. Try another.");

/// The working copy's shorter side: at [`ZOOM_MAX`] the output still has one source pixel per
/// output pixel, and the frame stays sharp at 2× scale.
const WORK_SHORT: u32 = PHOTO_SIZE * ZOOM_MAX as u32;
/// The working copy's longer side at most (a very long panorama gets a shorter short side).
const WORK_LONG: u32 = 4096;
/// Larger than this a side is refused before decoding (a few bytes can claim a huge image).
const DECODE_SIDE_MAX: u32 = 16_384;
/// The most memory one decode may take.
const DECODE_ALLOC_MAX: u64 = 512 * 1024 * 1024;

/// Where the picture sits: `zoom` 1 = its shorter side fills the frame; `x`/`y` move it by
/// fractions of the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Crop {
            zoom: 1.0,
            x: 0.0,
            y: 0.0,
        }
    }
}

impl Crop {
    /// Kept so the picture covers the frame (`clampCrop`): zoom 1…[`ZOOM_MAX`], offsets no
    /// further than the picture reaches past the frame's edge.
    pub fn clamp(self, width: u32, height: u32) -> Crop {
        let zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.0, ZOOM_MAX)
        } else {
            1.0
        };
        let short = width.min(height).max(1) as f32;
        let reach = |side: u32| ((side as f32 / short * zoom - 1.0) / 2.0).max(0.0);
        let within = |v: f32, max: f32| {
            if v.is_finite() {
                v.clamp(-max, max)
            } else {
                0.0
            }
        };
        Crop {
            zoom,
            x: within(self.x, reach(width)),
            y: within(self.y, reach(height)),
        }
    }

    /// Moved by `dx`/`dy` fractions of the frame, then clamped.
    pub fn moved(self, dx: f32, dy: f32, width: u32, height: u32) -> Crop {
        Crop {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
        .clamp(width, height)
    }

    /// At `zoom`, then clamped.
    pub fn zoomed(self, zoom: f32, width: u32, height: u32) -> Crop {
        Crop { zoom, ..self }.clamp(width, height)
    }

    /// The wheel turned by `dy` CSS px (positive = towards the user, as GPUI reports it: zooms in).
    pub fn wheeled(self, dy: f32, width: u32, height: u32) -> Crop {
        self.zoomed(self.zoom + dy / WHEEL_PER_ZOOM, width, height)
    }

    /// An arrow key (`left`, `right`, `up`, `down`), or None for any other key.
    pub fn nudged(self, key: &str, width: u32, height: u32) -> Option<Crop> {
        let (dx, dy) = match key {
            "left" => (-1.0, 0.0),
            "right" => (1.0, 0.0),
            "up" => (0.0, -1.0),
            "down" => (0.0, 1.0),
            _ => return None,
        };
        Some(self.moved(dx * KEY_STEP, dy * KEY_STEP, width, height))
    }
}

/// Where a `width` × `height` picture is drawn in an `n` × `n` frame (`drawCrop`): left, top,
/// width, height in the frame's units. Left/top are ≤ 0 and the far edges ≥ `n` once clamped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub fn placement(c: Crop, width: u32, height: u32, n: f32) -> Placement {
    let k = n * c.zoom / width.min(height).max(1) as f32;
    let (w, h) = (width as f32 * k, height as f32 * k);
    Placement {
        left: (n - w) / 2.0 + c.x * n,
        top: (n - h) / 2.0 + c.y * n,
        width: w,
        height: h,
    }
}

/// The square of the picture the frame shows, in its pixels: left, top, side, kept inside it.
pub fn source_square(c: Crop, width: u32, height: u32) -> (u32, u32, u32) {
    let c = c.clamp(width, height);
    let p = placement(c, width, height, 1.0);
    let k = p.width / width.max(1) as f32;
    let side = ((1.0 / k).round() as u32).clamp(1, width.min(height).max(1));
    let at = |v: f32, len: u32| ((v / k).round().max(0.0) as u32).min(len.saturating_sub(side));
    (at(-p.left, width), at(-p.top, height), side)
}

/// A picked picture, decoded, turned upright, laid over white (`drawCrop` fills white first)
/// and scaled down to a working copy.
#[derive(Clone)]
pub struct Picture {
    image: RgbImage,
}

impl Picture {
    /// The picture in `bytes` (PNG, JPEG or WebP), or [`UNREADABLE`] when it doesn't decode or
    /// has no pixels.
    pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| tr(UNREADABLE).to_string())?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(DECODE_SIDE_MAX);
        limits.max_image_height = Some(DECODE_SIDE_MAX);
        limits.max_alloc = Some(DECODE_ALLOC_MAX);
        reader.limits(limits);
        let mut decoder = reader
            .into_decoder()
            .map_err(|_| tr(UNREADABLE).to_string())?;
        let orientation = decoder.orientation().ok();
        let mut img =
            DynamicImage::from_decoder(decoder).map_err(|_| tr(UNREADABLE).to_string())?;
        if img.width() == 0 || img.height() == 0 {
            return Err(tr(UNREADABLE).into());
        }
        if let Some(o) = orientation {
            img.apply_orientation(o);
        }
        let (w, h) = work_size(img.width(), img.height());
        if (w, h) != (img.width(), img.height()) {
            img = img.resize_exact(w, h, FilterType::Lanczos3);
        }
        Ok(Picture {
            image: on_white(&img),
        })
    }

    pub fn width(&self) -> u32 {
        self.image.width()
    }

    pub fn height(&self) -> u32 {
        self.image.height()
    }

    /// The working copy as a JPEG, for the window to draw in the frame.
    pub fn preview_jpeg(&self) -> Result<Vec<u8>, String> {
        jpeg(&self.image, 95)
    }

    /// What is uploaded: the frame's square at [`PHOTO_SIZE`] px, a JPEG at [`JPEG_QUALITY`].
    pub fn crop_jpeg(&self, c: Crop) -> Result<Vec<u8>, String> {
        let (x, y, side) = source_square(c, self.width(), self.height());
        let square = image::imageops::crop_imm(&self.image, x, y, side, side).to_image();
        let out = image::imageops::resize(&square, PHOTO_SIZE, PHOTO_SIZE, FilterType::Lanczos3);
        jpeg(&out, JPEG_QUALITY)
    }
}

/// The working copy's size: the shorter side at most [`WORK_SHORT`], the longer at most
/// [`WORK_LONG`], the shape kept (each side at least 1 px).
fn work_size(width: u32, height: u32) -> (u32, u32) {
    let (short, long) = (width.min(height) as f64, width.max(height) as f64);
    let k = (WORK_SHORT as f64 / short)
        .min(WORK_LONG as f64 / long)
        .min(1.0);
    let side = |v: u32| ((v as f64 * k).round() as u32).max(1);
    (side(width), side(height))
}

/// RGB with any transparency laid over white.
fn on_white(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

fn jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    img.write_with_encoder(enc).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// A PNG, left half red and right half blue (or top/bottom when `tall`).
    fn halves(width: u32, height: u32, tall: bool) -> Vec<u8> {
        let img = RgbImage::from_fn(width, height, |x, y| {
            let first = if tall { y < height / 2 } else { x < width / 2 };
            if first {
                image::Rgb([220, 20, 20])
            } else {
                image::Rgb([20, 20, 220])
            }
        });
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn decode_out(jpeg: &[u8]) -> RgbImage {
        assert_eq!(&jpeg[..3], &[0xff, 0xd8, 0xff], "a JPEG");
        image::load_from_memory(jpeg).unwrap().to_rgb8()
    }

    #[test]
    fn clamp_keeps_the_frame_covered() {
        // 400 × 200 at zoom 1: 2× the frame wide, so it may move half a frame either way.
        let c = Crop {
            zoom: 1.0,
            x: 5.0,
            y: 5.0,
        }
        .clamp(400, 200);
        assert!(close(c.x, 0.5) && close(c.y, 0.0), "{c:?}");
        let c = Crop {
            zoom: 2.0,
            x: -5.0,
            y: 5.0,
        }
        .clamp(400, 200);
        assert!(close(c.x, -1.5) && close(c.y, 0.5), "{c:?}");
        // Zoom stays 1…4; junk becomes the default.
        assert!(close(
            Crop {
                zoom: 0.2,
                ..Crop::default()
            }
            .clamp(10, 10)
            .zoom,
            1.0
        ));
        assert!(close(
            Crop {
                zoom: 9.0,
                ..Crop::default()
            }
            .clamp(10, 10)
            .zoom,
            ZOOM_MAX
        ));
        let junk = Crop {
            zoom: f32::NAN,
            x: f32::INFINITY,
            y: f32::NAN,
        }
        .clamp(10, 10);
        assert_eq!(junk, Crop::default());
        // A zero-size picture doesn't divide by zero.
        assert_eq!(Crop::default().clamp(0, 0), Crop::default());
    }

    #[test]
    fn keys_wheel_and_moves() {
        let c = Crop::default();
        assert!(c.nudged("enter", 400, 200).is_none());
        let r = c.nudged("right", 400, 200).unwrap();
        assert!(close(r.x, KEY_STEP) && close(r.y, 0.0));
        // A square at zoom 1 has nowhere to move.
        assert_eq!(c.nudged("down", 100, 100).unwrap(), c);
        // A wheel notch (3 lines) zooms by 0.2; it never zooms out past 1.
        assert!(close(c.wheeled(3.0 * WHEEL_LINE, 10, 10).zoom, 1.2));
        assert!(close(c.wheeled(-3.0 * WHEEL_LINE, 10, 10).zoom, 1.0));
        // Zooming back out pulls an offset back inside.
        let far = Crop {
            zoom: 3.0,
            x: 1.0,
            y: 0.0,
        }
        .clamp(100, 100);
        assert!(close(far.zoomed(1.0, 100, 100).x, 0.0));
        let m = c.moved(0.1, 0.0, 400, 200);
        assert!(close(m.x, 0.1));
    }

    #[test]
    fn placement_matches_draw_crop() {
        // 400 × 200 in a 240 frame at zoom 1: 480 × 240, centred.
        let p = placement(Crop::default(), 400, 200, FRAME);
        assert!(close(p.left, -120.0) && close(p.top, 0.0), "{p:?}");
        assert!(close(p.width, 480.0) && close(p.height, 240.0), "{p:?}");
        let p = placement(
            Crop {
                zoom: 2.0,
                x: 0.25,
                y: -0.1,
            },
            100,
            100,
            100.0,
        );
        assert!(close(p.left, -25.0) && close(p.top, -60.0) && close(p.width, 200.0));
    }

    #[test]
    fn source_square_is_what_the_frame_shows() {
        assert_eq!(source_square(Crop::default(), 400, 200), (100, 0, 200));
        // Moved all the way right: the picture's left edge.
        let left = Crop {
            zoom: 1.0,
            x: 1.0,
            y: 0.0,
        };
        assert_eq!(source_square(left, 400, 200), (0, 0, 200));
        let right = Crop {
            zoom: 1.0,
            x: -1.0,
            y: 0.0,
        };
        assert_eq!(source_square(right, 400, 200), (200, 0, 200));
        // Zoom 4 shows a quarter of the shorter side, centred.
        assert_eq!(
            source_square(
                Crop {
                    zoom: 4.0,
                    ..Crop::default()
                },
                400,
                200
            ),
            (175, 75, 50)
        );
        assert_eq!(source_square(Crop::default(), 0, 0), (0, 0, 1));
    }

    #[test]
    fn a_wide_photo_becomes_a_256_jpeg_of_the_chosen_part() {
        let pic = Picture::decode(&halves(400, 200, false)).unwrap();
        assert_eq!((pic.width(), pic.height()), (400, 200));
        // Moved right as far as it goes: the frame shows the red left half.
        let out = decode_out(
            &pic.crop_jpeg(Crop {
                zoom: 1.0,
                x: 1.0,
                y: 0.0,
            })
            .unwrap(),
        );
        assert_eq!(out.dimensions(), (PHOTO_SIZE, PHOTO_SIZE));
        let p = out.get_pixel(128, 128).0;
        assert!(p[0] > 180 && p[2] < 60, "red, got {p:?}");
        // Centred: half red, half blue.
        let out = decode_out(&pic.crop_jpeg(Crop::default()).unwrap());
        let (l, r) = (out.get_pixel(40, 128).0, out.get_pixel(215, 128).0);
        assert!(l[0] > 180 && r[2] > 180, "{l:?} {r:?}");
    }

    #[test]
    fn a_tall_photo_crops_too() {
        let pic = Picture::decode(&halves(120, 300, true)).unwrap();
        let out = decode_out(
            &pic.crop_jpeg(Crop {
                zoom: 1.0,
                x: 0.0,
                y: -9.0,
            })
            .unwrap(),
        );
        assert_eq!(out.dimensions(), (PHOTO_SIZE, PHOTO_SIZE));
        let p = out.get_pixel(128, 128).0;
        assert!(p[2] > 180 && p[0] < 60, "the blue bottom, got {p:?}");
    }

    #[test]
    fn a_big_photo_is_scaled_to_the_working_size() {
        let pic = Picture::decode(&halves(3000, 2000, false)).unwrap();
        assert_eq!((pic.width(), pic.height()), (1536, 1024));
        assert_eq!(work_size(1000, 20_000), (205, 4096));
        assert_eq!(work_size(10, 10), (10, 10));
        let preview = pic.preview_jpeg().unwrap();
        assert_eq!(decode_out(&preview).dimensions(), (1536, 1024));
    }

    #[test]
    fn transparency_goes_over_white() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let pic = Picture::decode(&png.into_inner()).unwrap();
        let out = decode_out(&pic.crop_jpeg(Crop::default()).unwrap());
        let p = out.get_pixel(128, 128).0;
        assert!(p.iter().all(|&c| c > 245), "white, got {p:?}");
    }

    #[test]
    fn unreadable_files_are_refused() {
        let png = halves(40, 20, false);
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"not an image at all".to_vec(),
            // A PNG cut short, and a PNG signature on junk.
            png[..png.len() / 2].to_vec(),
            [&png[..8], b"garbage garbage garbage".as_slice()].concat(),
            // JPEG and WebP magic with nothing behind it.
            vec![0xff, 0xd8, 0xff, 0xe0, 0, 0],
            b"RIFF\0\0\0\0WEBPVP8 ".to_vec(),
        ];
        for bytes in cases {
            assert_eq!(
                Picture::decode(&bytes).err().as_deref(),
                Some(UNREADABLE),
                "{:?}",
                &bytes[..bytes.len().min(12)]
            );
        }
    }

    /// A PNG whose header claims `width` × `height`, its checksum fixed so only the size is wrong.
    fn png_claiming(width: u32, height: u32) -> Vec<u8> {
        let mut png = halves(4, 4, false);
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        let crc = png[12..29].iter().fold(!0u32, |mut c, &b| {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    (c >> 1) ^ 0xedb8_8320
                } else {
                    c >> 1
                };
            }
            c
        });
        png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        png
    }

    #[test]
    fn a_zero_or_huge_size_is_refused() {
        // The checksum helper is right: the real size still decodes.
        assert!(Picture::decode(&png_claiming(4, 4)).is_ok());
        for (w, h) in [(0, 0), (0, 4), (100_000, 100_000), (40_000, 2)] {
            assert_eq!(
                Picture::decode(&png_claiming(w, h)).err().as_deref(),
                Some(UNREADABLE),
                "{w} × {h}"
            );
        }
    }
}
