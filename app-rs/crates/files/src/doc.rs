//! A file opened in the Files tab: what kind it is (big and binary ones are said, not loaded),
//! whether it changed on disk since, and saving it without ever writing over a change the user
//! has not seen or through a link out of the project unasked.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use wraithgrid_i18n::t;

use crate::place;
use crate::text::{self, Encoding, Format};

/// Text past this is not opened; as is text with one very long line (minified code), which no
/// editor lays out smoothly.
pub const TEXT_MAX: u64 = 2 * 1024 * 1024;
pub const LINE_MAX: usize = 20_000;
pub const IMAGE_MAX: u64 = 30 * 1024 * 1024;
/// Pixels of an image (decoded it takes 4 bytes each).
const PIXELS_MAX: u64 = 60_000_000;

/// What a file looked like when it was read: another one means "look again".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    /// Unix: also when its metadata changed, so a restored time doesn't hide an edit.
    changed: (i64, i64),
}

impl Stamp {
    fn of(m: &fs::Metadata) -> Stamp {
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            (m.ctime(), m.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = (0, 0);
        Stamp {
            len: m.len(),
            modified: m.modified().ok(),
            changed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Ico,
    Svg,
}

#[derive(Debug, Clone)]
pub enum Body {
    Text {
        text: String,
        format: Format,
        /// The bytes it was read from: what the file on disk is held against.
        base: Arc<Vec<u8>>,
        /// An SVG: its picture can be shown too.
        svg: bool,
    },
    Image {
        kind: ImageKind,
        bytes: Arc<Vec<u8>>,
        size: (u32, u32),
    },
    Pdf,
    /// Not shown, and why.
    Not(NotShown),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotShown {
    Binary,
    Big,
    LongLines,
    BigImage,
    /// A device, a pipe, a socket.
    NoFile,
}

impl NotShown {
    pub fn why(self) -> &'static str {
        match self {
            NotShown::Binary => t!("This is a binary file."),
            NotShown::Big => t!("This file is too big to show here (over 2 MB)."),
            NotShown::LongLines => t!("This file has lines too long to show here."),
            NotShown::BigImage => t!("This image is too big to show here."),
            NotShown::NoFile => t!("This is not a regular file."),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Opened {
    /// Where it really is, links followed.
    pub real: PathBuf,
    /// Out of the project's folder: saving asks first.
    pub outside: bool,
    pub stamp: Stamp,
    pub len: u64,
    pub body: Body,
}

/// Reads a file of `root` for the viewer.
pub fn open(root: &Path, path: &Path) -> Result<Opened, String> {
    let real = place::real(root, path).map_err(said)?;
    let meta = fs::metadata(&real.path).map_err(said)?;
    let (stamp, len) = (Stamp::of(&meta), meta.len());
    let body = if meta.is_dir() {
        return Err(t!("That is a folder.").into());
    } else if !meta.is_file() {
        Body::Not(NotShown::NoFile)
    } else {
        body_of(&real.path, path, len).map_err(said)?
    };
    Ok(Opened {
        real: real.path,
        outside: real.outside,
        stamp,
        len,
        body,
    })
}

fn body_of(real: &Path, named: &Path, len: u64) -> std::io::Result<Body> {
    let ext = named
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let image = match ext.as_str() {
        "png" => Some(ImageKind::Png),
        "jpg" | "jpeg" => Some(ImageKind::Jpeg),
        "gif" => Some(ImageKind::Gif),
        "webp" => Some(ImageKind::Webp),
        "bmp" => Some(ImageKind::Bmp),
        "ico" => Some(ImageKind::Ico),
        _ => None,
    };
    if ext == "pdf" {
        return Ok(Body::Pdf);
    }
    if image.is_some() && len > IMAGE_MAX {
        return Ok(Body::Not(NotShown::BigImage));
    }
    if image.is_none() && len > TEXT_MAX {
        // Only its start is read, to say which it is.
        let mut head = vec![0; 8000];
        let n = fs::File::open(real)?.read(&mut head)?;
        let binary = !head.starts_with(b"\xff\xfe")
            && !head.starts_with(b"\xfe\xff")
            && head[..n].contains(&0);
        return Ok(Body::Not(if binary {
            NotShown::Binary
        } else {
            NotShown::Big
        }));
    }
    let bytes = fs::read(real)?;
    if let Some(kind) = image {
        // By what is in the file: a name can say anything.
        let size = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()?
            .into_dimensions();
        return Ok(match size {
            Ok((w, h)) if u64::from(w) * u64::from(h) > PIXELS_MAX => Body::Not(NotShown::BigImage),
            Ok(size) => Body::Image {
                kind,
                bytes: Arc::new(bytes),
                size,
            },
            Err(_) => Body::Not(NotShown::Binary),
        });
    }
    Ok(match text::decode(&bytes) {
        None => Body::Not(NotShown::Binary),
        Some((t, _)) if t.lines().any(|l| l.len() > LINE_MAX) => Body::Not(NotShown::LongLines),
        Some((text, format)) => Body::Text {
            text,
            format,
            base: Arc::new(bytes),
            svg: ext == "svg",
        },
    })
}

/// An error in words, without "(os error 2)".
fn said(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => t!("This file is not there any more.").into(),
        std::io::ErrorKind::PermissionDenied => {
            t!("This computer doesn\u{2019}t let you do that with this file.").into()
        }
        _ => {
            let s = e.to_string();
            s.split(" (os error").next().unwrap_or(&s).to_string()
        }
    }
}

/// The file on disk against what was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnDisk {
    Same,
    /// Written again with the same content, or only touched.
    Touched(Stamp),
    Changed,
    Gone,
}

/// Looks at the file again; it is only read when its stamp moved.
pub fn look(real: &Path, stamp: &Stamp, base: &[u8]) -> OnDisk {
    let Ok(meta) = fs::metadata(real) else {
        return OnDisk::Gone;
    };
    let now = Stamp::of(&meta);
    if now == *stamp {
        return OnDisk::Same;
    }
    if meta.len() != base.len() as u64 {
        return OnDisk::Changed;
    }
    match fs::read(real) {
        Ok(b) if b == base => OnDisk::Touched(now),
        Ok(_) => OnDisk::Changed,
        Err(_) => OnDisk::Gone,
    }
}

/// The file as it is on disk now, however it is written: what "Keep mine" has then been told
/// about, and what Compare holds the text against.
pub fn read_now(real: &Path) -> Result<(Stamp, Vec<u8>), String> {
    let meta = fs::metadata(real).map_err(said)?;
    if meta.len() > TEXT_MAX * 2 {
        return Err(NotShown::Big.why().into());
    }
    let bytes = fs::read(real).map_err(said)?;
    Ok((Stamp::of(&meta), bytes))
}

/// A file as it was when text over it was left unsaved (`drafts.rs`): from what the disk had
/// then. Its empty stamp has the next [`look`] tell what became of it since.
pub fn reopen(root: &Path, path: &Path, base: Vec<u8>) -> Option<Opened> {
    let (text, format) = text::decode(&base)?;
    let real = place::real(root, path).ok();
    Some(Opened {
        outside: real.as_ref().is_some_and(|r| r.outside),
        real: real.map_or_else(|| path.to_path_buf(), |r| r.path),
        stamp: Stamp::default(),
        len: base.len() as u64,
        body: Body::Text {
            text,
            format,
            base: Arc::new(base),
            svg: false,
        },
    })
}

/// What an open file does about [`look`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Nothing,
    /// Nothing typed here is lost by it: show the new content.
    Reload,
    /// Both sides changed: reload, keep mine or compare.
    Ask,
    /// Gone from the disk: say so, keep the text.
    SayGone,
}

pub fn then(disk: &OnDisk, unsaved: bool) -> Then {
    match (disk, unsaved) {
        (OnDisk::Same | OnDisk::Touched(_), _) => Then::Nothing,
        (OnDisk::Changed, false) => Then::Reload,
        (OnDisk::Changed, true) => Then::Ask,
        (OnDisk::Gone, _) => Then::SayGone,
    }
}

/// A save, with what the user has seen and allowed.
pub struct Save<'a> {
    pub root: &'a Path,
    /// As it was opened (a link stays a link: what it leads to is written).
    pub path: &'a Path,
    pub text: &'a str,
    pub format: &'a Format,
    /// The disk content the user last saw. Another one there is never written over.
    pub base: &'a [u8],
    /// The user said yes to this very place out of the project's folder.
    pub outside_ok: Option<&'a Path>,
    /// The user was told the file is gone and saves it all the same.
    pub gone_ok: bool,
}

#[derive(Debug)]
pub enum Saved {
    Done {
        stamp: Stamp,
        base: Arc<Vec<u8>>,
        len: u64,
    },
    /// The file on disk is not what the user saw: nothing was written.
    Changed,
    Gone,
    /// A link (or a path) out of the project's folder: ask, then save with `outside_ok`.
    Leaves(PathBuf),
    /// The file's encoding has no way to write this character.
    NoRoomFor(char, Encoding),
}

/// Writes the text the way the file was written, unless something needs asking first.
pub fn save(s: &Save) -> Result<Saved, String> {
    let real = match place::real(s.root, s.path) {
        Ok(real) => real,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !s.gone_ok {
                return Ok(Saved::Gone);
            }
            // Its folder must still be there, and inside.
            let (dir, name) = s
                .path
                .parent()
                .zip(s.path.file_name())
                .ok_or(t!("That is not a file."))?;
            let dir = place::real(s.root, dir).map_err(said)?;
            let path = dir.path.join(name);
            if fs::symlink_metadata(&path).is_ok() {
                return Err(t!("This is a link to something that is gone.").into());
            }
            place::Real {
                path,
                outside: dir.outside,
            }
        }
        Err(e) => return Err(said(e)),
    };
    if real.outside && s.outside_ok != Some(real.path.as_path()) {
        return Ok(Saved::Leaves(real.path));
    }
    let bytes = match text::encode(s.text, s.format, s.base) {
        Ok(b) => b,
        Err(c) => return Ok(Saved::NoRoomFor(c, s.format.encoding)),
    };
    // The stamp first: something written after it shows as moved when the file is replaced.
    let seen = fs::metadata(&real.path).and_then(|m| Ok((m, fs::read(&real.path)?)));
    let before = match seen {
        Ok((m, now)) if now == s.base || now == bytes => Some(m),
        Ok(_) => return Ok(Saved::Changed),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && s.gone_ok => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::Gone),
        Err(e) => return Err(said(e)),
    };
    let meta = write(&real.path, &bytes, before.as_ref()).map_err(said)?;
    Ok(match meta {
        Some(meta) => Saved::Done {
            stamp: Stamp::of(&meta),
            len: meta.len(),
            base: Arc::new(bytes),
        },
        None => Saved::Changed,
    })
}

