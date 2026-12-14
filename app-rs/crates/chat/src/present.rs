//! How the chat view words a transcript's rows, ported from `ToolCard.tsx`, `ChatView.tsx` and
//! `src/renderer/lib/markdown.ts` (`plainFirstLine`): a tool's verb and state, its path relative
//! to the pane's folder, a turn's footer; and from `chat-steps.ts` a step's words, folder,
//! failure and time (#236). Pure, so it is tested without a window.

use std::sync::LazyLock;

use regex::Regex;

use crate::thread::ToolItem;
use crate::types::{ApprovalDecision, ToolKind, ToolPreview};

/// A tool's name as a verb phrase (`KIND_LABEL`); None: its own name is shown.
pub fn tool_verb(kind: ToolKind) -> Option<&'static str> {
    Some(match kind {
        ToolKind::Shell => "Ran",
        ToolKind::Edit => "Edited",
        ToolKind::Read => "Read",
        ToolKind::Search => "Searched",
        ToolKind::Web => "Fetched",
        ToolKind::Agent => "Agent",
        ToolKind::Todo => "Tasks",
        ToolKind::Other => return None,
    })
}

/// The tool's mark before its name (`KIND_ICON`, as a glyph the UI font has).
pub fn tool_glyph(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Shell => "$",
        ToolKind::Edit => "✎",
        ToolKind::Read => "▤",
        ToolKind::Search => "⌕",
        ToolKind::Web => "◎",
        ToolKind::Agent => "✦",
        ToolKind::Todo => "☰",
        ToolKind::Other => "⚙",
    }
}

/// Where a tool call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    /// Its approval waits for the user (only while the turn runs).
    Waiting,
    Denied,
    Running,
    /// No output and the turn is over: stopped, or the CLI exited.
    Stopped,
    Error,
    Done,
}

/// The state of a tool card; `live`: the turn still runs.
pub fn tool_state(t: &ToolItem, live: bool) -> ToolState {
    let decided = t.approval.as_ref().map(|a| a.decided);
    match decided {
        Some(None) if live => ToolState::Waiting,
        Some(Some(ApprovalDecision::Deny)) => ToolState::Denied,
        _ if t.output.is_none() && live => ToolState::Running,
        _ if t.output.is_none() => ToolState::Stopped,
        _ if t.is_error => ToolState::Error,
        _ => ToolState::Done,
    }
}

/// A path inside the pane's folder, shown relative to it.
pub fn relative_to<'a>(subtitle: &'a str, cwd: &str) -> &'a str {
    let cwd = cwd.trim_end_matches(['/', '\\']);
    if cwd.is_empty() {
        return subtitle;
    }
    subtitle
        .strip_prefix(cwd)
        .and_then(|rest| rest.strip_prefix(['/', '\\']))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(subtitle)
}

/// The first line with words of a markdown text, without its markup (`plainFirstLine`).
pub fn plain_first_line(md: &str) -> String {
    let line = md
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```"))
        .unwrap_or("");
    let line = line.trim_start_matches(['#', '>', ' ']);
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line);
    line.chars()
        .filter(|c| !matches!(c, '*' | '`' | '_'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// `1m 5s`-style elapsed time (`formatDuration`).
pub fn format_duration(ms: f64) -> String {
    let s = (ms.max(0.0) / 1000.0).round() as i64;
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {}s", s / 60, s % 60)
    }
}

/// A step or a run shorter than this says no time (`SHOW_TIME_MS`).
pub const SHOW_TIME_MS: i64 = 2000;

/// How long a finished step took (ms); 0 when its times weren't kept (older views).
pub fn step_ms(t: &ToolItem) -> i64 {
    match (t.at, t.end_at) {
        (Some(a), Some(e)) => (e - a).max(0),
        _ => 0,
    }
}

static LEADING_CD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)^\s*cd(?:[ \t]+/d)?[ \t]+(?:--[ \t]+)?("[^"`$]+"|'[^']+'|(?:\\.|[^\s;&|<>()`$'"\\])+)[ \t]*(?:&&|;|\r?\n)\s*"#,
    )
    .expect("valid regex")
});

fn is_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        || p.starts_with("\\\\")
}

