//! Several windows (#280, ADR 0011): opening one with a chat or a project, moving a chat between
//! them, closing one, and getting them back at the next start. What a window shows is in
//! `wraithgrid_core::windows`; here are the windows themselves.

use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_core::config::{drawer_pane_id, Config};
use wraithgrid_core::ids::new_id;
use wraithgrid_core::windows::{self, Display, Place, MAIN};

use super::icons::z;
use super::sidebar::pal;
use super::{ui_btn, AppState, BtnKind, Shell};
use crate::a11y::A11y as _;

/// More would be a mistake, and the config keeps no more.
const MOST: usize = 16;
const PLACE_DELAY: Duration = Duration::from_millis(500);

/// Where a view (a chat, a terminal, a preview) is live: the window that hears its events. The
/// subscriptions end when it goes to another one.
pub(crate) struct Home {
    window: Option<WindowId>,
    _heard: Vec<Subscription>,
}

/// What a new window opens with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Carry {
    Pane(String),
    Project(String),
}

impl AppState {
    /// A window closed. While others are open it is only that window: its record goes, and one
    /// of the others hears its chats. The last one ends the app, unless it went to the tray.
    pub fn window_closed(&self, at: WindowId, cx: &mut App) {
        if *self.leaving.read() {
            return;
        }
        let closed = self.shell_in(at);
        if let (Some((shell, id)), true) = (&closed, self.open_windows() > 1) {
            self.forget(shell);
            let (id, lead) = (id.clone(), self.lead());
            return cx.defer(move |cx| {
                if let Some((heir, window)) = lead.open() {
                    let _ = window.update(cx, |_, window, cx| {
                        heir.update(cx, |s, cx| s.take_over(&id, at, window, cx))
                    });
                }
            });
        }
        let shell = closed.map(|c| c.0).or_else(|| self.lead().upgrade());
        let Some(shell) = shell.filter(|s| !s.read(cx).in_tray()) else {
            return;
        };
        if closed_elsewhere(self, at) {
            return;
        }
        shell.update(cx, |s, cx| {
            s.flush();
            s.flush_chats(cx);
            s.quit_after_chats(None, cx);
        });
    }