/// Writes beside the file, then puts it in its place, so a crash or a full disk never leaves
/// half a file. In place where that would change what the file is (another owner, hard links)
/// or can't be done. None: the file changed between the check and the write.
fn write(
    path: &Path,
    bytes: &[u8],
    before: Option<&fs::Metadata>,
) -> std::io::Result<Option<fs::Metadata>> {
    let Some(before) = before else {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        return f.metadata().map(Some);
    };
    // A file that can't be written isn't replaced behind its back either.
    let mut there = fs::OpenOptions::new().write(true).open(path)?;
    let unmoved = |now: &fs::Metadata| Stamp::of(now) == Stamp::of(before);
    if let Some((tmp, made)) = beside(path, before) {
        let done = (|| {
            let mut f = made;
            f.write_all(bytes)?;
            f.set_permissions(before.permissions())?;
            f.sync_all()?;
            drop(f);
            if !unmoved(&fs::metadata(path)?) {
                return Ok(None);
            }
            drop(there);
            fs::rename(&tmp, path)?;
            fs::metadata(path).map(Some)
        })();
        if !matches!(done, Ok(Some(_))) {
            let _ = fs::remove_file(&tmp);
        }
        return done;
    }
    if !unmoved(&there.metadata()?) {
        return Ok(None);
    }
    there.set_len(0)?;
    there.write_all(bytes)?;
    there.sync_all()?;
    there.metadata().map(Some)
}

