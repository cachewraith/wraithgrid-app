//! Extra arguments for chat CLIs (Settings → Agent CLIs, prefs `cliArgsClaude` …): the same
//! rules as the React app's src/shared/cli-args.ts had (testdata/cli-args-cases.json). The line is
//! split like a shell would (spaces; '…' literal; "…" with \" and \; a backslash outside
//! quotes keeps the next character) but never run through one; flags Wraithgrid sets itself are
//! dropped, so a chat keeps working. The items go after Wraithgrid's own arguments.

use wraithgrid_i18n::t;

pub const EXTRA_ARGS_MAX: usize = 32;
pub const EXTRA_ARG_MAX: usize = 1000;

/// The prefs key holding `cli`'s line, for the CLIs with a chat view.
pub fn pref_key(cli: &str) -> Option<&'static str> {
    match cli {
        "claude" => Some("cliArgsClaude"),
        "codex" => Some("cliArgsCodex"),
        "agy" => Some("cliArgsAgy"),
        "qwen" => Some("cliArgsQwen"),
        _ => None,
    }
}

/// Flags Wraithgrid sets for `cli`: (flag, takes the next item as its value).
fn denied(cli: &str) -> &'static [(&'static str, bool)] {
    match cli {
        "claude" => &[
            ("--input-format", true),
            ("--output-format", true),
            ("--permission-prompt-tool", true),
            ("--resume", true),
            ("-r", true),
            ("--session-id", true),
            ("--model", true),
            ("--effort", true),
            ("--permission-mode", true),
            ("-p", false),
            ("--print", false),
            ("-c", false),
            ("--continue", false),
            ("--replay-user-messages", false),
            ("--fork-session", false),
            ("--no-session-persistence", false),
            ("--dangerously-skip-permissions", false),
        ],
        "codex" => &[
            ("-m", true),
            ("--model", true),
            ("-s", true),
            ("--sandbox", true),
            ("-a", true),
            ("--ask-for-approval", true),
            ("-C", true),
            ("--cd", true),
            ("--listen", true),
            ("--full-auto", false),
            ("--dangerously-bypass-approvals-and-sandbox", false),
        ],
        "agy" => &[
            ("--input-format", true),
            ("--output-format", true),
            ("--conversation", true),
            ("--model", true),
            ("--effort", true),
            ("-p", false),
            ("--print", false),
            ("-c", false),
            ("--continue", false),
        ],
        "qwen" => &[
            ("--input-format", true),
            ("--output-format", true),
            ("-o", true),
            ("--approval-mode", true),
            ("--resume", true),
            ("-r", true),
            ("--session-id", true),
            ("--model", true),
            ("-m", true),
            ("--prompt", true),
            ("-p", true),
            ("--prompt-interactive", true),
            ("-i", true),
            ("--input-file", true),
            ("--json-file", true),
            ("--json-fd", true),
            ("--yolo", false),
            ("-y", false),
            ("--continue", false),
            ("-c", false),
            ("--fork-session", false),
            ("--include-partial-messages", false),
            ("--chat-recording", true),
            ("--no-chat-recording", false),
            ("--acp", false),
        ],
        _ => &[],
    }
}

/// qwen (yargs) also takes a long flag in camel case (`--approvalMode`): as its dashed name.
fn dashed(name: &str) -> String {
    let long = name.starts_with("--");
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if long && c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The line as argv items; an unclosed quote is an error.
pub fn split_args(text: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some(_) => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' && matches!(chars.get(i + 1), Some('"' | '\\')) {
                    i += 1;
                    cur.push(chars[i]);
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    has = true;
                } else if c == '\\' && i + 1 < chars.len() {
                    i += 1;
                    cur.push(chars[i]);
                    has = true;
                } else if c.is_whitespace() {
                    if has {
                        args.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                    has = false;
                } else {
                    cur.push(c);
                    has = true;
                }
            }
        }
        i += 1;
    }
    if let Some(q) = quote {
        let kind = if q == '"' { "double" } else { "single" };
        return Err(t!("A {kind} quote is not closed.", kind = kind));
    }
    if has {
        args.push(cur);
    }
    Ok(args)
}

/// What cmd.exe would read as its own (a `.cmd` CLI on Windows).
fn cmd_meta(s: &str) -> bool {
    s.chars().any(|c| "&|<>^%\"".contains(c))
}