/// A leading `cd <folder> &&` (or `;`, or a new line): the folder and the rest (`splitCd`).
pub fn split_cd(command: &str) -> Option<(String, &str)> {
    static ESCAPED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)\\(.)").expect("valid regex"));
    // Most commands don't start with one: no regex for them (rows are planned every frame).
    let head = command.trim_start().as_bytes();
    if head.len() < 2 || !head[..2].eq_ignore_ascii_case(b"cd") {
        return None;
    }
    let m = LEADING_CD.captures(command)?;
    let rest = &command[m.get(0)?.end()..];
    let word = m.get(1)?.as_str();
    let folder = if word.starts_with('"') || word.starts_with('\'') {
        word[1..word.len() - 1].to_string()
    } else if is_windows_path(word) {
        word.to_string()
    } else {
        ESCAPED.replace_all(word, "$1").into_owned()
    };
    // `cd -` goes to a folder the text doesn't name; a `cd` alone is the step itself.
    (!folder.starts_with('-') && !rest.trim().is_empty()).then_some((folder, rest))
}

/// `/`-separated without a trailing slash, `.` or `..` steps; Windows paths in lower case.
fn normal_path(p: &str, home: &str, windows: bool) -> String {
    let mut s = if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        format!("{home}{}", &p[1..])
    } else {
        p.to_string()
    };
    if windows {
        s = s.replace('\\', "/");
        let b = s.as_bytes();
        if b.len() >= 2
            && b[0] == b'/'
            && b[1].is_ascii_alphabetic()
            && (b.len() == 2 || b[2] == b'/')
        {
            s = format!("{}:{}", &s[1..2], &s[2..]);
        }
        s = s.to_lowercase();
    }
    let abs = s.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for part in s.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." && out.last().is_some_and(|l| *l != "..") {
            out.pop();
        } else if part != ".." || !abs {
            out.push(part);
        }
    }
    format!("{}{}", if abs { "/" } else { "" }, out.join("/"))
}

/// How a step's folder is shown (`folderLabel`): empty for the pane's own, relative inside
/// it, else its last two parts.
pub fn folder_label(folder: &str, cwd: &str, home: &str) -> String {
    let windows = is_windows_path(cwd) || is_windows_path(folder);
    let at = normal_path(folder, home, windows);
    let base = normal_path(cwd, home, windows);
    if at.is_empty() || at == base {
        return String::new();
    }
    let spelled = if windows {
        folder.replace('\\', "/")
    } else {
        folder.to_string()
    };
    let mut shown = spelled.trim_end_matches('/');
    while let Some(r) = shown.strip_prefix("./") {
        shown = r;
    }
    let parts: Vec<&str> = shown.split('/').filter(|p| !p.is_empty()).collect();
    if !base.is_empty() && at.starts_with(&format!("{base}/")) {
        let inside_path = &at[base.len() + 1..];
        let inside = inside_path.split('/').count();
        // In the spelling it was given, unless `..` steps in it say nothing.
        return if parts.contains(&"..") {
            inside_path.to_string()
        } else {
            parts[parts.len().saturating_sub(inside)..].join("/")
        };
    }
    if parts.len() > 2 {
        parts[parts.len() - 2..].join("/")
    } else if shown.is_empty() {
        "/".into()
    } else {
        shown.to_string()
    }
}

fn first_line(s: &str) -> &str {
    s.trim_start()
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r')
}

/// A step row's words (`stepText`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepText {
    pub text: String,
    /// Where it ran, when that isn't the pane's folder.
    pub dir: String,
    /// All of it, for the title.
    pub full: String,
}

