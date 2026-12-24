//! Reads Rust source for its texts: the keys `t!` and the other macros use (the tests check they
//! are all listed in `locales/`), and the string literals that look like interface text and
//! aren't translated yet (`src/bin/i18n.rs`). A small tokenizer, so comments, attributes, tests
//! and strings over several lines are told apart; what "looks like text" is a guess, good enough
//! for a list a person goes through. `// i18n: no` at the end of a line takes it off the list.

/// A string literal and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal {
    pub line: usize,
    pub text: String,
    /// The innermost call it is an argument of: `child`, `format!`, `t!`; "" outside one.
    pub call: String,
    /// Which argument of that call, from 0.
    pub arg: usize,
    /// In a `#[cfg(test)]` module or an attribute.
    pub skip: bool,
}

struct Frame {
    call: String,
    arg: usize,
    skip: bool,
}

/// Every string literal of a Rust file.
pub fn literals(src: &str) -> Vec<Literal> {
    let c: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut stack: Vec<Frame> = vec![];
    let (mut i, mut line) = (0, 1);
    // The identifier just read ("format!" with its bang); `#[cfg(test)]` seen and not used up.
    let mut word = String::new();
    let mut test_next = false;
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    while i < c.len() {
        let ch = c[i];
        let next = c.get(i + 1).copied().unwrap_or(' ');
        if ch == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '/' && next == '/' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && next == '*' {
            let mut depth = 0;
            while i < c.len() {
                if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    line += usize::from(c[i] == '\n');
                    i += 1;
                }
            }
            continue;
        }
        // A string: plain, or raw (`r#"…"#`). `b"…"` is bytes, not text, but reads the same.
        let raw = (word == "r" || word == "br") && (ch == '"' || ch == '#');
        if ch == '"' || (raw && c[i..].iter().find(|x| **x != '#') == Some(&'"')) {
            let start = line;
            let mut text = String::new();
            if raw {
                let hashes = c[i..].iter().take_while(|x| **x == '#').count();
                i += hashes + 1;
                while i < c.len() {
                    if c[i] == '"'
                        && c[i + 1..]
                            .iter()
                            .take(hashes)
                            .filter(|x| **x == '#')
                            .count()
                            == hashes
                    {
                        break;
                    }
                    line += usize::from(c[i] == '\n');
                    text.push(c[i]);
                    i += 1;
                }
                i += hashes + 1;
            } else {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] != '\\' {
                        line += usize::from(c[i] == '\n');
                        text.push(c[i]);
                        i += 1;
                        continue;
                    }
                    i += 1;
                    match c.get(i) {
                        Some('n') => text.push('\n'),
                        Some('t') => text.push('\t'),
                        Some('r') => text.push('\r'),
                        Some('0') => text.push('\0'),
                        Some('u') => {
                            let hex: String = c[i + 1..]
                                .iter()
                                .take_while(|x| **x != '}')
                                .filter(|x| x.is_ascii_hexdigit())
                                .collect();
                            while i < c.len() && c[i] != '}' {
                                i += 1;
                            }
                            text.extend(
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32),
                            );
                        }
                        Some('x') => {
                            let hex: String = c[i + 1..].iter().take(2).collect();
                            text.extend(
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32),
                            );
                            i += 2;
                        }
                        // A line continued: its break and the next line's indent are not text.
                        Some('\n') => {
                            while c.get(i).is_some_and(|x| x.is_whitespace()) {
                                line += usize::from(c[i] == '\n');
                                i += 1;
                            }
                            continue;
                        }
                        Some(x) => text.push(*x),
                        None => break,
                    }
                    i += 1;
                }
                i += 1;
            }
            let bytes = word.starts_with('b') && (word == "b" || word == "br");
            word.clear();
            let top = stack.last();
            if !bytes {
                out.push(Literal {
                    line: start,
                    text,
                    call: top.map(|f| f.call.clone()).unwrap_or_default(),
                    arg: top.map_or(0, |f| f.arg),
                    skip: top.is_some_and(|f| f.skip),
                });
            }
            continue;
        }
        // 'a' and '\n' are characters; 'a without a closing quote is a lifetime.
        if ch == '\'' {
            word.clear();
            if next == '\\' {
                i += 3;
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if c.get(i + 2) == Some(&'\'') {
                line += usize::from(next == '\n');
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if is_word(ch) {
            word.clear();
            while i < c.len() && is_word(c[i]) {
                word.push(c[i]);
                i += 1;
            }
            // `a != b` is no macro.
            if c.get(i) == Some(&'!') && c.get(i + 1) != Some(&'=') {
                word.push('!');
                i += 1;
            }
            continue;
        }
        match ch {
            '(' | '[' | '{' => {
                let attr = ch == '[' && word == "#";
                if attr {
                    let head: String = c[i..].iter().take(11).collect();
                    test_next |= head.starts_with("[cfg(test)]");
                }
                let skip = attr
                    || stack.last().is_some_and(|f| f.skip)
                    || (ch == '{' && std::mem::take(&mut test_next));
                // `(a, "b")` and `vec!["a"]`: a bracket of its own is inside the call around it.
                let call = if ch == '(' && !word.is_empty() || word.ends_with('!') {
                    std::mem::take(&mut word)
                } else {
                    String::new()
                };
                stack.push(Frame { call, arg: 0, skip });
                word.clear();
            }
            ')' | ']' | '}' => {
                stack.pop();
                word.clear();
            }
            ',' => {
                if let Some(f) = stack.last_mut() {
                    f.arg += 1;
                }
                word.clear();
            }
            ';' => {
                test_next = false;
                word.clear();
            }
            '#' => word = "#".into(),
            // `#![…]`
            '!' if word == "#" => {}
            _ => word.clear(),
        }
        i += 1;
    }
    out
}

/// A text a macro of this crate uses, by its key in the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    pub key: String,
    pub line: usize,
}

