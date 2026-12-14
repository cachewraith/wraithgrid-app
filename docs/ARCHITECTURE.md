# Wraithgrid: Architecture

Rust only since #211. The Electron/Tauri architecture (main/preload/renderer, IPC channels) is at
tag `react-reference-2.16`
(`https://github.com/cachewraith/wraithgrid-app/blob/react-reference-2.16/docs/ARCHITECTURE.md`).

## Processes
- **App** (`wraithgrid`, `app-rs/crates/app`): one GPUI process draws the window and owns the
  config, chats, git, accounts and network. Refuses to start while an Electron Wraithgrid runs on
  the same user data (`runtime::electron_running`); one instance per user-data dir
  (`runtime::single_instance`). `wraithgrid <command>` runs the CLI (`wraithgrid_core::cli`:
  `list|read|send|wait|new|split|attach|stop`, `host-stdio`) without opening a window.
- **Pty host** (`wraithgrid-host`, `host-rs`, ADR 0001/0004): detached background process that
  owns terminal panes, so agents keep running when the window closes. NDJSON frames over a Unix
  socket / named pipe, token-checked; keeps a vt100 screen per pane to replay on attach.
- **Agent CLIs**: terminal panes run in the host; chat panes (ADR 0002) run the CLI headless from
  the app on pipes (claude stream-json, codex app-server JSON-RPC, agy stream-json) and stop on quit
  (resumed by session id).
- **Remote machines** (phase 5): `ssh` to a Linux machine runs `wraithgrid-host stdio` there
  (`host-rs/src/bridge.rs`), uploaded once per version.

## Crates (`app-rs/crates`)
| Crate | Role |
|---|---|
| `app` | The window: shell (sidebar, top bar, split grid, drawer, menus, tray), chat view, terminal (alacritty_terminal grid, own element), settings, accounts, changes/git views, preview (wry) + Annotate, About/updates, sign-in gate, web-access host, theme/motion/icons |
| `core` | Config + store (validated, atomic writes, quarantine of a bad file), paths, platform/PATH, pane env, spawn resolution, host client, layout tree, shortcuts, prefs, preview, login, folders, updater, release notes (+ `release-notes` bin), live alerts, CLI |
| `chat` | Chat engine: `ChatEvent`, adapters per CLI, sessions, thread reducer, saved views, slash/@ menus, attachments, transcripts, CLI sessions |
| `git` | Status, diff, worktrees and setup, checkpoints/rewind, clone, PRs/issues via `gh`, cleanup |
| `themes`, `usage`, `mods`, `schedule` | Themes + community gallery; usage.json + limits + auto-switch; mods (claude plugins) + shared config; scheduled chats |
| `remote`, `cloud`, `relay` | ssh machines; Wraithgrid account (PKCE, session rotation); web-access relay (E2E encryption, sealed messages, wire format) |
| `voice`, `docs` | Local Whisper voice typing; PDF/DOCX export |
| `pe-imports` | Packaging tool: DLL imports of a Windows exe |

## Data flow
1. Launch → `core::store` loads `config.json` → the shell draws from it; every change goes through
   the store and is saved shortly after (same file and shape as the Electron/Tauri apps).
2. Terminal pane → `core` resolves the spawn (binary, args, cwd, account env) → host `create` →
   host output frames are parsed into the pane's grid on the host client's reader thread.
3. Chat pane → `chat::ChatSession::start` with the CLI's adapter → `ChatEvent`s folded into a
   `ChatThread` → `chat_view` draws it; the view is saved to `chats/<paneId>.json`.
4. Quit → terminal panes stay in the host or stop (user's choice); chat processes always stop.

## External services
- GitHub Releases API for `cachewraith/wraithgrid` (update check, fixed URL) and its assets
  (`latest*.yml`, installers, `SHA256SUMS.txt`) for in-app updates.
- wraithgrid-server: the Wraithgrid account (sign-in, profile, feedback), web-access relay.
- Official agent CLIs' own services, reached only by the CLIs (plus claude's usage endpoint for
  live limits).

## Persistence
- `config.json` in userData: `~/.config/wraithgrid/` (Linux), `~/Library/Application Support/wraithgrid/` (macOS), `%APPDATA%\wraithgrid\` (Windows).
- Account config dirs default under `~/.wraithgrid/accounts/`. Wraithgrid does not read inside them.
- Chat views: `userData/chats/<paneId>.json`; sent images under `chats/attachments/<pane>/`.
- History, schedules (`schedules[]`), team (`workspace.team`) in config.json.
- Usage: `userData/usage.json` (per day × account × project × chat, 90 days, plan limits).
- `cloud-session.json` (account), `relay.json` (web-access keys and pairings), `release-notes.json`.
- Themes: `~/.wraithgrid/themes/<id>.json`; voice model: `~/.wraithgrid/models`; worktrees:
  `~/.wraithgrid/worktrees/<repo>/<branch>`.

## Env vars (names only)
- Read by the app: `WRAITHGRID_USER_DATA_DIR` (override userData, tests), `WRAITHGRID_SERVER_URL`,
  `WRAITHGRID_APP_URL`, `WRAITHGRID_HOST_BIN`, `WRAITHGRID_SSH`, `TERM`, `PATH`, `ComSpec`; debug and
  headless hooks `WRAITHGRID_OPEN`, `WRAITHGRID_BENCH_*`, `WRAITHGRID_CHAT_SCRIPT*`,
  `WRAITHGRID_TERM_TIMING`, `WRAITHGRID_FAKE_UPDATE`.
- Set by the app: `CLAUDE_CONFIG_DIR` and the other CLIs' config-dir variables (per account),
  `WRAITHGRID_HOST` (host start), `WRAITHGRID_PANE` (in panes), `WRAITHGRID_RESOLVING_ENVIRONMENT=1`
  (login-shell PATH probe), `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`.
- Build: `GGML_NATIVE`, `CMAKE_MSVC_RUNTIME_LIBRARY` (`.cargo/config.toml`); signing names in the
  package scripts (`MACOS_SIGN_IDENTITY`, `WINDOWS_CERTIFICATE`…, unused until certificates exist).

## CI/CD
- `gpui.yml`: push/PR → fmt, clippy (`-D warnings`) and tests of app-rs and host-rs on Ubuntu 22.04,
  Windows and macOS, plus the static remote hosts on Linux; `workflow_dispatch` with `release_tag`
  → Linux (deb/rpm/pacman/AppImage), Windows (NSIS) and macOS (dmg/zip, arm64 + x64) packages
  uploaded to a draft release (`update_feeds` adds `latest*.yml`). No Node or Bun.
- Publishing: the draft's files go to `vX` on cachewraith/wraithgrid with the body from the
  `release-notes` bin (docs/CONTEXT.md, Commands).
