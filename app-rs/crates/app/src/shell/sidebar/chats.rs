//! The sidebar's chat rows (`Sidebar.tsx`'s ChatRow, PinnedChats, WorkingChats, ChatGroup,
//! ProjectChats) in Settings → Appearance → Sidebar's three styles, and pinning, settling and
//! snoozing chats (2.16): from a row's hover buttons or its right-click menu, with Undo.
//! List is the plain row; Cards two lines hung on the project's tree line (`cards.rs`);
//! Compact one short line with a dot and a word only while the chat does something. A state is
//! always a word or an icon beside its color. The rules are `crate::chat_places`.

use crate::tokens::cpx;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use wraithgrid_i18n::t;

use super::*;
use crate::chat_places::{
    card_line2, card_state_word, chat_place, due_snoozes, group_chats, hover_buttons,
    is_hidden_flagged, is_wake_change, is_working_status, iso_ms, order_chats, row_state,
    snooze_choices, snoozed_until, wake_label, ChatPlace, RowIcon, RowState, RowTone, CARD_PR_W,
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
    NewWindow(String),
    /// Out of the window that has it, into this one.
    Bring(String),
    Pin(String),
    Settle(String),
    Wake(String),
    Snooze(String, i64),
    Close(String),
}

impl Shell {
    /// How an exited terminal ended ("Exited with code 0."): a clean exit is "Stopped".
    pub(in crate::shell) fn exit_code(&self, pane: &str, cx: &App) -> Option<i64> {
        let ended = self.terminals.get(pane)?.read(cx).ended()?;
        let code = ended
            .strip_prefix("Exited with code ")
            .and_then(|r| r.split([' ', '.']).next())
            .and_then(|c| c.parse::<i64>().ok());
        Some(code.unwrap_or(1))
    }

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
        let text = t!("Settled “{title}”", title = p.title);
        self.hide_pane(id, true, None, text, cx);
    }

    /// `snoozePane`: hidden in its project's Snoozed group until `at` (ms).
    pub(in crate::shell) fn snooze_pane(&mut self, id: &str, at: i64, cx: &mut Context<Self>) {
        let now = wraithgrid_usage::now_ms();
        let Some(p) = self.find_pane(id) else { return };
        if at <= now {
            return;
        }
        let text = t!(
            "Snoozed “{title}” until {now}",
            title = p.title,
            now = wake_label(&chrono::Local, at, now)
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
                let at = point(cpx(150.), cpx(330.));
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
            .h(z(28.))
            .flex()
            .items_center()
            .pl(z(8.))
            .pr(z(4.))
            .text_size(z(crate::tokens::TEXT_META))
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
        let section =
            |rows: Vec<AnyElement>| div().flex().flex_col().gap(z(2.)).mb(z(10.)).children(rows);
        if !pins.is_empty() {
            let rows = pins
                .iter()
                .map(|(pane, w)| self.chat_row(pane, w, true, ChatPlace::Main, cx))
                .collect();
            out.push(
                self.places_heading(t!("Pinned").into(), sec)
                    .into_any_element(),
            );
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
                    self.places_heading(t!("Working ({busy})", busy = busy.len()), sec)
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
        let row_h = crate::tokens::ROW * crate::theme::density(cx);
        let r2 = crate::tokens::radius(crate::tokens::R2);
        let order =
            wraithgrid_core::prefs::text(&self.config().settings.prefs, "chatOrder").to_string();
        let listed = listed(w);
        let sorted = order_chats(&listed, &order, |pane| self.chat_active_at(pane));
        let groups = group_chats(&sorted, |id| self.pane_status(id), now);
        let mut rows: Vec<(AnyElement, f32)> = groups
            .main
            .iter()
            .map(|pane| {
                let card = self.chat_row(pane, w, false, ChatPlace::Main, cx);
                (card, cards::CARD_Y)
            })
            .collect();
        if sorted.is_empty() {
            let ws = w.id.clone();
            rows.push((
                div()
                    .id(SharedString::from(format!("side-new-{}", w.id)))
                    .tab_ring(p.acct)
                    .a11y_button(t!("New chat in {name}", name = w.name))
                    .h(z(row_h))
                    .pl(z(8.))
                    .pr(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(r2)
                    .text_color(p.fa)
                    .cursor_pointer()
                    .child(crate::motion::glow(None, p.tx.opacity(0.055), r2))
                    .hover(|d| d.text_color(p.tx))
                    .child(icon_slot(glyph(Glyph::Plus, 14., p.fa, p.side)))
                    .child(div().flex_1().child(t!("New chat")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.side_new_chat(ws.clone(), window, cx)
                    }))
                    .into_any_element(),
                cards::ROW_Y * crate::theme::density(cx),
            ));
        }
        for (label, list, place) in [
            (t!("Snoozed"), &groups.snoozed, ChatPlace::Snoozed),
            (t!("Settled"), &groups.settled, ChatPlace::Settled),
        ] {
            if list.is_empty() {
                continue;
            }
            let key = format!("{}:{}", w.id, label);
            let open = self.sidebar.places.open_groups.contains(&key);
            let tip = t!("{label} chats in {name}", label = label, name = w.name);
            rows.push((
                div()
                    .id(SharedString::from(format!("side-grp-{key}")))
                    .tab_ring(p.acct)
                    .a11y_toggle(format!("{label} ({})", list.len()), open)
                    .h(z(row_h))
                    .pl(z(8.))
                    .pr(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(r2)
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .cursor_pointer()
                    .child(crate::motion::glow(None, p.tx.opacity(0.055), r2))
                    .hover(|d| d.text_color(p.tx))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(icon_slot(glyph(
                        if open {
                            Glyph::ChevronDown
                        } else {
                            Glyph::ChevronRight
                        },
                        12.,
                        p.fa,
                        p.side,
                    )))
                    .child(div().flex_1().child(format!("{label} ({})", list.len())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let g = &mut this.sidebar.places.open_groups;
                        if !g.remove(&key) {
                            g.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                cards::ROW_Y * crate::theme::density(cx),
            ));
            if open {
                for pane in list {
                    rows.push((self.chat_row(pane, w, false, place, cx), cards::CARD_Y));
                }
            }
        }
        // More room after a project's cards than between them: the groups read as groups.
        let last = rows.len().saturating_sub(1);
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(i, (row, y))| cards::tree_row(row, y, i == last, &p));
        div().flex().flex_col().pb(z(8.)).children(rows)
    }

    /// A state word in its color with its icon (working: the sweeping word); never color
    /// alone.
    fn state_word_el(&self, st: &RowState, id: String, p: &Pal) -> AnyElement {
        let base = div().flex_none().text_size(z(12.));
        if st.tone == RowTone::Working {
            return working_word(base, st.word, id, p);
        }
        let g = match st.icon {
            Some(RowIcon::Approve) => Some(Glyph::Shield),
            Some(RowIcon::Login) => Some(Glyph::Login),
            Some(RowIcon::Done) => Some(Glyph::Check),
            Some(RowIcon::Failed) => Some(Glyph::Error),
            None => None,
        };
        // The loud ones are a label; the word alone says "Needs you".
        let color = match st.tone {
            RowTone::Warn => return cards::pill(st.word, None, p.warn, p).into_any_element(),
            RowTone::Bad => return cards::pill(st.word, g, p.err, p).into_any_element(),
            _ => p.ok,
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
        let (fill_hover, fill_on) = cards::fills(&p);
        // From the keyboard (#231): the row and its buttons are Tab stops; focus anywhere in
        // the row shows the buttons, Shift+F10 or the Menu key opens its menu under it.
        // A chat also listed in Pinned or Working has a row in each, with its own focus.
        let drawn = &self.sidebar.chats_drawn;
        let focus_key = match drawn.iter().filter(|id| **id == pane.id).count() {
            0 => pane.id.clone(),
            n => format!("{}#{n}", pane.id),
        };
        let (wrap_focus, row_focus) = self
            .sidebar
            .chat_focus
            .entry(focus_key.clone())
            .or_insert_with(|| (cx.focus_handle(), cx.focus_handle().tab_stop(true)))
            .clone();
        self.sidebar.chats_drawn.push(pane.id.clone());
        let focus_in = self.sidebar.focus_row.as_ref() == Some(&focus_key);
        let row_bounds = self.sidebar.row_bounds.clone();
        let bounds_key = format!("chat:{focus_key}");
        let (tip_bounds, tip_key) = (row_bounds.clone(), bounds_key.clone());
        let c = self.config();
        let account = pane.account_id.as_deref().and_then(|a| c.account(a));
        let status = self.pane_status(&pane.id);
        // Cards say "Failed" for a chat whose CLI ended with an error, as for a terminal (#266).
        let crashed = status == Some("idle")
            && (self.chats.get(&pane.id)).is_some_and(|c| c.read(cx).crashed());
        let status = if crashed { Some("exited") } else { status };
        // An open menu isn't covered by the tooltip of the row under it.
        let tips = !self.sidebar_popup_open();
        let on = self.side_view() == "grid" && self.focused.as_deref() == Some(pane.id.as_str());
        let busy = matches!(status, Some("running" | "starting" | "background"));
        let loud = matches!(status, Some("approval" | "login"));
        let git = self.git_heads.get(&pane.cwd);
        let branch = git.as_ref().and_then(|g| g.branch.clone());
        let changed = git.map_or(0, |g| g.changed);
        // How an exited terminal ended ("Exited with code 0."): a clean exit is "Stopped".
        let exit = self.exit_code(&pane.id, cx);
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
            until.map(|at| {
                t!(
                    "snoozed until {now}",
                    now = wake_label(&chrono::Local, at, now)
                )
            }),
            (place == ChatPlace::Settled).then(|| "settled".to_string()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        // Grey at rest; working or in the background it has its colour, pops and turns
        // (`.side-chat.busy`).
        let mark_size = 12.;
        let mark = match account {
            Some(a) if busy => turning_logo(a.cli.as_str(), &a.name, mark_size, &p, cx),
            Some(a) => quiet_logo(a.cli.as_str(), &a.name, mark_size, &p),
            None => glyph(Glyph::Terminal, 13., p.fa, p.side).into_any_element(),
        };
        let group = SharedString::from(format!("sch-g-{}", pane.id));
        let menu_open = self
            .sidebar
            .places
            .menu
            .as_ref()
            .is_some_and(|m| m.pane == pane.id);
        // The fill a selected row, or one with its menu open, keeps. The row's hover goes on
        // being tracked under it, or a pointer that left meanwhile would leave it lit after.
        let held = (on || menu_open).then_some(if on { fill_on } else { fill_hover });
        let all = if place == ChatPlace::Main { 3 } else { 2 };
        let list_px = self
            .sidebar
            .drag_width
            .unwrap_or(c.settings.sidebar_width as f32)
            // The list's own margin, the card's padding and border.
            - 16.
            - 20.
            - if pins { 0. } else { cards::TREE_INDENT };
        let state = row_state(status, exit);
        let shown = hover_buttons(list_px, all);
        let pr = crate::changes::known_pr(
            &resolve_user_path(&pane.cwd, &home_dir()),
            branch.as_deref(),
        );
        let id = pane.id.clone();
        let word_id = format!("sch-working-{}", pane.id);

        let row = div()
            .id(SharedString::from(format!("side-chat-{}", pane.id)))
            .a11y_toggle(title.clone(), on)
            .cursor_pointer()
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
                        .map_or(point(cpx(40.), cpx(120.)), |b| {
                            b.bottom_left() + point(cpx(12.), px(0.))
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
        let row = {
            let machine = w
                .machine_id
                .as_ref()
                .and_then(|m| c.machines.iter().find(|x| &x.id == m))
                .map(|m| m.name.clone());
            // Without a branch the folder, unless a name beside it says the same; else whose
            // account it runs on.
            let folder = Some(folder_name(&pane.cwd))
                .filter(|f| !cards::same_name(f, &title) && !cards::same_name(f, &w.name))
                .or_else(|| account.map(|a| a.name.clone()));
            let line2 = card_line2(
                list_px,
                machine.as_deref(),
                project.as_deref(),
                branch.as_deref(),
                folder.as_deref(),
                until.and(when.as_deref()),
            );
            // A wake time needs line 2's room from the pull request.
            let snoozed = until.is_some();
            let terminal = pane.view == wraithgrid_core::types::PaneView::Terminal;
            // The row has no room for these at every width, the time at none.
            let more = [
                terminal.then(|| t!("terminal").to_string()),
                machine.map(|m| t!("on {m}", m = m)),
                (changed > 0).then(|| t!("{n} changed", n = changed)),
                pr.map(|(n, st)| cards::pr_words(n, st)),
                state.as_ref().map(|s| s.word.to_string()),
                when.clone()
                    .filter(|_| until.is_none())
                    .map(|t| t!("active {ago}", ago = cards::ago_words(&t))),
            ];
            let tip = more
                .into_iter()
                .flatten()
                .fold(tip.clone(), |t, m| t + " \u{b7} " + &m);
            let card = cards::Card {
                title: title.clone(),
                dim: place != ChatPlace::Main,
                on,
                time: when.clone().filter(|_| until.is_none()),
                state: state.as_ref().map(|st| {
                    if card_state_word(list_px, st) {
                        self.state_word_el(st, word_id, &p)
                    } else {
                        cards::state_icon(st, &p)
                    }
                }),
                line2,
                pr: pr.filter(|_| !snoozed || list_px >= CARD_PR_W),
                mark,
                hover_pad: shown as f32 * (cards::ACT_SIZE + 1.),
                group: group.clone(),
                acts_shown: focus_in
                    || menu_open
                    || crate::motion::hovered(format!("side-row-{focus_key}")),
            };
            cards::card_row(row, card, &p)
                .when(tips, |d| {
                    d.tooltip(move |window, cx| {
                        let tip = crate::tooltip::tip(tip.clone());
                        let card = tip_bounds.borrow().get(&tip_key).copied();
                        let bottom = card.map_or(px(0.), |b| b.bottom());
                        crate::tooltip::under(tip, bottom, window, cx)
                    })
                })
                .map(|d| {
                    crate::motion::row_fill(
                        d,
                        format!("side-row-{focus_key}"),
                        held,
                        held.unwrap_or(fill_hover),
                    )
                })
        };

        // ---- The hover buttons (`.sch-acts`) ----
        let act = |key: &str, g: Glyph, tip: &'static str, lit: bool| {
            div()
                .id(SharedString::from(format!("sch-{key}-{}", pane.id)))
                .a11y_button(tip)
                .tab_ring(p.acct)
                .size(z(cards::ACT_SIZE))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .when(lit, |d| d.bg(p.raise))
                .child(crate::motion::glow(None, p.raise, crate::tokens::r2()))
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
                    t!("Settle: done for now (it keeps running)"),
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
                    t!("Snooze: hide it until later"),
                    snoozing,
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let at = e.position() + point(cpx(-8.), cpx(14.));
                    this.open_chat_menu(b.clone(), at, true, ChatPlace::Main, cx)
                }))
                .into_any_element(),
            );
        } else {
            let a = id.clone();
            let tip = if place == ChatPlace::Snoozed {
                t!("Wake now")
            } else {
                t!("Back to the list")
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
        let pin_tip = if pane.pinned {
            t!("Unpin")
        } else {
            t!("Pin to top")
        };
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
            .right(z(6.))
            // Over line 2, so the title and state stay readable.
            .bottom(z(5.))
            .child(div().flex().gap(px(1.)).children(buttons))
            .opacity(if menu_open || focus_in { 1. } else { 0. })
            .group_hover(group.clone(), |s| s.opacity(1.));
        // The highlight comes in over 120ms when a chat is picked (`.side-ind`, --side-t and
        // --side-ease), instead of jumping.
        let row = if on {
            crate::motion::animate(
                row,
                SharedString::from(format!("sel-{id}")),
                120,
                crate::motion::ui_ease(),
                move |d, t| d.bg(fill_on.opacity(t)),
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
                div().relative().child(row),
                SharedString::from(format!("{pulse_key}-{pulses}")),
                900,
                |t| t,
                move |d, t| {
                    d.child(
                        div()
                            .absolute()
                            .size_full()
                            .top_0()
                            .left_0()
                            .rounded(crate::tokens::r3())
                            .bg(warn.opacity(0.14 * (1. - (t * 2. - 1.).abs()))),
                    )
                },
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
                heading: (i == 0).then_some(t!("Snooze until")),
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
        let pin = if pane.pinned {
            t!("Unpin")
        } else {
            t!("Pin to top")
        };
        let mut items = vec![MenuItem::new(t!("Open"), ChatAct::Open(id.clone()))];
        if self.elsewhere(&id).is_some() {
            items.push(MenuItem::new(
                t!("Move to this window"),
                ChatAct::Bring(id.clone()),
            ));
        } else if !self.alone(&id) {
            items.push(MenuItem::new(
                t!("Open in new window"),
                ChatAct::NewWindow(id.clone()),
            ));
        }
        items.extend([
            MenuItem::new(pin, ChatAct::Pin(id.clone())).icon(g(Glyph::Pin)),
            if m.place == ChatPlace::Main {
                MenuItem::new(t!("Settle"), ChatAct::Settle(id.clone())).icon(g(Glyph::Settle))
            } else {
                let back = if m.place == ChatPlace::Snoozed {
                    t!("Wake now")
                } else {
                    t!("Back to the list")
                };
                MenuItem::new(back, ChatAct::Wake(id.clone())).icon(g(Glyph::ArrowUp))
            },
        ]);
        if m.place != ChatPlace::Snoozed {
            items.extend(snooze);
        }
        items.push(MenuItem {
            divider: true,
            ..MenuItem::new(t!("Close chat"), ChatAct::Close(id)).icon(g(Glyph::Close))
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
            ChatAct::NewWindow(id) => {
                let what = crate::shell::windows::Carry::Pane(id);
                self.open_in_new_window(what, None, window, cx)
            }
            ChatAct::Bring(id) => self.bring_pane(&id, window, cx),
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
        let label = if m.snooze_only {
            t!("Snooze")
        } else {
            t!("Chat")
        };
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
                    .snap_to_window_with_margin(cpx(4.))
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
                                    .rounded(crate::tokens::r2())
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
                                            .a11y_button(t!("Undo"))
                                            .track_focus(&u.focus)
                                            .focus_visible(move |s| {
                                                s.shadow(crate::a11y::ring_shadow(p.acct))
                                            })
                                            .flex_none()
                                            .h(z(26.))
                                            .px(z(10.))
                                            .flex()
                                            .items_center()
                                            .rounded(crate::tokens::r2())
                                            .text_size(z(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .child(crate::motion::glow(
                                                None,
                                                p.hover,
                                                crate::tokens::r2(),
                                            ))
                                            .child(t!("Undo"))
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

/// The column of the projects' icons, for a row's own small icon.
fn icon_slot(icon: impl IntoElement) -> Div {
    div()
        .w(z(16.))
        .flex_none()
        .flex()
        .justify_center()
        .child(icon)
}
