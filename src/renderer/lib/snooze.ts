// Settle and snooze (sidebar): a settled chat is done for now and sits in its project's
// "Settled" group; a snoozed one is hidden in "Snoozed" until its wake time. Both come back on
// new activity, and a chat that needs you (approval, sign-in) is never hidden. Wake times are
// local wall-clock maths, like src/shared/schedule.ts: `new Date(y, m, d, h)` keeps 09:00 at
// 09:00 across a clock change. Pure, so the store and the tests share it.
import { PREFS } from '@shared/prefs'
import type { Pane, PaneStatus } from '@shared/types'

export interface SnoozeChoice {
  /** The preset as written in Settings, tidied (`1h`, `tomorrow 09:00`). */
  id: string
  label: string
  /** The wake time, ms. */
  at: number
}

/** Settings → Chats → Snooze presets, as the menu has always been. */
export const DEFAULT_SNOOZE_PRESETS = PREFS.snoozePresets.def
export const SNOOZE_PRESETS_MAX = 8

const DAYS = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'] as const
const DAY_NAMES = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']

/** One preset: after a while, or at a time today, tomorrow or on the next such weekday. */
export type SnoozePreset =
  | { kind: 'after'; ms: number; n: number; unit: 'm' | 'h' }
  | { kind: 'today' | 'tomorrow'; h: number; m: number }
  | { kind: 'day'; day: number; h: number; m: number }

const TIME = '([01]?\\d|2[0-3]):([0-5]\\d)'
const AFTER = /^(\d{1,4})\s*([mh])$/
const TODAY = new RegExp(`^${TIME}$`)
const TOMORROW = new RegExp(`^tomorrow\\s+${TIME}$`)
const DAY = new RegExp(`^(${DAYS.join('|')})\\s+${TIME}$`)

/** One entry, or null when it isn't one of the forms (up to a week ahead). */
export function parseSnoozePreset(raw: string): SnoozePreset | null {
  const s = raw.trim().toLowerCase()
  let m = AFTER.exec(s)
  if (m) {
    const n = Number(m[1])
    const unit = m[2] as 'm' | 'h'
    const ms = n * (unit === 'm' ? 60_000 : 3_600_000)
    return n >= 1 && ms <= 7 * 86_400_000 ? { kind: 'after', ms, n, unit } : null
  }
  if ((m = TODAY.exec(s))) return { kind: 'today', h: Number(m[1]), m: Number(m[2]) }
  if ((m = TOMORROW.exec(s))) return { kind: 'tomorrow', h: Number(m[1]), m: Number(m[2]) }
  if ((m = DAY.exec(s)))
    return {
      kind: 'day',
      day: DAYS.indexOf(m[1] as (typeof DAYS)[number]),
      h: Number(m[2]),
      m: Number(m[3])
    }
  return null
}

/** The comma-separated entries: the valid ones (at most 8) and the ones left out. */
export function parseSnoozePresets(text: string): {
  presets: { id: string; preset: SnoozePreset }[]
  ignored: string[]
} {
  const presets: { id: string; preset: SnoozePreset }[] = []
  const ignored: string[] = []
  for (const raw of text.split(',')) {
    const id = raw.trim().toLowerCase().replace(/\s+/g, ' ')
    if (!id) continue
    const preset = parseSnoozePreset(id)
    if (preset && presets.length < SNOOZE_PRESETS_MAX) presets.push({ id, preset })
    else ignored.push(raw.trim())
  }
  return { presets, ignored }
}

/** Local `h`:`m` on the day `days` after `now`'s. */
function localAt(now: number, days: number, h: number, m = 0): number {
  const d = new Date(now)
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, h, m, 0, 0).getTime()
}

const plural = (n: number, one: string): string => `${n} ${one}${n === 1 ? '' : 's'}`

/** What the menu calls a preset; the wake time itself is shown beside it. */
export function snoozeLabel(p: SnoozePreset): string {
  switch (p.kind) {
    case 'after':
      return plural(p.n, p.unit === 'm' ? 'minute' : 'hour')
    case 'today':
      return p.h >= 17 ? 'This evening' : p.h >= 12 ? 'This afternoon' : 'This morning'
    case 'tomorrow':
      return 'Tomorrow'
    case 'day':
      // Monday starts the next week.
      return p.day === 1 ? 'Next week' : DAY_NAMES[p.day]!
  }
}

/** When a preset wakes from `now`; null for a time today that has passed. */
export function snoozeAt(p: SnoozePreset, now: number): number | null {
  switch (p.kind) {
    case 'after':
      return now + p.ms
    case 'today': {
      const at = localAt(now, 0, p.h, p.m)
      return at > now ? at : null
    }
    case 'tomorrow':
      return localAt(now, 1, p.h, p.m)
    case 'day': {
      // The next such day, never today: a Monday's "mon 09:00" is the one after.
      const days = (p.day - new Date(now).getDay() + 7) % 7 || 7
      return localAt(now, days, p.h, p.m)
    }
  }
}

