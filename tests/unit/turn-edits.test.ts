import { describe, expect, it } from 'vitest'
import type { ChatItem } from '../../src/renderer/lib/chat-thread'
import type { ToolItem } from '../../src/renderer/lib/chat-steps'
import { lastTurnEdits, summarizeTurnEdits, turnEdits } from '../../src/renderer/lib/turn-edits'

// A turn's "N files changed +A −D" row: which steps count and how lines are estimated.
const CWD = '/home/me/proj'
let n = 0
const tool = (over: Partial<ToolItem> = {}): ToolItem => ({
  kind: 'tool',
  id: `t${++n}`,
  name: 'Edit',
  toolKind: 'edit',
  subtitle: `${CWD}/a.ts`,
  preview: { type: 'diff', path: `${CWD}/a.ts`, before: 'one\ntwo', after: 'one\n2\nthree' },
  output: 'ok',
  isError: false,
  approval: null,
  ...over
})
const write = (path: string, content: string): ToolItem =>
  tool({
    name: 'Write',
    subtitle: path,
    preview: { type: 'diff', path, before: '', after: content }
  })
const turn = (): ChatItem => ({
  kind: 'turn',
  id: `e${++n}`,
  costUsd: null,
  durationMs: 1,
  error: null
})
const user = (): ChatItem => ({ kind: 'user', id: `u${++n}`, text: 'go', images: 0 })

describe('summarizeTurnEdits', () => {
  it('is null when nothing was edited', () => {
    expect(summarizeTurnEdits([user(), tool({ toolKind: 'shell', name: 'Bash' })], CWD)).toBeNull()
    expect(summarizeTurnEdits([], CWD)).toBeNull()
  })

  it("counts an edit's changed lines and all of a written file as added", () => {
    const s = summarizeTurnEdits([tool(), write(`${CWD}/src/new.ts`, 'a\nb\nc\n')], CWD)
    expect(s).toEqual({
      files: [
        { path: 'a.ts', add: 2, del: 1, counted: true },
        { path: 'src/new.ts', add: 3, del: 0, counted: true }
      ],
      add: 5,
      del: 1
    })
  })

  it("leaves out claude's plan file in the account's own folder (real 2.1.326 turn)", () => {
    const acct = '/home/me/.wraithgrid/accounts/work'
    const plan = write(`${acct}/plans/make-a-short-plan-iridescent-abelson.md`, '# Plan\n\n1. a\n')
    expect(summarizeTurnEdits([plan], CWD, acct)).toBeNull()
    expect(summarizeTurnEdits([plan, tool()], CWD, `${acct}/`)?.files.map((f) => f.path)).toEqual([
      'a.ts'
    ])
    // Not a prefix match on names: a sibling folder still counts.
    expect(summarizeTurnEdits([write(`${acct}-2/x.md`, 'x')], CWD, acct)?.files).toHaveLength(1)
  })

  it('one row per file, however many edits it had', () => {
    const s = summarizeTurnEdits([tool(), tool()], CWD)
    expect(s?.files).toEqual([{ path: 'a.ts', add: 4, del: 2, counted: true }])
  })

  it('leaves out steps that failed, were denied or never came back', () => {
    const s = summarizeTurnEdits(
      [
        tool({ isError: true, output: 'no' }),
        tool({ approval: { reqId: 'r', canAlways: false, decided: 'deny' } }),
        tool({ output: null })
      ],
      CWD
    )
    expect(s).toBeNull()
  })

  it('a clipped preview counts its lines as they are', () => {
    const s = summarizeTurnEdits(
      [write('/elsewhere/big.txt', 'a\nb\n… (5000 more characters)')],
      CWD
    )
    expect(s?.files).toEqual([{ path: '/elsewhere/big.txt', add: 2, del: 0, counted: true }])
  })

  it('a notebook edit is a file without line counts', () => {
    const s = summarizeTurnEdits(
      [tool({ name: 'NotebookEdit', subtitle: `${CWD}/n.ipynb`, preview: null })],
      CWD
    )
    expect(s).toEqual({
      files: [{ path: 'n.ipynb', add: 0, del: 0, counted: false }],
      add: 0,
      del: 0
    })
  })

  it('codex: a patch for one file, and several files in one step', () => {
    const one = tool({
      subtitle: 'a.ts',
      preview: { type: 'code', text: '@@ -1 +1 @@\n-a\n+b\n+c' }
    })
    expect(summarizeTurnEdits([one], CWD)?.files).toEqual([
      { path: 'a.ts', add: 2, del: 1, counted: true }
    ])
    const two = tool({ subtitle: 'a.ts, b.ts', preview: { type: 'code', text: '-a\n+b' } })
    expect(summarizeTurnEdits([two], CWD)).toEqual({
      files: [
        { path: 'a.ts', add: 0, del: 0, counted: false },
        { path: 'b.ts', add: 0, del: 0, counted: false }
      ],
      add: 1,
      del: 1
    })
  })
})

describe('turnEdits', () => {
  it("each turn its own steps, by the turn's id; quiet turns left out", () => {
    const t1 = turn()
    const t2 = turn()
    const t3 = turn()
    const items = [user(), tool(), t1, user(), t2, user(), write(`${CWD}/b.ts`, 'x'), t3]
    const m = turnEdits(items, CWD)
    expect([...m.keys()]).toEqual([t1.id, t3.id])
    expect(m.get(t3.id)?.files.map((f) => f.path)).toEqual(['b.ts'])
  })

  it('gives the same object back while the steps are the same', () => {
    const items = [user(), tool(), turn()]
    const a = turnEdits(items, CWD)
    const b = turnEdits([...items, user()], CWD)
    expect(b.get(items[2]!.id)).toBe(a.get(items[2]!.id))
    expect(turnEdits(items, '/other').get(items[2]!.id)).not.toBe(a.get(items[2]!.id))
  })
})

describe('lastTurnEdits (Open Changes after a turn)', () => {
  it('reads only the turn that just ended, its end marker in or not', () => {
    const before = [user(), tool(), turn()]
    expect(
      lastTurnEdits([...before, user(), tool({ toolKind: 'shell', name: 'Bash' })], CWD)
    ).toBeNull()
    expect(
      lastTurnEdits([...before, user(), tool({ toolKind: 'shell', name: 'Bash' }), turn()], CWD)
    ).toBeNull()
    expect(
      lastTurnEdits([...before, user(), tool(), turn()], CWD)?.files.map((f) => f.path)
    ).toEqual(['a.ts'])
    expect(lastTurnEdits([user(), write(`${CWD}/b.ts`, 'x')], CWD)?.files[0]?.path).toBe('b.ts')
    expect(lastTurnEdits([], CWD)).toBeNull()
  })
})
