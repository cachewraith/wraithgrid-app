# Wraithgrid: Context

## Purpose
Desktop app that runs many official agent CLI sessions side by side, one per pane, each with its
own account and project folder: `claude`, `gemini`, `agy`, `codex`, `opencode`, `cursor-agent`,
`copilot`, `qwen` (config-dir variables and sign-in isolation in `app-rs/crates/core/src/agent_cli.rs`).
Windows, Linux, macOS. v2.19.0. Rust only (#211): the GPUI app (`app-rs/crates/app`) + pty host (`host-rs`).
History: Electron (React/TS) to 2.1, Tauri 2.2–2.16 (same React UI, `desktop-rs`), GPUI from 2.17.0
(ADR 0005, #200). That code is at tag `react-reference-2.16`: comments and issues citing `src/...`,
`*.tsx`, `*.css`, `desktop-rs/...` mean `https://github.com/cachewraith/wraithgrid-app/blob/react-reference-2.16/<path>`.

## Stack
Rust 2021. App: GPUI (gpui-kit), alacritty_terminal (terminal grid), wry/webkit2gtk (preview),
cpal + whisper.cpp (voice), pdf-writer/docx-rs (exports), ureq/rustls. Host: tokio, portable-pty
(own ConPTY spawn on Windows), vt100. CI lints with Rust 1.100 (`cargo +1.100.0`).

## Commands
All cargo commands run inside the repo (`.cargo/config.toml` sets `GGML_NATIVE=OFF` and the MSVC
static C runtime).
- App, in `app-rs/`: `cargo build -p wraithgrid` / `cargo run -p wraithgrid` (debug); release:
  `cargo build --release --locked -p wraithgrid`
- Checks, in `app-rs/`: `cargo test --workspace`, `cargo +1.100.0 clippy --workspace --all-targets
  -- -D warnings`, `cargo +1.100.0 fmt --all --check`
- Host, in `host-rs/`: `cargo build --release` (the app finds `host-rs/target/release` in dev),
  `cargo test` (`tests/smoke.rs` every OS; `tests/protocol.rs` = the protocol and screen suite,
  Unix), clippy and fmt as above
- Remote hosts (static musl): `scripts/build-remote-hosts.sh`; macOS universal host: `build-mac-host.sh`
- Packages (#200): `app-rs/packaging/{linux,windows,macos}/package.sh` after the release builds of
  the app and the host (Electron/Tauri file names, paths and app id, so they upgrade old installs);
  Windows checks imports with `cargo run -p wraithgrid-pe-imports`
- CI: `retry.yml` runs jobs again that got no runner ("not acquired by Runner", macOS); `.github/workflows/gpui.yml` (app-rs + host-rs checks on every OS on push;
  `gh workflow run gpui.yml -f release_tag=… -f update_feeds=…` builds the installers)
- Release notes body: `cargo run -q --manifest-path app-rs/Cargo.toml -p wraithgrid-core --bin
  release-notes -- vX.Y.Z > notes.md` (the WHATS-NEW section as `## Title` + tables; exit 1 if
  missing). Without its tables About shows no cards.
- Release: bump `app-rs/crates/app/Cargo.toml` + `app-rs/Cargo.lock`, a WHATS-NEW section (tables),
  `chore: release X` on main and push; `gh release create desktop-vX --draft --target main` in
  wraithgrid-app, `gh workflow run gpui.yml -f release_tag=desktop-vX -f update_feeds=true`; then
  publish `vX` on cachewraith/wraithgrid with those files, one `SHA256SUMS.txt` and the
  release-notes body
- Icons: `python3 scripts/gen-icons.py` regenerates `icons_svg.rs` and `app-rs/crates/app/assets/{provider-logos,
  project-icons,file-icons}.json` from pinned npm packages (docs/PROVIDER-LOGOS.md)
- Account server: `WRAITHGRID_SERVER_URL=http://localhost:3000` (default
  `https://api.wraithgrid.cachewraith.com`); live test: `WRAITHGRID_TEST_SERVER=… WG_TEST_EMAIL=…
  WG_TEST_PASSWORD=… cargo test -p wraithgrid-cloud --test live_server -- --ignored`; production
  smoke (creates nothing): `… --test live_server public_endpoints -- --ignored`
- Headless runs: `env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 xvfb-run -a …` with
  `WRAITHGRID_USER_DATA_DIR=<scratch dir>` and fake CLIs (`tests/fixtures/*.sh`); bench/drive hooks:
  a fake `cloud-session.json` (0600, server = `WRAITHGRID_SERVER_URL=http://127.0.0.1:9`) passes the sign-in gate, and
  `claudePath` (not `cliPaths.claude`) points at the fake claude; hooks: `WRAITHGRID_BENCH_SIDEBAR|BENCH_GRID|BENCH_UI|BENCH_PROMPT|OPEN|CHAT_SCRIPT|TERM_TIMING`

## Directory map
- `app-rs/crates/app/` (bin `wraithgrid`): the window. `main.rs` start-up (single instance,
  `electron_running` refusal, `wraithgrid <command>` CLI), `shell.rs` + `shell/` (sidebar, top bar,
  pane grid and motion, drawer, menus, update bar, tray, web access host, race, team, running),
  `chat_view.rs` + `chat_view/` (transcript, steps, pickers, composer extras, export, voice, web),
  `terminal.rs` (alacritty grid + own element; host output parsed on the reader thread),
  `runtime.rs` (PATH, host connection, pane router), `settings/`, `accounts_view/`, `changes/`,
  `dialogs/`, `chat_view/cards.rs` (tool/approval/question cards shared with the side chat), `terminal/` (osc, links, mouse), `shell/{live_bars,areas,actions_button}.rs`, `preview_view/` (wry webview, `annotate.rs` + `assets/annotate-picker.js`),
  `shell/links.rs` (opens clone links), `mac_window.rs` + `shell/mac_lights.rs` (macOS window dots, #217), `mac_menu.rs` (macOS menu bar), `select.rs` (shared dropdown), `preview_view/shot.rs` (webview screenshot), `about_view.rs` (release notes, updates; `sticky.rs` = GPUI stand-in for `position: sticky`), `cloud.rs` + `auth_gate.rs` (account, sign-in gate),
  `project_memory.rs` + `chat_view/memory.rs` + `project_sections/memory.rs` (project memory),
  `web_access.rs` (relay), `page.rs`/`theme.rs`/`motion.rs`/`icons.rs` (look), `assets/` (fonts,
  icon JSON, picker JS)
- `app-rs/crates/core`: config + store (`config.json`, atomic writes), paths, platform, pane env,
  spawn, host client (`host/`), layout tree, shortcuts, prefs, preview, login, folders, updater
  (`update.rs`, `update_mac.rs`), profile photo crop/encode (`photo.rs`), window buttons per platform (`window_buttons.rs`), `wraithgrid://clone` parser (`deep_link.rs`) + clone-URL/branch rules (`git_url.rs`), account names from email (`add_account.rs`), release notes (+ bin `release-notes`), live alerts, procfs, project memory
  (`memory.rs`: store, `/remember` and learned-bullets parsers)
- `shell/cli.rs` answers `wraithgrid` chat commands (ids via `core::chats`, never `pane.id`); `shell/hand_over.rs` puts text in a
  folder's chat, unsent; `chat/search.rs` + `core/chat_list.rs`: search over all chats, one row per chat (`continuedFrom`)
- `crates/i18n`: the interface's texts, plurals, dates and numbers (English text is the key); `app/lang.rs`: live switch and fonts;
  `docs/i18n/README.md`: how to add texts and translate; `cargo run -q -p wraithgrid-i18n --bin i18n -- list|add|todo`
- `crates/tasks`: Linear/Jira clients and the issue model; `Pane.task` = the linked issue, `Workspace.taskScopes` = the remembered team or project.
  `crates/secrets`: named tokens in the system keyring, else a 0600 file (a custom `WRAITHGRID_USER_DATA_DIR` always uses files)
- Agent tools (ADR 0008): `core/agent_tools`, `shell/agent_tools.rs`, `preview_view/{agent,world,page_window}.rs`; host frames `ask`/`askReply`, hello role
  `tool`, a key per pane; by hand: `tests/fixtures/{preview-form,fake-agent-preview}.py`. A host from before this must be restarted.
- ACP chats (#286): `chat/src/acp.rs` + `acp/{clis,settings,tools}.rs`; ask `Config::opens_chat(cli)` (pref `cursorChat`), not `spec().chat`,
  whether a new pane is a chat; a handoff target asks `spec().chat`
- `crates/files`: tree, path, encoding, save and link rules of the Files tab (#277); `FilesView` is one entity per folder, ready for #291;
  unsaved text in `<userData>/files-unsaved.json` (0600); pref `filesAutosave`
- Team coordinator (ADR 0009, #282): `crates/team` = the task board (pure), `shell/coordinator.rs` runs it, `core/agent_tools/team.rs` = `wraithgrid team`
- `crates/bots` (#288): `Messenger` per service, `Desk` for the window (`shell/bots.rs`), `Book` on disk (`<userData>/bots/`); debug builds take
  `WRAITHGRID_TELEGRAM_API` / `WRAITHGRID_SLACK_API` on loopback
- `crates/computer` (ADR 0010, #289): computer-use rules, X11 and AT-SPI; window side in `shell/computer.rs`. Its tests start their own display
- Chat CLIs are children of `wraithgrid-host` (ADR 0006, #285; protocol 2): it stores numbered lines, only the app reads them (`chat_view/hosted.rs`);
  an adapter needs `save`/`restore`; user input is saved before it is sent; `catching_up()` counts as busy
- Diff comments (#272): `git/comments.rs`, kept in `<userData>/diff-comments/`; drafts (#275): `chat/one_off.rs` (no tools, no session kept;
  claude and codex only), `git/draft.rs` (what is sent, what never is)
- `claudePath` is a top-level key of config.json; under `settings` it is ignored and a test starts the real claude
- Several windows (ADR 0011, #280): `shell/app_state.rs` = the app (`AppState`, `Shared<T>`: borrow for one statement), `Shell` = one window (derefs to it),
  `shell/windows.rs`, `core/windows.rs`; background work and anything that must outlive a window goes through `lead()` (`Lead::finish`)
- Event jobs (#284): `schedule/src/events`, `git/src/events.rs`, `shell/events.rs`; state in `<userData>/schedule-events.json` (0600, holds webhook secrets)
- `core/saved.rs`: saved prompts and commands (`settings.savedPrompts`), placeholders, shell quoting; `WRAITHGRID_OPEN=saved|saved-new`
- `app-rs/crates/chat`: chat engine (ADR 0002): events, adapters (claude stream-json, codex
  app-server, agy, qwen), sessions, thread reducer, slash/@ menus, attachments, transcripts, CLI sessions,
  extra args, context meter maths (`context.rs`), pop-up placement (`composer.rs`), stream pacing + announcements (`pace.rs`, `announce.rs`); `tests/fixtures/*.ndjson` = real CLI output; `testdata/cli-args-cases.json`
- `app-rs/crates/{git,themes,usage,mods,schedule,remote,cloud,relay,voice,docs}`: git (status,
  diff, worktrees, checkpoints, PRs/issues via gh), themes, usage + limits (+ `sort.rs` table sorting), mods/shared config,
  scheduled chats, ssh machines, Wraithgrid account, web-access relay (`src/testdata/ts-*.json` pin
  wraithgrid-web's wire format), voice typing (whisper.cpp), PDF/DOCX export
- `app-rs/crates/process`: how background programs start. `app-rs/crates/pe-imports`: DLL import lister for the Windows package check. `app-rs/packaging/`: Linux (deb/rpm/pacman/AppImage), Windows (NSIS `wraithgrid.nsi`,
  `clean-pc.ps1`), macOS (dmg/zip) installers + `electron-latest-yml.sh` (feeds old installs read)
- `host-rs/`: the pty host (ADR 0004): `main.rs` lock/token/socket/signals, `server.rs` clients and
  panes, `pty.rs` portable-pty/ConPTY, `screen.rs` vt100 snapshot/text, `protocol.rs` frames,
  `bridge.rs` + `plan.rs` the ssh end on a remote Linux machine
- `scripts/`: host builds, `install.sh` (one-line installer), `update-packaging.sh <ver>` (fills
  `packaging/`: Homebrew cask, winget, AUR; publish steps in its README), `gen-icons.py`
- `tests/fixtures/*.sh`: fake CLIs for manual/headless runs (fake-claude → fake-claude-chat for
  stream-json, fake-claude-argv logs argv + memory file, demo-claude(-chat), fake-agy/shell/ssh, fake-codex (device sign-in), raw-keys)
- `build/`: app icon (`icon.png`, used by tray.rs and the packages). `docs/`: `WHATS-NEW.md` (user notes; bundled in the app; release body), `THEMES.md`,
  `PROVIDER-LOGOS.md`, `REQUIREMENTS.md`, `adr/` (0001 host, 0002 chat, 0003 preview, 0004 Rust
  host, 0005 GPUI, 0006 chats in the host, 0007 plugins: proposed, 0008 agent tools, 0009 team coordinator, 0010 computer use, 0011 several windows), `TODO.md`, `DECISIONS.md`
- `.claude/agents/`: wraithgrid-engineer (build), wraithgrid-reviewer (review), wraithgrid-bug-hunter

## Conventions
- Conventional commits `type(scope): summary`; fmt + clippy `-D warnings` clean; exact dependency
  versions, Actions pinned by SHA; a short file-top `//!` comment says why a module exists.
- The look follows the 2.16 React app (tag above): one sheet + hairlines (the sidebar's chat cards are after Orca's, `cards.rs`), colour only for state,
  icons from `icons_svg.rs` via `svg()`, files and folders `file_icons.rs` (in colour), CSS motion via `motion.rs`; keep the Working animation.
  Sizes, radii and times come from `tokens.rs`; buttons are `page::btn`/`icon_shape`; what takes a
  click sets a cursor (`ui_rules.rs` checks). The frame is `shell/sidebar/{rail,status}.rs`, tabs `shell/tabs.rs`,
  the right panel `shell/tool_panel.rs`; pages use `page::{page_at,header,section_head,line,soft}`, dialogs `page::fit`; fonts `fonts::{ui,mono}()`.
- The app reads and writes the same files as the Electron/Tauri apps (config.json, chats/,
  usage.json, relay.json, cloud-session.json), so old installs update in place.

## Stable / don't reopen
- `docs/REQUIREMENTS.md`, `docs/ui-prototype.dc.html`, `docs/screenshots/`, `build/`
- `app-rs/packaging/windows/wraithgrid.nsi` registry/GUID layout (Electron-compatible on purpose)

## Known gotchas
- Never stop the user's real host: host-stopping commands need a test `WRAITHGRID_USER_DATA_DIR`;
  a test copy of real config must point at fake CLIs first (chats spend real quota otherwise).
- The app refuses to start while an Electron Wraithgrid runs (`runtime::electron_running`, checked
  in main.rs): keep it while old Electron installs may exist.
- Panes live in the host (`wraithgrid-host`), not the app; socket dir
  `$XDG_RUNTIME_DIR/wraithgrid-<uid>-<hash of userData>` (or tmpdir), kept with `host.log` after a
  failure. A running host keeps an old build while the protocol matches: stop it after host changes.
  Unix socket paths max ~104 bytes.
- A reattached screen goes out as several `replay` frames (512K chars each, #134), never one over
  `MAX_FRAME` (4 MB). vt100 keeps only the active buffer: the normal buffer under a full-screen
  program isn't restored; alacritty keeps an `ESC[2J`-cleared screen in scrollback, the host drops
  it (pinned in `host-rs/tests/protocol.rs`).
- A process the host starts detached must not keep inherited fds (bridge.rs marks them CLOEXEC).
- The Rust host links against the build machine's glibc: ship Linux builds from Ubuntu 22.04 (CI).
- Windows: `crt-static` from `.cargo/config.toml`; a `RUSTFLAGS` env overrides it and brings the
  VC++ DLLs back (package.sh's pe-imports check and clean-pc.ps1 catch that). choco's NSIS in CI can
  fail quietly ("makensis not found"): rerun.
- whisper.cpp must never build with `GGML_NATIVE` on (2.6.0 crashed on CPUs without AVX-512); cargo
  must run inside the repo to pick up `.cargo/config.toml`. Never ship `-march=native`.
- Windows' AppUserModelID is `com.cachewraith.wraithgrid` (app + NSIS shortcuts, tested); `dev.cachewraith.wraithgrid`
  is the macOS bundle id and NSIS `APP_ID` (→ registry GUID). Start background programs with
  `wraithgrid_process::background` (no console window; a test rejects bare `Command::new`).
- In-app update needs `latest*.yml` + `SHA256SUMS.txt` in the release; macOS swaps the .app from the
  release zip (#188). macOS builds are ad-hoc signed, not notarized.
- WHATS-NEW.md headings need a `*vX.Y.Z · YYYY-MM-DD*` line under them to count as a version.
- Launcher-started app lacks shell PATH: it asks the login shell once (per-shell flags; csh/tcsh
  can't take `-l -c`), then `/bin/sh -l` (skipped when `TERM` set).
- claude panes never go through the user's shell; their screen breaks only via inherited env
  (COLUMNS, TERM_PROGRAM, TMUX…): add new ones to `TERMINAL_VARS` (core/src/pane_env.rs).
- Windows `claude.cmd` runs through cmd.exe: args with `& | < > ^ % "` are refused.
- Commands on an ssh machine go through the user's shell (sh or fish): call tools as `command find`.
  `WRAITHGRID_SSH` replaces `ssh` (`tests/fixtures/fake-ssh.sh`).
- `wraithgrid` CLI is refused until `settings.cliAccess`; the app pushes it to the host on connect.
- claude headless needs the `initialize` control request first and `--permission-prompt-tool stdio`,
  or every tool needing approval is auto-denied. An interrupt ends with `is_error: true`: not a
  failure. Background tasks (`task_notification` etc.) of a subagent arrive at the top level: only a
  task whose tool call is the chat's own may set busy.
- codex `app-server` is JSON-RPC 2.0 lines; codex's request ids overlap ours (a line with
  `method` + `id` is its request). agy: `--print=` needs the `=`; no approvals or interrupt over
  the pipe: end it with `end_turn` (tree kill, then `--conversation <id>`), allow through `--settings`; `--no-server` where it has it.
- qwen speaks claude's stream-json: `result.usage` is a session total; always pass `--approval-mode` (its default is auto).
- Chat mode = claude's permission mode, live via `set_permission_mode`; live switch to bypass needs
  `--allow-dangerously-skip-permissions` at start (always passed).
- Usage limits come from claude's `rate_limit_event` and codex's `account/rateLimits`; agy reports
  none; codex/agy turns have no cost (bucket `unpriced`).
- MCP (#172): `claude mcp list` health-checks every server (slow); never show a CLI's raw add error
  (`scrub`: the CLIs echo the args).
- `gh run view --log-failed` often says UNKNOWN STEP and prints the whole job (`git/checks.rs` picks by time); text for
  `gh api graphql` goes with `-f`, never `-F` (it reads `@file`).
- git runs with `GIT_OPTIONAL_LOCKS=0`; checkpoint temp indexes keep the real index's mtime.
  Worktree PORT (#168) is only an env var: Vite needs `--port $PORT`.
- `agy` and opencode have no per-account dir (shared sign-in); codex/cursor/copilot may keep the
  sign-in in the keyring. Non-claude binaries: `settings.cliPaths`, else PATH.
- Project memory: `<userData>/memory/<sha256 of the normalized folder>.md` (`~` expanded with HOME: a
  scratch HOME has other memory); claude `--append-system-prompt-file` (`memory/prompt/`) every start,
  codex `developerInstructions` on `thread/start`, agy first message; user-triggered only.
- Never `Xvfb -displayfd`: it ignores lock files and took over a running Xwayland's socket; use `xvfb-run -a`.
- Single instance per user-data dir (`runtime::single_instance`); tests use
  `WRAITHGRID_USER_DATA_DIR`. Relay: ping every 25 s, drop after 70 s silence.
- Linux checks don't compile `#[cfg(windows)]`/`not(unix)` code: what only a `#[cfg(unix)]` test uses is imported inside
  that test. Before pushing such changes to main: `gh workflow run gpui.yml --ref <branch>` and wait for green.

## Current focus
- 2026-12-24: #272–#291 on main since 2026-12-25, not released; what is unfinished and unchecked is in TODO → Next.
- 2026-12-22, merged on main from feat/issues-262-271-20261222 (pushed 2026-12-23, not released): #262–#271 all built, reviewed and merged there. To
  check on real machines: see TODO. #217: dots, menu bar and Dock reopen are clicked through on real Macs by `mac-window.yml` (`gh workflow run`, or push to `ci/mac-window*`).
- v2.19.0 (2026-12-15): every #220 parity issue, macOS window dots (#217), tooltips fit (#261).
  v2.18.0: project memory, project actions. v2.17.0: the GPUI app ships (bridge from Tauri 2.16 / Electron, #200).
