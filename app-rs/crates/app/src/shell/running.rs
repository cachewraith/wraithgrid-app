//! The Running page's side of the window (`RunningView.tsx`'s store parts): what runs now
//! (chat CLIs this window started, the host's ptys, dev servers), the sidebar's count, Stop,
//! Open, and the viewer's content. Viewing never starts a CLI or attaches to a pty: a
//! terminal's screen is the host's own copy, read again every second.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::*;
use wraithgrid_chat::ChatItem;
use wraithgrid_core::config::Pane;
use wraithgrid_core::layout::{pane_ids, shown_layout};
use wraithgrid_core::types::PaneView;

use super::Shell;
use crate::running_view::{
    running_groups, AliveChat, HostPane, LiveServer, Peek, PeekLine, RunGroups, RunKind, RunRow,
    RunningEvent, RunningInput, RunningView, LOG_LINES, PEEK_ITEMS,
};

/// How often the page asks again while it is shown.
const SHOWN_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct RunningState {
    pub view: Option<Entity<RunningView>>,
    /// When each process was first seen running (ms), by row key.
    since: HashMap<String, i64>,
    _poll: Option<Task<()>>,
    /// A pty's screen being read for the viewer.
    reading: bool,
}

impl Shell {
    /// How a pane shows now: a chat pane opened as a terminal shows its terminal.
    fn shown_view(&self, p: &Pane) -> PaneView {
        if p.view == PaneView::Chat && self.as_terminal.contains(&p.id) {
            PaneView::Terminal
        } else {
            p.view
        }
    }

    /// Everything that runs now, grouped and ordered (`runningGroups`).
    pub(super) fn running_now(&self, cx: &App) -> RunGroups {
        let chats: Vec<AliveChat> = self
            .chats
            .entries()
            .into_iter()
            .filter_map(|(id, chat)| {
                let c = chat.read(cx);
                c.alive().then(|| AliveChat {
                    pane_id: id.clone(),
                    busy: c.is_busy(),
                })
            })
            .collect();
        let host: Vec<HostPane> = self
            .states
            .entries()
            .into_iter()
            .map(|(pane_id, state)| HostPane {
                pane_id,
                state,
                foreground: None,
            })
            .collect();
        let servers: Vec<LiveServer> = self
            .previews
            .entries()
            .into_iter()
            .filter_map(|(id, v)| {
                v.read(cx).server_state().map(|starting| LiveServer {
                    pane_id: id.clone(),
                    starting,
                })
            })
            .collect();
        let view_of = |p: &Pane| self.shown_view(p);
        let status_of = |id: &str| self.pane_status(id);
        let since_of = |key: &str| self.running.since.get(key).copied();
        running_groups(&RunningInput {
            config: self.config(),
            chats,
            host,
            servers,
            view_of: &view_of,
            status_of: &status_of,
            since_of: &since_of,
        })
    }

