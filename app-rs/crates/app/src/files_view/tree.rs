//! The tree's side of the Files tab: the filter box, the rows (only those on screen are made),
//! a row's menu, and the open files over them when the panel is too narrow for both sides.

use crate::tokens::cpx;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::dir::Link;
use wraithgrid_files::place;
use wraithgrid_files::state::Mark;
use wraithgrid_files::tree::Row;
use wraithgrid_i18n::t;

use super::names::What;
use super::{DraggedFile, FilesEvent, FilesView, RowMenu};
use crate::a11y::A11y as _;
use crate::changes::ui::{self, z, Pal};

/// A row's height, px at 100% zoom.
const ROW: f32 = 26.;

/// What a row's menu does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Mention,
    CopyPath,
    Reveal,
    NewFile,
    NewFolder,
    Rename,
    Trash,
}

pub(super) fn mark_color(mark: Mark, p: &Pal) -> Hsla {
    match mark {
        Mark::New => p.ok,
        Mark::Changed => p.warn,
        Mark::Conflict => p.err,
    }
}

impl FilesView {
    pub(super) fn tree_side(
        &mut self,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let filter = self.filter_bar(p, cx);
        let list = if self.found.is_some() {
            self.found_list(p, cx)
        } else {
            self.tree_list(p, cx)
        };
        div()
            .size_full()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(filter)
            .children(self.note.clone().map(|n| {
                div()
                    .id("files-note")
                    .role(Role::Status)
                    .aria_label(n.clone())
                    .flex_none()
                    .px(z(12.))
                    .py(z(6.))
                    .child(ui::hint(n, false, p))
            }))
            .children(self.names_strip(p, cx))
            .when(!self.wide(), |d| d.children(self.open_files(p, cx)))
            .child(list)
            .children(self.row_menu(p, window, cx))
    }

