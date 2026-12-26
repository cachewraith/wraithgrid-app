//! Files and images going into a chat message, ported from `src/main/chat/attach.ts` and
//! `images.ts`. Picked files: images are read and sent as images (the paths came from the
//! app's own dialog), everything else goes on as a path. The CLIs read PNG, JPEG, GIF and WebP;
//! any other kind becomes a PNG or JPEG first ([`to_image`]). Up to [`CHAT_ATTACH_MAX`] of them a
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

/// The kind the bytes are, whatever the name or the clipboard says.
fn kind_of(bytes: &[u8]) -> Option<ChatImageType> {
    Some(match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => ChatImageType::Png,
        image::ImageFormat::Jpeg => ChatImageType::Jpeg,
        image::ImageFormat::Gif => ChatImageType::Gif,
        image::ImageFormat::WebP => ChatImageType::Webp,
        _ => return None,
    })
}

/// Any image as one the CLIs can read: PNG, JPEG, GIF and WebP as [`fit_image`] has them, the
/// rest (BMP and TIFF from the Windows and Mac clipboards, SVG, ICO, …) turned into PNG, or JPEG
/// when that is too big. None when it can't be read, or stays too big.
pub fn to_image(bytes: Vec<u8>) -> Option<ChatImage> {
    if let Some(kind) = kind_of(&bytes) {
        return fit_image(bytes, kind);
    }
    if image::guess_format(&bytes).is_ok() {
        return encode(decode(&bytes)?, true);
    }
    encode(draw_svg(&bytes)?, true)
}

/// The computer's fonts, with a plain one for a drawing whose own font isn't here: without it
/// letters come from any font that has them, a symbol font too.
fn load_fonts(db: &mut resvg::usvg::fontdb::Database) {
    db.load_system_fonts();
    let first = |names: &[&str]| {
        let has = |n: &str| {
            db.faces()
                .any(|f| f.families.iter().any(|(name, _)| name == n))
        };
        names.iter().find(|n| has(n)).map(|n| n.to_string())
    };
    let sans = first(&[
        "Arial",
        "Helvetica",
        "Liberation Sans",
        "Noto Sans",
        "DejaVu Sans",
        "Segoe UI",
        "Adwaita Sans",
        "Cantarell",
    ]);
    let mono = first(&[
        "Consolas",
        "Menlo",
        "Liberation Mono",
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "Courier New",
    ]);
    if let Some(name) = sans {
        db.set_sans_serif_family(name.clone());
        db.set_serif_family(name);
    }
    if let Some(name) = mono {
        db.set_monospace_family(name);
    }
}

/// An SVG drawn at its own size, or up to [`SEND_SIDE`] when that is bigger. Files it links to
/// are not read.
fn draw_svg(bytes: &[u8]) -> Option<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options::default();
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if bytes.windows(5).any(|w| w == b"<text") {
        load_fonts(opt.fontdb_mut());
    }
    let tree = usvg::Tree::from_data(bytes, &opt).ok()?;
    let size = tree.size();
    let scale = (SEND_SIDE as f32 / size.width().max(size.height())).min(1.0);
    let side = |v: f32| ((v * scale).ceil() as u32).clamp(1, SEND_SIDE);
    let (w, h) = (side(size.width()), side(size.height()));
    let mut map = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut map.as_mut(),
    );
    let rgba = map
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    image::RgbaImage::from_raw(w, h, rgba).map(DynamicImage::ImageRgba8)
}

fn shrink(bytes: &[u8]) -> Option<ChatImage> {
    encode(decode(bytes)?, false)
}

/// The picture, turned upright.
fn decode(bytes: &[u8]) -> Option<DynamicImage> {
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
    // Some programs leave the fourth byte of a bitmap at 0: that isn't a see-through picture.
    if img.color().has_alpha() && image::guess_format(bytes).ok() == Some(image::ImageFormat::Bmp) {
        let rgba = img.to_rgba8();
        if rgba.pixels().all(|p| p.0[3] == 0) {
            img = DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8());
        }
    }
    Some(img)
}

