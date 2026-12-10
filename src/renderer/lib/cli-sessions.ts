// "From claude and codex" on the project page: the sessions the CLIs keep on disk that are no
// chat here yet, how long ago each changed, and an opened one's view built from its entries
// the way live events build a chat's (same reducer), so it reads like a resumed chat.
import { cliSessionSchema, type CliSession, type CliTranscriptEntry } from '@shared/ipc-contract'
import type { Config } from '@shared/types'
import {
  EMPTY_THREAD,
  addNotice,
  addUserMessage,
  applyChatEvent,
  type ChatThread
} from './chat-thread'

/** Session ids that already are a chat, open or in History, in any project. */
export function knownSessionIds(config: Pick<Config, 'workspaces'>): Set<string> {
  const ids = new Set<string>()
  for (const w of config.workspaces)
    for (const p of [...w.panes, ...w.history.map((h) => h.pane)])
      if (p.chatSessionId) ids.add(p.chatSessionId)
  return ids
}

/**
 * The rows to show: well-formed ones that are no chat yet (one opened a moment ago drops out
 * at once, before the list is read again), each session once, newest first.
 */
export function unknownSessions(
  rows: readonly unknown[],
  config: Pick<Config, 'workspaces'>
): CliSession[] {
  const known = knownSessionIds(config)
  const seen = new Set<string>()
  const out: CliSession[] = []
  for (const raw of rows) {
    const r = cliSessionSchema.safeParse(raw)
    if (!r.success || known.has(r.data.sessionId) || seen.has(r.data.sessionId)) continue
    seen.add(r.data.sessionId)
    out.push(r.data)
  }
  return out.sort((a, b) => b.modifiedAt - a.modifiedAt)
}

const UNITS: [number, string][] = [
  [365 * 86400, 'year'],
  [30 * 86400, 'month'],
  [7 * 86400, 'week'],
  [86400, 'day'],
  [3600, 'hour'],
  [60, 'minute']
]

/** "just now", "5 minutes ago", "3 days ago", "a year ago". */
export function agoWords(then: number, now: number): string {
  const s = Math.max(0, Math.floor((now - then) / 1000))
  for (const [size, unit] of UNITS) {
    const n = Math.floor(s / size)
    if (n >= 1) return n === 1 ? `${unit === 'hour' ? 'an' : 'a'} ${unit} ago` : `${n} ${unit}s ago`
  }
  return 'just now'
}

/**
 * The view of a session opened from a CLI's own files: its messages and steps folded like live
 * events, each turn closed, a divider after them. Everything in it counts as restored.
 */
export function threadFromCli(
  entries: readonly CliTranscriptEntry[],
  sessionId: string,
  divider: string,
  now: number
): ChatThread {
  let t: ChatThread = { ...EMPTY_THREAD, sessionId }
  for (const e of entries) {
    const at = e.at ?? now
    if ('user' in e) {
      if (t.busy) t = applyChatEvent(t, { t: 'busy', busy: false }, at)
      t = addUserMessage(t, e.user, 0, at)
    } else t = applyChatEvent(t, e.event, at)
  }
  t = applyChatEvent(t, { t: 'busy', busy: false }, now)
  t = addNotice(t, 'divider', divider)
  return { ...t, restored: t.items.length }
}
