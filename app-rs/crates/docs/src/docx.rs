//! The blocks as a Word document, written with `docx-rs`: real heading styles (so Word's
//! navigation pane lists them), bulleted and numbered lists as Word lists, tables as tables,
//! code in a shaded monospace cell, links as hyperlinks, images inline as PNG.

use docx_rs::{
    AbstractNumbering, AlignmentType, BreakType, Docx, Hyperlink, HyperlinkType, IndentLevel,
    Level, LevelJc, LevelOverride, LevelText, LineSpacing, NumberFormat, Numbering, NumberingId,
    Paragraph, Pic, Run, RunFonts, Shading, ShdType, SpecialIndentType, Start, Style, StyleType,
    Table, TableCell, TableRow, WidthType,
};

use crate::model::{decode_image, Align, Block, Item, Span};
use crate::Images;

const MONO: &str = "Consolas";
/// The text column, in twentieths of a point (A4 less 2 cm margins each side, about 6.3 in).
const COLUMN: usize = 9000;
/// Images go in as PNG (all docx-rs writes): at most this many pixels a side, enough for the
/// column at print size without a photo taking megabytes.
const DOCX_SIDE: u32 = 1000;
const BULLETS: usize = 2;
const NUMBERS: usize = 3;
/// Heading sizes, half-points.
const HEADING_SIZES: [usize; 6] = [40, 32, 27, 24, 22, 21];

struct Ctx<'a> {
    next_num: usize,
    numberings: Vec<Numbering>,
    resolve: &'a Images<'a>,
}

enum Out {
    P(Box<Paragraph>),
    T(Box<Table>),
}

impl Out {
    fn p(p: Paragraph) -> Out {
        Out::P(Box::new(p))
    }
}

fn run(s: &Span) -> Run {
    let mut r = Run::new();
    for (i, part) in s.text.split('\n').enumerate() {
        if i > 0 {
            r = r.add_break(BreakType::TextWrapping);
        }
        r = r.add_text(part);
    }
    if s.bold {
        r = r.bold();
    }
    if s.italic {
        r = r.italic();
    }
    if s.strike {
        r = r.strike();
    }
    if s.code {
        r = r
            .fonts(RunFonts::new().ascii(MONO).hi_ansi(MONO).cs(MONO))
            .size(19)
            .shading(Shading::new().shd_type(ShdType::Clear).fill("F2F2F3"));
    }
    if s.link.is_some() {
        r = r.color("0563C1").underline("single");
    }
    r
}

fn paragraph(spans: &[Span]) -> Paragraph {
    let mut p = Paragraph::new();
    for s in spans {
        p = match &s.link {
            Some(url) => p.add_hyperlink(
                Hyperlink::new(url.clone(), HyperlinkType::External).add_run(run(s)),
            ),
            None => p.add_run(run(s)),
        };
    }
    p
}

fn levels(abs: usize, ordered: bool) -> AbstractNumbering {
    let mut a = AbstractNumbering::new(abs);
    for lvl in 0..9 {
        let (fmt, text) = if ordered {
            ("decimal", format!("%{}.", lvl + 1))
        } else {
            (
                "bullet",
                ["\u{2022}", "\u{25e6}", "\u{25aa}"][lvl % 3].to_string(),
            )
        };
        a = a.add_level(
            Level::new(
                lvl,
                Start::new(1),
                NumberFormat::new(fmt),
                LevelText::new(text),
                LevelJc::new("left"),
            )
            .indent(
                Some(360 * (lvl as i32 + 1)),
                Some(SpecialIndentType::Hanging(360)),
                None,
                None,
            ),
        );
    }
    a
}

