//! Chats, answers and plans as real documents (#204): Markdown rendered on device into PDF
//! and Word (.docx), with no cloud service, browser or office suite. Headings, lists, tables,
//! code blocks (monospace), links and images keep their shape. Pure: the app hands in the
//! markdown and a way to read the images it names.

pub mod docx;
pub mod model;
pub mod pdf;

use std::path::{Path, PathBuf};

/// Reads the bytes of an image the markdown names (`![alt](src)`); None leaves its alt text.
pub type Images<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Docx,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Pdf => "pdf",
            Format::Docx => "docx",
        }
    }
}

/// The document of `markdown` in `format`; `title` is the file's own title.
pub fn render(
    format: Format,
    title: &str,
    markdown: &str,
    images: &Images,
) -> Result<Vec<u8>, String> {
    let blocks = model::parse(markdown);
    match format {
        Format::Pdf => Ok(pdf::write(pdf::layout(&blocks, images), title)),
        Format::Docx => docx::write(&blocks, title, images),
    }
}

/// Images an answer can show: `data:` URLs, and files by path (absolute, `file://`, or
/// relative to `base`), 32 MB at most. Web images are not fetched: their alt text shows.
pub fn local_images(base: Option<PathBuf>) -> impl Fn(&str) -> Option<Vec<u8>> {
    move |src: &str| {
        let src = src.trim();
        if let Some(rest) = src.strip_prefix("data:") {
            use base64::Engine as _;
            let (_, data) = rest.split_once(";base64,")?;
            return base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .ok();
        }
        if src.contains("://") && !src.starts_with("file://") {
            return None;
        }
        let path = src.strip_prefix("file://").unwrap_or(src);
        let path = Path::new(path);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.as_ref()?.join(path)
        };
        let meta = std::fs::metadata(&path).ok()?;
        (meta.is_file() && meta.len() <= 32 * 1024 * 1024)
            .then(|| std::fs::read(&path).ok())
            .flatten()
    }
}

/// `<prefix>-<title slug>.<ext>`, or `<prefix>.<ext>` when the title leaves nothing (as the
/// plan's Markdown file is named).
pub fn file_name(prefix: &str, title: &str, ext: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.chars().count() >= 60 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("{prefix}.{ext}")
    } else {
        format!("{prefix}-{slug}.{ext}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files_from_the_title() {
        assert_eq!(
            file_name("answer", "Fix the N+1 in orders", "pdf"),
            "answer-fix-the-n-1-in-orders.pdf"
        );
        assert_eq!(file_name("chat", "  ", "docx"), "chat.docx");
    }

    #[test]
    fn reads_local_and_data_images_but_not_the_web() {
        let dir = std::env::temp_dir().join(format!("wg-docs-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"png").unwrap();
        let read = local_images(Some(dir.clone()));
        assert_eq!(read("a.png").as_deref(), Some(&b"png"[..]));
        let abs = dir.join("a.png").to_string_lossy().into_owned();
        assert_eq!(read(&abs).as_deref(), Some(&b"png"[..]));
        assert_eq!(read(&format!("file://{abs}")).as_deref(), Some(&b"png"[..]));
        assert_eq!(
            read("data:image/png;base64,cG5n").as_deref(),
            Some(&b"png"[..])
        );
        assert_eq!(read("https://example.com/a.png"), None);
        assert_eq!(read("missing.png"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Writes both documents of a sample to `$WG_DOCS_OUT` for a look in a viewer.
    #[test]
    fn sample_documents() {
        let Ok(out) = std::env::var("WG_DOCS_OUT") else {
            return;
        };
        let md = include_str!("../tests/sample.md");
        let base = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests"));
        for f in [Format::Pdf, Format::Docx] {
            let bytes = render(f, "Sample report", md, &local_images(base.clone())).unwrap();
            std::fs::write(Path::new(&out).join(format!("sample.{}", f.ext())), bytes).unwrap();
        }
    }
}
