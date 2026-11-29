// Desktop chat state → relay messages (src/renderer/lib/relay/wire.ts): every message must fit
// one sealed frame, however long the chat or the project list.
import { describe, expect, it } from 'vitest'
import { PLAINTEXT_MAX } from '../../src/shared/relay/crypto'
import { ToWeb } from '../../src/shared/relay/messages'
import { EMPTY_THREAD, type ChatItem, type ChatThread } from '../../src/renderer/lib/chat-thread'
import { defaultConfig } from '../../src/shared/schema'
import type { ChatCommand } from '../../src/shared/chat'
import type { Config, Workspace } from '../../src/shared/types'
import { ToDesktop } from '../../src/shared/relay/messages'
import {
  COMMANDS_BUDGET,
  ITEM_TEXT_CAP,
  markSent,
  snapshot,
  state,
  thumbFrames,
  updates,
  backgroundKey,
  wireBackground,
  wireCommands,
  wireItem,
  wireSettings,
  webApprovable
} from '../../src/renderer/lib/relay/wire'
import { IMAGE_CHUNK, THUMB_PARTS_MAX } from '../../src/shared/relay/messages'

const size = (m: unknown): number => new TextEncoder().encode(JSON.stringify(m)).length
const thread = (items: ChatItem[], busy = false): ChatThread => ({ ...EMPTY_THREAD, items, busy })
const tool = (over: Partial<Extract<ChatItem, { kind: 'tool' }>>): ChatItem =>
  ({
    kind: 'tool',
    id: 't1',
    name: 'Bash',
    toolKind: 'shell',
    subtitle: 'ls',
    preview: null,
    output: null,
    isError: false,
    approval: null,
    ...over
  }) as ChatItem

describe('wireItem', () => {
  it('names a tool call’s state and keeps the end of long output', () => {
    expect(wireItem(tool({})).tool?.state).toBe('running')
    expect(wireItem(tool({ output: 'ok' })).tool?.state).toBe('done')
    expect(wireItem(tool({ output: 'no', isError: true })).tool?.state).toBe('error')
    expect(
      wireItem(tool({ approval: { reqId: 'r', canAlways: false, decided: null } })).tool?.state
    ).toBe('approval')
    const long = wireItem(tool({ output: 'a'.repeat(ITEM_TEXT_CAP) + 'END' }))
    expect(long.cut).toBe(true)
    expect(long.text.endsWith('END')).toBe(true)
    const msg = wireItem({ kind: 'assistant', id: 'a', text: 'START' + 'b'.repeat(ITEM_TEXT_CAP) })
    expect(msg.text.startsWith('START')).toBe(true)
    expect(
      wireItem({ kind: 'turn', id: 'x', costUsd: null, durationMs: 4200, error: null }).text
    ).toBe('Done in 4s')
  })
})

describe('snapshot and updates', () => {
  const big = (n: number): ChatItem[] =>
    Array.from({ length: n }, (_, i) => ({
      kind: 'assistant',
      id: `a${i}`,
      text: '😀'.repeat(6000)
    }))

  it('fits a snapshot of a huge chat into one frame, newest items first, marked more', () => {
    const s = snapshot('p', thread(big(50)))
    expect(size({ v: 1, n: Date.now() * 1000, m: s })).toBeLessThanOrEqual(PLAINTEXT_MAX)
    expect(s.more).toBe(true)
    expect(s.items.at(-1)?.id).toBe('a49')
    expect(ToWeb.safeParse(s).success).toBe(true)
  })

  it('sends only what changed, split into frames that fit; nothing when nothing changed', () => {
    const t = thread(big(3))
    const sent = new Map<string, string>()
    markSent(sent, snapshot('p', thread([])).items)
    const frames = updates('p', t, sent, false)
    expect(frames.length).toBeGreaterThan(1)
    for (const f of frames) expect(size({ v: 1, n: 1, m: f })).toBeLessThanOrEqual(PLAINTEXT_MAX)
    expect(frames.flatMap((f) => f.items.map((i) => i.id))).toEqual(['a0', 'a1', 'a2'])
    expect(updates('p', t, sent, false)).toEqual([])
    // Only busy changed: one frame with no items.
    expect(updates('p', { ...t, busy: true }, sent, false)).toEqual([
      { kind: 'chat.update', paneId: 'p', items: [], busy: true }
    ])
  })
})

