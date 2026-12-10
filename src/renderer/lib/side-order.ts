// The sidebar's order (Settings → Project order, Chat order) and its Working section. Pure, so
// the rules are tested without a window.
import type { Pane, PaneStatus, Workspace } from '@shared/types'

export type ProjectOrder = 'manual' | 'recent' | 'created'
export type ChatOrder = 'recent' | 'created'

/** When a chat last worked (this session), or null. */
type ActiveAt = (paneId: string) => number | null | undefined

type Project = Pick<Workspace, 'panes' | 'history' | 'createdAt'>

/** A project's last activity: its chats' this session, else its newest History entry; -1: none. */
export function projectActivity(w: Project, activeAt: ActiveAt): number {
  // History is newest first.
  let at = w.history[0]?.closedAt ?? -1
  for (const p of w.panes) at = Math.max(at, activeAt(p.id) ?? -1)
  return at
}

/**
 * Projects as the sidebar lists them. manual: as arranged; recent: latest activity first;
 * created: oldest first, like new projects join the list (those from before creation times
 * were kept come first, as arranged). Ties keep the arranged order.
 */
export function orderProjects<W extends Project>(
  ws: readonly W[],
  order: ProjectOrder,
  activeAt: ActiveAt
): readonly W[] {
  if (order === 'manual') return ws
  const key =
    order === 'recent'
      ? (w: W): number => -projectActivity(w, activeAt)
      : (w: W): number => w.createdAt ?? -1
  return ws
    .map((w, i) => ({ w, i, k: key(w) }))
    .sort((a, b) => a.k - b.k || a.i - b.i)
    .map(({ w }) => w)
}

/**
 * A project's chats in the sidebar. recent: most recently active first, never-active ones in
 * their own order; created: the order they were made in.
 */
export function orderChats<P extends Pick<Pane, 'id'>>(
  panes: readonly P[],
  order: ChatOrder,
  activeAt: ActiveAt
): P[] {
  if (order === 'created') return [...panes]
  return panes
    .map((pane) => ({ pane, at: activeAt(pane.id) ?? -1 }))
    .sort((a, b) => b.at - a.at)
    .map(({ pane }) => pane)
}

/** Busy, or waiting for an approval: what the Working section lists. */
export const isWorkingStatus = (st: PaneStatus | null | undefined): boolean =>
  st === 'running' || st === 'background' || st === 'approval'

/** Every chat that works or waits for an approval, across projects in their order. */
export function workingChats<W extends Pick<Workspace, 'panes'>>(
  workspaces: readonly W[],
  status: (paneId: string) => PaneStatus | null | undefined
): { pane: W['panes'][number]; ws: W }[] {
  return workspaces.flatMap((ws) =>
    ws.panes.filter((p) => !p.shell && isWorkingStatus(status(p.id))).map((pane) => ({ pane, ws }))
  )
}
