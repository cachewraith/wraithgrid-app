import { describe, expect, it } from 'vitest'
import { aliveChatSchema, hostPaneSchema, parseRows } from '@shared/ipc-contract'
import type { PaneStatus, PaneView } from '@shared/types'
import {
  countText,
  idleRows,
  runningCount,
  runningGroups,
  sinceLabel,
  stopManyText,
  stopOneText,
  withoutStopped,
  type RunningInput,
  type RunningSnapshot
} from '../../src/renderer/lib/running'

type Ws = RunningInput['workspaces'][number]
type P = Ws['panes'][number]

function pane(id: string, over: Partial<P> = {}): P {
  return {
    id,
    accountId: 'acc',
    cwd: '~/w',
    args: [],
    shell: false,
    title: `Chat ${id}`,
    view: 'chat',
    ...over
  } as P
}

function input(over: Partial<RunningInput> & { panes?: P[]; machine?: string } = {}): RunningInput {
  const panes = over.panes ?? []
  const ws = {
    id: 'w1',
    name: 'Shop',
    panes,
    actions: [{ id: 'a1', name: 'Dev server', command: 'npm run dev' }],
    machineId: over.machine ?? null
  } as unknown as Ws
  return {
    workspaces: [ws],
    accounts: [{ id: 'acc', cli: 'claude' }],
    runtime: {},
    viewOf: (id) => (panes.find((p) => p.id === id)?.view ?? 'terminal') as PaneView,
    snapshot: { chats: [], host: [], at: 0 },
    drawerLive: {},
    previews: {},
    ...over
  }
}

const rt = (status: PaneStatus, startedAt: number | null = 100) => ({
  status,
  started: true,
  exit: null,
  startedAt
})

describe('running chats', () => {
  it('lists every live chat with its state, needs-you first, and what a Stop asks', () => {
    const g = runningGroups(
      input({
        panes: [pane('c1'), pane('c2'), pane('c3')],
        runtime: { c1: rt('idle'), c2: rt('running'), c3: rt('approval') },
        snapshot: {
          chats: [
            { paneId: 'c1', pid: 1, busy: false, startedAt: 10 },
            { paneId: 'c2', pid: 2, busy: true, startedAt: 20 },
            { paneId: 'c3', pid: 3, busy: true, startedAt: 30 }
          ],
          host: [],
          at: 0
        }
      })
    )
    expect(g.chats.map((r) => [r.id, r.word, r.confirm, r.idle])).toEqual([
      ['c3', 'Waiting for approval', true, false],
      ['c2', 'Working', true, false],
      ['c1', 'Idle', false, true]
    ])
    expect(g.chats[0]).toMatchObject({ where: 'Shop', cli: 'claude', openId: 'c3', since: 30 })
    expect(stopOneText(g.chats[1]!)).toEqual({
      title: 'Stop Chat c2?',
      body: 'The current turn is cancelled. This can’t be undone.'
    })
    expect(stopOneText(g.chats[2]!)).toBeNull()
  })

  it('a chat only saved, not running, is not listed', () => {
    const g = runningGroups(input({ panes: [pane('c1')], runtime: { c1: rt('idle') } }))
    expect(runningCount(g)).toBe(0)
  })

  it('a session of a chat no longer open still shows, to be stopped', () => {
    const g = runningGroups(
      input({
        snapshot: {
          chats: [{ paneId: 'gone', pid: 1, busy: false, startedAt: 5 }],
          host: [],
          at: 0
        }
      })
    )
    expect(g.chats[0]).toMatchObject({ title: 'A closed chat', openId: null, where: '' })
  })

  it('side chats are their own group, named after their chat, never stopped as idle', () => {
    const g = runningGroups(
      input({
        panes: [pane('c1')],
        snapshot: {
          chats: [{ paneId: 'c1-side', pid: 9, busy: false, startedAt: 5 }],
          host: [],
          at: 0
        }
      })
    )
    expect(g.chats).toEqual([])
    expect(g.side[0]).toMatchObject({
      kind: 'side',
      id: 'c1-side',
      openId: 'c1',
      title: 'Side chat in “Chat c1”',
      idle: false
    })
  })
})

