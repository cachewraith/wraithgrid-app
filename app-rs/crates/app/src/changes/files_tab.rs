//! The Files tab (#277): the panel's hook on [`crate::files_view`], and the ways into it from a
//! diff: a file's "Open file", and Ctrl/Cmd+click on a line. The view itself belongs to the
//! folder and knows nothing of this panel.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::link::Target;
use wraithgrid_git::{DiffLineKind, DiffStatus, GitChange};
use wraithgrid_i18n::t;

use super::diff::{FileView, Src};
use super::ui::{self, z, Pal};
use super::{ChangesPanel, Tab};
use crate::a11y::A11y as _;
use crate::files_view::{self, FilesEvent, FilesView};

/// The view of the folder followed, made when the tab is first shown.
pub(super) type Files = Option<(Entity<FilesView>, Subscription)>;

impl ChangesPanel {
    /// Shows the Files tab.
    pub fn show_files(&mut self, cx: &mut Context<Self>) {
        self.set_tab(Tab::Files, cx);
    }

    pub fn files_have_focus(&self, window: &Window, cx: &App) -> bool {
        self.tab == Tab::Files
            && self
                .files
                .as_ref()
                .is_some_and(|(v, _)| v.read(cx).has_focus(window, cx))
    }

    fn is_remote(&self) -> bool {
        self.pane.as_ref().is_some_and(|p| p.remote)
    }

    /// The tab's body; None while another tab shows.
    pub(super) fn files_body(
        &mut self,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.tab != Tab::Files {
            return None;
        }
        let note = |text: &'static str| {
            let note = div().flex_1().p(z(10.)).child(ui::empty(text, p));
            Some(note.into_any_element())
        };
        if self.followed && self.pane.is_none() {
            return note(t!("Focus a pane to see its files."));
        }
        if self.is_remote() {
            return note(t!(
                "This project is on another machine. Its files can\u{2019}t be shown here yet."
            ));
        }
        // One place for a folder's open files: the window in front has them (#280).
        if !window.is_window_active() && files_view::in_other_window(&self.cwd, window, cx) {
            self.files = None;
            return note(t!("These files are open in another window."));
        }
        let view = files_view::for_folder(&self.cwd, window, cx);
        if self.files.as_ref().is_none_or(|(v, _)| *v != view) {
            let sub = cx.subscribe_in(&view, window, |this, view, e: &FilesEvent, window, cx| {
                let path = match e {
                    FilesEvent::Mention(path) => path,
                    FilesEvent::Tab(path, line) => {
                        let (cwd, path, line) = (this.folder(), path.clone(), *line);
                        return this.with_shell_window(window, cx, move |s, window, cx| {
                            s.open_file_tab(cwd, &path, line, window, cx)
                        });
                    }
                    FilesEvent::Moved(_) | FilesEvent::Closed => return,
                    FilesEvent::Autosave(on) => {
                        let on = *on;
                        this.prefs.autosave = on;
                        cx.notify();
                        return this.with_shell(cx, move |s, cx| {
                            s.set_changes_pref("filesAutosave", on.into(), cx)
                        });
                    }
                };
                let (path, folder) = (path.clone(), this.cwd.display().to_string());
                let view = view.clone();
                this.with_shell_window(window, cx, move |s, window, cx| {
                    if let Err(why) = s.mention_file(&folder, &path, window, cx) {
                        view.update(cx, |v, cx| v.say(why, cx));
                    }
                });
            });
            view.update(cx, |v, cx| v.refresh(cx));
            self.files = Some((view.clone(), sub));
        }
        let autosave = self.prefs.autosave;
        view.update(cx, |v, cx| v.set_autosave(autosave, cx));
        Some(view.into_any_element())
    }

    /// The panel's own poll, and Refresh: the files are read again with it while they show.
    pub(super) fn poll_files(&mut self, cx: &mut Context<Self>) {
        if self.tab != Tab::Files {
            return;
        }
        if let Some((view, _)) = &self.files {
            view.update(cx, |v, cx| v.refresh(cx));
        }
    }

    fn open_in_files(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.own_tab {
            let cwd = self.folder();
            return self.with_shell_window(window, cx, move |s, window, cx| {
                s.open_git_file_tab(cwd, target, window, cx)
            });
        }
        let view = files_view::for_folder(&self.cwd, window, cx);
        view.update(cx, |v, cx| v.open_by_git(&target, window, cx));
        self.show_files(cx);
    }

    /// A diff's file, opened at its first change.
    pub(super) fn open_file_button(
        &self,
        src: Src,
        i: usize,
        group: &SharedString,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let f = self.files_of(src).get(i)?;
        if self.is_remote() || f.file.status == DiffStatus::Deleted {
            return None;
        }
        let target = Target {
            path: f.file.path.clone(),
            line: first_change(f),
        };
        Some(self.open_mark(target, group, p, cx))
    }

    /// The same for a file named without its diff (new, too big …).
    pub(super) fn plain_open_button(
        &self,
        c: &GitChange,
        group: &SharedString,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.is_remote() || c.path.ends_with('/') || c.status.contains('D') {
            return None;
        }
        let target = Target {
            path: c.path.clone(),
            line: None,
        };
        Some(self.open_mark(target, group, p, cx))
    }

    /// A file's diff, with the others, in a tab.
    pub(super) fn open_diff_button(
        &self,
        src: Src,
        i: usize,
        group: &SharedString,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.own_tab || src != Src::Work || self.is_remote() {
            return None;
        }
        let path = self.files_of(src).get(i)?.file.path.clone();
        let said = t!("Open {path} in a tab", path = path);
        let mark = self.row_mark("tab", "External", said, t!("Open in a tab"), group, p);
        let open = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.open_tab(Some(path.clone()), window, cx)
        });
        Some(mark.on_click(open).into_any_element())
    }

    fn open_mark(
        &self,
        target: Target,
        group: &SharedString,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let said = t!("Open {path}", path = target.path);
        self.row_mark("open", "File", said, t!("Open file"), group, p)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_in_files(target.clone(), window, cx)
            }))
            .into_any_element()
    }

    /// A 24px button of a file's row, seen under the pointer.
    fn row_mark(
        &self,
        id: &str,
        icon: &'static str,
        said: String,
        tip: &'static str,
        group: &SharedString,
        p: &Pal,
    ) -> Stateful<Div> {
        let fill2 = p.fill2;
        div()
            .id(SharedString::from(format!("df-{id}-{group}")))
            .a11y_button(said)
            .size(z(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r1())
            .cursor_pointer()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(crate::motion::glow(None, fill2, crate::tokens::r1()))
            .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
            .child(ui::icon(icon, true, p.mu))
    }

    /// Ctrl/Cmd+click on a line of a diff opens the file there.
    pub(super) fn line_opens(
        &self,
        row: Div,
        src: Src,
        i: usize,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let gone = self
            .files_of(src)
            .get(i)
            .is_none_or(|f| f.file.status == DiffStatus::Deleted);
        row.when(!gone && !self.is_remote(), |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if !e.modifiers.secondary(cx) {
                        return;
                    }
                    let Some(f) = this.files_of(src).get(i) else {
                        return;
                    };
                    let target = Target {
                        path: f.file.path.clone(),
                        line: line_after(f, line),
                    };
                    cx.stop_propagation();
                    this.open_in_files(target, window, cx);
                }),
            )
        })
    }
}

