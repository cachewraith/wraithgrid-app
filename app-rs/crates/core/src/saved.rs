//! Saved prompts and commands (#279): text kept once, for every project or for one, and used
//! from any chat or terminal. They live in the settings, so every account and provider has the
//! same ones. Here are the item and its rules, and filling its `{{placeholders}}`: one pass over
//! the saved text, so a value that itself contains `{{…}}` stays as it is. A value put into a
//! command is quoted for the shell it is typed into, or refused.

use serde::Serialize;
use serde_json::Value;
use wraithgrid_i18n::t;

use crate::config::is_id;
use crate::platform::shell_kind;

pub const SAVED_MAX: usize = 200;
pub const NAME_MAX: usize = 60;
pub const PROMPT_MAX: usize = 20_000;
pub const COMMAND_MAX: usize = 2000;
const HOLE_NAME_MAX: usize = 40;

/// Placeholders Wraithgrid fills in when it can; it asks for every other one.
pub const KNOWN: [&str; 3] = ["branch", "file", "selection"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedKind {
    /// Goes in a chat's message box.
    Prompt,
    /// Goes to a terminal.
    Command,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SavedItem {
    pub id: String,
    pub name: String,
    pub kind: SavedKind,
    pub text: String,
    /// The project it is for; None: all of them.
    pub project: Option<String>,
    /// Sent (a command: run) at once. Off, it is only put in the box or typed.
    pub send: bool,
}

impl SavedItem {
    /// Trimmed, or what is wrong with it.
    pub fn clean(&self) -> Result<SavedItem, String> {
        let name = self.name.trim();
        let text = self.text.trim();
        if name.is_empty() {
            return Err(t!("Give it a name.").into());
        }
        if name.chars().count() > NAME_MAX || name.contains(char::is_control) {
            return Err(t!(
                "A name is one line of up to {max} characters.",
                max = NAME_MAX
            ));
        }
        if text.is_empty() {
            return Err(t!("There is no text yet.").into());
        }
        let max = match self.kind {
            SavedKind::Prompt => PROMPT_MAX,
            SavedKind::Command => COMMAND_MAX,
        };
        let n = text.chars().count();
        if n > max {
            return Err(t!(
                "Too long: {n} characters of up to {max}.",
                n = n,
                max = max
            ));
        }
        Ok(SavedItem {
            name: name.into(),
            text: text.into(),
            ..self.clone()
        })
    }

    pub fn is_for(&self, project: &str) -> bool {
        self.project.as_deref().is_none_or(|p| p == project)
    }

    /// Its text's first line, for a row in a list.
    pub fn first_line(&self) -> &str {
        self.text.lines().next().unwrap_or_default().trim()
    }
}

/// The saved items in the settings; a broken one is dropped alone.
pub fn parse_saved(v: &Value) -> Option<Vec<SavedItem>> {
    let mut out: Vec<SavedItem> = vec![];
    for item in v.as_array()?.iter().filter_map(parse_item) {
        if out.len() < SAVED_MAX && !out.iter().any(|x| x.id == item.id) {
            out.push(item);
        }
    }
    Some(out)
}

fn parse_item(v: &Value) -> Option<SavedItem> {
    let text = |k: &str| v.get(k)?.as_str().map(String::from);
    let project = match v.get("project") {
        None | Some(Value::Null) => None,
        // A project it can't name must not turn into "all projects".
        Some(p) => Some(p.as_str().filter(|p| is_id(p))?.to_string()),
    };
    SavedItem {
        id: text("id").filter(|id| is_id(id))?,
        name: text("name")?,
        kind: match v.get("kind")?.as_str()? {
            "prompt" => SavedKind::Prompt,
            "command" => SavedKind::Command,
            _ => return None,
        },
        text: text("text")?,
        project,
        send: v.get("send").and_then(Value::as_bool).unwrap_or(false),
    }
    .clean()
    .ok()
}

/// Adds the item, or replaces the one with its id; false when the list is full.
pub fn upsert(list: &mut Vec<SavedItem>, item: SavedItem) -> bool {
    match list.iter().position(|x| x.id == item.id) {
        Some(at) => list[at] = item,
        None if list.len() < SAVED_MAX => list.push(item),
        None => return false,
    }
    true
}

/// An import: its items over the ones with the same id, the others here kept. An error when they
/// don't all fit, so none is lost unsaid.
pub fn merge(mut here: Vec<SavedItem>, imported: Vec<SavedItem>) -> Result<Vec<SavedItem>, String> {
    for item in imported {
        if !upsert(&mut here, item) {
            return Err(t!(
                "There is room for {max} saved prompts and commands, and that file brings \
                 too many. Delete some first.",
                max = SAVED_MAX
            ));
        }
    }
    Ok(here)
}

// ---- Placeholders --------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Hole(String),
}

/// The placeholder `s` starts with: its name and its length in bytes. Anything else in braces
/// (`{{ .Values.x }}`, `{{#if}}`) is plain text.
fn hole(s: &str) -> Option<(&str, usize)> {
    let rest = s.strip_prefix("{{")?;
    let (end, _) = rest
        .char_indices()
        .take(HOLE_NAME_MAX + 20)
        .find(|(_, c)| *c == '}')?;
    if !rest[end..].starts_with("}}") {
        return None;
    }
    let name = rest[..end].trim();
    let ok = name.chars().next().is_some_and(char::is_alphabetic)
        && name.chars().count() <= HOLE_NAME_MAX
        && !name
            .chars()
            .any(|c| c.is_control() || (c.is_ascii_punctuation() && c != '_' && c != '-'));
    ok.then_some((name, end + 4))
}

/// The text cut at its placeholders; `\{{name}}` is the text `{{name}}`.
fn parts(text: &str) -> Vec<Part> {
    let mut out = vec![];
    let mut plain = String::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if let Some((name, len)) = hole(&text[at..]) {
            if plain.ends_with('\\') {
                plain.pop();
                plain.push_str(&text[at..at + len]);
            } else {
                if !plain.is_empty() {
                    out.push(Part::Text(std::mem::take(&mut plain)));
                }
                out.push(Part::Hole(name.to_string()));
            }
            at += len;
        } else {
            plain.push(c);
            at += c.len_utf8();
        }
    }
    if !plain.is_empty() {
        out.push(Part::Text(plain));
    }
    out
}

