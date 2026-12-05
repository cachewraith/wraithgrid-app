// Undo / redo for a message box whose text the app sets itself (#187). A controlled textarea
// loses the browser's own undo the moment code writes its value (menu picks, voice, history,
// clearing on send), so the box keeps its own: typing grouped a word or a burst at a time, every
// change made by the app one step, the selection back where it was. Pure and DOM-free; the same
// code is in wraithgrid-app (src/shared) and wraithgrid-web (src/lib), each in its own format.

export interface TextSnap {
  text: string
  start: number
  end: number
}

/**
 * Typing in, deleting, a change that is a step by itself (paste, a pick, voice, send), or `live`:
 * text written in as it comes (words heard while talking), one step however long it runs.
 */
export type EditKind = 'insert' | 'delete' | 'step' | 'live'

export interface TextHistory {
  past: readonly TextSnap[]
  future: readonly TextSnap[]
  /** The last change recorded: typing of the same kind soon after joins its step. */
  last: { kind: EditKind; at: number } | null
}

/** Steps kept; the oldest go first. */
export const UNDO_LIMIT = 100
/** A pause this long ends a burst of typing. */
export const GROUP_MS = 1000

export const EMPTY_HISTORY: TextHistory = { past: [], future: [], last: null }

/**
 * Notes a change about to happen: `before` is the box as it is, `next` the text it gets. Typing
 * of one kind joins the step before it unless it paused, crossed a word's end (`boundary`) or
 * switched between typing and deleting; anything else is a step of its own. Clears redo.
 */
export function record(
  h: TextHistory,
  before: TextSnap,
  next: string,
  kind: EditKind,
  now: number,
  boundary = false
): TextHistory {
  if (next === before.text) return h
  const joins =
    h.past.length > 0 &&
    h.last?.kind === kind &&
    (kind === 'live' || (kind !== 'step' && !boundary && now - h.last.at < GROUP_MS))
  const past = joins ? h.past : [...h.past, before].slice(-UNDO_LIMIT)
  return { past, future: [], last: { kind, at: now } }
}

/** The next change starts a step of its own (a new dictation). */
export function breakStep(h: TextHistory): TextHistory {
  return h.last ? { ...h, last: null } : h
}

/** One step back from `current`: the box to show, or null with nothing to undo. */
export function undo(
  h: TextHistory,
  current: TextSnap
): { history: TextHistory; snap: TextSnap } | null {
  const snap = h.past.at(-1)
  if (!snap) return null
  return {
    history: { past: h.past.slice(0, -1), future: [...h.future, current], last: null },
    snap
  }
}

/** One step forward again after an undo, or null with nothing to redo. */
export function redo(
  h: TextHistory,
  current: TextSnap
): { history: TextHistory; snap: TextSnap } | null {
  const snap = h.future.at(-1)
  if (!snap) return null
  return {
    history: {
      past: [...h.past, current].slice(-UNDO_LIMIT),
      future: h.future.slice(0, -1),
      last: null
    },
    snap
  }
}

/** What a native input event did (`InputEvent.inputType`), as an undo step. */
export function editKind(inputType: string | undefined): EditKind {
  if (!inputType) return 'step'
  if (
    /^(insertFromPaste|insertFromDrop|insertReplacementText|insertFromYank|deleteByCut|deleteByDrag)/.test(
      inputType
    )
  )
    return 'step'
  return inputType.startsWith('delete') ? 'delete' : 'insert'
}

/** Typing that ends a word starts the next step: a space, a tab, a new line. */
export function endsWord(inputType: string | undefined, data: string | null | undefined): boolean {
  if (inputType === 'insertLineBreak' || inputType === 'insertParagraph') return true
  return inputType === 'insertText' && !!data && /\s/.test(data)
}

interface KeyLike {
  key: string
  code: string
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
  altKey: boolean
}

/** The letter a key types, by layout; the key's place when the layout's letter isn't Latin. */
function letter(e: KeyLike): string {
  if (/^[a-z]$/i.test(e.key)) return e.key.toLowerCase()
  return /^Key([A-Z])$/.exec(e.code)?.[1]?.toLowerCase() ?? ''
}

/** Ctrl+Z, or ⌘Z on macOS. */
export function isUndoKey(e: KeyLike, mac: boolean): boolean {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey
  return mod && !e.shiftKey && !e.altKey && letter(e) === 'z'
}

/** Ctrl+Shift+Z or Ctrl+Y; ⌘⇧Z on macOS. */
export function isRedoKey(e: KeyLike, mac: boolean): boolean {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey
  if (!mod || e.altKey) return false
  const l = letter(e)
  return (e.shiftKey && l === 'z') || (!mac && !e.shiftKey && l === 'y')
}
