//! The blocks as a PDF: laid out here on A4 pages (words wrapped by the fonts' own advances,
//! page breaks, list markers, table columns), then written with `pdf-writer` with the app's
//! bundled fonts embedded whole (Geist for text, JetBrains Mono for code; both OFL, latin
//! subsets of about 33 and 57 KB). A character the fonts don't have shows as `?`.

use std::collections::BTreeMap;
use std::io::Write as _;

use pdf_writer::types::{ActionType, AnnotationType, CidFontType, FontFlags, SystemInfo};
use pdf_writer::{Content, Filter, Finish as _, Name, Pdf, Rect, Ref, Str, TextStr};

use crate::model::{decode_image, Align, Block, Span};
use crate::Images;

const REGULAR: &[u8] = include_bytes!("../../app/assets/fonts/Geist-400.ttf");
const BOLD: &[u8] = include_bytes!("../../app/assets/fonts/Geist-700.ttf");
const MONO: &[u8] = include_bytes!("../../app/assets/fonts/JetBrainsMono-400.ttf");
const MONO_BOLD: &[u8] = include_bytes!("../../app/assets/fonts/JetBrainsMono-700.ttf");

pub const PAGE_W: f32 = 595.28;
pub const PAGE_H: f32 = 841.89;
const MARGIN: f32 = 56.;
const BODY: f32 = 10.5;
const CODE: f32 = 9.;
const LEADING: f32 = 1.45;

const TEXT: [f32; 3] = [0.1, 0.1, 0.12];
const MUTED: [f32; 3] = [0.42, 0.42, 0.45];
const LINK: [f32; 3] = [0.05, 0.33, 0.75];
const HAIRLINE: [f32; 3] = [0.8, 0.8, 0.82];
const CODE_BG: [f32; 3] = [0.955, 0.955, 0.96];
const HEAD_BG: [f32; 3] = [0.94, 0.94, 0.95];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Face {
    Regular,
    Bold,
    Mono,
    MonoBold,
}

impl Face {
    const ALL: [Face; 4] = [Face::Regular, Face::Bold, Face::Mono, Face::MonoBold];

    fn data(self) -> &'static [u8] {
        match self {
            Face::Regular => REGULAR,
            Face::Bold => BOLD,
            Face::Mono => MONO,
            Face::MonoBold => MONO_BOLD,
        }
    }

    fn base_name(self) -> &'static [u8] {
        match self {
            Face::Regular => b"Geist-Regular",
            Face::Bold => b"Geist-Bold",
            Face::Mono => b"JetBrainsMono-Regular",
            Face::MonoBold => b"JetBrainsMono-Bold",
        }
    }

    fn res(self) -> Name<'static> {
        Name(match self {
            Face::Regular => b"F0",
            Face::Bold => b"F1",
            Face::Mono => b"F2",
            Face::MonoBold => b"F3",
        })
    }

    /// The face to try when this one lacks a character.
    fn other(self) -> Face {
        match self {
            Face::Regular => Face::Mono,
            Face::Bold => Face::MonoBold,
            Face::Mono => Face::Regular,
            Face::MonoBold => Face::Bold,
        }
    }
}

struct Fonts {
    faces: Vec<ttf_parser::Face<'static>>,
    /// Glyphs drawn, per face: glyph id → the character it shows.
    used: BTreeMap<Face, BTreeMap<u16, char>>,
}

impl Fonts {
    fn new() -> Self {
        Fonts {
            faces: Face::ALL
                .iter()
                .map(|f| ttf_parser::Face::parse(f.data(), 0).expect("a bundled font"))
                .collect(),
            used: BTreeMap::new(),
        }
    }

    fn face(&self, f: Face) -> &ttf_parser::Face<'static> {
        &self.faces[f as usize]
    }

    /// The face and glyph that draw `c`: this face, the other family, else `?`.
    fn glyph(&self, f: Face, c: char) -> (Face, u16) {
        for face in [f, f.other()] {
            if let Some(g) = self.face(face).glyph_index(c) {
                return (face, g.0);
            }
        }
        (f, self.face(f).glyph_index('?').map_or(0, |g| g.0))
    }

    fn advance(&self, f: Face, gid: u16, size: f32) -> f32 {
        let face = self.face(f);
        let adv = face
            .glyph_hor_advance(ttf_parser::GlyphId(gid))
            .unwrap_or(0);
        adv as f32 / face.units_per_em() as f32 * size
    }

    fn width(&self, f: Face, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|c| {
                let (face, g) = self.glyph(f, c);
                self.advance(face, g, size)
            })
            .sum()
    }
}

