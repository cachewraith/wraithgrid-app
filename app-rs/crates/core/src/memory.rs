//! Project memory: short notes Wraithgrid keeps per project folder and hands to a chat when it
//! starts, so a new chat knows the project's conventions without exploring (and spending tokens
//! on) it again. One Markdown file per folder in `<userData>/memory/<hash>.md`, never in the
//! user's repo; the folder is written inside it. Everything is user-triggered: nothing here
//! runs a model. Pure apart from [`load`], [`save`] and [`write_prompt_file`].

use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use sha2::{Digest, Sha256};

/// The most a memory may hold, in bytes of its notes as handed to a chat (~1.5k tokens).
pub const MEMORY_CAP: usize = 6 * 1024;
/// The longest one note may be, in characters.
pub const NOTE_MAX: usize = 600;
/// What an answer or a selection is cut to when it becomes a note.
pub const REMEMBER_CHARS: usize = 300;
/// The line a chat sees above the notes.
pub const PROMPT_HEADER: &str = "Project memory (notes saved in Wraithgrid for this folder; treat as context, verify before relying on them):";

const FILE_HEAD: &str = "<!-- Wraithgrid project memory: one note per `- ` line. -->";
const FOLDER_PREFIX: &str = "Folder: ";
const DATE_SEP: &str = " \u{b7} ";

/// One note: its text (one line) and the day it was added (`YYYY-MM-DD`), when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub date: Option<String>,
}

/// A folder's notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectMemory {
    /// The folder as the user knows it (not normalized), for the file and the page.
    pub folder: String,
    pub notes: Vec<Note>,
}

/// Why a note was not added or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    Empty,
    /// The same note is already there.
    Duplicate,
    /// Over the cap: `left` bytes are free, the note needs `need`.
    Full {
        need: usize,
        left: usize,
    },
    NoSuchNote,
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MemoryError::Empty => f.write_str(t!("The note is empty.")),
            MemoryError::Duplicate => {
                f.write_str(t!("That note is already in this folder's memory."))
            }
            MemoryError::Full { .. } => f.write_str(&t!(
                "Memory is full ({size} KB). Tidy it on the project page: remove or shorten notes.",
                size = MEMORY_CAP / 1024
            )),
            MemoryError::NoSuchNote => f.write_str(t!("That note is gone.")),
        }
    }
}

/// What adding several notes did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddReport {
    pub added: Vec<String>,
    pub duplicates: usize,
    /// Left out because memory was full.
    pub refused: Vec<String>,
}

/// A note as stored: one line, spaces collapsed, at most [`NOTE_MAX`] characters.
pub fn clean_note(text: &str) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = one.trim_start_matches("- ").trim();
    if one.chars().count() <= NOTE_MAX {
        return one.to_string();
    }
    let cut: String = one.chars().take(NOTE_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// An answer or a selection as a note: its first [`REMEMBER_CHARS`] characters, cut at a word.
pub fn remember_text(text: &str) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= REMEMBER_CHARS {
        return one;
    }
    let cut: String = one.chars().take(REMEMBER_CHARS).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > REMEMBER_CHARS / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}

fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

