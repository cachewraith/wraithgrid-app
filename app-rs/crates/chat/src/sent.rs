//! A sent message as Markdown to draw (#271). People type Markdown, but also paths, globs,
//! tags and pasted logs that only look like it, and the chat's Markdown view would swallow
//! their signs, indents and line breaks. So the message is parsed here with only the
//! constructs a person means, and written out again with everything else escaped: what the
//! view then draws is either formatting that was meant or the text exactly as typed.
//! Only the drawing uses this; the agent, Copy and Rewind keep the typed text.

use std::ops::Range;

use markdown::mdast::{AlignKind, List, Node, Table};
use markdown::{Constructs, ParseOptions};

use crate::slash::{leading_command, split_mentions};

/// The tints of the `@path` and `/command` chips in [`Sent::markdown`], for the view to
/// replace with the theme's colours (`#rrggbbaa`).
pub const MENTION_TINT: &str = "#wg-mention";
pub const COMMAND_TINT: &str = "#wg-command";

/// A longer message is drawn as plain text: it is a pasted file or log, and parsing it would
/// hold up the window.
const MAX_LEN: usize = 32 * 1024;

/// Around a mention's number while the text is parsed, so a path's `_` and `*` are no
/// emphasis. Private use: no keyboard types them.
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

/// A sent message that has Markdown in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// What the Markdown view is given.
    pub markdown: String,
    /// The text as the view shows it, line by line: what Find looks in.
    pub plain: String,
    /// It has a code block or a table, which take the width they are given.
    pub wide: bool,
}

/// `body` (a message without its reply quotes) as Markdown; None when it has none, so it is
/// drawn as the plain text it is.
pub fn sent_markdown(body: &str) -> Option<Sent> {
    if body.len() > MAX_LEN || body.contains([OPEN, CLOSE]) {
        return None;
    }
    let body = body.replace("\r\n", "\n");
    let cmd = leading_command(&body);
    let rest = cmd.as_ref().map_or(body.as_str(), |c| c.rest.as_str());
    let mut mentions = Vec::new();
    let mut src = String::with_capacity(rest.len());
    for part in split_mentions(rest) {
        if part.mention {
            // `**see @src/a.ts**`: the closing signs are not the path's.
            let path = part.text.trim_end_matches(['*', '~', '`']);
            src.push_str(&format!("{OPEN}{}{CLOSE}", mentions.len()));
            src.push_str(&part.text[path.len()..]);
            mentions.push(path.to_string());
        } else {
            src.push_str(&part.text);
        }
    }
    let Ok(Node::Root(root)) = markdown::to_mdast(&src, &options()) else {
        return None;
    };
    let mut w = Writer {
        src: &src,
        mentions: &mentions,
        plain: String::new(),
        rich: false,
        wide: false,
        boxes: Vec::new(),
    };
    if let Some(c) = &cmd {
        w.plain = format!("/{}", c.name);
    }
    let blocks = w.blocks(&root.children);
    if !w.rich {
        return None;
    }
    let mut md = String::new();
    if let Some(c) = &cmd {
        md = chip(&format!("/{}", c.name), COMMAND_TINT);
        // The words after a command go on beside its chip; a list or code goes under it.
        let beside = blocks.first().is_some_and(|b| b.text);
        md.push_str(if beside { " " } else { "\n\n" });
        let at = c.name.len() + 1;
        w.plain.insert(at, if beside { ' ' } else { '\n' });
    }
    md.push_str(&join(&blocks));
    Some(Sent {
        markdown: md,
        plain: w.plain,
        wide: w.wide,
    })
}

/// GitHub's Markdown without what turns up in text that isn't any: tags, entities, code by
/// indent, `$` maths, footnotes, `[x]: y` definitions, and `---` / `===` lines.
fn options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            character_reference: false,
            code_indented: false,
            definition: false,
            gfm_footnote_definition: false,
            gfm_label_start_footnote: false,
            hard_break_escape: false,
            hard_break_trailing: false,
            heading_setext: false,
            html_flow: false,
            html_text: false,
            thematic_break: false,
            ..Constructs::gfm()
        },
        gfm_strikethrough_single_tilde: false,
        ..ParseOptions::gfm()
    }
}

