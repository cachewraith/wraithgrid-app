import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { PassThrough } from 'node:stream'
import { EventEmitter } from 'node:events'
import { describe, expect, it } from 'vitest'
import { CHAT_FILES_MAX, CHAT_IMAGES_MAX, withAttachments, type ChatEvent } from '@shared/chat'
import { readPicked } from '../../src/main/chat/attach'
import { chatAdapterFor } from '../../src/main/chat/adapter'
import { createClaudeAdapter, describeClaudeTool } from '../../src/main/chat/claude'
import { ChatSessions, type ChatChild } from '../../src/main/chat/sessions'
import {
  EMPTY_THREAD,
  addUserMessage,
  applyChatEvent,
  capItems,
  chatStatus,
  parseThread,
  pendingApproval,
  serializeThread,
  setUserThumbs,
  validThumbs,
  type ChatItem,
  type ChatThread
} from '../../src/renderer/lib/chat-thread'
import {
  isDiagram,
  parseInline,
  parseMarkdown,
  plainFirstLine
} from '../../src/renderer/lib/markdown'

// Real claude 2.1.306 output (paths and the plugin list taken out): a Write that asks for
// approval, an interrupted turn, then a second turn in the same process.
const FIXTURE = readFileSync(path.join(__dirname, '../fixtures/claude-chat.ndjson'), 'utf8')
  .split('\n')
  .filter(Boolean)
  .map((l) => JSON.parse(l) as unknown)

const decodeAll = (): ChatEvent[] => {
  const a = createClaudeAdapter()
  return FIXTURE.flatMap((m) => a.decode(m).events)
}

// Real claude 2.1.306 output: a Bash call with run_in_background, the turn ends, the command
// finishes, and claude reads its result in a turn of its own (#39).
const BACKGROUND = readFileSync(
  path.join(__dirname, '../fixtures/claude-background.ndjson'),
  'utf8'
)
  .split('\n')
  .filter(Boolean)
  .map((l) => JSON.parse(l) as unknown)

const fold = (events: ChatEvent[], from: ChatThread = EMPTY_THREAD): ChatThread =>
  events.reduce((t, e) => applyChatEvent(t, e, 1000), from)

