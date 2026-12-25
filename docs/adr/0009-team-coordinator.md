# ADR 0009: A team's coordinator

- Status: accepted (2026-12-24), issue #282.

## Decision

- One team agent can be the project's **coordinator** (`Workspace.extra["coordinator"]`: its agent
  and the run's limits; none set: the team starts as before). It hands out work with
  `wraithgrid team <list|give|read|answer|done|fail>`, over the channel of the agent tools (ADR 0008).
- The run is a pure state machine in `crates/team`: tasks, what waits for what, limits, timeouts.
  The window looks at the chats once a second, asks the board what to do and does it. A bad worker is
  a failed task, never a wait. It is saved in `<user data>/team/<project>.json` for the page; a run
  does not outlive the app.
- A chat is known by its stable id (`core::chats`), so a worker continued as another account or in
  another CLI keeps its task.

## Who may command

- A run has a random secret, only in the environment of the coordinator's own process
  (`WRAITHGRID_TEAM_RUN`), and never saved. A chat that takes the coordinator's place gets a new one. The window takes a team command only with that secret, from
  that chat, while the run is on; it reaches that run's tasks and nothing else.
- The command is a client of role `tool`, which the host lets send an `ask` and nothing else; the ask is
  named `team`. A run leaves Settings → Command line as it is, so with it off the host itself refuses
  `list`, `send` and every terminal frame, during a run too. The `gui` frame was turned down: it needs
  that setting, which opens every pane.
- The pane key of ADR 0008 is not asked for: it only says which pane calls, while the run's secret also
  says which run, and ends with it.
- A host still running from before the `ask` frame drops the client; the command says to restart
  Wraithgrid.
- As for the tools, this guards against other agents and pages, not against a program that runs as the
  user and reads their files: with the host's token it could claim role `gui`.

## Text and approvals

- What an agent wrote reaches the coordinator, or a task after it, only quoted line by line and named
  as output. This lowers the risk of prompt injection; it doesn't remove it.
- Tools are asked for as each agent is set; no command answers an approval. A branch is merged only by
  the user, in the window.
