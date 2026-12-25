//! The tabs of each place in the layout (#291): one 40px row over a pane with a tab for every
//! chat, terminal and preview opened there. A tab carries its state (the turning logo of a
//! working chat, a shield where one waits for you), closes from its ×, and is dragged along the
//! row, into another place's row, to a pane's side to split it, or out of the window. Tabs that
//! don't fit go behind "n more". The row at the window's top right also ends with the layout
//! menu, the tool panel's button and the window's own buttons, so the panes need no row above
//! them; its empty space moves the window.

use std::cell::Cell;
use wraithgrid_i18n::t;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use wraithgrid_core::layout::{self, tab_ids, tabs_in};

use super::menu::MenuItem;
use super::sidebar::pal;
use super::*;
use crate::chat_places::{row_state, RowTone};
use crate::tokens::{radius, FILL, FILL2, PRESS, R2, TEXT_UI};

/// The row's height.
pub(super) const BAR: f32 = 40.;
const TAB_H: f32 = 26.;
const TAB_MAX: f32 = 200.;
/// A tab is never narrower than this while others wait behind "n more"; with its gap.
const TAB_MIN: f32 = 122.;
/// "12 more", with its gap.
const MORE_W: f32 = 88.;
/// A tab's mark, a letter or two and its ✕.
const TIGHT: f32 = 76.;
const MENU_W: f32 = 236.;

/// One place of the layout as this frame draws it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Place {
    /// Its way down the layout: the row keeps its state while the tabs in it change.
    pub row: String,
    /// CSS px; None before the grid was drawn once.
    pub width: Option<f32>,
    /// Along the window's top edge; at its top right corner.
    pub top: bool,
    pub corner: bool,
    /// At its top left corner.
    pub start: bool,
    pub tabs: Vec<String>,
    /// The only place there is.
    pub only: bool,
}

/// What a row's own menus are about: the pane (or slot) shown in its place.
#[derive(Clone, PartialEq)]
pub(super) enum TabMenu {
    New(String),
    More(String),
    /// One of the tool panel's own choices.
    Choice(Rc<Choice>),
}

/// A choice something in the window offers in a menu: what it lists and what a pick does.
pub(crate) struct Choice {
    pub label: &'static str,
    /// Each row's word, its second line and whether it is the current one.
    pub items: Vec<(String, Option<String>, bool)>,
    pub run: ChoiceRun,
}

pub(crate) type ChoiceRun = Box<dyn Fn(usize, &mut Window, &mut App)>;

impl PartialEq for Choice {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
    }
}

#[derive(Clone)]
enum Act {
    Chat,
    Terminal,
    Preview,
    Diff,
    Split(SplitDir),
    Show(String),
    Pick(Rc<Choice>, usize),
}

struct Rename {
    pane: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Default)]
pub(super) struct Tabs {
    places: HashMap<String, Place>,
    /// Where each tab was drawn.
    drawn: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    focus: HashMap<String, FocusHandle>,
    menu: Option<(TabMenu, Point<Pixels>)>,
    /// How wide the buttons at the end of the window's top right row are (CSS px, last frame).
    corner_w: Rc<Cell<f32>>,
    rename: Option<Rename>,
}

/// Where a dragged tab would go if it were let go now.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Spot {
    /// Among the tabs of the place showing `.0`, at `.1` counted without the dragged one.
    Among(String, usize),
    /// The same, dropped on the pane itself: after its last tab.
    Join(String),
    Beside(String, SplitDir, bool),
    Slot(String),
}

/// Every place of `node`: the pane or slot it shows, its way there, and the edges it is on.
fn walk(
    node: &LayoutNode,
    row: String,
    (top, left, right): (bool, bool, bool),
    out: &mut Vec<(String, Place)>,
) {
    let place = |key: String| {
        let place = Place {
            row: row.clone(),
            top,
            corner: top && right,
            start: top && left,
            tabs: tabs_in(node),
            ..Default::default()
        };
        (key, place)
    };
    match node {
        LayoutNode::Pane { pane_id, .. } => out.push(place(pane_id.clone())),
        LayoutNode::Empty { slot_id } => out.push(place(grid_motion::slot_key(slot_id))),
        LayoutNode::Split { dir, children, .. } => {
            let (across, last) = (*dir == SplitDir::Row, children.len().saturating_sub(1));
            for (i, c) in children.iter().enumerate() {
                let edges = if across {
                    (top, left && i == 0, right && i == last)
                } else {
                    (top && i == 0, left, right)
                };
                walk(c, format!("{row}-{i}"), edges, out);
            }
        }
    }
}

/// Which of `tabs` a row `room` px wide shows; the rest wait behind "n more". The `shown`
/// one always has its tab.
fn fitting(tabs: &[String], shown: &str, room: f32) -> Vec<String> {
    if tabs.len() as f32 * TAB_MIN <= room {
        return tabs.to_vec();
    }
    let n = (((room - MORE_W) / TAB_MIN) as usize).clamp(1, tabs.len());
    if n == tabs.len() {
        return tabs.to_vec();
    }
    let mut fit = tabs[..n].to_vec();
    if !fit.iter().any(|t| t == shown) && tabs.iter().any(|t| t == shown) {
        fit[n - 1] = shown.to_string();
    }
    fit
}

