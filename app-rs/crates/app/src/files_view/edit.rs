//! Editing in the Files tab (#277): saving in the file's own encoding and line ends, and what is
//! asked first: a file that changed on disk meanwhile (reload, keep mine, compare), one that is
//! gone, a link that leaves the project, a letter the encoding has no room for. Nothing on disk
//! is written over without the user having seen it (`wraithgrid_files::doc::save` decides).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::input::Rope;
use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_files::doc::{self, OnDisk, Save, Saved, Then};
use wraithgrid_files::drafts::{self, Draft};
use wraithgrid_files::text::{self, Encoding};
use wraithgrid_git::DiffLineKind;

use super::{tab_of, Doc, FilesView, Kind, Shown, Spot, TextDoc, Views};
use crate::changes::diff::FileView;
use crate::changes::ui::{self, z, Btn, Pal};

/// Autosave waits for a pause this long in the typing.
const AUTOSAVE: Duration = Duration::from_millis(1000);
/// Unsaved text is kept in the app's folder this long after the last key.
const KEEP: Duration = Duration::from_millis(500);

/// What a file waits for an answer to, over its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Ask {
    /// Changed here and on disk. `save`: Save found out, and goes on after "Keep mine".
    Changed {
        save: bool,
    },
    Gone,
    /// Saving writes to this place outside the project's folder.
    Leaves(PathBuf),
    NoRoom(char, Encoding),
    Failed(String),
    /// Closed with text that isn't saved.
    Close,
}

/// What a file holds on disk now, or why that is not known.
type Disk = Result<(doc::Stamp, Vec<u8>), String>;

/// An answer, as its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Reload,
    KeepMine,
    Compare,
    SaveAgain,
    SaveThere,
    AsUtf8,
    SaveAndClose,
    CloseUnsaved,
    Cancel,
}

impl Ask {
    fn text(&self) -> String {
        match self {
            Ask::Changed { .. } => {
                t!("This file changed on disk, and you have changes here that are not saved.")
                    .into()
            }
            Ask::Gone => t!("This file is not on disk any more.").into(),
            Ask::Leaves(to) => t!(
                "This file is outside the project\u{2019}s folder, at {to}. Save it there?",
                to = to.display()
            ),
            Ask::NoRoom(c, e) => t!(
                "This file is {label}, which cannot write \u{201c}{c}\u{201d}.",
                label = e.label(),
                c = c
            ),
            Ask::Failed(why) => why.clone(),
            Ask::Close => t!("The changes here are not saved.").into(),
        }
    }

    fn answers(&self) -> Vec<(Answer, &'static str, Btn)> {
        use Answer::*;
        match self {
            Ask::Changed { .. } => vec![
                (Reload, t!("Reload"), Btn::Plain),
                (KeepMine, t!("Keep mine"), Btn::Plain),
                (Compare, t!("Compare"), Btn::Ghost),
            ],
            Ask::Gone => vec![
                (SaveAgain, t!("Save it again"), Btn::Plain),
                (Cancel, t!("Cancel"), Btn::Ghost),
            ],
            Ask::Leaves(_) => vec![
                (SaveThere, t!("Save there"), Btn::Plain),
                (Cancel, t!("Cancel"), Btn::Ghost),
            ],
            Ask::NoRoom(..) => vec![
                (AsUtf8, t!("Save as UTF-8"), Btn::Plain),
                (Cancel, t!("Cancel"), Btn::Ghost),
            ],
            Ask::Failed(_) => vec![(Cancel, t!("Close"), Btn::Ghost)],
            Ask::Close => vec![
                (SaveAndClose, t!("Save and close"), Btn::Plain),
                (CloseUnsaved, t!("Close without saving"), Btn::Danger),
                (Cancel, t!("Cancel"), Btn::Ghost),
            ],
        }
    }
}

/// Folders whose drafts of the last run were taken up in this one: they are not read again.
#[derive(Default)]
struct Restored(HashSet<PathBuf>);

impl Global for Restored {}

fn drafts_file() -> PathBuf {
    wraithgrid_core::paths::current_user_data_dir().join("files-unsaved.json")
}

/// Keeps what is not saved for the next run. Called as the app quits, so it waits for the disk.
pub fn keep_unsaved(cx: &App) {
    let Some(views) = cx.try_global::<Views<Entity<FilesView>>>() else {
        return;
    };
    let mut now: HashMap<PathBuf, Vec<Draft>> = views
        .0
        .iter()
        .map(|(root, v)| (root.clone(), v.read(cx).unsaved(cx)))
        .collect();
    // A folder whose drafts were not taken up yet keeps them; one closed since has none.
    let taken = cx.try_global::<Restored>().map(|r| &r.0);
    now.retain(|root, d| !d.is_empty() || taken.is_some_and(|t| t.contains(root)));
    for root in taken.into_iter().flatten() {
        now.entry(root.clone()).or_default();
    }
    write_drafts(ticket(), now.into_iter().collect());
}

