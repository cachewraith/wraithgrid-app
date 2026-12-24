# ADR 0006: Chats run in the background host

- Status: **Accepted** (2026-12-24), issue #285. Amends ADR 0001 (the host now runs chats too) and
  replaces ADR 0002's decision 2 ("Processes run in main, not the pty host").

## Context

A terminal pane lives in `wraithgrid-host` and survives a quit. A chat's CLI was a child of the app:
quitting, a crash or an update cut its turn. Terminals reattach by their drawn screen. A chat has no
screen: it is a stream of protocol lines (stream-json, JSON-RPC) that an adapter in the app turns
into events, and that wants answers (approvals, handshakes). Getting one line twice doubles text or
answers a request twice; missing one loses part of the conversation.

## Decision

### 1. The host stores lines, the app understands them

The host starts the CLI as a plain piped child and knows nothing about claude, codex, agy or qwen.
It keeps an **ordered, numbered log** of each chat's stdout lines (`n` = 1, 2, 3…, each with the time
it came) and of its exit. The adapters, the turn bookkeeping and the thread stay in the app, once.

The app's state of a chat is a fold over that log. So a reattach is: load the state saved at line N,
ask for the lines after N, go on. Nothing can be missing or doubled, because every line is folded
exactly once, whoever folds it.

### 2. The save point

The saved view (`chats/<pane>.json`) gets one more field, `live`, written in the same atomic rename
as the messages:

- `chat` (which process), `n` (last line folded) and `s` (last input numbered);
- the adapter's state (request ids, open approvals, streamed blocks…) and the turn count;
- the thread's unsaved parts (busy, background work, mode, commands…);
- `out`: lines for the CLI that the host hasn't said it took;
- `queue`: events already decoded but not yet drawn. Decoding happens on the host's reader thread and
  drawing on the UI thread, so at the moment of a save they are apart by a few events; with the
  queue in the file the two halves always belong to the same N.

After the file is written the app tells the host "saved up to N", and only then may the host drop
those lines. A crash between any two steps only means more lines are folded again from the older save
point. An older Wraithgrid ignores the field.

### 3. What the app sends is numbered too, and saved first

Every line to the CLI has a number `s`, counted by the app; the host drops one it has already seen and
answers each with `chatTook`.

- What the **user** did (a message, an answer, a Stop, a mode) goes out only after the view was saved
  with it: the thread, the adapter's state and the line itself (`out`). If the save fails it goes out
  all the same.
- What the **adapter** answers by itself (a handshake, an id) goes at once. It needs no save: the same
  lines folded again give the same answer with the same `s`.

A line stays in `out`, on disk too, until the host says it took it. On a reattach the host says the last
`s` it has; what is above goes again, the rest is dropped on either side. So a crash at any point
between Enter and the CLI's stdin sends a message once or shows it as "not sent", never twice and never
nowhere. That is also why codex's JSON-RPC ids still match after a reattach.

Until it has caught up a reopened chat takes nothing from the user: a message typed meanwhile waits
above the box, a Stop or a mode is done right after.

### 4. Bounds

- Per chat 4 MB of lines are kept in memory; older ones move to a file in `<userData>/run/chat-logs`
  (folder 0700, file 0600), deleted with the chat. What a dead host left there is removed by the next.
- When the file can't be written, or passes 2 GB, the host stops reading that CLI's output until the
  app has caught up. The CLI waits on its pipe; nothing is thrown away.
- Lines go to the window with a credit of 1 MB, returned as the window has taken them in, so a long
  backlog never piles up in a socket queue or holds up terminals.
- A line over 16 MB is skipped, as before.

### 5. Who does what while no window is open

- **Approvals: nobody answers.** The request is a line in the log and the CLI waits on it. The app
  shows it as open again when it reattaches. The host has no notion of allowing.
- **A finished turn** leaves the CLI idle in the host until the app opens or everything is stopped.
- **Messages waiting for the turn's end** are the app's, not the CLI's. They are saved with the view.
  On reopening, the rule is today's: the turn ended well and nothing holds them → the first is sent;
  it failed or was stopped → they stay as "not sent". A message that was still on its way (its files'
  checkpoint being taken) when the app went comes back as a "not sent" row.
- **The limit.** The CLI reports it in the turn's end, and the app decides on that. With the window
  closed the decision is made when it opens: lines are folded first, and the turn's end is
  handed to auto-switch only once the chat has caught up, so a switch never cuts a replay short.
- **At the next launch** every chat the host has gets its view at once, shown or not, so an approval or a
  limit is noticed without opening that chat.
- **Closing with "keep running"** stops chats that are idle (the next start resumes them, as today) and
  leaves the working ones.

### 6. Stopping

- Closing, restarting or switching a chat: as before (stdin closed, SIGTERM to its group, SIGKILL after
  2 s; for agy its whole tree, #267). The host does it, so it also finishes when the app goes.
- **Stop all agents and quit**, `wraithgrid stop` and a SIGTERM to the host end every chat's whole
  process tree (the walk of #267: descendants and the groups they lead, matched by pid and start
  time; Windows `taskkill /T /F`). As there, agy's shared server is left alone, and a tool that detached
  itself (parent gone, its own group) before the stop can't be found.
- A chat handle dropped without being stopped (a panic) leaves the chat in the host.
- One process per pane: starting a chat ends any other the host has for that pane, and a second window
  attaching takes over.

### 7. Versions

`PROTOCOL_VERSION` is 2: the frames of version 1, unchanged, plus `chat*`.

- **Older host, new app**: with nothing running it is replaced, silently. With terminals running it is
  kept and used: version 1 serves them fully. Chats then run as children of the app, the old way,
  until that host is gone. A machine that starts an older one again has no newer: it is used. Asking or refusing (the old rule) would have cut people off from running
  terminals on the first update.
- **Newer host, older app**: the old app asks the host for `panes` before replacing it. A client that says
  version 1 also gets the chats in that list, so it never takes a host with only chats for an empty one.
- A host newer than the app keeps today's handling.

### 8. When the host dies

Its chats' stdin closes and the CLIs end. An open window shows "The background host stopped." with
Restart, which resumes the conversation by its session id. If the host died while the app was closed,
the app finds no process for the save point, closes the turn with a notice and resumes likewise. Lines
that arrived while nobody was attached are then missing from the view; the CLI's own transcript has
them. (Logout and reboot are the same case.)

If only the link broke, the app attaches again before it says anything.

## What keeps the old path

- Side chats (they aren't saved), and every chat when no host can run it: an older host with terminals,
  no host binary, a host that won't start.

## Consequences

- An adapter's state must be serializable and its output a function of its input. Clock and random
  parts are drawn once and saved. Two tests per CLI hold this: save/restore at every line of a
  recording, and the recording played through a host with a crash of the window every few events.
- Chats are in the host's `list` as `chats`, apart from `panes`: the close dialog, tray and update count
  both. A chat counts while it works, not while it waits for the next message; `wraithgrid read/write/wait` still only know terminals.

## Alternatives rejected

- **Decode in the host.** Every adapter change would then need a new host, with agents running in the
  old one, and the view's state would be split between two processes.
- **Keep the app alive without a window.** Already the tray; doesn't cover a quit, crash or update.
- **Run chats in a pty.** Line lengths and echo of a tty corrupt long JSON lines.
- **Save only N and replay the whole log for the adapter's state.** Simple, but the log could then never
  be trimmed while a chat lives.
