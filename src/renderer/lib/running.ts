// The Running page: everything Wraithgrid keeps running in the background, grouped (chats, side
// chats, terminals, dev servers), each with what it is, where, since when and whether a Stop
// should ask first. Built from what main and the pty host report (`chat:alive`, `pty:list`)
// plus the window's own state; pure, so the rules are tested apart from the page.
import type { AliveChat, HostPane } from '@shared/ipc-contract'
import {
  drawerOwnerId,
  drawerPaneId,
  isSidePaneId,
  ownerPaneId,
  type AgentCli,
  type PaneStatus,
  type PaneView,
  type Workspace
} from '@shared/types'

export type RunKind = 'chat' | 'side' | 'terminal' | 'server'

/** What main and the host said, last time they were asked. */
export interface RunningSnapshot {
  chats: AliveChat[]
  host: HostPane[]
  at: number
}

export type RunState =
  'approval' | 'login' | 'working' | 'idle' | 'command' | 'prompt' | 'running' | 'starting'

export interface RunRow {
  kind: RunKind
  /** The process's id: what Stop ends (a pane id, `<id>-side`, `<id>-drawer`). */
  id: string
  /** The pane Enter opens; null when it is in no project any more. */
  openId: string | null
  title: string
  /** Its project's name, or '' when unknown. */
  where: string
  /** The CLI's mark; null for shells and servers. */
  cli: AgentCli | null
  state: RunState
  word: string
  since: number | null
  /** A Stop asks first: a turn or a command would be cut short. */
  confirm: boolean
  /** "Stop idle" takes it: an idle chat, or a shell with nothing running in front. */
  idle: boolean
}

export interface RunGroups {
  chats: RunRow[]
  side: RunRow[]
  terminals: RunRow[]
  servers: RunRow[]
}

export interface RunningInput {
  workspaces: Pick<Workspace, 'id' | 'name' | 'panes' | 'actions' | 'machineId'>[]
  accounts: { id: string; cli: AgentCli }[]
  runtime: Record<
    string,
    { status: PaneStatus; started: boolean; exit: unknown; startedAt: number | null } | undefined
  >
  /** A pane's view as the store decides it (`paneView`). */
  viewOf: (paneId: string) => PaneView
  snapshot: RunningSnapshot | null
  /** Drawer shells mounted, by chat pane id. */
  drawerLive: Record<string, true>
  previews: Record<string, { state: 'idle' | 'starting' | 'running' | 'stopped' } | undefined>
}

export const RUN_WORD: Record<RunState, string> = {
  approval: 'Waiting for approval',
  login: 'Waiting for sign-in',
  working: 'Working',
  idle: 'Idle',
  command: 'Running a command',
  prompt: 'At the prompt',
  running: 'Running',
  starting: 'Starting'
}

/** Needs you, then working, then the rest. */
const RANK: Record<RunState, number> = {
  approval: 0,
  login: 0,
  working: 1,
  command: 1,
  starting: 2,
  running: 2,
  prompt: 3,
  idle: 3
}

function sortRows(rows: RunRow[]): RunRow[] {
  return rows.sort(
    (a, b) =>
      RANK[a.state] - RANK[b.state] ||
      (a.since ?? Infinity) - (b.since ?? Infinity) ||
      a.title.localeCompare(b.title) ||
      a.id.localeCompare(b.id)
  )
}

function chatState(status: PaneStatus | undefined, busy: boolean): RunState {
  if (status === 'approval') return 'approval'
  if (status === 'login') return 'login'
  if (busy || status === 'running' || status === 'starting' || status === 'background')
    return 'working'
  return 'idle'
}

/** A shell: by its foreground job when known; else running, which Stop idle leaves alone. */
function shellState(foreground: boolean | null | undefined): RunState {
  return foreground === true ? 'command' : foreground === false ? 'prompt' : 'running'
}

const row = (r: Omit<RunRow, 'word'>): RunRow => ({ ...r, word: RUN_WORD[r.state] })

