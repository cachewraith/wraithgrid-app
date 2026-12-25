//! The Changes panel (`DiffPanel.tsx`, 2.16): the focused pane's repository in five tabs.
//! Changes shows what changed since the last commit file by file (unified or split, with line
//! numbers), each file can be left out of the commit or its changes thrown away (after a
//! confirm); it can also show, read-only, the chat's last turn, the whole branch, or a commit
//! picked in History. History draws the commit graph a page at a time and opens any commit's
//! files. Pull request reads GitHub through `gh` (`GitReview.tsx`); Tasks lists the issues of
//! GitHub, Linear and Jira (#276). The footer
//! commits, pulls, pushes and makes a pull request, each only on a click (push and a pull over
//! uncommitted changes after a confirm; the Git menu asks here too, #162); an agent can draft
//! the message and the pull request's text (draft.rs, #275).
//!
//! Git runs off the UI thread through the `wraithgrid-git` crate (the Tauri backend's calls);
//! the status and diff are polled every 5 s while the panel is open. Long diffs and histories
//! are GPUI `list`s, so only the rows on screen are laid out.

mod checks;
mod comments;
pub(crate) mod diff;
mod draft;
mod files_tab;
mod footer;
pub(crate) use footer::known_pr;
mod history;
mod merge;
mod review;
pub(crate) use review::gh;
pub(crate) mod rows;
pub(crate) mod tasks;
mod threads;
pub(crate) mod ui;

use crate::tokens::cpx;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::comments::{track, Comment, Track};
use wraithgrid_git::{
    branch_diff, git_diff, git_show, git_status, parse_patch, turn_diff, GitChange, GitCli,
    GitDiff, GitStatus, Unavailable,
};

use crate::shell::Shell;
use diff::{
    file_card, file_views, push_card, totals, FileView, ListKind, Plain, Row, RowKind, Src,
};
use ui::{z, Pal};

/// `DIFF_POLL_MS`: how often an open panel looks for new edits.
const POLL_MS: u64 = 5000;

/// What the Git menu asks the panel to do (#162): it never sends anything by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GitAsk {
    Commit,
    Pull,
    Push,
}

/// The pane the panel follows (the focused one), as the shell knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneInfo {
    pub id: String,
    pub title: String,
    /// The folder as the pane has it (`~/proj`), shown under the tabs.
    pub cwd: String,
    /// The same folder, resolved.
    pub dir: PathBuf,
    /// On an ssh machine: no include boxes or discard (`NO_REMOTE_FILES`).
    pub remote: bool,
    /// `running`, `idle` …: a turn starting or ending moves Last turn.
    pub status: String,
    /// Its project's Linear team and Jira projects (Tasks).
    pub scopes: Vec<wraithgrid_core::task_link::TaskScope>,
}

/// The panel's options from Settings (`usePref`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// `diffLayout`: split (old left, new right) or unified.
    pub split: bool,
    /// `diffCollapsed`: files start closed.
    pub collapsed: bool,
    /// `diffIgnoreWhitespace`.
    pub ignore_ws: bool,
    /// `confirmPush`.
    pub confirm_push: bool,
    /// `filesAutosave`: the Files tab saves as you type.
    pub autosave: bool,
    /// The poll, scaled by Settings → Background activity.
    pub poll_ms: u64,
}

