//! A file's bytes as text and back: UTF-8, UTF-8 with a byte order mark, UTF-16 with one, and
//! Windows-1252 for a file that is none of them. What the editor holds always has `\n` line
//! ends; the file's own are put back on save, line by line when it mixes them, so saving a
//! file changes only what was typed.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Every byte has a character, so any file comes back as it was.
    Windows1252,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Windows1252 => "Windows-1252",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
    /// Before Mac OS X.
    Cr,
}

impl Eol {
    fn text(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::CrLf => "\r\n",
            Eol::Cr => "\r",
        }
    }
}

/// How a file is written: kept from the file as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    pub encoding: Encoding,
    /// The line end most lines have; new lines get it.
    pub eol: Eol,
    /// The file mixes `\n` and `\r\n`: lines that stay keep their own.
    pub mixed: bool,
}

impl Default for Format {
    fn default() -> Self {
        Format {
            encoding: Encoding::Utf8,
            eol: Eol::Lf,
            mixed: false,
        }
    }
}

impl Format {
    pub fn eol_label(&self) -> &'static str {
        match (self.mixed, self.eol) {
            (true, _) => "Mixed line ends",
            (_, Eol::Lf) => "LF",
            (_, Eol::CrLf) => "CRLF",
            (_, Eol::Cr) => "CR",
        }
    }
}

/// The text with `\n` line ends and how to write it back; None when it is not text.
pub fn decode(bytes: &[u8]) -> Option<(String, Format)> {
    let (raw, encoding) = characters(bytes)?;
    let crlf = raw.matches("\r\n").count();
    let lf = raw.matches('\n').count() - crlf;
    let cr = lf + crlf == 0 && raw.contains('\r');
    let format = Format {
        encoding,
        eol: if cr {
            Eol::Cr
        } else if crlf > lf {
            Eol::CrLf
        } else {
            Eol::Lf
        },
        mixed: crlf > 0 && lf > 0,
    };
    let text = if cr {
        raw.replace('\r', "\n")
    } else if crlf > 0 {
        raw.replace("\r\n", "\n")
    } else {
        raw
    };
    Some((text, format))
}

fn characters(bytes: &[u8]) -> Option<(String, Encoding)> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return None;
        }
        let text: Result<String, _> = char::decode_utf16(pairs.iter().map(|p| unit(*p))).collect();
        text.ok().filter(|t| !t.contains('\0'))
    };
    if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        if let Ok(t) = std::str::from_utf8(rest) {
            return (!t.contains('\0')).then(|| (t.to_string(), Encoding::Utf8Bom));
        }
    } else if let Some(rest) = bytes.strip_prefix(b"\xff\xfe") {
        return Some((wide(rest, u16::from_le_bytes)?, Encoding::Utf16Le));
    } else if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return Some((wide(rest, u16::from_be_bytes)?, Encoding::Utf16Be));
    }
    if bytes.contains(&0) {
        return None;
    }
    if let Ok(t) = std::str::from_utf8(bytes) {
        return Some((t.to_string(), Encoding::Utf8));
    }
    // Compressed data without a zero byte is still no text: too many control characters.
    let odd = bytes
        .iter()
        .filter(|b| b.is_ascii_control() && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b))
        .count();
    (odd * 50 <= bytes.len()).then(|| {
        let text = bytes.iter().map(|b| from_1252(*b)).collect();
        (text, Encoding::Windows1252)
    })
}

/// 0x80–0x9F of Windows-1252; the five it leaves out stand for themselves.
const HIGH: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

fn from_1252(b: u8) -> char {
    match b {
        0x80..=0x9f => HIGH[usize::from(b - 0x80)],
        b => char::from(b),
    }
}

fn to_1252(c: char) -> Option<u8> {
    match c as u32 {
        n @ (0..=0x7f | 0xa0..=0xff) => Some(n as u8),
        _ => HIGH.iter().position(|h| *h == c).map(|i| 0x80 + i as u8),
    }
}

