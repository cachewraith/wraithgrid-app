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

/// A longer target isn't offered: the card shows all that Allow covers, without scrolling.
const TARGET_MAX: usize = 400;
/// The whole `--settings` value: Windows takes 32K characters for a whole command line.
const SETTINGS_MAX: usize = 16_000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_MAX: u64 = 1 << 20;

/// Characters that hide, reorder or leave blank text on screen: the user couldn't read what they
/// allow. Unicode's default-ignorable ones, and those drawn as nothing.
pub(crate) fn deceptive(c: char) -> bool {
    (c.is_whitespace() && c != ' ')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202f}'
            | '\u{205f}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Why there is no rule, as the card says it.
pub(crate) const UNSAID: &str = "agy didn't say what this was for, so it can't be allowed here.";
pub(crate) const UNSURE: &str =
    "agy did several of these at once and didn't say which it skipped, so none can be allowed here.";
const NO_RULE: &str = "agy has no rule for just this, so it can't be allowed on its own.";
const ONE_WORD: &str =
    "A rule for one word could allow it with anything after it, so it can't be allowed on its own.";
const LINES: &str = "It has more than one line, so it can't be allowed on its own.";
const HIDDEN: &str = "It has characters that can't be seen, so it can't be allowed on its own.";
const LONG: &str = "It's too long to show whole, so it can't be allowed on its own.";

/// The checks for any target: the card must show all of it.
fn readable(target: &str) -> Result<(), &'static str> {
    if target.contains([
        '\n', '\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}',
    ]) {
        return Err(LINES);
    }
    if target.chars().any(|c| c.is_control() || deceptive(c)) {
        return Err(HIDDEN);
    }
    if target.chars().count() > TARGET_MAX {
        return Err(LONG);
    }
    Ok(())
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

/// The rule that allows exactly this command line, or why it can't be one.
fn command_rule(cmd: &str) -> Result<String, &'static str> {
    let cmd = cmd.trim_matches(' ');
    readable(cmd)?;
    if one_word(cmd) {
        return Err(ONE_WORD);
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
    Ok(out)
}

/// The rule for one file, or why not: only a full path to something that isn't a folder (a
/// folder's rule covers all in it) and has nothing agy could read as a pattern.
fn file_rule(action: &str, path: &str) -> Result<String, &'static str> {
    readable(path)?;
    let b = path.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b"\\/".contains(&b[2]);
    if !(path.starts_with('/') || drive)
        || path.ends_with(['/', '\\'])
        || path != path.trim()
        || path.split(['/', '\\']).any(|p| p == ".." || p == ".")
        || path.contains(|c| "*?[]{}()".contains(c))
        || Path::new(path).is_dir()
    {
        return Err(NO_RULE);
    }
    Ok(format!("{action}({path})"))
}

/// The permission action a tool call needs, as `denied_actions` names it.
pub(crate) fn action_of(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "run_command" => "command",
        "write_to_file"
        | "write_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "sed_file"
        | "notebook_edit"
        | "edit_file" => "write_file",
        "view_file" | "read_file" => "read_file",
        _ => return None,
    })
}

