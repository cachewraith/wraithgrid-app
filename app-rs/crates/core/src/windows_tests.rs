use serde_json::json;

use super::*;
use crate::config::parse_config;

/// Two projects: a (a1, a2, a3) shown by the main window as one row, b (b1).
fn config() -> Config {
    let pane = |id: &str| json!({"id": id, "accountId": null, "cwd": "~", "args": [], "shell": true, "title": id, "resume": false});
    let ws = |id: &str, panes: &[&str]| {
        json!({"id": id, "name": id, "icon": "", "color": "", "layout": null,
            "panes": panes.iter().map(|p| pane(p)).collect::<Vec<_>>()})
    };
    let raw = json!({"version": 1, "claudePath": "", "accounts": [], "activeWorkspace": "a",
        "workspaces": [ws("a", &["a1", "a2", "a3"]), ws("b", &["b1"])]});
    parse_config(&raw, false).unwrap()
}

fn shown(c: &Config, id: &str, ws: &str) -> Vec<String> {
    pane_ids(layout_in(c, id, ws).as_ref())
}

fn seen(c: &Config, id: &str) -> Config {
    let mut c = c.clone();
    seen_from(&mut c, id);
    c
}

fn layout(c: &Config, ws: &str) -> Option<LayoutNode> {
    let w = c.workspaces.iter().find(|w| w.id == ws).unwrap();
    w.layout.clone()
}

/// What the file says after a save, read again.
fn reread(c: &Config) -> Config {
    parse_config(&serde_json::from_str(&c.to_json()).unwrap(), true).unwrap()
}

#[test]
fn one_window_leaves_the_file_as_it_was() {
    let mut c = config();
    assert!(!c.to_json().contains("windows"));
    let before = c.clone();
    seen_from(&mut c, MAIN);
    assert_eq!(c, before);
    change_from(&mut c, MAIN, |c| c.active_workspace = "b".into());
    assert_eq!(c.active_workspace, "b");
    assert_eq!(layout(&c, "a"), None);
}

#[test]
fn a_moved_pane_is_in_one_window() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    assert_eq!(shown(&c, MAIN, "a"), ["a1", "a3"]);
    assert_eq!(shown(&c, "w2", "a"), ["a2"]);
    assert_eq!(window_of(&c, "a2").as_deref(), Some("w2"));
    assert_eq!(window_of(&c, "a1").as_deref(), Some(MAIN));
    assert_eq!(elsewhere(&seen(&c, MAIN), "a2"), Some("w2"));
    assert_eq!(elsewhere(&seen(&c, "w2"), "a2"), None);
    assert_eq!(elsewhere(&seen(&c, "w2"), "a1"), Some(MAIN));
    // The panes themselves are the project's, untouched: nothing restarts.
    assert_eq!(c.workspaces[0].panes, config().workspaces[0].panes);
    // And back.
    move_pane(&mut c, "a2", MAIN);
    assert_eq!(shown(&c, MAIN, "a"), ["a1", "a3", "a2"]);
    assert!(shown(&c, "w2", "a").is_empty());
}

#[test]
fn a_window_sees_its_own_part_in_the_usual_fields() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "b1", "w2");
    let from2 = seen(&c, "w2");
    assert_eq!(from2.active_workspace, "b");
    assert_eq!(pane_ids(layout(&from2, "b").as_ref()), ["b1"]);
    // Nothing of a here: a slot that says so, not a grid of all its panes.
    let away = LayoutNode::Empty {
        slot_id: AWAY.into(),
    };
    assert_eq!(layout(&from2, "a"), Some(away.clone()));
    let from1 = seen(&c, MAIN);
    assert_eq!(from1.active_workspace, "a");
    assert_eq!(layout(&from1, "b"), Some(away));
    // Looking changes nothing.
    let before = c.clone();
    change_from(&mut c, "w2", |_| {});
    change_from(&mut c, MAIN, |_| {});
    assert_eq!(c, before);
}