impl Ctx<'_> {
    fn blocks(&mut self, blocks: &[Block], indent: i32, out: &mut Vec<Out>) {
        for b in blocks {
            self.block(b, indent, out);
        }
    }

    fn indented(p: Paragraph, indent: i32) -> Paragraph {
        if indent > 0 {
            p.indent(Some(indent), None, None, None)
        } else {
            p
        }
    }

    fn block(&mut self, b: &Block, indent: i32, out: &mut Vec<Out>) {
        match b {
            Block::Heading(level, spans) => {
                let l = (*level).clamp(1, 6);
                out.push(Out::p(paragraph(spans).style(&format!("Heading{l}"))));
            }
            Block::Para(spans) => out.push(Out::p(Self::indented(paragraph(spans), indent))),
            Block::List {
                ordered,
                start,
                items,
            } => self.list(*ordered, *start, items, 0, indent, out),
            Block::Code { text, .. } => {
                let mut r = Run::new()
                    .fonts(RunFonts::new().ascii(MONO).hi_ansi(MONO).cs(MONO))
                    .size(18);
                for (i, line) in text.trim_end_matches('\n').split('\n').enumerate() {
                    if i > 0 {
                        r = r.add_break(BreakType::TextWrapping);
                    }
                    r = r.add_text(line.replace('\t', "    "));
                }
                let p = Paragraph::new()
                    .add_run(r)
                    .line_spacing(LineSpacing::new().before(60).after(60));
                let cell = TableCell::new()
                    .add_paragraph(p)
                    .shading(Shading::new().shd_type(ShdType::Clear).fill("F4F4F5"))
                    .width(COLUMN - indent.max(0) as usize, WidthType::Dxa);
                let mut t = Table::new(vec![TableRow::new(vec![cell])])
                    .set_grid(vec![COLUMN - indent.max(0) as usize]);
                if indent > 0 {
                    t = t.indent(indent);
                }
                out.push(Out::T(Box::new(t)));
            }
            Block::Quote(inner) => {
                let mut sub = Vec::new();
                self.blocks(inner, indent + 360, &mut sub);
                for o in sub {
                    out.push(match o {
                        Out::P(p) => Out::p(p.color("555555").italic()),
                        t => t,
                    });
                }
            }
            Block::Table { align, rows } => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let w = (COLUMN - indent.max(0) as usize) / cols;
                let trs: Vec<TableRow> = rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| {
                        TableRow::new(
                            (0..cols)
                                .map(|c| {
                                    let spans: Vec<Span> = row
                                        .get(c)
                                        .cloned()
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(|mut s| {
                                            s.bold |= r == 0;
                                            s
                                        })
                                        .collect();
                                    let a = match align.get(c) {
                                        Some(Align::Center) => AlignmentType::Center,
                                        Some(Align::Right) => AlignmentType::Right,
                                        _ => AlignmentType::Left,
                                    };
                                    let cell = TableCell::new()
                                        .add_paragraph(paragraph(&spans).align(a))
                                        .width(w, WidthType::Dxa);
                                    if r == 0 {
                                        cell.shading(
                                            Shading::new().shd_type(ShdType::Clear).fill("EFEFF1"),
                                        )
                                    } else {
                                        cell
                                    }
                                })
                                .collect(),
                        )
                    })
                    .collect();
                let mut t = Table::new(trs).set_grid(vec![w; cols]);
                if indent > 0 {
                    t = t.indent(indent);
                }
                out.push(Out::T(Box::new(t)));
            }
            Block::Image { src, alt } => {
                let pic = (self.resolve)(src)
                    .and_then(|b| decode_image(&b, DOCX_SIDE))
                    .and_then(|img| {
                        let (w, h) = (img.width(), img.height());
                        let mut png = std::io::Cursor::new(Vec::new());
                        image::DynamicImage::ImageRgba8(img)
                            .write_to(&mut png, image::ImageFormat::Png)
                            .ok()?;
                        // At most the column's width (about 6 in at 96 px an inch).
                        let max_w = 600.;
                        let scale = (max_w / w as f32).min(1.);
                        let emu = |px: f32| (px * 9525.) as u32;
                        Some(
                            Pic::new_with_dimensions(png.into_inner(), w, h)
                                .size(emu(w as f32 * scale), emu(h as f32 * scale)),
                        )
                    });
                let p = match pic {
                    Some(pic) => Paragraph::new().add_run(Run::new().add_image(pic)),
                    None => {
                        let label = if alt.is_empty() {
                            src.as_str()
                        } else {
                            alt.as_str()
                        };
                        Paragraph::new().add_run(
                            Run::new()
                                .add_text(format!("[image: {label}]"))
                                .italic()
                                .color("6B6B70"),
                        )
                    }
                };
                out.push(Out::p(Self::indented(p, indent)));
            }
            Block::Rule => out.push(Out::p(
                Paragraph::new()
                    .add_run(Run::new().add_text("\u{2014}".repeat(3)).color("A0A0A5"))
                    .align(AlignmentType::Center),
            )),
        }
    }

    fn list(
        &mut self,
        ordered: bool,
        start: u32,
        items: &[Item],
        level: usize,
        indent: i32,
        out: &mut Vec<Out>,
    ) {
        // Each list numbers on its own (a Word numbering instance per list).
        let id = self.next_num;
        self.next_num += 1;
        let abs = if ordered { NUMBERS } else { BULLETS };
        self.numberings.push(
            Numbering::new(id, abs).add_override(LevelOverride::new(level).start(start as usize)),
        );
        let level = level.min(8);
        let left = indent + 360 * (level as i32 + 1);
        for item in items {
            let mut first = true;
            for b in &item.blocks {
                match b {
                    Block::Para(spans) if first => {
                        let mut spans = spans.clone();
                        if let Some(done) = item.checked {
                            spans.insert(
                                0,
                                Span {
                                    text: if done { "\u{2611} " } else { "\u{2610} " }.into(),
                                    ..Span::default()
                                },
                            );
                        }
                        out.push(Out::p(
                            paragraph(&spans)
                                .numbering(NumberingId::new(id), IndentLevel::new(level))
                                .indent(
                                    Some(left),
                                    Some(SpecialIndentType::Hanging(360)),
                                    None,
                                    None,
                                ),
                        ));
                    }
                    Block::List {
                        ordered,
                        start,
                        items,
                    } => self.list(*ordered, *start, items, level + 1, indent, out),
                    other => self.block(other, left, out),
                }
                first = false;
            }
        }
    }
}

