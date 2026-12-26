//! The Changes panel's Tasks tab (#276): GitHub issues (through the user's `gh`), Linear and
//! Jira in one list, with a source, a search, a status and Assigned to me; one issue with its
//! comments; and a chat started from it, here or on a branch of its own, the issue in its box
//! and never sent. A tracker is asked only while the tab is open, when the choice changes, and
//! on Refresh. The clients and the common model are `wraithgrid-tasks`; Settings → Integrations
//! (`integrations_row.rs`) connects them.
//!
//! Titles, descriptions and comments are other people's words: shown, never acted on. Links
//! open in the browser.

use crate::tokens::cpx;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_core::task_link::{TaskScope, TaskSource};
use wraithgrid_git::{GhState, GitCli};
use wraithgrid_tasks::{
    branch, gh_note, matching, merged, prompt, Comment, Connection, Fail, Filter, Github,
    Integrations, Query, Row, Stage, Task as Issue, Tracker as _,
};

use super::review::{gh, meta_line, section};
use super::ui::{self, z, Btn, Pal};
use super::{now_ms, ChangesPanel};
use crate::shell::tasks::TaskChat;

/// Typing in the search asks Linear and Jira once it has rested this long.
const REST: Duration = Duration::from_millis(400);

const FILTERS: [(Filter, &str); 3] = [
    (Filter::Open, mark!("Open")),
    (Filter::Doing, mark!("In progress")),
    (Filter::Done, mark!("Done")),
];

/// How often Settings → Integrations changed the connections: the list reads them again.
#[derive(Default)]
pub struct Connected(pub u64);
impl Global for Connected {}

/// An answer that stays on screen while a newer one loads.
struct Slot<T> {
    key: String,
    busy: bool,
    value: Option<T>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot {
            key: String::new(),
            busy: false,
            value: None,
        }
    }
}

/// What picking a row of one of the list's choices does.
type Pick = Rc<dyn Fn(&mut ChangesPanel, &mut Context<ChangesPanel>)>;

pub struct Tasks {
    connections: Slot<Vec<Connection>>,
    lists: HashMap<TaskSource, Slot<Result<Vec<Row>, String>>>,
    scopes: HashMap<TaskSource, Slot<Result<Vec<TaskScope>, String>>>,
    issue: Slot<Result<Issue, String>>,
    /// None: every source.
    source: Option<TaskSource>,
    filter: Filter,
    mine: bool,
    query: Entity<InputState>,
    /// The search as the trackers were asked it.
    asked: String,
    rest: Option<Task<()>>,
    open: Option<(TaskSource, String)>,
    /// A worktree is being made for a chat.
    starting: bool,
    start_error: Option<String>,
}

impl Tasks {
    pub fn new(window: &mut Window, cx: &mut Context<ChangesPanel>) -> (Tasks, Vec<Subscription>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search issues")));
        let sub = cx.subscribe(&query, |this: &mut ChangesPanel, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                this.search_changed(cx);
            }
        });
        let tasks = Tasks {
            connections: Slot::default(),
            lists: HashMap::new(),
            scopes: HashMap::new(),
            issue: Slot::default(),
            source: None,
            filter: Filter::Open,
            mine: false,
            query,
            asked: String::new(),
            rest: None,
            open: None,
            starting: false,
            start_error: None,
        };
        (tasks, vec![sub])
    }

    /// Another pane: its folder's issues, and its project's team. The choices stay.
    pub fn reset(&mut self) {
        self.lists.clear();
        self.issue = Slot::default();
        self.open = None;
        self.start_error = None;
    }

    fn connected(&self) -> &[Connection] {
        self.connections.value.as_deref().unwrap_or(&[])
    }

    /// GitHub first, then what is connected.
    fn sources(&self) -> Vec<TaskSource> {
        std::iter::once(TaskSource::Github)
            .chain(self.connected().iter().map(|c| c.source))
            .collect()
    }

    fn shown_sources(&self) -> Vec<TaskSource> {
        self.sources()
            .into_iter()
            .filter(|s| self.source.is_none_or(|only| only == *s))
            .collect()
    }
}

