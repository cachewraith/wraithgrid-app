//! The panel's footer (`GitActions` in DiffPanel.tsx): the commit message, then Commit /
//! Pull / Push / Pull request, each only on a click. Push (with Settings → Confirm push) and a
//! pull over uncommitted changes ask first; Pull request opens a small form when `gh` can make
//! it, else the compare page in the browser (after a confirm, saying why).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use wraithgrid_i18n::{t, tn};

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::{Select, SelectItem, SelectState};
use gpui_kit::component::{IndexPath, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_git::draft::{DraftKind, DraftText};
use wraithgrid_git::{
    commit_all, commit_files, create_pull_request, pr_draft, pull_branch, pull_request_link,
    push_branch, GhState, GitCli, PrDraft, PrRequest, PrState, PR_TITLE_MAX,
};

use super::draft::Drafts;
use super::review::gh;
use super::ui::{self, z, Btn, Pal};
use super::{ChangesPanel, GitAsk};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Commit,
    Push,
    /// Commit, then push.
    Both,
    Pull,
    Pr,
}

/// How a footer action went: git's words, or a page to open.
enum Done {
    Said(String),
    Open(String),
    /// Committed, but the push after it failed.
    NotPushed(String),
}

/// What an action that git had no words for says.
fn done_text(what: Act) -> &'static str {
    match what {
        Act::Commit => t!("Committed."),
        Act::Push => t!("Pushed."),
        Act::Both => t!("Committed and pushed."),
        Act::Pull => t!("Pulled."),
        Act::Pr => t!("Done."),
    }
}

/// Why the compare page opens instead of the form (`GH_NOTE`).
fn gh_note(gh: GhState) -> Option<&'static str> {
    match gh {
        GhState::Missing => Some(t!("gh isn\u{2019}t installed, so this opens the compare page instead.")),
        GhState::SignedOut => Some(
            t!("gh isn\u{2019}t signed in (gh auth status failed), so this opens the compare page instead."),
        ),
        _ => None,
    }
}

/// The confirm's question (`CONFIRM`).
fn confirm_text(what: Act, branch: &str, changed: usize) -> String {
    match what {
        Act::Push => t!("Push {branch} to its remote?", branch = branch),
        Act::Both => t!("Commit, and push {branch} to its remote?", branch = branch),
        Act::Pull if changed > 0 => tn!(changed, "{n} uncommitted change in this folder. Pull {branch} anyway? git stops if it is in the way.", "{n} uncommitted changes in this folder. Pull {branch} anyway? git stops if they are in the way.", branch = branch),
        Act::Pull => t!("Pull {branch} from its remote?", branch = branch),
        _ => t!("Open a pull request page for {branch} in your browser?", branch = branch),
    }
}

/// The commit button's words.
fn commit_label(busy: bool, files: Option<usize>, changed: usize) -> String {
    if busy {
        return t!("Committing\u{2026}").into();
    }
    match files {
        Some(n) => tn!(n, "Commit {n} file", "Commit {n} files"),
        None if changed > 0 => t!("Commit all ({changed})", changed = changed),
        None => t!("Commit all").into(),
    }
}

/// Pull requests made here, by folder and branch (`pr-known.ts`), for View pull request.
fn known() -> &'static Mutex<HashMap<String, String>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

fn known_key(cwd: &std::path::Path, branch: &str) -> String {
    format!("{}\n{branch}", cwd.display())
}