/// Each reading of the unsaved text gets the next number.
fn ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Writes the unsaved text, one at a time; a folder that a later reading was written for already
/// is left as it is.
fn write_drafts(ticket: u64, mut now: Vec<(PathBuf, Vec<Draft>)>) {
    static WRITTEN: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    now.retain(|(root, _)| written.get(root).is_none_or(|t| *t < ticket));
    written.extend(now.iter().map(|(root, _)| (root.clone(), ticket)));
    if let Err(e) = drafts::keep(&drafts_file(), now) {
        eprintln!("[wraithgrid] unsaved files: {e}");
    }
}

impl Doc {
    pub(super) fn text(&self) -> Option<&TextDoc> {
        match &self.state {
            Some(Ok(Shown {
                view: Kind::Text(t),
                ..
            })) => Some(t),
            _ => None,
        }
    }

    pub(super) fn text_mut(&mut self) -> Option<&mut TextDoc> {
        match &mut self.state {
            Some(Ok(Shown {
                view: Kind::Text(t),
                ..
            })) => Some(t),
            _ => None,
        }
    }

    pub(super) fn unsaved(&self, cx: &App) -> Option<Draft> {
        self.draft.clone().or_else(|| {
            let t = self.text().filter(|t| t.dirty)?;
            let text = t.editor.read(cx).text().to_string();
            Some(Draft::new(&self.path, text, &t.base))
        })
    }

    /// Text here that is not on disk.
    pub(super) fn dirty(&self) -> bool {
        self.draft.is_some() || self.text().is_some_and(|t| t.dirty)
    }
}