/// Starts `job` for `key` unless `slot` has or awaits it; what it showed stays till then.
fn fetch<T: Send + 'static>(
    this: &mut ChangesPanel,
    key: String,
    slot: impl Fn(&mut Tasks) -> &mut Slot<T> + 'static,
    job: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut ChangesPanel, &mut Context<ChangesPanel>) + 'static,
    cx: &mut Context<ChangesPanel>,
) {
    let s = slot(&mut this.tasks);
    if s.key == key {
        return;
    }
    s.key = key.clone();
    s.busy = true;
    cx.spawn(async move |this, cx| {
        let v = cx.background_spawn(async move { job() }).await;
        let _ = this.update(cx, |this, cx| {
            let s = slot(&mut this.tasks);
            if s.key == key {
                s.busy = false;
                s.value = Some(v);
                then(this, cx);
                cx.notify();
            }
        });
    })
    .detach();
}

/// Whether GitHub's part of a list with others in it may just be missing: this folder has no
/// repository there. Anything else (gh isn't signed in) is worth a line.
fn nothing_on_github(e: &str) -> bool {
    // As `Fail::say` starts it.
    let e = e.strip_prefix("GitHub: ").unwrap_or(e);
    gh_note(GhState::NotGithub) == Some(e)
        || e == t!("This repository has no remote.")
        || e.starts_with("fatal: not a git repository")
}

/// The issue lists' empty line.
fn none_text(filter: Filter, mine: bool, searched: bool, only: Option<TaskSource>) -> String {
    if only == Some(TaskSource::Github) && filter == Filter::Doing {
        return t!("GitHub issues are only open or done.").into();
    }
    if searched {
        return t!("No issue matches.").into();
    }
    let kind = match filter {
        Filter::Open => t!("open issues"),
        Filter::Doing => t!("issues in progress"),
        Filter::Done => t!("done issues"),
    };
    if mine {
        t!("No {kind} assigned to you.", kind = kind)
    } else {
        t!("No {kind}.", kind = kind)
    }
}

impl ChangesPanel {
    pub(super) fn ensure_tasks(&mut self, cx: &mut Context<Self>) {
        let made = cx.try_global::<Connected>().map_or(0, |c| c.0);
        let key = format!("{made}:{}", self.nonce);
        fetch(
            self,
            key,
            |t| &mut t.connections,
            || Integrations::open().connections(),
            |this, cx| {
                let known = this.tasks.sources();
                if this.tasks.source.is_some_and(|s| !known.contains(&s)) {
                    this.tasks.source = None;
                }
                this.ensure_tasks(cx)
            },
            cx,
        );
        if let Some((source, key)) = self.tasks.open.clone() {
            return self.ensure_issue(source, key, made, cx);
        }
        if self.tasks.connections.value.is_none() {
            return;
        }
        for source in self.tasks.shown_sources() {
            let github = source == TaskSource::Github;
            let q = Query {
                // GitHub's rows are searched here, as they were typed.
                text: if github {
                    String::new()
                } else {
                    self.tasks.asked.clone()
                },
                filter: self.tasks.filter,
                mine: self.tasks.mine,
                scope: self.scope_of(source).map(|s| s.id),
            };
            let place = if github {
                self.cwd.display().to_string()
            } else {
                made.to_string()
            };
            let key = format!("{place}:{}:{q:?}", self.nonce);
            let cwd = self.cwd.clone();
            fetch(
                self,
                key,
                move |t| t.lists.entry(source).or_default(),
                move || {
                    if github {
                        Github::here(GitCli::default(), gh(), &cwd).list(&q)
                    } else {
                        Integrations::open()
                            .service(source)
                            .and_then(|s| s.list(&q))
                    }
                    .map_err(|f| f.say(source))
                },
                |_, _| {},
                cx,
            );
        }
        if let Some(source) = self.tasks.source.filter(|s| *s != TaskSource::Github) {
            fetch(
                self,
                format!("{made}:{}", self.nonce),
                move |t| t.scopes.entry(source).or_default(),
                move || {
                    Integrations::open()
                        .service(source)
                        .and_then(|s| s.scopes())
                        .map_err(|f| f.say(source))
                },
                |_, _| {},
                cx,
            );
        }
    }

