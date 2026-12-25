//! Computer use (#289): what an agent may ask of a desktop app the user allowed for its chat,
//! checked and typed here. Which app, whether it is one that is never allowed, and the doing
//! are the `computer` crate's.

use serde_json::{json, Value};

use super::{CliCall, Tool, ToolSet};

pub const SET: ToolSet = ToolSet {
    id: "computer",
    tools: TOOLS,
    parse_cli,
    cli_help: CLI_HELP,
};

/// Text goes in key by key where a field takes it no other way: this stays within a call's time.
const TEXT_MAX: usize = 2_000;
const NAME_MAX: usize = 200;
const STEPS_MAX: u32 = 20;

const CLI_HELP: &str = "Usage: wraithgrid computer <action>

Uses a desktop app the user allowed for this chat (experimental, Linux on X11). Works inside a
Wraithgrid chat, when the user turned Computer use on in Settings. Windows are named by the ids
`apps` prints (w1), elements by the refs `read` prints (e12), other places by the pixels of the
window's last screenshot (120,45).

  apps                        the open apps, and the windows of the allowed ones
  allow APP                   asks the user to allow an app for this chat
  read WINDOW [--from N]      the window as a list of its elements, from line N
  screenshot WINDOW [FILE]    a picture of the window, as PNG
  click REF                   clicks an element
  click WINDOW X,Y            clicks a place in the window
  type REF TEXT…              types into a field, after what is in it
  fill REF TEXT…              the same, replacing what is in it
  press WINDOW KEY            a key: Enter, Tab, Escape, ArrowDown, a, Control+s…
  scroll WINDOW X,Y WHERE     up, down, left or right, with the pointer at that place
  drag WINDOW X,Y X,Y         from one place to another

Exit status: 0 done, 1 refused or failed, 2 wrong usage.";

const WINDOW: &str = "A window's id from computer_apps, like w1";
const PLACE: &str = "x,y in pixels of the window's last screenshot, like 120,45";

const TOOLS: &[Tool] = &[
    Tool {
        name: "apps",
        description: "List the desktop apps with open windows: which ones this chat may use \
            (with their windows), which the user can allow, and which are never allowed.",
        schema: || object(json!({}), &[]),
        read_only: true,
    },
    Tool {
        name: "allow",
        description: "Ask the user to let this chat see and control one app, by its name from \
            computer_apps. They answer in the window; access ends with the chat.",
        schema: || object(json!({ "app": { "type": "string" } }), &["app"]),
        read_only: false,
    },
    Tool {
        name: "read",
        description: "Read a window of an allowed app as a list of its elements, with a ref like \
            e12 for each you can use. Password fields are never read. Read again after it changed.",
        schema: || {
            object(
                json!({ "window": { "type": "string", "description": WINDOW },
                    "from": { "type": "integer", "minimum": 1, "description": "First line to show, for a long window" } }),
                &["window"],
            )
        },
        read_only: true,
    },
    Tool {
        name: "screenshot",
        description: "A picture of one window of an allowed app. Password fields are blank in it.",
        schema: || {
            object(
                json!({ "window": { "type": "string", "description": WINDOW } }),
                &["window"],
            )
        },
        read_only: true,
    },
    Tool {
        name: "click",
        description: "Click an element by its ref (preferred), or a place in a window.",
        schema: || {
            object(
                json!({ "ref": { "type": "string", "description": "e12" },
                    "window": { "type": "string", "description": WINDOW },
                    "at": { "type": "string", "description": PLACE },
                    "button": { "type": "string", "enum": ["left", "middle", "right"] },
                    "double": { "type": "boolean" } }),
                &[],
            )
        },
        read_only: false,
    },
    Tool {
        name: "type",
        description: "Type text into a field by its ref, after what is in it; with replace, \
            instead of what is in it.",
        schema: || {
            object(
                json!({ "ref": { "type": "string", "description": "e12" }, "text": { "type": "string" },
                    "replace": { "type": "boolean" } }),
                &["ref", "text"],
            )
        },
        read_only: false,
    },
    Tool {
        name: "press",
        description: "Press a key in the window's focused element: Enter, Tab, Escape, \
            ArrowDown, a letter, or with modifiers (Control+s, Shift+Tab). Shortcuts of the \
            desktop itself are refused.",
        schema: || {
            object(
                json!({ "window": { "type": "string", "description": WINDOW }, "key": { "type": "string" } }),
                &["window", "key"],
            )
        },
        read_only: false,
    },
    Tool {
        name: "scroll",
        description: "Turn the mouse wheel over a place in a window.",
        schema: || {
            object(
                json!({ "window": { "type": "string", "description": WINDOW },
                    "at": { "type": "string", "description": PLACE },
                    "to": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "steps": { "type": "integer", "minimum": 1, "maximum": STEPS_MAX } }),
                &["window", "at", "to"],
            )
        },
        read_only: false,
    },
    Tool {
        name: "drag",
        description: "Drag with the left button from one place in a window to another.",
        schema: || {
            object(
                json!({ "window": { "type": "string", "description": WINDOW },
                    "from": { "type": "string", "description": PLACE },
                    "to": { "type": "string", "description": PLACE } }),
                &["window", "from", "to"],
            )
        },
        read_only: false,
    },
];

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// A place in a window, in pixels of its last screenshot.
pub type At = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Element(u64),
    Place(u32, At),
}

