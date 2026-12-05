import { describe, expect, it } from 'vitest'
import {
  JUMP_MAX_MS,
  JUMP_MIN_MS,
  UP_SLACK,
  easeOut,
  hasNewSince,
  jumpAt,
  jumpMark,
  jumpPlan,
  showJump
} from '../../src/renderer/lib/chat-jump'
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

describe('smooth Jump to latest (#186)', () => {
  it('runs 250–400 ms, longer for a longer way, and moves only the last screen of a long one', () => {
    expect(jumpPlan(900, 1000, 500)).toEqual({ from: 900, ms: 262.5 })
    expect(jumpPlan(0, 1000, 800)).toEqual({ from: 0, ms: 375 })
    // Far: most of the way at once.
    expect(jumpPlan(0, 50_000, 600)).toEqual({ from: 49_400, ms: 325 })
    expect(jumpPlan(0, 5000, 600).ms).toBeLessThanOrEqual(JUMP_MAX_MS)
    expect(jumpPlan(1000, 1000, 600).ms).toBe(JUMP_MIN_MS)
  })

  it('eases out and lands exactly on an end that moved meanwhile', () => {
    expect(easeOut(0)).toBe(0)
    expect(easeOut(1)).toBe(1)
    expect(easeOut(0.5)).toBeGreaterThan(0.5)
    expect(easeOut(2)).toBe(1)
    expect(jumpAt(100, 1000, 0)).toBe(100)
    expect(jumpAt(100, 1300, 1)).toBe(1300)
    // Aimed at the end as it is now: a growing end never makes it go back.
    expect(jumpAt(100, 1300, 0.5)).toBeGreaterThan(jumpAt(100, 1000, 0.5))
  })

  it('a few px is rounding under WebKit zoom, not the reader going up', () => {
    expect(UP_SLACK).toBeGreaterThanOrEqual(1.5)
    const box = { scrollHeight: 1600, clientHeight: 1000 }
    // 125% page zoom: positions in 0.8 px steps; the end read 2.4 px short is still the end.
    expect(showJump(false, { ...box, scrollTop: 597.6 })).toBe(false)
  })
})
