//! Scheduled chats (`ScheduledView.tsx`, #77): queued "send later" messages, the jobs with
//! their next and last run, and the dialog that makes or edits one. When a job runs, and what a
//! run does, is the `wraithgrid-schedule` crate's; the window runs them.

mod events;

use std::sync::Arc;

use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::page::{self, btn, icon_btn, pal, z, Btn, PageWidth};
use wraithgrid_core::config::{
    is_chat_model, Config, ScheduleTarget, ScheduleWhen, ScheduledJob, Workspace,
};
use wraithgrid_core::ids::new_id;
use wraithgrid_core::types::{ChatEffort, ChatMode};
use wraithgrid_schedule::events::Engine;
use wraithgrid_schedule::{
    default_once_at, describe_when, fmt_when, is_time, parse_local, upcoming,
};
use wraithgrid_usage::format::fmt_until;

use events::EventForm;

pub enum ScheduledEvent {
    /// Save a job; `folder`: also give its project this folder (it had none).
    Save(Box<ScheduledJob>, Option<String>),
    Toggle(String, bool),
    Delete(String),
    RunNow(String),
    /// Show a chat a job ran in: (project, pane).
    OpenChat(String, String),
    Close,
}

const DAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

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

/// The machine's time zone name (`Europe/Paris`), else its UTC offset.
fn zone_name() -> String {
    if let Some(tz) = std::env::var("TZ").ok().filter(|t| !t.is_empty()) {
        return tz.trim_start_matches(':').to_string();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let p = p.to_string_lossy().into_owned();
            p.split_once("zoneinfo/").map(|(_, z)| z.to_string())
        })
        .unwrap_or_else(|| chrono::Local::now().format("UTC%:z").to_string())
}

fn mode_label(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Default => "Ask before edits",
        ChatMode::AcceptEdits => "Accept edits",
        ChatMode::Plan => "Plan",
        ChatMode::Auto => "Auto",
        ChatMode::DontAsk => "Don't ask",
        ChatMode::BypassPermissions => "Full access",
    }
}

/// Where a job's run goes, as its card says it.
fn target_text(job: &ScheduledJob, ws: Option<&Workspace>) -> String {
    match &job.target {
        ScheduleTarget::New => "new chat".into(),
        ScheduleTarget::Chat { pane_id } => {
            let title = ws.and_then(|w| {
                w.panes
                    .iter()
                    .find(|p| &p.id == pane_id)
                    .or_else(|| w.history.iter().map(|h| &h.pane).find(|p| &p.id == pane_id))
                    .map(|p| p.title.clone())
            });
            format!("continues “{}”", title.as_deref().unwrap_or("a chat"))
        }
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").to_string()
}

pub struct ScheduledView {
    focus: FocusHandle,
    config: Config,
    /// What the jobs that wait for events (#284) say of themselves.
    engine: Arc<Engine>,
    /// The job whose menu is open, and where; the item the arrow keys are on.
    menu: Option<(String, Point<Pixels>)>,
    menu_at: usize,
    menu_focus: FocusHandle,
    /// Where the pointer last was over the menu: only a real move takes the arrow keys' place.
    menu_mouse: Option<Point<Pixels>>,
    width: PageWidth,
    /// Whether the list was last drawn in two columns: the width is measured as it paints, so
    /// a change draws again on the next frame.
    two_columns: bool,
    dialog: Option<Entity<JobDialog>>,
}

impl ScheduledView {
    pub fn new(config: Config, engine: Arc<Engine>, cx: &mut Context<Self>) -> Self {
        // Next/last times move on their own: draw again every 30s.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(30))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
        ScheduledView {
            focus: cx.focus_handle(),
            config,
            engine,
            menu: None,
            menu_at: 0,
            menu_focus: cx.focus_handle(),
            menu_mouse: None,
            dialog: None,
            width: PageWidth::default(),
            two_columns: true,
        }
    }

    /// New data from the window (a run recorded, a job saved).
    pub fn set_config(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    pub fn open_job(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.dialog = None;
        let existing = id.and_then(|id| self.config.schedules.iter().find(|j| j.id == id).cloned());
        let (config, engine) = (self.config.clone(), self.engine.clone());
        let dialog = cx.new(|cx| JobDialog::new(&config, engine, existing, window, cx));
        cx.subscribe_in(&dialog, window, |this, _, event: &JobEvent, window, cx| {
            match event {
                JobEvent::Save(job, folder) => {
                    cx.emit(ScheduledEvent::Save(job.clone(), folder.clone()));
                }
                JobEvent::OpenChat(ws, pane) => {
                    cx.emit(ScheduledEvent::OpenChat(ws.clone(), pane.clone()));
                }
                JobEvent::Cancel => {}
            }
            this.dialog = None;
            window.focus(&this.focus, cx);
            cx.notify();
        })
        .detach();
        dialog.update(cx, |d, cx| d.focus(window, cx));
        self.dialog = Some(dialog);
        cx.notify();
    }
}

impl EventEmitter<ScheduledEvent> for ScheduledView {}

impl Focusable for ScheduledView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A job menu's items (`ContextMenu` in `ScheduledView.tsx`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAct {
    Run,
    Edit,
    Duplicate,
    LastChat,
    Delete,
}

impl ScheduledView {
    /// The job's menu, opened at `at` with its first item ready for the arrow keys.
    fn open_menu(
        &mut self,
        id: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some((id, at));
        self.menu_at = 0;
        self.menu_mouse = Some(at);
        window.focus(&self.menu_focus, cx);
        // Again once it is drawn: a click that opened it may move focus after this.
        cx.on_next_frame(window, |this, window, cx| {
            if this.menu.is_some() {
                window.focus(&this.menu_focus, cx);
            }
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// What the open menu holds for its job: Open last chat only after a run made one.
    fn menu_items(&self) -> Vec<(MenuAct, &'static str)> {
        let Some(job) = self
            .menu
            .as_ref()
            .and_then(|(id, _)| self.config.schedules.iter().find(|j| &j.id == id))
        else {
            return vec![];
        };
        let mut items = vec![
            (MenuAct::Run, "Run now"),
            (MenuAct::Edit, "Edit"),
            (MenuAct::Duplicate, "Duplicate"),
        ];
        if job.runs.iter().any(|r| r.pane_id.is_some()) {
            items.push((MenuAct::LastChat, "Open last chat"));
        }
        items.push((MenuAct::Delete, "Delete"));
        items
    }

    fn menu_pick(&mut self, act: MenuAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self
            .menu
            .as_ref()
            .and_then(|(id, _)| self.config.schedules.iter().find(|j| &j.id == id))
            .cloned()
        else {
            return;
        };
        self.close_menu(window, cx);
        match act {
            MenuAct::Run => cx.emit(ScheduledEvent::RunNow(job.id)),
            MenuAct::Edit => self.open_job(Some(job.id), window, cx),
            MenuAct::Duplicate => {
                let mut copy = job;
                copy.id = new_id("j");
                copy.runs.clear();
                copy.next_at = None;
                cx.emit(ScheduledEvent::Save(Box::new(copy), None));
            }
            MenuAct::LastChat => {
                if let Some(pane) = job.runs.iter().find_map(|r| r.pane_id.clone()) {
                    cx.emit(ScheduledEvent::OpenChat(job.ws_id, pane));
                }
            }
            MenuAct::Delete => cx.emit(ScheduledEvent::Delete(job.id)),
        }
    }

    /// The job's menu (`ContextMenu`): Run now, Edit, Duplicate, Open last chat, Delete. Items
    /// are `.cm-it` (34px, 13.5px); ↑/↓ move between them, Enter picks, Esc or Tab closes.
    fn job_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, at) = self.menu.clone()?;
        let items = self.menu_items();
        if items.is_empty() {
            return None;
        }
        let p = pal(cx);
        let size = window.viewport_size();
        let count = items.len();
        let height = px(12. + 34. * count as f32 + 9.);
        let list: Vec<AnyElement> = items
            .into_iter()
            .enumerate()
            .flat_map(|(i, (act, label))| {
                let danger = act == MenuAct::Delete;
                let color = if danger { p.err } else { p.tx };
                // `.cm-sep` above Delete.
                let sep = danger.then(|| {
                    div()
                        .h(px(1.))
                        .my(z(4.))
                        .mx(z(4.))
                        .bg(p.hair)
                        .into_any_element()
                });
                let item = div()
                    .id(SharedString::from(format!("sch-m-{i}")))
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .min_h(z(34.))
                    .pt(z(4.))
                    .pb(z(4.))
                    .pl(z(10.))
                    .pr(z(12.))
                    .flex()
                    .items_center()
                    .rounded(z(7.))
                    .cursor_pointer()
                    .text_color(color)
                    .when(self.menu_at == i, |d| d.bg(p.fill2))
                    .hover(move |d| d.bg(p.fill2))
                    .child(label)
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        if this.menu_mouse.replace(e.position) == Some(e.position) {
                            return;
                        }
                        if this.menu_at != i {
                            this.menu_at = i;
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.menu_pick(act, window, cx)),
                    )
                    .into_any_element();
                sep.into_iter().chain(std::iter::once(item))
            })
            .collect();
        let menu = div()
            .id("sch-menu")
            .role(Role::Menu)
            .aria_label("Job")
            .track_focus(&self.menu_focus)
            .absolute()
            .left(at.x.min(size.width - px(214.)).max(px(4.)))
            .top(at.y.min(size.height - height - px(4.)).max(px(4.)))
            .min_w(px(210.))
            .p(z(6.))
            .flex()
            .flex_col()
            // `.cm`: `--pop-r`, no border but the edge ring and the soft shadows.
            .rounded(z(12.))
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .text_size(z(13.5))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                match e.keystroke.key.as_str() {
                    "down" => this.menu_at = (this.menu_at + 1) % count,
                    "up" => this.menu_at = (this.menu_at + count - 1) % count,
                    "home" => this.menu_at = 0,
                    "end" => this.menu_at = count - 1,
                    "enter" | "space" => {
                        if let Some((act, _)) = this.menu_items().get(this.menu_at).copied() {
                            this.menu_pick(act, window, cx);
                        }
                        return;
                    }
                    "escape" | "tab" => return this.close_menu(window, cx),
                    _ => return,
                }
                cx.notify();
            }))
            .children(list);
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("sch-scrim")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
                        )
                        .child(crate::motion::fade_in(menu, "sch-menu-in", 110)),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