    /// The windows that were open beside the main one, where they were.
    fn open_saved(&self, cx: &mut App) {
        let ids: Vec<String> = (self.store.read().get().windows.iter())
            .map(|w| w.id.clone())
            .filter(|id| id != MAIN && self.window_named(id).is_none())
            .collect();
        let main = self.window_named(MAIN);
        for id in &ids {
            self.open_window(id, None, cx);
        }
        if let (Some((shell, window)), false) = (main, ids.is_empty()) {
            self.used(&shell);
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
    }

    /// The window of a record. One that can't be opened gives its chats back.
    fn open_window(&self, id: &str, focus: Option<String>, cx: &mut App) {
        let shell = cx.new(|_| {
            let mut shell = Shell::new(self.clone(), id);
            shell.focused = focus;
            shell
        });
        self.join(shell.clone(), cx);
        if let Err(e) = crate::open_shell_window(shell.clone(), cx) {
            eprintln!("[wraithgrid] window: {e}");
            self.forget(&shell);
            if let Some(lead) = self.lead().upgrade() {
                let id = id.to_string();
                lead.update(cx, |s, cx| {
                    s.update_windows(cx, |c| windows::close(c, &id, MAIN))
                });
            }
        }
    }
}

/// The window that closed was none of ours, and ours are still there (a preview's page).
fn closed_elsewhere(app: &AppState, at: WindowId) -> bool {
    app.shell_in(at).is_none() && app.open_windows() > 0
}

/// The displays there are, the main one first.
fn displays(cx: &App) -> Vec<(DisplayId, Display)> {
    let main = cx.primary_display().map(|d| d.id());
    let mut all: Vec<_> = (cx.displays().iter())
        .map(|d| {
            let b = d.visible_bounds();
            let known = Display {
                // X11 names every screen with zeros.
                id: (d.uuid().ok())
                    .filter(|u| !u.is_nil())
                    .map(|u| u.to_string()),
                x: f32::from(b.origin.x) as i32,
                y: f32::from(b.origin.y) as i32,
                width: f32::from(b.size.width) as i32,
                height: f32::from(b.size.height) as i32,
            };
            (d.id(), known)
        })
        .collect();
    all.sort_by_key(|(id, _)| Some(*id) != main);
    all
}

/// Where the window is, to be opened there again.
fn place_of(window: &Window, cx: &App) -> Place {
    let bounds = window.inner_window_bounds();
    let b = bounds.get_bounds();
    let id = window.display(cx).and_then(|d| d.uuid().ok());
    Place {
        x: f32::from(b.origin.x) as i32,
        y: f32::from(b.origin.y) as i32,
        width: f32::from(b.size.width) as i32,
        height: f32::from(b.size.height) as i32,
        maximized: matches!(bounds, WindowBounds::Maximized(_)),
        fullscreen: matches!(bounds, WindowBounds::Fullscreen(_)),
        display: id.filter(|u| !u.is_nil()).map(|u| u.to_string()),
    }
}

/// How far the window came up from where it was asked to be.
fn shifted(asked: Point<Pixels>, window: &Window, cx: &App) -> (i32, i32) {
    let asked = Place {
        x: f32::from(asked.x) as i32,
        y: f32::from(asked.y) as i32,
        ..Default::default()
    };
    windows::shift(&asked, &place_of(window, cx))
}

impl Shell {
    /// The window's saved place on the displays there are now; None: it has none yet.
    pub fn saved_bounds(&self, cx: &App) -> Option<(WindowBounds, Option<DisplayId>)> {
        let store = self.store.read();
        let record = store.get().windows.iter().find(|w| w.id == self.id)?;
        let displays = displays(cx);
        let known: Vec<Display> = displays.iter().map(|d| d.1.clone()).collect();
        let (p, on) = windows::fit(record.place.as_ref()?, &known, cfg!(target_os = "macos"));
        let b = Bounds::new(
            point(px(p.x as f32), px(p.y as f32)),
            size(px(p.width as f32), px(p.height as f32)),
        );
        let bounds = match (p.fullscreen, p.maximized) {
            (true, _) => WindowBounds::Fullscreen(b),
            (_, true) => WindowBounds::Maximized(b),
            _ => WindowBounds::Windowed(b),
        };
        Some((bounds, on.map(|i| displays[i].0)))
    }

