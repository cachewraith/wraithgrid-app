// Idle worktree cleanup (Settings → Git and worktrees → Remove idle worktrees): which folders
// the window asks main to remove, at most once a day. Only worktrees whose chats are all closed
// or settled (and none of those running or asking), with no turn or close within the chosen
// days. Main checks every one again with git (only ours, inside the worktree folder, nothing
// uncommitted, untracked or only on that branch, untouched by git for those days) and keeps
// any it has a doubt about. Pure, so it is tested without a window.
import type { PaneStatus, Workspace } from '@shared/types'

export const CLEANUP_EVERY_MS = 86_400_000

/** Statuses that mean the chat is doing or asking something. */
const LIVE: readonly PaneStatus[] = ['starting', 'running', 'background', 'approval', 'login']

/** The folders to offer for cleanup now. `days` 0: none (off). */
export function cleanupCandidates(
  workspaces: readonly Pick<Workspace, 'machineId' | 'panes' | 'history' | 'worktreePorts'>[],
  statusOf: (paneId: string) => PaneStatus | null | undefined,
  now: number,
  days: number
): string[] {
  if (days <= 0) return []
  const idleMs = days * 86_400_000
  const out = new Set<string>()
  const blocked = new Set<string>()
  const lastUse = new Map<string, number>()
  const used = (dir: string, at: number | null): void => {
    if (at !== null) lastUse.set(dir, Math.max(lastUse.get(dir) ?? 0, at))
  }
  for (const w of workspaces) {
    if (w.machineId) continue
    for (const p of w.worktreePorts) out.add(p.dir)
    for (const p of w.panes) {
      out.add(p.cwd)
      used(p.cwd, p.lastTurnAt)
      const st = statusOf(p.id)
      if (!p.settled || (st && LIVE.includes(st))) blocked.add(p.cwd)
    }
    for (const h of w.history) {
      out.add(h.pane.cwd)
      used(h.pane.cwd, Math.max(h.closedAt, h.pane.lastTurnAt ?? 0))
    }
  }
  return [...out].filter((dir) => {
    if (blocked.has(dir)) return false
    const at = lastUse.get(dir)
    return at === undefined || now - at > idleMs
  })
}

/** "Cleaned up 2 worktrees: feat-a, feat-b" for the notice. */
export function cleanupNotice(removed: readonly string[]): string {
  const names = removed.map(
    (d) =>
      d
        .replace(/[\\/]+$/, '')
        .split(/[\\/]/)
        .pop() ?? d
  )
  const n = removed.length
  return `Cleaned up ${n} idle ${n === 1 ? 'worktree' : 'worktrees'}: ${names.join(', ')}`
}
