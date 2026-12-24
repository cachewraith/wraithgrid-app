//! A window's elements, from the app itself over AT-SPI (the desktop's accessibility bus). An
//! app is found by the process behind its bus connection, never by the name it gives.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use zbus::blocking::{connection, Connection};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue};

use super::Place;
use crate::guard::Guard;
use crate::place::{Map, Rect, Shadow};
use crate::view::{is_masked, names_a_secret, Node, Tree, ROLE_PASSWORD};
use crate::{Ask, Window};

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE: &str = "org.a11y.atspi.EditableText";
const ACTION: &str = "org.a11y.atspi.Action";

/// How long an app gets for one answer.
const ANSWER: Duration = Duration::from_secs(2);
/// And for all of a window.
const WINDOW: Duration = Duration::from_secs(15);
const NODES: usize = 1_500;
const DEPTH: usize = 60;
/// Children of a table or list read before the rest is left out.
const CELLS: i32 = 200;
const VALUE_MAX: i32 = 2_000;

const NO_ELEMENTS: &str = "This app doesn't describe its elements (no AT-SPI), so its password \
    fields can't be told apart: Wraithgrid can't use it.";

const BUSY: &str = "The app doesn't answer: it is busy or hangs.";

/// A bus name and a path on it.
type Ref = (String, OwnedObjectPath);

pub struct Atspi {
    bus: Connection,
}

/// The states AT-SPI numbers (atspi-constants.h).
struct States(u64);
impl States {
    fn has(&self, n: u32) -> bool {
        self.0 & (1 << n) != 0
    }
}
const CHECKED: u32 = 4;
const COLLAPSED: u32 = 5;
const EDITABLE_STATE: u32 = 7;
const ENABLED: u32 = 8;
const EXPANDABLE: u32 = 9;
const EXPANDED: u32 = 10;
const FOCUSABLE: u32 = 11;
const FOCUSED: u32 = 12;
const PRESSED: u32 = 20;
const SELECTED: u32 = 23;
const SENSITIVE: u32 = 24;
const SHOWING: u32 = 25;
const MANAGES: u32 = 31;

fn off<E: std::fmt::Display>(e: E) -> String {
    let e = e.to_string();
    if e.contains("NoReply") || e.to_lowercase().contains("timed out") {
        return BUSY.into();
    }
    format!(
        "The app did not say ({}).",
        e.chars().take(120).collect::<String>()
    )
}

/// Actions that are a click, as the toolkits name them. A text field's "activate" is Enter, and
/// GTK 4 lists menu commands ("clipboard.cut") too: neither is one.
fn is_click(name: &str) -> bool {
    let n = name.to_lowercase();
    matches!(
        n.as_str(),
        "click"
            | "press"
            | "push"
            | "toggle"
            | "activate"
            | "jump"
            | "select"
            | "open"
            | "check"
            | "uncheck"
            | "expand or contract"
            | "clickancestor"
            | "dodefault"
            | "showmenu"
    )
}

impl Atspi {
    pub fn open(place: &Place) -> Result<Atspi, String> {
        const NO: &str = "The desktop's accessibility service (AT-SPI) is not there: ";
        let fail = |e: zbus::Error| format!("{NO}{e}");
        let session = match &place.session_bus {
            Some(a) => connection::Builder::address(a.as_str()),
            None => connection::Builder::session(),
        };
        let session = session
            .and_then(|b| b.method_timeout(Duration::from_secs(5)).build())
            .map_err(fail)?;
        let address: String = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .and_then(|m| m.body().deserialize())
            .map_err(fail)?;
        let bus = connection::Builder::address(address.as_str())
            .and_then(|b| b.method_timeout(ANSWER).build())
            .map_err(fail)?;
        Ok(Atspi { bus })
    }