/// One drawing step on a page, in PDF points from the page's bottom left.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Text {
        face: Face,
        size: f32,
        x: f32,
        y: f32,
        text: String,
        color: [f32; 3],
        italic: bool,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: [f32; 3],
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: [f32; 3],
    },
    Image {
        idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
}

#[derive(Debug, Default, Clone)]
pub struct Page {
    pub ops: Vec<Op>,
    /// Link areas (x1, y1, x2, y2) and where they go.
    pub links: Vec<([f32; 4], String)>,
}

/// The laid-out document: what each page draws, and the images it draws.
pub struct Layout {
    pub pages: Vec<Page>,
    images: Vec<(image::RgbaImage, bool)>,
    fonts: Fonts,
}

/// Text as it is set: face, size, colour, and its marks.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    text: String,
    face: Face,
    size: f32,
    color: [f32; 3],
    italic: bool,
    strike: bool,
    underline: bool,
    link: Option<String>,
    width: f32,
    space: bool,
}

/// How a block's text is set.
#[derive(Clone, Copy)]
struct Look {
    size: f32,
    bold: bool,
    color: [f32; 3],
}

struct Writer<'a> {
    fonts: Fonts,
    pages: Vec<Page>,
    images: Vec<(image::RgbaImage, bool)>,
    /// Distance from the page's top to where the next thing goes.
    y: f32,
    /// Quote bars to draw beside every line, by x.
    bars: Vec<f32>,
    resolve: &'a Images<'a>,
}

