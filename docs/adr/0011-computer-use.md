# ADR 0011: computer use, first on Linux with X11

Date: 2026-12-24. Issue #289. Builds on ADR 0008 (agent tools).

## Decision

A tool set `computer` (`core::agent_tools::computer`): apps, allow, read, screenshot, click, type,
press, scroll, drag. The crate `wraithgrid-computer` decides and acts; the window asks the user and
shows what happens (`shell/computer.rs`, `computer.rs`). One switch, `settings.computerUse`, off by
default, under Settings, Agent CLIs, Experimental. Chats only: a terminal has no place to ask in or
to list actions, and an agent on a remote machine is not at this desktop.

Everything a system differs in is behind the trait `Desktop`. Only X11 has one. Rules, waiting,
words and pictures are plain code tested with a desktop made up in the test.

## Who may do what

- The user allows an app by name, for one chat. Access is tied to the pane, its account and its
  conversation, and lives in memory: a new conversation, another account or CLI, closing the chat,
  Stop and the switch in Settings each end it.
- Never allowed, whatever the user says: Wraithgrid; password managers; system and security
  settings; polkit, portal, keyring and other prompts; the desktop's own panels; terminals and any
  app with a program running in a terminal below it (one of them may run Wraithgrid's host); web
  browsers (the user's sessions and saved passwords; the preview pane is for pages); other users'
  programs; a process that can't be read.
- An app is the process that made the window, as the X server saw it connect (X-Resource), and its
  program file; a script is its whole command line. A window's title and class never allow anything:
  the class can only add a refusal.
- This guards against an agent that goes where the user didn't send it, not against a program that
  runs as the user and hides what it is.

## Each input

X11 lets any program take the focus or cover a window between a check and a click. So the check and
the input are one step for the server: with the server grabbed, what is under the pointer or has the
keyboard is looked up, its process checked again, a grab by another program (a menu, a password
prompt, a locked screen) tested for, and the input sent by XTEST. Where that can't be known, the
action is refused and says why. Elements are used by AT-SPI where they offer it, matched to the
process by the bus connection.

Stop, Pause and the user are asked about before every key and pointer step. A thread with its own X
connection hears the stop shortcut (Ctrl+Alt+Esc, or the next free one; with none free computer use
doesn't start), the user's own mouse and keyboard (XInput raw events not from XTEST), and keeps the
sign on the screen; without the sign nothing is done. After the user's hand an action breaks off and
the next waits for 3 s of quiet. Another program's XTEST input counts as the user's, unless it is
mixed into a step of ours. An action also ends with the turn that asked for it (the chat's own Stop)
and after 110 s, before the host tells the agent that it failed.

## Password fields

Told by role, and by name for apps that don't mark them. Their text is never read, also once an
app shows it as plain text, and they are black in pictures; an agent can type into one. A picture is made only when every element could be read and
every password field has a place; an app without AT-SPI is therefore not usable. We don't switch
accessibility on for the desktop, so Qt and Chromium apps may describe nothing until the user does.
What an app draws without saying it is a password can't be known.

While a window shows a password as plain text, keys, the mouse and menus are refused in it: they
could copy it to where the agent reads. The clipboard itself is not guarded: an agent that pastes
into an allowed app reads what the user copied last, and an app's own "copy password" button works.

## Wayland

Refused, in the app and to the agent. RemoteDesktop gives input to the whole desktop and says
neither which window gets it nor when the user moves the mouse; ScreenCast shows the window the user
picks without saying whose it is. "Only the allowed app" and "never a prompt" can't be checked right
before an action. The same over XWayland, where only a part of the windows is visible. Windows (UI
Automation) and macOS (Accessibility, ScreenCaptureKit) can keep the rules, and come next.

## Testing

`crates/computer/tests/x11.rs` drives a GTK form on a display from `xvfb-run -a` with its own D-Bus,
and refuses to send anything unless the display's server is an Xvfb it started. Never
`Xvfb -displayfd`: it ignores lock files and takes the socket of a running Xwayland.
`tests/fixtures/fake-agent-computer.py` is a stand-in CLI for the whole app.
