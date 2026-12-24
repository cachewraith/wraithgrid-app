//! Jira's two ways to write a description, as the markdown the app shows and quotes: Atlassian
//! Document Format (Cloud, REST v3) and wiki markup (self-hosted, REST v2). Only what changes
//! how a text reads is turned over; anything unknown keeps its words.

use serde_json::Value;

/// Deeper than any real document; a crafted one must not end the program.
const DEEP: usize = 40;

/// An ADF document (or a plain string, which some fields hold) as markdown.
pub fn adf(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => {
            let mut out = String::new();
            blocks(v, 0, &mut out);
            out.trim().to_string()
        }
    }
}

fn children(v: &Value) -> &[Value] {
    v["content"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn attr<'a>(v: &'a Value, key: &str) -> &'a str {
    v["attrs"][key].as_str().unwrap_or("")
}

/// The words inside `v`, on the line they stand.
fn inline(v: &Value, deep: usize) -> String {
    if deep > DEEP {
        return String::new();
    }
    match v["type"].as_str().unwrap_or("") {
        "text" => marked(v),
        "hardBreak" => "\n".into(),
        "mention" | "status" => attr(v, "text").into(),
        "emoji" => match attr(v, "text") {
            "" => attr(v, "shortName").into(),
            t => t.into(),
        },
        "inlineCard" | "blockCard" | "embedCard" => attr(v, "url").into(),
        _ => children(v).iter().map(|c| inline(c, deep + 1)).collect(),
    }
}

fn marked(v: &Value) -> String {
    let mut s = v["text"].as_str().unwrap_or("").to_string();
    if s.trim().is_empty() {
        return s;
    }
    for m in v["marks"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        s = match m["type"].as_str().unwrap_or("") {
            "code" => format!("`{s}`"),
            "strong" => format!("**{s}**"),
            "em" => format!("*{s}*"),
            "strike" => format!("~~{s}~~"),
            "link" => match attr(m, "href") {
                "" => s,
                href if href == s => s,
                href => format!("[{s}]({href})"),
            },
            _ => s,
        };
    }
    s
}

fn block(out: &mut String, s: &str) {
    let s = s.trim_end();
    if !s.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(s);
    }
}

fn inner(v: &Value, deep: usize) -> String {
    let mut s = String::new();
    blocks(v, deep + 1, &mut s);
    s
}

/// `first` before the first line, spaces as wide before the rest.
fn hung(first: &str, s: &str) -> String {
    let pad = " ".repeat(first.len());
    s.lines()
        .enumerate()
        .map(|(i, l)| match (i, l.is_empty()) {
            (0, _) => format!("{first}{l}"),
            (_, true) => String::new(),
            _ => format!("{pad}{l}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn blocks(v: &Value, deep: usize, out: &mut String) {
    if deep > DEEP {
        return;
    }
    for c in children(v) {
        match c["type"].as_str().unwrap_or("") {
            "paragraph" => block(out, &inline(c, deep)),
            "heading" => {
                let n = c["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6) as usize;
                block(out, &format!("{} {}", "#".repeat(n), inline(c, deep)));
            }
            "codeBlock" => {
                let code: String = children(c)
                    .iter()
                    .filter_map(|t| t["text"].as_str())
                    .collect();
                block(out, &format!("```\n{code}\n```"));
            }
            "blockquote" | "panel" => {
                let s = inner(c, deep);
                let quoted: Vec<String> = s
                    .lines()
                    .map(|l| format!("> {l}").trim_end().to_string())
                    .collect();
                block(out, &quoted.join("\n"));
            }
            "rule" => block(out, "---"),
            kind @ ("bulletList" | "orderedList" | "taskList") => {
                let items: Vec<String> = children(c)
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let first = match kind {
                            "orderedList" => format!("{}. ", i + 1),
                            "taskList" if attr(item, "state") == "DONE" => "- [x] ".into(),
                            "taskList" => "- [ ] ".into(),
                            _ => "- ".into(),
                        };
                        // A task's words stand in it directly; a list item holds blocks.
                        let s = if item["type"] == "taskItem" {
                            inline(item, deep + 1)
                        } else {
                            inner(item, deep).replace("\n\n", "\n")
                        };
                        hung(&first, &s)
                    })
                    .collect();
                block(out, &items.join("\n"));
            }
            "table" => {
                let rows: Vec<String> = children(c)
                    .iter()
                    .map(|r| {
                        let cells: Vec<String> = children(r)
                            .iter()
                            .map(|x| inner(x, deep).replace('\n', " ").replace('|', "\\|"))
                            .collect();
                        format!("| {} |", cells.join(" | "))
                    })
                    .collect();
                if let Some((head, rest)) = rows.split_first() {
                    let width = children(&children(c)[0]).len().max(1);
                    let line = format!("|{}", " --- |".repeat(width));
                    block(
                        out,
                        &[vec![head.clone(), line], rest.to_vec()]
                            .concat()
                            .join("\n"),
                    );
                }
            }
            "text" | "mention" | "emoji" | "inlineCard" | "status" | "blockCard" | "embedCard" => {
                block(out, &inline(c, deep))
            }
            _ => block(out, &inner(c, deep)),
        }
    }
}

/// Jira's wiki markup as markdown: headings, lists, code and links; the rest reads as it is.
pub fn wiki(s: &str) -> String {
    let mut out: Vec<String> = vec![];
    let mut code = false;
    for l in s.lines() {
        let t = l.trim();
        // `{code}`, `{code:java}`, `{noformat}` alone on a line open and close a block.
        let fence = t.starts_with('{')
            && t.ends_with('}')
            && ["{code", "{noformat"].iter().any(|f| t.starts_with(f))
            && t.matches('{').count() == 1;
        if fence {
            code = !code;
            out.push("```".into());
        } else if code {
            out.push(l.to_string());
        } else {
            out.push(wiki_line(l));
        }
    }
    if code {
        out.push("```".into());
    }
    out.join("\n").trim().to_string()
}

fn wiki_line(l: &str) -> String {
    let t = l.trim_start();
    let b = t.as_bytes();
    if b.len() > 3 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1]) && b[2] == b'.' {
        let level = usize::from(b[1] - b'0');
        return format!("{} {}", "#".repeat(level), wiki_links(t[3..].trim()));
    }
    let bullets: String = t
        .chars()
        .take_while(|c| matches!(c, '*' | '#' | '-'))
        .collect();
    if let Some(rest) = t[bullets.len()..].strip_prefix(' ') {
        if let Some(last) = bullets.chars().last() {
            let mark = if last == '#' { "1." } else { "-" };
            return format!(
                "{}{mark} {}",
                "   ".repeat(bullets.len() - 1),
                wiki_links(rest)
            );
        }
    }
    wiki_links(l)
}