impl<'a> Writer<'a> {
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("a page")
    }

    fn new_page(&mut self) {
        self.pages.push(Page::default());
        self.y = MARGIN;
    }

    /// Room for `h` more on this page, else a new one (unless this one is still empty).
    fn ensure(&mut self, h: f32) {
        if self.y + h > PAGE_H - MARGIN && self.y > MARGIN + 0.5 {
            self.new_page();
        }
    }

    fn gap(&mut self, h: f32) {
        if self.y > MARGIN + 0.5 {
            self.y += h;
        }
    }

    fn draw_bars(&mut self, top: f32, h: f32) {
        for x in self.bars.clone() {
            self.page().ops.push(Op::Line {
                x1: x,
                y1: PAGE_H - top,
                x2: x,
                y2: PAGE_H - top - h,
                width: 2.,
                color: HAIRLINE,
            });
        }
    }

    /// The spans cut into pieces (words, spaces, line breaks as `\n`) in their faces.
    fn pieces(&self, spans: &[Span], look: Look) -> Vec<Piece> {
        let mut out = Vec::new();
        for s in spans {
            let (face, size) = match (s.code, s.bold || look.bold) {
                (true, false) => (Face::Mono, look.size * 0.9),
                (true, true) => (Face::MonoBold, look.size * 0.9),
                (false, true) => (Face::Bold, look.size),
                (false, false) => (Face::Regular, look.size),
            };
            let color = if s.link.is_some() { LINK } else { look.color };
            let mut word = String::new();
            let flush = |word: &mut String, out: &mut Vec<Piece>, space: bool| {
                if word.is_empty() {
                    return;
                }
                // A character only the other family has is set in it.
                let mut run = String::new();
                let mut run_face = None;
                for c in word.chars() {
                    let (f, _) = self.fonts.glyph(face, c);
                    if run_face.is_some_and(|rf| rf != f) {
                        let rf = run_face.unwrap_or(face);
                        out.push(self.piece(&run, rf, size, color, s, space));
                        run.clear();
                    }
                    run_face = Some(f);
                    run.push(c);
                }
                out.push(self.piece(&run, run_face.unwrap_or(face), size, color, s, space));
                word.clear();
            };
            for c in s.text.chars() {
                match c {
                    '\n' => {
                        flush(&mut word, &mut out, false);
                        out.push(Piece {
                            text: "\n".into(),
                            face,
                            size,
                            color,
                            italic: false,
                            strike: false,
                            underline: false,
                            link: None,
                            width: 0.,
                            space: true,
                        });
                    }
                    c if c.is_whitespace() => {
                        flush(&mut word, &mut out, false);
                        word.push(' ');
                        flush(&mut word, &mut out, true);
                    }
                    c => word.push(c),
                }
            }
            flush(&mut word, &mut out, false);
        }
        out
    }

    fn piece(
        &self,
        text: &str,
        face: Face,
        size: f32,
        color: [f32; 3],
        s: &Span,
        space: bool,
    ) -> Piece {
        Piece {
            text: text.to_string(),
            face,
            size,
            color,
            italic: s.italic,
            strike: s.strike,
            underline: s.link.is_some(),
            link: s.link.clone(),
            width: self.fonts.width(face, text, size),
            space,
        }
    }

    /// The pieces broken into lines of at most `width`; a word longer than a line is cut.
    fn lines(&self, pieces: Vec<Piece>, width: f32) -> Vec<Vec<Piece>> {
        let mut lines: Vec<Vec<Piece>> = vec![Vec::new()];
        let mut w = 0.;
        for p in pieces {
            if p.text == "\n" {
                lines.push(Vec::new());
                w = 0.;
                continue;
            }
            if p.space {
                if !lines.last().is_some_and(|l| l.is_empty()) {
                    w += p.width;
                    lines.last_mut().expect("a line").push(p);
                }
                continue;
            }
            if w + p.width > width && w > 0. {
                // Trailing spaces stay behind.
                while lines.last().and_then(|l| l.last()).is_some_and(|l| l.space) {
                    lines.last_mut().expect("a line").pop();
                }
                lines.push(Vec::new());
                w = 0.;
            }
            if p.width > width {
                // Cut by characters.
                let mut part = String::new();
                for c in p.text.chars() {
                    let next = format!("{part}{c}");
                    if self.fonts.width(p.face, &next, p.size) > width - w && !part.is_empty() {
                        let mut q = p.clone();
                        q.width = self.fonts.width(p.face, &part, p.size);
                        q.text = std::mem::take(&mut part);
                        lines.last_mut().expect("a line").push(q);
                        lines.push(Vec::new());
                        w = 0.;
                    }
                    part.push(c);
                }
                let mut q = p.clone();
                q.width = self.fonts.width(p.face, &part, p.size);
                q.text = part;
                w += q.width;
                lines.last_mut().expect("a line").push(q);
                continue;
            }
            w += p.width;
            lines.last_mut().expect("a line").push(p);
        }
        while lines.len() > 1 && lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines
    }

    fn line_height(line: &[Piece], look: Look) -> f32 {
        line.iter().map(|p| p.size).fold(look.size, f32::max) * LEADING
    }

    /// Sets one line at `x` (aligned in `width`) at the current y, then moves down.
    fn emit_line(&mut self, line: &[Piece], x: f32, width: f32, align: Align, look: Look) {
        let h = Self::line_height(line, look);
        self.ensure(h);
        let top = self.y;
        let baseline = PAGE_H - (top + h * 0.72);
        let used: f32 = line.iter().map(|p| p.width).sum();
        let mut px = match align {
            Align::Left => x,
            Align::Center => x + (width - used).max(0.) / 2.,
            Align::Right => x + (width - used).max(0.),
        };
        for p in line {
            if !p.space {
                self.page().ops.push(Op::Text {
                    face: p.face,
                    size: p.size,
                    x: px,
                    y: baseline,
                    text: p.text.clone(),
                    color: p.color,
                    italic: p.italic,
                });
            }
            if p.underline || p.strike {
                let y = if p.strike {
                    baseline + p.size * 0.3
                } else {
                    baseline - p.size * 0.12
                };
                self.page().ops.push(Op::Line {
                    x1: px,
                    y1: y,
                    x2: px + p.width,
                    y2: y,
                    width: 0.5,
                    color: p.color,
                });
            }
            if let Some(url) = &p.link {
                let rect = [
                    px,
                    baseline - p.size * 0.25,
                    px + p.width,
                    baseline + p.size * 0.8,
                ];
                self.page().links.push((rect, url.clone()));
            }
            px += p.width;
        }
        self.draw_bars(top, h);
        self.y += h;
    }

    fn text_block(&mut self, spans: &[Span], x: f32, width: f32, look: Look) {
        let pieces = self.pieces(spans, look);
        for line in self.lines(pieces, width) {
            self.emit_line(&line, x, width, Align::Left, look);
        }
    }

    fn blocks(&mut self, blocks: &[Block], x: f32, width: f32, tight: bool) {
        for (i, b) in blocks.iter().enumerate() {
            if i > 0 {
                self.gap(if tight { 3. } else { 7. });
            }
            self.block(b, x, width, tight);
        }
    }

    fn block(&mut self, b: &Block, x: f32, width: f32, tight: bool) {
        let body = Look {
            size: BODY,
            bold: false,
            color: if self.bars.is_empty() { TEXT } else { MUTED },
        };
        match b {
            Block::Heading(level, spans) => {
                let size = [20., 16., 13.5, 12., 11., 10.5][(*level as usize).clamp(1, 6) - 1];
                self.gap(if *level <= 2 { 10. } else { 6. });
                // Not alone at a page's foot: with room for a line or two after it.
                self.ensure(size * LEADING + BODY * LEADING * 2.);
                let look = Look {
                    size,
                    bold: true,
                    color: TEXT,
                };
                self.text_block(spans, x, width, look);
                if *level <= 2 {
                    self.y += 2.;
                    let y = PAGE_H - self.y;
                    self.page().ops.push(Op::Line {
                        x1: x,
                        y1: y,
                        x2: x + width,
                        y2: y,
                        width: 0.5,
                        color: HAIRLINE,
                    });
                    self.y += 2.;
                }
            }
            Block::Para(spans) => self.text_block(spans, x, width, body),
            Block::List {
                ordered,
                start,
                items,
            } => {
                let indent = 18.;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.gap(2.);
                    }
                    let marker = match (item.checked, ordered) {
                        (Some(true), _) => "[x]".to_string(),
                        (Some(false), _) => "[ ]".to_string(),
                        (None, true) => format!("{}.", *start as usize + i),
                        (None, false) => "\u{2022}".to_string(),
                    };
                    let face = Face::Regular;
                    let mw = self.fonts.width(face, &marker, BODY);
                    // The marker on the item's first line (made room for here).
                    self.ensure(BODY * LEADING);
                    let y = PAGE_H - (self.y + BODY * LEADING * 0.72);
                    self.page().ops.push(Op::Text {
                        face,
                        size: BODY,
                        x: x + indent - mw - 5.,
                        y,
                        text: marker,
                        color: body.color,
                        italic: false,
                    });
                    self.blocks(&item.blocks, x + indent, width - indent, true);
                }
            }
            Block::Code { text, .. } => {
                let pad = 8.;
                let look = Look {
                    size: CODE,
                    bold: false,
                    color: TEXT,
                };
                let lh = CODE * LEADING;
                let mut lines: Vec<String> = Vec::new();
                for raw in text.trim_end_matches('\n').split('\n') {
                    let raw = raw.replace('\t', "    ");
                    // Cut by characters: code keeps its spaces.
                    let mut cur = String::new();
                    for c in raw.chars() {
                        let next = format!("{cur}{c}");
                        if self.fonts.width(Face::Mono, &next, CODE) > width - pad * 2.
                            && !cur.is_empty()
                        {
                            lines.push(std::mem::take(&mut cur));
                        }
                        cur.push(c);
                    }
                    lines.push(cur);
                }
                self.ensure(lh + pad * 2.);
                self.code_bg(x, width, pad);
                for l in &lines {
                    if self.y + lh > PAGE_H - MARGIN {
                        self.new_page();
                    }
                    let top = self.y;
                    self.page().ops.push(Op::Rect {
                        x,
                        y: PAGE_H - top - lh,
                        w: width,
                        h: lh,
                        fill: CODE_BG,
                    });
                    if !l.is_empty() {
                        self.page().ops.push(Op::Text {
                            face: Face::Mono,
                            size: CODE,
                            x: x + pad,
                            y: PAGE_H - (top + lh * 0.72),
                            text: l.clone(),
                            color: look.color,
                            italic: false,
                        });
                    }
                    self.draw_bars(top, lh);
                    self.y += lh;
                }
                self.code_bg(x, width, pad);
            }
            Block::Quote(inner) => {
                self.bars.push(x + 1.);
                self.blocks(inner, x + 12., width - 12., tight);
                self.bars.pop();
            }
            Block::Table { align, rows } => self.table(align, rows, x, width),
            Block::Image { src, alt } => {
                let img = (self.resolve)(src).and_then(|b| {
                    let photo = image::guess_format(&b).ok() == Some(image::ImageFormat::Jpeg);
                    decode_image(&b, 1600).map(|i| (i, photo))
                });
                match img {
                    Some((img, photo)) => {
                        let (pw, ph) = (img.width() as f32 * 0.75, img.height() as f32 * 0.75);
                        let max_h = (PAGE_H - MARGIN * 2.) * 0.6;
                        let scale = (width / pw).min(max_h / ph).min(1.);
                        let (w, h) = (pw * scale, ph * scale);
                        self.ensure(h);
                        let idx = self.images.len();
                        self.images.push((img, photo));
                        let y = PAGE_H - self.y - h;
                        self.page().ops.push(Op::Image { idx, x, y, w, h });
                        self.draw_bars(self.y, h);
                        self.y += h;
                    }
                    None => {
                        let label = if alt.is_empty() {
                            src.clone()
                        } else {
                            alt.clone()
                        };
                        let spans = [Span {
                            text: format!("[image: {label}]"),
                            italic: true,
                            ..Span::default()
                        }];
                        let look = Look {
                            color: MUTED,
                            ..body
                        };
                        self.text_block(&spans, x, width, look);
                    }
                }
            }
            Block::Rule => {
                self.gap(4.);
                self.ensure(8.);
                let y = PAGE_H - self.y - 4.;
                self.page().ops.push(Op::Line {
                    x1: x,
                    y1: y,
                    x2: x + width,
                    y2: y,
                    width: 0.5,
                    color: HAIRLINE,
                });
                self.y += 8.;
            }
        }
    }

    /// A code block's padding above or below.
    fn code_bg(&mut self, x: f32, width: f32, pad: f32) {
        self.ensure(pad);
        let top = self.y;
        self.page().ops.push(Op::Rect {
            x,
            y: PAGE_H - top - pad,
            w: width,
            h: pad,
            fill: CODE_BG,
        });
        self.draw_bars(top, pad);
        self.y += pad;
    }

    fn table(&mut self, align: &[Align], rows: &[Vec<Vec<Span>>], x: f32, width: f32) {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let pad = 5.;
        let body = Look {
            size: BODY * 0.95,
            bold: false,
            color: TEXT,
        };
        let head = Look { bold: true, ..body };
        // Each column's widest line and widest word.
        let mut natural = vec![0f32; cols];
        let mut least = vec![0f32; cols];
        for (r, row) in rows.iter().enumerate() {
            let look = if r == 0 { head } else { body };
            for (c, cell) in row.iter().enumerate() {
                let pieces = self.pieces(cell, look);
                let full: f32 = pieces.iter().map(|p| p.width).sum();
                let word = pieces
                    .iter()
                    .filter(|p| !p.space)
                    .map(|p| p.width)
                    .fold(0., f32::max);
                natural[c] = natural[c].max(full + pad * 2.);
                least[c] = least[c].max((word + pad * 2.).min(width / cols as f32));
            }
        }
        let total: f32 = natural.iter().sum();
        let widths: Vec<f32> = if total <= width {
            // Filled out to the column, each in proportion.
            natural.iter().map(|w| w * width / total).collect()
        } else {
            let base: f32 = least.iter().sum();
            let extra = (width - base).max(0.);
            let want: f32 = natural.iter().zip(&least).map(|(n, l)| n - l).sum();
            natural
                .iter()
                .zip(&least)
                .map(|(n, l)| {
                    l + if want > 0. {
                        (n - l) / want * extra
                    } else {
                        0.
                    }
                })
                .collect()
        };
        for (r, row) in rows.iter().enumerate() {
            let look = if r == 0 { head } else { body };
            let cells: Vec<Vec<Vec<Piece>>> = (0..cols)
                .map(|c| {
                    let spans = row.get(c).map(Vec::as_slice).unwrap_or(&[]);
                    let pieces = self.pieces(spans, look);
                    self.lines(pieces, widths[c] - pad * 2.)
                })
                .collect();
            let lh = look.size * LEADING;
            let h = cells.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32 * lh + pad * 2.;
            self.ensure(h);
            let top = self.y;
            let mut cx = x;
            for (c, lines) in cells.iter().enumerate() {
                let w = widths[c];
                let (bx, by) = (cx, PAGE_H - top - h);
                if r == 0 {
                    self.page().ops.push(Op::Rect {
                        x: bx,
                        y: by,
                        w,
                        h,
                        fill: HEAD_BG,
                    });
                }
                for (x1, y1, x2, y2) in [
                    (bx, by, bx + w, by),
                    (bx, by + h, bx + w, by + h),
                    (bx, by, bx, by + h),
                    (bx + w, by, bx + w, by + h),
                ] {
                    self.page().ops.push(Op::Line {
                        x1,
                        y1,
                        x2,
                        y2,
                        width: 0.5,
                        color: HAIRLINE,
                    });
                }
                self.y = top + pad;
                let a = align.get(c).copied().unwrap_or(Align::Left);
                for line in lines {
                    self.emit_line(line, cx + pad, w - pad * 2., a, look);
                }
                cx += w;
            }
            self.y = top + h;
        }
    }
}