/// Which part of a pane the pointer is over, from 0 to 1 each way: a side to split it there,
/// or None for its middle.
fn side(x: f32, y: f32) -> Option<(SplitDir, bool)> {
    // The nearest side within a quarter of the pane.
    [
        (x, SplitDir::Row, true),
        (1. - x, SplitDir::Row, false),
        (y, SplitDir::Col, true),
        (1. - y, SplitDir::Col, false),
    ]
    .into_iter()
    .filter(|(d, ..)| *d < 0.25)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, dir, before)| (dir, before))
}

impl Shell {
    /// This frame's places: `boxes` are the layout's, `zoomed` the pane shown alone.
    pub(super) fn lay_tabs(
        &mut self,
        node: Option<&LayoutNode>,
        zoomed: Option<&str>,
        boxes: Option<&grid_motion::Boxes>,
    ) {
        let zoom = self.config().settings.ui_zoom as f32;
        let mut out = vec![];
        if let Some(n) = node {
            walk(n, "tabs".into(), (true, true, true), &mut out);
        }
        let only = out.len() == 1;
        for (key, place) in &mut out {
            place.only = only;
            place.width = boxes
                .and_then(|b| b.get(key))
                .map(|(b, _)| f32::from(b.size.width) / zoom);
            if let Some(z) = zoomed {
                (place.top, place.corner, place.start) = (key == z, key == z, key == z);
            }
        }
        if let Some(z) = zoomed.filter(|z| !out.iter().any(|(k, _)| k == z)) {
            let place = Place {
                row: "tabs-z".into(),
                top: true,
                corner: true,
                start: true,
                tabs: vec![z.to_string()],
                ..Default::default()
            };
            out.push((z.to_string(), place));
        }
        let all: Vec<&String> = out.iter().flat_map(|(_, p)| &p.tabs).collect();
        self.tabs
            .drawn
            .borrow_mut()
            .retain(|id, _| all.contains(&id));
        self.tabs.focus.retain(|id, _| all.contains(&id));
        self.tabs.places = out.into_iter().collect();
    }

    /// The panes draw their own rows: the grid is on screen and has something in it.
    pub(super) fn tab_rows(&self) -> bool {
        self.blocked.is_none() && self.side_view() == "grid" && self.layout_now().is_some()
    }

    /// The open project's layout as this window shows it.
    pub(super) fn layout_now(&self) -> Option<LayoutNode> {
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        shown_layout(ws.layout.as_ref(), &ids)
    }

