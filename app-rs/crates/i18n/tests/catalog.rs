//! What keeps the languages whole: every text the code uses is listed with a note, every
//! [`FULL`] language has every text, and each translation has the same `{name}`s and the
//! plural forms its rule needs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use wraithgrid_i18n::{scan, Lang};

type Texts = Map<String, Value>;

/// The languages with every text. In the others a missing text shows in English.
const FULL: [Lang; 3] = [Lang::Km, Lang::PtBr, Lang::Id];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn areas() -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(root().join("locales"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn read(path: &Path) -> Texts {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let texts: Texts =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    // serde_json keeps the last of two equal keys; the file must not have them.
    let keys = text.lines().filter(|l| l.starts_with("  \"")).count();
    assert_eq!(
        keys,
        texts.len(),
        "{}: a text is there twice",
        path.display()
    );
    texts
}

fn placeholders(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for part in text.split('{').skip(1) {
        out.insert(part.split('}').next().unwrap().to_string());
    }
    out
}

/// What is wrong with one language's file, against the English one.
fn problems(lang: Lang, en: &Texts, texts: &Texts) -> Vec<String> {
    let mut bad = vec![];
    for key in texts.keys().filter(|k| !en.contains_key(*k)) {
        bad.push(format!("{key:?} is not an English text any more"));
    }
    for key in en.keys() {
        let Some(value) = texts.get(key) else {
            if FULL.contains(&lang) {
                bad.push(format!("{key:?} is missing"));
            }
            continue;
        };
        // "{n} account | {n} accounts", "Open @button".
        let plural = key.split_once(" | ");
        let english = plural.map_or(key.as_str(), |(_, other)| other);
        let english = english.rsplit_once(" @").map_or(english, |(t, _)| t);
        let forms: Vec<(&str, &str)> = match (value, plural) {
            (Value::String(s), None) => vec![("text", s)],
            (Value::Object(m), Some(_)) => {
                let need: Vec<&str> = lang.plurals().iter().map(|p| p.name()).collect();
                for n in need.iter().filter(|n| !m.contains_key(**n)) {
                    bad.push(format!("{key:?} has no {n:?} form"));
                }
                let many = matches!(lang, Lang::PtBr | Lang::Es | Lang::Fr);
                for f in m.keys() {
                    if !need.contains(&f.as_str()) && !(many && f == "many") {
                        bad.push(format!("{key:?}: the language has no {f:?} form"));
                    }
                }
                m.iter()
                    .map(|(f, v)| (f.as_str(), v.as_str().unwrap_or("")))
                    .collect()
            }
            _ => {
                bad.push(format!(
                    "{key:?}: a count has forms, any other text is a string"
                ));
                continue;
            }
        };
        for (form, text) in forms {
            if text.trim().is_empty() {
                bad.push(format!("{key:?} ({form}) is empty"));
            }
            if placeholders(text) != placeholders(english) {
                bad.push(format!("{key:?} ({form}): other {{names}} in {text:?}"));
            }
            if text.trim() != text {
                bad.push(format!("{key:?} ({form}): space around {text:?}"));
            }
            // Khmer may have one where the dictionary would break a line wrongly.
            if text.contains('\u{200b}') && lang != Lang::Km {
                bad.push(format!("{key:?} ({form}): zero-width space in {text:?}"));
            }
        }
    }
    bad
}

#[test]
fn every_full_language_has_every_text_and_all_keep_the_placeholders() {
    let mut bad = vec![];
    for area in areas() {
        let en = read(&area.join("en.json"));
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::En) {
            let name = format!(
                "{}/{}",
                area.file_name().unwrap().to_string_lossy(),
                lang.code()
            );
            let texts = read(&area.join(format!("{}.json", lang.code())));
            bad.extend(
                problems(lang, &en, &texts)
                    .into_iter()
                    .map(|p| format!("{name}: {p}")),
            );
        }
        for (key, note) in &en {
            if note.as_str().is_none_or(|n| n.trim().is_empty()) {
                bad.push(format!("{}: {key:?} has no note", area.display()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Two areas may list the same text, so that they can be made side by side; it must then read
/// the same in both, since only one is shown.
#[test]
fn a_text_two_areas_list_reads_the_same_in_both() {
    for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::En) {
        let mut seen: BTreeMap<String, Value> = BTreeMap::new();
        for area in areas() {
            for (key, value) in read(&area.join(format!("{}.json", lang.code()))) {
                let first = seen.entry(key.clone()).or_insert_with(|| value.clone());
                assert_eq!(
                    *first,
                    value,
                    "{}: {key:?} in {}",
                    lang.code(),
                    area.display()
                );
            }
        }
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() && e.file_name().is_some_and(|n| n != "target") {
            sources(&e, out);
        } else if e.extension().is_some_and(|x| x == "rs") {
            out.push(e);
        }
    }
}

#[test]
fn every_text_in_the_code_is_listed_and_every_listed_text_is_in_the_code() {
    let mut files = vec![];
    for krate in std::fs::read_dir(root().join("..")).unwrap() {
        let krate = krate.unwrap().path();
        if krate.join("src").is_dir() && !krate.ends_with("i18n") {
            sources(&krate.join("src"), &mut files);
        }
    }
    let listed: BTreeSet<String> = areas()
        .iter()
        .flat_map(|a| read(&a.join("en.json")).into_iter().map(|(k, _)| k))
        .collect();
    let (mut bad, mut used) = (vec![], BTreeSet::new());
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        for u in scan::keys(&src) {
            if !listed.contains(&u.key) {
                bad.push(format!(
                    "{}:{}: {:?} is in no en.json",
                    f.display(),
                    u.line,
                    u.key
                ));
            }
            used.insert(u.key);
        }
        // Const tables drawn with `tr`.
        used.extend(
            scan::literals(&src)
                .into_iter()
                .filter(|l| !l.skip)
                .map(|l| l.text),
        );
    }
    bad.extend(
        listed
            .difference(&used)
            .map(|k| format!("{k:?} is in no source file")),
    );
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The checks above check something: each kind of mistake is found.
#[test]
fn mistakes_are_found() {
    let map = |v: Value| v.as_object().unwrap().clone();
    let en = map(serde_json::json!({
        "Unpin {path}": "n", "{n} account | {n} accounts": "n", "Open @button": "n", "Cancel": "n",
    }));
    let good = map(serde_json::json!({
        "Unpin {path}": "Desafixar {path}",
        "{n} account | {n} accounts": { "one": "{n} conta", "other": "{n} contas" },
        "Open @button": "Abrir", "Cancel": "Cancelar",
    }));
    assert_eq!(problems(Lang::PtBr, &en, &good), Vec::<String>::new());
    let with = |key: &str, v: Value| {
        let mut t = good.clone();
        t.insert(key.into(), v);
        problems(Lang::PtBr, &en, &t).len()
    };
    assert_eq!(with("Unpin {path}", "Desafixar {caminho}".into()), 1);
    assert_eq!(with("Unpin {path}", "Desafixar".into()), 1);
    assert_eq!(with("Cancel", "".into()), 1);
    assert_eq!(with("Cancel", "Cancelar ".into()), 1);
    assert_eq!(with("Gone", "Foi".into()), 1);
    let key = "{n} account | {n} accounts";
    assert_eq!(with(key, "{n} contas".into()), 1);
    assert_eq!(with(key, serde_json::json!({ "other": "{n} contas" })), 1);
    let forms = serde_json::json!({ "one": "{n} conta", "few": "{n}", "other": "{n} contas" });
    assert_eq!(with(key, forms), 1);
    let mut missing = good.clone();
    missing.remove("Cancel");
    assert_eq!(problems(Lang::PtBr, &en, &missing).len(), 1);
}
