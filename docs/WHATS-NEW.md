# What's new in 2.20.0: Wraithgrid is now Beekumi, with a new look and chats that keep running

*v2.20.0 · 2026-12-26*

On a Mac with Wraithgrid 2.12 or older: that version can't update itself. Quit it, delete Wraithgrid from Applications, then download this version below and open it. From then on it updates itself.

Wraithgrid has a new name, Beekumi, and a new look. It is the same app: your projects, chats, accounts and settings stay as they are. Files named Wraithgrid below are the same downloads, there so that installed copies can update.

| New | What it does |
|---|---|
| New name | Wraithgrid is now Beekumi, with a new logo. It is the same app: your projects, chats, accounts and settings stay where they are, and the `wraithgrid` command and `wraithgrid://` links keep working |
| New look | A slim icon rail, a calmer project list, and a status line with every account's limits. New, sharper icons, and buttons that respond smoothly |
| Sign in and register | New screens with a Beekumi that watches what you type and looks away from your password. A mistake is explained under the field it is in, and a new password shows how many characters it still needs |
| Free and open source | Your Beekumi account no longer shows a plan: everything in Beekumi is free. Your agents' own plans (Claude Max, ChatGPT Plus…) still show beside those accounts |
| Chat or CLI | New chat asks how to open: as a chat, or as the CLI itself (Claude CLI, Codex CLI…) in a terminal tab. Claude and Codex conversations can move between the two from the tab's ⋯ menu. Settings → Chat sets the default |
| Tabs | Every place in the grid holds several chats and terminals as tabs. Drag a tab to another place, or to a side to split it. Your saved layouts open as they were |
| Tool panel | Files, changes, history, pull request and tasks share one panel at the right (Ctrl+Shift+D) |
| Plugins | Add commands, panels and themes to Beekumi from Settings → Plugins. Each runs in a sandbox and asks before it reads a chat or file or uses the network; none can reach your accounts or sign-ins. Mods for claude's own screen are now under Claude mods |
| Your language | Khmer, Portuguese (Brazil) and Indonesian cover the whole app, errors and notifications included. They are Beta: tell us what reads wrong. Settings → General → Language |
| Small windows | Beekumi fits a window 420 pixels wide: the project list opens from a Menu button |
| Calmer chats | Answers read as text, with what the agent did in short lines you can open. The message box is simpler and the account is still one click away |
| Fonts and contrast | Choose the interface font, the code font and the contrast in Settings → Appearance |
| Qwen Code | Add Qwen Code accounts, each with its own sign-in, and use them in chats and terminal panes |
| Formatted messages | Messages you send show bold, lists, quotes, links and code blocks like the answers do; the agent still gets exactly what you typed |
| Allow what Antigravity skipped | When Antigravity skips something it couldn't ask about, a card lets you allow exactly that and try again, or give full access, for that chat only |
| Missing CLIs | Add account tells you when a CLI isn't installed, with the command to install it, and carries on once it's there |
| Sidebar cards | Every chat is a calm two-line card, joined to its project by a thin line: its name and state, then its provider and branch. The one you have open stands out, and a chat that needs you says so. The List and Compact styles are gone |
| Voice typing | Ready without asking: the speech model (190 MB, once) downloads by itself in the background after you install or update |
| Message box | It opens and folds smoothly as you move between chats, and its buttons stay in place |
| Mac menu bar | Beekumi, Edit and Window menus, with ⌘Q, ⌘H, ⌘M and ⌃⌘F |
| Pull requests | Send failing checks and review comments to your agent, answer and resolve threads, and merge, all from the Pull request tab |
| Jobs that start themselves | A scheduled job can start when a pull request opens, a check fails, an issue opens or gets a label, or a webhook on this computer calls |
| Linear and Jira | Connect them in Settings → Integrations, then start a chat from an issue, on its own branch if you like |
| Agents in the preview | Let your agent try the app it builds: open Preview and turn on Agent. You see each step and can pause it or take over |
| Preview on Wayland | The preview page now shows on Wayland, in a window of its own |
| Gemini, opencode and Copilot chats | They open as chats like Claude and Codex, and a conversation can be handed between them. Cursor can too: Settings → Agent CLIs |
| Files | Open, read and edit your project's files without leaving Beekumi, each with the icon of its kind. If the agent changed a file meanwhile, you choose what to keep |
| Team coordinator | Give your team a goal: a coordinator shares out the work between your agents, and you approve the merges |
| Telegram and Slack | Message your own bot and a chat here answers (Settings → Bots). Only people you allow are heard. Messages pass through Telegram's or Slack's servers and are not end-to-end encrypted |
| Computer use (experimental) | Let an agent use another app: you allow each one, see every action, and Ctrl+Alt+Esc stops it. Linux with X11 only for now |
| Chats keep running | Close Beekumi in the middle of an answer: the agent finishes, and the whole answer is there when you return. If it has to ask you something, it waits. After this update, choose Stop agents and quit once if terminals are still running |
| Comments on changes | Comment on lines of a diff, then send all comments to a chat in one message |
| Drafted commit messages | Let an agent write the commit message or the pull request text. Files that may hold secrets are never sent, and your own words are kept |
| Several windows | Open a project or a chat in a window of its own, for example on a second monitor. The agent keeps working while it moves, and all windows come back at the next start |
| Search every chat | Find what was said in any chat, in all projects, with Ctrl+Shift+H (⌘⇧H on a Mac) |
| Saved prompts and commands | Save them once, for one project or all, and use them in any chat or terminal: from `/`, the palette or the bookmark by the message box |
| Command line for chats | `beekumi list`, `send`, `read` and `wait` reach chats too, and `beekumi new --chat "…"` starts one (Settings → Machines and CLI) |

| Fix | What changed |
|---|---|
| Stop in Antigravity chats | Stop now really ends Antigravity and the commands it started, and your next message carries on the same conversation |
| Pasted images | Every kind of image can go into a chat, also Windows and Mac screenshots that said "Only PNG, JPEG, GIF and WebP", SVG, and image files you copied in your file manager. HEIC and AVIF files work on a Mac, elsewhere with ImageMagick installed |
| Queued messages | Messages waiting when you press Stop, rewind or start a new conversation stay there for you to send or cancel; they never go out by themselves |
| Mac Dock icon | Clicking it opens the window again after you closed it with agents still running |
| Windows taskbar | One Beekumi icon instead of two. If you had pinned the second one, unpin it once |
| Windows console windows | Adding an account or opening a chat no longer flashes a terminal window |
| Long file mentions | A long @ path wraps inside your message instead of being cut off |
| Sidebar highlight | A chat you switched away from no longer stays highlighted |
| Updates on Fedora 43 and later | From this version on, updates install inside the app again. To get this one, run `sudo rpm -U --nosignature` on the downloaded .rpm |

---

# What's new in 2.19.0: every 2.16 feature back, and Mac window buttons

*v2.19.0 · 2026-12-15*

On a Mac with Wraithgrid 2.12 or older: that version can't update itself. Quit it, delete Wraithgrid from Applications, then download this version below and open it. From then on it updates itself.

This version brings back the last of the 2.16 features the native app was missing, from the message box to Race and Annotate, and fixes menus and tooltips that ran off the window. Your projects, chats, accounts and settings stay as they are.

| New | What it does |
|---|---|
| Message box | Drop files anywhere in a chat, a one-line box in panes you aren't typing in, long model lists grouped by family with "Send to several models…", and a message sent while the agent works follows Settings → Chat |
| First screen | Press ↓ to walk the suggestions with the keyboard; short and narrow panes fit them, and a CLI that won't start offers to choose its path or try again |
| Screen readers | Screen readers hear when a chat starts, finishes or needs you, and new messages; answers appear smoothly a word at a time |
| Race | Pick the mode for every runner and a model per runner; the Race page shows each runner's changes as file diffs you can open and close |
| Annotate | A note card right next to the element you clicked, and Attach or Send to chat include a screenshot with your numbered notes |
| Add account | Sign in right inside Add account; the account is named from your login's email and you're told when another account already uses that login |
| Profile photo | Drag, zoom and position your photo in the circle, or drop an image on the photo row |
| Undo | Undo now also brings back a closed chat, a deleted scheduled job or a canceled queued message |
| Clone links | "Open in Wraithgrid" links work again: New project opens with the repository, branch and question filled in, and the question waits in the first chat's box for you to send |
| Settings | Dropdowns work from the keyboard, a narrow window gets a page picker, Model lists your account's own models, and Read aloud lets you pick one of your computer's voices |
| Usage and About | Usage tables sort by any column and the chart shows each day's cost on hover; About shows the download size as it comes in and keeps the version list in view |
| Layout | A narrow window makes room like 2.16, a lone chat folds its layout buttons into one Layout menu, and panes can be separate cards (Appearance → Panes) |
| Sidebar | Usage follows the chat you point at or work in and can show what's left; the branch picker opens right where you clicked |

