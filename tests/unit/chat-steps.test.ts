import { describe, expect, it } from 'vitest'
import type { ToolPreview } from '../../src/shared/chat'
import {
  applyChatEvent,
  EMPTY_THREAD,
  markAnswered,
  parseThread,
  serializeThread,
  type ChatItem,
  type ChatThread
} from '../../src/renderer/lib/chat-thread'
import {
  editCounts,
  failure,
  folderLabel,
  planSteps,
  runSummary,
  splitCd,
  stepState,
  stepText,
  toolHidden,
  type PlanOptions,
  type ToolItem
} from '../../src/renderer/lib/chat-steps'

// Tool steps in a chat (#181): the folder rule, runs and their lines.
const CWD = '/home/me/proj'
const HOME = '/home/me'
let n = 0
const tool = (over: Partial<ToolItem> = {}): ToolItem => ({
  kind: 'tool',
  id: `t${++n}`,
  name: 'Bash',
  toolKind: 'shell',
  subtitle: 'ls',
  preview: { type: 'code', text: 'ls' },
  output: 'ok',
  isError: false,
  approval: null,
  ...over
})
const sh = (command: string, over: Partial<ToolItem> = {}): ToolItem =>
  tool({ subtitle: command.split('\n')[0]!, preview: { type: 'code', text: command }, ...over })
const text = (t = 'Found it.'): ChatItem => ({ kind: 'assistant', id: `a${++n}`, text: t })
const user = (): ChatItem => ({ kind: 'user', id: `u${++n}`, text: 'go', images: 0 })
const think = (t = 'hm'): ChatItem => ({ kind: 'thinking', id: `k${++n}`, text: t })
const turn = (): ChatItem => ({
  kind: 'turn',
  id: `e${++n}`,
  costUsd: null,
  durationMs: 1,
  error: null
})
const plan = (items: ChatItem[], over: Partial<PlanOptions> = {}) =>
  planSteps(items, {
    busy: false,
    turnStartedAt: null,
    thinking: 'collapsed',
    fold: true,
    open: new Set(),
    held: null,
    cwd: CWD,
    home: HOME,
    ...over
  })
const folded = (items: ChatItem[], over: Partial<PlanOptions> = {}): number[] =>
  plan(items, over).rows.flatMap((r, i) => (r.folded ? [i] : []))