/// `cli`'s extra argv from its Settings line, and the items left out. An unreadable line adds
/// nothing. `windows`: items cmd.exe would interpret are dropped.
pub fn extra_args(
    cli: &str,
    text: &str,
    windows: bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    let items = split_args(text)?;
    let deny = denied(cli);
    let shorts: Vec<char> = deny
        .iter()
        .filter_map(|(f, _)| {
            let mut c = f.chars();
            (c.next() == Some('-') && f.len() == 2)
                .then(|| c.next())
                .flatten()
                .filter(char::is_ascii_alphabetic)
        })
        .collect();
    let mut args = Vec::new();
    let mut dropped = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let a = &items[i];
        if a == "--" {
            // Ends the options: whatever follows would be read as a prompt.
            dropped.push(items[i..].join(" "));
            break;
        }
        let name = a.starts_with('-').then(|| a.split('=').next().unwrap_or(a));
        let hit = name.and_then(|n| {
            let n = if cli == "qwen" { dashed(n) } else { n.into() };
            deny.iter().find(|(f, _)| *f == n)
        });
        let cluster = hit.is_none()
            && !a.contains('=')
            && name.is_some_and(|n| {
                n.len() > 2
                    && !n.starts_with("--")
                    && n[1..].chars().all(|c| c.is_ascii_alphabetic())
                    && n[1..].chars().any(|c| shorts.contains(&c))
            });
        if hit.is_some() || cluster {
            let takes = hit.is_some_and(|(_, v)| *v) && !a.contains('=');
            match items.get(i + 1) {
                Some(next) if takes && !next.starts_with('-') => {
                    dropped.push(format!("{a} {next}"));
                    i += 1;
                }
                _ => dropped.push(a.clone()),
            }
            i += 1;
            continue;
        }
        if a.encode_utf16().count() > EXTRA_ARG_MAX
            || a.contains(['\0', '\r', '\n'])
            || (windows && cmd_meta(a))
            || args.len() >= EXTRA_ARGS_MAX
        {
            dropped.push(a.clone());
        } else {
            args.push(a.clone());
        }
        i += 1;
    }
    Ok((args, dropped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn the_shared_cases_split_and_drop_the_same_as_the_ts_side() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../testdata/cli-args-cases.json")).unwrap();
        assert!(cases.len() > 5);
        for c in cases {
            let r = extra_args(
                c["cli"].as_str().unwrap(),
                c["text"].as_str().unwrap(),
                c["windows"].as_bool().unwrap(),
            );
            let list = |k: &str| -> Vec<String> {
                c[k].as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            };
            if c["error"].as_bool().unwrap() {
                assert!(r.is_err(), "{c}");
            } else {
                assert_eq!(r, Ok((list("args"), list("dropped"))), "{c}");
            }
        }
    }

    #[test]
    fn they_go_after_the_panes_and_the_adapters_own() {
        let mut l = crate::ChatLaunch::new("claude", std::env::temp_dir());
        l.args = vec!["--pane".into()];
        l.extra_args = vec!["--add-dir".into(), "x".into()];
        let mut a = crate::chat_adapter_for("claude").unwrap();
        let args = l.command_args(&mut *a);
        assert_eq!(args.first().map(String::as_str), Some("--pane"));
        assert_eq!(&args[args.len() - 2..], ["--add-dir", "x"]);
        assert!(args.iter().any(|x| x == "--permission-prompt-tool"));
        // None set: exactly what it was.
        l.extra_args.clear();
        let mut b = crate::chat_adapter_for("claude").unwrap();
        assert_eq!(
            l.command_args(&mut *b).last().map(String::as_str),
            Some("--allow-dangerously-skip-permissions")
        );
    }

    #[test]
    fn qwen_keeps_the_flags_the_chat_sets() {
        let line =
            "--approval-mode yolo --approvalMode=yolo -y --yolo -o json -p hi --resume x --no-chat-recording --debug";
        let (args, dropped) = extra_args("qwen", line, false).unwrap();
        assert_eq!(args, ["--debug"]);
        assert_eq!(dropped.len(), 8);
        assert_eq!(pref_key("qwen"), Some("cliArgsQwen"));
    }

    #[test]
    fn only_chat_clis_have_a_line_and_an_unknown_cli_drops_nothing() {
        assert_eq!(pref_key("claude"), Some("cliArgsClaude"));
        assert_eq!(pref_key("gemini"), None);
        assert_eq!(
            extra_args("other", "-p x", false),
            Ok((vec!["-p".into(), "x".into()], vec![]))
        );
    }
}