impl Render for ScheduledView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let tz = chrono::Local;
        let now = wraithgrid_usage::now_ms();
        let menu = self.job_menu(window, cx);
        let next_text = |j: &ScheduledJob| match j.next_at {
            _ if matches!(j.when, ScheduleWhen::Event(_)) => {
                events::next_text(&self.engine.status(j, now), &tz, now)
            }
            Some(n) => format!(
                "{} · {}",
                fmt_when(&tz, n, now),
                if n > now {
                    format!("in {}", fmt_until(n, now))
                } else {
                    "now".into()
                }
            ),
            None if matches!(j.when, ScheduleWhen::Reset { .. }) => "after the reset".into(),
            None => "–".into(),
        };
        let ws_of = |id: &str| self.config.workspaces.iter().find(|w| w.id == id);
        let jobs: Vec<&ScheduledJob> = self
            .config
            .schedules
            .iter()
            .filter(|j| !j.one_shot)
            .collect();
        let queued: Vec<&ScheduledJob> = self
            .config
            .schedules
            .iter()
            .filter(|j| j.one_shot)
            .collect();
        // `.sch-where`: the project's icon and name, then the account's mark and name.
        let where_line = |ws: Option<&Workspace>, extra: Vec<AnyElement>, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap(z(5.))
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(z(12.))
                .text_color(color)
                .when_some(ws, |d, w| {
                    d.child(crate::shell::project_mark(&w.icon, 14., p.mu))
                })
                .child(ws.map_or("project missing".to_string(), |w| w.name.clone()))
                .children(extra)
        };

        let queued_cards: Vec<AnyElement> = queued
            .iter()
            .map(|j| {
                let ws = ws_of(&j.ws_id);
                let title = match &j.target {
                    ScheduleTarget::Chat { pane_id } => ws
                        .and_then(|w| w.panes.iter().find(|p| &p.id == pane_id))
                        .map(|p| p.title.clone()),
                    ScheduleTarget::New => None,
                };
                let (cancel, send) = (j.id.clone(), j.id.clone());
                let when = match j.next_at {
                    None => "after the reset".to_string(),
                    Some(_) => next_text(j),
                };
                div()
                    .min_w(px(0.))
                    .pl(z(14.))
                    .pr(z(10.))
                    .py(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(12.))
                    .rounded(z(10.))
                    .bg(p.tx.opacity(0.04))
                    .text_color(p.fa)
                    .children(crate::icons::react("Clock", z(14.), p.fa))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(z(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.tx)
                                    .child(first_line(&j.prompt)),
                            )
                            .child(
                                where_line(
                                    ws,
                                    vec![
                                        div().child("·").into_any_element(),
                                        div()
                                            .child(format!(
                                                "“{}”",
                                                title.as_deref().unwrap_or("a chat")
                                            ))
                                            .into_any_element(),
                                        div().child("·").into_any_element(),
                                        div().child(when).into_any_element(),
                                    ],
                                    p.mu,
                                )
                                .mt(z(2.)),
                            ),
                    )
                    .child(
                        btn(
                            SharedString::from(format!("q-cancel-{}", j.id)),
                            "Cancel",
                            None,
                            Btn::Ghost,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ScheduledEvent::Delete(cancel.clone()))
                        })),
                    )
                    .child(
                        btn(
                            SharedString::from(format!("q-send-{}", j.id)),
                            "Send now",
                            None,
                            Btn::Plain,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ScheduledEvent::RunNow(send.clone()))
                        })),
                    )
                    .into_any_element()
            })
            .collect();

        // `@container main (max-width: 760px)`.
        let two_columns = self.width.get() > 760.;
        self.two_columns = two_columns;
        cx.on_next_frame(window, |this, _, cx| {
            if (this.width.get() > 760.) != this.two_columns {
                cx.notify();
            }
        });
        let cards: Vec<AnyElement> = jobs
            .iter()
            .map(|j| {
                let ws = ws_of(&j.ws_id);
                let account = self.config.account(&j.account_id);
                let last = j.runs.first();
                let id = j.id.clone();
                let enabled = j.enabled;
                let quiet = if enabled { p.mu } else { p.fa };
                let tone = |r: &str| match r {
                    "done" => p.ok,
                    "failed" | "missed" => p.err,
                    _ => p.warn,
                };
                // `.sw`: the accent when on, a knob that slides.
                let switch = {
                    let id = id.clone();
                    let on_bg = crate::theme::accent(cx);
                    div()
                        .id(SharedString::from(format!("sw-{}", j.id)))
                        .role(Role::Switch)
                        .aria_label(if enabled { "Turn off" } else { "Turn on" })
                        .aria_toggled(if enabled {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .ml_auto()
                        .flex_none()
                        .w(z(38.))
                        .h(z(23.))
                        .rounded(z(12.))
                        .p(z(2.))
                        .flex()
                        .when(enabled, |d| d.justify_end())
                        .bg(if enabled { on_bg } else { p.tx.opacity(0.17) })
                        .cursor_pointer()
                        .child(
                            div()
                                .size(z(19.))
                                .rounded_full()
                                .bg(gpui_kit::white())
                                .shadow_sm(),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(ScheduledEvent::Toggle(id.clone(), !enabled));
                        }))
                };
                let mut who: Vec<AnyElement> = vec![div().child("·").into_any_element()];
                if let Some(a) = account {
                    who.push(crate::shell::provider_mark(
                        a.cli.as_str(),
                        &a.name,
                        12.,
                        cx,
                    ));
                }
                who.push(
                    div()
                        .child(account.map_or("account missing".to_string(), |a| a.name.clone()))
                        .into_any_element(),
                );
                let cell = |k: &'static str, v: AnyElement| {
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(z(2.))
                        .child(div().text_size(z(11.)).text_color(p.fa).child(k))
                        .child(v)
                };
                let next = div()
                    .truncate()
                    .text_size(z(11.))
                    .text_color(quiet)
                    .child(if enabled { next_text(j) } else { "off".into() })
                    .into_any_element();
                let last_el = match last {
                    Some(r) => div()
                        .flex()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(z(11.))
                        .text_color(quiet)
                        .child(if r.result == "running" {
                            // `.sch-r.working`: the sidebar's sweep on the word, in `--ok`.
                            crate::motion::sweep(
                                div(),
                                SharedString::from(format!("sch-run-{}", j.id)),
                                r.result.clone(),
                                p.ok,
                                p.ok,
                                p.mu,
                            )
                        } else {
                            div()
                                .text_color(tone(&r.result))
                                .child(r.result.clone())
                                .into_any_element()
                        })
                        .child(" · ")
                        .child(div().truncate().child(
                            if !r.note.is_empty() && r.result != "done" {
                                r.note.clone()
                            } else if matches!(j.when, ScheduleWhen::Event(_)) {
                                format!("{} · {}", ago(r.at, now), r.started_by)
                            } else {
                                ago(r.at, now)
                            },
                        ))
                        .into_any_element(),
                    None => div()
                        .text_size(z(11.))
                        .text_color(quiet)
                        .child("–")
                        .into_any_element(),
                };
                let (open, more, right) = (id.clone(), id.clone(), id.clone());
                div()
                    .id(SharedString::from(format!("job-{}", j.id)))
                    .role(Role::ListItem)
                    .aria_label(first_line(&j.prompt))
                    .min_w(px(0.))
                    .pt(z(12.))
                    .pr(z(12.))
                    .pb(z(10.))
                    .pl(z(16.))
                    .flex()
                    .flex_col()
                    .rounded(z(10.))
                    .bg(p.tx.opacity(0.04))
                    .cursor_pointer()
                    .hover(move |d| d.bg(p.tx.opacity(0.07)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_job(Some(open.clone()), window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_menu(right.clone(), e.position, window, cx)
                        }),
                    )
                    .child(
                        div()
                            .mb(z(8.))
                            .flex()
                            .items_center()
                            .gap(z(10.))
                            .child(where_line(ws, who, quiet).flex_1())
                            .child(switch),
                    )
                    .child({
                        let full = SharedString::from(j.prompt.clone());
                        div()
                            .id(SharedString::from(format!("sch-p-{}", j.id)))
                            .text_size(z(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(relative(1.4))
                            .when(two_columns, |d| d.min_h(z(14. * 1.4 * 2.)))
                            .text_color(if enabled { p.tx } else { p.fa })
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(first_line(&j.prompt))
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(full.clone()).build(window, cx)
                            })
                    })
                    .child(
                        div()
                            .mt(z(4.))
                            .truncate()
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(format!(
                                "{}{} · {}",
                                target_text(j, ws),
                                j.chat_mode.map_or(String::new(), |m| format!(
                                    " · {}",
                                    mode_label(m).to_lowercase()
                                )),
                                describe_when(&tz, &j.when, account.map(|a| a.name.as_str()))
                            )),
                    )
                    .child(
                        div()
                            .mt(z(12.))
                            .pt(z(10.))
                            .border_t_1()
                            .border_color(p.hair)
                            .flex()
                            .items_end()
                            .gap(z(12.))
                            .child(cell("Next", next))
                            .child(cell("Last", last_el))
                            .child(
                                icon_btn(
                                    SharedString::from(format!("more-{}", j.id)),
                                    format!("Job actions: {}", first_line(&j.prompt)),
                                    "More",
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, e: &ClickEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.open_menu(more.clone(), e.position(), window, cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        // `.sch-list`: two columns, one when the main area is 760px or less.
        let mut grid_rows: Vec<AnyElement> = vec![];
        let mut cards = cards.into_iter();
        while let Some(a) = cards.next() {
            if !two_columns {
                grid_rows.push(a);
                continue;
            }
            let b = cards.next();
            grid_rows.push(
                div()
                    .flex()
                    .gap(z(12.))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().child(a))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().children(b))
                    .into_any_element(),
            );
        }

        let new_job = btn(
            "job-new",
            "New job",
            Some("Plus"),
            Btn::Primary,
            false,
            true,
            cx,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_job(None, window, cx)))
        .into_any_element();
        let (outer, column) = page::page("scheduled-scroll", &self.width, cx);
        let column = column
            .child(page::header(
                "Scheduled",
                None,
                Some(format!(
                    "Runs while Wraithgrid or its tray icon is open · times in {}",
                    zone_name()
                )),
                vec![new_job],
                cx,
            ))
            .when(!queued.is_empty(), |d| {
                d.child(
                    div()
                        .id("sch-q")
                        .role(Role::Group)
                        .aria_label("Queued messages")
                        .flex()
                        .flex_col()
                        .child(page::heading("Queued messages", Some(queued.len()), cx).mb(z(6.)))
                        .child(div().flex().flex_col().gap(z(8.)).children(queued_cards)),
                )
            })
            .child(if jobs.is_empty() {
                page::empty(
                    "No scheduled chats",
                    "Start chats on a schedule, when a limit resets, or when something happens on GitHub.",
                    cx,
                )
            } else {
                div()
                    .flex()
                    .flex_col()
                    .when(!queued.is_empty(), |d| {
                        d.child(page::heading("Jobs", Some(jobs.len()), cx).mb(z(6.)))
                    })
                    .child(div().flex().flex_col().gap(z(12.)).children(grid_rows))
            });

        div()
            .id("scheduled")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(p.bg)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.dialog.is_none() {
                    if this.menu.is_some() {
                        this.close_menu(window, cx);
                    } else {
                        cx.emit(ScheduledEvent::Close);
                    }
                }
            }))
            .child(outer.child(crate::motion::rise_in(column, "sch-rise", 190, 6.)))
            .children(self.dialog.clone())
            .children(menu)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Once,
    Daily,
    Weekly,
    Hours,
    Reset,
    /// When something happens: which, is the [`EventForm`]'s.
    Event,
}

