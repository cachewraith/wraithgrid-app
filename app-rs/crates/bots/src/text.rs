//! Text on its way to a messenger: cut to its message size, kept to one line in lists, and
//! without a token in it.

use wraithgrid_secrets::Secret;

/// 16 characters nobody can guess.
pub fn random_id() -> String {
    let mut b = [0u8; 8];
    // The system's random source is there or nothing on this computer is safe.
    getrandom::fill(&mut b).expect("random bytes");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `text` without any of `secrets`, for errors and logs.
pub fn scrub(text: &str, secrets: &[&Secret]) -> String {
    secrets
        .iter()
        .fold(text.to_string(), |t, s| t.replace(s.expose(), "\u{2026}"))
}

/// One line of at most `max` characters.
pub fn line(text: &str, max: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= max {
        return t;
    }
    t.chars().take(max.saturating_sub(1)).collect::<String>() + "\u{2026}"
}

/// Where the first `max` UTF-16 units of `s` end (Telegram counts in those).
fn cut(s: &str, max: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return i;
        }
    }
    s.len()
}

/// `text` in messages of at most `max` UTF-16 units, cut at a line's end where there is one, else
/// at a space. At most `most` of them; the last then says there is more.
pub fn chunks(text: &str, max: usize, most: usize) -> Vec<String> {
    let mut rest = text.trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        if out.len() == most {
            out.push("The rest of this answer is in Wraithgrid.".into());
            break;
        }
        let end = cut(rest, max);
        let at = if end == rest.len() {
            end
        } else {
            let head = &rest[..end];
            // Not so early that the messages come out short.
            let good = |i: &usize| *i > end / 2;
            (head.rfind('\n').filter(good))
                .or_else(|| head.rfind(' ').filter(good))
                .unwrap_or(end)
        };
        let (head, tail) = rest.split_at(at);
        out.push(head.trim_end().to_string());
        rest = tail.trim_start_matches(['\n', ' ']);
    }
    out
}

/// Other people's text as a quote, so the agent can tell it from what the sender says. An `@`
/// that starts a word gets an invisible character before it: the CLIs read the file an `@path`
/// names without asking.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for (i, l) in text.lines().enumerate() {
        out += if i == 0 { "> " } else { "\n> " };
        let mut before = ' ';
        for c in l.chars() {
            if c == '@' && before.is_whitespace() {
                out.push('\u{200b}');
            }
            out.push(c);
            before = c;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_names_no_file_and_does_not_end() {
        assert_eq!(
            quoted("a@b.c\n@/etc/passwd x\n\ny"),
            "> a@b.c\n> \u{200b}@/etc/passwd x\n> \n> y"
        );
    }

    #[test]
    fn long_text_is_cut_at_lines_and_loses_nothing() {
        let text = (0..200)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let parts = chunks(&text, 100, 50);
        assert!(parts.iter().all(|p| p.encode_utf16().count() <= 100));
        assert_eq!(parts.join("\n"), text);
        // No place to cut, and characters of two units.
        let parts = chunks(&"\u{1f600}".repeat(75), 100, 50);
        assert_eq!(
            parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>(),
            [50, 25]
        );
        let few = chunks(&text, 100, 2);
        assert_eq!(few.len(), 3);
        assert!(few[2].contains("in Wraithgrid"));
        assert!(chunks("  \n ", 100, 5).is_empty());
    }

    #[test]
    fn a_token_never_stays_in_a_message() {
        let s = Secret::parse("123:ABC").unwrap();
        assert_eq!(
            scrub("GET /bot123:ABC/getMe failed", &[&s]),
            "GET /bot\u{2026}/getMe failed"
        );
    }

    #[test]
    fn lists_stay_on_one_line() {
        assert_eq!(line("a\n b\tc", 10), "a b c");
        assert_eq!(line("abcdefgh", 5), "abcd\u{2026}");
        assert_eq!(quoted("a\nb"), "> a\n> b");
    }
}