describe('running terminals', () => {
  const host = (paneId: string, foreground: boolean | null, state = 'idle') =>
    ({ paneId, pid: 50, state, foreground }) as RunningSnapshot['host'][number]

  it('shells say whether a command runs in front; only those at the prompt are idle', () => {
    const g = runningGroups(
      input({
        panes: [
          pane('sh1', { shell: true, accountId: null, view: 'terminal', title: 'zsh' }),
          pane('sh2', { shell: true, accountId: null, view: 'terminal', title: 'Dev server' }),
          pane('sh3', { shell: true, accountId: null, view: 'terminal', title: 'build' })
        ],
        runtime: { sh1: rt('idle', 40), sh2: rt('running', null), sh3: rt('idle') },
        snapshot: {
          chats: [],
          host: [host('sh1', false), host('sh2', true, 'running'), host('sh3', null)],
          at: 0
        }
      })
    )
    expect(g.terminals.map((r) => [r.id, r.word, r.confirm, r.idle])).toEqual([
      ['sh2', 'Running a command', true, false],
      ['sh3', 'Running', false, false],
      ['sh1', 'At the prompt', false, true]
    ])
    expect(g.terminals[0]!.title).toBe('Dev server (project action)')
    expect(g.terminals[2]!.since).toBe(40)
    expect(stopOneText(g.terminals[0]!)?.body).toMatch(/command running in it is ended/)
  })

  it('drawers belong to their chat; agent terminals go by the agent; exited panes are gone', () => {
    const g = runningGroups(
      input({
        panes: [pane('c1'), pane('a1', { view: 'terminal', title: 'claude' })],
        runtime: { a1: rt('running') },
        snapshot: {
          chats: [],
          host: [
            host('c1-drawer', false),
            host('a1', null, 'running'),
            host('old', null, 'exited')
          ],
          at: 0
        }
      })
    )
    const byId = Object.fromEntries(g.terminals.map((r) => [r.id, r]))
    expect(Object.keys(byId).sort()).toEqual(['a1', 'c1-drawer'])
    expect(byId['c1-drawer']).toMatchObject({
      title: 'Terminal in “Chat c1”',
      openId: 'c1',
      idle: true,
      since: null
    })
    expect(byId['a1']).toMatchObject({ word: 'Working', cli: 'claude', confirm: true, idle: false })
  })

  it('a host pane of no project is listed so it can be stopped', () => {
    const g = runningGroups(input({ snapshot: { chats: [], host: [host('x9', null)], at: 0 } }))
    expect(g.terminals[0]).toMatchObject({ title: 'A closed terminal', openId: null })
  })

  it('a machine’s terminals and drawers come from this window’s own state', () => {
    const g = runningGroups(
      input({
        machine: 'm1',
        panes: [
          pane('r1', { shell: true, accountId: null, view: 'terminal', title: 'remote' }),
          pane('c1')
        ],
        runtime: { r1: rt('idle', 70) },
        drawerLive: { c1: true }
      })
    )
    expect(g.terminals.map((r) => r.id).sort()).toEqual(['c1-drawer', 'r1'])
    // Nothing known about their foreground job: Stop idle leaves them alone.
    expect(g.terminals.every((r) => !r.idle && !r.confirm)).toBe(true)
  })

  it('local panes the host no longer has are not listed from the window’s state', () => {
    const g = runningGroups(
      input({
        panes: [pane('sh1', { shell: true, accountId: null, view: 'terminal' })],
        runtime: { sh1: rt('idle') }
      })
    )
    expect(g.terminals).toEqual([])
  })
})