impl Prefs {
    pub fn from(prefs: &serde_json::Map<String, serde_json::Value>) -> Prefs {
        use wraithgrid_core::prefs::{activity_interval_ms, flag, text};
        Prefs {
            split: text(prefs, "diffLayout") == "split",
            collapsed: flag(prefs, "diffCollapsed"),
            ignore_ws: flag(prefs, "diffIgnoreWhitespace"),
            autosave: flag(prefs, "filesAutosave"),
            confirm_push: prefs
                .get("confirmPush")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            poll_ms: activity_interval_ms(prefs, POLL_MS).max(1000),
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs::from(&serde_json::Map::new())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Changes,
    /// The folder's files (`files_tab.rs`, #277).
    Files,
    History,
    Pr,
    Tasks,
}

/// The tool panel's tabs (`shell/tool_panel.rs` draws them): what each says, in whole for a
/// tooltip, and its icon where there is no room for words.
pub const TABS: [(Tab, &str, &str, &str); 5] = [
    (Tab::Files, mark!("Files"), mark!("Files"), "Folder"),
    (Tab::Changes, mark!("Changes"), mark!("Changes"), "Diff"),
    (Tab::History, mark!("History"), mark!("History"), "Commit"),
    (Tab::Pr, "PR", mark!("Pull request"), "PullRequest"),
    (Tab::Tasks, mark!("Tasks"), mark!("Tasks"), "Tasks"),
];

/// What the Changes tab shows: today's uncommitted files, or one of the read-only sources.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Uncommitted,
    Turn,
    Branch,
    Commit,
}

const SOURCES: [(Source, &str, &str); 4] = [
    (
        Source::Uncommitted,
        mark!("Not committed"),
        mark!("Since the last commit"),
    ),
    (
        Source::Turn,
        mark!("Last turn"),
        mark!("What the chat\u{2019}s last turn changed"),
    ),
    (
        Source::Branch,
        mark!("Branch"),
        mark!("Since it left the default branch"),
    ),
    (
        Source::Commit,
        mark!("One commit"),
        mark!("Picked in History"),
    ),
];

/// A commit History picked for the Changes tab.
#[derive(Clone, Debug, PartialEq)]
struct Picked {
    sha: String,
    subject: String,
}

/// An answer stamped with what it was asked for: another key means a newer one is loading.
struct Load<T> {
    key: String,
    value: Option<T>,
}

/// A read-only source's patch, parsed.
struct SourceData {
    /// What it compares (`.dp-what`).
    what: String,
    files: Vec<FileView>,
    truncated: bool,
}

/// The discard confirm under a file: its change, and a refusal to read.
struct Discard {
    change: GitChange,
    busy: bool,
    error: Option<String>,
}

/// The centred notes a row can show (`RowKind::Note`).
const NOTE_TRUNCATED: u8 = 0;
const NOTE_SRC_TRUNCATED: u8 = 1;
const NOTE_NO_TURN: u8 = 2;
const NOTE_NO_BRANCH: u8 = 3;
const NOTE_NO_COMMIT: u8 = 4;

/// The status and diff of a folder, read off the UI thread.
struct Snap {
    cwd: PathBuf,
    status: GitStatus,
    diff: Option<Result<GitDiff, String>>,
    files: Vec<FileView>,
    /// Where the comments' lines are, read with the diff they show in.
    tracks: HashMap<String, Track>,
}

fn snapshot(cwd: &Path, ignore_ws: bool, collapsed: bool, comments: &[Comment]) -> Snap {
    let git = GitCli::default();
    let status = git_status(&git, cwd);
    let diff = status.repo.then(|| git_diff(&git, cwd, ignore_ws));
    let files = match &diff {
        Some(Ok(d)) => file_views(parse_patch(&d.patch), ListKind::Uncommitted, collapsed),
        _ => vec![],
    };
    Snap {
        tracks: track(&git, cwd, comments),
        cwd: cwd.to_path_buf(),
        status,
        diff,
        files,
    }
}

/// A discard deletes the file when the last commit does not have it.
fn is_new(c: &GitChange) -> bool {
    c.status == "?" || c.status == "A"
}

/// Folders (a nested repository, a submodule) and conflicts are not one click's work.
fn can_discard(c: &GitChange) -> bool {
    c.stamp != "dir" && c.status != "U"
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub struct ChangesPanel {
    cwd: PathBuf,
    /// In a tab of its own (#291): the diff only. The commit box stays in the tool panel.
    own_tab: bool,
    /// On screen: a tab behind another one doesn't ask git.
    seen: bool,
    /// The file to scroll to once the diff is read.
    go_to: Option<String>,
    pane: Option<PaneInfo>,
    /// The shell hands the focused pane over (`follow`); until then the panel is on `cwd`.
    followed: bool,
    shell: Option<WeakEntity<Shell>>,
    prefs: Prefs,
    tab: Tab,
    /// Bumped by Refresh: every tab asks again.
    nonce: u64,
    /// A refresh of the working tree's diff is on its way.
    refreshing: bool,

    loaded: bool,
    status: GitStatus,
    diff: Option<Result<GitDiff, String>>,
    work: Vec<FileView>,
    not_shown: Vec<GitChange>,
    untracked: Vec<GitChange>,
    /// Files left out of the next commit.
    left_out: HashSet<String>,
    discard: Option<Discard>,

    source: Source,
    /// A chat's View diff asked for its Last turn (pane id): taken once the panel follows it.
    turn_ask: Option<String>,
    picked: Option<Picked>,
    src: Option<Load<Result<SourceData, String>>>,

    rows: Vec<Row>,
    list: ListState,
    /// A unified body's scrollbar thumb being dragged.
    hdrag: Option<rows::HDrag>,
    /// `gen` moves with every change the rows draw from; `built` is the one they were built at.
    gen: u64,
    built: u64,

    hist: history::History,
    review: review::Review,
    tasks: tasks::Tasks,
    foot: footer::Footer,
    comments: comments::Comments,
    markdown: HashMap<String, Entity<TextViewState>>,
    files: files_tab::Files,
    _poll: Task<()>,
    _subs: Vec<Subscription>,
}

impl ChangesPanel {
    /// The diff in a tab of its own.
    pub fn new_tab(cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(cwd, window, cx);
        this.own_tab = true;
        this
    }

    pub fn set_seen(&mut self, seen: bool, cx: &mut Context<Self>) {
        if seen && !std::mem::replace(&mut self.seen, seen) {
            self.refresh(cx);
        }
        self.seen = seen;
    }

    /// Opens a file's diff and scrolls to it.
    pub fn go_to_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.go_to = Some(path);
        self.touch();
        cx.notify();
    }

    pub fn take_keys(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.take_keys(window, cx);
    }

    /// The pane followed now.
    pub fn followed_id(&self) -> Option<&str> {
        self.pane.as_ref().map(|p| p.id.as_str())
    }

    pub fn new(cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (foot, foot_subs) = footer::Footer::new(window, cx);
        let (tasks, tasks_subs) = tasks::Tasks::new(window, cx);
        let poll = cx.spawn(async move |this, cx| loop {
            let Ok((seen, cwd, prefs, comments)) = this.update(cx, |this, _| {
                let comments = this.comments.to_track();
                (this.seen, this.cwd.clone(), this.prefs, comments)
            }) else {
                break;
            };
            let rest = Duration::from_millis(prefs.poll_ms);
            if !seen {
                cx.background_executor().timer(rest).await;
                continue;
            }
            let snap = cx
                .background_spawn(async move {
                    snapshot(&cwd, prefs.ignore_ws, prefs.collapsed, &comments)
                })
                .await;
            if this.update(cx, |this, cx| this.apply(snap, cx)).is_err() {
                break;
            }
            cx.background_executor().timer(rest).await;
        });
        let comments = comments::Comments::new(&cwd, cx);
        ChangesPanel {
            cwd,
            own_tab: false,
            seen: true,
            go_to: None,
            pane: None,
            followed: false,
            shell: None,
            prefs: Prefs::default(),
            tab: Tab::Changes,
            nonce: 0,
            refreshing: false,
            loaded: false,
            status: GitStatus::default(),
            diff: None,
            work: vec![],
            not_shown: vec![],
            untracked: vec![],
            left_out: HashSet::new(),
            discard: None,
            source: Source::Uncommitted,
            turn_ask: None,
            picked: None,
            src: None,
            rows: vec![],
            list: ListState::new(0, ListAlignment::Top, cpx(600.)),
            hdrag: None,
            gen: 1,
            built: 0,
            hist: history::History::new(),
            review: review::Review::new(),
            tasks,
            foot,
            comments,
            markdown: HashMap::new(),
            files: None,
            _poll: poll,
            _subs: foot_subs.into_iter().chain(tasks_subs).collect(),
        }
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The shell's focused pane and the panel's options, every frame; only a change does work.
    pub fn follow(
        &mut self,
        pane: Option<PaneInfo>,
        prefs: Prefs,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) {
        self.shell = Some(shell);
        let mut changed = false;
        if prefs != self.prefs {
            let refetch = prefs.ignore_ws != self.prefs.ignore_ws;
            self.prefs = prefs;
            if refetch {
                self.refresh(cx);
            }
            changed = true;
        }
        if !self.followed || pane != self.pane {
            let moved = match (&self.pane, &pane) {
                (Some(a), Some(b)) => a.id != b.id || a.dir != b.dir,
                (None, Some(b)) => self.followed || b.dir != self.cwd,
                (_, None) => self.followed && self.pane.is_some(),
            };
            self.followed = true;
            if let Some(p) = &pane {
                self.cwd = p.dir.clone();
            }
            if moved {
                self.reset(cx);
            }
            self.pane = pane;
            if moved {
                self.refresh(cx);
            } else {
                self.ensure_loads(cx);
            }
            changed = true;
        }
        // A View diff ask is for the pane followed now; a later pane drops it.
        changed |= self.take_turn_ask(cx);
        self.turn_ask = None;
        if changed {
            self.touch();
            cx.notify();
        }
    }

    /// Another pane: nothing of the last one's stays (its files are committed by path, #140).
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.loaded = false;
        self.status = GitStatus::default();
        self.diff = None;
        self.work.clear();
        self.not_shown.clear();
        self.untracked.clear();
        self.left_out.clear();
        self.discard = None;
        // The source is for one pane only (the first one keeps what it started with).
        if self.pane.is_some() {
            self.source = Source::Uncommitted;
        }
        self.picked = None;
        self.src = None;
        self.hist = history::History::new();
        self.review.reset();
        self.tasks.reset();
        self.foot.reset(cx);
        self.comments.open(&self.cwd, cx);
    }

    fn touch(&mut self) {
        self.gen += 1;
    }

    fn repo(&self) -> bool {
        self.loaded && self.status.repo
    }

    /// Reads the status and diff now (Refresh, another pane, a commit), not at the next poll.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refreshing = true;
        let (cwd, prefs) = (self.cwd.clone(), self.prefs);
        let comments = self.comments.to_track();
        cx.spawn(async move |this, cx| {
            let snap = cx
                .background_spawn(async move {
                    snapshot(&cwd, prefs.ignore_ws, prefs.collapsed, &comments)
                })
                .await;
            let _ = this.update(cx, |this, cx| this.apply(snap, cx));
        })
        .detach();
    }

