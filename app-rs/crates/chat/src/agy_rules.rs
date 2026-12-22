//! Allowing what a headless agy skipped (#264): agy can't ask over its pipe, so the chat offers
//! the refused action afterwards and, on a click, starts agy again with a permission rule for
//! it. The rules go in agy's `--settings`, which lasts as long as that process and is never
//! written to agy's settings.json (one file shared by every agy account).
//!
//! What agy prints is untrusted: only a known action with a target that passes the checks here
//! becomes a rule, and never a wider one than what was refused. Checked with agy 1.6.1: a plain
//! `command(touch a)` also allows `touch a b`, while a `regex:` target with no literal space is
//! matched against the whole line, so commands are written that way, every special character
//! escaped.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

use crate::json::{get, s};

/// A longer command isn't offered: its rule could outgrow what an argument may hold.
const COMMAND_MAX: usize = 2000;
const PATH_MAX: usize = 1000;
/// The whole `--settings` value: Windows takes 32K characters for a whole command line.
const SETTINGS_MAX: usize = 16_000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_MAX: u64 = 1 << 20;

/// Characters that hide or reorder text on screen: the user couldn't read what they allow.
pub(crate) fn deceptive(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// A command with no space outside quotes. agy reads a pattern word by word too, and a first word
/// that matches allows whatever follows: a rule for `make` could let `make install` through.
fn one_word(cmd: &str) -> bool {
    let (mut quote, mut escaped) = (None, false);
    for c in cmd.chars() {
        match quote {
            _ if escaped => escaped = false,
            None if c.is_whitespace() => return false,
            None if c == '\'' || c == '"' => quote = Some(c),
            q if c == '\\' && q != Some('\'') => escaped = true,
            Some(q) if c == q => quote = None,
            _ => {}
        }
    }
    true
}

/// The rule that allows exactly this command line, or None when it can't be one.
fn command_rule(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if one_word(cmd)
        || cmd.chars().count() > COMMAND_MAX
        || cmd
            .chars()
            .any(|c| deceptive(c) || (c.is_control() && !matches!(c, '\n' | '\t')))
    {
        return None;
    }
    let mut out = String::from("command(regex:");
    for c in cmd.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/') {
            out.push(c);
        } else if c.is_ascii() {
            out.push_str(&format!("\\x{:02x}", c as u32));
        } else {
            out.push_str(&format!("\\x{{{:x}}}", c as u32));
        }
    }
    out.push(')');
    Some(out)
}

/// The rule for one file, or None: only a full path to something that isn't a folder (a
/// folder's rule covers all in it) and has nothing agy could read as a pattern.
fn file_rule(action: &str, path: &str) -> Option<String> {
    let b = path.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b"\\/".contains(&b[2]);
    if !(path.starts_with('/') || drive)
        || path.chars().count() > PATH_MAX
        || path.ends_with(['/', '\\'])
        || path != path.trim()
        || path.split(['/', '\\']).any(|p| p == ".." || p == ".")
        || path
            .chars()
            .any(|c| c.is_control() || deceptive(c) || "*?[]{}()".contains(c))
        || Path::new(path).is_dir()
    {
        return None;
    }
    Some(format!("{action}({path})"))
}

/// The permission action a tool call needs, as `denied_actions` names it.
pub(crate) fn action_of(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "run_command" => "command",
        "write_to_file"
        | "write_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "edit_file" => "write_file",
        "view_file" | "read_file" => "read_file",
        _ => return None,
    })
}

/// The rule that lets through this one refused call and nothing wider; None when agy has no
/// such rule (a web address allows its whole site) or the target doesn't pass the checks.
pub(crate) fn rule_for(action: &str, target: &str) -> Option<String> {
    match action {
        "command" => command_rule(target),
        "write_file" | "read_file" => file_rule(action, target),
        _ => None,
    }
}

/// The `--settings` value that allows `rules`; None when there are none or they are too long
/// together. It replaces only agy's own allow list: its deny and ask rules stay in force.
pub fn settings_arg(rules: &[String]) -> Option<String> {
    if rules.is_empty() {
        return None;
    }
    let out = json!({ "permissions": { "allow": rules } }).to_string();
    (out.len() <= SETTINGS_MAX).then_some(out)
}

/// What the installed agy can do that older ones can't, from its `--help`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AgySupport {
    /// `--settings`: rules for one process.
    pub settings: bool,
    /// `--no-server`: never attach to the shared server, whose tools a Stop couldn't end.
    pub no_server: bool,
}