describe('claude chat adapter', () => {
  it('runs claude headless with stream-json both ways and approvals over stdio', () => {
    const a = createClaudeAdapter()
    const args = a.args({ sessionId: null, continueLast: false, model: null, effort: null })
    expect(args.slice(0, 1)).toEqual(['-p'])
    expect(args.join(' ')).toContain('--input-format stream-json --output-format stream-json')
    expect(args.join(' ')).toContain('--permission-prompt-tool stdio')
    expect(
      a.args({ sessionId: 'abc-1', continueLast: true, model: null, effort: null }).slice(-2)
    ).toEqual(['--resume', 'abc-1'])
    expect(a.args({ sessionId: null, continueLast: true, model: null, effort: null }).at(-1)).toBe(
      '--continue'
    )
    expect(a.hello()).toEqual([
      expect.objectContaining({ type: 'control_request', request: { subtype: 'initialize' } })
    ])
  })

  it('reads the models and plan from the initialize answer, and switches model live', () => {
    const a = createClaudeAdapter()
    const [hello] = a.hello() as { request_id: string }[]
    // The shape of real claude 2.1.306 output, trimmed.
    const out = a.decode({
      type: 'control_response',
      response: {
        subtype: 'success',
        request_id: hello!.request_id,
        response: {
          models: [
            {
              value: 'sonnet',
              displayName: 'Sonnet 5.5',
              description: 'Most efficient for simpler tasks',
              supportsEffort: true,
              supportedEffortLevels: ['low', 'high']
            },
            { value: 'x', displayName: 'X', supportsEffort: false },
            { displayName: 'no value' }
          ],
          account: { email: 'me@example.com', subscriptionType: 'Claude Pro' }
        }
      }
    })
    expect(out.events).toEqual([
      {
        t: 'capabilities',
        // This answer lists no commands.
        commands: [],
        models: [
          {
            value: 'sonnet',
            label: 'Sonnet 5.5',
            description: 'Most efficient for simpler tasks',
            efforts: ['low', 'high'],
            autoMode: false
          },
          { value: 'x', label: 'X', description: '', efforts: [], autoMode: false }
        ],
        account: { email: 'me@example.com', plan: 'Claude Pro' }
      }
    ])
    // Another request's answer is not the model list.
    expect(
      a.decode({ type: 'control_response', response: { subtype: 'success', request_id: 'other' } })
        .events
    ).toEqual([])
    expect(a.setModel('haiku')).toMatchObject({
      type: 'control_request',
      request: { subtype: 'set_model', model: 'haiku' }
    })
    expect(
      a.args({ sessionId: 's', continueLast: false, model: 'opus', effort: 'max' }).slice(-6)
    ).toEqual(['--resume', 's', '--model', 'opus', '--effort', 'max'])
  })

  it('allows bypass mid-chat, and a refused mode switch says why and keeps the mode in force', () => {
    const a = createClaudeAdapter()
    expect(a.args({ sessionId: null, continueLast: false, model: null, effort: null })).toContain(
      '--allow-dangerously-skip-permissions'
    )
    a.decode({ type: 'system', subtype: 'status', permissionMode: 'acceptEdits' })
    const req = a.setMode!('bypassPermissions') as { request_id: string }
    // Real claude 2.1.306 answer for a session started without the allow flag.
    const out = a.decode({
      type: 'control_response',
      response: {
        subtype: 'error',
        request_id: req.request_id,
        error:
          'Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions',
        error_code: 'bypass_not_launched'
      }
    })
    expect(out.events).toEqual([
      expect.objectContaining({ t: 'notice', level: 'error' }),
      { t: 'mode', mode: 'acceptEdits' }
    ])
    // Another request's error is not a mode change.
    expect(
      a.decode({ type: 'control_response', response: { subtype: 'error', request_id: 'x' } }).events
    ).toEqual([])
  })

  it('a CLI without an adapter has no chat view', () => {
    expect(chatAdapterFor('claude')).not.toBeNull()
    expect(chatAdapterFor('gemini')).toBeNull()
  })

  it('decodes a real session: session id, tool, approval, result, streamed text', () => {
    const events = decodeAll()
    expect(events[0]).toEqual({
      t: 'session',
      id: 'dd6d7ff1-33ba-479a-93f6-7d4d4c475db9',
      model: 'claude-haiku-5-5',
      terminalOnly: []
    })
    const tool = events.find((e) => e.t === 'tool')
    expect(tool).toMatchObject({
      t: 'tool',
      id: 'toolu_01QXxLZjFxVanbdFjNHLRbFZ',
      name: 'Write',
      kind: 'edit',
      subtitle: '/work/hello.txt',
      preview: { type: 'diff', before: '', after: 'hi\n' }
    })
    expect(events.find((e) => e.t === 'approval')).toMatchObject({
      toolId: 'toolu_01QXxLZjFxVanbdFjNHLRbFZ',
      name: 'Write',
      canAlways: true
    })
    expect(events.find((e) => e.t === 'toolResult')).toMatchObject({ isError: false })
    const text = events
      .filter((e): e is Extract<ChatEvent, { t: 'text' }> => e.t === 'text')
      .map((e) => e.delta)
      .join('')
    // Streamed once as deltas, not again from the full message.
    expect(text.match(/Created `hello\.txt`/g)).toHaveLength(1)
    expect(text).toContain('ok')
  })

  it('a stopped turn is a notice, not an error', () => {
    const turns = decodeAll().filter((e) => e.t === 'turnEnd')
    expect(turns).toHaveLength(3)
    expect(turns.map((t) => (t as { error: string | null }).error)).toEqual([null, null, null])
    expect(decodeAll()).toContainEqual({ t: 'notice', level: 'info', text: 'Interrupted' })
  })

  it('answers approvals with the input claude asked about, never the renderer', () => {
    const a = createClaudeAdapter()
    const req = FIXTURE.find((m) => (m as { type: string }).type === 'control_request')!
    a.decode(req)
    const id = (req as { request_id: string }).request_id
    expect(a.answer('nope', 'allow')).toBeNull()
    expect(a.answer(id, 'always')).toEqual({
      type: 'control_response',
      response: {
        subtype: 'success',
        request_id: id,
        response: {
          behavior: 'allow',
          updatedInput: { file_path: '/work/hello.txt', content: 'hi\n' },
          updatedPermissions: [{ type: 'setMode', mode: 'acceptEdits', destination: 'session' }]
        }
      }
    })
    // Answered once only.
    expect(a.answer(id, 'deny')).toBeNull()
  })

  it('AskUserQuestion: shows its questions and sends the picks back as `answers`', () => {
    const a = createClaudeAdapter()
    const input = {
      questions: [
        {
          question: 'Which color?',
          header: 'Color',
          multiSelect: false,
          options: [
            { label: 'Red', description: 'Warm' },
            { label: 'Blue', description: 'Cool' }
          ]
        }
      ]
    }
    const out = a.decode({
      type: 'control_request',
      request_id: 'rq',
      request: {
        subtype: 'can_use_tool',
        tool_name: 'AskUserQuestion',
        input,
        permission_suggestions: [],
        tool_use_id: 'tq'
      }
    })
    expect(out.events[0]).toMatchObject({ t: 'approval', questions: input.questions })
    expect(a.answer('rq', 'allow', { 'Which color?': 'Blue' })).toMatchObject({
      response: {
        response: {
          behavior: 'allow',
          updatedInput: { ...input, answers: { 'Which color?': 'Blue' } }
        }
      }
    })
  })

  it('refuses control requests meant for an SDK host so claude does not wait', () => {
    const out = createClaudeAdapter().decode({
      type: 'control_request',
      request_id: 'r1',
      request: { subtype: 'hook_callback' }
    })
    expect(out.events).toEqual([])
    expect(out.replies).toEqual([
      {
        type: 'control_response',
        response: { subtype: 'error', request_id: 'r1', error: 'Not supported by Wraithgrid' }
      }
    ])
  })

  it('skips a subagent’s own steps', () => {
    const out = createClaudeAdapter().decode({
      type: 'assistant',
      parent_tool_use_id: 'toolu_x',
      message: { id: 'm', content: [{ type: 'text', text: 'inner' }] }
    })
    expect(out.events).toEqual([])
  })

  it('describes tools by kind', () => {
    expect(describeClaudeTool('Bash', { command: 'ls -la\necho', description: 'List' })).toEqual({
      kind: 'shell',
      subtitle: 'List',
      preview: { type: 'code', text: 'ls -la\necho' }
    })
    expect(describeClaudeTool('Grep', { pattern: 'foo', path: 'src' }).subtitle).toBe(
      'foo  in  src'
    )
    expect(
      describeClaudeTool('TodoWrite', {
        todos: [
          { content: 'a', status: 'completed' },
          { content: 'b', status: 'in_progress' }
        ]
      })
    ).toMatchObject({ kind: 'todo', subtitle: '1/2 done' })
    expect(describeClaudeTool('mcp__x__y', { q: 'hello' })).toMatchObject({
      kind: 'other',
      subtitle: 'hello'
    })
    // A proposed plan goes as its markdown (the plan card), not as JSON.
    expect(describeClaudeTool('ExitPlanMode', { plan: '# Fix\n- a "b"' })).toEqual({
      kind: 'other',
      subtitle: '# Fix',
      preview: { type: 'code', text: '# Fix\n- a "b"' }
    })
  })

  it('sends pasted images as base64 blocks before the text', () => {
    expect(createClaudeAdapter().user('look', [{ mediaType: 'image/png', data: 'AAAA' }])).toEqual({
      type: 'user',
      message: {
        role: 'user',
        content: [
          { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'AAAA' } },
          { type: 'text', text: 'look' }
        ]
      }
    })
  })
})