describe('project icons in state', () => {
  const config = (icons: string[]): Config => {
    const base = defaultConfig()
    const ws = base.workspaces[0]!
    return {
      ...base,
      workspaces: icons.map((icon, i): Workspace => ({ ...ws, id: `ws${i}`, name: `p${i}`, icon }))
    }
  }
  const input = (c: Config) => ({
    config: c,
    isChat: () => true,
    thread: () => EMPTY_THREAD,
    activeAt: () => null
  })

  it('sends a known icon id, and leaves out the folder, emoji and unknown sets', () => {
    const s = state('pc', input(config(['mit:react', '', 'ms:folder', '🚀', 'web:evil'])))
    expect(s.projects.map((p) => p.icon)).toEqual([
      'mit:react',
      undefined,
      undefined,
      undefined,
      undefined
    ])
    expect(ToWeb.safeParse(s).success).toBe(true)
  })
})

describe('the CLI’s commands', () => {
  const cmd = (name: string, over: Partial<ChatCommand> = {}): ChatCommand => ({
    name,
    description: `Does ${name}`,
    argumentHint: '',
    aliases: [],
    builtin: false,
    ...over
  })

  it('lists what the desktop’s menu lists from the CLI: no terminal-only ones, none of ours', () => {
    const t = {
      ...EMPTY_THREAD,
      commands: [
        cmd('review', { argumentHint: '<pr>' }),
        cmd('compact', { builtin: true }),
        cmd('config', { builtin: true }),
        cmd('model', { builtin: true }),
        cmd('plan-ideas', { mention: true })
      ],
      terminalOnly: ['config']
    }
    expect(wireCommands(t)).toEqual([
      { name: 'review', description: 'Does review', hint: '<pr>', sigil: '/', builtin: false },
      { name: 'plan-ideas', description: 'Does plan-ideas', hint: '', sigil: '$', builtin: false },
      { name: 'compact', description: 'Does compact', hint: '', sigil: '/', builtin: true }
    ])
  })

  it('keeps the list within its budget, and a snapshot with it within one frame', () => {
    const many = Array.from({ length: 400 }, (_, i) =>
      cmd(`skill-${i}`, { description: '😀'.repeat(400) })
    )
    const t = {
      ...EMPTY_THREAD,
      commands: many,
      items: Array.from({ length: 50 }, (_, i): ChatItem => ({
        kind: 'assistant',
        id: `a${i}`,
        text: '😀'.repeat(6000)
      }))
    }
    const list = wireCommands(t)
    expect(list.length).toBeGreaterThan(10)
    expect(list.length).toBeLessThanOrEqual(200)
    expect(size(list)).toBeLessThanOrEqual(COMMANDS_BUDGET)
    const snap = snapshot('p', t)
    expect(snap.commands).toEqual(list)
    expect(size({ v: 1, n: Date.now() * 1000, m: snap })).toBeLessThanOrEqual(PLAINTEXT_MAX)
    expect(ToWeb.safeParse(snap).success).toBe(true)
  })

  it('leaves commands out of a snapshot until the CLI has said them', () => {
    expect(snapshot('p', thread([])).commands).toBeUndefined()
  })
})

describe('tool details, questions and settings (2.5.3)', () => {
  it('sends a tool’s details, cut, and drops them when the item would not fit a frame', () => {
    const w = wireItem(tool({ preview: { type: 'code', text: 'x'.repeat(10_000) } }))
    expect(w.preview).toEqual({ type: 'code', text: 'x'.repeat(6000) })
    const huge = wireItem(
      tool({
        output: '€'.repeat(ITEM_TEXT_CAP),
        preview: { type: 'diff', path: 'a', before: '€'.repeat(6000), after: '€'.repeat(6000) }
      })
    )
    expect(huge.preview).toBeUndefined()
    expect(size({ v: 1, n: Date.now() * 1000, m: huge })).toBeLessThanOrEqual(PLAINTEXT_MAX)
  })

  it('counts a user message’s images', () => {
    expect(wireItem({ kind: 'user', id: 'u', text: 'hi', images: 2 }).images).toBe(2)
    expect(wireItem({ kind: 'user', id: 'u', text: 'hi', images: 0 }).images).toBeUndefined()
  })

  it('offers only modes that still ask, of those the CLI has', () => {
    const s = wireSettings(
      { model: 'haiku', effort: 'high', chatMode: 'bypassPermissions' },
      { models: [], controls: null }
    )
    expect(s).toMatchObject({ model: 'haiku', effort: 'high', mode: 'bypassPermissions' })
    expect(s.modes).toEqual(['default', 'acceptEdits', 'plan', 'dontAsk'])
    const agy = wireSettings(
      { model: null, effort: null, chatMode: null },
      {
        models: [],
        controls: {
          live: { interrupt: false, model: false, mode: false },
          modes: ['default', 'plan'],
          approvals: false
        }
      }
    )
    expect(agy.modes).toEqual(['default', 'plan'])
    expect(agy.mode).toBe('default')
  })

  it('checks the new web messages', () => {
    const ok = (m: unknown) => ToDesktop.safeParse(m).success
    expect(ok({ kind: 'chat.send', req: 'r', paneId: 'p', text: '' })).toBe(false)
    expect(ok({ kind: 'chat.send', req: 'r', paneId: 'p', text: '', images: ['u'] })).toBe(true)
    expect(ok({ kind: 'chat.send', req: 'r', paneId: 'p', text: 'hi' })).toBe(true)
    expect(ok({ kind: 'chat.set', req: 'r', paneId: 'p', model: 'a', mode: 'plan' })).toBe(false)
    expect(ok({ kind: 'chat.set', req: 'r', paneId: 'p', effort: null })).toBe(true)
    expect(ok({ kind: 'chat.answer', req: 'r', paneId: 'p', ask: 'q', skip: true })).toBe(true)
    expect(
      ok({ kind: 'chat.answer', req: 'r', paneId: 'p', ask: 'q', skip: true, answers: { a: 'b' } })
    ).toBe(false)
    expect(
      ok({
        kind: 'chat.image',
        upload: 'u',
        part: 0,
        parts: 1,
        mediaType: 'image/svg+xml',
        data: 'AAAA'
      })
    ).toBe(false)
    expect(
      ok({ kind: 'chat.image', upload: 'u', part: 0, parts: 1, mediaType: 'image/png', data: '<>' })
    ).toBe(false)
  })
})

