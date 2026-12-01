import { describe, expect, it } from 'vitest'
import { dropIndex, edgeScroll, makeRoom, moveItem } from '../../src/renderer/lib/reorder'

describe('reorder (#179)', () => {
  const list = ['a', 'b', 'c', 'd']
  it('moves first, last, same place, unknown, out of range', () => {
    expect(moveItem(list, 2, 0)).toEqual(['c', 'a', 'b', 'd'])
    expect(moveItem(list, 0, 3)).toEqual(['b', 'c', 'd', 'a'])
    expect(moveItem(list, 1, 1)).toBe(list)
    expect(moveItem(list, -1, 2)).toBe(list)
    expect(moveItem(list, 1, 99)).toEqual(['a', 'c', 'd', 'b'])
    expect(moveItem(list, 1, -5)).toEqual(['b', 'a', 'c', 'd'])
    expect(moveItem(list, 1, Number.NaN)).toBe(list)
    expect(list).toEqual(['a', 'b', 'c', 'd'])
  })

  // Rows of 30 with 1 between; the third is open and tall.
  const rows = [
    { top: 0, height: 30 },
    { top: 31, height: 30 },
    { top: 62, height: 130 },
    { top: 193, height: 30 }
  ]
  it('lands past a row once over its middle', () => {
    expect(dropIndex(rows, 0, 0)).toBe(0)
    expect(dropIndex(rows, 0, 15)).toBe(0)
    expect(dropIndex(rows, 0, 17)).toBe(1)
    expect(dropIndex(rows, 0, 98)).toBe(2)
    expect(dropIndex(rows, 0, 193)).toBe(3)
    expect(dropIndex(rows, 3, 130)).toBe(3)
    expect(dropIndex(rows, 3, 120)).toBe(2)
    expect(dropIndex(rows, 3, 0)).toBe(0)
  })

  it('opens a gap as tall as the row and its spacing', () => {
    expect(makeRoom(rows, 0, 2)).toEqual([0, -31, -31, 0])
    expect(makeRoom(rows, 3, 1)).toEqual([0, 31, 31, 0])
    expect(makeRoom(rows, 1, 1)).toEqual([0, 0, 0, 0])
  })

  it('scrolls near the edges, faster closer to them', () => {
    expect(edgeScroll(200, 400)).toBe(0)
    expect(edgeScroll(30, 400)).toBeLessThan(0)
    expect(Math.abs(edgeScroll(5, 400))).toBeGreaterThan(Math.abs(edgeScroll(30, 400)))
    expect(edgeScroll(395, 400)).toBeGreaterThan(0)
    expect(edgeScroll(9000, 400)).toBe(14)
  })
})
