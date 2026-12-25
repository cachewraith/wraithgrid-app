//! A project's page (`ProjectView.tsx`), as Claude's Projects page shows one: its title with
//! the project's icon, the New chat button; its team, actions, MCP servers and worktree setup
//! (`project_sections.rs`); its open chats and the ones closed here (History), which reopen
//! and carry on their conversation; a search over both, deleting a chat after asking
//! (`DeleteChatDialog.tsx`), and the sessions its CLIs keep that are no chat here yet.

use crate::tokens::cpx;
use std::collections::HashMap;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::page::{self, btn, pal, z, Btn, PageWidth};
use crate::project_sections::{
    ActionsSection, CliSessionsSection, McpSection, MemorySection, WorktreeSection,
};
use wraithgrid_core::config::{Account, Config, Pane};
use wraithgrid_core::paths::{contract_home, expand_home, home_dir};

use crate::team_section::TeamSection;

pub enum ProjectPageEvent {
    /// Show an open chat.
    Reveal(String),
    /// Reopen a History chat: (project, pane).
    Reopen(String, String),
    /// Delete a chat, open or in History: (project, pane).
    Delete(String, String),
    NewChat,
    Close,
}

/// Every word of the query appears in the title, account or folder (`matchesQuery`).
fn matches(q: &str, fields: &[&str]) -> bool {
    let hay = fields.join(" ").to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

/// `ago`: `now`, `5m`, `3h`, `2d`, `4w`.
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

/// `PANE_STATUS_LABEL`.
fn status_label(s: &str) -> &'static str {
    crate::dialogs::pane_status_label(s)
}