describe('background work (#39)', () => {
  it("lists the running task after the turn ends, then clears it and runs claude's own turn", () => {
    const a = createClaudeAdapter()
    const steps = BACKGROUND.map((m) => a.decode(m).events)
    const all = steps.flat()
    const bg = all.filter((e) => e.t === 'background') as Extract<ChatEvent, { t: 'background' }>[]
    expect(bg).toHaveLength(2)
    expect(bg[0]!.tasks).toEqual([
      {
        id: 'b8khg48uw',
        kind: 'shell',
        label: 'Sleep 15 seconds then echo done',
        since: expect.any(Number)
      }
    ])
    expect(bg[1]!.tasks).toEqual([])
    // The ending is news, under the tool that started it (#63), and claude's unasked follow-up
    // turn marks the chat busy again.
    const at = all.findIndex((e) => e.t === 'taskResult')
    expect(all[at]).toEqual({
      t: 'taskResult',
      toolId: 'toolu_019GrbvoSNixgnNjkvrCAZ5W',
      ok: true,
      text: 'Background command "Sleep 15 seconds then echo done" completed (exit code 0)'
    })
    expect(all.slice(at)).toContainEqual({ t: 'busy', busy: true })

    // In the thread: idle but "background" between the two turns, idle at the end.
    let t = addUserMessage(EMPTY_THREAD, 'run it', 0, 1000)
    const firstEnd = all.findIndex((e) => e.t === 'turnEnd')
    t = fold(all.slice(0, firstEnd + 2), t)
    expect(t.busy).toBe(false)
    expect(chatStatus(t)).toBe('background')
    t = fold(all.slice(firstEnd + 2), t)
    expect(t.background).toEqual([])
    expect(chatStatus(t)).toBe('idle')
    const tool = t.items.find((i) => i.kind === 'tool' && i.id === 'toolu_019GrbvoSNixgnNjkvrCAZ5W')
    expect(tool).toMatchObject({ result: { ok: true, text: expect.stringContaining('completed') } })
    expect(t.items.some((i) => i.kind === 'notice' && i.text.includes('completed'))).toBe(false)
  })

  it('a result for a tool not in the thread falls back to a short notice (#63)', () => {
    const t = applyChatEvent(
      EMPTY_THREAD,
      { t: 'taskResult', toolId: 'gone', ok: false, text: 'x'.repeat(500) },
      0
    )
    expect(t.items).toEqual([
      { kind: 'notice', id: expect.any(String), level: 'error', text: 'x'.repeat(300) }
    ])
  })

  it('a saved result is kept only when well-formed (#63)', () => {
    const tool = (result: unknown) => ({
      kind: 'tool',
      id: 't1',
      name: 'Agent',
      toolKind: 'agent',
      subtitle: 's',
      preview: null,
      output: 'ok',
      isError: false,
      approval: null,
      result
    })
    const load = (result: unknown) =>
      parseThread(serializeThread({ ...EMPTY_THREAD, items: [tool(result) as ChatItem] })).items[0]
    expect(load({ ok: true, text: '**Verdict:** PASS' })).toMatchObject({
      result: { ok: true, text: '**Verdict:** PASS' }
    })
    expect(load({ ok: 'yes', text: 1 })).not.toHaveProperty('result')
  })

  it("keeps a task's start time across list updates; the process ending clears the list", () => {
    const a = createClaudeAdapter()
    const list = (ids: string[]) =>
      a.decode({
        type: 'system',
        subtype: 'background_tasks_changed',
        tasks: ids.map((id) => ({ task_id: id, task_type: 'local_agent', description: id }))
      }).events[0] as Extract<ChatEvent, { t: 'background' }>
    const first = list(['x'])
    const second = list(['x', 'y'])
    expect(second.tasks[0]!.since).toBe(first.tasks[0]!.since)
    expect(second.tasks[1]!.kind).toBe('agent')
    const t = fold([second, { t: 'exit', code: 0, signal: null, error: null }])
    expect(t.background).toEqual([])
  })

  it('a long foreground command is a task too, but its end is no notice (#51)', () => {
    // Real claude 2.1.306 output for `sleep 5 && echo hi` run in the foreground, trimmed.
    const a = createClaudeAdapter()
    const events = [
      {
        type: 'system',
        subtype: 'task_started',
        task_id: 'bjnrnx53m',
        tool_use_id: 'toolu_01',
        description: 'Wait then say hi',
        is_backgrounded: false,
        task_type: 'local_bash'
      },
      {
        type: 'system',
        subtype: 'task_notification',
        task_id: 'bjnrnx53m',
        tool_use_id: 'toolu_01',
        status: 'completed',
        output_file: '',
        summary: 'Wait then say hi'
      }
    ].flatMap((m) => a.decode(m).events)
    expect(events).toEqual([])
  })

  it("a subagent's background task ending starts no turn; the chat's own one does", () => {
    // Four background agents each ran shell commands in the background: every one that ended
    // was taken for a turn claude would start, and the chat stayed on Thinking for hours.
    const a = createClaudeAdapter()
    const decode = (m: Record<string, unknown>): ChatEvent[] => a.decode(m).events
    decode({
      type: 'assistant',
      message: { id: 'm1', content: [{ type: 'tool_use', id: 'toolu_agent', name: 'Agent' }] }
    })
    // The subagent's own step (filtered) and its shell task (reported at the top level).
    decode({
      type: 'assistant',
      parent_tool_use_id: 'toolu_agent',
      message: { id: 'm2', content: [{ type: 'tool_use', id: 'toolu_sub', name: 'Bash' }] }
    })
    const sub = [
      {
        type: 'system',
        subtype: 'task_started',
        task_id: 'bsub',
        tool_use_id: 'toolu_sub',
        is_backgrounded: true,
        task_type: 'local_bash'
      },
      {
        type: 'system',
        subtype: 'background_tasks_changed',
        tasks: [{ task_id: 'bsub', task_type: 'local_bash', description: 'Build' }]
      },
      {
        type: 'system',
        subtype: 'task_notification',
        task_id: 'bsub',
        tool_use_id: 'toolu_sub',
        status: 'killed',
        output_file: '/tmp/bsub.output',
        summary: 'Background command "Build" was stopped'
      }
    ].flatMap(decode)
    expect(sub.filter((e) => e.t !== 'background')).toEqual([])

    const own = decode({
      type: 'system',
      subtype: 'task_notification',
      task_id: 'bagent',
      tool_use_id: 'toolu_agent',
      status: 'completed',
      output_file: '/tmp/bagent.output',
      summary: 'Agent "Check" completed'
    })
    expect(own).toEqual([
      { t: 'taskResult', toolId: 'toolu_agent', ok: true, text: 'Agent "Check" completed' },
      { t: 'busy', busy: true }
    ])
  })
})

