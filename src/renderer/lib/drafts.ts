// A chat's unsent message box (text and quote cards), kept per pane id so it survives switching
// chats, closing the window and restarts. Renderer-only: localStorage, `wg.draft.<paneId>`;
// written ~300 ms after the last change, removed on send and when the chat is gone for good (a
// closed chat in History keeps it). Never swept by "not in this config": test profiles share
// the webview's storage with the real one.
import { QUOTES_MAX, type Quote } from './quotes'

export const DRAFT_PREFIX = 'wg.draft.'
export const DRAFT_DELAY_MS = 300

/** The part of `Storage` drafts use; tests pass a Map-backed one. */
export interface KeyStore {
  getItem(key: string): string | null
  setItem(key: string, value: string): void
  removeItem(key: string): void
}

export interface Draft {
  text: string
  quotes: Quote[]
}

/** The window's localStorage, or null where there is none (or it refuses). */
export function localStore(): KeyStore | null {
  try {
    // Through `window`: Node (unit tests) has a global localStorage that only warns.
    return typeof window === 'undefined' ? null : window.localStorage
  } catch {
    return null
  }
}

const isEmpty = (d: Draft): boolean => !d.text.trim() && d.quotes.length === 0

function isQuote(q: unknown): q is Quote {
  return (
    !!q &&
    typeof q === 'object' &&
    typeof (q as Quote).text === 'string' &&
    typeof (q as Quote).trimmed === 'boolean'
  )
}

/** The saved draft, or null when there is none or it can't be read. */
export function loadDraft(store: KeyStore | null, paneId: string): Draft | null {
  try {
    const raw = store?.getItem(DRAFT_PREFIX + paneId)
    if (!raw) return null
    const v = JSON.parse(raw) as Partial<Draft>
    const text = typeof v.text === 'string' ? v.text : ''
    const quotes = Array.isArray(v.quotes) ? v.quotes.filter(isQuote).slice(0, QUOTES_MAX) : []
    const d = { text, quotes }
    return isEmpty(d) ? null : d
  } catch {
    return null
  }
}

/** Saves it; an empty draft removes the entry. A full storage keeps the old one. */
export function saveDraft(store: KeyStore | null, paneId: string, d: Draft): void {
  if (!store) return
  try {
    if (isEmpty(d)) store.removeItem(DRAFT_PREFIX + paneId)
    else store.setItem(DRAFT_PREFIX + paneId, JSON.stringify({ text: d.text, quotes: d.quotes }))
  } catch {
    // Quota or a locked store: the draft stays in the box only.
  }
}

export function clearDraft(store: KeyStore | null, paneId: string): void {
  try {
    store?.removeItem(DRAFT_PREFIX + paneId)
  } catch {
    // Nothing to do.
  }
}

interface Timers {
  set: (fn: () => void, ms: number) => unknown
  clear: (id: unknown) => void
}

const realTimers: Timers = {
  set: (fn, ms) => setTimeout(fn, ms),
  clear: (id) => clearTimeout(id as ReturnType<typeof setTimeout>)
}

/**
 * Debounced saving for one pane's box: `update` on every change, `flush` when the box goes
 * (unmount), `clear` on send (nothing pending is written after it).
 */
export function draftSaver(
  store: KeyStore | null,
  paneId: string,
  delay = DRAFT_DELAY_MS,
  timers: Timers = realTimers
): { update: (d: Draft) => void; flush: () => void; clear: () => void } {
  let pending: Draft | null = null
  let timer: unknown = null
  const stop = (): void => {
    if (timer !== null) timers.clear(timer)
    timer = null
  }
  const flush = (): void => {
    stop()
    if (pending) saveDraft(store, paneId, pending)
    pending = null
  }
  return {
    update: (d) => {
      pending = d
      stop()
      timer = timers.set(flush, delay)
    },
    flush,
    clear: () => {
      stop()
      pending = null
      clearDraft(store, paneId)
    }
  }
}