pub enum JobEvent {
    Save(Box<ScheduledJob>, Option<String>),
    /// Show a chat the job ran in: (project, pane).
    OpenChat(String, String),
    Cancel,
}

/// New job, or edit one: project, account, prompt, when, where, model/effort/mode.
pub struct JobDialog {
    config: Config,
    job: ScheduledJob,
    editing: bool,
    now: i64,
    kind: Kind,
    prompt: Entity<TextareaState>,
    folder: Entity<InputState>,
    at: Entity<InputState>,
    time: Entity<InputState>,
    every: Entity<InputState>,
    from: Entity<InputState>,
    model: Entity<InputState>,
    event: EventForm,
    engine: Arc<Engine>,
    /// The select whose list is open.
    open_pick: Option<&'static str>,
    focus: FocusHandle,
}

impl JobDialog {
    fn new(
        config: &Config,
        engine: Arc<Engine>,
        existing: Option<ScheduledJob>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = wraithgrid_usage::now_ms();
        let editing = existing.is_some();
        let job = existing.unwrap_or_else(|| {
            let active = &config.active_workspace;
            ScheduledJob {
                id: new_id("j"),
                ws_id: active.clone(),
                account_id: config
                    .workspaces
                    .iter()
                    .find(|w| &w.id == active)
                    .and_then(|w| w.account_id.clone())
                    .or_else(|| config.accounts.first().map(|a| a.id.clone()))
                    .unwrap_or_default(),
                prompt: String::new(),
                model: None,
                effort: None,
                chat_mode: None,
                when: ScheduleWhen::Weekly {
                    days: vec![1, 2, 3, 4, 5],
                    time: "09:00".into(),
                },
                target: ScheduleTarget::New,
                at_limit: "wait".into(),
                enabled: true,
                one_shot: false,
                next_at: None,
                runs: vec![],
            }
        });
        let kind = match &job.when {
            ScheduleWhen::Once { .. } => Kind::Once,
            ScheduleWhen::Weekly { days, .. } if days.len() == 7 => Kind::Daily,
            ScheduleWhen::Weekly { .. } => Kind::Weekly,
            ScheduleWhen::Hours { .. } => Kind::Hours,
            ScheduleWhen::Reset { .. } => Kind::Reset,
            ScheduleWhen::Event(_) => Kind::Event,
        };
        let once = default_once_at(&chrono::Local, now);
        let (at, time, every, from) = match &job.when {
            ScheduleWhen::Once { at } => (at.clone(), "09:00".into(), "6".into(), "09:00".into()),
            ScheduleWhen::Weekly { time, .. } => (once, time.clone(), "6".into(), "09:00".into()),
            ScheduleWhen::Hours { every, from } => {
                (once, "09:00".into(), every.to_string(), from.clone())
            }
            ScheduleWhen::Reset { .. } | ScheduleWhen::Event(_) => {
                (once, "09:00".into(), "6".into(), "09:00".into())
            }
        };
        let input = |value: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let prompt_text = job.prompt.clone();
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Review the open PRs in this repo and list which ones need me.")
                .auto_grow(3, 8)
                .default_value(prompt_text)
        });
        let folder = input(String::new(), "~/code/my-app", window, cx);
        let at = input(at, "2026-11-13T09:00", window, cx);
        let time = input(time, "09:00", window, cx);
        let every = input(every, "6", window, cx);
        let from = input(from, "09:00", window, cx);
        let model = input(job.model.clone().unwrap_or_default(), "default", window, cx);
        // Typing changes the preview and what Save allows: draw again.
        for i in [&folder, &at, &time, &every, &from, &model] {
            cx.observe(i, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&prompt, |_, _, cx| cx.notify()).detach();
        let event = EventForm::new(&job.when, window, cx);
        let mut dialog = JobDialog {
            config: config.clone(),
            job,
            editing,
            now,
            kind,
            prompt,
            folder,
            at,
            time,
            every,
            from,
            model,
            event,
            engine,
            open_pick: None,
            focus: cx.focus_handle(),
        };
        dialog.load_hook(cx);
        dialog
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt.update(cx, |p, cx| p.focus(window, cx));
    }

    fn value(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    fn days(&self) -> Vec<i64> {
        match &self.job.when {
            ScheduleWhen::Weekly { days, .. } if days.len() < 7 => days.clone(),
            _ => vec![1, 2, 3, 4, 5],
        }
    }

    /// What the date, time and hours fields can't take, by field, for the form to show.
    fn problems(&self, cx: &App) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let time_ok = |t: &str| t.is_empty() || is_time(t);
        match self.kind {
            Kind::Once => {
                let at = Self::value(&self.at, cx);
                match parse_local(&chrono::Local, &at) {
                    None => out.push(("at", "A date and time like 2026-11-13T09:00.".to_string())),
                    Some(t) if t <= self.now => {
                        out.push(("at", "That time has passed.".to_string()))
                    }
                    Some(_) => {}
                }
            }
            Kind::Daily | Kind::Weekly => {
                if !time_ok(&Self::value(&self.time, cx)) {
                    out.push(("time", "A time like 09:00 (00:00–23:59).".to_string()));
                }
            }
            Kind::Hours => {
                let every = Self::value(&self.every, cx);
                if !every.parse::<i64>().is_ok_and(|n| (1..=24).contains(&n)) {
                    out.push(("every", "A whole number of hours, 1 to 24.".to_string()));
                }
                if !time_ok(&Self::value(&self.from, cx)) {
                    out.push(("from", "A time like 09:00 (00:00–23:59).".to_string()));
                }
            }
            Kind::Reset => {}
            Kind::Event => out.extend(self.event_problems(cx)),
        }
        out
    }

    /// Picks the project's folder with the system's folder dialog.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let home = wraithgrid_core::paths::home_dir()
                .to_string_lossy()
                .into_owned();
            let dir = wraithgrid_core::paths::contract_home(&dir.to_string_lossy(), &home);
            let _ = this.update_in(cx, |this, window, cx| {
                this.folder.update(cx, |i, cx| i.set_value(dir, window, cx));
            });
        })
        .detach();
    }

    /// The time as the form says it now.
    fn when(&self, cx: &App) -> ScheduleWhen {
        let time = || {
            let t = Self::value(&self.time, cx);
            if t.is_empty() {
                "09:00".into()
            } else {
                t
            }
        };
        match self.kind {
            Kind::Once => ScheduleWhen::Once {
                at: Self::value(&self.at, cx),
            },
            Kind::Daily => ScheduleWhen::Weekly {
                days: (0..7).collect(),
                time: time(),
            },
            Kind::Weekly => ScheduleWhen::Weekly {
                days: self.days(),
                time: time(),
            },
            Kind::Hours => {
                let from = Self::value(&self.from, cx);
                ScheduleWhen::Hours {
                    every: Self::value(&self.every, cx)
                        .parse::<i64>()
                        .unwrap_or(1)
                        .clamp(1, 24),
                    from: if from.is_empty() {
                        "09:00".into()
                    } else {
                        from
                    },
                }
            }
            Kind::Reset => ScheduleWhen::Reset {
                window: match &self.job.when {
                    ScheduleWhen::Reset { window } => window.clone(),
                    _ => "fiveHour".into(),
                },
            },
            Kind::Event => ScheduleWhen::Event(Box::new(self.event.trigger(cx))),
        }
    }

    fn workspace(&self) -> Option<&Workspace> {
        self.config
            .workspaces
            .iter()
            .find(|w| w.id == self.job.ws_id)
    }

    fn needs_folder(&self) -> bool {
        self.workspace()
            .is_some_and(|w| w.project_folder().is_none())
    }

    /// The job as it would be saved, if the form is complete.
    fn ready(&self, cx: &App) -> Option<ScheduledJob> {
        let prompt = self.prompt.read(cx).value().trim().to_string();
        let model = Self::value(&self.model, cx);
        let when = self.when(cx);
        let when_ok = match &when {
            ScheduleWhen::Once { at } => {
                parse_local(&chrono::Local, at).is_some_and(|t| t > self.now)
            }
            ScheduleWhen::Weekly { days, .. } => !days.is_empty(),
            _ => true,
        };
        let ok = self.workspace().is_some()
            && self.problems(cx).is_empty()
            && !self.job.account_id.is_empty()
            && !prompt.is_empty()
            && (model.is_empty() || is_chat_model(&model))
            && when_ok
            && (!self.needs_folder() || !Self::value(&self.folder, cx).is_empty());
        ok.then(|| ScheduledJob {
            prompt: prompt.chars().take(8000).collect(),
            model: (!model.is_empty()).then_some(model),
            when,
            ..self.job.clone()
        })
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.ready(cx) {
            let folder = self.needs_folder().then(|| Self::value(&self.folder, cx));
            cx.emit(JobEvent::Save(Box::new(job), folder));
        }
    }

    fn set_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        match kind {
            Kind::Once => {
                let at = default_once_at(&chrono::Local, self.now);
                self.at.update(cx, |i, cx| i.set_value(at, window, cx));
            }
            Kind::Weekly => {
                self.job.when = ScheduleWhen::Weekly {
                    days: vec![1, 2, 3, 4, 5],
                    time: "09:00".into(),
                }
            }
            Kind::Hours => {
                self.every.update(cx, |i, cx| i.set_value("6", window, cx));
                self.from
                    .update(cx, |i, cx| i.set_value("09:00", window, cx));
            }
            Kind::Reset => {
                self.job.when = ScheduleWhen::Reset {
                    window: "fiveHour".into(),
                }
            }
            Kind::Daily => {}
            // Other people start these runs: they look before they touch anything.
            Kind::Event => self.job.chat_mode = Some(ChatMode::Plan),
        }
        cx.notify();
    }
}

