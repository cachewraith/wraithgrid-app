# ADR 0008: agent tools, first the preview page

Date: 2026-12-24. Issue #281; #289 (computer use) builds on it.

## Decision

An agent uses the app through **tool sets** (`core::agent_tools`). One call, two ways in:

- `wraithgrid mcp`: a stdio MCP server the CLI starts for its own process. Claude Code and Qwen
  Code get it as `--mcp-config=<file>`, Codex as `-c mcp_servers.wraithgrid.…`, at each start.
  Nothing is written into an account's config folder, so a switch of account or CLI brings it along.
- `wraithgrid preview <action>`: for the CLIs with no such argument (agy, gemini).

Both go through the background host as an `ask` (a name, a body, an answer passed on as it is) from
a client of role `tool`, which may do nothing else. It doesn't use the `gui` frame of the
`wraithgrid` command: that needs command-line access, which also lets the caller list, read and
write every pane, and its answers end after 30 s; an action may wait for the user or a page.
These frames are part of protocol 2 (ADR 0006); with an older host still running a call answers with how
to replace it.

## Who may do what

- Off by default, a switch per project (`preview.agent`), checked at every call.
- A call carries its pane's id and a key: HMAC of the id with a secret in the user-data folder
  (`agent-tools.key`, 0600). The key is in the pane's environment. A chat keeps its id when it
  continues as another account or CLI (`core::chats`), and so its page.
- It reaches only the preview of that pane's project; panes on a remote machine get no key.
- Only addresses on this computer: the address asked for, what its name resolves to, every
  navigation and redirect, and the page's address before and after each action. While the agent
  drives, an outside link is refused rather than opened in the user's browser, which has their
  sessions.
- This guards against a page and against other projects' agents, not against a program that runs as
  the user and reads their files.

## The page

`assets/agent-page.js` runs in a script world of its own (WebKit's named worlds; WebView2's
`Page.createIsolatedWorld`): it shares the page's DOM, not its globals. Answers come back to the
caller, not over `window.ipc`, which the page can write to. Values of password fields (also ones
shown as text later) are left out, replaced where the page repeats them, and blank in screenshots.
The window remembers them, in memory while the switch is on, so an emptied form or the next page
doesn't give them away. A page that repeats one in another form (reversed, in a picture) still can.

One action at a time, each named under the toolbar while it happens and listed after. **Pause**
holds the next one, **Take over** refuses them and stops the one that runs.

## Wayland

WebKitGTK embeds only into an X11 window. On native Wayland the page opens in a GTK window of its
own over XWayland; the bar and buttons stay in the pane. Not chosen: the whole app under XWayland
(blurry with fractional scaling, turned down before); GTK on Wayland in our process (GDK ends the
process on a protocol error, and every chat runs in it); a helper process (each action, note and
screenshot would need its own message). WebKitGTK's GPU buffers are off in a Wayland session: over
XWayland they fail on NVIDIA and the page stays blank.
