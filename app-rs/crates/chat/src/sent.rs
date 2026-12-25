//! A sent message as Markdown to draw (#271). People type Markdown, but also paths, globs,
//! tags and pasted logs that only look like it, and the chat's Markdown view would swallow
//! their signs, indents and line breaks. So the message is parsed here with only the
//! constructs a person means, and written out again with everything else escaped: what the
//! view then draws is either formatting that was meant or the text exactly as typed.
//! Only the drawing uses this; the agent, Copy and Rewind keep the typed text.

use std::ops::Range;
use std::panic::catch_unwind;

use markdown::mdast::{AlignKind, List, Node, Table};
use markdown::{Constructs, ParseOptions};

use crate::slash::{leading_command, split_mentions};

// The signs this module puts into text are Unicode noncharacters: never typed, and a message
// that has one is drawn as plain text.

/// The tints of the `@path` and `/command` chips in [`Sent::markdown`], for the view to
/// replace with the theme's colours (`#rrggbbaa`).
pub const MENTION_TINT: &str = "\u{FDD0}";
pub const COMMAND_TINT: &str = "\u{FDD1}";

/// A longer message is drawn as plain text: it is a pasted file or log, and parsing it would
/// hold up the window.
const MAX_LEN: usize = 32 * 1024;

/// Lists and quotes inside each other, and the parsed tree's levels, up to which a message is
/// Markdown. Parser, tree and view go down it level by level, and `> > > …` would run them
/// out of stack.
const MAX_BOXES: usize = 16;
const MAX_LEVELS: usize = 40;

/// Around a mention's number while the text is parsed, so a path's `_` and `*` are no
/// emphasis.
const OPEN: char = '\u{FDD2}';
const CLOSE: char = '\u{FDD3}';

/// In place of the three signs of a line that opens no code block after all, while the text is
/// parsed again: as many bytes, so every place stays the same.
const TICKS: char = '\u{FDD4}';
const TILDES: char = '\u{FDD5}';

/// How often a text is parsed again for such lines.
const MAX_ROUNDS: usize = 8;

/// A sent message that has Markdown or chips in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// What the Markdown view is given.
    pub markdown: String,
    /// The text as the view shows it, line by line: what Find looks in.
    pub plain: String,
    /// It has a code block, a quote or a table, which take the width they are given.
    pub wide: bool,
}