/// A checked request. Windows and elements are numbers the `computer` crate gave out.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Apps,
    Allow(String),
    Read {
        window: u32,
        from: usize,
    },
    Screenshot(u32),
    Click {
        on: Target,
        button: Button,
        double: bool,
    },
    Type {
        into: u64,
        text: String,
        replace: bool,
    },
    Press {
        window: u32,
        key: Key,
    },
    Scroll {
        window: u32,
        at: At,
        to: Wheel,
        steps: u32,
    },
    Drag {
        window: u32,
        from: At,
        to: At,
    },
}

impl Action {
    /// Moves the pointer, types, or otherwise changes something in the app.
    pub fn is_input(&self) -> bool {
        !matches!(
            self,
            Action::Apps | Action::Allow(_) | Action::Read { .. } | Action::Screenshot(_)
        )
    }
}

/// A key with its modifiers, as an X keysym.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key {
    pub sym: u32,
    /// As it is written back: `Control+s`.
    pub label: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

const KEYS: &[(&str, u32)] = &[
    ("Enter", 0xff0d),
    ("Tab", 0xff09),
    ("Escape", 0xff1b),
    ("Backspace", 0xff08),
    ("Delete", 0xffff),
    ("Insert", 0xff63),
    ("Home", 0xff50),
    ("End", 0xff57),
    ("PageUp", 0xff55),
    ("PageDown", 0xff56),
    ("ArrowLeft", 0xff51),
    ("ArrowUp", 0xff52),
    ("ArrowRight", 0xff53),
    ("ArrowDown", 0xff54),
    ("Space", 0x20),
];

/// The keysym of a character (X11's own for Latin-1, the Unicode range for the rest).
pub fn keysym(c: char) -> Option<u32> {
    match c {
        '\n' | '\r' => Some(0xff0d),
        '\t' => Some(0xff09),
        ' '..='~' | '\u{a0}'..='\u{ff}' => Some(c as u32),
        c if c.is_control() => None,
        c => Some(0x0100_0000 | c as u32),
    }
}

