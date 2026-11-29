// Rewind a chat turn (#170): the thread cut back to a message, the history seeded into the
// next one, the message ids sent as checkpoint names, and the IPC payload rules.
import { describe, expect, it, vi } from 'vitest'
import type { RewindPreview } from '@shared/chat'
import { chatRewindArgs, chatSendArgs, type WraithApi } from '@shared/ipc-contract'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { buildRewindSeed } from '../../src/renderer/lib/chat-handoff'
import {
  EMPTY_THREAD,
  parseThread,
  rewindThread,
  serializeThread,
  withSeed,
  type ChatItem,
  type ChatThread
} from '../../src/renderer/lib/chat-thread'
import {
  blockedReason,
  codeRewindNotice,
  filesSummary,
  rewindDivider,
  touchesChat,
  touchesFiles
} from '../../src/renderer/lib/rewind'

const user = (id: string, text: string): ChatItem => ({ kind: 'user', id, text, images: 0 })
const agent = (id: string, text: string): ChatItem => ({ kind: 'assistant', id, text })

const thread = (items: ChatItem[]): ChatThread => ({
  ...EMPTY_THREAD,
  items,
  seq: items.length,
  sessionId: 's-1',
  restored: items.length
})

describe('rewindThread', () => {
  const items = [user('u-1', 'one'), agent('a-1', 'did one'), user('u-3', 'two'), agent('a-2', 'x')]

  it('drops the message and everything after, marks the spot and keeps the seed', () => {
    const t = rewindThread(thread(items), 'u-3', 'SEED', 'Rewound')!
    expect(t.items.slice(0, 2)).toEqual(items.slice(0, 2))
    expect(t.items[2]).toMatchObject({ kind: 'notice', level: 'divider', text: 'Rewound' })
    expect(t.items).toHaveLength(3)
    expect(t.seed).toBe('SEED')
    expect(t.sessionId).toBeNull()
    expect(t.restored).toBe(2)
    // Ids keep counting up: a new message never reuses an old checkpoint's name.
    expect(t.seq).toBeGreaterThan(thread(items).seq)
  })

  it('only rewinds to a user message that is there', () => {
    expect(rewindThread(thread(items), 'a-1', null, 'x')).toBeNull()
    expect(rewindThread(thread(items), 'u-9', null, 'x')).toBeNull()
  })

  it('keeps the seed across a save and reload, and drops a bad one', () => {
    const t = rewindThread(thread(items), 'u-3', 'SEED', 'Rewound')!
    expect(parseThread(serializeThread(t)).seed).toBe('SEED')
    expect(parseThread(serializeThread({ ...t, seed: null })).seed).toBeNull()
    const raw = JSON.parse(serializeThread(t)) as Record<string, unknown>
    expect(parseThread(JSON.stringify({ ...raw, seed: 42 })).seed).toBeNull()
  })
})

describe('the rewind seed', () => {
  it('carries the conversation before the message, handoffs included', () => {
    const seed = buildRewindSeed(
      [
        {
          kind: 'handoff',
          id: 'h-1',
          text: 'from gemini',
          messages: 1,
          fromCli: 'gemini',
          toCli: 'codex',
          divider: 'd'
        },
        user('u-2', 'fix it'),
        { kind: 'thinking', id: 't', text: 'PRIVATE' },
        agent('a-1', 'fixed')
      ],
      'codex'
    )
    expect(seed).toMatch(/^Earlier in this conversation/)
    expect(seed).toContain('user: from gemini')
    expect(seed).toContain('user: fix it\n\nassistant: fixed')
    expect(seed).not.toContain('PRIVATE')
    expect(buildRewindSeed([], 'claude')).toBe('')
  })

  it('goes ahead of the next message only', () => {
    expect(withSeed(null, 'hi')).toBe('hi')
    expect(withSeed('HISTORY', 'hi')).toBe('HISTORY\n\nMy next message:\n\nhi')
  })
})

