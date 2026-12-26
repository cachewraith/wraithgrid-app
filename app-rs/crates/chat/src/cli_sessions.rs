//! Sessions the CLIs keep on disk for a project's folders, so one started in claude's or codex's
//! own screen can be opened as a chat here. claude writes `<config dir>/projects/<folder with
//! every character but ASCII letters and digits as '-'>/<session id>.jsonl`; codex writes
//! `<CODEX_HOME>/sessions/YYYY/MM/DD/rollout-<time>-<thread id>.jsonl`, whose first line (the
//! session meta) names the folder. A list reads only the head of each file; opening one reads
//! the conversation into entries the view folds like live events. Every file read is a plain
//! file strictly inside the account's own config dir (no symlinks out of it).

use beekumi_i18n::{mark, t, tr};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::adapter::ChatAdapter;
use crate::claude::ClaudeAdapter;
use crate::json::{get, objects, s, str_of, truthy};
use crate::thread::ChatThread;
use crate::transcript::is_strictly_inside;
use crate::types::{clip, is_valid_session_id, ChatEvent, NoticeLevel, ToolKind, CLIP_MAX};

/// How much of a file a list reads.
pub const HEAD_BYTES: u64 = 64 * 1024;
/// codex's first line carries its instructions: it may be read this far to find its end.
const META_MAX: u64 = 512 * 1024;
/// Rows per account, newest first.
pub const PER_ACCOUNT_MAX: usize = 200;
/// codex rollouts of other folders are in the same tree: at most this many heads are read.
const CODEX_EXAMINE_MAX: usize = 2000;
const TITLE_MAX: usize = 80;
/// Opening reads at most the last this-many bytes, and keeps the last entries.
const TRANSCRIPT_BYTES: u64 = 32 << 20;
pub const TRANSCRIPT_ENTRIES_MAX: usize = 1200;
/// claude cuts longer folder names and adds a hash (only found by the prefix).
const CLAUDE_NAME_MAX: usize = 200;
const CACHE_TTL: Duration = Duration::from_secs(30);

const NOT_FOUND: &str = mark!("This conversation’s file was not found.");
const UNREADABLE: &str = mark!("This conversation’s file could not be read.");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionCli {
    Claude,
    Codex,
}

/// An account whose CLI keeps sessions we can read: its id and its config dir (resolved).
#[derive(Debug, Clone)]
pub struct CliAccount {
    pub id: String,
    pub cli: SessionCli,
    pub dir: PathBuf,
}

/// A folder of the project: as the config writes it (the chat opens there) and resolved.
#[derive(Debug, Clone)]
pub struct ProjectFolder {
    pub configured: String,
    pub path: PathBuf,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSession {
    pub cli: SessionCli,
    pub account_id: String,
    pub session_id: String,
    /// The first message, on one line, at most 80 characters.
    pub title: String,
    /// ms; None when the file does not say.
    pub started_at: Option<i64>,
    /// The file's last change, ms.
    pub modified_at: i64,
    /// Messages both ways, when the whole file fit in the head.
    pub messages: Option<u32>,
    /// The project folder it ran in, as the config writes it.
    pub cwd: String,
}

/// One step of an opened conversation: a message the user sent, or an event the view folds.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum TranscriptEntry {
    User { at: Option<i64>, user: String },
    Event { at: Option<i64>, event: ChatEvent },
}

// ---- small helpers ------------------------------------------------------------------------

/// claude's project folder name for `cwd`: each UTF-16 unit that is not an ASCII letter or
/// digit becomes '-' (JS `replace(/[^a-zA-Z0-9]/g, '-')`).
pub fn claude_dir_name(cwd: &Path) -> String {
    let mut out = String::new();
    for c in cwd.to_string_lossy().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                out.push('-');
            }
        }
    }
    out
}

/// A real folder (not a symlink to one).
fn plain_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// The file's metadata when it is a plain file (not a symlink) whose real path is strictly
/// inside `root` (already canonical).
fn safe_file(p: &Path, root: &Path) -> Option<Metadata> {
    let meta = fs::symlink_metadata(p).ok()?;
    if !meta.is_file() {
        return None;
    }
    let real = fs::canonicalize(p).ok()?;
    is_strictly_inside(&real, root).then_some(meta)
}