/// The placeholders of a text, each once, in order.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in parts(text) {
        if let Part::Hole(name) = p {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// A message as a saved prompt's text: what looks like a placeholder in it stays as written.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let len = match hole(&text[at..]) {
            Some((_, len)) => {
                out.push('\\');
                len
            }
            None => c.len_utf8(),
        };
        out.push_str(&text[at..at + len]);
        at += len;
    }
    out
}

/// A prompt with its values put in, as they are. A placeholder without a value stays.
pub fn fill_prompt(text: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    parts(text)
        .into_iter()
        .map(|p| match p {
            Part::Text(t) => t,
            Part::Hole(name) => value(&name).unwrap_or_else(|| format!("{{{{{name}}}}}")),
        })
        .collect()
}

/// A placeholder as it is written: `{{name}}`.
fn place(name: &str) -> String {
    format!("{{{{{name}}}}}")
}

// ---- Commands ------------------------------------------------------------------------------

/// How a terminal's shell quotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    /// sh, bash, zsh, fish, csh…: one way of quoting that reads the same in all of them.
    Unix,
    PowerShell,
    Cmd,
    /// Not known: only values that need no quotes.
    Other,
}

impl ShellKind {
    pub fn of(file: &str) -> ShellKind {
        match shell_kind(file).as_str() {
            "sh" | "bash" | "zsh" | "fish" | "dash" | "ash" | "ksh" | "mksh" | "csh" | "tcsh" => {
                ShellKind::Unix
            }
            "pwsh" | "powershell" | "pwsh-preview" => ShellKind::PowerShell,
            "cmd" => ShellKind::Cmd,
            _ => ShellKind::Other,
        }
    }

    fn windows(self) -> bool {
        matches!(self, ShellKind::PowerShell | ShellKind::Cmd)
    }
}

/// Nothing in it means anything to a shell, in or out of quotes.
fn needs_no_quotes(v: &str, shell: ShellKind) -> bool {
    !v.is_empty()
        && v.chars().all(|c| {
            c.is_ascii_alphanumeric() || "_./:+-".contains(c) || (c == '\\' && shell.windows())
        })
}

