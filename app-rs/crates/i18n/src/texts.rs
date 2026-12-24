//! Looking a text up and putting its values in.

use std::fmt::{Display, Write as _};
use std::ops::Range;

use crate::plural::{plural_of, Plural};
use crate::{lang, Lang};

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

/// Values by name, for the `{name}`s of a text.
pub type Args<'a> = &'a [(&'a str, &'a dyn Display)];

/// [`find`]'s answer for a text no file lists: it shows in English.
pub const MISSING: usize = usize::MAX;

/// Where an English text is in the tables. The macros run it in the compiler.
pub const fn find(key: &str) -> usize {
    let key = key.as_bytes();
    let (mut lo, mut hi) = (0, KEYS.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let at = KEYS[mid].as_bytes();
        let mut i = 0;
        while i < at.len() && i < key.len() && at[i] == key[i] {
            i += 1;
        }
        if i == at.len() && i == key.len() {
            return mid;
        }
        if i == at.len() || (i < key.len() && at[i] < key[i]) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    MISSING
}

const fn same(text: &[u8], from: usize, to: usize, name: &[u8]) -> bool {
    if to - from != name.len() {
        return false;
    }
    let mut i = 0;
    while i < name.len() {
        if text[from + i] != name[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Fails the build when a text's `{name}`s and the values given for it differ.
pub const fn check_args(text: &str, names: &[&str]) {
    let text = text.as_bytes();
    let mut used = 0u64;
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'{' {
            let from = i + 1;
            while i < text.len() && text[i] != b'}' {
                i += 1;
            }
            assert!(i < text.len(), "an opening brace is not closed");
            let mut n = 0;
            while n < names.len() && !same(text, from, i, names[n].as_bytes()) {
                n += 1;
            }
            assert!(
                n < names.len(),
                "the text has a placeholder no value is given for"
            );
            used |= 1 << n;
        }
        i += 1;
    }
    assert!(
        used.count_ones() as usize == names.len(),
        "a value is given that the text has no placeholder for"
    );
}

fn form(at: usize, form: usize) -> Option<&'static str> {
    let l = lang();
    if l == Lang::En || at == MISSING {
        return None;
    }
    Some(TEXTS[l as usize - 1][at][form]).filter(|t| !t.is_empty())
}

/// The text at `at` in the interface's language, else its English.
pub fn text(at: usize, english: &'static str) -> &'static str {
    form(at, 2).unwrap_or(english)
}

/// The form for `n`, in the interface's language, else in English.
pub fn text_n(at: usize, n: i64, one: &'static str, other: &'static str) -> &'static str {
    let there = match plural_of(lang(), n) {
        Plural::One => form(at, 0),
        Plural::Many => form(at, 1),
        Plural::Other => None,
    };
    there.or_else(|| form(at, 2)).unwrap_or({
        // English words by the English rule: this is also the way back for a missing text.
        if plural_of(Lang::En, n) == Plural::One {
            one
        } else {
            other
        }
    })
}

/// A text from a const table ([`mark!`](crate::mark)), looked up as it is drawn.
pub fn tr(english: &'static str) -> &'static str {
    // `mark!("state", "Open")` is "Open @state".
    let plain = english.rsplit_once(" @").map_or(english, |(t, _)| t);
    if lang() == Lang::En {
        return plain;
    }
    text(find(english), plain)
}

/// Whether the files list this English text.
pub fn has(english: &str) -> bool {
    find(english) != MISSING
}

/// A text with its values in.
pub fn fill(text: &str, args: Args) -> String {
    rich(text, args).text
}

/// A text with its values in, and where they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rich {
    pub text: String,
    spans: Vec<(String, Range<usize>)>,
}

impl Rich {
    /// Every place `name`'s value is at, in bytes of `text`.
    pub fn at<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.spans
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, r)| r.clone())
    }

    /// Every value's place, in the order they are read (languages differ).
    pub fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.spans.iter().map(|(_, r)| r.clone())
    }
}

pub fn rich(text: &str, args: Args) -> Rich {
    let mut out = String::with_capacity(text.len() + 24);
    let mut spans = vec![];
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('}') else { break };
        let name = &rest[1..close];
        match args.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => {
                let from = out.len();
                let _ = write!(out, "{value}");
                spans.push((name.to_string(), from..out.len()));
            }
            // Never reached for a tested file; the text as it is, rather than a hole.
            None => out.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Rich { text: out, spans }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{t, t_rich, tc, tn, with};

    #[test]
    fn every_key_is_found_and_others_are_not() {
        for (i, k) in KEYS.iter().enumerate() {
            assert_eq!(find(k), i, "{k}");
        }
        assert_eq!(find("No such text at all"), MISSING);
        assert_eq!(find(""), MISSING);
    }

    #[test]
    fn a_missing_text_shows_in_english() {
        with(Lang::Km, || {
            assert_eq!(t!("No such text at all"), "No such text at all");
            assert_eq!(t!("No {what} here", what = "such"), "No such here");
            assert_eq!(tc!("verb", "No such text"), "No such text");
            assert_eq!(tn!(1, "{n} such", "{n} suches"), "1 such");
            assert_eq!(tn!(2, "{n} such", "{n} suches"), "2 suches");
            assert_eq!(tr("No such text at all"), "No such text at all");
        });
    }

    #[test]
    fn texts_follow_the_language_at_once() {
        assert_eq!(with(Lang::En, || t!("Cancel")), "Cancel");
        assert_eq!(with(Lang::PtBr, || t!("Cancel")), "Cancelar");
        assert_eq!(with(Lang::Id, || tr("Cancel")), "Batal");
    }

    #[test]
    fn counts_take_the_languages_form_and_grouping() {
        let n = |l, n: i64| with(l, || tn!(n, "{n} account", "{n} accounts"));
        assert_eq!(n(Lang::En, 1), "1 account");
        assert_eq!(n(Lang::En, 1234), "1,234 accounts");
        assert_eq!(n(Lang::PtBr, 0), "0 conta");
        assert_eq!(n(Lang::PtBr, 2), "2 contas");
        assert_eq!(n(Lang::Id, 1), "1 akun");
        assert_eq!(n(Lang::De, 12_345), "12.345 Konten");
    }

    #[test]
    fn rich_text_knows_where_its_values_are() {
        let r = t_rich!("No {a} and {b}, {a}", a = "one", b = 2);
        assert_eq!(r.text, "No one and 2, one");
        assert_eq!(r.at("a").collect::<Vec<_>>(), [3..6, 14..17]);
        assert_eq!(&r.text[r.at("b").next().unwrap()], "2");
        // A value that looks like a placeholder is only a value.
        assert_eq!(fill("{a}", &[("a", &"{b}"), ("b", &"x")]), "{b}");
        assert_eq!(fill("{gone} {", &[]), "{gone} {");
    }

    #[test]
    fn khmer_can_break_between_words() {
        with(Lang::Km, || {
            let long = t!("Asks about running agents as closing the window does.");
            assert!(long.contains('\u{200b}'), "{long:?}");
            assert!(!long.contains("\u{200b}\u{200b}"));
            // Never before a sign that belongs to the letter before it.
            let chars: Vec<char> = long.chars().collect();
            for w in chars.windows(2).filter(|w| w[0] == '\u{200b}') {
                assert!(!('\u{17b6}'..='\u{17d3}').contains(&w[1]), "{long:?}");
            }
        });
    }
}
