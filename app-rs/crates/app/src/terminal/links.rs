//! Links in a terminal (#225, xterm's `WebLinksAddon` and `linkHandler`): web addresses found
//! in a row's text, and OSC 8 links, open in the browser on a click. Only http and https ever
//! open; anything else a program prints or links is left alone.

use std::ops::Range;

/// The longest link we open.
const URL_MAX: usize = 2048;

/// `uri` when it is an http(s) address that is safe to hand to the browser: no spaces or
/// control characters, not too long.
pub fn web_link(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    let web = lower.starts_with("http://") || lower.starts_with("https://");
    let host = uri.split_once("://").map_or("", |(_, rest)| rest);
    (web && !host.is_empty()
        && uri.len() <= URL_MAX
        && !uri.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| uri.to_string())
}

/// Characters that end an address (the addon's `[^\s"'!*(){}|\\\^<>`]`).
fn stops(c: char) -> bool {
    c.is_whitespace() || "\"'!*(){}|\\^<>`".contains(c)
}

/// Characters an address doesn't end on (`[^\s"':,.!?{}|\\\^~\[\]`()<>]`): a sentence's
/// full stop or a closing bracket after it.
fn trails(c: char) -> bool {
    "\"':,.!?{}|\\^~[]`()<>".contains(c)
}

/// The web addresses in `chars` (a row's characters) as character ranges.
pub fn find_urls(chars: &[char]) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let rest = &chars[i..];
        let scheme = ["https://", "http://"]
            .iter()
            .find(|s| {
                rest.len() >= s.len()
                    && rest
                        .iter()
                        .zip(s.chars())
                        .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            })
            .map(|s| s.len());
        // Not inside a word ("xhttp://").
        let starts = i == 0 || !chars[i - 1].is_alphanumeric();
        let Some(len) = scheme.filter(|_| starts) else {
            i += 1;
            continue;
        };
        let mut end = i + len;
        while end < chars.len() && !stops(chars[end]) {
            end += 1;
        }
        while end > i + len && trails(chars[end - 1]) {
            end -= 1;
        }
        if end > i + len {
            let text: String = chars[i..end].iter().collect();
            if let Some(url) = web_link(&text) {
                out.push((i..end, url));
            }
        }
        i = end.max(i + 1);
    }
    out
}

/// The address under character `at` of `chars`, with its range.
pub fn url_at(chars: &[char], at: usize) -> Option<(Range<usize>, String)> {
    find_urls(chars).into_iter().find(|(r, _)| r.contains(&at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(s: &str) -> Vec<String> {
        let chars: Vec<char> = s.chars().collect();
        find_urls(&chars).into_iter().map(|(_, u)| u).collect()
    }

    #[test]
    fn addresses_are_found_without_their_punctuation() {
        assert_eq!(
            urls("see https://example.com/a?b=1."),
            ["https://example.com/a?b=1"]
        );
        assert_eq!(urls("(http://localhost:5173/)"), ["http://localhost:5173/"]);
        assert_eq!(
            urls("a https://x.dev, b HTTP://Y.org/p#h"),
            ["https://x.dev", "HTTP://Y.org/p#h"]
        );
        assert!(urls("ftp://x.org file:///etc/passwd javascript:alert(1)").is_empty());
        assert!(urls("https:// nothing").is_empty());
        assert!(urls("xhttps://glued.example").is_empty());
    }

    #[test]
    fn the_one_under_a_column() {
        let chars: Vec<char> = "go to https://a.io now".chars().collect();
        let (r, u) = url_at(&chars, 8).unwrap();
        assert_eq!((r, u.as_str()), (6..18, "https://a.io"));
        assert!(url_at(&chars, 2).is_none());
    }

    #[test]
    fn only_http_and_https_open() {
        assert_eq!(
            web_link(" https://a.io/x ").as_deref(),
            Some("https://a.io/x")
        );
        assert!(web_link("HTTP://A.IO").is_some());
        assert!(web_link("file:///etc/passwd").is_none());
        assert!(web_link("javascript:alert(1)").is_none());
        assert!(web_link("https://a.io/\u{7}x").is_none());
        assert!(web_link("https://a b").is_none());
        assert!(web_link("https://").is_none());
        assert!(web_link(&format!("https://a.io/{}", "x".repeat(URL_MAX))).is_none());
    }
}
