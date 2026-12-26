//! Tabs that show something of the folder (#291): one file, or its whole diff. Nothing runs in
//! them. They are panes like any other, so they split, move and come back with the project.

use std::path::Path;

use gpui_kit::*;
use wraithgrid_core::config::Pane;
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::types::PaneView;
use wraithgrid_files::link::{self, Target};
use wraithgrid_i18n::t;

use super::Shell;
use crate::changes::{ChangesPanel, PaneInfo, Prefs};
use crate::files_view::{self, FilesEvent, FilesView};

impl Shell {
    /// A file tab's view, made the first time it is shown.
    pub(super) fn file_tab(
        &mut self,
        pane: &Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FilesView> {
        let autosave = Prefs::from(&self.config().settings.prefs).autosave;
        let view = self.file_tabs.get(&pane.id).unwrap_or_else(|| {
            let root = resolve_user_path(&pane.cwd, &home_dir());
            let path = pane.file.clone().unwrap_or_default();
            let view = files_view::for_file(&root, Path::new(&path), None, window, cx);
            self.hear_file_tab(&view, &pane.id, window, cx);
            self.file_tabs.insert(pane.id.clone(), view.clone());
            view
        });
        view.update(cx, |v, cx| v.set_autosave(autosave, cx));
        view
    }

    fn hear_file_tab(
        &self,
        view: &Entity<FilesView>,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = id.to_string();
        let heard = cx.subscribe_in(
            view,
            window,
            move |this, view, e: &FilesEvent, window, cx| match e {
                FilesEvent::Closed => this.close_pane(key.clone(), cx),
                FilesEvent::Autosave(on) => {
                    this.set_changes_pref("filesAutosave", (*on).into(), cx)
                }
                FilesEvent::Moved(path) => {
                    let (title, file) = (name_of(path), path.display().to_string());
                    this.change_pane(&key, cx, move |p| (p.title, p.file) = (title, Some(file)));
                }
                FilesEvent::Tab(path, line) => {
                    if let Some(cwd) = this.pane_by_id(&key).map(|(_, p)| p.cwd.clone()) {
                        this.open_file_tab(cwd, path, *line, window, cx);
                    }
                }
                FilesEvent::Mention(path) => {
                    let Some(cwd) = this.pane_by_id(&key).map(|(_, p)| p.cwd.clone()) else {
                        return;
                    };
                    let cwd = resolve_user_path(&cwd, &home_dir()).display().to_string();
                    if let Err(why) = this.mention_file(&cwd, path, window, cx) {
                        view.update(cx, |v, cx| v.say(why, cx));
                    }
                }
            },
        );
        self.heard(id, vec![heard]);
    }

    fn change_pane(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Pane)) {
        self.update(cx, |c| {
            let mut all = c.workspaces.iter_mut().flat_map(|w| &mut w.panes);
            if let Some(p) = all.find(|p| p.id == id) {
                f(p);
            }
        });
    }

    /// Shows a file in its tab, made when it has none.
    pub(crate) fn open_file_tab(
        &mut self,
        cwd: String,
        path: &Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = path.display().to_string();
        let root = resolve_user_path(&cwd, &home_dir());
        let is_it = |p: &Pane| p.view == PaneView::File && p.file.as_ref() == Some(&file);
        if self.reveal_doc(is_it, window, cx) {
            files_view::for_file(&root, path, line, window, cx);
            return;
        }
        let title = name_of(path);
        // Before the tab is drawn: the line to go to is known here.
        files_view::for_file(&root, path, line, window, cx);
        self.add_doc(cwd, title, PaneView::File, Some(file), cx);
    }

    /// The same for a file a diff names, from its repository's top.
    pub(crate) fn open_git_file_tab(
        &mut self,
        cwd: String,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = resolve_user_path(&cwd, &home_dir());
        cx.spawn_in(window, async move |this, cx| {
            let named = target.path.clone();
            let found = cx
                .background_spawn(async move { link::find_by_git(&root, &named) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(path) = found {
                    this.open_file_tab(cwd, &path, target.line, window, cx);
                }
            });
        })
        .detach();
    }

    /// The folder's diff in a tab, at `path` when one is named.
    pub(crate) fn open_diff_tab(
        &mut self,
        cwd: String,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = home_dir();
        let root = resolve_user_path(&cwd, &home);
        let is_it = |p: &Pane| p.view == PaneView::Diff && resolve_user_path(&p.cwd, &home) == root;
        if !self.reveal_doc(is_it, window, cx) {
            self.add_doc(cwd, t!("Changes").into(), PaneView::Diff, None, cx);
        }
        let shown = self.config().active().panes.iter().find(|p| is_it(p));
        let Some(pane) = shown.cloned() else { return };
        let panel = self.diff_tab(&pane, window, cx);
        if let Some(path) = path {
            panel.update(cx, |p, cx| p.go_to_file(path, cx));
        }
    }