impl EventEmitter<JobEvent> for JobDialog {}

/// One place in `.job-grid`: one column, or both (`.job-wide`).
enum Cell {
    One(AnyElement),
    Wide(AnyElement),
}

/// `.job-grid`: two columns 14px apart, filled in order; a wide field starts its own row.
fn job_grid(cells: Vec<Cell>) -> Div {
    let mut rows: Vec<AnyElement> = vec![];
    let mut half: Option<AnyElement> = None;
    let pair = |a: AnyElement, b: Option<AnyElement>| {
        div()
            .flex()
            .gap(z(14.))
            .child(div().flex_1().min_w(px(0.)).child(a))
            .child(div().flex_1().min_w(px(0.)).children(b))
            .into_any_element()
    };
    for c in cells {
        match c {
            Cell::One(e) => match half.take() {
                Some(a) => rows.push(pair(a, Some(e))),
                None => half = Some(e),
            },
            Cell::Wide(e) => {
                if let Some(a) = half.take() {
                    rows.push(pair(a, None));
                }
                rows.push(e);
            }
        }
    }
    if let Some(a) = half {
        rows.push(pair(a, None));
    }
    div().flex().flex_col().gap(z(14.)).children(rows)
}

/// `.team-f`: the field's small name (11.5px, `--fa`) over its control, 6px apart.
fn team_f(name: &'static str, control: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(z(6.))
        .min_w(px(0.))
        .child(div().text_size(z(11.5)).text_color(pal(cx).fa).child(name))
        .child(control)
}

