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

### 4. The main window keeps the old fields, the others are records

- `windows` in config.json is optional. The main window keeps `activeWorkspace`, each project's
  `layout` and `sidebarCollapsed`; its record holds only its place. Every other window is a record:
  place, open project, layouts by project, sidebar. 2.19 keeps the unknown key and shows the main
  window's part.
- A window reads the config as *it* sees it: `windows::seen_from` puts its layouts where the main
  window's are, `windows::change_from` takes a change back into its record. The rest of the code reads
  `workspace.layout` and knows nothing of windows. `windows::repair` runs on every load and change.

### 5. A pane is in one window

- Its view (`ChatView`, a terminal, a preview) stays one entity in `AppState`. `homes` says which
  window hears its events. A window that draws a view of another one takes it over: the boxes are made
  again with what was typed, the CLI is not touched. A web preview loads its page again.
- Opening a chat that is in another window brings that window forward. "Move to this window", a drag
  or "Bring them here" moves it. A window whose last chat is moved away closes.
- Notifications, links, the `wraithgrid` command and agent tools go through `Lead::holding(pane)`.

### 6. Closing and coming back

- One of several windows closes without a question. A project the main window shows nothing of returns
  to it as it was laid out; otherwise its chats stay in the sidebar, still running. When the main
  window closes, the one used last becomes the main one. The last window behaves as before.
- Quitting keeps all records. At the next start each window opens at its place, or in the middle of the
  main display when its own is gone.

## Consequences

- Wayland tells no window positions: size and layout come back, the place is the compositor's, and a
  pane let go over another Wraithgrid window opens a new one.
- A window manager that closes the windows one by one at logout looks like the user doing it: only the
  last one comes back.
