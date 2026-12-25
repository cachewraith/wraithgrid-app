//! Several windows on one config (#280, ADR 0011): which window shows what, saved and restored.
//!
//! The main window keeps the fields it always had (`activeWorkspace`, each project's `layout`,
//! `sidebarCollapsed`), so an older Wraithgrid opens the file and shows them. The others are
//! records in `windows`, a key older versions keep and ignore.
//!
//! A pane is in one window's layouts at most. A window works on the config as *it* sees it:
//! [`seen_from`] puts its own layouts and open project where the main window's are, and
//! [`change_from`] takes a change made there back into the records. Code that reads `w.layout`
//! needs to know nothing about windows.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use crate::config::{is_id, parse_layout, Config, LayoutNode, Workspace};
use crate::layout::{
    auto_grid, groups, place_group, place_new_pane, prune, swap_ids, tab_ids, Leaf,
};
use crate::types::SplitDir;

/// The record of the window an older Wraithgrid knows: only its place is in it.
pub const MAIN: &str = "main";
/// The slot a window draws for a project whose chats are all in other windows. Never saved.
pub const AWAY: &str = "away";
const WINDOWS_MAX: usize = 16;

/// A window as it was: where, and what it shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindow {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The open project; '' for the main window.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub active_workspace: String,
    /// What it shows of each project, by the project's id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, LayoutNode>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sidebar_collapsed: bool,
}

/// Where a window is, in logical pixels; on macOS counted from its display's corner. Maximized
/// or full screen, this is the size it goes back to.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fullscreen: bool,
    /// The display's id, where the system has one that lasts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

/// The `windows` key. A bad record is left out, never the reason to refuse the file.
pub(crate) fn parse_windows(v: Option<&Value>) -> Vec<SavedWindow> {
    let list = v.and_then(Value::as_array).map(Vec::as_slice);
    let records = list.unwrap_or_default().iter().filter_map(|v| {
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let layouts = v.get("layouts").and_then(Value::as_object);
        Some(SavedWindow {
            id: text("id").filter(|s| is_id(s))?.into(),
            place: v.get("place").and_then(parse_place),
            active_workspace: text("activeWorkspace").unwrap_or_default().into(),
            layouts: (layouts.into_iter().flatten())
                .filter_map(|(ws, l)| Some((ws.clone(), parse_layout(l, "layout").ok()?)))
                .collect(),
            sidebar_collapsed: flag("sidebarCollapsed"),
        })
    });
    records.take(WINDOWS_MAX).collect()
}

fn parse_place(v: &Value) -> Option<Place> {
    let n = |k: &str| {
        let n = v.get(k)?.as_f64()?;
        (n.abs() <= 100_000.).then_some(n as i32)
    };
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    Some(Place {
        x: n("x")?,
        y: n("y")?,
        width: n("width").filter(|w| *w > 0)?,
        height: n("height").filter(|h| *h > 0)?,
        maximized: flag("maximized"),
        fullscreen: flag("fullscreen"),
        display: (v.get("display").and_then(Value::as_str))
            .filter(|s| s.len() <= 64)
            .map(String::from),
    })
}

/// More than the main window is open.
pub fn several(c: &Config) -> bool {
    c.windows.iter().any(|w| w.id != MAIN)
}

/// The record of `id`, made when it has none (the main window's first).
pub fn record<'a>(c: &'a mut Config, id: &str) -> &'a mut SavedWindow {
    let at = c.windows.iter().position(|w| w.id == id);
    let at = at.unwrap_or_else(|| {
        let new = SavedWindow {
            id: id.into(),
            ..Default::default()
        };
        let at = if id == MAIN { 0 } else { c.windows.len() };
        c.windows.insert(at, new);
        at
    });
    &mut c.windows[at]
}

fn holds(layout: &LayoutNode, pane: &str) -> bool {
    tab_ids(Some(layout)).iter().any(|p| p == pane)
}

/// The *other* window that has this pane, in the config as one window sees it.
pub fn elsewhere<'a>(c: &'a Config, pane: &str) -> Option<&'a str> {
    (c.windows.iter())
        .find(|w| w.layouts.values().any(|l| holds(l, pane)))
        .map(|w| w.id.as_str())
}

/// The panes other windows have, in the config as one window sees it.
pub fn elsewhere_all(c: &Config) -> HashSet<String> {
    (c.windows.iter())
        .flat_map(|w| w.layouts.values())
        .flat_map(|l| tab_ids(Some(l)))
        .collect()
}

/// The window that has this pane, in the config as saved. None: it is in no layout.
pub fn window_of(c: &Config, pane: &str) -> Option<String> {
    if let Some(id) = elsewhere(c, pane) {
        return Some(id.into());
    }
    let w = (c.workspaces.iter()).find(|w| w.panes.iter().any(|p| p.id == pane))?;
    let shown = w.layout.as_ref().is_none_or(|l| holds(l, pane));
    shown.then(|| MAIN.into())
}