| Fix | What changed |
|---|---|
| Mac window buttons | The red, yellow and green buttons are back at the top left of the window: close, minimize and full screen work as usual |
| Menus in a new chat | The @ and / menus open below the message box when there's more room there, so nothing runs off the top of the window |
| Tooltips | Long tooltips, such as a step's whole command, wrap and stay inside the window |
| View diff | "View diff" under an answer, and any file in its list, opens the Changes panel on that turn again |
| Diff colors | Blue and orange diffs apply everywhere a diff shows |
| Looks like 2.16 | The Switch account dialog, Scheduled jobs, New project, Accounts, Mods, Team, Settings rows, community themes, Running and Rewind match 2.16 again |

---

# What's new in 2.18.0: project memory, project actions, and a tray on every computer

*v2.18.0 · 2026-12-14*

On a Mac with Wraithgrid 2.12 or older: that version can't update itself. Quit it, delete Wraithgrid from Applications, then download this version below and open it. From then on it updates itself.

Wraithgrid now remembers what each project taught it, runs your project actions from anywhere, and brings back the 2.16 features the native app was still missing. Your projects, chats, accounts and settings stay as they are.

| New | What it does |
|---|---|
| Project memory | Remember a reply, type `/remember`, or "Save what this chat learned", and every new chat in that folder starts with those notes. See and edit them on the project page. Settings → Chat turns it off |
| Context meter | Under the message box: how full the chat's context is, amber from 60%, red from 85%, with "Start fresh with memory" to carry on in a new chat |
| Project actions | An Actions button in the top bar and a lone chat's header, an Actions section in the project's menu, and "Run action" rows in the command palette |
| Side chats in full | Side chats show full tool cards, let you answer the agent's questions, and have Stop (Esc), image paste and the Working animation |
| Terminal | Click links, programs can copy and send notifications, mouse-driven programs work, right-click selects a word, and the line height, scrollback, cursor, copy-on-select and bell settings apply |
| Tray everywhere | The tray icon now works on macOS and Windows, Start in tray works, and clicking a notification takes you to that chat |
| Web access approvals | Paired browsers can answer tool approvals, for every tool or only file reads and edits (off unless you turn it on). Pairing a browser opens a dialog with the link to open or copy |
| Notes from Wraithgrid | A bar tells you when your version is no longer supported, team notes show in the corner, and the update bar says what the new version brings |
| Keyboard | Tab reaches everything in the sidebar and the bars with a clear focus ring; F6 and Shift+F6 jump between the sidebar, the chat, Changes and the terminal |
| Save as PDF or Word | Save an answer, a plan or a whole chat as a PDF or Word file, made on your computer |
| More from 2.16 | In-app notes in the corner, a project switcher, a 3×2 grid, a resizable terminal drawer, message times, step details with times and exit codes, signed-in devices in Profile, the redesigned account picker, Send feedback with files, and moving projects by dragging |

| Fix | What changed |
|---|---|
| Sign-in screen | You can move and close the window while signed out, and the code boxes work like before: click any box, use the arrows, fix a digit in place |
| Tool call settings | Thinking, Tool calls and Tool calls shown shape the chat again, and PageUp, PageDown, Home and End scroll it |
| Worktrees and accounts | New worktrees, races and teams use the worktree folder from Settings, and New chat remembers the account you used last |
| Terminals feel instant | Keys echo without waiting, and Ctrl+C stops a flood of output at once |
| Images in chats | Up to 20 images or files per message; big images are scaled down before they are sent |
| Looks like 2.16 | Long messages wrap, folds open and close smoothly, the selection bar, question card, menus, dialogs and pages match 2.16 again |
| Mac updates | A Mac updates in place, and a copy run from the disk image offers to move itself to Applications |

---

# What's new in 2.17.0: a native Wraithgrid, smooth in long chats

*v2.17.0 · 2026-12-14*

On a Mac with Wraithgrid 2.12 or older: that version can't update itself. Quit it, delete Wraithgrid from Applications, then download this version below and open it. From then on it updates itself.

Wraithgrid is now a native app: the window, the chats and every page are drawn by Wraithgrid itself instead of a web page inside it. It looks and works like 2.16 and stays smooth in long chats. It updates in place over 2.16, and your projects, chats, accounts, themes and settings stay as they are.

| New | What it does |
|---|---|
| Native and fast | Long chats only draw what is on screen, so a chat with a thousand steps opens and scrolls as quickly as an empty one, and switching panes no longer waits |
| Smooth scrolling | A mouse wheel notch glides instead of jumping, and the chat follows the answer again once you are back at the end |
| Same look | The same sidebar, panes, dialogs, Settings, Changes panel and pages as 2.16, with the same fonts, icons and animations; Settings → Animations still makes them faster, reduced or off |
| Everything from 2.16 | Race this prompt, Rewind, preview Annotate, fork and side chats, Read aloud, notification sounds, voice typing, web access, pull requests and issues, Running and Usage pages, scheduled runs |

---

# What's new in 2.16.0: update alerts, a Running page, and pull requests from the app

*v2.16.0 · 2026-12-10*

On a Mac with Wraithgrid 2.12 or older: that version can't update itself. Quit it, delete Wraithgrid from Applications, then download this version below and open it. From then on it updates itself.

