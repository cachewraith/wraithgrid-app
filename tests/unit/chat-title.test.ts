import { describe, expect, it } from 'vitest'
import { defaultConfig } from '@shared/schema'
import type { ChatEvent } from '@shared/chat'
import type { WraithApi } from '@shared/ipc-contract'
import type { Account, Config, Pane, Workspace } from '@shared/types'
import { createAppStore, findPane } from '../../src/renderer/app/store'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { lastReplyText, titleFromReply } from '../../src/renderer/lib/chat-title'
import { PtyBus } from '../../src/renderer/lib/pty-bus'
import { RectRegistry } from '../../src/renderer/lib/scheduling'

describe('chat name from the first reply (#183)', () => {
  it('takes the first heading that names something', () => {
    expect(titleFromReply('## Summary\n\nstuff\n\n## Fixing the **login** redirect\n\nmore')).toBe(
      'Fixing the login redirect'
    )
    expect(titleFromReply('# Plan\n\nI will rename the sidebar rows.')).toBe(
      'Rename the sidebar rows'
    )
  })

  it('else the first sentence, without filler, links or markdown', () => {
    expect(titleFromReply("Sure! I'll fix the `chatSend` title logic. Then tests.")).toBe(
      'Fix the chatSend title logic'
    )
    expect(
      titleFromReply('Great question — the [release page](https://x.dev/r) lists every build.')
    ).toBe('The release page lists every build')
    expect(titleFromReply('Checking https://github.com/a/b/issues/1 for the cause.')).toBe(
      'Checking for the cause'
    )
    expect(titleFromReply('Hello from **fake** claude: hi there (config /tmp/h/.x)')).toBe(
      'Hello from fake claude'
    )
  })

  it('stays short and on one line', () => {
    const t = titleFromReply(
      'Let me walk through every single file in the repository and explain each one of them in turn.'
    )!
    expect(t).toBe('Walk through every single file in the repository…')
    expect(t.split(' ').length).toBeLessThanOrEqual(8)
    expect(titleFromReply('Moving\nthe parser\ninto its own crate.')).toBe(
      'Moving the parser into its own crate'
    )
    expect(titleFromReply('x'.repeat(200))!.length).toBeLessThanOrEqual(65)
  })

  it('skips code, tables and lists markers', () => {
    expect(
      titleFromReply('```ts\nconst a = 1\n```\n\n| a | b |\n|---|---|\n\n- Added a test')
    ).toBe('Added a test')
  })

  it('gives nothing to name from an empty, code-only or link-only reply', () => {
    expect(titleFromReply('')).toBeNull()
    expect(titleFromReply('   \n\n')).toBeNull()
    expect(titleFromReply('```\ncode\n```')).toBeNull()
    expect(titleFromReply('https://example.com/a/b')).toBeNull()
    expect(titleFromReply('## Done')).toBeNull()
    expect(titleFromReply('Ok.')).toBeNull()
  })

  it("reads the last turn's assistant text", () => {
    const items = [
      { kind: 'user', text: 'old' },
      { kind: 'assistant', text: 'old reply' },
      { kind: 'user', text: 'new' },
      { kind: 'tool' },
      { kind: 'assistant', text: 'First.' },
      { kind: 'assistant', text: 'Second.' },
      { kind: 'turn' }
    ]
    expect(lastReplyText(items)).toBe('First.\n\nSecond.')
    expect(lastReplyText([{ kind: 'user', text: 'x' }])).toBe('')
  })
})

describe('the store names a new chat from its first reply (#183)', () => {
  type Handler = (e: { paneId: string; event: ChatEvent }) => void
  async function setup() {
    let onEvent: Handler | null = null
    const base = defaultConfig()
    const pane: Pane = {
      id: 'p1',
      accountId: 'a1',
      cwd: '/home/u/proj',
      args: [],
      shell: false,
      title: 'proj',
      resume: true,
      hasConversation: false,
      view: 'chat',
      chatSessionId: null,
      model: null,
      effort: null,
      chatMode: null,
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
      layout: { type: 'pane', paneId: 'p1' },
      history: []
    }
    const account = { id: 'a1', name: 'Work', cli: 'claude', signedIn: true } as unknown as Account
    const config: Config = {
      ...base,
      accounts: [account],
      workspaces: [ws],
      activeWorkspace: ws.id
    }
    const group = (name: string): unknown =>
      new Proxy(
        {},
        {
          get:
            (_t, key: string) =>
            (...args: unknown[]) => {
              if (name === 'chat' && key === 'onEvent') onEvent = args[0] as Handler
              if (key.startsWith('on')) return () => {}
              if (name === 'config' && key === 'get') return Promise.resolve(config)
              if (name === 'chat' && key === 'load') return Promise.resolve(null)
              return Promise.resolve(answer)
            }
        }
      )
    // `{ ok: true }`, and an empty list for whatever else init reads (themes, mods…).
    const answer = new Proxy({ ok: true } as Record<string | symbol, unknown>, {
      get: (t, k) => (k in t || k === 'then' || typeof k === 'symbol' ? t[k] : [])
    })
    const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
    const chat = new ChatBus(api.chat)
    const store = createAppStore({ api, bus: new PtyBus(api.pty), chat, rects: new RectRegistry() })
    await store.getState().init()
    const emit = (event: ChatEvent) => onEvent!({ paneId: 'p1', event })
    const title = () => findPane(store.getState().config, 'p1')!.pane.title
    const reply = (text: string, error: string | null = null) => {
      emit({ t: 'busy', busy: true })
      emit({ t: 'text', id: 'm1', delta: text })
      emit({ t: 'turnEnd', costUsd: null, durationMs: 10, error })
      emit({ t: 'busy', busy: false })
    }
    return { store, title, reply }
  }

  it('the prompt names it while the turn runs, the reply once it ends, only once', async () => {
    const s = await setup()
    s.store.getState().chatSend('p1', 'Have you complete : https://x.dev/a', [])
    expect(s.title()).toBe('Have you complete : https://x.dev/a')
    s.reply('## Checking the release pipeline\n\nIt passed.')
    expect(s.title()).toBe('Checking the release pipeline')
    s.store.getState().chatSend('p1', 'next', [])
    s.reply('# Something else entirely')
    expect(s.title()).toBe('Checking the release pipeline')
  })

  it('a quoted reply is named by what was typed', async () => {
    const s = await setup()
    s.store.getState().chatSend('p1', '> some quoted text\n\nwhy is this slow?', [])
    expect(s.title()).toBe('why is this slow?')
  })

  it('keeps a name set by hand, and the prompt name after an error or an empty reply', async () => {
    const a = await setup()
    a.store.getState().chatSend('p1', 'fix it', [])
    a.store.getState().renamePane('p1', 'My name')
    a.reply('Fixing the parser.')
    expect(a.title()).toBe('My name')

    const b = await setup()
    b.store.getState().chatSend('p1', 'fix it', [])
    b.reply('Fixing the parser.', 'Overloaded')
    expect(b.title()).toBe('fix it')

    const c = await setup()
    c.store.getState().chatSend('p1', 'fix it', [])
    c.reply('```\ncode only\n```')
    expect(c.title()).toBe('fix it')
  })
})