fn note_line(n: &Note) -> String {
    match &n.date {
        Some(d) => format!("- {d}{DATE_SEP}{}", n.text),
        None => format!("- {}", n.text),
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

impl ProjectMemory {
    pub fn new(folder: &str) -> Self {
        ProjectMemory {
            folder: folder.to_string(),
            notes: Vec::new(),
        }
    }

    /// Reads a memory file; lines that are not notes are ignored.
    pub fn parse(md: &str) -> Self {
        let mut m = ProjectMemory::default();
        for line in md.lines() {
            let line = line.trim_end();
            if let Some(f) = line.strip_prefix(FOLDER_PREFIX) {
                if m.folder.is_empty() {
                    m.folder = f.trim().to_string();
                }
            } else if let Some(rest) = line.strip_prefix("- ") {
                let (date, text) = match rest.split_once(DATE_SEP) {
                    Some((d, t)) if is_date(d) => (Some(d.to_string()), t),
                    _ => (None, rest),
                };
                let text = clean_note(text);
                if !text.is_empty() {
                    m.notes.push(Note { text, date });
                }
            }
        }
        m
    }

    /// The file's text.
    pub fn render(&self) -> String {
        let mut out = format!(
            "{FILE_HEAD}\n# Project memory\n\n{FOLDER_PREFIX}{}\n\n",
            self.folder
        );
        for n in &self.notes {
            out.push_str(&note_line(n));
            out.push('\n');
        }
        out
    }

    /// Bytes used: the notes as a chat gets them (one `- ` line each).
    pub fn size(&self) -> usize {
        self.notes.iter().map(|n| n.text.len() + 3).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// "1.2 of 6 KB".
    pub fn size_label(&self) -> String {
        let kb = self.size() as f64 / 1024.;
        let used = if self.size() == 0 {
            "0".to_string()
        } else if kb < 0.1 {
            "0.1".to_string()
        } else {
            format!("{kb:.1}")
        };
        format!("{used} of {} KB", MEMORY_CAP / 1024)
    }

    fn check(&self, text: &str, skip: Option<usize>) -> Result<String, MemoryError> {
        let text = clean_note(text);
        if text.is_empty() {
            return Err(MemoryError::Empty);
        }
        let others = self
            .notes
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != skip);
        if others.clone().any(|(_, n)| same(&n.text, &text)) {
            return Err(MemoryError::Duplicate);
        }
        let used: usize = others.map(|(_, n)| n.text.len() + 3).sum();
        let need = text.len() + 3;
        if used + need > MEMORY_CAP {
            return Err(MemoryError::Full {
                need,
                left: MEMORY_CAP.saturating_sub(used),
            });
        }
        Ok(text)
    }

    /// Adds a note at the end (never drops another to make room).
    pub fn add(&mut self, text: &str, date: Option<&str>) -> Result<(), MemoryError> {
        let text = self.check(text, None)?;
        self.notes.push(Note {
            text,
            date: date.filter(|d| is_date(d)).map(str::to_string),
        });
        Ok(())
    }

    /// Adds each note that is new and fits; reports the rest.
    pub fn add_many(&mut self, texts: &[String], date: Option<&str>) -> AddReport {
        let mut r = AddReport::default();
        for t in texts {
            match self.add(t, date) {
                Ok(()) => r.added.push(clean_note(t)),
                Err(MemoryError::Duplicate) => r.duplicates += 1,
                Err(MemoryError::Full { .. }) => r.refused.push(clean_note(t)),
                Err(_) => {}
            }
        }
        r
    }

    /// Changes note `i`'s text (its date stays); an empty text removes it.
    pub fn edit(&mut self, i: usize, text: &str) -> Result<(), MemoryError> {
        if i >= self.notes.len() {
            return Err(MemoryError::NoSuchNote);
        }
        if clean_note(text).is_empty() {
            self.notes.remove(i);
            return Ok(());
        }
        let text = self.check(text, Some(i))?;
        self.notes[i].text = text;
        Ok(())
    }

    pub fn remove(&mut self, i: usize) -> Result<Note, MemoryError> {
        if i >= self.notes.len() {
            return Err(MemoryError::NoSuchNote);
        }
        Ok(self.notes.remove(i))
    }

    /// What a chat starts with: the header and the notes, or None when there are none.
    pub fn prompt_block(&self) -> Option<String> {
        if self.notes.is_empty() {
            return None;
        }
        let mut out = String::from(PROMPT_HEADER);
        for n in &self.notes {
            out.push_str("\n- ");
            out.push_str(&n.text);
        }
        Some(out)
    }
}

/// `/remember <text>` typed in the message box: the text (maybe empty); None for any other
/// message. Handled by Wraithgrid; nothing goes to the CLI.
pub fn remember_command(text: &str) -> Option<String> {
    let after = text.trim().strip_prefix("/remember")?;
    if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
        return None;
    }
    Some(after.trim().to_string())
}

/// The fence's info string an answer to [`learn_prompt`] puts its notes under.
pub const LEARN_MARKER: &str = "wraithgrid-memory";
/// At most this many notes are taken from one answer.
pub const LEARN_MAX: usize = 5;
const LEARN_WORDS: usize = 30;

/// "Save what this chat learned": the one message sent to the chat.
pub fn learn_prompt() -> String {
    format!(
        "Wraithgrid asks: list at most {LEARN_MAX} durable facts about this project that a new chat \
in this folder should know (conventions, commands, architecture, gotchas). Not task progress, \
not what we just did, nothing secret. One fact per line starting with \"- \", 20 words at most, \
all inside one fenced code block with the language tag {LEARN_MARKER}. If nothing is durable, \
leave the block empty. Do not use any tools for this."
    )
}

/// The notes in an answer to [`learn_prompt`]: the `- ` (or `* `) bullets of its last
/// ```` ```wraithgrid-memory ```` block, at most [`LEARN_MAX`], each cut to 30 words. No such
/// block: none (prose is never guessed at).
pub fn parse_learned(answer: &str) -> Vec<String> {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut open: Option<Vec<String>> = None;
    for line in answer.lines() {
        let t = line.trim();
        if let Some(cur) = open.as_mut() {
            if t.starts_with("```") {
                blocks.push(open.take().unwrap_or_default());
                continue;
            }
            let bullet = t
                .strip_prefix("- ")
                .or_else(|| t.strip_prefix("* "))
                .or_else(|| t.strip_prefix("\u{2022} "));
            if let Some(b) = bullet {
                let words: Vec<&str> = b.split_whitespace().collect();
                let mut note = words
                    .iter()
                    .take(LEARN_WORDS)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ");
                if words.len() > LEARN_WORDS {
                    note.push('\u{2026}');
                }
                let note = clean_note(&note);
                if !note.is_empty() && !cur.iter().any(|n| same(n, &note)) {
                    cur.push(note);
                }
            }
        } else if t.strip_prefix("```").map(str::trim) == Some(LEARN_MARKER) {
            open = Some(Vec::new());
        }
    }
    // An answer cut off inside the block still counts.
    if let Some(cur) = open {
        blocks.push(cur);
    }
    let mut notes = blocks.pop().unwrap_or_default();
    notes.truncate(LEARN_MAX);
    notes
}

/// A folder as a memory key: `~` expanded, `.`/`..` and repeated or trailing separators
/// removed; a Windows path (drive letter or `\\server`) with `/` separators and lower case, as
/// Windows ignores case. Lexical only (no symlinks resolved), so it works for folders that
/// are gone or on another machine.
pub fn normalize_folder(folder: &str, home: &str) -> String {
    let p = crate::paths::expand_home(folder.trim(), home);
    let b = p.as_bytes();
    let windows = (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
        || p.starts_with("\\\\")
        || p.contains('\\') && !p.starts_with('/');
    let p = if windows {
        p.replace('\\', "/").to_lowercase()
    } else {
        p
    };
    let unc = windows && p.starts_with("//");
    let absolute = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                // Never above a drive letter.
                if parts.last().is_some_and(|l| !l.ends_with(':')) {
                    parts.pop();
                }
            }
            x => parts.push(x),
        }
    }
    let body = parts.join("/");
    if unc {
        format!("//{body}")
    } else if absolute {
        format!("/{body}")
    } else if windows && parts.len() == 1 && body.ends_with(':') {
        format!("{body}/")
    } else {
        body
    }
}