Wraithgrid now tells you about a new version while it is open, chats get a page that shows everything running, and the Changes panel makes pull requests and reads issues. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| Update alerts while it runs | Wraithgrid looks for a new version every 30 minutes and when you come back to the window. A plain bar at the top says "Wraithgrid X is ready" with Update now, What's new and Later, and a desktop notification says so once. Notes from Wraithgrid show the same way. Settings → Updates and about → Update alerts: bar and notification, bar only, or off |
| Running page | Every chat, side chat, terminal and dev server that runs now, with Stop, Stop idle and Stop all. Click a row to see what runs there without leaving the page |
| Sidebar styles | List, Cards or Compact, in Settings → Appearance → Sidebar |
| Pull requests and issues | The Changes panel makes a pull request (title, description, base, Draft; it pushes first), shows its checks, reviews and comments, and lists issues you can start a chat from |
| Changes from any point | See uncommitted changes, the last turn, the whole branch or one commit, side by side or in one column |
| Pinned, settled and snoozed chats | Pin the chats you keep going back to; settle a finished one or snooze it until later, with Undo |
| Fork, side chats and Read aloud | Fork a chat from any reply, ask a quick question in a side chat without disturbing the main one, and have an answer read aloud |
| Find in chat | Ctrl+F (⌘F) finds words in a chat, Enter jumps to the next |
| Plan card | A plan the agent proposes shows as a card you can copy, save, approve or keep refining |
| Files changed after a turn | "3 files changed +40 −12" under a turn that edited files; click a file to see its diff |
| Terminal under a chat | Ctrl+` opens a terminal in the chat's folder below it; hiding it keeps the shell |
| Carbon themes | Carbon and Carbon Light, the new default for new installs, and an optional centered chat layout |
| Your own shortcuts | Settings → Keyboard lists every command; record a new key for any of them, or reset it |
| More settings | Order of projects and chats, a 12- or 24-hour clock, the quit key, chat width, code font, tool calls shown, extra arguments per agent, how often Wraithgrid works in the background, and more |
| Sessions from your agents | A project's page lists the conversations your agents kept for its folders and reopens them as chats |
| Usage totals | Totals for 24 hours, 7, 30 and 90 days, per account and model |
| Drafts and a stash | An unsent message stays with its chat across restarts; Ctrl+S puts a prompt aside for later |

| Fix | What changed |
|---|---|
| Easier to read | Text, hints and focus rings keep a readable contrast in every theme, and buttons are easier to hit |
| Plan files in the Files row | The agent's own plan file no longer counts as a file the turn changed |
| Waiting chats | A chat waiting for you now says "needs you" everywhere, the same in the sidebar and on the Running page |
| Small layout fixes | Side chats, split diffs, the branch and snooze menus and the keyboard page no longer cut off or misalign |

---

# What's new in 2.15.0: steps on a timeline, a Warm sound, and no more stuck Thinking

*v2.15.0 · 2026-12-05*

A chat's steps now run down a thin timeline while the agent works, notifications have a soft new sound you can hear, and a few things that read wrong now read right. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| Steps on a timeline | While an agent works, its steps sit on a thin line with a dot each: grey when done, red when a step failed, amber when it waits for you, blinking green while it runs. Working sits at the end of the line, and a running command shows under its description |
| Warm notification sound | A soft, rounded sound, now the default: rising when a chat is done, two taps when one needs you, falling when an account nears its limit. Pick Warm, Soft, Chime or None and set the volume in Settings → Notifications |
| Hear it while you work in Wraithgrid | The sound plays even with Wraithgrid in front, for chats you aren't looking at. "Only when the window is in the background" now applies to the popups only |

| Fix | What changed |
|---|---|
| Stuck on Thinking | A message sent while the agent was working could leave the chat on Thinking after the answer was done. It now goes back to ready |
| Numbered lists inside lists | A numbered list under a step went on counting from the main list (3, 4…). It now starts at 1, and the main list carries on |
| Reset dates | A limit that resets more than a day away now says the date, "resets 06 Dec at 02:59 PM", instead of only the weekday |

---

# What's new in 2.14.0: usage statistics you can turn off, and Antigravity accounts

*v2.14.0 · 2026-12-05*

Wraithgrid now tells us how long it is open each day and which features get used, so we can see what to improve. It sends counts only: never your prompts, code, file names or terminal output, and you can turn it off in Settings. Adding an Antigravity account no longer stops at the name. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| Share usage statistics | Settings → Data and storage → Share usage statistics, on by default. While signed in, it sends the time Wraithgrid was open each day, how often it started, how many accounts of each provider you have, and counts of the agents, features, screens and errors you used. Turn it off and nothing is recorded or sent |

| Fix | What changed |
|---|---|
| Adding an Antigravity account | Add account for Antigravity, Gemini, Cursor, Copilot and opencode stopped at "Enter a name." The name now starts as the provider's, for example Antigravity, and you can change it |

---

# What's new in 2.13.0: chats name themselves, voice typing like a mic, and Mac updates

*v2.13.0 · 2026-12-05*

New chats get their name from the answer, the message box learns undo and Claude-style voice typing, and a chat keeps following the answer while it streams. On macOS, Wraithgrid can now update itself from About, like on Windows and Linux; this first time, download 2.13.0 yourself. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| Chats name themselves from the answer | A new chat takes a short name from the AI's first reply instead of your first message. A name you gave it yourself is kept |
| Reply quotes as cards | Text you reply to shows as a small "Selection" card in the message box, and above your message once sent; your message shows only what you typed |
| Voice typing like a mic | The mic turns the message box into a waveform with a timer, ✕ and ✓. The words go in once, on ✓, and are never sent by themselves. Ctrl+Shift+M (⌘⇧M) starts and finishes |
| Undo and redo in the message box | Ctrl+Z undoes, Ctrl+Shift+Z or Ctrl+Y redoes (⌘Z / ⌘⇧Z on a Mac): a word at a time, and a pasted text, a picked command or a sent message in one step |
| Smooth Jump to latest | The ↓ button glides to the newest message, even while an answer is still coming in |
| Mac updates itself | On macOS, Download and Restart now in About install the new version in place. In a shared Applications folder your password is asked once |

| Fix | What changed |
|---|---|
| The chat stopped following the answer | While an answer streamed, the view could stop at the old bottom on zoomed screens. Only your own scrolling up stops it now |

---

# What's new in 2.12.0: smooth long chats, and /new keeps your history

*v2.12.0 · 2026-12-04*

Long chats and working agents no longer keep a processor core busy, and starting a new conversation no longer throws the old one away. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| /new keeps the old conversation | `/new`, `/clear` and New conversation put the chat you had in the project's History, where it reopens with its messages. An empty chat adds nothing |
| Lighter while an agent works | The moving logo and the Working line look the same but cost a fraction of what they did, most of all on computers where the window is drawn without the graphics card |
| Smoother streaming | Answers appear in steady steps instead of on every frame, and new words fade in without a blur |
| Chats you left cost nothing | A chat out of sight for 30 seconds lets go of its older messages; it shows its newest ones at once when you come back |

| Fix | What changed |
|---|---|
| A chat stayed on Thinking for hours | When an agent's own background helpers finished, the chat waited for a turn that never came. It now only waits for its own tasks |
| Streaming forced a full layout per word | Following the newest text no longer measures the whole chat on every update |
| /new during an answer | It asks you to stop the answer first, instead of losing it |

---

## Previously, in 2.11.0: steps you can read at a glance

*v2.11.0 · 2026-12-01*

What an agent does in a chat is now short and quiet: steps are easy to read, and a finished run folds to one line. The sidebar's usage follows the chat you are on. To keep every step in view, set Settings → Chat → Tool calls to Open. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| Finished steps fold to one line | `Ran 7 commands, read 1 file, 1 failed`. Click it to see every step. While the agent works, the last three stay in view. Edited files and task lists stay visible |
| Cleaner steps | No repeated folder in front of commands, no ticks. Only what went wrong is marked, with its exit code and the line that says why |
| Times and changed lines | A step says how long it took from 2 seconds, and an edit how many lines it added and removed |
| A whole step, with Copy | Open a step for its command and output together, and copy both |
| Nothing moves while you read | Steps don't fold while you are further up in the chat |
| Usage follows your chat | The sidebar shows the usage of the chat under your mouse, or the one you have open |

| Fix | What changed |
|---|---|
| Search showed a folder for every project | Search and Switch project show each project's own icon |
| A step from a stopped turn showed as running again | Only steps of the turn that is running do |
| Codex failures lost their exit code | The code is kept with the output |

---

## Previously, in 2.10.0: a better first chat and fast long ones

*v2.10.0 · 2026-12-01*

A new chat now starts from what is in its folder, long conversations open and switch right away, and you can arrange your projects by hand. Your projects, chats and accounts stay as they are.

| New | What it does |
|---|---|
| A new first screen | The message box is near the top, with rows from the folder itself: its repositories, or your uncommitted files and latest commits, and earlier chats |
| Work in one of the repositories | In a folder of repositories, click one and the chat moves there before its first message. Click the folder over the box to go back |
| Starters only fill the box | A starter, Review, Commit or a file adds to your message and never sends it. What you typed is never replaced |
| A worktree when another agent is there | If another chat is working in the same folder, one click gives this chat its own worktree, made when you send |
| What to do at a limit or a failed start | The first screen says what happened and offers the next step. Your draft stays |
| Drag projects | Hold a project in the sidebar and drag it anywhere in the list. Also in its menu, or with Alt+↑ and Alt+↓ |
| Jump to latest | A labeled button, in every pane, that says New messages when something arrived while you read further up |

| Fix | What changed |
|---|---|
| Switching to a long chat lagged | Long chats switch about as fast as short ones, and open with their newest messages first |
| The jump arrow showed with nothing to jump to | It shows only when the newest message is out of view |
| A tap, or a key that scrolled nothing, stopped the chat from following | Only a real scroll up does |

---

## Previously, in 2.9.0: a new look, your profile and feedback

*v2.9.0 · 2026-11-30*

Wraithgrid looks and feels new: one calm sheet instead of boxes, softer controls and three new themes. Settings are sorted into pages you can search, you can set a profile photo, and send feedback from the app. Your theme, projects, chats and accounts stay as they are; new installs start on Graphite.

| New | What it does |
|---|---|
| A new look | One sheet split by thin lines, soft buttons and fields, a roomier sidebar and message box, plain scrollbars. The Working animation is the same |
| Graphite, Iris and Sand | Three new themes, dark and light, in Settings → Appearance |
| Settings you can search | Pages in groups, a search over all of them, and export, import or reset of your settings |
| Your profile | Edit your name and photo (crop, zoom, drop or pick a picture), and sign out other computers from Settings → Profile |
| Send feedback | From the account menu, search, About or Ctrl+Shift+F, with a rating. A chat that stopped can be reported with its log |
| Choose what to commit | The Changes panel has line numbers, a checkbox per file and discard per file |
| Undo | Closed chats, deleted scheduled chats and canceled queued messages come back with one click |
| 3×2 layout | Six chats side by side |
| Notifications your way | Switch each kind on or off, pick a sound, set quiet hours, warn before a limit |
| More options | Open at login, start in the tray, keep the computer awake, queue messages until a turn ends, voice language, message times, worktree folder, ignore whitespace, terminal cursor, bell and scrollback, beta updates and more |

| Fix | What changed |
|---|---|
| Usage showed "–" for accounts with only a weekly limit | It shows the weekly percent |
| Chat names were cut at 48 characters | New chats keep up to 100 |
| New chats used a default account you had to manage | A new chat takes the project's account, or the one you used last |

---

## Previously, in 2.8.3: no more missing MSVCP140.dll

*v2.8.3 · 2026-11-30*

On some Windows PCs Wraithgrid didn't open and asked for a missing file. This update builds that file in. Linux and macOS work as before.

| Fix | What changed |
|---|---|
| "MSVCP140.dll was not found" on Windows | Wraithgrid no longer needs the Visual C++ Redistributable; you don't have to install it first |

---

## Previously, in 2.8.2: a tidy chat box

*v2.8.2 · 2026-11-30*

The buttons in the chat box were out of place since 2.8.0. This update puts them back, and fixes the preview's Annotate highlight.

| Fix | What changed |
|---|---|
| Race button floating out of line and a too-tall chat box | The chat box's buttons sit in one row again, and the box is its normal height |
| Grey circle behind the Send later clock | Send later looks like the other buttons, also when there is nothing to send yet |
| Annotate's highlight stayed after the pointer left the preview | It goes away when you leave the page, and comes back when you return |

---

## Previously, in 2.8.1: no more empty window

*v2.8.1 · 2026-11-29*

2.8.0 opened to an empty black window in the app. This update fixes it; your projects and chats were never touched.

| Fix | What changed |
|---|---|
| Empty black window after updating to 2.8.0 | Wraithgrid opens normally again, with all of 2.8.0's new features |

---

## Previously, in 2.8.0: race agents, rewind turns, point at the page

*v2.8.0 · 2026-11-29*

Give one task to several agents and keep the best result, rewind a turn when an agent goes the wrong way, click the part of the preview you mean, manage MCP servers for every account in one place, and answer "Allow?" from your phone if you turn that on.

| New | What it does |
|---|---|
| Race this prompt | Give one task to 2–4 agents at once (any mix of CLIs and accounts), each on its own branch. Compare what each one did side by side, diff them against the start or each other, then keep the best: it's merged into your branch, and the others are removed only after you confirm |
| New worktrees are ready to run | A new worktree gets your `.env` files copied, its install command run, and its own `PORT`, so its dev server doesn't clash with the others. Set it up on the project's page |
| Rewind to here | Point at one of your messages and pick Rewind to here: put the files back as they were before it (byte for byte, your branch, staging and stashes left alone), carry on from that message in a new session, or both. It shows which files change first, and warns about files you changed yourself since. Works with every CLI in a git folder; other folders can rewind the conversation only |
| Annotate the preview | Turn on Annotate in the preview's toolbar, hover to see what you're pointing at, click to pin a numbered note and write a comment. Pin as many as you like, edit or remove them, then Send to chat: the chat gets one screenshot with the numbers on it and, for each note, your comment and exactly which element it is. While Annotate is on, clicks don't press buttons or follow links; turn it off and the page works as before |
| Attach to chat in the app | The preview's Attach to chat now sends a screenshot plus the page's console errors and failed requests in the app too (screenshots on Linux for now) |
| MCP servers screen | See every MCP server your Claude, Codex and Antigravity accounts have, in one list, with whether each one is connected. Add a server to several accounts at once (or all of them), and remove it again, from **More → MCP servers** |
| Secrets stay hidden | Environment variables and headers are typed into hidden fields and go straight to each CLI; the list only ever shows their names |
| Project servers | A project's page shows the servers only that project uses (its `.mcp.json`) and lets you add or remove them |
| Tool approvals from the web (opt-in) | Settings → General → Web access → **Allow tool approvals from the web** (off by default). Then the browser shows what this window shows, the tool, its command or diff, the folder and the account, with Allow, Always allow and Deny. You can limit it to file reads and edits, so commands still ask here |
| One answer, logged | Whichever answers first, here or in the browser, wins; the other side says where it was answered. Every answer from the web is written in the chat ("Allowed from web · Pixel 9 · 14:32"). A request over an hour old, or one from before the chat restarted, is answered here only |
| A notification that says you can answer | With notifications on in the web app, a chat that needs approval tells you to allow or deny it there |

| Fix | What changed |
|---|---|
| Notifications showed "Windows PowerShell" | They now show Wraithgrid's name and icon on Windows, Linux and macOS, and clicking one opens that pane |

---

## Previously, in 2.7.1: smooth voice typing

*v2.7.1 · 2026-11-27*

Your words now type out in the message box as you talk, instead of landing a phrase at a time, and the mic has a new look while it listens.

| Fix | What changed |
|---|---|
| Live text jumped in chunks | The words heard are typed out smoothly, character by character, and keep pace with you. The first words show up sooner (about 2 seconds sooner) and new ones follow about every second |

| New | What it does |
|---|---|
| A new listening animation | When you click the mic it turns into a stop button, a ring of light circles it while it listens, a glow behind it follows your voice, and a light sweeps across "Listening…" |

---

## Previously, in 2.7.0: see your words as you speak

*v2.7.0 · 2026-11-27*

Voice typing now writes in the message box while you're still talking, and the mic shows clearly that it's listening.

| New | What it does |
|---|---|
| Live text while you talk | Your words appear in the message box as you say them, at the cursor. Stop, and the final text replaces them; Esc puts the box back the way it was |
| A mic that shows it's listening | The mic pops when you click it and rings ripple out while it listens; a small waveform beside "Listening…" moves with your voice, and the message box glows |

| Fix | What changed |
|---|---|
| Waiting after you stop talking | The text arrives about twice as fast after you stop, and long recordings stay quick |

---

## Previously, in 2.6.1: voice typing fixed

*v2.6.1 · 2026-11-27*

In 2.6.0, clicking the mic closed the app on many computers. Voice typing now works as it should.

| Fix | What changed |
|---|---|
| The app closed when voice typing started | On most laptop and desktop processors, the app quit as soon as you clicked the mic (the speech engine was built for a newer kind of processor). It now runs on any processor from about 2013 on, and an older one gets a message instead |

---

## Previously, in 2.6.0: talk to type

*v2.6.0 · 2026-11-27*

Press the new mic button in the chat box, say what you want, and it's written in the box for you to check and send. It runs on this computer: what you say never leaves it.

| New | What it does |
|---|---|
| Voice typing | The mic button next to Send listens while you talk and writes what you said where the cursor is. Click the mic again or press Enter to finish, Esc to cancel. It never sends by itself |
| Private and offline | Speech is turned into text on this computer by a Whisper model, in the language you speak. The first time, it asks to download the model once (190 MB) |

| Fix | What changed |
|---|---|
| "Offline" on the web while this computer was on | After sleep or a network change, the web app could keep saying this computer was offline. The app now notices a dead connection within about a minute, and reconnects at once when it wakes up or gets back online |

---

## Previously, in 2.5.4: your images on the web

*v2.5.4 · 2026-11-27*

Images you sent in a chat, pasted here or attached in the browser, now show up in the web app's chat too, not just as "1 image". And work left running in the background shows there as well.

| New | What it does |
|---|---|
| See sent images on the web | A message's images show as tiles in the browser, the same thumbnails as here. Tap one to open it full screen; on a computer, the arrow keys move between them |
| Background work on the web | When Claude leaves a command or an agent running after its turn, the browser shows the same "Running in background" box as here, with how long each has been going, and the chat list says "background" |

---

## Previously, in 2.5.3: answer Claude from your phone

*v2.5.3 · 2026-11-27*

Web access at app.wraithgrid.cachewraith.com does more of what this app does: answer Claude's questions, switch the model, send screenshots and photos, and see what each tool call did.

| New | What it does |
|---|---|
| Answer Claude's questions on the web | When Claude asks you something, the browser shows the same question card as here: pick an option (or several), type your own answer, or Skip. Approving other tool calls still happens on this computer only |
| Model, effort and mode on the web | Chips in the browser's message box switch the chat's model, effort and mode, or type `/model`, `/effort` or `/mode`. Full access and Auto can only be picked here |
| Images from the web | Attach, paste or drop images into a message in the browser (a phone photo, a screenshot). Big photos are shrunk before they're sent |
| Tool details on the web | Open a tool call in the browser to see the command it ran, the lines it changed, or its task list |

---

## Previously, in 2.5.2: your icons and commands on the web

*v2.5.2 · 2026-11-26*

Web access at app.wraithgrid.cachewraith.com now shows more of this app: your project icons, and each chat's commands when you type `/`.

| New | What it does |
|---|---|
| Project icons on the web | The icon you picked for a project here shows next to it in the browser too, in the sidebar and in search |
| `/` commands on the web | Type `/` at the start of a message in the browser to list that chat's skills and commands, as in the chat box here. Pick one, add what it needs and send. `/new`, `/stop` and `/search` work there too |

---

## Previously, in 2.5.1: one computer, one entry

*v2.5.1 · 2026-11-26*

Your account now lists each computer once, however many times you sign in on it.

| Fix | What changed |
|---|---|
| The same computer listed again and again | Each sign-in added another copy of this computer to your account, so the web app showed several with the same name, most of them offline. Wraithgrid now remembers this install and keeps one entry for it. Old copies: on app.wraithgrid.cachewraith.com, open Your computers and press **Remove** next to the ones you no longer use |

---

## Previously, in 2.5.0: your projects from a browser

*v2.5.0 · 2026-11-26*

Work on this computer's projects from any browser, your phone included, while Wraithgrid runs here. And a new project can start straight from a Git repository.

| New | What it does |
|---|---|
| Web access | Sign in at app.wraithgrid.cachewraith.com with your Wraithgrid account, then press **Pair** next to this computer. Wraithgrid here asks **Allow a browser to use this computer?** with a 6-digit code: if the browser shows the same code, press Allow. From then on you see your projects and chats live, send messages, start a chat or stop one, from anywhere. End-to-end encrypted: our server passes messages on but can't read them. Tool approvals stay on this computer. Turn it off or remove a browser in Settings → General → Web access |
| Projects from Git | New project → Start from: **A Git repository**. Paste an https:// or SSH address, or GitHub's owner/repo, pick a branch if you like and where to clone it, then **Clone and create**. A folder that already holds that repository is used as it is |
| wraithgrid:// links | A `wraithgrid://clone` link opens New project filled in with its repository. Nothing is cloned until you press Clone and create, and a question in the link waits in the first chat's message box until you press Enter |