/// One block written out.
struct Block {
    md: String,
    /// Words (a paragraph, or a block kept as typed), not a list, code or the like.
    text: bool,
    /// Its first and last line in the source.
    lines: (usize, usize),
}

/// Blocks one under the other. Words on the very next line stay on the next line: only
/// something kept as typed (`# a comment` in pasted code) stood between them.
fn join(blocks: &[Block]) -> String {
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|p| blocks.get(p)) {
            let next_line = prev.text && b.text && prev.lines.1 + 1 == b.lines.0;
            out.push_str(if next_line { "\\\n" } else { "\n\n" });
        }
        out.push_str(&b.md);
    }
    out
}

/// What a line starts with inside a quote or a list item.
#[derive(Clone, Copy)]
enum Outer {
    Quote,
    /// A list item whose text starts at this column (0-based).
    Item(usize),
}

struct Writer<'a> {
    src: &'a str,
    mentions: &'a [String],
    plain: String,
    /// Something is formatted (else the message is plain text).
    rich: bool,
    wide: bool,
    boxes: Vec<Outer>,
}

impl Writer<'_> {
    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut sign = ')';
        for (i, node) in nodes.iter().enumerate() {
            let Some(pos) = node.position() else { continue };
            let lines = (pos.start.line, pos.end.line);
            if let (Node::List(list), false) = (node, is_diff(self.src, nodes, i)) {
                for md in self.list(list, &mut sign) {
                    out.push(Block {
                        md,
                        text: false,
                        lines,
                    });
                }
                continue;
            }
            let md = match node {
                Node::Paragraph(p) => {
                    let md = self.inline(&p.children, self.with_indent(range(node)));
                    self.end_line();
                    out.push(Block {
                        md,
                        text: true,
                        lines,
                    });
                    continue;
                }
                Node::Heading(h) if self.is_heading(node) => {
                    self.rich = true;
                    let text = match (h.children.first(), h.children.last()) {
                        (Some(a), Some(b)) => {
                            let r = range(a).start..range(b).end;
                            self.inline(&h.children, r)
                        }
                        _ => String::new(),
                    };
                    self.end_line();
                    Some(format!("{} {text}", "#".repeat(h.depth.into())))
                }
                Node::Blockquote(q) if is_quote(&self.src[range(node)]) => {
                    self.rich = true;
                    self.boxes.push(Outer::Quote);
                    let inner = join(&self.blocks(&q.children));
                    self.boxes.pop();
                    Some(prefixed(&inner, "> ", "> "))
                }
                Node::Code(c) => {
                    self.rich = true;
                    self.wide = true;
                    let code = self.unmask(&c.value);
                    let fence = "`".repeat(longest_ticks(&code).max(2) + 1);
                    let lang: String = c
                        .lang
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || "+#-_.".contains(*c))
                        .collect();
                    self.plain.push_str(&code);
                    self.end_line();
                    Some(format!("{fence}{lang}\n{code}\n{fence}"))
                }
                Node::Table(t) => self.table(t),
                _ => None,
            };
            let text = md.is_none();
            let md = md.unwrap_or_else(|| {
                let r = self.with_indent(range(node));
                let end = r.start + self.src[r.clone()].trim_end().len();
                let md = self.typed(r.start..end);
                self.end_line();
                md
            });
            out.push(Block { md, text, lines });
        }
        out
    }

    /// A list, as one or more: numbers that skip ("1. yes", "3. no" answering questions) stay
    /// as typed, which Markdown only does for a list's first. `sign` is the one after the last
    /// list's numbers: beside another sign, a list starts over.
    fn list(&mut self, list: &List, sign: &mut char) -> Vec<String> {
        self.rich = true;
        let mut lists: Vec<String> = Vec::new();
        let mut prev: Option<u32> = None;
        for node in &list.children {
            let (Node::ListItem(item), Some(pos)) = (node, node.position()) else {
                continue;
            };
            let number = list.ordered.then(|| {
                let digits: String = self.src[pos.start.offset..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                digits.parse::<u32>().unwrap_or(1)
            });
            let goes_on = match (prev, number) {
                (Some(p), Some(n)) => n == p || n == p.saturating_add(1),
                _ => !lists.is_empty(),
            };
            prev = number;
            if !goes_on {
                *sign = if *sign == '.' { ')' } else { '.' };
            }
            let mark = match number {
                Some(n) => format!("{n}{sign} "),
                None => "- ".to_string(),
            };
            let col = item
                .children
                .first()
                .and_then(Node::position)
                .map_or(pos.start.column + 1, |p| p.start.column - 1);
            self.boxes.push(Outer::Item(col));
            let blocks = self.blocks(&item.children);
            self.boxes.pop();
            let task = match item.checked {
                Some(true) => "[x] ",
                Some(false) => "[ ] ",
                None => "",
            };
            let inner = format!("{task}{}", join(&blocks));
            let md = prefixed(&inner, &mark, &" ".repeat(mark.len()));
            match lists.last_mut().filter(|_| goes_on) {
                Some(l) => {
                    l.push_str(if list.spread || item.spread {
                        "\n\n"
                    } else {
                        "\n"
                    });
                    l.push_str(&md);
                }
                None => lists.push(md),
            }
        }
        lists
    }

    /// A table; None (kept as typed) when a row has more cells than the head: they would not
    /// be drawn.
    fn table(&mut self, t: &Table) -> Option<String> {
        let rows: Vec<&Vec<Node>> = t
            .children
            .iter()
            .filter_map(|r| match r {
                Node::TableRow(r) => Some(&r.children),
                _ => None,
            })
            .collect();
        if rows.iter().any(|r| r.len() > t.align.len()) {
            return None;
        }
        self.rich = true;
        self.wide = true;
        let mut out = Vec::new();
        for (i, row) in rows.into_iter().enumerate() {
            let mut line = String::from("|");
            for (k, cell) in row.iter().enumerate() {
                if k > 0 {
                    self.plain.push(' ');
                }
                let kids = cell.children().map_or(&[][..], |c| c);
                let text = match (kids.first(), kids.last()) {
                    (Some(a), Some(b)) => self.inline(kids, range(a).start..range(b).end),
                    _ => String::new(),
                };
                // Text has its bars escaped already; code can't have.
                line.push_str(&format!(" {} |", escape_bars(&text)));
            }
            self.end_line();
            out.push(line);
            if i == 0 {
                let rule: String = t
                    .align
                    .iter()
                    .map(|a| match a {
                        AlignKind::Left => " :-- |",
                        AlignKind::Right => " --: |",
                        AlignKind::Center => " :-: |",
                        AlignKind::None => " --- |",
                    })
                    .collect();
                out.push(format!("|{rule}"));
            }
        }
        Some(out.join("\n"))
    }

    /// The source in `r`, its formatted runs as such and all between them as typed.
    fn inline(&mut self, nodes: &[Node], r: Range<usize>) -> String {
        let mut out = String::new();
        let mut at = r.start;
        self.runs(nodes, &mut at, &mut out);
        out.push_str(&self.typed(at..r.end));
        out
    }

    fn runs(&mut self, nodes: &[Node], at: &mut usize, out: &mut String) {
        for node in nodes {
            let r = range(node);
            let (tag, signs, kids) = match node {
                Node::Strong(n) => ("strong", 2, &n.children),
                Node::Emphasis(n) => ("em", 1, &n.children),
                Node::Delete(n) => ("del", 2, &n.children),
                Node::InlineCode(c) if !self.src[r.clone()].contains('\n') => {
                    self.rich = true;
                    out.push_str(&self.typed(*at..r.start));
                    let code = self.unmask(&c.value);
                    self.plain.push_str(&code);
                    out.push_str(&code_span(&code));
                    *at = r.end;
                    continue;
                }
                Node::Link(l) if is_web(&l.url) => {
                    let (Some(a), Some(b)) = (l.children.first(), l.children.last()) else {
                        continue;
                    };
                    self.rich = true;
                    out.push_str(&self.typed(*at..r.start));
                    let inner = range(a).start..range(b).end;
                    let text = self.inline(&l.children, inner);
                    let url = escape(&self.unmask(&l.url));
                    out.push_str(&format!("[{text}](<{url}>)"));
                    *at = r.end;
                    continue;
                }
                _ => continue,
            };
            if !is_emphasis(self.src, &r, signs) {
                // Its signs stay as typed; what is in it may still be formatted.
                self.runs(kids, at, out);
                continue;
            }
            self.rich = true;
            out.push_str(&self.typed(*at..r.start));
            // Tags, not signs: these pair up whatever stands beside them.
            let inner = self.inline(kids, r.start + signs..r.end - signs);
            out.push_str(&format!("<{tag}>{inner}</{tag}>"));
            *at = r.end;
        }
    }

    /// The source in `r` as typed: signs escaped, line breaks and indents kept, mentions as
    /// chips.
    fn typed(&mut self, r: Range<usize>) -> String {
        let src = self.src;
        let fresh = r.start == 0 || src[..r.start].ends_with('\n');
        let mut out = String::new();
        for (i, line) in src[r].split('\n').enumerate() {
            let line = if i == 0 { line } else { self.unboxed(line) };
            if i > 0 {
                out.push_str("\\\n");
                self.plain.push('\n');
            }
            let text = if i > 0 || fresh {
                let text = line.trim_start_matches([' ', '\t']);
                for c in line[..line.len() - text.len()].chars() {
                    out.push_str(if c == '\t' { "&#9;" } else { "&#32;" });
                    self.plain.push(c);
                }
                text
            } else {
                line
            };
            let mut rest = text;
            while let Some((before, n, after)) = next_mention(rest) {
                out.push_str(&escape(before));
                self.plain.push_str(before);
                let path = self.mentions.get(n).map_or("", String::as_str);
                out.push_str(&chip(path, MENTION_TINT));
                self.plain.push_str(path);
                rest = after;
            }
            out.push_str(&escape(rest));
            self.plain.push_str(rest);
        }
        out
    }

    /// A line without what the quotes and list items around it put before it.
    fn unboxed<'s>(&self, line: &'s str) -> &'s str {
        let mut rest = line;
        let mut col = 0;
        for b in &self.boxes {
            match b {
                Outer::Quote => {
                    let Some(r) = rest.trim_start_matches(' ').strip_prefix('>') else {
                        continue; // The quote goes on without its sign.
                    };
                    let r = r.strip_prefix(' ').unwrap_or(r);
                    col += rest.len() - r.len();
                    rest = r;
                }
                Outer::Item(to) => {
                    while col < *to {
                        let (r, wide) = match rest.as_bytes().first() {
                            Some(b' ') => (&rest[1..], 1),
                            Some(b'\t') => (&rest[1..], 4 - col % 4),
                            _ => break,
                        };
                        rest = r;
                        col += wide;
                    }
                }
            }
        }
        rest
    }

    /// `r` with the indent before it, which the parser leaves out.
    fn with_indent(&self, r: Range<usize>) -> Range<usize> {
        if !self.boxes.is_empty() {
            return r;
        }
        let start = self.src[..r.start].trim_end_matches([' ', '\t']).len();
        start..r.end
    }

    /// `# Title`: at the line's start and not right under other text, where `#` is a comment
    /// in pasted code.
    fn is_heading(&self, node: &Node) -> bool {
        let before = &self.src[..range(node).start];
        if !self.boxes.is_empty() {
            return true;
        }
        let Some(above) = before.strip_suffix('\n') else {
            return before.is_empty();
        };
        let depth = |l: &str| l.len() - l.trim_start_matches('#').len();
        let line = above.rsplit('\n').next().unwrap_or("");
        // Or right under the heading it belongs to.
        line.trim().is_empty()
            || (1..depth(&self.src[before.len()..])).contains(&depth(line))
                && line.trim_start_matches('#').starts_with(' ')
    }

    fn unmask(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some((before, n, after)) = next_mention(rest) {
            out.push_str(before);
            out.push_str(self.mentions.get(n).map_or("", String::as_str));
            rest = after;
        }
        out.push_str(rest);
        out
    }

    fn end_line(&mut self) {
        self.plain.push('\n');
    }
}