    fn apply(&mut self, snap: Snap, cx: &mut Context<Self>) {
        if snap.cwd != self.cwd {
            return;
        }
        self.poll_files(cx);
        let mut changed = !self.loaded || self.refreshing;
        self.loaded = true;
        self.refreshing = false;
        changed |= self.comments.reread();
        changed |= self.comments.take_tracks(snap.tracks);
        if snap.status != self.status {
            self.status = snap.status;
            changed = true;
        }
        // More edits to a file already changed leave git's status as it was (#139): the diff
        // replaces the shown one only if it differs, keeping which files are open.
        if snap.diff != self.diff {
            let open: HashMap<&str, bool> = self
                .work
                .iter()
                .map(|f| (f.file.path.as_str(), f.open))
                .collect();
            let mut files = snap.files;
            for f in &mut files {
                if let Some(o) = open.get(f.file.path.as_str()) {
                    f.open = *o;
                }
            }
            drop(open);
            self.work = files;
            self.diff = snap.diff;
            let changes = self.changes();
            let shown: HashSet<&str> = self.work.iter().map(|f| f.file.path.as_str()).collect();
            let not_shown = changes
                .iter()
                .filter(|c| c.status != "?" && !shown.contains(c.path.as_str()))
                .cloned()
                .collect();
            let untracked = changes
                .iter()
                .filter(|c| c.status == "?")
                .cloned()
                .collect();
            self.not_shown = not_shown;
            self.untracked = untracked;
            changed = true;
        }
        if changed {
            self.ensure_loads(cx);
            self.touch();
            cx.notify();
        }
    }