describe('the folder of a command', () => {
  const said = (command: string, cwd = CWD) => {
    const { text, dir } = stepText(sh(command), cwd, HOME)
    return [text, dir]
  }
  it("drops a leading cd to the pane's folder", () => {
    expect(said(`cd ${CWD} && bun test`)).toEqual(['bun test', ''])
    expect(said(`cd ${CWD}/; bun test`)).toEqual(['bun test', ''])
    expect(said('cd . && ls')).toEqual(['ls', ''])
    expect(said('cd ~/proj && ls')).toEqual(['ls', ''])
    expect(said(`cd ${CWD}/a/.. && ls`)).toEqual(['ls', ''])
    expect(said(`cd ${CWD}\nbun test\nbun lint`)).toEqual(['bun test', ''])
  })
  it('says a folder inside it relative, another one by its end', () => {
    expect(said(`cd ${CWD}/app/web && ls`)).toEqual(['ls', 'app/web'])
    expect(said('cd ./app && ls')).toEqual(['ls', 'app'])
    expect(said('cd /srv/client/backend/database && psql')).toEqual(['psql', 'backend/database'])
    expect(said('cd /tmp && ls')).toEqual(['ls', '/tmp'])
    expect(said('cd / && ls')).toEqual(['ls', '/'])
    expect(said('cd .. && ls')).toEqual(['ls', '..'])
    // A name that only starts the same is another folder.
    expect(said(`cd ${CWD}-old && ls`)).toEqual(['ls', 'me/proj-old'])
  })
  it('reads quoted and escaped paths', () => {
    expect(said(`cd "${CWD}" && ls`)).toEqual(['ls', ''])
    expect(said(`cd '/home/me/my app/src' && ls`)).toEqual(['ls', 'my app/src'])
    expect(said('cd /home/me/proj/my\\ app && ls')).toEqual(['ls', 'my app'])
    expect(said(`cd "${CWD}/a && b" && ls`)).toEqual(['ls', 'a && b'])
  })
  it('leaves a cd alone, and what it cannot read', () => {
    for (const c of [
      'cd /tmp',
      'cd /tmp &&',
      'cd - && ls',
      'cd "$DIR" && ls',
      'cd $(pwd) && ls',
      'cd /tmp || ls',
      'cdx && ls'
    ])
      expect(splitCd(c), c).toBeNull()
    expect(said('cd /tmp')).toEqual(['cd /tmp', ''])
  })
  it('reads Windows paths', () => {
    const win = 'C:\\Users\\me\\proj'
    expect(said('cd C:\\Users\\me\\proj && dir', win)).toEqual(['dir', ''])
    expect(said('cd /d "c:\\users\\ME\\proj" && dir', win)).toEqual(['dir', ''])
    expect(said('cd /c/Users/me/proj && ls', win)).toEqual(['ls', ''])
    expect(said('cd C:\\Users\\me\\proj\\Api\\Web && dir', win)).toEqual(['dir', 'Api/Web'])
    expect(said('cd "D:\\other\\place\\here" && dir', win)).toEqual(['dir', 'place/here'])
  })
  it("keeps claude's description, with the whole command as the title", () => {
    const it = sh('cd /srv/a/b && make', { subtitle: 'Build it' })
    expect(stepText(it, CWD, HOME)).toEqual({
      text: 'Build it',
      dir: 'a/b',
      full: 'cd /srv/a/b && make'
    })
  })
  it('shows paths in the folder relative', () => {
    const search = tool({ toolKind: 'search', subtitle: `x  in  ${CWD}/src`, preview: null })
    expect(stepText(search, CWD, HOME).text).toBe('x  in  src')
    expect(stepText({ ...search, subtitle: `x  in  ${CWD}` }, CWD, HOME).text).toBe('x')
    const other = tool({ toolKind: 'other', name: 'db.query', subtitle: 'users', preview: null })
    expect(stepText(other, CWD, HOME).text).toBe('db.query users')
  })
  it('names the folder once for rows in a row', () => {
    const items = [
      sh('cd /srv/a/b && one'),
      sh('cd /srv/a/b && two'),
      sh('three'),
      sh('cd /srv/a/b && four')
    ]
    expect(plan(items).rows.map((r) => r.dir)).toEqual(['a/b', '', '', 'a/b'])
  })
  it('is empty for no folder', () => expect(folderLabel('', CWD, HOME)).toBe(''))
})

describe('what a row marks', () => {
  it('a failure: its code and the line that says why', () => {
    expect(
      failure(sh('x', { output: 'Exit code 1\nrunning\nTypeError: no such thing', isError: true }))
    ).toEqual({ label: 'exit 1', why: 'TypeError: no such thing' })
    expect(
      failure(tool({ output: '<tool_use_error>File not found</tool_use_error>', isError: true }))
    ).toEqual({ label: 'failed', why: 'File not found' })
    expect(failure(tool({ output: '', isError: true }))).toEqual({ label: 'failed', why: '' })
  })
  it('an edit: lines that really changed', () => {
    const edit = (preview: ToolPreview): ToolItem => tool({ toolKind: 'edit', preview })
    const diff = (before: string, after: string) =>
      editCounts(edit({ type: 'diff', path: 'a', before, after }))
    expect(diff('a\nb\nc', 'a\nx\ny\nc')).toEqual({ add: 2, del: 1 })
    expect(diff('a\nb\nc\nd', 'a\nc\nnew\nd')).toEqual({ add: 1, del: 1 })
    expect(diff('', 'one\ntwo\n')).toEqual({ add: 2, del: 0 })
    expect(diff('a', 'b\n… (90 more characters)')).toBeNull()
    expect(
      editCounts(edit({ type: 'code', text: '--- a\n+++ b\n@@ -1 +1,2 @@\n-x\n+y\n+z' }))
    ).toEqual({ add: 2, del: 1 })
    expect(editCounts(edit({ type: 'code', text: 'a new file\n+ a list' }))).toBeNull()
  })
  it('states', () => {
    const ask = { reqId: 'r', canAlways: false, decided: null }
    expect(stepState(tool({ output: null, approval: ask }), true)).toBe('waiting')
    expect(stepState(tool({ output: null }), true)).toBe('running')
    expect(stepState(tool({ output: null }), false)).toBe('stopped')
    expect(stepState(tool({ approval: { ...ask, decided: 'deny' } }), false)).toBe('denied')
  })
})