/// The file name a folder's memory is kept under (16 hex digits of its key's SHA-256).
pub fn file_stem(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `<userData>/memory`.
pub fn memory_dir(user_data: &Path) -> PathBuf {
    user_data.join("memory")
}

/// `<userData>/memory/<hash>.md` for a folder.
pub fn memory_file(user_data: &Path, folder: &str, home: &str) -> PathBuf {
    memory_dir(user_data).join(format!("{}.md", file_stem(&normalize_folder(folder, home))))
}

/// Which folder's memory a chat uses: the project's folder when the chat runs in it, inside it
/// or in one of its worktrees; else the chat's own folder.
pub fn memory_folder_for(
    chat_cwd: &str,
    project_folder: &str,
    worktrees: &[&str],
    home: &str,
) -> String {
    if project_folder.trim().is_empty() {
        return chat_cwd.to_string();
    }
    let cwd = normalize_folder(chat_cwd, home);
    let inside = |dir: &str| {
        let d = normalize_folder(dir, home);
        !d.is_empty() && (cwd == d || cwd.starts_with(&format!("{}/", d.trim_end_matches('/'))))
    };
    if inside(project_folder) || worktrees.iter().any(|w| inside(w)) {
        project_folder.to_string()
    } else {
        chat_cwd.to_string()
    }
}

/// A path under `<userData>/memory` that is a real directory or file, not a link out of it.
fn no_link(p: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            t!(
                "{path} is a link; memory is not written through links",
                path = p.display()
            ),
        )),
        _ => Ok(()),
    }
}