/// The Word file of the blocks; `title` is kept as the document's title.
pub fn write(blocks: &[Block], title: &str, resolve: &Images) -> Result<Vec<u8>, String> {
    let mut ctx = Ctx {
        next_num: 2,
        numberings: Vec::new(),
        resolve,
    };
    let mut out = Vec::new();
    ctx.blocks(blocks, 0, &mut out);
    let mut d = Docx::new()
        .default_fonts(
            RunFonts::new()
                .ascii("Calibri")
                .hi_ansi("Calibri")
                .cs("Calibri"),
        )
        .default_size(22)
        .add_abstract_numbering(levels(BULLETS, false))
        .add_abstract_numbering(levels(NUMBERS, true))
        .custom_property("title", title);
    for (i, size) in HEADING_SIZES.iter().enumerate() {
        let n = i + 1;
        d = d.add_style(
            Style::new(format!("Heading{n}"), StyleType::Paragraph)
                .name(format!("heading {n}"))
                .based_on("Normal")
                .next("Normal")
                .q_format(true)
                .outline_lvl(i)
                .size(*size)
                .bold()
                .line_spacing(LineSpacing::new().before(240).after(80)),
        );
    }
    for n in ctx.numberings {
        d = d.add_numbering(n);
    }
    for o in out {
        d = match o {
            Out::P(p) => d.add_paragraph(*p),
            Out::T(t) => d.add_table(*t),
        };
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    d.build().pack(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse;

    #[test]
    fn reads_back_with_its_headings_lists_tables_and_code() {
        let md = "# Plan <one> & two\n\nIntro with a [link](https://example.com).\n\n\
                  - first\n- second\n  1. nested\n\n```\nlet x = 1;\n```\n\n\
                  | Name | Value |\n|---|---|\n| alpha | 42 |\n";
        let bytes = write(&parse(md), "Plan", &|_| None).unwrap();
        let doc = docx_rs::read_docx(&bytes).expect("a docx that reads back");
        let json = doc.json();
        assert!(json.contains("Heading1"));
        assert!(json.contains("Plan <one> & two"));
        assert!(json.contains("https://example.com"));
        assert!(json.contains("\"numberingProperty\""));
        assert!(json.contains("alpha") && json.contains("42"));
        assert!(json.contains("let x = 1;"));
        assert!(json.contains("Consolas"));
    }
}
