# Beekumi guide

How to use the app, one part at a time. New here? Start with [First steps](#first-steps).

[First steps](#first-steps) · [Chat](#chat) · [Command line](#command-line) ·
[Team](#a-team-with-a-coordinator) · [Machines](#machines) · [Shortcuts](#shortcuts) ·
[Configuration](#configuration) · [Mods](#mods) · [Privacy](#privacy-and-security) ·
[Platform notes](#platform-notes)

## First steps

1. **Add accounts.** Open **Accounts** (sidebar, **Manage**).
   - **Add account** creates `~/.beekumi/accounts/<name>` for a fresh login. Pick its
     **CLI**: Claude Code, Gemini CLI, Antigravity CLI, Codex, opencode, Cursor Agent, Copilot CLI
     or Qwen Code.
   - **Import ~/.claude** points an account at an existing config dir so you keep that login.
     Nothing is copied.
2. **Sign in.** Press **Login** on a claude account: a dialog runs claude's own sign-in in
   that account's folder. Open the sign-in page, paste the code if it shows one, and it says
   who you are signed in as. A codex account works the same way with ChatGPT's device sign-in:
   the dialog shows a one-time code to enter on the page. **Use a terminal instead** is still
   there. Other CLIs ask you to sign in the first time a pane starts.
3. **Create a project.** The **+** next to Projects in the sidebar (or **New project…** in
   `Ctrl+Shift+P`): pick the folder in Beekumi's own folder picker (it fills in the name),
   the account its chats use, the machine it runs on, and whether the first chat opens right
   away.
4. **Open chats and panes.** Press `Ctrl+Shift+N`: pick an account (plan and sign-in state
   shown) and a folder; in a project both default to the project's, so it is usually just
   Enter. **More options** has launch args (`--resume`, `-c`), a plain shell, and **Work on a
   new branch (git worktree)**, which gives the pane its own checkout under
   `~/.beekumi/worktrees` so panes in the same repo don't edit each other's files.
   **Open as** picks a chat, or the CLI's own screen (Claude CLI, Codex CLI…) in a terminal;
   **Settings → Chat → New chats open as** sets which comes first. Cursor Agent is a terminal
   unless **Settings → Agent CLIs → Open Cursor accounts as chats** is on.
5. **Arrange them.**
   - Drag the dividers to resize.
   - Pick a preset: 1, 2 side by side, 2×2, or 3 columns.
   - Every place in the grid holds chats and terminals as tabs. Drag a tab to another place, or
     to a side to split it.
   - Zoom a pane with `Ctrl+Shift+Z`.
   - Panes that don't fit a preset stay open but hidden. The **+N hidden** chip brings them
     back.
   - Drag the sidebar's right edge to make it wider or narrower; double-click it to reset.
6. **Projects.** Click a project in the sidebar to see its open chats and History (search,
   click to carry on, trash to delete; it asks first). Switch with `Ctrl+Shift+1…9` or
   **Switch project…** in the palette.
7. **One setup for every account.** With **Settings → Agent CLIs → Shared instructions and
   skills → Overall**, all accounts of a provider use one set of instructions and skills: for
   claude `CLAUDE.md`, `settings.json`, `skills/`, `plugins/`, `agents/` and `commands/`. The
   shared files are in `~/.beekumi/shared/<provider>` and start as a copy of what you have.
   Logins and history stay separate. **Each account its own** turns it off.
   - An account's own files are not deleted: they are renamed to `…beekumi-backup` and put
     back when you switch to **Each account its own**.
   - A running CLI reads these files when it starts, so restart it after switching.
   - On Windows, folders are junctions. Files are symlinks with Developer Mode on, otherwise
     hard links. Editors that save by replacing the file break a hard link.
8. **Paste images.** Copy an image or take a screenshot, then press `Ctrl+V` (or
   `Ctrl+Shift+V`) in a pane. Beekumi saves it under your temp folder (`beekumi-paste`,
   cleared after a day) and pastes its path: `claude` attaches it as an image, `codex` gets
   the plain path, and the other CLIs get an `@path` reference. With no image on the clipboard, `Ctrl+V` works as before.
   On macOS, `Ctrl+V` goes straight to the CLI, which reads the image itself.
9. **Review changes.** Click the branch label in a pane's header, or press `Ctrl+Shift+D`, to
   see what changed in that pane's folder since the last commit, file by file. Drag the
   panel's left edge to resize it (saved); double-click the edge to reset. Below the diff,
   write a message and press **Commit all** (`Ctrl+Enter`), then **Push** and **Pull
   request** (opens the GitHub or GitLab page for the branch); both ask first. **Pull**
   fetches and pulls with your git's own merge/rebase setting (it asks first over uncommitted
   changes). The **History** tab shows every branch and tag as a commit graph; click a commit
   for its files and diff. Closing the last
   pane on a worktree asks whether to remove its folder; the branch is kept.
   **Switch branch** by right-clicking the branch label (or clicking the branch in the Changes
   panel, or **Switch branch…** in the pane's menu or `Ctrl+Shift+P`): type to filter your
   branches, newest first, and remote ones you don't have yet, or type a new name to create it.
   Uncommitted changes come along; git refuses if they would be overwritten and says why.
   Every pane on that folder sees the new branch.
10. **Account folders.** On the Accounts page (the account button at the bottom of the sidebar →
    **Manage accounts**), **+** creates a folder (double-click to rename). Drag an account onto a
    folder to move it in, or onto the list to take it out.

## Chat

A chat runs the same CLI without its terminal screen:

- Answers stream in as formatted text with copyable code blocks; commands, file edits (as a
  diff), searches and task lists show as short lines that open to show their output.
- **Allow**, **Always allow** or **Deny** a tool above the message box. **Stop** or `Esc`
  stops a turn.
- Under the message box: the model (Opus, Sonnet, Haiku…), **Effort** (low to max) and
  **Mode** (plan, accept edits, auto, bypass permissions; `Shift+Tab` cycles). Type `/` for
  skills and commands.
- Attach files with the paperclip or by dropping them (up to 20); images go as images, other
  files as paths claude reads itself. `Ctrl+V` pastes a screenshot or copied image files, of any kind.
- The account chip under the message box → **Continue as…** moves the conversation to
  another account, also of another CLI, and carries on there; the original stays.
- **Open in the CLI** in a tab's ⋯ menu carries a Claude or Codex conversation on in the CLI's own
  screen; **Open as a chat** there brings it back, with what was said meanwhile. Not while it works.
- **Usage** (or `/usage`) shows each account's limits and spend; the line at the bottom of the
  window shows the limits at a glance.
- Every agent CLI has a chat; Cursor Agent opens as a terminal unless its chat is turned on in
  **Settings → Agent CLIs**. Gemini CLI, Copilot CLI, opencode and Cursor Agent chats use the
  Agent Client Protocol (approvals, Stop, model and mode; opencode restarts on the same
  conversation to change its mode). codex chats run `codex app-server` (approvals, Stop, model, effort and mode all
  live). agy
  can't ask for approval in a chat: a tool that needs one is skipped and the chat says so
  (a card then lets you allow exactly that and try again), and Stop or a model/mode switch
  restarts agy on the same conversation. Chats keep running when you close the window, like
  terminals do. One that has to ask you something waits until you are back.

When `claude` exits, the pane stays open with the exit code and last error line, and a
**Restart** button. On the next launch your projects, layouts, accounts and folders come
back and each pane starts `claude` again, continuing its conversation if you had prompted it.

**Agents that keep running.** Panes run in a small background process (`beekumi-host`), not
in the window. The first time you close the window with agents running, Beekumi asks:

- **Keep running**: the window closes and a tray icon stays, with the number of running
  agents, **Open Beekumi**, **Stop all agents and quit** and **Quit, keep agents running**.
  Opening Beekumi again shows every pane with its screen as it is now. A pane that ended
  meanwhile shows its exit code.
- **Stop agents and quit**: every pane's processes end, as before.

Tick **Remember my choice**, or change it later under **Settings → General → When the window closes**.
Running agents keep using CPU, memory and API usage, and no notifications arrive while the
window is closed. On GNOME without the AppIndicator extension there is no tray icon: open
Beekumi again to see or stop the agents. A window crash no longer stops panes either; the
window reloads and shows them again. Updating from **Settings → Updates and about** stops running agents
after asking. The background process exits by itself 10 minutes after its last pane ends.

## Command line

Turn on **Settings → Machines and CLI → Command line** first; it is off by default. Then the `beekumi`
command, or an agent in one of your panes, can drive panes and chats while Beekumi runs
(terminals also with the window closed; chats need it open, and `list` names those out of reach):

```sh
beekumi list                        # id, kind (terminal, chat), title, workspace, account, state
beekumi send alpha "fix the failing test"
beekumi wait alpha --until idle     # also: running, blocked (asking for approval), exited
beekumi read alpha --lines 50
beekumi new --chat "plan the API"   # a chat with its first message; prints its id
beekumi read planner --last 1       # a chat's last message, text only
beekumi new --account work --cwd ~/proj/api -- --model opus
beekumi split alpha                 # beside alpha, same account and folder
beekumi attach alpha                # the pane in this terminal; Ctrl+] leaves it running
beekumi stop                        # stop every agent
```

Every command but `attach` takes `--json`; `beekumi help` lists the exit codes. A chat keeps
its id when it continues as another account or CLI. Tools are allowed by you, in the window.

Name a pane by its id or its title. Inside a pane, `$BEEKUMI_PANE` holds its own id, so an
agent can split itself or prompt another pane. `attach` works over ssh with `ssh -t`.
`new` and `split` need the window open. The command is the app's own binary: `beekumi` on
Linux packages, the AppImage itself, or `/Applications/Beekumi.app/Contents/MacOS/Beekumi`
on macOS. On Windows a shell doesn't wait for it by itself: `beekumi … | Out-Host` in
PowerShell, `start /wait beekumi …` at cmd.exe's prompt.

## A team with a coordinator

On a project's page, **Team → an agent's menu → Make coordinator**. **Start team** then asks for a
goal and names the accounts it will use. The coordinator gives tasks to the other agents, each on its
own branch, with `beekumi team`; only its own chat can, also with Command line off. The page shows
every task's state, **Stop all** ends everyone, and a branch is merged only when you press **Merge…**.

## Machines

A project can run its panes on another computer: add it under **Settings → Machines and CLI** (an
ssh host from `~/.ssh/config`, or `user@host`; **Test** checks it), then pick it under
**Runs on** when you create the project, or right-click an empty project → **Run on …**. Panes start there with that computer's `claude` (or other CLI),
folders and account logins; the sidebar shows the machine's name next to the project.

- The other computer runs Linux and lets ssh log in without a password prompt (a key or an
  agent). Beekumi copies its small background program there once per version; on other systems
  it needs Beekumi installed, with `beekumi` on PATH. Nothing listens on the network.
- Agents there keep running when the connection drops or Beekumi quits, even with **Stop
  agents and quit**. A disconnected pane says so; **Restart** reconnects and shows it again.
- Account names and folders are shared with this computer, but logins are the other
  computer's own: sign in once in a pane there.

## Shortcuts

| Action                              | Keys                 |
| ----------------------------------- | -------------------- |
| Search panes and commands           | `Ctrl+Shift+P`       |
| New chat / pane                     | `Ctrl+Shift+N`       |
| Close pane                          | `Ctrl+Shift+W`       |
| Zoom pane / back to grid            | `Ctrl+Shift+Z`       |
| Move focus left / up / right / down | `Ctrl+Alt+Arrow`     |
| Switch project                      | `Ctrl+Shift+1` … `9` |
| Show / hide the git changes         | `Ctrl+Shift+D`       |
| New line in claude                  | `Shift+Enter`        |
| Zoom the whole app in / out         | `Ctrl+=` / `Ctrl+-`  |
| Reset the zoom                      | `Ctrl+0`             |
| Copy / paste in a terminal          | `Ctrl+Shift+C` / `V` |
| Paste an image (screenshot)         | `Ctrl+V`             |
| All shortcuts                       | `Ctrl+Shift+/`       |
| Close a dialog                      | `Esc`                |

Every other key, including `Ctrl+C`, `Esc` and the arrow keys, goes to the terminal.

**Settings → Keyboard** rebinds search, new pane, close pane, zoom, git changes and
the shortcuts sheet: press **Change**, then the new chord. It needs `Ctrl` (`⌘` on macOS) with
Shift or Alt, so plain `Ctrl` chords stay with the terminal; chords already in use (focus
arrows, project digits, copy/paste, claude's undo) are refused.

## Configuration

Settings, accounts and projects live in `config.json` (see
[Platform notes](#platform-notes) for the path). Changes are saved automatically. If the file is ever
unreadable, Beekumi moves it to `config.bad-<timestamp>.json` and starts fresh. Beekumi
never saves terminal content.

**Settings** covers, among others:

- the `claude` binary: auto-detected from `PATH`, with an optional override; the other CLIs
  are taken from `PATH` unless you set a path under **Agent CLIs**
- the default account and the default working directory
- one set of instructions and skills for all accounts of a provider, or one each
- the shell plain shell panes run (automatic, any detected shell, or a custom path)
- desktop notifications for panes that finish or need approval
- theme (thirteen built in, made in the editor (**Customize…**), installed from the community gallery (**Browse community…**), or your own JSON files in `~/.beekumi/themes`, see [THEMES.md](THEMES.md)), following the OS light/dark setting, accent color and terminal color palette
- the terminal font and size
- chat defaults: chat or terminal for new panes, model, effort, mode
- the interface size
- updates: a check against GitHub releases, a desktop notification once per new version, and
  **Download** → **Restart now** to install it; About
  keeps the release notes of each version

## Mods

claude mods (plugins that change claude's own screen: side panes, a band above the prompt,
status lines, toasts, commands) run inside each pane. **Settings → Claude mods** covers the
rest:

- **Installed**: one list for all your claude accounts, read from each account's own
  `claude plugin list`. A switch enables or disables a mod in every account that has it;
  **Add to all accounts** appears where some lack it. **Update** and **Uninstall** (asks
  twice) do the same for every account. Click a mod's name to open its repository.
- **Browse**: search everything the marketplaces offer (a few thousand mods and plugins) and
  install one with a click, for every claude account at once. An account that lacks the mod's
  marketplace gets it added first. A mod runs as you: install the ones you trust.
  Pick **claudemod.com** to see the mods that community list offers instead; installing one
  adds its GitHub repository as a marketplace, and every mod of that repository is listed. A mod there that is a bare plugin (no
  marketplace file) has **Download** instead: it is cloned into `~/.beekumi/mods/<name>` and
  added to your mod folders, where **Update** pulls its newest version. The catalog merges the marketplaces of all your claude accounts.
- **Marketplaces**: see where Browse finds mods, add one (`owner/repo` or an https address) to
  every account, or remove one from all of them.
- **Mod folders**: add the folder of a mod you are building; every claude pane in every
  account loads it (`CLAUDE_CODE_PLUGIN_DIRS`) and claude reloads it when its files change.
- **Draw panes with the GPU**: keeps mods that animate smooth. Off by default.
- A side pane a mod opens by itself needs 110 columns: zoom the pane or shrink the text.
- Text a mod copies lands on your clipboard. A mod's notification becomes a desktop
  notification once `preferredNotifChannel` in claude's settings is `ghostty`, `iterm2` or
  `kitty`. Pictures a mod draws show as their text description.
- Restart claude panes after changing mods or folders.

## Privacy and security

- **Usage statistics, and you can turn them off.** Signed in to your Beekumi account, the
  app sends the hours it was open each day and how often features, CLIs and screens were used
  (counters such as `cli.claude` or `feature.chat.send`) plus how many agent accounts you have
  per CLI. Never prompts, code, file paths, terminal output or error messages. Turn it off under
  **Settings → Data and storage → Share usage statistics**: nothing is recorded or sent then.
- **Little else on the network.** Besides your Beekumi account, the only network activity is opening links you click, in your browser
  (http and https only), the optional release check, which you can turn off, and the
  claudemod.com mod list, read from that site and from GitHub only when you pick it under
  **Claude mods → Browse**. Git pushes, mod downloads (`git clone` from GitHub) and mod installs run
  only when you click them.
- **A native app.** The window is drawn natively in Rust (GPUI); no web page runs the app. Only
  the preview pane shows a web page, and only from this computer (see below).
- **Background agents stay local.** The window talks to the background process over a Unix
  socket in a folder only you can open (`$XDG_RUNTIME_DIR`, or your temp folder on macOS), or
  a named pipe on Windows, and every connection must present a random token kept in a file
  only you can read. There is no network listener. The `beekumi` command is refused until
  you turn on **Settings → Machines and CLI → Command line**. Other machines are reached only through your own
  `ssh`.
- **Account folders are off-limits.** Sharing instructions is the only time Beekumi writes
  into account config dirs, and it only places links and renames what was in the way. It never
  reads the files. Logins (`.credentials.json`, `.claude.json`) are never linked.
- **MCP servers go through each CLI.** **Settings → MCP servers** lists, adds and removes servers
  with each account's own `claude mcp`, `codex mcp` or `agy mcp` command; Beekumi does not
  open their config files. Env and header values you type are handed to that command once and
  are never shown or logged (the list shows their names only). CLIs without a checked `mcp`
  command (Gemini, Cursor, Copilot, opencode) are left out rather than edited directly.
- **Mods go through claude.** The Mods screen runs each account's own `claude plugin` command
  to list, install and switch mods and to add a marketplace; Beekumi does not open the plugin files. A pane's program can put
  text on the clipboard but can never read it back.
- **Previews stay local.** A preview pane only loads addresses on this computer (localhost),
  in its own sandboxed session with no access to the app; other links open in your browser.
- **Pasted images stay local.** They are written to your temp folder (owner-only permissions)
  and deleted after a day; only the CLI you paste them into reads them.
- **Guarded deletes.** Deleting an account's config dir is opt-in, needs confirmation, and only
  works on the folder that account points to inside your home directory.

## Platform notes

- **macOS: first launch.** The app is ad-hoc signed but not notarized (no Apple Developer ID
  yet), so Gatekeeper stops the first launch. Right-click **Beekumi** in Applications →
  **Open** → **Open**, or run `xattr -dr com.apple.quarantine /Applications/Beekumi.app`.
  Later versions install from inside the app.
- **macOS: keys.** App shortcuts use ⌘ where Linux and Windows use Ctrl (⌘⇧N new pane, ⌘⇧P
  search, ⌘⌥ + arrows to move focus, ⌘= / ⌘- for text size); ⌘C / ⌘V copy and paste in panes.
  Every Ctrl key goes to the terminal, so Ctrl+C, Ctrl+R and Ctrl+_ reach `claude` as usual.
  `claude` from Homebrew (`/opt/homebrew/bin`) or the native installer is found even when
  Beekumi is opened from the Dock.
- **Hyprland, sway, i3 and other tiling compositors.** Beekumi detects them. The title bar
  then only has a close button, since the compositor owns sizing and there is no minimize, and
  the minimum window size drops to 640×420 so the window fits a tile. It runs as a native
  Wayland client with the app id `beekumi`, for window rules such as:
  ```ini
  windowrulev2 = workspace 3, class:^(beekumi)$
  ```
- **Started from a launcher.** A Hyprland `exec`, a `.desktop` entry or a dock often starts apps
  without your shell's `PATH`. Beekumi then asks your login shell for it once at startup
  (like VS Code does), so `claude`, `node` and the tools `claude` runs are found. Your shell rc
  can check `BEEKUMI_RESOLVING_ENVIRONMENT=1` to skip slow setup during that call.
- **AppImage.** It needs FUSE 2 (`libfuse2t64` on Ubuntu 24.04, `libfuse2` on Debian/Kali,
  `fuse-libs` on Fedora, `fuse2` on Arch); the `.deb`, `.rpm` and pacman packages don't.
- **Windows.** Plain shell panes use PowerShell 7 (`pwsh`), then Windows PowerShell, then
  `cmd`. The native caption buttons (with snap layouts) sit on the title bar. An npm-installed
  `claude` (`claude.cmd`) runs through `cmd.exe`, so launch args containing `& | < > ^ % "` are
  refused; the native `claude.exe` has no such limit.
- **Where files live.** Config is in `~/.config/beekumi/config.json` on Linux,
  `~/Library/Application Support/beekumi/config.json` on macOS and
  `%APPDATA%\beekumi\config.json` on Windows. Account folders default to
  `~/.beekumi/accounts/` (`%USERPROFILE%\.beekumi\accounts\` on Windows).
- **Coming from Wraithgrid.** That was the app's name until December 2026. Your files stay in the
  `wraithgrid` and `~/.wraithgrid` folders they are in, and Beekumi uses them there: git worktrees
  and sign-ins are tied to their path. The `wraithgrid` command, `wraithgrid://` links and
  `WRAITHGRID_*` variables keep working.
