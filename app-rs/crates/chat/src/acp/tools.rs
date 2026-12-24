//! An ACP tool call as the chat draws it: its card, its output, and whether an edit stays in
//! the chat's folder. Agents tell a call in pieces (`tool_call`, then `tool_call_update`s with
//! what changed), so the pieces are kept together here.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::json::{get, objects, s};
use crate::types::{clip, TodoItem, TodoStatus, ToolKind, ToolPreview, CLIP_MAX};

/// What a side of a diff may show (as claude's).
const DIFF_MAX: usize = 6000;

/// A tool call so far.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AcpTool {
    call: Value,
    /// Its result was shown.
    pub done: bool,
}

/// How it is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcpCard {
    pub name: String,
    pub kind: ToolKind,
    pub subtitle: String,
    pub preview: Option<ToolPreview>,
}

/// Fields a later piece replaces.
const FIELDS: [&str; 6] = ["title", "name", "kind", "content", "locations", "rawInput"];

fn said(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(x) => !x.is_empty(),
        Value::Array(x) => !x.is_empty(),
        Value::Object(x) => !x.is_empty(),
        _ => true,
    }
}

impl AcpTool {
    /// A `tool_call` or `tool_call_update`: what it says replaces what was known.
    pub fn update(&mut self, piece: &Value) {
        self.take(piece, |_| true);
    }

    /// A permission request's copy of the call: only fills in what isn't known (Copilot names
    /// every edit "Edit file" there).
    pub fn fill(&mut self, piece: &Value) {
        self.take(piece, |known| !said(known));
    }

    fn take(&mut self, piece: &Value, replaces: impl Fn(&Value) -> bool) {
        if !self.call.is_object() {
            self.call = Value::Object(Default::default());
        }
        for f in FIELDS {
            let v = get(piece, f);
            // Output doesn't replace the diff a card shows.
            let keeps_diff = f == "content" && !has_diff(piece) && has_diff(&self.call);
            if said(v) && !keeps_diff && replaces(get(&self.call, f)) {
                self.call[f] = v.clone();
            }
        }
    }

    pub fn card(&self) -> AcpCard {
        let c = &self.call;
        let input = get(c, "rawInput");
        let title = s(c, "title");
        let named = [s(c, "name"), title]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or("Tool");
        let card = |name: &str, kind, subtitle: &str, preview| AcpCard {
            name: name.into(),
            kind,
            subtitle: subtitle.into(),
            preview,
        };
        let todos = todos(objects(input, "todos"));
        if !todos.is_empty() {
            let preview = Some(ToolPreview::Todos { items: todos });
            return card("Todo", ToolKind::Todo, "", preview);
        }
        let paths = paths(c);
        let path = paths.join(", ");
        let file = if path.is_empty() { title } else { &path };
        match s(c, "kind") {
            "execute" => {
                let cmd = [s(input, "command"), title.trim_matches('`')]
                    .into_iter()
                    .find(|x| !x.is_empty())
                    .unwrap_or("");
                let preview = (!cmd.is_empty()).then(|| ToolPreview::Code { text: cmd.into() });
                card("Shell", ToolKind::Shell, cmd, preview)
            }
            "edit" => card("Edit", ToolKind::Edit, file, diff_preview(c)),
            "delete" => card("Delete", ToolKind::Edit, file, None),
            "move" => card("Move", ToolKind::Edit, title, None),
            "read" => card("Read", ToolKind::Read, file, None),
            "search" => card("Search", ToolKind::Search, title, None),
            "fetch" => card("Web", ToolKind::Web, title, None),
            _ => {
                let more = if title == named { "" } else { title };
                card(named, ToolKind::Other, more, None)
            }
        }
    }

    /// An edit shown with its diff, where every path it or the permission request `asked`
    /// names is inside `root`: what "Accept edits" may allow by itself. `.git` is not part of
    /// the work (a hook there would run).
    pub fn edits_inside(&self, asked: &Value, root: &Path) -> bool {
        let named: Vec<String> = [paths(&self.call), paths(asked)].concat();
        let edit = |c: &Value| matches!(s(c, "kind"), "edit" | "");
        edit(asked)
            && s(&self.call, "kind") == "edit"
            && has_diff(&self.call)
            && !named.is_empty()
            && named.iter().all(|p| inside(root, Path::new(p)))
    }

    /// Approving it changes how the agent works, not one step (leaving plan mode).
    pub fn switches_mode(&self) -> bool {
        s(&self.call, "kind") == "switch_mode"
    }
}

