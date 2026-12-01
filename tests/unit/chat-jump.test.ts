import { describe, expect, it } from 'vitest'
import { hasNewSince, jumpMark, showJump } from '../../src/renderer/lib/chat-jump'
import type { ChatItem } from '../../src/renderer/lib/chat-thread'

const user = (id: string): ChatItem => ({ kind: 'user', id, text: id, images: 0 })
const agent = (id: string, text = id): ChatItem => ({ kind: 'assistant', id, text })
const turn = (id: string): ChatItem => ({
  kind: 'turn',
  id,
  costUsd: null,
  durationMs: 5,
  error: null
})
const tool = (id: string, reqId: string | null): ChatItem => ({
  kind: 'tool',
  id,
  name: 'Bash',
  toolKind: 'shell' as never,
  subtitle: '',
  preview: null,
  output: null,
  isError: false,
  approval: reqId ? { reqId, canAlways: false, decided: null } : null
})

describe('jump to latest (#177)', () => {
  it('shows only with the newest content out of view and following off', () => {
    const box = { scrollHeight: 1000, clientHeight: 400, scrollTop: 300 }
    expect(showJump(false, box)).toBe(true)
    expect(showJump(true, box)).toBe(false)
    expect(showJump(false, { ...box, scrollTop: 600 })).toBe(false)
    // Rounded sizes at 125% and 150%.
    expect(showJump(false, { ...box, scrollTop: 598.4 })).toBe(false)
    expect(showJump(false, { ...box, scrollTop: 597 })).toBe(true)
    expect(showJump(false, { scrollHeight: 300, clientHeight: 400, scrollTop: 0 })).toBe(false)
    expect(showJump(false, { scrollHeight: 0, clientHeight: 0, scrollTop: 0 })).toBe(false)
  })

  it('a new item is new; more text in the one already there is not', () => {
    const items = [user('u1'), agent('a1', 'half')]
    const mark = jumpMark(items)
    expect(hasNewSince(items, mark)).toBe(false)
    expect(hasNewSince([user('u1'), agent('a1', 'half and more')], mark)).toBe(false)
    expect(hasNewSince([...items, tool('t1', null)], mark)).toBe(true)
    expect(hasNewSince([...items, agent('a2')], mark)).toBe(true)
  })

  it('the end of a turn is not new', () => {
    const items = [user('u1'), agent('a1')]
    expect(hasNewSince([...items, turn('x')], jumpMark(items))).toBe(false)
  })

  it('an approval on a tool already there is new', () => {
    const mark = jumpMark([user('u1'), tool('t1', null)])
    expect(hasNewSince([user('u1'), tool('t1', 'r1')], mark)).toBe(true)
    const asked = [user('u1'), tool('t1', 'r1')]
    expect(hasNewSince(asked, jumpMark(asked))).toBe(false)
  })

  it('a rewound view is not new, a capped one is', () => {
    const mark = jumpMark([user('u1'), agent('a1')])
    expect(hasNewSince([user('u0')], mark)).toBe(false)
    const capped = Array.from({ length: 800 }, (_, i) => agent(`n${i}`))
    expect(hasNewSince(capped, mark)).toBe(true)
  })
})