/// `agy --help` → what it supports.
pub fn parse_support(help: &str) -> AgySupport {
    let has = |flag: &str| {
        help.lines()
            .any(|l| l.split_whitespace().next() == Some(flag))
    };
    AgySupport {
        settings: has("--settings"),
        no_server: has("--no-server"),
    }
}

/// The last answer, by binary and its modified time (an update can add the flags).
type Seen = Option<(PathBuf, Option<SystemTime>, AgySupport)>;
static SUPPORT: Mutex<Seen> = Mutex::new(None);

fn modified(program: &Path) -> Option<SystemTime> {
    std::fs::metadata(program).and_then(|m| m.modified()).ok()
}

/// What `program` supports, if [`probe`] asked it before.
pub fn known_support(program: &Path) -> Option<AgySupport> {
    let seen = SUPPORT.lock().unwrap_or_else(PoisonError::into_inner);
    seen.as_ref()
        .filter(|(p, at, _)| p == program && *at == modified(program))
        .map(|(_, _, s)| *s)
}

/// What `program` was last seen to support, even if it was updated since: agy updates itself
/// while a chat is open, and a new one keeps its flags.
pub fn last_support(program: &Path) -> Option<AgySupport> {
    let seen = SUPPORT.lock().unwrap_or_else(PoisonError::into_inner);
    seen.as_ref()
        .filter(|(p, _, _)| p == program)
        .map(|(_, _, s)| *s)
}

/// Asks `program` what it supports (its help, about 0.1 s); blocking, so off the UI thread.
/// None when it said nothing.
pub fn probe(program: &Path, cwd: &Path, env: &BTreeMap<String, String>) -> Option<AgySupport> {
    if let Some(known) = known_support(program) {
        return Some(known);
    }
    let at = modified(program);
    let help = ask(program, &["--help"], cwd, env).filter(|h| !h.trim().is_empty())?;
    let support = parse_support(&help);
    *SUPPORT.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((program.to_path_buf(), at, support));
    Some(support)
}

/// The allow rules saved in agy's own settings, as agy lists them (no turn, no quota). They
/// go along with the chat's, since `--settings` stands in for that list. None: it didn't say.
/// Only for an agy with [`AgySupport::settings`]: a much older one would take it as a prompt.
pub fn saved_allow(
    program: &Path,
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> Option<Vec<String>> {
    let args = ["--print=/permissions", "--output-format", "json"];
    parse_saved_allow(&ask(program, &args, cwd, env)?)
}

/// The global scope's allow list in the `/permissions` answer.
pub fn parse_saved_allow(out: &str) -> Option<Vec<String>> {
    let v = out.lines().find_map(|l| {
        serde_json::from_str::<Value>(l.trim())
            .ok()
            .filter(Value::is_object)
    })?;
    let scopes = get(get(get(&v, "command"), "data"), "permissions").as_array()?;
    let global = scopes.iter().find(|x| s(x, "scope") == "global")?;
    let list = get(global, "allow").as_array().map_or(&[][..], |l| l);
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
    )
}