describe('ChatBus and rewinds', () => {
  const bus = (send: ReturnType<typeof vi.fn>) =>
    new ChatBus({
      onEvent: () => () => {},
      load: async () => null,
      save: vi.fn(),
      send
    } as unknown as WraithApi['chat'])

  it('names each message as the checkpoint to save before it goes', () => {
    const send = vi.fn()
    const b = bus(send)
    b.send('p', 'hello', [])
    b.send('p', 'again', [])
    expect(send.mock.calls).toEqual([
      ['p', 'hello', [], 'u-1'],
      ['p', 'again', [], 'u-2']
    ])
  })

  it('after a rewind the next message carries the history, once; the bubble shows the text', () => {
    vi.useFakeTimers()
    try {
      const send = vi.fn()
      const b = bus(send)
      b.send('p', 'first', [])
      b.send('p', 'second', [])
      expect(b.rewindTo('p', 'u-2', 'HISTORY', 'Rewound')).toBe(true)
      expect(b.rewindTo('p', 'nope', 'HISTORY', 'Rewound')).toBe(false)
      b.send('p', 'second, reworded', [])
      b.send('p', 'third', [])
      expect(send.mock.calls.slice(2)).toEqual([
        ['p', 'HISTORY\n\nMy next message:\n\nsecond, reworded', [], 'u-4'],
        ['p', 'third', [], 'u-5']
      ])
      const texts = b.thread('p').items.filter((it) => it.kind === 'user')
      expect(texts.map((it) => (it.kind === 'user' ? it.text : ''))).toEqual([
        'first',
        'second, reworded',
        'third'
      ])
      expect(b.thread('p').seed).toBeNull()
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('rewind choices', () => {
  const ok: RewindPreview = {
    ok: true,
    files: [{ path: 'a.txt', change: 'modify' }],
    outside: [],
    headMoved: false,
    at: 1
  }
  const notGit: RewindPreview = { ok: false, reason: 'notGit', error: 'not a repo' }

  it('says what each choice touches', () => {
    expect([touchesFiles('code'), touchesChat('code')]).toEqual([true, false])
    expect([touchesFiles('both'), touchesChat('both')]).toEqual([true, true])
    expect([touchesFiles('chat'), touchesChat('chat')]).toEqual([false, true])
  })

  it('blocks file choices without a checkpoint, and everything while a turn runs', () => {
    expect(blockedReason('code', ok, false)).toBeNull()
    expect(blockedReason('code', notGit, false)).toBe('not a repo')
    expect(blockedReason('both', null, false)).toMatch(/Reading/)
    expect(blockedReason('chat', notGit, false)).toBeNull()
    expect(blockedReason('chat', ok, true)).toMatch(/Wait for the turn/)
  })

  it('words the result', () => {
    expect(filesSummary([])).toMatch(/No files/)
    expect(filesSummary(ok.ok ? ok.files : [])).toBe('1 file')
    expect(codeRewindNotice('fix  the\nparser', 3)).toBe(
      'Rewound 3 files to before “fix the parser”'
    )
    expect(codeRewindNotice('x'.repeat(80), 0)).toMatch(/^No files to rewind.*…”$/)
    expect(rewindDivider('chat', 0, new Date(0))).toMatch(/^Rewound the chat · new session/)
    expect(rewindDivider('both', 1, new Date(0))).toMatch(/^Rewound the chat and 1 file ·/)
  })
})

describe('IPC payloads', () => {
  it('takes a checkpoint id with a message, never a path', () => {
    expect(chatSendArgs.parse({ paneId: 'p', text: 'x', images: [] }).checkpoint).toBeUndefined()
    expect(
      chatSendArgs.parse({ paneId: 'p', text: 'x', images: [], checkpoint: 'u-3' }).checkpoint
    ).toBe('u-3')
    for (const bad of ['../x', 'a/b', '', 'x'.repeat(65), 7])
      expect(
        chatSendArgs.safeParse({ paneId: 'p', text: 'x', images: [], checkpoint: bad }).success
      ).toBe(false)
  })

  it('rewinds by pane and message id only', () => {
    expect(chatRewindArgs.parse({ paneId: 'p-1', turnId: 'u-3' })).toEqual({
      paneId: 'p-1',
      turnId: 'u-3'
    })
    expect(chatRewindArgs.safeParse({ paneId: 'p-1', turnId: 'refs/heads/main' }).success).toBe(
      false
    )
    expect(chatRewindArgs.safeParse({ paneId: 'p-1' }).success).toBe(false)
  })
})
