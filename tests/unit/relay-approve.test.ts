// Tool approvals from a paired browser (#169): the desktop end (RelayHost + the real ChatBus)
// against a fake relay socket, with the real crypto. Off by default; a request is answered once,
// by whichever side comes first, only while it waits, and never when stale, replayed or expired.
// The last test runs the whole way with tests/fixtures/fake-claude-chat.sh: it asks to run Bash,
// the browser's Allow goes through the relay, the tool runs.
import { mkdtempSync, rmSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type {
  ApprovalDecision,
  ChatAnswers,
  ChatEvent,
  ChatEventMessage
} from '../../src/shared/chat'
import { defaultConfig } from '../../src/shared/schema'
import type { Config, Pane, Workspace } from '../../src/shared/types'
import { channel, newKeyPair } from '../../src/shared/relay/crypto'
import {
  APPROVE_MAX_AGE_MS,
  Counter,
  decode,
  encode,
  parsePairingLink,
  ToWeb
} from '../../src/shared/relay/messages'
import { RelayHost, type RelayApi } from '../../src/renderer/lib/relay/host'
import type { WebApprovals } from '../../src/renderer/lib/relay/wire'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { createClaudeAdapter } from '../../src/main/chat/claude'
import { ChatSessions } from '../../src/main/chat/sessions'
import { spawnChatChild } from '../../src/main/chat/spawn'

const PAIR = 'pair_appr1'
const T0 = 1_800_000_000_000

const tick = (ms = 5): Promise<void> => new Promise((r) => setTimeout(r, ms))

type Approve = (
  paneId: string,
  reqId: string,
  decision: ApprovalDecision,
  answers?: ChatAnswers
) => void

/** A desktop with one claude chat `p1`, a real ChatBus over `approve`, paired with "My phone". */
async function desktop(opts: { approvals?: WebApprovals; approve?: Approve; now?: () => number }) {
  const pane = {
    id: 'p1',
    accountId: 'a1',
    cwd: '~/code/api',
    title: 'Fix login',
    view: 'chat',
    shell: false
  } as unknown as Pane
  const ws = {
    id: 'ws1',
    name: 'api',
    folder: '~/code/api',
    accountId: 'a1',
    machineId: null,
    panes: [pane],
    history: []
  } as unknown as Workspace
  const config: Config = {
    ...defaultConfig(),
    accounts: [
      { id: 'a1', name: 'work', cli: 'claude', signedIn: true } as Config['accounts'][number]
    ],
    workspaces: [ws],
    activeWorkspace: 'ws1'
  }
  let clock = opts.now ?? (() => T0)
  const emitters = new Set<(m: ChatEventMessage) => void>()
  const approved: [string, string, ApprovalDecision][] = []
  const chatApi = {
    onEvent: (cb: (m: ChatEventMessage) => void) => {
      emitters.add(cb)
      return () => emitters.delete(cb)
    },
    approve: vi.fn<Approve>((paneId, reqId, decision, answers) => {
      approved.push([paneId, reqId, decision])
      opts.approve?.(paneId, reqId, decision, answers)
    }),
    load: async () => null,
    save: () => undefined
  }
  const chat = new ChatBus(chatApi as never, () => clock())
  chat.start()
  const emit = (event: ChatEvent): void => {
    for (const cb of emitters) cb({ paneId: 'p1', event })
  }
  const store = {
    getState: () => ({
      config,
      runtime: { p1: { started: true, exit: null, activeAt: null } },
      requestStart: () => undefined,
      chatSend: vi.fn(),
      chatApprove: (p: string, r: string, d: ApprovalDecision, a?: ChatAnswers) =>
        chat.approve(p, r, d, a)
    }),
    setState: () => undefined,
    subscribe: () => () => undefined,
    getInitialState: () => undefined
  }

  const sent: Record<string, unknown>[] = []
  const sock = {
    readyState: 1,
    send: (t: string) => sent.push(JSON.parse(t)),
    close: vi.fn(),
    onopen: null as ((e: Event) => void) | null,
    onmessage: null as ((e: MessageEvent) => void) | null,
    onclose: null as ((e: CloseEvent) => void) | null,
    onerror: null as ((e: Event) => void) | null
  }
  const frame = (f: unknown): void => sock.onmessage!({ data: JSON.stringify(f) } as MessageEvent)
  let saved: unknown = opts.approvals
    ? { v: 1, enabled: true, pairings: {}, approvals: opts.approvals }
    : null
  const listed: {
    id: string
    status: string
    phoneName: string | null
    phoneKey: string | null
  }[] = []
  const ok = { ok: true as const }
  const api: RelayApi = {
    relayPair: async () => {
      listed.splice(0, listed.length, {
        id: PAIR,
        status: 'pending',
        phoneName: null,
        phoneKey: null
      })
      return {
        ok: true,
        pairing: {
          id: PAIR,
          deviceName: 'Work laptop',
          expiresAt: new Date(Date.now() + 6e5).toISOString()
        },
        code: 'C'.repeat(43),
        server: 'https://api.example.com',
        appUrl: 'https://app.example.com'
      }
    },
    relayPairings: async () => ({ ok: true, pairings: listed }),
    relayUnpair: async () => ok,
    relayConnect: async () => ok,
    relaySend: async () => ok,
    relayClose: async () => ok,
    onRelay: () => () => undefined,
    relayLoad: async () => saved,
    relaySave: async (d) => {
      saved = JSON.parse(JSON.stringify(d))
      return ok
    },
    relayRequestKey: async () => ok,
    relayRequestAnswer: async () => ok,
    status: async () => ({
      server: '',
      signedIn: true,
      user: null,
      deviceId: 'dev_1',
      pending: false
    }),
    onChanged: () => () => undefined
  }
  const host = new RelayHost({
    api,
    store: store as never,
    chat,
    openSocket: (async () => sock) as never,
    now: () => clock(),
    timers: { state: 10_000, flush: 1, startWait: 1000 }
  })

  // Pair like the web app: claim, then `pair.confirm` sealed to the desktop.
  await host.start()
  const r = await host.pair()
  if (!r.ok) throw new Error(r.error)
  await tick()
  sock.onopen?.({} as Event)
  frame({ t: 'welcome', v: 1, connectionId: 'c', role: 'desktop' })
  const link = parsePairingLink(r.link)!
  const phone = newKeyPair()
  listed.splice(0, 1, { id: PAIR, status: 'active', phoneName: 'Phone', phoneKey: phone.publicKey })
  frame({ t: 'pairing.claimed', pairing: PAIR, phoneName: 'Phone', phoneKey: phone.publicKey })
  const ch = channel('web', phone.secretKey, link.desktopKey, PAIR)
  const out = new Counter()
  const inc = new Counter()
  const raw = (m: unknown): string => encode(ch, out, m as never)
  const say = (m: unknown): void => frame({ t: 'data', pairing: PAIR, seq: 1, payload: raw(m) })
  say({
    kind: 'pair.confirm',
    code: 'C'.repeat(43),
    phoneKey: phone.publicKey,
    phoneName: 'My phone'
  })
  await tick()
  const heard: ToWeb[] = []
  let read = 0
  const hear = (): ToWeb[] => {
    for (; read < sent.length; read++) {
      const f = sent[read]!
      if (f.t !== 'data') continue
      const m = decode(ch, inc, String(f.payload), ToWeb)
      if (m) heard.push(m)
    }
    return heard
  }
  const ack = async (req: string) => {
    for (let i = 0; i < 400; i++) {
      const a = hear().find((m) => m.kind === 'ack' && m.req === req)
      if (a) return a as Extract<ToWeb, { kind: 'ack' }>
      await tick(5)
    }
    throw new Error(`no ack for ${req}`)
  }
  return {
    host,
    chat,
    chatApi,
    approved,
    emit,
    say,
    raw,
    frame,
    hear,
    ack,
    setClock: (f: () => number) => (clock = f),
    saved: () => saved as { approvals?: string }
  }
}

/** claude runs a turn and asks to run `rm -rf build` (Bash) under `req-1`. */
function askBash(
  d: Awaited<ReturnType<typeof desktop>>,
  kind: 'shell' | 'edit' = 'shell',
  canAlways = false
) {
  d.emit({ t: 'busy', busy: true })
  d.emit({
    t: 'tool',
    id: 'toolu_1',
    name: kind === 'shell' ? 'Bash' : 'Edit',
    kind,
    subtitle: kind === 'shell' ? 'rm -rf build' : 'src/a.ts',
    preview: { type: 'code', text: 'rm -rf build' }
  })
  d.emit({
    t: 'approval',
    reqId: 'req-1',
    toolId: 'toolu_1',
    name: 'Bash',
    subtitle: 'rm -rf build',
    preview: null,
    canAlways
  })
}

const approveMsg = (req: string, decision: ApprovalDecision = 'allow', at = T0) => ({
  kind: 'chat.approve',
  req,
  paneId: 'p1',
  approval: 'req-1',
  at,
  decision
})

describe('ChatBus: the first answer wins', () => {
  it('answers a waiting approval once, writes a web answer in the chat, refuses the second', async () => {
    const d = await desktop({})
    askBash(d)
    expect(d.chat.approve('p1', 'req-1', 'allow', undefined, 'My phone')).toBe(true)
    // The window's own Allow, a moment later, finds nothing waiting.
    expect(d.chat.approve('p1', 'req-1', 'deny')).toBe(false)
    expect(d.approved).toEqual([['p1', 'req-1', 'allow']])
    const items = d.chat.thread('p1').items
    const tool = items.find((i) => i.kind === 'tool')
    expect(tool).toMatchObject({ approval: { decided: 'allow', on: 'My phone', at: T0 } })
    expect(items.at(-1)).toMatchObject({ kind: 'notice', level: 'info' })
    expect((items.at(-1) as { text: string }).text).toMatch(/^Allowed from web · My phone · \d/)
    // The CLI confirming it changes nothing.
    d.emit({ t: 'approvalDone', reqId: 'req-1', decision: 'allow' })
    expect(d.chat.thread('p1').items.find((i) => i.kind === 'tool')).toMatchObject({
      approval: { decided: 'allow', on: 'My phone' }
    })
    expect(d.chat.approve('p1', 'nope', 'allow')).toBe(false)
  })

  it('an answer here is not written in the chat', async () => {
    const d = await desktop({})
    askBash(d)
    const before = d.chat.thread('p1').items.length
    expect(d.chat.approve('p1', 'req-1', 'deny')).toBe(true)
    expect(d.chat.thread('p1').items).toHaveLength(before)
  })
})

describe('RelayHost: tool approvals from the web', () => {
  afterEach(() => vi.useRealTimers())

  it('is off by default: no feature, no approve on the item, chat.approve refused', async () => {
    const d = await desktop({})
    expect(d.host.getView().approvals).toBe('off')
    askBash(d)
    d.say({ kind: 'sync' })
    d.say({ kind: 'chat.open', paneId: 'p1' })
    await tick()
    const st = d.hear().find((m) => m.kind === 'state') as Extract<ToWeb, { kind: 'state' }>
    expect(st.features).not.toContain('approve')
    expect(st.projects[0]?.chats[0]?.waiting).toBe(true)
    const snap = d.hear().find((m) => m.kind === 'chat.snapshot') as Extract<
      ToWeb,
      { kind: 'chat.snapshot' }
    >
    const item = snap.items.find((i) => i.kind === 'tool')
    expect(item?.tool?.state).toBe('approval')
    expect(item?.approve).toBeUndefined()
    d.say(approveMsg('a1'))
    expect(await d.ack('a1')).toEqual({
      kind: 'ack',
      req: 'a1',
      ok: false,
      error: 'Tool approvals from the web are off on this computer.'
    })
    expect(d.approved).toEqual([])
  })

  it('turned on, sends the request with its id and time; Allow runs it once and says so', async () => {
    const d = await desktop({})
    await d.host.setApprovals('all')
    expect(d.saved().approvals).toBe('all')
    askBash(d, 'shell', true)
    d.say({ kind: 'sync' })
    d.say({ kind: 'chat.open', paneId: 'p1' })
    await tick()
    const st = d.hear().find((m) => m.kind === 'state') as Extract<ToWeb, { kind: 'state' }>
    expect(st.features).toContain('approve')
    const snap = d.hear().find((m) => m.kind === 'chat.snapshot') as Extract<
      ToWeb,
      { kind: 'chat.snapshot' }
    >
    expect(snap.items.find((i) => i.kind === 'tool')?.approve).toEqual({
      id: 'req-1',
      at: T0,
      canAlways: true
    })
    d.say(approveMsg('a1', 'always'))
    expect(await d.ack('a1')).toEqual({ kind: 'ack', req: 'a1', ok: true })
    expect(d.approved).toEqual([['p1', 'req-1', 'always']])
    // The browser sees it answered (no Allow any more) and the line in the chat.
    await tick(20)
    const ups = d.hear().filter((m) => m.kind === 'chat.update') as Extract<
      ToWeb,
      { kind: 'chat.update' }
    >[]
    const items = ups.flatMap((u) => u.items)
    const tool = items.filter((i) => i.kind === 'tool').at(-1)
    expect(tool?.approve).toBeUndefined()
    expect(tool?.answered).toEqual({ decision: 'always', on: 'My phone' })
    expect(
      items.some((i) => i.kind === 'notice' && /^Always allowed from web · My phone/.test(i.text))
    ).toBe(true)
  })

  it('refuses a replay, and the second of two answers (here first, then the web)', async () => {
    const d = await desktop({ approvals: 'all' })
    askBash(d)
    d.say(approveMsg('a1'))
    expect((await d.ack('a1')).ok).toBe(true)
    // The same answer again (a new frame: the relay's own replays are dropped before this).
    d.say(approveMsg('a2'))
    expect(await d.ack('a2')).toMatchObject({ ok: false, error: 'Already answered on My phone.' })
    expect(d.approved).toHaveLength(1)

    // Next request: the window answers first; the web's Allow then runs nothing.
    d.emit({ t: 'approvalDone', reqId: 'req-1', decision: 'allow' })
    d.setClock(() => T0 + 1000)
    askBash(d)
    expect(d.chat.approve('p1', 'req-1', 'deny')).toBe(true)
    d.say(approveMsg('a3', 'allow', T0 + 1000))
    expect(await d.ack('a3')).toMatchObject({
      ok: false,
      error: 'Already answered on Work laptop.'
    })
    expect(d.approved).toEqual([
      ['p1', 'req-1', 'allow'],
      ['p1', 'req-1', 'deny']
    ])
  })

  it('both at once: the tool is answered once', async () => {
    const d = await desktop({ approvals: 'all' })
    askBash(d)
    d.say(approveMsg('a1'))
    const local = d.chat.approve('p1', 'req-1', 'deny')
    const web = await d.ack('a1')
    expect([local, web.ok].filter(Boolean)).toHaveLength(1)
    expect(d.approved).toHaveLength(1)
  })

  it('refuses a stale request: the chat restarted and asks again under the same id', async () => {
    const d = await desktop({ approvals: 'all' })
    askBash(d)
    // The process ends: what waited is settled (denied), not answered by anyone.
    d.emit({ t: 'busy', busy: false })
    d.say(approveMsg('a1'))
    expect(await d.ack('a1')).toMatchObject({
      ok: false,
      error: 'That request isn’t waiting any more.'
    })
    // Restarted, it asks again with the same id, later: the old card's answer is not for it.
    d.setClock(() => T0 + 5000)
    askBash(d)
    d.say(approveMsg('a2', 'allow', T0))
    expect(await d.ack('a2')).toMatchObject({
      ok: false,
      error: 'That request isn’t waiting any more.'
    })
    d.say(approveMsg('a3', 'allow', T0 + 5000))
    expect((await d.ack('a3')).ok).toBe(true)
    expect(d.approved).toEqual([['p1', 'req-1', 'allow']])
  })

  it('refuses an expired request, a tool it keeps to itself, Always when not offered, a question', async () => {
    const d = await desktop({ approvals: 'files' })
    askBash(d, 'shell')
    d.say(approveMsg('a1'))
    expect(await d.ack('a1')).toMatchObject({
      ok: false,
      error: 'This computer takes only file reads and edits from the web: answer it there.'
    })
    d.emit({ t: 'busy', busy: false })
    d.setClock(() => T0 + 10)
    askBash(d, 'edit')
    d.say(approveMsg('a2', 'always', T0 + 10))
    expect(await d.ack('a2')).toMatchObject({
      ok: false,
      error: 'Always allow isn’t offered for this request.'
    })
    d.setClock(() => T0 + 10 + APPROVE_MAX_AGE_MS + 1)
    d.say(approveMsg('a3', 'allow', T0 + 10))
    expect(await d.ack('a3')).toMatchObject({
      ok: false,
      error: 'That request is over an hour old: answer it on the computer.'
    })
    expect(d.approved).toEqual([])
    // Still answerable here.
    expect(d.chat.approve('p1', 'req-1', 'allow')).toBe(true)

    d.emit({ t: 'busy', busy: false })
    d.emit({ t: 'busy', busy: true })
    d.emit({
      t: 'approval',
      reqId: 'req-q',
      toolId: null,
      name: 'AskUserQuestion',
      subtitle: '',
      preview: null,
      canAlways: false,
      questions: [{ question: 'Which?', header: 'H', multiSelect: false, options: [] }]
    })
    const at = (d.chat.thread('p1').items.at(-1) as { approval: { at: number } }).approval.at
    d.say({ ...approveMsg('a4', 'allow', at), approval: 'req-q' })
    expect(await d.ack('a4')).toMatchObject({
      ok: false,
      error: 'Answer that question with its card.'
    })
  })

  it('turning it off takes back the Allow the browser was shown', async () => {
    const d = await desktop({ approvals: 'all' })
    askBash(d)
    d.say({ kind: 'sync' })
    d.say({ kind: 'chat.open', paneId: 'p1' })
    await tick()
    await d.host.setApprovals('off')
    await tick(20)
    const states = d.hear().filter((m) => m.kind === 'state') as Extract<ToWeb, { kind: 'state' }>[]
    expect(states.at(-1)?.features).not.toContain('approve')
    const ups = d.hear().filter((m) => m.kind === 'chat.update') as Extract<
      ToWeb,
      { kind: 'chat.update' }
    >[]
    const tool = ups
      .flatMap((u) => u.items)
      .filter((i) => i.kind === 'tool')
      .at(-1)
    expect(tool?.tool?.state).toBe('approval')
    expect(tool?.approve).toBeUndefined()
    d.say(approveMsg('a1'))
    expect((await d.ack('a1')).ok).toBe(false)
  })
})

describe.skipIf(process.platform === 'win32')('end to end with fake claude', () => {
  let dir = ''
  afterEach(() => {
    if (dir) rmSync(dir, { recursive: true, force: true })
    dir = ''
  })

  it('fake claude asks to run Bash → the browser’s Allow through the relay → the tool runs', async () => {
    dir = mkdtempSync(path.join(os.tmpdir(), 'wg-web-approve-'))
    const fixture = path.resolve(__dirname, '../fixtures/fake-claude-chat.sh')
    let sessions: ChatSessions | null = null
    const events: ChatEvent[] = []
    const d = await desktop({
      approvals: 'all',
      now: Date.now,
      approve: (paneId, reqId, decision, answers) =>
        sessions?.approve(paneId, reqId, decision, answers)
    })
    sessions = new ChatSessions({
      spawn: spawnChatChild,
      emit: (_id, e) => {
        events.push(e)
        d.emit(e)
      },
      stopGraceMs: 200
    })
    const adapter = createClaudeAdapter()
    sessions.start(
      'p1',
      {
        file: fixture,
        args: adapter.args({
          sessionId: null,
          continueLast: false,
          model: null,
          effort: null,
          mode: null
        }),
        cwd: dir,
        env: { PATH: process.env.PATH ?? '/usr/bin:/bin', HOME: dir, CLAUDE_CONFIG_DIR: dir }
      },
      adapter
    )
    try {
      d.say({ kind: 'sync' })
      d.say({ kind: 'chat.open', paneId: 'p1' })
      sessions.send('p1', 'run it', [])
      // The browser sees the request it may answer.
      let approve: { id: string; at: number } | undefined
      for (let i = 0; i < 400 && !approve; i++) {
        await tick(10)
        for (const m of d.hear())
          if (m.kind === 'chat.update' || m.kind === 'chat.snapshot')
            for (const it of m.items) if (it.approve) approve = it.approve
      }
      expect(approve?.id).toBe('req-1')
      d.say({
        kind: 'chat.approve',
        req: 'go',
        paneId: 'p1',
        approval: approve!.id,
        at: approve!.at,
        decision: 'allow'
      })
      expect((await d.ack('go')).ok).toBe(true)
      // The tool ran: its result came back and the turn ended.
      for (let i = 0; i < 400 && !events.some((e) => e.t === 'turnEnd'); i++) await tick(10)
      expect(events).toContainEqual({
        t: 'toolResult',
        id: 'toolu_1',
        output: 'build removed',
        isError: false
      })
      expect(events).toContainEqual({ t: 'approvalDone', reqId: 'req-1', decision: 'allow' })
      const tool = d.chat.thread('p1').items.find((i) => i.kind === 'tool')
      expect(tool).toMatchObject({
        output: 'build removed',
        approval: { decided: 'allow', on: 'My phone' }
      })
      // The desktop's own Allow afterwards does nothing.
      expect(d.chat.approve('p1', 'req-1', 'allow')).toBe(false)
      expect(d.chatApi.approve).toHaveBeenCalledTimes(1)
    } finally {
      await sessions.stop('p1')
    }
  }, 15_000)
})
