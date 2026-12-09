// Settle and snooze (sidebar): a settled chat is done for now and sits in its project's
// "Settled" group; a snoozed one is hidden in "Snoozed" until its wake time. Both come back on
// new activity, and a chat that needs you (approval, sign-in) is never hidden. Wake times are
// local wall-clock maths, like src/shared/schedule.ts: `new Date(y, m, d, h)` keeps 09:00 at
// 09:00 across a clock change. Pure, so the store and the tests share it.
import type { Pane, PaneStatus } from '@shared/types'

export type SnoozePreset = 'hour' | 'evening' | 'tomorrow' | 'nextWeek'

export interface SnoozeChoice {
  id: SnoozePreset
  label: string
  /** The wake time, ms. */
  at: number
}

const EVENING_HOUR = 18
const MORNING_HOUR = 9

/** Local `h`:00 on the day `days` after `now`'s. */
function localAt(now: number, days: number, h: number): number {
  const d = new Date(now)
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, h, 0, 0, 0).getTime()
}

/**
 * The presets from `now`: in an hour; this evening at 18:00 (only while that is still ahead);
 * tomorrow at 09:00; next week's Monday at 09:00 (a Monday goes to the one after).
 */
export function snoozeChoices(now: number): SnoozeChoice[] {
  const day = new Date(now).getDay()
  const toMonday = (8 - day) % 7 || 7
  const evening = localAt(now, 0, EVENING_HOUR)
  return [
    { id: 'hour', label: '1 hour', at: now + 3_600_000 },
    ...(evening > now ? [{ id: 'evening' as const, label: 'This evening', at: evening }] : []),
    { id: 'tomorrow', label: 'Tomorrow', at: localAt(now, 1, MORNING_HOUR) },
    { id: 'nextWeek', label: 'Next week', at: localAt(now, toMonday, MORNING_HOUR) }
  ]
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
