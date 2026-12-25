//! New files and folders, renaming, and the way to the system's trash (#277): a line over the
//! tree asks for the name, or whether to delete, and says why when it doesn't work.

use std::path::PathBuf;
use wraithgrid_i18n::t;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::{ops, place};

use super::{FilesView, Spot};
use crate::changes::ui::{self, z, Btn, Pal};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum What {
    /// In this folder.
    File(String),
    Folder(String),
    Rename(String),
}

pub(super) struct Naming {
    what: What,
    input: Entity<InputState>,
    error: Option<String>,
    _sub: Subscription,
}

pub(super) struct Trashing {
    rel: String,
    error: Option<String>,
}

/// `in src/lib`, or nothing for the project's own folder.
fn place_of(dir: &str) -> String {
    if dir.is_empty() {
        String::new()
    } else {
        format!(" {}", t!("in {dir}", dir = dir))
    }
}

/// A path under `from` as it is once `from` is `to`.
pub(super) fn moved(rel: &str, from: &str, to: &str) -> Option<String> {
    let rest = rel.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
}

impl FilesView {
    pub(super) fn ask_name(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        let old = match &what {
            What::Rename(rel) => place::name(rel).to_string(),
            _ => String::new(),
        };
        // The name without its ending is what changes most often.
        let stem = old.rfind('.').filter(|i| *i > 0).unwrap_or(old.len());
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .placeholder(t!("Name"))
                .default_value(old);
            s.focus(window, cx);
            s.set_selected_range(0..stem, cx);
            s
        });
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.name_it(window, cx);
            }
        });
        self.trashing = None;
        self.naming = Some(Naming {
            what,
            input,
            error: None,
            _sub: sub,
        });
        cx.notify();
    }

    fn name_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = &self.naming else { return };
        let (what, name) = (n.what.clone(), n.input.read(cx).value().trim().to_string());
        let root = self.root.clone();
        // Open files move with their folder's new name.
        let open: Vec<(PathBuf, String)> = match &what {
            What::Rename(from) => self
                .docs
                .iter()
                .filter(|d| d.inside && moved(&d.label, from, "").is_some())
                .map(|d| (d.path.clone(), d.label.clone()))
                .collect(),
            _ => vec![],
        };
        cx.spawn_in(window, async move |this, cx| {
            let ask = what.clone();
            let done = cx
                .background_spawn(async move {
                    let rel = match &ask {
                        What::File(dir) => ops::create(&root, dir, &name, false),
                        What::Folder(dir) => ops::create(&root, dir, &name, true),
                        What::Rename(rel) => ops::rename(&root, rel, &name),
                    }?;
                    let docs: Vec<_> = open
                        .into_iter()
                        .filter_map(|(old, label)| {
                            let What::Rename(from) = &ask else {
                                return None;
                            };
                            let label = moved(&label, from, &rel)?;
                            let path = place::join(&root, &label)?;
                            let real = place::real(&root, &path).ok()?.path;
                            Some((old, label, path, real))
                        })
                        .collect();
                    Ok::<_, String>((rel, docs))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Err(why) => {
                    if let Some(n) = this.naming.as_mut().filter(|n| n.what == what) {
                        n.error = Some(why);
                    }
                    cx.notify();
                }
                Ok((rel, docs)) => {
                    this.naming = None;
                    this.named(what, rel, docs, window, cx);
                }
            });
        })
        .detach();
    }

    fn named(
        &mut self,
        what: What,
        rel: String,
        docs: Vec<(PathBuf, String, PathBuf, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (old, label, path, real) in docs {
            if self.current.as_ref() == Some(&old) {
                self.current = Some(path.clone());
            }
            self.renamed(&old, label, path.clone(), real, cx);
            // One still being read is read under its new name.
            if self
                .docs
                .iter()
                .any(|d| d.path == path && d.state.is_none())
            {
                self.read(path, false, window, cx);
            }
        }
        if let What::Rename(from) = &what {
            self.tree.forget(from);
            self.move_tabs(from, &rel, cx);
        }
        self.load(place::parent(&rel).to_string(), cx);
        self.show_in_tree(&rel, cx);
        match what {
            What::File(_) => {
                if let Some(path) = place::join(&self.root, &rel) {
                    self.open_path(path, Spot::default(), true, window, cx);
                }
            }
            _ => window.focus(&self.focus, cx),
        }
        self.refresh(cx);
    }

    pub(super) fn ask_trash(&mut self, rel: String, cx: &mut Context<Self>) {
        self.naming = None;
        self.trashing = Some(Trashing { rel, error: None });
        cx.notify();
    }

    fn trash_it(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.trashing.as_ref().map(|t| t.rel.clone()) else {
            return;
        };
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let what = rel.clone();
            let done = cx
                .background_spawn(async move { ops::trash(&root, &what, &ops::system_trash) })
                .await;
            let _ = this.update(cx, |this, cx| {
                cx.notify();
                if let Err(why) = done {
                    if let Some(t) = this.trashing.as_mut().filter(|t| t.rel == rel) {
                        t.error = Some(why);
                    }
                    return;
                }
                this.trashing = None;
                this.tree.forget(&rel);
                this.load(place::parent(&rel).to_string(), cx);
                // Its open files go with it, but text that isn't saved stays.
                let open: Vec<_> = this
                    .docs
                    .iter()
                    .filter(|d| d.inside && !d.dirty() && moved(&d.label, &rel, "").is_some())
                    .map(|d| d.path.clone())
                    .collect();
                for path in open {
                    this.close(&path, cx);
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn drop_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.naming, self.trashing) = (None, None);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn names_strip(&self, p: &Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = |id: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px(z(12.))
                .py(z(8.))
                .flex()
                .flex_col()
                .gap(z(6.))
                .border_b_1()
                .border_color(p.hair)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.drop_names(window, cx);
                    }
                }))
        };
        let cancel = |id: &'static str, cx: &mut Context<Self>| {
            ui::btn(id, t!("Cancel"), Btn::Ghost, true, p)
                .h(z(26.))
                .on_click(cx.listener(|this, _, window, cx| this.drop_names(window, cx)))
        };
        if let Some(n) = &self.naming {
            let (say, go) = match &n.what {
                What::File(dir) => (t!("New file{dir}", dir = place_of(dir)), t!("Create")),
                What::Folder(dir) => (t!("New folder{dir}", dir = place_of(dir)), t!("Create")),
                What::Rename(rel) => (t!("Rename {rel}", rel = place::name(rel)), t!("Rename")),
            };
            return Some(
                strip("files-naming")
                    .role(Role::Group)
                    .aria_label(say.clone())
                    .child(ui::hint(say, false, p))
                    .child(
                        crate::page::soft(Input::new(&n.input).small(), cx).h(crate::page::z(24.)),
                    )
                    .children(n.error.clone().map(|e| ui::hint(e, true, p)))
                    .child(
                        div()
                            .flex()
                            .gap(z(6.))
                            .child(
                                ui::btn("files-name-go", go, Btn::Plain, true, p)
                                    .h(z(26.))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.name_it(window, cx)),
                                    ),
                            )
                            .child(cancel("files-name-no", cx)),
                    )
                    .into_any_element(),
            );
        }
        let t = self.trashing.as_ref()?;
        let unsaved = self
            .docs
            .iter()
            .any(|d| d.inside && d.dirty() && moved(&d.label, &t.rel, "").is_some());
        let say = t!("Move {rel} to the trash?", rel = t.rel);
        Some(
            strip("files-trashing")
                .role(Role::Alert)
                .aria_label(say.clone())
                .child(ui::hint(say, false, p))
                .when(unsaved, |d| {
                    d.child(ui::hint(
                        t!("It has changes that are not saved; they stay open here."),
                        false,
                        p,
                    ))
                })
                .children(t.error.clone().map(|e| ui::hint(e, true, p)))
                .child(
                    div()
                        .flex()
                        .gap(z(6.))
                        .child(
                            ui::btn("files-trash-go", t!("Move to trash"), Btn::Danger, true, p)
                                .h(z(26.))
                                .on_click(cx.listener(|this, _, _, cx| this.trash_it(cx))),
                        )
                        .child(cancel("files-trash-no", cx)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{moved, place_of};
    use core::prelude::v1::test;

    #[test]
    fn open_files_move_with_their_folder() {
        assert_eq!(moved("a/b.rs", "a", "z").as_deref(), Some("z/b.rs"));
        assert_eq!(
            moved("a/b.rs", "a/b.rs", "a/c.rs").as_deref(),
            Some("a/c.rs")
        );
        assert_eq!(moved("ab/c.rs", "a", "z"), None);
        assert_eq!(
            (place_of("").as_str(), place_of("a").as_str()),
            ("", " in a")
        );
    }
}