/// A new empty file in the same folder that may take `path`'s place; None when it may not.
fn beside(path: &Path, before: &fs::Metadata) -> Option<(PathBuf, fs::File)> {
    let name = path.file_name()?.to_str()?;
    let tmp = path.with_file_name(format!(".{name}.{}.wgtmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        if before.nlink() > 1 {
            return None;
        }
        opts.mode(0o600);
        let file = opts.open(&tmp).ok()?;
        let same = file
            .metadata()
            .is_ok_and(|m| m.uid() == before.uid() && m.gid() == before.gid());
        if !same {
            let _ = fs::remove_file(&tmp);
            return None;
        }
        Some((tmp, file))
    }
    #[cfg(not(unix))]
    {
        let _ = before;
        opts.open(&tmp).ok().map(|f| (tmp, f))
    }
}

/// What the file on disk (`theirs`) and the text here (`mine`) differ in, as git would write
/// it: removed lines are only on disk, added ones only here.
pub fn compare(theirs: &str, mine: &str, name: &str) -> Option<wraithgrid_git::DiffFile> {
    let diff = similar::TextDiff::configure()
        .timeout(std::time::Duration::from_secs(1))
        .diff_lines(theirs, mine);
    let body = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{name}"), &format!("b/{name}"))
        .to_string();
    if body.is_empty() {
        return None;
    }
    wraithgrid_git::parse_patch(&format!("diff --git a/{name} b/{name}\n{body}"))
        .into_iter()
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Open {
        _dir: tempfile::TempDir,
        root: PathBuf,
        path: PathBuf,
        stamp: Stamp,
        text: String,
        format: Format,
        base: Arc<Vec<u8>>,
    }

    fn opened(bytes: &[u8]) -> Open {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        fs::create_dir(&root).unwrap();
        let path = root.join("a.txt");
        fs::write(&path, bytes).unwrap();
        let o = open(&root, &path).unwrap();
        let Body::Text {
            text, format, base, ..
        } = o.body
        else {
            panic!("text");
        };
        Open {
            _dir: dir,
            root,
            path,
            stamp: o.stamp,
            text,
            format,
            base,
        }
    }

    impl Open {
        fn save(&self, text: &str) -> Save<'_> {
            Save {
                root: &self.root,
                path: &self.path,
                text: Box::leak(text.to_string().into_boxed_str()),
                format: &self.format,
                base: &self.base,
                outside_ok: None,
                gone_ok: false,
            }
        }
        fn look(&self) -> OnDisk {
            look(&self.path, &self.stamp, &self.base)
        }
    }

    #[test]
    fn a_save_keeps_the_encoding_and_the_line_ends() {
        let o = opened(b"\xef\xbb\xbfone\r\ntwo\r\n");
        assert_eq!(o.text, "one\ntwo\n");
        let done = save(&o.save("one\n2\n")).unwrap();
        assert!(matches!(done, Saved::Done { len: 11, .. }), "{done:?}");
        assert_eq!(fs::read(&o.path).unwrap(), b"\xef\xbb\xbfone\r\n2\r\n");
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(&o.root).unwrap().count(), 1);
    }

    #[test]
    fn a_change_on_disk_is_never_written_over() {
        let o = opened(b"one\n");
        assert_eq!(o.look(), OnDisk::Same);
        fs::write(&o.path, "the agent's\n").unwrap();
        assert_eq!(o.look(), OnDisk::Changed);
        assert!(matches!(save(&o.save("mine\n")).unwrap(), Saved::Changed));
        assert_eq!(fs::read_to_string(&o.path).unwrap(), "the agent's\n");
        // Kept mine: only over the version that was seen.
        let mut s = o.save("mine\n");
        s.base = b"the agent's\n";
        fs::write(&o.path, "a newer one\n").unwrap();
        assert!(matches!(save(&s).unwrap(), Saved::Changed));
        s.base = b"a newer one\n";
        assert!(matches!(save(&s).unwrap(), Saved::Done { .. }));
        assert_eq!(fs::read_to_string(&o.path).unwrap(), "mine\n");
    }

    #[test]
    fn a_same_size_edit_and_a_mere_touch_are_told_apart() {
        let o = opened(b"one\n");
        // Two writes within one tick of the disk's clock carry the same time: tell them apart.
        let write = |text: &str, later: u64| {
            fs::write(&o.path, text).unwrap();
            let f = fs::File::options().write(true).open(&o.path).unwrap();
            f.set_modified(SystemTime::now() + std::time::Duration::from_secs(later))
                .unwrap();
        };
        write("two\n", 10);
        assert_eq!(o.look(), OnDisk::Changed);
        write("one\n", 20);
        assert!(matches!(o.look(), OnDisk::Touched(_) | OnDisk::Same));
        fs::remove_file(&o.path).unwrap();
        assert_eq!(o.look(), OnDisk::Gone);
    }

    #[test]
    fn what_happens_then_depends_on_unsaved_text() {
        let t = |d: &OnDisk| (then(d, false), then(d, true));
        assert_eq!(t(&OnDisk::Same), (Then::Nothing, Then::Nothing));
        assert_eq!(t(&OnDisk::Changed), (Then::Reload, Then::Ask));
        assert_eq!(t(&OnDisk::Gone), (Then::SayGone, Then::SayGone));
        let o = opened(b"x");
        assert_eq!(
            t(&OnDisk::Touched(o.stamp.clone())),
            (Then::Nothing, Then::Nothing)
        );
    }

    #[test]
    fn a_file_that_is_gone_comes_back_only_when_asked_for() {
        let o = opened(b"one\n");
        fs::remove_file(&o.path).unwrap();
        assert!(matches!(save(&o.save("mine\n")).unwrap(), Saved::Gone));
        assert!(!o.path.exists());
        let mut s = o.save("mine\n");
        s.gone_ok = true;
        assert!(matches!(save(&s).unwrap(), Saved::Done { .. }));
        assert_eq!(fs::read_to_string(&o.path).unwrap(), "mine\n");
    }

    #[test]
    fn a_character_without_a_byte_changes_nothing() {
        let o = opened(b"caf\xe9\n");
        let s = save(&o.save("caf\u{e9} \u{4f60}\n")).unwrap();
        assert!(matches!(
            s,
            Saved::NoRoomFor('\u{4f60}', Encoding::Windows1252)
        ));
        assert_eq!(fs::read(&o.path).unwrap(), b"caf\xe9\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_asked_about() {
        let o = opened(b"one\n");
        let out = o._dir.path().join("out.txt");
        fs::write(&out, "one\n").unwrap();
        fs::remove_file(&o.path).unwrap();
        std::os::unix::fs::symlink(&out, &o.path).unwrap();
        let real = dunce::canonicalize(&out).unwrap();
        assert!(open(&o.root, &o.path).unwrap().outside);
        let r = save(&o.save("mine\n")).unwrap();
        assert!(matches!(&r, Saved::Leaves(p) if *p == real), "{r:?}");
        assert_eq!(fs::read_to_string(&out).unwrap(), "one\n");
        // Yes to one place is no yes to another.
        let elsewhere = PathBuf::from("/elsewhere");
        let mut s = o.save("mine\n");
        s.outside_ok = Some(&elsewhere);
        assert!(matches!(save(&s).unwrap(), Saved::Leaves(_)));
        s.outside_ok = Some(&real);
        assert!(matches!(save(&s).unwrap(), Saved::Done { .. }));
        assert_eq!(fs::read_to_string(&out).unwrap(), "mine\n");
        assert!(fs::symlink_metadata(&o.path).unwrap().is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn modes_and_hard_links_stay_and_read_only_is_respected() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let o = opened(b"one\n");
        fs::set_permissions(&o.path, fs::Permissions::from_mode(0o755)).unwrap();
        save(&o.save("two\n")).unwrap();
        assert_eq!(fs::metadata(&o.path).unwrap().mode() & 0o777, 0o755);

        let o = opened(b"one\n");
        let twin = o.root.join("twin.txt");
        fs::hard_link(&o.path, &twin).unwrap();
        save(&o.save("two\n")).unwrap();
        assert_eq!(fs::read_to_string(&twin).unwrap(), "two\n");

        let o = opened(b"one\n");
        fs::set_permissions(&o.path, fs::Permissions::from_mode(0o444)).unwrap();
        // Root may write anything.
        if fs::OpenOptions::new().write(true).open(&o.path).is_err() {
            assert!(save(&o.save("two\n")).is_err());
            assert_eq!(fs::read_to_string(&o.path).unwrap(), "one\n");
        }
    }

    #[test]
    fn big_binary_and_strange_files_are_said_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let kind = |name: &str, bytes: &[u8]| {
            fs::write(root.join(name), bytes).unwrap();
            open(root, &root.join(name)).unwrap().body
        };
        let not = |b: Body| match b {
            Body::Not(n) => n,
            b => panic!("{b:?}"),
        };
        assert_eq!(not(kind("a.bin", b"a\0b")), NotShown::Binary);
        let big = vec![b'a'; TEXT_MAX as usize + 1];
        assert_eq!(not(kind("big.log", &big)), NotShown::Big);
        let mut zeros = big.clone();
        zeros[10] = 0;
        assert_eq!(not(kind("big.dat", &zeros)), NotShown::Binary);
        assert_eq!(
            not(kind("min.js", &vec![b'a'; LINE_MAX + 1])),
            NotShown::LongLines
        );
        assert_eq!(not(kind("fake.png", b"not a picture")), NotShown::Binary);
        assert!(matches!(kind("a.pdf", b"%PDF-1.4"), Body::Pdf));
        assert!(matches!(
            kind("a.svg", b"<svg/>"),
            Body::Text { svg: true, .. }
        ));
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert!(matches!(
            kind("a.png", png.get_ref()),
            Body::Image { size: (3, 2), .. }
        ));
        assert!(open(root, root).is_err());
        assert!(open(root, &root.join("gone")).is_err());
    }

    #[test]
    fn comparing_shows_the_disk_s_lines_as_removed() {
        let d = compare("a\nb\nc\n", "a\nB\nc\n", "x.txt").unwrap();
        assert_eq!((d.added, d.removed, d.path.as_str()), (1, 1, "x.txt"));
        assert!(compare("a\n", "a\n", "x.txt").is_none());
    }
}