describe('runs', () => {
  it('fold once text follows, and only then', () => {
    const run = [tool(), tool(), tool(), tool()]
    const going = [user(), ...run]
    expect(folded(going, { busy: true })).toEqual([])
    expect(folded([...going, text()], { busy: true })).toEqual([1, 2, 3, 4])
    expect(folded([...going, text('  ')], { busy: true })).toEqual([])
    expect(folded([...going, turn()])).toEqual([1, 2, 3, 4])
    // Stopped without a turn's end, then written to again.
    expect(folded([...going, user()], { busy: true })).toEqual([1, 2, 3, 4])
  })
  it('keep the last three steps while working', () => {
    const items = [user(), ...Array.from({ length: 8 }, () => tool())]
    const p = plan(items, { busy: true })
    expect(p.rows.flatMap((r, i) => (r.folded ? [i] : []))).toEqual([1, 2, 3, 4, 5])
    expect([...p.heads.values()][0]).toMatchObject({ label: '5 earlier steps', failed: '', ms: 0 })
    // One earlier step stays a row.
    expect(folded(items.slice(0, 5), { busy: true })).toEqual([])
  })
  it('never fold one step, an edit, tasks, questions, a result, or what waits or runs', () => {
    expect(folded([tool(), text()])).toEqual([])
    const ask = { reqId: 'r', canAlways: false, decided: null }
    const items = [
      tool(),
      tool({ toolKind: 'edit' }),
      tool({ toolKind: 'todo' }),
      tool({ approval: { ...ask, decided: 'allow', questions: [{} as never] } }),
      tool({ result: { ok: true, text: 'done' } }),
      tool({ output: null }),
      tool({ output: null, approval: ask }),
      tool(),
      text()
    ]
    expect(folded(items, { busy: true })).toEqual([0, 7])
    expect(plan(items, { busy: true }).rows[0]).toMatchObject({ lead: true, under: true })
  })
  it('hold thinking; blank thinking draws nothing and leaves no gap', () => {
    const items = [tool(), think(), tool(), think(' '), tool(), text()]
    expect(folded(items)).toEqual([0, 1, 2, 4])
    const rows = plan(items, { fold: false }).rows
    expect(rows.map((r) => r.skip)).toEqual([false, false, false, true, false, false])
    expect(rows.map((r) => r.cont)).toEqual([false, true, true, false, true, false])
    expect(plan(items, { thinking: 'hidden' }).rows[1]!.skip).toBe(true)
    expect(folded(items, { thinking: 'open' })).toEqual([0, 2, 4])
    expect(folded([think(), text()])).toEqual([])
    // Not a step: one step and a thought are not two.
    expect(folded([think(), tool(), text()])).toEqual([])
  })
  it('end at anything else, and stay as they are with Tool calls: Open', () => {
    const items = [tool(), tool(), text(), tool(), tool(), turn()]
    expect([...plan(items).heads.keys()].sort()).toEqual([items[0]!.id, items[3]!.id].sort())
    expect(folded(items, { fold: false })).toEqual([])
  })
  it('opened by hand stay open, also once finished', () => {
    const items = [user(), ...Array.from({ length: 6 }, () => tool())]
    const open = new Set([items[1]!.id])
    expect(folded(items, { busy: true, open })).toEqual([])
    const done = plan([...items, text()], { busy: true, open })
    expect(done.rows.some((r) => r.folded)).toBe(false)
    expect([...done.heads.values()][0]!.open).toBe(true)
  })
  it('do not fold or come back while someone reads further up', () => {
    const items = [user(), tool({ toolKind: 'edit' }), ...Array.from({ length: 6 }, () => tool())]
    const held = plan(items, { busy: true }).folds
    expect(folded(items, { busy: true })).toEqual([1, 2, 3, 4])
    const later = [...items, tool(), tool(), text()]
    expect(folded(later, { busy: true, held })).toEqual([1, 2, 3, 4])
    expect(folded(later, { busy: true })).toEqual([2, 3, 4, 5, 6, 7, 8, 9])
    expect(folded(later, { busy: true, held: new Set() })).toEqual([])
  })
  it('a step left unfinished by an earlier turn is not running', () => {
    const items = [user(), tool({ output: null, at: 10 }), turn(), user(), tool({ output: null })]
    expect(plan(items, { busy: true }).rows.map((r) => r.current)).toEqual([
      false,
      false,
      false,
      true,
      true
    ])
    const noEnd = [user(), tool({ output: null, at: 10 }), user()]
    expect(plan(noEnd, { busy: true, turnStartedAt: 50 }).rows[1]!.current).toBe(false)
  })
  it('say what they did', () => {
    expect(
      runSummary([
        ...Array.from({ length: 6 }, () => tool()),
        tool({ isError: true }),
        tool({ toolKind: 'read' }),
        tool({ toolKind: 'search' })
      ])
    ).toEqual({ label: 'Ran 7 commands, read 1 file, searched once', failed: '1 failed' })
    expect(
      runSummary([
        tool({ toolKind: 'search' }),
        tool({ toolKind: 'search' }),
        tool({ toolKind: 'web' }),
        tool({ toolKind: 'other', output: null })
      ])
    ).toEqual({ label: 'Searched 2 times, fetched 1 page, used 1 tool', failed: '1 stopped' })
  })
  it('add up their steps, from two seconds', () => {
    const items = [tool({ at: 0, endAt: 1200 }), tool({ at: 2000, endAt: 3300 }), tool(), text()]
    expect([...plan(items).heads.values()][0]!.ms).toBe(2500)
    expect([...plan([tool(), tool(), text()]).heads.values()][0]!.ms).toBe(0)
  })
})

