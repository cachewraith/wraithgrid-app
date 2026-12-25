//! Text that comes from a plugin or the catalog: what the app will show of it.

/// Characters that show nothing or turn the reading order around: with them one text can look
/// like another, or hide a part of itself.
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2028}' | '\u{2029}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// One line as the app shows it: no line breaks, control or hidden characters, at most `max`
/// characters. (Zero-width space and joiners stay: Khmer and emoji need them.)
pub fn line(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !hidden(*c))
        .collect();
    cut(flat.trim(), max)
}

/// Several lines, cleaned the same way.
pub fn lines(s: &str, max: usize) -> String {
    let clean: String = s
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || (!c.is_control() && !hidden(*c)))
        .collect();
    cut(clean.trim_end(), max)
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => {
            let end = s[..at].char_indices().next_back().map_or(0, |(i, _)| i);
            format!("{}…", s[..end].trim_end())
        }
        None => s.to_string(),
    }
}

/// `[a-z0-9][a-z0-9-]*`, at most `max` long.
pub fn is_id(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    (1..=max).contains(&b.len())
        && b[0] != b'-'
        && (b.iter()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// `1.2.3`, each number short.
pub fn version(s: &str) -> Option<[u32; 3]> {
    let mut out = [0; 3];
    let mut parts = s.split('.');
    for o in &mut out {
        let p = parts.next()?;
        let fine = (1..=5).contains(&p.len())
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p == "0" || !p.starts_with('0'));
        *o = p.parse().ok().filter(|_| fine)?;
    }
    parts.next().is_none().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_never_reach_the_screen() {
        assert_eq!(line(" a\u{202e}b\n c\u{0} ", 20), "ab  c");
        assert_eq!(line("ខ្មែរ\u{200b}ល្អ", 20), "ខ្មែរ\u{200b}ល្អ");
        assert_eq!(line("abcdef", 4), "abc…");
        assert_eq!(lines("a\r\nb\u{2066}\n", 20), "a\nb");
    }

    #[test]
    fn versions_and_ids() {
        assert_eq!(version("1.20.3"), Some([1, 20, 3]));
        for bad in ["1.2", "1.2.3.4", "1.02.3", "a.b.c", "1..2", "-1.0.0", ""] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert!(is_id("ci-watch", 40) && !is_id("-a", 40) && !is_id("../x", 40) && !is_id("", 9));
    }
}
