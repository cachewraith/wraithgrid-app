//! The project page's Memory section (`crate::project_memory`): the notes new chats in the
//! project's folder start with, as plain rows between hairlines; edit one in place, delete it,
//! add one; the size used against the cap. Saved here at once (no window round trip).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::config::Config;
use wraithgrid_core::memory::ProjectMemory;

use super::{add_row, field, grow, workspace};
use crate::page::{btn, icon_btn, pal, section_head, z, Btn};

/// The note being written: which one (None: a new one) and its box.
struct Editing {
    index: Option<usize>,
    input: Entity<InputState>,
}

pub struct MemorySection {
    folder: String,
    memory: ProjectMemory,
    /// The save generation the notes were read at.
    seen: u64,
    editing: Option<Editing>,
    error: Option<String>,
}

impl MemorySection {
    pub fn new(config: Config, ws_id: String) -> Self {
        let folder = workspace(&config, &ws_id)
            .map(|w| w.folder.clone())
            .unwrap_or_default();
        MemorySection {
            memory: crate::project_memory::load(&folder),
            folder,
            seen: crate::project_memory::generation(),
            editing: None,
            error: None,
        }
    }

    pub fn set_data(&mut self, config: Config, ws_id: &str, cx: &mut Context<Self>) {
        let folder = workspace(&config, ws_id)
            .map(|w| w.folder.clone())
            .unwrap_or_default();
        if folder != self.folder {
            self.folder = folder;
            self.editing = None;
            self.seen = u64::MAX;
        }
        cx.notify();
    }

    /// Reads the notes again after a save anywhere (a Remember in a chat).
    fn sync(&mut self) {
        let generation = crate::project_memory::generation();
        if generation != self.seen {
            self.memory = crate::project_memory::load(&self.folder);
            self.seen = generation;
        }
    }

    fn edit(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let text = index
            .and_then(|i| self.memory.notes.get(i))
            .map(|n| n.text.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Tests run with `cargo test --workspace` in app-rs")
                .default_value(text)
        });
        cx.subscribe(&input, |this, _, e: &InputEvent, cx| match e {
            InputEvent::PressEnter { .. } => this.save(cx),
            _ => cx.notify(),
        })
        .detach();
        input.update(cx, |i, cx| i.focus(window, cx));
        self.error = None;
        self.editing = Some(Editing { index, input });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_ref() else {
            return;
        };
        let text = e.input.read(cx).value().to_string();
        let index = e.index;
        let today = crate::project_memory::today();
        let folder = self.folder.clone();
        let r = crate::project_memory::change(&folder, |m| {
            match index {
                Some(i) => m.edit(i, &text),
                None => m.add(&text, Some(&today)),
            }
            .map_err(|e| e.to_string())
        });
        match r {
            Ok(()) => {
                self.editing = None;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn remove(&mut self, i: usize, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        let r = crate::project_memory::change(&folder, |m| {
            m.remove(i).map(|_| ()).map_err(|e| e.to_string())
        });
        self.error = r.err();
        self.editing = None;
        cx.notify();
    }

    fn form(&self, e: &Editing, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let ok = !e.input.read(cx).value().trim().is_empty() || e.index.is_some();
        div()
            .id(SharedString::from(format!(
                "pm-edit-{}",
                e.index.map_or("new".into(), |i| i.to_string())
            )))
            .role(Role::Group)
            .aria_label(if e.index.is_some() {
                "Edit note"
            } else {
                "New note"
            })
            .px(z(10.))
            .py(z(10.))
            .border_b_1()
            .border_color(p.hair)
            .flex()
            .items_center()
            .gap(z(8.))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.editing = None;
                    this.error = None;
                    cx.notify();
                }
            }))
            .child(grow(1.).child(field(&e.input, false, self.error.is_some(), cx)))
            .child(
                btn("pm-cancel", "Cancel", None, Btn::Ghost, false, true, cx).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.editing = None;
                        this.error = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                btn("pm-save", "Save", None, Btn::Plain, false, ok, cx).when(ok, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                }),
            )
            .into_any_element()
    }
}

impl Render for MemorySection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync();
        let p = pal(cx);
        if self.folder.trim().is_empty() {
            return div().id("pm");
        }
        let editing = self.editing.as_ref().and_then(|e| e.index);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, n) in self.memory.notes.iter().enumerate() {
            if editing == Some(i) {
                if let Some(e) = self.editing.as_ref() {
                    rows.push(self.form(e, cx));
                }
                continue;
            }
            rows.push(
                div()
                    .id(SharedString::from(format!("pm-row-{i}")))
                    .min_h(z(40.))
                    .py(z(8.))
                    .pl(z(10.))
                    .pr(z(4.))
                    .flex()
                    .items_center()
                    .gap(z(12.))
                    .border_b_1()
                    .border_color(p.hair)
                    .hover(move |s| s.bg(p.fill))
                    .child(
                        div()
                            .id(SharedString::from(format!("pm-text-{i}")))
                            .flex_1()
                            .min_w_0()
                            .text_size(z(13.5))
                            .cursor_text()
                            .child(n.text.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit(Some(i), window, cx)
                            })),
                    )
                    .children(n.date.clone().map(|d| {
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(d)
                    }))
                    .child(
                        icon_btn(
                            SharedString::from(format!("pm-edit-btn-{i}")),
                            "Edit note",
                            "Rename",
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.edit(Some(i), window, cx)),
                        ),
                    )
                    .child(
                        icon_btn(
                            SharedString::from(format!("pm-del-{i}")),
                            "Delete note",
                            "Trash",
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(i, cx))),
                    )
                    .into_any_element(),
            );
        }
        let adding = self
            .editing
            .as_ref()
            .filter(|e| e.index.is_none())
            .map(|e| self.form(e, cx));
        let add = (self.editing.is_none()).then(|| {
            add_row("pm-add", "Add a note", cx)
                .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)))
        });
        let note = format!(
            "{} \u{b7} new chats in this folder start with these",
            self.memory.size_label()
        );
        div()
            .id("pm")
            .role(Role::Group)
            .aria_label("Memory")
            .mt(z(4.))
            .mb(z(22.))
            .flex()
            .flex_col()
            .child(section_head("Memory", Some(note), None, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(p.hair)
                    .children(rows)
                    .children(adding)
                    .children(add),
            )
            .children(self.error.clone().map(|e| {
                div()
                    .id("pm-error")
                    .role(Role::Alert)
                    .aria_label(e.clone())
                    .pt(z(8.))
                    .px(z(10.))
                    .text_size(z(12.5))
                    .text_color(p.warn)
                    .child(e)
            }))
            .child(
                div()
                    .pt(z(8.))
                    .px(z(10.))
                    .text_size(z(12.5))
                    .text_color(p.fa)
                    .child(
                        "Kept on this computer, sent only to the chat's own CLI. Add notes here, with Remember under an answer, /remember, or the chat menu's Save what this chat learned.",
                    ),
            )
    }
}
