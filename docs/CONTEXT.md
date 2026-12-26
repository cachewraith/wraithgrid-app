# Beekumi: Context

Called Wraithgrid until 2026-12-26. What still has the old name has it on purpose (DECISIONS, 2026-12-26): domains, repository
URLs, app and package ids, plugin/theme file names, wire names. Don't rename those.

## Purpose
Desktop app that runs many official agent CLI sessions side by side, one per pane, each with its
own account and project folder: `claude`, `gemini`, `agy`, `codex`, `opencode`, `cursor-agent`,
`copilot`, `qwen` (config-dir variables and sign-in isolation in `app-rs/crates/core/src/agent_cli.rs`).
Windows, Linux, macOS. v2.20.0. Rust only (#211): the GPUI app (`app-rs/crates/app`) + pty host (`host-rs`).
GPUI since 2.17.0 (ADR 0005); the Electron and Tauri apps before it are at tag `react-reference-2.16`: comments and issues citing `src/...`,
`*.tsx`, `*.css`, `desktop-rs/...` mean `https://github.com/cachewraith/beekumi-desktop/blob/react-reference-2.16/<path>`.

## Stack
Rust 2021. App: GPUI (gpui-kit), alacritty_terminal (terminal grid), wry/webkit2gtk (preview),
cpal + whisper.cpp (voice), pdf-writer/docx-rs (exports), ureq/rustls. Host: tokio, portable-pty
(own ConPTY spawn on Windows), vt100. CI lints with Rust 1.100 (`cargo +1.100.0`).

## Commands
All cargo commands run inside the repo (`.cargo/config.toml` sets `GGML_NATIVE=OFF` and the MSVC
static C runtime).
- App, in `app-rs/`: `cargo build -p beekumi` / `cargo run -p beekumi` (debug); release:
  `cargo build --release --locked -p beekumi`
- Checks, in `app-rs/`: `cargo test --workspace`, `cargo +1.100.0 clippy --workspace --all-targets
  -- -D warnings`, `cargo +1.100.0 fmt --all --check`
- Host, in `host-rs/`: `cargo build --release` (the app finds `host-rs/target/release` in dev),
  `cargo test` (`tests/smoke.rs` every OS; `tests/protocol.rs` = the protocol and screen suite,
  Unix), clippy and fmt as above
- Remote hosts (static musl): `scripts/build-remote-hosts.sh`; macOS universal host: `build-mac-host.sh`
- Packages (#200): `app-rs/packaging/{linux,windows,macos}/package.sh` after the release builds of
  the app and the host (old app ids, so they upgrade old installs; `old-names.sh` adds the files under their old names);
  Windows checks imports with `cargo run -p beekumi-pe-imports`
- CI: `retry.yml` runs jobs again that got no runner ("not acquired by Runner", macOS); `.github/workflows/gpui.yml` (app-rs + host-rs checks on every OS on push;
  `gh workflow run gpui.yml -f release_tag=… -f update_feeds=…` builds the installers)
- Release notes body: `cargo run -q --manifest-path app-rs/Cargo.toml -p beekumi-core --bin release-notes -- vX.Y.Z
  > notes.md` (the WHATS-NEW section; its heading needs a `*vX.Y.Z · YYYY-MM-DD*` line). Without its tables About shows no cards.
- Release: bump `app-rs/crates/app/Cargo.toml` + `app-rs/Cargo.lock`, a WHATS-NEW section (tables),
  `chore: release X` on main and push; `gh release create desktop-vX --draft --target main` in
  beekumi-desktop, `gh workflow run gpui.yml -f release_tag=desktop-vX -f update_feeds=true`; then
  publish `vX` on cachewraith/wraithgrid with those files, one `SHA256SUMS.txt` and the
  release-notes body
- Icons: `python3 scripts/gen-icons.py` regenerates `icons_svg.rs` and `app-rs/crates/app/assets/{provider-logos,
  project-icons,file-icons}.json` from pinned npm packages (docs/PROVIDER-LOGOS.md)
- Account server: `BEEKUMI_SERVER_URL=http://localhost:3000` (default
  `https://api.wraithgrid.cachewraith.com`); live test: `BEEKUMI_TEST_SERVER=… WG_TEST_EMAIL=…
  WG_TEST_PASSWORD=… cargo test -p beekumi-cloud --test live_server -- --ignored`; production
  smoke (creates nothing): `… --test live_server public_endpoints -- --ignored`
- Headless runs: `env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 xvfb-run -a …` with
  `BEEKUMI_USER_DATA_DIR=<scratch dir>` and fake CLIs (`tests/fixtures/*.sh`); bench/drive hooks:
  a fake `cloud-session.json` (0600, server = `BEEKUMI_SERVER_URL=http://127.0.0.1:9`) passes the sign-in gate, and
  `claudePath` (not `cliPaths.claude`) points at the fake claude; hooks: `BEEKUMI_BENCH_SIDEBAR|BENCH_GRID|BENCH_UI|BENCH_PROMPT|OPEN|CHAT_SCRIPT|TERM_TIMING`

## Directory map
In `app-rs/crates/`:
- `app/` (bin `beekumi`): the window. `main.rs` start-up and the `beekumi <command>` CLI; `shell.rs` + `shell/` = one window
  (sidebar, tabs, pane grid, tool panel, menus, tray, race, team, running); `shell/app_state.rs` = the app (`AppState`, `Shared<T>`: borrow for
  one statement); `shell/windows.rs`: several windows (ADR 0011), what must outlive a window goes through `lead()`
- `app/chat_view.rs` + `chat_view/`: transcript, steps, cards, pickers, message box, voice, export; `terminal.rs` + `terminal/`: alacritty grid;
  `runtime.rs`: PATH, host connection, pane router; `preview_view/`: wry webview, annotate, agent's preview
- `app/{settings,accounts_view,changes,files_view,project_sections}/`, `dialogs.rs`, `about_view.rs`, `plugins_view.rs`, `usage_view.rs`: the pages;
  `page.rs`, `tokens.rs`, `theme.rs`, `motion.rs`, `icons.rs`, `select.rs`: the look; `mac_menu.rs`, `mac_window.rs`: macOS only
- `home`: where the app's files are: an old install's `wraithgrid` folders and `WRAITHGRID_*` variables, else the new names. Use it, never a literal path
- `core`: config + store (`config.json`, atomic writes), paths, pane env, host client (`host/`), layout tree, shortcuts, prefs, updater, login,
  clone links, project memory (`memory.rs`), saved prompts (`saved.rs`), agent tools (`agent_tools/`, ADR 0008), CLI answers (`cli/`, `chats.rs`)
- `chat`: chat engine (ADR 0002): events, adapters (claude, codex, agy, qwen, `acp.rs` for Gemini/opencode/Copilot/Cursor), sessions, transcripts,
  search; `tests/fixtures/*.ndjson` = real CLI output. An adapter needs `save`/`restore`. `Config::opens_chat(cli)`: can a new pane be a chat; chat ⇄ CLI: `shell/as_cli.rs`
- `plugins` (ADR 0007, #290): wasmi sandbox; `broker.rs` is the only way out of it and checks each request; must not depend on `cloud`, `relay`,
  `mods` (tested). `shell/plugins.rs` and `plugin_panel.rs` draw. Catalog, Rust crate and samples: repository `cachewraith/wraithgrid-plugins`
- `i18n`: texts, plurals, dates (the English text is the key); `docs/i18n/README.md` says how. km, pt-BR and id must be complete (tested):
  a new `t!` needs its three translations. `app/lang.rs`: live switch and fonts
- `git`: status, diff, worktrees, checkpoints, PRs, review threads, comments on lines, drafts, events through gh; `files`: rules of the Files tab
- `tasks`: Linear/Jira; `secrets`: named tokens in the keyring, else a 0600 file; `schedule`: jobs, also started by events (`events/`)
- `team`: a team's board (ADR 0009), run by `shell/coordinator.rs`; `bots`: Telegram, Slack; `computer`: computer use (ADR 0010, own test display)
- `themes`, `usage`, `mods`, `remote` (ssh), `cloud` (account), `relay` (web access; `src/testdata/ts-*.json` pin the web app's format), `voice`,
  `docs` (PDF/DOCX), `process` (starts background programs), `pe-imports` (Windows package check)

Elsewhere:
- `host-rs/`: the background host (ADR 0004, 0006; protocol 2): `server.rs` clients and panes, `pty.rs`, `screen.rs` snapshots, `protocol.rs` frames,
  chats as numbered lines (only the app reads them), `bridge.rs` + `plan.rs` = the ssh end
- `app-rs/packaging/`: Linux, Windows, macOS installers, `electron-latest-yml.sh` (feeds old installs read). `packaging/`: Homebrew, winget, AUR
- `scripts/`: host builds, `install.sh`, `update-packaging.sh <ver>`, `gen-icons.py`. `tests/fixtures/`: fake CLIs for headless runs
- `docs/`: `GUIDE.md` (how to use it), `BUILDING.md`, `WHATS-NEW.md` (user notes, bundled, release body), `THEMES.md`, `PROVIDER-LOGOS.md`, `REQUIREMENTS.md`, `adr/`, `TODO.md`, `DECISIONS.md`
- `.claude/agents/`: beekumi-engineer (build), beekumi-reviewer (review), beekumi-bug-hunter

## Conventions
- Conventional commits `type(scope): summary`; fmt + clippy `-D warnings` clean; exact dependency
  versions, Actions pinned by SHA; a short file-top `//!` comment says why a module exists.
- The look follows the 2.16 React app (tag above): one sheet + hairlines (the sidebar's chat cards are after Orca's, `cards.rs`), colour only for state,
  icons from `icons_svg.rs` via `svg()`, files and folders `file_icons.rs` (in colour), CSS motion via `motion.rs`; keep the Working animation.
  Sizes, radii and times come from `tokens.rs`; buttons are `page::btn`/`icon_shape`; what takes a
  click sets a cursor (`ui_rules.rs` checks). Sign-in: `auth_gate.rs`, its bee `auth_gate/bee.rs`. The frame is `shell/sidebar/{rail,status}.rs`, tabs `shell/tabs.rs`,
  the right panel `shell/tool_panel.rs`; pages use `page::{page_at,header,section_head,line,soft}`, dialogs `page::fit`; fonts `fonts::{ui,mono}()`.
- The app reads and writes the same files as the Electron/Tauri apps (config.json, chats/, …), so old installs update in place.

## Stable / don't reopen
- `docs/REQUIREMENTS.md`, `docs/ui-prototype.dc.html`, `build/`; `app-rs/packaging/windows/beekumi.nsi` registry/GUID layout (Electron-compatible on purpose)

## Known gotchas
- `claudePath` is a top-level key of config.json; under `settings` it is ignored and a test starts the real claude.
- Never stop the user's real host: host-stopping commands need a test `BEEKUMI_USER_DATA_DIR`;
  a test copy of real config must point at fake CLIs first (chats spend real quota otherwise).
- The app refuses to start while an Electron Beekumi runs (`runtime::electron_running`, checked
  in main.rs): keep it while old Electron installs may exist.
- Panes live in the host (`beekumi-host`), not the app; socket dir
  `$XDG_RUNTIME_DIR/beekumi-<uid>-<hash of userData>` (or tmpdir; `wraithgrid-…` for an old install's folder), kept with `host.log` after a
  failure. A running host keeps an old build while the protocol matches: stop it after host changes.
  Unix socket paths max ~104 bytes.
- A reattached screen goes out as several `replay` frames (512K chars each, #134), never one over
  `MAX_FRAME` (4 MB). vt100 keeps only the active buffer: the normal buffer under a full-screen
  program isn't restored; alacritty keeps an `ESC[2J`-cleared screen in scrollback, the host drops
  it (pinned in `host-rs/tests/protocol.rs`).
- Windows: `crt-static` from `.cargo/config.toml`; a `RUSTFLAGS` env overrides it and brings the VC++ DLLs back
  (pe-imports catches it). choco's NSIS in CI can fail quietly ("makensis not found"): rerun.
- Linux builds ship from Ubuntu 22.04 (CI): the host links against the build machine's glibc.
- whisper.cpp must never build with `GGML_NATIVE` on (2.6.0 crashed on CPUs without AVX-512); cargo
  must run inside the repo to pick up `.cargo/config.toml`. Never ship `-march=native`.
- Windows' AppUserModelID is `com.cachewraith.wraithgrid` (app + NSIS shortcuts, tested); `dev.cachewraith.wraithgrid`
  is the macOS bundle id and NSIS `APP_ID` (→ registry GUID). Start background programs with
  `beekumi_process::background` (no console window; a test rejects bare `Command::new`).
- In-app update needs `latest*.yml` + `SHA256SUMS.txt`; macOS swaps the .app from the zip (#188), ad-hoc signed, not notarized.
- Launcher-started app lacks shell PATH: it asks the login shell once, then `/bin/sh -l` (skipped when `TERM` set).
- claude panes never go through the user's shell; their screen breaks only via inherited env
  (COLUMNS, TERM_PROGRAM, TMUX…): add new ones to `TERMINAL_VARS` (core/src/pane_env.rs).
- Windows `claude.cmd` runs through cmd.exe: args with `& | < > ^ % "` are refused.
- `beekumi` CLI is refused until `settings.cliAccess`; the app pushes it to the host on connect.
- claude headless needs the `initialize` control request first and `--permission-prompt-tool stdio`,
  or every tool needing approval is auto-denied. An interrupt ends with `is_error: true`: not a
  failure. Background tasks (`task_notification` etc.) of a subagent arrive at the top level: only a
  task whose tool call is the chat's own may set busy.
- codex `app-server` is JSON-RPC 2.0 lines; codex's request ids overlap ours (a line with
  `method` + `id` is its request). agy: `--print=` needs the `=`; no approvals or interrupt over
  the pipe: end it with `end_turn` (tree kill, then `--conversation <id>`), allow through `--settings`; `--no-server` where it has it.
- Chat mode = claude's permission mode, live via `set_permission_mode`; live switch to bypass needs
  `--allow-dangerously-skip-permissions` at start (always passed).
- `agy` and opencode have no per-account dir (shared sign-in); codex/cursor/copilot may keep the
  sign-in in the keyring. Non-claude binaries: `settings.cliPaths`, else PATH.
- Project memory: `<userData>/memory/<sha256 of the normalized folder>.md` (`~` expanded with HOME: a
  scratch HOME has other memory); claude `--append-system-prompt-file` (`memory/prompt/`) every start,
  codex `developerInstructions` on `thread/start`, agy first message; user-triggered only.
- Never `Xvfb -displayfd`: it ignores lock files and took over a running Xwayland's socket; use `xvfb-run -a`.
- Single instance per user-data dir (`runtime::single_instance`); tests use
  `BEEKUMI_USER_DATA_DIR`. Relay: ping every 25 s, drop after 70 s silence.
- Linux checks don't compile `#[cfg(windows)]`/`not(unix)` code: what only a `#[cfg(unix)]` test uses is imported inside
  that test. Before pushing such changes to main: `gh workflow run gpui.yml --ref <branch>` and wait for green.

## Current focus
- On feat/rename-beekumi-20261226, not merged: the rename (this repo and the website's feat/beekumi-20261226).
- v2.20.0 has #262–#291 and the new name. What nobody has tried yet, and what is left, is in TODO → Now and Next.
- #287 waits for fluent speakers of Khmer, Portuguese and Indonesian; #291 for a try on a real Mac and Windows PC.
- v2.20.0 (2026-12-26) is the last release.
