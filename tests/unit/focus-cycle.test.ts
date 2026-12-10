import { describe, expect, it } from 'vitest'
import { FOCUS_ORDER, nextArea, type FocusArea } from '../../src/renderer/lib/focus-cycle'

const all = FOCUS_ORDER

describe('nextArea (F6 / Shift+F6)', () => {
  it('goes sidebar → pane → side chat → Changes → drawer → sidebar', () => {
    expect(nextArea(all, 'sidebar', 1)).toBe('pane')
    expect(nextArea(all, 'pane', 1)).toBe('side')
    expect(nextArea(all, 'side', 1)).toBe('changes')
    expect(nextArea(all, 'changes', 1)).toBe('drawer')
    expect(nextArea(all, 'drawer', 1)).toBe('sidebar')
  })

  it('goes the other way with Shift', () => {
    expect(nextArea(all, 'sidebar', -1)).toBe('drawer')
    expect(nextArea(all, 'drawer', -1)).toBe('changes')
    expect(nextArea(all, 'pane', -1)).toBe('sidebar')
  })

  it('skips the areas not shown', () => {
    const shown: FocusArea[] = ['sidebar', 'pane', 'changes']
    expect(nextArea(shown, 'pane', 1)).toBe('changes')
    expect(nextArea(shown, 'changes', 1)).toBe('sidebar')
    expect(nextArea(shown, 'sidebar', -1)).toBe('changes')
    expect(nextArea(['pane', 'drawer'], 'drawer', 1)).toBe('pane')
  })

  it('keeps its place from an area that just closed', () => {
    // Focus was in the side chat, which is gone now: next is what came after it.
    expect(nextArea(['sidebar', 'pane', 'drawer'], 'side', 1)).toBe('drawer')
    expect(nextArea(['sidebar', 'pane', 'drawer'], 'side', -1)).toBe('pane')
  })

  it('starts at the first area (or the last, going back) from outside them all', () => {
    expect(nextArea(all, null, 1)).toBe('sidebar')
    expect(nextArea(all, null, -1)).toBe('drawer')
    expect(nextArea(['pane', 'changes'], null, 1)).toBe('pane')
    expect(nextArea(['pane', 'changes'], null, -1)).toBe('changes')
  })

  it('stays on a lone area and gives up with none', () => {
    expect(nextArea(['sidebar'], 'sidebar', 1)).toBe('sidebar')
    expect(nextArea([], 'pane', 1)).toBeNull()
    expect(nextArea([], null, -1)).toBeNull()
  })
})
