//! Files and images going into a chat message, ported from `src/main/chat/attach.ts` and
//! `images.ts`. Picked files: images are read and sent as images (the paths came from the
//! app's own dialog), everything else goes on as a path. Up to [`CHAT_ATTACH_MAX`] of them a
//! message; a large image is scaled down and re-encoded first ([`fit_image`], #206) so twenty
//! photos still fit what the CLIs pass on. A sent image is saved once per chat, named by its
//! content ([`store_image`]); CLIs that read images from a file (agy's `@path`, codex's
//! localImage) take it from there. Images without a saved file still go through a private temp
//! folder whose files older than a day go the next time.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageDecoder as _, ImageReader};
use sha2::{Digest as _, Sha256};

use crate::json::random_token;
use crate::types::{ChatImage, ChatImageType, ChatPickResult, CHAT_ATTACH_MAX};

/// The extension of a path, lower case with the dot (`path.extname(p).toLowerCase()`).
fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// Base64 characters one sent image may take (about 750 KB of image). Twenty of them stay well
/// under the 32 MB a Claude request may be, and under what codex and agy pass on.
pub const SEND_IMAGE_MAX: usize = 1_000_000;
/// An image whose longer side is past this is scaled down: Claude takes at most 2000 px a side
/// once a request holds more than 20 images, and scales anything past 1568 px down itself.
pub const SEND_SIDE_MAX: u32 = 2000;
/// The longer side a scaled-down image gets.
pub const SEND_SIDE: u32 = 1568;
/// An image file bigger than this is not read: it goes on as a path.
const READ_MAX: u64 = 64 * 1024 * 1024;

fn b64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// The image as it is sent (#206): as it came when it is small enough, else turned upright,
/// scaled to [`SEND_SIDE`] and re-encoded (PNG while that fits and it has transparency, else
/// JPEG) until it fits [`SEND_IMAGE_MAX`]. None when it is too big and doesn't decode.
pub fn fit_image(bytes: Vec<u8>, media_type: ChatImageType) -> Option<ChatImage> {
    let dims = ImageReader::new(io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok());
    let small = b64_len(bytes.len()) <= SEND_IMAGE_MAX;
    if small && dims.is_none_or(|(w, h)| w.max(h) <= SEND_SIDE_MAX) {
        return Some(ChatImage {
            media_type,
            data: STANDARD.encode(bytes),
            path: None,
        });
    }
    shrink(&bytes)
}

fn shrink(bytes: &[u8]) -> Option<ChatImage> {
    let mut decoder = ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let alpha = img.color().has_alpha();
    let mut side = SEND_SIDE;
    for _ in 0..5 {
        let scaled = if img.width().max(img.height()) > side {
            img.resize(side, side, image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        };
        if alpha {
            let mut out = io::Cursor::new(Vec::new());
            if scaled.write_to(&mut out, image::ImageFormat::Png).is_ok() {
                let out = out.into_inner();
                if b64_len(out.len()) <= SEND_IMAGE_MAX {
                    return Some(ChatImage {
                        media_type: ChatImageType::Png,
                        data: STANDARD.encode(out),
                        path: None,
                    });
                }
            }
        }
        let rgb = flatten(&scaled);
        for quality in [85, 70] {
            let mut out = Vec::new();
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            if rgb.write_with_encoder(enc).is_ok() && b64_len(out.len()) <= SEND_IMAGE_MAX {
                return Some(ChatImage {
                    media_type: ChatImageType::Jpeg,
                    data: STANDARD.encode(out),
                    path: None,
                });
            }
        }
        side = side * 3 / 4;
    }
    None
}

/// RGB with any transparency laid over white (JPEG has none).
fn flatten(img: &DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// What the attach picker gave, split into images to send as images and paths.
pub fn read_picked(paths: &[PathBuf]) -> ChatPickResult {
    read_picked_into(paths, CHAT_ATTACH_MAX)
}

/// [`read_picked`] with room for `room` more attachments: the rest are counted in `left_out`.
pub fn read_picked_into(paths: &[PathBuf], room: usize) -> ChatPickResult {
    let mut out = ChatPickResult::default();
    for p in paths {
        if out.images.len() + out.files.len() >= room {
            out.left_out += 1;
            continue;
        }
        let image = ChatImageType::from_ext(&ext_of(p)).and_then(|media_type| {
            // Too big to read: a path, claude can still read it.
            if fs::metadata(p).ok()?.len() > READ_MAX {
                return None;
            }
            fit_image(fs::read(p).ok()?, media_type)
        });
        match image {
            Some(img) => out.images.push(img),
            None => out.files.push(p.to_string_lossy().into_owned()),
        }
    }
    out
}

fn ext_for(t: ChatImageType) -> &'static str {
    match t {
        ChatImageType::Png => ".png",
        ChatImageType::Jpeg => ".jpg",
        ChatImageType::Gif => ".gif",
        ChatImageType::Webp => ".webp",
    }
}

pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Saves an image in the chat's own folder (`views::attachments_dir`), named by its content:
/// the same image again is the same file, not a copy (#206). Returns its path.
pub fn store_image(dir: &Path, img: &ChatImage) -> io::Result<PathBuf> {
    let bytes = STANDARD
        .decode(&img.data)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let hash = Sha256::digest(&bytes);
    let name: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    let file = dir.join(format!("{name}{}", ext_for(img.media_type)));
    if fs::metadata(&file).is_ok_and(|m| m.len() == bytes.len() as u64) {
        return Ok(file);
    }
    private_dir(dir)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", random_token()));
    write_private(&tmp, &bytes)?;
    fs::rename(&tmp, &file).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(file)
}

/// Saves each image that has no saved file yet in `dir`, and notes the path on it. One that
/// can't be written keeps none (it still goes, through a temp copy where a CLI needs a file).
pub fn store_images(dir: &Path, images: &mut [ChatImage]) {
    for img in images {
        if img.path.as_deref().is_some_and(|p| Path::new(p).is_file()) {
            continue;
        }
        img.path = store_image(dir, img)
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
    }
}

/// The images as files, in order, for a CLI that reads them from disk: the saved file when
/// there is one, else a temp copy ([`save_chat_images`]). One that can't be written is left out.
pub fn image_files(images: &[ChatImage], now: i64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for img in images {
        match img.path.as_deref().map(PathBuf::from) {
            Some(p) if p.is_file() => out.push(p),
            _ => {
                if let Ok(mut saved) =
                    save_chat_images(std::slice::from_ref(img), &chat_images_dir(), now)
                {
                    out.append(&mut saved);
                }
            }
        }
    }
    out
}

const KEEP_MS: i64 = 24 * 60 * 60 * 1000;

/// The default folder for [`save_chat_images`].
pub fn chat_images_dir() -> PathBuf {
    std::env::temp_dir().join("wraithgrid-chat-images")
}

/// Writes each image to a file in `dir` and returns their paths, in order. `now` is ms.
pub fn save_chat_images(images: &[ChatImage], dir: &Path, now: i64) -> io::Result<Vec<PathBuf>> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    private_dir(dir)?;
    for entry in fs::read_dir(dir)?.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|d| now - d.as_millis() as i64 > KEEP_MS);
        if old {
            // Gone already is fine.
            let _ = fs::remove_file(entry.path());
        }
    }
    images
        .iter()
        .enumerate()
        .map(|(i, img)| {
            let file = dir.join(format!(
                "img-{now}-{i}-{}{}",
                random_token(),
                ext_for(img.media_type)
            ));
            let bytes = STANDARD
                .decode(&img.data)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            write_private(&file, &bytes)?;
            Ok(file)
        })
        .collect()
}