/// The key as written. The desktop's own combinations are refused: they reach whatever the user
/// bound them to, not the app.
fn key(text: &str) -> Result<Key, String> {
    let mut k = Key::default();
    let mut rest = text.trim();
    while let Some((m, r)) = rest
        .split_once('+')
        .filter(|(m, r)| !m.is_empty() && !r.is_empty())
    {
        match m.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => k.ctrl = true,
            "shift" => k.shift = true,
            "alt" | "option" => k.alt = true,
            "meta" | "super" | "win" | "cmd" | "command" => {
                return Err("Shortcuts with the Meta key belong to the desktop: refused.".into())
            }
            _ => return Err(format!("Unknown modifier: {}", cut(m, 40))),
        }
        rest = r;
    }
    let low = rest.to_ascii_lowercase();
    let named = match low.as_str() {
        "esc" => "escape",
        "return" => "enter",
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        l => l,
    };
    let f = low
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=12).contains(n));
    let one = rest.chars().next().filter(|_| rest.chars().count() == 1);
    let name = if let Some((n, s)) = KEYS.iter().find(|(n, _)| n.eq_ignore_ascii_case(named)) {
        k.sym = *s;
        n.to_string()
    } else if let Some(n) = f {
        k.sym = 0xffbe + n - 1;
        format!("F{n}")
    } else if let Some((c, s)) = one.and_then(|c| Some((c, keysym(c)?))) {
        k.sym = s;
        c.to_string()
    } else {
        return Err(format!("Unknown key: {}", cut(rest, 40)));
    };
    if k.ctrl && k.alt {
        return Err("Shortcuts with Control+Alt belong to the desktop: refused.".into());
    }
    if k.alt && (name == "Tab" || name == "Escape" || name == "Space" || f.is_some()) {
        return Err(format!("Alt+{name} belongs to the desktop: refused."));
    }
    for (on, m) in [(k.ctrl, "Control+"), (k.alt, "Alt+"), (k.shift, "Shift+")] {
        if on {
            k.label.push_str(m);
        }
    }
    k.label.push_str(&name);
    Ok(k)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `e12` or `w3`, also as an agent may copy it: `[e12]`.
fn number(text: &str, letter: char) -> Option<u64> {
    let r = text.trim().trim_start_matches('[').trim_end_matches(']');
    let digits = r.strip_prefix(letter)?;
    ((1..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())?
}

fn place(text: &str) -> Option<At> {
    let (x, y) = text
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split_once(',')?;
    let n = |s: &str| {
        s.trim()
            .parse::<i32>()
            .ok()
            .filter(|n| (0..=32_767).contains(n))
    };
    Some((n(x)?, n(y)?))
}

/// The action `tool` with `args` asks for, or what is wrong with it.
pub fn parse(tool: &str, args: &Value) -> Result<Action, String> {
    let text = |k: &str| -> Result<Option<String>, String> {
        match args.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(v @ Value::Number(_)) => Ok(Some(v.to_string())),
            Some(_) => Err(format!("{k} must be text.")),
        }
    };
    let need = |k: &str| text(k)?.ok_or_else(|| format!("{tool} needs {k}."));
    let flag = |k: &str| match args.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{k} is true or false.")),
    };
    let whole = |k: &str, or: u64| match args.get(k) {
        None | Some(Value::Null) => Ok(or),
        Some(v) => v
            .as_f64()
            .filter(|n| *n >= 1.0 && n.fract() == 0.0 && *n < 1e9)
            .map(|n| n as u64)
            .ok_or_else(|| format!("{k} is a whole number, from 1.")),
    };
    let window = || {
        let w = need("window")?;
        number(&w, 'w').map(|n| n as u32).ok_or_else(|| {
            format!(
                "window is one that apps printed, like w1, not {:?}.",
                cut(&w, 40)
            )
        })
    };
    let element = |r: &str| {
        number(r, 'e').ok_or_else(|| {
            format!(
                "ref is one that read printed, like e12, not {:?}.",
                cut(r, 40)
            )
        })
    };
    let at = |k: &str| {
        let t = need(k)?;
        place(&t).ok_or_else(|| {
            format!(
                "{k} is a place in the window, like 120,45, not {:?}.",
                cut(&t, 40)
            )
        })
    };
    Ok(match tool {
        "apps" => Action::Apps,
        "allow" => {
            let app = need("app")?.trim().to_string();
            if app.is_empty() || app.chars().count() > NAME_MAX {
                return Err("app is a name that apps printed.".into());
            }
            Action::Allow(app)
        }
        "read" => Action::Read {
            window: window()?,
            from: whole("from", 1)? as usize,
        },
        "screenshot" => Action::Screenshot(window()?),
        "click" => Action::Click {
            on: match text("ref")? {
                Some(r) => Target::Element(element(&r)?),
                None if args.get("window").is_none() => {
                    return Err("click needs a ref, or a window and at.".into())
                }
                None => Target::Place(window()?, at("at")?),
            },
            button: match text("button")?.as_deref() {
                None | Some("left") => Button::Left,
                Some("middle") => Button::Middle,
                Some("right") => Button::Right,
                Some(_) => return Err("button is left, middle or right.".into()),
            },
            double: flag("double")?,
        },
        "type" => {
            let t = need("text")?;
            if t.chars().count() > TEXT_MAX {
                return Err(format!(
                    "text is longer than {TEXT_MAX} characters: type it in parts."
                ));
            }
            if t.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\t')) {
                return Err("text has control characters: use press for keys.".into());
            }
            Action::Type {
                into: element(&need("ref")?)?,
                text: t,
                replace: flag("replace")?,
            }
        }
        "press" => Action::Press {
            window: window()?,
            key: key(&need("key")?)?,
        },
        "scroll" => Action::Scroll {
            window: window()?,
            at: at("at")?,
            to: match need("to")?.as_str() {
                "up" => Wheel::Up,
                "down" => Wheel::Down,
                "left" => Wheel::Left,
                "right" => Wheel::Right,
                _ => return Err("to is up, down, left or right.".into()),
            },
            steps: whole("steps", 3)?.min(STEPS_MAX as u64) as u32,
        },
        "drag" => Action::Drag {
            window: window()?,
            from: at("from")?,
            to: at("to")?,
        },
        other => return Err(format!("Computer use has no action {:?}.", cut(other, 40))),
    })
}