    /// Changes the open project's layout.
    pub(super) fn edit_layout(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&LayoutNode) -> LayoutNode,
    ) {
        let Some(now) = self.layout_now() else {
            return;
        };
        let next = f(&now);
        if next == now {
            return;
        }
        self.update(cx, |c| {
            let id = c.active_workspace.clone();
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == id) {
                w.layout = Some(next);
            }
        });
    }

    /// The tabs beside `pane`, itself among them.
    fn tabs_beside(&self, pane: &str) -> Vec<String> {
        layout::tabs_with(self.layout_now().as_ref(), pane).unwrap_or_default()
    }

    /// Shows a tab in its place and gives it the keyboard (`keys`), or leaves that on the tab.
    pub(super) fn show_tab(
        &mut self,
        id: &str,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bring_up(id, cx);
        if keys {
            self.focus_pane_view(id, window, cx);
        }
    }

    /// The same with the keyboard left where it is.
    pub(super) fn bring_up(&mut self, id: &str, cx: &mut Context<Self>) {
        self.edit_layout(cx, |l| layout::show_tab(l, id));
        if self.zoomed.is_some() {
            self.zoomed = Some(id.to_string());
        }
        self.focused = Some(id.to_string());
        cx.notify();
    }

    /// Ctrl+Tab, Ctrl+Shift+Tab and the arrows on a tab: the one `by` places on, round.
    pub(super) fn step_tab(
        &mut self,
        by: isize,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let now = self.focused.clone()?;
        let tabs = self.tabs_beside(&now);
        let at = tabs.iter().position(|t| *t == now)? as isize;
        let next = tabs[(at + by).rem_euclid(tabs.len() as isize) as usize].clone();
        if next != now {
            self.show_tab(&next, keys, window, cx);
        }
        Some(next)
    }

    /// The pane that shows when `pane` closes: a tab of its place, else the first one.
    pub(super) fn after_closing(&self, siblings: &[String]) -> Option<String> {
        let now = self.layout_now();
        let same = layout::groups(now.as_ref())
            .into_iter()
            .find_map(|g| match g {
                LayoutNode::Pane { pane_id, .. } => {
                    let tabs = tabs_in(g);
                    tabs.iter()
                        .any(|t| siblings.contains(t))
                        .then(|| pane_id.clone())
                }
                _ => None,
            });
        same.or_else(|| pane_ids(now.as_ref()).into_iter().next())
    }

    /// Focus never rests on a tab that is behind another: it comes forward.
    pub(super) fn front_focused(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.focused.clone() else {
            return;
        };
        let now = self.layout_now();
        if tab_ids(now.as_ref()).contains(&id) && !pane_ids(now.as_ref()).contains(&id) {
            self.edit_layout(cx, |l| layout::show_tab(l, &id));
        }
    }

    // ---- What a tab's menu does ----------------------------------------------------------

    /// Splits `pane`'s place: the tab goes beside its neighbours, and one that is alone gets
    /// an empty place beside it.
    pub(super) fn split_tab(&mut self, pane: &str, dir: SplitDir, cx: &mut Context<Self>) {
        let alone = self.tabs_beside(pane).len() < 2;
        self.zoomed = None;
        self.edit_layout(cx, |l| {
            if alone {
                layout::split_empty(l, pane, new_id("s"), dir)
            } else {
                layout::split_tab(l, pane, pane, dir, false)
            }
        });
        self.focused = Some(pane.to_string());
    }

    /// The place after `pane`'s, by the pane it shows; None with one place.
    pub(super) fn next_pane(&self, pane: &str) -> Option<String> {
        let now = self.layout_now();
        let all = layout::groups(now.as_ref());
        let at = all
            .iter()
            .position(|g| tabs_in(g).iter().any(|t| t == pane))?;
        match all[(at + 1) % all.len()] {
            LayoutNode::Pane { pane_id, .. } if all.len() > 1 => Some(pane_id.clone()),
            _ => None,
        }
    }

    pub(super) fn move_to_next_pane(&mut self, pane: &str, cx: &mut Context<Self>) {
        if let Some(to) = self.next_pane(pane) {
            self.zoomed = None;
            self.edit_layout(cx, |l| layout::move_tab(l, pane, &to, None));
            self.focused = Some(pane.to_string());
        }
    }

    pub(super) fn has_other_tabs(&self, pane: &str) -> bool {
        self.tabs_beside(pane).len() > 1
    }

    /// Closes the other tabs of the place; one that still works stays and is asked about.
    pub(super) fn close_other_tabs(&mut self, pane: &str, cx: &mut Context<Self>) {
        for t in self.tabs_beside(pane) {
            if t != pane {
                self.request_close_pane(t, cx);
            }
        }
    }

    pub(super) fn rename_tab(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, p)) = self.pane_by_id(pane) else {
            return;
        };
        let title = p.title.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            let enter = matches!(e, InputEvent::PressEnter { .. });
            if enter || matches!(e, InputEvent::Blur) {
                this.save_tab_name(enter, window, cx);
            }
        });
        input.update(cx, |s, cx| s.select_all(window, cx));
        window.focus(&input.focus_handle(cx), cx);
        self.tabs.rename = Some(Rename {
            pane: pane.to_string(),
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn save_tab_name(&mut self, keys: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.tabs.rename.take() else {
            return;
        };
        let name: String = r.input.read(cx).value().trim().chars().take(80).collect();
        if !name.is_empty() {
            self.update(cx, |c| {
                let mut all = c.workspaces.iter_mut().flat_map(|w| &mut w.panes);
                if let Some(p) = all.find(|p| p.id == r.pane) {
                    p.title = name;
                }
            });
        }
        if keys {
            self.focus_pane_view(&r.pane, window, cx);
        }
        cx.notify();
    }

    // ---- Dragging ------------------------------------------------------------------------

    /// Where the dragged tab would go now; None where letting go changes nothing.
    pub(super) fn drop_spot(&self) -> Option<Spot> {
        let d = self.pane_drag.as_ref().filter(|d| d.active)?;
        let grid = self.grid_motion.bounds.get()?;
        let at = d.at - grid.origin;
        let bar = px(BAR * self.config().settings.ui_zoom as f32);
        let (key, b) = self.grid_motion.over(at)?;
        if let Some(slot) = key.strip_prefix("slot:") {
            return Some(Spot::Slot(slot.to_string()));
        }
        let place = self.tabs.places.get(&key)?;
        let mine = place.tabs.contains(&d.pane_id);
        if mine && place.tabs.len() < 2 {
            return None;
        }
        if at.y < b.top() + bar {
            let drawn = self.tabs.drawn.borrow();
            let others = place.tabs.iter().filter(|t| **t != d.pane_id);
            let after = others
                .clone()
                .position(|t| drawn.get(t).is_some_and(|b| b.center().x > d.at.x));
            return Some(Spot::Among(key.clone(), after.unwrap_or(others.count())));
        }
        if self.zoomed.is_some() {
            return None;
        }
        let part = |v: Pixels, from: Pixels, len: Pixels| f32::from(v - from) / f32::from(len);
        let x = part(at.x, b.left(), b.size.width);
        let y = part(at.y, b.top() + bar, b.size.height - bar);
        match side(x, y) {
            Some((dir, before)) => Some(Spot::Beside(key, dir, before)),
            None => (!mine).then_some(Spot::Join(key)),
        }
    }

    /// The dragged tab was let go over `spot`.
    pub(super) fn drop_tab(&mut self, id: &str, spot: Spot, cx: &mut Context<Self>) {
        self.edit_layout(cx, |l| match &spot {
            Spot::Among(to, at) => layout::move_tab(l, id, to, Some(*at)),
            Spot::Join(to) => layout::move_tab(l, id, to, None),
            Spot::Beside(to, dir, before) => layout::split_tab(l, id, to, *dir, *before),
            Spot::Slot(slot) => layout::tab_to_slot(l, id, slot),
        });
        if self.zoomed.is_some() {
            self.zoomed = Some(id.to_string());
        }
        self.focused = Some(id.to_string());
    }

    /// Over the pane showing `key`: the part of it a dragged tab would take.
    pub(super) fn drop_mark(&self, key: &str, cx: &App) -> Option<AnyElement> {
        let p = pal(cx);
        let spot = self.drop_spot()?;
        let half = relative(0.5);
        let area = div()
            .absolute()
            .rounded(radius(R2))
            .border(px(1.5))
            .border_color(p.fa)
            .bg(p.tx.opacity(FILL));
        let area = match &spot {
            Spot::Join(k) if k == key => area.inset_0(),
            Spot::Slot(s) if grid_motion::slot_key(s) == key => area.inset_0(),
            Spot::Beside(k, SplitDir::Row, true) if k == key => {
                area.left_0().top_0().bottom_0().w(half)
            }
            Spot::Beside(k, SplitDir::Row, false) if k == key => {
                area.right_0().top_0().bottom_0().w(half)
            }
            Spot::Beside(k, SplitDir::Col, true) if k == key => {
                area.left_0().right_0().top_0().h(half)
            }
            Spot::Beside(k, SplitDir::Col, false) if k == key => {
                area.left_0().right_0().bottom_0().h(half)
            }
            _ => return None,
        };
        Some(crate::motion::animate(
            area,
            SharedString::from(format!("drop-{spot:?}")),
            120,
            crate::motion::ui_ease(),
            |d, t| d.opacity(t),
        ))
    }

    // ---- The row -------------------------------------------------------------------------

    /// What a tab says it is: its title, "New chat" until its first message.
    pub(super) fn tab_label(&self, pane: &Pane) -> String {
        let chat = pane.view == PaneView::Chat && !self.as_terminal.contains(&pane.id);
        if chat && !pane.has_conversation && pane.title == auto_title(pane.shell, &pane.cwd) {
            return t!("New chat").to_string();
        }
        pane_label(self.config(), pane)
    }

    /// A tab's 14px mark: its state where that asks for something, the provider's logo
    /// (turning while it works), else what kind of pane it is.
    fn tab_mark(&self, pane: &Pane, cx: &App) -> AnyElement {
        let p = pal(cx);
        let icon = |name: &str, color: Hsla| {
            crate::icons::named_or_blank(name, z(14.), color).into_any_element()
        };
        if pane.view == PaneView::Preview {
            let warn = (self.previews.get(&pane.id)).is_some_and(|v| v.read(cx).state_word().1);
            return icon("Globe", if warn { p.warn } else { p.fa });
        }
        if pane.view == PaneView::Diff {
            return icon("Diff", p.fa);
        }
        if let Some(path) = pane.file.as_deref().filter(|_| pane.view == PaneView::File) {
            if !self.unsaved_doc(&pane.id, cx) {
                return crate::file_icons::file(
                    path.rsplit(['/', '\\']).next().unwrap_or(path),
                    14.,
                    p.fa,
                );
            }
            let dot = div().size(z(7.)).rounded_full().bg(p.warn);
            return (div().size(z(14.)).flex().items_center().justify_center())
                .child(dot)
                .into_any_element();
        }
        if pane.shell {
            return icon("Terminal", p.fa);
        }
        let status = self.pane_status(&pane.id);
        let state = row_state(status, self.exit_code(&pane.id, cx));
        let (cli, name) = (pane.account_id.as_deref())
            .and_then(|a| self.config().account(a))
            .map_or(("claude".to_string(), String::new()), |a| {
                (a.cli.as_str().to_string(), a.name.clone())
            });
        match state.map(|s| s.tone) {
            Some(RowTone::Warn) if status == Some("login") => icon("Login", p.warn),
            Some(RowTone::Warn) => icon("Shield", p.warn),
            Some(RowTone::Bad) => icon("Error", p.err),
            Some(RowTone::Working) if status != Some("starting") => {
                sidebar::turning_logo(&cli, &name, 14., &p, cx)
            }
            _ => sidebar::provider_logo(&cli, &name, 14., &p),
        }
    }

    /// The row over the place that shows `key` (a pane, or `slot:…`).
    pub(super) fn tab_row(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let place = self.tabs.places.get(key).cloned().unwrap_or_default();
        let pane = self.pane_by_id(key).map(|(_, p)| p.clone());
        let lit = self.focused.as_deref() == Some(key);
        let wide = place.width.is_none_or(|w| w >= 460.);
        let group = SharedString::from(format!("{}-g", place.row));

        let tools = pane.as_ref().map(|pane| {
            let menu_open = self.pane_menu.as_ref().is_some_and(|(m, _)| *m == pane.id);
            self.tab_tools(
                pane,
                &place,
                wide,
                lit || place.only || menu_open,
                &group,
                window,
                cx,
            )
        });
        let corner = place.corner.then(|| {
            let (seen, zoom) = (self.tabs.corner_w.clone(), self.zoom_scale());
            let measure = canvas(
                move |b, window, cx| {
                    let now = f32::from(b.size.width) / zoom;
                    if (seen.replace(now) - now).abs() > 0.5 {
                        crate::page::redraw_soon(window, cx);
                    }
                },
                |_, _, _, _| {},
            );
            div()
                .relative()
                .flex_none()
                .child(measure.absolute().size_full())
                .child(self.corner(window, cx))
        });
        let start = (place.start)
            .then(|| self.menu_button(window, cx))
            .flatten();
        let fixed = {
            // The row's own padding and "+", the pane's tools, and the window's corner.
            let tools = if pane.is_none() {
                0.
            } else if wide {
                92.
            } else {
                32.
            };
            let ends = if place.corner {
                self.tabs.corner_w.get()
            } else {
                0.
            };
            56. + tools + ends + if start.is_some() { 32. } else { 0. }
        };
        let room = place.width.map_or(f32::MAX, |w| w - fixed);
        // No room for a tab beside "n more": the number alone, and no "+".
        let tight = room - MORE_W < TIGHT;
        let fit = fitting(&place.tabs, key, room);
        let behind = place.tabs.len() - fit.len();
        crate::motion::in_row(&place.row, &place.tabs);

        let frame = Rc::new(Cell::new(Bounds::default()));
        let into = match self.drop_spot() {
            Some(Spot::Among(k, at)) if k == key => Some(at),
            _ => None,
        };
        let dragged = self
            .pane_drag
            .as_ref()
            .filter(|d| d.active)
            .map(|d| d.pane_id.clone());
        let mut list = div()
            .id(SharedString::from(format!("{}-list", place.row)))
            .role(Role::TabList)
            .aria_label(t!("Tabs"))
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(z(2.));
        let mut others = 0;
        for id in &fit {
            let mine = dragged.as_deref() == Some(id.as_str());
            if !mine && into == Some(others) {
                list = list.child(self.gap_line(&p));
            }
            others += usize::from(!mine);
            if let Some(tab) = self.tab(id, id == key, lit, &place, &frame, window, cx) {
                list = list.child(tab);
            }
        }
        if into.is_some_and(|at| at >= others) {
            list = list.child(self.gap_line(&p));
        }
        let more = (behind > 0).then(|| {
            self.menu_btn(
                format!("{}-more", place.row),
                TabMenu::More(key.to_string()),
                t!("{behind} more tabs", behind = behind),
                cx,
            )
            .w_auto()
            .ml(z(4.))
            .px(z(8.))
            .gap(z(4.))
            .text_size(z(TEXT_UI))
            .text_color(p.mu)
            .child(if tight {
                behind.to_string()
            } else {
                t!("{n} more", n = behind)
            })
            .child(small(Glyph::ChevronDown, p.mu, p.bg))
        });
        let plus = (pane.is_some() && !(tight && behind > 0)).then(|| {
            self.menu_btn(
                format!("{}-new", place.row),
                TabMenu::New(key.to_string()),
                t!("New tab").into(),
                cx,
            )
            .child(small(Glyph::Plus, p.mu, p.bg))
        });
        let blank = div()
            .id(SharedString::from(format!("{}-blank", place.row)))
            .flex_1()
            .min_w(px(0.))
            .h_full();
        let blank = if place.top {
            self.drag_area(blank)
        } else {
            blank
        };
        let own = frame.clone();
        div()
            .id(SharedString::from(place.row.clone()))
            .group(group)
            .relative()
            .flex_none()
            .h(z(BAR))
            .px(z(6.))
            .flex()
            .items_center()
            .gap(z(2.))
            .text_size(z(TEXT_UI))
            // First, so every tab knows where its row is.
            .child(
                canvas(move |b, _, _| own.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .when(pane.is_some(), |d| {
                let id = key.to_string();
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.open_pane_menu(id.clone(), e.position, false, cx)
                    }),
                )
            })
            .children(start)
            .child(list)
            .children(more)
            .children(plus)
            .child(blank)
            .children(tools)
            .children(corner)
            .into_any_element()
    }

    /// Between two tabs: where the dragged one goes in.
    fn gap_line(&self, p: &sidebar::Pal) -> Div {
        div()
            .flex_none()
            .w(px(2.))
            .h(z(20.))
            .rounded(px(1.))
            .bg(p.tx)
    }

    #[allow(clippy::too_many_arguments)]
    fn tab(
        &mut self,
        id: &str,
        on: bool,
        lit: bool,
        place: &Place,
        frame: &Rc<Cell<Bounds<Pixels>>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = pal(cx);
        let pane = self.pane_by_id(id)?.1.clone();
        if let Some(r) = self.tabs.rename.as_ref().filter(|r| r.pane == id) {
            let input = r.input.clone();
            let field = div()
                .id(SharedString::from(format!("tab-name-{id}")))
                .w(z(TAB_MAX))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        if let Some(r) = this.tabs.rename.take() {
                            this.focus_pane_view(&r.pane, window, cx);
                        }
                        cx.notify();
                    }
                }))
                .child(Input::new(&input).small());
            return Some(field.into_any_element());
        }
        let label = self.tab_label(&pane);
        let mark = self.tab_mark(&pane, cx);
        let status = self.pane_status(id);
        let state = match status {
            Some("idle" | "done") | None => None,
            s => Some(status_label(s)),
        };
        // The terminal's own title too (what the CLI set).
        let detail = match self.previews.get(id) {
            Some(v) => Some(v.read(cx).state_word().0.to_string()),
            None => self.terminals.get(id).map(|t| t.read(cx).title()),
        };
        let tip = [
            Some(label.clone()),
            state.map(str::to_string),
            detail.filter(|t| !t.is_empty()),
            Some(pane.file.clone().unwrap_or_else(|| pane.cwd.clone())),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let said = match state {
            Some(s) => format!("{label}, {s}"),
            None => label.clone(),
        };
        let focus = self
            .tabs
            .focus
            .entry(id.to_string())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let group = SharedString::from(format!("tab-g-{id}"));
        let r = radius(R2);
        let drawn = self.tabs.drawn.clone();
        let carried = self
            .pane_drag
            .as_ref()
            .is_some_and(|d| d.active && d.pane_id == id);
        let ink = if on && lit {
            p.tx
        } else if on {
            p.mu
        } else {
            p.fa
        };
        let rest = on.then(|| p.tx.opacity(if lit { FILL2 } else { FILL }));
        let own = id.to_string();
        let tab = div()
            .id(SharedString::from(format!("tab-{id}")))
            .group(group.clone())
            .role(Role::Tab)
            .aria_label(said)
            .aria_selected(on)
            .track_focus(&focus)
            .tab_ring(p.acct)
            // One stop for the row; the arrows go on from there.
            .tab_stop(on)
            .occlude()
            .relative()
            .flex_shrink(1.)
            .min_w(z(44.))
            .max_w(z(TAB_MAX))
            .h(z(TAB_H))
            .pl(z(8.))
            .pr(z(4.))
            .flex()
            .items_center()
            .gap(z(6.))
            .rounded(r)
            .text_color(ink)
            .cursor_pointer()
            .when(carried, |d| d.opacity(0.4))
            .hover(|s| s.text_color(p.tx))
            .active(move |s| s.bg(p.tx.opacity(PRESS)))
            .child(crate::motion::glow(rest, p.tx.opacity(FILL2), r))
            .child(
                canvas(
                    {
                        let id = own.clone();
                        move |b, _, _| {
                            drawn.borrow_mut().insert(id, b);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, {
                let (id, title) = (own.clone(), label.clone());
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.notify();
                    this.pane_drag = Some(PaneDrag {
                        pane_id: id.clone(),
                        title: title.clone(),
                        start: e.position,
                        at: e.position,
                        active: false,
                    });
                })
            })
            .on_mouse_down(MouseButton::Right, {
                let id = own.clone();
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_pane_menu(id.clone(), e.position, false, cx)
                })
            })
            .on_mouse_up(MouseButton::Middle, {
                let id = own.clone();
                cx.listener(move |this, _, _, cx| this.request_close_pane(id.clone(), cx))
            })
            .on_click({
                let id = own.clone();
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        this.rename_tab(&id, window, cx)
                    } else {
                        this.show_tab(&id, !e.is_keyboard(), window, cx)
                    }
                })
            })
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let by = match e.keystroke.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    _ => return,
                };
                if !e.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    let next = this.step_tab(by, false, window, cx);
                    if let Some(h) = next.and_then(|n| this.tabs.focus.get(&n).cloned()) {
                        window.focus(&h, cx);
                    }
                }
            }))
            .child(div().flex_none().size(z(14.)).child(mark))
            .child(div().min_w(px(0.)).flex_1().truncate().child(label.clone()))
            .child(
                div()
                    .id(SharedString::from(format!("tab-x-{id}")))
                    .a11y_button(t!("Close {label}", label = label))
                    .flex_none()
                    .size(z(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius(crate::tokens::R1))
                    .cursor_pointer()
                    .opacity(if on { 1. } else { 0. })
                    .group_hover(group, |s| s.opacity(1.))
                    .child(crate::motion::glow(
                        None,
                        p.tx.opacity(FILL2),
                        radius(crate::tokens::R1),
                    ))
                    .child(glyph(Glyph::Close, 12., p.mu, p.bg))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click({
                        let id = own.clone();
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.request_close_pane(id.clone(), cx)
                        })
                    }),
            );
        // The fade's box gives way as the tab in it does (44px at least).
        let shown = crate::motion::fade(
            div().min_w(z(44.)).child(tab),
            SharedString::from(format!("tab-in-{id}")),
            140,
        );
        Some(
            crate::motion::glide(
                own,
                SharedString::from(place.row.clone()),
                frame.clone(),
                shown,
            )
            .into_any_element(),
        )
    }

    /// A 26px button of the row that opens one of its menus under itself.
    fn menu_btn(
        &mut self,
        id: String,
        menu: TabMenu,
        tip: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = pal(cx);
        let open = self.tabs.menu.as_ref().is_some_and(|(m, _)| *m == menu);
        let at = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let (seen, r) = (at.clone(), radius(R2));
        div()
            .id(SharedString::from(id))
            .a11y_toggle(tip.clone(), open)
            .tab_ring(p.acct)
            .occlude()
            .relative()
            .flex_none()
            .size(z(TAB_H))
            .flex()
            .items_center()
            .justify_center()
            .rounded(r)
            .cursor_pointer()
            .active(move |s| s.bg(p.tx.opacity(PRESS)))
            .child(crate::motion::glow(
                open.then(|| p.tx.opacity(FILL2)),
                p.tx.opacity(FILL2),
                r,
            ))
            .child(
                canvas(move |b, _, _| seen.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            // Not over its own menu.
            .when(!open, |d| {
                d.tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                this.close_menus(cx);
                if !open {
                    let at = at.get().map_or(e.position(), |b| b.bottom_left());
                    this.tabs.menu = Some((menu.clone(), at + point(px(0.), px(4.))));
                    this.menu_opened(e.is_keyboard());
                }
                cx.notify();
            }))
    }

    /// Offers a choice under `at` (the bottom left of the button that asked).
    pub(crate) fn offer(
        &mut self,
        choice: Choice,
        at: Point<Pixels>,
        keys: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_menus(cx);
        let at = at + point(px(0.), px(4.));
        self.tabs.menu = Some((TabMenu::Choice(Rc::new(choice)), at));
        self.menu_opened(keys);
        cx.notify();
    }

    pub(super) fn close_tab_menu(&mut self) -> bool {
        self.tabs.menu.take().is_some()
    }

    pub(super) fn tab_menu_open(&self) -> bool {
        self.tabs.menu.is_some()
    }

    /// The open menu of a row: what a new tab can be, or the tabs that didn't fit.
    pub(super) fn tab_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, at) = self.tabs.menu.clone()?;
        let p = pal(cx);
        let icon = |name: &str| crate::icons::named_or_blank(name, z(14.), p.mu);
        let (id, label, items) = match &menu {
            TabMenu::New(key) => {
                let key = key.clone();
                let item = move |label: &str, act: Act| MenuItem::new(label, (key.clone(), act));
                let here = self.config().active().machine_id.is_none();
                let mut items = vec![
                    item(t!("Chat…"), Act::Chat)
                        .icon(icon("Compose"))
                        .kbd(self.hint(ShortcutId::NewPane)),
                    item(t!("Terminal"), Act::Terminal).icon(icon("Terminal")),
                ];
                if here {
                    items.push(item(t!("Preview"), Act::Preview).icon(icon("Globe")));
                    items.push(item(t!("Changes"), Act::Diff).icon(icon("Diff")));
                }
                items.push(MenuItem {
                    divider: true,
                    ..item(t!("Split right"), Act::Split(SplitDir::Row)).icon(icon("Preset2"))
                });
                items.push(item(t!("Split down"), Act::Split(SplitDir::Col)));
                ("tab-new-menu", t!("New tab"), items)
            }
            TabMenu::More(key) => {
                let place = self.tabs.places.get(key)?.clone();
                let mut items = vec![];
                for id in &place.tabs {
                    let Some(pane) = self.pane_by_id(id).map(|(_, p)| p.clone()) else {
                        continue;
                    };
                    let act = (key.clone(), Act::Show(id.clone()));
                    items.push(MenuItem {
                        checked: id == key,
                        ..MenuItem::new(self.tab_label(&pane), act).icon(self.tab_mark(&pane, cx))
                    });
                }
                ("tab-more-menu", t!("Tabs"), items)
            }
            TabMenu::Choice(c) => {
                let item = |(i, (label, sub, on)): (usize, &(String, Option<String>, bool))| {
                    let act = (String::new(), Act::Pick(c.clone(), i));
                    MenuItem {
                        checked: *on,
                        sub: sub.clone(),
                        ..MenuItem::new(label.clone(), act)
                    }
                };
                let items = c.items.iter().enumerate().map(item).collect();
                ("choice-menu", c.label, items)
            }
        };
        let card = self.menu_card(
            id,
            label,
            items,
            Some(MENU_W),
            |this, (key, act), window, cx| this.run_tab_menu(&key, act, window, cx),
            window,
            cx,
        );
        Some(self.menu_layer("tab-menu-scrim", at, card, window, cx))
    }

    fn run_tab_menu(&mut self, key: &str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus(cx);
        if self.pane_by_id(key).is_some() {
            self.focused = Some(key.to_string());
        }
        let ws = self.config().active_workspace.clone();
        match act {
            Act::Chat => self.open_new_pane(window, cx),
            Act::Terminal => {
                let cwd = self.pane_by_id(key).map(|(_, p)| p.cwd.clone());
                match cwd {
                    Some(cwd) => {
                        self.add_pane(None, None, cwd, vec![], true, false, cx);
                    }
                    None => self.new_pane(None, cx),
                }
            }
            Act::Preview => self.open_preview(&ws, window, cx),
            Act::Diff => {
                let own = self.pane_by_id(key).map(|(_, p)| p.cwd.clone());
                if let Some(cwd) = own.or_else(|| self.config().active().project_folder()) {
                    self.open_diff_tab(cwd, None, window, cx);
                }
            }
            Act::Split(dir) => self.split_tab(key, dir, cx),
            Act::Show(id) => self.show_tab(&id, true, window, cx),
            // What it changes may ask the shell for something: after this update.
            Act::Pick(c, i) => window.defer(cx, move |window, cx| (c.run)(i, window, cx)),
        }
        cx.notify();
    }

    /// The pane's own buttons at the row's end: its terminal drawer, zoom and ⋯. Quiet until
    /// the row is hovered, unless the pane has the focus.
    #[allow(clippy::too_many_arguments)]
    fn tab_tools(
        &mut self,
        pane: &Pane,
        place: &Place,
        wide: bool,
        shown: bool,
        group: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = pane.id.clone();
        let chat = pane.view == PaneView::Chat && !self.as_terminal.contains(&id);
        let zoomed = self.zoomed.as_deref() == Some(id.as_str());
        let mut tools: Vec<AnyElement> = vec![];
        // The status line says the branch; without it the focused pane does.
        if !self.status_line_on() && self.focused.as_deref() == Some(id.as_str()) {
            tools.extend(self.git_button(false, window, cx));
        }
        if chat && wide {
            let open = pane.drawer.as_ref().is_some_and(|d| d.open);
            let tip = t!(
                "{open} the terminal ({drawer})",
                open = if open { t!("Hide") } else { t!("Show") },
                drawer = self.hint(ShortcutId::Drawer)
            );
            let id = id.clone();
            tools.push(
                self.bar_btn(format!("drawer-{id}"), "Terminal", tip, open, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focused = Some(id.clone());
                        this.toggle_drawer(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if zoomed || (wide && !place.only) {
            let hint = self.hint(ShortcutId::ToggleZoom);
            let (icon, tip) = if zoomed {
                ("Unzoom", t!("Back to all panes ({hint})", hint = hint))
            } else {
                ("Zoom", t!("Only this pane ({hint})", hint = hint))
            };
            let id = id.clone();
            tools.push(
                self.bar_btn(format!("zoom-{id}"), icon, tip, zoomed, cx)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_zoom(Some(id.clone()), cx)),
                    )
                    .into_any_element(),
            );
        }
        let menu_open = self.pane_menu.as_ref().is_some_and(|(m, _)| *m == id);
        tools.push(
            self.bar_btn(
                format!("more-{id}"),
                "More",
                t!("More actions").into(),
                menu_open,
                cx,
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if menu_open {
                    this.close_menus(cx);
                } else {
                    this.open_pane_menu(id.clone(), e.position(), e.is_keyboard(), cx)
                }
            }))
            .into_any_element(),
        );
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(z(2.))
            .when(!shown && !zoomed, |d| {
                d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
            })
            .children(tools)
            .into_any_element()
    }

    /// A 28px icon button of the row, filled while `on`.
    pub(super) fn bar_btn(
        &self,
        id: String,
        icon: &str,
        tip: String,
        on: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let (p, r) = (pal(cx), radius(R2));
        div()
            .id(SharedString::from(id))
            .a11y_toggle(tip.clone(), on)
            .tab_ring(p.acct)
            .occlude()
            .flex_none()
            .size(z(TAB_H))
            .flex()
            .items_center()
            .justify_center()
            .rounded(r)
            .cursor_pointer()
            .active(move |s| s.bg(p.tx.opacity(PRESS)))
            .child(crate::motion::glow(
                on.then(|| p.tx.opacity(FILL2)),
                p.tx.opacity(FILL2),
                r,
            ))
            // Not over the menu it has just opened.
            .when(!self.menus_open(), |d| {
                d.tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            })
            .child(crate::icons::named_or_blank(
                icon,
                z(16.),
                if on { p.tx } else { p.mu },
            ))
    }

    /// The end of the window's top right row: what is left out, the project's actions, the
    /// layout, and (unless the tool panel is open, which then has them) the panel's button and
    /// the window's.
    fn corner(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hidden = self.not_shown(tab_ids(self.layout_now().as_ref()).len());
        let mut out: Vec<AnyElement> = self.hidden_chip(hidden, cx).into_iter().collect();
        out.extend(self.actions_button(true, window, cx));
        if !self.status_line_on() {
            out.push(self.usage_pill(false, cx).into_any_element());
        }
        out.push(self.layout_menu_button(window, cx));
        if self.panel_place(window).is_none() {
            out.extend(self.window_end(window, cx));
        }
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(z(2.))
            .children(out)
            .into_any_element()
    }

    /// The tool panel's button and the window's own, at the top right of the window.
    pub(super) fn window_end(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let open = self.panel_place(window).is_some();
        let tip = t!(
            "{open} files and changes ({diff})",
            open = if open { t!("Hide") } else { t!("Show") },
            diff = self.hint(ShortcutId::Diff)
        );
        let panel = self
            .bar_btn("tool-panel".into(), "SideChat", tip, open, cx)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_changes(window, cx)))
            .into_any_element();
        let mut out = vec![panel];
        out.extend(self.window_controls(window, cx));
        out
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::{fitting, side, walk};
    use wraithgrid_core::config::LayoutNode;
    use wraithgrid_core::layout::{group, split};
    use wraithgrid_core::types::SplitDir::{Col, Row};

    fn pane(id: &str) -> LayoutNode {
        group(id.into(), vec![])
    }

    #[test]
    fn one_row_is_at_the_window_corner() {
        let grid = split(
            Col,
            vec![
                split(Row, vec![pane("a"), pane("b")], &[]),
                split(Row, vec![pane("c"), pane("d")], &[]),
            ],
            &[],
        );
        let mut out = vec![];
        walk(&grid, "t".into(), (true, true, true), &mut out);
        let of = |f: fn(&super::Place) -> bool| -> Vec<&str> {
            (out.iter().filter(|(_, p)| f(p)))
                .map(|(k, _)| k.as_str())
                .collect()
        };
        assert_eq!(of(|p| p.top), ["a", "b"]);
        assert_eq!(of(|p| p.corner), ["b"]);
        assert_eq!(of(|p| p.start), ["a"]);
        // Every row keeps its own name.
        assert_eq!(out[3].1.row, "t-1-1");
    }

    #[test]
    fn tabs_that_do_not_fit_wait_behind_more() {
        let tabs: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(fitting(&tabs, "a", 1000.), tabs);
        assert_eq!(fitting(&tabs, "a", 400.), ["a", "b"]);
        // The one on screen always has its tab, however narrow the row is.
        assert_eq!(fitting(&tabs, "d", 400.), ["a", "d"]);
        assert_eq!(fitting(&tabs, "c", 40.), ["c"]);
        assert_eq!(fitting(&tabs[..1], "a", 40.), ["a"]);
        assert!(fitting(&[], "slot:x", 40.).is_empty());
    }

    #[test]
    fn a_tab_splits_at_the_sides_and_joins_in_the_middle() {
        assert_eq!(side(0.1, 0.5), Some((Row, true)));
        assert_eq!(side(0.9, 0.5), Some((Row, false)));
        assert_eq!(side(0.5, 0.1), Some((Col, true)));
        assert_eq!(side(0.5, 0.9), Some((Col, false)));
        assert_eq!(side(0.5, 0.5), None);
        // In a corner the nearer side wins.
        assert_eq!(side(0.05, 0.2), Some((Row, true)));
    }
}