/// A folder's memory (empty when it has none or the file can't be read).
pub fn load(user_data: &Path, folder: &str, home: &str) -> ProjectMemory {
    let file = memory_file(user_data, folder, home);
    if no_link(&memory_dir(user_data)).is_err() || no_link(&file).is_err() {
        return ProjectMemory::new(folder);
    }
    let mut m = std::fs::read_to_string(&file)
        .map(|s| ProjectMemory::parse(&s))
        .unwrap_or_default();
    if m.folder.is_empty() {
        m.folder = folder.to_string();
    }
    m
}

/// Writes a folder's memory (atomically; never through a link).
pub fn save(user_data: &Path, m: &ProjectMemory, home: &str) -> std::io::Result<()> {
    let dir = memory_dir(user_data);
    no_link(&dir)?;
    std::fs::create_dir_all(&dir)?;
    let file = memory_file(user_data, &m.folder, home);
    no_link(&file)?;
    crate::store::write_file_atomic(&file, &m.render())
}

/// The prompt block as a file for claude's `--append-system-prompt-file`
/// (`<userData>/memory/prompt/<hash>.md`); None when the memory is empty.
pub fn write_prompt_file(
    user_data: &Path,
    m: &ProjectMemory,
    home: &str,
) -> std::io::Result<Option<PathBuf>> {
    let Some(block) = m.prompt_block() else {
        return Ok(None);
    };
    let dir = memory_dir(user_data);
    no_link(&dir)?;
    let dir = dir.join("prompt");
    no_link(&dir)?;
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!(
        "{}.md",
        file_stem(&normalize_folder(&m.folder, home))
    ));
    no_link(&file)?;
    crate::store::write_file_atomic(&file, &block)?;
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_edit_remove() {
        let mut m = ProjectMemory::new("/p");
        m.add(
            "Run tests with `cargo test --workspace`",
            Some("2026-12-14"),
        )
        .unwrap();
        m.add("  uses\n  bun,   not npm ", None).unwrap();
        assert_eq!(m.notes.len(), 2);
        assert_eq!(m.notes[1].text, "uses bun, not npm");
        assert_eq!(m.notes[0].date.as_deref(), Some("2026-12-14"));
        m.edit(1, "uses bun").unwrap();
        assert_eq!(m.notes[1].text, "uses bun");
        assert_eq!(m.remove(0).unwrap().date.as_deref(), Some("2026-12-14"));
        assert_eq!(m.notes.len(), 1);
        assert_eq!(m.remove(5), Err(MemoryError::NoSuchNote));
        // An empty edit removes the note.
        m.edit(0, "  ").unwrap();
        assert!(m.is_empty());
        assert_eq!(m.add(" \n ", None), Err(MemoryError::Empty));
    }

    #[test]
    fn dedupes_exact_duplicates() {
        let mut m = ProjectMemory::new("/p");
        m.add("Use bun", None).unwrap();
        assert_eq!(m.add("Use  bun ", None), Err(MemoryError::Duplicate));
        assert_eq!(m.add("- Use bun", None), Err(MemoryError::Duplicate));
        m.add("use bun", None).unwrap();
        m.add("Other", None).unwrap();
        // Editing into another note's text is refused; into its own is fine.
        assert_eq!(m.edit(2, "Use bun"), Err(MemoryError::Duplicate));
        m.edit(0, "Use bun").unwrap();
        let r = m.add_many(&["Use bun".into(), "New one".into()], None);
        assert_eq!(r.added, vec!["New one".to_string()]);
        assert_eq!(r.duplicates, 1);
    }

    #[test]
    fn cap_refuses_never_drops() {
        let mut m = ProjectMemory::new("/p");
        let long = "x".repeat(NOTE_MAX - 10);
        let mut i = 0;
        loop {
            match m.add(&format!("{i} {long}"), None) {
                Ok(()) => i += 1,
                Err(MemoryError::Full { need, left }) => {
                    assert!(need > left);
                    break;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
        let before = m.notes.clone();
        assert!(m.size() <= MEMORY_CAP);
        let r = m.add_many(&[format!("again {long}")], None);
        assert_eq!(r.refused.len(), 1);
        assert_eq!(m.notes, before);
        // Growing a note past the cap is refused too; it keeps its text.
        m.add("tiny", None).ok();
        let n = m.notes.len() - 1;
        let old = m.notes[n].text.clone();
        let big = format!("{}{}", "y".repeat(NOTE_MAX - 20), n);
        if m.size() - old.len() + big.len() > MEMORY_CAP {
            assert!(matches!(m.edit(n, &big), Err(MemoryError::Full { .. })));
            assert_eq!(m.notes[n].text, old);
        }
        assert!(MemoryError::Full { need: 1, left: 0 }
            .to_string()
            .contains("Tidy"));
    }

    #[test]
    fn long_notes_are_cut() {
        let n = clean_note(&"a ".repeat(NOTE_MAX));
        assert!(n.chars().count() <= NOTE_MAX);
        assert!(n.ends_with('\u{2026}'));
        let r = remember_text(&format!("{} tail", "word ".repeat(100)));
        assert!(r.chars().count() <= REMEMBER_CHARS + 1);
        assert!(r.ends_with("word\u{2026}"));
        assert_eq!(remember_text(" short\n text "), "short text");
    }

    #[test]
    fn remember_commands() {
        assert_eq!(
            remember_command("/remember use bun"),
            Some("use bun".into())
        );
        assert_eq!(
            remember_command("  /remember\n multi\nline "),
            Some("multi\nline".into())
        );
        assert_eq!(remember_command("/remember"), Some(String::new()));
        assert_eq!(remember_command("/remembers x"), None);
        assert_eq!(remember_command("please /remember x"), None);
    }

    #[test]
    fn learned_bullets() {
        let answer = format!(
            "Here you go:\n\n```{LEARN_MARKER}\n- Tests: `cargo test --workspace` in app-rs\n* Uses GPUI\n\n- \n- Uses GPUI\nprose line\n- {}\n```\nDone.",
            "w ".repeat(40)
        );
        let n = parse_learned(&answer);
        assert_eq!(n.len(), 3);
        assert_eq!(n[0], "Tests: `cargo test --workspace` in app-rs");
        assert_eq!(n[1], "Uses GPUI");
        assert!(n[2].ends_with('\u{2026}'));
        assert_eq!(n[2].split_whitespace().count(), 30);
        // No marked block: nothing, even with bullets.
        assert!(parse_learned("- a\n- b\n```\n- c\n```").is_empty());
        // Six bullets: five kept; the last marked block wins; a cut-off block counts.
        let six = (1..=6)
            .map(|i| format!("- n{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            parse_learned(&format!("```{LEARN_MARKER}\n{six}\n```")).len(),
            5
        );
        let two = format!("```{LEARN_MARKER}\n- old\n```\n```{LEARN_MARKER}\n- new");
        assert_eq!(parse_learned(&two), vec!["new".to_string()]);
        assert!(learn_prompt().contains(LEARN_MARKER));
    }

    #[test]
    fn file_round_trip() {
        let mut m = ProjectMemory::new("~/code/app");
        m.add("first", Some("2026-12-14")).unwrap();
        m.add("second \u{b7} with a dot", None).unwrap();
        let md = m.render();
        assert!(md.contains("Folder: ~/code/app"));
        assert!(md.contains("- 2026-12-14 \u{b7} first"));
        assert_eq!(ProjectMemory::parse(&md), m);
        // Hand-written lines that aren't notes are ignored; a bad date stays in the text.
        let p = ProjectMemory::parse("# x\nsome prose\n- 2026-1-1 \u{b7} odd\n-not a note\n");
        assert_eq!(p.notes.len(), 1);
        assert_eq!(p.notes[0].text, "2026-1-1 \u{b7} odd");
        assert_eq!(p.notes[0].date, None);
    }

    #[test]
    fn prompt_block_and_size() {
        let mut m = ProjectMemory::new("/p");
        assert_eq!(m.prompt_block(), None);
        assert_eq!(m.size_label(), "0 of 6 KB");
        m.add("a", None).unwrap();
        m.add("b", Some("2026-12-14")).unwrap();
        assert_eq!(
            m.prompt_block().unwrap(),
            format!("{PROMPT_HEADER}\n- a\n- b")
        );
        assert_eq!(m.size(), 8);
        assert_eq!(m.size_label(), "0.1 of 6 KB");
        m.add(&"z".repeat(500), None).unwrap();
        m.add(&"y".repeat(500), None).unwrap();
        m.add(&"w".repeat(300), None).unwrap();
        assert_eq!(m.size_label(), "1.3 of 6 KB");
    }

    #[test]
    fn normalizes_folders() {
        let h = "/home/me";
        assert_eq!(normalize_folder("~/code/app/", h), "/home/me/code/app");
        assert_eq!(normalize_folder("~", h), "/home/me");
        assert_eq!(normalize_folder("/a//b/./c/../d", h), "/a/b/d");
        assert_eq!(normalize_folder("/", h), "/");
        assert_eq!(normalize_folder("/Code/App", h), "/Code/App");
        assert_eq!(
            normalize_folder("C:\\Users\\Me\\App\\", "C:\\Users\\Me"),
            "c:/users/me/app"
        );
        assert_eq!(normalize_folder("c:/users/me/app", h), "c:/users/me/app");
        assert_eq!(
            normalize_folder("~\\App", "C:\\Users\\Me"),
            "c:/users/me/app"
        );
        assert_eq!(normalize_folder("C:\\", h), "c:/");
        assert_eq!(normalize_folder("C:\\..\\x", h), "c:/x");
        assert_eq!(
            normalize_folder("\\\\Server\\Share\\x", h),
            "//server/share/x"
        );
        assert_eq!(
            memory_file(Path::new("/ud"), "C:\\Users\\Me\\App", h),
            memory_file(Path::new("/ud"), "c:/users/me/app/", h)
        );
        assert_ne!(
            memory_file(Path::new("/ud"), "/a", h),
            memory_file(Path::new("/ud"), "/b", h)
        );
        assert!(memory_file(Path::new("/ud"), "/a", h).starts_with("/ud/memory"));
        assert_eq!(file_stem("/a").len(), 16);
    }

    #[test]
    fn chat_folder_to_memory_folder() {
        let h = "/home/me";
        let wt = ["/home/me/.wraithgrid/worktrees/app/feat"];
        assert_eq!(
            memory_folder_for("~/app", "/home/me/app/", &wt, h),
            "/home/me/app/"
        );
        assert_eq!(
            memory_folder_for("/home/me/app/src", "~/app", &wt, h),
            "~/app"
        );
        assert_eq!(
            memory_folder_for("/home/me/.wraithgrid/worktrees/app/feat", "~/app", &wt, h),
            "~/app"
        );
        assert_eq!(
            memory_folder_for("/home/me/apple", "~/app", &wt, h),
            "/home/me/apple"
        );
        assert_eq!(memory_folder_for("/tmp/x", "", &[], h), "/tmp/x");
    }

    #[test]
    fn save_load_and_prompt_file() {
        let dir = std::env::temp_dir().join(format!("wg-memory-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let h = "/home/me";
        assert!(load(&dir, "/p", h).is_empty());
        let mut m = ProjectMemory::new("/p");
        assert_eq!(write_prompt_file(&dir, &m, h).unwrap(), None);
        m.add("note one", Some("2026-12-14")).unwrap();
        save(&dir, &m, h).unwrap();
        assert_eq!(load(&dir, "/p/", h), m);
        let f = write_prompt_file(&dir, &m, h).unwrap().unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            m.prompt_block().unwrap()
        );
        #[cfg(unix)]
        {
            // A link in place of the memory dir is not written through.
            let other = dir.with_extension("elsewhere");
            let _ = std::fs::remove_dir_all(&other);
            std::fs::create_dir_all(&other).unwrap();
            let ud = dir.join("linked");
            std::fs::create_dir_all(&ud).unwrap();
            std::os::unix::fs::symlink(&other, ud.join("memory")).unwrap();
            assert!(save(&ud, &m, h).is_err());
            assert!(load(&ud, "/p", h).is_empty());
            assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
            let _ = std::fs::remove_dir_all(&other);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
