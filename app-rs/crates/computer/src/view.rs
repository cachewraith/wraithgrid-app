//! A window's elements as the agent reads them (#289), and which of them are password fields:
//! never read, blacked out in pictures.

use crate::place::Rect;

/// One element, in reading order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// The system's own name for it; the agent gets a number (`e12`).
    pub id: String,
    pub depth: usize,
    /// In words: "button", "text".
    pub role: String,
    pub name: String,
    /// What it holds; never set for a password field.
    pub text: Option<String>,
    /// "checked", "focused", "disabled"…
    pub states: Vec<&'static str>,
    pub password: bool,
    /// A password field with something in it that isn't hidden: it could be copied.
    pub shown: bool,
    pub editable: bool,
    /// Has an action of its own, or takes the keyboard.
    pub usable: bool,
    /// In the window's pixels; None when the app doesn't say, or says it wrong.
    pub at: Option<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Not all of it could be read: a picture could show a password field nobody knows of.
    pub cut: bool,
    /// The app's coordinates fit the window's.
    pub placed: bool,
}

/// The role of a password field in AT-SPI.
pub const ROLE_PASSWORD: u32 = 40;

const SECRET_WORDS: &[&str] = &[
    "password",
    "passwort",
    "passphrase",
    "passcode",
    "mot de passe",
    "contraseña",
    "senha",
    "wachtwoord",
    "пароль",
    "密码",
    "密碼",
    "パスワード",
    "암호",
    "비밀번호",
    "ពាក្យសម្ងាត់",
    "លេខសម្ងាត់",
    "mật khẩu",
    "รหัสผ่าน",
];

/// A field whose name (its label or hint) says it takes a password, whatever its role: some
/// show it as plain text.
pub fn names_a_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    SECRET_WORDS.iter().any(|w| n.contains(w))
        || n.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "pin" | "pwd" | "cvv" | "cvc" | "otp"))
}

/// Dots or stars where the text should be: a hidden field that doesn't call itself one.
pub fn is_masked(text: &str) -> bool {
    let mut c = text.chars();
    let first = c.next();
    first.is_some_and(|f| matches!(f, '•' | '●' | '*' | '⬤' | '∙' | '·') && c.all(|x| x == f))
}

impl Tree {
    pub fn shows_a_password(&self) -> bool {
        self.nodes.iter().any(|n| n.shown)
    }

    /// The places a picture must not show, a little larger than the fields: a frame may be
    /// drawn between looking and taking it. Err when one has no place, or some may be missing.
    pub fn hidden(&self) -> Result<Vec<Rect>, String> {
        const NO: &str = "No picture: ";
        if self.cut {
            return Err(format!(
                "{NO}the window has more elements than can be looked through for password fields. \
                 Read it instead."
            ));
        }
        if !self.placed {
            return Err(format!(
                "{NO}the app doesn't say where its elements are, so password fields could not be \
                 hidden. Read it instead."
            ));
        }
        self.nodes
            .iter()
            .filter(|n| n.password)
            .map(|n| {
                n.at.filter(|r| !r.is_empty())
                    .map(|r| r.grown(4))
                    .ok_or_else(|| {
                        format!(
                            "{NO}it has a password field and the app doesn't say where. Read it \
                             instead."
                        )
                    })
            })
            .collect()
    }
}

/// Paints the places black.
pub fn black_out(shot: &mut crate::Shot, places: &[Rect]) {
    let (w, h) = (shot.w as i32, shot.h as i32);
    for r in places.iter().filter_map(|r| r.within(w, h)) {
        for y in r.y..r.y + r.h {
            let from = (y * w + r.x) as usize * 3;
            shot.rgb[from..from + r.w as usize * 3].fill(0);
        }
    }
}

const TEXT_MAX: usize = 1_000;
const NAME_MAX: usize = 200;

fn quoted(s: &str, max: usize) -> String {
    let one: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    let more = if s.chars().count() > max { "…" } else { "" };
    format!("\"{}{more}\"", one.replace('"', "'"))
}

/// The element as one line; `number` is its ref.
pub fn line(n: &Node, number: Option<u64>) -> String {
    let mut out = "  ".repeat(n.depth.min(12));
    out.push_str(if n.password {
        "password field"
    } else {
        &n.role
    });
    if !n.name.is_empty() {
        out.push(' ');
        out.push_str(&quoted(&n.name, NAME_MAX));
    }
    if n.password {
        out.push_str(" (never read)");
    } else if let Some(t) = n.text.as_deref().filter(|t| *t != n.name) {
        out.push_str(": ");
        out.push_str(&quoted(t, TEXT_MAX));
    }
    if let Some(e) = number {
        out.push_str(&format!(" [e{e}]"));
    }
    if !n.states.is_empty() {
        out.push_str(&format!(" ({})", n.states.join(", ")));
    }
    out
}

/// What the lists and the agent call it: `“Save”`, or its role.
pub fn called(n: &Node) -> String {
    let name: String = n
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    if name.trim().is_empty() {
        format!(
            "a {}",
            if n.password {
                "password field"
            } else {
                &n.role
            }
        )
    } else {
        format!("“{}”", name.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shot;

    fn node(role: &str, name: &str) -> Node {
        Node {
            role: role.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_password_field_is_named_and_never_read() {
        let n = Node {
            password: true,
            text: Some("hunter2".into()),
            ..node("text", "Password")
        };
        assert_eq!(
            line(&n, Some(3)),
            "password field \"Password\" (never read) [e3]"
        );
        let n = Node {
            text: Some("a \"b\"\nc".into()),
            depth: 1,
            states: vec!["focused"],
            ..node("text", "Name")
        };
        assert_eq!(
            line(&n, Some(4)),
            "  text \"Name\": \"a 'b' c\" [e4] (focused)"
        );
    }

    #[test]
    fn fields_that_only_look_like_text_are_known_too() {
        for name in [
            "Password",
            "New password:",
            "Wi-Fi Passphrase",
            "PIN",
            "លេខសម្ងាត់ថ្មី",
        ] {
            assert!(names_a_secret(name), "{name}");
        }
        for name in ["Name", "Shopping list", "Pinned notes", "Option"] {
            assert!(!names_a_secret(name), "{name}");
        }
        assert!(is_masked("•••••") && is_masked("*"));
        assert!(!is_masked("") && !is_masked("**bold**") && !is_masked("a"));
    }

    #[test]
    fn a_picture_needs_every_password_fields_place() {
        let field = Node {
            password: true,
            at: Some(Rect::new(10, 10, 20, 8)),
            ..node("text", "")
        };
        let mut t = Tree {
            nodes: vec![node("button", "Save"), field.clone()],
            cut: false,
            placed: true,
        };
        assert_eq!(t.hidden().unwrap(), [Rect::new(6, 6, 28, 16)]);
        t.nodes[1].at = None;
        assert!(t.hidden().is_err());
        t.nodes.pop();
        assert_eq!(t.hidden().unwrap(), []);
        t.placed = false;
        assert!(t.hidden().is_err());
        t.placed = true;
        t.cut = true;
        assert!(t.hidden().is_err());
    }

    #[test]
    fn black_means_black_also_at_the_edge() {
        let mut s = Shot {
            w: 4,
            h: 3,
            rgb: vec![9; 36],
        };
        black_out(&mut s, &[Rect::new(2, -1, 9, 2)]);
        let row = |y: usize| &s.rgb[y * 12..y * 12 + 12];
        assert_eq!(row(0), [9, 9, 9, 9, 9, 9, 0, 0, 0, 0, 0, 0]);
        assert_eq!(row(1), [9; 12]);
    }
}
