//! What a plugin keeps: `<userData>/plugins/<id>/data/` (its storage, settings, secrets and
//! log). Written with `write_file_atomic`, so only the user can read it. It belongs to a plugin
//! *and* where it came from: the same id from another source starts with nothing.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use wraithgrid_i18n::t;

use serde_json::{Map, Value};
use wraithgrid_core::store::write_file_atomic;

use crate::manifest::{FieldKind, Manifest};

pub const STORAGE_MAX: usize = 1024 * 1024;
const WRITTEN_A_DAY: usize = 50 * 1024 * 1024;
const LOG_MAX: usize = 256 * 1024;
const LINE_MAX: usize = 2000;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

fn read_map(file: &Path) -> Map<String, Value> {
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write(dir: &Path, name: &str, text: &str) -> Result<(), String> {
    fs::create_dir_all(dir)
        .and_then(|()| write_file_atomic(&dir.join(name), text))
        .map_err(|e| format!("It could not be saved: {e}"))
}

/// The plugin's own keys and values.
pub struct Storage {
    dir: PathBuf,
    all: BTreeMap<String, String>,
    size: usize,
    dirty: bool,
    /// Bytes written since `day` (days since 1970).
    written: usize,
    day: i64,
}

impl Storage {
    pub fn open(dir: &Path) -> Storage {
        let all: BTreeMap<String, String> = fs::read_to_string(dir.join("storage.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Storage {
            dir: dir.to_path_buf(),
            size: all.iter().map(|(k, v)| k.len() + v.len()).sum(),
            all,
            dirty: false,
            written: 0,
            day: 0,
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.all.get(key).map(String::as_str)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.all.keys().map(String::as_str)
    }

    pub fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), &'static str> {
        if key.is_empty() || key.len() > 200 {
            return Err("a key has 1 to 200 characters");
        }
        let old = self.all.get(key).map_or(0, |v| key.len() + v.len());
        let new = value.map_or(0, |v| key.len() + v.len());
        if self.size - old + new > STORAGE_MAX {
            return Err("its storage is full (1 MB)");
        }
        let today = now_ms() / 86_400_000;
        if self.day != today {
            (self.day, self.written) = (today, 0);
        }
        if self.written > WRITTEN_A_DAY {
            return Err("it has written more than 50 MB today");
        }
        self.size = self.size - old + new;
        match value {
            Some(v) => self.all.insert(key.into(), v.into()),
            None => self.all.remove(key),
        };
        self.dirty = true;
        Ok(())
    }

    /// Written once per message to the plugin, however often it changed something.
    pub fn flush(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        let text = serde_json::to_string(&self.all).unwrap_or_default();
        self.written += text.len();
        write(&self.dir, "storage.json", &text)
    }
}

/// The values of a plugin's settings, defaults filled in. Secrets are in a file of their own.
pub fn settings(dir: &Path, m: &Manifest) -> Map<String, Value> {
    let (plain, secret) = (
        read_map(&dir.join("settings.json")),
        read_map(&dir.join("secrets.json")),
    );
    (m.settings.iter())
        .map(|f| {
            let saved = match f.kind {
                FieldKind::Secret => secret.get(&f.id),
                _ => plain.get(&f.id),
            };
            let v = saved.and_then(|v| f.kind.accept(v));
            (f.id.clone(), v.unwrap_or_else(|| f.kind.default_value()))
        })
        .collect()
}

/// Keeps one setting; null puts the default back (and deletes a secret).
pub fn set_setting(dir: &Path, m: &Manifest, id: &str, value: &Value) -> Result<(), String> {
    let field = m.field(id).ok_or(t!("There is no such setting."))?;
    let name = match field.kind {
        FieldKind::Secret => "secrets.json",
        _ => "settings.json",
    };
    let mut all = read_map(&dir.join(name));
    if value.is_null() {
        all.remove(id);
    } else {
        let v = field
            .kind
            .accept(value)
            .ok_or(t!("That value doesn't fit."))?;
        all.insert(id.into(), v);
    }
    write(dir, name, &Value::Object(all).to_string())
}

/// Adds lines to the plugin's log, the oldest go once it is full.
pub fn log(dir: &Path, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let file = dir.join("log.txt");
    let at = wraithgrid_core::store::iso_timestamp(SystemTime::now());
    let mut new = String::new();
    for l in lines {
        let l = crate::text::line(l, LINE_MAX);
        new.push_str(&format!("{at} {l}\n"));
    }
    let size = fs::metadata(&file).map_or(0, |m| m.len() as usize);
    if size + new.len() <= LOG_MAX {
        let mut o = fs::OpenOptions::new();
        o.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            o.mode(0o600);
        }
        let _ = fs::create_dir_all(dir);
        if let Ok(mut f) = o.open(&file) {
            let _ = f.write_all(new.as_bytes());
        }
        return;
    }
    let mut old = fs::read_to_string(&file).unwrap_or_default();
    old.push_str(&new);
    let from = old.len().saturating_sub(LOG_MAX / 2);
    let from = old[floor(&old, from)..]
        .find('\n')
        .map_or(old.len(), |i| floor(&old, from) + i + 1);
    let _ = write(dir, "log.txt", &old[from..]);
}

fn floor(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn read_log(dir: &Path) -> String {
    fs::read_to_string(dir.join("log.txt")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn storage_keeps_its_size_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Storage::open(dir.path());
        s.set("a", Some("1")).unwrap();
        s.set("b", Some("2")).unwrap();
        s.set("b", None).unwrap();
        assert!(s.set("big", Some(&"x".repeat(STORAGE_MAX))).is_err());
        assert!(s.set("", Some("x")).is_err());
        s.flush().unwrap();
        let s = Storage::open(dir.path());
        assert_eq!((s.get("a"), s.get("b"), s.size), (Some("1"), None, 2));
    }

    #[test]
    fn a_secret_is_kept_apart_from_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let m = json!({ "id": "x", "name": "X", "author": "A", "version": "1.0.0", "api": "1.0",
            "settings": [{ "id": "key", "label": "Key", "kind": "secret" },
                         { "id": "n", "label": "N", "kind": "number", "min": 1, "max": 9, "default": 3 }] });
        let m = Manifest::parse(m.to_string().as_bytes()).unwrap();
        set_setting(dir.path(), &m, "key", &json!("abc")).unwrap();
        set_setting(dir.path(), &m, "n", &json!(5)).unwrap();
        assert!(set_setting(dir.path(), &m, "n", &json!(50)).is_err());
        assert!(set_setting(dir.path(), &m, "other", &json!(1)).is_err());
        let plain = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(!plain.contains("abc"));
        assert_eq!(
            Value::Object(settings(dir.path(), &m)),
            json!({ "key": "abc", "n": 5 })
        );
        set_setting(dir.path(), &m, "key", &Value::Null).unwrap();
        assert_eq!(settings(dir.path(), &m)["key"], Value::Null);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |f: &str| {
                fs::metadata(dir.path().join(f))
                    .unwrap()
                    .permissions()
                    .mode()
            };
            assert_eq!(mode("secrets.json") & 0o077, 0);
        }
    }

    #[test]
    fn the_log_loses_its_oldest_lines() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..400 {
            log(dir.path(), &[format!("{i} {}", "ខ".repeat(400))]);
        }
        let all = read_log(dir.path());
        assert!(all.len() <= LOG_MAX && all.contains(" 399 ") && !all.contains("Z 0 "));
        assert!(all.lines().all(|l| l.starts_with("20")));
    }
}