/// The windows that show panes of project `ws`, in the config as saved.
pub fn holders(c: &Config, ws: &str) -> Vec<String> {
    let has = |l: Option<&LayoutNode>| !tab_ids(l).is_empty();
    let main = (c.workspaces.iter()).any(|w| w.id == ws && has(w.layout.as_ref()));
    (c.windows.iter())
        .filter(|w| match w.id.as_str() {
            MAIN => main,
            _ => has(w.layouts.get(ws)),
        })
        .map(|w| w.id.clone())
        .collect()
}

/// Changes places: what `id` shows goes where the main window's is, and the main window's
/// into its record. A second call undoes the first.
fn swap(c: &mut Config, id: &str) {
    record(c, MAIN);
    let at = c.windows.iter().position(|w| w.id == id && id != MAIN);
    let Some(at) = at else { return };
    let mut mine = c.windows.remove(at);
    let main = &mut c.windows[0];
    let (goes_in, comes_out) = match main.active_workspace.is_empty() {
        true => (&mut mine, main),
        false => (main, &mut mine),
    };
    for w in &mut c.workspaces {
        if let Some(l) = std::mem::replace(&mut w.layout, goes_in.layouts.remove(&w.id)) {
            comes_out.layouts.insert(w.id.clone(), l);
        }
    }
    goes_in.layouts.clear();
    let active = std::mem::take(&mut goes_in.active_workspace);
    comes_out.active_workspace = std::mem::replace(&mut c.active_workspace, active);
    let folded = std::mem::take(&mut goes_in.sidebar_collapsed);
    comes_out.sidebar_collapsed = std::mem::replace(&mut c.settings.sidebar_collapsed, folded);
    c.windows.insert(at, mine);
}

/// The config as window `id` sees it: its layouts and open project in the usual fields, the
/// other windows' in `windows`. With one window it is the config as it is.
pub fn seen_from(c: &mut Config, id: &str) {
    if !several(c) {
        return;
    }
    swap(c, id);
    for w in &mut c.workspaces {
        if w.layout.is_none() && !w.panes.is_empty() {
            w.layout = Some(LayoutNode::Empty {
                slot_id: AWAY.into(),
            });
        }
    }
}

/// Makes a change as window `id` sees the config. A pane another window has stays there,
/// whatever the change did to this window's layout: moving one is [`move_pane`].
pub fn change_from(c: &mut Config, id: &str, change: impl FnOnce(&mut Config)) {
    if !several(c) {
        return change(c);
    }
    seen_from(c, id);
    change(c);
    let theirs = elsewhere_all(c);
    for w in &mut c.workspaces {
        w.layout = prune(w.layout.as_ref(), &|l| match l {
            Leaf::Empty(slot) => slot != AWAY,
            Leaf::Pane(p) => !theirs.contains(p),
        });
    }
    swap(c, id);
    repair(c);
}

/// Panes and projects that are gone leave the windows, a pane is in one window only, and the
/// main window shows what no window has when it would show nothing. A pane that is both in the
/// main window and another (an older Wraithgrid showed it) stays in the main one.
pub fn repair(c: &mut Config) {
    let mut ids = HashSet::new();
    (c.windows).retain(|w| ids.insert(w.id.clone()));
    // The main window's first (`swap`).
    (c.windows).sort_by_key(|w| w.id != MAIN);
    // Its open project may have been deleted in another window.
    if !c.workspaces.iter().any(|w| w.id == c.active_workspace) {
        if let Some(w) = c.workspaces.first() {
            c.active_workspace = w.id.clone();
        }
    }
    if let Some(main) = c.windows.iter_mut().find(|w| w.id == MAIN) {
        *main = SavedWindow {
            id: MAIN.into(),
            place: main.place.take(),
            ..Default::default()
        };
    }
    if !several(c) {
        return;
    }
    let mut taken = HashSet::new();
    for w in &mut c.workspaces {
        if let Some(l) = &w.layout {
            w.layout = keep(l, w, &mut taken);
        }
    }
    for win in c.windows.iter_mut().filter(|w| w.id != MAIN) {
        let mut layouts = std::mem::take(&mut win.layouts);
        for w in &c.workspaces {
            let kept = (layouts.remove(&w.id)).and_then(|l| keep(&l, w, &mut taken));
            if let Some(l) = kept {
                win.layouts.insert(w.id.clone(), l);
            }
        }
        if !c.workspaces.iter().any(|w| w.id == win.active_workspace) {
            let first = win.layouts.keys().next();
            win.active_workspace = first.unwrap_or(&c.workspaces[0].id).clone();
        }
    }
    for w in c.workspaces.iter_mut().filter(|w| w.layout.is_none()) {
        let rest: Vec<String> = (w.panes.iter())
            .map(|p| p.id.clone())
            .filter(|p| !taken.contains(p))
            .collect();
        w.layout = auto_grid(&rest);
    }
}