fn range(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

/// The text before the next masked mention, its number, and what follows it.
fn next_mention(s: &str) -> Option<(&str, usize, &str)> {
    let (before, rest) = s.split_once(OPEN)?;
    let (n, after) = rest.split_once(CLOSE)?;
    Some((before, n.parse().ok()?, after))
}

/// Whether list `i` is a pasted diff's lines: `+` lines, or `-` lines right beside them. Their
/// signs mean something, a bullet would hide them.
fn is_diff(src: &str, nodes: &[Node], i: usize) -> bool {
    let plus = |n: &Node| matches!(n, Node::List(_)) && src[range(n)].starts_with('+');
    let lines = |n: &Node| n.position().map_or((0, 0), |p| (p.start.line, p.end.line));
    let Some(node) = nodes.get(i) else {
        return false;
    };
    let touches = |other: Option<&Node>| {
        other.is_some_and(|o| {
            let (a, b) = (lines(o), lines(node));
            plus(o) && (a.1 + 1 == b.0 || b.1 + 1 == a.0)
        })
    };
    plus(node) || touches(nodes.get(i + 1)) || touches(i.checked_sub(1).and_then(|p| nodes.get(p)))
}

/// `> quoted`, not `>>> print(1)` or `>file`.
fn is_quote(src: &str) -> bool {
    src.strip_prefix('>')
        .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\n']))
}

/// Whether the run `r` with `signs` signs at each end was meant as emphasis. Markdown also
/// takes `src/__init__.py`, `*.rs and src/*` and `2**3**4` for it.
fn is_emphasis(src: &str, r: &Range<usize>, signs: usize) -> bool {
    let inner = &src[r.start + signs..r.end - signs];
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '_');
    let before = src[..r.start].chars().next_back();
    let mut after = src[r.end..].chars();
    let (next, second) = (after.next(), after.next());
    // `__init__`: a name, not a bold word.
    let name = signs == 2
        && src[r.clone()].starts_with('_')
        && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    !name
        // `*.log` on one line and `src/*` on another are no pair.
        && !(signs == 1 && inner.contains('\n'))
        && !before.is_some_and(|c| word(c) || matches!(c, '.' | '='))
        && !next.is_some_and(word)
        // `__init__.py`: the word goes on after the dot.
        && !(next.is_some_and(|c| matches!(c, '.' | ':' | '-' | '='))
            && second.is_some_and(word))
        && !inner.starts_with(['.', '/', '\\', ',', ';', ')', ']', '}'])
        && !inner.ends_with(['/', '\\', '(', '[', '{'])
}