describe('dev servers, totals and questions', () => {
  const full = () =>
    runningGroups(
      input({
        panes: [
          pane('c1'),
          pane('c2'),
          pane('p1', { view: 'preview', title: 'Preview #1', accountId: null }),
          pane('sh1', { shell: true, accountId: null, view: 'terminal' })
        ],
        runtime: { c1: rt('idle'), c2: rt('running') },
        previews: { p1: { state: 'running' }, p2: { state: 'stopped' } },
        snapshot: {
          chats: [
            { paneId: 'c1', pid: 1, busy: false, startedAt: 1 },
            { paneId: 'c2', pid: 2, busy: true, startedAt: 2 }
          ],
          host: [{ paneId: 'sh1', pid: 3, state: 'idle', foreground: false }],
          at: 0
        }
      })
    )

  it('lists running dev servers only', () => {
    expect(full().servers).toEqual([
      expect.objectContaining({ kind: 'server', id: 'p1', word: 'Running', openId: 'p1' })
    ])
  })

  it('counts and words the Stop all question, saying there is no undo', () => {
    const g = full()
    expect(runningCount(g)).toBe(4)
    expect(idleRows(g).map((r) => r.id)).toEqual(['c1', 'sh1'])
    const q = stopManyText([...g.chats, ...g.terminals, ...g.servers])
    expect(q.title).toBe('Stop 2 chats, 1 terminal and 1 dev server?')
    expect(q.body).toMatch(/^Working turns and running commands are cancelled\. /)
    expect(q.body).toMatch(/can’t be undone/)
    expect(stopManyText(idleRows(g)).body).not.toMatch(/Working turns/)
  })

  it('joins counts in plain words', () => {
    const g = full()
    expect(countText(g.chats)).toBe('2 chats')
    expect(countText([...g.terminals, ...g.servers])).toBe('1 terminal and 1 dev server')
    expect(countText([])).toBe('')
  })

  it('drops a stopped row until main and the host are asked again', () => {
    const s: RunningSnapshot = {
      chats: [{ paneId: 'c1', pid: 1, busy: false, startedAt: 1 }],
      host: [{ paneId: 'sh1', pid: 3, state: 'idle', foreground: false }],
      at: 0
    }
    expect(withoutStopped(s, 'chat', 'c1').chats).toEqual([])
    expect(withoutStopped(s, 'terminal', 'sh1').host).toEqual([])
    expect(withoutStopped(s, 'server', 'p1')).toBe(s)
  })

  it('nothing asked yet lists nothing', () => {
    expect(runningCount(runningGroups(input({ snapshot: null })))).toBe(0)
  })
})

describe('since', () => {
  const time = (at: number): string => `T${new Date(at).getHours()}`
  const day = (): string => 'D'

  it('a time today, a day before, nothing when unknown', () => {
    const now = new Date(2026, 11, 10, 15, 0).getTime()
    expect(sinceLabel(new Date(2026, 11, 10, 12, 4).getTime(), now, time, day)).toBe('since T12')
    expect(sinceLabel(new Date(2026, 11, 9, 23, 0).getTime(), now, time, day)).toBe('since D')
    expect(sinceLabel(null, now, time, day)).toBe('')
    expect(sinceLabel(0, now, time, day)).toBe('')
  })
})

describe('running IPC rows', () => {
  it('keeps valid rows and drops anything else an older main might send', () => {
    expect(
      parseRows(aliveChatSchema, [
        { paneId: 'p1', pid: 3, busy: true, startedAt: 9 },
        { paneId: 'bad id!', pid: 3, busy: true, startedAt: 9 },
        { paneId: 'p2', pid: null, busy: false, startedAt: 1 }
      ]).map((r) => r.paneId)
    ).toEqual(['p1', 'p2'])
    expect(parseRows(aliveChatSchema, null)).toEqual([])
    expect(
      parseRows(hostPaneSchema, [
        { paneId: 'sh1', pid: 4, state: 'running', foreground: true },
        { paneId: 'sh2', pid: 4, state: 'sleeping', foreground: null },
        { paneId: 'sh3', pid: 4, state: 'idle', foreground: null }
      ]).map((r) => r.paneId)
    ).toEqual(['sh1', 'sh3'])
  })
})