/// A share of a row (`grid-template-columns: 1fr 0.8fr 1.5fr`).
fn grow(mut d: Div, share: f32) -> Div {
    d.style().flex_grow = Some(share);
    d.style().flex_shrink = Some(1.);
    d.style().flex_basis = Some(relative(0.).into());
    d
}

/// `.job-note`: 11px, `--fa` (or `--warn`).
fn job_note(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(z(11.))
        .line_height(relative(1.5))
        .text_color(color)
        .child(text.into())
}

impl JobDialog {
    /// A `select.inpt`: the choice on a soft fill with its chevron; the list under it once
    /// clicked (the system's `<select>` popup in 2.16).
    #[allow(clippy::too_many_arguments)]
    fn select(
        &self,
        id: &'static str,
        aria: &'static str,
        options: Vec<String>,
        current: Option<usize>,
        on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let open = self.open_pick == Some(id);
        let shown = current
            .and_then(|i| options.get(i).cloned())
            .unwrap_or_default();
        let button = div()
            .id(id)
            .role(Role::ComboBox)
            .aria_label(aria)
            .aria_expanded(open)
            .w_full()
            .h(z(34.))
            .pl(z(10.))
            .pr(z(10.))
            .flex()
            .items_center()
            .gap(z(8.))
            .rounded(z(8.))
            .bg(if open { p.fill2 } else { p.fill })
            .text_size(z(13.5))
            .cursor_pointer()
            .hover(move |d| d.bg(p.fill2))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_pick = if this.open_pick == Some(id) {
                    None
                } else {
                    Some(id)
                };
                cx.notify();
            }))
            .child(div().flex_1().min_w(px(0.)).truncate().child(shown))
            .children(crate::icons::react("Chevron", z(12.), p.mu).map(|i| {
                // Pointing down, as `select.inpt`'s arrow.
                i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))
            }));
        let on_pick = std::rc::Rc::new(on_pick);
        let list = open.then(|| {
            let size = window.viewport_size();
            let items = options.into_iter().enumerate().map(|(i, label)| {
                let on = current == Some(i);
                let on_pick = on_pick.clone();
                div()
                    .id(SharedString::from(format!("{id}-opt-{i}")))
                    .role(Role::ListBoxOption)
                    .aria_label(label.clone())
                    .aria_selected(on)
                    .min_h(z(30.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(z(7.))
                    .cursor_pointer()
                    .text_size(z(13.))
                    .when(on, |d| d.bg(p.fill))
                    .hover(move |d| d.bg(p.fill2))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .child(div().w(z(14.)).flex_none().when(on, |d| {
                        d.children(crate::icons::react("Check", z(13.), p.tx))
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_pick = None;
                        on_pick(this, i, cx);
                        cx.notify();
                    }))
            });
            let list = div()
                .id(SharedString::from(format!("{id}-list")))
                .role(Role::ListBox)
                .occlude()
                .min_w(z(200.))
                .max_h(z(280.))
                .overflow_y_scroll()
                .mt(z(4.))
                .p(z(4.))
                .flex()
                .flex_col()
                .rounded(z(10.))
                .bg(p.panel)
                .shadow(crate::page::pop_shadow(cx))
                .children(items);
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id(SharedString::from(format!("{id}-scrim")))
                                .occlude()
                                .w(size.width)
                                .h(size.height)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.open_pick = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        ),
                    )
                    .with_priority(3),
                )
                .child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            // `refresh-pop` 130ms.
                            .child(crate::motion::rise_in(list, "job-pick-in", 130, 4.)),
                    )
                    .with_priority(4),
                )
        });
        div()
            .relative()
            .w_full()
            .child(button)
            .children(list)
            .into_any_element()
    }

    /// `.inpt.sans`: a 34px field on a soft fill; `bad` rings it in the error colour.
    fn input(input: &Entity<InputState>, bad: bool, cx: &App) -> Div {
        crate::settings::screen::field(input, None, 34., cx)
            .when(bad, |d| d.border_1().border_color(pal(cx).err))
    }
}