    /// The window is up: its place is remembered from now on, and with the main one the others
    /// that were open come back.
    pub(super) fn window_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        cx.observe_window_bounds(window, |this, window, cx| {
            this._place_task = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(PLACE_DELAY).await;
                let _ = this.update_in(cx, |this, window, cx| this.keep_place(window, cx));
            }));
        })
        .detach();
        if let Some((asked, _)) = self.saved_bounds(cx) {
            let b = asked.get_bounds();
            self.place_shift = None;
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(PLACE_DELAY).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.place_shift = Some(shifted(b.origin, window, cx));
                    this.keep_place(window, cx);
                });
            })
            .detach();
        }
        if self.id == MAIN {
            let app = self.app.clone();
            cx.defer(move |cx| app.open_saved(cx));
        } else {
            // The keyboard goes to the chat it opened with.
            self.close_modal(window, cx);
        }
    }

    fn keep_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Not yet where it will be.
        let Some((x, y)) = self.place_shift else {
            return;
        };
        let (id, mut place) = (self.id.clone(), place_of(window, cx));
        (place.x, place.y) = (place.x - x, place.y - y);
        let store = self.store.read();
        let saved = store.get().windows.iter().find(|w| w.id == id);
        // Its record is gone: it is closing.
        let known = id == MAIN || saved.is_some();
        let same = saved
            .and_then(|w| w.place.as_ref())
            .is_some_and(|p| windows::same_place(p, &place));
        drop(store);
        if known && !same && !*self.leaving.read() {
            self.update_windows(cx, |c| windows::record(c, &id).place = Some(place));
        }
    }

    /// The other window that has this pane now.
    pub(super) fn elsewhere(&self, pane: &str) -> Option<String> {
        let id = windows::elsewhere(self.config(), pane)?.to_string();
        self.window_named(&id).map(|_| id)
    }

    /// When another window has the pane, brings that window forward and does `f` there, after
    /// this. False: nothing of the kind, the caller goes on here.
    pub(super) fn over_there(
        &mut self,
        pane: &str,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) -> bool {
        let Some(id) = self.elsewhere(pane) else {
            return false;
        };
        self.in_window(&id, cx, f);
        true
    }

    fn in_window(
        &self,
        id: &str,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let Some((shell, window)) = self.window_named(id) else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                window.activate_window();
                shell.update(cx, |s, cx| f(s, window, cx));
            });
        });
    }

    /// A project picked by the user: here when this window shows some of it, else in the window
    /// that has it open, else here with all the others show of it.
    pub(super) fn go_to_workspace(&mut self, ws: String, cx: &mut Context<Self>) {
        let c = self.config();
        let has = |l| !wraithgrid_core::layout::tab_ids(l).is_empty();
        let mine = c.workspaces.iter().find(|w| w.id == ws);
        let mine = mine.is_some_and(|w| has(w.layout.as_ref()));
        let theirs: Vec<_> = (c.windows.iter())
            .filter(|w| has(w.layouts.get(&ws)) && self.window_named(&w.id).is_some())
            .collect();
        if mine || theirs.is_empty() {
            return self.select_workspace(ws, cx);
        }
        let open = theirs.iter().find(|w| w.active_workspace == ws);
        if let Some(id) = open.map(|w| w.id.clone()) {
            return self.in_window(&id, cx, move |s, _, cx| s.select_workspace(ws, cx));
        }
        self.bring_project(ws, cx);
    }

    /// All the other windows show of the project comes to this one.
    fn bring_project(&mut self, ws: String, cx: &mut Context<Self>) {
        let me = self.id.clone();
        let project = ws.clone();
        self.move_between(cx, |c| windows::move_project(c, &project, None, &me));
        self.select_workspace(ws, cx);
    }

    /// "Move to this window" on a chat another window has.
    pub(super) fn bring_pane(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (id, me) = (pane.to_string(), self.id.clone());
        self.move_between(cx, |c| windows::move_pane(c, &id, &me));
        self.focused = Some(pane.to_string());
        self.zoomed = None;
        self.side_show_grid();
        self.close_modal(window, cx);
    }

    /// Opens a window with a chat, a terminal or a project, which leaves the window that has it.
    /// Its processes and its view go on as they are. `at`: where it was dropped, in this window.
    pub(super) fn open_in_new_window(
        &mut self,
        what: Carry,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked.is_some() {
            return;
        }
        if self.open_windows() >= MOST {
            let how = t!("Close one of them first.").into();
            return self.show_toast("windows", t!("{n} windows are open", n = MOST), how, cx);
        }
        let id = new_id("w");
        let place = self.next_place(&what, at, window, cx);
        let (me, new) = (self.id.clone(), id.clone());
        let pane = match &what {
            Carry::Pane(p) => Some(p.clone()),
            Carry::Project(_) => None,
        };
        let app = self.app.clone();
        cx.defer(move |cx| app.open_window(&id, pane, cx));
        self.move_between(cx, move |c| {
            windows::open(c, &new, Some(place));
            match &what {
                Carry::Pane(p) => windows::move_pane(c, p, &new),
                Carry::Project(ws) => windows::move_project(c, ws, Some(&me), &new),
            }
        });
    }

    /// A new window's place: where the pane was let go, else a step down and right of this one.
    fn next_place(
        &self,
        what: &Carry,
        at: Option<Point<Pixels>>,
        window: &Window,
        cx: &App,
    ) -> Place {
        let mut p = place_of(window, cx);
        (p.maximized, p.fullscreen) = (false, false);
        if let Carry::Pane(_) = what {
            p.width = (p.width * 2 / 3).max(crate::MIN_WINDOW.0 as i32);
            p.height = (p.height * 9 / 10).max(crate::MIN_WINDOW.1 as i32);
        }
        let from = window.bounds().origin;
        (p.x, p.y) = match at {
            // Under the pointer, as a tab that is pulled off.
            Some(at) => {
                let at = from + at;
                (f32::from(at.x) as i32 - 80, f32::from(at.y) as i32 - 20)
            }
            None => (p.x + 40, p.y + 40),
        };
        let displays: Vec<Display> = displays(cx).into_iter().map(|d| d.1).collect();
        windows::whole(&p, &displays, cfg!(target_os = "macos"))
    }

    /// A pane header was let go outside this window: over another of ours the pane goes there,
    /// else into a window of its own. Only where the system says where windows are (not on
    /// Wayland) can the other window be known.
    pub(super) fn drop_pane_outside(
        &mut self,
        pane: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = window.bounds().origin + at;
        let me = cx.entity();
        let over = cx
            .window_stack()
            .unwrap_or_default()
            .into_iter()
            .find_map(|w| {
                let (shell, id) = self.shell_in(w.window_id()).filter(|(s, _)| *s != me)?;
                let hit = w.update(cx, |_, w, _| w.bounds().contains(&there));
                hit.unwrap_or(false).then_some((shell, w, id))
            });
        let Some((shell, w, _)) = over else {
            // Alone here already: a new window would only be this one again.
            if self.alone(&pane) {
                return;
            }
            return self.open_in_new_window(Carry::Pane(pane), Some(at), window, cx);
        };
        cx.defer(move |cx| {
            let _ = w.update(cx, |_, window, cx| {
                window.activate_window();
                shell.update(cx, |s, cx| s.bring_pane(&pane, window, cx));
            });
        });
    }

    /// The pane is all this window shows, of any project, and the window isn't the main one.
    pub(super) fn alone(&self, pane: &str) -> bool {
        let panes = |c: &Config| -> Vec<String> {
            (c.workspaces.iter())
                .flat_map(|w| wraithgrid_core::layout::tab_ids(w.layout.as_ref()))
                .collect()
        };
        self.id != MAIN && panes(self.config()) == [pane]
    }

    /// A pane made for a project this window doesn't show (by a bot, a paired browser, a
    /// command) goes to the window that has the project open.
    pub(super) fn send_to_open_project(&mut self, ws: &str, pane: &str, cx: &mut Context<Self>) {
        let there = (self.config().windows.iter())
            .find(|w| w.active_workspace == ws && self.window_named(&w.id).is_some())
            .map(|w| w.id.clone());
        if let Some(id) = there {
            self.update_windows(cx, |c| windows::move_pane(c, pane, &id));
        }
    }

    /// Moves panes between windows. One whose last chat goes closes, as a browser's does.
    fn move_between(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Config)) {
        let with_chats = |s: &Self| -> Vec<String> {
            (s.store.read().get().windows.iter())
                .filter(|w| w.id != MAIN && !w.layouts.is_empty())
                .map(|w| w.id.clone())
                .collect()
        };
        let before = with_chats(self);
        self.update_windows(cx, change);
        let after = with_chats(self);
        let empty: Vec<AnyWindowHandle> = (before.iter())
            .filter(|id| !after.contains(id))
            .filter_map(|id| Some(self.window_named(id)?.1))
            .collect();
        cx.defer(move |cx| {
            for w in empty {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    /// The close button of one of several windows: it goes without a question, its agents work
    /// on. False: this is the only one.
    pub(super) fn close_one(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open_windows() < 2 {
            return false;
        }
        crate::files_view::keep_unsaved(cx);
        window.remove_window();
        true
    }

    /// Another window closed: its part of the config goes to the ones left, and this window
    /// hears its chats from now on.
    fn take_over(
        &mut self,
        closed: &str,
        at: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let heir = self.id.clone();
        if closed == MAIN {
            self.id = MAIN.into();
            self.app.rename(&cx.entity(), MAIN);
        }
        self.update_windows(cx, |c| windows::close(c, closed, &heir));
        for (key, home) in self.homes.entries() {
            if home.window == Some(at) {
                self.settle(&key, window, cx);
            }
        }
        self.show_switch_ask(window, cx);
        cx.notify();
    }

    /// The view was made here, or goes on here: this window hears it from now on.
    pub(super) fn heard(&self, key: &str, heard: Vec<Subscription>) {
        let home = Home {
            window: self.here(),
            _heard: heard,
        };
        self.homes.insert(key.to_string(), std::rc::Rc::new(home));
    }

    /// The panes this window draws are live in it: a view that comes from another one is told.
    /// Nothing of the agent behind it is touched.
    pub(super) fn settle_panes(
        &mut self,
        panes: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in panes {
            self.settle(id, window, cx);
            self.settle(&drawer_pane_id(id), window, cx);
        }
    }

    fn settle(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.lives_here(key) {
            return;
        }
        if let Some(chat) = self.chats.get(key) {
            chat.update(cx, |c, cx| c.attach_window(window, cx));
            self.subscribe_chat(&chat, key.to_string(), window, cx);
        } else if let Some(terminal) = self.terminals.get(key) {
            self.subscribe_terminal(&terminal, key, cx);
        } else if let Some(preview) = self.previews.get(key) {
            preview.update(cx, |p, cx| p.attach_window(window, cx));
            self.subscribe_preview(&preview, key, window, cx);
        } else {
            // Their text boxes belong to a window: made again here, from what they were.
            self.file_tabs.remove(key);
            self.diff_tabs.remove(key);
            self.homes.remove(key);
        }
    }

    /// The platform's window this shell is in.
    fn here(&self) -> Option<WindowId> {
        self.window_named(&self.id).map(|(_, w)| w.window_id())
    }

    /// The view is this window's, or nobody's yet.
    pub(super) fn lives_here(&self, key: &str) -> bool {
        (self.homes.get(key)).is_none_or(|h| h.window == self.here())
    }

    /// The user can see this pane in one of the windows.
    pub(super) fn seen_somewhere(&self, pane: &str) -> bool {
        self.other_in_front(&self.id, Some(pane))
    }

    /// One of the windows is in front.
    pub(super) fn in_front(&self) -> bool {
        self.window_active || self.other_in_front(&self.id, None)
    }

    /// A note about a pane, in the window the user looks at.
    pub(super) fn toast_in_front(
        &mut self,
        pane: &str,
        title: String,
        body: String,
        cx: &mut Context<Self>,
    ) {
        let other = self.other_active(&self.id).filter(|_| !self.window_active);
        let Some(shell) = other else {
            return self.show_toast(pane, title, body, cx);
        };
        let pane = pane.to_string();
        cx.defer(move |cx| shell.update(cx, |s, cx| s.show_toast(&pane, title, body, cx)));
    }

    /// A project whose chats are all in other windows: a line that says so, in place of a grid.
    pub(super) fn away(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let c = self.config();
        let ws = c.active();
        let there = ws.panes.iter().find_map(|x| {
            let id = self.elsewhere(&x.id)?;
            Some((id, x.id.clone()))
        });
        let new = ui_btn("away-new", BtnKind::Ghost, &p)
            .a11y_button(t!("New chat here"))
            .child(t!("New chat here"))
            .on_click(cx.listener(|this, _, window, cx| this.open_new_pane(window, cx)));
        let line = match &there {
            Some(_) => t!("This project’s chats are open in another window."),
            None => t!("No chat of this project is open. Pick one in the sidebar."),
        };
        let mut row = div().size_full().p(z(16.)).flex().items_start().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(z(8.))
                .text_size(z(13.))
                .text_color(p.mu)
                .child(div().mr(z(8.)).child(line)),
        );
        let mut buttons = div().flex().gap(z(8.));
        if let Some((id, _)) = there {
            let ws = ws.id.clone();
            let bring = ws.clone();
            buttons =
                buttons
                    .child(
                        ui_btn("away-show", BtnKind::Plain, &p)
                            .a11y_button(t!("Show that window"))
                            .child(t!("Show that window"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let ws = ws.clone();
                                this.in_window(&id, cx, move |s, _, cx| s.select_workspace(ws, cx));
                            })),
                    )
                    .child(
                        ui_btn("away-bring", BtnKind::Ghost, &p)
                            .a11y_button(t!("Bring them here"))
                            .child(t!("Bring them here"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bring_project(bring.clone(), cx)
                            })),
                    );
        }
        row = row.child(buttons.child(new));
        row.into_any_element()
    }
}
