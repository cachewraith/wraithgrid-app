//! "Search in all chats" (#278): every chat of every project, open or closed, by its title and
//! what was said in it. Each result is one row: the title, the line that matched with the match
//! marked, and where it is. ↑↓ move, Enter opens the chat at the match; four filters narrow the
//! list. The saved chats are read and searched off the UI thread (`wraithgrid_chat::search`);
//! each key starts a new search and the one before it stops, so typing never waits.

use crate::tokens::cpx;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use wraithgrid_i18n::{mark, t, tn, tr};

use wraithgrid_chat::search::{index, Results, Target};
use wraithgrid_core::chat_list::{all_chats, ChatFilter, ChatRow};

use super::*;

pub enum ChatSearchEvent {
    /// A chat's pane id, and the message and text in it to show.
    Open {
        pane: String,
        at: Option<(String, String)>,
    },
    Cancel,
}

/// Rows shown at most; more say to narrow the search.
const MAX_ROWS: usize = 100;
/// Every row is as tall (two lines), so only those in view are drawn.
const ROW_H: f32 = 58.;
/// While the chats are read the first time, the results are looked for again this often; after
/// that, whether a chat was saved meanwhile.
const READING: Duration = Duration::from_millis(200);
const WATCHING: Duration = Duration::from_secs(2);

const DAY_MS: i64 = 86_400_000;
const DATES: &[(&str, Option<i64>)] = &[
    (mark!("Any time"), None),
    (mark!("Past day"), Some(DAY_MS)),
    (mark!("Past week"), Some(7 * DAY_MS)),
    (mark!("Past month"), Some(30 * DAY_MS)),
    (mark!("Past year"), Some(365 * DAY_MS)),
];

/// A filter: its options, the first of which is "all".
struct Choice<T> {
    options: Vec<(T, String)>,
    picked: usize,
}

impl<T: Clone> Choice<T> {
    fn new(options: Vec<(T, String)>) -> Self {
        Choice { options, picked: 0 }
    }

    fn value(&self) -> Option<T> {
        self.picked
            .checked_sub(1)
            .and_then(|i| self.options.get(i))
            .map(|(v, _)| v.clone())
    }