    fn ensure_issue(&mut self, source: TaskSource, key: String, made: u64, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        let stamp = format!("{made}:{}:{source:?}:{key}:{}", self.nonce, cwd.display());
        fetch(
            self,
            stamp,
            |t| &mut t.issue,
            move || {
                if source == TaskSource::Github {
                    Github::here(GitCli::default(), gh(), &cwd).task(&key)
                } else {
                    Integrations::open()
                        .service(source)
                        .and_then(|s| s.task(&key))
                }
                .map_err(|f: Fail| f.say(source))
            },
            |_, _| {},
            cx,
        );
    }

    /// This project's team or project in `source`.
    fn scope_of(&self, source: TaskSource) -> Option<TaskScope> {
        let scopes = &self.pane.as_ref()?.scopes;
        scopes.iter().find(|s| s.source == source).cloned()
    }

    fn search_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.tasks.rest = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| {
                this.tasks.asked = this.tasks.query.read(cx).value().trim().to_string();
                this.ensure_loads(cx);
                cx.notify();
            });
        }));
    }

    /// A choice in the bar changed.
    fn choose(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Tasks)) {
        f(&mut self.tasks);
        self.ensure_loads(cx);
        cx.notify();
    }

    pub(super) fn tasks_body(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        // Connected or disconnected in Settings since: every part has its key, so this is
        // nothing when nothing changed.
        self.ensure_tasks(cx);
        if let Some((source, key)) = self.tasks.open.clone() {
            let content = self.task_page(source, &key, p, cx);
            return self.scroll_page("tk-issue", content);
        }
        let bar = self.tasks_bar(p, cx);
        let list = self.tasks_list(p, cx);
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(bar)
            .child(
                div()
                    .id("tk-issues")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(z(8.))
                    .pb(z(8.))
                    .child(list),
            )
            .into_any_element()
    }

    fn tasks_bar(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let (filter, mine) = (self.tasks.filter, self.tasks.mine);
        let pick = |i: usize| {
            move |this: &mut Self, cx: &mut Context<Self>| {
                this.choose(cx, |t| t.filter = FILTERS[i].0)
            }
        };
        let states = FILTERS.iter().enumerate().map(|(i, (f, label))| {
            (
                tr(label).to_string(),
                *f == filter,
                Rc::new(pick(i)) as Pick,
            )
        });
        let whose = [
            (false, t!("Everyone\u{2019}s")),
            (true, t!("Assigned to me")),
        ]
        .map(|(on, label)| {
            let run =
                move |this: &mut Self, cx: &mut Context<Self>| this.choose(cx, |t| t.mine = on);
            (label.to_string(), on == mine, Rc::new(run) as Pick)
        });
        let mut picks = vec![
            task_chip("tk-states", t!("Status"), states.collect(), p, cx),
            task_chip("tk-mine", t!("Whose"), whose.to_vec(), p, cx),
        ];
        let sources = self.tasks.sources();
        if sources.len() > 1 {
            let now = self.tasks.source;
            let all = std::iter::once(None).chain(sources.into_iter().map(Some));
            let rows = all.map(|s| {
                let run = move |this: &mut Self, cx: &mut Context<Self>| {
                    this.choose(cx, |t| t.source = s)
                };
                let label = s.map_or(t!("All sources").to_string(), |s| s.label().to_string());
                (label, s == now, Rc::new(run) as Pick)
            });
            picks.push(task_chip("tk-source", t!("Source"), rows.collect(), p, cx));
        }
        picks.extend(self.scope_pick(p, cx));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(z(12.))
                    .pt(z(2.))
                    .flex()
                    .items_center()
                    .gap(z(4.))
                    .child(ui::search(&self.tasks.query, p))
                    .child(
                        ui::icon_btn("tk-refresh", "Restart", t!("Refresh"), true, p)
                            .on_click(cx.listener(|this, _, _, cx| this.bump(cx))),
                    ),
            )
            .child(
                div()
                    .px(z(8.))
                    .py(z(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .children(picks),
            )
    }

    /// The Linear team or Jira project, once that source is picked; this project remembers it.
    fn scope_pick(&mut self, p: &Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let source = self.tasks.source.filter(|s| *s != TaskSource::Github)?;
        self.pane.as_ref()?;
        let (what, all) = if source == TaskSource::Linear {
            (t!("Team"), t!("All teams"))
        } else {
            (t!("Project"), t!("All projects"))
        };
        let now = self.scope_of(source);
        let mut scopes: Vec<TaskScope> = match self.tasks.scopes.get(&source)?.value.as_ref() {
            Some(Ok(s)) => s.clone(),
            // The list says what is wrong; the remembered one can still be let go.
            _ => vec![],
        };
        // Its team was renamed, or can't be seen any more: still what is chosen.
        if let Some(n) = now.as_ref().filter(|n| scopes.iter().all(|s| s.id != n.id)) {
            scopes.insert(0, n.clone());
        }
        let now = now.map(|n| n.id);
        let rows = std::iter::once(None)
            .chain(scopes.into_iter().map(Some))
            .map(|scope| {
                let label = scope.as_ref().map_or(all.to_string(), |s| s.name.clone());
                let on = scope.as_ref().map(|s| &s.id) == now.as_ref();
                let run = move |this: &mut Self, cx: &mut Context<Self>| {
                    let Some(pane) = this.pane.as_ref().map(|p| p.id.clone()) else {
                        return;
                    };
                    let scope = scope.clone();
                    this.with_shell(cx, move |s, cx| s.set_task_scope(&pane, source, scope, cx));
                };
                (label, on, Rc::new(run) as Pick)
            })
            .collect();
        Some(task_chip("tk-scope", what, rows, p, cx))
    }

    fn tasks_list(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let typed = self.tasks.query.read(cx).value().trim().to_string();
        let shown = self.tasks.shown_sources();
        let several = shown.len() > 1;
        let mut errors: Vec<(TaskSource, String)> = vec![];
        let mut lists: Vec<Vec<Row>> = vec![];
        let mut busy = self.tasks.connections.value.is_none();
        for source in shown {
            let Some(slot) = self.tasks.lists.get(&source) else {
                busy = true;
                continue;
            };
            busy |= slot.busy;
            match &slot.value {
                Some(Ok(rows)) if source == TaskSource::Github => {
                    lists.push(matching(rows.clone(), &typed))
                }
                Some(Ok(rows)) => lists.push(rows.clone()),
                Some(Err(e)) if several && source == TaskSource::Github && nothing_on_github(e) => {
                }
                Some(Err(e)) => errors.push((source, e.clone())),
                None => {}
            }
        }
        let rows = merged(lists);
        let empty = rows.is_empty();
        let now = now_ms();
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .map(|r| task_row(r, several, now, p, cx))
            .collect();
        let none = (empty && errors.is_empty()).then(|| {
            ui::empty(
                if busy {
                    t!("Asking\u{2026}").to_string()
                } else {
                    none_text(
                        self.tasks.filter,
                        self.tasks.mine,
                        !typed.is_empty(),
                        self.tasks.source,
                    )
                },
                p,
            )
        });
        let hint = (self.tasks.connections.value.is_some() && self.tasks.connected().is_empty())
            .then(|| {
                div().pt(z(4.)).child(
                    ui::btn(
                        "tk-connect",
                        t!("Connect Linear or Jira"),
                        Btn::Ghost,
                        true,
                        p,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.with_shell_window(window, cx, |s, window, cx| {
                            s.open_integrations(window, cx)
                        })
                    })),
                )
            });
        div()
            .flex()
            .flex_col()
            .children(errors.into_iter().map(|(s, e)| {
                div()
                    .id(SharedString::from(format!("tk-err-{}", s.as_str())))
                    .role(Role::Alert)
                    .py(z(6.))
                    .child(ui::hint(e, true, p))
            }))
            .children(none)
            .children(rows)
            .when_some(hint, |d, h| d.child(div().flex().child(h)))
    }

    fn task_page(&mut self, source: TaskSource, key: &str, p: &Pal, cx: &mut Context<Self>) -> Div {
        let (mu, tx) = (p.mu, p.tx);
        let back = div()
            .id("tk-back")
            .role(Role::Button)
            .aria_label(t!("Tasks"))
            .flex()
            .items_center()
            .gap(z(4.))
            .px(z(4.))
            .py(cpx(2.))
            .text_size(z(12.))
            .text_color(mu)
            .cursor_pointer()
            .hover(move |s| s.text_color(tx))
            .children(crate::icons::named("Chevron", z(14.), mu).map(|s| {
                s.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
            }))
            .child(t!("Tasks"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.choose(cx, |t| {
                    t.open = None;
                    t.issue = Slot::default();
                })
            }));
        let frame = div()
            .flex()
            .flex_col()
            .gap(z(10.))
            .px(z(4.))
            .py(cpx(2.))
            .text_size(z(13.))
            .child(div().flex().child(back));
        let t = match &self.tasks.issue.value {
            None => return frame.child(ui::empty(t!("Loading {key}\u{2026}", key = key), p)),
            Some(Err(e)) => return frame.child(ui::hint(e.clone(), true, p)),
            Some(Ok(t)) => t.clone(),
        };
        let desc = if t.body.trim().is_empty() {
            ui::hint(t!("No description."), false, p).into_any_element()
        } else {
            self.md(&t.body, cx).into_any_element()
        };
        let comments = self.task_comments(&t.comments, p, cx);
        let who = if t.author.is_empty() {
            t.row.who.clone()
        } else {
            t.author.clone()
        };
        let url = t.row.url.clone();
        frame
            .child(title(&t.row, p))
            .child(
                meta(p)
                    .child(status(&t.row, p))
                    .when(!who.is_empty(), |d| {
                        d.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.mu)
                                .child(who),
                        )
                    })
                    .children(labels(&t.row.labels, p)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(z(6.))
                    .children(self.start_buttons(&t, p, cx))
                    .when(!url.is_empty(), |d| {
                        let tip = SharedString::from(url.clone());
                        d.child(
                            ui::btn(
                                "tk-open",
                                t!("Open on {label}", label = source.label()),
                                Btn::Plain,
                                true,
                                p,
                            )
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(tip.clone()).build(window, cx)
                            })
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            )
            .when_some(self.tasks.start_error.clone(), |d, e| {
                d.child(ui::hint(e, true, p))
            })
            .child(section(t!("Description"), 0, p).child(desc))
            .child(section(t!("Comments"), t.comments.len(), p).child(comments))
    }

    /// Start a chat, and On a new branch: a worktree named after the issue, in a git folder.
    fn start_buttons(&mut self, t: &Issue, p: &Pal, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(pane) = self.pane.clone().filter(|p| !p.remote) else {
            return vec![];
        };
        let free = !self.tasks.starting;
        let start = |id: &'static str,
                     label: &'static str,
                     tip: &'static str,
                     kind: Btn,
                     on: Option<String>| {
            let chat = TaskChat {
                prompt: prompt(t),
                link: t.row.link(),
                branch: on,
            };
            let (pane, key) = (pane.id.clone(), t.row.key.clone());
            ui::btn(id, label, kind, free, p)
                .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                .when(free, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        let (pane, chat) = (pane.clone(), chat.clone());
                        let me = cx.entity().downgrade();
                        let from = (pane.clone(), this.tasks.open.clone());
                        let key = key.clone();
                        this.tasks.starting = true;
                        this.tasks.start_error = None;
                        cx.notify();
                        this.with_shell_window(window, cx, move |s, window, cx| {
                            s.start_task_chat(&pane, chat, window, cx, move |err, cx| {
                                let _ = me.update(cx, |this, cx| {
                                    this.tasks.starting = false;
                                    // Another issue may be open by now: say whose it is.
                                    let here = this.pane.as_ref().is_some_and(|p| p.id == from.0)
                                        && this.tasks.open == from.1;
                                    this.tasks.start_error =
                                        err.map(|e| if here { e } else { format!("{key}: {e}") });
                                    cx.notify();
                                });
                            });
                        });
                    }))
                })
                .into_any_element()
        };
        let mut out = vec![start(
            "tk-start",
            t!("Start a chat"),
            t!("A new chat in this project with the issue in its box, not sent"),
            Btn::Pri,
            None,
        )];
        if self.loaded && self.status.repo {
            out.push(start(
                "tk-branch",
                if free {
                    t!("On a new branch")
                } else {
                    t!("Making a worktree\u{2026}")
                },
                t!("The same in a git worktree, its branch named after the issue"),
                Btn::Plain,
                Some(branch(&t.row)),
            ));
        }
        out
    }

    /// "ann · 3h" over each comment's markdown, or "No comments."
    fn task_comments(&mut self, list: &[Comment], p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if list.is_empty() {
            return ui::hint(t!("No comments."), false, p).into_any_element();
        }
        let now = now_ms();
        let items: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let body = (!c.body.trim().is_empty()).then(|| self.md(&c.body, cx));
                div()
                    .py(z(6.))
                    .when(i > 0, |d| d.border_t_1().border_color(p.hair))
                    .child(meta_line(
                        format!("tk-com-{i}"),
                        &c.author,
                        None,
                        c.at,
                        now,
                        p,
                    ))
                    .children(body)
                    .into_any_element()
            })
            .collect();
        div().flex().flex_col().children(items).into_any_element()
    }
}