/// Lays the blocks out on pages (`title` is the document's, shown in the viewer's title bar).
pub fn layout(blocks: &[Block], resolve: &Images) -> Layout {
    let mut w = Writer {
        fonts: Fonts::new(),
        pages: Vec::new(),
        images: Vec::new(),
        y: MARGIN,
        bars: Vec::new(),
        resolve,
    };
    w.new_page();
    w.blocks(blocks, MARGIN, PAGE_W - MARGIN * 2., false);
    // Page numbers.
    let n = w.pages.len();
    if n > 1 {
        for i in 0..n {
            let label = format!("{} / {n}", i + 1);
            let lw = w.fonts.width(Face::Regular, &label, 8.);
            w.pages[i].ops.push(Op::Text {
                face: Face::Regular,
                size: 8.,
                x: (PAGE_W - lw) / 2.,
                y: MARGIN / 2.,
                text: label,
                color: MUTED,
                italic: false,
            });
        }
    }
    Layout {
        pages: w.pages,
        images: w.images,
        fonts: w.fonts,
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// The PDF file of a layout.
pub fn write(mut lay: Layout, title: &str) -> Vec<u8> {
    let mut next = 1;
    let mut id = || {
        let r = Ref::new(next);
        next += 1;
        r
    };
    let catalog = id();
    let tree = id();
    let info = id();
    let mut pdf = Pdf::new();
    // The glyphs each face draws, gathered while the pages' text is encoded.
    let mut contents: Vec<Vec<u8>> = Vec::new();
    for page in &lay.pages {
        let mut c = Content::new();
        for op in &page.ops {
            match op {
                Op::Text {
                    face,
                    size,
                    x,
                    y,
                    text,
                    color,
                    italic,
                } => {
                    let mut bytes = Vec::with_capacity(text.len() * 2);
                    for ch in text.chars() {
                        let (f, g) = lay.fonts.glyph(*face, ch);
                        // `pieces` already split runs by face; a stray one falls back to `?`.
                        let g = if f == *face {
                            g
                        } else {
                            lay.fonts.glyph(*face, '?').1
                        };
                        lay.fonts.used.entry(*face).or_default().insert(g, ch);
                        bytes.extend(g.to_be_bytes());
                    }
                    c.set_fill_rgb(color[0], color[1], color[2]);
                    c.begin_text();
                    c.set_font(face.res(), *size);
                    let skew = if *italic { 0.2 } else { 0. };
                    c.set_text_matrix([1., 0., skew, 1., *x, *y]);
                    c.show(Str(&bytes));
                    c.end_text();
                }
                Op::Rect { x, y, w, h, fill } => {
                    c.set_fill_rgb(fill[0], fill[1], fill[2]);
                    c.rect(*x, *y, *w, *h);
                    c.fill_nonzero();
                }
                Op::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width,
                    color,
                } => {
                    c.set_stroke_rgb(color[0], color[1], color[2]);
                    c.set_line_width(*width);
                    c.move_to(*x1, *y1);
                    c.line_to(*x2, *y2);
                    c.stroke();
                }
                Op::Image { idx, x, y, w, h } => {
                    c.save_state();
                    c.transform([*w, 0., 0., *h, *x, *y]);
                    c.x_object(Name(format!("Im{idx}").as_bytes()));
                    c.restore_state();
                }
            }
        }
        contents.push(deflate(&c.finish()));
    }

    // Fonts: Type0 over a CID font, the font file embedded whole, a ToUnicode map.
    let mut font_refs: Vec<(Face, Ref)> = Vec::new();
    for (face, glyphs) in &lay.fonts.used {
        let (t0, cid, desc, file, cmap) = (id(), id(), id(), id(), id());
        font_refs.push((*face, t0));
        let f = lay.fonts.face(*face);
        let upem = f.units_per_em() as f32;
        let to1000 = |v: f32| v * 1000. / upem;
        pdf.type0_font(t0)
            .base_font(Name(face.base_name()))
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap);
        let info_sys = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        {
            let mut cf = pdf.cid_font(cid);
            cf.subtype(CidFontType::Type2)
                .base_font(Name(face.base_name()))
                .system_info(info_sys)
                .font_descriptor(desc)
                .default_width(0.)
                .cid_to_gid_map_predefined(Name(b"Identity"));
            let mut w = cf.widths();
            for g in glyphs.keys() {
                let adv = f.glyph_hor_advance(ttf_parser::GlyphId(*g)).unwrap_or(0) as f32;
                w.consecutive(*g, [to1000(adv)]);
            }
        }
        let bb = f.global_bounding_box();
        let mut flags = FontFlags::NON_SYMBOLIC;
        if matches!(face, Face::Mono | Face::MonoBold) {
            flags |= FontFlags::FIXED_PITCH;
        }
        pdf.font_descriptor(desc)
            .name(Name(face.base_name()))
            .flags(flags)
            .bbox(Rect::new(
                to1000(bb.x_min as f32),
                to1000(bb.y_min as f32),
                to1000(bb.x_max as f32),
                to1000(bb.y_max as f32),
            ))
            .italic_angle(0.)
            .ascent(to1000(f.ascender() as f32))
            .descent(to1000(f.descender() as f32))
            .cap_height(to1000(f.capital_height().unwrap_or(f.ascender()) as f32))
            .stem_v(if matches!(face, Face::Bold | Face::MonoBold) {
                140.
            } else {
                80.
            })
            .font_file2(file);
        let data = face.data();
        pdf.stream(file, &deflate(data))
            .filter(Filter::FlateDecode)
            .pair(Name(b"Length1"), data.len() as i32);
        let mut map = pdf_writer::types::UnicodeCmap::new(Name(b"Custom"), info_sys);
        for (g, ch) in glyphs {
            map.pair(*g, *ch);
        }
        pdf.cmap(cmap, &map.finish());
    }

    // Images: RGB, with their transparency as a soft mask when they have any.
    let mut image_refs: Vec<Ref> = Vec::new();
    for (img, photo) in &lay.images {
        let (xo, w, h) = (id(), img.width() as i32, img.height() as i32);
        image_refs.push(xo);
        let rgb: Vec<u8> = img
            .pixels()
            .flat_map(|p| [p.0[0], p.0[1], p.0[2]])
            .collect();
        let alpha: Vec<u8> = img.pixels().map(|p| p.0[3]).collect();
        let mask = alpha.iter().any(|a| *a < 255).then(&mut id);
        // A photo stays JPEG (a tenth of the size); screenshots and drawings stay lossless.
        let jpeg = (*photo && mask.is_none())
            .then(|| {
                let mut out = Vec::new();
                let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
                image::DynamicImage::ImageRgba8(img.clone())
                    .to_rgb8()
                    .write_with_encoder(enc)
                    .ok()
                    .map(|_| out)
            })
            .flatten();
        let (data, filter) = match jpeg {
            Some(j) => (j, Filter::DctDecode),
            None => (deflate(&rgb), Filter::FlateDecode),
        };
        let mut x = pdf.image_xobject(xo, &data);
        x.width(w).height(h);
        x.filter(filter);
        x.color_space().device_rgb();
        x.bits_per_component(8);
        if let Some(m) = mask {
            x.s_mask(m);
        }
        x.finish();
        if let Some(m) = mask {
            let data = deflate(&alpha);
            let mut s = pdf.image_xobject(m, &data);
            s.width(w).height(h);
            s.filter(Filter::FlateDecode);
            s.color_space().device_gray();
            s.bits_per_component(8);
        }
    }

    let mut page_refs = Vec::new();
    for (i, page) in lay.pages.iter().enumerate() {
        let (pid, cid) = (id(), id());
        page_refs.push(pid);
        let annots: Vec<Ref> = page.links.iter().map(|_| id()).collect();
        for ((rect, url), aid) in page.links.iter().zip(&annots) {
            let mut a = pdf.annotation(*aid);
            a.subtype(AnnotationType::Link)
                .rect(Rect::new(rect[0], rect[1], rect[2], rect[3]))
                .border(0., 0., 0., None);
            a.action()
                .action_type(ActionType::Uri)
                .uri(Str(url.as_bytes()));
        }
        pdf.stream(cid, &contents[i]).filter(Filter::FlateDecode);
        let mut p = pdf.page(pid);
        p.parent(tree)
            .media_box(Rect::new(0., 0., PAGE_W, PAGE_H))
            .contents(cid);
        if !annots.is_empty() {
            p.annotations(annots);
        }
        let mut res = p.resources();
        {
            let mut fonts = res.fonts();
            for (face, r) in &font_refs {
                fonts.pair(face.res(), *r);
            }
        }
        if !image_refs.is_empty() {
            let mut xs = res.x_objects();
            for (n, r) in image_refs.iter().enumerate() {
                xs.pair(Name(format!("Im{n}").as_bytes()), *r);
            }
        }
    }
    pdf.pages(tree)
        .kids(page_refs.iter().copied())
        .count(page_refs.len() as i32);
    pdf.catalog(catalog).pages(tree);
    pdf.document_info(info)
        .title(TextStr(title))
        .creator(TextStr("Wraithgrid"))
        .producer(TextStr("Wraithgrid"));
    pdf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse;

    fn texts(l: &Layout) -> Vec<(usize, Face, f32, String)> {
        l.pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.ops.iter().filter_map(move |o| match o {
                    Op::Text {
                        face, size, text, ..
                    } => Some((i, *face, *size, text.clone())),
                    _ => None,
                })
            })
            .collect()
    }

    #[test]
    fn headings_lists_code_and_tables_are_set_as_such() {
        let md = "# Big title\n\nA paragraph with **bold** and `code`.\n\n- first\n- second\n\n\
                  1. one\n2. two\n\n```\nlet x = 1;\n```\n\n| Name | Value |\n|---|--:|\n| alpha | 42 |\n";
        let l = layout(&parse(md), &|_| None);
        let t = texts(&l);
        assert!(t.contains(&(0, Face::Bold, 20., "Big".into())));
        assert!(t.iter().any(|x| x.1 == Face::Bold && x.3 == "bold"));
        assert!(t.iter().any(|x| x.1 == Face::Mono && x.3 == "code"));
        assert!(t.iter().any(|x| x.3 == "\u{2022}"));
        assert!(t.iter().any(|x| x.3 == "2."));
        assert!(t.iter().any(|x| x.1 == Face::Mono && x.3 == "let x = 1;"));
        // The header row is bold, the body regular, on the same line across columns.
        let y_of = |s: &str| {
            l.pages[0].ops.iter().find_map(|o| match o {
                Op::Text { text, y, .. } if text == s => Some(*y),
                _ => None,
            })
        };
        assert!(t.iter().any(|x| x.1 == Face::Bold && x.3 == "Name"));
        assert_eq!(y_of("alpha"), y_of("42"));
        assert_eq!(y_of("Name"), y_of("Value"));
        assert!(y_of("alpha") < y_of("Name"));
    }

    #[test]
    fn long_documents_break_into_numbered_pages() {
        let md = "word ".repeat(4000);
        let l = layout(&parse(&md), &|_| None);
        assert!(l.pages.len() > 2);
        let last = texts(&l).last().cloned().unwrap();
        assert_eq!(last.3, format!("{} / {}", l.pages.len(), l.pages.len()));
        // Every line sits inside the page.
        for p in &l.pages {
            for o in &p.ops {
                if let Op::Text { x, y, .. } = o {
                    assert!(*x >= MARGIN - 0.1 && *y > 0. && *y < PAGE_H - MARGIN + 1.);
                }
            }
        }
    }

    #[test]
    fn a_long_word_is_cut_to_the_line() {
        let md = "x".repeat(400);
        let l = layout(&parse(&md), &|_| None);
        let t = texts(&l);
        assert!(t.len() > 2);
        assert_eq!(t.iter().map(|x| x.3.len()).sum::<usize>(), 400);
    }

    #[test]
    fn writes_a_pdf_with_its_fonts_links_and_images() {
        let png = {
            let img = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 30, 128]));
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let jpeg = {
            let img = image::RgbImage::from_pixel(64, 48, image::Rgb([20, 120, 200]));
            let mut out = Vec::new();
            image::DynamicImage::ImageRgb8(img)
                .write_with_encoder(image::codecs::jpeg::JpegEncoder::new(&mut out))
                .unwrap();
            out
        };
        let md = "# Report\n\nSee [the site](https://example.com).\n\n![chart](chart.png)\n\n\
                  ![photo](photo.jpg)\n";
        let l = layout(&parse(md), &|src| match src {
            "chart.png" => Some(png.clone()),
            "photo.jpg" => Some(jpeg.clone()),
            _ => None,
        });
        assert_eq!(l.pages[0].links[0].1, "https://example.com");
        let pdf = write(l, "Report");
        assert!(pdf.starts_with(b"%PDF-"));
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.contains("/Geist-Bold"));
        assert!(s.contains("/URI (https://example.com)"));
        assert!(s.contains("/SMask"));
        assert!(s.contains("/Type /XObject"));
        // The photo stays JPEG; the drawing with transparency is lossless.
        assert!(s.contains("/DCTDecode"));
    }
}