/// Scaled down until it fits: PNG for one with transparency, or that was `sharp` (not a photo
/// format: a screenshot's text stays clean), else JPEG.
fn encode(img: DynamicImage, sharp: bool) -> Option<ChatImage> {
    let png = sharp || img.color().has_alpha();
    let mut side = SEND_SIDE;
    for _ in 0..5 {
        let scaled = if img.width().max(img.height()) > side {
            img.resize(side, side, image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        };
        if png {
            let mut out = io::Cursor::new(Vec::new());
            if eight_bit(&scaled)
                .write_to(&mut out, image::ImageFormat::Png)
                .is_ok()
            {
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

/// Eight bits a channel: all a CLI's model sees, and what PNG can always hold.
fn eight_bit(img: &DynamicImage) -> DynamicImage {
    if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.to_rgb8())
    }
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
        let ext = ext_of(p);
        let image = is_image_file(p)
            .then(|| {
                // Too big to read: a path, claude can still read it.
                if fs::metadata(p).ok()?.len() > READ_MAX {
                    return None;
                }
                if CONVERTED.contains(&ext.as_str()) {
                    return to_image(convert(p)?);
                }
                let bytes = fs::read(p).ok()?;
                match ChatImageType::from_ext(&ext) {
                    Some(t) if kind_of(&bytes).is_none() => fit_image(bytes, t),
                    _ => to_image(bytes),
                }
            })
            .flatten();
        match image {
            Some(img) => {
                out.images.push(img);
                // An SVG is code too: the agent may have to change it.
                if ext == ".svg" {
                    out.files.push(p.to_string_lossy().into_owned());
                }
            }
            None => out.files.push(p.to_string_lossy().into_owned()),
        }
    }
    out
}

/// Image files read here, besides [`ChatImageType::from_ext`]'s.
const READ: [&str; 13] = [
    ".jfif", ".jpe", ".bmp", ".dib", ".tif", ".tiff", ".ico", ".svg", ".pbm", ".pgm", ".ppm",
    ".pnm", ".qoi",
];
/// Image files a program of the computer turns into PNG ([`convert`]).
const CONVERTED: [&str; 3] = [".heic", ".heif", ".avif"];

/// An image by its name.
pub fn is_image_file(p: &Path) -> bool {
    let ext = ext_of(p);
    ChatImageType::from_ext(&ext).is_some()
        || READ.contains(&ext.as_str())
        || CONVERTED.contains(&ext.as_str())
}

/// HEIC and AVIF as PNG, through macOS's own `sips`, elsewhere ImageMagick when it is installed.
/// None without them: the file goes on as a path.
fn convert(p: &Path) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("beekumi-convert-{}", random_token()));
    private_dir(&dir).ok()?;
    let out = dir.join("image.png");
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = beekumi_process::background("/usr/bin/sips");
        c.args(["-s", "format", "png"]).arg(p).arg("--out");
        c
    } else {
        let mut c = beekumi_process::background("magick");
        c.arg(p).arg("-auto-orient");
        c
    };
    let done = cmd
        .arg(&out)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let png = done
        .is_ok_and(|s| s.success())
        .then(|| fs::read(&out).ok())
        .flatten();
    let _ = fs::remove_dir_all(&dir);
    png
}

/// The image files a copied text names, when it names nothing else: file managers on Linux give
/// a copied file as its path or `file://` address, one a line.
pub fn copied_images(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let path = match line.strip_prefix("file://") {
            Some(rest) => PathBuf::from(unescape(rest)),
            None => PathBuf::from(line),
        };
        if out.len() > CHAT_ATTACH_MAX * 5
            || !path.is_absolute()
            || !is_image_file(&path)
            || !path.is_file()
        {
            return Vec::new();
        }
        out.push(path);
    }
    out
}

