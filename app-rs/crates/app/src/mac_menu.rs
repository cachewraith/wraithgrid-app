//! The macOS menu bar (#217), which the Electron app had (`macMenu` in app.ts) and GPUI leaves
//! empty: without it ⌘Q, ⌘H, ⌘M and ⌃⌘F do nothing, and Edit's items never reach the preview's
//! web page. There is no ⌘W item: it would close the window with every pane in it.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::*;
use wraithgrid_i18n::t;

use crate::shell::Lead;

gpui_kit::actions!(
    wraithgrid,
    [
        AboutApp,
        HideApp,
        HideOthers,
        ShowAll,
        QuitApp,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen
    ]
);

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Wraithgrid").items([
            MenuItem::action(t!("About Wraithgrid"), AboutApp),
            MenuItem::separator(),
            MenuItem::action(t!("Hide Wraithgrid"), HideApp),
            MenuItem::action(t!("Hide Others"), HideOthers),
            MenuItem::action(t!("Show All"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(t!("Quit Wraithgrid"), QuitApp),
        ]),
        Menu::new(t!("Edit")).items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action(t!("Redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t!("Cut"), Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action(t!("Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(t!("Select All"), SelectAll, OsAction::SelectAll),
        ]),
        // gpui hands the menu with this name to AppKit, which adds Enter Full Screen and the open
        // windows to it.
        Menu::new(t!("Window")).items([
            MenuItem::action(t!("Minimize"), MinimizeWindow),
            MenuItem::action(t!("Zoom"), ZoomWindow),
        ]),
    ]
}

fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-q", QuitApp, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]
}

/// Sets the menu bar and what its items do. The keys are bound first: the menu shows them.
pub fn install(shell: Lead, cx: &mut App) {
    cx.bind_keys(key_bindings());
    cx.on_action(|_: &AboutApp, _| crate::mac_window::show_about_panel());
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &MinimizeWindow, cx| on_window(cx, |w| w.minimize_window()));
    cx.on_action(|_: &ZoomWindow, cx| on_window(cx, |w| w.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| on_window(cx, |w| w.toggle_fullscreen()));
    cx.on_action(move |_: &QuitApp, cx| {
        let shell = shell.clone();
        cx.defer(move |cx| {
            if let Some(shell) = shell.upgrade() {
                shell.update(cx, |s, cx| s.request_quit(cx));
            }
        });
    });
    cx.set_menus(menus());
}

/// Runs `f` on the window in front, once the key press that asked for it let go of it.
fn on_window(cx: &mut App, f: fn(&mut Window)) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| f(window));
        }
    });
}
