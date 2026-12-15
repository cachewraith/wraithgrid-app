//! The sidebar's chat rows (`Sidebar.tsx`'s ChatRow, PinnedChats, WorkingChats, ChatGroup,
//! ProjectChats) in Settings → Appearance → Sidebar's three styles, and pinning, settling and
//! snoozing chats (2.16): from a row's hover buttons or its right-click menu, with Undo.
//! List is the plain row; Cards a bordered card with a soft shadow (the one allowed shadow);
//! Compact one short line with a dot and a word only while the chat does something. A state is
//! always a word or an icon beside its color. The rules are `crate::chat_places`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::*;
use crate::chat_places::{
    card_detail, chat_place, due_snoozes, group_chats, hover_buttons, is_hidden_flagged,
    is_wake_change, is_working_status, iso_ms, order_chats, row_state, snooze_choices,
    snoozed_until, wake_label, ChatPlace, RowIcon, RowState, RowTone, SidebarStyle,
    DEFAULT_SNOOZE_PRESETS,
};
use wraithgrid_core::config::Workspace;

/// Settle and snooze offer Undo for this long (`HIDE_UNDO_MS`); the rest for `UNDO_MS`. Paused
/// while the pointer or the keyboard is on it.
pub(in crate::shell) const HIDE_UNDO_MS: u64 = 5000;
pub(in crate::shell) const UNDO_MS: u64 = 6000;
/// Snoozes are checked this often while any is set.
const SNOOZE_TICK: Duration = Duration::from_secs(15);

/// Pins, groups, the chat menu and Undo, kept on the sidebar.
#[derive(Default)]
pub(in crate::shell) struct Places {
    menu: Option<ChatMenu>,
    undo: Option<Undo>,
    undo_seq: u64,
    _undo_task: Option<Task<()>>,
    /// Open "Snoozed" / "Settled" groups (`<ws>:snoozed`).
    open_groups: HashSet<String>,
    /// Each chat's status last frame, to see new activity.
    last: HashMap<String, Option<&'static str>>,
    /// When each chat row was first drawn (a new one slides in, `side-row-in`), and when
    /// the sidebar first drew (rows there at start don't).
    born: HashMap<String, std::time::Instant>,
    started: Option<std::time::Instant>,
    _tick: Option<Task<()>>,
}

struct ChatMenu {
    pane: String,
    at: Point<Pixels>,
    /// The Snooze button's menu: only the presets.
    snooze_only: bool,
    place: ChatPlace,
    /// Snooze times count from when the menu opened.
    opened_at: i64,
}

/// What Undo puts back, exactly (`offerUndo`'s `run`).
pub(in crate::shell) type UndoRun = Box<dyn FnOnce(&mut Shell, &mut Context<Shell>)>;

struct Undo {
    id: u64,
    text: String,
    run: Option<UndoRun>,
    hover: bool,
    /// The Undo button, a Tab stop: while it has the keyboard the notice stays.
    focus: FocusHandle,
    focused: bool,
}

#[derive(Clone)]
enum ChatAct {
    Open(String),
    Pin(String),
    Settle(String),
    Wake(String),
    Snooze(String, i64),
    Close(String),
}

/// `color-mix(in srgb, a (1-t), b t)`.
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let l = |x: f32, y: f32| x + (y - x) * t;
    Hsla::from(Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    })
}

