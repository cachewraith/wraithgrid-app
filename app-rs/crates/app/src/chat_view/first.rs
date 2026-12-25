//! A new chat's first screen (#176; `FirstScreen.tsx`, `lib/first-screen.ts`, `first.css`):
//! the box about a fifth down, the folder and branch over it, and under it what the folder
//! offers: its uncommitted files (Review, Commit), the latest commits, the repositories inside
//! it, or a start for an empty one; then a few starters. Nothing here sends: a row adds to the
//! box. Read once from git when the screen opens, off the UI thread.
//!
//! #237: ↓ from an empty box walks into the rows (↑/↓ between them, Esc or typing goes back);
//! a pane under 620px tall puts the rows over the box and drops them from the end; ≤600px and
//! ≤400px wide narrow the rows; a CLI that did not start says so with the way on; the first
//! send fades the rows where they were while the box glides down.

use crate::tokens::cpx;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use wraithgrid_i18n::{mark, t, tn, tr};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_git::{FolderFacts, GitCli};

use super::working::{icon, Icon};
use super::{ChatView, ChatViewEvent};
use crate::a11y::A11y as _;

/// Repositories, earlier/other chats and files shown before Show all.
const SHOWN: usize = 4;
const CHATS: usize = 3;
const FILES: usize = 6;
/// Under this height the rows go over the box (`.chat.first.low`).
const LOW: f32 = 620.;
/// `@container pane (max-width: 600px)` and `(max-width: 400px)`.
const NARROW: f32 = 600.;
const TINY: f32 = 400.;
/// A repository's name column (`.fs-r.repo .fs-m`).
const REPO_COL: f32 = 168.;

/// A group as the short-pane fit sees it: its height without its rows (head, sentence,
/// hairline), and how many rows it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupFit {
    pub fixed: f32,
    pub rows: usize,
}

/// In a low pane (`useFit`): what still fits in `room` px, given way from the end. The last
/// group's rows go first, whole rows at a time; a group still over, or left with no row (a
/// sentence, the starters), goes whole. Per group: None, dropped; Some(n), its first n rows.
pub fn fit_rows(groups: &[GroupFit], row_h: f32, room: f32) -> Vec<Option<usize>> {
    let mut keep: Vec<Option<usize>> = groups.iter().map(|g| Some(g.rows)).collect();
    let mut over = groups
        .iter()
        .map(|g| g.fixed + g.rows as f32 * row_h)
        .sum::<f32>()
        - room;
    for (i, g) in groups.iter().enumerate().rev() {
        if over <= 1. {
            break;
        }
        let mut n = g.rows;
        while over > 1. && n > 0 {
            n -= 1;
            over -= row_h;
        }
        if over > 1. || n == 0 {
            over -= g.fixed + n as f32 * row_h;
            keep[i] = None;
        } else {
            keep[i] = Some(n);
        }
    }
    keep
}

/// How a row draws its name: plain, in mono (a path), or in the repositories' 168px column.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Mono,
    Repo,
}

/// What the window knows that the first screen shows (`FirstRows`, `Says`): other chats at
/// work in this folder, earlier chats here, where a moved chat came from, and a used-up limit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FirstCtx {
    pub ws_id: String,
    /// The project runs on another machine: the chat cannot move or clone here.
    pub remote: bool,
    pub others: Vec<FirstChat>,
    pub earlier: Vec<FirstChat>,
    /// The folder the chat moved from (or the project's own above it): "Back to …".
    pub back: Option<String>,
    pub limit: Option<LimitSay>,
}

/// Another chat on the first screen: its account's CLI and name, and when it was last active
/// (working) or closed (earlier), ms.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstChat {
    pub id: String,
    pub title: String,
    pub cli: String,
    pub name: String,
    pub at: i64,
}

/// "<account> has used its 5-hour limit. Back at 18:00, in 2h. <other> has 60% left."
#[derive(Clone, Debug, PartialEq)]
pub struct LimitSay {
    pub account: String,
    pub word: &'static str,
    pub day: String,
    pub until: String,
    /// The account to carry on as: id, name and percent left.
    pub to: Option<(String, String, i64)>,
}

/// The worktree a first message gets its own chat in: `chat/<first words>`
/// (`raceSlug`, with `chat` for nothing usable).
pub fn chat_slug(text: &str) -> String {
    let words = text
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ");
    let s: String = wraithgrid_core::paths::slugify(&words)
        .replace('_', "-")
        .chars()
        .take(24)
        .collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() {
        "chat".into()
    } else {
        s
    }
}

pub struct Starter {
    pub label: &'static str,
    pub text: &'static str,
}

const IN_REPO: &[Starter] = &[
    Starter {
        label: mark!("Explain this repo"),
        text: "Explain how this repo is put together: its folders, how they fit, and where to start reading.",
    },
    Starter {
        label: mark!("Fix a bug…"),
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: mark!("Write tests…"),
        text: "Write tests for ",
    },
    Starter {
        label: mark!("Plan a change…"),
        text: "Plan this change before touching any file: ",
    },
];
const ACROSS: &[Starter] = &[
    Starter {
        label: mark!("Explain how these repos fit"),
        text: "Explain how the repositories in this folder fit together and which one to open for what.",
    },
    Starter {
        label: mark!("Fix a bug…"),
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: mark!("Change across repos…"),
        text: "Make this change in every repository it touches: ",
    },
];
const PLAIN: &[Starter] = &[
    Starter {
        label: mark!("Explain this folder"),
        text: "Explain what is in this folder and how it fits together.",
    },
    Starter {
        label: mark!("Fix a bug…"),
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: mark!("Plan a change…"),
        text: "Plan this change before touching any file: ",
    },
];

pub const REVIEW: &str = "Review my uncommitted changes before I commit them.";
pub const COMMIT: &str = "Commit the uncommitted changes with a message in this repo's style.";
pub const NEW_PROJECT: &str = "Set up a new project here. It should ";

pub fn starters_for(facts: Option<&FolderFacts>) -> &'static [Starter] {
    match facts.map(|f| f.kind.as_str()) {
        Some("empty") => &[],
        Some("repo") => IN_REPO,
        Some("folder") if facts.is_some_and(|f| !f.repos.is_empty()) => ACROSS,
        _ => PLAIN,
    }
}

/// What a row adds goes after what is already typed, never in its place.
pub fn add_to_draft(draft: &str, text: &str) -> String {
    if draft.trim().is_empty() {
        text.to_string()
    } else if draft.ends_with(char::is_whitespace) {
        format!("{draft}{text}")
    } else {
        format!("{draft} {text}")
    }
}

/// A changed file as the `@` menu writes it; a path with spaces can't be a mention.
pub fn file_mention(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("\"{path}\" ")
    } else {
        format!("@{path} ")
    }
}

/// git's letter in words.
pub fn status_word(s: &str) -> &'static str {
    match s {
        "M" => t!("Modified"),
        "A" => t!("Added"),
        "D" => t!("Deleted"),
        "R" => t!("Renamed"),
        "T" => t!("Type changed"),
        "U" => t!("In conflict"),
        "?" => t!("New"),
        _ => t!("Changed"),
    }
}