/// How far one step of indentation goes in this text: columns, and whether it is a tab.
/// 4 spaces when it has none.
pub fn indent(text: &str) -> (usize, bool) {
    let (mut tabs, mut steps, mut last) = (0u32, [0u32; 9], 0usize);
    for line in text.lines().take(5000).filter(|l| !l.trim().is_empty()) {
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let now = line.len() - line.trim_start_matches(' ').len();
        if (2..=8).contains(&now.saturating_sub(last)) {
            steps[now - last] += 1;
        }
        last = now;
    }
    let (step, times) = (2..=8)
        .map(|n| (n, steps[n]))
        .rev()
        .max_by_key(|(_, t)| *t)
        .unwrap_or((4, 0));
    match (tabs > times, times) {
        (true, _) => (4, true),
        (_, 0) => (4, false),
        _ => (step, false),
    }
}

/// The bytes to write for `text`. `was`: the file as it was read, for the line ends of a file
/// that mixes them. Err: the first character the file's encoding has no byte for.
pub fn encode(text: &str, format: &Format, was: &[u8]) -> Result<Vec<u8>, char> {
    // Pasted text may bring its own line ends.
    let plain = if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text.to_string()
    };
    let ended = if format.mixed {
        characters(was).map(|(old, _)| keep_ends(&old, &plain, format.eol))
    } else {
        None
    }
    .unwrap_or_else(|| match format.eol {
        Eol::Lf => plain,
        eol => plain.replace('\n', eol.text()),
    });
    let wide = |mark: [u8; 2], unit: fn(u16) -> [u8; 2]| {
        let mut out = mark.to_vec();
        out.extend(ended.encode_utf16().flat_map(unit));
        out
    };
    Ok(match format.encoding {
        Encoding::Utf8 => ended.into_bytes(),
        Encoding::Utf8Bom => [b"\xef\xbb\xbf", ended.as_bytes()].concat(),
        Encoding::Utf16Le => wide([0xff, 0xfe], u16::to_le_bytes),
        Encoding::Utf16Be => wide([0xfe, 0xff], u16::to_be_bytes),
        Encoding::Windows1252 => ended
            .chars()
            .map(|c| to_1252(c).ok_or(c))
            .collect::<Result<_, _>>()?,
    })
}

