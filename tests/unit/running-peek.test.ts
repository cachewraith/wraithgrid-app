// @vitest-environment happy-dom
// The Running page's viewer: picking a row shows what runs there on the page itself; the
// project, the focused pane and the view stay as they were, and no CLI is started by looking.
// Type-checked by tsconfig.web.json (DOM types), not the node project.
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { defaultConfig } from '@shared/schema'
import type { ChatEvent } from '@shared/chat'
import type { Account, Config, Pane, Workspace } from '@shared/types'
import type { WraithApi } from '@shared/ipc-contract'

const { RunningView } = await import('../../src/renderer/components/RunningView')
const { ServicesProvider } = await import('../../src/renderer/app/services')
const { createAppStore } = await import('../../src/renderer/app/store')
const { ChatBus } = await import('../../src/renderer/lib/chat-bus')
const { PtyBus } = await import('../../src/renderer/lib/pty-bus')
const { RectRegistry } = await import('../../src/renderer/lib/scheduling')

/** Every api call answers `{ ok: true }` and is counted; chat events can be sent. */
function fakeApi() {
  const calls: string[] = []
  let onEvent: ((e: { paneId: string; event: ChatEvent }) => void) | null = null
  const group = (name: string): unknown =>
    new Proxy(
      {},
      {
        get:
          (_t, key: string) =>
          (...args: unknown[]) => {
            calls.push(`${name}.${key}`)
            if (name === 'chat' && key === 'onEvent') onEvent = args[0] as typeof onEvent
            if (key.startsWith('on')) return () => {}
            if (name === 'chat' && key === 'load') return Promise.resolve(null)
            if (name === 'pty' && key === 'read')
              return Promise.resolve({ ok: true, text: `screen of ${String(args[0])}` })
            return Promise.resolve({ ok: true })
          }
      }
    )
  const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
  return { api, calls, emit: (paneId: string, event: ChatEvent) => onEvent?.({ paneId, event }) }
}

const account = { id: 'a1', name: 'Work', cli: 'claude', signedIn: true } as unknown as Account
const pane = (id: string, title: string, over: Partial<Pane> = {}): Pane => ({
  id,
  accountId: 'a1',
  cwd: '/home/u/proj',
  args: [],
  shell: false,
  title,
  resume: true,
  hasConversation: true,
  view: 'chat',
  chatSessionId: null,
  model: 'opus',
  effort: null,
  chatMode: null,
  teamAgentId: null,
  pinned: false,
  drawer: null,
  settled: false,
  snoozeUntil: null,
  lastTurnAt: null,
  ...over
})

let root: Root
let host: HTMLElement
let fake: ReturnType<typeof fakeApi>
let store: ReturnType<typeof createAppStore>

const row = (title: string): HTMLElement =>
  [...host.querySelectorAll<HTMLElement>('.run-row')].find((el) =>
    el.querySelector('.run-t')?.textContent?.startsWith(title)
  )!
const viewer = (): HTMLElement | null => host.querySelector('.run-peek')
const flush = (): Promise<void> => act(() => new Promise<void>((r) => setTimeout(r, 20)))