impl FilesView {
    fn by_path(&mut self, path: &Path) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|d| d.path == path)
    }

    fn unsaved(&self, cx: &App) -> Vec<Draft> {
        self.docs.iter().filter_map(|d| d.unsaved(cx)).collect()
    }

    /// The files of `old`, a view of the same folder in a window that was closed (to the tray)
    /// since: editors belong to their window, so they are made anew with their text.
    pub(super) fn take_over(
        &mut self,
        old: &Entity<FilesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = old.read(cx);
        (self.current, self.at_tree) = (old.current.clone(), old.at_tree);
        for o in &old.docs {
            let mut d = self.new_doc(o.path.clone(), Spot::default());
            d.draft = o.unsaved(cx);
            d.outside_ok = o.outside_ok.clone();
            self.docs.push(d);
        }
        let paths: Vec<_> = self.docs.iter().map(|d| d.path.clone()).collect();
        for path in paths {
            self.read(path, false, window, cx);
        }
    }

    /// Opens again what the last run left unsaved here.
    pub(super) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.key().to_path_buf();
        if cx.default_global::<Restored>().0.contains(&root) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let left = cx
                .background_spawn(async move { drafts::of(&drafts_file(), &root) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                cx.default_global::<Restored>()
                    .0
                    .insert(this.key().to_path_buf());
                for draft in left {
                    let path = draft.path.clone();
                    // Its tab was opened first: it goes on there.
                    if let Some(tab) = tab_of(&path, cx).filter(|_| this.solo.is_none()) {
                        tab.update(cx, |t, cx| {
                            if !t.unsaved_tab() {
                                t.start(Some(draft), None, window, cx);
                            }
                        });
                        continue;
                    }
                    match this.by_path(&path) {
                        // Opened and typed in meanwhile: what is being typed wins.
                        Some(d) if d.dirty() => continue,
                        Some(d) => d.draft = Some(draft),
                        None => {
                            let mut d = this.new_doc(path.clone(), Spot::default());
                            d.draft = Some(draft);
                            this.docs.push(d);
                        }
                    }
                    // Seen at once, also where no list of open files shows.
                    let first = this.current.get_or_insert_with(|| path.clone());
                    let focus = *first == path && !this.at_tree;
                    this.read(path, focus, window, cx);
                }
            });
        })
        .detach();
    }

    /// Keeps the unsaved text in the app's folder a moment from now, for a crash or a logout.
    pub(super) fn keep_soon(&mut self, cx: &mut Context<Self>) {
        if !cx.default_global::<Restored>().0.contains(self.key()) {
            return;
        }
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP).await;
            let read = |this: &mut Self, cx: &mut Context<Self>| {
                (this.key().to_path_buf(), this.unsaved(cx))
            };
            let Ok(now) = this.update(cx, read) else {
                return;
            };
            let ticket = ticket();
            cx.background_spawn(async move { write_drafts(ticket, vec![now]) })
                .await;
        }));
    }

    /// Typed in, or undone.
    pub(super) fn edited(&mut self, path: &Path, cx: &mut Context<Self>) {
        let autosave = self.autosave;
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        let (asked, gone) = (d.ask.is_some(), d.gone);
        let Some(t) = d.text_mut() else { return };
        t.dirty = t.editor.read(cx).text() != &t.saved;
        (t.page, t.picture) = (None, None);
        let (mark, dirty) = (t.mark.clone(), t.dirty);
        mark.clear(cx);
        d.auto = None;
        if !dirty && matches!(d.ask, Some(Ask::Changed { .. } | Ask::Close)) {
            // Back to what was read: the next look reloads it if the disk moved on.
            (d.ask, d.diff) = (None, None);
        }
        if autosave && dirty && !asked && !gone {
            let path = path.to_path_buf();
            d.auto = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(AUTOSAVE).await;
                let _ = this.update(cx, |this, cx| this.save(&path, false, cx));
            }));
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// The setting, as the window has it.
    pub fn set_autosave(&mut self, on: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.autosave, on) == on || !on {
            return;
        }
        let waiting: Vec<_> = self
            .docs
            .iter()
            .filter(|d| d.dirty() && d.ask.is_none() && !d.gone)
            .map(|d| d.path.clone())
            .collect();
        for path in waiting {
            self.save(&path, false, cx);
        }
    }

    pub(super) fn save_current(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.doc() else { return };
        let gone = d.gone;
        if gone || d.dirty() {
            let path = d.path.clone();
            self.save(&path, false, cx);
        }
    }

    /// Writes a file, or puts what must be asked first over it.
    fn save(&mut self, path: &Path, gone_ok: bool, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        // Still being read: there is nothing to save, and that reading must arrive.
        let Some(t) = d.text() else { return };
        let rope = t.editor.read(cx).text().clone();
        let (format, base) = (t.format.clone(), t.base.clone());
        if std::mem::replace(&mut d.saving, true) {
            // What was typed since goes with the next one.
            d.save_again = true;
            return;
        }
        d.auto = None;
        d.rev += 1;
        let outside_ok = d.outside_ok.clone();
        let path = path.to_path_buf();
        cx.spawn(async move |this, cx| {
            let (to, text) = (path.clone(), rope.clone());
            let done = cx
                .background_spawn(async move {
                    doc::save(&Save {
                        root: &root,
                        path: &to,
                        text: &text.to_string(),
                        format: &format,
                        base: &base,
                        outside_ok: outside_ok.as_deref(),
                        gone_ok,
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| this.saved(&path, rope, done, cx));
        })
        .detach();
    }

    fn saved(
        &mut self,
        path: &Path,
        text: Rope,
        done: Result<Saved, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        cx.notify();
        d.saving = false;
        d.rev += 1;
        let again = std::mem::take(&mut d.save_again);
        let closing = std::mem::take(&mut d.closing);
        let ask = match done {
            Ok(Saved::Done { stamp, base, len }) => {
                (d.gone, d.ask, d.diff) = (false, None, None);
                if let Some(Ok(s)) = &mut d.state {
                    (s.stamp, s.len) = (stamp, len);
                }
                if let Some(t) = d.text_mut() {
                    t.base = base;
                    t.dirty = t.editor.read(cx).text() != &text;
                    t.saved = text;
                }
                let dirty = d.dirty();
                self.keep_soon(cx);
                if closing && !dirty {
                    self.close(path, cx);
                } else if again && dirty {
                    self.save(path, false, cx);
                }
                // The tree's marks move with it.
                return self.refresh(cx);
            }
            Ok(Saved::Changed) => Ask::Changed { save: true },
            Ok(Saved::Gone) => {
                d.gone = true;
                Ask::Gone
            }
            Ok(Saved::Leaves(to)) => Ask::Leaves(to),
            Ok(Saved::NoRoomFor(c, e)) => Ask::NoRoom(c, e),
            Err(why) => Ask::Failed(why),
        };
        d.ask = Some(ask);
        d.closing = closing;
    }

    /// What the last look at an open file found on disk; `rev`: as the file was here then.
    pub(super) fn looked(&mut self, path: &Path, rev: u64, look: OnDisk, cx: &mut Context<Self>) {
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        // Saved or read again since: it says nothing about what is here now.
        if d.rev != rev || d.saving {
            return;
        }
        let then = doc::then(&look, d.dirty());
        let gone = then == Then::SayGone;
        if d.gone != gone {
            d.gone = gone;
            cx.notify();
        }
        match (then, &d.ask) {
            (Then::Reload, _) => return self.reload(path.to_path_buf(), false, cx),
            (Then::Ask, None) => {
                d.ask = Some(Ask::Changed { save: false });
                d.auto = None;
                cx.notify();
            }
            // Put back on disk as it was here: nothing to ask any more.
            (Then::Nothing, Some(Ask::Changed { .. })) => {
                (d.ask, d.diff) = (None, None);
                cx.notify();
            }
            _ => {}
        }
        if let (OnDisk::Touched(stamp), Some(Ok(s))) = (look, &mut d.state) {
            s.stamp = stamp;
        }
    }

    /// The disk's version becomes the one these changes are over: Save writes over that one,
    /// and asks again if there is a newer one by then.
    fn keep_mine(&mut self, path: &Path, then_save: bool, cx: &mut Context<Self>) {
        let seen = self.by_path(path).and_then(|d| d.seen.take());
        let go = move |this: &mut Self, path: &Path, disk: Disk, cx: &mut Context<Self>| {
            let Some(d) = this.by_path(path) else { return };
            let (stamp, bytes) = match disk {
                Ok(disk) => disk,
                Err(why) => {
                    d.ask = Some(Ask::Failed(why));
                    return;
                }
            };
            (d.ask, d.diff) = (None, None);
            d.rev += 1;
            if let Some(Ok(s)) = &mut d.state {
                s.stamp = stamp;
            }
            if let Some(t) = d.text_mut() {
                // Undone back to the old text is still not what the disk has.
                t.saved = Rope::from(text::decode(&bytes).map_or(String::new(), |(s, _)| s));
                t.dirty = true;
                t.base = Arc::new(bytes);
            }
            if then_save || this.autosave {
                this.save(path, false, cx);
            }
        };
        match seen {
            Some(seen) => go(self, path, Ok(seen), cx),
            None => self.with_disk(path, cx, go),
        }
    }

    fn compare(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(d) = self.by_path(path).filter(|d| d.diff.is_some()) {
            d.diff = None;
            return cx.notify();
        }
        self.with_disk(path, cx, |this, path, disk, cx| {
            let Some(d) = this.by_path(path) else { return };
            let label = d.label.clone();
            let seen;
            let Some(t) = d.text() else { return };
            let mine = t.editor.read(cx).text().to_string();
            let theirs = match disk {
                Ok((stamp, bytes)) => {
                    let text = text::decode(&bytes);
                    seen = Some((stamp, bytes));
                    text
                }
                Err(why) => {
                    d.ask = Some(Ask::Failed(why));
                    return;
                }
            };
            let Some((theirs, _)) = theirs else {
                d.ask = Some(Ask::Failed(doc::NotShown::Binary.why().into()));
                return;
            };
            let path = path.to_path_buf();
            cx.spawn(async move |this, cx| {
                let diff = cx
                    .background_spawn(async move { doc::compare(&theirs, &mine, &label) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let Some(d) = this.by_path(&path).filter(|d| d.ask.is_some()) else {
                        return;
                    };
                    match diff {
                        Some(f) => {
                            d.diff = Some(Rc::new(FileView::new(f, true)));
                            d.seen = seen;
                        }
                        // Both sides came to the same text.
                        None => this.reload(path.clone(), true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    /// Reads a file's bytes off the UI thread and goes on with them.
    fn with_disk(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
        go: impl FnOnce(&mut Self, &Path, Disk, &mut Context<Self>) + 'static,
    ) {
        let Some(Some(Ok(s))) = self.by_path(path).map(|d| &d.state) else {
            return;
        };
        let (real, path) = (s.real.clone(), path.to_path_buf());
        cx.spawn(async move |this, cx| {
            let disk = cx
                .background_spawn(async move { doc::read_now(&real) })
                .await;
            let _ = this.update(cx, |this, cx| {
                go(this, &path, disk, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Closes a file; one with unsaved text asks first.
    pub(super) fn ask_close(&mut self, path: &Path, cx: &mut Context<Self>) {
        match self.by_path(path) {
            Some(d) if d.dirty() => {
                if d.ask.is_none() {
                    d.ask = Some(Ask::Close);
                }
                self.current = Some(path.to_path_buf());
                self.at_tree = false;
                cx.notify();
            }
            _ => self.close(path, cx),
        }
    }

    fn answer(&mut self, path: &Path, answer: Answer, cx: &mut Context<Self>) {
        let Some(d) = self.by_path(path) else { return };
        cx.notify();
        if answer == Answer::Compare {
            return self.compare(path, cx);
        }
        let ask = d.ask.take();
        d.diff = None;
        if answer != Answer::KeepMine {
            d.seen = None;
        }
        match answer {
            Answer::Reload => self.reload(path.to_path_buf(), true, cx),
            Answer::KeepMine => {
                let save = ask == Some(Ask::Changed { save: true });
                self.keep_mine(path, save, cx);
            }
            Answer::SaveAgain => self.save(path, true, cx),
            Answer::SaveThere => {
                if let Some(Ask::Leaves(to)) = ask {
                    d.outside_ok = Some(to);
                }
                self.save(path, false, cx);
            }
            Answer::AsUtf8 => {
                if let Some(t) = d.text_mut() {
                    t.format.encoding = Encoding::Utf8;
                }
                self.save(path, false, cx);
            }
            Answer::SaveAndClose => {
                d.closing = true;
                self.save(path, false, cx);
            }
            Answer::CloseUnsaved => self.close(path, cx),
            Answer::Cancel => d.closing = false,
            Answer::Compare => {}
        }
    }

    /// The question over the current file, if one waits.
    pub(super) fn ask_strip(&self, p: &Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.doc()?;
        let ask = d.ask.as_ref()?;
        let text = ask.text();
        let failed = matches!(ask, Ask::Failed(_));
        let path = d.path.clone();
        let comparing = d.diff.is_some();
        let buttons = ask.answers().into_iter().map(|(answer, label, kind)| {
            let (answer, path) = (answer, path.clone());
            let label = match answer {
                Answer::Compare if comparing => t!("Back to the text"),
                _ => label,
            };
            ui::btn(format!("files-ask-{answer:?}"), label, kind, true, p)
                .h(z(26.))
                .on_click(cx.listener(move |this, _, _, cx| this.answer(&path, answer, cx)))
        });
        Some(
            div()
                .id("files-ask")
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex_none()
                .px(z(12.))
                .py(z(8.))
                .flex()
                .flex_col()
                .gap(z(8.))
                .border_b_1()
                .border_color(p.hair)
                .child(ui::hint(text, failed, p))
                .when(comparing, |d| {
                    d.child(ui::hint(t!("\u{2212} is on disk, + is yours."), false, p))
                })
                .child(div().flex().flex_wrap().gap(z(6.)).children(buttons))
                .into_any_element(),
        )
    }

    /// The two sides of a file changed here and on disk, as a diff.
    pub(super) fn compare_body(&self, f: Rc<FileView>) -> AnyElement {
        uniform_list("files-compare", f.file.lines.len(), move |range, _, cx| {
            let p = ui::pal(cx);
            range
                .map(|i| {
                    // Every row as high as a line; a hunk's header has room above it in Changes.
                    let head = f.file.lines[i].kind == DiffLineKind::Hunk;
                    div().h(z(18.)).overflow_hidden().child(
                        div()
                            .when(head, |d| d.mt(z(-4.)))
                            .child(crate::changes::rows::unified_line(&f, i, &p)),
                    )
                })
                .collect::<Vec<_>>()
        })
        .flex_1()
        .min_h(px(0.))
        .font_family(crate::fonts::mono())
        .text_size(z(12.))
        .into_any_element()
    }
}

/// The page of a Markdown file as its text is now, and that text.
pub(super) fn page_of(t: &mut TextDoc, cx: &mut App) -> (Entity<TextViewState>, SharedString) {
    if t.page.is_none() {
        let text: SharedString = t.editor.read(cx).text().to_string().into();
        let state = cx.new(|cx| TextViewState::markdown(&text, cx));
        t.page = Some((state, text));
    }
    t.page.clone().expect("made above")
}

#[cfg(test)]
mod tests {
    use super::{Answer, Ask};
    use core::prelude::v1::test;

    #[test]
    fn a_file_changed_on_both_sides_offers_reload_keep_mine_and_compare() {
        let of = |a: Ask| a.answers().into_iter().map(|(a, ..)| a).collect::<Vec<_>>();
        for save in [true, false] {
            assert_eq!(
                of(Ask::Changed { save }),
                [Answer::Reload, Answer::KeepMine, Answer::Compare]
            );
        }
        // Every other question can be left as it is.
        for ask in [
            Ask::Gone,
            Ask::Leaves("/x".into()),
            Ask::Failed("no".into()),
            Ask::Close,
        ] {
            assert_eq!(of(ask).last(), Some(&Answer::Cancel));
        }
    }
}
