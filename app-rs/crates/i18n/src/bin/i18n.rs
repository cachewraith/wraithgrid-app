//! The translator's tool (docs/i18n/README.md), run from `app-rs/`:
//!
//!   cargo run -q -p wraithgrid-i18n -- list [--counts] [file or folder…]
//!       string literals that look like interface text and aren't translated
//!   cargo run -q -p wraithgrid-i18n -- add <area> <file or folder…>
//!       puts the texts those files use, and no area lists yet, into locales/<area>/en.json
//!   cargo run -q -p wraithgrid-i18n -- todo <language> [area]
//!       what the language still lacks, as JSON: the text and its note

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Map, Value};
use wraithgrid_i18n::{scan, Lang};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("")
}

fn locales() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("locales")
}

fn rust_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        inside.sort();
        inside.iter().for_each(|p| rust_files(p, out));
    } else if path.extension().is_some_and(|e| e == "rs") {
        out.push(path.to_path_buf());
    }
}

fn read(path: &Path) -> Result<Map<String, Value>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(Map::new());
    };
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn areas() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(locales())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// Every key of every area, as on disk now (not as built in).
fn known() -> Result<Vec<String>, String> {
    let mut all = vec![];
    for a in areas() {
        all.extend(read(&a.join("en.json"))?.into_iter().map(|(k, _)| k));
    }
    Ok(all)
}

fn run(args: &[String]) -> Result<(), String> {
    let mut files = vec![];
    let sources = |paths: &[String], files: &mut Vec<PathBuf>| -> Result<(), String> {
        for p in paths {
            let p = Path::new(p);
            if !p.exists() {
                return Err(format!("{}: not found", p.display()));
            }
            rust_files(p, files);
        }
        Ok(())
    };
    match args.first().map(String::as_str) {
        Some("list") => {
            let counts = args.iter().any(|a| a == "--counts");
            let paths: Vec<String> = args[1..]
                .iter()
                .filter(|a| *a != "--counts")
                .cloned()
                .collect();
            if paths.is_empty() {
                rust_files(&crates().join("app/src"), &mut files);
            } else {
                sources(&paths, &mut files)?;
            }
            let known = known()?;
            let mut total = 0;
            for f in &files {
                let src =
                    std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
                let found = scan::untranslated(&src, |t| known.iter().any(|k| k == t));
                total += found.len();
                if counts && !found.is_empty() {
                    println!("{:5} {}", found.len(), f.display());
                } else if !counts {
                    for l in found {
                        println!("{}:{}: {} {:?}", f.display(), l.line, l.call, l.text);
                    }
                }
            }
            println!("{total} in {} files", files.len());
        }
        Some("add") if args.len() > 2 => {
            sources(&args[2..], &mut files)?;
            let known = known()?;
            let dir = locales().join(&args[1]);
            let path = dir.join("en.json");
            let mut out = read(&path)?;
            let before = out.len();
            for f in &files {
                let src =
                    std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
                for u in scan::keys(&src) {
                    if !known.contains(&u.key) {
                        out.entry(u.key).or_insert_with(|| "".into());
                    }
                }
            }
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let text = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
            std::fs::write(&path, text + "\n").map_err(|e| e.to_string())?;
            println!(
                "{} new in {}: write a note for each",
                out.len() - before,
                path.display()
            );
        }
        Some("todo") if args.len() > 1 => {
            let lang = Lang::parse(&args[1]).ok_or("not a language of the app")?;
            let mut out = Map::new();
            for a in areas() {
                if args.get(2).is_some_and(|want| !a.ends_with(want)) {
                    continue;
                }
                let have = read(&a.join(format!("{}.json", lang.code())))?;
                let en = read(&a.join("en.json"))?;
                out.extend(en.into_iter().filter(|(k, _)| !have.contains_key(k)));
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
            );
        }
        _ => {
            return Err(
                "list [--counts] [path…] | add <area> <path…> | todo <language> [area]".into(),
            )
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("i18n: {e}");
            ExitCode::FAILURE
        }
    }
}