describe('step times', () => {
  const start = (t: ChatThread, id: string, now: number): ChatThread =>
    applyChatEvent(
      t,
      { t: 'tool', id, name: 'Bash', kind: 'shell', subtitle: 'ls', preview: null },
      now
    )
  const item = (t: ChatThread): ToolItem => t.items.find((i) => i.kind === 'tool') as ToolItem
  it('start, end, and not the wait for an answer', () => {
    let t = start(EMPTY_THREAD, 'a', 100)
    t = start(t, 'a', 900) // its input again
    expect(item(t).at).toBe(100)
    t = applyChatEvent(
      t,
      {
        t: 'approval',
        reqId: 'r',
        toolId: 'a',
        name: 'Bash',
        subtitle: 'ls',
        preview: null,
        canAlways: false
      },
      1000
    )
    t = markAnswered(t, 'r', 'allow', null, 60_000)
    t = applyChatEvent(t, { t: 'approvalDone', reqId: 'r', decision: 'allow' }, 61_000)
    expect(item(t).at).toBe(60_000)
    t = applyChatEvent(t, { t: 'toolResult', id: 'a', output: 'ok', isError: false }, 64_000)
    expect(item(t).endAt).toBe(64_000)
    expect(item(parseThread(serializeThread(t)))).toMatchObject({ at: 60_000, endAt: 64_000 })
  })
  it('are unset on older views, and bad ones are dropped', () => {
    const raw = (over: object): string =>
      JSON.stringify({ v: 1, items: [{ ...tool(), ...over }], seq: 1, models: [] })
    expect(item(parseThread(raw({})))).not.toHaveProperty('at')
    const bad = item(parseThread(raw({ at: 'x', endAt: null })))
    expect(bad).not.toHaveProperty('at')
    expect(bad).not.toHaveProperty('endAt')
  })
})