fn is_web(url: &str) -> bool {
    let low = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    low.starts_with("http://") || low.starts_with("https://")
}

/// Every sign escaped, so nothing in it is Markdown.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `|` in a table cell, unless it is escaped already.
fn escape_bars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut slash = false;
    for c in s.chars() {
        if c == '|' && !slash {
            out.push('\\');
        }
        slash = c == '\\' && !slash;
        out.push(c);
    }
    out
}

fn longest_ticks(s: &str) -> usize {
    s.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

fn code_span(code: &str) -> String {
    let ticks = "`".repeat(longest_ticks(code) + 1);
    // One space at each end is taken off again.
    let spaced = code.starts_with(['`', ' ']) || code.ends_with(['`', ' ']);
    let pad = if spaced && !code.trim().is_empty() {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{code}{pad}{ticks}")
}

/// A chip: code on a tint of its own. It wraps with the text around it, tinted on each line.
fn chip(text: &str, tint: &str) -> String {
    format!("<mark color=\"{tint}\">{}</mark>", code_span(text))
}

/// `text` with `first` before its first line and `rest` before the others.
fn prefixed(text: &str, first: &str, rest: &str) -> String {
    let mut out = String::with_capacity(text.len() + first.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let p = if i == 0 { first } else { rest };
        out.push_str(if line.is_empty() { p.trim_end() } else { p });
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        sent_markdown(s).expect("markdown").plain
    }

    fn md(s: &str) -> String {
        sent_markdown(s).expect("markdown").markdown
    }

    #[test]
    fn formats_what_was_meant() {
        assert_eq!(
            md("**bold** *it* _it_ ~~no~~ `a_b` [docs](https://a.b/c)"),
            "<strong>bold</strong> <em>it</em> <em>it</em> <del>no</del> `a_b` \
             [docs](<https\\:\\/\\/a\\.b\\/c>)"
        );
        assert_eq!(
            plain("**bold** `a_b` [docs](https://a.b/c)"),
            "bold a_b docs\n"
        );
        assert_eq!(md("# One\n## Two\ntext"), "# One\n\n## Two\n\ntext");
        assert_eq!(
            md("Do:\n- a\n- b\n  1. c\n\n> q"),
            "Do\\:\n\n- a\n- b\n\n  1. c\n\n> q"
        );
        assert_eq!(md("- [ ] a\n- [x] b"), "- [ ] a\n- [x] b");
        assert_eq!(
            md("| a | b |\n|---|--:|\n| 1 | `x\\|y` |"),
            "| a | b |\n| --- | --: |\n| 1 | `x\\|y` |"
        );
        assert_eq!(md("中文**粗体**中文"), "中文<strong>粗体</strong>中文");
        assert_eq!(md("https://a.b/x_y_z")[..2], *"[h");
    }

    #[test]
    fn code_blocks_are_verbatim() {
        let s = "```rs\nlet a = *b;\n\n  // @src/a.ts `x` <T>\n```";
        assert_eq!(md(s), s);
        assert!(sent_markdown(s).is_some_and(|x| x.wide));
        assert!(sent_markdown("- `a`").is_some_and(|x| !x.wide));
        // Never closed, and with a fence inside.
        assert_eq!(md("```\na"), "```\na\n```");
        assert_eq!(md("````md\n```\na\n```\n````"), "````md\n```\na\n```\n````");
        assert_eq!(md("- a\n  ```\n  b\n  ```"), "- a\n\n  ```\n  b\n  ```");
    }

    #[test]
    fn single_line_breaks_and_indents_stay() {
        assert_eq!(
            md("**a**\nb\n    c\n\td"),
            "<strong>a</strong>\\\nb\\\n&#32;&#32;&#32;&#32;c\\\n&#9;d"
        );
        assert_eq!(plain("**a**\r\nb\n  c"), "a\nb\n  c\n");
        // In a list item and a quote: without what they put before each line.
        assert_eq!(plain("- **a**\n  b\n    c"), "a\nb\n  c\n");
        assert_eq!(plain("x\n\n> **a**\n> b\n>   c"), "x\na\nb\n  c\n");
    }

    #[test]
    fn a_message_without_markdown_is_plain_text() {
        for s in [
            "",
            "hello",
            "look at src/__init__.py and __init__ and foo/__init__",
            "all *.rs and src/* files",
            "**/*.rs or **/*.ts",
            "2**3**4, a*b*c, a * b * c, x=*p*q",
            "def f(*args, **kwargs):",
            "<tags> &amp; <b>x</b> $a$ $$b$$",
            "~/a ~/b ~c~",
            "C:\\_build\\_x\\*.log \\",
            "handlers[name](event) ![x](http://a.b/c.png)",
            "[x]: http",
            "    indented\n        more",
            "Title\n=====\nx\n---\ny\n***",
            "- old\n+ new",
            "+ a\n+ b",
            ">>> print(1)",
            "x = 1\n# a comment\ny = 2",
            "#hash #tag",
            "cargo build \\\n  --release",
            "*.log here\nand src/* there",
            "@src/a.ts and @docs/b_c_d.md",
        ] {
            assert_eq!(sent_markdown(s), None, "{s}");
        }
        assert_eq!(sent_markdown(&"**a** ".repeat(MAX_LEN)), None);
        assert_eq!(sent_markdown("**a** \u{E000}0\u{E001}"), None);
    }

    #[test]
    fn look_alikes_stay_as_typed_beside_markdown() {
        for s in [
            "src/__init__.py",
            "*.rs and src/*",
            "<div class=\"a\"> &lt; &#32;",
            "C:\\_new\\*.log \\* \\",
            "[a](b) ![i](https://a.b/c.png) [^1]",
            "$5 and $10, a_b_c me@x.co",
            "x = 1\n# comment\n    y = 2\n\tz",
            "--- a/x\n+ new\n- old\n===\n---",
            "a | b",
        ] {
            let got = plain(&format!("{s}\n\n**end**"));
            assert_eq!(got, format!("{}\nend\n", s.trim_end()), "{s}");
        }
    }

    /// The text the chat's Markdown view draws for `node` (gpui-base's `rendered_text`; it
    /// parses GitHub's Markdown with maths and tags).
    fn drawn(node: &Node, out: &mut String) {
        match node {
            Node::Text(t) => out.push_str(&t.value),
            Node::InlineCode(c) => out.push_str(&c.value),
            Node::Break(_) => out.push('\n'),
            Node::Code(c) => out.push_str(&format!("{}\n", c.value)),
            Node::Html(h) => {
                let tags = ["<strong>", "<em>", "<del>", "<mark ", "</"];
                assert!(tags.iter().any(|t| h.value.starts_with(t)), "{}", h.value);
            }
            Node::TableRow(row) => {
                for (i, cell) in row.children.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    drawn(cell, out);
                }
                out.push('\n');
            }
            Node::Math(_) | Node::InlineMath(_) | Node::Image(_) | Node::ThematicBreak(_) => {
                panic!("{node:?}")
            }
            _ => {
                for n in node.children().into_iter().flatten() {
                    drawn(n, out);
                }
                if matches!(node, Node::Paragraph(_) | Node::Heading(_)) {
                    out.push('\n');
                }
            }
        }
    }

    #[test]
    fn find_looks_in_what_is_drawn() {
        let mut view = ParseOptions::gfm();
        view.constructs.math_text = true;
        view.constructs.math_flow = true;
        for s in [
            "Fix **this** in `a.rs`:\n- one @src/a_b.rs\n- two\n  more\n    **x**\n\n```rs\nlet a = 1;\n```\nbye",
            "# T\n## U\ntext <b> $a$ &amp;\n\n1. a\n2. b\n   - c\n\n     d\n4. e",
            "/run **a**\n\n| a | `b\\|c` | \\| |\n|---|:-:|---|\n| 1 | <i> | @x/y |",
            "> **a** b\n>   c\n> - d\n>   e\n\n- [ ] f\n- [x] g\n\n+ h\n- i",
            "see [x *y*](https://a.b/c_d?e=1&f=2) https://q.r/s_t(u) www.z.com. `` ` ``",
            "- ```\n  a\n\n    b\n  ```\n-\n- # h\n1) x\n1. y",
            "***a** b* **a *b* c** ~~x `y`~~\n<div>\n\n    in\n\\*z\\*",
        ] {
            let sent = sent_markdown(s).expect("markdown");
            let mut text = String::new();
            let root = markdown::to_mdast(&sent.markdown, &view).expect("parses");
            drawn(&root, &mut text);
            assert_eq!(text, sent.plain, "{s}\n---\n{}", sent.markdown);
        }
    }

    #[test]
    fn numbers_stay_as_typed() {
        assert_eq!(md("1. a\n2. b"), "1. a\n2. b");
        assert_eq!(md("1. a\n1. b"), "1. a\n1. b");
        // Answers to some of the questions; beside each other they'd be renumbered.
        assert_eq!(md("1. yes\n3. no\n4. ok"), "1. yes\n\n3) no\n4) ok");
    }

    #[test]
    fn chips_in_markdown() {
        let path = |p: &str| format!("<mark color=\"{MENTION_TINT}\">`{p}`</mark>");
        assert_eq!(
            md("- see @src/__init__.py now\n- **and @a/b.c**"),
            format!(
                "- see {} now\n- <strong>and {}</strong>",
                path("@src/__init__.py"),
                path("@a/b.c")
            )
        );
        assert_eq!(plain("- see @src/__init__.py"), "see @src/__init__.py\n");
        // Not in code.
        assert_eq!(md("` @a/b `"), "`@a/b`");
        assert_eq!(md("```\n@a/b\n```"), "```\n@a/b\n```");
        let cmd = format!("<mark color=\"{COMMAND_TINT}\">`/review`</mark>");
        assert_eq!(md("/review **x**"), format!("{cmd} <strong>x</strong>"));
        assert_eq!(plain("/review **x**"), "/review x\n");
        assert_eq!(md("/review\n- x"), format!("{cmd}\n\n- x"));
        assert_eq!(plain("/review\n- x"), "/review\nx\n");
    }
}