/// The number line `l` of the diff has in the file now; for a removed one, that of what took
/// its place.
fn line_after(f: &FileView, l: usize) -> Option<u32> {
    let after = f.nos.get(l..)?.iter().find_map(|n| n.new);
    let before = || f.nos[..l].iter().rev().find_map(|n| n.new);
    after.or_else(before)
}

fn first_change(f: &FileView) -> Option<u32> {
    let changed = |k: DiffLineKind| matches!(k, DiffLineKind::Add | DiffLineKind::Del);
    line_after(f, f.file.lines.iter().position(|l| changed(l.kind))?)
}

#[cfg(test)]
mod tests {
    use super::{first_change, line_after};
    use crate::changes::diff::FileView;
    use core::prelude::v1::test;

    #[test]
    fn a_diff_line_opens_where_it_is_in_the_file_now() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n\
                     @@ -10,4 +10,3 @@\n one\n-two\n-three\n+TWO\n four\n";
        let f = FileView::new(wraithgrid_git::parse_patch(patch).remove(0), true);
        let at = |text: &str| f.file.lines.iter().position(|l| l.text == text).unwrap();
        assert_eq!(first_change(&f), Some(11));
        assert_eq!(line_after(&f, at("three")), Some(11));
        assert_eq!(line_after(&f, at("four")), Some(12));
        assert_eq!(line_after(&f, usize::MAX), None);
    }
}