describe('Tool calls shown (chatToolCalls)', () => {
  const ask = (): ToolItem =>
    tool({ output: null, approval: { reqId: 'r', canAlways: false, decided: null } })
  const question = (): ToolItem =>
    tool({
      name: 'AskUserQuestion',
      toolKind: 'other',
      output: 'ok',
      approval: {
        reqId: 'q',
        canAlways: false,
        decided: 'allow',
        questions: [{ question: 'Which?', header: 'W', multiSelect: false, options: [] }]
      }
    })
  const planned = (): ToolItem =>
    tool({ name: 'ExitPlanMode', toolKind: 'other', preview: { type: 'code', text: '# P' } })
  const skipped = (items: ChatItem[], over: Partial<PlanOptions> = {}): number[] =>
    plan(items, over).rows.flatMap((r, i) => (r.skip ? [i] : []))

  it('all draws every step, as before', () => {
    const items = [user(), sh('a'), sh('b', { isError: true, output: 'boom' }), text(), turn()]
    expect(skipped(items)).toEqual([])
    expect(skipped(items, { toolCalls: 'all' })).toEqual([])
  })

  it('hide successful leaves out finished good steps, keeps failed, running and asking ones', () => {
    const items = [
      user(),
      sh('ok'),
      sh('bad', { isError: true, output: 'exit code 1' }),
      tool({ approval: { reqId: 'd', canAlways: false, decided: 'deny' }, output: 'no' }),
      question(),
      planned(),
      ask(),
      sh('running', { output: null })
    ]
    expect(skipped(items, { toolCalls: 'hideSuccessful', busy: true })).toEqual([1])
  })

  it('zen keeps only questions, approvals, failures and plans', () => {
    const items = [
      user(),
      sh('ok'),
      sh('bad', { isError: true, output: 'exit code 1' }),
      tool({ approval: { reqId: 'd', canAlways: false, decided: 'deny' }, output: 'no' }),
      question(),
      planned(),
      ask(),
      sh('running', { output: null })
    ]
    expect(skipped(items, { toolCalls: 'zen', busy: true })).toEqual([1, 3, 7])
  })

  it('a left-out step is no step of its run: nothing folds or is counted for it', () => {
    const items = [user(), sh('a'), sh('b'), sh('c', { isError: true, output: 'x' }), text()]
    const p = plan(items, { toolCalls: 'hideSuccessful' })
    expect(p.heads.size).toBe(0)
    expect(p.rows.map((r) => r.folded)).toEqual([false, false, false, false, false])
    // The failed step is the run's only row in view: the timeline starts and ends there.
    expect(p.rows[3]).toMatchObject({ lead: true, end: true, skip: false })
  })

  it('the rule by itself', () => {
    expect(toolHidden(sh('a'), 'done', 'all')).toBe(false)
    expect(toolHidden(sh('a'), 'done', 'hideSuccessful')).toBe(true)
    expect(toolHidden(sh('a'), 'stopped', 'hideSuccessful')).toBe(false)
    expect(toolHidden(sh('a'), 'stopped', 'zen')).toBe(true)
    expect(toolHidden(planned(), 'done', 'zen')).toBe(false)
    expect(toolHidden(question(), 'done', 'zen')).toBe(false)
  })

  it('hide all folds what zen leaves out under the run line, even one step, tools open', () => {
    const items = [
      user(),
      sh('a'),
      sh('b'),
      sh('bad', { isError: true, output: 'exit code 1' }),
      question(),
      text(),
      turn()
    ]
    const p = plan(items, { toolCalls: 'hideAll', fold: false })
    expect(p.rows.flatMap((r, i) => (r.skip ? [i] : []))).toEqual([])
    expect(p.rows.flatMap((r, i) => (r.folded ? [i] : []))).toEqual([1, 2])
    expect(p.heads.get(items[1]!.id)).toMatchObject({ label: 'Ran 2 commands', open: false })
    // One step is a run of its own: it still gets its line.
    const one = [user(), sh('a'), text(), turn()]
    expect(folded(one, { toolCalls: 'hideAll' })).toEqual([1])
    expect(plan(one, { toolCalls: 'hideAll' }).heads.get(one[1]!.id)?.label).toBe('Ran 1 command')
  })

  it('hide all: a running step goes too, an approval stays', () => {
    const items = [user(), sh('run', { output: null }), ask()]
    const p = plan(items, { toolCalls: 'hideAll', busy: true })
    expect(p.rows.flatMap((r, i) => (r.folded ? [i] : []))).toEqual([1])
    expect(p.heads.get(items[1]!.id)?.label).toBe('Ran 1 command')
    expect(toolHidden(sh('a'), 'error', 'hideAll')).toBe(false)
    expect(toolHidden(sh('a'), 'running', 'hideAll')).toBe(true)
  })

  it('a proposed plan never folds into a run line', () => {
    const items = [user(), sh('a'), sh('b'), planned(), sh('c'), text()]
    expect(folded(items)).toEqual([1, 2, 4])
  })
})
