//! Markdown (GFM, as the chat shows it) read into the few blocks a document needs: headings,
//! paragraphs, lists, code, quotes, tables, images and rules. Both writers draw from this.

use std::collections::HashMap;

use markdown::mdast::{AlignKind, Node};

/// A run of text in one style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// A task list's box: Some(done).
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Para(Vec<Span>),
    List {
        ordered: bool,
        start: u32,
        items: Vec<Item>,
    },
    Code {
        lang: String,
        text: String,
    },
    Quote(Vec<Block>),
    /// The first row is the header.
    Table {
        align: Vec<Align>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Image {
        src: String,
        alt: String,
    },
    Rule,
}

/// The text of some spans, styles dropped.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// The markdown as blocks. Markdown that doesn't parse (it always does for GFM) is one
/// paragraph of its text.
pub fn parse(md: &str) -> Vec<Block> {
    let Ok(root) = markdown::to_mdast(md, &markdown::ParseOptions::gfm()) else {
        return vec![Block::Para(vec![Span {
            text: md.to_string(),
            ..Span::default()
        }])];
    };
    let mut defs = HashMap::new();
    collect_defs(&root, &mut defs);
    let r = Reader { defs };
    r.blocks(root.children().map(Vec::as_slice).unwrap_or(&[]))
}

fn collect_defs(n: &Node, defs: &mut HashMap<String, String>) {
    if let Node::Definition(d) = n {
        defs.insert(d.identifier.to_lowercase(), d.url.clone());
    }
    for c in n.children().into_iter().flatten() {
        collect_defs(c, defs);
    }
}

struct Reader {
    defs: HashMap<String, String>,
}

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
}

impl Reader {
    fn blocks(&self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        for n in nodes {
            self.block(n, &mut out);
        }
        out
    }

    fn block(&self, n: &Node, out: &mut Vec<Block>) {
        match n {
            Node::Heading(h) => {
                out.push(Block::Heading(h.depth.clamp(1, 6), self.spans(&h.children)))
            }
            Node::Paragraph(p) => self.paragraph(&p.children, out),
            Node::List(l) => out.push(Block::List {
                ordered: l.ordered,
                start: l.start.unwrap_or(1),
                items: l
                    .children
                    .iter()
                    .filter_map(|c| match c {
                        Node::ListItem(i) => Some(Item {
                            checked: i.checked,
                            blocks: self.blocks(&i.children),
                        }),
                        _ => None,
                    })
                    .collect(),
            }),
            Node::Code(c) => out.push(Block::Code {
                lang: c.lang.clone().unwrap_or_default(),
                text: c.value.clone(),
            }),
            Node::Math(m) => out.push(Block::Code {
                lang: "math".into(),
                text: m.value.clone(),
            }),
            Node::Blockquote(q) => out.push(Block::Quote(self.blocks(&q.children))),
            Node::Table(t) => out.push(Block::Table {
                align: t
                    .align
                    .iter()
                    .map(|a| match a {
                        AlignKind::Center => Align::Center,
                        AlignKind::Right => Align::Right,
                        _ => Align::Left,
                    })
                    .collect(),
                rows: t
                    .children
                    .iter()
                    .filter_map(|r| match r {
                        Node::TableRow(r) => Some(
                            r.children
                                .iter()
                                .map(|c| match c {
                                    Node::TableCell(c) => self.spans(&c.children),
                                    _ => Vec::new(),
                                })
                                .collect(),
                        ),
                        _ => None,
                    })
                    .collect(),
            }),
            Node::ThematicBreak(_) => out.push(Block::Rule),
            Node::Html(h) => {
                let text = h.value.trim();
                if !text.is_empty() {
                    out.push(Block::Code {
                        lang: "html".into(),
                        text: text.to_string(),
                    });
                }
            }
            Node::Definition(_) | Node::Yaml(_) | Node::Toml(_) => {}
            Node::FootnoteDefinition(f) => {
                let mut inner = self.blocks(&f.children);
                if let Some(Block::Para(spans)) = inner.first_mut() {
                    spans.insert(
                        0,
                        Span {
                            text: format!("[{}] ", f.identifier),
                            ..Span::default()
                        },
                    );
                }
                out.extend(inner);
            }
            other => {
                // Anything else with children (MDX and the like): its blocks.
                if let Some(c) = other.children() {
                    out.extend(self.blocks(c));
                }
            }
        }
    }

