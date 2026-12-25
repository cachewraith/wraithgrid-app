//! Rules every screen keeps, checked on the source itself: what can be clicked says so with
//! the pointer (#291).

use std::path::{Path, PathBuf};

/// The source with strings, chars and comments blanked, byte for byte in place.
fn code(t: &str) -> Vec<u8> {
    let b = t.as_bytes();
    let mut out = b.to_vec();
    let mut i = 0;
    while i < b.len() {
        let end = if b[i..].starts_with(b"//") {
            t[i..].find('\n').map_or(b.len(), |n| i + n)
        } else if b[i] == b'r'
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
            && b[i + 1..]
                .iter()
                .find(|c| **c != b'#')
                .is_some_and(|c| *c == b'"')
        {
            let hashes = b[i + 1..].iter().take_while(|c| **c == b'#').count();
            let close = format!("\"{}", "#".repeat(hashes));
            let from = i + 2 + hashes;
            t[from..]
                .find(&close)
                .map_or(b.len(), |n| from + n + close.len())
        } else if b[i] == b'"' {
            let mut j = i + 1;
            while j < b.len() && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            j + 1
        } else if b[i] == b'\'' && b.get(i + 1) == Some(&b'\\') {
            t[i + 3..].find('\'').map_or(b.len(), |n| i + 4 + n)
        } else if b[i] == b'\'' && b.get(i + 2) == Some(&b'\'') {
            i + 3
        } else {
            i += 1;
            continue;
        };
        let end = end.min(b.len());
        for c in &mut out[i..end] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
        i = end;
    }
    out
}

/// The end of the bracket opened at `i` (one past it).
fn closed(m: &[u8], i: usize) -> usize {
    let mut depth = 0;
    for (k, c) in m.iter().enumerate().skip(i) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return k + 1;
                }
            }
            _ => {}
        }
    }
    m.len()
}

/// The end of the method chain that goes on at `i`, and the names it calls.
fn chain(m: &[u8], mut i: usize) -> Vec<String> {
    let mut calls = vec![];
    let skip = |mut k: usize| {
        while m.get(k).is_some_and(u8::is_ascii_whitespace) {
            k += 1;
        }
        k
    };
    loop {
        let k = skip(i);
        if m.get(k) != Some(&b'.') {
            return calls;
        }
        let from = k + 1;
        let mut to = from;
        while m
            .get(to)
            .is_some_and(|c| c.is_ascii_alphanumeric() || b"_:<>".contains(c))
        {
            to += 1;
        }
        let name = String::from_utf8_lossy(&m[from..to]).into_owned();
        i = if m.get(to) == Some(&b'(') {
            let end = closed(m, to);
            // What `.when(…)` and `.map(…)` add counts as the element's own.
            if matches!(name.as_str(), "when" | "map" | "when_some" | "when_else") {
                calls.extend(on_same(&m[to..end]));
            }
            end
        } else {
            to
        };
        calls.push(name);
    }
}

/// What the closure in `m` (`(ok, |d| d.on_click(f))`) calls on the element it is given: up to
/// two chains deep, so a child's own clicks don't count.
fn on_same(m: &[u8]) -> Vec<String> {
    let Some(args) = m.iter().position(|c| *c == b'|') else {
        return vec![];
    };
    let mut calls = vec![];
    let mut depth = 0;
    for k in args..m.len() {
        match m[k] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'd' if depth <= 0
                && !m[k - 1].is_ascii_alphanumeric()
                && m[k - 1] != b'_'
                && !m
                    .get(k + 1)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') =>
            {
                calls.extend(chain(m, k + 1));
            }
            _ => {}
        }
    }
    calls
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Elements that take clicks in `t` and don't set a cursor, by line.
fn without_pointer(t: &str) -> Vec<usize> {
    let m = code(t);
    let text = String::from_utf8_lossy(&m).into_owned();
    let mut bad = vec![];
    // The app's `Switch` points by itself; the kit's `Checkbox` doesn't.
    for (head, always) in [("div()", false), ("Checkbox::new(", true)] {
        for (at, _) in text.match_indices(head) {
            let open = at + head.find('(').unwrap();
            let calls = chain(&m, closed(&m, open));
            let clicks = always || calls.iter().any(|c| c == "on_click");
            if clicks && !calls.iter().any(|c| c.starts_with("cursor")) {
                bad.push(text[..at].matches('\n').count() + 1);
            }
        }
    }
    bad
}

#[test]
fn the_scan_sees_a_missing_pointer() {
    assert_eq!(
        without_pointer("div()\n.id(\"a)\")\n.on_click(|_| {})"),
        [1]
    );
    assert!(without_pointer("div().cursor_pointer().on_click(f)").is_empty());
    assert!(without_pointer("div().child(div().cursor_pointer().on_click(f))").is_empty());
    assert_eq!(
        without_pointer("div().cursor_pointer().child(div().on_click(f))"),
        [1]
    );
    assert_eq!(without_pointer("Checkbox::new(\"x\").checked(on)"), [1]);
    assert_eq!(without_pointer("div().when(ok, |d| d.on_click(f))"), [1]);
    assert_eq!(
        without_pointer("div().when(ok, |d| {\nlet f = g(1);\nd.on_click(f)\n})"),
        [1]
    );
    assert!(
        without_pointer("div().when(ok, |d| d.child(b().when(i, |d| d.on_click(f))))").is_empty()
    );
}

/// "Make sure there is a pointer cursor everywhere a click does something."
#[test]
fn what_can_be_clicked_has_the_pointer() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    sources(&src, &mut files);
    let mut bad = vec![];
    for f in files {
        // The Mac's window dots keep the arrow, as every Mac window's do.
        if f.ends_with("ui_rules.rs") || f.ends_with("shell/mac_lights.rs") {
            continue;
        }
        let t = std::fs::read_to_string(&f).unwrap();
        for line in without_pointer(&t) {
            bad.push(format!(
                "{}:{line}",
                f.strip_prefix(&src).unwrap().display()
            ));
        }
    }
    assert!(bad.is_empty(), "no pointer cursor:\n{}", bad.join("\n"));
}