/// Opens a file without following a symlink in its last part.
fn open_plain(p: &Path) -> io::Result<File> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
    o.open(p)
}

/// The first `max` bytes, cut after the last whole line, and whether that was all of it.
pub fn read_head(p: &Path, max: u64) -> io::Result<(String, bool)> {
    let f = open_plain(p)?;
    let len = f.metadata()?.len();
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf)?;
    let whole = buf.len() as u64 >= len;
    if !whole {
        let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        buf.truncate(end);
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), whole))
}

/// The last `max` bytes from the start of a line, and whether older lines were left out.
fn read_tail(p: &Path, max: u64) -> io::Result<(String, bool)> {
    let mut f = open_plain(p)?;
    let len = f.metadata()?.len();
    if len <= max {
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        return Ok((String::from_utf8_lossy(&buf).into_owned(), false));
    }
    f.seek(SeekFrom::Start(len - max))?;
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf)?;
    let start = buf
        .iter()
        .position(|&b| b == b'\n')
        .map_or(buf.len(), |i| i + 1);
    Ok((String::from_utf8_lossy(&buf[start..]).into_owned(), true))
}

fn lines(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(Value::is_object)
}

fn mtime_ms(m: &Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// `2026-12-10T09:30:00.123Z` (or with an offset) as ms since 1970; None when it is not one.
pub fn parse_iso_ms(t: &str) -> Option<i64> {
    let b = t.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = t.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut rest = &t[19..];
    let mut ms = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        let f = &frac[..digits];
        ms = format!("{:0<3}", &f[..f.len().min(3)]).parse().unwrap_or(0);
        rest = &frac[digits..];
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        o if o.len() == 6 && o.is_ascii() && matches!(&o[..1], "+" | "-") && &o[3..4] == ":" => {
            let hh: i64 = o[1..3].parse().ok()?;
            let mm: i64 = o[4..6].parse().ok()?;
            let sign = if o.starts_with('-') { -1 } else { 1 };
            sign * (hh * 60 + mm) * 60_000
        }
        _ => return None,
    };
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms - offset)
}

