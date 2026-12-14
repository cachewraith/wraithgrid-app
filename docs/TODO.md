# TODO

## Now
- Project memory (feat/project-memory-20261214): store, injection per CLI, Remember / `/remember` / Save what this chat learned, project page section, context meter + Start fresh; unit tests + seen headless (dark, light; fake claude argv log proves `--append-system-prompt-file`). Not yet: real claude/codex/agy turns (codex `developerInstructions` and agy prefix only unit-tested against the schema/fixtures), the selection bar's Remember seen on screen (needs a mouse drag), Windows/macOS paths on real machines, a "Memory" link from the chat header, agy context (agy reports no per-call usage); the learn prompt shows as a user message in the transcript
- #211 (Rust only) on chore/remove-ts-electron-tauri-20261214: app-rs + host-rs build/test/clippy 1.100/fmt green on Linux. To do: push tag `react-reference-2.16` with the branch; a gpui.yml run on all three OSes (Windows package step now runs `cargo run -p wraithgrid-pe-imports`, only unit- and Linux-tested against real PE files); older TODO items below that name Electron/Tauri/e2e checks refer to the removed apps.
- #220 parity: small/medium gaps fixed on feat/issues-203-218-20261214; 38 larger gaps open as #222–#259. Shared CARGO_TARGET_DIR across worktrees reuses other worktrees' crate builds (fingerprints point at the other path): verify merges in a target dir of their own
- GPUI issues #203–#219, #221 on feat/issues-203-218-20261214 (tests + clippy 1.100 + fmt green; UI seen headless on Linux, debug builds). Not verified: #217/#218 on a real Mac (checklists in the session notes), #207 on macOS/Windows (Windows: no Force stop), #209 release frame times and pane move/swap slide (not built), #206 real CLIs with 20 photos + macOS/Windows chooser folder, #204 files opened in Word/LibreOffice (PDF has no non-Latin glyphs), #214 admin feedback view + real drop, #213 rail CPU in a quiet release run
- GPUI rewrite (on main since 2026-12-12; every screen side-by-side checked against Tauri 2.16 headless with ~/.cache/wg-gpui-real/compare): #194 done 2026-12-12 (web access headless against a fake relay + browser; voice UI headless with a null ALSA device, not yet with a real mic or the real web app; GPUI web approvals off). #200 done: 2.17.0 (the GPUI app, bridge release with update feeds) published 2026-12-14; CI built/checked every OS (Windows clean-PC start), the CI AppImage started here on a fresh profile and a real-data copy. Not yet: an update from 2.16 by hand on a real Windows PC and Mac (arm64 + x64), Wayland, #201 leftovers: sidebar highlight sliding between rows, panes moving on layout change, drag-aside of projects; also auto-settle. Earlier notes: shell + chat restyled, virtualized chat, run folding, sign-in gate done and seen headless. Also done (82 tests): Running page, sidebar styles, pinned/settled/snoozed, update bar, grouped Settings + Keyboard + account menu + usage totals, find in chat, drafts/stash, plan card, files changed, quote cards, first screen. Gaps in those: auto-settle, lastTurnAt on turn end, MCP/Web access settings pages, sound preview, photo crop, first-screen earlier chats/worktree rows, View diff opens inline. Not started in GPUI: web access relay (crypto is TS today), voice typing (move desktop-rs/src/voice.rs), Race, rewind, preview Annotate, MCP screen, PR/issues + diff sources in Changes, fork/side chats/read aloud, sessions on the project page, terminal under a chat, in-app sign-up/verify/reset, sounds, CI/packaging/updater feeds for the GPUI binary. Release build + real-GPU frame times not measured yet
- Carbon look + features (feat/carbon-lane-features-20261209, 2026-12-09): unit + Rust tests; Carbon/lane and the first batch seen headless (Electron); the built Tauri app opened on a real-data copy with fake CLIs. Not yet: the second batch (diff sources, PR/Issues tabs, fork, side chats, read aloud, settle/snooze, usage ranges) seen on screen; a real PR created through gh (flags and output checked against gh 2.106.1 only); Windows/macOS. Read aloud needs spd-say or espeak-ng on Linux when the webview has no voice. Keymap with when conditions, F6 focus cycling and CLI session import built 2026-12-10 (unit + Rust tested)
- #189–#193 released in 2.15.0 (2026-12-05): unit + Rust + e2e (Electron); Spine, nested lists and Notifications seen headless in Electron (dark; 420 px); built Tauri app launched on Linux (fresh + real-config copy, no renderer errors). Not yet: light theme, Warm heard on real speakers (headless has no audio), #189 with the real claude CLI (settle wait from the unit tests only), Windows/macOS
- Usage statistics (uncommitted on main, 2026-12-05): unit-tested only (Rust store/api, vitest helper); needs wraithgrid-server `POST /v1/usage` deployed, then one check against a local server in the built Tauri app (report body, toggle off = nothing sent). Desktop has no share-link UI, so no `feature.share.*` event
- #188 (macOS in-app updates), uncommitted on main 2026-12-05: Rust unit tests on real folders (swap, failed unzip/signature/move-in, admin refused, translocation) on Linux; NOT yet tested on a Mac — the issue asks for a real run (older dmg in /Applications → update in-app → relaunches as the new version, arm64 and x64), to record in the PR
- #187 (undo/redo in the box), uncommitted on main 2026-12-05: unit + e2e (Electron); wraithgrid-web composer wired + unit-tested only (no component/e2e test there); not tried in the Tauri app (WebKitGTK) or on macOS
- #186 (follow while streaming, smooth Jump to latest), uncommitted on main 2026-12-05: unit + e2e (Electron, an unasked scroll up simulated); not yet seen in the built Tauri app (WebKitGTK) at 125/150%, dark/light
- #183 (reply names), #184 (Selection quote cards), #185 (voice recorder) (uncommitted on main, 2026-12-05): unit + happy-dom (fake mic) + e2e (Electron); voice not yet clicked through in the built Tauri app with a real mic; hold-to-talk and "Send after dictation" not built
- #182 (`/new` keeps History) on fix/chat-new-keeps-history-20261204: unit + e2e (Electron); not yet seen in the built Tauri app or released
- #180, #181 and the sidebar usage following the chat are released in 2.11.0. Seen headless in the Tauri app (all 11 built-in themes, 125/150%); 420 px in Electron only. Not tried: Windows, macOS, real CLIs, real long chats, a community theme. Web app rows are a follow-up (#181)
- `git-palette.spec.ts` "sidebar pane list…" is flaky at the Remove-worktree dialog (1 in 10 on 2.10.0 too)
- #176–#179 released in 2.10.0 (issues still open). Seen headless in the Tauri app on Linux (dark, light; fake CLIs, scratch profile). Not done: every built-in + a community theme, 125/150% zoom, a 420 px window, Windows/macOS, real CLIs and accounts; the limit state was not seen (no fake limit at 100%). Reopened chats' last line is left out (not cheap to read)
- #178 closed 2026-12-05. Against 2.9.0 (Electron, Xvfb, no GPU): 1000-item switch 468→37 ms, heap after 20 long chats 179→102 MB. Short of the targets on software drawing: six long panes with two streaming (switch 181 ms, tasks up to 212 ms) and fast scrolling (49 of 90 frames over 20 ms vs 25 on 2.9.0, no long tasks). Not measured: a real GPU, the Tauri app with real long chats at 6 panes
- #174/#175 released in 2.9.0; server, admin and website halves are live. Profile photos are on in R2; feedback files wait for a private bucket (`R2_FEEDBACK_*` on the VPS), until then the app hides Attach
- #174 not built: CLI update notice (the app has no source for an agent CLI's newest version). To try on real machines: open at login and keep awake on Windows/macOS, start in tray on GNOME/KDE/Windows/macOS, voice language with a mic, mods auto-update with the real claude, the beta channel once a prerelease exists; the Electron main has no open at login, tray start, keep awake, beta, mods auto-update or checkpoint pruning
- #175: Changes (line numbers, include, discard), Undo and signed-in devices not yet clicked through in the real Tauri app, on Windows or macOS, or against the real server; no Undo where the app can't (MCP servers, browsers, deleted chats and projects)
- #174/#175 to try: the real R2 buckets, real accounts, Windows (Tauri `dragDropEnabled` may keep dropped files from the page), macOS; the updated app over a real config (never start it on the real one)
- Notification identity (#173, fix/notify-app-identity-20261129): tested by unit tests, a Windows `cargo clippy` of notify.rs (stub crate), `makensis -WX` and a private-bus D-Bus run (fake server: name, icon, desktop-entry, click → `pane:reveal`). Still to see on real machines (screenshots for the PR): Windows 10/11 NSIS install + update from an older version (toast name/icon, click, shortcut AUMID via the System-plugin COM calls, taskbar pin), portable exe; GNOME, KDE, mako/swaync/dunst, AppImage; macOS .app (signed + unsigned) icon and click
- MCP servers (#172, feat/mcp-servers-20261129): tested with unit tests (fake runners, real CLI output as fixtures) and an e2e add → list → remove with fake claude/codex; not yet with real accounts in the real Tauri app. Left out: gemini/cursor/copilot/opencode (not installed here; check their `mcp` commands, else ask before editing files and say so in the README), on/off for claude/codex (no command), shared-brain servers, the catalog (#4), MCP on ssh machines. `claude mcp list` health-checks (starts) every server: the screen takes a few seconds per claude account
- #170 Rewind (feat/chat-rewind-20261129): tested by unit tests on temp repos (Rust + TS) and e2e with fake claude/codex in Electron; not yet clicked through in the real Tauri app, with real CLIs, on Windows (autocrlf, long paths) or in huge repos (checkpoint time before each message). Later: an Undo rewind button (the tree is kept at `refs/wraithgrid/undo/<pane>`), claude's hidden `--resume-session-at` if it becomes public, codex `thread/rollback`, non-git folders (copy of changed files)
- Annotate (#171, feat/preview-annotate-20261129): e2e (Electron) + clicked through the Tauri debug build on Xvfb (WebKitGTK: picker, snapshot, console report). Left: Tauri screenshots on macOS (WKWebView `takeSnapshot`) and Windows (WebView2 `CapturePreview`), today those send the notes as text; try real Vite/Next/Vue apps (React 19 source hint comes from `_debugStack`, may be a few lines off); a page whose CSP forbids eval can't run the picker in Tauri (bar says so); the Tauri loader wraps `fetch`/`console.error` in local preview pages (no XHR)
- Live voice text (2026-11-27): typing + new animation checked in headless Chrome (real Composer, fake speech engine: ≤3 chars a frame) and `live_partials` against the real model (first words 3.6 s, then every ~1 s); not yet clicked through in the real Tauri app with a mic, nor timed on Windows/macOS CPUs. Web app in Brave still has no voice typing (no Web Speech): option is mic → relay → the paired computer's Whisper
- Voice typing (2026-11-27): tested by unit tests, a live model download + JFK sample transcription and a live mic capture on Linux; not yet clicked through in the real Tauri app, nor built on CI for Windows/macOS (whisper.cpp needs cmake + libclang there; the macOS x64 slice cross-compiles whisper.cpp). Ubuntu 24.04+ names ALSA `libasound2t64` (provides `libasound2`): check the .deb installs there
- Relay presence fix (2026-11-27): try sleep/wake and a Wi-Fi switch with the web app open; the web shows "online" again within ~70 s (desktop ping) or at once on wake
- Web access (relay host, feat/web-access-relay-20261123): tested by unit tests + a live run against a local server (`tests/unit/relay-live.test.ts`); not yet clicked through in the real Tauri app with wraithgrid-web, nor on Windows/macOS; a chat whose process had exited is not restarted by a relayed send (it answers "could not start"); tool approvals from the web are opt-in (#169; per-project limits: later, per-tool is only all/files); phone app: later, not planned now
- Git repo projects + `wraithgrid://clone` links (feat/git-repo-projects-20261121): try in the packaged Tauri app on each OS (link registration: xdg-mime on Linux, Info.plist on macOS, NSIS on Windows); Windows has no single-instance handover yet, so a link while the app runs starts a second app on the same config: add a named-pipe/loopback handover; clone has no progress or cancel (30-min limit); add a WHATS-NEW 2.5.0 section at release (the website's Git page says "needs v2.5.0")
- Wraithgrid account (feat/cloud-signin-20261120): block 1 (sign-in, profile, rotation, sign-out) done and tested against a local server; not yet clicked through in the real app with a real browser (Google/GitHub need the server's OAuth apps). Server must be deployed at the default URL (or change `DEFAULT_SERVER`) and the protocol published. Next blocks: plan/entitlements + billing buttons, devices list, events + push rules + announcements, share links, relay, teams
- Pre-existing on main: `release-notes.test.ts` fails on 2.3.0 (its WHATS-NEW section uses a "Change | What it does" table, which `noteParts` doesn't read as items)
- #168 Race + worktree setup (feat/race-worktrees-20261129): tested by unit tests (TS + Rust real-git), the race e2e with fake claude/codex (Electron) and `cargo check` of desktop-rs; not yet clicked through in the real Tauri app, nor with real CLIs/repos (a real `bun install`, Vite ignoring PORT unless the dev script passes `--port $PORT`). Add a WHATS-NEW section at release. Later: per-runner Preview uses the project's one dev command (no per-runner command), race state of a closed runner's chat (its stats come from the open pane only), merging with conflicts (today: aborted, done by hand)
- #162 Git button + worktree panes shipped on feat/git-topbar-worktrees-20261105: try with real repos (big checkouts, hooks); worktree setup and ports done in #168
- #164 Reply quotes shipped on feat/reply-quote-20261105: try with real claude/codex/agy answers (long tables, nested lists); terminal (xterm) selection → Reply is a later issue
- Live usage (feat/live-usage-20261102): macOS keeps claude's token in the Keychain, so nothing is polled there yet; codex accounts still update per turn (could poll `account/rateLimits/read` on open chats)
- #161 ask before switching on feat/ask-before-switch-20261102: try with real accounts at the limit (only the fake claude so far); codex at its limit
- #160 pickers on fix/picker-overflow-20261102: look at the account rail with many real accounts and at 125–150% zoom in the real app (e2e checks only the 420px window)
- #159 `@` file mentions shipped on feat/at-mention-files-20261102: check with real claude whether a stream-json `@path` gets the file attached like the interactive screen (today the agent reads it with its tools); try codex/agy with a mention
- #76 Rust host: 3a macOS done (never run on a real Mac: only CI's parity suite); 3b Windows done on feat/rust-host-windows-20261027 (only CI's smoke test: never run in the real app on Windows, nor with a real npm claude.cmd); 4a default on and 4b Node host + node-pty removed (all phases done); left: try on real Windows/macOS/arm64, sign the binary (needs certificates); phase 5 arm64 binary never run on real arm64
- CI flakes fixed 2026-10-27 (PR #152): chat.spec.ts:299 (sideways-wheel noise paused follow), chat-history.spec.ts (caret placed a frame late collapsed a select-all). Still seen once locally: responsive.spec.ts:131 (Settings nav heading not hidden in a small window), passed 3/3 on rerun
- Audit (2026-10-26) bugs: all fixed (#135–#138 PR #148, #139 PR #150, #140 PR #151). Not seen live: #138 cancelled pkexec prompt, #140 renderer-crash reattach, codex cancel/stop paths, agy first-start effort
- Audit (2026-10-26) perf: #141 done (PR #149); not measured live yet (a DevTools profile of a long streaming chat before/after would confirm)
- Issue (2026-10-22): improve desktop app performance. Needs specifics from the user first: what feels slow (startup, switching projects/panes, typing, long chat threads, many panes, memory use) and on which OS. Then measure before changing (DevTools Performance profile, `process.getProcessMemoryInfo`); overlaps with the NFR-1 8-pane check above
- Herdr parity (released in v1.10.0): verify on Windows (named pipe host, ConPTY in a detached ELECTRON_RUN_AS_NODE process, NSIS update closing the host) and macOS (host from the .app, tray, ⌘Q asks); a real ssh machine for H5; NFR-1: memory/CPU of the host with 8 busy panes (headless xterm per pane)
- Windows: `wraithgrid` CLI prints nothing in a console (GUI-subsystem exe); needs AttachConsole or a `wraithgrid.cmd` shim
- H5 follow-ups: a machine's own `wraithgrid` path (AppImage/macOS remote), remote sign-in state per machine (login banner uses the local flag), remote Mods/Changes panel (local only today)
- H8 publish (needs your accounts): Homebrew tap repo, winget-pkgs PR, AUR `wraithgrid-bin` push; see packaging/README.md. Run scripts/update-packaging.sh after each release
- Mods as one list (2026-10-13): try Install / Add to all accounts with the real accounts (only the fake CLI and a throwaway config dir so far); confirm the repo link target for in-marketplace mods
- Mods (2026-10-13): try with a real mod in a pane (pane/band drawing, `$.ui.copy`, `$.ui.notify` with a channel set, GPU rendering with many panes)
- Mods: pane status with a mod that animates all the time (reads `running` forever, no "done" notification); needs a signal other than output
- Mods: mascot ("pet") animation report below may be fixed by GPU rendering; ask the user to retry
- Verify on Hyprland: screenshot → Ctrl+V in a claude pane attaches the image; same in a gemini/agy pane (`@path`)
- Non-claude panes: approval patterns are from docs (registry); check against real gemini/agy/codex/opencode/cursor/copilot output and save fixtures
- New CLIs (2026-10-19): try codex/cursor/copilot with two accounts each; if the sign-in is separate, mark the CLI `signIn: 'dir'` in agent-clis.ts
- Sidebar resize shipped (2026-10-05): drag edge, double-click resets; confirm with user it feels right
- Icons: library picker shipped (2026-10-05); still open: a default icon for new accounts/workspaces? (user to confirm)
- Shift+Enter "no new line" report: bytes (ESC CR) verified end to end on Hyprland and claude 2.1.285 accepts them; needs a repro (what happens: submits or nothing?)
- Claude mascot ("pet") not animating in panes: needs a repro from the user (which animation, when)

## Next
- Add account follow-ups: mark CLIs not on PATH in the provider step (needs a detect IPC in main + desktop-rs); move/rename the account folder when the account is renamed (it keeps the provider name, e.g. `accounts/claude`); reuse login for gemini/copilot/cursor once their home dirs are checked
- Shared brain: verify gemini (GEMINI_CLI_HOME/.gemini: GEMINI.md, commands, skills) and copilot (COPILOT_HOME: copilot-instructions.md, agents, skills) with the real CLIs; cursor has no documented global file yet
- Mods: mark which catalog entries change claude's screen (the catalog doesn't say); try Update on a real downloaded mod and a real multi-mod claudemod.com repo
- Mods (2026-10-19): try Update/Uninstall/marketplace add-remove and a claudemod.com Download with real accounts (fake CLI only so far); `plugin update` of a command-source mod needs `--accept-command`, shown as claude's error
- macOS: try a CI-built dmg on a real Mac (Apple Silicon + Intel): first launch via Gatekeeper, ⌘ shortcuts, ⌘C/V in panes, claude found from the Dock, notifications
- macOS: Developer ID signing + notarization when an Apple developer account exists (CSC_LINK, APPLE_ID, APPLE_APP_SPECIFIC_PASSWORD, APPLE_TEAM_ID secrets), then enable in-app updates there
- Test an in-app update 1.3.0 → 1.3.1 (1.3.0 is the first release with it; install 1.3.0 by hand once)

## Herdr parity
H1–H7 released in v1.10.0; H8 publishing needs the accounts (Now).

## Later
- `agy`/opencode per-account isolation if they gain a config-dir variable

## Done (2026-10-27)
- Stale items cleared: agy and Codex chat (#41, #40), "Running in background" (#39), attach files (chat attach.ts), delete chat with a confirm (DeleteChatDialog), sign in from a dialog (Login dialog) were already shipped
- H6 follow-up: `wraithgrid send` marks the pane as having a conversation (gui `sent` action), so a restart resumes it
- #76: Rust host on macOS (#153), Windows (#154), the default (#155), remote cleanup of unused versions (#156)
- Audit #135–#141 and CI flakes (#148–#152)

## Done (2026-10-24)
- #87 sidebar tree: projects vs chats clearly apart, plus steadier chat follow (PR #90, merged)
- #86 account picker search: flat focus (accent divider, no square ring) (PR #91, merged)
- #88 rounded panels: sidebar/main/Changes panel as rounded surfaces with a 6px gap (PR #92, merged)
- Working icons pop (chat logo, closed project icon, rail icon) (PR #93, merged)
- Shared brain per provider (~/.wraithgrid/shared/<cli>)
- v1.19.5: remove slow animated chat follow entirely; instant column-resize follow and paused reading verified.
- v1.19.4: Windows real-Git suite timeout and transient cleanup locks fixed; release keeps the chat/picker/footer corrections.
- v1.19.3: sidebar footer shows one provider mark, on the avatar only.
- v1.19.2 chat/picker follow-up (2026-10-24): cancel follow on reading input and remove CSS/JS smooth-scroll conflict; picker starts on current account and hover does not scroll; Codex uses the offline ChatGPT knot.
- v1.19.1: #83/#84 merged, #75/#78 closed; replace unpublished v1.19.0 attempt after fixing the capped-history About e2e fixture.
- #75 footer: remove duplicate status-bar counts and place the shortcut/update bar inside main; sidebar footer ends at the window bottom.
- #75 correction: empty-project CSS collision fixed; exact sidebar-v3 row rhythm and eight-project alignment/height covered; Scheduled navigation is disabled pending #77.
- #75: remaining whole-app v3.4 pass implemented across pages/chrome/panes/controls/dialogs/menus; complete sidebar identity/rail/footer, theme references and screen audit (docs/UI-75.md); five built-ins plus community theme and reduced motion covered. Scheduled remains #77.
- #78: all-provider account picker, offline marks/fallbacks, confirmed cross-CLI visible-text handoff with source in History, collapsed row, larger flat chips and folder/branch below; fake-CLI e2e in dark/light, same-CLI/shared-login and terminal flows

## Done (2026-10-22)
- #36: ghost buttons broken app-wide by the commit-graph's bare `.gh` CSS rule; scoped to `ol.gh`
- #26: New project screen (folder → suggested name, account, machine, first chat); switcher no longer creates, says "project"
- Chat diagrams draw whole (no per-line border, tight lines for box drawing); mermaid stays code (DECISIONS)
- Mode switches mid-chat incl. Bypass (allow flag at start), refused switches show claude's reason, bypass confirm resets on close

## Done (2026-10-21)
- account-folders e2e flake fixed (wait for the drop target)
- Mods: Update button for downloaded mods; every mod of a multi-mod claudemod.com repo listed
- README screenshots retaken (repeatable: readme-shots.spec.ts)

## Done (2026-10-19)
- Switch branch from the pane chip, Changes panel, pane menu and palette (branch picker)
- H1 background pty host (ADR 0001 reviewed + accepted): keep/stop on close, tray, reattach with screen, renderer-crash reattach, update stops after asking
- H6 `wraithgrid` CLI (opt-in), H7 `wraithgrid attach`, H5 workspaces on other machines over ssh
- H8 files: install.sh (checked: dry run all Linux formats vs v1.8.0), cask, winget, PKGBUILD (makepkg ok)
- Configurable shortcuts (Settings → Keyboard shortcuts)
- Mods: update/uninstall, marketplaces add/remove, merged catalog, Download for bare-plugin community repos
- Changes panel Commit all / Push / Pull request (with confirm); remove a worktree when its last pane closes (asks, names uncommitted files)
- H2 resume on restore, H3 CLI registry (+ codex, opencode, cursor, copilot), H4 per-CLI approval + `done` status, binary path setting for non-claude CLIs

## Blocked
- (none)
