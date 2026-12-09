// Project actions: named commands saved on a project, each run
// in a new terminal in the project's folder. The list rules, and the sidebar's Pinned chats.
import {
  PROJECT_ACTION_COMMAND_MAX,
  PROJECT_ACTION_NAME_MAX,
  PROJECT_ACTIONS_MAX,
  type Config,
  type Pane,
  type ProjectAction,
  type Workspace
} from '@shared/types'

/** Trimmed and cut to the limits; null when the name or command is blank. */
export function cleanAction(a: ProjectAction): ProjectAction | null {
  const name = a.name.trim().slice(0, PROJECT_ACTION_NAME_MAX).trim()
  const command = a.command.trim().slice(0, PROJECT_ACTION_COMMAND_MAX).trim()
  if (!name || !command) return null
  return { id: a.id, name, command, icon: a.icon.slice(0, 64) }
}

/** Adds it (at the end, while under the limit) or replaces the one with its id. */
export function upsertAction(list: readonly ProjectAction[], a: ProjectAction): ProjectAction[] {
  const clean = cleanAction(a)
  if (!clean) return [...list]
  const at = list.findIndex((x) => x.id === a.id)
  if (at >= 0) return list.map((x, i) => (i === at ? clean : x))
  return list.length >= PROJECT_ACTIONS_MAX ? [...list] : [...list, clean]
}

/** What a terminal is sent to run it: the command and Enter (CR, as a key press is). */
export function actionInput(command: string): string {
  return `${command.replace(/\r\n?/g, '\n').trim()}\r`
}

/** Pinned chats for the sidebar, in project order then their order in the project. */
export function pinnedChats(config: Pick<Config, 'workspaces'>): { pane: Pane; ws: Workspace }[] {
  return config.workspaces.flatMap((ws) =>
    ws.panes.filter((p) => p.pinned).map((pane) => ({ pane, ws }))
  )
}
