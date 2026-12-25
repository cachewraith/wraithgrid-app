//! The Files tab (#277): the folder's files as a tree that follows `.gitignore` and shows git's
//! state, a filter over all of them, and a viewer for the one opened: code with its colours and
//! line numbers, Markdown, images; big and binary files get a line saying so. File links in a
//! chat, a tool card or a diff open here at their line, and a file dragged into the message box
//! is mentioned there. Files are edited and saved here too (`edit.rs`), made, renamed and moved
//! to the trash (`names.rs`).
//!
//! One [`FilesView`] per folder, kept while the app runs ([`for_folder`]): which files are open
//! belongs to the folder, so another chat on it (or the same one continued as another account)
//! finds them as they were. The view knows nothing of the panel it is drawn in: it asks for
//! what only the window can do through [`FilesEvent`]. The disk and git are read off the UI
//! thread, one folder at a time as they are opened (`wraithgrid_files`).

mod edit;
mod ink;
mod names;
mod tree;
mod viewer;

pub use edit::keep_unsaved;

use crate::tokens::cpx;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use wraithgrid_i18n::t;

use gpui_kit::component::input::{
    EditorState, InputEvent, InputState, Position, RangeDecoration, RangeDecorationCollection,
    RangeDecorationStyle, Rope, RopeExt as _, TabSize,
};
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use wraithgrid_files::doc::{self, Body, ImageKind, Opened, Stamp};
use wraithgrid_files::drafts::Draft;
use wraithgrid_files::link::{self, Target};
use wraithgrid_files::state::{self, States};
use wraithgrid_files::syntax::Lang;
use wraithgrid_files::text::{indent, Format};
use wraithgrid_files::tree::{Row, Tree};
use wraithgrid_files::{dir, place};
use wraithgrid_git::GitCli;

use crate::changes::diff::FileView;

/// Paths the filter lists at most.
const FOUND_MAX: usize = 300;
/// Files kept open at most; the oldest without unsaved text go first.
const DOCS_MAX: usize = 24;
/// Markdown longer than this opens as its source: a page is laid out whole. Preview still
/// shows it.
const PAGE_MAX: usize = 200_000;
/// From this width the tree stays beside the file; under it they take turns.
const WIDE: f32 = 680.;
/// How often a tab's file is looked at on disk.
const LOOK: std::time::Duration = std::time::Duration::from_secs(3);

/// What the view asks of whatever it is drawn in.
pub enum FilesEvent {
    /// Mention this file (its path on disk) in the chat's message box.
    Mention(PathBuf),
    /// The Autosave setting, clicked.
    Autosave(bool),
    /// Show this file, at this line, in a tab of its own (#291); it goes there if it has one.
    Tab(PathBuf, Option<u32>),
    /// The file of a tab has another name now.
    Moved(PathBuf),
    /// The file of a tab was closed: so is the tab.
    Closed,
}

/// A file on its way out of the tree, dragged.
#[derive(Clone, Debug, PartialEq)]
pub struct DraggedFile {
    pub path: PathBuf,
    name: SharedString,
}

impl Render for DraggedFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::page::pal(cx);
        div()
            .px(cpx(8.))
            .py(cpx(3.))
            .rounded(crate::tokens::r2())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .text_size(cpx(12.))
            .text_color(p.tx)
            .child(self.name.clone())
    }
}

/// The views of the folders shown so far, by folder and nothing else: neither the chat nor its
/// account has a say in which files are open.
struct Views<V>(HashMap<PathBuf, V>);

impl Global for Views<Entity<FilesView>> {}

impl<V: Clone> Views<V> {
    /// The folder's view; `make` for one not shown yet, when those `keep` lets go of go. One
    /// that is `stale` is made again from what it was.
    fn of(
        &mut self,
        root: &Path,
        stale: impl Fn(&V) -> bool,
        keep: impl Fn(&V) -> bool,
        make: impl FnOnce(Option<V>) -> V,
    ) -> V {
        let old = match self.0.get(root) {
            Some(v) if !stale(v) => return v.clone(),
            v => v.cloned(),
        };
        self.0.retain(|_, v| keep(v));
        let view = make(old);
        self.0.insert(root.to_path_buf(), view.clone());
        view
    }
}

/// The folder's files, as they were left.
pub fn for_folder(root: &Path, window: &mut Window, cx: &mut App) -> Entity<FilesView> {
    view_of(root, None, window, cx)
}