const MACROS: [&str; 5] = ["t!", "tc!", "tn!", "t_rich!", "mark!"];

/// The keys a file's `t!`, `tc!`, `tn!`, `t_rich!` and `mark!` calls use, outside tests.
pub fn keys(src: &str) -> Vec<Use> {
    let all: Vec<Literal> = literals(src).into_iter().filter(|l| !l.skip).collect();
    let mut out = vec![];
    for (i, l) in all.iter().enumerate() {
        let pair = |sep: &str, second_first: bool| {
            let b = all
                .get(i + 1)
                .filter(|b| b.call == l.call && b.arg == l.arg + 1)?;
            Some(if second_first {
                format!("{}{sep}{}", b.text, l.text)
            } else {
                format!("{}{sep}{}", l.text, b.text)
            })
        };
        let key = match (l.call.as_str(), l.arg) {
            ("t!" | "t_rich!", 0) => Some(l.text.clone()),
            ("mark!", 0) => pair(" @", true).or_else(|| Some(l.text.clone())),
            ("tc!", 0) => pair(" @", true),
            ("tn!", 1) => pair(" | ", false),
            _ => None,
        };
        out.extend(key.map(|key| Use { key, line: l.line }));
    }
    out
}

/// Calls whose text is shown or read out whatever it looks like.
const SHOWN: [&str; 13] = [
    "child",
    "aria_label",
    "aria_description",
    "a11y_button",
    "a11y_toggle",
    "a11y_dialog",
    "accessibility_label",
    "placeholder",
    "set_placeholder",
    "tip",
    "label",
    "set_row",
    "ghost_button",
];

/// Calls whose text is never shown.
const NOT_SHOWN: [&str; 42] = [
    "println!",
    "eprintln!",
    "print!",
    "eprint!",
    "panic!",
    "assert!",
    "assert_eq!",
    "assert_ne!",
    "debug_assert!",
    "unreachable!",
    "todo!",
    "expect",
    "env!",
    "option_env!",
    "concat!",
    "include_str!",
    "include_bytes!",
    "stringify!",
    "matches!",
    "var",
    "var_os",
    "id",
    "font",
    "font_family",
    "ic",
    "react",
    "arg",
    "args",
    "env",
    "header",
    "contains",
    "starts_with",
    "ends_with",
    "strip_prefix",
    "strip_suffix",
    "split",
    "split_once",
    "find",
    "trim_start_matches",
    "trim_end_matches",
    "context",
    "with_context",
];

/// A literal without its `{…}`s that reads like words for a person.
fn like_text(text: &str) -> bool {
    let mut plain = String::new();
    let mut depth = 0;
    for ch in text.chars() {
        match ch {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => plain.push(ch),
            _ => {}
        }
    }
    let plain = plain.trim();
    let first = plain.chars().find(|c| c.is_alphabetic());
    let Some(first) = first else { return false };
    if plain.contains("://") || plain.contains("::") || plain.contains('<') {
        return false;
    }
    if plain.starts_with(['-', '/', '.', '#', '~', '$', '_', '\\', '%']) {
        return false;
    }
    let words = plain
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .count();
    if words > 1 {
        return true;
    }
    // One word: "Cancel", "Browse…"; not `WRAITHGRID_X`, `PageUp`, "acct-tab", "config.json".
    let word: Vec<char> = plain.chars().collect();
    first.is_uppercase()
        && word.iter().skip(1).any(|c| c.is_lowercase())
        && !word
            .iter()
            .skip(1)
            .any(|c| c.is_uppercase() || matches!(c, '_' | '/' | '=' | '-'))
}