| Fix | What changed |
|---|---|
| Asked to sign in again and again | The daily refresh of your sign-in could sign Wraithgrid out (and each new sign-in added another computer to your account). It keeps you signed in now |

---

## Previously, in 2.4.0: your Wraithgrid account

*v2.4.0 · 2026-11-21*

Wraithgrid now has accounts. The first time you open 2.4.0, sign in or create a free account; after that it opens as before, even offline. Your agents keep running while you sign in, and your agent CLI accounts (Claude, Codex, and the rest) stay separate, on your computer.

| New | What it does |
|---|---|
| Sign in | Sign in with your email and password. When the server offers them, Continue with Google or GitHub opens your browser instead. You stay signed in on that computer |
| Create an account | Your name, email and a password, then the 6-digit code we email you. Type it into the boxes or paste it: it confirms on its own. Didn't get it? Send a new one from the same screen |
| Forgot password | Three short steps: your email, the code from the email, then a new password. Your other computers are signed out |
| Your profile in the sidebar | The bottom-left button shows your name and plan. Its menu still picks which agent account new chats use, and has Sign out |
| Account in Settings | Settings → General: change your name or password, or sign out |

---

## Previously, in 2.3.0: a clearer Accounts page, and replies you can see

*v2.3.0 · 2026-11-19*

