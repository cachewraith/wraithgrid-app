//! Syntax colours: what each piece of a file is, by the grammars of Sublime Text and bat
//! (syntect, pure Rust, about 200 languages). Which colour that gets is the theme's. Reading a
//! long file takes a while, so callers run it off the UI thread.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ink {
    Comment,
    Text,
    Number,
    Keyword,
    Type,
    Function,
    Name,
    Tag,
}

/// Loading the grammars takes tens of milliseconds: once, on the first file.
static SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// A file's language.
#[derive(Clone, Copy)]
pub struct Lang(&'static SyntaxReference);

impl std::fmt::Debug for Lang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Lang {
    pub fn name(&self) -> &'static str {
        &self.0.name
    }

    /// By the file's name or ending, else its first line (`#!/usr/bin/env python`).
    pub fn of(path: &Path, text: &str) -> Option<Lang> {
        let name = path.file_name()?.to_str()?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or(name);
        // Endings the grammars don't list.
        let ext = match ext.to_ascii_lowercase().as_str() {
            "mjs" | "cjs" | "jsx" => "js".to_string(),
            "mts" | "cts" => "ts".to_string(),
            "jsonc" | "json5" | "webmanifest" => "json".to_string(),
            "mdx" => "md".to_string(),
            "lock" if name != "Cargo.lock" => String::new(),
            e => e.to_string(),
        };
        SET.find_syntax_by_extension(name)
            .or_else(|| SET.find_syntax_by_extension(&ext))
            .or_else(|| SET.find_syntax_by_first_line(text.lines().next().unwrap_or_default()))
            .filter(|s| s.name != "Plain Text")
            .map(Lang)
    }
}

/// Lines of a long file coloured at a time.
const PART: usize = 1000;

/// The coloured pieces of `text`, in order, none overlapping. None when `stop` was set.
pub fn colour(lang: Lang, text: &str, stop: &AtomicBool) -> Option<Vec<(Range<usize>, Ink)>> {
    let mut all = Vec::new();
    colour_parts(lang, text, stop, &mut |mut part| all.append(&mut part)).then_some(all)
}

/// [`colour`], handing over what it has every [`PART`] lines, so the start of a long file
/// doesn't wait for its end. False when `stop` was set.
pub fn colour_parts(
    lang: Lang,
    text: &str,
    stop: &AtomicBool,
    each: &mut dyn FnMut(Vec<(Range<usize>, Ink)>),
) -> bool {
    let mut parser = ParseState::new(lang.0);
    let mut scopes = ScopeStack::new();
    let mut known: HashMap<Scope, Option<Ink>> = HashMap::new();
    let mut out: Vec<(Range<usize>, Ink)> = Vec::new();
    let mut at = 0;
    let mut push =
        |out: &mut Vec<(Range<usize>, Ink)>, range: Range<usize>, scopes: &ScopeStack| {
            if range.is_empty() {
                return;
            }
            // The innermost scope that says something: a string's quotes are the string's.
            let ink = scopes
                .scopes
                .iter()
                .rev()
                .find_map(|s| *known.entry(*s).or_insert_with(|| ink(&s.build_string())));
            let Some(ink) = ink else { return };
            match out.last_mut() {
                Some((last, i)) if last.end == range.start && *i == ink => last.end = range.end,
                _ => out.push((range, ink)),
            }
        };
    for (n, line) in LinesWithEndings::from(text).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if n > 0 && n % PART == 0 {
            each(std::mem::take(&mut out));
        }
        if let Ok(ops) = parser.parse_line(line, &SET) {
            let mut from = 0;
            for (i, op) in ops {
                push(&mut out, at + from..at + i, &scopes);
                let _ = scopes.apply(&op);
                from = i;
            }
            push(&mut out, at + from..at + line.len(), &scopes);
        }
        at += line.len();
    }
    each(out);
    true
}