describe('chat thread', () => {
  it('folds the real session into messages, a tool card and turn footers', () => {
    let t = addUserMessage(EMPTY_THREAD, 'make hello.txt', 0, 1000)
    expect(chatStatus(t)).toBe('running')
    t = fold(decodeAll(), t)
    expect(t.sessionId).toBe('66c48029-202a-4285-83f3-e703fccd20e8')
    expect(t.busy).toBe(false)
    const kinds = t.items.map((i) => i.kind)
    expect(kinds[0]).toBe('user')
    expect(kinds).toContain('tool')
    expect(kinds.filter((k) => k === 'turn')).toHaveLength(3)
    const tool = t.items.find((i) => i.kind === 'tool')!
    expect(tool).toMatchObject({ output: expect.stringContaining('File created'), isError: false })
  })

  it('a pending approval makes the status "approval" until answered', () => {
    let t = applyChatEvent(EMPTY_THREAD, { t: 'busy', busy: true }, 0)
    t = fold(
      [
        { t: 'tool', id: 'x', name: 'Bash', kind: 'shell', subtitle: 'ls', preview: null },
        {
          t: 'approval',
          reqId: 'r',
          toolId: 'x',
          name: 'Bash',
          subtitle: 'ls',
          preview: null,
          canAlways: false
        }
      ],
      t
    )
    expect(t.items).toHaveLength(1)
    expect(pendingApproval(t)?.id).toBe('x')
    expect(chatStatus(t)).toBe('approval')
    t = applyChatEvent(t, { t: 'approvalDone', reqId: 'r', decision: 'allow' }, 0)
    expect(chatStatus(t)).toBe('running')
  })

  it('a crash shows its error and ends the turn', () => {
    const t = fold([
      { t: 'busy', busy: true },
      { t: 'exit', code: 1, signal: null, error: 'Not logged in' }
    ])
    expect(t.busy).toBe(false)
    expect(t.items.at(-1)).toMatchObject({ kind: 'notice', level: 'error', text: 'Not logged in' })
  })

  it('round-trips through the saved view; unanswered approvals come back settled', () => {
    const t = fold([
      { t: 'session', id: 's1', model: 'm' },
      { t: 'tool', id: 'x', name: 'Bash', kind: 'shell', subtitle: 'ls', preview: null },
      {
        t: 'approval',
        reqId: 'r',
        toolId: 'x',
        name: 'Bash',
        subtitle: 'ls',
        preview: null,
        canAlways: false
      }
    ])
    const back = parseThread(serializeThread(t))
    expect(back.sessionId).toBe('s1')
    expect(back.restored).toBe(1)
    expect(pendingApproval(back)).toBeNull()
    expect(parseThread('{"v":99}')).toBe(EMPTY_THREAD)
    expect(parseThread('not json')).toBe(EMPTY_THREAD)
    expect(parseThread(null)).toBe(EMPTY_THREAD)
  })

  it('keeps sent thumbnails in the saved view, and only image data URLs (#50)', () => {
    const png = 'data:image/png;base64,iVBORw0KGgo='
    let t = addUserMessage(EMPTY_THREAD, 'look', 2, 1000)
    const id = t.items[0]!.id
    expect(t.items[0]).toMatchObject({ images: 2 })
    expect(t.items[0]).not.toHaveProperty('thumbs')
    t = setUserThumbs(t, id, [png, 'data:image/webp;base64,UklGRg=='])
    expect(t.items[0]).toMatchObject({ thumbs: [png, 'data:image/webp;base64,UklGRg=='] })
    expect(setUserThumbs(t, 'nope', [png])).toBe(t)
    const back = parseThread(serializeThread(t))
    expect(back.items[0]).toMatchObject({ images: 2, thumbs: [png, expect.any(String)] })

    expect(
      validThumbs([
        png,
        'javascript:alert(1)',
        'data:text/html;base64,PGI+',
        'data:image/svg+xml;base64,PHN2Zz4=',
        7
      ])
    ).toEqual([png])
    expect(validThumbs(['data:image/png;base64,abc"onerror="x'])).toBeUndefined()
    expect(validThumbs('x')).toBeUndefined()
    // A damaged save loses the thumbnails, not the message.
    const raw = JSON.parse(serializeThread(t)) as { items: { thumbs: unknown }[] }
    raw.items[0]!.thumbs = ['data:text/html;base64,PGI+']
    const bad = parseThread(JSON.stringify(raw))
    expect(bad.items[0]).toMatchObject({ kind: 'user', text: 'look', images: 2 })
    expect(bad.items[0]).not.toHaveProperty('thumbs')
  })

  it("drops saved notices that only repeat the tool's description (#51)", () => {
    const t = fold([
      { t: 'tool', id: 'x', name: 'Bash', kind: 'shell', subtitle: 'Run tests', preview: null },
      { t: 'notice', level: 'info', text: 'Run tests' },
      { t: 'notice', level: 'info', text: 'Interrupted' },
      { t: 'tool', id: 'y', name: 'Bash', kind: 'shell', subtitle: 'Build', preview: null },
      { t: 'notice', level: 'error', text: 'Build' }
    ])
    const back = parseThread(serializeThread(t))
    expect(back.items.map((i) => (i.kind === 'notice' ? i.text : i.id))).toEqual([
      'x',
      'Interrupted',
      'y',
      'Build'
    ])
  })
})