fn has_diff(call: &Value) -> bool {
    objects(call, "content")
        .iter()
        .any(|c| s(c, "type") == "diff")
}

/// Every file the call names, each once.
fn paths(call: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let diffs = objects(call, "content");
    let diffs = diffs.iter().filter(|c| s(c, "type") == "diff");
    for p in diffs
        .map(|d| s(d, "path"))
        .chain(objects(call, "locations").iter().map(|l| s(l, "path")))
        .filter(|p| !p.is_empty())
    {
        if !out.iter().any(|x| x == p) {
            out.push(p.into());
        }
    }
    out
}

fn diff_preview(call: &Value) -> Option<ToolPreview> {
    let content = objects(call, "content");
    let diffs: Vec<&&Value> = content.iter().filter(|c| s(c, "type") == "diff").collect();
    match diffs[..] {
        [] => None,
        [d] => Some(ToolPreview::Diff {
            path: s(d, "path").into(),
            before: clip(s(d, "oldText"), DIFF_MAX),
            after: clip(s(d, "newText"), DIFF_MAX),
        }),
        _ => {
            let mut text = String::new();
            for d in diffs {
                text.push_str(&format!("--- {}\n", s(d, "path")));
                for (sign, side) in [('-', "oldText"), ('+', "newText")] {
                    for line in s(d, side).lines() {
                        text.push(sign);
                        text.push_str(line);
                        text.push('\n');
                    }
                }
            }
            Some(ToolPreview::Code {
                text: clip(&text, DIFF_MAX * 2),
            })
        }
    }
}

/// A task list, from a plan's entries or a to-do tool's input.
pub fn todos(entries: Vec<&Value>) -> Vec<TodoItem> {
    entries
        .into_iter()
        .filter(|e| !s(e, "content").is_empty())
        .map(|e| TodoItem {
            text: s(e, "content").into(),
            status: match s(e, "status") {
                "completed" => TodoStatus::Done,
                "in_progress" => TodoStatus::Active,
                _ => TodoStatus::Pending,
            },
        })
        .collect()
}

/// What the agents add to a command's output about its exit.
static EXIT_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(?:<shellId: \S+ completed with exit code (-?\d+)>|Exit code: (-?\d+)|\(no output\))\s*\z",
    )
    .expect("valid regex")
});