/// The number at the end of a pull request's link (`…/pull/42`), or None (`prNumberOf`).
fn pr_number_of(url: &str) -> Option<u64> {
    let (_, rest) = url.rsplit_once("/pull/")?;
    let digits = rest.split(['/', '?', '#']).next()?;
    (!digits.is_empty() && digits.len() <= 9 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

/// Pull requests the Changes panel has asked GitHub about, by folder and branch. Apart from
/// `known`, so looking at one never changes what the footer offers.
fn seen() -> &'static Mutex<HashMap<String, (u64, PrState)>> {
    static SEEN: OnceLock<Mutex<HashMap<String, (u64, PrState)>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

pub(super) fn remember_pr(cwd: &std::path::Path, branch: &str, number: u64, state: PrState) {
    // A lookup that started before a newer pull request was made here answers late.
    if known_pr_number(cwd, Some(branch)).is_some_and(|made| made > number) {
        return;
    }
    if let Ok(mut seen) = seen().lock() {
        seen.insert(known_key(cwd, branch), (number, state));
    }
}

/// A pull request made (or found already open) here: newer than a different one looked at.
fn made_pr(cwd: &std::path::Path, branch: &str, url: &str) {
    let key = known_key(cwd, branch);
    let number = pr_number_of(url);
    if let Ok(mut seen) = seen().lock() {
        if seen.get(&key).is_some_and(|(n, _)| Some(*n) != number) {
            seen.remove(&key);
        }
    }
    if let Ok(mut known) = known().lock() {
        known.insert(key, url.to_string());
    }
}

/// The branch's pull request for a sidebar card: as last seen on GitHub, else the one made
/// here (`knownPrNumber`), whose state nobody has asked yet.
pub(crate) fn known_pr(
    cwd: &std::path::Path,
    branch: Option<&str>,
) -> Option<(u64, Option<PrState>)> {
    let key = known_key(cwd, branch?);
    if let Some((n, state)) = seen().lock().ok()?.get(&key) {
        return Some((*n, Some(*state)));
    }
    Some((known_pr_number(cwd, branch)?, None))
}

/// The pull request made here for that folder and branch (`knownPrNumber`).
fn known_pr_number(cwd: &std::path::Path, branch: Option<&str>) -> Option<u64> {
    let url = known()
        .lock()
        .ok()?
        .get(&known_key(cwd, branch?))
        .cloned()?;
    pr_number_of(&url)
}

#[derive(Clone)]
struct Base(SharedString, SharedString);

impl SelectItem for Base {
    type Value = SharedString;
    fn title(&self) -> SharedString {
        self.1.clone()
    }
    fn value(&self) -> &SharedString {
        &self.0
    }
}

/// The pull request form, while it is open.
pub(super) struct PrForm {
    draft: PrDraft,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    base: Option<Entity<SelectState<Vec<Base>>>>,
    is_draft: bool,
}

impl PrForm {
    /// What its two fields hold.
    pub(super) fn text(&self, cx: &App) -> DraftText {
        DraftText {
            title: self.title.read(cx).value().to_string(),
            body: self.body.read(cx).value().to_string(),
        }
    }

    pub(super) fn set_text(&self, t: &DraftText, window: &mut Window, cx: &mut App) {
        self.title
            .update(cx, |s, cx| s.set_value(t.title.clone(), window, cx));
        self.body
            .update(cx, |s, cx| s.set_value(t.body.clone(), window, cx));
    }

    /// The branch chosen to merge into; empty with none.
    pub(super) fn base(&self, cx: &App) -> String {
        self.base
            .as_ref()
            .and_then(|b| b.read(cx).selected_value().map(|v| v.to_string()))
            .unwrap_or_default()
    }
}

pub struct Footer {
    pub(super) message: Entity<TextareaState>,
    /// The placeholder shown now: whether there is something to commit.
    placeholder_for: Option<bool>,
    asking: Option<Act>,
    pub(super) busy: Option<Act>,
    result: Option<(bool, String)>,
    pub(super) pr: Option<PrForm>,
    /// What an agent drafts for the message and the form (#275).
    pub(super) drafts: Drafts,
    note: Option<&'static str>,
    made: Option<(String, bool)>,
    copied: bool,
    /// A commit went through: the box empties at the next frame (it needs the window).
    clear_message: bool,
}

impl Footer {
    pub fn new(window: &mut Window, cx: &mut Context<ChangesPanel>) -> (Footer, Vec<Subscription>) {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("Commit message"))
                .auto_grow(2, 8)
        });
        // Ctrl+Enter commits, as the textarea's shortcut in React.
        let sub = cx.subscribe(
            &message,
            |this: &mut ChangesPanel, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.run(Act::Commit, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        (
            Footer {
                message,
                placeholder_for: None,
                asking: None,
                busy: None,
                result: None,
                pr: None,
                drafts: Drafts::default(),
                note: None,
                made: None,
                copied: false,
                clear_message: false,
            },
            vec![sub],
        )
    }

    /// Another pane: a commit message or a pending confirm is for its own repo (#140).
    pub fn reset(&mut self, cx: &mut Context<ChangesPanel>) {
        self.asking = None;
        self.busy = None;
        self.result = None;
        self.pr = None;
        self.drafts.reset();
        self.note = None;
        self.made = None;
        let _ = cx;
    }

    pub fn ask(&mut self, what: GitAsk, window: &mut Window, cx: &mut Context<ChangesPanel>) {
        match what {
            GitAsk::Commit => self.message.update(cx, |s, cx| s.focus(window, cx)),
            GitAsk::Pull => self.asking = Some(Act::Pull),
            GitAsk::Push => self.asking = Some(Act::Push),
        }
    }
}

impl ChangesPanel {
    /// Runs a commit, push, pull or the compare page off the UI thread, then says how it went.
    fn run(&mut self, what: Act, cx: &mut Context<Self>) {
        if self.foot.busy.is_some() {
            return;
        }
        let message = self.foot.message.read(cx).value().trim().to_string();
        let files = self.commit_list();
        let commits = matches!(what, Act::Commit | Act::Both);
        if commits
            && (message.is_empty()
                || self.status.changed == 0
                || files.as_ref().is_some_and(Vec::is_empty))
        {
            return;
        }
        if commits {
            self.foot.drafts.stop(DraftKind::Commit);
        }
        self.foot.asking = None;
        self.foot.busy = Some(what);
        self.foot.result = None;
        let cwd: PathBuf = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    let git = GitCli::default();
                    let commit = || match &files {
                        None => commit_all(&git, &cwd, &message),
                        Some(files) => commit_files(&git, &cwd, &message, files),
                    };
                    match what {
                        Act::Commit => commit(),
                        Act::Both => {
                            let said = commit()?;
                            return Ok(match push_branch(&git, &cwd) {
                                Ok(out) => Done::Said(format!("{}\n{}", said.trim(), out.trim())),
                                Err(why) => Done::NotPushed(why),
                            });
                        }
                        Act::Push => push_branch(&git, &cwd),
                        Act::Pull => pull_branch(&git, &cwd),
                        // The remote's own compare page, opened in the browser.
                        Act::Pr => return pull_request_link(&git, &cwd).map(Done::Open),
                    }
                    .map(Done::Said)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.foot.busy = None;
                this.foot.note = None;
                this.foot.result = Some(match r {
                    Ok(Done::Open(url)) => {
                        cx.open_url(&url);
                        (true, t!("Opened in your browser").into())
                    }
                    Ok(done) => {
                        if commits {
                            this.foot.placeholder_for = None;
                            this.foot.clear_message = true;
                            this.foot.drafts.committed();
                        }
                        let (ok, out) = match done {
                            Done::NotPushed(e) => (false, t!("Committed, not pushed: {e}", e = e)),
                            Done::Said(out) | Done::Open(out) => (true, out),
                        };
                        let out = out.trim();
                        (
                            ok,
                            if out.is_empty() {
                                done_text(what).into()
                            } else {
                                out.to_string()
                            },
                        )
                    }
                    Err(e) => (false, e),
                });
                this.refresh(cx);
                // The top bar's Git button (branch · changed · ahead) at once, not next poll.
                if what != Act::Pr {
                    this.with_shell(cx, |s, cx| s.refresh_git(cx));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Pull request: the form when gh can make it; else the compare page, saying why.
    fn start_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.foot.busy.is_some() {
            return;
        }
        self.foot.result = None;
        self.foot.made = None;
        self.foot.busy = Some(Act::Pr);
        let cwd = self.cwd.clone();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { pr_draft(&GitCli::default(), &gh(), &cwd) })
                .await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.foot.busy = None;
                    match r {
                        Err(e) => this.foot.result = Some((false, e)),
                        Ok(draft) if draft.gh == GhState::Ready => {
                            this.open_pr_form(draft, window, cx)
                        }
                        Ok(draft) => {
                            this.foot.note = gh_note(draft.gh);
                            this.foot.asking = Some(Act::Pr);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn open_pr_form(&mut self, draft: PrDraft, window: &mut Window, cx: &mut Context<Self>) {
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Title"))
                .default_value(draft.title.clone())
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("Description"))
                .auto_grow(4, 10)
                .default_value(draft.body.clone())
        });
        let base = (!draft.bases.is_empty()).then(|| {
            let items: Vec<Base> = draft
                .bases
                .iter()
                .map(|b| Base(b.clone().into(), t!("into {b}", b = b).into()))
                .collect();
            let at = draft.bases.iter().position(|b| *b == draft.base);
            cx.new(|cx| {
                SelectState::new(items, at.map(|i| IndexPath::default().row(i)), window, cx)
            })
        });
        title.update(cx, |s, cx| s.focus(window, cx));
        self.foot.drafts.open_pr(&draft.title, &draft.body);
        self.foot.pr = Some(PrForm {
            draft,
            title,
            body,
            base,
            is_draft: false,
        });
    }

    fn create_pr(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.foot.pr.as_ref() else {
            return;
        };
        if self.foot.busy.is_some() {
            return;
        }
        let title: String = f
            .title
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(PR_TITLE_MAX)
            .collect();
        let body = f.body.read(cx).value().to_string();
        let base = f.base(cx);
        if title.is_empty() || !f.draft.bases.contains(&base) {
            return;
        }
        let req = PrRequest {
            title,
            body,
            base,
            draft: f.is_draft,
        };
        let branch = f.draft.branch.clone();
        self.foot.drafts.stop(DraftKind::Pr);
        self.foot.busy = Some(Act::Pr);
        self.foot.result = None;
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let key_cwd = cwd.clone();
            let r = cx
                .background_spawn(async move {
                    create_pull_request(&GitCli::default(), &gh(), &cwd, &req)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.foot.busy = None;
                match r {
                    Err(e) => this.foot.result = Some((false, e)),
                    Ok(c) => {
                        made_pr(&key_cwd, &branch, &c.url);
                        this.foot.pr = None;
                        this.foot.drafts.close_pr();
                        this.foot.copied = false;
                        this.foot.made = Some((c.url, c.existed));
                        // The branch may have been pushed, and a sidebar card shows the number.
                        this.with_shell(cx, |s, cx| s.refresh_git(cx));
                    }
                }
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `.dp-ft`.
    pub(super) fn footer(
        &mut self,
        p: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changed = self.status.changed;
        let busy = self.foot.busy;
        let branch = self.status.branch.clone();
        let files = self.commit_list();
        let can_commit = changed > 0 && files.as_ref().is_none_or(|f| !f.is_empty());
        // The placeholder says whether there is anything to commit; a commit empties the box.
        let has = changed > 0;
        if self.foot.clear_message {
            self.foot.clear_message = false;
            self.foot
                .message
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        if self.foot.placeholder_for != Some(has) {
            self.foot.placeholder_for = Some(has);
            let text = if has {
                t!("Commit message")
            } else {
                t!("Nothing to commit")
            };
            self.foot
                .message
                .update(cx, |s, cx| s.set_placeholder(text, window, cx));
        }
        let message = self.foot.message.read(cx).value().trim().to_string();
        let made_url = branch.as_ref().and_then(|b| {
            known()
                .lock()
                .unwrap()
                .get(&known_key(&self.cwd, b))
                .cloned()
        });
        // The Pull request tab only offers to make one.
        let commit = self.tab == super::Tab::Changes;
        let drafting = self.foot.drafts.has_row(DraftKind::Commit);
        let mut ft = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(z(8.))
            .mx(z(12.))
            .pt(z(10.))
            .pb(z(12.))
            .when(commit, |d| {
                d.border_t_1().border_color(p.hair).child(
                    ui::area(p).child(
                        Textarea::new(&self.foot.message)
                            .small()
                            .appearance(false)
                            .aria_label(t!("Commit message"))
                            .disabled(!has || busy.is_some()),
                    ),
                )
            })
            .when(commit && drafting, |d| {
                d.child(self.draft_row(DraftKind::Commit, can_commit, p, cx))
            });
        if let Some(f) = self.foot.pr.as_ref() {
            let title_ok = !f.title.read(cx).value().trim().is_empty();
            let base_ok = f
                .base
                .as_ref()
                .and_then(|b| b.read(cx).selected_value().cloned())
                .is_some_and(|b| f.draft.bases.iter().any(|x| *x == b.as_ref()));
            let can = title_ok && base_ok && busy.is_none();
            let is_draft = f.is_draft;
            ft = ft.child(
                div()
                    .id("dp-pr")
                    .role(Role::Form)
                    .aria_label(t!("New pull request"))
                    .flex()
                    .flex_col()
                    .gap(z(8.))
                    .child(crate::page::soft(
                        Input::new(&f.title).aria_label(t!("Pull request title")),
                        cx,
                    ))
                    .child(
                        ui::area(p).child(
                            Textarea::new(&f.body)
                                .appearance(false)
                                .aria_label(t!("Pull request description"))
                                .disabled(busy.is_some()),
                        ),
                    )
                    .child(self.draft_row(DraftKind::Pr, base_ok, p, cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(z(6.))
                            .child(match &f.base {
                                Some(b) => div()
                                    .max_w(relative(0.5))
                                    .child(Select::new(b).small())
                                    .into_any_element(),
                                None => ui::hint(
                                    t!("The remote has no branch to merge into."),
                                    false,
                                    p,
                                )
                                .into_any_element(),
                            })
                            .child(
                                div()
                                    .id("dp-pr-draft")
                                    .flex()
                                    .items_center()
                                    .gap(z(6.))
                                    .text_size(z(12.))
                                    .text_color(p.mu)
                                    .cursor_pointer()
                                    .child(ui::checkbox(
                                        "dp-pr-draft-box",
                                        t!("Draft"),
                                        is_draft,
                                        p,
                                    ))
                                    .child(t!("Draft"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(f) = this.foot.pr.as_mut() {
                                            f.is_draft = !f.is_draft;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .child(
                                ui::btn("dp-pr-cancel", t!("Cancel"), Btn::Ghost, true, p)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.foot.pr = None;
                                        this.foot.drafts.close_pr();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::btn(
                                    "dp-pr-create",
                                    if busy == Some(Act::Pr) {
                                        t!("Creating\u{2026}")
                                    } else {
                                        t!("Create")
                                    },
                                    Btn::Pri,
                                    can,
                                    p,
                                )
                                .when(can, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| this.create_pr(cx)))
                                }),
                            ),
                    ),
            );
        } else if let (Some(asking), Some(branch)) = (self.foot.asking, branch.clone()) {
            let mut text = String::new();
            if asking == Act::Pr {
                if let Some(n) = self.foot.note {
                    text.push_str(n);
                    text.push('\n');
                }
            }
            text.push_str(&confirm_text(asking, &branch, changed));
            let label = match asking {
                Act::Push => t!("Push"),
                Act::Both => t!("Commit and push"),
                Act::Pull => t!("Pull"),
                _ => t!("Open"),
            };
            ft = ft.child(
                div()
                    .id("dp-ask")
                    .role(Role::Alert)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .child(div().flex_1().min_w(px(0.)).text_size(z(13.)).child(text))
                    .child(
                        ui::btn("dp-ask-cancel", t!("Cancel"), Btn::Ghost, true, p).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.foot.asking = None;
                                this.foot.note = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        ui::btn("dp-ask-ok", label, Btn::Pri, true, p)
                            .on_click(cx.listener(move |this, _, _, cx| this.run(asking, cx))),
                    ),
            );
        } else {
            let has_branch = branch.is_some() && busy.is_none();
            let commit_ok = can_commit && !message.is_empty() && busy.is_none();
            let s = &self.status;
            let (ahead, behind) = (s.ahead, s.behind);
            let confirm_push = self.prefs.confirm_push;
            let tip = |text: String| {
                let text = SharedString::from(text);
                move |window: &mut Window, cx: &mut App| {
                    crate::tooltip::tip(text.clone()).build(window, cx)
                }
            };
            let commit_tip = if files.is_some() {
                t!("Commit only the checked files (Ctrl+Enter)")
            } else {
                t!("Stage every change and commit (Ctrl+Enter)")
            };
            let pull_tip = if behind > 0 {
                t!(
                    "{behind} commits to pull (as of the last fetch)",
                    behind = behind
                )
            } else {
                t!("Fetch and pull").into()
            };
            let push_tip = if ahead > 0 {
                t!("{ahead} commits not pushed", ahead = ahead)
            } else {
                t!("Push the branch").into()
            };
            let pr_tip = made_url.as_ref().map(|u| t!("Open {u}", u = u));
            ft = ft.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(4.))
                    .when(commit, |d| {
                        d.child(
                            ui::btn(
                                "dp-commit",
                                commit_label(
                                    busy == Some(Act::Commit),
                                    files.as_ref().map(Vec::len),
                                    changed,
                                ),
                                Btn::Pri,
                                commit_ok,
                                p,
                            )
                            .tooltip(tip(commit_tip.into()))
                            .when(commit_ok, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.run(Act::Commit, cx)))
                            }),
                        )
                        .child(
                            ui::btn(
                                "dp-commit-push",
                                if busy == Some(Act::Both) {
                                    t!("Pushing\u{2026}")
                                } else {
                                    t!("Commit and push")
                                },
                                Btn::Plain,
                                commit_ok && has_branch,
                                p,
                            )
                            .when(commit_ok && has_branch, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    if confirm_push {
                                        this.foot.asking = Some(Act::Both);
                                        cx.notify();
                                    } else {
                                        this.run(Act::Both, cx);
                                    }
                                }))
                            }),
                        )
                    })
                    .when(commit, |d| {
                        d.child(
                            ui::btn(
                                "dp-pull",
                                if busy == Some(Act::Pull) {
                                    t!("Pulling\u{2026}").to_string()
                                } else if behind > 0 {
                                    t!("Pull ({behind})", behind = behind)
                                } else {
                                    t!("Pull").into()
                                },
                                Btn::Ghost,
                                has_branch,
                                p,
                            )
                            .tooltip(tip(pull_tip))
                            .when(has_branch, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    if changed > 0 {
                                        this.foot.asking = Some(Act::Pull);
                                        cx.notify();
                                    } else {
                                        this.run(Act::Pull, cx);
                                    }
                                }))
                            }),
                        )
                    })
                    // With files to commit and nothing older to push, "Commit and push" does it.
                    .when(commit && (ahead > 0 || changed == 0), |d| {
                        d.child(
                            ui::btn(
                                "dp-push",
                                if busy == Some(Act::Push) {
                                    t!("Pushing\u{2026}").to_string()
                                } else if ahead > 0 {
                                    t!("Push ({ahead})", ahead = ahead)
                                } else {
                                    t!("Push").into()
                                },
                                Btn::Ghost,
                                has_branch,
                                p,
                            )
                            .tooltip(tip(push_tip))
                            .when(has_branch, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    if confirm_push {
                                        this.foot.asking = Some(Act::Push);
                                        cx.notify();
                                    } else {
                                        this.run(Act::Push, cx);
                                    }
                                }))
                            }),
                        )
                    })
                    .child({
                        let url = made_url.clone();
                        ui::btn(
                            "dp-pr",
                            if made_url.is_some() {
                                t!("View pull request")
                            } else if busy == Some(Act::Pr) {
                                t!("Checking\u{2026}")
                            } else {
                                t!("Pull request")
                            },
                            if commit { Btn::Ghost } else { Btn::Pri },
                            has_branch,
                            p,
                        )
                        .when_some(pr_tip, |d, t| d.tooltip(tip(t)))
                        .when(has_branch, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| match &url {
                                Some(u) => cx.open_url(u),
                                None => this.start_pr(window, cx),
                            }))
                        })
                    })
                    .when(commit && !drafting, |d| {
                        d.child(div().flex_1())
                            .child(self.draft_button(can_commit, p, cx))
                    }),
            );
        }
        if let Some((url, existed)) = self
            .foot
            .made
            .clone()
            .filter(|(u, _)| self.foot.pr.is_none() && made_url.as_deref() == Some(u.as_str()))
        {
            let short = url
                .trim_start_matches("https://")
                .trim_start_matches("www.")
                .trim_start_matches("github.com/")
                .to_string();
            let (open, copy) = (url.clone(), url.clone());
            ft = ft.child(
                div()
                    .id("dp-pr-ok")
                    .role(Role::Status)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_wrap()
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(if existed {
                                format!("{}\u{a0}", t!("Already open:"))
                            } else {
                                format!("{}\u{a0}", t!("Pull request:"))
                            })
                            .child(
                                div()
                                    .id("dp-pr-link")
                                    .text_color(p.tx)
                                    .underline()
                                    .cursor_pointer()
                                    .child(short)
                                    .on_click(move |_, _, cx| cx.open_url(&open)),
                            ),
                    )
                    .child({
                        let url = url.clone();
                        ui::btn("dp-pr-open", t!("Open"), Btn::Plain, true, p)
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })
                    .child(
                        ui::btn(
                            "dp-pr-copy",
                            if self.foot.copied {
                                t!("Copied")
                            } else {
                                t!("Copy link")
                            },
                            Btn::Ghost,
                            true,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            this.foot.copied = true;
                            cx.notify();
                        })),
                    ),
            );
        }
        if let Some((ok, text)) = self.foot.result.clone() {
            ft = ft.child(
                div()
                    .id("dp-result")
                    .role(Role::Status)
                    .child(ui::hint(text, !ok, p)),
            );
        }
        ft.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        commit_label, confirm_text, gh_note, known, known_key, known_pr, made_pr, pr_number_of,
        remember_pr, Act, PrState,
    };
    use wraithgrid_git::GhState;

    #[test]
    fn a_newer_pull_request_replaces_the_remembered_one() {
        let cwd = std::path::Path::new("/nowhere/newer-pr");
        let url = |n| format!("https://github.com/o/r/pull/{n}");
        remember_pr(cwd, "b", 7, PrState::Merged);
        made_pr(cwd, "b", &url(8));
        assert_eq!(known_pr(cwd, Some("b")), Some((8, None)));
        // A late answer about the old one changes nothing.
        remember_pr(cwd, "b", 7, PrState::Merged);
        assert_eq!(known_pr(cwd, Some("b")), Some((8, None)));
        remember_pr(cwd, "b", 8, PrState::Draft);
        // Finding the same one already open keeps what is known about it.
        made_pr(cwd, "b", &url(8));
        assert_eq!(known_pr(cwd, Some("b")), Some((8, Some(PrState::Draft))));
    }

    #[test]
    fn a_looked_at_pull_request_wins_over_a_made_one() {
        let cwd = std::path::Path::new("/nowhere/known-pr");
        assert_eq!(known_pr(cwd, Some("b")), None);
        known()
            .lock()
            .unwrap()
            .insert(known_key(cwd, "b"), "https://github.com/o/r/pull/7".into());
        assert_eq!(known_pr(cwd, Some("b")), Some((7, None)));
        remember_pr(cwd, "b", 8, PrState::Merged);
        assert_eq!(known_pr(cwd, Some("b")), Some((8, Some(PrState::Merged))));
        assert_eq!(known_pr(cwd, None), None);
    }

    #[test]
    fn reads_the_number_off_a_pull_request_link() {
        let n = pr_number_of;
        assert_eq!(n("https://github.com/o/r/pull/42"), Some(42));
        assert_eq!(n("https://github.com/o/r/pull/42/files"), Some(42));
        assert_eq!(n("https://github.com/o/r/pull/7?x=1"), Some(7));
        assert_eq!(n("https://github.com/o/r/pull/7#c"), Some(7));
        assert_eq!(n("https://github.com/o/r/pull/"), None);
        assert_eq!(n("https://github.com/o/r/pull/x1"), None);
        assert_eq!(n("https://github.com/o/r/pull/1234567890"), None);
        assert_eq!(n("https://github.com/o/r/issues/3"), None);
    }

    #[test]
    fn the_buttons_and_confirms_say_what_happens() {
        assert_eq!(commit_label(false, None, 3), "Commit all (3)");
        assert_eq!(commit_label(false, None, 0), "Commit all");
        assert_eq!(commit_label(false, Some(1), 3), "Commit 1 file");
        assert_eq!(commit_label(false, Some(2), 3), "Commit 2 files");
        assert_eq!(commit_label(true, Some(2), 3), "Committing\u{2026}");
        assert_eq!(
            confirm_text(Act::Push, "main", 0),
            "Push main to its remote?"
        );
        assert_eq!(
            confirm_text(Act::Pull, "main", 0),
            "Pull main from its remote?"
        );
        assert!(confirm_text(Act::Pull, "main", 1).starts_with("1 uncommitted change in"));
        assert!(gh_note(GhState::Ready).is_none());
    }
}