/// `[words|https://…]` → `[words](https://…)`, `[https://…]` → the address, `{{x}}` → code.
fn wiki_links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(']') else { break };
        let (words, to) = match rest[1..end].split_once('|') {
            Some((w, to)) => (w, to.split('|').next().unwrap_or(to)),
            None => ("", &rest[1..end]),
        };
        let web = to.starts_with("https://") || to.starts_with("http://");
        match (web, words) {
            (false, _) => out.push_str(&rest[..=end]),
            (true, "") => out.push_str(to),
            (true, w) => out.push_str(&format!("[{w}]({to})")),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    if out.contains("{{") && out.contains("}}") {
        out = out.replace("{{", "`").replace("}}", "`");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_document_reads_as_markdown() {
        let p =
            |t: &str| json!({ "type": "paragraph", "content": [{ "type": "text", "text": t }] });
        let doc = json!({ "type": "doc", "version": 1, "content": [
            { "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Steps" }] },
            { "type": "paragraph", "content": [
                { "type": "text", "text": "Ask " },
                { "type": "mention", "attrs": { "id": "1", "text": "@Mia" } },
                { "type": "text", "text": " or " },
                { "type": "text", "text": "read", "marks": [{ "type": "link", "attrs": { "href": "https://x.test/a" } }] },
                { "type": "hardBreak" },
                { "type": "text", "text": "now", "marks": [{ "type": "strong" }] },
            ] },
            { "type": "orderedList", "content": [
                { "type": "listItem", "content": [p("one"), { "type": "bulletList", "content": [
                    { "type": "listItem", "content": [p("in")] }] }] },
                { "type": "listItem", "content": [p("two")] },
            ] },
            { "type": "taskList", "content": [
                { "type": "taskItem", "attrs": { "state": "DONE" }, "content": [{ "type": "text", "text": "did" }] }] },
            { "type": "codeBlock", "attrs": { "language": "sh" }, "content": [{ "type": "text", "text": "ls\nps" }] },
            { "type": "panel", "content": [p("careful")] },
            { "type": "table", "content": [
                { "type": "tableRow", "content": [{ "type": "tableHeader", "content": [p("a|b")] }] },
                { "type": "tableRow", "content": [{ "type": "tableCell", "content": [p("c")] }] }] },
            { "type": "somethingNew", "content": [p("kept")] },
            { "type": "mediaSingle", "content": [{ "type": "media", "attrs": { "id": "x" } }] },
        ] });
        assert_eq!(
            adf(&doc),
            "## Steps\n\nAsk @Mia or [read](https://x.test/a)\n**now**\n\n1. one\n   - in\n2. two\n\n- [x] did\n\n```\nls\nps\n```\n\n> careful\n\n| a\\|b |\n| --- |\n| c |\n\nkept"
        );
        assert_eq!(adf(&Value::Null), "");
        assert_eq!(adf(&json!("plain")), "plain");
    }

    #[test]
    fn a_bottomless_document_ends() {
        let mut v = json!({ "type": "text", "text": "x" });
        for _ in 0..100 {
            v = json!({ "type": "blockquote", "content": [v] });
        }
        assert!(adf(&v).len() < 200);
    }

    #[test]
    fn wiki_markup_reads_as_markdown() {
        assert_eq!(
            wiki("h2. Steps\n# one\n## in\n* two\n{code:java}\n# not a list\n{code}\nSee [docs|https://x.test/a] and [https://x.test] or [~mia] [a"),
            "## Steps\n1. one\n   1. in\n- two\n```\n# not a list\n```\nSee [docs](https://x.test/a) and https://x.test or [~mia] [a"
        );
        assert_eq!(wiki("*bold* - dash"), "*bold* - dash");
        assert_eq!(wiki("shows {{E_TIME}}, not {{"), "shows `E_TIME`, not `");
        assert_eq!(wiki("only {{ here"), "only {{ here");
        assert_eq!(wiki("{noformat}\nopen"), "```\nopen\n```");
    }
}