/// `wraithgrid computer <action> …` as the same call, checked already here.
fn parse_cli(words: &[String]) -> Result<CliCall, String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut out = None;
    let (tool, args) = match words.as_slice() {
        ["apps"] => ("apps", json!({})),
        ["allow", app @ ..] if !app.is_empty() => ("allow", json!({ "app": app.join(" ") })),
        ["read", w] => ("read", json!({ "window": w })),
        ["read", w, "--from", n] => (
            "read",
            json!({ "window": w, "from": n.parse::<u64>().map_err(|_| "--from must be a number")? }),
        ),
        ["screenshot", w] => ("screenshot", json!({ "window": w })),
        ["screenshot", w, file] => {
            out = Some(file.to_string());
            ("screenshot", json!({ "window": w }))
        }
        ["click", r] => ("click", json!({ "ref": r })),
        ["click", w, at] => ("click", json!({ "window": w, "at": at })),
        ["type", r, text @ ..] if !text.is_empty() => {
            ("type", json!({ "ref": r, "text": text.join(" ") }))
        }
        ["fill", r, text @ ..] => (
            "type",
            json!({ "ref": r, "text": text.join(" "), "replace": true }),
        ),
        ["press", w, k] => ("press", json!({ "window": w, "key": k })),
        ["scroll", w, at, to] => ("scroll", json!({ "window": w, "at": at, "to": to })),
        ["drag", w, from, to] => ("drag", json!({ "window": w, "from": from, "to": to })),
        [known, ..] if TOOLS.iter().any(|t| t.name == *known) || *known == "fill" => {
            return Err(format!("{known} has other arguments"))
        }
        _ => {
            return Err(format!(
                "Unknown action \"{}\"",
                words.first().copied().unwrap_or_default()
            ))
        }
    };
    parse(tool, &args).map_err(|e| e.trim_end_matches('.').to_string())?;
    Ok(CliCall {
        tool: tool.into(),
        args,
        out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(words: &[&str]) -> Result<CliCall, String> {
        parse_cli(&words.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn actions_are_checked_before_anything_is_done() {
        let p = |t: &str, a: Value| parse(t, &a);
        assert_eq!(
            p("click", json!({ "ref": "[e12]" })),
            Ok(Action::Click {
                on: Target::Element(12),
                button: Button::Left,
                double: false
            })
        );
        assert_eq!(
            p(
                "click",
                json!({ "window": "w2", "at": "10, 20", "button": "right" })
            ),
            Ok(Action::Click {
                on: Target::Place(2, (10, 20)),
                button: Button::Right,
                double: false
            })
        );
        for bad in [
            json!({}),
            json!({ "window": "w1" }),
            json!({ "ref": "12" }),
            json!({ "window": "0x40", "at": "1,2" }),
            json!({ "window": "w1", "at": "-5,2" }),
            json!({ "window": "w1", "at": "5" }),
            json!({ "ref": "e1", "button": "side" }),
            json!({ "ref": "e1", "double": "yes" }),
        ] {
            assert!(p("click", bad.clone()).is_err(), "{bad}");
        }
        assert!(p("type", json!({ "ref": "e1", "text": "x".repeat(2_001) })).is_err());
        assert!(p("type", json!({ "ref": "e1", "text": "a\u{1b}[2J" })).is_err());
        assert!(p("type", json!({ "ref": "e1", "text": "a\nb" })).is_ok());
        assert!(p("allow", json!({ "app": "  " })).is_err());
        assert!(p("read", json!({ "window": "w1", "from": 0 })).is_err());
        assert!(p("run", json!({ "command": "ls" })).is_err());
        assert!(matches!(
            p(
                "scroll",
                json!({ "window": "w1", "at": "1,1", "to": "down", "steps": 900 })
            ),
            Ok(Action::Scroll { steps: 20, .. })
        ));
    }

    #[test]
    fn the_desktops_own_shortcuts_are_refused() {
        let label = |t: &str| key(t).map(|k| (k.label, k.sym));
        assert_eq!(
            label("ctrl+Shift+k").unwrap(),
            ("Control+Shift+k".into(), 0x6b)
        );
        assert_eq!(label("return").unwrap(), ("Enter".into(), 0xff0d));
        assert_eq!(label("f5").unwrap().1, 0xffc2);
        assert_eq!(label("+").unwrap().0, "+");
        assert_eq!(label("ភ").unwrap().1, 0x0100_1797);
        for bad in [
            "Super+l",
            "Meta+Enter",
            "Control+Alt+t",
            "ctrl+alt+Escape",
            "Alt+F2",
            "Alt+Tab",
            "Alt+Space",
            "hello",
            "",
        ] {
            assert!(key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_command_line_says_the_same_things() {
        assert_eq!(
            cli(&["fill", "e2", "two", "words"]).unwrap().args,
            json!({ "ref": "e2", "text": "two words", "replace": true })
        );
        assert_eq!(
            cli(&["allow", "Text", "Editor"]).unwrap().args,
            json!({ "app": "Text Editor" })
        );
        assert_eq!(
            cli(&["screenshot", "w1", "a.png"]).unwrap().out.as_deref(),
            Some("a.png")
        );
        assert_eq!(cli(&["drag", "w1", "1,2", "3,4"]).unwrap().tool, "drag");
        for bad in [
            &["click"][..],
            &["press", "w1"],
            &["press", "w1", "Alt+F2"],
            &["nope"],
            &["type", "e1"],
            &["scroll", "w1", "1,1", "sideways"],
            &[],
        ] {
            assert!(cli(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn looking_is_not_input() {
        assert!(!Action::Apps.is_input() && !Action::Screenshot(1).is_input());
        assert!(parse(
            "drag",
            &json!({ "window": "w1", "from": "1,1", "to": "2,2" })
        )
        .unwrap()
        .is_input());
    }
}