export function runningGroups(input: RunningInput): RunGroups {
  const { workspaces, runtime, snapshot } = input
  const paneById = new Map(
    workspaces.flatMap((ws) => ws.panes.map((pane) => [pane.id, { pane, ws }] as const))
  )
  const cliOf = (accountId: string | null): AgentCli | null =>
    input.accounts.find((a) => a.id === accountId)?.cli ?? null
  const groups: RunGroups = { chats: [], side: [], terminals: [], servers: [] }

  for (const c of snapshot?.chats ?? []) {
    const found = paneById.get(ownerPaneId(c.paneId))
    const busy = c.busy
    if (isSidePaneId(c.paneId)) {
      groups.side.push(
        row({
          kind: 'side',
          id: c.paneId,
          openId: found ? found.pane.id : null,
          title: found ? `Side chat in “${found.pane.title}”` : 'Side chat',
          where: found?.ws.name ?? '',
          cli: found ? cliOf(found.pane.accountId) : null,
          state: busy ? 'working' : 'idle',
          since: c.startedAt || null,
          confirm: busy,
          // Closing a side chat loses it (it is never saved): only ever stopped one by one.
          idle: false
        })
      )
      continue
    }
    const state = chatState(found ? runtime[c.paneId]?.status : undefined, busy)
    groups.chats.push(
      row({
        kind: 'chat',
        id: c.paneId,
        openId: found ? c.paneId : null,
        title: found?.pane.title ?? 'A closed chat',
        where: found?.ws.name ?? '',
        cli: found ? cliOf(found.pane.accountId) : null,
        state,
        since: c.startedAt || null,
        confirm: state !== 'idle',
        idle: state === 'idle'
      })
    )
  }

  // Terminals: what this computer's host keeps (any project, even ones not opened since
  // launch), then what this window runs on a machine (that host is not asked).
  const seen = new Set<string>()
  const terminal = (
    id: string,
    foreground: boolean | null | undefined,
    hostState?: string
  ): void => {
    if (seen.has(id)) return
    seen.add(id)
    const owner = drawerOwnerId(id)
    const drawer = owner !== id
    const found = paneById.get(owner)
    const agent = !drawer && !!found && !found.pane.shell && !!found.pane.accountId
    let state: RunState
    if (agent) {
      const st = runtime[id]?.status
      state =
        st === 'approval' || st === 'login'
          ? st
          : st === 'running' || st === 'starting' || st === 'background' || hostState === 'running'
            ? 'working'
            : hostState === 'blocked'
              ? 'approval'
              : 'idle'
    } else state = shellState(foreground)
    const action =
      !drawer && found?.pane.shell && found.ws.actions.some((a) => a.name === found.pane.title)
    groups.terminals.push(
      row({
        kind: 'terminal',
        id,
        openId: found ? owner : null,
        title: drawer
          ? `Terminal in “${found?.pane.title ?? 'a closed chat'}”`
          : (found?.pane.title ?? 'A closed terminal') + (action ? ' (project action)' : ''),
        where: found?.ws.name ?? '',
        cli: agent ? cliOf(found.pane.accountId) : null,
        state,
        since: drawer ? null : (runtime[id]?.startedAt ?? null),
        // A shell asks only when a job is known to run; an agent when it works or waits.
        confirm: agent ? state !== 'idle' : state === 'command',
        idle: !agent && state === 'prompt'
      })
    )
  }
  for (const h of snapshot?.host ?? []) {
    if (h.state === 'exited') continue
    terminal(h.paneId, h.foreground, h.state)
  }
  for (const [paneId, { pane, ws }] of paneById) {
    if (!ws.machineId) continue
    const rt = runtime[paneId]
    if (rt?.started && !rt.exit && input.viewOf(paneId) === 'terminal' && pane.view !== 'preview')
      terminal(paneId, null)
    if (input.drawerLive[paneId]) terminal(drawerPaneId(paneId), null)
  }

  for (const [paneId, p] of Object.entries(input.previews)) {
    if (p?.state !== 'running' && p?.state !== 'starting') continue
    const found = paneById.get(paneId)
    groups.servers.push(
      row({
        kind: 'server',
        id: paneId,
        openId: found ? paneId : null,
        title: found?.pane.title ?? 'Preview',
        where: found?.ws.name ?? '',
        cli: null,
        state: p.state,
        since: runtime[paneId]?.startedAt ?? null,
        confirm: false,
        idle: false
      })
    )
  }

  sortRows(groups.chats)
  sortRows(groups.side)
  sortRows(groups.terminals)
  sortRows(groups.servers)
  return groups
}

export function allRows(g: RunGroups): RunRow[] {
  return [...g.chats, ...g.side, ...g.terminals, ...g.servers]
}

/** The sidebar's count beside Running. */
export function runningCount(g: RunGroups): number {
  return allRows(g).length
}

/** What "Stop idle" stops. */
export function idleRows(g: RunGroups): RunRow[] {
  return allRows(g).filter((r) => r.idle)
}

const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`

function joinAnd(parts: string[]): string {
  if (parts.length <= 1) return parts[0] ?? ''
  return `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`
}

/** "3 chats, 2 terminals and 1 dev server" (side chats count as chats); '' when nothing. */
export function countText(rows: RunRow[]): string {
  const chats = rows.filter((r) => r.kind === 'chat' || r.kind === 'side').length
  const terms = rows.filter((r) => r.kind === 'terminal').length
  const servers = rows.filter((r) => r.kind === 'server').length
  return joinAnd(
    [
      chats ? plural(chats, 'chat', 'chats') : '',
      terms ? plural(terms, 'terminal', 'terminals') : '',
      servers ? plural(servers, 'dev server', 'dev servers') : ''
    ].filter(Boolean)
  )
}

/** The question before Stop all (or Stop idle): what goes, and that it can't be undone. */
export function stopManyText(rows: RunRow[]): { title: string; body: string } {
  const working = rows.some((r) => r.confirm)
  return {
    title: `Stop ${countText(rows)}?`,
    body: `${working ? 'Working turns and running commands are cancelled. ' : ''}This can’t be undone; chats stay in the sidebar and start again on their next message.`
  }
}

/** The question before stopping one row, or null when it may stop at once. */
export function stopOneText(r: RunRow): { title: string; body: string } | null {
  if (!r.confirm) return null
  const body =
    r.kind === 'terminal' && r.cli === null
      ? 'The command running in it is ended. This can’t be undone.'
      : 'The current turn is cancelled. This can’t be undone.'
  return { title: `Stop ${r.title}?`, body }
}

/** "since 12:04" today, "since 6 Dec" before; '' when unknown. */
export function sinceLabel(
  at: number | null,
  now: number,
  time: (at: number) => string,
  day: (at: number) => string
): string {
  if (at === null || at <= 0) return ''
  const a = new Date(at)
  const b = new Date(now)
  const today =
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  return `since ${today ? time(at) : day(at)}`
}

/** The snapshot as it will be once a stop has gone through (shown until the next ask). */
export function withoutStopped(s: RunningSnapshot, kind: RunKind, id: string): RunningSnapshot {
  if (kind === 'chat' || kind === 'side')
    return { ...s, chats: s.chats.filter((c) => c.paneId !== id) }
  if (kind === 'terminal') return { ...s, host: s.host.filter((h) => h.paneId !== id) }
  return s
}
