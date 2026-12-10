// At the limit with no account to move to (Settings → Usage and limits): stop there, as always;
// or carry on by itself when the limit resets (sends "Continue." to a turn the limit cut off);
// or snooze the chat until then. The reset time is the one the CLI last reported for the
// account's full window(s) (claude's `rate_limit_event` / the live poll, codex's
// `account/rateLimits`). Pure: the store's auto-switch decides when and does it.
import type { Prefs } from '@shared/prefs'
import { liveWindow, type AccountLimits } from '@shared/usage'

export type AtLimitPlan =
  { kind: 'stop' } | { kind: 'resume'; at: number } | { kind: 'snooze'; at: number }

/** What a chat that resumes by itself is sent. */
export const RESUME_TEXT = 'Continue.'

/**
 * When the account has room again: the latest reset among its windows at or past `threshold`
 * percent (a limit error with none that full: the fullest window's). Null when unknown.
 */
export function limitResetAt(
  limits: AccountLimits | undefined,
  now: number,
  threshold: number,
  hitError: boolean
): number | null {
  if (!limits) return null
  const wins = [liveWindow(limits.fiveHour, now), liveWindow(limits.sevenDay, now)].filter(
    (w): w is NonNullable<typeof w> => w !== null && w.resetsAt > now
  )
  const full = wins.filter((w) => w.utilization * 100 >= threshold)
  if (full.length) return Math.max(...full.map((w) => w.resetsAt))
  if (!hitError || !wins.length) return null
  return wins.reduce((a, b) => (b.utilization > a.utilization ? b : a)).resetsAt
}

/**
 * What to do once auto-switch found no account with room. Resuming is only for a turn the limit
 * cut off (`hitError`): a finished answer has nothing to continue. Snoozing is for a chat that
 * can't go on now (cut off, or its account is full). Anything unknown stops, as before.
 */
export function atLimitPlan(
  mode: Prefs['atLimitNoAccount'],
  resetAt: number | null,
  now: number,
  hitError: boolean,
  full: boolean
): AtLimitPlan {
  if (mode === 'stop' || resetAt === null || resetAt <= now) return { kind: 'stop' }
  if (mode === 'resumeAtReset') return hitError ? { kind: 'resume', at: resetAt } : { kind: 'stop' }
  return hitError || full ? { kind: 'snooze', at: resetAt } : { kind: 'stop' }
}

/** Resumes whose time has come, given what is pending (pane id → time). */
export function dueResumes(pending: ReadonlyMap<string, number>, now: number): string[] {
  return [...pending].filter(([, at]) => at <= now).map(([id]) => id)
}