beforeEach(async () => {
  fake = fakeApi()
  const chat = new ChatBus(fake.api.chat)
  chat.start()
  const parts = { api: fake.api, bus: new PtyBus(fake.api.pty), chat, rects: new RectRegistry() }
  store = createAppStore(parts)
  const base = defaultConfig()
  const a: Workspace = {
    ...base.workspaces[0]!,
    id: 'wa',
    name: 'Alpha',
    panes: [
      pane('p1', 'Alpha chat'),
      pane('sh1', 'zsh', { shell: true, accountId: null, view: 'terminal' })
    ],
    layout: { type: 'pane', paneId: 'p1' },
    history: []
  }
  const b: Workspace = {
    ...base.workspaces[0]!,
    id: 'wb',
    name: 'Bravo',
    panes: [pane('b1', 'Bravo chat')],
    layout: { type: 'pane', paneId: 'b1' },
    history: []
  }
  const config: Config = { ...base, accounts: [account], workspaces: [a, b], activeWorkspace: 'wa' }
  store.setState({
    config,
    focusedPaneId: 'p1',
    view: 'running',
    ready: true,
    running: {
      chats: [{ paneId: 'b1', pid: 7, busy: true, startedAt: Date.now() - 60_000 }],
      host: [
        { paneId: 'sh1', pid: 8, state: 'idle', foreground: false },
        { paneId: 'b1-drawer', pid: 9, state: 'idle', foreground: false },
        // An agent CLI left in a pty: its pane shows as a chat now.
        { paneId: 'p1', pid: 10, state: 'running', foreground: null }
      ],
      at: 0
    }
  })
  // b1 works in project Bravo and waits for an approval.
  fake.emit('b1', { t: 'busy', busy: true })
  fake.emit('b1', { t: 'text', id: 'm1', delta: 'Looking at **the tests** now.' })
  fake.emit('b1', {
    t: 'tool',
    id: 'u1',
    name: 'Bash',
    kind: 'shell',
    subtitle: 'Run the tests',
    preview: null
  })
  fake.emit('b1', {
    t: 'approval',
    reqId: 'r1',
    toolId: 'u1',
    name: 'Bash',
    subtitle: 'Run the tests',
    preview: null,
    canAlways: false
  })
  ;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  const services = { ...parts, store }
  await act(async () =>
    root.render(createElement(ServicesProvider, { services, children: createElement(RunningView) }))
  )
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

describe('picking a running row', () => {
  it('shows that chat here and changes nothing else', async () => {
    const before = fake.calls.length
    await act(async () => row('Bravo chat').click())
    await flush()
    const s = store.getState()
    expect(s.view).toBe('running')
    expect(s.focusedPaneId).toBe('p1')
    expect(s.config.activeWorkspace).toBe('wa')
    expect(row('Bravo chat').getAttribute('aria-selected')).toBe('true')
    expect(row('zsh').getAttribute('aria-selected')).toBe('false')

    const v = viewer()!
    expect(v.querySelector('.rp-what')?.textContent).toBe('Chat')
    expect(v.querySelector('h2')?.textContent).toBe('Bravo chat')
    expect(v.textContent).toContain('Bravo')
    expect(v.textContent).toContain('Model: opus')
    expect(v.querySelector('.rp-agent')?.textContent).toContain('the tests')
    expect(v.querySelector('.rp-step')?.textContent).toContain('Run the tests')
    expect(v.querySelector('.rp-wait')?.textContent).toMatch(/Needs you/)
    // Looking reads the saved view at most; it never starts or resumes the CLI.
    const made = fake.calls.slice(before)
    expect(made.filter((c) => c === 'chat.start' || c === 'pty.create')).toEqual([])

    // Open names where it lands, and only it leaves the page.
    const open = [...v.querySelectorAll('button')].find((b) => b.textContent === 'Open in “Bravo”')
    expect(open).toBeTruthy()
    await act(async () => open!.click())
    expect(store.getState().config.activeWorkspace).toBe('wb')
    expect(store.getState().focusedPaneId).toBe('b1')
    expect(store.getState().view).toBe('grid')
  })

  it('a terminal shows its screen read from the host; Enter, arrows and Esc work', async () => {
    const zsh = row('zsh')
    zsh.focus()
    await act(async () =>
      zsh.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    )
    await flush()
    expect(viewer()?.querySelector('.rp-what')?.textContent).toBe('Terminal')
    expect(viewer()?.querySelector('pre')?.textContent).toBe('screen of sh1')
    expect(fake.calls).not.toContain('pty.create')

    // Up to the terminal before it: the viewer follows the focused row.
    const all = [...host.querySelectorAll<HTMLElement>('.run-row')]
    const next = all[all.indexOf(zsh) - 1]!
    await act(async () =>
      zsh.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }))
    )
    await flush()
    expect(next.getAttribute('aria-selected')).toBe('true')
    expect(viewer()?.getAttribute('data-peek')).toBe(next.dataset.run)

    await act(async () =>
      next.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    )
    expect(viewer()).toBeNull()
    expect(store.getState().view).toBe('running')
    expect(store.getState().config.activeWorkspace).toBe('wa')
  })

  it('an agent CLI left in a pty says so and offers no Open', async () => {
    const left = [...host.querySelectorAll<HTMLElement>('.run-row')].find(
      (el) => el.dataset.run === 'p1'
    )!
    expect(left.querySelector('.run-sub')?.textContent).toMatch(/^Agent CLI in a terminal/)
    await act(async () => left.click())
    await flush()
    const v = viewer()!
    expect(v.querySelector('.rp-what')?.textContent).toBe('Agent CLI in a terminal')
    expect([...v.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['', 'Stop'])
    expect(v.querySelector('.rp-note')?.textContent).toMatch(/shows as a chat now/)
    expect(store.getState().focusedPaneId).toBe('p1')
    expect(store.getState().view).toBe('running')
  })

  it('a drawer opens its chat in the other project with the drawer', async () => {
    const drawer = row('Terminal in “Bravo chat”')
    await act(async () => drawer.click())
    await flush()
    const open = [...viewer()!.querySelectorAll('button')].find(
      (b) => b.textContent === 'Open in “Bravo”'
    )!
    await act(async () => open.click())
    const s = store.getState()
    expect(s.config.activeWorkspace).toBe('wb')
    expect(s.focusedPaneId).toBe('b1')
    expect(s.config.workspaces[1]!.panes[0]!.drawer?.open).toBe(true)
  })
})