#[test]
fn two_windows_change_their_own_part_and_share_the_rest() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a3", "w2");
    change_from(&mut c, "w2", |c| {
        c.settings.sidebar_collapsed = true;
        c.settings.notify_panes = false;
        c.active_workspace = "b".into();
    });
    change_from(&mut c, MAIN, |c| {
        c.settings.theme_dark = "graphite".into();
        c.workspaces[0].name = "renamed".into();
    });
    assert_eq!(c.active_workspace, "a");
    assert!(!c.settings.sidebar_collapsed);
    let from2 = seen(&c, "w2");
    assert_eq!(from2.active_workspace, "b");
    assert!(from2.settings.sidebar_collapsed);
    assert_eq!(from2.settings.theme_dark, "graphite");
    assert_eq!(from2.workspaces[0].name, "renamed");
    assert!(!c.settings.notify_panes);
}

#[test]
fn a_change_here_never_takes_a_pane_from_another_window() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a1", "w2");
    // "Show all panes" in the main window.
    change_from(&mut c, MAIN, |c| {
        c.workspaces[0].layout = auto_grid(&["a1".into(), "a2".into(), "a3".into()]);
    });
    assert_eq!(shown(&c, MAIN, "a"), ["a2", "a3"]);
    assert_eq!(shown(&c, "w2", "a"), ["a1"]);
    // A new pane fills the "all elsewhere" slot.
    change_from(&mut c, "w2", |c| {
        let mut new = c.workspaces[1].panes[0].clone();
        new.id = "b2".into();
        c.workspaces[1].panes.push(new);
        let l = c.workspaces[1].layout.take();
        c.workspaces[1].layout = Some(place_new_pane(l.as_ref(), "b2", None, None, SplitDir::Row));
    });
    assert_eq!(shown(&c, "w2", "b"), ["b2"]);
    assert_eq!(shown(&c, MAIN, "b"), ["b1"]);
}

#[test]
fn a_closed_pane_leaves_the_window_that_had_it() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    change_from(&mut c, MAIN, |c| {
        c.workspaces[0].panes.retain(|p| p.id != "a2")
    });
    assert!(c.windows[1].layouts.is_empty());
    // A project that goes: the window opens one that is there.
    move_pane(&mut c, "b1", "w2");
    change_from(&mut c, MAIN, |c| c.workspaces.retain(|w| w.id != "b"));
    assert_eq!(c.windows[1].active_workspace, "a");
}

#[test]
fn a_project_deleted_in_another_window_leaves_the_main_one() {
    let mut c = config();
    c.active_workspace = "b".into();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    change_from(&mut c, "w2", |c| c.workspaces.retain(|w| w.id != "b"));
    assert_eq!(c.active_workspace, "a");
    assert_eq!(c.windows[1].active_workspace, "a");
}

#[test]
fn an_account_switch_keeps_the_chats_place_in_its_window() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    // Continue as another CLI, run in the main window (a bot, web access): a new pane, the
    // old one goes to History.
    for from in [MAIN, "w2"] {
        let (old, new) = if from == MAIN {
            ("a2", "n1")
        } else {
            ("n1", "n2")
        };
        change_from(&mut c, from, |c| {
            let at = c.workspaces[0].panes.iter().position(|p| p.id == old);
            c.workspaces[0].panes[at.unwrap()].id = new.into();
            replace_pane(c, "a", old, new);
        });
        assert_eq!(shown(&c, "w2", "a"), [new]);
        assert_eq!(shown(&c, MAIN, "a"), ["a1", "a3"]);
    }
}

#[test]
fn a_project_moves_as_it_is_laid_out() {
    let mut c = config();
    let row = auto_grid(&["a3".into(), "a1".into()]);
    c.workspaces[0].layout = row.clone();
    open(&mut c, "w2", None);
    move_project(&mut c, "a", Some(MAIN), "w2");
    assert_eq!(c.windows[1].layouts.get("a"), row.as_ref());
    assert_eq!(c.windows[1].active_workspace, "a");
    // The main window would show nothing: the hidden chat comes in, as when a grid empties.
    assert_eq!(shown(&c, MAIN, "a"), ["a2"]);
    // Brought here: what the others show of it, all of it.
    move_project(&mut c, "a", None, MAIN);
    assert_eq!(shown(&c, MAIN, "a"), ["a2", "a3", "a1"]);
    assert!(c.windows[1].layouts.is_empty());
}

