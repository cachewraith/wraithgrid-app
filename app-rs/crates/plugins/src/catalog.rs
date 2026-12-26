//! The catalog (ADR 0007, section 7): one `plugins.json` in a public repository. Every entry
//! names a commit and the SHA-256 of each file, so what was reviewed is what installs. Nothing
//! else in it is trusted: names, addresses and sizes are checked, and the downloaded manifest
//! has to say the same as the entry.

use std::collections::BTreeMap;
use std::time::Duration;
use wraithgrid_i18n::t;

use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use wraithgrid_themes::{FetchFn, FetchRequest};

use crate::engine::MODULE_MAX;
use crate::manifest::{Manifest, FILE, ID_MAX, MANIFEST_MAX, MODULE};
use crate::permission::{Asks, Wanted};
use crate::text::{is_id, line, version};

/// Fixed on purpose: the app never reads a catalog from an address in the config or the UI.
pub const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/cachewraith/wraithgrid-plugins/main/plugins.json";
pub const SHOT: &str = "screenshot.png";
const CATALOG_MAX: usize = 1024 * 1024;
const SHOT_MAX: usize = 1_500_000;
const ENTRIES_MAX: usize = 500;
const TIMEOUT: Duration = Duration::from_secs(20);
const PARALLEL: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    /// `owner/repo` on GitHub.
    pub repo: String,
    pub commit: String,
    /// The folder in it, for a repository with several plugins ('' : its top).
    pub path: String,
    pub version: String,
    /// The SHA-256 of each file, by its name.
    pub files: BTreeMap<String, String>,
    pub asks: Asks,
}

/// A build that must not run, whoever has it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Blocked {
    pub id: String,
    pub wasm: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    pub blocked: Vec<Blocked>,
}

/// An entry with its manifest, as the page lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub entry: Entry,
    pub manifest: Manifest,
}

#[derive(Deserialize)]
struct Raw {
    format: u32,
    plugins: Vec<serde_json::Value>,
    #[serde(default)]
    blocked: Vec<Blocked>,
}

#[derive(Deserialize)]
struct RawEntry {
    id: String,
    repo: String,
    commit: String,
    #[serde(default)]
    path: String,
    version: String,
    files: BTreeMap<String, String>,
    #[serde(default)]
    permissions: Vec<Wanted>,
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_repo(s: &str) -> bool {
    let part = |p: &str, max: usize| {
        (1..=max).contains(&p.len())
            && p != "."
            && p != ".."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    s.split_once('/')
        .is_some_and(|(o, r)| part(o, 39) && !o.contains(['.', '_']) && part(r, 100))
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Entry {
    fn parse(v: &serde_json::Value) -> Option<Entry> {
        let r = RawEntry::deserialize(v).ok()?;
        let path_ok = r.path.is_empty() || r.path.split('/').all(|p| is_id(p, 60));
        let names = [FILE, MODULE, SHOT];
        let files_ok = (r.files.iter()).all(|(n, h)| names.contains(&n.as_str()) && hex(h, 64))
            && r.files.contains_key(FILE)
            && r.files.contains_key(MODULE);
        let fine = is_id(&r.id, ID_MAX)
            && is_repo(&r.repo)
            && hex(&r.commit, 40)
            && version(&r.version).is_some()
            && path_ok
            && files_ok;
        Some(Entry {
            asks: Asks::parse(&r.permissions).ok().filter(|_| fine)?,
            id: r.id,
            repo: r.repo,
            commit: r.commit,
            path: r.path,
            version: r.version,
            files: r.files,
        })
    }

    fn url(&self, file: &str) -> String {
        let sep = if self.path.is_empty() { "" } else { "/" };
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}{sep}{file}",
            self.repo, self.commit, self.path
        )
    }

    /// Where its source can be read.
    pub fn page(&self) -> String {
        format!(
            "https://github.com/{}/tree/{}/{}",
            self.repo, self.commit, self.path
        )
    }

    /// One of its files, exactly as it was listed.
    pub fn file(&self, fetch: &FetchFn, name: &str) -> Result<Vec<u8>, String> {
        let want = self
            .files
            .get(name)
            .ok_or(t!("The catalog doesn't list it."))?;
        let max = match name {
            MODULE => MODULE_MAX,
            SHOT => SHOT_MAX,
            _ => MANIFEST_MAX,
        };
        let bytes = get(fetch, &self.url(name), max)?;
        if &sha256(&bytes) != want {
            return Err(t!(
                "{name} is not the file the catalog lists. Nothing was installed.",
                name = name
            ));
        }
        Ok(bytes)
    }

    /// Its manifest, which has to say what the catalog says.
    pub fn manifest(&self, fetch: &FetchFn) -> Result<(Manifest, Vec<u8>), String> {
        let bytes = self.file(fetch, FILE)?;
        let m = Manifest::parse(&bytes)?;
        if m.id != self.id || m.version != self.version || m.asks != self.asks {
            return Err(
                t!("Its manifest and the catalog don't agree. Nothing was installed.").into(),
            );
        }
        Ok((m, bytes))
    }
}

fn get(fetch: &FetchFn, url: &str, max: usize) -> Result<Vec<u8>, String> {
    let r = fetch(&FetchRequest {
        url,
        user_agent: "Wraithgrid",
        timeout: TIMEOUT,
        max_bytes: max,
    })
    .map_err(|_| t!("GitHub could not be reached. Check your connection.").to_string())?;
    if r.status != 200 {
        return Err(t!(
            "The catalog can’t be read: GitHub answered with {status}.",
            status = r.status
        ));
    }
    if r.body.len() > max {
        return Err(t!("A file is larger than it may be.").into());
    }
    Ok(r.body)
}

impl Catalog {
    /// An entry that can't be read is left out; the others still show.
    pub fn parse(bytes: &[u8]) -> Result<Catalog, String> {
        let bad = || t!("The plugin catalog can't be read.").to_string();
        let raw: Raw = serde_json::from_slice(bytes).map_err(|_| bad())?;
        if raw.format != 1 {
            return Err(t!("The plugin catalog needs a newer Wraithgrid.").into());
        }
        let mut entries: Vec<Entry> = Vec::new();
        for e in (raw.plugins.iter()).filter_map(Entry::parse) {
            if entries.len() < ENTRIES_MAX && !entries.iter().any(|o| o.id == e.id) {
                entries.push(e);
            }
        }
        let blocked = (raw.blocked.into_iter())
            .filter(|b| hex(&b.wasm, 64))
            .map(|b| Blocked {
                reason: line(&b.reason, 200),
                ..b
            })
            .collect();
        Ok(Catalog { entries, blocked })
    }

