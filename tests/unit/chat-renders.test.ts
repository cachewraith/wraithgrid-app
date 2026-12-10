// @vitest-environment happy-dom
// Long chats (#178): showing or hiding a pane and starting a turn render no settled message
// again. The real ChatView is mounted; answers and tool rows are counted where they draw.
// Type-checked by tsconfig.web.json (DOM types), not the node project.
import { act, createElement, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defaultConfig } from '@shared/schema'
import type { ChatEvent } from '@shared/chat'
import type { Account, Config, Pane, Workspace } from '@shared/types'
import type { WraithApi } from '@shared/ipc-contract'

/** Renders per answer text and per tool id, counted inside the message (not its row). */
const drawn = vi.hoisted(() => ({
  answers: new Map<string, number>(),
  tools: new Map<string, number>()
}))

vi.mock('../../src/renderer/components/chat/Markdown', async (real) => {
  const mod = await real<object>()
  return {
    ...mod,
    Markdown: ({ text }: { text: string }) => {
      drawn.answers.set(text, (drawn.answers.get(text) ?? 0) + 1)
      return createElement('div', null, text)
    }
  }
})
vi.mock('../../src/renderer/components/chat/ToolCard', async (real) => {
  const mod = await real<object>()
  return {
    ...mod,
    ToolCard: ({ item }: { item: { id: string; name: string } }) => {
      drawn.tools.set(item.id, (drawn.tools.get(item.id) ?? 0) + 1)
      return createElement('div', null, item.name)
    }
  }
})

const { ChatView } = await import('../../src/renderer/components/chat/ChatView')
const { ServicesProvider } = await import('../../src/renderer/app/services')
const { createAppStore } = await import('../../src/renderer/app/store')
const { ChatBus } = await import('../../src/renderer/lib/chat-bus')
const { PtyBus } = await import('../../src/renderer/lib/pty-bus')
const { RectRegistry } = await import('../../src/renderer/lib/scheduling')

/** Every api call answers `{ ok: true }`; chat events can be sent to the view. */
function fakeApi(): { api: WraithApi; emit: (paneId: string, event: ChatEvent) => void } {
  let onEvent: ((e: { paneId: string; event: ChatEvent }) => void) | null = null
  const group = (name: string): unknown =>
    new Proxy(
      {},
      {
        get:
          (_t, key: string) =>
          (...args: unknown[]) => {
            if (name === 'chat' && key === 'onEvent') onEvent = args[0] as typeof onEvent
            if (key.startsWith('on')) return () => {}
            if (name === 'chat' && key === 'load') return Promise.resolve(null)
            return Promise.resolve({ ok: true })
          }
      }
    )
  const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
  return { api, emit: (paneId, event) => onEvent?.({ paneId, event }) }
}

const account = { id: 'a1', name: 'Work', cli: 'claude', signedIn: true } as unknown as Account
const pane = (id: string): Pane => ({
  id,
  accountId: 'a1',
  cwd: '/home/u/proj',
  args: [],
  shell: false,
  title: id,
  resume: true,
  hasConversation: false,
  view: 'chat',
  chatSessionId: null,
  model: 'opus',
  effort: 'high',
  chatMode: 'default',
  teamAgentId: null,
  pinned: false,
  drawer: null,
  settled: false,
  snoozeUntil: null,
  lastTurnAt: null
})

/** Turns of an answer and a finished tool each, then the turn is over. */
function talk(emit: (e: ChatEvent) => void, turns: number): void {
  for (let i = 0; i < turns; i++) {
    emit({ t: 'busy', busy: true })
    emit({ t: 'text', id: `t${i}`, delta: `answer ${i}` })
    emit({ t: 'tool', id: `u${i}`, name: 'Read', kind: 'read', subtitle: 'a.ts', preview: null })
    emit({ t: 'toolResult', id: `u${i}`, output: 'ok', isError: false })
    emit({ t: 'turnEnd', costUsd: null, durationMs: 1000, error: null })
    emit({ t: 'busy', busy: false })
  }
}

let root: Root
let host: HTMLElement
let view: (visible: boolean) => ReactNode
let emit: (e: ChatEvent) => void
let emitTo: (paneId: string, e: ChatEvent) => void
let appStore: ReturnType<typeof createAppStore>

const total = (m: Map<string, number>): number => [...m.values()].reduce((a, b) => a + b, 0)
const settled = (): number => total(drawn.answers) + total(drawn.tools)
/** Lets the older messages draw in their idle pieces. */
const idle = (): Promise<void> => act(() => new Promise<void>((r) => setTimeout(r, 50)))