    fn labels(&self, all: &str) -> Vec<String> {
        let names = self.options.iter().map(|(_, n)| n.clone());
        std::iter::once(all.to_string()).chain(names).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Project,
    Account,
    Provider,
    Date,
}

const FILTERS: [Filter; 4] = [
    Filter::Project,
    Filter::Account,
    Filter::Provider,
    Filter::Date,
];

pub struct ChatSearch {
    query: Entity<InputState>,
    chats: Arc<Vec<ChatRow>>,
    projects: Choice<String>,
    accounts: Choice<String>,
    providers: Choice<AgentCli>,
    date: usize,
    open: Option<Filter>,
    /// The chats the shown results were looked for in: `Hit::target` is a place in it.
    searched: Vec<usize>,
    results: Results,
    /// The query the results are for, None before the first ones.
    shown_for: Option<String>,
    cursor: usize,
    /// Every chat was read once.
    ready: bool,
    /// A search is running, and the next results put the cursor on the first row.
    searching: bool,
    to_top: bool,
    /// The number of the newest search; an older one stops.
    newest: Arc<AtomicU64>,
    scroll: UniformListScrollHandle,
    focus: ModalFocus,
    _reading: Task<()>,
    _subscription: Subscription,
}

impl EventEmitter<ChatSearchEvent> for ChatSearch {}

impl Drop for ChatSearch {
    fn drop(&mut self) {
        self.newest.fetch_add(1, Ordering::Relaxed);
    }
}

impl ChatSearch {
    /// `active_at`: when an open chat last worked (ms), as the window knows it.
    pub fn new(
        config: &Config,
        active_at: impl Fn(&str) -> Option<i64>,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Search in all chats…"))
                .default_value(query.to_string())
        });
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                if this.shown_for.as_deref() != Some(this.text(cx).as_str()) {
                    this.search(true, cx);
                }
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        let mut chats = all_chats(config);
        // An open chat with no time known (a terminal has no saved messages) counts as in use.
        for c in chats.iter_mut().filter(|c| c.open) {
            let at = active_at(&c.panes[0]).unwrap_or(c.used_at);
            c.used_at = if at > 0 {
                at
            } else {
                wraithgrid_usage::now_ms()
            };
        }
        let used = |pick: &dyn Fn(&ChatRow) -> bool| chats.iter().any(pick);
        let mut clis: Vec<(AgentCli, String)> = Vec::new();
        for cli in chats.iter().filter_map(|c| c.cli) {
            if !clis.iter().any(|(c, _)| *c == cli) {
                clis.push((cli, cli.spec().provider_label.to_string()));
            }
        }
        let mut s = ChatSearch {
            query: input,
            projects: Choice::new(
                config
                    .workspaces
                    .iter()
                    .filter(|w| used(&|c| c.workspace == w.id))
                    .map(|w| (w.id.clone(), w.name.clone()))
                    .collect(),
            ),
            accounts: Choice::new(
                config
                    .accounts
                    .iter()
                    .filter(|a| used(&|c| c.account.as_ref() == Some(&a.id)))
                    .map(|a| (a.id.clone(), a.name.clone()))
                    .collect(),
            ),
            providers: Choice::new(clis),
            chats: Arc::new(chats),
            date: 0,
            open: None,
            searched: Vec::new(),
            results: Results::default(),
            shown_for: None,
            cursor: 0,
            ready: false,
            searching: false,
            to_top: true,
            newest: Arc::default(),
            scroll: UniformListScrollHandle::new(),
            focus: ModalFocus::child_first(),
            _reading: Task::ready(()),
            _subscription: sub,
        };
        s._reading = s.read(cx);
        s.search(true, cx);
        s
    }

    fn text(&self, cx: &App) -> String {
        self.query.read(cx).value().trim().to_string()
    }

    /// Reads the saved chats in the background, showing what is found so far; then looks now
    /// and then for chats saved since, while the dialog is open.
    fn read(&self, cx: &mut Context<Self>) -> Task<()> {
        let dir = wraithgrid_core::paths::current_user_data_dir().join("chats");
        let ids: Arc<Vec<String>> =
            Arc::new(self.chats.iter().flat_map(|c| c.panes.clone()).collect());
        cx.spawn(async move |this, cx| loop {
            let (dir, ids) = (dir.clone(), ids.clone());
            let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let over = done.clone();
            let job = cx.background_spawn(async move {
                let changed = index().refresh(&dir, &ids);
                over.store(true, Ordering::Relaxed);
                changed
            });
            while !done.load(Ordering::Relaxed) {
                cx.background_executor().timer(READING).await;
                let going = this.update(cx, |this, cx| {
                    // One still running goes on: stopping it each time would show nothing.
                    if !this.ready && !this.searching {
                        this.search(false, cx);
                    }
                });
                if going.is_err() {
                    return;
                }
            }
            let changed = job.await;
            let up = this.update(cx, |this, cx| {
                if changed || !this.ready {
                    this.ready = true;
                    this.search(false, cx);
                }
            });
            if up.is_err() {
                return;
            }
            cx.background_executor().timer(WATCHING).await;
        })
    }

    /// Looks for the query as it is now; `reset` puts the cursor back on the first row (the
    /// query or a filter changed), else it stays on its chat.
    fn search(&mut self, reset: bool, cx: &mut Context<Self>) {
        let query = self.text(cx);
        let filter = ChatFilter {
            workspace: self.projects.value(),
            account: self.accounts.value(),
            cli: self.providers.value(),
        };
        let since = DATES[self.date].1.map(|ms| wraithgrid_usage::now_ms() - ms);
        self.to_top |= reset;
        self.searching = true;
        let mine = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        let (newest, chats, q) = (self.newest.clone(), self.chats.clone(), query.clone());
        let job = cx.background_spawn(async move {
            let picked: Vec<usize> = (0..chats.len())
                .filter(|&i| filter.takes(&chats[i]))
                .collect();
            let targets: Vec<Target> = picked
                .iter()
                .map(|&i| Target {
                    views: chats[i].panes.clone(),
                    title: chats[i].title.clone(),
                    used_at: chats[i].used_at,
                })
                .collect();
            let stale = || newest.load(Ordering::Relaxed) != mine;
            let found = index().search(&targets, &q, since, MAX_ROWS, stale)?;
            Some((picked, found))
        });
        cx.spawn(async move |this, cx| {
            let Some((searched, results)) = job.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.newest.load(Ordering::Relaxed) != mine {
                    return;
                }
                this.searching = false;
                let reset = std::mem::take(&mut this.to_top);
                let on = (!reset).then(|| this.chat_at(this.cursor)).flatten();
                this.searched = searched;
                this.results = results;
                this.shown_for = Some(query);
                let rows = 0..this.results.hits.len();
                let kept = on.and_then(|c| rows.into_iter().find(|&n| this.chat_at(n) == Some(c)));
                this.cursor = kept.unwrap_or(0);
                if reset {
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The chat in row `n`: its place in `chats`.
    fn chat_at(&self, n: usize) -> Option<usize> {
        let hit = self.results.hits.get(n)?;
        self.searched.get(hit.target).copied()
    }

    fn open_row(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some((chat, hit)) = self.chat_at(n).zip(self.results.hits.get(n)) else {
            return;
        };
        let (pane, at) = match &hit.found {
            Some(f) => (f.view.clone(), Some((f.item.clone(), f.matched.clone()))),
            None => (self.chats[chat].panes[0].clone(), None),
        };
        cx.emit(ChatSearchEvent::Open { pane, at });
    }

    fn options(&self, f: Filter) -> (Vec<String>, usize) {
        match f {
            Filter::Project => (
                self.projects.labels(t!("All projects")),
                self.projects.picked,
            ),
            Filter::Account => (
                self.accounts.labels(t!("All accounts")),
                self.accounts.picked,
            ),
            Filter::Provider => (
                self.providers.labels(t!("All providers")),
                self.providers.picked,
            ),
            Filter::Date => (
                DATES.iter().map(|(n, _)| tr(n).to_string()).collect(),
                self.date,
            ),
        }
    }

    fn pick(&mut self, f: Filter, i: usize, cx: &mut Context<Self>) {
        match f {
            Filter::Project => self.projects.picked = i,
            Filter::Account => self.accounts.picked = i,
            Filter::Provider => self.providers.picked = i,
            Filter::Date => self.date = i,
        }
        self.search(true, cx);
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.query.focus_handle(cx).contains_focused(window, cx);
        match (self.open, e.keystroke.key.as_str()) {
            // An open filter: ↑↓ pick in it, Enter and Esc close it.
            (Some(_), key @ ("up" | "down")) => self.step(key == "down", cx),
            (Some(_), "escape" | "enter") => {
                self.open = None;
                cx.notify();
            }
            (None, "escape") => cx.emit(ChatSearchEvent::Cancel),
            (None, "enter") if typing => self.enter(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// ↑ or ↓: in the open filter, else in the results.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let (at, len) = match self.open {
            Some(f) => {
                let (options, at) = self.options(f);
                (at, options.len())
            }
            None => (self.cursor, self.results.hits.len()),
        };
        let next = match down {
            true => (at + 1).min(len.saturating_sub(1)),
            false => at.saturating_sub(1),
        };
        match self.open {
            _ if next == at => {}
            Some(f) => self.pick(f, next, cx),
            None => {
                self.cursor = next;
                self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                cx.notify();
            }
        }
    }

    /// Enter opens the row under the cursor; the rows of an older query are not opened for a
    /// newer one still being looked for.
    fn enter(&mut self, cx: &mut Context<Self>) {
        if self.shown_for.as_deref() == Some(self.text(cx).as_str()) {
            self.open_row(self.cursor, cx);
        }
    }

    /// Why the list is empty, or how much of it is shown.
    fn status(&self) -> String {
        let n = self.results.hits.len();
        if !self.ready {
            let total: usize = self.chats.iter().map(|c| c.panes.len()).sum();
            return t!(
                "Reading chats… {total} of {total2}",
                total = index().len().min(total),
                total2 = total
            );
        }
        match (n, self.results.more) {
            (_, true) => t!(
                "The first {MAX_ROWS} chats: type more to narrow it",
                MAX_ROWS = MAX_ROWS
            ),
            _ => tn!(n, "{n} chat", "{n} chats"),
        }
    }

    fn row(&self, n: usize, on: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = &self.chats[self.chat_at(n)?];
        let hit = &self.results.hits[n];
        let theme = cx.theme().clone();
        let (mu, fg) = (theme.muted_foreground, theme.foreground);
        let mark = HighlightStyle {
            background_color: Some(theme.warning.opacity(0.35)),
            ..Default::default()
        };
        let marked = |text: String, at: Option<&Range<usize>>| {
            StyledText::new(text).with_highlights(at.map(|r| (r.clone(), mark)))
        };
        let mut place = vec![chat.project.clone(), chat.account_name.clone()];
        if !chat.open {
            place.push("closed".into());
        }
        // Found only in the part from before it moved to this CLI: that part opens.
        if hit.found.as_ref().is_some_and(|f| f.view != chat.panes[0]) {
            place.push(t!("earlier part").into());
        }
        if hit.at > 0 {
            place.push(crate::project_sections::ago_words(
                hit.at,
                wraithgrid_usage::now_ms(),
            ));
        }
        let place = place.join(" · ");
        let logo = match chat.cli {
            Some(cli) => crate::shell::provider_mark(cli.as_str(), &chat.account_name, 16., cx),
            None => ic("Chat", 16., mu),
        };
        let (said, at) = match &hit.found {
            Some(f) => (&f.line, Some(&f.mark)),
            None => (&hit.begins, None),
        };
        Some(
            div()
                .id(SharedString::from(format!("found-{}", chat.panes[0])))
                .role(Role::ListBoxOption)
                .aria_label(format!("{}, {place}. {said}", chat.title))
                .aria_selected(on)
                .when(on, |d| d.aria_active_descendant())
                .h(px(ROW_H))
                .w_full()
                .px(cpx(12.))
                .py(cpx(8.))
                .rounded(crate::tokens::r2())
                .flex()
                .gap(cpx(12.))
                .cursor_pointer()
                .when(on, |d| d.bg(fill2(&theme)))
                .child(div().w(cpx(20.)).pt(cpx(2.)).flex_none().child(logo))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(cpx(2.))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(cpx(10.))
                                .line_height(cpx(21.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(cpx(14.))
                                        .text_color(fg)
                                        .child(marked(chat.title.clone(), hit.title.as_ref())),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(cpx(320.))
                                        .truncate()
                                        .text_size(cpx(12.))
                                        .text_color(mu)
                                        .child(place),
                                ),
                        )
                        .child(
                            div()
                                .h(cpx(19.))
                                .line_height(cpx(19.))
                                .truncate()
                                .text_size(cpx(13.))
                                .text_color(mu)
                                .child(marked(said.clone(), at)),
                        ),
                )
                // The selection follows the pointer, as in the palette.
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.cursor != n {
                        this.cursor = n;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.open_row(n, cx)))
                .into_any_element(),
        )
    }
}

impl Render for ChatSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let mu = theme.muted_foreground;
        let count = self.results.hits.len();
        let rows = uniform_list(
            "chat-search-rows",
            count,
            cx.processor(|this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|n| this.row(n, n == this.cursor, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let filters: Vec<AnyElement> = FILTERS
            .into_iter()
            .map(|f| {
                let (id, aria) = match f {
                    Filter::Project => ("found-project", t!("Project")),
                    Filter::Account => ("found-account", t!("Account")),
                    Filter::Provider => ("found-provider", t!("Provider")),
                    Filter::Date => ("found-date", t!("Date")),
                };
                let (options, at) = self.options(f);
                let select = crate::select::select(
                    id,
                    aria,
                    options,
                    Some(at),
                    self.open == Some(f),
                    move |this: &mut Self, open, _| this.open = open.then_some(f),
                    move |this: &mut Self, i, cx| this.pick(f, i, cx),
                    window,
                    cx,
                );
                div().flex_1().min_w_0().child(select).into_any_element()
            })
            .collect();
        // Nothing is said while the first search still runs.
        let none = (count == 0 && self.ready && self.shown_for.is_some()).then(|| {
            match self.shown_for.as_deref() {
                Some("") | None => t!("No chats here yet.").to_string(),
                Some(q) => t!("No chat has “{q}”.", q = q),
            }
        });
        let room = (window.viewport_size().height - cpx(114.)).clamp(cpx(220.), cpx(620.));
        div()
            .id("chat-search")
            .a11y_dialog(t!("Search in all chats"))
            .track_focus(&focus)
            .w(cpx(720.))
            .max_w(crate::page::fit(window))
            .max_h(room)
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .overflow_hidden()
            .capture_key_down(
                cx.listener(|this, e: &KeyDownEvent, window, cx| this.on_key(e, window, cx)),
            )
            // The search field takes up and down as actions (they never arrive as keys).
            .capture_action(cx.listener(|this, _: &input::MoveDown, _, cx| {
                this.step(true, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::MoveUp, _, cx| {
                this.step(false, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_none()
                    .min_h(cpx(56.))
                    .px(cpx(16.))
                    .flex()
                    .items_center()
                    .gap(cpx(10.))
                    .child(ic("Search", 16., mu))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.query)
                                .appearance(false)
                                .px_0()
                                .text_size(cpx(16.)),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(cpx(12.))
                            .text_color(mu)
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(cpx(16.))
                    .pb(cpx(12.))
                    .flex()
                    .gap(cpx(8.))
                    .border_b_1()
                    .border_color(hair(&theme))
                    .children(filters),
            )
            .child(
                div()
                    .id("chat-search-list")
                    .role(Role::ListBox)
                    .aria_label(t!("Chats"))
                    .min_h(px(0.))
                    .flex_shrink(1.)
                    .p(cpx(8.))
                    .when(count > 0, |d| d.h(px(count as f32 * ROW_H + 16.)))
                    .children(none.map(|text| {
                        div()
                            .px(cpx(12.))
                            .py(cpx(8.))
                            .text_size(cpx(13.))
                            .text_color(mu)
                            .child(text)
                    }))
                    .when(count > 0, |d| d.child(rows)),
            )
            .child(
                div()
                    .flex_none()
                    .px(cpx(20.))
                    .py(cpx(10.))
                    .flex()
                    .justify_between()
                    .border_t_1()
                    .border_color(hair(&theme))
                    .text_size(cpx(12.))
                    .text_color(mu)
                    .child(t!("↑↓ move · Enter open"))
                    .child(
                        div()
                            .id("chat-search-status")
                            .role(Role::Status)
                            .child(self.status()),
                    ),
            )
    }
}
