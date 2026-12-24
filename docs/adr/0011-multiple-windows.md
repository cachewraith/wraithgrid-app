# ADR 0011: Several windows, one app

- Status: **Accepted** (2026-12-24), issue #280. Amends ADR 0005 (one window, one `Shell`).

## Context

`Shell` held everything: the config store, the host connection, every chat, the jobs and bots, and
also the layout, focus, zoom and open page of its one window. A second window needs its own copy of
the last part and must share the first. Anything that runs in the background must not run twice.

## Decision

### 1. `AppState` is the app, `Shell` is a window

- `AppState` (`shell/app_state.rs`) owns what belongs to the app: config store, host, router, the
  views of chats, terminals and previews with their states, usage, jobs, bots, web access, team runs,
  updater, tray. It is a struct of shared handles (`Shared<T>`); every `Shell` holds a clone.
- `Shell` is all that one window needs: layout, focus, zoom, sidebar, open page, dialogs, menus,
  drags. Tabs in panes (#291) go here. It derefs to `AppState`, so code reads `self.chats` as before.
- One thread touches all of it, so `Shared` is a `RefCell`: borrow for one statement. A change made
  through it is noted, and the window that made it redraws the others.

Not chosen: one `Shell` that swaps in the state of the window being drawn (a mix-up would be silent);
an entity read through `cx` at some 1,500 places (much churn, same result); a hidden "home" shell for
background work (actions that open a dialog would need a second route to a window).

### 2. Background work runs once, in the window used last

Loops start once for the app and act through `Lead`: the window used last. It is looked up at every
round, so a loop goes on when its window closes, and rests while no window is open (the tray).

### 3. One config, one writer

`ConfigStore` is in `AppState`; `Shell::update` changes it by closure and tells every window. A window
reads its own snapshot. No window ever writes a copy back.
