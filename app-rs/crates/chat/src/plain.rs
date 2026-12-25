//! An answer's Markdown as plain text: Find in chat and the search over all chats (#278) look in
//! what the reader sees, and must agree on it.

/// Markdown as it reads, about what the view renders: fences, heading and list marks, emphasis,
/// link targets and table rules left out. Counts an answer's matches before it is drawn.
pub fn plain_markdown(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut fence: Option<&str> = None;
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            } else {
                out.push_str(line);
                out.push('\n');
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            continue;
        }
        if t.starts_with('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            continue;
        }
        let mut l = t;
        loop {
            let before = l;
            if let Some(r) = l.strip_prefix('>') {
                l = r.trim_start();
            }
            let hashes = l.len() - l.trim_start_matches('#').len();
            if (1..=6).contains(&hashes) && l[hashes..].starts_with(' ') {
                l = l[hashes..].trim_start();
            }
            for m in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
                if let Some(r) = l.strip_prefix(m) {
                    l = r;
                }
            }
            let digits = l.len() - l.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if digits > 0 && (l[digits..].starts_with(". ") || l[digits..].starts_with(") ")) {
                l = l[digits + 2..].trim_start();
            }
            if l == before {
                break;
            }
        }
        out.push_str(&inline_plain(l));
        out.push('\n');
    }
    out
}

/// One line's inline markdown as it reads: `[text](url)` is its text; code ticks, `**`, `__`,
/// `~~` and table bars go.
fn inline_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("![").or_else(|| rest.strip_prefix('[')) {
            if let Some(close) = r.find("](") {
                if let Some(end) = r[close + 2..].find(')') {
                    out.push_str(&inline_plain(&r[..close]));
                    rest = &r[close + 2 + end + 1..];
                    continue;
                }
            }
        }
        let skip = ["**", "__", "~~", "`"]
            .iter()
            .find(|m| rest.starts_with(**m))
            .map(|m| m.len());
        if let Some(n) = skip {
            rest = &rest[n..];
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(if c == '|' { ' ' } else { c });
        rest = &rest[c.len_utf8()..];
    }
    out.trim().to_string()
}