    /// A paragraph; an image in it becomes a block of its own between the text around it.
    fn paragraph(&self, children: &[Node], out: &mut Vec<Block>) {
        let mut run: Vec<Node> = Vec::new();
        let flush = |run: &mut Vec<Node>, out: &mut Vec<Block>| {
            let spans = self.spans(run);
            if !plain(&spans).trim().is_empty() {
                out.push(Block::Para(spans));
            }
            run.clear();
        };
        for c in children {
            match c {
                Node::Image(i) => {
                    flush(&mut run, out);
                    out.push(Block::Image {
                        src: i.url.clone(),
                        alt: i.alt.clone(),
                    });
                }
                Node::ImageReference(i) => {
                    flush(&mut run, out);
                    match self.defs.get(&i.identifier.to_lowercase()) {
                        Some(url) => out.push(Block::Image {
                            src: url.clone(),
                            alt: i.alt.clone(),
                        }),
                        None => out.push(Block::Para(vec![Span {
                            text: i.alt.clone(),
                            ..Span::default()
                        }])),
                    }
                }
                _ => run.push(c.clone()),
            }
        }
        flush(&mut run, out);
    }

    fn spans(&self, nodes: &[Node]) -> Vec<Span> {
        let mut out = Vec::new();
        for n in nodes {
            self.inline(n, Style::default(), None, &mut out);
        }
        // Neighbours in the same style are one span.
        let mut merged: Vec<Span> = Vec::new();
        for s in out {
            match merged.last_mut() {
                Some(last)
                    if (last.bold, last.italic, last.code, last.strike, &last.link)
                        == (s.bold, s.italic, s.code, s.strike, &s.link) =>
                {
                    last.text.push_str(&s.text)
                }
                _ => merged.push(s),
            }
        }
        merged
    }

    fn inline(&self, n: &Node, st: Style, link: Option<&str>, out: &mut Vec<Span>) {
        let push = |out: &mut Vec<Span>, text: &str, code: bool| {
            out.push(Span {
                text: text.to_string(),
                bold: st.bold,
                italic: st.italic,
                code,
                strike: st.strike,
                link: link.map(String::from),
            })
        };
        let kids = |out: &mut Vec<Span>, children: &[Node], st: Style, link: Option<&str>| {
            for c in children {
                self.inline(c, st, link, out);
            }
        };
        match n {
            Node::Text(t) => push(out, &t.value, false),
            Node::InlineCode(c) => push(out, &c.value, true),
            Node::InlineMath(m) => push(out, &m.value, true),
            Node::Break(_) => push(out, "\n", false),
            Node::Strong(s) => kids(out, &s.children, Style { bold: true, ..st }, link),
            Node::Emphasis(e) => kids(out, &e.children, Style { italic: true, ..st }, link),
            Node::Delete(d) => kids(out, &d.children, Style { strike: true, ..st }, link),
            Node::Link(l) => kids(out, &l.children, st, Some(&l.url)),
            Node::LinkReference(l) => {
                let url = self.defs.get(&l.identifier.to_lowercase()).cloned();
                kids(out, &l.children, st, url.as_deref().or(link));
            }
            Node::FootnoteReference(f) => push(out, &format!("[{}]", f.identifier), false),
            Node::Html(h) => push(out, &h.value, false),
            Node::Image(i) => push(out, &i.alt, false),
            other => {
                if let Some(c) = other.children() {
                    kids(out, c, st, link);
                }
            }
        }
    }
}

/// An image the document shows: decoded, at most `max_side` pixels a side, as RGBA.
pub fn decode_image(bytes: &[u8], max_side: u32) -> Option<image::RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width().max(img.height()) > max_side {
        img.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Some(img.to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_blocks_a_chat_answer_has() {
        let md = "# Title\n\nSome **bold** and *it* with `code` and a [link](https://x.dev).\n\n\
                  - one\n- [x] two\n  1. inner\n\n```rust\nfn main() {}\n```\n\n> quoted\n\n\
                  | a | b |\n|---|:-:|\n| 1 | 2 |\n\n![shot](/tmp/a.png)\n\n---\n";
        let b = parse(md);
        assert!(matches!(&b[0], Block::Heading(1, s) if plain(s) == "Title"));
        let Block::Para(p) = &b[1] else {
            panic!("{:?}", b[1])
        };
        assert!(p.iter().any(|s| s.bold && s.text == "bold"));
        assert!(p.iter().any(|s| s.italic && s.text == "it"));
        assert!(p.iter().any(|s| s.code && s.text == "code"));
        assert!(p
            .iter()
            .any(|s| s.link.as_deref() == Some("https://x.dev") && s.text == "link"));
        let Block::List { ordered, items, .. } = &b[2] else {
            panic!()
        };
        assert!(!ordered);
        assert_eq!(items[1].checked, Some(true));
        assert!(matches!(
            &items[1].blocks[1],
            Block::List { ordered: true, .. }
        ));
        assert!(
            matches!(&b[3], Block::Code { lang, text } if lang == "rust" && text == "fn main() {}")
        );
        assert!(matches!(&b[4], Block::Quote(_)));
        let Block::Table { align, rows } = &b[5] else {
            panic!()
        };
        assert_eq!(align, &[Align::Left, Align::Center]);
        assert_eq!(plain(&rows[1][1]), "2");
        assert!(matches!(&b[6], Block::Image { src, alt } if src == "/tmp/a.png" && alt == "shot"));
        assert_eq!(b[7], Block::Rule);
    }
}