/// The row's words. A leading `cd` is where, not what; only what is shown changes.
pub fn step_text(t: &ToolItem, cwd: &str, home: &str) -> StepText {
    static IN_DIR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r" {2}in {2}(.*)$").expect("valid regex"));
    if t.tool_kind != ToolKind::Shell {
        let inside = if cwd.is_empty() {
            t.subtitle.clone()
        } else {
            let s = t
                .subtitle
                .replace(&format!("{cwd}/"), "")
                .replace(&format!("{cwd}\\"), "");
            IN_DIR
                .replace(&s, |c: &regex::Captures| {
                    if &c[1] == cwd {
                        String::new()
                    } else {
                        c[0].to_string()
                    }
                })
                .into_owned()
        };
        let text = if t.tool_kind == ToolKind::Other {
            [t.name.as_str(), inside.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            inside
        };
        return StepText {
            text: first_line(&text).to_string(),
            dir: String::new(),
            full: if t.subtitle.is_empty() {
                t.name.clone()
            } else {
                t.subtitle.clone()
            },
        };
    }
    let command = match &t.preview {
        Some(ToolPreview::Code { text }) => text.as_str(),
        _ => t.subtitle.as_str(),
    };
    // claude's own description of the command reads better than the command.
    let head: String = t.subtitle.chars().take(200).collect();
    let described = !t.subtitle.is_empty() && !command.starts_with(&head);
    let cd = split_cd(command);
    StepText {
        text: if described {
            t.subtitle.clone()
        } else {
            first_line(cd.as_ref().map_or(command, |c| c.1)).to_string()
        },
        dir: cd
            .as_ref()
            .map_or_else(String::new, |c| folder_label(&c.0, cwd, home)),
        full: if command.is_empty() {
            t.subtitle.clone()
        } else {
            command.to_string()
        },
    }
}

/// A failed step (`failure`): its exit code ("exit 1", else "failed") and the line of its
/// output that says why.
pub fn failure(t: &ToolItem) -> (String, String) {
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\s*(?:Error:\s*)?exit code:?\s*(\d+)").expect("valid regex")
    });
    static TELLING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:error|failed|failure|fatal|panic(?:ked)?|exception|denied|not found|no such|cannot|can't)\b",
        )
        .expect("valid regex")
    });
    let out = t
        .output
        .as_deref()
        .unwrap_or("")
        .replace("<tool_use_error>", "")
        .replace("</tool_use_error>", "");
    let code = CODE.captures(&out);
    let rest = code.as_ref().map_or(out.as_str(), |c| &out[c[0].len()..]);
    let lines: Vec<&str> = rest
        .split('\n')
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();
    let why = lines
        .iter()
        .find(|l| TELLING.is_match(l))
        .or(lines.first())
        .map_or_else(String::new, |l| l.chars().take(300).collect());
    let label = code.map_or_else(|| "failed".to_string(), |c| format!("exit {}", &c[1]));
    (label, why)
}

/// A turn's cost: 4 decimals under a cent; None when there is none (or it is zero).
pub fn format_cost(usd: Option<f64>) -> Option<String> {
    let c = usd.filter(|c| *c > 0.0)?;
    Some(if c < 0.01 {
        format!("${c:.4}")
    } else {
        format!("${c:.2}")
    })
}

