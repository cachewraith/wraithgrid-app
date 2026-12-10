import { describe, expect, it } from 'vitest'
import { FIND_MAX, findCount, findInTexts, stepFind } from '../../src/renderer/lib/chat-find'

// Find in chat (Ctrl+F): matches in text nodes, stepping, the count.
describe('find in chat', () => {
  it('finds every match in order, ignoring case', () => {
    expect(findInTexts(['Fix the bug', 'no', 'BUG bug'], 'bug')).toEqual([
      { node: 0, start: 8, end: 11 },
      { node: 2, start: 0, end: 3 },
      { node: 2, start: 4, end: 7 }
    ])
  })

  it('finds nothing for an empty or blank query', () => {
    expect(findInTexts(['a b'], '')).toEqual([])
    expect(findInTexts(['a b'], '  ')).toEqual([])
  })

  it('does not overlap matches', () => {
    expect(findInTexts(['aaaa'], 'aa').map((h) => h.start)).toEqual([0, 2])
  })

  it('keeps offsets right where lower case changes a length', () => {
    expect(findInTexts(['İstanbul x'], 'x')).toEqual([{ node: 0, start: 9, end: 10 }])
  })

  it('stops at the cap', () => {
    expect(findInTexts(['a'.repeat(50)], 'a', 10)).toHaveLength(10)
    expect(findCount(0, FIND_MAX)).toBe(`1 of ${FIND_MAX}+`)
  })

  it('steps around, both ways', () => {
    expect(stepFind(0, 3, 1)).toBe(1)
    expect(stepFind(2, 3, 1)).toBe(0)
    expect(stepFind(0, 3, -1)).toBe(2)
    expect(stepFind(-1, 3, -1)).toBe(2)
    expect(stepFind(0, 0, 1)).toBe(-1)
  })

  it('says where it is', () => {
    expect(findCount(2, 12)).toBe('3 of 12')
    expect(findCount(-1, 0)).toBe('No results')
  })
})