/// Runs a short agy command: what it printed on stdout and stderr (its help goes to stderr).
fn ask(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // No console window flashing up.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let mut child = cmd.spawn().ok()?;
    let (tx, rx) = std::sync::mpsc::channel::<(bool, Vec<u8>)>();
    let pipes: [(bool, Option<Box<dyn Read + Send>>); 2] = [
        (true, child.stdout.take().map(|p| Box::new(p) as _)),
        (false, child.stderr.take().map(|p| Box::new(p) as _)),
    ];
    for (is_out, pipe) in pipes {
        let (tx, pipe) = (tx.clone(), pipe?);
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(PROBE_MAX).read_to_end(&mut buf);
            let _ = tx.send((is_out, buf));
        });
    }
    drop(tx);
    let until = Instant::now() + PROBE_TIMEOUT;
    let mut parts: Vec<(bool, Vec<u8>)> = Vec::new();
    while parts.len() < 2 {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(part) => parts.push(part),
            Err(_) => break,
        }
    }
    // It closed its pipes, or ran out of time: either way it is done with.
    if parts.len() < 2 {
        let _ = child.kill();
    }
    let _ = child.wait();
    if parts.len() < 2 {
        return None;
    }
    parts.sort_by_key(|(is_out, _)| !is_out);
    Some(
        parts
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_rule_matches_that_whole_line_only() {
        // The form agy 1.6.1 was seen to match against the full line.
        assert_eq!(
            rule_for("command", "touch wg-g.txt && touch wg-h.txt").as_deref(),
            Some(r"command(regex:touch\x20wg-g\x2etxt\x20\x26\x26\x20touch\x20wg-h\x2etxt)")
        );
        for cmd in [
            "rm -rf build",
            r#"echo "(x) $HOME" > a*b"#,
            "a\nb\tc",
            "echo é中",
            "ls | grep '^x$' [ab] {1,2} \\d+",
        ] {
            let rule = rule_for("command", cmd).expect("a rule");
            let pat = &rule["command(regex:".len()..rule.len() - 1];
            // One token: agy would match token by token, and allow more words after it.
            assert!(!pat.contains(char::is_whitespace) && !pat.contains(['(', ')', '*', '.']));
            let re = regex::Regex::new(&format!("^(?:{pat})$")).expect("valid");
            assert!(re.is_match(cmd), "{rule}");
            assert!(!re.is_match(&format!("{cmd} /")));
            assert!(!re.is_match(&format!("sudo {cmd}")));
        }
    }

    #[test]
    fn a_command_that_cant_be_read_or_is_too_long_gets_no_rule() {
        for bad in [
            "",
            "  ",
            "ls\u{202e}x",
            "ls\u{200b}",
            "a\u{1b}[2Kb",
            "a\rb",
            "a\0b",
        ] {
            assert_eq!(rule_for("command", bad), None, "{bad:?}");
        }
        assert_eq!(rule_for("command", &"x".repeat(COMMAND_MAX + 1)), None);
    }

    #[test]
    fn a_one_word_command_gets_no_rule_as_it_would_allow_more_words() {
        for one in [
            "make",
            " ls ",
            "'a b'",
            r#""/opt/my tool""#,
            r"my\ tool",
            "a&&b",
        ] {
            assert_eq!(rule_for("command", one), None, "{one}");
        }
        for more in ["make install", "'a b' c", r#""a\" b" c"#, r"'a\' b"] {
            assert!(rule_for("command", more).is_some(), "{more}");
        }
    }

    #[test]
    fn a_file_rule_is_for_one_full_path() {
        assert_eq!(
            rule_for("write_file", "/srv/a b.txt").as_deref(),
            Some("write_file(/srv/a b.txt)")
        );
        assert_eq!(
            rule_for("read_file", r"D:\x\y.txt").as_deref(),
            Some(r"read_file(D:\x\y.txt)")
        );
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        for bad in [
            "",
            "/",
            "a.txt",
            "*",
            "/a/*",
            "/a/../b",
            "/a/",
            "/a)b",
            "/a\nb",
            "~/x",
            "C:",
            dir.as_str(),
        ] {
            assert_eq!(rule_for("write_file", bad), None, "{bad}");
        }
    }

    #[test]
    fn an_action_with_no_narrow_rule_or_an_unknown_one_gets_none() {
        for a in [
            "read_url",
            "execute_url",
            "mcp",
            "unsandboxed",
            "*",
            "command)",
            "",
        ] {
            assert_eq!(rule_for(a, "example.com"), None, "{a}");
        }
        assert_eq!(action_of("call_mcp_tool"), None);
    }

    #[test]
    fn settings_hold_only_an_allow_list_within_the_size_limit() {
        assert_eq!(settings_arg(&[]), None);
        assert_eq!(
            settings_arg(&[r"command(regex:a\x20b)".into()]).as_deref(),
            Some(r#"{"permissions":{"allow":["command(regex:a\\x20b)"]}}"#)
        );
        assert_eq!(settings_arg(&vec!["x".repeat(1000); 17]), None);
    }

    #[test]
    fn reads_what_an_agy_supports_from_its_help() {
        let new = "Usage of agy:\n  --no-server    Run with\n  --settings    Settings for this";
        assert_eq!(
            parse_support(new),
            AgySupport {
                settings: true,
                no_server: true
            }
        );
        // agy 1.4.4 had neither; a mention in a description isn't the flag.
        let old = "Usage of agy:\n  --print    Print; see --settings\n  --model    Model";
        assert_eq!(parse_support(old), AgySupport::default());
    }

    #[test]
    fn reads_the_saved_allow_list_of_the_global_scope() {
        // agy 1.6.1's answer.
        let out = r#"{"status":"SUCCESS","command":{"name":"permissions","data":{"permissions":[{"scope":"project","allow":["command(p)"]},{"scope":"shared"},{"scope":"global","allow":["command(ls)"],"deny":["command(rm)"]}]}}}"#;
        assert_eq!(parse_saved_allow(out), Some(vec!["command(ls)".into()]));
        let none = r#"{"command":{"data":{"permissions":[{"scope":"global"}]}}}"#;
        assert_eq!(parse_saved_allow(none), Some(Vec::new()));
        assert_eq!(parse_saved_allow("error: not signed in"), None);
    }
}