/// `+12`, `−4`: blank when nothing (or not known, -1).
fn plus_minus(added: i64, removed: i64) -> (String, String) {
    (
        if added > 0 {
            format!("+{added}")
        } else {
            String::new()
        },
        if removed > 0 {
            format!("−{removed}")
        } else {
            String::new()
        },
    )
}

/// `now`, `5m`, `3h`, `2d`, `4w`.
fn ago(then: i64, now: i64) -> String {
    crate::lang::ago(then, now)
}

/// The folder's git facts as read for a folder (None while read; Some(None): nothing to say).
#[derive(Default)]
pub(super) struct FirstState {
    facts: Option<(PathBuf, Option<FolderFacts>)>,
    reading: Option<(PathBuf, Task<()>)>,
    all_files: bool,
    all_repos: bool,
    /// The box is three lines tall on the first screen (`min-height: 74px`).
    pub(super) tall: bool,
    ctx: FirstCtx,
    /// "Use a separate worktree": the first message makes one, then goes there.
    worktree: bool,
    making: bool,
    wt_error: Option<String>,
    /// The keyboard's way through the rows (`.fs-r, .fs-tb, .fs-start button`): a focus
    /// handle per place, how many were drawn last frame, and which one has the focus.
    focus: RefCell<Vec<FocusHandle>>,
    keys: Cell<usize>,
    at: Cell<Option<usize>>,
    /// Measured as drawn: the chat, the box's footer, the rows' box, the room over the rows in
    /// a low pane, and each group's height with how many rows it showed.
    root: Rc<Cell<Bounds<Pixels>>>,
    foot: Rc<Cell<Bounds<Pixels>>>,
    rows_at: Rc<Cell<Bounds<Pixels>>>,
    over: Rc<Cell<Bounds<Pixels>>>,
    heights: Rc<RefCell<HashMap<&'static str, (f32, usize)>>>,
    /// The groups in order with their rows (last frame), and in a low pane what each keeps.
    order: RefCell<Vec<(&'static str, usize)>>,
    keep: HashMap<&'static str, Option<usize>>,
    /// The first message went: the rows fade where they were while the box glides down.
    leave: Option<Leave>,
    /// The fading copy is being drawn: nothing in it takes the keyboard or is measured.
    ghost: bool,
}

/// The first send's glide: when, where the box's bottom was, the rows' box, and whether the
/// box had text then (the rows keep their typing look while they fade).
pub(super) struct Leave {
    at: Instant,
    from: f32,
    rows: Bounds<Pixels>,
    typing: bool,
}

/// Writes the bounds it is drawn at into `cell`, and draws `view` again when they changed.
fn measure(cell: Rc<Cell<Bounds<Pixels>>>, view: EntityId) -> impl IntoElement {
    canvas(
        move |b, _, cx| {
            if cell.get() != b {
                cell.set(b);
                cx.defer(move |cx| cx.notify(view));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A press doesn't move the focus to a row: the keyboard (and the box) keep it, and the
/// click goes through (a row's click puts the focus back in the box anyway).
fn keep_focus(_: &MouseDownEvent, window: &mut Window, _: &mut App) {
    window.prevent_default();
}

/// The focused row's ring (`button.fs-r:focus-visible`: a 1.5px `--mu` outline inside).
fn ring(mu: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: mu,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.5),
        inset: true,
    }]
}

type Act = std::rc::Rc<dyn Fn(&mut ChatView, &mut Window, &mut Context<ChatView>)>;

/// What a row does, its words on hover.
enum Go {
    Add(String),
    Do(Act),
}

fn emit(e: impl Fn() -> ChatViewEvent + 'static) -> Go {
    Go::Do(std::rc::Rc::new(move |_, _, cx| cx.emit(e())))
}

impl ChatView {
    /// Reads the folder's facts once for the pane's folder.
    fn read_facts(&mut self, cx: &mut Context<Self>) {
        let cwd = self.setup.cwd.clone();
        let have = self.first.facts.as_ref().is_some_and(|(p, _)| *p == cwd);
        let asked = self.first.reading.as_ref().is_some_and(|(p, _)| *p == cwd);
        if have || asked {
            return;
        }
        let dir = cwd.clone();
        let task = cx.spawn(async move |this, cx| {
            let facts = cx
                .background_executor()
                .spawn(async move {
                    let run = GitCli {
                        timeout: Duration::from_secs(8),
                        ..GitCli::default()
                    };
                    let quick = GitCli {
                        timeout: Duration::from_secs(2),
                        ..GitCli::default()
                    };
                    wraithgrid_git::folder_facts(&run, &quick, &dir)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.first.reading = None;
                let facts = (facts.kind != "none").then_some(facts);
                this.first.facts = Some((cwd, facts));
                cx.notify();
            });
        });
        self.first.reading = Some((self.setup.cwd.clone(), task));
    }

    /// The box's height for the screen: taller on the first one, a line once the chat runs
    /// (and while it is one row in a pane you aren't using).
    pub(super) fn sync_first_box(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        // A low pane keeps the box's ordinary height (`.chat.first.low textarea`).
        let first = self.thread.items.is_empty() && !collapsed && !self.first_low();
        if self.first.tall != first {
            self.first.tall = first;
            let min = if first { 3 } else { 1 };
            self.composer
                .update(cx, |c, cx| c.set_auto_grow(min, 10, cx));
        }
    }

    /// The chat's size as last drawn (0 before the first frame).
    fn first_size(&self) -> Size<f32> {
        let b = self.first.root.get();
        size(f32::from(b.size.width), f32::from(b.size.height))
    }

    /// Under 620px tall: the rows go over the box and give way from their end.
    fn first_low(&self) -> bool {
        let h = self.first_size().height;
        h > 0. && h < LOW
    }

    /// ≤600px and ≤400px wide (`@container pane`).
    fn first_narrow(&self) -> (bool, bool) {
        let w = self.first_size().width;
        (w > 0. && w <= NARROW, w > 0. && w <= TINY)
    }

    /// The next place on the keyboard's way through the rows, and whether it has the focus;
    /// none in the fading copy.
    fn fs_key(&self, cx: &mut Context<Self>) -> (Option<FocusHandle>, bool) {
        if self.first.ghost {
            return (None, false);
        }
        let k = self.first.keys.get();
        self.first.keys.set(k + 1);
        let mut pool = self.first.focus.borrow_mut();
        while pool.len() <= k {
            pool.push(cx.focus_handle().tab_stop(true));
        }
        (Some(pool[k].clone()), self.first.at.get() == Some(k))
    }

    /// The box has text (the rows step back); while they fade, as it was at the send.
    fn fs_typing(&self, cx: &App) -> bool {
        match &self.first.leave {
            Some(l) => l.typing,
            None => !self.composer.read(cx).value().trim().is_empty(),
        }
    }

    /// ↓ in an empty box on the first screen: the first row takes the focus (`toRows`).
    pub(super) fn first_rows_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.thread.items.is_empty() || self.first.keys.get() == 0 {
            return false;
        }
        if !self.composer.read(cx).value().is_empty() {
            return false;
        }
        let Some(first) = self.first.focus.borrow().first().cloned() else {
            return false;
        };
        window.focus(&first, cx);
        cx.notify();
        true
    }

    /// Keys on the rows (`onKeyDown`): ↑/↓ move between them (↑ from the first: the box), Esc
    /// goes back to the box, and a letter goes back and lands there.
    fn first_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = &k.modifiers;
        let n = self.first.keys.get();
        let at = self.first.focus.borrow()[..n.min(self.first.focus.borrow().len())]
            .iter()
            .position(|h| h.is_focused(window));
        let to_box = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let f = this.composer_focus(cx);
            window.focus(&f, cx);
            cx.notify();
        };
        match k.key.as_str() {
            "down" | "up" if !m.modified() => {
                let Some(at) = at else { return };
                if k.key == "up" && at == 0 {
                    to_box(self, window, cx);
                } else {
                    let to = if k.key == "up" {
                        at - 1
                    } else {
                        (at + 1).min(n - 1)
                    };
                    let h = self.first.focus.borrow()[to].clone();
                    window.focus(&h, cx);
                    cx.notify();
                }
            }
            "escape" => to_box(self, window, cx),
            _ => {
                let Some(ch) = k.key_char.clone().filter(|c| {
                    c.chars().count() == 1 && c != " " && !c.chars().all(char::is_control)
                }) else {
                    return;
                };
                if m.control || m.alt || m.platform || m.function {
                    return;
                }
                to_box(self, window, cx);
                self.composer
                    .update(cx, |c, cx| c.insert(ch.as_str(), window, cx));
            }
        }
        cx.stop_propagation();
    }

    /// The first send (`leave`): the rows fade where they were while the box glides from
    /// where it stood to the bottom. Nothing moves with motion off.
    pub(super) fn first_leave(&mut self, cx: &App) {
        let foot = self.first.foot.get();
        if !self.thread.items.is_empty()
            || foot.size.height <= px(0.)
            || crate::motion::ms(300).is_none()
        {
            return;
        }
        self.first.leave = Some(Leave {
            at: Instant::now(),
            from: f32::from(foot.bottom()),
            rows: self.first.rows_at.get(),
            typing: self.fs_typing(cx),
        });
    }

    /// After the first send, while it runs: the footer offset from where the box was, and the
    /// fading copy of the rows over the conversation and under the box.
    pub(super) fn first_glide(
        &mut self,
        footer: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, Option<AnyElement>) {
        let Some(l) = &self.first.leave else {
            return (footer, None);
        };
        let (Some(glide), Some(fade)) = (crate::motion::ms(300), crate::motion::ms(190)) else {
            self.first.leave = None;
            return (footer, None);
        };
        let spent = l.at.elapsed();
        if spent >= glide.max(fade) {
            self.first.leave = None;
            return (footer, None);
        }
        window.request_animation_frame();
        let root = self.first.root.get();
        let (rows, from) = (l.rows, l.from);
        // translateY(dy) → none on cubic-bezier(0.22, 1, 0.36, 1).
        let t = (spent.as_secs_f32() / glide.as_secs_f32()).min(1.);
        let dy = (from - f32::from(root.bottom())) * (1. - crate::motion::glide_ease()(t));
        let footer = footer.relative().top(px(dy));
        let t = spent.as_secs_f32() / fade.as_secs_f32();
        if t >= 1. || rows.size.height <= px(0.) {
            return (footer, None);
        }
        self.first.ghost = true;
        let list = self.first_rows(window, cx);
        self.first.ghost = false;
        let (narrow, _) = self.first_narrow();
        let ghost = div()
            .absolute()
            .left(rows.left() - root.left())
            .top(rows.top() - root.top())
            .w(rows.size.width)
            .h(rows.size.height)
            .overflow_hidden()
            .opacity(1. - crate::motion::ui_ease()(t))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(cpx(if narrow { 10. } else { 20. }))
                    .child(list),
            )
            // `inert`: a fading row takes no click.
            .child(div().absolute().inset_0().occlude())
            .into_any_element();
        (footer, Some(ghost))
    }

    /// The window's facts for the first screen, pushed while the chat has no messages.
    pub fn set_first_ctx(&mut self, ctx: FirstCtx, cx: &mut Context<Self>) {
        if self.first.ctx != ctx {
            self.first.ctx = ctx;
            cx.notify();
        }
    }

    /// The first message's worktree could not be made: the message is back in the box.
    pub fn worktree_failed(
        &mut self,
        text: &str,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.first.making = false;
        self.first.wt_error = Some(error);
        self.set_box(text.to_string(), None, window, cx);
        cx.notify();
    }

    /// The user set "Use a separate worktree" and the first message hasn't gone yet.
    pub(super) fn starts_worktree(&self) -> bool {
        self.first.worktree && self.thread.items.is_empty()
    }

    /// Sending with "Use a separate worktree" on: the window makes it, moves the chat there and
    /// sends the message in it. True when the message went that way.
    pub(super) fn send_in_worktree(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.first.worktree || !self.thread.items.is_empty() || self.first.making {
            return false;
        }
        self.first.making = true;
        self.first.wt_error = None;
        self.set_box(String::new(), None, window, cx);
        cx.emit(ChatViewEvent::SendInWorktree(text.to_string()));
        cx.notify();
        true
    }

    fn add_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (draft, _) = self.box_state(cx);
        let next = add_to_draft(&draft, text);
        self.x.history = Default::default();
        // An added `@path` is complete: no menu over it.
        self.x.dismissed = Some(next.clone());
        self.set_box(next, None, window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    /// The first screen around the box: the space over it, the folder line, the box, the
    /// rows; in a low pane the rows first, then the folder line and the box.
    pub(super) fn first_screen(
        &mut self,
        root: Div,
        footer: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.read_facts(cx);
        self.first.leave = None;
        let low = self.first_low();
        let (narrow, _) = self.first_narrow();
        self.first_fit(low, cx);
        let me = cx.entity_id();
        let where_line = self.first_where(cx);
        let rows = self.first_rows(window, cx);
        let pad = if narrow { 10. } else { 20. };
        let list = div()
            .id(SharedString::from(format!("fs-rows-{}", self.pane_id)))
            .relative()
            .w_full()
            .min_h_0()
            .on_key_down(cx.listener(Self::first_key))
            .child(measure(self.first.rows_at.clone(), me))
            .map(|d| {
                if low {
                    // `.chat.first.low > .fs-rows`: only as tall as there is room, 12px over
                    // the folder line; what doesn't fit was dropped (`first_fit`).
                    d.flex_initial().mb(cpx(12.)).overflow_hidden()
                } else {
                    // 22px under the box (`.fs-rows`), of which the box's own 16px bottom
                    // padding is already drawn.
                    d.flex_1().mt(cpx(6.)).overflow_y_scroll()
                }
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(cpx(pad))
                    .when(!low, |d| d.pb(cpx(14.)))
                    .child(rows),
            );
        let where_line = div()
            .w_full()
            .flex()
            .justify_center()
            .px_5()
            .child(where_line);
        let footer = footer.child(measure(self.first.foot.clone(), me));
        let root = root.child(measure(self.first.root.clone(), me));
        if low {
            // `.chat.first.low::before`: at least 8px over the rows, and all the room left.
            root.child(
                div()
                    .relative()
                    .flex_1()
                    .flex_basis(cpx(8.))
                    .min_h(cpx(8.))
                    .child(measure(self.first.over.clone(), me)),
            )
            .child(list)
            .child(where_line)
            .child(footer)
        } else {
            root.child(div().flex_basis(relative(0.17)).flex_shrink_1())
                .child(where_line)
                .child(footer.pb_0())
                .child(list)
        }
    }

    /// A low pane: from last frame's sizes, how many rows each group keeps (`useFit`).
    fn first_fit(&mut self, low: bool, cx: &App) {
        if !low {
            self.first.keep.clear();
            return;
        }
        let row_h = 34. * crate::theme::density(cx);
        let order = self.first.order.borrow().clone();
        let heights = self.first.heights.borrow();
        let groups: Vec<GroupFit> = order
            .iter()
            .map(|(key, rows)| {
                let (h, shown) = heights.get(key).copied().unwrap_or((0., 0));
                GroupFit {
                    fixed: (h - shown as f32 * row_h).max(0.),
                    rows: *rows,
                }
            })
            .collect();
        drop(heights);
        let room = f32::from(self.first.rows_at.get().size.height)
            + (f32::from(self.first.over.get().size.height) - 8.).max(0.);
        let keep = fit_rows(&groups, row_h, room);
        self.first.keep = order.iter().map(|(k, _)| *k).zip(keep).collect();
    }

    /// How many of a group's `rows` the fit leaves it (None: the group is dropped); its place
    /// in the order is recorded for the next frame's fit.
    fn keep_n(&self, key: &'static str, rows: usize) -> Option<usize> {
        if !self.first.ghost {
            self.first.order.borrow_mut().push((key, rows));
        }
        match self.first.keep.get(key) {
            Some(None) => None,
            Some(Some(n)) => Some((*n).min(rows)),
            None => Some(rows),
        }
    }

    /// Over the box: the folder (its parent dim, its name bright) and branch (`fs-where`).
    fn first_where(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let home = wraithgrid_core::paths::home_dir();
        let label = wraithgrid_core::paths::contract_home(
            &self.setup.cwd.to_string_lossy(),
            &home.to_string_lossy(),
        );
        let name = wraithgrid_core::paths::base_name(&label);
        let parent = label[..label.len() - name.len()].to_string();
        // Moved here: its parent part goes back where the chat came from.
        let back = self
            .first
            .ctx
            .back
            .clone()
            .filter(|b| wraithgrid_core::paths::resolve_user_path(b, &home) != self.setup.cwd);
        let branch = self
            .first
            .facts
            .as_ref()
            .and_then(|(_, f)| f.as_ref())
            .and_then(|f| f.branch.clone())
            .or_else(|| self.meta.get(1).cloned());
        let mono = crate::terminal::mono(cx);
        // ≤600px: 24px in from the sides, no dim parent, the name may shrink (`.fs-leaf`).
        let (narrow, _) = self.first_narrow();
        let leaf_max = self.first_size().width * 0.46;
        div()
            .w_full()
            .max_w(super::prefs::lane_box())
            .min_h(cpx(30.))
            .px(cpx(if narrow { 4. } else { 17. }))
            .pb(cpx(2.))
            .flex()
            .items_center()
            .gap(cpx(7.))
            .text_size(cpx(13.))
            .text_color(theme.muted_foreground)
            .child(icon(Icon::Folder, 14., theme.muted_foreground))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(mono)
                    .map(|d| match back {
                        Some(b) => {
                            let to = b.clone();
                            let short = wraithgrid_core::paths::base_name(&b);
                            d.child(
                                div()
                                    .id("fs-back")
                                    .a11y_button(t!("Back to {short}", short = short))
                                    .min_w_0()
                                    .truncate()
                                    .cursor_pointer()
                                    .hover(|d| d.text_color(theme.foreground).underline())
                                    .child(format!("{short}/"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ChatViewEvent::MoveTo(to.clone()))
                                    })),
                            )
                        }
                        None if !parent.is_empty() && !narrow => {
                            d.child(div().min_w_0().truncate().child(parent))
                        }
                        None => d,
                    })
                    .child(
                        div()
                            .text_color(theme.foreground)
                            .truncate()
                            .map(|d| {
                                if narrow || leaf_max <= 0. {
                                    d.flex_shrink_1().min_w_0()
                                } else {
                                    d.flex_none().max_w(cpx(leaf_max))
                                }
                            })
                            .child(name),
                    ),
            )
            .when_some(branch, |d, b| {
                d.child(
                    div()
                        .ml_2()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(cpx(5.))
                        .text_color(theme.muted_foreground.opacity(0.9))
                        .child(icon(Icon::Branch, 14., theme.muted_foreground))
                        .child(div().min_w_0().truncate().child(b)),
                )
            })
            .into_any_element()
    }

    /// A group's head (`fs-gh`): its words, then its buttons at the right.
    fn fs_head(&self, head: AnyElement, side: Vec<AnyElement>, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .h(cpx(28.))
            .pl(cpx(17.))
            .pr(cpx(9.))
            .flex()
            .items_center()
            .gap(cpx(10.))
            .text_size(cpx(13.))
            .text_color(theme.muted_foreground)
            // The words give way, the buttons stay whole.
            .child(div().flex_1().min_w(px(0.)).truncate().child(head))
            .child(div().flex_none().flex().items_center().children(side))
    }

    fn fs_button(
        &self,
        id: String,
        label: String,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .id(SharedString::from(id))
            .a11y_button(label.clone())
            .py(cpx(3.))
            .px(cpx(8.))
            .rounded(crate::tokens::r2())
            .whitespace_nowrap()
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .child(crate::motion::glow(
                None,
                theme.foreground.opacity(0.055),
                cpx(6.),
            ))
            .hover(|d| d.text_color(theme.foreground))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| on(this, window, cx)))
            .into_any_element()
    }

    /// One row (`fs-r`): icon, name and detail, what it shows at its end and when; on hover
    /// or keyboard focus the end says what a click (or Enter) does.
    #[allow(clippy::too_many_arguments)]
    fn fs_row(
        &self,
        id: String,
        icon_el: AnyElement,
        name: String,
        look: Look,
        detail: Option<String>,
        end: Option<AnyElement>,
        when: String,
        go: (&'static str, Go),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (mu, fg) = (crate::page::pal(cx).mu, theme.foreground);
        let group = SharedString::from(format!("fsr-{id}"));
        let (go_label, action) = go;
        let (focus, focused) = self.fs_key(cx);
        // Typing: the rows step back, unless the keyboard is in them.
        let typing = self.fs_typing(cx) && self.first.at.get().is_none();
        let (narrow, tiny) = self.first_narrow();
        let repo = look == Look::Repo && !narrow;
        let detail = detail.filter(|_| !narrow);
        div()
            .id(SharedString::from(id))
            .group(group.clone())
            .a11y_button(format!("{name}. {go_label}"))
            .when_some(focus, |d, f| {
                d.track_focus(&f)
                    .on_mouse_down(MouseButton::Left, keep_focus)
            })
            .focus_visible(move |s| s.bg(fg.opacity(0.09)).shadow(ring(mu)))
            .w_full()
            .h(cpx(34. * crate::theme::density(cx)))
            .px(cpx(17.))
            .flex()
            .items_center()
            .gap(cpx(11.))
            .rounded(crate::tokens::r3())
            .text_size(cpx(13.))
            .text_color(theme.foreground)
            .cursor_pointer()
            .child(crate::motion::glow(
                None,
                theme.foreground.opacity(0.055),
                cpx(9.),
            ))
            .child(
                div()
                    .flex_none()
                    .w(cpx(16.))
                    .flex()
                    .justify_center()
                    .text_color(theme.muted_foreground)
                    .child(icon_el),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(cpx(if repo { 14. } else { 10. }))
                    .child(
                        div()
                            .min_w(cpx(60.))
                            .truncate()
                            // `.fs-r.repo .fs-m`: names in a 168px column.
                            .map(|d| {
                                if repo {
                                    d.flex_none().w(cpx(REPO_COL))
                                } else {
                                    d.flex_shrink_1()
                                }
                            })
                            // Typing: the rows step back, in quieter colors that still read.
                            .when(!typing, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(typing, |d| d.text_color(theme.muted_foreground))
                            .when(look == Look::Mono, |d| {
                                d.font_family(crate::terminal::mono(cx)).text_size(cpx(13.))
                            })
                            .child(name),
                    )
                    .when_some(detail, |d, t| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(cpx(13.))
                                .text_color(theme.muted_foreground)
                                .child(t),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(cpx(11.))
                    .text_size(cpx(13.))
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap()
                    .relative()
                    // On hover (or focus) the row's end gives way to what a click does.
                    // Cross-faded with opacity: hover must never change display (see
                    // motion.rs's test).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(cpx(11.))
                            .when(focused, |d| d.opacity(0.))
                            .group_hover(group.clone(), |s| s.opacity(0.))
                            .children(end)
                            // ≤400px: no time column (`.fs-w`).
                            .when(!tiny, |d| {
                                d.child(div().w(cpx(44.)).text_right().child(when))
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .opacity(if focused { 1. } else { 0. })
                            .group_hover(group.clone(), |s| s.opacity(1.))
                            .text_color(theme.foreground.opacity(0.75))
                            .child(go_label),
                    ),
            )
            .map(|d| match action {
                Go::Add(text) => d.on_click(
                    cx.listener(move |this, _, window, cx| this.add_text(&text, window, cx)),
                ),
                Go::Do(f) => {
                    d.on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
                }
            })
            .into_any_element()
    }

    /// A sentence's button (`fs-tb`, `solid` for the way on).
    #[allow(clippy::too_many_arguments)]
    fn fs_tb(
        &self,
        id: String,
        label: &str,
        solid: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mu = crate::page::pal(cx).mu;
        let label = label.to_string();
        // A disabled one is no stop on the keyboard's way (`:not(:disabled)`).
        let focus = if enabled { self.fs_key(cx).0 } else { None };
        div()
            .id(SharedString::from(id))
            .a11y_button(label.clone())
            .when_some(focus, |d, f| {
                d.track_focus(&f)
                    .on_mouse_down(MouseButton::Left, keep_focus)
                    .focus_visible(move |s| s.shadow(ring(mu)))
            })
            .h(cpx(30.))
            .px(cpx(11.))
            .flex()
            .items_center()
            .rounded(crate::tokens::r2())
            .text_size(cpx(13.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .map(|d| {
                if solid {
                    d.bg(theme.primary).text_color(theme.primary_foreground)
                } else {
                    d.text_color(theme.muted_foreground)
                }
            })
            .when(enabled, |d| {
                let lit = if solid {
                    theme.primary_hover
                } else {
                    theme.foreground.opacity(0.055)
                };
                d.child(crate::motion::glow(None, lit, crate::tokens::r2()))
            })
            .when(!enabled, |d| d.opacity(0.45))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .when(!solid, |d| d.hover(|d| d.text_color(theme.foreground)))
                    .on_click(cx.listener(move |this, _, window, cx| on(this, window, cx)))
            })
            .child(label)
            .into_any_element()
    }

    /// A sentence over the rows when something needs saying first (`Says`): the worktree
    /// being made, a used-up limit and the way on, or this chat's own worktree.
    fn says(&self, facts: Option<&FolderFacts>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let say = |em: Option<(String, Hsla)>, text: Option<String>, small: String| {
            div()
                .px(cpx(17.))
                .pr(cpx(8.))
                .py(cpx(7.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(cpx(16.))
                .gap_y(cpx(4.))
                .text_size(cpx(13.))
                .text_color(theme.foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w(cpx(200.))
                        .when_some(em, |d, (t, c)| d.child(div().text_color(c).child(t)))
                        .when_some(text, |d, t| d.child(t))
                        .child(
                            div()
                                .text_size(cpx(13.))
                                .text_color(theme.muted_foreground)
                                .child(small),
                        ),
                )
        };
        if let Some(stop) = self.exit.as_ref().filter(|s| s.spawn_error) {
            let name = wraithgrid_core::agent_cli::AgentCli::parse(&self.setup.cli)
                .map_or(t!("The agent"), |c| c.spec().label);
            let why = stop
                .message
                .clone()
                .unwrap_or_else(|| t!("It could not be started on this computer.").into());
            let head = t!("{name} did not start", name = name);
            let small = t!("{why} What you type here is kept.", why = why);
            let path = self.fs_tb(
                "fs-cli-path".into(),
                t!("Choose its path…"),
                false,
                true,
                cx,
                |_, _, cx| cx.emit(ChatViewEvent::ChooseCliPath),
            );
            let retry = self.fs_tb(
                "fs-retry".into(),
                t!("Try again"),
                true,
                true,
                cx,
                |this, _, cx| this.restart(cx),
            );
            return Some(
                div()
                    .id("fs-err")
                    .role(Role::Alert)
                    .aria_label(format!("{head}. {small}"))
                    .child(
                        say(Some((head, theme.danger)), None, small).child(
                            div()
                                .flex_none()
                                .flex()
                                .gap(cpx(4.))
                                .child(path)
                                .child(retry),
                        ),
                    )
                    .into_any_element(),
            );
        }
        if self.first.making {
            return Some(
                say(
                    None,
                    Some(t!("Making the worktree…").into()),
                    t!("Your message is sent as soon as its agent runs.").into(),
                )
                .into_any_element(),
            );
        }
        if let Some(l) = self.first.ctx.limit.clone() {
            let typing = !self.composer.read(cx).value().trim().is_empty();
            let mut small = t!("Back at {day}, in {until}.", day = l.day, until = l.until);
            if let Some((_, name, left)) = &l.to {
                small.push_str(&format!(
                    " {}",
                    t!("{name} has {left}% left.", name = name, left = left)
                ));
            }
            let send = self.fs_tb(
                "fs-send-at".into(),
                &t!("Send at {day}", day = l.day),
                false,
                typing,
                cx,
                |this, window, cx| this.queue(wraithgrid_schedule::SendLater::Reset, window, cx),
            );
            let mut acts = vec![send];
            if let Some((id, name, _)) = l.to {
                acts.push(self.fs_tb(
                    "fs-use-other".into(),
                    &t!("Use {name}", name = name),
                    true,
                    true,
                    cx,
                    move |_, _, cx| cx.emit(ChatViewEvent::ContinueAs(id.clone())),
                ));
            }
            return Some(
                say(
                    Some((
                        t!(
                            "{account} has used its {word} limit",
                            account = l.account,
                            word = l.word
                        ),
                        theme.warning,
                    )),
                    None,
                    small,
                )
                .child(div().flex_none().flex().gap(cpx(4.)).children(acts))
                .into_any_element(),
            );
        }
        if self.first.worktree {
            let branch = facts
                .and_then(|f| f.branch.clone())
                .unwrap_or_else(|| t!("this commit").into());
            let mut small = t!("Made from {branch} when you send.", branch = branch);
            if let Some(o) = self.first.ctx.others.first() {
                small.push_str(&format!(
                    " {}",
                    t!(
                        "{title} keeps working in the folder itself.",
                        title = o.title
                    )
                ));
            }
            if let Some(e) = &self.first.wt_error {
                small.push_str(&format!(" {e}"));
            }
            let undo = self.fs_tb(
                "fs-wt-undo".into(),
                "Undo",
                false,
                true,
                cx,
                |this, _, cx| {
                    this.first.worktree = false;
                    this.first.wt_error = None;
                    cx.notify();
                },
            );
            return Some(
                say(
                    None,
                    Some(t!("This chat gets its own worktree").into()),
                    small,
                )
                .child(undo)
                .into_any_element(),
            );
        }
        None
    }

    /// `+12 −4` in the diff colors.
    fn fs_lines(&self, added: i64, removed: i64, cx: &App) -> AnyElement {
        let ink = crate::theme::diff_ink(cx);
        let (add, del) = plus_minus(added, removed);
        let mono = crate::terminal::mono(cx);
        div()
            .flex()
            .gap(cpx(6.))
            .font_family(mono)
            .text_size(cpx(12.))
            .when(!add.is_empty(), |d| {
                d.child(div().text_color(ink.add).child(add))
            })
            .when(!del.is_empty(), |d| {
                d.child(div().text_color(ink.del).child(del))
            })
            .into_any_element()
    }

    /// The rows under the box (`fs-rows`), group by group. In a low pane only what fits
    /// (`first_fit`); each group is measured as drawn for the next frame's fit.
    fn first_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let pal = crate::page::pal(cx);
        let now = wraithgrid_usage::now_ms();
        // The keyboard's places: which has the focus, counted again as they are drawn.
        if !self.first.ghost {
            let n = self.first.keys.get().min(self.first.focus.borrow().len());
            let at = self.first.focus.borrow()[..n]
                .iter()
                .position(|h| h.is_focused(window));
            self.first.at.set(at);
            self.first.keys.set(0);
            self.first.order.borrow_mut().clear();
        }
        let facts = self.first.facts.as_ref().map(|(_, f)| f.clone());
        let starting = facts.is_none();
        let facts = facts.flatten();
        let mut groups: Vec<(&'static str, usize, AnyElement)> = Vec::new();
        let ctx = self.first.ctx.clone();
        let (worktree, making) = (self.first.worktree, self.first.making);
        if let Some(say) = self.says(facts.as_ref(), cx) {
            if self.keep_n("says", 0).is_some() {
                groups.push(("says", 0, say));
            }
        }
        let others = (!ctx.others.is_empty() && !worktree && !making)
            .then(|| self.keep_n("others", ctx.others.len().min(CHATS)))
            .flatten();
        if let Some(keep) = others {
            let head = self.fs_head(
                t!("Working in this folder now").into_any_element(),
                vec![],
                cx,
            );
            let rows: Vec<AnyElement> = ctx
                .others
                .iter()
                .take(keep)
                .map(|o| {
                    let id = o.id.clone();
                    // `.fs-r.busy`: the logo pops and the state word has the light over it.
                    let busy = crate::motion::sweep(
                        div(),
                        SharedString::from(format!("fs-sweep-{}", o.id)),
                        "working",
                        pal.ok,
                        pal.fa,
                        pal.mu,
                    );
                    self.fs_row(
                        format!("fs-other-{}", o.id),
                        super::working::working_logo(
                            &o.cli,
                            &o.name,
                            SharedString::from(format!("fs-pop-{}", o.id)),
                            cx,
                        ),
                        o.title.clone(),
                        Look::Plain,
                        None,
                        Some(busy),
                        if o.at > 0 {
                            ago(o.at, now)
                        } else {
                            String::new()
                        },
                        (t!("Open"), emit(move || ChatViewEvent::Reveal(id.clone()))),
                        cx,
                    )
                })
                .collect();
            let repo = facts
                .as_ref()
                .is_some_and(|f| f.kind == "repo" && !f.commits.is_empty());
            let words = if ctx.others.len() > 1 {
                t!("These chats would edit the same files.")
            } else {
                t!("Both chats would edit the same files.")
            };
            let line = div()
                .px(cpx(17.))
                .pr(cpx(8.))
                .py(cpx(7.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(cpx(16.))
                .gap_y(cpx(4.))
                .text_size(cpx(13.))
                .text_color(theme.muted_foreground)
                .child(div().flex_1().min_w(cpx(200.)).child(words))
                .when(repo, |d| {
                    d.child(self.fs_tb(
                        "fs-use-wt".into(),
                        t!("Use a separate worktree"),
                        false,
                        true,
                        cx,
                        |this, _, cx| {
                            this.first.worktree = true;
                            cx.notify();
                        },
                    ))
                });
            let n = rows.len();
            groups.push((
                "others",
                n,
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .child(line)
                    .into_any_element(),
            ));
        }
        if let Some(keep) = starting.then(|| self.keep_n("pending", 4)).flatten() {
            // Its place is kept while git is read.
            let bar = |w: Length| {
                div()
                    .h(cpx(8.))
                    .w(w)
                    .rounded(crate::tokens::r1())
                    .bg(theme.foreground.opacity(0.09))
            };
            let dens = crate::theme::density(cx);
            groups.push((
                "pending",
                keep,
                div()
                    .flex()
                    .flex_col()
                    .child(self.fs_head(bar(cpx(150.).into()).into_any_element(), vec![], cx))
                    .children([0.46, 0.78, 0.62, 0.70].into_iter().take(keep).map(|w| {
                        div()
                            .h(cpx(34. * dens))
                            .px(cpx(17.))
                            .flex()
                            .items_center()
                            .gap(cpx(11.))
                            .child(icon(Icon::Folder, 14., theme.muted_foreground))
                            .child(div().flex_1().child(bar(relative(w).into())))
                            .child(bar(cpx(20.).into()))
                    }))
                    .into_any_element(),
            ));
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "folder" && !f.repos.is_empty())
        {
            let n = f.repos.len();
            let all = self.first.all_repos;
            let total = if all { n } else { n.min(SHOWN) };
            if let Some(keep) = self.keep_n("repos", total) {
                let side = (n > SHOWN && !all)
                    .then(|| {
                        self.fs_button(
                            "fs-all-repos".into(),
                            t!("Show all").into(),
                            cx,
                            |this, _, cx| {
                                this.first.all_repos = true;
                                cx.notify();
                            },
                        )
                    })
                    .into_iter()
                    .collect();
                let head = self.fs_head(
                    tn!(
                        n,
                        "{n} repository in this folder",
                        "{n} repositories in this folder"
                    )
                    .into_any_element(),
                    side,
                    cx,
                );
                let rows: Vec<AnyElement> = f
                    .repos
                    .iter()
                    .take(keep)
                    .map(|r| {
                        let end = (r.changed > 0).then(|| {
                            div()
                                .flex()
                                .gap_1()
                                .child(tn!(r.changed, "{n} file", "{n} files"))
                                .child(self.fs_lines(r.added, r.removed, cx))
                                .into_any_element()
                        });
                        let detail = if r.changed > 0 {
                            r.branch.clone().unwrap_or_else(|| t!("detached").into())
                        } else {
                            r.subject.clone()
                        };
                        let to = self.setup.cwd.join(&r.name).to_string_lossy().into_owned();
                        self.fs_row(
                            format!("fs-repo-{}", r.name),
                            icon(Icon::Folder, 14., theme.muted_foreground).into_any_element(),
                            r.name.clone(),
                            Look::Repo,
                            Some(detail),
                            end,
                            if r.time > 0 {
                                ago(r.time, now)
                            } else {
                                String::new()
                            },
                            (
                                t!("Work here"),
                                emit(move || ChatViewEvent::MoveTo(to.clone())),
                            ),
                            cx,
                        )
                    })
                    .collect();
                groups.push((
                    "repos",
                    keep,
                    div()
                        .flex()
                        .flex_col()
                        .child(head)
                        .children(rows)
                        .into_any_element(),
                ));
            }
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "repo" && !f.files.is_empty())
        {
            let all = self.first.all_files;
            let total = if all {
                f.files.len()
            } else {
                f.files.len().min(FILES)
            };
            if let Some(keep) = self.keep_n("files", total) {
                let mut side = Vec::new();
                if f.files.len() > FILES && !all {
                    let label = if f.changed > f.files.len() {
                        t!("Show all first {files}", files = f.files.len())
                    } else {
                        t!("Show all {files}", files = f.files.len())
                    };
                    side.push(
                        self.fs_button("fs-all-files".into(), label, cx, |this, _, cx| {
                            this.first.all_files = true;
                            cx.notify();
                        }),
                    );
                }
                side.push(self.fs_button(
                    "fs-review".into(),
                    t!("Review").into(),
                    cx,
                    |this, w, cx| this.add_text(REVIEW, w, cx),
                ));
                side.push(self.fs_button(
                    "fs-commit".into(),
                    t!("Commit").into(),
                    cx,
                    |this, w, cx| this.add_text(COMMIT, w, cx),
                ));
                let head = self.fs_head(
                    div()
                        .flex()
                        .items_center()
                        .gap(cpx(6.))
                        .child(t!("Not committed"))
                        .child(self.fs_lines(f.added, f.removed, cx))
                        .into_any_element(),
                    side,
                    cx,
                );
                let rows: Vec<AnyElement> = f
                    .files
                    .iter()
                    .take(keep)
                    .map(|file| {
                        let word = status_word(&file.status);
                        let letter = div()
                            .id(SharedString::from(format!("fs-let-{}", file.path)))
                            .tooltip(move |window, cx| crate::tooltip::tip(word).build(window, cx))
                            .font_family(crate::terminal::mono(cx))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(cpx(12.))
                            .text_color(theme.warning)
                            .child(file.status.clone())
                            .into_any_element();
                        self.fs_row(
                            format!("fs-file-{}", file.path),
                            letter,
                            file.path.clone(),
                            Look::Mono,
                            None,
                            Some(self.fs_lines(file.added, file.removed, cx)),
                            String::new(),
                            (t!("Add to message"), Go::Add(file_mention(&file.path))),
                            cx,
                        )
                    })
                    .collect();
                groups.push((
                    "files",
                    keep,
                    div()
                        .flex()
                        .flex_col()
                        .child(head)
                        .children(rows)
                        .into_any_element(),
                ));
            }
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "repo" && !f.commits.is_empty())
        {
            let total = if f.files.is_empty() {
                f.commits.len()
            } else {
                f.commits.len().min(2)
            };
            if let Some(keep) = self.keep_n("commits", total) {
                let head = self.fs_head(t!("Latest commits").into_any_element(), vec![], cx);
                let rows: Vec<AnyElement> = f
                    .commits
                    .iter()
                    .take(keep)
                    .map(|c| {
                        let sha = div()
                            .font_family(crate::terminal::mono(cx))
                            .text_size(cpx(12.))
                            .child(c.sha.clone())
                            .into_any_element();
                        self.fs_row(
                            format!("fs-commit-{}", c.sha),
                            icon(Icon::Commit, 14., theme.muted_foreground).into_any_element(),
                            c.subject.clone(),
                            Look::Plain,
                            None,
                            Some(sha),
                            if c.time > 0 {
                                ago(c.time, now)
                            } else {
                                String::new()
                            },
                            // Its id only: a subject is text from others and never goes into a
                            // prompt.
                            (t!("Add to message"), Go::Add(format!("{} ", c.sha))),
                            cx,
                        )
                    })
                    .collect();
                groups.push((
                    "commits",
                    keep,
                    div()
                        .flex()
                        .flex_col()
                        .child(head)
                        .children(rows)
                        .into_any_element(),
                ));
            }
        }
        let empty = facts
            .as_ref()
            .is_some_and(|f| f.kind == "empty")
            .then(|| self.keep_n("empty", 3))
            .flatten();
        if let Some(keep) = empty {
            let head = self.fs_head(t!("This folder is empty").into_any_element(), vec![], cx);
            let mut rows = Vec::new();
            if keep > 0 {
                rows.push(self.fs_row(
                    "fs-new-project".into(),
                    icon(Icon::File, 14., theme.muted_foreground).into_any_element(),
                    t!("Set up a new project").into(),
                    Look::Plain,
                    Some(t!("Say what it should do; the stack is picked with you").into()),
                    None,
                    String::new(),
                    (t!("Add to message"), Go::Add(NEW_PROJECT.into())),
                    cx,
                ));
            }
            if keep > 1 {
                rows.push(self.fs_row(
                    "fs-clone".into(),
                    icon(Icon::Branch, 14., theme.muted_foreground).into_any_element(),
                    t!("Clone a repository…").into(),
                    Look::Plain,
                    Some(t!("As a project of its own").into()),
                    None,
                    String::new(),
                    (t!("Open"), emit(|| ChatViewEvent::CloneRepo)),
                    cx,
                ));
            }
            if keep > 2 {
                rows.push(self.fs_row(
                    "fs-other-folder".into(),
                    icon(Icon::Folder, 14., theme.muted_foreground).into_any_element(),
                    t!("Choose another folder…").into(),
                    Look::Plain,
                    None,
                    None,
                    String::new(),
                    (t!("Open"), emit(|| ChatViewEvent::ChooseFolder)),
                    cx,
                ));
            }
            groups.push((
                "empty",
                keep,
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            ));
        }
        let earlier = (!ctx.earlier.is_empty())
            .then(|| self.keep_n("earlier", ctx.earlier.len().min(CHATS)))
            .flatten();
        if let Some(keep) = earlier {
            let ws = ctx.ws_id.clone();
            let side = vec![self.fs_button(
                "fs-all-chats".into(),
                t!("All chats").into(),
                cx,
                move |_, _, cx| cx.emit(ChatViewEvent::OpenProject(ws.clone())),
            )];
            let head = self.fs_head(t!("Earlier chats here").into_any_element(), side, cx);
            let rows: Vec<AnyElement> = ctx
                .earlier
                .iter()
                .take(keep)
                .map(|h| {
                    let (ws, id) = (ctx.ws_id.clone(), h.id.clone());
                    self.fs_row(
                        format!("fs-earlier-{}", h.id),
                        crate::shell::provider_mark(&h.cli, &h.name, 15., cx),
                        h.title.clone(),
                        Look::Plain,
                        None,
                        None,
                        ago(h.at, now),
                        (
                            t!("Reopen"),
                            emit(move || ChatViewEvent::Reopen(ws.clone(), id.clone())),
                        ),
                        cx,
                    )
                })
                .collect();
            groups.push((
                "earlier",
                keep,
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            ));
        }
        let starters = starters_for(facts.as_ref());
        if !starters.is_empty() && !starting && self.keep_n("starters", 0).is_some() {
            // Typing: the starters step aside.
            let typing = self.fs_typing(cx);
            let (mu, fg) = (pal.mu, theme.foreground);
            let buttons: Vec<AnyElement> = starters
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let text = s.text;
                    // Hidden while typing: no stop for the keyboard either.
                    let focus = if typing { None } else { self.fs_key(cx).0 };
                    div()
                        .id(SharedString::from(format!("fs-st-{i}")))
                        .a11y_button(tr(s.label))
                        .when_some(focus, |d, f| {
                            d.track_focus(&f)
                                .on_mouse_down(MouseButton::Left, keep_focus)
                        })
                        // `.fs-start button:focus-visible`: as on hover.
                        .focus_visible(move |st| {
                            st.bg(fg.opacity(0.055)).text_color(fg).shadow(ring(mu))
                        })
                        .py(cpx(5.))
                        .px(cpx(8.))
                        .rounded(crate::tokens::r2())
                        .text_size(cpx(13.))
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            theme.foreground.opacity(0.055),
                            cpx(7.),
                        ))
                        .hover(|d| d.text_color(theme.foreground))
                        .tooltip(move |window, cx| crate::tooltip::tip(text).build(window, cx))
                        .child(tr(s.label))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.add_text(text, window, cx)),
                        )
                        .into_any_element()
                })
                .collect();
            groups.push((
                "starters",
                0,
                div()
                    .id("fs-start")
                    .role(Role::Group)
                    .aria_label(t!("Start with"))
                    .px(cpx(9.))
                    .flex()
                    .flex_wrap()
                    .gap_x(cpx(4.))
                    .gap_y(cpx(2.))
                    .when(typing, |d| d.invisible())
                    .children(buttons)
                    .into_any_element(),
            ));
        }
        // Groups apart by one inset hairline. Each is measured with its rows for the fit.
        let n = groups.len();
        let ghost = self.first.ghost;
        let heights = self.first.heights.clone();
        let me = cx.entity_id();
        div()
            .w_full()
            .max_w(super::prefs::lane_box())
            .flex()
            .flex_col()
            .children(groups.into_iter().enumerate().map(|(i, (key, shown, g))| {
                let heights = heights.clone();
                // The hairline's 10px over the group counts as the group's.
                let over = if i > 0 { 10. } else { 0. };
                div()
                    .relative()
                    .when(i > 0, |d| {
                        d.mt(cpx(10.)).pt(cpx(10.)).child(
                            div()
                                .absolute()
                                .top_0()
                                .left(cpx(17.))
                                .right(cpx(17.))
                                .h(px(1.))
                                .bg(theme.border.opacity(0.7)),
                        )
                    })
                    .child(g)
                    .when(!ghost, |d| {
                        d.child(
                            canvas(
                                move |b, _, cx| {
                                    let h = f32::from(b.size.height) + over;
                                    let mut map = heights.borrow_mut();
                                    let was = map.insert(key, (h, shown));
                                    if was.is_none_or(|(w, s)| (w - h).abs() > 0.5 || s != shown) {
                                        cx.defer(move |cx| cx.notify(me));
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .into_any_element()
            }))
            .when(n == 0, |d| d.min_h(px(1.)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn worktree_branches_are_named_after_the_first_words() {
        assert_eq!(
            chat_slug("Fix the login page on Safari please"),
            "fix-the-login-page-on"
        );
        assert_eq!(
            chat_slug("internationalization localization x"),
            "internationalization-loc"
        );
        assert_eq!(chat_slug("  "), "chat");
        assert_eq!(chat_slug("???"), "chat");
        assert_eq!(chat_slug("add_tests now"), "add-tests-now");
    }

    #[test]
    fn rows_add_after_what_is_typed() {
        assert_eq!(add_to_draft("", "@a.ts "), "@a.ts ");
        assert_eq!(add_to_draft("look at", "@a.ts "), "look at @a.ts ");
        assert_eq!(add_to_draft("look at ", "@a.ts "), "look at @a.ts ");
        assert_eq!(file_mention("src/a.ts"), "@src/a.ts ");
        assert_eq!(file_mention("my file.ts"), "\"my file.ts\" ");
        assert_eq!(status_word("?"), "New");
    }

    #[test]
    fn a_low_pane_drops_rows_from_the_end() {
        let g = |fixed: f32, rows: usize| GroupFit { fixed, rows };
        // Room for everything: all of it.
        let groups = [g(28., 3), g(48., 2), g(30., 0)];
        assert_eq!(fit_rows(&groups, 34., 1000.), [Some(3), Some(2), Some(0)]);
        // 28+102 + 48+68 + 30 = 276. 20px short: the starters (no rows) go whole.
        assert_eq!(fit_rows(&groups, 34., 256.), [Some(3), Some(2), None]);
        // 40px short: the starters, then one row of the group before.
        assert_eq!(fit_rows(&groups, 34., 236.), [Some(3), Some(1), None]);
        // A group left with no row goes, head and all.
        assert_eq!(fit_rows(&groups, 34., 196.), [Some(3), None, None]);
        assert_eq!(fit_rows(&groups, 34., 100.), [Some(2), None, None]);
        // Nothing fits: nothing is drawn.
        assert_eq!(fit_rows(&groups, 34., 0.), [None, None, None]);
        assert!(fit_rows(&[], 34., 0.).is_empty());
    }

    #[test]
    fn starters_follow_the_folder() {
        let mut f = FolderFacts::none();
        assert_eq!(starters_for(None).len(), PLAIN.len());
        f.kind = "repo".into();
        assert_eq!(starters_for(Some(&f))[0].label, "Explain this repo");
        f.kind = "empty".into();
        assert!(starters_for(Some(&f)).is_empty());
        f.kind = "folder".into();
        assert_eq!(starters_for(Some(&f))[0].label, "Explain this folder");
    }
}