    fn call<B, R>(&self, r: &Ref, iface: &str, method: &str, body: &B) -> Result<R, String>
    where
        B: serde::Serialize + DynamicType,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        self.bus
            .call_method(Some(r.0.as_str()), &r.1, Some(iface), method, body)
            .map_err(off)?
            .body()
            .deserialize()
            .map_err(off)
    }

    fn prop(&self, r: &Ref, iface: &str, name: &str) -> Result<OwnedValue, String> {
        self.call(r, "org.freedesktop.DBus.Properties", "Get", &(iface, name))
    }

    fn text_prop(&self, r: &Ref, name: &str) -> String {
        self.prop(r, ACCESSIBLE, name)
            .ok()
            .and_then(|v| String::try_from(v).ok())
            .unwrap_or_default()
    }

    fn number(&self, r: &Ref, iface: &str, name: &str) -> i32 {
        self.prop(r, iface, name)
            .ok()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(0)
    }

    fn pid(&self, bus_name: &str) -> Option<u32> {
        self.bus
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &bus_name,
            )
            .ok()?
            .body()
            .deserialize()
            .ok()
    }

    fn children(&self, r: &Ref) -> Result<Vec<Ref>, String> {
        self.call(r, ACCESSIBLE, "GetChildren", &())
    }

    fn states(&self, r: &Ref) -> Result<States, String> {
        let v: Vec<u32> = self.call(r, ACCESSIBLE, "GetState", &())?;
        let part = |i: usize| v.get(i).copied().unwrap_or(0) as u64;
        Ok(States(part(0) | part(1) << 32))
    }

    /// `inside`: from the window's corner rather than the screen's.
    fn extents(&self, r: &Ref, inside: bool) -> Option<Rect> {
        let kind: u32 = inside.into();
        let (x, y, w, h): (i32, i32, i32, i32) = self
            .call::<_, ((i32, i32, i32, i32),)>(r, COMPONENT, "GetExtents", &kind)
            .map(|t| t.0)
            .ok()?;
        (x > i32::MIN / 2 && y > i32::MIN / 2 && w > 0 && h > 0).then_some(Rect::new(x, y, w, h))
    }

    /// The process's own app on the bus.
    fn app(&self, pid: u32) -> Result<Ref, String> {
        let root: Ref = (
            "org.a11y.atspi.Registry".into(),
            OwnedObjectPath::try_from(ROOT).map_err(off)?,
        );
        self.children(&root)?
            .into_iter()
            .find(|a| self.pid(&a.0) == Some(pid))
            .ok_or_else(|| NO_ELEMENTS.into())
    }

    /// GTK 4 knows places only from its window's corner.
    fn counts_inside(&self, app: &Ref) -> bool {
        let get = |n: &str| {
            self.prop(app, "org.a11y.atspi.Application", n)
                .ok()
                .and_then(|v| String::try_from(v).ok())
                .unwrap_or_default()
        };
        let version = get("Version");
        let version = if version.is_empty() {
            get("ToolkitVersion")
        } else {
            version
        };
        get("ToolkitName").eq_ignore_ascii_case("gtk") && version.starts_with('4')
    }

    /// The app's window that is `w`: by its title, then by where it is.
    fn top(&self, app: &Ref, w: &Window, shadow: Shadow) -> Result<(Ref, Option<Map>), String> {
        let inside = self.counts_inside(app);
        let mut fits: Vec<(Ref, Option<Map>, bool)> = vec![];
        for t in self.children(app)? {
            if t.0 != app.0 || !self.states(&t).is_ok_and(|s| s.has(SHOWING)) {
                continue;
            }
            let map = self
                .extents(&t, inside)
                .and_then(|r| Map::fit(r, w.at, shadow, inside));
            let titled = self.text_prop(&t, "Name") == w.title;
            if titled || map.is_some() {
                fits.push((t, map, titled));
            }
        }
        let best = |f: &(Ref, Option<Map>, bool)| (f.2, f.1.is_some());
        let top = fits.iter().map(best).max();
        fits.retain(|f| Some(best(f)) == top);
        match fits.len() {
            1 => {
                let (r, map, _) = fits.remove(0);
                Ok((r, map))
            }
            0 => Err("The app doesn't describe this window's elements.".into()),
            // Which one the picture would show can't be told.
            _ => Err(
                "The app has two windows that look the same from outside: close or move one."
                    .into(),
            ),
        }
    }

    pub fn tree(&self, w: &Window, shadow: Shadow, guard: &Guard) -> Result<Tree, String> {
        let app = self.app(w.pid)?;
        let (top, map) = self.top(&app, w, shadow)?;
        let mut walk = Walk {
            a: self,
            guard,
            map,
            inside: self.counts_inside(&app),
            until: Instant::now() + WINDOW,
            tree: Tree {
                placed: map.is_some(),
                ..Tree::default()
            },
        };
        walk.element(&top, 0, 0)?;
        Ok(walk.tree)
    }

    /// The element behind a [`Node::id`], when it is that process's.
    fn find(&self, id: &str, pid: u32) -> Result<Ref, String> {
        let (bus, path) = id.split_once('/').ok_or("No such element.")?;
        let r: Ref = (
            bus.into(),
            OwnedObjectPath::try_from(format!("/{path}")).map_err(off)?,
        );
        if self.pid(&r.0) != Some(pid) {
            return Err("The app closed. See apps for the open ones.".into());
        }
        Ok(r)
    }

    pub fn ask(&self, w: &Window, id: &str, ask: &Ask, guard: &Guard) -> Result<bool, String> {
        let r = self.find(id, w.pid)?;
        // Which action is a click is looked up first: nothing may come between the check and
        // the asking.
        let click = match ask {
            Ask::Act => match self.click_of(&r) {
                Some(ix) => ix,
                None => return Ok(false),
            },
            _ => 0,
        };
        guard.admit(w.pid, &w.class)?;
        match ask {
            Ask::Act => self.call(&r, ACTION, "DoAction", &click),
            Ask::Focus => Ok(self.call(&r, COMPONENT, "GrabFocus", &()).unwrap_or(false)),
            Ask::Replace(t) => Ok(self
                .call(&r, EDITABLE, "SetTextContents", &t.as_str())
                .unwrap_or(false)),
            Ask::Insert(t) => {
                let end = self.number(&r, TEXT, "CharacterCount");
                // The length in bytes: what GTK and Qt read it as.
                let args = (end, t.as_str(), t.len() as i32);
                Ok(self
                    .call(&r, EDITABLE, "InsertText", &args)
                    .unwrap_or(false))
            }
        }
    }

    fn click_of(&self, r: &Ref) -> Option<i32> {
        let n = self.number(r, ACTION, "NActions").min(20);
        (0..n).find(|i| {
            self.call::<_, String>(r, ACTION, "GetName", i)
                .is_ok_and(|n| is_click(&n))
        })
    }
}