class FakeChild extends EventEmitter {
  pid = 4242
  stdin = new PassThrough()
  stdout = new PassThrough()
  stderr = new PassThrough()
  written: unknown[] = []
  signals: string[] = []
  constructor() {
    super()
    this.stdin.on('data', (d: Buffer) =>
      d
        .toString()
        .split('\n')
        .filter(Boolean)
        .forEach((l) => this.written.push(JSON.parse(l)))
    )
  }
  kill(signal = 'SIGTERM'): boolean {
    this.signals.push(signal)
    setImmediate(() => this.emit('exit', null, signal))
    return true
  }
}

const tick = (): Promise<void> => new Promise((r) => setImmediate(r))

describe('live item cap (#141)', () => {
  it('a long chat drops its oldest items in one step, keeping the restored count right', () => {
    const items = Array.from({ length: 1001 }, (_, i) => ({
      kind: 'notice' as const,
      id: `n${i}`,
      level: 'info' as const,
      text: String(i)
    }))
    const capped = capItems({ ...EMPTY_THREAD, items, restored: 300 })
    expect(capped.items).toHaveLength(800)
    expect(capped.items[0]!.id).toBe('n201')
    expect(capped.restored).toBe(99)
    const small = { ...EMPTY_THREAD, items: items.slice(0, 1000) }
    expect(capItems(small)).toBe(small)
  })
})

