// Fork from a reply and side chats: which items go, the seed their first message carries (the
// rewind seed machinery, #170), the new chat's settings, and a side chat's id, start, sends,
// Add-to-chat source and end. Store tests use a fake api that records every call.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { defaultConfig } from '@shared/schema'
import { voiceSpeakArgs, type WraithApi } from '@shared/ipc-contract'
import {
  drawerOwnerId,
  isSidePaneId,
  ownerPaneId,
  sidePaneId,
  type Account,
  type Config,
  type Pane,
  type Workspace
} from '@shared/types'
import { createAppStore, findPane } from '../../src/renderer/app/store'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { PtyBus } from '../../src/renderer/lib/pty-bus'
import { RectRegistry } from '../../src/renderer/lib/scheduling'
import { EMPTY_THREAD, withSeed, type ChatItem } from '../../src/renderer/lib/chat-thread'
import {
  FORK_SEED_HEADER,
  SIDE_SEED_HEADER,
  forkDivider,
  forkItems,
  forkSeed,
  forkTitle,
  sideCommand,
  sideSeed
} from '../../src/renderer/lib/fork'
import { buildSlashItems, rankSlash } from '../../src/renderer/lib/slash'

const user = (id: string, text: string): ChatItem => ({ kind: 'user', id, text, images: 0 })
const agent = (id: string, text: string): ChatItem => ({ kind: 'assistant', id, text })
const tool = (id: string): ChatItem => ({
  kind: 'tool',
  id,
  name: 'Bash',
  toolKind: 'shell',
  subtitle: 'ls',
  preview: null,
  output: 'SECRET-OUTPUT',
  isError: false,
  approval: null
})

const ITEMS: ChatItem[] = [
  user('u-1', 'Why does login fail?'),
  { kind: 'thinking', id: 't-1', text: 'PRIVATE THOUGHT' },
  tool('x-1'),
  agent('a-1', 'The token expires early.'),
  { kind: 'turn', id: 'tn-1', costUsd: null, durationMs: 10, error: null },
  user('u-2', 'Fix it'),
  agent('a-2', 'Fixed in auth.ts.')
]

describe('forkItems', () => {
  it('takes the conversation up to and including the reply', () => {
    expect(forkItems(ITEMS, 'a-1')!.map((i) => i.id)).toEqual(['u-1', 't-1', 'x-1', 'a-1'])
    expect(forkItems(ITEMS, 'a-2')).toHaveLength(ITEMS.length)
  })

  it('takes all of it for the whole chat, and nothing for a reply that is gone', () => {
    expect(forkItems(ITEMS, null)).toEqual(ITEMS)
    expect(forkItems([], null)).toBeNull()
    expect(forkItems(ITEMS, 'a-9')).toBeNull()
    // Only an answer is a place to fork from.
    expect(forkItems(ITEMS, 'u-2')).toBeNull()
  })
})

describe('the fork and side seeds', () => {
  it('carry the messages as text (no thoughts or tool output), under their own header', () => {
    const seed = forkSeed(forkItems(ITEMS, 'a-1')!, 'claude')
    expect(seed.startsWith(FORK_SEED_HEADER)).toBe(true)
    expect(seed).toContain('user: Why does login fail?')
    expect(seed).toContain('assistant: The token expires early.')
    expect(seed).not.toContain('Fix it')
    expect(seed).not.toContain('PRIVATE')
    expect(seed).not.toContain('SECRET-OUTPUT')
    expect(sideSeed(ITEMS, 'codex').startsWith(SIDE_SEED_HEADER)).toBe(true)
    expect(forkSeed([], 'claude')).toBe('')
  })

  it('names a fork once and marks where it begins', () => {
    expect(forkTitle('Fix the login bug')).toBe('Fix the login bug (fork)')
    expect(forkTitle('Fix the login bug (fork)')).toBe('Fix the login bug (fork)')
    expect(forkTitle('x'.repeat(200))).toHaveLength(128)
    expect(forkTitle('  ')).toBe('Chat (fork)')
    expect(forkDivider('Fix it', new Date(2026, 11, 9, 14, 5))).toMatch(
      /^Forked from “Fix it” · new session · /
    )
  })
})

