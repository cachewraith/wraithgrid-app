//! A screenshot as a tool's answer: small enough for the host's frame (4 MB) and for a model.

use std::io::Cursor;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat};

use super::Picture;

/// The longest side kept as it is, and what a larger one becomes.
const SIDE_MAX: u32 = 2000;
const SIDE: u32 = 1600;
const BYTES_MAX: usize = 2 * 1024 * 1024;

/// None when it isn't an image.
pub fn picture(png: &[u8]) -> Option<Picture> {
    let of = |mime: &str, bytes: &[u8]| Picture {
        mime: mime.into(),
        data: BASE64_STANDARD.encode(bytes),
    };
    let image = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
    let large = image.width().max(image.height()) > SIDE_MAX;
    if !large && png.len() <= BYTES_MAX {
        return Some(of("image/png", png));
    }
    let image = if large {
        image.thumbnail(SIDE, SIDE)
    } else {
        image
    };
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, ImageFormat::Png).ok()?;
    if out.get_ref().len() <= BYTES_MAX {
        return Some(of("image/png", out.get_ref()));
    }
    let mut jpeg = vec![];
    JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&DynamicImage::ImageRgb8(image.to_rgb8()))
        .ok()?;
    Some(of("image/jpeg", &jpeg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, noise: bool) -> Vec<u8> {
        let mut seed = 1u32;
        let i = image::RgbImage::from_fn(w, h, |_, _| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let b = if noise { seed.to_be_bytes() } else { [9; 4] };
            image::Rgb([b[0], b[1], b[2]])
        });
        let mut out = Cursor::new(vec![]);
        i.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_large_screenshot_is_made_to_fit() {
        let small = png(300, 200, false);
        let p = picture(&small).unwrap();
        assert_eq!(p.data, BASE64_STANDARD.encode(&small));
        // Noise doesn't compress: it ends as a JPEG, still under the frame's limit.
        let p = picture(&png(2400, 1500, true)).unwrap();
        assert_eq!(p.mime, "image/jpeg");
        assert!(p.data.len() < 3 * 1024 * 1024, "{}", p.data.len());
        let bytes = BASE64_STANDARD.decode(&p.data).unwrap();
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 1600);
        assert!(picture(b"no").is_none());
    }
}