describe('chat sessions', () => {
  const setup = () => {
    const child = new FakeChild()
    const events: ChatEvent[] = []
    const sessions = new ChatSessions({
      spawn: () => child as unknown as ChatChild,
      emit: (_id, e) => events.push(e),
      stopGraceMs: 50
    })
    sessions.start('p1', { file: 'claude', args: [], cwd: '/', env: {} }, createClaudeAdapter())
    return { child, events, sessions }
  }

  it('says hello, sends messages, decodes split lines and answers approvals', async () => {
    const { child, events, sessions } = setup()
    expect(sessions.send('p1', 'hi', [])).toBe(true)
    // One line in two chunks, then a line of noise.
    const req = JSON.stringify(
      FIXTURE.find((m) => (m as { type: string }).type === 'control_request')
    )
    child.stdout.write(req.slice(0, 40))
    child.stdout.write(`${req.slice(40)}\nnot json\n`)
    await tick()
    const approval = events.find((e) => e.t === 'approval') as { reqId: string }
    expect(approval).toBeTruthy()
    expect(sessions.approve('p1', approval.reqId, 'deny')).toBe(true)
    await tick()
    expect(child.written.map((m) => (m as { type: string }).type)).toEqual([
      'control_request',
      'user',
      'control_response'
    ])
    expect(events).toContainEqual({ t: 'busy', busy: true })
    expect(events).toContainEqual({ t: 'approvalDone', reqId: approval.reqId, decision: 'deny' })
  })

  it('reports a crash with its last stderr line', async () => {
    const { child, events, sessions } = setup()
    child.stderr.write('warming up\nError: Invalid API key\n')
    await tick()
    child.emit('exit', 1, null)
    expect(sessions.has('p1')).toBe(false)
    expect(events.at(-1)).toEqual({
      t: 'exit',
      code: 1,
      signal: null,
      error: 'Error: Invalid API key'
    })
  })

  it('a requested stop is quiet: no exit event for a process the window replaced', async () => {
    const { child, events, sessions } = setup()
    await sessions.stop('p1')
    expect(child.signals).toEqual(['SIGTERM'])
    expect(events.some((e) => e.t === 'exit')).toBe(false)
    expect(sessions.count).toBe(0)
  })

  it('a message queued while a turn runs keeps the chat busy until its own turn ends', async () => {
    const { child, events, sessions } = setup()
    const result = `${JSON.stringify({ type: 'result', subtype: 'success', is_error: false })}\n`
    const busy = () =>
      events.filter((e) => e.t === 'busy').map((e) => (e as { busy: boolean }).busy)
    sessions.send('p1', 'first', [])
    sessions.send('p1', 'queued', [])
    child.stdout.write(result)
    await tick()
    // The first turn ended, the queued one runs: still busy.
    expect(busy()).toEqual([true, true])
    expect(events.filter((e) => e.t === 'turnEnd')).toHaveLength(1)
    child.stdout.write(result)
    await tick()
    expect(busy()).toEqual([true, true, false])
    // An interrupt ends everything at once, queued turns included.
    sessions.send('p1', 'a', [])
    sessions.send('p1', 'b', [])
    sessions.interrupt('p1')
    child.stdout.write(result)
    await tick()
    expect(busy().at(-1)).toBe(false)
  })

  it('a failed turn (usage limit) ends the queued ones too: the chat goes idle', async () => {
    const { child, events, sessions } = setup()
    const busy = () =>
      events.filter((e) => e.t === 'busy').map((e) => (e as { busy: boolean }).busy)
    sessions.send('p1', 'first', [])
    sessions.send('p1', 'queued', [])
    sessions.send('p1', 'another', [])
    child.stdout.write(
      `${JSON.stringify({ type: 'result', subtype: 'success', is_error: true, result: "You've hit your session limit · resets 4:40pm" })}\n`
    )
    await tick()
    expect(busy().at(-1)).toBe(false)
    expect(events.find((e) => e.t === 'turnEnd')).toMatchObject({
      error: "You've hit your session limit · resets 4:40pm"
    })
  })

  it('Stop with no turn running in claude still ends the wait', async () => {
    const child = new FakeChild()
    const events: ChatEvent[] = []
    const sessions = new ChatSessions({
      spawn: () => child as unknown as ChatChild,
      emit: (_id, e) => events.push(e),
      interruptWaitMs: 20
    })
    sessions.start('p1', { file: 'claude', args: [], cwd: '/', env: {} }, createClaudeAdapter())
    sessions.send('p1', 'hi', [])
    sessions.interrupt('p1')
    // claude says nothing back.
    await new Promise((r) => setTimeout(r, 40))
    expect(events.filter((e) => e.t === 'busy').at(-1)).toEqual({ t: 'busy', busy: false })
    await sessions.stop('p1')
  })

  it('a turn claude starts on its own marks the chat busy once, then idle (#39)', async () => {
    const { child, events, sessions } = setup()
    const busy = () =>
      events.filter((e) => e.t === 'busy').map((e) => (e as { busy: boolean }).busy)
    sessions.send('p1', 'run it in the background', [])
    for (const m of BACKGROUND) child.stdout.write(`${JSON.stringify(m)}\n`)
    await tick()
    expect(busy()).toEqual([true, false, true, false])
    // The process dying takes its background work with it.
    sessions.send('p1', 'again', [])
    child.stdout.write(`${JSON.stringify(BACKGROUND[3])}\n`)
    await tick()
    child.emit('exit', 0, null)
    expect(events.filter((e) => e.t === 'background').at(-1)).toEqual({
      t: 'background',
      tasks: []
    })
  })

  it('a second start for the pane stops the first; the old one says nothing more (#135)', async () => {
    const children = [new FakeChild(), new FakeChild()]
    const events: ChatEvent[] = []
    const launch = { file: 'claude', args: [], cwd: '/', env: {} }
    let n = 0
    const sessions = new ChatSessions({
      spawn: () => children[n++] as unknown as ChatChild,
      emit: (_id, e) => events.push(e),
      stopGraceMs: 50
    })
    sessions.start('p1', launch, createClaudeAdapter())
    sessions.start('p1', launch, createClaudeAdapter())
    expect(children[0]!.signals).toEqual(['SIGTERM'])
    expect(sessions.count).toBe(1)
    const result = `${JSON.stringify({ type: 'result', subtype: 'success', is_error: false })}\n`
    sessions.send('p1', 'hi', [])
    children[0]!.stdout.write(result)
    await tick()
    // The old process's turn end and exit don't reach the pane: the new one is still busy.
    expect(events).toEqual([{ t: 'busy', busy: true }])
    expect(sessions.busyCount).toBe(1)
    children[1]!.stdout.write(result)
    await tick()
    expect(events.filter((e) => e.t === 'busy').at(-1)).toEqual({ t: 'busy', busy: false })
    expect(sessions.busyCount).toBe(0)
    await sessions.stopAll()
  })

  it('alive lists running processes with busy and start time; a stopped one is gone', async () => {
    const children = [new FakeChild(), new FakeChild()]
    let n = 0
    let t = 1000
    const sessions = new ChatSessions({
      spawn: () => children[n++] as unknown as ChatChild,
      emit: () => {},
      stopGraceMs: 50,
      now: () => t
    })
    const launch = { file: 'claude', args: [], cwd: '/', env: {} }
    sessions.start('b', launch, createClaudeAdapter())
    t = 500
    sessions.start('a-side', launch, createClaudeAdapter())
    sessions.send('b', 'hi', [])
    expect(sessions.alive()).toEqual([
      { paneId: 'a-side', pid: 4242, busy: false, startedAt: 500 },
      { paneId: 'b', pid: 4242, busy: true, startedAt: 1000 }
    ])
    const stopped = sessions.stop('b')
    expect(sessions.alive().map((x) => x.paneId)).toEqual(['a-side'])
    await stopped
    await sessions.stopAll()
    expect(sessions.alive()).toEqual([])
  })

  it('interrupt goes over the pipe, not a signal', async () => {
    const { child, sessions } = setup()
    sessions.interrupt('p1')
    await tick()
    expect(child.signals).toEqual([])
    expect(child.written.at(-1)).toMatchObject({ request: { subtype: 'interrupt' } })
  })
})