    /// Goes to the open project's tab that is it.
    fn reveal_doc(
        &mut self,
        is_it: impl Fn(&Pane) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ws = self.config().active();
        let Some(id) = ws.panes.iter().find(|p| is_it(p)).map(|p| p.id.clone()) else {
            return false;
        };
        let ws = ws.id.clone();
        self.reveal_chat(&ws, &id, window, cx);
        true
    }

    fn add_doc(
        &mut self,
        cwd: String,
        title: String,
        view: PaneView,
        file: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = self.add_pane(None, None, cwd, vec![], true, false, cx);
        self.change_pane(&id, cx, |p| {
            (p.view, p.title, p.file) = (view, title, file);
        });
    }

    /// A diff tab's view: the Changes list on its own, following its folder.
    pub(super) fn diff_tab(
        &mut self,
        pane: &Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChangesPanel> {
        let view = self.diff_tabs.get(&pane.id).unwrap_or_else(|| {
            let cwd = resolve_user_path(&pane.cwd, &home_dir());
            let view = cx.new(|cx| ChangesPanel::new_tab(cwd, window, cx));
            self.heard(&pane.id, vec![]);
            self.diff_tabs.insert(pane.id.clone(), view.clone());
            view
        });
        // "Last turn" is that of the folder's first chat.
        let ws = self.config().active();
        let chat = (ws.panes.iter()).find(|p| p.view == PaneView::Chat && p.cwd == pane.cwd);
        let info = self.pane_info(chat.unwrap_or(pane), ws);
        let prefs = Prefs::from(&self.config().settings.prefs);
        let shell = cx.entity().downgrade();
        view.update(cx, |p, cx| p.follow(Some(info), prefs, shell, cx));
        view
    }

    /// The pane the tool panel follows while a file or a diff has the focus: the one it
    /// followed, or another of that folder. Its commit message and picks stay.
    pub(super) fn pane_behind<'a>(&'a self, pane: &'a Pane, cx: &App) -> &'a Pane {
        if !pane.view.is_doc() {
            return pane;
        }
        let followed = self.changes.as_ref().and_then(|c| c.read(cx).followed_id());
        let mut same = (self.config().active().panes.iter())
            .filter(|p| !p.view.is_doc() && p.cwd == pane.cwd)
            .peekable();
        let first = same.peek().copied();
        same.find(|p| Some(p.id.as_str()) == followed)
            .or(first)
            .unwrap_or(pane)
    }

    pub(super) fn pane_info(
        &self,
        pane: &Pane,
        ws: &wraithgrid_core::config::Workspace,
    ) -> PaneInfo {
        PaneInfo {
            id: pane.id.clone(),
            title: pane.title.clone(),
            cwd: pane.cwd.clone(),
            dir: resolve_user_path(&pane.cwd, &home_dir()),
            remote: ws.machine_id.is_some(),
            status: self.pane_status(&pane.id).unwrap_or_default().to_string(),
            scopes: ws.task_scopes.clone(),
        }
    }

    /// The tabs on screen look at the disk; the others rest.
    pub(super) fn sync_docs(&mut self, shown: &[String], cx: &mut Context<Self>) {
        for (id, v) in self.file_tabs.entries() {
            if self.lives_here(&id) {
                let on = shown.contains(&id);
                v.update(cx, |v, cx| v.set_seen(on, cx));
            }
        }
        for (id, v) in self.diff_tabs.entries() {
            if self.lives_here(&id) {
                let on = shown.contains(&id);
                v.update(cx, |v, cx| v.set_seen(on, cx));
            }
        }
    }

    /// A tab closed for good, or drawn in another window from now on, which makes its own view.
    pub(super) fn drop_doc(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(v) = self.file_tabs.remove(id) {
            v.update(cx, |v, _| v.let_go());
        }
        self.diff_tabs.remove(id);
    }

    /// The keyboard goes to a file's or a diff's own view.
    pub(super) fn focus_doc(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.file_tabs.get(id) {
            v.update(cx, |v, cx| v.take_keys(window, cx));
        } else if let Some(v) = self.diff_tabs.get(id) {
            v.update(cx, |v, cx| v.take_keys(window, cx));
        }
    }

    /// The tab holds text that is not on disk.
    pub(super) fn unsaved_doc(&self, id: &str, cx: &App) -> bool {
        (self.file_tabs.get(id)).is_some_and(|v| v.read(cx).unsaved_tab())
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().chars().take(80).collect()
}
