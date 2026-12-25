//! The icon of a file or folder by its name (#291): Material Icon Theme's own drawings and its
//! table of names (`assets/file-icons.json`, made by `scripts/gen-icons.py`; MIT licence, see
//! docs/licenses/material-icon-theme.txt), in their own colours.

use std::collections::HashMap;
use std::sync::OnceLock;

use gpui_kit::*;

use crate::shell::sidebar::{mit_icon, svg_icon_img, SvgIcon};

#[derive(serde::Deserialize)]
struct Table {
    /// Whole names, endings ("d.ts", "rs") and folders, lower case, to an icon's name.
    names: HashMap<String, String>,
    ends: HashMap<String, String>,
    folders: HashMap<String, String>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/file-icons.json")).expect("file-icons.json")
    })
}

/// The folders' drawings, as `mit:folder-src` and `mit:folder-src-open`.
fn folders() -> &'static HashMap<String, SvgIcon> {
    static ICONS: OnceLock<HashMap<String, SvgIcon>> = OnceLock::new();
    ICONS.get_or_init(|| {
        crate::shell::sidebar::parse_icons(include_str!("../assets/file-icons.json"))
    })
}

/// "rust" for `main.rs`: the whole name first, then the longest ending it knows.
fn file_kind(name: &str) -> Option<&'static str> {
    let (t, name) = (table(), name.to_lowercase());
    t.names
        .get(&name)
        .or_else(|| {
            name.match_indices('.')
                .find_map(|(i, _)| t.ends.get(&name[i + 1..]))
        })
        .map(String::as_str)
}

/// "src" for `src`, `.src` and `__src__`.
fn folder_kind(name: &str) -> Option<&'static str> {
    let (t, name) = (table(), name.to_lowercase());
    t.folders
        .get(&name)
        .or_else(|| t.folders.get(name.trim_matches(['.', '_', '-', '@'])))
        .map(String::as_str)
}

/// A file's icon, `size` CSS px; the plain sheet in `ink` for a name that says nothing.
pub fn file(name: &str, size: f32, ink: Hsla) -> AnyElement {
    match file_kind(name).and_then(mit_icon) {
        Some(icon) => svg_icon_img(icon, ink, size),
        None => crate::icons::named_or_blank("File", crate::page::z(size), ink).into_any_element(),
    }
}

pub fn folder(name: &str, open: bool, size: f32, ink: Hsla) -> AnyElement {
    let end = if open { "-open" } else { "" };
    let icon = folder_kind(name)
        .and_then(|k| folders().get(&format!("mit:folder-{k}{end}")))
        .or_else(|| folders().get(&format!("mit:folder{end}")));
    match icon {
        Some(icon) => svg_icon_img(icon, ink, size),
        None => {
            crate::icons::named_or_blank("Folder", crate::page::z(size), ink).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{file_kind, folder_kind, folders, mit_icon, table};
    use core::prelude::v1::test;

    #[test]
    fn names_have_their_icon() {
        for (name, kind) in [
            ("main.rs", Some("rust")),
            ("About.HTML", Some("html")),
            ("package.json", Some("nodejs")),
            ("data.json", Some("json")),
            ("README.md", Some("readme")),
            ("notes.md", Some("markdown")),
            ("deploy.sh", Some("console")),
            ("jobs.groovy", Some("groovy")),
            ("logo.png", Some("image")),
            ("types.d.ts", Some("typescript-def")),
            ("noidea", None),
        ] {
            assert_eq!(file_kind(name), kind, "{name}");
        }
        assert_eq!(folder_kind("src"), Some("src"));
        assert_eq!(folder_kind("__tests__"), Some("test"));
        assert_eq!(folder_kind(".github"), Some("github"));
        assert_eq!(folder_kind("whatever-this-is"), None);
    }

    #[test]
    fn every_name_in_the_table_has_a_drawing() {
        let t = table();
        for kind in t.names.values().chain(t.ends.values()) {
            assert!(mit_icon(kind).is_some(), "{kind}");
        }
        for kind in t.folders.values() {
            assert!(
                folders().contains_key(&format!("mit:folder-{kind}")),
                "{kind}"
            );
        }
        assert!(folders().contains_key("mit:folder"));
        assert!(folders().contains_key("mit:folder-open"));
    }
}