    pub fn read(fetch: &FetchFn) -> Result<Catalog, String> {
        Catalog::parse(&get(fetch, CATALOG_URL, CATALOG_MAX)?)
    }

    /// Every entry's manifest, a few at a time. One that can't be read is left out.
    pub fn listed(&self, fetch: &FetchFn) -> Vec<Listed> {
        let mut out = Vec::new();
        for some in self.entries.chunks(PARALLEL) {
            std::thread::scope(|s| {
                let jobs: Vec<_> = (some.iter())
                    .map(|e| s.spawn(move || e.manifest(fetch).ok()))
                    .collect();
                for (e, j) in some.iter().zip(jobs) {
                    if let Ok(Some((manifest, _))) = j.join() {
                        out.push(Listed {
                            entry: e.clone(),
                            manifest,
                        });
                    }
                }
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry() -> serde_json::Value {
        json!({ "id": "a", "repo": "octo/a", "commit": "a".repeat(40), "version": "1.0.0",
            "files": { FILE: "0".repeat(64), MODULE: "1".repeat(64) } })
    }

    #[test]
    fn entries_that_are_wrong_are_left_out() {
        let good = entry();
        for (key, v) in [
            ("id", json!("../a")),
            ("repo", json!("octo/../../x")),
            ("repo", json!("octo")),
            ("commit", json!("main")),
            ("version", json!("latest")),
            ("path", json!("../x")),
            ("files", json!({ FILE: "0".repeat(64) })),
            (
                "files",
                json!({ FILE: "0".repeat(64), MODULE: "1".repeat(64), "run.sh": "2".repeat(64) }),
            ),
            ("permissions", json!([{ "kind": "run" }])),
        ] {
            let mut e = entry();
            e[key] = v;
            assert_eq!(Entry::parse(&e), None, "{e}");
        }
        let mut twice = entry();
        twice["repo"] = json!("evil/a");
        let c = json!({ "format": 1, "plugins": [good, twice, 7],
            "blocked": [{ "id": "b", "wasm": "2".repeat(64), "reason": "Bad\u{202e}" }] });
        let c = Catalog::parse(c.to_string().as_bytes()).unwrap();
        assert_eq!((c.entries.len(), c.entries[0].repo.as_str()), (1, "octo/a"));
        assert_eq!(c.blocked[0].reason, "Bad");
        assert!(Catalog::parse(b"{\"format\":2,\"plugins\":[]}").is_err());
    }

    #[test]
    fn a_file_is_asked_for_at_its_commit() {
        let mut e = Entry::parse(&entry()).unwrap();
        let at = format!(
            "https://raw.githubusercontent.com/octo/a/{}",
            "a".repeat(40)
        );
        assert_eq!(e.url(MODULE), format!("{at}/plugin.wasm"));
        e.path = "samples/notes".into();
        assert_eq!(e.url(MODULE), format!("{at}/samples/notes/plugin.wasm"));
    }
}