/// One file of a folder, for a tab of its own. What was typed in it in the folder's own view
/// comes along: a file is open in one place only.
pub fn for_file(
    root: &Path,
    path: &Path,
    line: Option<u32>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FilesView> {
    let had = tab_of(path, cx).is_some();
    let view = view_of(root, Some(path), window, cx);
    let from = (!had).then(|| for_folder(root, window, cx));
    let draft = from.and_then(|v| v.update(cx, |v, cx| v.hand_out(path, cx)));
    if line.is_some() || !had {
        view.update(cx, |v, cx| v.start(draft, line, window, cx));
    }
    view
}

/// The view of a file that has a tab.
fn tab_of(path: &Path, cx: &App) -> Option<Entity<FilesView>> {
    let views = cx.try_global::<Views<Entity<FilesView>>>()?;
    let view = views.0.get(path)?;
    let v = view.read(cx);
    (v.solo.is_some() && !v.docs.is_empty()).then(|| view.clone())
}

fn view_of(
    root: &Path,
    file: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FilesView> {
    if !cx.has_global::<Views<Entity<FilesView>>>() {
        cx.set_global(Views::<Entity<FilesView>>(HashMap::new()));
    }
    cx.update_global(|views: &mut Views<Entity<FilesView>>, cx| {
        let here = window.window_handle();
        let cx = std::cell::RefCell::new(cx);
        views.of(
            file.unwrap_or(root),
            |v| v.read(&cx.borrow()).window != here,
            |v| !v.read(&cx.borrow()).docs.is_empty(),
            |old| {
                let cx = &mut **cx.borrow_mut();
                let file = file.map(Path::to_path_buf);
                let view = cx.new(|cx| FilesView::new(root.to_path_buf(), file, window, cx));
                if let Some(old) = old {
                    view.update(cx, |v, cx| v.take_over(&old, window, cx));
                }
                view
            },
        )
    })
}

/// The folder's files show in another window that is still open.
pub fn in_other_window(root: &Path, window: &Window, cx: &App) -> bool {
    let views = cx.try_global::<Views<Entity<FilesView>>>();
    let there = views.and_then(|v| v.0.get(root)).map(|v| v.read(cx).window);
    there.is_some_and(|w| w != window.window_handle() && cx.windows().contains(&w))
}

/// Where in a file to go once it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// From 1.
    pub line: Option<u32>,
    /// With no line: text to look for (what an edit wrote).
    pub near: Option<String>,
}

/// An open file.
struct Doc {
    path: PathBuf,
    /// From the project's folder; the whole path for a file elsewhere.
    label: String,
    inside: bool,
    /// None while it is read.
    state: Option<Result<Shown, String>>,
    /// Markdown as a page, an SVG as its picture; else their source.
    rendered: bool,
    /// The file is not on disk any more.
    gone: bool,
    spot: Option<Spot>,
    /// Text the last run left unsaved, until the file is read.
    draft: Option<Draft>,
    /// Moves with every save and reading, so an older look at the disk is known as one.
    rev: u64,
    ask: Option<edit::Ask>,
    /// Compare: the disk's version against the text here.
    diff: Option<Rc<FileView>>,
    /// The disk's version Compare showed: that one, and no newer, is what "Keep mine" is over.
    seen: Option<(Stamp, Vec<u8>)>,
    /// Outside the project's folder, where the user said yes to saving.
    outside_ok: Option<PathBuf>,
    saving: bool,
    save_again: bool,
    /// Close once saved.
    closing: bool,
    /// Autosave's wait.
    auto: Option<Task<()>>,
}

/// What an open file shows.
struct Shown {
    real: PathBuf,
    stamp: Stamp,
    len: u64,
    view: Kind,
}

enum Kind {
    Text(Box<TextDoc>),
    Image { image: Arc<Image>, size: (u32, u32) },
    Pdf,
    Not(doc::NotShown),
}

struct TextDoc {
    editor: Entity<EditorState>,
    format: Format,
    /// The disk's content this text is over, and that as text.
    base: Arc<Vec<u8>>,
    saved: Rope,
    dirty: bool,
    lang: Option<Lang>,
    markdown: bool,
    svg: bool,
    /// The line a link pointed at, lit.
    mark: RangeDecorationCollection,
    /// The rendered page or picture, made when first shown.
    page: Option<(Entity<TextViewState>, SharedString)>,
    picture: Option<Arc<Image>>,
    _sub: Subscription,
}

/// The menu of a row (None: the empty part of the tree).
struct RowMenu {
    row: Option<Row>,
    at: Point<Pixels>,
}

pub struct FilesView {
    root: PathBuf,
    /// A tab's view: this file only, and no tree.
    solo: Option<PathBuf>,
    /// A tab's view is on screen: it looks at the disk then.
    seen: bool,
    window: AnyWindowHandle,
    /// All of the view, and the tree's rows.
    within: FocusHandle,
    focus: FocusHandle,

    tree: Tree,
    rows: Rc<Vec<Row>>,
    states: States,
    kept: Arc<BTreeSet<String>>,
    /// Folders that could not be read, and why.
    failed: HashMap<String, String>,
    picked: Option<String>,
    /// To scroll to once the folders over it are read.
    reveal: Option<String>,
    scroll: UniformListScrollHandle,
    menu: Option<RowMenu>,
    /// The tree is being read again; another ask waits for its end.
    reading: bool,
    again: bool,

    filter: Entity<InputState>,
    /// The filter's matches, best first; None with an empty filter.
    found: Option<Vec<String>>,
    found_at: usize,
    /// Counts filter changes, so a slow answer to an older one is dropped.
    asked: u64,
    /// Said over the tree: a link's file that isn't here.
    note: Option<String>,
    /// A new or another name being typed, or a file about to go to the trash.
    naming: Option<names::Naming>,
    trashing: Option<names::Trashing>,

    autosave: bool,
    /// The unsaved text on its way to the app's folder.
    keeping: Option<Task<()>>,
    /// Go to line, over the foot.
    going: Option<(Entity<InputState>, Subscription)>,
    docs: Vec<Doc>,
    current: Option<PathBuf>,
    /// Narrow: the tree shows though a file is open.
    at_tree: bool,
    width: Rc<Cell<f32>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FilesEvent> for FilesView {}

impl FilesView {
    fn new(
        root: PathBuf,
        solo: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Filter files")));
        let sub = cx.subscribe_in(
            &filter,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => this.filter_changed(cx),
                InputEvent::PressEnter { .. } => this.open_found(window, cx),
                _ => {}
            },
        );
        let mut this = FilesView {
            root,
            solo,
            seen: true,
            window: window.window_handle(),
            within: cx.focus_handle(),
            focus: cx.focus_handle(),
            tree: Tree::default(),
            rows: Rc::default(),
            states: States::default(),
            kept: Arc::default(),
            failed: HashMap::new(),
            picked: None,
            reveal: None,
            scroll: UniformListScrollHandle::new(),
            menu: None,
            reading: false,
            again: false,
            filter,
            found: None,
            found_at: 0,
            asked: 0,
            note: None,
            naming: None,
            trashing: None,
            autosave: false,
            keeping: None,
            going: None,
            docs: vec![],
            current: None,
            at_tree: true,
            width: Rc::default(),
            _subs: vec![sub],
        };
        if this.solo.is_none() {
            this.load(String::new(), cx);
        } else {
            this.at_tree = false;
            this.look_often(cx);
        }
        this.refresh(cx);
        this.restore(window, cx);
        this
    }

    // ---- A tab's one file (#291) ----------------------------------------------------------

    /// What its unsaved text is kept under.
    fn key(&self) -> &Path {
        self.solo.as_deref().unwrap_or(&self.root)
    }

    /// Opens the tab's file; `draft`: as it was left in the folder's own view.
    fn start(
        &mut self,
        draft: Option<Draft>,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.solo.clone() else {
            return;
        };
        let spot = Spot { line, near: None };
        if let Some(draft) = draft {
            let mut d = self.new_doc(path.clone(), spot.clone());
            d.draft = Some(draft);
            self.docs = vec![d];
            self.current = Some(path.clone());
            self.read(path, false, window, cx);
            return self.keep_soon(cx);
        }
        self.open_path(path, spot, false, window, cx);
    }

    /// Lets go of a file that gets a tab of its own; what is not saved in it goes along.
    fn hand_out(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<Draft> {
        let draft = self.docs.iter().find(|d| d.path == path)?.unsaved(cx);
        self.close(path, cx);
        draft
    }

    /// No panel polls for a tab: while it is on screen it looks at the disk by itself.
    fn look_often(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(LOOK).await;
            let look = |this: &mut Self, cx: &mut Context<Self>| {
                if this.seen {
                    this.refresh(cx);
                }
            };
            if this.update(cx, look).is_err() {
                break;
            }
        })
        .detach();
    }

    /// The tab is gone: a file with nothing unsaved is let go of.
    pub fn let_go(&mut self) {
        self.docs.retain(Doc::dirty);
    }

    pub fn set_seen(&mut self, seen: bool, cx: &mut Context<Self>) {
        if seen && !std::mem::replace(&mut self.seen, seen) {
            self.refresh(cx);
        }
        self.seen = seen;
    }

    /// The tab's ✕: asks about unsaved text first, then [`FilesEvent::Closed`].
    pub fn close_tab(&mut self, cx: &mut Context<Self>) {
        match self.solo.clone() {
            Some(path) if self.docs.iter().any(|d| d.path == path) => self.ask_close(&path, cx),
            _ => cx.emit(FilesEvent::Closed),
        }
    }

    /// The tab's file has text that is not on disk.
    pub fn unsaved_tab(&self) -> bool {
        self.solo.is_some() && self.docs.iter().any(Doc::dirty)
    }

    /// The keyboard goes to the text.
    pub fn take_keys(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.doc().and_then(Doc::text) {
            Some(t) => {
                let editor = t.editor.clone();
                editor.update(cx, |e, cx| e.focus(window, cx));
            }
            None => window.focus(&self.within, cx),
        }
    }

    /// Files with a tab go by their folder's or their own new name too.
    fn move_tabs(&self, from: &str, to: &str, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let tabs: Vec<_> = cx
            .try_global::<Views<Entity<FilesView>>>()
            .into_iter()
            .flat_map(|v| v.0.iter())
            .filter_map(|(path, v)| {
                let rel = place::rel_of(&root, path)?;
                let label = names::moved(&rel, from, to)?;
                Some((path.clone(), place::join(&root, &label)?, label, v.clone()))
            })
            .collect();
        for (old, path, label, view) in tabs {
            let own = view.update(cx, |v, cx| {
                if v.solo.is_none() {
                    return false;
                }
                let real = place::real(&root, &path).map_or_else(|_| path.clone(), |r| r.path);
                (v.solo, v.current) = (Some(path.clone()), Some(path.clone()));
                v.renamed(&old, label, path.clone(), real, cx);
                cx.emit(FilesEvent::Moved(path.clone()));
                cx.notify();
                true
            });
            if own {
                let views = cx.global_mut::<Views<Entity<FilesView>>>();
                if let Some(v) = views.0.remove(&old) {
                    views.0.insert(path, v);
                }
            }
        }
    }

    /// The file is another view's to show: this one's when it is a tab's file, else a tab's.
    fn elsewhere_opens(&self, path: &Path, line: Option<u32>, cx: &mut Context<Self>) -> bool {
        let other = match &self.solo {
            Some(own) => own != path,
            None => tab_of(path, cx).is_some(),
        };
        if other {
            cx.emit(FilesEvent::Tab(path.to_path_buf(), line));
        }
        other
    }

    // ---- The tree -------------------------------------------------------------------------

    /// Reads one folder now (just opened).
    fn load(&mut self, rel: String, cx: &mut Context<Self>) {
        let (root, kept) = (self.root.clone(), self.kept.clone());
        cx.spawn(async move |this, cx| {
            let dir = rel.clone();
            let got = cx
                .background_spawn(async move { dir::list(&root, &dir, &kept) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.took(&rel, got);
                this.rebuild(cx);
            });
        })
        .detach();
    }

    fn took(&mut self, rel: &str, got: Result<Vec<dir::Entry>, String>) -> bool {
        match got {
            Ok(entries) => self.failed.remove(rel).is_some() | self.tree.set(rel, entries),
            Err(e) => self.failed.insert(rel.to_string(), e.clone()) != Some(e),
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.rows = Rc::new(self.tree.rows());
        let at = self
            .reveal
            .as_ref()
            .and_then(|rel| self.rows.iter().position(|r| r.rel == *rel));
        if let Some(at) = at {
            self.reveal = None;
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// Reads the open folders, git's state and the open files again: on opening, and as often
    /// as whatever draws the view polls. Only what differs is drawn anew.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reading, true) {
            self.again = true;
            return;
        }
        let root = self.root.clone();
        let folders = self.tree.shown();
        let docs: Vec<_> = self
            .docs
            .iter()
            .filter_map(|d| match &d.state {
                Some(Ok(s)) => {
                    let base = match &s.view {
                        Kind::Text(t) => t.base.clone(),
                        _ => Arc::default(),
                    };
                    Some((d.path.clone(), s.real.clone(), d.rev, s.stamp.clone(), base))
                }
                _ => None,
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let (kept, states, lists, looks) = cx
                .background_spawn(async move {
                    let git = GitCli::default();
                    let kept = Arc::new(dir::tracked_ignored(&git, &root));
                    let states = state::read(&git, &root);
                    let lists: Vec<_> = folders
                        .into_iter()
                        .map(|f| {
                            let l = dir::list(&root, &f, &kept);
                            (f, l)
                        })
                        .collect();
                    let looks: Vec<_> = docs
                        .into_iter()
                        .map(|(path, real, rev, stamp, base)| {
                            let look = doc::look(&real, &stamp, &base);
                            (path, rev, look)
                        })
                        .collect();
                    (kept, states, lists, looks)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                this.kept = kept;
                let mut moved = false;
                for (rel, got) in lists {
                    if got.is_err() && !rel.is_empty() {
                        // The folder is gone; its parent's list says the rest.
                        this.tree.forget(&rel);
                        moved = true;
                    } else {
                        moved |= this.took(&rel, got);
                    }
                }
                if moved {
                    this.rebuild(cx);
                }
                if states != this.states {
                    this.states = states;
                    cx.notify();
                }
                for (path, rev, look) in looks {
                    this.looked(&path, rev, look, cx);
                }
                if std::mem::take(&mut this.again) {
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn toggle(&mut self, rel: &str, cx: &mut Context<Self>) {
        if self.tree.toggle(rel) && !self.tree.loaded(rel) {
            self.load(rel.to_string(), cx);
        }
        self.rebuild(cx);
    }

    fn pick(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.picked = Some(row.rel.clone());
        if row.dir {
            self.toggle(&row.rel, cx);
        } else if let Some(path) = place::join(&self.root, &row.rel) {
            self.open_path(path, Spot::default(), !self.wide(), window, cx);
        }
        cx.notify();
    }

    fn wide(&self) -> bool {
        self.width.get() >= WIDE
    }

    /// Opens the folders above a file of the project and scrolls its row into view.
    fn show_in_tree(&mut self, rel: &str, cx: &mut Context<Self>) {
        self.tree.reveal(rel);
        self.picked = Some(rel.to_string());
        self.reveal = self.picked.clone();
        for dir in self.tree.shown() {
            if !self.tree.loaded(&dir) {
                self.load(dir, cx);
            }
        }
        self.rebuild(cx);
    }

    /// The tree's own keys. True when taken.
    fn tree_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.rows.clone();
        let at = self
            .picked
            .as_ref()
            .and_then(|p| rows.iter().position(|r| r.rel == *p));
        let to = match (key, at) {
            ("down", None) | ("home", _) => 0,
            ("down", Some(i)) => i + 1,
            ("up", Some(i)) => i.saturating_sub(1),
            ("end", _) => rows.len().saturating_sub(1),
            ("f2", Some(i)) => {
                self.act(tree::Act::Rename, Some(&rows[i]), window, cx);
                return true;
            }
            ("delete", Some(i)) => {
                self.act(tree::Act::Trash, Some(&rows[i]), window, cx);
                return true;
            }
            ("enter" | "space", Some(i)) => {
                self.pick(&rows[i], window, cx);
                return true;
            }
            ("right", Some(i)) if rows[i].dir && !rows[i].open => {
                self.toggle(&rows[i].rel, cx);
                return true;
            }
            ("right", Some(i)) if rows[i].dir => i + 1,
            ("left", Some(i)) if rows[i].open => {
                self.toggle(&rows[i].rel, cx);
                return true;
            }
            ("left", Some(i)) => {
                let up = place::parent(&rows[i].rel);
                rows.iter().position(|r| r.rel == up).unwrap_or(i)
            }
            _ => return false,
        };
        if let Some(row) = rows.get(to) {
            self.picked = Some(row.rel.clone());
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            cx.notify();
        }
        true
    }

    // ---- The filter -----------------------------------------------------------------------

    fn filter_changed(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        self.found_at = 0;
        self.note = None;
        let (asked, root) = (self.asked, self.root.clone());
        let query = self.filter.read(cx).value().trim().replace('\\', "/");
        if query.is_empty() {
            self.found = None;
            return cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    let all = crate::chat_view::file_lister().list(&root);
                    wraithgrid_chat::files::rank_paths(&all, &query, FOUND_MAX)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.found = Some(found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |f, cx| f.set_value("", window, cx));
        self.asked += 1;
        self.found = None;
        self.note = None;
        cx.notify();
    }

    /// Enter in the filter: the lit match.
    fn open_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hit = self
            .found
            .as_ref()
            .and_then(|f| f.get(self.found_at))
            .cloned();
        if let Some(hit) = hit {
            self.pick_found(&hit, window, cx);
        }
    }

    /// A match: a file opens, a folder shows in the tree.
    fn pick_found(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dir) = rel.strip_suffix('/') {
            self.clear_filter(window, cx);
            self.show_in_tree(dir, cx);
            if !self.tree.is_open(dir) {
                self.toggle(dir, cx);
            }
        } else if let Some(path) = place::join(&self.root, rel) {
            self.show_in_tree(rel, cx);
            self.open_path(path, Spot::default(), true, window, cx);
        }
    }

    // ---- Open files -----------------------------------------------------------------------

    /// A file named in a chat or a diff, by a path from this folder, a whole one or `~/…`. One
    /// that isn't there is looked for by the end of its path; with no single match the filter
    /// shows what comes close.
    pub fn open_target(
        &mut self,
        target: &Target,
        near: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (root, named) = (self.root.clone(), target.path.clone());
        let find = move || {
            let home = wraithgrid_core::paths::home_dir();
            link::find(&root, &named, &home, || {
                crate::chat_view::file_lister().list(&root).to_vec()
            })
        };
        let line = target.line;
        self.open_found_at(find, Spot { line, near }, window, cx);
    }

    /// A file a diff names, from its repository's top.
    pub fn open_by_git(&mut self, t: &Target, window: &mut Window, cx: &mut Context<Self>) {
        let (root, named) = (self.root.clone(), t.path.clone());
        let spot = Spot {
            line: t.line,
            near: None,
        };
        self.open_found_at(move || link::find_by_git(&root, &named), spot, window, cx);
    }

    fn open_found_at(
        &mut self,
        find: impl FnOnce() -> Result<PathBuf, String> + Send + 'static,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let found = cx.background_spawn(async move { find() }).await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Ok(path) => {
                    this.open_path(path.clone(), spot, true, window, cx);
                    if let Some(rel) =
                        place::rel_of(&this.root, &path).filter(|_| this.solo.is_none())
                    {
                        this.show_in_tree(&rel, cx);
                    }
                }
                Err(tail) => {
                    if this.solo.is_some() {
                        return this.say(t!("{tail} is not in this folder.", tail = tail), cx);
                    }
                    let name = place::name(&tail).to_string();
                    this.at_tree = true;
                    this.filter
                        .update(cx, |f, cx| f.set_value(name.clone(), window, cx));
                    this.filter_changed(cx);
                    this.note = Some(t!("{tail} is not in this folder.", tail = tail));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Shows a file, at a place in it. `focus`: the keyboard goes to it.
    fn open_path(
        &mut self,
        path: PathBuf,
        spot: Spot,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rel = place::rel_of(&self.root, &path);
        // One entry per file, however it was named.
        let path = rel
            .as_deref()
            .and_then(|r| place::join(&self.root, r))
            .unwrap_or(path);
        if self.elsewhere_opens(&path, spot.line, cx) {
            return;
        }
        self.at_tree = false;
        self.menu = None;
        self.current = Some(path.clone());
        cx.notify();
        if let Some(d) = self.docs.iter_mut().find(|d| d.path == path) {
            if !matches!(d.state, Some(Err(_))) {
                d.spot = Some(spot);
                self.go_to_spot(focus, window, cx);
                return self.refresh(cx);
            }
            d.state = None;
            d.spot = Some(spot);
        } else {
            self.make_room();
            let doc = self.new_doc(path.clone(), spot);
            self.docs.push(doc);
        }
        self.read(path, focus, window, cx);
    }

    fn new_doc(&self, path: PathBuf, spot: Spot) -> Doc {
        let rel = place::rel_of(&self.root, &path);
        Doc {
            inside: rel.is_some(),
            label: rel.unwrap_or_else(|| path.display().to_string()),
            path,
            state: None,
            rendered: true,
            gone: false,
            spot: Some(spot),
            draft: None,
            rev: 0,
            ask: None,
            diff: None,
            seen: None,
            outside_ok: None,
            saving: false,
            save_again: false,
            closing: false,
            auto: None,
        }
    }

    /// Reads a file from the disk into its entry; one with a draft as it was left.
    fn read(&mut self, path: PathBuf, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        // Asked for again meanwhile (its draft was found): only the last reading counts.
        d.rev += 1;
        let (rev, base) = (d.rev, d.draft.as_ref().map(Draft::base));
        cx.spawn_in(window, async move |this, cx| {
            let at = path.clone();
            let got = cx
                .background_spawn(async move {
                    let left = base.and_then(|b| doc::reopen(&root, &at, b));
                    let got = left.map_or_else(|| doc::open(&root, &at), Ok)?;
                    // Loading the grammars the first time takes a moment: here, not on a draw.
                    let lang = match &got.body {
                        Body::Text { text, .. } => Lang::of(&at, text),
                        _ => None,
                    };
                    Ok::<_, String>((got, lang))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(i) = this
                    .docs
                    .iter()
                    .position(|d| d.path == path && d.rev == rev)
                else {
                    return;
                };
                let shown = got.map(|(o, lang)| this.shown(&path, o, lang, window, cx));
                let d = &mut this.docs[i];
                (d.gone, d.rev) = (false, d.rev + 1);
                // A place to go is for the source, not the page made of it.
                let spot = d.spot.as_ref();
                if spot.is_some_and(|s| s.line.is_some() || s.near.is_some()) {
                    d.rendered = false;
                }
                d.state = Some(shown);
                if d.text().is_some_and(|t| t.saved.len() > PAGE_MAX) {
                    d.rendered = false;
                }
                let editor = d.text().map(|t| t.editor.clone());
                if let Some((editor, draft)) = editor.and_then(|e| Some((e, d.draft.take()?))) {
                    d.rendered = false;
                    editor.update(cx, |e, cx| e.replace_all(draft.text, window, cx));
                    // What became of the file since it was typed.
                    this.edited(&path, cx);
                    this.refresh(cx);
                }
                if this.current.as_ref() == Some(&path) {
                    this.go_to_spot(focus, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn shown(
        &mut self,
        path: &Path,
        o: Opened,
        lang: Option<Lang>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Shown {
        let view = match o.body {
            Body::Text {
                text,
                format,
                base,
                svg,
            } => {
                let name = lang.map_or("text".into(), |l| l.name().to_lowercase());
                let (tab_size, hard_tabs) = indent(&text);
                let editor = cx.new(|cx| {
                    let mut e = EditorState::new(window, cx)
                        .language(name)
                        .folding(false)
                        .indent_guides(false)
                        .soft_wrap(false)
                        .tab_size(TabSize {
                            tab_size,
                            hard_tabs,
                        })
                        .default_value(text);
                    e.set_highlighter_factory(ink::factory(lang), cx);
                    e
                });
                let mark = editor.update(cx, |e, cx| {
                    e.create_range_decorations_collection(vec![], cx)
                });
                let sub = watch(&editor, path.to_path_buf(), cx);
                Kind::Text(Box::new(TextDoc {
                    saved: editor.read(cx).text().clone(),
                    dirty: false,
                    _sub: sub,
                    editor,
                    mark,
                    format,
                    base,
                    lang,
                    markdown: is_markdown(path),
                    svg,
                    page: None,
                    picture: None,
                }))
            }
            Body::Image { kind, bytes, size } => Kind::Image {
                image: Arc::new(Image::from_bytes(format_of(kind), bytes.to_vec())),
                size,
            },
            Body::Pdf => Kind::Pdf,
            Body::Not(n) => Kind::Not(n),
        };
        Shown {
            real: o.real,
            stamp: o.stamp,
            len: o.len,
            view,
        }
    }

    /// Shows what is on disk now, the reader left where they were.
    /// `anyway`: over text that isn't saved too (undo brings it back).
    fn reload(&mut self, path: PathBuf, anyway: bool, cx: &mut Context<Self>) {
        let (root, handle) = (self.root.clone(), self.window);
        cx.spawn(async move |this, cx| {
            let at = path.clone();
            let got = cx
                .background_spawn(async move { doc::open(&root, &at) })
                .await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.reloaded(&path, got, anyway, window, cx));
            });
        })
        .detach();
    }

    fn reloaded(
        &mut self,
        path: &Path,
        got: Result<Opened, String>,
        anyway: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.docs.iter().position(|d| d.path == path) else {
            return;
        };
        cx.notify();
        let d = &mut self.docs[i];
        if d.saving {
            return;
        }
        // Typed in while the disk was read: that is not thrown away.
        if d.dirty() && !anyway {
            d.ask.get_or_insert(edit::Ask::Changed { save: false });
            return;
        }
        let mut got = match got {
            Ok(got) => got,
            Err(e) if d.dirty() => {
                d.ask = Some(edit::Ask::Failed(e));
                return;
            }
            Err(e) => {
                d.state = Some(Err(e));
                return;
            }
        };
        d.rev += 1;
        (d.ask, d.diff, d.auto, d.closing) = (None, None, None, false);
        // Text again: the same editor, so its scroll and caret stay.
        if let (
            Some(Ok(s)),
            Body::Text {
                text, format, base, ..
            },
        ) = (&mut self.docs[i].state, &mut got.body)
        {
            if let Kind::Text(t) = &mut s.view {
                (s.stamp, s.len, s.real) = (got.stamp, got.len, got.real);
                (t.format, t.base) = (format.clone(), base.clone());
                (t.page, t.picture) = (None, None);
                let text = std::mem::take(text);
                t.saved = Rope::from(text.as_str());
                let undoable = std::mem::take(&mut t.dirty);
                t.editor.update(cx, |e, cx| {
                    let (at, scroll) = (e.cursor_position(), e.scroll_offset());
                    if undoable {
                        e.replace_all(text, window, cx);
                    } else {
                        e.set_value(text, window, cx);
                    }
                    let at = e.text().position_to_offset(&at);
                    e.set_selected_range(at..at, cx);
                    e.set_scroll_offset(scroll, cx);
                });
                return;
            }
        }
        let lang = match &got.body {
            Body::Text { text, .. } => Lang::of(path, text),
            _ => None,
        };
        let shown = self.shown(path, got, lang, window, cx);
        self.docs[i].state = Some(Ok(shown));
    }

    fn doc(&self) -> Option<&Doc> {
        let at = self.current.as_ref()?;
        self.docs.iter().find(|d| d.path == *at)
    }

    fn doc_mut(&mut self) -> Option<&mut Doc> {
        let at = self.current.as_ref()?;
        self.docs.iter_mut().find(|d| d.path == *at)
    }

    /// Takes the open file to the line asked for, once its editor has been laid out.
    fn go_to_spot(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.doc_mut() else { return };
        let Some(Ok(Shown {
            view: Kind::Text(t),
            ..
        })) = &d.state
        else {
            return;
        };
        let (editor, mark) = (t.editor.clone(), t.mark.clone());
        let spot = d.spot.take().unwrap_or_default();
        let line = spot.line.or_else(|| {
            let near = spot.near.as_deref()?;
            let text = editor.read(cx).text().to_string();
            line_of(&text, near)
        });
        if line.is_some() {
            d.rendered = false;
        }
        if focus && line.is_none() {
            editor.update(cx, |e, cx| e.focus(window, cx));
        }
        let Some(line) = line else { return };
        show_line(editor, mark, line, 8, window, cx);
    }

    /// An open file under its new name; what it is saved over stays.
    fn renamed(
        &mut self,
        old: &Path,
        label: String,
        path: PathBuf,
        real: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.docs.iter_mut().find(|d| d.path == old) else {
            return;
        };
        (d.label, d.path) = (label, path.clone());
        d.rev += 1;
        // A save under the old name reports to nobody now.
        (d.saving, d.save_again, d.closing) = (false, false, false);
        if let Some(Ok(s)) = &mut d.state {
            s.real = real;
        }
        if let Some(t) = d.text_mut() {
            t.markdown = is_markdown(&path);
            t._sub = watch(&t.editor, path, cx);
        }
    }

    fn close(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(i) = self.docs.iter().position(|d| d.path == path) else {
            return;
        };
        self.docs.remove(i);
        self.keep_soon(cx);
        if self.solo.is_some() {
            cx.emit(FilesEvent::Closed);
        }
        if self.current.as_deref() == Some(path) {
            // The one opened before it.
            self.current = i
                .checked_sub(1)
                .or(Some(0))
                .and_then(|i| self.docs.get(i))
                .map(|d| d.path.clone());
            self.at_tree |= self.current.is_none();
        }
        cx.notify();
    }

    /// Files with unsaved text stay, however many.
    fn make_room(&mut self) {
        while self.docs.len() >= DOCS_MAX {
            let Some(i) = self
                .docs
                .iter()
                .position(|d| Some(&d.path) != self.current.as_ref() && !d.dirty() && !d.saving)
            else {
                return;
            };
            self.docs.remove(i);
        }
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.within.contains_focused(window, cx)
    }

    /// Says a line over the tree.
    pub fn say(&mut self, what: String, cx: &mut Context<Self>) {
        self.note = Some(what);
        cx.notify();
    }

    fn mention(&mut self, rel: &str, cx: &mut Context<Self>) {
        if let Some(path) = place::join(&self.root, rel) {
            cx.emit(FilesEvent::Mention(path));
        }
    }
}

/// Tells the view when `path`'s text is typed in.
fn watch(editor: &Entity<EditorState>, path: PathBuf, cx: &mut Context<FilesView>) -> Subscription {
    cx.subscribe(editor, move |this, _, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            this.edited(&path, cx);
        }
    })
}

/// Scrolls the editor so `line` (from 1) is in its upper third, the line lit. Waits, a
/// few frames at most, for an editor that has not been laid out.
fn show_line(
    editor: Entity<EditorState>,
    mark: RangeDecorationCollection,
    line: u32,
    tries: u8,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(height) = editor.read(cx).line_height() else {
        if tries > 0 {
            window.on_next_frame(move |window, cx| {
                show_line(editor, mark, line, tries - 1, window, cx)
            });
            window.refresh();
        }
        return;
    };
    let lit = cx.theme().foreground.opacity(0.09);
    let range = editor.update(cx, |e, cx| {
        let row = line.saturating_sub(1);
        e.set_cursor_position(Position::new(row, 0), window, cx);
        let top = height * row as f32 - e.input_bounds().size.height / 3.;
        e.set_scroll_offset(point(px(0.), -top.max(px(0.))), cx);
        let text = e.text();
        text.position_to_offset(&Position::new(row, 0))
            ..text.position_to_offset(&Position::new(row, u32::MAX))
    });
    let fill = RangeDecoration::new(range)
        .with_style(RangeDecorationStyle::Fill)
        .with_color(lit);
    mark.set(vec![fill], cx);
}

/// The line (from 1) where `near` starts in `text`; else where its first telling line is.
fn line_of(text: &str, near: &str) -> Option<u32> {
    let near = near.trim_end();
    let at = if near.is_empty() {
        None
    } else {
        text.find(near).or_else(|| {
            near.lines()
                .filter(|l| l.trim().len() > 3)
                .find_map(|l| text.find(l))
        })
    }?;
    u32::try_from(text[..at].matches('\n').count() + 1).ok()
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["md", "markdown", "mdx"].contains(&e.to_lowercase().as_str()))
}

fn format_of(kind: ImageKind) -> ImageFormat {
    match kind {
        ImageKind::Png => ImageFormat::Png,
        ImageKind::Jpeg => ImageFormat::Jpeg,
        ImageKind::Gif => ImageFormat::Gif,
        ImageKind::Webp => ImageFormat::Webp,
        ImageKind::Bmp => ImageFormat::Bmp,
        ImageKind::Ico => ImageFormat::Ico,
        ImageKind::Svg => ImageFormat::Svg,
    }
}

#[cfg(test)]
mod tests {
    use super::{is_markdown, line_of, Views};
    use core::prelude::v1::test;
    use std::path::Path;

    #[test]
    fn open_files_belong_to_the_folder_not_the_account() {
        // As "Continue as…" does: another account (and, across CLIs, another pane), one folder.
        let mut views = Views(Default::default());
        let no = |_: &i32| false;
        let chats = [
            ("p1", "work", "/a"),
            ("p1", "home", "/a"),
            ("p2", "x", "/a"),
        ];
        let mut made = 0;
        for (_, _, folder) in chats {
            let v = views.of(Path::new(folder), no, no, |_| {
                made += 1;
                made
            });
            assert_eq!(v, 1);
        }
        // Another folder has its own, and one with nothing open is let go then.
        assert_eq!(views.of(Path::new("/b"), no, |v| *v != 1, |_| 2), 2);
        assert_eq!(views.of(Path::new("/a"), no, |_| true, |_| 3), 3);
        // In another window it is made again from what it was.
        let again = views.of(Path::new("/a"), |_| true, |_| true, |old| old.unwrap() + 7);
        assert_eq!(again, 10);
    }

    #[test]
    fn an_edit_is_found_by_what_it_wrote() {
        let text = "a\nfn one() {\n    1\n}\nfn two() {\n    2\n}\n";
        assert_eq!(line_of(text, "fn two() {\n    2\n"), Some(5));
        // Changed since: the first line that is still there.
        assert_eq!(line_of(text, "}\nfn two() {\n    three\n"), Some(5));
        assert_eq!(line_of(text, "gone"), None);
        assert_eq!(line_of(text, ""), None);
    }

    #[test]
    fn markdown_is_told_by_its_ending() {
        assert!(is_markdown(Path::new("README.MD")));
        assert!(!is_markdown(Path::new("a.rs")));
    }
}
