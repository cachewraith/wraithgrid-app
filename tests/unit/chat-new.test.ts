import { afterEach, describe, expect, it, vi } from 'vitest'
import { defaultConfig } from '@shared/schema'
import type { Account, Config, Pane, Workspace } from '@shared/types'
import type { WraithApi } from '@shared/ipc-contract'
import { createAppStore, findPane } from '../../src/renderer/app/store'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { PtyBus } from '../../src/renderer/lib/pty-bus'
import { RectRegistry } from '../../src/renderer/lib/scheduling'
import { paneIds } from '../../src/renderer/layout/tree'

/** Every api call is recorded and answers `{ ok: true }`; listeners hand back an unsubscribe. */
function fakeApi(): { api: WraithApi; calls: string[][] } {
  const calls: string[][] = []
  const group = (name: string): unknown =>
    new Proxy(
      {},
      {
        get:
          (_t, key: string) =>
          (...args: unknown[]) => {
            calls.push([`${name}.${key}`, ...args.map(String)])
            if (key.startsWith('on')) return () => {}
            return Promise.resolve({ ok: true })
          }
      }
    )
  const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
  return { api, calls }
}

const account = { id: 'a1', name: 'Work', cli: 'claude', signedIn: true } as unknown as Account

function setup(): {
  store: ReturnType<typeof createAppStore>
  chat: ChatBus
  calls: string[][]
} {
  const { api, calls } = fakeApi()
  const chat = new ChatBus(api.chat)
  const store = createAppStore({
    api,
    bus: new PtyBus(api.pty),
    chat,
    rects: new RectRegistry()
  })
  const base = defaultConfig()
  const pane: Pane = {
    id: 'p-old',
    accountId: 'a1',
    cwd: '/home/u/proj',
    args: [],
    shell: false,
    title: 'Fix the login bug',
    resume: true,
    hasConversation: false,
    view: 'chat',
    chatSessionId: null,
    model: 'opus',
    effort: 'high',
    chatMode: 'plan',
    teamAgentId: null,
    pinned: false,
    drawer: null,
    settled: false,
    snoozeUntil: null,
    lastTurnAt: null
  }
  const ws: Workspace = {
    ...base.workspaces[0]!,
    panes: [pane],
    layout: { type: 'pane', paneId: 'p-old' },
    history: []
  }
  const config: Config = {
    ...base,
    accounts: [account],
    workspaces: [ws],
    activeWorkspace: ws.id
  }
  store.setState({
    config,
    focusedPaneId: 'p-old',
    runtime: {
      'p-old': { ...store.getState().runtime['p-old'], requested: true } as never
    }
  })
  return { store, chat, calls }
}

/** A conversation with one answered message. */
function talk(s: ReturnType<typeof setup>): void {
  s.chat.send('p-old', 'hello', [])
  s.chat.settle('p-old', 'done')
  s.store.setState({
    config: {
      ...s.store.getState().config,
      workspaces: s.store.getState().config.workspaces.map((w) => ({
        ...w,
        panes: w.panes.map((p) => ({ ...p, hasConversation: true, chatSessionId: 'sess-1' }))
      }))
    }
  })
}

afterEach(() => vi.useRealTimers())

describe('chatNew (#182)', () => {
  it('archives a chat with messages to History and carries on under a new id', () => {
    vi.useFakeTimers()
    const s = setup()
    talk(s)
    const id = s.store.getState().chatNew('p-old')
    expect(id).toBeTruthy()
    expect(id).not.toBe('p-old')

    const ws = s.store.getState().config.workspaces[0]!
    expect(ws.history).toHaveLength(1)
    const archived = ws.history[0]!.pane
    expect(archived.id).toBe('p-old')
    expect(archived.chatSessionId).toBe('sess-1')
    expect(archived.title).toBe('Fix the login bug')
    expect([archived.model, archived.effort, archived.chatMode]).toEqual(['opus', 'high', 'plan'])

    // Same place, same account and folder; a fresh conversation named by its first message.
    expect(ws.panes.map((p) => p.id)).toEqual([id])
    expect(paneIds(ws.layout)).toEqual([id])
    const next = findPane(s.store.getState().config, id!)!.pane
    expect(next).toMatchObject({
      accountId: 'a1',
      cwd: '/home/u/proj',
      chatSessionId: null,
      hasConversation: false,
      resume: true,
      model: 'opus'
    })
    expect(next.title).not.toBe('Fix the login bug')
    expect(s.chat.thread(id!).items).toHaveLength(0)
    expect(s.store.getState().focusedPaneId).toBe(id)
    expect(s.store.getState().runtime['p-old']).toBeUndefined()

    // The old view is saved, its process stopped without deleting it.
    expect(s.calls).toContainEqual(['chat.save', 'p-old', expect.any(String)])
    expect(s.calls).toContainEqual(['chat.stop', 'p-old', 'false'])
  })

  it('adds nothing to History for a chat with no message yet', () => {
    const s = setup()
    expect(s.store.getState().chatNew('p-old')).toBe('p-old')
    const ws = s.store.getState().config.workspaces[0]!
    expect(ws.history).toHaveLength(0)
    expect(ws.panes.map((p) => p.id)).toEqual(['p-old'])
  })

  it('refuses while an answer is running, and says so', () => {
    const s = setup()
    talk(s)
    s.chat.send('p-old', 'and now?', [])
    expect(s.store.getState().chatNew('p-old')).toBeNull()
    const ws = s.store.getState().config.workspaces[0]!
    expect(ws.history).toHaveLength(0)
    expect(ws.panes[0]!.id).toBe('p-old')
    const last = s.chat.thread('p-old').items.at(-1)
    expect(last).toMatchObject({ kind: 'notice' })
  })

  it('keeps the History limit', () => {
    vi.useFakeTimers()
    const s = setup()
    talk(s)
    const old = Array.from({ length: 200 }, (_, i) => ({
      pane: { ...s.store.getState().config.workspaces[0]!.panes[0]!, id: `h${i}` },
      closedAt: i
    }))
    s.store.setState({
      config: {
        ...s.store.getState().config,
        workspaces: s.store.getState().config.workspaces.map((w) => ({ ...w, history: old }))
      }
    })
    s.store.getState().chatNew('p-old')
    const history = s.store.getState().config.workspaces[0]!.history
    expect(history[0]!.pane.id).toBe('p-old')
    expect(history.length).toBeLessThan(201)
    // What fell off is deleted with its view.
    expect(s.calls).toContainEqual(['chat.stop', 'h199', 'true'])
  })
})
