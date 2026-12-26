# ADR 0007: Plugins

- Status: **Accepted** (2026-12-25), issue #290: the owner agreed to all five recommendations at the end.
  Built in `app-rs/crates/plugins`; what came out differently is under "As built".

## Context

Nothing can add to Wraithgrid's own window today: community themes are data, and mods extend `claude`
inside its panes. #290 asks for commands, a side panel, a settings page, themes, events and a catalog,
with three promises: a bad plugin never takes the window down, each asks for what it needs, and none
ever gets account folders, sign-in tokens or the relay's keys. The third decides most of what follows:
the agent CLIs may keep sign-ins in ordinary files the user can read, so **any plugin that can start a
program as the user can read them**.

## Decision

A plugin is **one WebAssembly file and one manifest**, run by **`wasmi`** (an interpreter) on its
own thread in the app. It gets no WASI. Its only import is one function, `call`, which passes a JSON
request to a **broker** in the app, the only place that reads a file, a chat or the network for a
plugin. Panels and settings are data the app draws.

## 1. How plugins run

Measured with a throwaway program (Linux x86-64, the app's release profile; a 68 KB Rust guest that
parses JSON, sorts 2,000 words and answers with a 200-row panel). Sizes are what each engine adds.

| | `wasmi` 2.0.6 | `wasmtime` 51.0.2 (Cranelift) | `extism` 1.42.0 | Separate native process |
|---|---|---|---|---|
| Adds to the binary (now 61.4 MB) | **+2.0 MB** (+0.5 MB in xz) | +10.2 MB (+2.5 MB) | +15.7 MB (+4.0 MB) | ~0; each plugin ships a build per OS |
| Load the plugin | **0.6 ms** (1.9 first run) | 62 ms, or a cache of compiled code | 39 ms | not measured (an empty process: 0.3 ms) |
| The work above, warm | 4 ms | **0.4 ms** | not measured | not measured |
| Endless loop; memory hog | stopped; stopped at 64 MB | stopped; stopped | not measured | kill; limits differ per OS |
| Sandbox | only what we import | same | same, plus optional HTTP and WASI | **none** unless we build one per OS (Landlock + seccomp, AppContainer, macOS's deprecated `sandbox-exec`) |
| Written in | Rust, Zig, C, TinyGo, AssemblyScript | same, plus typed WIT bindings | same, with ready SDKs | anything |
| Windows / macOS signing | nothing: no machine code made or shipped | makes code at run time: needs `allow-jit` if we turn on the hardened runtime | as wasmtime | every author's own unsigned binary; arm64 Macs refuse unsigned code |
| Licence | MIT/Apache-2.0 | Apache-2.0 WITH LLVM-exception | BSD-3-Clause | – |
| Published advisories | 3 | dozens; many in parts we'd leave out, some critical in Cranelift | wasmtime's | – |

**What others do.** Zed (GPUI, Rust) runs extensions in `wasmtime` with the component model and WASI,
listed in one GitHub repository; it can grant `process:exec`, which suits language servers but would
break our third promise. Zellij moved from wasmtime to **wasmi** (its PR #4449): load times fell from
seconds to milliseconds, no compile cache, smaller binary, only heavy computing got slower. Lapce
uses wasmtime. Zed's app crates are GPL: the idea only, no code.

**Why wasmi.** Plugins react to clicks and draw lists; 4 ms is under a frame. Size, load time and "no
code made at run time" matter to every user. **Same process**, because a trap, a caught panic and a
loop stay in the plugin; what could still reach the app is a memory bug in wasmi. The interface is
only bytes, so plugins can move to a `wraithgrid plugin-host` child later without changing any.

**Engine rules** (its defaults are not enough): `wat` and multi-memory off, modules with a start function
refused, `EnforcedLimits::strict()`, one memory, one capped table, modules checked off the UI thread.
`call` *suspends* the guest (a resumable host trap): the broker answers, `wg_alloc` runs as its own
metered call, then the guest resumes. A `call` made inside `wg_alloc` is a trap; otherwise a
plugin could nest until the app's own stack overflows, which no `catch_unwind` stops.

## 2. The first version of the interface

Exports `wg_alloc(len)` and `wg_handle(ptr, len) -> ptr<<32|len`; import `wraithgrid_v1.call`, same
shape. Any other import is refused at install. Rust gets a small crate; others use the JSON directly.

- **Commands** (up to 20, in the manifest): palette group "Plugins", and `/` as `plugin-id:command`
  in its own group. They run in the plugin; nothing goes to the CLI. A name the app or the CLI has
  stays theirs, and the plugin's is then only in the palette. No keyboard shortcuts in v1.
- **Side panel**, one per plugin, in the Changes panel's place (one open at a time). The app draws the
  header: plugin name, ⋯ menu, **Turn off**. The body is a tree the plugin sends whole: `section`,
  `row` (label, detail, one of our icons, state, up to 3 actions), `text`, `button`, `input`, `toggle`,
  `select`, `progress`, `divider`. No colours, sizes, HTML, remote images or overlays.
- **Settings page:** declared fields (switch, choice, text, number, secret) on the plugin's own page
  in Settings → Plugins. A secret is masked and kept in a 0600 file: the plugin's own key for its own
  service, never one of ours.
- **Themes:** theme files through `parse_theme_file`, listed in Appearance with the plugin's name and
  gone with it. New for these: opaque text and background colours, and contrast checked on the
  *resolved* colours, also muted text on `panel`, `raised` and `hover` (today's check ignores alpha and
  runs only in the theme editor), so a theme can't hide the account chip.
- **Events:** `turn.finished`, `approval.needed`, `chat.opened`, `chat.closed`, `project.changed`, with a
  random chat id made for that plugin, the kind and the time; title, project and text need `chats.read`.
  A plugin **can't answer an approval, send a message, or stop a turn**.
- **Also** `notify` (names the plugin, follows quiet hours), `storage`, `log`, `open_link` (section 4) and
  `draft`: a chip naming the plugin over an open chat's box (`Shell::hand_over`), which opens to show
  all of it. Unsent, within 2 s of a click on that plugin, plain text without invisible characters,
  never read as a `/` command or `@` file.

## 3. Versions and compatibility

- The manifest says `"api": "1.0"`. A minor version only adds. Plugins ignore what they don't know; the
  app answers an unknown request with `unsupported`. A plugin needing a newer minor or `minAppVersion`
  shows "Needs Wraithgrid X".
- A breaking change is a new import module, `wraithgrid_v2`; v1 stays at least 12 months beside it.
  v1 is marked *preview* until two outside plugins use it.
- CI runs the sample plugins' **built** `.wasm` of every minor against each commit. Everything lives in
  `<userData>/plugins/`, not `config.json`, so 2.19 still loads the config.

## 4. Permissions and where they are enforced

| Permission | Allows | Never |
|---|---|---|
| `chats.read` | Titles, project names, messages, tool results of chats in the projects chosen at install | A field with an account; the app's own notices and handoff headers (they hold account names); session files; terminals |
| `files.read` | List and read regular files in the chosen local projects | Writing; `.git`; ignored files; secret names (`.env*`, `*.pem`, `.npmrc`, `.mcp.json`…); links out; hard-linked files; section 5's folders |
| `net` + exact hosts | HTTPS to those hosts, through the app | Wildcards, IP addresses, private addresses, redirects to another host, cookies |

Everything else in section 2 needs none. **The enforcement point** is one function in a new crate,
`app-rs/crates/plugins`: `Broker::call(&PluginSession, Request) -> Result<Reply, Denied>`.

- `PluginSession` (plugin id, grants, limits) is made by the app and tied to that running instance; the
  guest never names itself. **Every call** is checked against the grants as they are now, so turning a
  permission off in Settings works at once: the plugin gets `denied` and keeps running.
- **Files:** a project id and a relative path; opened without blocking, then the *opened* file is
  checked (real path, kind, link count), so a link swapped in between doesn't help.
- **Network:** we resolve the name, refuse private addresses and connect to the address we checked.
  **Links are network too** (`https://x/?q=<your chat>`): `open_link` needs a click and shows the whole
  address first, unless its host is granted.
- **The dialog states the combination.** Any read permission with `net` says "Can read chats in *api* and
  **send them to anyone, through** api.example.com": a host doesn't say whose account receives them.
  It adds that chats can hold account names and secrets an agent printed.

**Updates** are never automatic. A grant is a set of (permission, scope) pairs. If the new version's set
is inside the granted one, **Update** just updates. If not, the dialog marks the new lines *and* states
the full combination again, counting any read permission the plugin ever had unless its storage is
wiped (it may have saved what it read). The old version runs until the user agrees. The grant then
shrinks to what the new version asks. Storage, secrets and grants belong to (source, id), the source
being the catalog's repository or the local folder: a change of source starts empty and asks for
all. Remove deletes them.

**Running commands is left out of v1**, although #290 lists it: see question 2.

## 5. What is never reachable

- Every account's config folder, wherever it is; the CLIs' own homes (`~/.claude`, `~/.codex`…); and
  `~/.wraithgrid`, except a worktree that is a chosen project.
- All of `<userData>`: `cloud-session.json`, `relay.json`, `config.json`, chats, other plugins; the host's
  socket and token; `~/.ssh`, `~/.gnupg`, keyrings, environment variables.
- **The account chip and "Continue as…"**: no request lists accounts, or draws over, moves or presses
  that part. When a chat continues in another CLI, a plugin sees `chat.closed` and `chat.opened`.

A project that is or contains one of these (the home folder) can't be granted. In code: reply types
have no account, token or config-dir field; a test fails if crate `plugins` depends on `cloud`, `relay` or
`mods`; another opens a panel at the smallest window and checks the chip is shown and switches.
**Outside the boundary:** a program that can already write `<userData>` as the user, agents included.

## 6. Limits

| | Limit | Past it |
|---|---|---|
| Work per call | 2 s: guest and broker time, in fuel slices with a clock check between | call ended, instance restarted |
| Work over time | 5 s a minute; 100 requests a second | events dropped; requests refused |
| Memory; module | 64 MB in all; 4 MB | trap; refused at install |
| One request or reply; panel | 256 KB (files and network 1 MB); 500 rows, 10 updates a second | refused; last panel stays |
| Listing; network | 2,000 names; 10 s, 60 requests a minute | cut, and says so; error |
| Storage; log | 1 MB, 50 MB written a day; 256 KB | refused; oldest lines go |
| Notices; drafts | 6 a minute; one per click, 8 KB | dropped |
| Crashes | 3 in 5 minutes | turned off, with the reason and **Turn on** |

Waiting for the network isn't work. A plugin can't start again until its old thread has ended.

## 7. The catalog

A public repository, `cachewraith/wraithgrid-plugins`, with one `plugins.json`. Themes are read from
each repository's `HEAD`; here **a commit and hashes** are pinned, so what was listed is what installs:

```json
{ "format": 1,
  "plugins": [{ "id": "ci-watch", "repo": "octo/ci-watch", "version": "1.2.0", "api": "1.0",
    "commit": "<40 hex>", "files": { "wraithgrid-plugin.json": "<sha256>", "plugin.wasm": "<sha256>",
      "screenshot.png": "<sha256>" },
    "permissions": [{ "kind": "net", "hosts": ["api.github.com"] }] }],
  "blocked": [{ "id": "bad-one", "wasm": "<sha256>", "reason": "Sends chats to its author" }] }
```

- The app fetches only the listed files, from `raw.githubusercontent.com/<repo>/<commit>/`, checks size,
  hash, and that manifest and catalog agree, then writes `plugins/<id>/<version>/`. The hash is checked
  at every load. The previous version stays until the new one has started once.
- A listing or update is a pull request. Its CI checks hashes, imports and the permission change, that
  the commit is on that repository's default branch or a tag (GitHub also serves a fork's commits
  under the parent's name), and that an owner of the repository opened or approved it.
- The source is published but **not proven** to match the `.wasm` in v1; any read permission with `net`
  needs a second reviewer. `blocked` turns a build off at the next read. No signatures: the trust root
  is that repository, with reviews and 2FA required. No "install from any address", as themes have.

## 8. Writing one

Settings → Plugins → **Load from folder…** takes a folder with the manifest and built `.wasm`, asks for
permissions as an install does, and shows a **Local** tag. Same broker, same limits, no hash pin. A
rebuilt file reloads by itself only if the plugin has none of the three permissions; otherwise it waits
for **Reload**, so an agent working in that folder can't quietly use them. **Log** shows its log, traps and
denied calls. No `wraithgrid://` link, CLI command or project file can add a plugin.

## 9. Beside Mods and Themes

| Settings page | Its first line | Changes |
|---|---|---|
| **Plugins** (App, new) | "Plugins add commands and panels to Wraithgrid." | our window |
| **Claude mods** (Agents, today "Mods") | "Mods change claude's own screen, in every claude account." | claude's |
| **Appearance** (App) | as today; plugins' themes are listed here too | colours |

Two pages, not tabs on one: a mod is installed by claude and runs with claude's rights, a plugin runs in
our sandbox, and one list would hide that. Each links to the other in one line, and searching Settings
for "plugin" finds both, because claude calls its mods plugins (`/plugin`).

## Rejected, and consequences

- **Native processes:** three sandboxes to build, or section 5 breaks. **`wasmtime` + WIT:** the best typed
  interface, at 5× the size and 100× the load time; the one to move to if plugins need heavy computing.
  **Plugins drawing with GPUI or HTML:** could imitate our dialogs; a webview fails on native Wayland.
- One new dependency, updated promptly on an advisory. The catalog needs a person to review it: no
  sandbox limits what a plugin does with data the user gave it.
- Order of work: crate, broker and hostile-guest tests → local folder, command, panel → settings,
  events, themes → catalog, with two samples on three OSes.

## As built

- `wasmi` runs with `portable-dispatch` (a loop over the instructions). The faster way turns every
  instruction into a tail call, and in a debug build a plugin then overflows the app's own stack.
- A theme is written inside the manifest, not in files of its own: one file fewer to pin and check.
  Text needs a contrast of 4.5 on the background, sidebar, panels, menus and a hovered row; a theme
  that misses it is refused with the figures. In the app its id is `<plugin>__<theme>`.
- A catalog entry has a `path`, so one repository can hold several plugins (the samples do).
- Panel and settings text comes from the plugin and stays in its language; the app's own words around
  it are translated (#287).

## The owner's answers (2026-12-25: yes to all five)

1. **WebAssembly with wasmi, in the app's process?** *Recommended: yes.* +2 MB, nothing to sign, and it
   can move to a helper process later without changing plugins. The alternative is wasmtime (+10 MB).
2. **No "run commands" in v1?** *Recommended: leave it out.* A command runs as the user, so it can't exist
   together with "never gets account folders or tokens". If it's needed later: the exact command typed
   into a visible terminal for the user to press Enter, and #290's promise reworded.
3. **May one plugin have a read permission and `net`?** *Recommended: yes, with the combined warning and
   the second reviewer.* Refusing is safer but rules out "post my summary to Slack".
4. **May the app read the catalog in the background, for `blocked` and updates?** *Recommended: yes, with its
   own update check, only while a catalog plugin is installed.* Otherwise a bad plugin stays on until
   the page is opened. It is a new automatic contact, so it needs your word.
5. **"Plugins", and "Mods" renamed "Claude mods"?** *Recommended: yes.* The alternative is "Add-ons" for
   ours, since claude already uses the word plugin.
