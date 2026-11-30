// A project's team (#79): its saved agents, what Start team does with each, and what to warn
// about first. Pure: the store runs the plan.
import { contractHome, slugify } from '@shared/paths'
import type { Account, Pane, TeamAgent, Workspace } from '@shared/types'
import type { WorktreePort } from '@shared/worktree-setup'
import type { AccountLimits } from '@shared/usage'
import { peakUse } from './auto-switch'

/**
 * A folder Wraithgrid made with "Work on a new branch" (main saves them home-relative): under the
 * usual root, or known by the port it got (`made`) when Settings puts worktrees elsewhere.
 */
export function isWorktreeCwd(cwd: string, made: readonly WorktreePort[] = []): boolean {
  return (
    cwd.replace(/\\/g, '/').startsWith('~/.wraithgrid/worktrees/') ||
    made.some((w) => w.dir === cwd)
  )
}

/** Where a new worktree goes, as shown: the folder chosen in Settings, else the usual root. */
export const worktreeRootLabel = (chosen: string): string =>
  chosen.trim().replace(/[\\/]+$/, '') || '~/.wraithgrid/worktrees'

/** A folder that may be a worktree in the chosen folder: `<chosen>/<repo>/<branch>`. Main knows. */
export function maybeWorktreeCwd(cwd: string, chosen: string, home: string): boolean {
  if (!chosen.trim()) return false
  const root = `${contractHome(worktreeRootLabel(chosen), home).replace(/\\/g, '/')}/`
  const dir = cwd.replace(/\\/g, '/')
  return dir.startsWith(root) && dir.slice(root.length).split('/').filter(Boolean).length === 2
}

/**
 * Where a project's work happens (#109): its saved folder, else the folder of its newest open
 * chat, else of its last closed one; never a branch folder Wraithgrid made. null: none at all.
 */
export function projectFolder(
  ws: Pick<Workspace, 'folder' | 'panes' | 'history'> & Partial<Pick<Workspace, 'worktreePorts'>>
): string | null {
  if (ws.folder) return ws.folder
  const usable = (p: Pane): boolean =>
    !p.shell && !!p.cwd && !isWorktreeCwd(p.cwd, ws.worktreePorts)
  const open = ws.panes.findLast(usable)
  if (open) return open.cwd
  const closed = [...ws.history].sort((a, b) => b.closedAt - a.closedAt).find((h) => usable(h.pane))
  return closed?.pane.cwd ?? null
}

/** The agent's own branch: `team/<role>` (its worktree folder is `team-<role>`). */
export function teamBranch(role: string): string {
  return `team/${slugify(role) || 'agent'}`
}

export type TeamStep =
  /** Already open: focus it rather than start it twice. */
  | { kind: 'focus'; agent: TeamAgent; paneId: string }
  | { kind: 'start'; agent: TeamAgent; account: Account }
  /** Its account was removed: skipped. */
  | { kind: 'skip'; agent: TeamAgent }

export function planTeam(
  team: readonly TeamAgent[],
  accounts: readonly Account[],
  panes: readonly Pane[]
): TeamStep[] {
  return team.map((agent): TeamStep => {
    const open = panes.find((p) => p.teamAgentId === agent.id)
    if (open) return { kind: 'focus', agent, paneId: open.id }
    const account = accounts.find((a) => a.id === agent.accountId)
    return account ? { kind: 'start', agent, account } : { kind: 'skip', agent }
  })
}

/** Why some agents may not run: a missing account, or one at its 5-hour or weekly limit. */
export function teamWarnings(
  steps: readonly TeamStep[],
  limits: Record<string, AccountLimits>,
  now: number
): { agent: TeamAgent; text: string }[] {
  const out: { agent: TeamAgent; text: string }[] = []
  for (const s of steps) {
    if (s.kind === 'skip') out.push({ agent: s.agent, text: 'account missing · skipped' })
    if (s.kind !== 'start') continue
    const peak = peakUse(limits[s.account.id], now)
    if (peak && peak.pct >= 100)
      out.push({ agent: s.agent, text: `${peak.window} limit ${peak.pct}%` })
  }
  return out
}

/** The team's open panes, in the team's order. */
export function teamPaneIds(team: readonly TeamAgent[], panes: readonly Pane[]): string[] {
  return team.flatMap((a) => panes.filter((p) => p.teamAgentId === a.id).map((p) => p.id))
}

/** Accounts that two or more agents use: they share its limit (#100). */
export function sharedAccounts(
  team: readonly TeamAgent[]
): { accountId: string; roles: string[] }[] {
  const by = new Map<string, string[]>()
  for (const a of team)
    if (a.accountId) by.set(a.accountId, [...(by.get(a.accountId) ?? []), a.role])
  return [...by]
    .filter(([, roles]) => roles.length > 1)
    .map(([accountId, roles]) => ({ accountId, roles }))
}