/// One of the list's choices: the current row's word, opening the rest.
fn task_chip(
    id: &'static str,
    label: &'static str,
    rows: Vec<(String, bool, Pick)>,
    p: &Pal,
    cx: &mut Context<ChangesPanel>,
) -> AnyElement {
    let now = rows.iter().find(|r| r.1).or(rows.first());
    let word = now.map_or(String::new(), |r| r.0.clone());
    let this = cx.entity().downgrade();
    ui::chip(id, word, label, p, move |at, keys, _, cx| {
        let picks: Vec<Pick> = rows.iter().map(|r| r.2.clone()).collect();
        let me = this.clone();
        let choice = crate::shell::Choice {
            label,
            items: rows.iter().map(|r| (r.0.clone(), None, r.1)).collect(),
            run: Box::new(move |i, _, cx| {
                let _ = me.update(cx, |this, cx| (picks[i])(this, cx));
            }),
        };
        let _ = this.update(cx, |this, cx| this.offer(choice, at, keys, cx));
    })
}

fn task_row(
    r: Row,
    several: bool,
    now: i64,
    p: &Pal,
    cx: &mut Context<ChangesPanel>,
) -> AnyElement {
    let when = r
        .updated
        .map(|t| super::history::ago(t, now))
        .unwrap_or_default();
    // Which tracker it is on, when the list has more than one.
    let place = several.then(|| r.source.label().to_string());
    let last: Vec<String> = place
        .into_iter()
        .chain([r.who.clone(), when])
        .filter(|s| !s.is_empty())
        .collect();
    let open = (r.source, r.key.clone());
    div()
        .id(SharedString::from(format!(
            "tk-{}-{}",
            r.source.as_str(),
            r.key
        )))
        .role(Role::Button)
        .aria_label(format!("{} {}, {}", r.key, r.title, r.status.name))
        .relative()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(1.))
        .w_full()
        .min_h(z(crate::tokens::ROW2))
        .px(z(8.))
        .rounded(crate::tokens::radius(crate::tokens::R2))
        .cursor_pointer()
        .child(crate::motion::glow(
            None,
            p.fill,
            crate::tokens::radius(crate::tokens::R2),
        ))
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_size(z(13.))
                .child(r.title.clone()),
        )
        .child(
            meta(p)
                .child(
                    div()
                        .flex_none()
                        .font_family(crate::fonts::mono())
                        .child(r.key.clone()),
                )
                .child(status(&r, p))
                .children(labels(&r.labels, p))
                .child(div().child(last.join(" \u{b7} "))),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let open = open.clone();
            this.choose(cx, |t| {
                t.open = Some(open);
                t.issue = Slot::default();
                t.start_error = None;
            })
        }))
        .into_any_element()
}