impl Render for JobDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let tz = chrono::Local;
        let ready = self.ready(cx).is_some();
        let needs_folder = self.needs_folder();
        let problems = self.problems(cx);
        let problem = |field: &str| {
            problems
                .iter()
                .find(|(f, _)| *f == field)
                .map(|(_, e)| job_note(e.clone(), p.err))
        };
        let bad = |field: &str| problems.iter().any(|(f, _)| *f == field);
        let title = if self.editing {
            "Edit scheduled job"
        } else {
            "New scheduled job"
        };
        let mut cells: Vec<Cell> = vec![];

        // Project | Account.
        let ws_at = self
            .config
            .workspaces
            .iter()
            .position(|w| w.id == self.job.ws_id);
        let projects = self.select(
            "job-ws",
            "Project",
            self.config
                .workspaces
                .iter()
                .map(|w| w.name.clone())
                .collect(),
            ws_at,
            |this, i, cx| {
                if let Some(w) = this.config.workspaces.get(i) {
                    this.job.ws_id = w.id.clone();
                    this.job.target = ScheduleTarget::New;
                }
                cx.notify();
            },
            window,
            cx,
        );
        cells.push(Cell::One(
            team_f("Project", projects, cx).into_any_element(),
        ));
        let acct_at = self
            .config
            .accounts
            .iter()
            .position(|a| a.id == self.job.account_id);
        let accounts = self.select(
            "job-acct",
            "Account",
            self.config
                .accounts
                .iter()
                .map(|a| format!("{} · {}", a.name, a.cli.spec().label))
                .collect(),
            acct_at,
            |this, i, cx| {
                if let Some(a) = this.config.accounts.get(i) {
                    this.job.account_id = a.id.clone();
                }
                cx.notify();
            },
            window,
            cx,
        );
        cells.push(Cell::One(
            team_f("Account", accounts, cx).into_any_element(),
        ));

        if needs_folder {
            let row = div()
                .flex()
                .gap(z(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Self::input(&self.folder, false, cx)),
                )
                .child(
                    btn(
                        "job-folder-choose",
                        "Choose…",
                        None,
                        Btn::Ghost,
                        false,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
                );
            cells.push(Cell::Wide(
                team_f("Folder", row, cx)
                    .child(job_note(
                        "This project has no folder. Pick one: the job's chats start there, and it's saved on the project.",
                        p.warn,
                    ))
                    .into_any_element(),
            ));
        }

        // `.job-grid textarea`: 70px at least on the field fill; the box pads its own text.
        let prompt = div()
            .min_h(z(70.))
            .px(z(2.))
            .py(z(2.))
            .rounded(z(8.))
            .bg(p.fill)
            .text_size(z(13.5))
            .child(Textarea::new(&self.prompt).appearance(false));
        cells.push(Cell::Wide(team_f("Prompt", prompt, cx).into_any_element()));

        // `.seg.job-seg`: the five kinds share the width, 12px words.
        let kinds = [
            (Kind::Once, "Once"),
            (Kind::Daily, "Daily"),
            (Kind::Weekly, "Weekly"),
            (Kind::Hours, "Every N hours"),
            (Kind::Reset, "Limit resets"),
        ]
        .map(|(k, l)| {
            crate::settings::screen::seg_item(format!("job-kind-{l}"), l, self.kind == k, cx)
                .flex_1()
                .px(z(8.))
                .text_size(z(12.))
                .whitespace_nowrap()
                .on_click(cx.listener(move |this, _, window, cx| this.set_kind(k, window, cx)))
        });
        let seg = crate::settings::screen::seg_track(cx)
            .w_full()
            .id("job-when")
            .role(Role::RadioGroup)
            .aria_label("When")
            .children(kinds);
        let happens = self.event_kinds(cx);
        cells.push(Cell::Wide(
            team_f("When", seg, cx).child(happens).into_any_element(),
        ));
        if self.kind == Kind::Event {
            cells.extend(self.event_cells(window, cx));
        }

        match self.kind {
            Kind::Once => cells.push(Cell::One(
                team_f("Date and time", Self::input(&self.at, bad("at"), cx), cx)
                    .children(problem("at"))
                    .into_any_element(),
            )),
            Kind::Weekly => {
                let days = self.days();
                // `.job-days`: 34×30 buttons, 4 apart, on `--bg`; the chosen ones on `--sel`.
                let buttons = DAYS.iter().enumerate().map(|(i, d)| {
                    let i = i as i64;
                    let on = days.contains(&i);
                    div()
                        .id(SharedString::from(format!("job-day-{d}")))
                        .a11y_toggle(d.to_string(), on)
                        .w(z(34.))
                        .h(z(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(z(6.))
                        .bg(if on { p.fill2 } else { p.bg })
                        .text_color(if on { p.tx } else { p.fa })
                        .text_size(z(12.))
                        .cursor_pointer()
                        .child(*d)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut days = this.days();
                            if let Some(at) = days.iter().position(|x| *x == i) {
                                days.remove(at);
                            } else {
                                days.push(i);
                                days.sort();
                            }
                            let time = match &this.job.when {
                                ScheduleWhen::Weekly { time, .. } => time.clone(),
                                _ => "09:00".into(),
                            };
                            this.job.when = ScheduleWhen::Weekly { days, time };
                            cx.notify();
                        }))
                });
                let row = div()
                    .id("job-days")
                    .role(Role::Group)
                    .aria_label("Days")
                    .flex()
                    .gap(z(4.))
                    .children(buttons);
                cells.push(Cell::One(team_f("Days", row, cx).into_any_element()));
            }
            _ => {}
        }
        if matches!(self.kind, Kind::Weekly | Kind::Daily) {
            cells.push(Cell::One(
                team_f("Time", Self::input(&self.time, bad("time"), cx), cx)
                    .children(problem("time"))
                    .into_any_element(),
            ));
        }
        if self.kind == Kind::Hours {
            cells.push(Cell::One(
                team_f(
                    "Every (hours)",
                    Self::input(&self.every, bad("every"), cx),
                    cx,
                )
                .children(problem("every"))
                .into_any_element(),
            ));
            cells.push(Cell::One(
                team_f("Starting at", Self::input(&self.from, bad("from"), cx), cx)
                    .children(problem("from"))
                    .into_any_element(),
            ));
        }
        if self.kind == Kind::Reset {
            let at = match &self.job.when {
                ScheduleWhen::Reset { window } if window == "sevenDay" => 1,
                _ => 0,
            };
            let limit = self.select(
                "job-win",
                "Which limit",
                vec!["5-hour".into(), "Weekly".into()],
                Some(at),
                |this, i, cx| {
                    this.job.when = ScheduleWhen::Reset {
                        window: if i == 1 { "sevenDay" } else { "fiveHour" }.into(),
                    };
                    cx.notify();
                },
                window,
                cx,
            );
            cells.push(Cell::One(
                team_f("Which limit", limit, cx).into_any_element(),
            ));
        }

        // Where: a new chat, or one of the project's chats to continue.
        let chats: Vec<(String, String)> = self
            .workspace()
            .map(|w| {
                w.panes
                    .iter()
                    .chain(w.history.iter().map(|h| &h.pane))
                    .filter(|p| !p.shell)
                    .map(|p| (p.id.clone(), p.title.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let target_at = match &self.job.target {
            ScheduleTarget::New => Some(0),
            ScheduleTarget::Chat { pane_id } => chats
                .iter()
                .position(|(id, _)| id == pane_id)
                .map(|i| i + 1),
        };
        let ids: Vec<String> = chats.iter().map(|(id, _)| id.clone()).collect();
        let wheres = self.select(
            "job-where",
            "Where",
            std::iter::once("New chat in the project".to_string())
                .chain(chats.iter().map(|(_, t)| format!("Continue “{t}”")))
                .collect(),
            target_at,
            move |this, i, cx| {
                this.job.target = match i.checked_sub(1).and_then(|i| ids.get(i)) {
                    None => ScheduleTarget::New,
                    Some(p) => ScheduleTarget::Chat { pane_id: p.clone() },
                };
                cx.notify();
            },
            window,
            cx,
        );
        cells.push(Cell::One(team_f("Where", wheres, cx).into_any_element()));

        // `.team-3`: Model, Effort and Mode, 1 : 0.8 : 1.5.
        let model = Self::value(&self.model, cx);
        let model_bad = !model.is_empty() && !is_chat_model(&model);
        let effort_at = match self.job.effort {
            None => Some(0),
            Some(e) => ChatEffort::ALL.iter().position(|x| *x == e).map(|i| i + 1),
        };
        let efforts = self.select(
            "job-effort",
            "Effort",
            std::iter::once("default".to_string())
                .chain(ChatEffort::ALL.iter().map(|e| e.as_str().to_string()))
                .collect(),
            effort_at,
            |this, i, cx| {
                this.job.effort = i
                    .checked_sub(1)
                    .and_then(|i| ChatEffort::ALL.get(i).copied());
                cx.notify();
            },
            window,
            cx,
        );
        let mode = self.job.chat_mode.unwrap_or(ChatMode::Default);
        let modes = self.select(
            "job-mode",
            "Mode",
            ChatMode::ALL
                .iter()
                .map(|m| mode_label(*m).to_string())
                .collect(),
            ChatMode::ALL.iter().position(|m| *m == mode),
            |this, i, cx| {
                let m = ChatMode::ALL.get(i).copied().unwrap_or(ChatMode::Default);
                this.job.chat_mode = (m != ChatMode::Default).then_some(m);
                cx.notify();
            },
            window,
            cx,
        );
        let three = div()
            .flex()
            .gap(z(10.))
            .child(grow(
                team_f("Model", Self::input(&self.model, model_bad, cx), cx),
                1.,
            ))
            .child(grow(team_f("Effort", efforts, cx), 0.8))
            .child(grow(team_f("Mode", modes, cx), 1.5));
        cells.push(Cell::Wide(three.into_any_element()));
        if self.job.chat_mode == Some(ChatMode::BypassPermissions) {
            cells.push(Cell::Wide(
                job_note("Runs every tool without asking, unattended.", p.warn).into_any_element(),
            ));
        }
        if self.kind == Kind::Event {
            cells.extend(self.mode_note(cx).map(Cell::Wide));
        }

        // `.team-folder`: the limit choice as two radios.
        let limit = |value: &'static str, text: &'static str, note: Option<&'static str>| {
            let on = self.job.at_limit == value;
            div()
                .id(SharedString::from(format!("job-limit-{value}")))
                .role(Role::RadioButton)
                .aria_label(text)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .mt(z(4.))
                .flex()
                .items_start()
                .gap(z(8.))
                .text_color(p.mu)
                .cursor_pointer()
                .child(
                    div()
                        .mt(z(3.))
                        .size(z(13.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .when(on, |d| d.bg(p.tx))
                        .when(!on, |d| d.border_1().border_color(p.fa))
                        .when(on, |d| {
                            d.child(div().size(z(5.)).rounded_full().bg(p.panel))
                        }),
                )
                .child(div().flex().flex_col().child(text).when_some(note, |d, n| {
                    d.child(div().text_size(z(11.5)).text_color(p.fa).child(n))
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.job.at_limit = value.into();
                    cx.notify();
                }))
        };
        cells.push(Cell::Wide(
            div()
                .id("job-limit")
                .role(Role::RadioGroup)
                .aria_label("If the account is at its limit")
                .flex()
                .flex_col()
                .gap(z(6.))
                .child(
                    div()
                        .text_size(z(11.5))
                        .text_color(p.fa)
                        .child("If the account is at its limit"),
                )
                .child(limit("wait", "Wait for the reset", None))
                .child(limit(
                    "switch",
                    "Let “Switch account at limit” carry it to another account",
                    Some("Only when that setting is on; never another account otherwise."),
                ))
                .into_any_element(),
        ));
        let next: Vec<String> = upcoming(&tz, &self.when(cx), self.now, 3)
            .into_iter()
            .map(|t| fmt_when(&tz, t, self.now))
            .collect();
        if !next.is_empty() {
            cells.push(Cell::Wide(
                job_note(format!("Next runs: {}", next.join(" · ")), p.fa).into_any_element(),
            ));
        }
        cells.extend(self.run_list(cx).map(Cell::Wide));

        let save = btn("job-save", "Save job", None, Btn::Primary, false, ready, cx)
            .when(ready, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            });
        let cancel = btn("job-cancel", "Cancel", None, Btn::Ghost, false, true, cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(JobEvent::Cancel)));
        let form = div()
            .id("job-form")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        if this.open_pick.take().is_none() {
                            cx.emit(JobEvent::Cancel);
                        }
                        cx.notify();
                    }
                    // Enter submits (`<form onSubmit>`); in the prompt it is a new line.
                    "enter"
                        if !e.keystroke.modifiers.shift
                            && !this.prompt.focus_handle(cx).is_focused(window) =>
                    {
                        this.open_pick = None;
                        this.save(cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(crate::settings::screen::dialog_head(None, title))
            .child(crate::settings::screen::dialog_body().child(job_grid(cells)))
            .child(
                crate::settings::screen::dialog_foot()
                    .child(cancel)
                    .child(save),
            );
        crate::settings::screen::dialog_layer(
            "job-dlg",
            title,
            640.,
            vec![form.into_any_element()],
            cx.listener(|_, _, _, cx| cx.emit(JobEvent::Cancel)),
            window,
            cx,
        )
    }
}
