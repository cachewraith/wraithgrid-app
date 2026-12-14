//! What a pane's program asks of its terminal beyond drawing that alacritty_terminal leaves
//! to us (#225, `lib/term-osc.ts`): notifications by OSC 9 (iTerm2), 777 (rxvt, Ghostty) and
//! 99 (kitty). claude sends these for a mod's `$.ui.notify`. OSC 52 (copy) and OSC 8 (links)
//! are alacritty's; the scanner here only reads the bytes beside its parser.

use base64::Engine as _;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermNotice {
    pub title: String,
    pub body: String,
}

/// OSC 52 copies at most this many characters (a clipboard read is never answered).
pub const COPY_MAX: usize = 1_000_000;
const TITLE_MAX: usize = 120;
const BODY_MAX: usize = 300;
/// An OSC longer than this is not one we read: the scanner drops it.
const OSC_MAX: usize = 8192;

/// Control characters as spaces, trimmed, at most `max` characters.
fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.chars() {
        if c.is_control() {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out.trim().chars().take(max).collect()
}

fn notice(title: &str, body: &str) -> Option<TermNotice> {
    let (title, body) = (clean(title, TITLE_MAX), clean(body, BODY_MAX));
    (!title.is_empty() || !body.is_empty()).then_some(TermNotice { title, body })
}

fn decode_base64(b64: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// OSC 9 (iTerm2): the payload is the message; a first line ending in `:` is its title.
/// `9;<number>;…` is ConEmu's family (4 = progress bar), not a notification.
pub fn osc9_notice(data: &str) -> Option<TermNotice> {
    if let Some((n, _)) = data.split_once(';') {
        if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    let lines: Vec<&str> = data
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match lines.as_slice() {
        [head, rest @ ..] if !rest.is_empty() && head.ends_with(':') => {
            notice(&head[..head.len() - 1], &rest.join(" "))
        }
        _ => notice("", &lines.join(" ")),
    }
}

/// OSC 777 (rxvt, Ghostty): `notify;title;body`.
pub fn osc777_notice(data: &str) -> Option<TermNotice> {
    let mut parts = data.split(';');
    if parts.next() != Some("notify") {
        return None;
    }
    let title = parts.next().unwrap_or("");
    let body = parts.collect::<Vec<_>>().join(";");
    notice(title, &body)
}

/// OSC 99 (kitty): `key=value:…;payload`, sent in parts under one id: `p=title`, `p=body`
/// (`e=1`: base64), with `d=0` on every part but the last. One reader per terminal.
#[derive(Default)]
pub struct Osc99Reader {
    parts: Vec<(String, String, String)>,
}

impl Osc99Reader {
    pub fn feed(&mut self, data: &str) -> Option<TermNotice> {
        let (meta, raw) = data.split_once(';')?;
        let get = |key: &str| {
            meta.split(':').find_map(|kv| match kv.split_once('=') {
                Some((k, v)) if k == key => Some(v),
                None if kv == key => Some(""),
                _ => None,
            })
        };
        let payload = if get("e") == Some("1") {
            decode_base64(raw).unwrap_or_default()
        } else {
            raw.to_string()
        };
        let id = get("i").unwrap_or("").to_string();
        let kind = get("p").unwrap_or("title");
        let at = self.parts.iter().position(|(i, _, _)| *i == id);
        let (mut title, mut body) = match at {
            Some(k) => {
                let (_, t, b) = self.parts.remove(k);
                (t, b)
            }
            None => Default::default(),
        };
        match kind {
            "title" => title.push_str(&payload),
            "body" => body.push_str(&payload),
            // close, query, icon…: nothing to show.
            _ => return None,
        }
        if get("d") == Some("0") {
            if self.parts.len() < 32 {
                self.parts.push((id, title, body));
            }
            return None;
        }
        notice(&title, &body)
    }
}

#[derive(Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Esc,
    Osc,
    /// ESC inside an OSC: `\` ends it.
    OscEsc,
}

/// Finds OSC 9 / 777 / 99 in a pane's output, across reads (a sequence may be split anywhere),
/// and turns them into notices. Everything else passes by untouched.
#[derive(Default)]
pub struct OscScanner {
    state: State,
    buf: Vec<u8>,
    kitty: Osc99Reader,
}

impl OscScanner {
    pub fn feed(&mut self, data: &[u8]) -> Vec<TermNotice> {
        let mut out = Vec::new();
        for &b in data {
            self.state = match (std::mem::take(&mut self.state), b) {
                (State::Ground, 0x1b) => State::Esc,
                (State::Ground, _) => State::Ground,
                (State::Esc, b']') => {
                    self.buf.clear();
                    State::Osc
                }
                (State::Esc, 0x1b) => State::Esc,
                (State::Esc, _) => State::Ground,
                // BEL or ST (ESC \) ends it; CAN / SUB cancel it.
                (State::Osc, 0x07) => {
                    out.extend(self.finish());
                    State::Ground
                }
                (State::Osc, 0x1b) => State::OscEsc,
                (State::Osc, 0x18 | 0x1a) => State::Ground,
                (State::Osc, b) => {
                    if self.buf.len() < OSC_MAX {
                        self.buf.push(b);
                    }
                    State::Osc
                }
                (State::OscEsc, b'\\') => {
                    out.extend(self.finish());
                    State::Ground
                }
                // Another sequence started inside it: this one is dropped.
                (State::OscEsc, b']') => {
                    self.buf.clear();
                    State::Osc
                }
                (State::OscEsc, _) => State::Ground,
            };
        }
        out
    }

    fn finish(&mut self) -> Option<TermNotice> {
        let raw = std::mem::take(&mut self.buf);
        if raw.len() >= OSC_MAX {
            return None;
        }
        let text = String::from_utf8_lossy(&raw);
        let (code, data) = text.split_once(';')?;
        match code {
            "9" => osc9_notice(data),
            "777" => osc777_notice(data),
            "99" => self.kitty.feed(data),
            _ => None,
        }
    }
}

/// The text an OSC 52 copy may put on the clipboard: none past `COPY_MAX` characters.
pub fn copy_text(text: String) -> Option<String> {
    (!text.is_empty() && text.chars().count() <= COPY_MAX).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(title: &str, body: &str) -> Option<TermNotice> {
        Some(TermNotice {
            title: title.into(),
            body: body.into(),
        })
    }

    #[test]
    fn osc9_is_a_message_with_an_optional_title_line() {
        assert_eq!(osc9_notice("Build done"), n("", "Build done"));
        assert_eq!(osc9_notice("Claude:\nNeeds you"), n("Claude", "Needs you"));
        assert_eq!(osc9_notice("4;1;50"), None, "ConEmu progress, not a notice");
        assert_eq!(osc9_notice("  "), None);
    }

    #[test]
    fn osc777_needs_notify() {
        assert_eq!(osc777_notice("notify;Title;a;b"), n("Title", "a;b"));
        assert_eq!(osc777_notice("other;x;y"), None);
    }

    #[test]
    fn osc99_joins_its_parts_and_decodes_base64() {
        let mut k = Osc99Reader::default();
        assert_eq!(k.feed("i=1:d=0;Hello"), None);
        assert_eq!(k.feed("i=1:p=body:e=1;d29ybGQ="), n("Hello", "world"));
        assert_eq!(k.feed("i=2:p=close;"), None);
        assert_eq!(k.feed(";Just a title"), n("Just a title", ""));
    }

    #[test]
    fn controls_go_and_long_text_is_cut() {
        let long = "x".repeat(500);
        let got = osc777_notice(&format!("notify;a\x07b;{long}")).unwrap();
        assert_eq!(got.title, "a b");
        assert_eq!(got.body.chars().count(), 300);
    }

    #[test]
    fn the_scanner_finds_notices_split_across_reads() {
        let mut s = OscScanner::default();
        assert!(s.feed(b"text \x1b]9;Bu").is_empty());
        assert_eq!(
            s.feed(b"ild done\x07 more"),
            vec![n("", "Build done").unwrap()]
        );
        // ST ends one too; other OSCs (a title) pass by.
        let got = s.feed(b"\x1b]0;title\x07\x1b]777;notify;T;B\x1b\\");
        assert_eq!(got, vec![n("T", "B").unwrap()]);
        // CAN cancels a sequence.
        assert!(s.feed(b"\x1b]9;gone\x18\x07").is_empty());
    }

    #[test]
    fn an_endless_osc_is_dropped() {
        let mut s = OscScanner::default();
        let mut big = b"\x1b]9;".to_vec();
        big.extend(std::iter::repeat_n(b'a', OSC_MAX + 10));
        big.push(0x07);
        assert!(s.feed(&big).is_empty());
        assert_eq!(s.feed(b"\x1b]9;ok\x07"), vec![n("", "ok").unwrap()]);
    }

    #[test]
    fn a_copy_has_a_limit() {
        assert_eq!(copy_text("hi".into()).as_deref(), Some("hi"));
        assert_eq!(copy_text(String::new()), None);
        assert_eq!(copy_text("x".repeat(COPY_MAX + 1)), None);
    }
}
