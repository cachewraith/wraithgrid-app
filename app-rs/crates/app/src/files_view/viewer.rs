//! The open file: its name over it, then code with line numbers, a Markdown page, a picture, or
//! a line saying why it isn't shown; its line ends and encoding under it.

use gpui_kit::component::input::Editor;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::doc::NotShown;
use wraithgrid_files::link;
use wraithgrid_files::place;

use super::{ink, Doc, FilesView, Kind, Shown, TextDoc};
use crate::changes::ui::{self, z, Btn, Pal};

impl Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ink::sync(cx);
        let p = ui::pal(cx);
        let wide = self.wide();
        let has_doc = self.doc().is_some();
        let tree = (wide || self.at_tree || !has_doc).then(|| self.tree_side(&p, window, cx));
        let file = (has_doc && (wide || !self.at_tree)).then(|| self.file_side(&p, window, cx));
        let width = self.width.clone();
        div()
            .id("files")
            .role(Role::Region)
            .aria_label("Files")
            .relative()
            .size_full()
            .min_h(px(0.))
            .flex()
            .text_size(z(13.))
            .text_color(p.tx)
            .on_key_down(cx.listener(Self::file_key))
            .child(
                canvas(
                    move |b, window, cx| {
                        let now = f32::from(b.size.width) / (f32::from(window.rem_size()) / 16.);
                        if (width.replace(now) - now).abs() > 0.5 {
                            crate::page::redraw_soon(window, cx);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(tree.map(|t| {
                if wide && has_doc {
                    t.w(z(260.)).flex_none().border_r_1().border_color(p.hair)
                } else {
                    t
                }
            }))
            .children(file.map(|f| f.flex_1().min_w(px(0.))))
    }
}

/// A plain button's look for the header's words.
fn count(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} bytes"),
        1024..=1_048_575 => format!("{:.1} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

impl FilesView {
    fn file_key(&mut self, _: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) {}

    /// A mark after an open file's name.
    pub(super) fn doc_dot(&self, d: &Doc, p: &Pal, _: &App) -> Option<AnyElement> {
        d.gone.then(|| {
            div()
                .flex_none()
                .text_size(z(12.))
                .text_color(p.warn)
                .child("deleted")
                .into_any_element()
        })
    }

    fn file_side(&mut self, p: &Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let head = self.file_head(p, cx);
        let body = self.file_body(p, window, cx);
        let foot = self.file_foot(p, cx);
        div()
            .size_full()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(head)
            .child(body)
            .children(foot)
    }

    fn file_head(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let wide = self.wide();
        let Some(d) = self.doc() else { return div() };
        let path = d.path.clone();
        let (label, rendered) = (d.label.clone(), d.rendered);
        let tip = SharedString::from(d.path.display().to_string());
        let two = match &d.state {
            Some(Ok(Shown {
                view: Kind::Text(t),
                ..
            })) => t.markdown || t.svg,
            _ => false,
        };
        let dot = self.doc_dot(d, p, cx);
        // Beside the tree, the other open files are a click on the arrows away.
        let many = wide && self.docs.len() > 1;
        div()
            .flex_none()
            .h(z(36.))
            .px(z(8.))
            .flex()
            .items_center()
            .gap(z(6.))
            .border_b_1()
            .border_color(p.hair)
            .when(!wide, |h| {
                h.child(
                    ui::icon_btn("files-back", "Back", "All files", true, p).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.at_tree = true;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                div()
                    .id("files-name")
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(self.path_text(&label, p)),
            )
            .children(dot)
            .when(two, |h| {
                h.child(
                    [(true, "Preview"), (false, "Source")].into_iter().fold(
                        ui::seg("files-two", p)
                            .role(Role::Group)
                            .aria_label("Show as"),
                        |seg, (on, name)| {
                            seg.child(
                                ui::seg_btn(
                                    SharedString::from(format!("files-as-{name}")),
                                    name,
                                    rendered == on,
                                    8.,
                                    12.,
                                    p,
                                )
                                .h(z(22.))
                                .role(Role::Button)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(d) = this.doc_mut() {
                                            d.rendered = on;
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    ),
                )
            })
            .when(many, |h| {
                h.child(
                    ui::icon_btn("files-next", "Skip", "Next open file", true, p).on_click(
                        cx.listener(|this, _, _, cx| {
                            let at = this
                                .docs
                                .iter()
                                .position(|d| Some(&d.path) == this.current.as_ref());
                            let next = at.map_or(0, |i| (i + 1) % this.docs.len());
                            this.current = this.docs.get(next).map(|d| d.path.clone());
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                ui::icon_btn("files-close", "Close", "Close file", true, p)
                    .on_click(cx.listener(move |this, _, _, cx| this.close(&path, cx))),
            )
    }

    fn file_body(&mut self, p: &Pal, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let root = self.root.clone();
        let Some(d) = self.doc_mut() else {
            return div().into_any_element();
        };
        let (path, label, rendered) = (d.path.clone(), d.label.clone(), d.rendered);
        let shown = match &mut d.state {
            None => return ui::empty("Loading\u{2026}", p).into_any_element(),
            Some(Err(e)) => return ui::empty(e.clone(), p).into_any_element(),
            Some(Ok(s)) => s,
        };
        match &mut shown.view {
            Kind::Text(t) if t.markdown && rendered => {
                page(t, &root, &path, cx).unwrap_or_else(|| code(t, &label))
            }
            Kind::Text(t) if t.svg && rendered => {
                let image = t.picture.get_or_insert_with(|| {
                    let text = t.editor.read(cx).text().to_string();
                    std::sync::Arc::new(Image::from_bytes(ImageFormat::Svg, text.into_bytes()))
                });
                picture(image.clone(), None, &label)
            }
            Kind::Text(t) => code(t, &label),
            Kind::Image { image, size } => picture(image.clone(), Some(*size), &label),
            Kind::Pdf => self.elsewhere("PDFs open in your PDF app.", true, p, cx),
            Kind::Not(n) => {
                let n = *n;
                self.elsewhere(n.why(), n == NotShown::BigImage, p, cx)
            }
        }
    }

    /// A file that isn't shown here: why, and where it can be seen. Only a picture or a PDF is
    /// handed to the system to open: anything else could be a program.
    fn elsewhere(
        &self,
        why: &'static str,
        openable: bool,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .p(z(12.))
            .flex()
            .flex_col()
            .items_start()
            .gap(z(10.))
            .child(ui::hint(why, false, p))
            .child(
                div()
                    .flex()
                    .gap(z(8.))
                    .when(openable, |d| {
                        d.child(
                            ui::btn("files-open-with", "Open", Btn::Plain, true, p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(d) = this.doc() {
                                        cx.open_with_system(&d.path);
                                    }
                                }),
                            ),
                        )
                    })
                    .child(
                        ui::btn("files-show-it", "Show in folder", Btn::Ghost, true, p).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.doc() {
                                    cx.reveal_path(&d.path);
                                }
                            }),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// `Ln 12, Col 4 · UTF-8 · LF · Rust`.
    fn file_foot(&mut self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.doc()?;
        let Some(Ok(s)) = &d.state else { return None };
        let mut words: Vec<String> = vec![];
        match &s.view {
            Kind::Text(t) => {
                if !(d.rendered && (t.markdown || t.svg)) {
                    let at = t.editor.read(cx).cursor_position();
                    words.push(format!("Ln {}, Col {}", at.line + 1, at.character + 1));
                }
                words.push(t.format.encoding.label().into());
                words.push(t.format.eol_label().into());
                words.extend(t.lang.map(|l| l.name().to_string()));
            }
            Kind::Image { size: (w, h), .. } => {
                words.push(format!("{w} \u{d7} {h}"));
                words.push(count(s.len));
            }
            _ => words.push(count(s.len)),
        }
        if !d.inside {
            words.push("Outside this folder".into());
        }
        Some(
            div()
                .flex_none()
                .h(z(26.))
                .px(z(12.))
                .flex()
                .items_center()
                .gap(z(14.))
                .overflow_hidden()
                .whitespace_nowrap()
                .border_t_1()
                .border_color(p.hair)
                .text_size(z(12.))
                .text_color(p.fa)
                .children(words),
        )
    }
}

fn code(t: &TextDoc, label: &str) -> AnyElement {
    Editor::new(&t.editor)
        .appearance(false)
        .bordered(false)
        .readonly(true)
        .aria_label(label.to_string())
        .h(relative(1.))
        .text_size(z(12.5))
        .flex_1()
        .min_h(px(0.))
        .into_any_element()
}

/// The Markdown as the chat draws it. Its pictures come from the project only: a page never
/// fetches one from the web.
fn page(
    t: &mut TextDoc,
    root: &std::path::Path,
    path: &std::path::Path,
    cx: &mut Context<FilesView>,
) -> Option<AnyElement> {
    let text = t.editor.read(cx).text().to_string();
    let state = t
        .page
        .get_or_insert_with(|| cx.new(|cx| TextViewState::markdown(&text, cx)))
        .clone();
    let view = cx.entity().downgrade();
    let (root, dir) = (root.to_path_buf(), path.parent()?.to_path_buf());
    let near = dir.clone();
    let md = crate::chat_view::file_page(TextView::new(&state), &text, cx)
        .selectable(true)
        .image_source(move |src| {
            let local = link::target(src).map(|t| near.join(t.path));
            match local.filter(|p| place::rel_of(&root, p).is_some()) {
                Some(path) => path.into(),
                None => ImageSource::Custom(std::sync::Arc::new(|_, _| None)),
            }
        })
        .on_link_click(move |url, _, window, cx| {
            let Some(mut t) = link::target(url) else {
                if url.starts_with("http://") || url.starts_with("https://") {
                    cx.open_url(url);
                }
                return;
            };
            // From the page's own folder.
            if !std::path::Path::new(&t.path).is_absolute() && !t.path.starts_with('~') {
                t.path = dir.join(&t.path).display().to_string();
            }
            let _ = view.update(cx, |v, cx| v.open_target(&t, None, window, cx));
        });
    Some(
        div()
            .id("files-page")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(z(16.))
            .py(z(12.))
            .text_size(z(14.))
            .line_height(relative(1.65))
            .child(md)
            .into_any_element(),
    )
}

fn picture(image: std::sync::Arc<Image>, size: Option<(u32, u32)>, label: &str) -> AnyElement {
    div()
        .id("files-picture")
        .role(Role::Image)
        .aria_label(label.to_string())
        .flex_1()
        .min_h(px(0.))
        .p(z(12.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(image)
                // Never larger than it is; smaller when there is no room.
                .map(|i| match size {
                    Some((w, h)) => i.max_w(px(w as f32)).max_h(px(h as f32)),
                    None => i,
                })
                .size_full()
                .object_fit(ObjectFit::ScaleDown),
        )
        .into_any_element()
}