/// "~/proj · 1 open · 2 in history".
fn summary(folder: Option<String>, open: usize, history: usize) -> String {
    [
        folder,
        Some(format!("{open} open")),
        (history > 0).then(|| format!("{history} in history")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Asked before a chat is deleted: (pane, title, open, busy).
struct Confirm {
    pane: String,
    title: String,
    open: bool,
    busy: bool,
}

pub struct ProjectView {
    focus: FocusHandle,
    config: Config,
    ws_id: String,
    /// Each pane's status, as `PaneStatus` names it.
    statuses: HashMap<String, &'static str>,
    query: Entity<InputState>,
    confirm: Option<Confirm>,
    /// A chat row's right-click menu: the chat, whether it is open, where.
    menu: Option<(Pane, bool, Point<Pixels>)>,
    /// The project's team (#79), under the header.
    team: Entity<TeamSection>,
    actions: Entity<ActionsSection>,
    mcp: Entity<McpSection>,
    /// The folder's project memory.
    memory: Entity<MemorySection>,
    worktrees: Entity<WorktreeSection>,
    cli: Entity<CliSessionsSection>,
    width: PageWidth,
    /// The sections beside or under the chats have little room.
    tight: page::Tight,
    scroll: ScrollHandle,
    /// Opened from "Import a session…": scrolled to CLI sessions until they have loaded.
    anchor_cli: bool,
}

/// Page widths (CSS px): sections with columns of their own above the first, two columns above
/// the second.
const TIGHT: f32 = 560.;
const BESIDE: f32 = 900.;

/// A chat row's hover group: it shows the row's trash button.
const ROW: &str = "pj-row";

impl ProjectView {
    pub fn new(
        config: Config,
        ws_id: String,
        statuses: HashMap<String, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats…"));
        cx.observe(&query, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(30))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
        let width = PageWidth::default();
        let tight = page::Tight::default();
        let team = cx.new(|_| {
            TeamSection::new(
                config.clone(),
                ws_id.clone(),
                statuses.clone(),
                tight.clone(),
            )
        });
        let actions = cx.new(|_| ActionsSection::new(config.clone(), ws_id.clone(), tight.clone()));
        let mcp = cx.new(|cx| McpSection::new(config.clone(), ws_id.clone(), tight.clone(), cx));
        let memory = cx.new(|_| MemorySection::new(config.clone(), ws_id.clone(), tight.clone()));
        let worktrees = cx.new(|cx| {
            WorktreeSection::new(config.clone(), ws_id.clone(), window, cx)
                .with_width(width.clone(), tight.clone())
        });
        let cli = cx.new(|cx| CliSessionsSection::new(config.clone(), ws_id.clone(), cx));
        ProjectView {
            focus: cx.focus_handle(),
            config,
            ws_id,
            statuses,
            query,
            confirm: None,
            menu: None,
            team,
            actions,
            mcp,
            memory,
            worktrees,
            cli,
            width,
            tight,
            scroll: ScrollHandle::new(),
            anchor_cli: false,
        }
    }

    /// The palette's "Import a session from claude/codex…" (`openCliSessions`): CLI sessions
    /// open, scrolled into view (the page's last section).
    pub fn show_cli_sessions(&mut self, cx: &mut Context<Self>) {
        self.anchor_cli = true;
        cx.notify();
    }

    pub fn team(&self) -> Entity<TeamSection> {
        self.team.clone()
    }

    /// The sections whose saving and running the window does (`shell/project_page.rs`).
    pub fn sections(
        &self,
    ) -> (
        Entity<ActionsSection>,
        Entity<WorktreeSection>,
        Entity<CliSessionsSection>,
    ) {
        (
            self.actions.clone(),
            self.worktrees.clone(),
            self.cli.clone(),
        )
    }

    pub fn set_data(
        &mut self,
        config: Config,
        statuses: HashMap<String, &'static str>,
        cx: &mut Context<Self>,
    ) {
        self.team
            .update(cx, |t, cx| t.set_data(config.clone(), statuses.clone(), cx));
        self.actions
            .update(cx, |s, cx| s.set_data(config.clone(), cx));
        self.mcp.update(cx, |s, cx| s.set_data(config.clone(), cx));
        let ws_id = self.ws_id.clone();
        self.memory
            .update(cx, |s, cx| s.set_data(config.clone(), &ws_id, cx));
        self.worktrees
            .update(cx, |s, cx| s.set_data(config.clone(), cx));
        self.cli.update(cx, |s, cx| s.set_data(config.clone(), cx));
        self.config = config;
        self.statuses = statuses;
        cx.notify();
    }

    fn ask_delete(&mut self, pane: &Pane, open: bool, cx: &mut Context<Self>) {
        // "Confirm before deleting a chat" off: straight away (`requestDeleteChat`).
        let ask = self
            .config
            .settings
            .prefs
            .get("confirmDeleteChat")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !ask {
            cx.emit(ProjectPageEvent::Delete(
                self.ws_id.clone(),
                pane.id.clone(),
            ));
            return;
        }
        let busy = matches!(
            self.statuses.get(&pane.id).copied(),
            Some("running" | "starting" | "approval" | "background")
        );
        self.confirm = Some(Confirm {
            pane: pane.id.clone(),
            title: pane.title.clone(),
            open,
            busy,
        });
        cx.notify();
    }

    /// Open (or Reopen) and Delete chat…, like the row's click and its trash button.
    fn row_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (pane, open, at) = self.menu.clone()?;
        let p = pal(cx);
        let size = window.viewport_size();
        let item = |id: &'static str, label: &'static str, icon: Option<&str>, danger: bool| {
            let color = if danger { p.err } else { p.tx };
            div()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(label)
                .h(z(30.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(8.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .text_color(color)
                .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
                .children(icon.and_then(|i| crate::icons::named(i, z(14.), color)))
                .child(label)
        };
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.menu = None;
            cx.notify();
        };
        let (ws_id, first, del) = (self.ws_id.clone(), pane.id.clone(), pane.clone());
        let menu = div()
            .id("pj-menu")
            .role(Role::Menu)
            .aria_label(format!("Chat {}", pane.title))
            .absolute()
            .left(at.x.min(size.width - cpx(210.)))
            .top(at.y.min(size.height - cpx(90.)))
            .w(cpx(200.))
            .p(z(4.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(p.line)
            .bg(p.panel)
            .shadow_lg()
            .text_size(z(13.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                item(
                    "pj-menu-open",
                    if open { "Open" } else { "Reopen" },
                    None,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    cx.emit(if open {
                        ProjectPageEvent::Reveal(first.clone())
                    } else {
                        ProjectPageEvent::Reopen(ws_id.clone(), first.clone())
                    });
                })),
            )
            .child(div().h(px(1.)).my(z(4.)).bg(p.hair))
            .child(
                item("pj-menu-del", "Delete chat…", Some("Trash"), true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        close(this, cx);
                        this.ask_delete(&del, open, cx);
                    },
                )),
            );
        // A scrim over the window closes the menu on any click outside it.
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("pj-scrim")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| close(this, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, _, cx| close(this, cx)),
                        )
                        .child(crate::motion::fade_in(menu, "pj-menu-in", 110)),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// `.pj-hrow`: a chat row (`.pj-row`: title, account, state) and its trash button.
    #[allow(clippy::too_many_arguments)]
    fn chat_row(
        &self,
        id: String,
        title: String,
        account: Option<&Account>,
        loud: bool,
        state: AnyElement,
        trash_id: String,
        cx: &App,
    ) -> (Stateful<Div>, Stateful<Div>) {
        let p = pal(cx);
        let del_label = format!("Delete {title}");
        let name = account.map_or("shell", |a| a.name.as_str());
        let row = div()
            .id(SharedString::from(id))
            .a11y_button(format!("{title} ({name})"))
            .cursor_pointer();
        let row = page::line(row, 40., cx)
            .flex_1()
            .min_w(px(0.))
            // Room for the trash button.
            .pr(z(40.))
            .child(match account {
                Some(a) => crate::shell::provider_mark(a.cli.as_str(), &a.name, 14., cx),
                None => crate::icons::named_or_blank("Terminal", z(14.), p.fa).into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(if loud {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(p.tx)
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(z(150.))
                    .truncate()
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .min_w(z(72.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(z(6.))
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(state),
            );
        let trash = div()
            .id(SharedString::from(trash_id))
            .a11y_button(del_label)
            .tooltip(|window, cx| crate::tooltip::tip("Delete chat").build(window, cx))
            .absolute()
            // With the pointer on the row, or the keyboard on the button.
            .opacity(0.)
            .group_hover(ROW, |d| d.opacity(1.))
            .focus_visible(|d| d.opacity(1.))
            .right(z(0.))
            .top(relative(0.5))
            .mt(z(-14.))
            .size(z(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r2())
            .cursor_pointer()
            .text_color(p.fa)
            .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
            .hover(|d| d.text_color(p.err))
            .children(crate::icons::named("Trash", z(14.), p.fa));
        (row, trash)
    }
}

impl EventEmitter<ProjectPageEvent> for ProjectView {}

impl Focusable for ProjectView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let now = wraithgrid_usage::now_ms();
        if self.anchor_cli {
            // CLI sessions is the last section: open it and keep the page at its end until
            // the CLIs answered (the list grows when they do).
            let done = self.cli.update(cx, |s, cx| s.reveal(cx));
            self.scroll.scroll_to_bottom();
            if done {
                self.anchor_cli = false;
            } else {
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        }
        let row_menu = self.row_menu(window, cx);
        let Some(ws) = self
            .config
            .workspaces
            .iter()
            .find(|w| w.id == self.ws_id)
            .or_else(|| self.config.workspaces.first())
            .cloned()
        else {
            return div().id("project");
        };
        let name_of = |id: Option<&String>| {
            id.and_then(|id| self.config.account(id))
                .map_or("shell".to_string(), |a| a.name.clone())
        };
        let account_of = |id: Option<&String>| id.and_then(|id| self.config.account(id));
        let home = home_dir().to_string_lossy().into_owned();
        let mut folders: Vec<&str> = ws
            .panes
            .iter()
            .chain(ws.history.iter().map(|h| &h.pane))
            .map(|p| p.cwd.as_str())
            .collect();
        folders.sort();
        folders.dedup();
        let folder =
            (folders.len() == 1).then(|| contract_home(&expand_home(folders[0], &home), &home));
        let q = self.query.read(cx).value().to_string();
        let open: Vec<&Pane> = ws
            .panes
            .iter()
            .filter(|p| matches(&q, &[&p.title, &name_of(p.account_id.as_ref()), &p.cwd]))
            .collect();
        let history: Vec<_> = ws
            .history
            .iter()
            .filter(|h| {
                matches(
                    &q,
                    &[
                        &h.pane.title,
                        &name_of(h.pane.account_id.as_ref()),
                        &h.pane.cwd,
                    ],
                )
            })
            .collect();
        let total = ws.panes.len() + ws.history.len();

        let mut open_rows: Vec<AnyElement> = vec![];
        for pn in open.iter() {
            let status = self.statuses.get(&pn.id).copied();
            let busy = matches!(status, Some("running" | "starting" | "background"));
            let loud = matches!(status, Some("approval" | "login" | "exited"));
            let color = match status {
                Some("approval" | "login") => p.warn,
                Some("exited") => p.err,
                _ => p.fa,
            };
            let state = div()
                .flex()
                .items_center()
                .gap(z(6.))
                .text_color(color)
                .when(busy, |d| {
                    let id = SharedString::from(format!("pj-spin-{}", pn.id));
                    d.child(if status == Some("background") {
                        page::spinner_bg(id, 11., p.ok)
                    } else {
                        page::spinner(id, 11., p.ok)
                    })
                })
                .when(status == Some("background"), |d| {
                    d.child(status_label("background"))
                })
                .when_some(status.filter(|_| loud), |d, s| d.child(status_label(s)))
                .into_any_element();
            let (reveal, del) = (pn.id.clone(), (*pn).clone());
            let (row, trash) = self.chat_row(
                format!("pj-open-{}", pn.id),
                pn.title.clone(),
                account_of(pn.account_id.as_ref()),
                true,
                state,
                format!("pj-del-{}", pn.id),
                cx,
            );
            let pane = (*pn).clone();
            open_rows.push(
                div()
                    .group(ROW)
                    .relative()
                    .flex()
                    .child(
                        row.on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ProjectPageEvent::Reveal(reveal.clone()))
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.menu = Some((pane.clone(), true, e.position));
                                cx.notify();
                            }),
                        ),
                    )
                    .child(trash.on_click(
                        cx.listener(move |this, _, _, cx| this.ask_delete(&del, true, cx)),
                    ))
                    .into_any_element(),
            );
        }
        let mut history_rows: Vec<AnyElement> = vec![];
        for h in history.iter() {
            let (ws_id, reopen, del) = (ws.id.clone(), h.pane.id.clone(), h.pane.clone());
            let (row, trash) = self.chat_row(
                format!("pj-hist-{}", h.pane.id),
                h.pane.title.clone(),
                account_of(h.pane.account_id.as_ref()),
                false,
                div().child(ago(h.closed_at, now)).into_any_element(),
                format!("pj-hdel-{}", h.pane.id),
                cx,
            );
            let pane = h.pane.clone();
            history_rows.push(
                div()
                    .group(ROW)
                    .relative()
                    .flex()
                    .child(
                        row.tooltip(|window, cx| {
                            crate::tooltip::tip("Reopen and carry on this conversation")
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ProjectPageEvent::Reopen(ws_id.clone(), reopen.clone()))
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.menu = Some((pane.clone(), false, e.position));
                                cx.notify();
                            }),
                        ),
                    )
                    .child(trash.on_click(
                        cx.listener(move |this, _, _, cx| this.ask_delete(&del, false, cx)),
                    ))
                    .into_any_element(),
            );
        }

        let new_chat = btn(
            "pj-new-chat",
            "New chat",
            Some("Compose"),
            Btn::Primary,
            false,
            true,
            cx,
        )
        .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectPageEvent::NewChat)))
        .into_any_element();
        let icon = crate::shell::project_mark(&ws.icon, 22., p.mu);
        let head = page::header(
            ws.name.clone(),
            Some(icon),
            Some(summary(folder, ws.panes.len(), ws.history.len())),
            vec![new_chat],
            cx,
        );
        let search = page::field(&self.query, false, false, cx);
        let list_section = |label: &'static str, rows: Vec<AnyElement>, cx: &App| {
            div()
                .id(label)
                .role(Role::Group)
                .aria_label(label)
                .flex()
                .flex_col()
                .child(page::counted_head(label, rows.len(), cx))
                .child(div().flex().flex_col().children(rows))
        };
        // From 900px what the project keeps stands beside the chats, else under them.
        let (outer, column) =
            page::page_at("project-scroll", &self.width, &[TIGHT, 760., BESIDE], cx);
        let width = self.width.get();
        let beside = width > BESIDE;
        self.tight.set(beside || width <= TIGHT);
        let block = || div().min_w(px(0.)).flex().flex_col().gap(z(page::PAGE_GAP));
        let chats = block()
            .when(total > 0, |d| d.child(search))
            .when(total == 0, |d| {
                d.child(page::empty(
                    "No chats yet",
                    "Start one in this project; it shows up here, and stays in History after you close it.",
                    cx,
                ))
            })
            .when(!open_rows.is_empty(), |d| {
                d.child(list_section("Open", open_rows, cx))
            })
            .when(!history_rows.is_empty(), |d| {
                d.child(list_section("History", history_rows, cx))
            })
            .when(total > 0 && open.is_empty() && history.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(z(13.))
                        .text_color(p.fa)
                        .child(format!("No chats match “{q}”.")),
                )
            });
        let kept = block()
            .child(self.team.clone())
            .child(self.actions.clone())
            .when(self.memory.read(cx).any(), |d| d.child(self.memory.clone()))
            .child(self.mcp.clone())
            .when(ws.machine_id.is_none(), |d| d.child(self.worktrees.clone()));
        let column = if beside {
            let side = (width * 0.3).clamp(300., 380.);
            column.max_w(z(page::PAGE_WIDE)).child(head).child(
                div()
                    .flex()
                    .items_start()
                    .gap(z(48.))
                    .child(chats.flex_1().child(self.cli.clone()))
                    .child(kept.w(z(side)).flex_none()),
            )
        } else {
            column
                .child(head)
                .child(chats)
                .child(kept)
                .child(self.cli.clone())
        };

        div()
            .id("project")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(p.bg)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    if this.menu.take().is_some() || this.confirm.take().is_some() {
                        cx.notify();
                    } else {
                        cx.emit(ProjectPageEvent::Close);
                    }
                }
            }))
            .child(
                outer
                    .track_scroll(&self.scroll)
                    .child(crate::motion::rise_in(column, "pj-rise", 190, 6.)),
            )
            .when_some(self.confirm.as_ref(), |d, c| {
                let (ws_id, pane) = (ws.id.clone(), c.pane.clone());
                let body = if c.open {
                    format!(
                        "{}The chat closes and does not go to History.",
                        if c.busy {
                            "It is still working and will be stopped. "
                        } else {
                            ""
                        }
                    )
                } else {
                    "It is removed from History and can no longer be reopened here.".into()
                };
                // `DeleteChatDialog` (`.dlg.w4`, an alertdialog): over the window, a click
                // beside it keeps the chat.
                let title = format!("Delete “{}”?", c.title);
                d.child(crate::settings::screen::dialog_layer(
                    "pj-delete-dialog",
                    title.clone(),
                    440.,
                    vec![
                        crate::settings::screen::dialog_head(None, title).into_any_element(),
                        crate::settings::screen::dialog_body()
                            .child(
                                div()
                                    .text_size(z(13.))
                                    .line_height(relative(1.6))
                                    .text_color(p.mu)
                                    .child(body),
                            )
                            .into_any_element(),
                        crate::settings::screen::dialog_foot()
                            .child(
                                btn("pj-keep", "Keep it", None, Btn::Ghost, false, true, cx)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn(
                                    "pj-delete",
                                    "Delete chat",
                                    None,
                                    Btn::Danger,
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.confirm = None;
                                        cx.emit(ProjectPageEvent::Delete(
                                            ws_id.clone(),
                                            pane.clone(),
                                        ));
                                    },
                                )),
                            )
                            .into_any_element(),
                    ],
                    cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    }),
                    window,
                    cx,
                ))
            })
            .children(row_menu)
    }
}

#[cfg(test)]
mod tests {
    use super::{ago, matches, summary};

    #[test]
    fn summary_and_search() {
        assert_eq!(summary(Some("~/proj".into()), 1, 0), "~/proj · 1 open");
        assert_eq!(summary(None, 0, 2), "0 open · 2 in history");
        assert!(matches("chat lo", &["chat long", "work", "~/proj"]));
        assert!(!matches("mid", &["chat long", "work", "~/proj"]));
        assert_eq!(ago(0, 90_000), "1m");
    }
}