beforeEach(async () => {
  drawn.answers.clear()
  drawn.tools.clear()
  const fake = fakeApi()
  const chat = new ChatBus(fake.api.chat)
  chat.start()
  const parts = { api: fake.api, bus: new PtyBus(fake.api.pty), chat, rects: new RectRegistry() }
  const store = createAppStore(parts)
  // One services object, as main.tsx builds it: a new one would render every consumer.
  const services = { ...parts, store }
  const base = defaultConfig()
  const ws: Workspace = {
    ...base.workspaces[0]!,
    panes: [pane('p1')],
    layout: { type: 'pane', paneId: 'p1' },
    history: []
  }
  const config: Config = { ...base, accounts: [account], workspaces: [ws], activeWorkspace: ws.id }
  store.setState({ config, focusedPaneId: 'p1', ready: true })
  emit = (e) => fake.emit('p1', e)
  emitTo = fake.emit
  appStore = store
  view = (visible) =>
    createElement(ServicesProvider, {
      services,
      children: createElement(ChatView, { paneId: 'p1', visible, focused: visible })
    })
  ;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(view(true)))
  // 150 items land at once, like a view read from disk: the newest draw first, the rest after.
  await act(async () => talk(emit, TURNS))
  for (let i = 0; i < 6 && !drawn.answers.has('answer 0'); i++) await idle()
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const TURNS = 50

describe('a long chat renders no settled message again (#178)', () => {
  it('draws every message once', () => {
    for (let i = 0; i < TURNS; i++) {
      expect(drawn.answers.get(`answer ${i}`), `answer ${i}`).toBe(1)
      expect(drawn.tools.get(`u${i}`), `tool u${i}`).toBe(1)
    }
  })

  it('hiding and showing the pane', async () => {
    const before = settled()
    await act(async () => root.render(view(false)))
    await act(async () => root.render(view(true)))
    expect(settled()).toBe(before)
  })

  it('a turn starting, streaming and ending', async () => {
    const before = settled()
    await act(async () => emit({ t: 'busy', busy: true }))
    expect(settled()).toBe(before)
    await act(async () => emit({ t: 'text', id: 'new', delta: 'the newest answer' }))
    await act(async () => emit({ t: 'text', id: 'new', delta: ' grows' }))
    await act(async () => {
      emit({ t: 'turnEnd', costUsd: null, durationMs: 1000, error: null })
      emit({ t: 'busy', busy: false })
    })
    // Only the new answer drew (streamed text shows under any of its partial texts).
    const old = [...drawn.answers].filter(([text]) => /^answer \d+$/.test(text))
    expect(total(new Map(old)) + total(drawn.tools)).toBe(before)
  })
})

describe('a side chat', () => {
  it('opens beside the chat, renders no settled message again, and adds an answer as a quote', async () => {
    const before = settled()
    await act(async () => {
      await appStore.getState().openSideChat('p1', 'What does answer 3 mean?', null)
    })
    const panel = host.querySelector('.sc-panel')
    expect(panel?.querySelector('.sc-note')?.textContent).toBe('Not saved')
    // Its own transcript: the question, then the answer as it streams.
    await act(async () => emitTo('p1-side', { t: 'busy', busy: true }))
    await act(async () => emitTo('p1-side', { t: 'text', id: 's1', delta: 'side answer' }))
    await act(async () => {
      emitTo('p1-side', { t: 'turnEnd', costUsd: null, durationMs: 10, error: null })
      emitTo('p1-side', { t: 'busy', busy: false })
    })
    expect(panel?.textContent).toContain('What does answer 3 mean?')
    const old = [...drawn.answers].filter(([text]) => /^answer \d+$/.test(text))
    expect(total(new Map(old)) + total(drawn.tools)).toBe(before)

    // Add to chat: the answer goes into the main chat's box as a quote, not sent.
    const add = [...(panel?.querySelectorAll('button') ?? [])].find((b) =>
      b.textContent?.includes('Add to chat')
    )!
    await act(async () => add.click())
    expect(host.querySelector('.chat .cc-quotes')?.textContent).toContain('side answer')

    // Closing ends it.
    const close = panel?.querySelector<HTMLButtonElement>('[aria-label="Close side chat"]')
    await act(async () => close!.click())
    expect(host.querySelector('.sc-panel')).toBeNull()
    expect(appStore.getState().sideChats.p1).toBeUndefined()
  })
})