/// The line under a finished turn ("1m 5s · $0.0042"); None when it has nothing to say.
pub fn turn_footer(cost_usd: Option<f64>, duration_ms: Option<f64>) -> Option<String> {
    let parts: Vec<String> = duration_ms
        .map(format_duration)
        .into_iter()
        .chain(format_cost(cost_usd))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::ToolApproval;

    fn tool(
        output: Option<&str>,
        is_error: bool,
        decided: Option<Option<ApprovalDecision>>,
    ) -> ToolItem {
        ToolItem {
            id: "t".into(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: String::new(),
            preview: None,
            output: output.map(String::from),
            is_error,
            approval: decided.map(|d| ToolApproval {
                req_id: "r".into(),
                can_always: false,
                decided: d,
                questions: None,
                answers: None,
            }),
            result: None,
            at: None,
            end_at: None,
        }
    }

    #[test]
    fn says_where_a_tool_is() {
        assert_eq!(
            tool_state(&tool(None, false, None), true),
            ToolState::Running
        );
        assert_eq!(
            tool_state(&tool(None, false, None), false),
            ToolState::Stopped
        );
        assert_eq!(
            tool_state(&tool(Some("x"), true, None), false),
            ToolState::Error
        );
        assert_eq!(
            tool_state(&tool(Some("x"), false, None), true),
            ToolState::Done
        );
        assert_eq!(
            tool_state(&tool(None, false, Some(None)), true),
            ToolState::Waiting
        );
        // A question nobody can answer any more is not waiting.
        assert_eq!(
            tool_state(&tool(None, false, Some(None)), false),
            ToolState::Stopped
        );
        assert_eq!(
            tool_state(&tool(None, false, Some(Some(ApprovalDecision::Deny))), true),
            ToolState::Denied
        );
    }

    #[test]
    fn paths_inside_the_folder_read_relative() {
        assert_eq!(relative_to("/home/a/p/src/x.rs", "/home/a/p"), "src/x.rs");
        assert_eq!(relative_to("/home/a/p/src/x.rs", "/home/a/p/"), "src/x.rs");
        assert_eq!(relative_to("/home/a/px/y", "/home/a/p"), "/home/a/px/y");
        assert_eq!(relative_to("ls -la", "/home/a/p"), "ls -la");
        assert_eq!(relative_to("/x", ""), "/x");
    }

    #[test]
    fn first_line_without_markup() {
        assert_eq!(
            plain_first_line("\n## **Done**: all `ok`\nmore"),
            "Done: all ok"
        );
        assert_eq!(plain_first_line("- item"), "item");
        assert_eq!(plain_first_line(""), "");
    }

    #[test]
    fn footer_like_electron() {
        assert_eq!(format_duration(1_400.0), "1s");
        assert_eq!(format_duration(65_000.0), "1m 5s");
        assert_eq!(format_cost(Some(0.0042)), Some("$0.0042".into()));
        assert_eq!(format_cost(Some(0.126)), Some("$0.13".into()));
        assert_eq!(format_cost(Some(0.0)), None);
        assert_eq!(turn_footer(Some(0.0), None), None);
        assert_eq!(
            turn_footer(Some(0.5), Some(65_000.0)),
            Some("1m 5s · $0.50".into())
        );
    }

    fn shell(cmd: &str, subtitle: &str) -> ToolItem {
        ToolItem {
            subtitle: subtitle.into(),
            preview: Some(ToolPreview::Code { text: cmd.into() }),
            ..tool(None, false, None)
        }
    }

    #[test]
    fn a_leading_cd_is_where_not_what() {
        let t = shell("cd /p/app/web && npm test", "cd /p/app/web && npm test");
        let s = step_text(&t, "/p/app", "/home/u");
        assert_eq!((s.text.as_str(), s.dir.as_str()), ("npm test", "web"));
        assert_eq!(s.full, "cd /p/app/web && npm test");
        // The pane's own folder says nothing; elsewhere its last two parts.
        let own = step_text(&shell("cd /p/app; ls", ""), "/p/app", "/h");
        assert_eq!((own.text.as_str(), own.dir.as_str()), ("ls", ""));
        let far = step_text(&shell("cd ~/x/y/z && ls", ""), "/p/app", "/h");
        assert_eq!(far.dir, "y/z");
        // claude's description reads better than the command.
        let d = step_text(&shell("cargo test -q", "Run the tests"), "/p", "/h");
        assert_eq!(d.text, "Run the tests");
        assert_eq!(split_cd("cd -; ls"), None);
        assert_eq!(split_cd("cd /x"), None);
        assert_eq!(
            split_cd("cd \"/a b\" && ls").map(|(f, r)| (f, r.to_string())),
            Some(("/a b".into(), "ls".into()))
        );
    }

    #[test]
    fn a_failure_says_its_exit_code_and_why() {
        let t = tool(
            Some("Exit code 1\n\n  running 3 tests\nerror: test failed, to rerun pass `--lib`\n"),
            true,
            None,
        );
        assert_eq!(
            failure(&t),
            (
                "exit 1".into(),
                "error: test failed, to rerun pass `--lib`".into()
            )
        );
        let plain = tool(
            Some("<tool_use_error>File does not exist.</tool_use_error>"),
            true,
            None,
        );
        assert_eq!(
            failure(&plain),
            ("failed".into(), "File does not exist.".into())
        );
    }

    #[test]
    fn a_step_takes_its_time_only_when_both_ends_are_known() {
        let mut t = tool(Some("ok"), false, None);
        assert_eq!(step_ms(&t), 0);
        t.at = Some(1_000);
        t.end_at = Some(4_500);
        assert_eq!(step_ms(&t), 3_500);
        assert!(step_ms(&t) >= SHOW_TIME_MS);
    }
}