/// `body` (a message without its reply quotes) as Markdown; None when it has none, and no
/// `@path` or `/command` either, so it is drawn as the plain text it is.
pub fn sent_markdown(body: &str) -> Option<Sent> {
    // The parser changes a NUL and a byte order mark.
    let ours = |c| matches!(c, '\u{FDD0}'..='\u{FDD5}' | '\0' | '\u{FEFF}');
    if body.len() > MAX_LEN || body.contains(ours) {
        return None;
    }
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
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
    let root = parse(&src)?;
    let mut w = Writer {
        src: &src,
        mentions: &mentions,
        plain: String::new(),
        rich: false,
        wide: false,
        boxes: Vec::new(),
        fresh: 0,
        in_link: false,
    };
    if let Some(c) = &cmd {
        w.plain = format!("/{}", c.name);
    }
    let blocks = w.blocks(root.children().map_or(&[][..], |c| c));
    // A chip is a word of its line: only the Markdown view wraps the words around it.
    if !w.rich && cmd.is_none() && mentions.is_empty() {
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

/// The tree of `src`; None when it is nested too deep to go down it.
fn parse(src: &str) -> Option<Node> {
    if too_many_boxes(src) {
        return None;
    }
    let mut masked = src.to_string();
    for round in 0.. {
        // The parser panics on some texts ("1. ```", then "-"), which would end the app.
        let root = catch_unwind(|| markdown::to_mdast(&masked, &options()))
            .ok()?
            .ok()?;
        if too_deep(&root) {
            take_apart(root);
            return None;
        }
        let mut signs = Vec::new();
        if round < MAX_ROUNDS {
            loose_fences(src, &root, &mut signs);
        }
        if signs.is_empty() {
            return Some(root);
        }
        for at in signs {
            let mask = if src[at..].starts_with('`') {
                TICKS
            } else {
                TILDES
            };
            masked.replace_range(at..at + 3, mask.encode_utf8(&mut [0; 4]));
        }
    }
    None
}

/// Whether lists and quotes stand in each other deeper than [`MAX_BOXES`], by the signs the
/// lines start with: known before the parser runs, whose time grows with the depth too.
fn too_many_boxes(src: &str) -> bool {
    // The least column the text of each list item around the current line can start at.
    let mut items: Vec<usize> = Vec::new();
    src.split('\n').any(|line| {
        let (mut rest, mut col, mut quotes) = (line, 0, 0);
        loop {
            let len = match rest.as_bytes().first() {
                Some(b' ') => 1,
                Some(b'\t') => {
                    col += 3 - col % 4;
                    1
                }
                Some(b'>') => {
                    quotes += 1;
                    1
                }
                _ => {
                    let len = list_sign(rest);
                    if len == 0 {
                        return false;
                    }
                    items.retain(|c| *c <= col);
                    items.push(col + len + 1);
                    len
                }
            };
            if quotes + items.len() > MAX_BOXES {
                return true;
            }
            rest = &rest[len..];
            col += len;
        }
    })
}

/// The length of the list sign `s` starts with (`-`, `12.`); 0: none.
fn list_sign(s: &str) -> usize {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let sign: &[char] = if digits > 0 {
        &['.', ')']
    } else {
        &['-', '*', '+']
    };
    match s[digits..].strip_prefix(sign) {
        Some(r) if r.is_empty() || r.starts_with([' ', '\t', '\n']) => digits + 1,
        _ => 0,
    }
}

fn too_deep(root: &Node) -> bool {
    let mut left = vec![(root, 1)];
    while let Some((node, level)) = left.pop() {
        if level > MAX_LEVELS {
            return true;
        }
        left.extend(
            node.children()
                .into_iter()
                .flatten()
                .map(|n| (n, level + 1)),
        );
    }
    false
}

/// Drops a deep tree node by node; its own drop goes down it.
fn take_apart(root: Node) {
    let mut left = vec![root];
    while let Some(mut node) = left.pop() {
        if let Some(kids) = node.children_mut() {
            left.append(kids);
        }
    }
}

/// Where lines stand that only look like they open a code block, and with no end to it take
/// all that follows: `~~~~~~ Results ~~~~~~`.
fn loose_fences(src: &str, node: &Node, out: &mut Vec<usize>) {
    if let Node::Code(_) = node {
        let r = range(node);
        if fence(&src[r.clone()]).is_some_and(|f| !f.meant && !f.closed) {
            out.push(r.start);
        }
    }
    for n in node.children().into_iter().flatten() {
        loose_fences(src, n, out);
    }
}

/// A code block's fence.
struct Fence<'a> {
    lang: &'a str,
    /// Nothing but a language after the signs, and something in the block: else its words
    /// (or the signs, all there is) would not be drawn.
    meant: bool,
    closed: bool,
}

/// None for code by indent.
fn fence(src: &str) -> Option<Fence<'_>> {
    let sign = src.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let signs = |l: &str| l.len() - l.trim_start_matches(sign).len();
    let (first, rest) = src.split_once('\n').unwrap_or((src, ""));
    let open = signs(first);
    let lang = first[open..].trim();
    // Without the quote signs before it.
    let bare = |l: &'_ str| l.trim_start_matches([' ', '\t', '>']).trim_end().len();
    let last = rest.trim_end().rsplit('\n').next().unwrap_or("");
    let last = &last[last.len() - bare(last)..];
    let closed = signs(last) >= open && signs(last) == last.len();
    let inner = if closed {
        &rest[..rest.trim_end().len() - last.len()]
    } else {
        rest
    };
    Some(Fence {
        lang,
        meant: inner.split('\n').any(|l| bare(l) > 0)
            && lang
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+#-_.".contains(c)),
        closed,
    })
}