    /// The working tree's changed files (empty until read, or on an error).
    fn changes(&self) -> &[GitChange] {
        match &self.diff {
            Some(Ok(d)) => &d.changes,
            _ => &[],
        }
    }

    fn change(&self, path: &str) -> Option<&GitChange> {
        self.changes().iter().find(|c| c.path == path)
    }

    /// The files the next commit takes; None: everything. No list while something is left
    /// out: nothing to commit, rather than everything.
    fn commit_list(&self) -> Option<Vec<String>> {
        let changes = self.changes();
        let picked: Vec<String> = changes
            .iter()
            .filter(|c| !self.left_out.contains(&c.path))
            .map(|c| c.path.clone())
            .collect();
        if self.left_out.is_empty() || (!changes.is_empty() && picked.len() == changes.len()) {
            None
        } else {
            Some(picked)
        }
    }

    /// Starts what the shown tab needs that isn't loaded or loading for the current stamp.
    fn ensure_loads(&mut self, cx: &mut Context<Self>) {
        // Linear and Jira need no repository.
        if !self.repo() && self.tab != Tab::Tasks {
            return;
        }
        match self.tab {
            Tab::Changes => self.ensure_source(cx),
            Tab::Files => {}
            Tab::History => self.ensure_history(cx),
            Tab::Pr | Tab::Tasks => self.ensure_review(cx),
        }
    }

