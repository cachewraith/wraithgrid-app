// When a notification may be shown (#174): the kind is on, the hours aren't quiet, and the window
// isn't in front when only background ones are wanted. Its sound plays with the window in front
// too (#193): an agent that finished or waits should be heard.
import type { Prefs } from '@shared/prefs'

export type NotifyKind = 'finished' | 'approval' | 'login' | 'limit' | 'scheduled'

const minutes = (hhmm: string): number | null => {
  const m = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(hhmm)
  return m ? Number(m[1]) * 60 + Number(m[2]) : null
}

/** Inside the quiet hours, which may cross midnight. */
export function isQuiet(p: Prefs, at: Date): boolean {
  const from = minutes(p.quietFrom)
  const to = minutes(p.quietTo)
  if (p.quietHours === 'off' || from === null || to === null || from === to) return false
  const now = at.getHours() * 60 + at.getMinutes()
  return from < to ? now >= from && now < to : now >= from || now < to
}

const PREF: Record<
  Exclude<NotifyKind, 'scheduled'>,
  'notifyFinished' | 'notifyApproval' | 'notifyLogin' | 'notifyLimit'
> = {
  finished: 'notifyFinished',
  approval: 'notifyApproval',
  login: 'notifyLogin',
  limit: 'notifyLimit'
}

export function mayNotify(
  kind: NotifyKind,
  s: { notifyPanes: boolean; prefs: Prefs },
  at: Date,
  windowFocused: boolean
): boolean {
  if (!s.notifyPanes) return false
  if (kind !== 'scheduled' && !s.prefs[PREF[kind]]) return false
  if (s.prefs.notifyBackgroundOnly && windowFocused) return false
  // Approvals come through: an agent waits on them.
  return kind === 'approval' || !isQuiet(s.prefs, at)
}

/** Whether its sound plays (#193): as `mayNotify`, but "background only" is for the popup alone. */
export const maySound = (
  kind: NotifyKind,
  s: { notifyPanes: boolean; prefs: Prefs },
  at: Date
): boolean => mayNotify(kind, s, at, false)

/** The limits that went past `warnAt` percent with this reading. */
export function crossedLimit(before: number | null, after: number | null, warnAt: number): boolean {
  return warnAt > 0 && after !== null && after >= warnAt && (before === null || before < warnAt)
}