#[test]
fn closing_a_window_gives_back_what_no_other_shows() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    move_pane(&mut c, "b1", "w2");
    close(&mut c, "w2", MAIN);
    assert!(!several(&c));
    // a goes on as the main window has it; a2 is hidden, not closed.
    assert_eq!(shown(&c, MAIN, "a"), ["a1", "a3"]);
    assert_eq!(c.workspaces[0].panes.len(), 3);
    assert_eq!(shown(&c, MAIN, "b"), ["b1"]);
}

#[test]
fn the_main_window_may_close_first() {
    let mut c = config();
    let place = |x| Place {
        x,
        width: 800,
        height: 600,
        ..Default::default()
    };
    record(&mut c, MAIN).place = Some(place(1));
    open(&mut c, "w2", Some(place(2)));
    open(&mut c, "w3", Some(place(3)));
    move_pane(&mut c, "a2", "w2");
    move_pane(&mut c, "a3", "w3");
    close(&mut c, MAIN, "w2");
    let ids: Vec<&str> = c.windows.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, [MAIN, "w3"]);
    assert_eq!(c.windows[0].place, Some(place(2)));
    assert_eq!(c.active_workspace, "a");
    assert_eq!(shown(&c, MAIN, "a"), ["a2"]);
    assert_eq!(shown(&c, "w3", "a"), ["a3"]);
    assert_eq!(shown(&c, MAIN, "b"), ["b1"]);
}

#[test]
fn windows_come_back_from_the_file() {
    let mut c = config();
    let place = Place {
        x: -40,
        y: 20,
        width: 900,
        height: 700,
        maximized: true,
        fullscreen: false,
        display: Some("d-1".into()),
    };
    open(&mut c, "w2", Some(place.clone()));
    move_pane(&mut c, "a2", "w2");
    let back = reread(&c);
    assert_eq!(back, c);
    assert_eq!(back.windows[1].place, Some(place));
}

#[test]
fn bad_records_are_left_out() {
    let mut raw: Value = serde_json::from_str(&config().to_json()).unwrap();
    raw["windows"] = json!([
        {"id": "w2", "place": {"x": 0, "y": 0, "width": 0, "height": 5}, "layouts": {
            "a": {"type": "pane", "paneId": "gone"}, "b": {"type": "nonsense"}, "zz": 4}},
        {"id": "../x"}, 7, {"id": "w2"},
        {"id": "w3", "activeWorkspace": "b", "layouts": {"b": {"type": "pane", "paneId": "b1"}}},
    ]);
    let c = parse_config(&raw, true).unwrap();
    let ids: Vec<&str> = c.windows.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, ["w2", "w3"]);
    assert_eq!(c.windows[0].place, None);
    assert_eq!(c.windows[0].active_workspace, "a");
    assert_eq!(shown(&c, "w3", "b"), ["b1"]);
    raw["windows"] = json!("no");
    assert_eq!(parse_config(&raw, true).unwrap().windows, []);
}

#[test]
fn an_older_wraithgrid_shows_the_main_windows_part() {
    let mut c = config();
    open(&mut c, "w2", None);
    move_pane(&mut c, "a2", "w2");
    // 2.19 knows neither the key nor its meaning, keeps it, and here shows a2 itself.
    let mut raw: Value = serde_json::from_str(&c.to_json()).unwrap();
    assert_eq!(raw["activeWorkspace"], "a");
    raw["workspaces"][0]["layout"] = json!({"type": "split", "dir": "row", "sizes": [50, 50],
        "children": [{"type": "pane", "paneId": "a1"}, {"type": "pane", "paneId": "a2"}]});
    let c = parse_config(&raw, true).unwrap();
    assert_eq!(shown(&c, MAIN, "a"), ["a1", "a2"]);
    assert!(shown(&c, "w2", "a").is_empty());
}