    fn filter_bar(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .px(z(8.))
            .pt(z(2.))
            .pb(z(6.))
            .flex()
            .items_center()
            .gap(z(4.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        let n = this.found.as_ref().map_or(0, Vec::len);
                        match e.keystroke.key.as_str() {
                            "down" if n > 0 => this.found_at = (this.found_at + 1).min(n - 1),
                            "up" if n > 0 => this.found_at = this.found_at.saturating_sub(1),
                            "escape" => this.clear_filter(window, cx),
                            _ => return,
                        }
                        this.scroll
                            .scroll_to_item(this.found_at, ScrollStrategy::Nearest);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .flex()
                    .child(ui::search(&self.filter, p)),
            )
            .child(
                ui::icon_btn("files-fold", "Unzoom", t!("Close all folders"), true, p).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.tree.close_all();
                        this.rebuild(cx);
                    }),
                ),
            )
    }

    /// The open files, listed over the tree while there is no room beside it.
    fn open_files(&self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        if self.docs.is_empty() || self.found.is_some() {
            return None;
        }
        let rows = self.docs.iter().enumerate().map(|(i, d)| {
            let (path, close) = (d.path.clone(), d.path.clone());
            let group = SharedString::from(format!("files-open-{i}"));
            let fill = p.fill;
            div()
                .id(group.clone())
                .group(group.clone())
                .a11y_button(t!("Show {label}", label = d.label))
                .h(z(ROW))
                .px(z(12.))
                .flex()
                .items_center()
                .gap(z(6.))
                .cursor_pointer()
                .child(crate::motion::glow(None, fill, px(0.)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.current = Some(path.clone());
                    this.at_tree = false;
                    this.refresh(cx);
                    cx.notify();
                }))
                .child(crate::file_icons::file(place::name(&d.label), 16., p.mu))
                .child(self.path_text(&d.label, p))
                .children(self.doc_dot(d, p, cx))
                .child(
                    div()
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .child(
                            ui::icon_btn(
                                format!("files-x-{i}"),
                                "Close",
                                t!("Close file"),
                                true,
                                p,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ask_close(&close, cx);
                                },
                            )),
                        ),
                )
        });
        Some(
            div()
                .flex_none()
                .pb(z(6.))
                .mb(z(4.))
                .border_b_1()
                .border_color(p.hair)
                .child(
                    div()
                        .px(z(12.))
                        .py(z(4.))
                        .text_size(z(12.))
                        .text_color(p.fa)
                        .child(t!("Open")),
                )
                .children(rows),
        )
    }

    /// `name` then its folder, faint: the name stays when there is no room for both.
    pub(super) fn path_text(&self, rel: &str, p: &Pal) -> Div {
        let whole = rel.strip_suffix('/').unwrap_or(rel);
        let (name, dir) = (place::name(whole), place::parent(whole));
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_baseline()
            .gap(z(8.))
            .child(
                div()
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .text_color(self.states.of(whole).map_or(p.tx, |m| mark_color(m, p)))
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(dir.to_string()),
            )
    }

    fn found_list(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let n = self.found.as_ref().map_or(0, Vec::len);
        if n == 0 {
            return ui::empty(t!("No file matches."), p).into_any_element();
        }
        let view = cx.entity().downgrade();
        uniform_list("files-found", n, move |range, _, cx| {
            view.update(cx, |this, cx| {
                let p = ui::pal(cx);
                range
                    .filter_map(|i| this.found_row(i, &p, cx))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h(px(0.))
        .into_any_element()
    }

    fn found_row(&self, i: usize, p: &Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rel = self.found.as_ref()?.get(i)?.clone();
        let (fill, to) = (p.fill, rel.clone());
        let row = div()
            .id(("files-found-row", i))
            .role(Role::ListBoxOption)
            .aria_label(rel.clone())
            .aria_selected(i == self.found_at)
            .h(z(ROW))
            .w_full()
            .px(z(12.))
            .flex()
            .items_center()
            .cursor_pointer()
            .when(i == self.found_at, |d| d.bg(p.fill2))
            .child(crate::motion::glow(None, fill, px(0.)))
            .on_click(cx.listener(move |this, _, window, cx| this.pick_found(&to, window, cx)))
            .gap(z(6.))
            .child(crate::file_icons::file(place::name(&rel), 16., p.mu))
            .child(self.path_text(&rel, p));
        Some(self.draggable(row, &rel).into_any_element())
    }

    fn draggable(&self, row: Stateful<Div>, rel: &str) -> Stateful<Div> {
        let rel = rel.strip_suffix('/').unwrap_or(rel);
        let Some(path) = place::join(&self.root, rel) else {
            return row;
        };
        let file = DraggedFile {
            path,
            name: rel.to_string().into(),
        };
        row.on_drag(file, |f, _, _, cx| cx.new(|_| f.clone()))
    }

    fn tree_list(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if let Some(e) = self.failed.get("") {
            return ui::empty(e.clone(), p).into_any_element();
        }
        if self.rows.is_empty() {
            let text = if self.tree.loaded("") {
                t!("This folder is empty.")
            } else {
                t!("Loading\u{2026}")
            };
            return ui::empty(text, p).into_any_element();
        }
        let view = cx.entity().downgrade();
        let keys = p.acct;
        div()
            .id("files-tree")
            .role(Role::Tree)
            .aria_label(t!("Files"))
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_visible(move |s| s.shadow(crate::a11y::ring_shadow(keys)))
            .flex_1()
            .min_h(px(0.))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let m = e.keystroke.modifiers;
                if !m.modified() && this.tree_key(&e.keystroke.key, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.menu = Some(RowMenu {
                        row: None,
                        at: e.position,
                    });
                    cx.notify();
                }),
            )
            .child(
                uniform_list("files-rows", self.rows.len(), move |range, _, cx| {
                    view.update(cx, |this, cx| {
                        let p = ui::pal(cx);
                        let rows = this.rows.clone();
                        range
                            .filter_map(|i| rows.get(i).map(|r| this.tree_row(i, r, &p, cx)))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                })
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .into_any_element()
    }

    fn tree_row(&self, i: usize, row: &Row, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let mark = self.states.of(&row.rel);
        let on = self.picked.as_ref() == Some(&row.rel);
        let (fill, clicked, menued) = (p.fill, row.clone(), row.clone());
        let mut said = row.name().to_string();
        if let Some(m) = mark {
            said.push_str(&format!(", {}", m.word()));
        }
        let link = row.link.map(|l| match l {
            Link::Inside => t!("A link"),
            Link::Outside => t!("A link out of this folder"),
            Link::Broken => t!("A link to nothing"),
        });
        let chevron = row.dir.then(|| {
            crate::motion::chevron(
                format!("files-chev-{}", row.rel),
                row.open,
                crate::icons::named_or_blank("Chevron", z(12.), p.fa),
            )
        });
        let kind = if row.dir {
            crate::file_icons::folder(row.name(), row.open, 16., p.mu)
        } else {
            crate::file_icons::file(row.name(), 16., p.mu)
        };
        let el = div()
            .id(("files-row", i))
            .role(Role::TreeItem)
            .aria_label(said)
            .aria_selected(on)
            .when(row.dir, |d| d.aria_expanded(row.open))
            .h(z(ROW))
            .w_full()
            .pl(z(6. + 12. * row.depth as f32))
            .pr(z(8.))
            .flex()
            .items_center()
            .gap(z(4.))
            .rounded(crate::tokens::radius(crate::tokens::R2))
            .cursor_pointer()
            .child(crate::motion::glow(
                on.then_some(p.fill2),
                fill,
                crate::tokens::radius(crate::tokens::R2),
            ))
            .child(
                // A file keeps the chevron's room, so names of one level start together.
                div()
                    .size(z(12.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(chevron),
            )
            .child(div().flex_none().mr(z(2.)).child(kind))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .when(row.link == Some(Link::Broken), |d| d.line_through())
                    .child(row.name().to_string()),
            )
            .children(link.map(|tip| {
                div()
                    .id(("files-link", i))
                    .flex_none()
                    .text_color(p.fa)
                    .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                    .child("\u{2197}")
            }))
            // A folder only has a dot: the letters are its files'.
            .children(mark.filter(|_| row.dir).map(|m| {
                div()
                    .flex_none()
                    .mr(z(3.))
                    .size(z(5.))
                    .rounded_full()
                    .bg(mark_color(m, p))
            }))
            .children(mark.filter(|_| !row.dir).map(|m| {
                div()
                    .flex_none()
                    .w(z(12.))
                    .text_center()
                    .font_family(crate::fonts::mono())
                    .text_size(z(12.))
                    .text_color(mark_color(m, p))
                    .child(m.letter())
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.picked = Some(menued.rel.clone());
                    this.menu = Some(RowMenu {
                        row: Some(menued.clone()),
                        at: e.position,
                    });
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                // The second click gives the file the first one opened a tab.
                if e.click_count() == 2 && !clicked.dir {
                    if let Some(path) = place::join(&this.root, &clicked.rel) {
                        return cx.emit(FilesEvent::Tab(path, None));
                    }
                }
                window.focus(&this.focus, cx);
                this.pick(&clicked, window, cx)
            }));
        div()
            .w_full()
            .px(z(6.))
            .child(self.draggable(el, &row.rel))
            .into_any_element()
    }

    /// The menu under a right click.
    fn row_menu(
        &mut self,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let row = menu.row.clone();
        let at = menu.at;
        let mut acts: Vec<(&'static str, Act)> = vec![];
        if row.is_some() {
            acts.push((t!("Mention in chat"), Act::Mention));
            acts.push((t!("Copy path"), Act::CopyPath));
        }
        acts.push((t!("New file\u{2026}"), Act::NewFile));
        acts.push((t!("New folder\u{2026}"), Act::NewFolder));
        if row.is_some() {
            acts.push((t!("Rename\u{2026}"), Act::Rename));
            acts.push((t!("Move to trash\u{2026}"), Act::Trash));
        }
        acts.push((
            if cfg!(target_os = "macos") {
                t!("Show in Finder")
            } else {
                t!("Show in file manager")
            },
            Act::Reveal,
        ));
        let fill2 = p.fill2;
        let items = acts.into_iter().enumerate().map(|(i, (label, act))| {
            let row = row.clone();
            div()
                .id(("files-menu", i))
                .role(Role::MenuItem)
                .aria_label(label)
                .h(z(30.))
                .px(z(10.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(None, fill2, crate::tokens::r2()))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.act(act, row.as_ref(), window, cx);
                    cx.notify();
                }))
        });
        let size = window.viewport_size();
        let card = div()
            .id("files-menu")
            .role(Role::Menu)
            .aria_label(t!("File"))
            .occlude()
            .min_w(z(190.))
            .p(z(5.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(crate::page::pal(cx).panel)
            .shadow(crate::page::pop_shadow(cx))
            .text_size(z(13.))
            .text_color(p.tx)
            .children(items);
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.menu = None;
                cx.stop_propagation();
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("files-menu-scrim")
                                .occlude()
                                .w(size.width)
                                .h(size.height)
                                .on_mouse_down(MouseButton::Left, cx.listener(close))
                                .on_mouse_down(MouseButton::Right, cx.listener(close)),
                        ),
                    )
                    .with_priority(3),
                )
                .child(
                    deferred(
                        anchored()
                            .position(at)
                            .snap_to_window_with_margin(cpx(8.))
                            .child(crate::motion::rise_in(card, "files-menu-in", 130, 4.)),
                    )
                    .with_priority(4),
                )
                .into_any_element(),
        )
    }

    pub(super) fn act(
        &mut self,
        act: Act,
        row: Option<&Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rel = row.map_or("", |r| r.rel.as_str());
        // New ones go into the folder clicked, or beside the file.
        let dir = match row {
            Some(r) if !r.dir => place::parent(rel),
            _ => rel,
        };
        match act {
            Act::NewFile => self.ask_name(What::File(dir.into()), window, cx),
            Act::NewFolder => self.ask_name(What::Folder(dir.into()), window, cx),
            Act::Rename => self.ask_name(What::Rename(rel.into()), window, cx),
            Act::Trash => self.ask_trash(rel.into(), cx),
            Act::Mention => self.mention(rel, cx),
            Act::CopyPath => {
                cx.write_to_clipboard(ClipboardItem::new_string(rel.to_string()));
            }
            Act::Reveal => {
                if let Some(path) = place::join(&self.root, rel) {
                    cx.reveal_path(&path);
                }
            }
        }
    }
}