/// `layout` with the project's own panes that nobody has yet; they are taken now.
fn keep(layout: &LayoutNode, w: &Workspace, taken: &mut HashSet<String>) -> Option<LayoutNode> {
    let kept = prune(Some(layout), &|l| match l {
        Leaf::Empty(slot) => slot != AWAY,
        Leaf::Pane(p) => w.panes.iter().any(|x| &x.id == p) && !taken.contains(p),
    });
    taken.extend(tab_ids(kept.as_ref()));
    kept
}

/// Every place `ws` is laid out: the main window's, then the others'.
fn layouts_of<'a>(c: &'a mut Config, ws: &'a str) -> impl Iterator<Item = &'a mut LayoutNode> {
    let main = c.workspaces.iter_mut().filter(move |w| w.id == ws);
    main.filter_map(|w| w.layout.as_mut())
        .chain((c.windows.iter_mut()).filter_map(move |w| w.layouts.get_mut(ws)))
}

/// What `id` shows of project `ws`, in the config as saved.
fn set_layout(c: &mut Config, id: &str, ws: &str, layout: Option<LayoutNode>) {
    if id == MAIN {
        if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
            w.layout = layout;
        }
        return;
    }
    let layouts = &mut record(c, id).layouts;
    match layout {
        Some(l) => layouts.insert(ws.into(), l),
        None => layouts.remove(ws),
    };
}

fn layout_in(c: &Config, id: &str, ws: &str) -> Option<LayoutNode> {
    if id == MAIN {
        return (c.workspaces.iter().find(|w| w.id == ws)).and_then(|w| w.layout.clone());
    }
    let win = c.windows.iter().find(|w| w.id == id)?;
    win.layouts.get(ws).cloned()
}

fn open_project(c: &mut Config, id: &str, ws: &str) {
    if id == MAIN {
        c.active_workspace = ws.into();
    } else {
        record(c, id).active_workspace = ws.into();
    }
}

/// A new window, still empty. The main window's grids are written out first: "all of the
/// project's panes" would take the new window's too.
pub fn open(c: &mut Config, id: &str, place: Option<Place>) {
    record(c, MAIN);
    *record(c, id) = SavedWindow {
        id: id.into(),
        place,
        active_workspace: c.active_workspace.clone(),
        ..Default::default()
    };
    repair(c);
}

/// Puts a pane in window `to`, and takes it out of the one that has it. Its process goes on.
/// `to` opens the pane's project.
pub fn move_pane(c: &mut Config, pane: &str, to: &str) {
    let of = (c.workspaces.iter()).find(|w| w.panes.iter().any(|p| p.id == pane));
    let Some(ws) = of.map(|w| w.id.clone()) else {
        return;
    };
    let ids: Vec<String> = c.windows.iter().map(|w| w.id.clone()).collect();
    for id in ids.iter().map(String::as_str).chain([MAIN]) {
        let left = layout_in(c, id, &ws);
        let left = prune(left.as_ref(), &|l| l != &Leaf::Pane(pane.into()));
        set_layout(c, id, &ws, left);
    }
    let there = layout_in(c, to, &ws);
    let there = place_new_pane(there.as_ref(), pane, None, None, SplitDir::Row);
    set_layout(c, to, &ws, Some(there));
    open_project(c, to, &ws);
    repair(c);
}

/// Shows the whole project in window `to`: laid out as the one window that has it, or as `from`
/// when several do (their chats stay with them); an even grid when no window shows any.
pub fn move_project(c: &mut Config, ws: &str, from: Option<&str>, to: &str) {
    let ids: Vec<String> = [MAIN.to_string()]
        .into_iter()
        .chain((c.windows.iter().map(|w| w.id.clone())).filter(|id| id != MAIN))
        .filter(|id| id != to && !tab_ids(layout_in(c, id, ws).as_ref()).is_empty())
        .collect();
    let source = from.filter(|f| ids.iter().any(|id| id == f));
    let taken: Vec<String> = match (source, &ids[..]) {
        (Some(from), _) => vec![from.into()],
        (None, all) => all.to_vec(),
    };
    let mut there = layout_in(c, to, ws).filter(|l| !tab_ids(Some(l)).is_empty());
    for id in taken {
        let l = layout_in(c, &id, ws);
        set_layout(c, &id, ws, None);
        there = match there {
            None => l,
            Some(t) => Some((groups(l.as_ref()).into_iter()).fold(t, |t, g| {
                place_group(Some(&t), g, None, None, SplitDir::Row)
            })),
        };
    }
    set_layout(c, to, ws, there);
    open_project(c, to, ws);
    repair(c);
}

