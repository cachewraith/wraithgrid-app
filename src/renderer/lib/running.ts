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

/**
 * What exactly runs: a chat CLI, a side chat, a shell (a terminal pane or a project action), a
 * chat's drawer shell, an agent CLI in a terminal (a pty), or a dev server.
 */
export type RunShape = 'chat' | 'side' | 'shell' | 'drawer' | 'agent' | 'server'

/** How the Running page's viewer shows a row: the chat's thread, the pty's screen, the server. */
export type PeekKind = 'chat' | 'terminal' | 'server'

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
  shape: RunShape
  /** The process's id: what Stop ends (a pane id, `<id>-side`, `<id>-drawer`). */
  id: string
  /**
   * The pane "Open in project" reveals, only when that pane shows this very process (a chat
   * pane now showing as a terminal doesn't show its chat CLI); null when none does.
   */
  openId: string | null
  /** Opening also opens the chat's terminal drawer (the row is that drawer's shell). */
  openDrawer: boolean
  /** The pane it belongs to, when it is in a project: its folder, model, saved chat. */
  paneId: string | null
  title: string
  /** What it is, in words: "Chat", "Terminal in a chat", "Agent CLI in a terminal"… */
  what: string
  /** Said before the project under the title when the group's name alone would mislead. */
  note: string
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
  /** Side chats open in a chat pane, by that pane's id (the store's `sideChats`). */
  sideChats: Record<string, { id: string } | undefined>
}

export const RUN_WORD: Record<RunState, string> = {
  approval: 'Needs you',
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
  const { workspaces, runtime, snapshot, viewOf } = input
  const paneById = new Map(
    workspaces.flatMap((ws) => ws.panes.map((pane) => [pane.id, { pane, ws }] as const))
  )
  const cliOf = (accountId: string | null): AgentCli | null =>
    input.accounts.find((a) => a.id === accountId)?.cli ?? null
  const groups: RunGroups = { chats: [], side: [], terminals: [], servers: [] }

  for (const c of snapshot?.chats ?? []) {
    const owner = ownerPaneId(c.paneId)
    const found = paneById.get(owner)
    // The pane shows this chat only while it is a chat: switched to its terminal, the pane
    // shows a pty and its runtime is that pty's, not this CLI's.
    const shown = !!found && viewOf(owner) === 'chat'
    const busy = c.busy
    if (isSidePaneId(c.paneId)) {
      // A side chat shows in its chat only while the window has it open (not after a reload).
      const open = shown && input.sideChats[owner]?.id === c.paneId
      groups.side.push(
        row({
          kind: 'side',
          shape: 'side',
          id: c.paneId,
          openId: open ? owner : null,
          openDrawer: false,
          paneId: found ? owner : null,
          title: found ? `Side chat in “${found.pane.title}”` : 'Side chat',
          what: 'Side chat',
          note: '',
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
    const state = chatState(shown ? runtime[c.paneId]?.status : undefined, busy)
    groups.chats.push(
      row({
        kind: 'chat',
        shape: 'chat',
        id: c.paneId,
        openId: shown ? c.paneId : null,
        openDrawer: false,
        paneId: found ? c.paneId : null,
        title: found?.pane.title ?? 'A closed chat',
        what: 'Chat',
        note: found && !shown ? 'Not shown: its pane is a terminal now' : '',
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
    // The pane shows this pty only as a terminal (a drawer: only under a chat). An agent pane
    // switched to its chat keeps its title and runtime, but they are the chat's now.
    const shown = !!found && viewOf(owner) === (drawer ? 'chat' : 'terminal')
    let state: RunState
    if (agent) {
      const st = shown ? runtime[id]?.status : undefined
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
    const chatTitle = found?.pane.title ?? 'a closed chat'
    groups.terminals.push(
      row({
        kind: 'terminal',
        shape: drawer ? 'drawer' : agent ? 'agent' : 'shell',
        id,
        openId: shown ? owner : null,
        openDrawer: shown && drawer,
        paneId: found ? owner : null,
        title: drawer
          ? `Terminal in “${chatTitle}”`
          : (found?.pane.title ?? 'A closed terminal') + (action ? ' (project action)' : ''),
        what: drawer
          ? 'Terminal in a chat'
          : agent
            ? 'Agent CLI in a terminal'
            : action
              ? 'Terminal (project action)'
              : 'Terminal',
        note: agent
          ? shown
            ? 'Agent CLI in a terminal'
            : 'Agent CLI in a terminal, in no pane: its pane is a chat now'
          : found && !shown
            ? drawer
              ? 'Not shown: its pane is no chat now'
              : 'Not shown in its pane'
            : '',
        where: found?.ws.name ?? '',
        cli: agent ? cliOf(found.pane.accountId) : null,
        state,
        since: drawer || !shown ? null : (runtime[id]?.startedAt ?? null),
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
    if (rt?.started && !rt.exit && viewOf(paneId) === 'terminal' && pane.view !== 'preview')
      terminal(paneId, null)
    if (input.drawerLive[paneId]) terminal(drawerPaneId(paneId), null)
  }

  for (const [paneId, p] of Object.entries(input.previews)) {
    if (p?.state !== 'running' && p?.state !== 'starting') continue
    const found = paneById.get(paneId)
    const shown = !!found && viewOf(paneId) === 'preview'
    groups.servers.push(
      row({
        kind: 'server',
        shape: 'server',
        id: paneId,
        openId: shown ? paneId : null,
        openDrawer: false,
        paneId: found ? paneId : null,
        title: found?.pane.title ?? 'Preview',
        what: 'Dev server',
        note: '',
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

/** A row's identity across polls (the selected row). */
export const rowKey = (r: Pick<RunRow, 'kind' | 'id'>): string => `${r.kind}:${r.id}`

/** What the viewer shows for a row. */
export function peekKind(r: Pick<RunRow, 'kind'>): PeekKind {
  return r.kind === 'chat' || r.kind === 'side'
    ? 'chat'
    : r.kind === 'server'
      ? 'server'
      : 'terminal'
}

/** The Open button's words, naming where it lands; null when no pane shows the process. */
export function openLabel(r: Pick<RunRow, 'openId' | 'where'>): string | null {
  if (!r.openId) return null
  return r.where ? `Open in “${r.where}”` : 'Open in its project'
}

/** What the viewer says about a row no pane shows, or '' when one does. */
export function unshownText(r: RunRow): string {
  if (r.openId) return ''
  if (!r.paneId) {
    return r.kind === 'server'
      ? 'Its preview pane was closed.'
      : `Its ${r.kind === 'terminal' && r.shape !== 'drawer' ? 'terminal' : 'chat'} was closed; the process still runs.`
  }
  if (r.shape === 'agent')
    return 'Its pane shows as a chat now, so no pane shows this terminal. It is left over: stop it unless you need it.'
  if (r.shape === 'side') return 'The side chat isn’t open in its chat any more.'
  if (r.shape === 'chat') return 'Its pane shows a terminal now, so no pane shows this chat.'
  if (r.shape === 'drawer') return 'Its pane isn’t a chat any more, so the drawer isn’t shown.'
  return 'No pane shows it.'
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