    /// Under a page the grid stays mounted in React (hidden, `PaneGrid`), so the active
    /// project's chats start and keep running there: Running lists them (idle, with Stop) and
    /// the sidebar counts them. Their views are made here while a page shows instead.
    pub(super) fn start_hidden_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.settings_view.is_some()
            || self.accounts_view.is_some()
            || self.usage_view.is_some()
            || self.mods_view.is_some()
            || self.scheduled_view.is_some()
            || self.project_view.is_some()
            || self.running.view.is_some()
            || self.race_view.is_some();
        if !page || self.blocked.is_some() {
            return;
        }
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let shown = pane_ids(shown_layout(ws.layout.as_ref(), &ids).as_ref());
        let hidden: Vec<Pane> = ws
            .panes
            .iter()
            .filter(|p| {
                shown.contains(&p.id)
                    && p.view == PaneView::Chat
                    && !self.as_terminal.contains(&p.id)
                    && !self.chats.contains_key(&p.id)
            })
            .cloned()
            .collect();
        for p in hidden {
            self.chat(&p, window, cx);
        }
        self.feed_usage_plans(cx);
    }

    /// The Usage page's plan beside each account: what that account's running chats report
    /// (`accountInfo`'s plan, e.g. "Claude Max").
    fn feed_usage_plans(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.usage_view.clone() else {
            return;
        };
        let config = self.config();
        let mut plans: HashMap<String, String> = HashMap::new();
        for (id, chat) in self.chats.entries() {
            let Some(account) = config
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.id == id)
                .and_then(|p| p.account_id.clone())
            else {
                continue;
            };
            let plan = chat
                .read(cx)
                .thread()
                .account
                .as_ref()
                .and_then(|i| i.plan.clone())
                .filter(|p| p != "Signed in");
            if let Some(plan) = plan {
                plans.entry(account).or_insert(plan);
            }
        }
        view.update(cx, |v, cx| v.set_plans(plans, cx));
    }

    /// The sidebar's number beside Running.
    pub(super) fn running_count(&self, cx: &App) -> usize {
        self.running_now(cx).count()
    }

    /// The status line's number: only what does something now. A chat waiting for its next
    /// message and a shell at its prompt are on the page, but they aren't at work.
    pub(super) fn at_work_count(&self, cx: &App) -> usize {
        self.running_now(cx).at_work()
    }

    /// `setView('running')`: the page, polled while it shows.
    pub(super) fn open_running(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        self.drop_settings(cx);
        self.accounts_view = None;
        self.usage_view = None;
        self.mods_view = None;
        self.scheduled_view = None;
        self.project_view = None;
        let view = match self.running.view.clone() {
            Some(v) => v,
            None => {
                let view = cx.new(RunningView::new);
                cx.subscribe_in(
                    &view,
                    window,
                    |this, _, e: &RunningEvent, window, cx| match e {
                        RunningEvent::Stop(rows) => this.stop_running(rows, cx),
                        RunningEvent::Open(row) => this.open_from_running(row, window, cx),
                        RunningEvent::Picked => this.fill_peek(cx),
                    },
                )
                .detach();
                self.running.view = Some(view.clone());
                view
            }
        };
        self.refresh_running(cx);
        self.running._poll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(SHOWN_EVERY).await;
            let open = this
                .update(cx, |this, cx| {
                    let open = this.running.view.is_some();
                    if open {
                        this.refresh_running(cx);
                    }
                    open
                })
                .unwrap_or(false);
            if !open {
                break;
            }
        }));
        // `WRAITHGRID_RUNNING_PICK=1|stop-all` (debug builds), 3 s in: the viewer opens on
        // the first row, or every row is stopped (as Stop all does once confirmed).
        if let Some(pick) = std::env::var("WRAITHGRID_RUNNING_PICK")
            .ok()
            .filter(|_| cfg!(debug_assertions))
        {
            let v = view.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if pick == "stop-all" {
                    let _ = this.update(cx, |this, cx| {
                        let rows = this.running_now(cx).all();
                        this.stop_running(&rows, cx)
                    });
                } else {
                    v.update(cx, |v, cx| v.pick_first(cx));
                }
            })
            .detach();
        }
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
    }

    /// `WRAITHGRID_OPEN=running` (debug builds): the page, after `WRAITHGRID_RUNNING_AFTER`
    /// seconds when set (so the grid starts its chats and terminals first).
    pub(super) fn open_running_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let after = std::env::var("WRAITHGRID_RUNNING_AFTER")
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        let Some(secs) = after else {
            return self.open_running(window, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(secs))
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.open_running(window, cx));
        })
        .detach();
    }

    /// What runs now into the page, and its first-seen times kept.
    fn refresh_running(&mut self, cx: &mut Context<Self>) {
        let now = wraithgrid_usage::now_ms();
        let groups = self.running_now(cx);
        let keys: Vec<String> = groups.all().iter().map(RunRow::key).collect();
        self.running.since.retain(|k, _| keys.contains(k));
        for k in keys {
            self.running.since.entry(k).or_insert(now);
        }
        // Again with the times just kept.
        let groups = self.running_now(cx);
        if let Some(view) = self.running.view.clone() {
            view.update(cx, |v, cx| v.set_groups(groups, cx));
            self.fill_peek(cx);
        }
    }

    /// Stops what the page asked (`stopRunning`); chats stay in the sidebar and start again
    /// on their next message.
    fn stop_running(&mut self, rows: &[RunRow], cx: &mut Context<Self>) {
        for r in rows {
            match r.kind {
                RunKind::Chat | RunKind::Side => {
                    if let Some(chat) = self.chats.get(&r.id) {
                        chat.update(cx, |c, cx| c.stop_from_page(cx));
                    }
                }
                RunKind::Terminal => self.host.kill(&r.id),
                RunKind::Server => {
                    if let Some(v) = self.previews.get(&r.id) {
                        v.update(cx, |v, cx| v.stop_now(cx));
                    }
                }
            }
        }
        // The rows go now (the host says so within a second); a pane not drawn while this
        // page shows still reads as ended in the sidebar, as its exit bar will say.
        let now = wraithgrid_usage::now_ms();
        for r in rows.iter().filter(|r| r.kind == RunKind::Terminal) {
            self.states.insert(r.id.clone(), "exited".into());
            if self.terminals.contains_key(&r.id) {
                (self.ended_at.write()).entry(r.id.clone()).or_insert(now);
            }
        }
        self.refresh_running(cx);
        cx.notify();
    }

    /// The viewer's "Open in project": the pane, revealed (the only way off the page).
    fn open_from_running(&mut self, row: &RunRow, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = row.open_id.clone() else {
            return;
        };
        let Some(ws) = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.panes.iter().any(|p| p.id == id))
            .map(|w| w.id.clone())
        else {
            return;
        };
        self.running.view = None;
        self.reveal_chat(&ws, &id, window, cx);
    }

    /// The viewer's content for the picked row: a chat's last items, a pty's screen (read in
    /// the background), a dev server's address and log.
    fn fill_peek(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.running.view.clone() else {
            return;
        };
        let Some((row, true)) = view.read(cx).picked() else {
            return;
        };
        match row.kind {
            RunKind::Chat | RunKind::Side => {
                let peek = self
                    .chats
                    .get(&row.id)
                    .map(|c| chat_peek(c.read(cx)))
                    .unwrap_or(Peek::Chat {
                        model: None,
                        lines: vec![],
                        total: 0,
                        waiting: None,
                    });
                view.update(cx, |v, cx| v.set_peek(peek, cx));
            }
            RunKind::Server => {
                let peek = match self.previews.get(&row.id) {
                    Some(v) => {
                        let (url, log) = v.read(cx).peek(LOG_LINES);
                        Peek::Server { url, log }
                    }
                    None => Peek::Server {
                        url: None,
                        log: vec![],
                    },
                };
                view.update(cx, |v, cx| v.set_peek(peek, cx));
            }
            RunKind::Terminal => {
                if self.running.reading {
                    return;
                }
                self.running.reading = true;
                let host = self.host.clone();
                let id = row.id.clone();
                cx.spawn(async move |this, cx| {
                    let screen = cx
                        .background_spawn(async move {
                            host.read_existing(&id)
                                .map_err(|_| "Its screen could not be read.".to_string())
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.running.reading = false;
                        if let Some(view) = this.running.view.clone() {
                            view.update(cx, |v, cx| {
                                if v.picked()
                                    .is_some_and(|(r, live)| live && r.key() == row.key())
                                {
                                    v.set_peek(Peek::Screen(Some(screen)), cx);
                                }
                            });
                        }
                    });
                })
                .detach();
            }
        }
    }
}