describe('markdown', () => {
  it('parses the blocks agents write', () => {
    const md = [
      '## Plan',
      '',
      'Some **bold** and `code` text.',
      '',
      '- [x] done item',
      '- [ ] open item',
      '  - nested',
      '',
      '1. first',
      '2. second',
      '',
      '> quoted',
      '',
      '| a | b |',
      '|---|--:|',
      '| 1 | 2 |',
      '',
      '---',
      '```ts',
      'const x = 1',
      '```'
    ].join('\n')
    const types = parseMarkdown(md).map((b) => b.type)
    expect(types).toEqual(['heading', 'para', 'list', 'list', 'quote', 'table', 'hr', 'code'])
    const tasks = parseMarkdown(md)[2] as Extract<
      ReturnType<typeof parseMarkdown>[number],
      { type: 'list' }
    >
    expect(tasks.items.map((i) => i.task)).toEqual([true, false])
    expect(tasks.items[1]!.sub!.items.map((i) => i.task)).toEqual([null])
    const table = parseMarkdown(md)[5] as { align: unknown[] }
    expect(table.align).toEqual([null, 'right'])
  })

  describe('nested lists (#192)', () => {
    type L = Extract<ReturnType<typeof parseMarkdown>[number], { type: 'list' }>
    const list = (md: string): L => parseMarkdown(md)[0] as L
    const text = (l: L): string[] => l.items.map((i) => (i.c[0] as { v: string }).v)

    it('a numbered sub-list starts again and the main list goes on', () => {
      const l = list(
        [
          '1. Open Firebase',
          '2. Click Add fingerprint',
          '   1. SHA-1: aa',
          '   2. SHA-256: bb',
          '3. Download the json',
          '4. Uninstall the app'
        ].join('\n')
      )
      expect(l).toMatchObject({ ordered: true, start: 1 })
      expect(text(l)).toEqual([
        'Open Firebase',
        'Click Add fingerprint',
        'Download the json',
        'Uninstall the app'
      ])
      expect(l.items[1]!.sub).toMatchObject({ ordered: true, start: 1 })
      expect(text(l.items[1]!.sub!)).toEqual(['SHA-1: aa', 'SHA-256: bb'])
    })

    it('bullets under numbers and numbers under bullets keep their own kind', () => {
      const a = list('1. one\n  - dot\n2. two')
      expect(a.items[0]!.sub).toMatchObject({ ordered: false })
      expect(text(a)).toEqual(['one', 'two'])
      const b = list('- a\n  1. x\n  2. y\n- b')
      expect(b.ordered).toBe(false)
      expect(b.items[0]!.sub).toMatchObject({ ordered: true, start: 1 })
    })

    it('three levels deep, a sub-list keeps its own start, wrapped lines stay with their item', () => {
      const l = list('- a\n  - b\n    - c\n      more\n  - d\n- e\n  3. three\n  4. four')
      expect(text(l)).toEqual(['a', 'e'])
      const b = l.items[0]!.sub!
      expect(text(b)).toEqual(['b', 'd'])
      expect(b.items[0]!.sub!.items[0]!.c.map((n) => (n as { v: string }).v).join('')).toBe(
        'c more'
      )
      expect(l.items[1]!.sub).toMatchObject({ ordered: true, start: 3 })
    })
  })

  it('an unclosed fence while streaming is an open code block', () => {
    expect(parseMarkdown('```py\nprint(1)')).toEqual([
      { type: 'code', lang: 'py', text: 'print(1)', open: true }
    ])
  })

  it('box-drawing code blocks are diagrams', () => {
    expect(isDiagram('┌──┐\n│ a │\n└──┘')).toBe(true)
    expect(isDiagram('██ 50%')).toBe(true)
    expect(isDiagram('a -> b\n|  c  |')).toBe(false)
  })

  it('links only to http(s) and mailto', () => {
    expect(parseInline('[x](https://a.dev) [y](javascript:alert(1))')).toEqual([
      { t: 'a', href: 'https://a.dev', c: [{ t: 'text', v: 'x' }] },
      { t: 'text', v: ' [y](javascript:alert(1))' }
    ])
    expect(parseInline('see https://x.io/a.')).toEqual([
      { t: 'text', v: 'see ' },
      { t: 'a', href: 'https://x.io/a', c: [{ t: 'text', v: 'https://x.io/a' }] },
      { t: 'text', v: '.' }
    ])
  })

  it('keeps snake_case words and lone stars as text', () => {
    expect(parseInline('a_b_c and 2 * 3 * 4')).toEqual([{ t: 'text', v: 'a_b_c and 2 * 3 * 4' }])
    expect(parseInline('*em* __b__ ~~s~~')).toEqual([
      { t: 'i', c: [{ t: 'text', v: 'em' }] },
      { t: 'text', v: ' ' },
      { t: 'b', c: [{ t: 'text', v: 'b' }] },
      { t: 'text', v: ' ' },
      { t: 's', c: [{ t: 'text', v: 's' }] }
    ])
  })
})