/// On one line, at most 80 characters.
fn title_of(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= TITLE_MAX {
        return flat;
    }
    let cut: String = flat.chars().take(TITLE_MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Folders compare as resolved paths, without a trailing separator.
fn same_folder(a: &str, b: &Path) -> bool {
    let a = Path::new(a.trim_end_matches(['/', '\\']));
    !a.as_os_str().is_empty() && a.is_absolute() && a.components().eq(b.components())
}

// ---- claude -------------------------------------------------------------------------------

/// What claude logged as typed by the user, or None for tool results, its own notes and
/// command echoes.
fn claude_prompt(v: &Value) -> Option<String> {
    if s(v, "type") != "user" || truthy(get(v, "isMeta")) || truthy(get(v, "isSidechain")) {
        return None;
    }
    let content = get(get(v, "message"), "content");
    let text = match content {
        Value::String(t) => t.clone(),
        Value::Array(list) => {
            if list.iter().any(|b| s(b, "type") == "tool_result") {
                return None;
            }
            list.iter()
                .filter(|b| s(b, "type") == "text")
                .map(|b| s(b, "text"))
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => return None,
    };
    let text = text.trim();
    const SKIP: [&str; 6] = [
        "<command-name>",
        "<command-message>",
        "<local-command-",
        "<system-reminder>",
        "Caveat: ",
        "[Request interrupted",
    ];
    (!text.is_empty() && !SKIP.iter().any(|p| text.starts_with(p))).then(|| text.to_string())
}

#[derive(Debug, Default)]
struct Head {
    title: Option<String>,
    started_at: Option<i64>,
    cwd: Option<String>,
    messages: Option<u32>,
}

fn claude_head(text: &str, whole: bool) -> Head {
    let mut head = Head::default();
    let mut prompts = 0u32;
    let mut answers: HashSet<String> = HashSet::new();
    for v in lines(text) {
        if head.started_at.is_none() {
            head.started_at = parse_iso_ms(s(&v, "timestamp"));
        }
        if head.cwd.is_none() && !s(&v, "cwd").is_empty() {
            head.cwd = Some(s(&v, "cwd").to_string());
        }
        if let Some(p) = claude_prompt(&v) {
            prompts += 1;
            head.title.get_or_insert_with(|| title_of(&p));
        } else if s(&v, "type") == "assistant" && !truthy(get(&v, "isSidechain")) {
            let id = s(get(&v, "message"), "id");
            answers.insert(if id.is_empty() {
                format!("line-{}", answers.len())
            } else {
                id.to_string()
            });
        }
    }
    head.messages = whole.then_some(prompts + answers.len() as u32);
    head
}

/// The `projects/<name>` folders of `folders` that exist, each with the folder it stands for.
fn claude_dirs(root: &Path, folders: &[ProjectFolder]) -> Vec<(PathBuf, usize)> {
    let projects = root.join("projects");
    if !plain_dir(&projects) {
        return Vec::new();
    }
    let mut out: Vec<(PathBuf, usize)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut long_names: Option<Vec<String>> = None;
    for (i, f) in folders.iter().enumerate() {
        let name = claude_dir_name(&f.path);
        let mut found = Vec::new();
        if name.len() <= CLAUDE_NAME_MAX {
            found.push(projects.join(&name));
        } else {
            let prefix = format!("{}-", &name[..CLAUDE_NAME_MAX]);
            let names = long_names.get_or_insert_with(|| {
                fs::read_dir(&projects)
                    .map(|rd| {
                        rd.flatten()
                            .map(|d| d.file_name().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default()
            });
            found.extend(
                names
                    .iter()
                    .filter(|n| n.starts_with(&prefix))
                    .map(|n| projects.join(n)),
            );
        }
        for dir in found {
            if plain_dir(&dir) && seen.insert(dir.clone()) {
                out.push((dir, i));
            }
        }
    }
    out
}

/// The folder a session ran in: the one its own `cwd` names, else the one its folder name
/// stands for; None when its `cwd` is another folder (two folders can share a name).
fn claude_folder(
    head_cwd: Option<&str>,
    dir_folder: usize,
    folders: &[ProjectFolder],
) -> Option<usize> {
    match head_cwd {
        None => Some(dir_folder),
        Some(cwd) => folders.iter().position(|f| same_folder(cwd, &f.path)),
    }
}

fn scan_claude(account: &CliAccount, root: &Path, folders: &[ProjectFolder]) -> Vec<CliSession> {
    let mut files: Vec<(i64, PathBuf, String, usize)> = Vec::new();
    for (dir, folder) in claude_dirs(root, folders) {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for d in rd.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".jsonl") else {
                continue;
            };
            if !is_valid_session_id(id) {
                continue;
            }
            let path = d.path();
            if let Some(meta) = safe_file(&path, root) {
                files.push((mtime_ms(&meta), path, id.to_string(), folder));
            }
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let mut out = Vec::new();
    for (modified_at, path, id, folder) in files {
        if out.len() >= PER_ACCOUNT_MAX {
            break;
        }
        let Ok((text, whole)) = read_head(&path, HEAD_BYTES) else {
            continue;
        };
        let head = claude_head(&text, whole);
        let Some(title) = head.title else { continue };
        let Some(folder) = claude_folder(head.cwd.as_deref(), folder, folders) else {
            continue;
        };
        out.push(CliSession {
            cli: SessionCli::Claude,
            account_id: account.id.clone(),
            session_id: id,
            title,
            started_at: head.started_at,
            modified_at,
            messages: head.messages,
            cwd: folders[folder].configured.clone(),
        });
    }
    out
}

fn find_claude(root: &Path, folders: &[ProjectFolder], id: &str) -> Option<(PathBuf, usize)> {
    let name = format!("{id}.jsonl");
    claude_dirs(root, folders)
        .into_iter()
        .find_map(|(dir, folder)| {
            let path = dir.join(&name);
            safe_file(&path, root)?;
            let (text, whole) = read_head(&path, HEAD_BYTES).ok()?;
            let head = claude_head(&text, whole);
            let folder = claude_folder(head.cwd.as_deref(), folder, folders)?;
            Some((path, folder))
        })
}

fn claude_entries(text: &str) -> Vec<TranscriptEntry> {
    let mut adapter = ClaudeAdapter::new();
    let mut out = Vec::new();
    for (n, v) in lines(text).enumerate() {
        if truthy(get(&v, "isSidechain")) || truthy(get(&v, "isMeta")) {
            continue;
        }
        let at = parse_iso_ms(s(&v, "timestamp"));
        let kind = s(&v, "type");
        if kind != "user" && kind != "assistant" {
            continue;
        }
        if let Some(text) = claude_prompt(&v) {
            out.push(TranscriptEntry::User { at, user: text });
            continue;
        }
        for (k, e) in adapter.decode(&v).events.into_iter().enumerate() {
            // Each saved line holds one block, so the adapter's per-message text ids repeat.
            let event = match e {
                ChatEvent::Text { delta, .. } => ChatEvent::Text {
                    id: format!("cli-{n}-{k}"),
                    delta,
                },
                other => other,
            };
            out.push(TranscriptEntry::Event { at, event });
        }
    }
    out
}

// ---- codex --------------------------------------------------------------------------------

/// The plain subfolders named by 1–4 digits (year, month, day), newest first.
fn dated_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut list: Vec<(String, PathBuf)> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .flatten()
            .filter_map(|d| {
                let name = d.file_name().to_string_lossy().into_owned();
                let dated =
                    (1..=4).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_digit());
                (dated && plain_dir(&d.path())).then(|| (name, d.path()))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list.into_iter().map(|(_, p)| p).collect()
}

/// Every `sessions/Y/M/D/rollout-*.jsonl`, newest day and name first, until `visit` says stop.
fn walk_rollouts(root: &Path, mut visit: impl FnMut(PathBuf, &str) -> bool) {
    let sessions = root.join("sessions");
    if !plain_dir(&sessions) {
        return;
    }
    for y in dated_dirs(&sessions) {
        for m in dated_dirs(&y) {
            for d in dated_dirs(&m) {
                let mut names: Vec<String> = match fs::read_dir(&d) {
                    Ok(rd) => rd
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
                        .collect(),
                    Err(_) => Vec::new(),
                };
                names.sort_by(|a, b| b.cmp(a));
                for name in names {
                    if !visit(d.join(&name), &name) {
                        return;
                    }
                }
            }
        }
    }
}

struct CodexHead {
    id: String,
    folder: usize,
    head: Head,
}

/// A rollout's typed text, from the user's own messages (not the context codex adds).
fn codex_user_text(content: &Value) -> Option<String> {
    let text = match content {
        Value::String(t) => t.clone(),
        Value::Array(list) => list
            .iter()
            .filter(|b| matches!(s(b, "type"), "input_text" | "text"))
            .map(|b| s(b, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = text.trim();
    let added = text.starts_with('<') || text.starts_with("# AGENTS.md");
    (!text.is_empty() && !added).then(|| text.to_string())
}

/// The session meta line, the folder it ran in and the first message.
fn codex_head(path: &Path, folders: &[ProjectFolder]) -> Option<CodexHead> {
    let (mut text, mut whole) = read_head(path, HEAD_BYTES).ok()?;
    if text.is_empty() && !whole {
        (text, whole) = read_head(path, META_MAX).ok()?;
    }
    let mut it = lines(&text);
    let meta = it.next()?;
    if s(&meta, "type") != "session_meta" {
        return None;
    }
    let payload = get(&meta, "payload");
    let id = s(payload, "id").to_string();
    let cwd = s(payload, "cwd");
    let folder = folders.iter().position(|f| same_folder(cwd, &f.path))?;
    let mut head = Head {
        started_at: parse_iso_ms(s(payload, "timestamp"))
            .or_else(|| parse_iso_ms(s(&meta, "timestamp"))),
        cwd: Some(cwd.to_string()),
        ..Head::default()
    };
    let (mut events_title, mut items_title) = (None, None);
    let mut count = 0u32;
    for v in it {
        let p = get(&v, "payload");
        match (s(&v, "type"), s(p, "type")) {
            ("event_msg", "user_message") => {
                count += 1;
                if events_title.is_none() {
                    events_title = codex_user_text(get(p, "message")).map(|t| title_of(&t));
                }
            }
            ("event_msg", "agent_message") => count += 1,
            ("response_item", "message") if s(p, "role") == "user" && items_title.is_none() => {
                items_title = codex_user_text(get(p, "content")).map(|t| title_of(&t));
            }
            _ => {}
        }
    }
    head.title = events_title.or(items_title);
    head.messages = whole.then_some(count);
    Some(CodexHead { id, folder, head })
}

/// A rollout's id must be the one its name ends with: that is how codex finds it to resume.
fn codex_id_ok(name: &str, id: &str) -> bool {
    is_valid_session_id(id) && name.ends_with(&format!("-{id}.jsonl"))
}

fn scan_codex(account: &CliAccount, root: &Path, folders: &[ProjectFolder]) -> Vec<CliSession> {
    let mut out = Vec::new();
    let mut examined = 0usize;
    walk_rollouts(root, |path, name| {
        examined += 1;
        if let Some(meta) = safe_file(&path, root) {
            if let Some(h) = codex_head(&path, folders) {
                if let (Some(title), true) = (h.head.title, codex_id_ok(name, &h.id)) {
                    out.push(CliSession {
                        cli: SessionCli::Codex,
                        account_id: account.id.clone(),
                        session_id: h.id,
                        title,
                        started_at: h.head.started_at,
                        modified_at: mtime_ms(&meta),
                        messages: h.head.messages,
                        cwd: folders[h.folder].configured.clone(),
                    });
                }
            }
        }
        out.len() < PER_ACCOUNT_MAX && examined < CODEX_EXAMINE_MAX
    });
    out.sort_by_key(|r| std::cmp::Reverse(r.modified_at));
    out
}

fn find_codex(root: &Path, folders: &[ProjectFolder], id: &str) -> Option<(PathBuf, usize)> {
    let suffix = format!("-{id}.jsonl");
    let mut hit = None;
    walk_rollouts(root, |path, name| {
        if !name.ends_with(&suffix) {
            return true;
        }
        if safe_file(&path, root).is_some() {
            if let Some(h) = codex_head(&path, folders).filter(|h| h.id == id) {
                hit = Some((path, h.folder));
                return false;
            }
        }
        true
    });
    hit
}

/// A function call's one line: the command, else the first string argument.
fn codex_call(name: &str, args: &Value) -> (ToolKind, String) {
    let kind = match name {
        "shell" | "exec_command" | "local_shell" | "container.exec" | "shell_command" => {
            ToolKind::Shell
        }
        "apply_patch" => ToolKind::Edit,
        "update_plan" => ToolKind::Todo,
        "web_search" => ToolKind::Web,
        _ => ToolKind::Other,
    };
    let command = match get(args, "command") {
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().map(str_of).collect();
            // `["bash", "-lc", "<script>"]`: the script is the command.
            match parts.as_slice() {
                [_, flag, script] if flag.starts_with('-') && flag.ends_with('c') => {
                    script.to_string()
                }
                _ => parts.join(" "),
            }
        }
        Value::String(c) => c.clone(),
        _ => String::new(),
    };
    let line = if !command.is_empty() {
        command
    } else if !s(args, "cmd").is_empty() {
        s(args, "cmd").to_string()
    } else {
        args.as_object()
            .and_then(|o| o.values().find_map(|v| v.as_str().map(String::from)))
            .unwrap_or_default()
    };
    let first = line.lines().next().unwrap_or("").trim();
    (kind, crate::types::take_chars(first, 200).to_string())
}

/// A function call's output: a string, or the `output` of the JSON one it holds.
fn codex_output(v: &Value) -> String {
    let raw = match v {
        Value::String(t) => t.clone(),
        Value::Object(_) => s(v, "output").to_string(),
        _ => String::new(),
    };
    match serde_json::from_str::<Value>(&raw) {
        Ok(inner) if inner.get("output").is_some_and(Value::is_string) => {
            s(&inner, "output").to_string()
        }
        _ => raw,
    }
}

fn codex_entries(text: &str) -> Vec<TranscriptEntry> {
    let parsed: Vec<Value> = lines(text).collect();
    // Newer rollouts log what was typed and answered as events; older ones only as items.
    let has_events = parsed
        .iter()
        .any(|v| s(v, "type") == "event_msg" && s(get(v, "payload"), "type") == "user_message");
    let mut out = Vec::new();
    for (n, v) in parsed.iter().enumerate() {
        let at = parse_iso_ms(s(v, "timestamp"));
        let p = get(v, "payload");
        let event = |event| TranscriptEntry::Event { at, event };
        match (s(v, "type"), s(p, "type")) {
            ("event_msg", "user_message") => {
                if let Some(text) = codex_user_text(get(p, "message")) {
                    out.push(TranscriptEntry::User { at, user: text });
                }
            }
            ("event_msg", "agent_message") if !s(p, "message").is_empty() => {
                out.push(event(ChatEvent::Text {
                    id: format!("cli-{n}"),
                    delta: s(p, "message").to_string(),
                }));
            }
            ("response_item", "message") if !has_events => {
                if s(p, "role") == "user" {
                    if let Some(text) = codex_user_text(get(p, "content")) {
                        out.push(TranscriptEntry::User { at, user: text });
                    }
                } else if s(p, "role") == "assistant" {
                    let text: Vec<&str> = objects(p, "content")
                        .into_iter()
                        .filter(|b| matches!(s(b, "type"), "output_text" | "text"))
                        .map(|b| s(b, "text"))
                        .collect();
                    let text = text.join("\n");
                    if !text.trim().is_empty() {
                        out.push(event(ChatEvent::Text {
                            id: format!("cli-{n}"),
                            delta: text,
                        }));
                    }
                }
            }
            ("response_item", "function_call" | "custom_tool_call" | "local_shell_call") => {
                let id = s(p, "call_id");
                if id.is_empty() {
                    continue;
                }
                let name = match s(p, "name") {
                    "" => "shell",
                    n => n,
                };
                let args = match get(p, "arguments") {
                    Value::String(a) => serde_json::from_str(a).unwrap_or(Value::Null),
                    other => other.clone(),
                };
                let args = if args.is_null() {
                    get(p, "action").clone()
                } else {
                    args
                };
                let (kind, subtitle) = codex_call(name, &args);
                let subtitle = if subtitle.is_empty() && kind == ToolKind::Edit {
                    s(p, "input")
                        .lines()
                        .find(|l| l.starts_with("*** "))
                        .unwrap_or("")
                        .to_string()
                } else {
                    subtitle
                };
                out.push(event(ChatEvent::Tool {
                    id: id.to_string(),
                    name: name.to_string(),
                    kind,
                    subtitle,
                    preview: None,
                }));
            }
            ("response_item", "function_call_output" | "custom_tool_call_output") => {
                let id = s(p, "call_id");
                if !id.is_empty() {
                    out.push(event(ChatEvent::ToolResult {
                        id: id.to_string(),
                        output: clip(&codex_output(get(p, "output")), CLIP_MAX),
                        is_error: false,
                    }));
                }
            }
            _ => {}
        }
    }
    out
}

// ---- the list and opening one -------------------------------------------------------------

fn canonical_root(dir: &Path) -> Option<PathBuf> {
    fs::canonicalize(dir).ok().filter(|p| p.is_dir())
}

/// One account's sessions in these folders, newest first, at most [`PER_ACCOUNT_MAX`].
pub fn scan_account(account: &CliAccount, folders: &[ProjectFolder]) -> Vec<CliSession> {
    let Some(root) = canonical_root(&account.dir) else {
        return Vec::new();
    };
    // Paths below are built from the canonical root, so the guard compares like with like.
    match account.cli {
        SessionCli::Claude => scan_claude(account, &root, folders),
        SessionCli::Codex => scan_codex(account, &root, folders),
    }
}

/// The rows of every account, newest first: one per session id (the first account that has
/// it wins), none that is `known` (already a chat or in History).
pub fn merge_sessions(
    per_account: Vec<Vec<CliSession>>,
    known: &HashSet<String>,
) -> Vec<CliSession> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<CliSession> = per_account
        .into_iter()
        .flatten()
        .filter(|r| !known.contains(&r.session_id) && seen.insert(r.session_id.clone()))
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.modified_at));
    out
}

/// Opens session `id` of the account: the conversation as entries, newest
/// [`TRANSCRIPT_ENTRIES_MAX`], and the project folder it ran in (as configured).
pub fn read_transcript(
    account: &CliAccount,
    folders: &[ProjectFolder],
    id: &str,
) -> Result<(Vec<TranscriptEntry>, String), String> {
    if !is_valid_session_id(id) {
        return Err(tr(NOT_FOUND).into());
    }
    let root = canonical_root(&account.dir).ok_or(tr(NOT_FOUND))?;
    let found = match account.cli {
        SessionCli::Claude => find_claude(&root, folders, id),
        SessionCli::Codex => find_codex(&root, folders, id),
    };
    let (path, folder) = found.ok_or(tr(NOT_FOUND))?;
    let (text, cut) = read_tail(&path, TRANSCRIPT_BYTES).map_err(|_| tr(UNREADABLE).to_string())?;
    let mut entries = match account.cli {
        SessionCli::Claude => claude_entries(&text),
        SessionCli::Codex => codex_entries(&text),
    };
    if cut || entries.len() > TRANSCRIPT_ENTRIES_MAX {
        let drop = entries.len().saturating_sub(TRANSCRIPT_ENTRIES_MAX);
        entries.drain(..drop);
        entries.insert(
            0,
            TranscriptEntry::Event {
                at: None,
                event: ChatEvent::Notice {
                    level: NoticeLevel::Info,
                    text: t!("Older messages of this conversation are not shown here.").into(),
                },
            },
        );
    }
    Ok((entries, folders[folder].configured.clone()))
}

/// Whether claude has saved session `id` in this config dir (it does with the first message):
/// it can be resumed then, and not begun again.
pub fn claude_session_saved(config_dir: &Path, id: &str) -> bool {
    let name = format!("{id}.jsonl");
    is_valid_session_id(id)
        && fs::read_dir(config_dir.join("projects"))
            .is_ok_and(|dirs| dirs.flatten().any(|d| d.path().join(&name).is_file()))
}

/// A chat's saved view with what its CLI wrote since: `raw` is the view as it was saved at
/// `saved_at` (ms), and entries up to then are in it already. Without a view it is all of them.
/// None when there is nothing to add.
pub fn view_with(
    raw: Option<&str>,
    saved_at: Option<i64>,
    entries: &[TranscriptEntry],
    session: &str,
) -> Option<String> {
    let mut thread = ChatThread::parse(raw);
    let after = saved_at.filter(|_| !thread.items.is_empty());
    let (mut last, mut added) = (0, false);
    for e in entries {
        let (TranscriptEntry::User { at, .. } | TranscriptEntry::Event { at, .. }) = e;
        last = at.unwrap_or(last);
        if after.is_some_and(|t| last <= t) {
            continue;
        }
        added = true;
        match e {
            TranscriptEntry::User { user, .. } => {
                thread.add_user_message(user, 0, last);
            }
            TranscriptEntry::Event { event, .. } => thread.update(event, last),
        }
    }
    if !added {
        return None;
    }
    thread.session_id = Some(session.to_string());
    let view = thread.serialize();
    // Messages that still wait, and a seed not sent yet, stay with the chat.
    let old = raw.and_then(|r| serde_json::from_str::<Value>(r).ok());
    let (Some(old), Ok(mut new)) = (old, serde_json::from_str::<Value>(&view)) else {
        return Some(view);
    };
    for key in ["unsent", "seed"] {
        if let Some(v) = old.get(key) {
            new[key] = v.clone();
        }
    }
    Some(new.to_string())
}

// ---- cache --------------------------------------------------------------------------------

type Stamp = Vec<(PathBuf, Option<SystemTime>)>;

/// What says an account's list may have changed: the mtimes of claude's project folders, or of
/// codex's newest year/month/day folders (a new session adds a file there).
fn stamp(account: &CliAccount, folders: &[ProjectFolder]) -> Stamp {
    let mtime = |p: &Path| fs::symlink_metadata(p).and_then(|m| m.modified()).ok();
    match account.cli {
        SessionCli::Claude => {
            let projects = account.dir.join("projects");
            let mut out = vec![(projects.clone(), mtime(&projects))];
            for f in folders {
                let dir = projects.join(claude_dir_name(&f.path));
                out.push((dir.clone(), mtime(&dir)));
            }
            out
        }
        SessionCli::Codex => {
            let mut dir = account.dir.join("sessions");
            let mut out = vec![(dir.clone(), mtime(&dir))];
            for _ in 0..3 {
                let Some(next) = dated_dirs(&dir).into_iter().next() else {
                    break;
                };
                out.push((next.clone(), mtime(&next)));
                dir = next;
            }
            out
        }
    }
}

struct Cached {
    at: Instant,
    stamp: Stamp,
    rows: Vec<CliSession>,
}

/// Recent scans per account and folders, kept [`CACHE_TTL`] while their folders' mtimes stay.
#[derive(Default)]
pub struct SessionCache {
    entries: Mutex<HashMap<String, Cached>>,
}

impl SessionCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`scan_account`], or its recent result when nothing it depends on changed.
    pub fn scan(&self, account: &CliAccount, folders: &[ProjectFolder]) -> Vec<CliSession> {
        let mut key = format!("{}\0{}", account.id, account.dir.display());
        for f in folders {
            key.push('\0');
            key.push_str(&f.configured);
        }
        let now_stamp = stamp(account, folders);
        if let Some(c) = self.entries.lock().unwrap().get(&key) {
            if c.at.elapsed() < CACHE_TTL && c.stamp == now_stamp {
                return c.rows.clone();
            }
        }
        let rows = scan_account(account, folders);
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|_, c| c.at.elapsed() < CACHE_TTL);
        entries.insert(
            key,
            Cached {
                at: Instant::now(),
                stamp: now_stamp,
                rows: rows.clone(),
            },
        );
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_a_folder_the_way_claude_names_it() {
        assert_eq!(
            claude_dir_name(Path::new("/home/me/my.proj_x")),
            "-home-me-my-proj-x"
        );
        // One dash per UTF-16 unit, like the JS regex.
        assert_eq!(claude_dir_name(Path::new("/a/é")), "-a--");
        assert_eq!(claude_dir_name(Path::new("/a/😀")), "-a---");
    }

    #[test]
    fn parses_iso_times() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso_ms("2026-12-10T09:30:00.123Z"),
            Some(1_796_895_000_123)
        );
        assert_eq!(
            parse_iso_ms("2026-12-10T10:30:00+01:00"),
            Some(1_796_895_000_000)
        );
        assert_eq!(
            parse_iso_ms("2026-12-10T09:30:00.5Z"),
            Some(1_796_895_000_500)
        );
        assert_eq!(parse_iso_ms("yesterday"), None);
        assert_eq!(parse_iso_ms(""), None);
    }

    #[test]
    fn titles_are_one_line_and_at_most_80_characters() {
        assert_eq!(title_of("  fix\n the   build "), "fix the build");
        let long = "word ".repeat(40);
        let t = title_of(&long);
        assert_eq!(t.chars().count(), 80);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn codex_commands_read_as_one_line() {
        let args = serde_json::json!({ "command": ["bash", "-lc", "ls -la\necho hi"] });
        assert_eq!(
            codex_call("shell", &args),
            (ToolKind::Shell, "ls -la".into())
        );
        let args = serde_json::json!({ "cmd": "cargo test" });
        assert_eq!(
            codex_call("exec_command", &args),
            (ToolKind::Shell, "cargo test".into())
        );
    }
}