    /// Last turn / Branch / a commit: asked again when the folder's changes or the chat's state
    /// move (or on Refresh).
    fn ensure_source(&mut self, cx: &mut Context<Self>) {
        let s = &self.status;
        let base = format!(
            "{}:{}:{}:{:?}:{}",
            self.cwd.display(),
            self.nonce,
            s.changed,
            s.branch,
            s.ahead
        );
        let (cwd, plain) = (self.cwd.clone(), self.prefs.ignore_ws);
        let collapsed = self.prefs.collapsed;
        let key;
        let job: Box<dyn FnOnce() -> Result<SourceData, String> + Send> = match self.source {
            Source::Uncommitted => return,
            Source::Commit => {
                let Some(p) = self.picked.clone() else {
                    return;
                };
                key = format!("{base}:commit:{}", p.sha);
                Box::new(move || {
                    let s = git_show(&GitCli::default(), &cwd, &p.sha)?;
                    let files = parse_patch(&s.patch);
                    Ok(SourceData {
                        what: format!("{} \u{b7} {}", p.sha.get(..7).unwrap_or(&p.sha), p.subject),
                        files: file_views(files, ListKind::Source, collapsed),
                        truncated: s.truncated,
                    })
                })
            }
            Source::Branch => {
                key = format!("{base}:branch");
                Box::new(move || {
                    let d = branch_diff(&GitCli::default(), &cwd, plain)?;
                    Ok(SourceData {
                        what: t!("Since {base}, committed and uncommitted", base = d.base),
                        files: file_views(parse_patch(&d.patch), ListKind::Source, collapsed),
                        truncated: d.truncated,
                    })
                })
            }
            Source::Turn => {
                let (pane, state) = self
                    .pane
                    .as_ref()
                    .map(|p| (p.id.clone(), p.status.clone()))
                    .unwrap_or_default();
                key = format!("{base}:turn:{pane}:{state}");
                Box::new(move || {
                    let d =
                        turn_diff(&GitCli::default(), &cwd, &pane, plain).map_err(|e| match e {
                            Unavailable::NotGit => {
                                t!("This folder isn\u{2019}t a git repository.").to_string()
                            }
                            Unavailable::Missing => t!(
                                "No turn of this chat has a checkpoint yet: send a message first."
                            )
                            .to_string(),
                            Unavailable::Failed(e) => e,
                        })?;
                    let at =
                        d.at.and_then(|s| {
                            use chrono::TimeZone;
                            chrono::Local.timestamp_opt(s, 0).single()
                        })
                        .map(|t| t.format("%H:%M:%S").to_string());
                    Ok(SourceData {
                        what: t!(
                            "Turn of {at}{live}",
                            at = at.unwrap_or_else(|| t!("this chat").into()),
                            live = if d.live {
                                format!(" {}", t!("\u{b7} still running, against the files now"))
                            } else {
                                String::new()
                            }
                        ),
                        files: file_views(parse_patch(&d.patch), ListKind::Source, collapsed),
                        truncated: d.truncated,
                    })
                })
            }
        };
        if self.src.as_ref().is_some_and(|l| l.key == key) {
            return;
        }
        self.src = Some(Load {
            key: key.clone(),
            value: None,
        });
        self.touch();
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { job() }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(l) = this.src.as_mut().filter(|l| l.key == key) {
                    l.value = Some(r);
                    this.touch();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The commit box belongs to Changes; the Pull request tab has it while there is none yet.
    fn wants_footer(&self) -> bool {
        match self.tab {
            Tab::Changes => !self.own_tab,
            Tab::Pr => self.review.none_yet(),
            _ => false,
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// How many files changed since the last commit.
    pub fn changed(&self) -> usize {
        self.changes().len()
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.ensure_loads(cx);
        self.touch();
        cx.notify();
    }

    fn set_source(&mut self, source: Source, cx: &mut Context<Self>) {
        self.source = source;
        self.list.scroll_to(ListOffset::default());
        self.ensure_loads(cx);
        self.touch();
        cx.notify();
    }

    /// A chat's View diff (`diffSourceAsk`): the Changes tab on that chat's Last turn, now if
    /// the panel follows it, else at the next `follow` (the shell has just focused the pane;
    /// following another pane resets the source).
    pub fn show_turn(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        self.turn_ask = Some(pane_id.to_string());
        self.take_turn_ask(cx);
    }

    fn take_turn_ask(&mut self, cx: &mut Context<Self>) -> bool {
        let ours = self.followed
            && self
                .pane
                .as_ref()
                .is_some_and(|p| self.turn_ask.as_deref() == Some(p.id.as_str()));
        if !ours {
            return false;
        }
        self.turn_ask = None;
        self.tab = Tab::Changes;
        self.set_source(Source::Turn, cx);
        true
    }

    /// History's View changes: the commit's diff in the Changes tab.
    fn view_commit(&mut self, sha: String, subject: String, cx: &mut Context<Self>) {
        self.picked = Some(Picked { sha, subject });
        self.tab = Tab::Changes;
        self.set_source(Source::Commit, cx);
    }

    /// Refresh: every tab asks again.
    fn bump(&mut self, cx: &mut Context<Self>) {
        self.nonce += 1;
        self.refresh(cx);
        self.touch();
        cx.notify();
    }

    pub fn show_history(&mut self, cx: &mut Context<Self>) {
        self.set_tab(Tab::History, cx);
    }

    pub fn show_tasks(&mut self, cx: &mut Context<Self>) {
        self.set_tab(Tab::Tasks, cx);
    }

    /// Commit focuses the message; pull and push wait for their confirm (`gitAsk`).
    pub fn ask(&mut self, what: GitAsk, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tab(Tab::Changes, cx);
        self.foot.ask(what, window, cx);
        cx.notify();
    }

    fn set_layout(&mut self, split: bool, cx: &mut Context<Self>) {
        if self.prefs.split == split {
            return;
        }
        self.prefs.split = split;
        self.touch();
        cx.notify();
        let value = if split { "split" } else { "unified" };
        self.with_shell(cx, move |s, cx| {
            s.set_changes_pref("diffLayout", value.into(), cx)
        });
    }

    /// Runs `f` on the shell after this update (it owns the config, the branch picker …).
    fn with_shell(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
    ) {
        if let Some(shell) = self.shell.as_ref().and_then(WeakEntity::upgrade) {
            cx.defer(move |cx| shell.update(cx, f));
        }
    }

    fn with_shell_window(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        if let Some(shell) = self.shell.as_ref().and_then(WeakEntity::upgrade) {
            window.defer(cx, move |window, cx| {
                shell.update(cx, |s, cx| f(s, window, cx))
            });
        }
    }

    fn toggle_file(&mut self, src: Src, i: usize, cx: &mut Context<Self>) {
        let f = match src {
            Src::Work => self.work.get_mut(i),
            Src::Source => match self.src.as_mut().and_then(|l| l.value.as_mut()) {
                Some(Ok(d)) => d.files.get_mut(i),
                _ => None,
            },
            Src::Commit => self.hist.file_mut(i),
        };
        if let Some(f) = f {
            f.open = !f.open;
            self.touch();
            cx.notify();
        }
    }

    fn files_of(&self, src: Src) -> &[FileView] {
        match src {
            Src::Work => &self.work,
            Src::Source => match self.src.as_ref().and_then(|l| l.value.as_ref()) {
                Some(Ok(d)) => &d.files,
                _ => &[],
            },
            Src::Commit => self.hist.files(),
        }
    }

    fn include(&mut self, path: String, on: bool, cx: &mut Context<Self>) {
        if on {
            self.left_out.remove(&path);
        } else {
            self.left_out.insert(path);
        }
        cx.notify();
    }

    fn ask_discard(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.change(path).cloned() {
            self.discard = Some(Discard {
                change: c,
                busy: false,
                error: None,
            });
            self.touch();
            cx.notify();
        }
    }

    fn close_discard(&mut self, cx: &mut Context<Self>) {
        self.discard = None;
        self.touch();
        cx.notify();
    }

    fn run_discard(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.discard.as_mut().filter(|d| !d.busy) else {
            return;
        };
        d.busy = true;
        let (cwd, path, stamp) = (
            self.cwd.clone(),
            d.change.path.clone(),
            d.change.stamp.clone(),
        );
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    wraithgrid_git::discard_file(&GitCli::default(), &cwd, &path, &stamp)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(_) => {
                        this.discard = None;
                        this.nonce += 1;
                        this.refresh(cx);
                    }
                    Err(e) => {
                        if let Some(d) = this.discard.as_mut() {
                            d.busy = false;
                            d.error = Some(e);
                        }
                    }
                }
                this.touch();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The Changes tab's rows, from what it shows now.
    fn build_rows(&self) -> Vec<Row> {
        let split = self.prefs.split;
        let mut rows = vec![];
        let asking = self.discard.as_ref().map(|d| d.change.path.as_str());
        match self.source {
            Source::Uncommitted => {
                for (i, f) in self.work.iter().enumerate() {
                    file_card(
                        &mut rows,
                        Src::Work,
                        i,
                        f,
                        split,
                        asking == Some(&f.file.path),
                    );
                }
                for (kind, list) in [
                    (Plain::NotShown, &self.not_shown),
                    (Plain::Untracked, &self.untracked),
                ] {
                    if list.is_empty() {
                        continue;
                    }
                    let mut card = vec![RowKind::PlainHead(kind)];
                    for (i, c) in list.iter().enumerate() {
                        card.push(RowKind::PlainItem(kind, i));
                        if asking == Some(&c.path) {
                            card.push(RowKind::PlainAsk(kind, i));
                        }
                    }
                    card.push(RowKind::PlainEnd(kind));
                    push_card(&mut rows, card);
                }
                if matches!(&self.diff, Some(Ok(d)) if d.truncated) {
                    rows.push(Row::plain(RowKind::Note(NOTE_TRUNCATED)));
                }
            }
            kind => {
                let Some(Ok(d)) = self.src.as_ref().and_then(|l| l.value.as_ref()) else {
                    return vec![];
                };
                rows.push(Row::plain(RowKind::What));
                if d.files.is_empty() {
                    rows.push(Row::plain(RowKind::Note(match kind {
                        Source::Turn => NOTE_NO_TURN,
                        Source::Branch => NOTE_NO_BRANCH,
                        _ => NOTE_NO_COMMIT,
                    })));
                }
                for (i, f) in d.files.iter().enumerate() {
                    file_card(&mut rows, Src::Source, i, f, split, false);
                }
                if kind == Source::Branch && !d.files.is_empty() {
                    rows.push(Row::plain(RowKind::FootNote));
                }
                if d.truncated {
                    rows.push(Row::plain(RowKind::Note(NOTE_SRC_TRUNCATED)));
                }
            }
        }
        rows.push(Row::plain(RowKind::Pad(2)));
        rows
    }

    /// The row of the file asked for, its lines open; None until the diff is read.
    fn take_go_to(&mut self) -> Option<RowKind> {
        let path = self.go_to.as_ref().filter(|_| self.diff.is_some())?;
        let kind = if let Some(i) = self.work.iter().position(|f| f.file.path == *path) {
            self.work[i].open = true;
            Some(RowKind::Head(Src::Work, i))
        } else {
            [
                (Plain::NotShown, &self.not_shown),
                (Plain::Untracked, &self.untracked),
            ]
            .into_iter()
            .find_map(|(kind, list)| {
                let i = list.iter().position(|c| c.path == *path)?;
                Some(RowKind::PlainItem(kind, i))
            })
        };
        self.go_to = None;
        self.source = Source::Uncommitted;
        kind
    }

    fn rebuild(&mut self) {
        if self.built == self.gen {
            return;
        }
        self.built = self.gen;
        let go_to = self.take_go_to();
        let rows = self.build_rows();
        let rows = self.weave_comments(rows);
        if let Some((at, removed, added)) = diff::splice_of(&self.rows, &rows) {
            self.list.splice(at..at + removed, added);
        }
        // Content changes under the same rows (a new patch) are measured again.
        let n = rows.len();
        self.rows = rows;
        self.list.remeasure_items(0..n);
        if let Some(ix) = self.comments.take_reveal(&self.rows) {
            self.list.scroll_to_reveal_item(ix);
        }
        if let Some(ix) = go_to.and_then(|k| self.rows.iter().position(|r| r.kind == k)) {
            self.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        }
        self.hist.rebuild(self.prefs.split);
    }

    fn note_text(&self, n: u8) -> &'static str {
        match n {
            NOTE_TRUNCATED | NOTE_SRC_TRUNCATED => {
                t!("The diff is too large; only the first part is shown.")
            }
            NOTE_NO_TURN => t!("This turn changed no files."),
            NOTE_NO_BRANCH => t!("No changes on this branch."),
            _ => t!("No file changes in this commit."),
        }
    }
}

impl Render for ChangesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rebuild();
        let p = ui::pal(cx);
        let repo = self.pane.is_some() || !self.followed;
        let shows_repo = repo && (!self.loaded || self.status.repo);
        let bar = shows_repo.then(|| self.bar(&p, cx)).flatten();
        let body = if let Some(files) = self.files_body(&p, window, cx) {
            files
        } else if repo && self.tab == Tab::Tasks {
            self.tasks_body(&p, cx)
        } else if !shows_repo || self.tab == Tab::Changes {
            self.changes_body(&p, cx)
        } else {
            match self.tab {
                Tab::History => self.history_body(&p, window, cx),
                _ => self.pr_body(&p, window, cx),
            }
        };
        let comments = shows_repo.then(|| self.comments_bar(&p, cx)).flatten();
        let footer = (self.pane.is_some() && self.repo() && self.wants_footer())
            .then(|| self.footer(&p, window, cx));
        div()
            .id("changes")
            .role(Role::Complementary)
            .aria_label(t!("Changes"))
            .size_full()
            .flex()
            .flex_col()
            .text_color(p.tx)
            .text_size(z(13.))
            // A held diff scrollbar follows the pointer anywhere over the panel.
            .when(self.hdrag.is_some(), |d| {
                d.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                    let pressed = e.pressed_button == Some(MouseButton::Left);
                    this.hbar_drag(f32::from(e.position.x), pressed, window, cx)
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.hdrag = None;
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.hdrag = None;
                        cx.notify();
                    }),
                )
            })
            // The lines chosen for a comment: the box opens wherever the pointer lets go.
            .when(self.comments.dragging, |d| {
                d.on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.choose_done(window, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.choose_done(window, cx)),
                )
            })
            .children(bar)
            .child(crate::motion::animate(
                div()
                    .id("changes-body")
                    .role(Role::TabPanel)
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .child(body),
                SharedString::from(format!("changes-body-{:?}", self.tab)),
                120,
                crate::motion::ui_ease(),
                |d, t| d.opacity(t),
            ))
            .children(comments)
            .children(footer)
    }
}