describe('sent images’ thumbnails (2.5.4)', () => {
  const png = (chars: number): string => `data:image/png;base64,${'A'.repeat(chars)}`

  it('counts only thumbnails that are data URLs of an image kind', () => {
    const u = (thumbs?: string[]): ChatItem => ({
      kind: 'user',
      id: 'u',
      text: '',
      images: 2,
      thumbs
    })
    expect(wireItem(u([png(8), png(12)])).thumbs).toBe(2)
    expect(
      wireItem(u([png(8), 'https://evil.example/x.png', 'data:image/svg+xml;base64,AAAA'])).thumbs
    ).toBe(1)
    expect(wireItem(u()).thumbs).toBeUndefined()
    expect(wireItem(u([])).thumbs).toBeUndefined()
  })

  it('cuts each thumbnail into frames that fit, keeping its index', () => {
    const big = png(IMAGE_CHUNK * 2)
    const frames = thumbFrames('p1', 'u1', [png(100), 'javascript:alert(1)', big])
    expect(frames.filter((f) => f.index === 0)).toHaveLength(1)
    expect(frames.some((f) => f.index === 1)).toBe(false)
    const parts = frames.filter((f) => f.index === 2)
    expect(parts.map((f) => f.part)).toEqual([0, 1, 2])
    expect(parts.every((f) => f.parts === 3)).toBe(true)
    expect(parts.map((f) => f.data).join('')).toBe(big)
    for (const f of frames) {
      expect(ToWeb.safeParse(f).success).toBe(true)
      // The envelope `{"v":1,"n":…,"m":…}` adds well under 256 bytes.
      expect(size(f) + 256).toBeLessThanOrEqual(PLAINTEXT_MAX)
    }
  })

  it('leaves out a thumbnail too big for THUMB_PARTS_MAX frames', () => {
    expect(thumbFrames('p1', 'u1', [png(IMAGE_CHUNK * THUMB_PARTS_MAX)])).toEqual([])
  })
})

describe('work running in the background (2.5.4)', () => {
  const tasks = [
    { id: 'b1', kind: 'shell' as const, label: 'bun run dev', since: 1_000 },
    { id: 'b2', kind: 'agent' as const, label: 'x'.repeat(400), since: 9_000 }
  ]
  const t: ChatThread = { ...EMPTY_THREAD, background: tasks }

  it('sends each task’s age, not this clock’s time, with long labels cut', () => {
    const w = wireBackground(t, 10_000)
    expect(w[0]).toEqual({ id: 'b1', kind: 'shell', label: 'bun run dev', ms: 9_000 })
    expect(w[1]?.label).toHaveLength(300)
    expect(w[1]?.ms).toBe(1_000)
    const snap = snapshot('p1', t, null, 10_000)
    expect(snap.background).toEqual(w)
    expect(ToWeb.safeParse(snap).success).toBe(true)
    expect(snapshot('p1', EMPTY_THREAD, null, 10_000).background).toEqual([])
  })

  it('tells lists apart by their tasks, not their ages', () => {
    const older: ChatThread = {
      ...t,
      background: tasks.map((x) => ({ ...x, since: x.since - 500 }))
    }
    expect(backgroundKey(older)).toBe(backgroundKey(t))
    expect(backgroundKey({ ...t, background: tasks.slice(1) })).not.toBe(backgroundKey(t))
  })
})