/// What a TextMate scope (`keyword.control.rust`) is drawn as; None leaves it to the scope
/// around it.
fn ink(scope: &str) -> Option<Ink> {
    let is = |p: &str| {
        scope
            .strip_prefix(p)
            .is_some_and(|r| r.is_empty() || r.starts_with('.'))
    };
    let any = |ps: &[&str]| ps.iter().any(|p| is(p));
    if any(&["comment"]) {
        Some(Ink::Comment)
    } else if any(&[
        "string",
        "constant.character",
        "markup.raw",
        "markup.inserted",
    ]) {
        Some(Ink::Text)
    } else if any(&["constant", "support.constant"]) {
        Some(Ink::Number)
    } else if any(&["keyword.operator", "punctuation"]) {
        None
    } else if any(&[
        "keyword",
        "storage.modifier",
        "variable.language",
        "markup.bold",
    ]) {
        Some(Ink::Keyword)
    } else if is("storage.type") {
        // `fn` and `let` declare; `int` is a type.
        const DECLARES: [&str; 12] = [
            "class",
            "enum",
            "function",
            "impl",
            "interface",
            "module",
            "namespace",
            "struct",
            "trait",
            "let",
            "var",
            "const",
        ];
        Some(
            if scope.split('.').any(|p| DECLARES.contains(&p)) || scope.split('.').count() < 4 {
                Ink::Keyword
            } else {
                Ink::Type
            },
        )
    } else if any(&[
        "entity.name.function",
        "support.function",
        "variable.function",
    ]) {
        Some(Ink::Function)
    } else if any(&["entity.name.tag", "markup.deleted"]) {
        Some(Ink::Tag)
    } else if any(&["entity.name.section", "markup.heading"]) {
        Some(Ink::Function)
    } else if any(&[
        "entity.other.attribute-name",
        "variable.other.member",
        "support.type.property-name",
        "meta.mapping.key",
        "markup.underline.link",
    ]) {
        Some(Ink::Name)
    } else if any(&[
        "entity.name",
        "entity.other.inherited-class",
        "support.type",
        "support.class",
    ]) {
        Some(Ink::Type)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inks(name: &str, text: &str) -> Vec<(String, Ink)> {
        let lang = Lang::of(Path::new(name), text).expect("a language");
        colour(lang, text, &AtomicBool::new(false))
            .unwrap()
            .into_iter()
            .map(|(r, i)| (text[r].trim().to_string(), i))
            .collect()
    }

    #[test]
    fn code_gets_its_colours() {
        let r = inks("a.rs", "// note\nfn main() { let x = \"hi\"; 42 }\n");
        for want in [
            ("// note", Ink::Comment),
            ("fn", Ink::Keyword),
            ("main", Ink::Function),
            ("\"hi\"", Ink::Text),
            ("42", Ink::Number),
        ] {
            assert!(
                r.iter().any(|(t, i)| (t.as_str(), *i) == want),
                "{want:?} in {r:?}"
            );
        }
        let t = inks("a.tsx", "const a: string = `x`;\n");
        assert!(
            t.iter()
                .any(|(t, i)| t.starts_with("const") && *i == Ink::Keyword),
            "{t:?}"
        );
    }

    #[test]
    fn a_language_is_found_by_name_ending_or_first_line() {
        let of = |n: &str, text: &str| Lang::of(Path::new(n), text).map(|l| l.name());
        for n in [
            "a.rs",
            "a.py",
            "a.mjs",
            "a.ts",
            "a.vue",
            "a.toml",
            "Dockerfile",
            "Makefile",
        ] {
            assert!(of(n, "").is_some(), "{n}");
        }
        assert!(of("run", "#!/usr/bin/env python3\n")
            .unwrap()
            .contains("Python"));
        assert_eq!(of("notes.txt", "hello"), None);
        assert_eq!(of("LICENSE", "MIT License"), None);
    }

    #[test]
    fn a_reading_nobody_waits_for_stops() {
        let l = Lang::of(Path::new("a.rs"), "").unwrap();
        assert!(colour(l, "fn a() {}\n", &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn pieces_are_in_order_and_do_not_overlap() {
        let text = include_str!("syntax.rs");
        let l = Lang::of(Path::new("a.rs"), text).unwrap();
        let text = &text.repeat(6);
        let v = colour(l, text, &AtomicBool::new(false)).unwrap();
        assert!(text.lines().count() > super::PART);
        assert!(v.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        assert!(v.iter().all(|(r, _)| text.is_char_boundary(r.start)));
    }
}
