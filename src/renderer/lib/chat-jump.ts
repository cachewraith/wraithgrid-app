// "Jump to latest" (#177): when the button shows and which words it has. Pure, so it is tested
// without a window; ChatView feeds it what the scroll box already reports.
import type { ChatItem } from './chat-thread'

/**
 * A gap to the end under this many px is the end. WebKit's page zoom (the app's 67–200%) keeps
 * scroll positions in device pixels, up to 1.5 CSS px apart, and each side rounds (#186).
 */
export const END_SLACK = 3
/** Moving up less than this is rounding, not the reader going up (#186). */
export const UP_SLACK = 2

/** Where the conversation stood when the reader went up. */
export interface JumpMark {
  id: string | null
  approval: string | null
}

/** A capped live view never has fewer items than this (`LIVE_KEEP` in chat-thread). */
const CAPPED_MIN = 800

/** The approval being waited for: always among the last items. */
const waiting = (items: readonly ChatItem[]): string | null => {
  for (let i = items.length - 1; i >= 0 && i >= items.length - 20; i--) {
    const it = items[i]!
    if (it.kind === 'tool' && it.approval && it.approval.decided === null) return it.approval.reqId
  }
  return null
}

export function jumpMark(items: readonly ChatItem[]): JumpMark {
  return { id: items.at(-1)?.id ?? null, approval: waiting(items) }
}

/** What counts as new: something to read. Not a turn's end, a divider or the CLI's own notes. */
const counts = (it: ChatItem): boolean =>
  it.kind === 'user' ||
  it.kind === 'assistant' ||
  it.kind === 'tool' ||
  it.kind === 'handoff' ||
  (it.kind === 'notice' && it.level === 'error') ||
  (it.kind === 'turn' && it.error !== null)

/** Whether an item or an approval arrived since `mark`; more text in an item is not new. */
export function hasNewSince(items: readonly ChatItem[], mark: JumpMark): boolean {
  const asked = waiting(items)
  if (asked !== null && asked !== mark.approval) return true
  let any = false
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i]!
    if (it.id === mark.id) return any
    if (counts(it)) any = true
  }
  // The marked item is gone: cut by the cap (what is left came later), or rewound away.
  return any && (mark.id === null || items.length >= CAPPED_MIN)
}

/** The newest content is really out of view, and the reader left it. */
export function showJump(
  following: boolean,
  box: { scrollHeight: number; clientHeight: number; scrollTop: number }
): boolean {
  if (following || box.clientHeight === 0) return false
  return box.scrollHeight - box.clientHeight - box.scrollTop >= END_SLACK
}

/** Jump to latest's smooth scroll (#186): eased, ~250–400 ms, longer for longer ways. */
export const JUMP_MIN_MS = 250
export const JUMP_MAX_MS = 400

/**
 * Where the smooth scroll starts and how long it runs, from `top` to the end `max` in a box
 * `view` px high. A long way goes most of the way at once: only the last screen moves.
 */
export function jumpPlan(top: number, max: number, view: number): { from: number; ms: number } {
  const from = max - top > view * 1.5 ? Math.max(top, max - view) : top
  const ms = Math.min(JUMP_MAX_MS, JUMP_MIN_MS + Math.max(0, max - from) / 8)
  return { from, ms }
}

/** Ease out (cubic): fast away, gentle landing. */
export const easeOut = (t: number): number => 1 - (1 - Math.min(1, Math.max(0, t))) ** 3

/**
 * The scroll position `t` (0–1) of the way from `from` to an end that may have moved since it
 * started (a stream): aimed at the end as it is now, so it lands on it exactly at t = 1.
 */
export function jumpAt(from: number, end: number, t: number): number {
  return from + (end - from) * easeOut(t)
}
