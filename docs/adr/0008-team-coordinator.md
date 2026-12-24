# ADR 0008: A team's coordinator

- Status: accepted (2026-12-24), issue #282.

## Decision

- One team agent can be the project's **coordinator** (`Workspace.extra["coordinator"]`: its agent
  and the run's limits; none set: the team starts as before). It hands out work with
  `wraithgrid team <list|give|read|answer|done|fail>` over the `gui` frames #283 uses.
- The run is a pure state machine in `crates/team`: tasks, what waits for what, limits, timeouts.
  The window looks at the chats once a second, asks the board what to do and does it. A bad worker is
  a failed task, never a wait. It is saved in `<user data>/team/<project>.json` for the page; a run
  does not outlive the app.
- A chat is known by its stable id (`core::chats`), so a worker continued as another account or in
  another CLI keeps its task.

## Who may command

- A run has a random secret, only in the environment of the coordinator's own process
  (`WRAITHGRID_TEAM_RUN`), and never saved. The window takes a team command only with that secret, from
  that chat, while the run is on; it reaches that run's tasks and nothing else.
- The host knows one switch, `cli_access`. While a run is on the app sets it, also with Settings →
  Command line off; then every other command is refused twice: by `wraithgrid` itself and by the window.
- Left over: during a run, a program that reads the host's 0600 token and speaks its protocol by hand
  could use the host's own terminal frames as role `cli`. With that token it could already claim role
  `gui`, so nothing new is open. A narrower switch needs a host change.

## Text and approvals

- What an agent wrote reaches the coordinator, or a task after it, only quoted line by line and named
  as output. This lowers the risk of prompt injection; it doesn't remove it.
- Tools are asked for as each agent is set; no command answers an approval. A branch is merged only by
  the user, in the window.