/**
 * The presets from `now`, as Settings lists them (default: in an hour; this evening at 18:00,
 * only while that is still ahead; tomorrow at 09:00; next week's Monday at 09:00).
 */
export function snoozeChoices(now: number, text: string = DEFAULT_SNOOZE_PRESETS): SnoozeChoice[] {
  const out: SnoozeChoice[] = []
  for (const { id, preset } of parseSnoozePresets(text).presets) {
    const at = snoozeAt(preset, now)
    if (at !== null) out.push({ id, label: snoozeLabel(preset), at })
  }
  return out
}

/** A wake time as the sidebar says it: "18:00", "Tomorrow 09:00", "Mon 09:00", "21 Dec 09:00". */
export function wakeLabel(at: number, now: number): string {
  const d = new Date(at)
  const time = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
  const days = Math.round((localAt(at, 0, 12) - localAt(now, 0, 12)) / 86_400_000)
  if (days <= 0) return time
  if (days === 1) return `Tomorrow ${time}`
  if (days < 7) return `${d.toLocaleDateString('en-GB', { weekday: 'short' })} ${time}`
  return `${d.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })} ${time}`
}

/** The wake time in ms, or null when not snoozed (or the value is unreadable). */
export function snoozedUntil(pane: Pick<Pane, 'snoozeUntil'>): number | null {
  if (!pane.snoozeUntil) return null
  const t = Date.parse(pane.snoozeUntil)
  return Number.isFinite(t) ? t : null
}

/** Needs the user now: shown in the main list whatever else it is. */
export const needsYou = (status: PaneStatus | null | undefined): boolean =>
  status === 'approval' || status === 'login'

export type ChatPlace = 'main' | 'settled' | 'snoozed'

/** Where a chat is listed in its project. A snooze that has passed counts as over. */
export function chatPlace(
  pane: Pick<Pane, 'settled' | 'snoozeUntil'>,
  status: PaneStatus | null | undefined,
  now: number
): ChatPlace {
  if (needsYou(status)) return 'main'
  const until = snoozedUntil(pane)
  if (until !== null && until > now) return 'snoozed'
  return pane.settled ? 'settled' : 'main'
}

/** A project's chats split into the main list and its two groups, each in the given order. */
export function groupChats<T extends Pick<Pane, 'id' | 'settled' | 'snoozeUntil'>>(
  panes: readonly T[],
  statusOf: (id: string) => PaneStatus | null | undefined,
  now: number
): Record<ChatPlace, T[]> {
  const out: Record<ChatPlace, T[]> = { main: [], settled: [], snoozed: [] }
  for (const p of panes) out[chatPlace(p, statusOf(p.id), now)].push(p)
  // Snoozed: the one waking first on top.
  out.snoozed.sort((a, b) => (snoozedUntil(a) ?? 0) - (snoozedUntil(b) ?? 0))
  return out
}

/**
 * A change of status that is new activity: a turn starting, a question for the user. Not a
 * process starting up, nor background work turning back into the turn it belongs to.
 */
export function isWakeChange(from: PaneStatus, to: PaneStatus): boolean {
  if (to === from) return false
  if (needsYou(to)) return true
  return to === 'running' && from !== 'background' && from !== 'starting'
}

/** What to write to a pane so it shows in the main list again; null: nothing to change. */
export function wakePatch(
  pane: Pick<Pane, 'settled' | 'snoozeUntil'>
): Pick<Pane, 'settled' | 'snoozeUntil'> | null {
  return pane.settled || pane.snoozeUntil !== null ? { settled: false, snoozeUntil: null } : null
}

/** Panes whose snooze has run out at `now` (also an unreadable one), to clear. */
export function dueSnoozes(
  panes: readonly Pick<Pane, 'id' | 'snoozeUntil'>[],
  now: number
): string[] {
  return panes
    .filter((p) => p.snoozeUntil !== null && (snoozedUntil(p) ?? 0) <= now)
    .map((p) => p.id)
}

const DAY_MS = 86_400_000

/** Statuses a chat may be settled in by itself: nothing running, nobody asked. */
const QUIET: readonly (PaneStatus | null | undefined)[] = [
  'idle',
  'done',
  'exited',
  null,
  undefined
]

/**
 * Chats that auto-settle (Settings → Chats) settles now: no turn for longer than `days`, not
 * pinned, settled or snoozed already, nothing running and nothing waiting for the user. A chat
 * with no turn time yet is left for the store to stamp first. `days` 0: off.
 */
export function autoSettleIds(
  panes: readonly Pick<Pane, 'id' | 'pinned' | 'settled' | 'snoozeUntil' | 'lastTurnAt'>[],
  statusOf: (id: string) => PaneStatus | null | undefined,
  now: number,
  days: number
): string[] {
  if (days <= 0) return []
  return panes
    .filter(
      (p) =>
        !p.pinned &&
        !p.settled &&
        p.snoozeUntil === null &&
        p.lastTurnAt !== null &&
        now - p.lastTurnAt > days * DAY_MS &&
        QUIET.includes(statusOf(p.id))
    )
    .map((p) => p.id)
}