impl Shell {
    fn find_pane(&self, id: &str) -> Option<&Pane> {
        self.config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == id)
    }

    fn patch_pane(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Pane)) {
        let id = id.to_string();
        self.update(cx, move |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == id)
            {
                f(p);
            }
        });
    }

    /// `togglePin`: in the Pinned section above the projects, or out of it.
    pub(in crate::shell) fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.find_pane(id).is_some() {
            self.patch_pane(id, cx, |p| p.pinned = !p.pinned);
        }
    }

    /// `settlePane`: done for now, into its project's Settled group (it keeps running).
    pub(in crate::shell) fn settle_pane(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self.find_pane(id) else { return };
        if p.settled && p.snooze_until.is_none() {
            return;
        }
        let text = format!("Settled “{}”", p.title);
        self.hide_pane(id, true, None, text, cx);
    }

    /// `snoozePane`: hidden in its project's Snoozed group until `at` (ms).
    pub(in crate::shell) fn snooze_pane(&mut self, id: &str, at: i64, cx: &mut Context<Self>) {
        let now = wraithgrid_usage::now_ms();
        let Some(p) = self.find_pane(id) else { return };
        if at <= now {
            return;
        }
        let text = format!(
            "Snoozed “{}” until {}",
            p.title,
            wake_label(&chrono::Local, at, now)
        );
        let settled = p.settled;
        self.hide_pane(id, settled, Some(iso_ms(at)), text, cx);
    }

    /// `wakePane`: back in the main list.
    pub(in crate::shell) fn wake_pane(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.find_pane(id).is_some_and(is_hidden_flagged) {
            self.patch_pane(id, cx, |p| {
                p.settled = false;
                p.snooze_until = None;
            });
        }
    }

    /// Settle (Ctrl+Shift+S): the focused chat settles, or comes back when it is settled.
    pub(in crate::shell) fn settle_focused(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.focused.clone() else {
            return;
        };
        if self.find_pane(&id).is_some_and(is_hidden_flagged) {
            self.wake_pane(&id, cx);
        } else {
            self.settle_pane(&id, cx);
        }
    }

    /// The focused chat as the palette offers its commands (Pin, Settle, Snooze…).
    pub(in crate::shell) fn palette_chat(&self) -> Option<crate::dialogs::PaletteChat> {
        let id = self.focused.clone()?;
        let config = self.config();
        let (ws, pane) = config
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == id).map(|p| (w, p)))?;
        let presets = wraithgrid_core::prefs::text(&config.settings.prefs, "snoozePresets");
        let presets = if presets.trim().is_empty() {
            DEFAULT_SNOOZE_PRESETS
        } else {
            presets
        };
        let now = wraithgrid_usage::now_ms();
        Some(crate::dialogs::PaletteChat {
            id: pane.id.clone(),
            title: if pane.title.is_empty() {
                "pane".into()
            } else {
                pane.title.clone()
            },
            project: ws.name.clone(),
            pinned: pane.pinned,
            chat: pane.view == wraithgrid_core::types::PaneView::Chat,
            snoozed: pane.snooze_until.is_some(),
            settled: pane.settled,
            snooze: snooze_choices(&chrono::Local, now, presets)
                .into_iter()
                .map(|c| {
                    let when = wake_label(&chrono::Local, c.at, now);
                    (c.label, c.at, when)
                })
                .collect(),
        })
    }

    /// Settle or snooze, with an Undo that puts both flags back as they were.
    fn hide_pane(
        &mut self,
        id: &str,
        settled: bool,
        snooze: Option<String>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.find_pane(id) else { return };
        let (was_settled, was_snoozed) = (p.settled, p.snooze_until.clone());
        self.patch_pane(id, cx, move |p| {
            p.settled = settled;
            p.snooze_until = snooze;
        });
        let pane = id.to_string();
        self.offer_undo(
            text,
            HIDE_UNDO_MS,
            Box::new(move |this, cx| {
                this.patch_pane(&pane, cx, move |p| {
                    p.settled = was_settled;
                    p.snooze_until = was_snoozed;
                })
            }),
            cx,
        );
    }

    /// `offerUndo`: only for what can truly be put back; `run` restores it exactly. The
    /// notice goes after `ms`, never while the pointer or the keyboard is on it.
    pub(in crate::shell) fn offer_undo(
        &mut self,
        text: String,
        ms: u64,
        run: UndoRun,
        cx: &mut Context<Self>,
    ) {
        let places = &mut self.sidebar.places;
        places.undo_seq += 1;
        let seq = places.undo_seq;
        places.undo = Some(Undo {
            id: seq,
            text,
            run: Some(run),
            hover: false,
            focus: cx.focus_handle().tab_stop(true),
            focused: false,
        });
        places._undo_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            // Never while the pointer or the keyboard is on it.
            loop {
                let held = this
                    .update(cx, |this, _| {
                        this.sidebar
                            .places
                            .undo
                            .as_ref()
                            .is_some_and(|u| u.id == seq && (u.hover || u.focused))
                    })
                    .unwrap_or(false);
                if !held {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                if this
                    .sidebar
                    .places
                    .undo
                    .as_ref()
                    .is_some_and(|u| u.id == seq)
                {
                    this.sidebar.places.undo = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// `closeUndo`: hides the notice, and puts back what it offers if asked.
    fn close_undo(&mut self, put_back: bool, cx: &mut Context<Self>) {
        let Some(u) = self.sidebar.places.undo.take() else {
            return;
        };
        if let Some(run) = u.run.filter(|_| put_back) {
            run(self, cx);
        }
        cx.notify();
    }

    /// `WRAITHGRID_PLACES_DEMO=menu:<pane>|snooze:<pane>|settle:<pane>` (debug builds), once,
    /// a few seconds in: the chat's menu, its Snooze menu, or Settle with its Undo.
    fn places_demo(&mut self, cx: &mut Context<Self>) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !cfg!(debug_assertions) || DONE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Ok(demo) = std::env::var("WRAITHGRID_PLACES_DEMO") else {
            return;
        };
        DONE.store(true, std::sync::atomic::Ordering::Relaxed);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |this, cx| {
                let (what, id) = demo.split_once(':').unwrap_or(("", ""));
                let at = point(px(150.), px(330.));
                match what {
                    "menu" => this.open_chat_menu(id.into(), at, false, ChatPlace::Main, cx),
                    "snooze" => this.open_chat_menu(id.into(), at, true, ChatPlace::Main, cx),
                    "settle" => this.settle_pane(id, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Per frame: a settled or snoozed chat that starts a turn or asks something is back in
    /// the list; snoozes that ran out end. While any snooze is set, a tick looks again.
    pub(super) fn places_tick(&mut self, cx: &mut Context<Self>) {
        self.places_demo(cx);
        let now = wraithgrid_usage::now_ms();
        let panes: Vec<Pane> = self
            .config()
            .workspaces
            .iter()
            .flat_map(|w| w.panes.iter().cloned())
            .collect();
        let mut woken: Vec<String> = vec![];
        for p in &panes {
            let st = self.pane_status(&p.id);
            let before = self.sidebar.places.last.insert(p.id.clone(), st);
            if let Some(before) = before {
                if is_wake_change(before, st) && is_hidden_flagged(p) {
                    woken.push(p.id.clone());
                }
            }
        }
        self.sidebar
            .places
            .last
            .retain(|id, _| panes.iter().any(|p| &p.id == id));
        let due = due_snoozes(panes.iter(), now);
        if !woken.is_empty() || !due.is_empty() {
            self.update(cx, move |c| {
                for p in c.workspaces.iter_mut().flat_map(|w| w.panes.iter_mut()) {
                    if woken.contains(&p.id) {
                        p.settled = false;
                        p.snooze_until = None;
                    } else if due.contains(&p.id) {
                        p.snooze_until = None;
                    }
                }
            });
        }
        let snoozing = panes.iter().any(|p| p.snooze_until.is_some());
        let places = &mut self.sidebar.places;
        if !snoozing {
            places._tick = None;
        } else if places._tick.is_none() {
            places._tick = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(SNOOZE_TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }));
        }
    }

    fn sidebar_style(&self) -> SidebarStyle {
        SidebarStyle::of(&self.config().settings.prefs)
    }

    /// When a chat last worked (this session), else its saved last turn.
    pub(in crate::shell) fn chat_active_at(&self, p: &Pane) -> Option<i64> {
        self.sidebar
            .active_at
            .get(&p.id)
            .copied()
            .or(p.last_turn_at)
    }

    /// `.sec-hd` above the projects: "Pinned", "Working (2)".
    fn places_heading(&self, label: String, color: Hsla) -> Div {
        div()
            .h(z(26.))
            .mb(px(1.))
            .flex()
            .items_center()
            .pl(z(8.))
            .pr(z(4.))
            // `.sec-hd`: 12px, 500, faint (muted in the lane layout).
            .text_size(z(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(label)
    }

    /// Pinned chats from every project, above the projects, then (Settings → Working section)
    /// every chat that works or waits for an approval. Settled and snoozed pins wait in their
    /// project's groups instead.
    pub(super) fn side_pins(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = pal(cx);
        let lane = self.side_lane(cx);
        let sec = if lane { p.mu } else { p.fa };
        let now = wraithgrid_usage::now_ms();
        let c = self.config().clone();
        let mut out = vec![];
        let pins: Vec<(&Pane, &Workspace)> = c
            .workspaces
            .iter()
            .flat_map(|w| w.panes.iter().map(move |p| (p, w)))
            .filter(|(pane, _)| {
                pane.pinned && chat_place(pane, self.pane_status(&pane.id), now) == ChatPlace::Main
            })
            .collect();
        let style = self.sidebar_style();
        let section = |rows: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(px(if style == SidebarStyle::Cards { 6. } else { 1. }))
                .mt(px(1.))
                .mb(z(10.))
                .children(rows)
        };
        if !pins.is_empty() {
            let rows = pins
                .iter()
                .map(|(pane, w)| self.chat_row(pane, w, true, ChatPlace::Main, cx))
                .collect();
            out.push(self.places_heading("Pinned".into(), sec).into_any_element());
            out.push(section(rows).into_any_element());
        }
        if wraithgrid_core::prefs::flag(&c.settings.prefs, "workingSection") {
            let busy: Vec<(&Pane, &Workspace)> = c
                .workspaces
                .iter()
                .flat_map(|w| w.panes.iter().map(move |p| (p, w)))
                .filter(|(pane, _)| !pane.shell && is_working_status(self.pane_status(&pane.id)))
                .collect();
            if !busy.is_empty() {
                let rows = busy
                    .iter()
                    .map(|(pane, w)| self.chat_row(pane, w, true, ChatPlace::Main, cx))
                    .collect();
                out.push(
                    self.places_heading(format!("Working ({})", busy.len()), sec)
                        .into_any_element(),
                );
                out.push(section(rows).into_any_element());
            }
        }
        out
    }

    /// A project's open chats in Settings → Chat order (most recently active first by
    /// default), then its Snoozed and Settled groups; an empty project offers "New chat".
    pub(super) fn project_chat_list(&mut self, w: &Workspace, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let now = wraithgrid_usage::now_ms();
        let style = self.sidebar_style();
        let order =
            wraithgrid_core::prefs::text(&self.config().settings.prefs, "chatOrder").to_string();
        let sorted = order_chats(&w.panes, &order, |pane| self.chat_active_at(pane));
        let groups = group_chats(&sorted, |id| self.pane_status(id), now);
        let mut rows: Vec<AnyElement> = groups
            .main
            .iter()
            .map(|pane| self.chat_row(pane, w, false, ChatPlace::Main, cx))
            .collect();
        if sorted.is_empty() {
            let ws = w.id.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("side-new-{}", w.id)))
                    .tab_ring(p.acct)
                    .a11y_button(format!("New chat in {}", w.name))
                    .h(z(if style == SidebarStyle::Compact {
                        26.
                    } else {
                        32.
                    }))
                    .pl(z(if style == SidebarStyle::Cards {
                        15.
                    } else {
                        50.
                    }))
                    .pr(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(9.))
                    .rounded(z(7.))
                    .text_size(z(13.5))
                    .text_color(p.fa)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.tx.opacity(0.055)).text_color(p.tx))
                    .child(glyph(Glyph::Plus, 14., p.fa, p.side))
                    .child(div().flex_1().child("New chat"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.side_new_chat(ws.clone(), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        for (label, list, place) in [
            ("Snoozed", &groups.snoozed, ChatPlace::Snoozed),
            ("Settled", &groups.settled, ChatPlace::Settled),
        ] {
            if list.is_empty() {
                continue;
            }
            let key = format!("{}:{}", w.id, label);
            let open = self.sidebar.places.open_groups.contains(&key);
            let tip = format!("{label} chats in {}", w.name);
            rows.push(
                div()
                    .id(SharedString::from(format!("side-grp-{key}")))
                    .tab_ring(p.acct)
                    .a11y_toggle(format!("{label} ({})", list.len()), open)
                    .h(z(if style == SidebarStyle::Compact {
                        26.
                    } else {
                        30.
                    }))
                    .pl(z(match style {
                        SidebarStyle::Cards => 13.,
                        SidebarStyle::Compact => 24.,
                        SidebarStyle::List => 50.,
                    }))
                    .pr(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(if style == SidebarStyle::Cards {
                        10.
                    } else {
                        6.
                    }))
                    .rounded(z(7.))
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.tx.opacity(0.055)).text_color(p.tx))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(glyph(
                        if open {
                            Glyph::ChevronDown
                        } else {
                            Glyph::ChevronRight
                        },
                        12.,
                        p.fa,
                        p.side,
                    ))
                    .child(div().flex_1().child(format!("{label} ({})", list.len())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let g = &mut this.sidebar.places.open_groups;
                        if !g.remove(&key) {
                            g.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if open {
                for pane in list {
                    rows.push(self.chat_row(pane, w, false, place, cx));
                }
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(if style == SidebarStyle::Cards { 6. } else { 1. }))
            .mt(px(if style == SidebarStyle::Cards { 4. } else { 1. }))
            .when(style == SidebarStyle::Cards, |d| d.pl(z(15.)).pb(z(10.)))
            .when(style != SidebarStyle::Cards, |d| d.mb(z(3.)))
            .children(rows)
    }

    /// A state word in its color with its icon (working: the sweeping word); never color
    /// alone.
    fn state_word_el(&self, st: &RowState, id: String, p: &Pal) -> AnyElement {
        let base = div().flex_none().text_size(z(12.));
        if st.tone == RowTone::Working {
            return working_word(base, st.word, id, p);
        }
        let color = match st.tone {
            RowTone::Warn => p.warn,
            RowTone::Done => p.ok,
            _ => p.err,
        };
        let g = match st.icon {
            Some(RowIcon::Approve) => Some(Glyph::Shield),
            Some(RowIcon::Login) => Some(Glyph::Login),
            Some(RowIcon::Done) => Some(Glyph::Check),
            Some(RowIcon::Failed) => Some(Glyph::Error),
            None => None,
        };
        base.flex()
            .items_center()
            .gap(z(4.))
            .text_color(color)
            .children(g.map(|g| glyph(g, 12., color, p.side)))
            .child(st.word)
            .into_any_element()
    }

    /// One open chat (`ChatRow`): click reveals it, right-click opens its menu; on hover
    /// settle, snooze and pin (back / wake and pin in its groups). `pins`: in Pinned or
    /// Working, where it also names its project.
    fn chat_row(
        &mut self,
        pane: &Pane,
        w: &Workspace,
        pins: bool,
        place: ChatPlace,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let now = wraithgrid_usage::now_ms();
        let style = self.sidebar_style();
        // The lane layout (`lane.css`): list rows at 13px, fills 8% / 11%.
        let lane = self.side_lane(cx);
        let (hover_a, on_a) = row_fills(lane);
        // From the keyboard (#231): the row and its buttons are Tab stops; focus anywhere in
        // the row shows the buttons, Shift+F10 or the Menu key opens its menu under it.
        let (wrap_focus, row_focus) = self
            .sidebar
            .chat_focus
            .entry(pane.id.clone())
            .or_insert_with(|| (cx.focus_handle(), cx.focus_handle().tab_stop(true)))
            .clone();
        self.sidebar.chats_drawn.push(pane.id.clone());
        let focus_in = self.sidebar.focus_row.as_deref() == Some(pane.id.as_str());
        let row_bounds = self.sidebar.row_bounds.clone();
        let bounds_key = format!("chat:{}", pane.id);
        let c = self.config();
        let dark = cx.theme().mode.is_dark();
        let account = pane.account_id.as_deref().and_then(|a| c.account(a));
        let status = self.pane_status(&pane.id);
        let on = self.side_view() == "grid" && self.focused.as_deref() == Some(pane.id.as_str());
        let busy = matches!(status, Some("running" | "starting" | "background"));
        let loud = matches!(status, Some("approval" | "login"));
        let git = self.git_heads.get(&pane.cwd);
        let branch = git.and_then(|g| g.branch.clone());
        let changed = git.map_or(0, |g| g.changed);
        // How an exited terminal ended ("Exited with code 0."): a clean exit is "Stopped".
        let exit = self
            .terminals
            .get(&pane.id)
            .and_then(|t| t.read(cx).ended())
            .map(|e| {
                e.strip_prefix("Exited with code ")
                    .and_then(|r| r.split([' ', '.']).next())
                    .and_then(|c| c.parse::<i64>().ok())
                    .unwrap_or(1)
            });
        let until = (place == ChatPlace::Snoozed)
            .then(|| snoozed_until(pane))
            .flatten();
        let when = match until {
            Some(at) => Some(wake_label(&chrono::Local, at, now)),
            None => self.chat_active_at(pane).map(|at| ago(at, now)),
        };
        let title = pane_label(c, pane);
        let project = pins.then(|| w.name.clone());
        let tip = [
            Some(title.clone()),
            project.clone(),
            Some(branch.clone().unwrap_or_else(|| folder_name(&pane.cwd))),
            account.map(|a| a.name.clone()),
            until.map(|at| format!("snoozed until {}", wake_label(&chrono::Local, at, now))),
            (place == ChatPlace::Settled).then(|| "settled".to_string()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        // Working or in the background, the logo pops and turns (`.side-chat.busy`).
        let mark_size = if style == SidebarStyle::Cards {
            14.
        } else {
            13.
        };
        let mark = match account {
            Some(a) if busy => turning_logo(a.cli.as_str(), &a.name, mark_size, &p, cx),
            Some(a) => provider_logo(a.cli.as_str(), &a.name, mark_size, &p),
            None => glyph(Glyph::Monitor, 14., p.mu, p.side).into_any_element(),
        };
        let group = SharedString::from(format!("sch-g-{}", pane.id));
        let menu_open = self
            .sidebar
            .places
            .menu
            .as_ref()
            .is_some_and(|m| m.pane == pane.id);
        let all = if place == ChatPlace::Main { 3 } else { 2 };
        let list_px = self
            .sidebar
            .drag_width
            .unwrap_or(c.settings.sidebar_width as f32)
            - 16.
            - if style == SidebarStyle::Cards && !pins {
                15.
            } else {
                0.
            };
        let state = match style {
            SidebarStyle::List => None,
            _ => row_state(status, exit),
        };
        let has_word = loud || busy;
        let shown = hover_buttons(style, list_px, all, has_word);
        let id = pane.id.clone();
        let word_id = format!("sch-working-{}", pane.id);

        // ---- What the row says, per style ----
        let small_text = |t: String| {
            div()
                .flex_none()
                .text_size(z(11.5))
                .text_color(p.fa)
                .child(t)
        };
        let row = div()
            .id(SharedString::from(format!("side-chat-{}", pane.id)))
            .a11y_toggle(title.clone(), on)
            .cursor_pointer()
            .tooltip({
                let tip = tip.clone();
                move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener({
                let (ws, id) = (w.id.clone(), pane.id.clone());
                move |this, _, window, cx| this.reveal_chat(&ws, &id, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = pane.id.clone();
                    move |this, e: &MouseDownEvent, _, cx| {
                        this.open_chat_menu(id.clone(), e.position, false, place, cx)
                    }
                }),
            )
            .track_focus(&row_focus)
            .focus_visible(move |s| s.shadow(crate::a11y::ring_shadow(p.acct)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_key_down(cx.listener({
                let (id, rows, key) = (pane.id.clone(), row_bounds.clone(), bounds_key.clone());
                move |this, e: &KeyDownEvent, _, cx| {
                    let k = &e.keystroke;
                    let menu_key = (k.key == "f10" && k.modifiers.shift)
                        || k.key == "menu"
                        || k.key == "contextmenu";
                    if !menu_key {
                        return;
                    }
                    let at = rows
                        .borrow()
                        .get(&key)
                        .map_or(point(px(40.), px(120.)), |b| {
                            b.bottom_left() + point(px(12.), px(0.))
                        });
                    this.open_chat_menu(id.clone(), at, false, place, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    move |b, _, _| {
                        row_bounds.borrow_mut().insert(bounds_key, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let row = match style {
            SidebarStyle::List => {
                let right = if loud {
                    let word = if status == Some("login") {
                        "Sign in"
                    } else {
                        "Needs you"
                    };
                    Some(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(p.warn)
                            .child(word)
                            .into_any_element(),
                    )
                } else if busy {
                    let word = if status == Some("background") {
                        "Background"
                    } else {
                        "Working"
                    };
                    Some(working_word(
                        div().flex_none().text_size(z(12.)),
                        word,
                        word_id,
                        &p,
                    ))
                } else {
                    when.clone().map(|t| {
                        small_text(t)
                            .group_hover(group.clone(), |s| s.hidden())
                            .when(focus_in, |d| d.hidden())
                            .into_any_element()
                    })
                };
                row.h(z(32.))
                    .pl(z(if pins { 10. } else { 50. }))
                    .pr(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(9.))
                    .rounded(z(7.))
                    .text_size(z(if lane { 13. } else { 13.5 }))
                    .text_color(if on { p.tx } else { p.mu })
                    .when(on, |d| {
                        d.font_weight(FontWeight::MEDIUM).bg(p.tx.opacity(on_a))
                    })
                    .when(!on && menu_open, |d| d.bg(p.tx.opacity(hover_a)))
                    .when(!on, |d| d.hover(|s| s.text_color(p.tx)))
                    .map(|d| {
                        if on || menu_open {
                            d
                        } else {
                            crate::motion::hover_fill(
                                d,
                                format!("side-row-{}", pane.id),
                                None,
                                p.tx.opacity(hover_a),
                            )
                        }
                    })
                    .group_hover(group.clone(), move |s| s.pr(z(shown as f32 * 25. + 8.)))
                    .when(focus_in, |d| d.pr(z(shown as f32 * 25. + 8.)))
                    .child(mark)
                    .child(div().flex_1().min_w(px(0.)).truncate().child(title.clone()))
                    .when_some(project, |d, pj| {
                        d.child(
                            small_text(pj)
                                .flex_shrink(1.)
                                .max_w(relative(0.4))
                                .truncate()
                                .group_hover(group.clone(), |s| s.hidden())
                                .when(focus_in, |d| d.hidden()),
                        )
                    })
                    .children(right)
            }
            SidebarStyle::Compact => {
                let dot = match state.as_ref().map(|s| s.tone) {
                    Some(RowTone::Working | RowTone::Done) => p.ok,
                    Some(RowTone::Warn) => p.warn,
                    Some(RowTone::Bad) => p.err,
                    None => transparent_black(),
                };
                let right = match &state {
                    Some(st) => Some(self.state_word_el(st, word_id, &p)),
                    None => when.clone().map(|t| small_text(t).into_any_element()),
                };
                row.h(z(26.))
                    .pl(z(if pins { 10. } else { 24. }))
                    .pr(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .rounded(z(7.))
                    .text_size(z(13.))
                    .text_color(if on { p.tx } else { p.mu })
                    .when(on, |d| {
                        d.font_weight(FontWeight::SEMIBOLD).bg(p.tx.opacity(on_a))
                    })
                    .when(!on && menu_open, |d| d.bg(p.tx.opacity(hover_a)))
                    .when(!on, |d| d.hover(|s| s.text_color(p.tx)))
                    .map(|d| {
                        if on || menu_open {
                            d
                        } else {
                            crate::motion::hover_fill(
                                d,
                                format!("side-row-{}", pane.id),
                                None,
                                p.tx.opacity(hover_a),
                            )
                        }
                    })
                    .group_hover(group.clone(), move |s| s.pr(z(shown as f32 * 23. + 9.)))
                    .when(focus_in, |d| d.pr(z(shown as f32 * 23. + 9.)))
                    .child(
                        div()
                            .flex_none()
                            .size(z(6.))
                            .rounded_full()
                            .bg(dot)
                            .group_hover(group.clone(), |s| s.opacity(0.)),
                    )
                    .child(div().flex_1().min_w(px(0.)).truncate().child(title.clone()))
                    .when_some(project, |d, pj| {
                        d.child(
                            small_text(pj)
                                .flex_shrink(1.)
                                .max_w(relative(0.4))
                                .truncate()
                                .group_hover(group.clone(), |s| s.hidden())
                                .when(focus_in, |d| d.hidden()),
                        )
                    })
                    .when_some(right, |d, r| {
                        d.child(
                            div()
                                .flex_none()
                                .group_hover(group.clone(), |s| s.hidden())
                                .when(focus_in, |d| d.hidden())
                                .child(r),
                        )
                    })
            }
            SidebarStyle::Cards => {
                // One elevation step: a 1px border, 10px corners and a small shadow (dark:
                // carried by a lifted fill and a visible border; light: white on a hairline).
                let line = if dark { p.line2 } else { p.line };
                let line_hover = if dark {
                    mix(p.line2, p.tx, 0.14)
                } else {
                    p.line2
                };
                let fill_hover = if dark {
                    mix(p.panel, p.tx, 0.04)
                } else {
                    p.panel
                };
                let fill_on = mix(p.panel, p.acc, 0.10);
                let line_on = mix(p.line2, p.acc, 0.70);
                let rest = if dark {
                    vec![
                        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.5)).blur_radius(px(2.)),
                        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 1., 0.04)).inset(),
                    ]
                } else {
                    vec![
                        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.06)).blur_radius(px(2.)),
                        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.08))
                            .blur_radius(px(3.))
                            .spread_radius(px(-1.)),
                    ]
                };
                let lifted = if dark {
                    vec![
                        BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.6))
                            .blur_radius(px(6.))
                            .spread_radius(px(-1.)),
                        BoxShadow::new(px(0.), px(1.), hsla(0., 0., 1., 0.05)).inset(),
                    ]
                } else {
                    vec![
                        BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.07)).blur_radius(px(4.)),
                        BoxShadow::new(px(0.), px(4.), hsla(0., 0., 0., 0.12))
                            .blur_radius(px(10.))
                            .spread_radius(px(-4.)),
                    ]
                };
                // A pull request made in Changes this session (`knownPrNumber`).
                let pr = crate::changes::known_pr_number(
                    &resolve_user_path(&pane.cwd, &home_dir()),
                    branch.as_deref(),
                );
                let detail = card_detail(status, exit, branch.as_deref(), changed, pr);
                let hover_pad = shown as f32 * 25. - 4.;
                let line3 = div()
                    .h(z(16.))
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .group_hover(group.clone(), move |s| s.pr(z(hover_pad)))
                    .when(focus_in, |d| d.pr(z(hover_pad)))
                    .when(detail.is_none(), |d| {
                        d.children(account.map(|a| {
                            div()
                                .flex_shrink(1.)
                                .min_w(px(0.))
                                .truncate()
                                .child(a.name.clone())
                        }))
                    })
                    .when_some(detail.clone(), |d, det| {
                        d.children(
                            det.state
                                .as_ref()
                                .map(|st| self.state_word_el(st, word_id.clone(), &p)),
                        )
                        .when_some(det.branch.clone(), |d, b| {
                            d.child(
                                div()
                                    .flex_shrink(1.)
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap(z(4.))
                                    .overflow_hidden()
                                    .child(glyph(Glyph::Branch, 12., p.fa, p.panel))
                                    .child(div().min_w(px(0.)).truncate().child(b))
                                    .children(
                                        det.changes
                                            .clone()
                                            .map(|ch| div().flex_none().ml(z(4.)).child(ch)),
                                    ),
                            )
                        })
                        .children(det.pr.clone().map(|pr| div().flex_none().child(pr)))
                    })
                    .child(div().flex_1())
                    .children(when.clone().map(|t| {
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .group_hover(group.clone(), |s| s.hidden())
                            .when(focus_in, |d| d.hidden())
                            .child(t)
                    }));
                row.py(z(8.))
                    .px(z(10.))
                    .border_1()
                    .rounded(z(10.))
                    .text_size(z(13.))
                    .line_height(z(20.))
                    .border_color(if on { line_on } else { line })
                    .bg(if on || menu_open { fill_on } else { p.panel })
                    .shadow(rest)
                    .when(!on, move |d| {
                        d.hover(move |s| {
                            s.border_color(line_hover)
                                .bg(fill_hover)
                                .shadow(lifted.clone())
                        })
                    })
                    .child(
                        div()
                            .flex()
                            .gap(z(8.))
                            .child(
                                div()
                                    .w(z(16.))
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .when(project.is_some(), |d| d.pt(z(19.)))
                                    .child(
                                        div()
                                            .h(z(18.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(mark),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(z(3.))
                                    .when_some(project, |d, pj| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_size(z(12.))
                                                .line_height(z(16.))
                                                .text_color(p.fa)
                                                .child(pj),
                                        )
                                    })
                                    .child(
                                        div()
                                            .line_height(z(18.))
                                            .line_clamp(2)
                                            .text_color(p.tx)
                                            .font_weight(if on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .child(title.clone()),
                                    )
                                    .child(line3),
                            ),
                    )
            }
        };

        // ---- The hover buttons (`.sch-acts`) ----
        let act_size = if style == SidebarStyle::Compact {
            22.
        } else {
            24.
        };
        let act = |key: &str, g: Glyph, tip: &'static str, lit: bool| {
            div()
                .id(SharedString::from(format!("sch-{key}-{}", pane.id)))
                .a11y_button(tip)
                .tab_ring(p.acct)
                .size(z(act_size))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(6.))
                .cursor_pointer()
                .when(lit, |d| d.bg(p.raise))
                .hover(|s| s.bg(p.raise))
                .tooltip(move |window, cx| crate::tooltip::tip(tip).build(window, cx))
                .child(glyph(g, 14., if lit { p.tx } else { p.fa }, p.side))
        };
        let mut buttons: Vec<AnyElement> = vec![];
        if place == ChatPlace::Main {
            let (a, b) = (id.clone(), id.clone());
            buttons.push(
                act(
                    "settle",
                    Glyph::Settle,
                    "Settle: done for now (it keeps running)",
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.settle_pane(&a, cx)
                }))
                .into_any_element(),
            );
            let snoozing = self
                .sidebar
                .places
                .menu
                .as_ref()
                .is_some_and(|m| m.pane == id && m.snooze_only);
            buttons.push(
                act(
                    "snooze",
                    Glyph::Snooze,
                    "Snooze: hide it until later",
                    snoozing,
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let at = e.position() + point(px(-8.), px(14.));
                    this.open_chat_menu(b.clone(), at, true, ChatPlace::Main, cx)
                }))
                .into_any_element(),
            );
        } else {
            let a = id.clone();
            let tip = if place == ChatPlace::Snoozed {
                "Wake now"
            } else {
                "Back to the list"
            };
            buttons.push(
                act("back", Glyph::ArrowUp, tip, false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.wake_pane(&a, cx)
                    }))
                    .into_any_element(),
            );
        }
        let a = id.clone();
        let pin_tip = if pane.pinned { "Unpin" } else { "Pin to top" };
        buttons.push(
            act("pin", Glyph::Pin, pin_tip, pane.pinned)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_pin(&a, cx)
                }))
                .into_any_element(),
        );
        buttons.truncate(shown);
        let acts = div()
            .absolute()
            .right(z(if style == SidebarStyle::Cards { 6. } else { 4. }))
            .when(style == SidebarStyle::Cards, |d| d.bottom(z(4.)))
            .when(style != SidebarStyle::Cards, |d| {
                d.top_0().bottom_0().flex().items_center()
            })
            .child(div().flex().gap(px(1.)).children(buttons))
            .opacity(if menu_open || focus_in { 1. } else { 0. })
            .group_hover(group.clone(), |s| s.opacity(1.));
        // The highlight comes in over 120ms when a chat is picked (`.side-ind`, --side-t and
        // --side-ease), instead of jumping; cards keep their own lift.
        let row = if on && style != SidebarStyle::Cards {
            let fill = p.tx;
            crate::motion::animate(
                row,
                SharedString::from(format!("sel-{id}")),
                120,
                crate::motion::ui_ease(),
                move |d, t| d.bg(fill.opacity(0.09 * t)),
            )
        } else {
            row.into_any_element()
        };
        // Needs you: the row pulses once (`side-pulse` 0.9s).
        let pulse_key = SharedString::from(format!("pulse-{}", pane.id));
        let pulses = crate::motion::track(&pulse_key, loud);
        let warn = p.warn;
        let row = if loud && pulses > 0 {
            crate::motion::animate(
                div().rounded(z(7.)).child(row),
                SharedString::from(format!("{pulse_key}-{pulses}")),
                900,
                |t| t,
                move |d, t| d.bg(warn.opacity(0.14 * (1. - (t * 2. - 1.).abs()))),
            )
        } else {
            row
        };
        let el = div()
            .id(SharedString::from(format!("sch-wrap-{}", pane.id)))
            .track_focus(&wrap_focus)
            .group(group)
            .relative()
            .flex_none()
            .child(row)
            .child(acts);
        // A chat that came after the sidebar first drew slides in (`side-row-in` 0.28s).
        let now_i = std::time::Instant::now();
        let started = *self.sidebar.places.started.get_or_insert(now_i);
        let born = *self
            .sidebar
            .places
            .born
            .entry(pane.id.clone())
            .or_insert(now_i);
        if born.duration_since(started) > Duration::from_millis(1500)
            && born.elapsed() < Duration::from_millis(400)
        {
            crate::motion::rise(
                el,
                SharedString::from(format!("row-in-{}", pane.id)),
                280,
                6.,
                crate::motion::ui_ease(),
            )
        } else {
            el.into_any_element()
        }
    }

    /// Opens a chat's menu (right-click) or its Snooze menu (the hover button).
    fn open_chat_menu(
        &mut self,
        pane: String,
        at: Point<Pixels>,
        snooze_only: bool,
        place: ChatPlace,
        cx: &mut Context<Self>,
    ) {
        self.close_menus(cx);
        self.sidebar.places.menu = Some(ChatMenu {
            pane,
            at,
            snooze_only,
            place,
            opened_at: wraithgrid_usage::now_ms(),
        });
        self.menu_opened(false);
        cx.notify();
    }

    /// Closes the chat menu; true when one was open.
    pub(super) fn close_chat_menu(&mut self) -> bool {
        self.sidebar.places.menu.take().is_some()
    }

    pub(super) fn chat_menu_open(&self) -> bool {
        self.sidebar.places.menu.is_some()
    }

    fn chat_menu_items(&self, m: &ChatMenu, p: &Pal) -> Vec<MenuItem<ChatAct>> {
        let Some(pane) = self.find_pane(&m.pane) else {
            return vec![];
        };
        let id = pane.id.clone();
        let g = |g: Glyph| glyph(g, 14., p.mu, p.panel);
        let presets = wraithgrid_core::prefs::text(&self.config().settings.prefs, "snoozePresets");
        let presets = if presets.trim().is_empty() {
            DEFAULT_SNOOZE_PRESETS
        } else {
            presets
        };
        let snooze: Vec<MenuItem<ChatAct>> = snooze_choices(&chrono::Local, m.opened_at, presets)
            .into_iter()
            .enumerate()
            .map(|(i, c)| MenuItem {
                heading: (i == 0).then_some("Snooze until"),
                divider: i == 0 && !m.snooze_only,
                ..MenuItem::new(c.label, ChatAct::Snooze(id.clone(), c.at)).note(wake_label(
                    &chrono::Local,
                    c.at,
                    m.opened_at,
                ))
            })
            .collect();
        if m.snooze_only {
            return snooze;
        }
        let pin = if pane.pinned { "Unpin" } else { "Pin to top" };
        let mut items = vec![
            MenuItem::new("Open", ChatAct::Open(id.clone())),
            MenuItem::new(pin, ChatAct::Pin(id.clone())).icon(g(Glyph::Pin)),
            if m.place == ChatPlace::Main {
                MenuItem::new("Settle", ChatAct::Settle(id.clone())).icon(g(Glyph::Settle))
            } else {
                let back = if m.place == ChatPlace::Snoozed {
                    "Wake now"
                } else {
                    "Back to the list"
                };
                MenuItem::new(back, ChatAct::Wake(id.clone())).icon(g(Glyph::ArrowUp))
            },
        ];
        if m.place != ChatPlace::Snoozed {
            items.extend(snooze);
        }
        items.push(MenuItem {
            divider: true,
            ..MenuItem::new("Close chat", ChatAct::Close(id)).icon(g(Glyph::Close))
        });
        items
    }

    fn run_chat_menu(&mut self, act: ChatAct, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus(cx);
        match act {
            ChatAct::Open(id) => {
                if let Some(ws) = self
                    .config()
                    .workspaces
                    .iter()
                    .find(|w| w.panes.iter().any(|p| p.id == id))
                    .map(|w| w.id.clone())
                {
                    self.reveal_chat(&ws, &id, window, cx);
                }
            }
            ChatAct::Pin(id) => self.toggle_pin(&id, cx),
            ChatAct::Settle(id) => self.settle_pane(&id, cx),
            ChatAct::Wake(id) => self.wake_pane(&id, cx),
            ChatAct::Snooze(id, at) => self.snooze_pane(&id, at, cx),
            ChatAct::Close(id) => self.close_pane(id, cx),
        }
        cx.notify();
    }

    /// The chat menu over everything, with a scrim that closes it.
    pub(super) fn chat_menu_layer(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(m) = self.sidebar.places.menu.as_ref() else {
            return vec![];
        };
        let p = pal(cx);
        let at = m.at;
        let label = if m.snooze_only { "Snooze" } else { "Chat" };
        let items = self.chat_menu_items(m, &p);
        let card = self.menu_card(
            "chat-menu",
            label,
            items,
            None,
            |this, act, window, cx| this.run_chat_menu(act, window, cx),
            window,
            cx,
        );
        vec![
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("chat-menu-scrim")
                        .occlude()
                        .w(viewport.width)
                        .h(viewport.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.close_menus(cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, _, cx| {
                                this.close_menus(cx);
                            }),
                        ),
                ),
            )
            .with_priority(2)
            .into_any_element(),
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(4.))
                    .child(card),
            )
            .with_priority(3)
            .into_any_element(),
        ]
    }

    /// What was just settled, snoozed, closed or deleted, in one line with Undo (`UndoNotice`),
    /// at the top right of the window. It goes after a few seconds, never while the pointer or
    /// the keyboard is on it.
    pub(super) fn undo_layer(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let zoom = self.config().settings.ui_zoom as f32;
        let u = self.sidebar.places.undo.as_mut()?;
        // `onFocus` / `onBlur`: the keyboard on its button holds it.
        u.focused = u.focus.is_focused(window);
        let u = self.sidebar.places.undo.as_ref()?;
        let p = pal(cx);
        let w = (420. * zoom).min(f32::from(viewport.width) - 28.);
        let x = f32::from(viewport.width) - 18. * zoom - w;
        let tip = u.text.clone();
        Some(
            deferred(
                anchored()
                    .position(point(px(x), px(66. * zoom)))
                    .child(crate::motion::rise(
                        div()
                            .id("undo")
                            .role(Role::Status)
                            .aria_label(u.text.clone())
                            .occlude()
                            .w(px(w))
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .id("undo-card")
                                    .flex()
                                    .items_center()
                                    .gap(z(10.))
                                    .max_w_full()
                                    .pl(z(14.))
                                    .pr(z(6.))
                                    .py(z(3.))
                                    .rounded(z(8.))
                                    .border_1()
                                    .border_color(p.tx.opacity(0.1))
                                    .bg(p.panel)
                                    .shadow_md()
                                    .text_size(z(13.))
                                    .text_color(p.tx)
                                    .on_hover(cx.listener(|this, h: &bool, _, _| {
                                        if let Some(u) = this.sidebar.places.undo.as_mut() {
                                            u.hover = *h;
                                        }
                                    }))
                                    // `.undo-t`: cut to one line, the whole text as its title.
                                    .child(
                                        div()
                                            .id("undo-t")
                                            .min_w(px(0.))
                                            .truncate()
                                            .tooltip(move |window, cx| {
                                                crate::tooltip::tip(tip.clone()).build(window, cx)
                                            })
                                            .child(u.text.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("undo-btn")
                                            .a11y_button("Undo")
                                            .track_focus(&u.focus)
                                            .focus_visible(move |s| {
                                                s.shadow(crate::a11y::ring_shadow(p.acct))
                                            })
                                            .flex_none()
                                            .h(z(26.))
                                            .px(z(10.))
                                            .flex()
                                            .items_center()
                                            .rounded(z(8.))
                                            .text_size(z(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(p.hover))
                                            .child("Undo")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_undo(true, cx)
                                            })),
                                    ),
                            ),
                        // `undo-in` over `--ui-time`: it drops in from 4px up.
                        SharedString::from(format!("undo-in-{}", u.id)),
                        190,
                        -4.,
                        crate::motion::ui_ease(),
                    )),
            )
            .with_priority(6)
            .into_any_element(),
        )
    }
}
