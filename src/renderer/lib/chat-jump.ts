// "Jump to latest" (#177): when the button shows and which words it has. Pure, so it is tested
// without a window; ChatView feeds it what the scroll box already reports.
import type { ChatItem } from './chat-thread'

/** A gap to the end under this many px is the end (scaled displays round each side). */
export const END_SLACK = 2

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