describe('chat attachments', () => {
  it('lists attached files after the message, one path a line', () => {
    expect(withAttachments('look', [])).toBe('look')
    expect(withAttachments('look', ['/a/b.ts', '/c d.md'])).toBe(
      'look\n\nAttached files:\n- /a/b.ts\n- /c d.md'
    )
    expect(withAttachments('', ['/x\nevil'])).toBe('Attached files:\n- /x evil')
  })

  it('reads picked images as images; other files, and images past the limit, go as paths', async () => {
    const dir = mkdtempSync(path.join(os.tmpdir(), 'wg-attach-'))
    try {
      const png = (n: number): string => {
        const f = path.join(dir, `i${n}.PNG`)
        writeFileSync(f, Buffer.from([0x89, 0x50, 0x4e, 0x47, n]))
        return f
      }
      const imgs = Array.from({ length: CHAT_IMAGES_MAX + 1 }, (_, i) => png(i))
      const txt = path.join(dir, 'notes.ts')
      writeFileSync(txt, 'x')
      const r = await readPicked([...imgs, txt])
      expect(r.images).toHaveLength(CHAT_IMAGES_MAX)
      expect(r.images[0]).toEqual({
        mediaType: 'image/png',
        data: Buffer.from([0x89, 0x50, 0x4e, 0x47, 0]).toString('base64')
      })
      expect(r.files).toEqual([imgs.at(-1), txt])
      const many = await readPicked(Array.from({ length: CHAT_FILES_MAX + 5 }, () => txt))
      expect(many.files).toHaveLength(CHAT_FILES_MAX)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})

describe('a result as one plain line (#63)', () => {
  it('takes the first real line without markdown marks', () => {
    expect(plainFirstLine('**Verdict: FAIL** All 53 tests pass')).toBe(
      'Verdict: FAIL All 53 tests pass'
    )
    expect(plainFirstLine('```\nVerdict: PASS\n```')).toBe('Verdict: PASS')
    expect(plainFirstLine('\n\n## Summary\nmore')).toBe('Summary')
    expect(plainFirstLine('- [x] `parseTuition` checked, see [docs](http://x)')).toBe(
      'parseTuition checked, see docs'
    )
    expect(plainFirstLine('use *care* with snake_case_names')).toBe(
      'use care with snake_case_names'
    )
    expect(plainFirstLine('  \n ')).toBe('')
  })
})