#[test]
fn a_window_opens_where_a_display_still_is() {
    let d = |id: &str, x, width| Display {
        id: Some(id.into()),
        x,
        y: 0,
        width,
        height: 1000,
    };
    let p = |x, display: &str| Place {
        x,
        y: 100,
        width: 900,
        height: 700,
        maximized: true,
        display: Some(display.into()),
        ..Default::default()
    };
    let both = [d("one", 0, 1600), d("two", 1600, 1200)];
    // On the second: as it was.
    assert_eq!(
        fit(&p(1700, "two"), &both, false),
        (p(1700, "two"), Some(1))
    );
    // The second is gone: in the middle of the first, still maximized.
    let (at, on) = fit(&p(1700, "two"), &both[..1], false);
    assert_eq!((at.x, at.y, at.maximized, on), (350, 150, true, Some(0)));
    // Larger than what is left.
    let small = [Display {
        width: 800,
        height: 600,
        ..d("three", 0, 800)
    }];
    let (at, _) = fit(&p(1700, "two"), &small, false);
    assert_eq!((at.x, at.y, at.width, at.height), (0, 0, 800, 600));
    // Its title out of reach above the screen: pulled down.
    let high = Place {
        y: -300,
        ..p(100, "one")
    };
    assert_eq!(fit(&high, &both, false).0.y, 0);
    // macOS counts from the display's own corner.
    assert_eq!(fit(&p(100, "two"), &both, true), (p(100, "two"), Some(1)));
    let (at, on) = fit(&p(100, "two"), &both[..1], true);
    assert_eq!((at.x, on), (350, Some(0)));
    // A new one let go at the edge is moved in whole, on the display it is on.
    let at = whole(&p(2700, "two"), &both, false);
    assert_eq!((at.x, at.y), (1900, 100));
    let at = whole(&p(-500, "one"), &both, false);
    assert_eq!((at.x, at.y), (0, 100));
    assert_eq!(whole(&p(5, "x"), &[], false).x, 5);
    // No display known (Wayland before the first output).
    assert_eq!(fit(&p(5, "x"), &[], false), (p(5, "x"), None));
}

#[test]
fn a_window_does_not_walk_from_start_to_start() {
    let at = |x, y| Place {
        x,
        y,
        width: 900,
        height: 700,
        ..Default::default()
    };
    // The frame's title bar above it, and X11's two pixels.
    assert_eq!(shift(&at(100, 100), &at(102, 130)), (2, 30));
    // Put somewhere else (a tiling window manager): that is its place now.
    assert_eq!(shift(&at(100, 100), &at(900, 130)), (0, 0));
    let full = Place {
        maximized: true,
        ..at(100, 101)
    };
    assert_eq!(shift(&at(100, 100), &full), (0, 0));
    assert!(same_place(&at(100, 100), &at(102, 100)));
    assert!(!same_place(&at(100, 100), &at(103, 100)));
    assert!(!same_place(&at(100, 100), &full));
}

#[test]
fn work_for_a_project_goes_to_the_windows_that_show_it() {
    let mut c = config();
    open(&mut c, "w-2", None);
    move_pane(&mut c, "a2", "w-2");
    assert_eq!(holders(&c, "a"), [MAIN, "w-2"]);
    assert_eq!(holders(&c, "b"), [MAIN]);
    move_project(&mut c, "a", None, "w-2");
    assert_eq!(holders(&c, "a"), ["w-2"]);
    // Its chats are in the other window, so nothing of it is hidden here.
    let main = seen(&c, MAIN);
    let away = elsewhere_all(&main);
    assert!(main.workspaces[0]
        .panes
        .iter()
        .all(|p| away.contains(&p.id)));
}
