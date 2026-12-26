//! The open file: its name over it, then code with line numbers, a Markdown page, a picture, or
//! a line saying why it isn't shown; its line ends and encoding under it.

use gpui_kit::component::input::{Editor, Input, InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::doc::NotShown;
use wraithgrid_files::link;
use wraithgrid_files::place;
use wraithgrid_i18n::t;

use super::edit::page_of;
use super::{ink, Doc, FilesEvent, FilesView, Kind, Shown, TextDoc};
use crate::changes::ui::{self, z, Btn, Pal};

impl Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ink::sync(cx);
        let p = ui::pal(cx);
        let solo = self.solo.is_some();
        let wide = self.wide() && !solo;
        let has_doc = self.doc().is_some();
        let tree =
            (!solo && (wide || self.at_tree || !has_doc)).then(|| self.tree_side(&p, window, cx));
        let file =
            (has_doc && (wide || solo || !self.at_tree)).then(|| self.file_side(&p, window, cx));
        let width = self.width.clone();
        div()
            .id("files")
            .role(Role::Region)
            .aria_label(t!("Files"))
            .track_focus(&self.within)
            .relative()
            .size_full()
            .min_h(px(0.))
            .flex()
            .text_size(z(13.))
            .text_color(p.tx)
            .capture_key_down(cx.listener(Self::file_key))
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

/// `12`, or `12:5` as compilers write a place.
fn line_number(typed: &str) -> Option<u32> {
    let line = typed.trim().split(':').next()?;
    line.parse().ok().filter(|n| *n > 0)
}

/// A size in words.
fn count(n: u64) -> String {
    match n {
        0..=1023 => t!("{n} bytes", n = n),
        1024..=1_048_575 => format!("{:.1} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

impl FilesView {
    /// Save and Go to line, before the editor or the window takes the keys.
    fn file_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if !m.secondary(cx) || m.shift || m.alt {
            return;
        }
        match e.keystroke.key.as_str() {
            "s" => self.save_current(cx),
            "g" if self.doc().is_some_and(|d| d.text().is_some()) => self.ask_line(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Go to line: a box where the line number stands.
    fn ask_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder(t!("Go to line"));
            s.focus(window, cx);
            s
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => {
                    let line = line_number(&input.read(cx).value());
                    this.going = None;
                    if let Some(d) = this.doc_mut() {
                        d.spot = Some(super::Spot { line, near: None });
                    }
                    this.go_to_spot(true, window, cx);
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.going = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        self.going = Some((input, sub));
        cx.notify();
    }

    /// A mark after an open file's name.
    pub(super) fn doc_dot(&self, d: &Doc, p: &Pal, _: &App) -> Option<AnyElement> {
        if d.dirty() && !d.gone {
            return Some(
                div()
                    .id(SharedString::from(format!("files-dot-{}", d.label)))
                    .role(Role::Status)
                    .aria_label(t!("Not saved"))
                    .flex_none()
                    .size(z(7.))
                    .rounded_full()
                    .bg(p.warn)
                    .tooltip(|window, cx| crate::tooltip::tip(t!("Not saved")).build(window, cx))
                    .into_any_element(),
            );
        }
        d.gone.then(|| {
            div()
                .flex_none()
                .text_size(z(12.))
                .text_color(p.warn)
                .child(t!("deleted"))
                .into_any_element()
        })
    }

    fn file_side(&mut self, p: &Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let head = self.file_head(p, cx);
        let ask = self.ask_strip(p, cx);
        let body = self.file_body(p, window, cx);
        let foot = self.file_foot(p, cx);
        div()
            .size_full()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(head)
            .children(self.solo.as_ref().and(self.note.clone()).map(|n| {
                div()
                    .flex_none()
                    .px(z(12.))
                    .py(z(8.))
                    .child(ui::hint(n, false, p))
            }))
            .children(ask)
            .child(body)
            .children(foot)
    }

    fn file_head(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let solo = self.solo.is_some();
        let wide = self.wide() || solo;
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
        let save = (d.dirty() || d.gone) && d.text().is_some() && !self.autosave;
        // Beside the tree, the other open files are a click on the arrows away.
        let many = wide && self.docs.len() > 1;
        let own = path.clone();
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
                    ui::icon_btn("files-back", "Back", t!("All files"), true, p).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.at_tree = true;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                div()
                    .id("files-name")
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(crate::file_icons::file(
                        wraithgrid_files::place::name(&label),
                        16.,
                        p.mu,
                    ))
                    .child(self.path_text(&label, p)),
            )
            .children(dot)
            .when(save, |h| {
                h.child(
                    ui::btn("files-save", t!("Save"), Btn::Plain, true, p)
                        .h(z(24.))
                        .on_click(cx.listener(|this, _, _, cx| this.save_current(cx))),
                )
            })
            .when(two, |h| {
                h.child(
                    [(true, t!("Preview")), (false, t!("Source"))]
                        .into_iter()
                        .fold(
                            ui::seg("files-two", p)
                                .role(Role::Group)
                                .aria_label(t!("Show as")),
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
                    ui::icon_btn("files-next", "Skip", t!("Next open file"), true, p).on_click(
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
            // A tab has its own ✕.
            .when(!solo, |h| {
                h.child(
                    ui::icon_btn("files-tab", "External", t!("Open in a tab"), true, p).on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(FilesEvent::Tab(own.clone(), None));
                        }),
                    ),
                )
                .child(
                    ui::icon_btn("files-close", "Close", t!("Close file"), true, p)
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_close(&path, cx))),
                )
            })
    }

    fn file_body(&mut self, p: &Pal, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let root = self.root.clone();
        let Some(d) = self.doc_mut() else {
            return div().into_any_element();
        };
        let (path, label, rendered) = (d.path.clone(), d.label.clone(), d.rendered);
        if let Some(f) = d.diff.clone() {
            return self.compare_body(f);
        }
        let shown = match &mut d.state {
            None => return ui::empty(t!("Loading\u{2026}"), p).into_any_element(),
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
            Kind::Pdf => self.elsewhere(t!("PDFs open in your PDF app."), true, p, cx),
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
                            ui::btn("files-open-with", t!("Open"), Btn::Plain, true, p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(d) = this.doc() {
                                        cx.open_with_system(&d.path);
                                    }
                                }),
                            ),
                        )
                    })
                    .child(
                        ui::btn("files-show-it", t!("Show in folder"), Btn::Ghost, true, p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.doc() {
                                    cx.reveal_path(&d.path);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    /// `Ln 12, Col 4 · UTF-8 · LF · Rust`.
    fn file_foot(&mut self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.doc()?;
        let Some(Ok(s)) = &d.state else { return None };
        let mut words: Vec<String> = vec![];
        let mut place = None;
        let text = matches!(s.view, Kind::Text(_));
        match &s.view {
            Kind::Text(t) => {
                if !(d.rendered && (t.markdown || t.svg)) {
                    let at = t.editor.read(cx).cursor_position();
                    place = Some(t!(
                        "Ln {line}, Col {character}",
                        line = at.line + 1,
                        character = at.character + 1
                    ));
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
            words.push(t!("Outside this folder").into());
        }
        let tx = p.tx;
        let link = move |id: &'static str, label: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .hover(move |s| s.text_color(tx))
                .child(label)
        };
        let going = self.going.as_ref().map(|(input, _)| {
            div()
                .w(z(96.))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.going = None;
                        cx.notify();
                    }
                }))
                .child(Input::new(input).xsmall())
        });
        let auto = self.autosave;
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
                .map(|f| match going {
                    Some(input) => f.child(input),
                    None => f.children(place.map(|at| {
                        link("files-line", at)
                            .tooltip(|window, cx| {
                                crate::tooltip::tip(t!("Go to line")).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.ask_line(window, cx)))
                    })),
                })
                .children(words)
                .when(text, |f| {
                    f.child(div().flex_1()).child(
                        link(
                            "files-autosave",
                            t!(
                                "Autosave {auto}",
                                auto = if auto { t!("on") } else { t!("off") }
                            ),
                        )
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(FilesEvent::Autosave(!auto))),
                        ),
                    )
                }),
        )
    }
}

fn code(t: &TextDoc, label: &str) -> AnyElement {
    Editor::new(&t.editor)
        .appearance(false)
        .bordered(false)
        .aria_label(label.to_string())
        .h(relative(1.))
        .text_size(z(13.))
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
    let (state, text) = page_of(t, cx);
    let view = cx.entity().downgrade();
    let (root, dir) = (root.to_path_buf(), path.parent()?.to_path_buf());
    let near = dir.clone();
    let md = crate::chat_view::file_page(TextView::new(&state), &text, cx)
        .selectable(true)
        // Its own scroller draws only the blocks on screen.
        .scrollable(true)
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

#[cfg(test)]
mod tests {
    use super::{count, line_number};
    use core::prelude::v1::test;

    #[test]
    fn a_typed_line_and_a_size() {
        assert_eq!(line_number(" 12:5 "), Some(12));
        assert_eq!((line_number("0"), line_number("x")), (None, None));
        assert_eq!(count(12), "12 bytes");
        assert_eq!(count(2048), "2.0 KB");
        assert_eq!(count(3 * 1024 * 1024), "3.0 MB");
    }
}
