// Prompt stash (Ctrl+S / ⌘S in the message box): set a prompt aside, write another, and put it
// back later. One list for every chat, newest first, in localStorage `wg.stash`.
import type { KeyStore } from './drafts'

export const STASH_KEY = 'wg.stash'
export const STASH_MAX = 20
/** One stashed prompt at most this long (UTF-16 units, as the box counts). */
export const STASH_TEXT_MAX = 100_000

export interface Stashed {
  id: string
  text: string
  at: number
}

export function readStash(store: KeyStore | null): Stashed[] {
  try {
    const raw = store?.getItem(STASH_KEY)
    const v: unknown = raw ? JSON.parse(raw) : []
    if (!Array.isArray(v)) return []
    return v
      .filter(
        (s): s is Stashed =>
          !!s &&
          typeof s.id === 'string' &&
          typeof s.text === 'string' &&
          typeof s.at === 'number' &&
          s.text.trim() !== ''
      )
      .slice(0, STASH_MAX)
  } catch {
    return []
  }
}

function write(store: KeyStore | null, list: Stashed[]): void {
  try {
    if (list.length) store?.setItem(STASH_KEY, JSON.stringify(list))
    else store?.removeItem(STASH_KEY)
  } catch {
    // A full store keeps the old list.
  }
}

/** Puts `text` first (the same text already there moves up); the oldest past the limit go. */
export function pushStash(
  store: KeyStore | null,
  text: string,
  now: number = Date.now()
): Stashed[] {
  const body = text.slice(0, STASH_TEXT_MAX)
  if (!body.trim()) return readStash(store)
  const item = {
    id: `${now.toString(36)}${Math.random().toString(36).slice(2, 6)}`,
    text: body,
    at: now
  }
  const list = [item, ...readStash(store).filter((s) => s.text !== body)].slice(0, STASH_MAX)
  write(store, list)
  return list
}

export function dropStash(store: KeyStore | null, id: string): Stashed[] {
  const list = readStash(store).filter((s) => s.id !== id)
  write(store, list)
  return list
}

/** Takes one out to put back in the box: its text, or null when it is gone. */
export function takeStash(
  store: KeyStore | null,
  id: string
): { text: string; list: Stashed[] } | null {
  const found = readStash(store).find((s) => s.id === id)
  return found ? { text: found.text, list: dropStash(store, id) } : null
}

/** One line for the list: the first non-blank line, cut. */
export function stashLabel(text: string, max = 80): string {
  const line = text.split('\n').find((l) => l.trim()) ?? ''
  const t = line.trim()
  return t.length > max ? `${t.slice(0, max - 1)}…` : t
}