describe('sideCommand', () => {
  it('reads /side and /btw with their question and the quotes above it', () => {
    expect(sideCommand('/side what is this?')).toEqual({ question: 'what is this?', quote: null })
    expect(sideCommand('/btw  why\nnot?')).toEqual({ question: 'why\nnot?', quote: null })
    expect(sideCommand('/side')).toEqual({ question: '', quote: null })
    expect(sideCommand('> the token\n> expires\n\n/side meaning?')).toEqual({
      question: 'meaning?',
      quote: 'the token\nexpires'
    })
  })

  it('leaves every other message alone', () => {
    expect(sideCommand('/sidebar')).toBeNull()
    expect(sideCommand('please /side this')).toBeNull()
    expect(sideCommand('/new')).toBeNull()
    expect(sideCommand('hello')).toBeNull()
  })

  it('is in the / menu as a Wraithgrid command, also found as btw', () => {
    const items = buildSlashItems(
      [{ name: 'btw', description: 'theirs', argumentHint: '', aliases: [], builtin: true }],
      []
    )
    const side = items.filter((i) => i.name === 'side' || i.name === 'btw')
    expect(side).toEqual([expect.objectContaining({ name: 'side', group: 'app' })])
    expect(side[0]!.argumentHint).not.toBe('')
    expect(rankSlash(items, 'btw')[0]!.name).toBe('side')
  })
})

describe('side chat ids', () => {
  it('map back to their chat like a drawer does', () => {
    expect(sidePaneId('p-0123456789')).toBe('p-0123456789-side')
    expect(isSidePaneId('p-0123456789-side')).toBe(true)
    expect(isSidePaneId('p-0123456789')).toBe(false)
    expect(ownerPaneId('p-0123456789-side')).toBe('p-0123456789')
    expect(ownerPaneId('p-0123456789-drawer')).toBe('p-0123456789')
    expect(ownerPaneId('p-0123456789')).toBe('p-0123456789')
    expect(drawerOwnerId('p-0123456789-side')).toBe('p-0123456789-side')
    // Still a valid id at the longest.
    const long = sidePaneId('p'.repeat(64))
    expect(long).toHaveLength(64)
    expect(/^[A-Za-z0-9_-]{1,64}$/.test(long)).toBe(true)
  })
})

describe('voice:speak payload', () => {
  it('takes text up to the cap, nothing else', () => {
    expect(voiceSpeakArgs.safeParse({ text: 'hi' }).success).toBe(true)
    expect(voiceSpeakArgs.safeParse({ text: '' }).success).toBe(false)
    expect(voiceSpeakArgs.safeParse({ text: 'x'.repeat(20_001) }).success).toBe(false)
    expect(voiceSpeakArgs.safeParse({}).success).toBe(false)
  })
})

// ---- Store ----------------------------------------------------------------------------------

/** `chat.start` answers this error while it is set. */
const startError: { now: string | null } = { now: null }

function fakeApi(): { api: WraithApi; calls: unknown[][] } {
  const calls: unknown[][] = []
  const group = (name: string): unknown =>
    new Proxy(
      {},
      {
        get:
          (_t, key: string) =>
          (...args: unknown[]) => {
            calls.push([`${name}.${key}`, ...args])
            if (key.startsWith('on')) return () => {}
            if (name === 'chat' && key === 'load') return Promise.resolve(null)
            if (name === 'chat' && key === 'start' && startError.now)
              return Promise.resolve({ ok: false, error: startError.now })
            return Promise.resolve({ ok: true, pid: 1, attached: false })
          }
      }
    )
  const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
  return { api, calls }
}

const account = { id: 'a1', name: 'Work', cli: 'claude', signedIn: true } as unknown as Account