/// A finished call → its card's output and whether it failed.
pub fn result_of(piece: &Value) -> (String, bool) {
    let raw = get(piece, "rawOutput");
    let blocks: Vec<&str> = objects(piece, "content")
        .into_iter()
        .filter(|c| s(c, "type") == "content")
        .map(|c| s(get(c, "content"), "text"))
        .filter(|t| !t.is_empty())
        .collect();
    let mut out = if blocks.is_empty() {
        ["output", "content", "error", "message"]
            .into_iter()
            .map(|k| s(raw, k))
            .chain(raw.as_str())
            .find(|t| !t.is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        blocks.join("\n")
    };
    let mut code = get(get(raw, "metadata"), "exit").as_i64().or_else(|| {
        objects(raw, "contents")
            .iter()
            .find_map(|c| get(c, "exitCode").as_i64())
    });
    while let Some(m) = EXIT_NOTE.captures(&out) {
        code = code.or_else(|| m.get(1).or(m.get(2))?.as_str().parse().ok());
        let at = m.get(0).map_or(0, |m| m.start());
        out.truncate(at);
    }
    let failed = s(piece, "status") == "failed";
    let out = match code.filter(|c| *c != 0) {
        // The code first, as the other CLIs' rows say it (#181).
        Some(c) => {
            return (
                clip(format!("Exit code {c}\n{out}").trim_end(), CLIP_MAX),
                true,
            )
        }
        None => out,
    };
    (clip(&out, CLIP_MAX), failed)
}

/// `path` is in `root`, links followed as far as it exists.
fn inside(root: &Path, path: &Path) -> bool {
    let bad = |c: Component| match c {
        Component::ParentDir => true,
        Component::Normal(n) => n.eq_ignore_ascii_case(".git"),
        _ => false,
    };
    if path.components().any(bad) {
        return false;
    }
    let (Ok(root), full) = (root.canonicalize(), root.join(path)) else {
        return false;
    };
    let mut at: PathBuf = full;
    loop {
        // A link to nowhere can't be followed, but writing through it would.
        if at.is_symlink() || at.exists() {
            let Ok(real) = at.canonicalize() else {
                return false;
            };
            return real
                .strip_prefix(&root)
                .is_ok_and(|rest| !rest.components().any(bad));
        }
        if !at.pop() {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(call: Value) -> AcpTool {
        let mut t = AcpTool::default();
        t.update(&call);
        t
    }

    fn edit(path: &str) -> AcpTool {
        tool(json!({ "kind": "edit", "title": "x", "content": [
            { "type": "diff", "path": path, "oldText": "a", "newText": "b" }
        ] }))
    }

    #[test]
    fn only_edits_in_the_folder_go_by_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        let at = |p: &str| root.join(p).to_string_lossy().into_owned();
        assert!(edit(&at("src/a.rs")).edits_inside(&Value::Null, &root));
        assert!(edit(&at("new/deep/a.rs")).edits_inside(&Value::Null, &root));
        assert!(edit("src/a.rs").edits_inside(&Value::Null, &root));
        for no in [
            at("../other/a.rs"),
            at("src/../../a.rs"),
            at(".git/hooks/pre-commit"),
            dir.path().join("a.rs").to_string_lossy().into_owned(),
            "/etc/passwd".into(),
        ] {
            assert!(!edit(&no).edits_inside(&Value::Null, &root), "{no}");
        }
        // One path outside is enough; so is no diff to show, or another kind.
        let mut two = edit(&at("src/a.rs"));
        two.update(&json!({ "locations": [{ "path": "/etc/passwd" }] }));
        assert!(!two.edits_inside(&Value::Null, &root));
        // The request itself names another file, or another kind of step.
        for asked in [
            json!({ "locations": [{ "path": "/etc/passwd" }] }),
            json!({ "kind": "execute" }),
        ] {
            assert!(
                !edit(&at("src/a.rs")).edits_inside(&asked, &root),
                "{asked}"
            );
        }
        let bare = json!({ "kind": "edit", "locations": [{ "path": at("src/a.rs") }] });
        assert!(!tool(bare).edits_inside(&Value::Null, &root));
        let mut run = edit(&at("src/a.rs"));
        run.update(&json!({ "kind": "execute" }));
        assert!(!run.edits_inside(&Value::Null, &root));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_is_outside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("none"), root.join("dangling")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::os::unix::fs::symlink(root.join(".git"), root.join("g")).unwrap();
        for no in ["out/a.rs", "dangling", "g/config"] {
            assert!(!inside(&root, Path::new(no)), "{no}");
        }
    }

    #[test]
    fn a_permission_request_fills_in_what_is_missing() {
        let mut t = edit("/w/a.rs");
        t.fill(&json!({ "title": "Edit file", "kind": "edit", "locations": [{ "path": "/w/a.rs" }],
            "content": [{ "type": "diff", "path": "/w/a.rs", "oldText": "other", "newText": "c" }] }));
        let card = t.card();
        assert_eq!(
            (card.name.as_str(), card.subtitle.as_str()),
            ("Edit", "/w/a.rs")
        );
        assert!(matches!(card.preview, Some(ToolPreview::Diff { before, .. }) if before == "a"));
    }

    #[test]
    fn exit_codes_lead_the_output() {
        let text = |t: &str| json!({ "type": "content", "content": { "type": "text", "text": t } });
        // copilot, opencode 2, opencode 1.
        let copilot = json!({ "status": "completed",
            "content": [text("oops\n<shellId: 1 completed with exit code 3>")] });
        assert_eq!(result_of(&copilot), ("Exit code 3\noops".into(), true));
        let two = json!({ "status": "completed", "content": [text("(no output)"), text("Exit code: 3")],
            "rawOutput": { "metadata": { "exit": 3 } } });
        assert_eq!(result_of(&two), ("Exit code 3".into(), true));
        let fine = json!({ "status": "completed", "content": [text("ran\n<shellId: 0 completed with exit code 0>")] });
        assert_eq!(result_of(&fine), ("ran\n".into(), false));
        let refused = json!({ "status": "failed", "rawOutput": { "message": "The user rejected this tool call." } });
        assert_eq!(
            result_of(&refused),
            ("The user rejected this tool call.".into(), true)
        );
    }

    #[test]
    fn several_files_in_one_edit_show_as_text() {
        let t = tool(json!({ "kind": "edit", "content": [
            { "type": "diff", "path": "a", "oldText": "1", "newText": "2" },
            { "type": "diff", "path": "b", "oldText": null, "newText": "3" }
        ] }));
        let card = t.card();
        assert_eq!(card.subtitle, "a, b");
        assert_eq!(
            card.preview,
            Some(ToolPreview::Code {
                text: "--- a\n-1\n+2\n--- b\n+3\n".into()
            })
        );
    }
}
