import { describe, expect, it } from 'vitest'
import { isPlanTool, planFileName, planIsLong, planOf } from '../../src/renderer/lib/chat-plan'
import type { ToolItem } from '../../src/renderer/lib/chat-steps'
import { MARKDOWN_NAME } from '../../src/shared/ipc-contract'

// The plan card (claude's ExitPlanMode): which step it is, its markdown, folding, file name.
const step = (over: Partial<ToolItem> = {}): ToolItem => ({
  kind: 'tool',
  id: 't1',
  name: 'ExitPlanMode',
  toolKind: 'other',
  subtitle: '# Plan',
  preview: { type: 'code', text: '# Plan\n- one\n- two' },
  output: null,
  isError: false,
  approval: null,
  ...over
})

describe('the plan card', () => {
  it("is claude's ExitPlanMode only", () => {
    expect(isPlanTool('ExitPlanMode')).toBe(true)
    expect(isPlanTool('Exit plan mode')).toBe(true)
    expect(isPlanTool('Bash')).toBe(false)
    expect(planOf(step({ name: 'Bash' }))).toBeNull()
  })

  it('reads the markdown the adapters send', () => {
    expect(planOf(step())).toBe('# Plan\n- one\n- two')
  })

  it('reads views saved with the input as JSON, clipped ones too', () => {
    const json = JSON.stringify({ plan: '# Old\n- "quoted" step' }, null, 2)
    expect(planOf(step({ preview: { type: 'code', text: json } }))).toBe('# Old\n- "quoted" step')
    const clipped = `${json.slice(0, 20)}\n… (40 more characters)`
    expect(planOf(step({ preview: { type: 'code', text: clipped } }))).toBe('# Old\n')
    const cutEscape = '{\n  "plan": "# A\\'
    expect(planOf(step({ preview: { type: 'code', text: cutEscape } }))).toBe('# A')
  })

  it('falls back to the subtitle, and is nothing when there is no plan', () => {
    expect(planOf(step({ preview: null }))).toBe('# Plan')
    expect(planOf(step({ preview: null, subtitle: '' }))).toBeNull()
  })

  it('folds a long plan, not one a few lines past the cut', () => {
    const lines = (n: number): string => Array.from({ length: n }, (_, i) => `- ${i}`).join('\n')
    expect(planIsLong(lines(12))).toBe(false)
    expect(planIsLong(lines(16))).toBe(false)
    expect(planIsLong(lines(17))).toBe(true)
    expect(planIsLong('x'.repeat(2000))).toBe(true)
  })

  it('downloads as plan-<chat title>.md', () => {
    expect(planFileName('Fix the login bug')).toBe('plan-fix-the-login-bug.md')
    expect(planFileName('auth_refactor: v2!')).toBe('plan-auth-refactor-v2.md')
    expect(planFileName('   ')).toBe('plan.md')
    expect(planFileName('日本語')).toBe('plan.md')
  })

  it('always names a file the save dialog accepts', () => {
    for (const t of ['Fix the login bug', '-x-', 'a'.repeat(200), '__', 'Ünïcode ok?', ''])
      expect(planFileName(t)).toMatch(MARKDOWN_NAME)
  })
})