describe('tool approvals from the web (#169)', () => {
  const waiting = (toolKind: Extract<ChatItem, { kind: 'tool' }>['toolKind'], at = 5_000) =>
    tool({
      toolKind,
      preview: { type: 'code', text: 'rm -rf build' },
      approval: { reqId: 'req-1', canAlways: true, decided: null, at }
    }) as Extract<ChatItem, { kind: 'tool' }>

  it('offers a waiting request only when this computer allows it for that tool', () => {
    expect(wireItem(waiting('shell')).approve).toBeUndefined()
    expect(wireItem(waiting('shell'), 'off').approve).toBeUndefined()
    const all = wireItem(waiting('shell'), 'all')
    expect(all.approve).toEqual({ id: 'req-1', at: 5_000, canAlways: true })
    expect(all.tool?.state).toBe('approval')
    expect(all.preview).toEqual({ type: 'code', text: 'rm -rf build' })
    expect(
      ToWeb.safeParse({ kind: 'chat.update', paneId: 'p1', items: [all], busy: true }).success
    ).toBe(true)
    // Files only: reads and edits, never a command, a fetch or an agent.
    expect(wireItem(waiting('edit'), 'files').approve).toBeDefined()
    expect(wireItem(waiting('read'), 'files').approve).toBeDefined()
    for (const k of ['shell', 'web', 'agent', 'other'] as const)
      expect(webApprovable(waiting(k), 'files')).toBe(false)
  })

  it('never offers a question, an answered request, or one with no time it was asked', () => {
    const q = tool({
      approval: {
        reqId: 'q',
        canAlways: false,
        decided: null,
        at: 1,
        questions: [{ question: 'Which?', header: 'H', multiSelect: false, options: [] }]
      }
    })
    expect(wireItem(q, 'all').approve).toBeUndefined()
    expect(wireItem(q, 'all').ask).toBeDefined()
    const old = tool({ approval: { reqId: 'r', canAlways: false, decided: null } })
    expect(wireItem(old, 'all').approve).toBeUndefined()
    const done = tool({
      approval: { reqId: 'r', canAlways: false, decided: 'allow', at: 1, on: null }
    })
    expect(wireItem(done, 'all').approve).toBeUndefined()
  })

  it('says where an approval was answered; nothing for one never answered (settled)', () => {
    const on = (o: string | null | undefined, decided: 'allow' | 'deny' = 'allow') =>
      wireItem(
        tool({
          output: 'ok',
          approval: {
            reqId: 'r',
            canAlways: false,
            decided,
            at: 1,
            ...(o === undefined ? {} : { on: o })
          }
        })
      ).answered
    expect(on(null)).toEqual({ decision: 'allow', on: null })
    expect(on('My phone', 'deny')).toEqual({ decision: 'deny', on: 'My phone' })
    expect(on(undefined, 'deny')).toBeUndefined()
  })

  it('lists feature approve only while tool approvals from the web are on', () => {
    const input = {
      config: defaultConfig(),
      isChat: () => true,
      thread: () => EMPTY_THREAD,
      activeAt: () => null
    }
    expect(state('Laptop', input).features).not.toContain('approve')
    expect(state('Laptop', { ...input, approvals: 'off' }).features).not.toContain('approve')
    expect(state('Laptop', { ...input, approvals: 'files' }).features).toContain('approve')
    expect(state('Laptop', { ...input, approvals: 'all' }).features).toContain('answer')
  })

  it('parses chat.approve with its request id, when it was asked and a known decision only', () => {
    const ok = {
      kind: 'chat.approve',
      req: 'r1',
      paneId: 'p1',
      approval: 'req-1',
      at: 5_000,
      decision: 'allow'
    }
    expect(ToDesktop.safeParse(ok).success).toBe(true)
    expect(ToDesktop.safeParse({ ...ok, decision: 'always' }).success).toBe(true)
    expect(ToDesktop.safeParse({ ...ok, decision: 'bypass' }).success).toBe(false)
    expect(ToDesktop.safeParse({ ...ok, at: undefined }).success).toBe(false)
    expect(ToDesktop.safeParse({ ...ok, at: 1.5 }).success).toBe(false)
    expect(ToDesktop.safeParse({ ...ok, approval: '' }).success).toBe(false)
  })
})