function setup() {
  const { api, calls } = fakeApi()
  const chat = new ChatBus(api.chat)
  const store = createAppStore({ api, bus: new PtyBus(api.pty), chat, rects: new RectRegistry() })
  const base = defaultConfig()
  const pane: Pane = {
    id: 'p-old',
    accountId: 'a1',
    cwd: '/home/u/.wraithgrid/worktrees/proj/fix-1',
    args: ['--verbose'],
    shell: false,
    title: 'Fix the login bug',
    resume: true,
    hasConversation: true,
    view: 'chat',
    chatSessionId: 'sess-1',
    model: 'opus',
    effort: 'high',
    chatMode: 'acceptEdits',
    teamAgentId: null,
    pinned: true,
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
  const config: Config = { ...base, accounts: [account], workspaces: [ws], activeWorkspace: ws.id }
  store.setState({ config, focusedPaneId: 'p-old' })
  chat.begin('p-old', { ...EMPTY_THREAD, items: ITEMS, seq: 9, restored: ITEMS.length })
  return { store, chat, calls }
}

const sends = (calls: unknown[][], paneId: string): string[] =>
  calls.filter((c) => c[0] === 'chat.send' && c[1] === paneId).map((c) => c[2] as string)

afterEach(() => {
  vi.useRealTimers()
  startError.now = null
})

describe('forkChat', () => {
  it('opens a new chat with the same settings whose first message carries the conversation', () => {
    const s = setup()
    const id = s.store.getState().forkChat('p-old', 'a-1')!
    expect(id).toBeTruthy()
    expect(id).not.toBe('p-old')
    const fork = findPane(s.store.getState().config, id)!.pane
    expect(fork).toMatchObject({
      accountId: 'a1',
      cwd: '/home/u/.wraithgrid/worktrees/proj/fix-1',
      args: ['--verbose'],
      title: 'Fix the login bug (fork)',
      model: 'opus',
      effort: 'high',
      chatMode: 'acceptEdits',
      chatSessionId: null,
      hasConversation: false,
      view: 'chat',
      pinned: false
    })
    expect(s.store.getState().focusedPaneId).toBe(id)

    // The view shows what it carries, then a divider; nothing after the reply.
    const t = s.chat.thread(id)
    expect(t.items.map((i) => i.id).slice(0, 4)).toEqual(['u-1', 't-1', 'x-1', 'a-1'])
    expect(t.items.at(-1)).toMatchObject({ kind: 'notice', level: 'divider' })
    expect(t.items).toHaveLength(5)
    expect(t.restored).toBe(4)
    expect(t.seed).toBe(forkSeed(ITEMS.slice(0, 4), 'claude'))

    // The first message goes with the seed, once; the bubble shows only what was typed.
    s.store.getState().chatSend(id, 'Try a refresh token instead', [])
    expect(sends(s.calls, id)).toEqual([withSeed(t.seed, 'Try a refresh token instead')])
    expect(s.chat.thread(id).seed).toBeNull()
    expect(s.chat.thread(id).items.at(-1)).toMatchObject({
      kind: 'user',
      text: 'Try a refresh token instead'
    })
    // The new message's id never repeats one it carried.
    expect(new Set(s.chat.thread(id).items.map((i) => i.id)).size).toBe(
      s.chat.thread(id).items.length
    )
  })

  it('leaves the original untouched', () => {
    const s = setup()
    const before = s.store.getState().config.workspaces[0]!.panes[0]!
    s.store.getState().forkChat('p-old', 'a-1')
    const ws = s.store.getState().config.workspaces[0]!
    expect(ws.panes[0]).toEqual(before)
    expect(ws.panes).toHaveLength(2)
    expect(ws.history).toHaveLength(0)
    expect(s.chat.thread('p-old').items).toEqual(ITEMS)
    expect(s.calls.some((c) => c[0] === 'chat.stop' && c[1] === 'p-old')).toBe(false)
  })

  it('forks the whole chat, but not while an answer runs', () => {
    const s = setup()
    const id = s.store.getState().forkChat('p-old', null)!
    expect(s.chat.thread(id).seed).toContain('Fixed in auth.ts.')
    s.chat.send('p-old', 'more', [])
    expect(s.store.getState().forkChat('p-old', null)).toBeNull()
    expect(s.chat.thread('p-old').items.at(-1)).toMatchObject({ kind: 'notice' })
    // From a settled reply it still works.
    expect(s.store.getState().forkChat('p-old', 'a-1')).toBeTruthy()
  })

  it('says so when the reply is gone', () => {
    const s = setup()
    expect(s.store.getState().forkChat('p-old', 'a-9')).toBeNull()
    expect(s.store.getState().config.workspaces[0]!.panes).toHaveLength(1)
  })
})

describe('side chats', () => {
  it('start as <paneId>-side with the chat account, folder and model, seeded, quote above', async () => {
    const s = setup()
    const err = await s.store.getState().openSideChat('p-old', 'What expires?', 'The token')
    expect(err).toBeNull()
    const side = s.store.getState().sideChats['p-old']!
    expect(side).toMatchObject({ id: 'p-old-side', started: true, error: null })
    const start = s.calls.find((c) => c[0] === 'chat.start')![1]
    expect(start).toEqual({
      paneId: 'p-old-side',
      accountId: 'a1',
      cwd: '/home/u/.wraithgrid/worktrees/proj/fix-1',
      args: ['--verbose'],
      sessionId: null,
      continueLast: false,
      model: 'opus',
      effort: 'high',
      mode: 'acceptEdits'
    })
    const seed = sideSeed(ITEMS, 'claude')
    expect(sends(s.calls, 'p-old-side')).toEqual([withSeed(seed, '> The token\n\nWhat expires?')])
    // The main chat is not touched.
    expect(sends(s.calls, 'p-old')).toEqual([])
    expect(s.chat.thread('p-old').items).toEqual(ITEMS)

    // Later questions go to the same session without the seed.
    await s.store.getState().openSideChat('p-old', 'And then?', null)
    s.store.getState().sideChatSend('p-old', 'Thanks')
    expect(sends(s.calls, 'p-old-side').slice(1)).toEqual(['And then?', 'Thanks'])
    expect(s.calls.filter((c) => c[0] === 'chat.start')).toHaveLength(1)
  })

  it('opens without a question and sends what is typed first, with the seed', async () => {
    const s = setup()
    const open = s.store.getState().openSideChat('p-old', '', null)
    // Typed while its CLI starts: sent once it is up.
    s.store.getState().sideChatSend('p-old', 'Early question')
    await open
    expect(sends(s.calls, 'p-old-side')).toEqual([
      withSeed(sideSeed(ITEMS, 'claude'), 'Early question')
    ])
  })

  it('is never saved, and closing it ends its session', async () => {
    vi.useFakeTimers()
    const s = setup()
    await s.store.getState().openSideChat('p-old', 'Q', null)
    vi.advanceTimersByTime(5000)
    s.chat.flush()
    expect(s.calls.some((c) => c[0] === 'chat.save' && c[1] === 'p-old-side')).toBe(false)
    expect(s.calls.some((c) => c[0] === 'chat.load' && c[1] === 'p-old-side')).toBe(false)
    s.store.getState().closeSideChat('p-old')
    expect(s.store.getState().sideChats['p-old']).toBeUndefined()
    expect(s.calls).toContainEqual(['chat.stop', 'p-old-side', true])
    expect(s.chat.thread('p-old-side').items).toEqual([])
  })

  it('says why it could not start, and starts again when asked', async () => {
    const s = setup()
    startError.now = 'claude is not installed'
    expect(await s.store.getState().openSideChat('p-old', 'Q', null)).toBe(
      'claude is not installed'
    )
    expect(s.store.getState().sideChats['p-old']).toMatchObject({
      started: false,
      error: 'claude is not installed'
    })
    // Nothing typed meanwhile is sent anywhere.
    s.store.getState().sideChatSend('p-old', 'lost?')
    expect(sends(s.calls, 'p-old-side')).toEqual([])
    startError.now = null
    expect(await s.store.getState().openSideChat('p-old', 'Again', null)).toBeNull()
    expect(s.store.getState().sideChats['p-old']).toMatchObject({ started: true, error: null })
    expect(sends(s.calls, 'p-old-side')).toEqual([withSeed(sideSeed(ITEMS, 'claude'), 'Again')])
  })

  it('ends with its chat', async () => {
    const s = setup()
    await s.store.getState().openSideChat('p-old', 'Q', null)
    s.store.getState().closePane('p-old', true)
    expect(s.store.getState().sideChats['p-old']).toBeUndefined()
    expect(s.calls).toContainEqual(['chat.stop', 'p-old-side', true])
  })

  it('a remote project has none (its chats are terminals there)', async () => {
    const s = setup()
    s.store.setState({
      config: {
        ...s.store.getState().config,
        workspaces: s.store
          .getState()
          .config.workspaces.map((w) => ({ ...w, machineId: 'm1' }) as Workspace)
      }
    })
    expect(await s.store.getState().openSideChat('p-old', 'Q', null)).toBeTruthy()
    expect(s.store.getState().sideChats['p-old']).toBeUndefined()
    expect(s.calls.some((c) => c[0] === 'chat.start')).toBe(false)
  })
})