/// Window `id` closes, others stay. A project the main window shows nothing of comes back to it
/// as it was laid out; else its chats leave the screen and stay in the sidebar. The main
/// window's part goes to `heir`, which is the main one from now on.
pub fn close(c: &mut Config, id: &str, heir: &str) {
    let at = |c: &Config, id: &str| c.windows.iter().position(|w| w.id == id && id != MAIN);
    let gone = if id == MAIN {
        swap(c, heir);
        let Some(at) = at(c, heir) else { return };
        // The heir's part is where the main window's was; its record has only its place.
        let heir = SavedWindow {
            id: MAIN.into(),
            place: c.windows.remove(at).place,
            ..Default::default()
        };
        std::mem::replace(record(c, MAIN), heir)
    } else {
        let Some(at) = at(c, id) else { return };
        c.windows.remove(at)
    };
    give_back(c, gone);
    repair(c);
}

fn give_back(c: &mut Config, gone: SavedWindow) {
    for (ws, l) in gone.layouts {
        if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
            if tab_ids(w.layout.as_ref()).is_empty() {
                w.layout = Some(l);
            }
        }
    }
}

/// `new` stands where `old` stood, in whichever window that is (Continue as another CLI).
pub fn replace_pane(c: &mut Config, ws: &str, old: &str, new: &str) {
    for l in layouts_of(c, ws) {
        *l = swap_ids(l, old, new);
    }
}

/// A display's usable part, and its id where that lasts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    pub id: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Where a saved window opens on the displays there are now (the first is the main one), and on
/// which. Its display is gone: in the middle of the main one, no larger than that. `local`: the
/// place is counted from its display's corner (macOS).
pub fn fit(place: &Place, displays: &[Display], local: bool) -> (Place, Option<usize>) {
    if displays.is_empty() {
        return (place.clone(), None);
    }
    let by_id = (displays.iter())
        .position(|d| d.id.is_some() && d.id == place.display)
        .filter(|_| local);
    // The one with most of it; a strip that can hardly be grabbed counts as gone.
    let seen = |d: &Display| {
        let side = |a: i32, len: i32, b: i32, room: i32| (a + len).min(b + room) - a.max(b);
        let (w, h) = (
            side(place.x, place.width, d.x, d.width),
            side(place.y, place.height, d.y, d.height),
        );
        (w >= 80 && h >= 80).then_some(w as i64 * h as i64)
    };
    let most = || {
        (displays.iter().enumerate())
            .filter_map(|(i, d)| Some((seen(d)?, i)))
            .max_by_key(|(area, i)| (*area, std::cmp::Reverse(*i)))
            .map(|(_, i)| i)
    };
    let found = if local { by_id } else { most() };
    let at = found.unwrap_or(0);
    let d = &displays[at];
    let (left, top) = if local { (0, 0) } else { (d.x, d.y) };
    let (width, height) = (place.width.min(d.width), place.height.min(d.height));
    let (x, y) = match found {
        // Kept, but its top edge stays in reach.
        Some(_) => (place.x, place.y.clamp(top, top + (d.height - 80).max(0))),
        None => (left + (d.width - width) / 2, top + (d.height - height) / 2),
    };
    let fitted = Place {
        x,
        y,
        width,
        height,
        ..place.clone()
    };
    (fitted, Some(at))
}

/// Not worth a save: X11 opens a window two pixels off, and may say so only later.
pub fn same_place(a: &Place, b: &Place) -> bool {
    let at_a = Place {
        x: a.x,
        y: a.y,
        ..b.clone()
    };
    *a == at_a && (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2
}

/// How far a window came up from where it was asked to be: a window manager adds its frame.
/// Saved places leave it out, or a window would walk with every start.
pub fn shift(asked: &Place, got: &Place) -> (i32, i32) {
    let (x, y) = (got.x - asked.x, got.y - asked.y);
    let small = |n: i32| n.abs() <= 64;
    let there = !got.maximized && !got.fullscreen && small(x) && small(y);
    if there {
        (x, y)
    } else {
        (0, 0)
    }
}

/// A new window whole on the display it was put on (of `displays`, else the main one).
pub fn whole(place: &Place, displays: &[Display], local: bool) -> Place {
    let (mut p, on) = fit(place, displays, local);
    if let Some(d) = on.map(|i| &displays[i]) {
        let (left, top) = if local { (0, 0) } else { (d.x, d.y) };
        p.x = p.x.clamp(left, left + d.width - p.width);
        p.y = p.y.clamp(top, top + d.height - p.height);
    }
    p
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
