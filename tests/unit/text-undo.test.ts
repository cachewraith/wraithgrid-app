// Undo / redo in the message box (#187): src/shared/text-undo.ts.
import { describe, expect, it } from 'vitest'
import {
  EMPTY_HISTORY,
  breakStep,
  GROUP_MS,
  UNDO_LIMIT,
  editKind,
  endsWord,
  isRedoKey,
  isUndoKey,
  record,
  redo,
  undo,
  type TextHistory,
  type TextSnap
} from '@shared/text-undo'

const at = (text: string, start = text.length, end = start): TextSnap => ({ text, start, end })

/** Types `chars` one at a time, `ms` apart, as the box's input events would record them. */
function type(h: TextHistory, from: string, chars: string, t0: number, ms = 50): TextHistory {
  let text = from
  let now = t0
  for (const c of chars) {
    h = record(h, at(text), text + c, 'insert', now, endsWord('insertText', c))
    text += c
    now += ms
  }
  return h
}

describe('text undo (#187)', () => {
  it('undoes typing a word at a time and redoes it', () => {
    const h = type(EMPTY_HISTORY, '', 'fix the bug', 0)
    let r = undo(h, at('fix the bug'))!
    expect(r.snap).toEqual(at('fix the'))
    r = undo(r.history, r.snap)!
    expect(r.snap).toEqual(at('fix'))
    r = undo(r.history, r.snap)!
    expect(r.snap).toEqual(at(''))
    expect(undo(r.history, r.snap)).toBeNull()
    let f = redo(r.history, r.snap)!
    expect(f.snap).toEqual(at('fix'))
    f = redo(f.history, f.snap)!
    f = redo(f.history, f.snap)!
    expect(f.snap).toEqual(at('fix the bug'))
    expect(redo(f.history, f.snap)).toBeNull()
  })

  it('a pause, or switching between typing and deleting, starts a new step', () => {
    let h = type(EMPTY_HISTORY, '', 'abc', 0)
    h = type(h, 'abc', 'def', 100 + GROUP_MS)
    expect(undo(h, at('abcdef'))!.snap).toEqual(at('abc'))
    h = record(h, at('abcdef'), 'abcde', 'delete', 5000)
    h = record(h, at('abcde'), 'abcd', 'delete', 5050)
    expect(undo(h, at('abcd'))!.snap).toEqual(at('abcdef'))
  })

  it('a paste, a pick, voice and send are one step each, even mid-typing', () => {
    let h = type(EMPTY_HISTORY, '', 'hi', 0)
    h = record(h, at('hi'), 'hi pasted', editKind('insertFromPaste'), 120)
    h = record(h, at('hi pasted'), '', 'step', 130)
    let r = undo(h, at(''))!
    expect(r.snap.text).toBe('hi pasted')
    r = undo(r.history, r.snap)!
    expect(r.snap.text).toBe('hi')
  })

  it('words written in as they are heard are one step, however long; a new dictation is another', () => {
    let h = type(EMPTY_HISTORY, '', 'note:', 0)
    h = record(h, at('note:'), 'note: fix', 'live', 5000)
    h = record(h, at('note: fix'), 'note: fix the', 'live', 9000)
    h = record(breakStep(h), at('note: fix the'), 'note: fix the bug', 'live', 9500)
    let r = undo(h, at('note: fix the bug'))!
    expect(r.snap.text).toBe('note: fix the')
    r = undo(r.history, r.snap)!
    expect(r.snap.text).toBe('note:')
  })

  it('select all + delete comes back whole, selected as it was', () => {
    let h = type(EMPTY_HISTORY, '', 'a long draft', 0)
    h = record(h, at('a long draft', 0, 12), '', editKind('deleteContentBackward'), 5000)
    expect(undo(h, at(''))!.snap).toEqual({ text: 'a long draft', start: 0, end: 12 })
  })

  it('new typing after an undo clears redo; nothing recorded for no change', () => {
    let h = type(EMPTY_HISTORY, '', 'one two', 0)
    const r = undo(h, at('one two'))!
    h = record(r.history, r.snap, 'one!', 'insert', 9000)
    expect(redo(h, at('one!'))).toBeNull()
    expect(record(h, at('same'), 'same', 'step', 9100)).toBe(h)
  })

  it(`keeps the last ${UNDO_LIMIT} steps`, () => {
    let h = EMPTY_HISTORY
    for (let i = 0; i < UNDO_LIMIT + 20; i++) h = record(h, at(`v${i}`), `v${i + 1}`, 'step', i)
    expect(h.past).toHaveLength(UNDO_LIMIT)
    expect(h.past[0]!.text).toBe('v20')
  })

  it('reads input events: pastes and cuts are steps, deletes and typing group', () => {
    expect(editKind('insertFromPaste')).toBe('step')
    expect(editKind('deleteByCut')).toBe('step')
    expect(editKind('insertFromDrop')).toBe('step')
    expect(editKind('deleteContentBackward')).toBe('delete')
    expect(editKind('deleteWordBackward')).toBe('delete')
    expect(editKind('insertText')).toBe('insert')
    expect(editKind(undefined)).toBe('step')
    expect(endsWord('insertText', ' ')).toBe(true)
    expect(endsWord('insertLineBreak', null)).toBe(true)
    expect(endsWord('insertText', 'a')).toBe(false)
  })

  it('keys: Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y, ⌘Z / ⌘⇧Z on macOS, by layout', () => {
    const k = (key: string, mods: Partial<Record<'ctrl' | 'meta' | 'shift' | 'alt', boolean>>) => ({
      key,
      code: `Key${key.toUpperCase()}`,
      ctrlKey: !!mods.ctrl,
      metaKey: !!mods.meta,
      shiftKey: !!mods.shift,
      altKey: !!mods.alt
    })
    expect(isUndoKey(k('z', { ctrl: true }), false)).toBe(true)
    expect(isUndoKey(k('z', { ctrl: true, shift: true }), false)).toBe(false)
    expect(isRedoKey(k('Z', { ctrl: true, shift: true }), false)).toBe(true)
    expect(isRedoKey(k('y', { ctrl: true }), false)).toBe(true)
    expect(isUndoKey(k('z', { meta: true }), true)).toBe(true)
    expect(isUndoKey(k('z', { ctrl: true }), true)).toBe(false)
    expect(isRedoKey(k('Z', { meta: true, shift: true }), true)).toBe(true)
    expect(isRedoKey(k('y', { meta: true }), true)).toBe(false)
    expect(isUndoKey(k('z', { ctrl: true, alt: true }), false)).toBe(false)
    // AZERTY: the Z letter sits on KeyW; a Cyrillic layout types я on KeyZ.
    expect(isUndoKey({ ...k('z', { ctrl: true }), code: 'KeyW' }, false)).toBe(true)
    expect(isUndoKey({ ...k('z', { ctrl: true }), key: 'я' }, false)).toBe(true)
  })
})