impl ChangesPanel {
    /// The line over a tab: what it shows, the counts, how the diff is drawn, Refresh. Files
    /// and Tasks have their own.
    fn bar(&mut self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let changes = self.tab == Tab::Changes;
        let left = match self.tab {
            Tab::Files | Tab::Tasks => return None,
            Tab::Changes => {
                let label = (SOURCES.iter().find(|(s, ..)| *s == self.source))
                    .map_or("", |(_, label, _)| tr(label));
                ui::chip("dp-source", label, t!("Show the changes of"), p, {
                    let this = cx.entity().downgrade();
                    move |at, keys, _, cx| {
                        let _ = this.update(cx, |this, cx| this.offer_sources(at, keys, cx));
                    }
                })
            }
            _ => div()
                .min_w(px(0.))
                .truncate()
                .pl(z(4.))
                .text_color(p.mu)
                .children(self.status.branch.clone())
                .into_any_element(),
        };
        let counts =
            (changes && !self.work.is_empty() && self.source == Source::Uncommitted).then(|| {
                let (a, r) = totals(&self.work);
                ui::counts(a, r, p).mr(z(4.))
            });
        let split = self.prefs.split;
        let layout = changes.then(|| {
            let tip = if split {
                t!("Show the diff in one column")
            } else {
                t!("Show old and new side by side")
            };
            ui::icon_btn("dp-layout", "Preset2", tip, true, p)
                .aria_toggled(if split { Toggled::True } else { Toggled::False })
                .when(split, |d| d.bg(p.fill2))
                .on_click(cx.listener(move |this, _, _, cx| this.set_layout(!split, cx)))
        });
        let away = self.pane.as_ref().is_some_and(|p| p.remote);
        let tab = (changes && !self.own_tab && !away).then(|| {
            ui::icon_btn("dp-tab", "External", t!("Open in a tab"), true, p)
                .on_click(cx.listener(|this, _, window, cx| this.open_tab(None, window, cx)))
        });
        let can_refresh = self.pane.is_some()
            && !(self.refreshing && changes && self.source == Source::Uncommitted);
        Some(
            ui::bar()
                .child(left)
                .child(div().flex_1())
                .children(counts)
                .children(layout)
                .children(tab)
                .child(
                    ui::icon_btn("dp-refresh", "Restart", t!("Refresh"), can_refresh, p)
                        .when(can_refresh, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.bump(cx)))
                        }),
                ),
        )
    }

    /// The diff in a tab beside the chats, at this file.
    fn open_tab(&self, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.folder();
        self.with_shell_window(window, cx, move |s, window, cx| {
            s.open_diff_tab(cwd, path, window, cx)
        });
    }

    /// The folder as the pane followed has it.
    fn folder(&self) -> String {
        let own = self.pane.as_ref().map(|p| p.cwd.clone());
        own.unwrap_or_else(|| self.cwd.display().to_string())
    }

    /// Not committed / Last turn / Branch / One commit.
    fn offer_sources(&mut self, at: Point<Pixels>, keys: bool, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let choice = crate::shell::Choice {
            label: t!("Show the changes of"),
            items: SOURCES
                .iter()
                .map(|(s, label, title)| {
                    (
                        tr(label).to_string(),
                        Some(tr(title).to_string()),
                        *s == self.source,
                    )
                })
                .collect(),
            run: Box::new(move |i, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_source(SOURCES[i].0, cx));
            }),
        };
        self.offer(choice, at, keys, cx);
    }

    fn offer(
        &self,
        choice: crate::shell::Choice,
        at: Point<Pixels>,
        keys: bool,
        cx: &mut Context<Self>,
    ) {
        self.with_shell(cx, move |s, cx| s.offer(choice, at, keys, cx));
    }

    /// The Changes tab (and the notes shown in every tab when there is no repository).
    fn changes_body(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            div()
                .flex_1()
                .p(z(10.))
                .child(ui::empty(text, p))
                .into_any_element()
        };
        let Some(pane) = self.pane.clone().or_else(|| {
            (!self.followed).then(|| PaneInfo {
                id: String::new(),
                title: self
                    .cwd
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                cwd: self.cwd.display().to_string(),
                dir: self.cwd.clone(),
                remote: false,
                status: String::new(),
                scopes: vec![],
            })
        }) else {
            return note(t!("Focus a pane to see its changes.").into());
        };
        if self.loaded && !self.status.repo {
            return note(t!(
                "{title} is not in a git repository.",
                title = pane.title
            ));
        }
        if self.source == Source::Uncommitted {
            match &self.diff {
                None => return note(t!("Loading\u{2026}").into()),
                Some(Err(e)) => return note(e.clone()),
                Some(Ok(d))
                    if self.work.is_empty() && d.changes.is_empty() && !self.comments.any() =>
                {
                    return note(t!("No changes since the last commit.").into())
                }
                _ => {}
            }
        } else {
            if self.source == Source::Commit && self.picked.is_none() {
                return note(t!("Open a commit in History and choose View changes.").into());
            }
            match self.src.as_ref().and_then(|l| l.value.as_ref()) {
                None => return note(t!("Loading\u{2026}").into()),
                Some(Err(e)) => return note(e.clone()),
                Some(Ok(_)) => {}
            }
        }
        let view = cx.entity().downgrade();
        let list = list(self.list.clone(), move |ix, window, cx| {
            view.update(cx, |this, cx| this.body_row(ix, window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        .flex_1()
        .min_h(px(0.))
        .into_any_element();
        self.comment_keys(list, p, cx).into_any_element()
    }
}