| New | What it does |
|---|---|
| Accounts page | One list of every account, grouped by your folders (drag a row onto a folder heading to move it), with a Provider column, search, a provider filter, and a details panel for the account you click: name, color, folder, its config folder, Remove |
| Add account | Three short steps: pick the provider, sign in (or reuse the login your terminal already has in `~/.claude` or `~/.codex`, or any folder), then confirm a name filled in from your email. Leaving early adds nothing |
| Reply quotes | A message that replies to part of the chat shows each quote as its own card ("Replying to"), three lines until Show more; **Show in chat** scrolls to where the quote came from. Quoted code shows as code |

---

## Previously, in 2.2.2: window buttons on Windows and macOS

*v2.2.2 · 2026-11-18*

A small fix release.

| Fix | What changed |
|---|---|
| Window buttons | Minimize, maximize and close are back at the end of the top bar on Windows and macOS; since 2.2.0 the window had no buttons there, so it could only be closed from the taskbar or the keyboard |

---

## Previously, in 2.2.1: Windows fixes

*v2.2.1 · 2026-11-17*

A small fix release for Windows.

| Fix | What changed |
|---|---|
| Remove worktree | Removing a Wraithgrid worktree works on Windows again; git could not use the folder path the app gave it |
| Delete account folder | Deleting an account's folder on Windows drops its shared links first, as on Linux and macOS |

---

## Previously, in 2.2.0: the 1.26 look is back

*v2.2.0 · 2026-11-17*

Wraithgrid now draws its window with the same interface as 1.26, on a Rust core: the sidebar, panes, chats, Settings and every screen look and work exactly as they did before 2.0, while terminals, chats, git, usage and updates run in Rust.

| New | What changed |
|---|---|
| 1.26 interface | The window is 1.26's own interface again: chat cards, tool rows, pickers, theme cards, the Changes panel and the usage page, pixel for pixel |
| Terminals | Terminal panes are xterm again, as in 1.26, on the Rust pty host; Nerd Font icons in prompts show without setting a Nerd Font |
| Preview | The web preview runs inside the app on every desktop, Wayland included |

| Fix | What changed |
|---|---|
| Keys in order | Typing fast or pasting into a terminal or chat always arrives in order |
| claude found | Chats and terminals find claude and the other CLIs on your login shell's PATH, also when Wraithgrid starts from a launcher |

---

## Previously, in 2.1.0: 2.0 made right

*v2.1.0 · 2026-11-17*

2.0 left out a lot of what 1.26 did, and some of it was broken. 2.1 brings the chat, the window and Settings back to how 1.26 worked.