struct Walk<'a> {
    a: &'a Atspi,
    guard: &'a Guard<'a>,
    map: Option<Map>,
    inside: bool,
    until: Instant,
    tree: Tree,
}

/// Roles that hold others and say nothing themselves.
fn is_plain(role: &str) -> bool {
    matches!(
        role,
        "filler"
            | "panel"
            | "section"
            | "viewport"
            | "scroll pane"
            | "layered pane"
            | "root pane"
            | "split pane"
            | "unknown"
            | "redundant object"
            | "grouping"
            | "scroll bar"
            | "separator"
    )
}

impl Walk<'_> {
    fn element(&mut self, r: &Ref, depth: usize, deep: usize) -> Result<(), String> {
        self.guard.go()?;
        if self.tree.nodes.len() >= NODES || deep > DEPTH || Instant::now() > self.until {
            self.tree.cut = true;
            return Ok(());
        }
        let a = self.a;
        let states = a.states(r)?;
        if deep > 0 && !states.has(SHOWING) {
            return Ok(());
        }
        let role: u32 = a.call(r, ACCESSIBLE, "GetRole", &())?;
        let role_name: String = a
            .call(r, ACCESSIBLE, "GetRoleName", &())
            .unwrap_or_default();
        let ifaces: Vec<String> = a.call(r, ACCESSIBLE, "GetInterfaces", &())?;
        let has = |i: &str| ifaces.iter().any(|x| x == i);
        let id = format!("{}{}", r.0, r.1.as_str());
        let named = a.prop(r, ACCESSIBLE, "Name");
        // It may have said that it takes a password.
        let unsure = named.is_err();
        let mut name = named
            .ok()
            .and_then(|v| String::try_from(v).ok())
            .unwrap_or_default();
        let editable = has(EDITABLE) && (states.has(EDITABLE_STATE) || role == ROLE_PASSWORD);
        if editable && name.is_empty() {
            name = self.label(r);
        }
        let mut hint = String::new();
        if editable {
            let attributes: HashMap<String, String> = a
                .call(r, ACCESSIBLE, "GetAttributes", &())
                .unwrap_or_default();
            hint = attributes
                .get("placeholder-text")
                .cloned()
                .unwrap_or_else(|| a.text_prop(r, "Description"));
        }
        // Known before its text is asked for: a password is not even read.
        let mut password = role == ROLE_PASSWORD
            || role_name == "password text"
            || editable && (unsure || names_a_secret(&name) || names_a_secret(&hint));
        let hides = role == ROLE_PASSWORD || role_name == "password text";
        let shown = password && !hides && a.number(r, TEXT, "CharacterCount") > 0;
        let mut text = None;
        if !password && has(TEXT) {
            let n = a.number(r, TEXT, "CharacterCount").min(VALUE_MAX);
            text = (n > 0)
                .then(|| a.call::<_, String>(r, TEXT, "GetText", &(0, n)).ok())
                .flatten()
                // Embedded objects.
                .map(|t| t.replace('\u{fffc}', ""))
                .filter(|t| !t.trim().is_empty());
            if editable && text.as_deref().is_some_and(is_masked) {
                (password, text) = (true, None);
            }
        }
        if name.is_empty() && !hint.is_empty() {
            name = hint;
        }
        let clicks = has(ACTION) && a.click_of(r).is_some();
        let usable = clicks && !matches!(role_name.as_str(), "label" | "frame")
            || editable
            || states.has(FOCUSABLE)
            || matches!(role_name.as_str(), "drawing area" | "canvas");
        let mut said = vec![];
        for (n, word) in [
            (FOCUSED, "focused"),
            (CHECKED, "checked"),
            (PRESSED, "pressed"),
            (SELECTED, "selected"),
            (EXPANDED, "expanded"),
        ] {
            if states.has(n) {
                said.push(word);
            }
        }
        if states.has(COLLAPSED) || states.has(EXPANDABLE) && !states.has(EXPANDED) {
            said.push("collapsed");
        }
        if usable && !(states.has(SENSITIVE) || states.has(ENABLED)) {
            said.push("disabled");
        }
        let at = match (&self.map, has(COMPONENT)) {
            (Some(m), true) => a.extents(r, self.inside).map(|e| m.put(e)),
            _ => None,
        };
        let quiet = is_plain(&role_name) && name.is_empty() && text.is_none() && !clicks;
        // Shown on nothing: GTK 3's fields inside a closed revealer and the like.
        if !quiet || password {
            self.tree.nodes.push(Node {
                id,
                depth,
                role: role_name.clone(),
                name,
                text,
                states: said,
                password,
                shown,
                editable,
                usable: usable || password,
                at,
            });
        }
        let depth = if quiet { depth } else { depth + 1 };
        let cells = states.has(MANAGES)
            || matches!(
                role_name.as_str(),
                "table" | "tree table" | "tree" | "list" | "list box"
            );
        let many = a.number(r, ACCESSIBLE, "ChildCount");
        let children = if cells && many > CELLS {
            // The rest of a table holds no field, only what isn't read; other lists may.
            self.tree.cut |= !(states.has(MANAGES) || role_name.starts_with("t"));
            (0..CELLS)
                .map_while(|i| a.call::<_, Ref>(r, ACCESSIBLE, "GetChildAtIndex", &i).ok())
                .collect()
        } else if many == 0 {
            vec![]
        } else {
            a.children(r)?
        };
        for c in children {
            if c.0 == r.0 {
                if let Err(e) = self.element(&c, depth, deep + 1) {
                    self.guard.go()?;
                    if e == BUSY {
                        return Err(e);
                    }
                    // It went away meanwhile, or says nothing of itself.
                    self.tree.cut = true;
                }
            } else if !c.1.as_str().ends_with("/null") {
                // Another program's part of this window: not looked into, so not in a picture.
                self.tree.cut = true;
            }
        }
        Ok(())
    }

    /// The label that stands by a field.
    fn label(&self, r: &Ref) -> String {
        const LABELLED_BY: u32 = 2;
        let relations: Vec<(u32, Vec<Ref>)> = self
            .a
            .call(r, ACCESSIBLE, "GetRelationSet", &())
            .unwrap_or_default();
        relations
            .into_iter()
            .find(|(k, _)| *k == LABELLED_BY)
            .and_then(|(_, by)| by.into_iter().find(|b| b.0 == r.0))
            .map(|b| self.a.text_prop(&b, "Name"))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_in_a_field_is_no_click_and_neither_is_a_menu_command() {
        for n in ["click", "press", "toggle", "Activate"] {
            assert!(is_click(n), "{n}");
        }
        for n in [
            "window.close",
            "clipboard.cut",
            "peek",
            "default.activate",
            "",
        ] {
            assert!(!is_click(n), "{n}");
        }
    }
}