/// GitHub's Markdown without what turns up in text that isn't any: tags, entities, `$` maths,
/// footnotes, `[x]: y` definitions, `# comments`, and `---` / `===` lines. Code by indent is
/// kept as typed; knowing it keeps signs in it (`    ~~~^~~`) from being any.
fn options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            character_reference: false,
            definition: false,
            gfm_footnote_definition: false,
            gfm_label_start_footnote: false,
            hard_break_escape: false,
            hard_break_trailing: false,
            heading_atx: false,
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
/// something kept as typed (`- - -`) stood between them.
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
    /// Where the current block starts in the source: an indent there is typed text.
    fresh: usize,
    in_link: bool,
}

impl Writer<'_> {
    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut sign = ')';
        for (i, node) in nodes.iter().enumerate() {
            let Some(pos) = node.position() else { continue };
            let lines = (pos.start.line, pos.end.line);
            if let (Node::List(list), false) = (node, self.is_typed_list(nodes, i)) {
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
                    let r = self.with_indent(range(node));
                    let md = self.inline(&p.children, r);
                    self.end_line();
                    out.push(Block {
                        md,
                        text: true,
                        lines,
                    });
                    continue;
                }
                Node::Blockquote(q) if is_quote(&self.src[range(node)]) && !is_blank(node) => {
                    self.rich = true;
                    // Its text says nothing of its width either: the bubble would be one
                    // letter wide.
                    self.wide = true;
                    self.boxes.push(Outer::Quote);
                    let inner = join(&self.blocks(&q.children));
                    self.boxes.pop();
                    Some(prefixed(&inner, "> ", "> "))
                }
                Node::Code(c) => fence(&self.src[range(node)]).filter(|f| f.meant).map(|f| {
                    self.rich = true;
                    self.wide = true;
                    let code = self.unmask(&c.value);
                    let ticks = "`".repeat(longest_ticks(&code).max(2) + 1);
                    self.plain.push_str(&code);
                    self.end_line();
                    format!("{ticks}{}\n{code}\n{ticks}", f.lang)
                }),
                Node::Table(t) => self.table(t),
                _ => None,
            };
            let text = md.is_none();
            let md = md.unwrap_or_else(|| {
                let r = self.with_indent(range(node));
                let md = self.typed(r);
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
        // `- - -` with more below it is a list, but would be drawn as a line.
        let nested = |n: &Node| {
            n.children()
                .is_some_and(|c| matches!(c.first(), Some(Node::List(_))))
        };
        let bullet = if list.children.iter().any(nested) {
            "+ "
        } else {
            "- "
        };
        // An item after a code block that never ends is parsed as a list right in the list.
        let items = list.children.iter().flat_map(|n| match n {
            Node::List(l) => &l.children[..],
            _ => std::slice::from_ref(n),
        });
        for node in items {
            let (Node::ListItem(item), Some(pos)) = (node, node.position()) else {
                continue;
            };
            let sign_len = list_sign(&self.src[pos.start.offset..]);
            let number = list.ordered.then(|| {
                let digits = &self.src[pos.start.offset..][..sign_len.saturating_sub(1)];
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
                None => bullet.to_string(),
            };
            let sign_end = pos.start.column - 1 + sign_len;
            let after = &self.src[pos.start.offset + sign_len..];
            let col = text_column(after, sign_end);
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
    /// be drawn. Nor would the `\` of a path with `\|` in it, whose chip is code.
    fn table(&mut self, t: &Table) -> Option<String> {
        let r = t
            .position
            .as_ref()
            .map_or(0..0, |p| p.start.offset..p.end.offset);
        let mut rest = &self.src[r];
        while let Some((_, n, after)) = next_mention(rest) {
            if self.mentions.get(n).is_some_and(|m| m.contains('|')) {
                return None;
            }
            rest = after;
        }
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
                // A title would not be drawn, and a link in a link (`[https://a.b](…)`) is
                // none.
                Node::Link(l) if is_web(&l.url) && l.title.is_none() && !self.in_link => {
                    let (Some(a), Some(b)) = (l.children.first(), l.children.last()) else {
                        continue;
                    };
                    self.rich = true;
                    out.push_str(&self.typed(*at..r.start));
                    let inner = range(a).start..range(b).end;
                    self.in_link = true;
                    let text = self.inline(&l.children, inner);
                    self.in_link = false;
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
        let fresh = r.start == self.fresh;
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

    /// A line without what the quotes and list items around it put before it. Where one of
    /// them has nothing there, the line only goes on with its words, and all of it is typed.
    fn unboxed<'s>(&self, line: &'s str) -> &'s str {
        let mut rest = line;
        let mut col = 0;
        for b in &self.boxes {
            match b {
                Outer::Quote => {
                    let bare = rest.trim_start_matches(' ');
                    let Some(r) = bare
                        .strip_prefix('>')
                        .filter(|_| rest.len() - bare.len() < 4)
                    else {
                        return rest;
                    };
                    let r = r.strip_prefix(' ').unwrap_or(r);
                    col += rest.len() - r.len();
                    rest = r;
                }
                Outer::Item(to) => {
                    let mut inner = rest;
                    while col < *to {
                        let wide = match inner.as_bytes().first() {
                            Some(b' ') => 1,
                            Some(b'\t') => 4 - col % 4,
                            None => break,
                            _ => return rest,
                        };
                        inner = &inner[1..];
                        col += wide;
                    }
                    rest = inner;
                }
            }
        }
        rest
    }

    /// The block `r` with the indent before it, which the parser leaves out.
    fn with_indent(&mut self, r: Range<usize>) -> Range<usize> {
        let blank = |s: &str| s.bytes().all(|b| matches!(b, b' ' | b'\t'));
        let line = self.src[..r.start].rfind('\n').map_or(0, |i| i + 1);
        let end = self.src[line..]
            .find('\n')
            .map_or(self.src.len(), |i| line + i);
        let from = end - self.unboxed(&self.src[line..end]).len();
        let before = self.src[..r.start].trim_end_matches([' ', '\t']);
        let start = if from <= r.start && blank(&self.src[from..r.start]) {
            from
        } else if before.ends_with('>') && before.len() < r.start {
            // A quote on a list item's first line: its sign and one space.
            before.len() + 1
        } else {
            r.start
        };
        self.fresh = start;
        // Spaces at the end of a block are none to the view.
        let end = r.end.max(start);
        let text = self.src[start..end].trim_end_matches([' ', '\t', '\n']);
        start..start + text.len()
    }

    /// Whether list `i` stays as typed: a diff, nothing but signs (`- - -`), or numbers a
    /// list doesn't draw (`007.`).
    fn is_typed_list(&self, nodes: &[Node], i: usize) -> bool {
        let zeros = |n: &Node| {
            let s = &self.src[range(n)];
            s.starts_with('0') && list_sign(s) > 2
        };
        is_diff(self.src, nodes, i)
            || nodes.get(i).is_some_and(|n| {
                is_blank(n) || n.children().is_some_and(|items| items.iter().any(zeros))
            })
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
        out.replace(TICKS, "```").replace(TILDES, "~~~")
    }

    fn end_line(&mut self) {
        self.plain.push('\n');
    }
}

fn range(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

/// Whether a list or quote has nothing in it but more of them.
fn is_blank(node: &Node) -> bool {
    match node {
        Node::List(_) | Node::ListItem(_) | Node::Blockquote(_) => {
            node.children().is_none_or(|c| c.iter().all(is_blank))
        }
        _ => false,
    }
}

/// The column a list item's text starts at, `after` being what follows its sign, which ends at
/// column `end`: one further when the line is empty or the text is code by indent.
fn text_column(after: &str, end: usize) -> usize {
    let mut col = end;
    for b in after.bytes() {
        match b {
            b' ' => col += 1,
            b'\t' => col += 4 - col % 4,
            b'\n' => return end + 1,
            _ => return if col - end > 4 { end + 1 } else { col },
        }
    }
    end + 1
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
mod tests;