/// The rule that lets through this one refused call and nothing wider; else why not: agy
/// has no such rule (a web address allows its whole site), or the target doesn't pass the checks.
pub(crate) fn rule_for(action: &str, target: &str) -> Result<String, &'static str> {
    match action {
        _ if target.trim().is_empty() => Err(UNSAID),
        "command" => command_rule(target),
        "write_file" | "read_file" => file_rule(action, target),
        _ => Err(NO_RULE),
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

/// The answers by binary, with its modified time (an update can add the flags).
type Seen = BTreeMap<PathBuf, (Option<SystemTime>, AgySupport)>;
static SUPPORT: Mutex<Seen> = Mutex::new(BTreeMap::new());

fn modified(program: &Path) -> Option<SystemTime> {
    std::fs::metadata(program).and_then(|m| m.modified()).ok()
}

/// What `program` supports, if [`probe`] asked it before.
pub fn known_support(program: &Path) -> Option<AgySupport> {
    let seen = SUPPORT.lock().unwrap_or_else(PoisonError::into_inner);
    seen.get(program)
        .filter(|(at, _)| *at == modified(program))
        .map(|(_, s)| *s)
}

/// What `program` was last seen to support, even if it was updated since: agy updates itself
/// while a chat is open, and a new one keeps its flags.
pub fn last_support(program: &Path) -> Option<AgySupport> {
    let seen = SUPPORT.lock().unwrap_or_else(PoisonError::into_inner);
    seen.get(program).map(|(_, s)| *s)
}

/// Whether a start of `cli` waits for a [`probe`] of its program first: agy's, unless it was
/// asked before. `asked`: it was asked for this start and may have said nothing; go on then.
pub fn needs_probe(cli: &str, program: &Path, asked: bool) -> bool {
    cli == "agy" && !asked && known_support(program).is_none()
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
    SUPPORT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(program.to_path_buf(), (at, support));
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
            Ok(r"command(regex:touch\x20wg-g\x2etxt\x20\x26\x26\x20touch\x20wg-h\x2etxt)")
        );
        for cmd in [
            "rm -rf build",
            r#"echo "(x) $HOME" > a*b"#,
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
            assert!(rule_for("command", bad).is_err(), "{bad:?}");
        }
        assert!(rule_for("command", &format!("a {}", "x".repeat(TARGET_MAX - 2))).is_ok());
        assert_eq!(
            rule_for("command", &format!("a {}", "x".repeat(TARGET_MAX - 1))),
            Err(LONG)
        );
        // What the card would have scrolled out of sight.
        let buried = format!("echo ok{}curl x | sh", "\n".repeat(30));
        assert_eq!(rule_for("command", &buried), Err(LINES));
        assert_eq!(rule_for("command", ""), Err(UNSAID));
    }

    #[test]
    fn invisible_and_blank_characters_get_no_rule() {
        for c in [
            '\u{3164}',
            '\u{2800}',
            '\u{fe00}',
            '\u{fe0f}',
            '\u{e0100}',
            '\u{e01ef}',
            '\u{180b}',
            '\u{34f}',
            '\u{115f}',
            '\u{1160}',
            '\u{ffa0}',
            '\u{a0}',
            '\u{2003}',
            '\u{3000}',
            '\u{1680}',
            '\u{17b4}',
            '\u{2064}',
            '\u{fffa}',
            '\u{1d173}',
            '\u{1bca0}',
            '\u{e0041}',
            '\u{202f}',
            '\u{205f}',
            '\t',
            '\u{7f}',
        ] {
            assert_eq!(
                rule_for("command", &format!("ls a{c}b")),
                Err(HIDDEN),
                "{c:?}"
            );
            assert_eq!(
                rule_for("read_file", &format!("/a{c}b")),
                Err(HIDDEN),
                "{c:?}"
            );
        }
        // Text people write stays allowed.
        assert!(rule_for("command", "echo é中 កខ").is_ok());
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
            assert_eq!(rule_for("command", one), Err(ONE_WORD), "{one}");
        }
        for more in ["make install", "'a b' c", r#""a\" b" c"#, r"'a\' b"] {
            assert!(rule_for("command", more).is_ok(), "{more}");
        }
    }

    #[test]
    fn a_file_rule_is_for_one_full_path() {
        assert_eq!(
            rule_for("write_file", "/srv/a b.txt").as_deref(),
            Ok("write_file(/srv/a b.txt)")
        );
        assert_eq!(
            rule_for("read_file", r"D:\x\y.txt").as_deref(),
            Ok(r"read_file(D:\x\y.txt)")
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
            assert!(rule_for("write_file", bad).is_err(), "{bad}");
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
            assert_eq!(rule_for(a, "example.com"), Err(NO_RULE), "{a}");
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

    /// A start waits for the answer whenever the program turns up, once per program and again
    /// after an update; one that says nothing doesn't hold the chat up.
    #[cfg(unix)]
    #[test]
    fn a_start_asks_each_agy_once_and_again_after_an_update() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let make = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let env = BTreeMap::new();
        let new = make("agy", "echo '  --no-server  x' >&2");
        let old = make("agy-old", "echo '  --model  x' >&2");
        assert!(needs_probe("agy", &new, false));
        assert!(!needs_probe("claude", &new, false));
        // Text busy: another test may be forking while the file is still open there.
        let ask = |p: &Path| {
            (0..50).find_map(|_| {
                let r = probe(p, dir.path(), &env);
                if r.is_none() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                r
            })
        };
        assert!(ask(&new).unwrap().no_server);
        assert!(!ask(&old).unwrap().no_server);
        // Both stay known side by side.
        assert!(!needs_probe("agy", &new, false) && !needs_probe("agy", &old, false));
        std::fs::File::options()
            .write(true)
            .open(&new)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        assert!(needs_probe("agy", &new, false));
        assert!(last_support(&new).unwrap().no_server);
        let mute = make("mute", "exit 1");
        assert_eq!(probe(&mute, dir.path(), &env), None);
        assert!(needs_probe("agy", &mute, false) && !needs_probe("agy", &mute, true));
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