/// Says that a file's const tables are drawn with `tr`: a bare text there is no mistake.
const TABLES: &str = "// i18n: tables";

/// Literals that look like interface text and are in no macro of this crate. In a file with
/// [`TABLES`] the ones that are `known` (a key already) are left out.
pub fn untranslated(src: &str, known: impl Fn(&str) -> bool) -> Vec<Literal> {
    let lines: Vec<&str> = src.lines().collect();
    let tables = lines.iter().any(|l| l.trim() == TABLES);
    let known = |t: &str| tables && known(t);
    literals(src)
        .into_iter()
        .filter(|l| !l.skip && !known(&l.text))
        .filter(|l| !MACROS.contains(&l.call.as_str()) && !NOT_SHOWN.contains(&l.call.as_str()))
        .filter(|l| {
            let shown = SHOWN.contains(&l.call.as_str())
                && l.text.chars().any(char::is_alphabetic)
                // An id as the first argument of a row or button.
                && !(l.arg == 0 && matches!(l.call.as_str(), "ghost_button"));
            shown || like_text(&l.text)
        })
        .filter(|l| {
            !lines
                .get(l.line - 1)
                .is_some_and(|s| s.trim_end().ends_with("// i18n: no"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r####"
//! A comment with "a string in it".
#![cfg_attr(windows, windows_subsystem = "Not this one")]
#[doc = "Nor this"]
fn a<'a>(x: &'a str) {
    let q = '"'; /* "nor /* this" */ one */
    div().id("acct-row").child("move").child(t!("Search accounts"));
    b(format!("Unpin {p}"), "acct-tab", r#"Raw "text" here"#);
    let s = "Over two \
             lines";
    tn!(n, "{n} account", "{n} accounts");
    tc!("button", "Open");
    t_rich!("Continue as {name}?", name = a("x y"));
    const C: [(&str, &str); 2] = [("ask", mark!("Ask each time")), ("o", mark!("state", "Open"))];
    eprintln!("Not shown"); if x != "Shown as text" {}
    let k = "Known table text";
    e("It\u{2019}s a \"quote\""); f("Codex Pro"); // i18n: no
}
#[cfg(test)]
mod tests {
    fn t() { t!("In a test"); a("In a test too"); }
}
fn after() { c("After the tests"); }
"####;

    #[test]
    fn finds_the_keys_macros_use() {
        let got: Vec<(String, usize)> = keys(SRC).into_iter().map(|u| (u.key, u.line)).collect();
        let want = [
            ("Search accounts", 7),
            ("{n} account | {n} accounts", 11),
            ("Open @button", 12),
            ("Continue as {name}?", 13),
            ("Ask each time", 14),
            ("Open @state", 14),
        ];
        assert_eq!(got, want.map(|(k, l)| (k.to_string(), l)));
    }

    #[test]
    fn lists_what_looks_like_text_and_is_not_translated() {
        let list = |src: &str| -> Vec<String> {
            untranslated(src, |t| t == "Known table text")
                .into_iter()
                .map(|l| l.text)
                .collect()
        };
        // A text that is a key already still has to be wrapped, but in a table drawn with `tr`.
        assert!(list(SRC).contains(&"Known table text".to_string()));
        let got = list(&format!("{SRC}\n// i18n: tables\n"));
        assert_eq!(
            got,
            [
                "move",
                "Unpin {p}",
                "Raw \"text\" here",
                "Over two lines",
                "x y",
                "Shown as text",
                "After the tests",
            ]
        );
    }

    #[test]
    fn tells_words_from_names_and_paths() {
        for yes in [
            "Cancel",
            "Browse…",
            "No accounts here yet.",
            "{n} left over",
            "Save as…",
        ] {
            assert!(like_text(yes), "{yes}");
        }
        for no in [
            "acct-tab",
            "{a}-{b}",
            "WRAITHGRID_OPEN",
            "PageUp",
            "https://a b",
            "--flag x",
            "config.json",
            "3:20",
            "",
            "x",
        ] {
            assert!(!like_text(no), "{no}");
        }
    }
}