/// The status in its tracker's words, with a dot: a ring to do, blue at work, green done.
fn status(r: &Row, p: &Pal) -> Div {
    let dot = div().flex_none().size(z(7.)).rounded_full();
    div()
        .flex()
        .items_center()
        .gap(z(5.))
        .text_color(p.mu)
        .child(match r.status.stage {
            Stage::Todo => dot.border_1().border_color(p.fa),
            Stage::Doing => dot.bg(p.cy),
            Stage::Done => dot.bg(p.ok),
        })
        .child(r.status.name.clone())
}

/// `.gr-title`: the title, then its key, faint.
fn title(r: &Row, p: &Pal) -> Div {
    let at = r.title.len() + 1;
    div()
        .min_w(px(0.))
        .text_size(z(14.))
        .line_height(z(19.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            StyledText::new(format!("{} {}", r.title, r.key)).with_highlights([(
                at..at + r.key.len(),
                HighlightStyle {
                    color: Some(p.fa),
                    font_weight: Some(FontWeight::NORMAL),
                    ..Default::default()
                },
            )]),
        )
}

/// `.gr-meta`: a wrapped row of small facts.
fn meta(p: &Pal) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(z(6.))
        .text_size(z(12.))
        .text_color(p.fa)
}

/// `.gr-label` chips.
fn labels(list: &[String], p: &Pal) -> Vec<Div> {
    list.iter()
        .map(|l| {
            div()
                .px(z(6.))
                .rounded_full()
                .border_1()
                .border_color(p.line)
                .text_size(z(12.))
                .line_height(z(16.))
                .text_color(p.mu)
                .child(l.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_folder_off_github_is_silent_only_beside_other_sources() {
        let said = |s: &str| nothing_on_github(&Fail::Said(s.into()).say(TaskSource::Github));
        assert!(said(gh_note(GhState::NotGithub).unwrap()));
        assert!(said("This repository has no remote."));
        assert!(!said(gh_note(GhState::SignedOut).unwrap()));
        assert!(!said("HTTP 502"));
    }

    #[test]
    fn an_empty_list_says_what_is_empty() {
        let t = |f, mine, searched, only| none_text(f, mine, searched, only);
        assert_eq!(t(Filter::Open, false, false, None), "No open issues.");
        assert_eq!(
            t(Filter::Doing, true, false, Some(TaskSource::Linear)),
            "No issues in progress assigned to you."
        );
        assert_eq!(t(Filter::Done, false, true, None), "No issue matches.");
        assert!(t(Filter::Doing, false, false, Some(TaskSource::Github)).contains("only open"));
    }
}
