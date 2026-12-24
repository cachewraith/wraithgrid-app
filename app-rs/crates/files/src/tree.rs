//! The tree as the view draws it: which folders are open, what is known of each, and the flat
//! list of rows. Only opened folders are ever read, and only rows on screen are drawn.

use std::collections::{BTreeSet, HashMap};

use crate::dir::{Entry, Link};
use crate::place;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The path from the project's folder.
    pub rel: String,
    pub depth: usize,
    pub dir: bool,
    pub open: bool,
    pub link: Option<Link>,
}

impl Row {
    pub fn name(&self) -> &str {
        place::name(&self.rel)
    }
}

#[derive(Debug, Default)]
pub struct Tree {
    /// Each folder read so far, by its path (empty: the top).
    folders: HashMap<String, Vec<Entry>>,
    open: BTreeSet<String>,
}

impl Tree {
    /// The folders whose files show: the top and every open one under open ones.
    pub fn shown(&self) -> Vec<String> {
        let mut out = vec![String::new()];
        out.extend(self.open.iter().filter(|d| self.visible(d)).cloned());
        out
    }

    fn visible(&self, rel: &str) -> bool {
        place::above(rel).all(|d| self.open.contains(d))
    }

    pub fn loaded(&self, rel: &str) -> bool {
        self.folders.contains_key(rel)
    }

    /// What a folder holds now; false when nothing moved.
    pub fn set(&mut self, rel: &str, entries: Vec<Entry>) -> bool {
        if self.folders.get(rel) == Some(&entries) {
            return false;
        }
        self.folders.insert(rel.to_string(), entries);
        true
    }

    /// A folder that is gone, with everything known under it.
    pub fn forget(&mut self, rel: &str) {
        self.folders.retain(|d, _| !place::within(d, rel));
        self.open.retain(|d| !place::within(d, rel));
    }

    /// Opens or closes a folder; true when it is open now.
    pub fn toggle(&mut self, rel: &str) -> bool {
        if self.open.remove(rel) {
            return false;
        }
        self.open.insert(rel.to_string());
        true
    }

    pub fn is_open(&self, rel: &str) -> bool {
        self.open.contains(rel)
    }

    pub fn close_all(&mut self) {
        self.open.clear();
    }

    /// Opens every folder above `rel`, so its row shows.
    pub fn reveal(&mut self, rel: &str) {
        self.open.extend(place::above(rel).map(String::from));
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        self.push("", 0, &mut out);
        out
    }

    fn push(&self, dir: &str, depth: usize, out: &mut Vec<Row>) {
        for e in self.folders.get(dir).into_iter().flatten() {
            let rel = place::child(dir, &e.name);
            let open = e.dir && self.open.contains(&rel);
            out.push(Row {
                rel: rel.clone(),
                depth,
                dir: e.dir,
                open,
                link: e.link,
            });
            // A link to a folder above itself could be opened on and on: 40 deep is enough.
            if open && depth < 40 {
                self.push(&rel, depth + 1, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            dir,
            link: None,
        }
    }

    #[test]
    fn rows_follow_the_open_folders() {
        let mut t = Tree::default();
        assert!(t.set("", vec![e("src", true), e("a.md", false)]));
        assert!(!t.set("", vec![e("src", true), e("a.md", false)]));
        assert_eq!(t.rows().len(), 2);
        assert!(t.toggle("src"));
        t.set("src", vec![e("deep", true), e("b.rs", false)]);
        let rows = t.rows();
        let shown: Vec<_> = rows.iter().map(|r| (r.rel.as_str(), r.depth)).collect();
        assert_eq!(
            shown,
            [("src", 0), ("src/deep", 1), ("src/b.rs", 1), ("a.md", 0)]
        );
        assert_eq!(rows[2].name(), "b.rs");
        assert!(!t.toggle("src"));
        assert_eq!(t.rows().len(), 2);
    }

    #[test]
    fn only_folders_in_view_are_read_again() {
        let mut t = Tree::default();
        t.reveal("a/b/c.rs");
        assert_eq!(t.shown(), ["", "a", "a/b"]);
        t.toggle("a");
        assert_eq!(t.shown(), [""]);
        assert!(t.is_open("a/b"));
        t.toggle("a");
        t.forget("a/b");
        assert_eq!(t.shown(), ["", "a"]);
        t.close_all();
        assert_eq!(t.shown(), [""]);
    }
}