/// Writes a file only its owner can read.
fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    io::Write::write_all(&mut opts.open(file)?, bytes)
}

/// Longest side of a sent image's thumbnail, in pixels.
const THUMB_SIDE: u32 = 320;

/// A sent image's thumbnail as a data URL for the saved view (#50): scaled to fit
/// [`THUMB_SIDE`], as PNG when it has transparency, else as JPEG (a photo's PNG thumbnail is
/// ten times the size, and 20 a message fill the saved view, #206); None when it doesn't
/// decode or comes out too big to keep.
pub fn thumb_data_url(img: &ChatImage) -> Option<String> {
    let bytes = STANDARD.decode(&img.data).ok()?;
    let decoded = image::load_from_memory(&bytes).ok()?;
    let small = if decoded.width() > THUMB_SIDE || decoded.height() > THUMB_SIDE {
        decoded.thumbnail(THUMB_SIDE, THUMB_SIDE)
    } else {
        decoded
    };
    let mut out = io::Cursor::new(Vec::new());
    let kind = if small.color().has_alpha() {
        small.write_to(&mut out, image::ImageFormat::Png).ok()?;
        "png"
    } else {
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
        small.to_rgb8().write_with_encoder(enc).ok()?;
        "jpeg"
    };
    let url = format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(out.into_inner())
    );
    crate::thread::valid_thumbs(&serde_json::json!([url.clone()])).map(|_| url)
}

#[cfg(test)]
mod thumb_tests {
    use super::*;

    #[test]
    fn thumbnails_fit_and_are_kept() {
        let big = image::RgbImage::from_pixel(800, 400, image::Rgb([200, 30, 30]));
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(big)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let img = ChatImage {
            media_type: ChatImageType::Png,
            data: STANDARD.encode(png.into_inner()),
            path: None,
        };
        let url = thumb_data_url(&img).expect("a thumbnail");
        // No transparency: JPEG, small.
        let data = STANDARD
            .decode(url.trim_start_matches("data:image/jpeg;base64,"))
            .unwrap();
        let small = image::load_from_memory(&data).unwrap();
        assert_eq!((small.width(), small.height()), (320, 160));
        let clear = image::RgbaImage::from_pixel(100, 50, image::Rgba([0, 0, 0, 0]));
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(clear)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let url = thumb_data_url(&ChatImage {
            media_type: ChatImageType::Png,
            data: STANDARD.encode(png.into_inner()),
            path: None,
        })
        .unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(thumb_data_url(&ChatImage {
            media_type: ChatImageType::Png,
            data: "bm90IGFuIGltYWdl".into(),
            path: None,
        })
        .is_none());
    }
}