| New | What changed |
|---|---|
| Chat as in 1.26 | Tool calls are one-line cards that open on a click; code blocks and answers have Copy; approvals sit above the message box; the `/`, `@` and `$` menus float over it; Esc stops a turn and Send becomes Queue while the agent works. The chat starts when it opens, so models and slash commands are there before your first message |
| Window as in 1.26 | One-pane mode (the pane's header becomes the top row), the 1.26 pane header with state words, thin dividers, real icons, menus you can use with the keyboard, and your plan in the sidebar |
| Settings and Mods | Theme cards, claude and shell detection with Browse…, real switches, colour swatches, a font preview. Mods has Uninstall, Add to all accounts, search, marketplaces and mod folders |
| New pane, New project, palette | Folders are checked as you type and show their git branch; the command palette has its full set of commands again |

| Fix | What changed |
|---|---|
| claude not found | Chats reopened at startup no longer say "claude was not found on PATH" when Wraithgrid starts from a launcher; codex and agy chats find their CLI on PATH too |
| Settings undid changes | Changing a setting no longer reverts zoom, pinned folders or the sidebar changed while Settings was open |
| Full access | Can't be the default for new chats any more; per chat only, with a second click |
| Dialogs and shortcuts | Typing in a dialog stays in it and Esc closes it; shortcuts wait while a dialog is open; top-bar buttons no longer get lost to a window drag; closing a running pane asks first |

---

## Previously, in 2.0.0: rewritten in Rust

*v2.0.0 · 2026-11-16*

| New | What changed |
|---|---|
| Native app | Wraithgrid is now a Rust + GPUI program instead of Electron: faster to start and lighter on memory. Settings, accounts, projects and chats carry over |
| Folder picker | An in-app folder picker for New chat and New project, with pinned and recent folders |
| Attach files | Attach files to a chat with 📎 or by dropping them on the message box |

---

## Previously, in 1.26.0: a branch per pane, Reply to a quote, image preview

*v1.26.0 · 2026-11-05*

| New | What changed |
|---|---|
| Git button | The top bar shows the focused pane's branch and how many files changed, e.g. `main · 3`. Click it for Show changes, Commit, Pull, Push, Switch branch, and a new pane on a branch of its own. Hidden when the pane isn't in a git repository |
| A branch per pane | Run tasks side by side, each pane on its own branch in its own folder (a git worktree): **New pane on a new branch** (a name is ready, press Enter) or **Open a branch in a new pane**, for a local or remote branch. New pane remembers per project whether its panes get their own branch |
| Switching asks first | Switch branch in a folder other panes use now asks: open the branch in a new pane instead, or switch them all |
| Reply to part of a chat | Select text in a chat message and click **Reply** (or Ctrl+Shift+R, ⌘⇧R on a Mac): it is added above the message box as a quote, up to 5, and sent first as a quote before what you type. Works for every chat CLI |
| Preview pasted images | Click an image you pasted into the message box to see it full size before sending; ← → step through several, Esc closes it, your text stays |

| Fix | What changed |
|---|---|
| Clear worktree errors | Opening a branch that is already checked out in another folder says which folder, instead of git's message |

---

## Previously, in 1.25.0: live usage, @ files and asking before a switch

*v1.25.0 · 2026-11-02*

| New | What changed |
|---|---|
| Live usage | Each Claude account's 5-hour and weekly use updates on its own every 2 minutes while Wraithgrid is open, including use from claude.ai or another computer. No chat turn or click needed. The account's own sign-in is used, only with Anthropic; not on macOS yet |
| @ files and folders | Type `@` in a chat to pick a file or folder of the project, like the claude CLI: filter as you type, Enter or Tab inserts its path. Ignored files and `node_modules` are left out |
| Ask before switching account | When a chat reaches its account's limit, it now asks before carrying on as your next account: both accounts with their use, what carries over, Switch or Stay. Settings → Switch account at limit: Ask first, Automatically or Off |
| Account picker by provider | The account picker shows one provider at a time, with Claude, Codex and the others in a column on the left; each account is one line with a usage bar. Tab switches provider; search finds accounts in all of them. Claude's long model list is split into Latest and one tab per family |
| Full access | The "Bypass permissions" mode is now called Full access |

| Fix | What changed |
|---|---|
| Menus off the screen | The account, model, effort and mode menus no longer run past the top of the window with many accounts or when zoomed in (Ctrl+=); the list scrolls inside instead |

---

## Previously, in 1.24.0: a lighter background host, everywhere

*v1.24.0 · 2026-10-27*

| New | What changed |
|---|---|
| A lighter background host | Terminal panes run in a new background host written in Rust, on Windows, macOS and Linux: about 5 MB of memory while idle instead of about 110 MB. Panes keep running after you close the window, as before |
| SSH machines without an install | A Linux machine you reach over ssh no longer needs Wraithgrid installed: the host is copied there once per version, and versions unused for 30 days are removed |
| Prompt history | ↑ and ↓ in the chat box step through the prompts you sent in that chat, like a shell; your draft comes back past the newest |
| Claude's questions one at a time | When Claude asks several questions, they come as one card with a tab per question, number keys for the options, and Back/Next |

| Fix | What changed |
|---|---|
| Long chats | Long and streaming chats stay fast: a new word no longer redraws the message box or re-reads the whole answer |
| Last answer after quit | Quitting right after an answer, or while one streams, no longer loses it from the chat when you open Wraithgrid again |
| Closing with busy chats | Closing the window asks when a chat is still working, instead of stopping it; the tray no longer quits under a working chat |
| Big screens | A pane with a very large screen reattaches instead of making every pane look stopped |
| Updates on Linux | Cancelling the password prompt of an update no longer stops your terminal panes |
| Changes panel | Follows further edits to a file that was already changed, without Refresh |
| Working line | Comes back under an answer that paused while Claude keeps working (a big file write) |
| Approvals after Stop | A question or approval that was stopped no longer comes back on the next turn |
| Preview address | The dev server's address is read whole, so the preview opens the right port |
| Smaller fixes | Settings path fields keep the last edit when you leave the page; Usage counts days right across a clock change; `wraithgrid send` makes the pane resume after a restart; dragging a panel edge no longer redraws every pane |

---

## Previously, in 1.23.0: scheduled cards, working logos and a bigger About

*v1.23.0 · 2026-10-26*

| New | What changed |
|---|---|
| Scheduled as cards | The Scheduled page shows each job as a card: where it runs, the prompt, and its next and last run at a glance. Queued **Send later** messages are cards above the jobs, with Cancel and Send now |
| Working logos | While a chat thinks or runs a tool, its own logo (Claude, Codex, Antigravity…) pops and turns instead of three bouncing dots. Its row in the sidebar, a closed project that's working and the collapsed rail move the same way |
| Words blur in | Answers come in word by word from a slight blur, and nothing trails the last word |
| A bigger About | Updates shows the version large and each install step as it happens: Download, Verify, Ready, Restart. What's new lists every version beside its notes, with new features as cards and fixes as a list |

| Fix | What changed |
|---|---|
| "Scheduled run done" | No longer shows up for an ordinary chat when a scheduled run was left over from an earlier session; such a run is now closed quietly when Wraithgrid starts |

---

## Previously, in 1.22.1: web preview, and chats stay chats

*v1.22.1 · 2026-10-25*

Everything from 1.22.0 below, now with every download built.

| Fix | What changed |
|---|---|
| Linux downloads | 1.22.0's Linux build stopped on a test that failed by timing; with the test fixed, 1.22.1 ships the Linux packages too. Nothing changes in the app |

---

## Previously, in 1.22.0: web preview, and chats stay chats

*v1.22.0 · 2026-10-25*

| New | What changed |
|---|---|
| Web preview | **Preview** in a project's menu (or the command palette) runs the project's dev server and shows the site in a pane beside the chat. The command is found in package.json or Laravel's artisan and saved on the project; back, forward, reload, the address, open in browser and the server log are in its toolbar. Only addresses on this computer load, in the preview's own session; other links open in your browser |
| Attach to chat | The preview's **Attach to chat** puts a screenshot of the page and its console errors and failed requests into the project's chat, ready to send, so the agent can see what it built |
| Chats stay chats | Claude, Codex and Antigravity always open as chats: the Chat/Terminal switch and the terminal-only `/` commands are gone. Panes saved as terminals open as chats once; plain shells, other CLIs and remote panes stay terminals |
| Sign in from a chat | A chat whose account isn't signed in has a **Sign in** button |

| Fix | What changed |
|---|---|
| Scheduled chats and teams | A scheduled chat or a team starts in the project's folder (or the folder its chats use) instead of your home folder, so the agent no longer asks which project to work on |

---

## Previously, in 1.21.0: scheduled chats, project teams and one header row

*v1.21.0 · 2026-10-25*

| New | What changed |
|---|---|
| Scheduled chats | The Scheduled page starts chats on a schedule: once, daily, on chosen days, every few hours, or when an account's limit resets. Runs missed by over an hour are recorded, not run late; with jobs on, closing the window keeps the tray icon so they still run |
| Send later | A clock button in the message box queues the message for when your limit resets, in an hour, tomorrow morning or at a time you pick; queued messages show above the box with Cancel and Send now |
| Project team | Save a team of agents on a project (any providers, each with a role, model and first message, each on its own branch folder) and start them all with one click, laid out side by side; the editor shows each account's use and which agents share a limit |
| Claude's questions | When Claude asks you something, the chat shows the options to pick (or your own answer) instead of an Allow button |
| Codex skills | In a Codex chat, typing `$` or `/` suggests its skills |
| One header row | With one chat open, the window, project and chat bars are a single row; split chats get slim title rows whose buttons show on hover |
| Same corners in every theme | Switching themes changes colours, not the roundness of corners |

| Fix | What changed |
|---|---|
| Stuck "Thinking" | A chat no longer keeps thinking after an error like "You've hit your session limit", and Stop always ends the wait |
| Session limit | "Session limit" now counts as a usage limit for switching account and for scheduled chats |

---

## Previously, in 1.20.0: one brain per provider, rounded panels and a clearer sidebar

*v1.20.0 · 2026-10-24*

| New | What changed |
|---|---|
| One brain per provider | With sharing set to Overall, all Claude accounts share one CLAUDE.md, skills and plugins, and all Codex accounts share one AGENTS.md, skills and prompts, kept in ~/.wraithgrid/shared. Your ~/.claude and ~/.codex are left as they are |
| Codex reads CLAUDE.md | A project with only a CLAUDE.md is now read by Codex too; AGENTS.md still wins |
| Sidebar tree | Every project lines up on the left with its chevron; chats sit indented under a thin guide line; an empty project opens to New chat |
| Rounded panels | Sidebar, chat and Changes panel are rounded panels with a small gap instead of edge lines |
| Working icons | A running chat's logo, a closed project's icon and the collapsed rail's icon pop gently while they work |

| Fix | What changed |
|---|---|
| Chat follow | Clicking beside the messages, a sideways swipe over code or a growing message box no longer stops the chat from following new text |
| Account search | The account picker's search box no longer shows a square focus ring |

---

## Previously, in 1.19.5: instant chat scrolling

*v1.19.5 · 2026-10-24*

| Fix | What changed |
|---|---|
| Instant chat follow | New content follows immediately without a slow glide or catch-up animation |
| Read earlier messages | Scrolling up still pauses follow; reach the bottom or click the latest-message button to resume |

---

## Previously, in 1.19.4: chat and sidebar fixes

*v1.19.4 · 2026-10-24*

| Fix | What changed |
|---|---|
| Chat auto-scroll | Scrolling up immediately pauses follow while a reply streams. Reach the bottom or click the latest-message button to resume |
| Account identity | Codex uses the ChatGPT knot; the sidebar footer shows a single provider badge on the avatar |
| Account picker | Keyboard selection starts on the current account, and hovering rows does not scroll the list |

This patch also stabilizes the Windows release checks.

---

## Previously, in 1.19.3: one provider icon in the sidebar footer

*v1.19.3 · 2026-10-24*

| Fix | What changed |
|---|---|
| Sidebar account footer | Keep the provider badge on the avatar and remove the duplicate icon beside the account details |

---

## Previously, in 1.19.2: stop auto-scroll and identify Codex accounts

*v1.19.2 · 2026-10-24*

| Fix | What changed |
|---|---|
| Chat auto-scroll | Scrolling up pauses follow immediately, even with a small wheel movement during a streamed reply. Reach the bottom or click the latest-message button to resume |
| Codex identity | Codex accounts use the ChatGPT knot in account pickers, composer controls and provider badges |
| Account picker | Keyboard selection starts on the current account. Hovering rows no longer scrolls the list |

---

## Previously, in 1.19: a cleaner app, project icons, and chats across CLIs

*v1.19.1 · 2026-10-24*

| Feature | How to use it |
|---|---|
| A cleaner app | Flatter surfaces, more breathing room, consistent controls and smoother transitions across Settings, Usage, Projects, Accounts, chats, terminals, dialogs and menus. System and theme reduced-motion settings turn motion off |
| The new sidebar | Projects and chats form compact, left-aligned rows with provider marks and quiet times or state words. The icon rail keeps projects reachable when collapsed. Account, pane count and version stay in the footer |
| Limits at a glance | The sidebar shows the account new chats use, with separate **5h** and **week** meters, reset times and where auto-switch will go next. Amber starts at 80%, red at 95%; click the block to open Usage |
| Project icons | Right-click a project → **Change icon** to choose from the offline library. New projects can suggest icons from files in their folder, such as Laravel, Spring, React or Rust |
| Pick any account | The account button in the composer lists accounts grouped by provider. Search by typing, use ↑↓ and Enter to choose, or Esc to close |
| Continue in another CLI | Picking another chat CLI previews a text handoff before anything changes. Confirm to start the target CLI in the same pane position; the original chat stays reopenable in **History**. Picking a terminal-only CLI opens a fresh terminal pane |

- Switching between Claude accounts or between Codex accounts still copies and resumes the conversation. Antigravity accounts resume their shared conversation and explain that they use the same login.
- Cross-CLI handoffs carry recent visible user and assistant text, without tool output or thinking. Model, effort and permission mode reset to the target CLI's defaults.
- Composer controls are larger, long account names truncate, and the folder/branch appear below the box.
- Empty projects keep the same compact alignment as active projects. Pane/account counts appear once in the sidebar footer, without an extra row underneath.
- Theme-tool dropdowns follow the app's theme and support the keyboard. Settings sections support arrows, Home and End.
- **Scheduled** is visible in the sidebar but disabled; scheduling is not included in this release.

---

## Previously, in 1.18: switch accounts at the limit, Codex accounts, a tidier sidebar

*v1.18.1 · 2026-10-23*

| Feature | How to use it |
|---|---|
| Switch account at the limit | When a Claude or Codex chat's account reaches 95% of its 5-hour or weekly limit, the chat carries on as your next account of the same CLI, with the whole conversation. A message the limit refused is sent again there. **Settings → Chat → Switch account at limit** turns it off or sets 80/90/95/100% |
| Codex accounts | A Codex chat's account button now offers **Continue as…** like Claude: pick another Codex account and the conversation carries on there |
| Projects as dropdowns | Each project in the sidebar opens and closes its chats with the arrow beside it (or → ← on the row), and remembers it. The project of the chat you're in opens on its own. Chats are plain one-line rows with their time; hover one for its branch and account |
| Results under their row | When a background agent or command finishes, its result sits under its own row: one plain line, the whole answer formatted when you open it |

- The sidebar's account box at the bottom is never covered any more: only the list scrolls.
- A long account name in the sidebar's Usage row is cut short instead of wrapping; the % stays.
- 1.18.1: the sidebar is a clean list again: no boxes around chats, one line per project, and
  only the chat you're in is highlighted.

---

## Previously, in 1.17: chat cards in the sidebar, calmer streaming

*v1.17.0 · 2026-10-23*

| Feature | How to use it |
|---|---|
| Chat cards | The sidebar's **Chats** list shows every open chat as a card: project, how long ago, title, git branch and account. The most recent comes first; click one to go to it. **Projects** are still listed below |
| Rounder corners | Cards, buttons, menus and dialogs are a little rounder, in every theme |
| Calmer streaming | No more big blinking block while an answer comes in: a small dot pulses softly instead. Words appear whole and fade in, new paragraphs ease in, and the chat glides down as it grows |

- Your system's or theme's reduce-motion setting turns the fades and the glide off.
- A card's branch is updated for the project you have open; other projects' cards keep the
  last one seen.

---

## Previously, in 1.16: usage for every account, smoother chats, images you can see

*v1.16.0 · 2026-10-23*

| Feature | How to use it |
|---|---|
| Usage for Codex and Antigravity | **Usage** lists every account, the ones with open panes first. Codex shows its current session and weekly limits (also in the top-bar pill); Antigravity says it reports no limits. Both show the tokens they used |
| Which account is in use | The account menu's tick is headed **New chats use**, and each account says how many panes run on it. Usage marks every account "N panes open" |
| Images in your messages | A sent image shows in the message instead of "1 image". Click it to see it full size; ← → step through several, Esc closes |
| Smoother answers | Answers stream in at a steady pace instead of in bursts, and the chat stays at the bottom while they grow, unless you scrolled up |

- Codex and Antigravity don't report what a turn costs, so their cost shows as "–", never a
  guessed number. Cost still comes from Claude accounts only.
- A long command no longer leaves a box under its "Ran …" row repeating its description.
  Chats you already have lose those boxes the next time they open.
- Your system's or theme's reduce-motion setting turns the paced streaming off.

---

## Previously, in 1.15: Codex and Antigravity chats, a new chat look, and full theming

*v1.15.0 · 2026-10-22*

| Feature | How to use it |
|---|---|
| Codex chats | A codex account's panes open as chats: streamed answers, tool cards, Allow / Always / Deny, Stop, and model, effort and mode that switch on the next message |
| Codex sign-in | **Login** on a codex account opens a dialog with ChatGPT's one-time code; enter it on the page and the dialog says when you're signed in |
| Antigravity chats | `agy` accounts open as chats too, with models, effort, modes and resume. agy can't ask before a tool in a chat, so it says what it skipped and how to allow it |
| Background work | When the agent leaves a command or agent running after its turn, the chat shows **Running in background** with how long, and the pane and sidebar say "in background" until it ends |
| New chat look | Your messages in an accent-tinted bubble, tool calls as a quiet timeline you can open, a clearer approval bar, a firmer message box and a welcome screen with starters |
| Theme editor | **Settings → Appearance → Customize…**: change colors, fonts, corners, depth, density and motion with the whole app as the live preview; hard-to-read text is flagged with a one-click fix; **Save as new theme** |
| Community themes | **Browse community…** in Appearance: install, update and remove themes others share on GitHub, or **Install from GitHub** by address. Make your own from the [theme template](https://github.com/cachewraith/wraithgrid-theme-template) |

- The five built-in themes now differ in shape too: Midnight is compact and flat, Clay round
  and deep with a soft glow on the frame, Paper flat with firmer borders.
- Theme files can set fonts, corner radius, borders, depth, density, motion and chat text size
  (all optional; old files look as before). See docs/THEMES.md.
- Your system's reduce-motion setting still wins over a theme's motion.

---

## Previously, in 1.14: a real New project screen and a sharper Usage screen

*v1.14.0 · 2026-10-22*

| Feature | How to use it |
|---|---|
| New project | The **+** next to Projects (or **New project…** in the palette): pick the folder (it fills in the name), the account its chats use, where it runs, and whether the first chat opens right away |
| Project defaults | New chats in a project start in its folder with its account, so Ctrl+Shift+N is usually just Enter |
| Limits at a glance | Usage now leads with each account's **Current session** and **Weekly** limits as big clear numbers with the reset time; color only appears as you near a limit |
| Sortable spend tables | Click any column header in the Project and Chat tables to sort, click again to flip |

- The daily cost chart gained a quiet grid, a "top" scale note and a precise hover readout.
- The project switcher (palette → **Switch project…**) only switches now; creating lives in
  the New project screen, and everything says "project" instead of "workspace".
- Cancel buttons across the app no longer lose their padding and overlap their neighbour
  (a History-graph style had leaked into them).

---

## Previously, in 1.13: git history, a better New chat, and switching accounts mid-chat

*v1.13.1 · 2026-10-22*

| Feature | How to use it |
|---|---|
| Pull | **Pull** next to Push in the Changes panel: fetches, then pulls with your git's own merge/rebase setting. It asks first if you have uncommitted changes |
| Browse history | The **History** tab in the Changes panel: every branch and tag as a commit graph; click a commit to see its files and diff, **Load more** for older ones |
| Continue a chat as another account | The account chip under the message box → **Continue as…**: the conversation moves to that account and carries on in place, with a divider marking the switch |
| New chat, faster | Ctrl+Shift+N: pick the account (plan and sign-in state shown), pick the folder, **Start**. Everything else is under More options |
| Pick a folder in-app | The folder button opens Wraithgrid's own picker: git repos marked with their branch, filter or paste a path to jump, pinned and recent on top. The system dialog is still there as a fallback |
| See what's new after an update | **Settings → About** keeps release notes per version, and the status bar shows a one-time "Updated to X · See what's new" |

- The Changes panel is now a rounded card on the frame, like the sidebar and main area.
- Updates in About show clear states: downloading with a progress bar and Cancel, ready →
  **Restart now**, failed → Retry or the release page.
- The usage pill follows the focused pane's claude account and names it when you have more
  than one.
- Sidebar motion is calmer: one timing, no overshoot, and the "needs you" dot pulses once.
- Picking a skill from the `/` menu no longer scrambles letters you had already typed.

---

## Previously, in 1.12: attach files, delete chats, sign in without a terminal

*v1.12.0 · 2026-10-22*

| Feature | How to use it |
|---|---|
| Attach files to a message | The paperclip under the message box, or drop files on it. Images go as images; other files are listed as paths and claude reads them itself (up to 20) |
| Delete a chat | The trash button on any chat in a project's Open or History list, or right-click it → **Delete chat…**. It always asks first |
| Sign in to Claude | **Login** on an account opens a dialog: open the sign-in page, paste the code if it shows one, done. **Use a terminal instead** is still there |
| Bypass permissions mid-chat | Mode button → **Bypass permissions**, click again to confirm. It now works in a chat that already started |

- Diagrams drawn with box characters in code blocks no longer break into stripes. Mermaid
  diagrams still show as code.
- The Mode button shows your pick straight away; if claude refuses a mode, the chat says why
  and the button goes back to the mode in force.
- Other CLIs (codex, gemini, cursor, copilot…) still sign in from a terminal.

---

## Previously, in 1.11: chat, themes and usage

*v1.11.1 · 2026-10-22*

Agent panes can now be a chat, like ChatGPT, Claude Desktop or T3 Code, with the official CLI
still doing the work in the background: same account, same folder, same CLAUDE.md, skills and
mods.

| Feature | How to use it |
|---|---|
| Chat with an agent | New panes open as chat (**Settings → New panes open as**) |
| Switch a pane | The Chat / Terminal switch in the pane header, or right-click the header |
| Approve a tool | **Allow**, **Always allow** or **Deny** above the message box |
| Stop a turn | **Stop** or Esc |
| Start over | The new-conversation button in the header |
| Paste a screenshot | Ctrl+V in the message box |
| Find a chat | Click a project in the sidebar: its open chats and History, with search |
| Pick up an old chat | Project → History → click it: it carries on where it stopped |
| Switch account | The account button at the bottom of the sidebar (new chats use it) |
| Group accounts in folders | Accounts page (from the account button → Manage accounts) |
| Change the model | The model button in the message box (Opus, Sonnet, Haiku…, and effort) |
| Defaults for new chats | **Settings → Chat** |
| Change the look | **Settings → Appearance**: Wraith, Midnight, Clay, Daylight, Paper |
| See your usage | **Usage** in the sidebar, the account menu, the top-bar gauge, or `/usage`: session and weekly limits per account, cost per day, project and chat |
| Plan, accept edits, auto… | The Mode button under the message box, or Shift+Tab |
| Effort | The Effort button under the message box (low to max) |
| Run a skill or command | Type `/` in the message box: pick with ↑/↓ and Enter |
| Make everything bigger or smaller | `Ctrl+=` / `Ctrl+-` (`Ctrl+0` resets), or **Settings → Appearance → Interface size** |
| Use a small window | The window now goes down to 640×420: the sidebar folds to a rail (open it as a drawer), pane headers and Settings compact |
| Make or share a theme | **Import theme…**, or right-click a theme → Export ([format](THEMES.md)) |

- Answers stream in as formatted text, with code blocks you can copy. Commands, file edits
  (as a diff), searches and task lists show as small cards that open to show their output.
- The sidebar and the whole app are text first, like Claude and Codex desktop: no icons or emoji, Settings in tabs.
- Quit and come back: the conversation is still there and carries on.
- Chat is for Claude Code for now; other CLIs open as terminals. Signing in, `/config` and
  other interactive commands are in the terminal view. Chat agents stop when Wraithgrid quits
  (terminal panes can keep running), and the `wraithgrid` command sees terminal panes only.

---

## Previously, in 1.10: agents that keep running

*v1.10.0 · 2026-10-20*

Agents no longer stop when you close Wraithgrid. A new `wraithgrid` command lets scripts, and
agents in other panes, drive your panes, and a workspace can run its panes on another
computer over ssh.

---

## At a glance

| Feature | How to use it |
|---|---|
| Keep agents running after closing | Close the window, pick **Keep running** (or **Settings → When the window closes**) |
| Stop them later | Tray icon → **Stop all agents and quit**, or open Wraithgrid and quit with **Stop** |
| Drive panes from a terminal | **Settings → Command line**, then `wraithgrid list`, `send`, `wait`, `read`, `new`, `split` |
| Watch one pane in a terminal | `wraithgrid attach <pane>`; Ctrl+] leaves it running |
| Run a workspace on another computer | **Settings → Machines → Add machine**, then right-click an empty workspace → **Run on …** |

---

## 1. Agents keep running

Panes now run in a small background process instead of the window. Close the window (or quit)
and choose **Keep running**: the agents carry on, a tray icon shows how many, and the next
launch shows every pane exactly as it is, screen and all. A pane that ended meanwhile shows
its exit code. **Stop agents and quit** works as before. A crashed window no longer takes the
agents with it either.

## 2. The `wraithgrid` command

Off until you turn on **Settings → Command line**. Then:

```sh
wraithgrid list
wraithgrid send alpha "run the tests and fix what fails"
wraithgrid wait alpha --until idle
wraithgrid read alpha --lines 40
```

`wait --until blocked` returns when the agent asks for approval. Inside a pane,
`$WRAITHGRID_PANE` is its own id, so an agent can open a helper pane with `wraithgrid split`
and prompt it.

## 3. Attach from any terminal

`wraithgrid attach alpha` shows the pane in your terminal, keys go to it, and **Ctrl+]**
leaves it running. Over ssh, use `ssh -t`.

## 4. Other machines

Add a computer under **Settings → Machines** (a host from `~/.ssh/config`), then set an empty
workspace to **Run on** it. Its panes start there, with that computer's CLIs, folders and
logins, and keep running when you disconnect or quit. It needs Wraithgrid installed there
and ssh with a key or agent.