fn quote(name: &str, v: &str, shell: ShellKind) -> Result<String, String> {
    match shell {
        // `\` and `'` go outside the quotes: fish reads them inside, the others don't. So does
        // `!`, which csh reads inside.
        ShellKind::Unix => {
            if v.is_empty() {
                return Ok("''".into());
            }
            let mut out = String::new();
            let mut open = false;
            for c in v.chars() {
                let bare = matches!(c, '\'' | '\\' | '!');
                if bare == open {
                    out.push('\'');
                    open = !open;
                }
                if bare {
                    out.push('\\');
                }
                out.push(c);
            }
            if open {
                out.push('\'');
            }
            Ok(out)
        }
        ShellKind::PowerShell | ShellKind::Cmd => {
            // Refused for both, as either may read a terminal opened before the shell was
            // changed in Settings.
            if let Some(c) = v.chars().find(|c| "\"%&|<>^!$`".contains(*c)) {
                return Err(t!(
                    "{name} has {c} in it, which can't be typed safely into this shell.",
                    name = place(name),
                    c = c
                ));
            }
            if v.ends_with('\\') {
                return Err(t!("{name} can't end in \\ here.", name = place(name)));
            }
            if shell == ShellKind::Cmd {
                return Ok(format!("\"{v}\""));
            }
            // PowerShell takes the curly single quotes for `'` too.
            let mut out = String::from("'");
            for c in v.chars() {
                if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out.push('\'');
            Ok(out)
        }
        ShellKind::Other => Err(t!(
            "{name} needs quotes, and Wraithgrid doesn't know how this shell writes them.",
            name = place(name)
        )),
    }
}

/// Whether a quoted value may stand after `before`: outside quotes, substitutions and
/// here-documents, where its quotes are read as quotes. Says no when it can't tell.
fn quotes_work_after(before: &str) -> bool {
    const UNSURE: [&str; 11] = [
        "`", "$(", "${", "$'", "$[", "<<", "((", "[[", "@'", "@\"", "\u{201c}",
    ];
    if UNSURE.iter().any(|u| before.contains(u)) {
        return false;
    }
    let mut open: Option<char> = None;
    let mut chars = before.chars().peekable();
    while let Some(c) = chars.next() {
        match (open, c) {
            // fish reads `\'` and `\\` inside single quotes, the others don't.
            (Some('\''), '\\') if matches!(chars.peek(), Some('\'' | '\\')) => return false,
            (Some('\''), '\\') => {}
            (_, '\\') => {
                if chars.next().is_none() {
                    return false;
                }
            }
            (None, '\'' | '"') => open = Some(c),
            (Some(q), c) if c == q => open = None,
            _ => {}
        }
    }
    open.is_none() && !before.ends_with(['\'', '"', '$', '^', '\\'])
}

/// What a terminal is sent for a saved command: the text with its values in it, quoted for
/// `shell`, and Enter when it is to run at once. An error says what to change.
pub fn command_input(
    text: &str,
    value: &dyn Fn(&str) -> Option<String>,
    shell: ShellKind,
    run: bool,
) -> Result<String, String> {
    let text = text.replace("\r\n", "\n");
    let parts = parts(text.trim());
    let mut out = String::new();
    // The saved text so far, `x` standing for each value: only the user's own quotes count.
    let mut before = String::new();
    for (i, part) in parts.iter().enumerate() {
        let name = match part {
            Part::Text(t) => {
                if t.contains(|c: char| c.is_control() && c != '\n') {
                    return Err(t!(
                        "It has a tab or a control character, which a terminal would \
                                act on. Edit it first."
                    )
                    .into());
                }
                if !run && t.contains('\n') {
                    return Err(t!(
                        "It has several lines, and a terminal runs each one. Make it one \
                                line, or set it to run at once."
                    )
                    .into());
                }
                out.push_str(t);
                before.push_str(t);
                continue;
            }
            Part::Hole(name) => name,
        };
        let v = value(name).ok_or_else(|| t!("{name} has no value yet.", name = place(name)))?;
        if v.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
            return Err(t!(
                "{name} must be one line without tabs: a terminal acts on them.",
                name = place(name)
            ));
        }
        if needs_no_quotes(&v, shell) {
            out.push_str(&v);
        } else {
            let beside = |p: Option<&Part>| match p {
                Some(Part::Hole(_)) => true,
                Some(Part::Text(t)) => t.starts_with(['\'', '"']),
                None => false,
            };
            if !quotes_work_after(&before)
                || beside(parts.get(i + 1))
                || (i > 0 && matches!(parts[i - 1], Part::Hole(_)))
            {
                return Err(format!(
                    "This value of {{{{{name}}}}} needs quotes of its own. Put the placeholder \
                     outside quotes and $(…), with a space around it."
                ));
            }
            out.push_str(&quote(name, &v, shell)?);
        }
        before.push('x');
    }
    if run {
        out.push('\r');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, kind: SavedKind, text: &str) -> SavedItem {
        SavedItem {
            id: id.into(),
            name: "Name".into(),
            kind,
            text: text.into(),
            project: None,
            send: false,
        }
    }

    fn vals(list: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let list: Vec<(String, String)> = list
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |n| list.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())
    }

    fn typed(text: &str, v: &str, shell: ShellKind) -> Result<String, String> {
        command_input(text, &vals(&[("v", v)]), shell, false)
    }

    #[test]
    fn placeholders_are_named_once_in_order() {
        assert_eq!(
            placeholders(
                "{{ticket no}} on {{branch}}, {{ branch }} {{ .Values.x }} {{#if}} {{}} {{"
            ),
            ["ticket no", "branch"]
        );
        assert_eq!(placeholders("{{{branch}}}"), ["branch"]);
        assert_eq!(placeholders("{{សាខា}}"), ["សាខា"]);
        assert!(placeholders("{{a\nb}} {{json .}} {{1a}}").is_empty());
    }

    #[test]
    fn a_value_with_braces_is_never_filled_again() {
        let get = vals(&[
            ("selection", "{{branch}} and {{file}}"),
            ("branch", "{{file}}"),
            ("file", "F"),
        ]);
        assert_eq!(
            fill_prompt("Look: {{selection}} / {{branch}} / {{file}}", &get),
            "Look: {{branch}} and {{file}} / {{file}} / F"
        );
        // Two values that make a placeholder together stay as they are too.
        assert_eq!(
            fill_prompt(
                "{{a}}{{b}}",
                &vals(&[("a", "{{"), ("b", "branch}}"), ("branch", "no")])
            ),
            "{{branch}}"
        );
        assert_eq!(fill_prompt("{{who}}", &get), "{{who}}");
        assert_eq!(
            command_input("echo {{selection}}", &get, ShellKind::Unix, false).unwrap(),
            "echo '{{branch}} and {{file}}'"
        );
    }

    #[test]
    fn a_saved_message_comes_back_as_it_was() {
        for text in [
            "Use {{branch}} and \\{{file}} but not {{ .Values.x }}",
            "{{{a}}} é {{",
            "plain",
        ] {
            assert!(placeholders(&escape(text)).is_empty(), "{text}");
            assert_eq!(fill_prompt(&escape(text), &|_| Some("no".into())), text);
        }
    }

    #[test]
    fn values_in_a_command_are_quoted_for_the_shell() {
        use ShellKind::*;
        assert_eq!(
            typed("git log {{v}}", "feat/x-1", Unix).unwrap(),
            "git log feat/x-1"
        );
        assert_eq!(
            typed("a {{v}}", "x; rm -rf ~", Unix).unwrap(),
            "a 'x; rm -rf ~'"
        );
        assert_eq!(
            typed("a {{v}}", "it's \\ !", Unix).unwrap(),
            r"a 'it'\''s '\\' '\!"
        );
        assert_eq!(typed("a {{v}} b", "", Unix).unwrap(), "a '' b");
        assert_eq!(typed("a --m={{v}}", "b c", Unix).unwrap(), "a --m='b c'");
        assert_eq!(
            typed("a {{v}}", "it's ‘so’", PowerShell).unwrap(),
            "a 'it''s ‘‘so’’'"
        );
        assert_eq!(typed("a {{v}}", r"C:\x", PowerShell).unwrap(), r"a C:\x");
        assert_eq!(typed("a {{v}}", r"C:\my x", Cmd).unwrap(), "a \"C:\\my x\"");
        for bad in ["a&b", "%PATH%", "\"", "a|b", "$(x)", "`x`", "x y\\"] {
            assert!(typed("a {{v}}", bad, Cmd).is_err(), "{bad}");
            assert!(typed("a {{v}}", bad, PowerShell).is_err(), "{bad}");
        }
        assert!(typed("a {{v}}", "plain", Other).is_ok());
        assert!(typed("a {{v}}", "b c", Other).is_err());
    }

    #[test]
    fn a_value_is_refused_where_its_quotes_would_not_hold() {
        for text in [
            "a \"{{v}}\"",
            "a '{{v}}'",
            "a \"$(echo \"{{v}}\")\"",
            "a `echo {{v}}`",
            "a $(echo {{v}})",
            "a \\{{v}} {{v}}'x'",
            "cat <<E {{v}}",
            "a ${{v}}",
            "a 'x\\' {{v}}",
            "a {{v}}{{v}}",
            "(( {{v}} ))",
        ] {
            for shell in [ShellKind::Unix, ShellKind::PowerShell] {
                assert!(typed(text, "x (y)", shell).is_err(), "{text}");
            }
            // One that needs no quotes is fine anywhere.
            assert!(typed(text, "feat/x", ShellKind::Unix).is_ok(), "{text}");
        }
        assert!(typed("awk '{print $1}' {{v}}", "a b", ShellKind::Unix).is_ok());
        assert!(typed("a \\\" {{v}}", "a b", ShellKind::Unix).is_ok());
    }

    #[test]
    fn nothing_in_a_value_or_an_inserted_command_presses_enter() {
        for v in ["a\nb", "a\rb", "a\tb", "\x03", "\x1b[201~", "a\u{85}b"] {
            assert!(typed("a {{v}}", v, ShellKind::Unix).is_err(), "{v:?}");
        }
        let run = |text: &str, run| command_input(text, &|_| None, ShellKind::Unix, run);
        assert_eq!(run(" ls\n", false).unwrap(), "ls");
        assert_eq!(run("ls", true).unwrap(), "ls\r");
        assert!(run("cd x\nls", false).is_err());
        assert_eq!(run("cd x\r\nls", true).unwrap(), "cd x\nls\r");
        assert!(run("a\rb", true).is_err());
        assert!(run("a\tb", true).is_err());
        assert!(run("a {{b}}", true).is_err(), "no value");
    }

    /// The shells on this computer read the quoted value back as it was.
    #[cfg(unix)]
    #[test]
    fn real_shells_read_the_value_back() {
        let nasty = "a'b\\'c\\\\ \"$(echo no)\" `id` !x $HOME ;&|<>*?~#(){}[] {{v}} é ' \\";
        let line = command_input(
            "printf %s {{v}}",
            &vals(&[("v", nasty)]),
            ShellKind::Unix,
            false,
        )
        .unwrap();
        let mut tried = 0;
        for shell in ["sh", "bash", "zsh", "dash", "fish", "tcsh"] {
            let Ok(out) = wraithgrid_process::background(shell)
                .args(["-c", &line])
                .output()
            else {
                continue;
            };
            assert_eq!(String::from_utf8_lossy(&out.stdout), nasty, "{shell}");
            tried += 1;
        }
        assert!(tried > 0);
    }

    #[test]
    fn a_broken_item_drops_alone() {
        let good = json!({ "id": "s-1", "name": " Review ", "kind": "prompt", "text": "x" });
        let list = parse_saved(&json!([
            good,
            { "id": "s-1", "name": "Twice", "kind": "prompt", "text": "x" },
            { "id": "s-2", "name": "", "kind": "prompt", "text": "x" },
            { "id": "s-3", "name": "a", "kind": "macro", "text": "x" },
            { "id": "s-4", "name": "a", "kind": "command", "text": "x", "project": 5 },
            { "id": "s-5", "name": "a", "kind": "command", "text": "y".repeat(2001) },
            { "id": "s-6", "name": "a", "kind": "command", "text": "ls", "project": "w-1", "send": true },
        ]))
        .unwrap();
        let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["s-1", "s-6"]);
        assert_eq!(list[0].name, "Review");
        assert!(!list[0].send && list[0].is_for("w-9"));
        assert!(list[1].send && list[1].is_for("w-1") && !list[1].is_for("w-9"));
        assert_eq!(
            parse_saved(&serde_json::to_value(&list).unwrap()),
            Some(list)
        );
        assert_eq!(parse_saved(&json!({})), None);
    }

    #[test]
    fn an_import_adds_and_replaces_and_drops_nothing() {
        let here = vec![
            item("a", SavedKind::Prompt, "old"),
            item("b", SavedKind::Prompt, "mine"),
        ];
        let next = merge(
            here,
            vec![
                item("a", SavedKind::Prompt, "new"),
                item("c", SavedKind::Command, "ls"),
            ],
        )
        .unwrap();
        let got: Vec<(&str, &str)> = next.iter().map(|i| (&*i.id, &*i.text)).collect();
        assert_eq!(got, [("a", "new"), ("b", "mine"), ("c", "ls")]);
        let full: Vec<SavedItem> = (0..SAVED_MAX)
            .map(|i| item(&format!("f{i}"), SavedKind::Prompt, "x"))
            .collect();
        assert!(merge(full.clone(), full.clone()).is_ok());
        assert!(merge(full, vec![item("a", SavedKind::Prompt, "x")]).is_err());
    }
}