/// A chat's last items, read-only: thinking hidden, a turn's end only when it failed.
fn chat_peek(c: &crate::chat_view::ChatView) -> Peek {
    let thread = c.thread();
    let live =
        crate::chat_view::in_running_turn(&thread.items, thread.busy, thread.turn_started_at);
    let cwd = c.folder();
    let home = wraithgrid_core::paths::home_dir()
        .to_string_lossy()
        .into_owned();
    let items: Vec<PeekLine> = thread
        .items
        .iter()
        .enumerate()
        .filter_map(|(ix, it)| match it {
            ChatItem::User { text, images, .. } => Some(PeekLine::User(if *images > 0 {
                format!(
                    "{text} ({images} {})",
                    if *images == 1 { "image" } else { "images" }
                )
            } else {
                text.clone()
            })),
            ChatItem::Assistant { text, .. } => Some(PeekLine::Agent(text.clone())),
            ChatItem::Tool(t) => {
                use wraithgrid_chat::present::{step_text, tool_state, ToolState};
                let state = tool_state(t, live(ix, it));
                let asked = t
                    .approval
                    .as_ref()
                    .and_then(|a| a.questions.as_ref())
                    .map_or(0, Vec::len);
                if asked > 0 {
                    return Some(PeekLine::Asks {
                        n: asked,
                        waiting: state == ToolState::Waiting,
                    });
                }
                let words = step_text(t, &cwd, &home);
                Some(PeekLine::Step {
                    icon: crate::chat_view::tool_icon(t.tool_kind),
                    verb: crate::chat_view::step_verb(t.tool_kind, state),
                    text: words.text,
                    full: words.full,
                    waiting: state == ToolState::Waiting,
                    ended: match state {
                        ToolState::Denied => Some("denied"),
                        ToolState::Stopped => Some("stopped"),
                        _ => None,
                    },
                })
            }
            ChatItem::Notice { text, level, .. } => Some(PeekLine::Note {
                text: text.clone(),
                error: *level == wraithgrid_chat::ItemLevel::Error,
            }),
            ChatItem::Handoff { divider, .. } => Some(PeekLine::Note {
                text: divider.clone(),
                error: false,
            }),
            ChatItem::Turn { error: Some(e), .. } => Some(PeekLine::Note {
                text: e.clone(),
                error: true,
            }),
            ChatItem::Turn { .. } | ChatItem::Thinking { .. } => None,
        })
        .collect();
    let total = items.len();
    let lines = items[total.saturating_sub(PEEK_ITEMS)..].to_vec();
    let waiting = thread
        .busy
        .then(|| thread.pending_approval())
        .flatten()
        .map(|t| {
            if t.approval
                .as_ref()
                .is_some_and(|a| a.questions.as_ref().is_some_and(|q| !q.is_empty()))
            {
                "it asks a question.".to_string()
            } else {
                let what = if t.subtitle.is_empty() {
                    &t.name
                } else {
                    &t.subtitle
                };
                format!("approve “{what}”.")
            }
        });
    Peek::Chat {
        model: thread.model.clone(),
        lines,
        total,
        waiting,
    }
}
