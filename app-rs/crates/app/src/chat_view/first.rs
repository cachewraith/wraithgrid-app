//! A new chat's first screen (#176; `FirstScreen.tsx`, `lib/first-screen.ts`, `first.css`):
//! the box about a fifth down, the folder and branch over it, and under it what the folder
//! offers: its uncommitted files (Review, Commit), the latest commits, the repositories inside
//! it, or a start for an empty one; then a few starters. Nothing here sends: a row adds to the
//! box. Read once from git when the screen opens, off the UI thread.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_git::{FolderFacts, GitCli};

use super::working::{icon, Icon};
use super::{ChatView, ChatViewEvent, CHAT_COL};
use crate::a11y::A11y as _;

/// Repositories, earlier/other chats and files shown before Show all.
const SHOWN: usize = 4;
const CHATS: usize = 3;
const FILES: usize = 6;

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
        label: "Explain this repo",
        text: "Explain how this repo is put together: its folders, how they fit, and where to start reading.",
    },
    Starter {
        label: "Fix a bug…",
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: "Write tests…",
        text: "Write tests for ",
    },
    Starter {
        label: "Plan a change…",
        text: "Plan this change before touching any file: ",
    },
];
const ACROSS: &[Starter] = &[
    Starter {
        label: "Explain how these repos fit",
        text: "Explain how the repositories in this folder fit together and which one to open for what.",
    },
    Starter {
        label: "Fix a bug…",
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: "Change across repos…",
        text: "Make this change in every repository it touches: ",
    },
];
const PLAIN: &[Starter] = &[
    Starter {
        label: "Explain this folder",
        text: "Explain what is in this folder and how it fits together.",
    },
    Starter {
        label: "Fix a bug…",
        text: "Find and fix this bug. What happens: ",
    },
    Starter {
        label: "Plan a change…",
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
        "M" => "Modified",
        "A" => "Added",
        "D" => "Deleted",
        "R" => "Renamed",
        "T" => "Type changed",
        "U" => "In conflict",
        "?" => "New",
        _ => "Changed",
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
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

/// The folder's git facts as read for a folder (None while read; Some(None): nothing to say).
#[derive(Default)]
pub(super) struct FirstState {
    facts: Option<(PathBuf, Option<FolderFacts>)>,
    reading: Option<(PathBuf, Task<()>)>,
    all_files: bool,
    all_repos: bool,
    /// The box is three lines tall on the first screen (`min-height: 74px`).
    tall: bool,
    ctx: FirstCtx,
    /// "Use a separate worktree": the first message makes one, then goes there.
    worktree: bool,
    making: bool,
    wt_error: Option<String>,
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
        let first = self.thread.items.is_empty() && !collapsed;
        if self.first.tall != first {
            self.first.tall = first;
            let min = if first { 3 } else { 1 };
            self.composer
                .update(cx, |c, cx| c.set_auto_grow(min, 10, cx));
        }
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
    /// rows.
    pub(super) fn first_screen(
        &mut self,
        root: Div,
        footer: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.read_facts(cx);
        let _ = window;
        let where_line = self.first_where(cx);
        let rows = self.first_rows(cx);
        root.child(div().flex_basis(relative(0.17)).flex_shrink_1())
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px_5()
                    .child(where_line),
            )
            .child(footer.pb_0())
            .child(
                div()
                    .id(SharedString::from(format!("fs-rows-{}", self.pane_id)))
                    .flex_1()
                    .min_h_0()
                    // 22px under the box (`.fs-rows`), of which the box's own 16px bottom
                    // padding is already drawn.
                    .mt(px(6.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .px_5()
                            .pb(px(14.))
                            .child(rows),
                    ),
            )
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
        div()
            .w_full()
            .max_w(px(CHAT_COL))
            .min_h(px(30.))
            .px(px(17.))
            .pb(px(2.))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(12.5))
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
                                    .a11y_button(format!("Back to {short}"))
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
                        None if !parent.is_empty() => {
                            d.child(div().min_w_0().truncate().child(parent))
                        }
                        None => d,
                    })
                    .child(div().flex_none().text_color(theme.foreground).child(name)),
            )
            .when_some(branch, |d, b| {
                d.child(
                    div()
                        .ml_2()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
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
            .h(px(28.))
            .pl(px(17.))
            .pr(px(9.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(px(12.5))
            .text_color(theme.muted_foreground)
            .child(head)
            .child(div().flex_1())
            .children(side)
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
            .py(px(3.))
            .px(px(8.))
            .rounded(px(6.))
            .whitespace_nowrap()
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(|d| {
                d.bg(theme.foreground.opacity(0.055))
                    .text_color(theme.foreground)
            })
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| on(this, window, cx)))
            .into_any_element()
    }

    /// One row (`fs-r`): icon, name and detail, what it shows at its end and when; on hover
    /// the end says what a click does.
    #[allow(clippy::too_many_arguments)]
    fn fs_row(
        &self,
        id: String,
        icon_el: AnyElement,
        name: String,
        mono: bool,
        detail: Option<String>,
        end: Option<AnyElement>,
        when: String,
        go: (&'static str, Go),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let group = SharedString::from(format!("fsr-{id}"));
        let (go_label, action) = go;
        let typing = !self.composer.read(cx).value().trim().is_empty();
        let clickable = true;
        div()
            .id(SharedString::from(id))
            .group(group.clone())
            .when(clickable, |d| d.a11y_button(format!("{name}. {go_label}")))
            .w_full()
            .h(px(34. * crate::theme::density(cx)))
            .px(px(17.))
            .flex()
            .items_center()
            .gap(px(11.))
            .rounded(px(9.))
            .text_size(px(13.5))
            .text_color(theme.foreground)
            .when(clickable, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(theme.foreground.opacity(0.055)))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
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
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_1()
                            .min_w(px(60.))
                            .truncate()
                            // Typing: the rows step back, in quieter colors that still read.
                            .when(!typing, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(typing, |d| d.text_color(theme.muted_foreground))
                            .when(mono, |d| {
                                d.font_family(crate::terminal::mono(cx)).text_size(px(12.5))
                            })
                            .child(name),
                    )
                    .when_some(detail, |d, t| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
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
                    .gap(px(11.))
                    .text_size(px(12.5))
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap()
                    .relative()
                    // On hover the row's end gives way to what a click does. Cross-faded with
                    // opacity: hover must never change display (see motion.rs's test).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(11.))
                            .when(clickable, |d| {
                                d.group_hover(group.clone(), |s| s.opacity(0.))
                            })
                            .children(end)
                            .child(div().w(px(44.)).text_right().child(when)),
                    )
                    .when(clickable, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .opacity(0.)
                                .group_hover(group.clone(), |s| s.opacity(1.))
                                .text_color(theme.foreground.opacity(0.75))
                                .child(go_label),
                        )
                    }),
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
        let label = label.to_string();
        div()
            .id(SharedString::from(id))
            .a11y_button(label.clone())
            .h(px(30.))
            .px(px(11.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .map(|d| {
                if solid {
                    d.bg(theme.primary).text_color(theme.primary_foreground)
                } else {
                    d.text_color(theme.muted_foreground)
                }
            })
            .when(!enabled, |d| d.opacity(0.45))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(move |d| {
                        if solid {
                            d.bg(theme.primary_hover)
                        } else {
                            d.bg(theme.foreground.opacity(0.055))
                                .text_color(theme.foreground)
                        }
                    })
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
                .px(px(17.))
                .pr(px(8.))
                .py(px(7.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(16.))
                .gap_y(px(4.))
                .text_size(px(13.5))
                .text_color(theme.foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.))
                        .when_some(em, |d, (t, c)| d.child(div().text_color(c).child(t)))
                        .when_some(text, |d, t| d.child(t))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme.muted_foreground)
                                .child(small),
                        ),
                )
        };
        if self.first.making {
            return Some(
                say(
                    None,
                    Some("Making the worktree…".into()),
                    "Your message is sent as soon as its agent runs.".into(),
                )
                .into_any_element(),
            );
        }
        if let Some(l) = self.first.ctx.limit.clone() {
            let typing = !self.composer.read(cx).value().trim().is_empty();
            let mut small = format!("Back at {}, in {}.", l.day, l.until);
            if let Some((_, name, left)) = &l.to {
                small.push_str(&format!(" {name} has {left}% left."));
            }
            let send = self.fs_tb(
                "fs-send-at".into(),
                &format!("Send at {}", l.day),
                false,
                typing,
                cx,
                |this, window, cx| this.queue(wraithgrid_schedule::SendLater::Reset, window, cx),
            );
            let mut acts = vec![send];
            if let Some((id, name, _)) = l.to {
                acts.push(self.fs_tb(
                    "fs-use-other".into(),
                    &format!("Use {name}"),
                    true,
                    true,
                    cx,
                    move |_, _, cx| cx.emit(ChatViewEvent::ContinueAs(id.clone())),
                ));
            }
            return Some(
                say(
                    Some((
                        format!("{} has used its {} limit", l.account, l.word),
                        theme.warning,
                    )),
                    None,
                    small,
                )
                .child(div().flex_none().flex().gap(px(4.)).children(acts))
                .into_any_element(),
            );
        }
        if self.first.worktree {
            let branch = facts
                .and_then(|f| f.branch.clone())
                .unwrap_or_else(|| "this commit".into());
            let mut small = format!("Made from {branch} when you send.");
            if let Some(o) = self.first.ctx.others.first() {
                small.push_str(&format!(" {} keeps working in the folder itself.", o.title));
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
                say(None, Some("This chat gets its own worktree".into()), small)
                    .child(undo)
                    .into_any_element(),
            );
        }
        None
    }

    /// `+12 −4` in the diff colors.
    fn fs_lines(&self, added: i64, removed: i64, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (add, del) = plus_minus(added, removed);
        let mono = crate::terminal::mono(cx);
        div()
            .flex()
            .gap(px(6.))
            .font_family(mono)
            .text_size(px(12.))
            .when(!add.is_empty(), |d| {
                d.child(div().text_color(theme.success).child(add))
            })
            .when(!del.is_empty(), |d| {
                d.child(div().text_color(theme.danger).child(del))
            })
            .into_any_element()
    }

    /// The rows under the box (`fs-rows`), group by group.
    fn first_rows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let now = wraithgrid_usage::now_ms();
        let facts = self.first.facts.as_ref().map(|(_, f)| f.clone());
        let starting = facts.is_none();
        let facts = facts.flatten();
        let mut groups: Vec<AnyElement> = Vec::new();
        let ctx = self.first.ctx.clone();
        let (worktree, making) = (self.first.worktree, self.first.making);
        if let Some(say) = self.says(facts.as_ref(), cx) {
            groups.push(say);
        }
        if !ctx.others.is_empty() && !worktree && !making {
            let head = self.fs_head("Working in this folder now".into_any_element(), vec![], cx);
            let rows: Vec<AnyElement> = ctx
                .others
                .iter()
                .take(CHATS)
                .map(|o| {
                    let id = o.id.clone();
                    let busy = div()
                        .text_color(theme.foreground.opacity(0.75))
                        .child("working")
                        .into_any_element();
                    self.fs_row(
                        format!("fs-other-{}", o.id),
                        crate::shell::provider_mark(&o.cli, &o.name, 15., cx),
                        o.title.clone(),
                        false,
                        None,
                        Some(busy),
                        if o.at > 0 {
                            ago(o.at, now)
                        } else {
                            String::new()
                        },
                        ("Open", emit(move || ChatViewEvent::Reveal(id.clone()))),
                        cx,
                    )
                })
                .collect();
            let repo = facts
                .as_ref()
                .is_some_and(|f| f.kind == "repo" && !f.commits.is_empty());
            let words = if ctx.others.len() > 1 {
                "These chats would edit the same files."
            } else {
                "Both chats would edit the same files."
            };
            let line = div()
                .px(px(17.))
                .pr(px(8.))
                .py(px(7.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(16.))
                .gap_y(px(4.))
                .text_size(px(13.5))
                .text_color(theme.muted_foreground)
                .child(div().flex_1().min_w(px(200.)).child(words))
                .when(repo, |d| {
                    d.child(self.fs_tb(
                        "fs-use-wt".into(),
                        "Use a separate worktree",
                        false,
                        true,
                        cx,
                        |this, _, cx| {
                            this.first.worktree = true;
                            cx.notify();
                        },
                    ))
                });
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .child(line)
                    .into_any_element(),
            );
        }
        if starting {
            // Its place is kept while git is read.
            let bar = |w: Length| {
                div()
                    .h(px(8.))
                    .w(w)
                    .rounded(px(4.))
                    .bg(theme.foreground.opacity(0.09))
            };
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(self.fs_head(bar(px(150.).into()).into_any_element(), vec![], cx))
                    .children([0.46, 0.78, 0.62, 0.70].map(|w| {
                        div()
                            .h(px(34.))
                            .px(px(17.))
                            .flex()
                            .items_center()
                            .gap(px(11.))
                            .child(icon(Icon::Folder, 14., theme.muted_foreground))
                            .child(div().flex_1().child(bar(relative(w).into())))
                            .child(bar(px(20.).into()))
                    }))
                    .into_any_element(),
            );
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "folder" && !f.repos.is_empty())
        {
            let n = f.repos.len();
            let all = self.first.all_repos;
            let side = (n > SHOWN && !all)
                .then(|| {
                    self.fs_button(
                        "fs-all-repos".into(),
                        "Show all".into(),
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
                format!(
                    "{n} {} in this folder",
                    if n == 1 { "repository" } else { "repositories" }
                )
                .into_any_element(),
                side,
                cx,
            );
            let rows: Vec<AnyElement> = f
                .repos
                .iter()
                .take(if all { n } else { SHOWN })
                .map(|r| {
                    let end = (r.changed > 0).then(|| {
                        div()
                            .flex()
                            .gap_1()
                            .child(format!(
                                "{} {}",
                                r.changed,
                                if r.changed == 1 { "file" } else { "files" }
                            ))
                            .child(self.fs_lines(r.added, r.removed, cx))
                            .into_any_element()
                    });
                    let detail = if r.changed > 0 {
                        r.branch.clone().unwrap_or_else(|| "detached".into())
                    } else {
                        r.subject.clone()
                    };
                    let to = self.setup.cwd.join(&r.name).to_string_lossy().into_owned();
                    self.fs_row(
                        format!("fs-repo-{}", r.name),
                        icon(Icon::Folder, 14., theme.muted_foreground).into_any_element(),
                        r.name.clone(),
                        false,
                        Some(detail),
                        end,
                        if r.time > 0 {
                            ago(r.time, now)
                        } else {
                            String::new()
                        },
                        ("Work here", emit(move || ChatViewEvent::MoveTo(to.clone()))),
                        cx,
                    )
                })
                .collect();
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            );
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "repo" && !f.files.is_empty())
        {
            let all = self.first.all_files;
            let mut side = Vec::new();
            if f.files.len() > FILES && !all {
                let label = if f.changed > f.files.len() {
                    format!("Show all first {}", f.files.len())
                } else {
                    format!("Show all {}", f.files.len())
                };
                side.push(
                    self.fs_button("fs-all-files".into(), label, cx, |this, _, cx| {
                        this.first.all_files = true;
                        cx.notify();
                    }),
                );
            }
            side.push(
                self.fs_button("fs-review".into(), "Review".into(), cx, |this, w, cx| {
                    this.add_text(REVIEW, w, cx)
                }),
            );
            side.push(
                self.fs_button("fs-commit".into(), "Commit".into(), cx, |this, w, cx| {
                    this.add_text(COMMIT, w, cx)
                }),
            );
            let head = self.fs_head(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child("Not committed")
                    .child(self.fs_lines(f.added, f.removed, cx))
                    .into_any_element(),
                side,
                cx,
            );
            let rows: Vec<AnyElement> = f
                .files
                .iter()
                .take(if all { f.files.len() } else { FILES })
                .map(|file| {
                    let word = status_word(&file.status);
                    let letter = div()
                        .id(SharedString::from(format!("fs-let-{}", file.path)))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(word).build(window, cx)
                        })
                        .font_family(crate::terminal::mono(cx))
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(12.))
                        .text_color(theme.warning)
                        .child(file.status.clone())
                        .into_any_element();
                    self.fs_row(
                        format!("fs-file-{}", file.path),
                        letter,
                        file.path.clone(),
                        true,
                        None,
                        Some(self.fs_lines(file.added, file.removed, cx)),
                        String::new(),
                        ("Add to message", Go::Add(file_mention(&file.path))),
                        cx,
                    )
                })
                .collect();
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            );
        }
        if let Some(f) = facts
            .as_ref()
            .filter(|f| f.kind == "repo" && !f.commits.is_empty())
        {
            let take = if f.files.is_empty() {
                f.commits.len()
            } else {
                2
            };
            let head = self.fs_head("Latest commits".into_any_element(), vec![], cx);
            let rows: Vec<AnyElement> = f
                .commits
                .iter()
                .take(take)
                .map(|c| {
                    let sha = div()
                        .font_family(crate::terminal::mono(cx))
                        .text_size(px(12.))
                        .child(c.sha.clone())
                        .into_any_element();
                    self.fs_row(
                        format!("fs-commit-{}", c.sha),
                        icon(Icon::Commit, 14., theme.muted_foreground).into_any_element(),
                        c.subject.clone(),
                        false,
                        None,
                        Some(sha),
                        if c.time > 0 {
                            ago(c.time, now)
                        } else {
                            String::new()
                        },
                        // Its id only: a subject is text from others and never goes into a prompt.
                        ("Add to message", Go::Add(format!("{} ", c.sha))),
                        cx,
                    )
                })
                .collect();
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            );
        }
        if facts.as_ref().is_some_and(|f| f.kind == "empty") {
            let head = self.fs_head("This folder is empty".into_any_element(), vec![], cx);
            let row = self.fs_row(
                "fs-new-project".into(),
                icon(Icon::File, 14., theme.muted_foreground).into_any_element(),
                "Set up a new project".into(),
                false,
                Some("Say what it should do; the stack is picked with you".into()),
                None,
                String::new(),
                ("Add to message", Go::Add(NEW_PROJECT.into())),
                cx,
            );
            let clone = self.fs_row(
                "fs-clone".into(),
                icon(Icon::Branch, 14., theme.muted_foreground).into_any_element(),
                "Clone a repository…".into(),
                false,
                Some("As a project of its own".into()),
                None,
                String::new(),
                ("Open", emit(|| ChatViewEvent::CloneRepo)),
                cx,
            );
            let other = self.fs_row(
                "fs-other-folder".into(),
                icon(Icon::Folder, 14., theme.muted_foreground).into_any_element(),
                "Choose another folder…".into(),
                false,
                None,
                None,
                String::new(),
                ("Open", emit(|| ChatViewEvent::ChooseFolder)),
                cx,
            );
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .child(row)
                    .child(clone)
                    .child(other)
                    .into_any_element(),
            );
        }
        if !ctx.earlier.is_empty() {
            let ws = ctx.ws_id.clone();
            let side = vec![self.fs_button(
                "fs-all-chats".into(),
                "All chats".into(),
                cx,
                move |_, _, cx| cx.emit(ChatViewEvent::OpenProject(ws.clone())),
            )];
            let head = self.fs_head("Earlier chats here".into_any_element(), side, cx);
            let rows: Vec<AnyElement> = ctx
                .earlier
                .iter()
                .take(CHATS)
                .map(|h| {
                    let (ws, id) = (ctx.ws_id.clone(), h.id.clone());
                    self.fs_row(
                        format!("fs-earlier-{}", h.id),
                        crate::shell::provider_mark(&h.cli, &h.name, 15., cx),
                        h.title.clone(),
                        false,
                        None,
                        None,
                        ago(h.at, now),
                        (
                            "Reopen",
                            emit(move || ChatViewEvent::Reopen(ws.clone(), id.clone())),
                        ),
                        cx,
                    )
                })
                .collect();
            groups.push(
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .children(rows)
                    .into_any_element(),
            );
        }
        let starters = starters_for(facts.as_ref());
        if !starters.is_empty() && !starting {
            // Typing: the starters step aside.
            let typing = !self.composer.read(cx).value().trim().is_empty();
            groups.push(
                div()
                    .id("fs-start")
                    .role(Role::Group)
                    .aria_label("Start with")
                    .px(px(9.))
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .gap_y(px(2.))
                    .when(typing, |d| d.invisible())
                    .children(starters.iter().enumerate().map(|(i, s)| {
                        let text = s.text;
                        div()
                            .id(SharedString::from(format!("fs-st-{i}")))
                            .a11y_button(s.label)
                            .py(px(5.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .cursor_pointer()
                            .hover(|d| {
                                d.bg(theme.foreground.opacity(0.055))
                                    .text_color(theme.foreground)
                            })
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                            })
                            .child(s.label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add_text(text, window, cx)
                            }))
                    }))
                    .into_any_element(),
            );
        }
        // Groups apart by one inset hairline.
        let n = groups.len();
        div()
            .w_full()
            .max_w(px(CHAT_COL))
            .flex()
            .flex_col()
            .children(groups.into_iter().enumerate().map(|(i, g)| {
                div()
                    .relative()
                    .when(i > 0, |d| {
                        d.mt(px(10.)).pt(px(10.)).child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(17.))
                                .right(px(17.))
                                .h(px(1.))
                                .bg(theme.border.opacity(0.7)),
                        )
                    })
                    .child(g)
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