/// `%20` and the like in a file address.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(c) => out.push(c),
            None => out.push(b[i]),
        }
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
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
    std::env::temp_dir().join("beekumi-chat-images")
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

#[cfg(test)]
mod kind_tests {
    use super::*;

    fn picture(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbImage::from_fn(60, 40, |x, _| image::Rgb([x as u8 * 4, 90, 30]));
        let mut img = DynamicImage::ImageRgb8(img);
        if format == image::ImageFormat::Ico {
            img = DynamicImage::ImageRgba8(img.to_rgba8());
        }
        let mut out = io::Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn read_back(img: &ChatImage) -> DynamicImage {
        image::load_from_memory(&STANDARD.decode(&img.data).unwrap()).unwrap()
    }

    #[test]
    fn every_kind_becomes_one_the_clis_read() {
        use image::ImageFormat as F;
        for (from, to) in [
            (F::Png, ChatImageType::Png),
            (F::Jpeg, ChatImageType::Jpeg),
            (F::Gif, ChatImageType::Gif),
            (F::WebP, ChatImageType::Webp),
            (F::Bmp, ChatImageType::Png),
            (F::Tiff, ChatImageType::Png),
            (F::Ico, ChatImageType::Png),
            (F::Pnm, ChatImageType::Png),
            (F::Qoi, ChatImageType::Png),
        ] {
            let img = to_image(picture(from)).unwrap_or_else(|| panic!("{from:?}"));
            assert_eq!(img.media_type, to, "{from:?}");
            let back = read_back(&img);
            assert_eq!((back.width(), back.height()), (60, 40), "{from:?}");
        }
        assert!(to_image(b"not an image".to_vec()).is_none());
        assert!(to_image(Vec::new()).is_none());
    }

    #[test]
    fn a_bitmap_with_an_empty_fourth_byte_is_not_see_through() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 0]));
        let mut bmp = io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let back = read_back(&to_image(bmp.into_inner()).unwrap()).to_rgba8();
        assert_eq!(back.get_pixel(4, 4).0, [200, 30, 30, 255]);
    }

    #[test]
    fn an_svg_is_drawn_and_reads_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.png");
        fs::write(&secret, picture(image::ImageFormat::Png)).unwrap();
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="1000"><rect width="2000" height="1000" fill="#f00"/><image href="{}" x="2000" width="2000" height="1000"/></svg>"##,
            secret.display()
        );
        let back = read_back(&to_image(svg.into_bytes()).unwrap()).to_rgba8();
        assert_eq!((back.width(), back.height()), (SEND_SIDE, 392));
        assert_eq!(back.get_pixel(100, 100).0, [255, 0, 0, 255]);
        assert_eq!(back.get_pixel(1200, 200).0[3], 0);
    }

    #[test]
    fn copied_files_are_images_only_when_all_are() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("my shot.bmp");
        let b = dir.path().join("b.png");
        let c = dir.path().join("notes.txt");
        for p in [&a, &b, &c] {
            fs::write(p, picture(image::ImageFormat::Bmp)).unwrap();
        }
        let url = format!("file://{}", a.display()).replace(' ', "%20");
        let text = format!("{url}\r\n{}\n", b.display());
        if cfg!(unix) {
            assert_eq!(copied_images(&text), vec![a.clone(), b.clone()]);
        }
        assert!(copied_images(&format!("{}\n{}", b.display(), c.display())).is_empty());
        assert!(copied_images("look at b.png").is_empty());
        assert!(copied_images("").is_empty());
        assert!(copied_images(&dir.path().join("gone.png").to_string_lossy()).is_empty());

        // Named PNG, really a bitmap: sent as what it is.
        let picked = read_picked(&[a, b, c]);
        assert_eq!((picked.images.len(), picked.files.len()), (2, 1));
        assert!(picked
            .images
            .iter()
            .all(|i| i.media_type == ChatImageType::Png && read_back(i).width() == 60));
    }
}