/// `new` (with `\n`) with the line ends its lines have in `old`; a line that wasn't there gets
/// `eol`.
fn keep_ends(old: &str, new: &str, eol: Eol) -> String {
    let split = |l: &str| -> (String, Option<Eol>) {
        match (l.strip_suffix("\r\n"), l.strip_suffix('\n')) {
            (Some(t), _) => (t.to_string(), Some(Eol::CrLf)),
            (_, Some(t)) => (t.to_string(), Some(Eol::Lf)),
            _ => (l.to_string(), None),
        }
    };
    let (was, ends): (Vec<String>, Vec<Option<Eol>>) = old.split_inclusive('\n').map(split).unzip();
    let lines: Vec<&str> = new.split_inclusive('\n').collect();
    let now: Vec<String> = lines.iter().map(|l| split(l).0).collect();
    let mut kept: Vec<Option<Eol>> = vec![None; now.len()];
    let until = Instant::now() + Duration::from_secs(1);
    let ops =
        similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &was, &now, Some(until));
    for op in ops {
        if let similar::DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            kept[new_index..new_index + len].copy_from_slice(&ends[old_index..old_index + len]);
        }
    }
    let mut out = String::with_capacity(new.len() + lines.len());
    for ((line, text), end) in lines.iter().zip(&now).zip(kept) {
        out.push_str(text);
        if line.ends_with('\n') {
            out.push_str(end.unwrap_or(eol).text());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(bytes: &[u8]) -> (String, Format) {
        let (text, format) = decode(bytes).expect("text");
        assert_eq!(encode(&text, &format, bytes).unwrap(), bytes, "{format:?}");
        (text, format)
    }

    fn utf16(text: &str, unit: fn(u16) -> [u8; 2], mark: [u8; 2]) -> Vec<u8> {
        let mut out = mark.to_vec();
        out.extend(text.encode_utf16().flat_map(unit));
        out
    }

    #[test]
    fn the_indentation_is_the_files_own() {
        assert_eq!(indent(""), (4, false));
        assert_eq!(indent("a {\n  b {\n    c\n  }\n}\n"), (2, false));
        assert_eq!(
            indent("fn a() {\n    b(|| {\n        c\n    })\n}\n"),
            (4, false)
        );
        assert_eq!(indent("a:\n\tb\n\tc\n"), (4, true));
    }

    #[test]
    fn every_encoding_comes_back_byte_for_byte() {
        let (t, f) = back("caf\u{e9} \u{1f600}\n".as_bytes());
        assert_eq!(
            (t.as_str(), f),
            ("caf\u{e9} \u{1f600}\n", Format::default())
        );
        let (t, f) = back(b"\xef\xbb\xbfa\r\nb\r\n");
        assert_eq!(
            (t.as_str(), f.encoding, f.eol),
            ("a\nb\n", Encoding::Utf8Bom, Eol::CrLf)
        );
        let (t, f) = back(&utf16(
            "h\u{e9}\u{1f600}\r\nx",
            u16::to_le_bytes,
            [0xff, 0xfe],
        ));
        assert_eq!(
            (t.as_str(), f.encoding),
            ("h\u{e9}\u{1f600}\nx", Encoding::Utf16Le)
        );
        let (t, f) = back(&utf16("\u{4f60}\n", u16::to_be_bytes, [0xfe, 0xff]));
        assert_eq!((t.as_str(), f.encoding), ("\u{4f60}\n", Encoding::Utf16Be));
        let (t, f) = back(b"caf\xe9 \x80 \x93x\x94\n");
        assert_eq!(
            (t.as_str(), f.encoding),
            (
                "caf\u{e9} \u{20ac} \u{201c}x\u{201d}\n",
                Encoding::Windows1252
            )
        );
        back(b"");
        // Every byte but the ones that make it binary.
        let all: Vec<u8> = (0x20..=0xff).collect();
        assert_eq!(back(&all).1.encoding, Encoding::Windows1252);
    }

    #[test]
    fn what_is_no_text_is_said_so() {
        assert!(decode(b"\x7fELF\x02\x01\x01\x00\x00").is_none());
        assert!(decode(b"\xff\xfea").is_none());
        // A lone half of a pair would not come back as it was.
        assert!(decode(&[0xff, 0xfe, 0x00, 0xd8]).is_none());
        let noise: Vec<u8> = (1..=255).cycle().take(4000).collect();
        assert!(decode(&noise).is_none());
    }

    #[test]
    fn a_character_the_encoding_lacks_is_refused() {
        let was = b"caf\xe9\n";
        let (text, format) = decode(was).unwrap();
        assert_eq!(
            encode(&format!("{text}\u{4f60}"), &format, was),
            Err('\u{4f60}')
        );
    }

    #[test]
    fn line_ends_are_the_files_own() {
        let (t, f) = back(b"a\r\nb\r\n");
        assert_eq!(f.eol_label(), "CRLF");
        assert_eq!(
            encode(&format!("{t}c\n"), &f, b"").unwrap(),
            b"a\r\nb\r\nc\r\n"
        );
        // Pasted `\r\n` doesn't double up, in either kind of file.
        assert_eq!(encode("a\r\nb\n", &f, b"").unwrap(), b"a\r\nb\r\n");
        assert_eq!(
            encode("a\r\nb\n", &Format::default(), b"").unwrap(),
            b"a\nb\n"
        );
        assert_eq!(back(b"a\rb\r").0, "a\nb\n");
        assert_eq!(back(b"no end").1.eol, Eol::Lf);
    }

    #[test]
    fn a_file_that_mixes_them_keeps_each_line_s_own() {
        let was = b"one\r\ntwo\nthree\r\nfour\nfive\r\n";
        let (t, f) = back(was);
        assert_eq!(
            (f.mixed, f.eol, f.eol_label()),
            (true, Eol::CrLf, "Mixed line ends")
        );
        // One line changed, one added, one gone: the others are untouched.
        let new = t
            .replace("three", "3")
            .replace("five\n", "five\nsix\n")
            .replace("one\n", "");
        assert_eq!(
            encode(&new, &f, was).unwrap(),
            b"two\n3\r\nfour\nfive\r\nsix\r\n"
        );
    }
}
