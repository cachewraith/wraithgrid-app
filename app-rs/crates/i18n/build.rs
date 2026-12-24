//! Turns `locales/<area>/<language>.json` into sorted static tables, so a text is found at
//! compile time and read by index. Lenient on purpose: a missing text stays "" and shows in
//! English; `tests/catalog.rs` is what fails. Khmer has no spaces between words, so the places a
//! line may break (ICU's dictionary) are written into its texts as zero-width spaces here, not
//! by the translator.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use icu_segmenter::LineSegmenter;
use serde_json::{Map, Value};

/// In the order of `Lang::ALL` after English.
const LANGS: [&str; 10] = [
    "km", "pt-BR", "id", "vi", "es", "fr", "de", "ja", "ko", "zh-CN",
];

fn read(path: &Path) -> Map<String, Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Map::new();
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(m)) => m,
        Ok(_) => panic!("{}: not a JSON object", path.display()),
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

fn khmer(c: char) -> bool {
    ('\u{1780}'..='\u{17d3}').contains(&c) || c == '\u{17dd}'
}

/// Zero-width spaces where a line of Khmer may break. Where the dictionary splits two words in
/// the wrong place, one written in the file between them puts it right.
fn with_breaks(text: &str) -> String {
    let segmenter = LineSegmenter::new_dictionary(Default::default());
    let mut out = String::with_capacity(text.len() + 24);
    let mut from = 0;
    for at in segmenter.segment_str(text) {
        out.push_str(&text[from..at]);
        from = at;
        let before = text[..at].chars().next_back().is_some_and(khmer);
        let after = text[at..].chars().next().is_some_and(khmer);
        if before && after {
            out.push('\u{200b}');
        }
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=locales");
    println!("cargo:rerun-if-changed=build.rs");
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("locales");
    let mut areas: Vec<_> = std::fs::read_dir(&root)
        .expect("locales/")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    areas.sort();
    let mut keys: BTreeMap<String, ()> = BTreeMap::new();
    let mut texts: Vec<BTreeMap<String, Value>> = vec![BTreeMap::new(); LANGS.len()];
    for area in &areas {
        println!("cargo:rerun-if-changed={}", area.display());
        for key in read(&area.join("en.json")).keys() {
            keys.insert(key.clone(), ());
        }
        for (i, lang) in LANGS.iter().enumerate() {
            for (key, value) in read(&area.join(format!("{lang}.json"))) {
                texts[i].entry(key).or_insert(value);
            }
        }
    }
    let mut out = String::new();
    let _ = writeln!(out, "pub const KEYS: &[&str] = &[");
    for key in keys.keys() {
        let _ = writeln!(out, "    {key:?},");
    }
    let _ = writeln!(
        out,
        "];\npub static TEXTS: [[[&str; 3]; {}]; {}] = [",
        keys.len(),
        LANGS.len()
    );
    for (i, lang) in LANGS.iter().enumerate() {
        let show = |v: Option<&Value>| -> String {
            let s = v.and_then(Value::as_str).unwrap_or("");
            if *lang == "km" {
                with_breaks(s)
            } else {
                s.to_string()
            }
        };
        let _ = writeln!(out, "    [");
        for key in keys.keys() {
            // [one, many, other]; a plain text is its `other`.
            let forms = match texts[i].get(key) {
                Some(Value::Object(m)) => [
                    show(m.get("one")),
                    show(m.get("many")),
                    show(m.get("other")),
                ],
                v => [String::new(), String::new(), show(v)],
            };
            let _ = writeln!(out, "        {forms:?},");
        }
        let _ = writeln!(out, "    ],");
    }
    let _ = writeln!(out, "];");
    let dir = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&dir).join("texts.rs"), out).unwrap();
}
