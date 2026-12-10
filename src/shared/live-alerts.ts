// Live checks while the app runs: the update check, the server's minimum version and its
// announcements, every 30 minutes and when the window comes back to the front if the last ones
// are at least 10 minutes old; Background activity "battery" doubles both waits. Pure, so the
// Electron main and the tests agree with app-rs/crates/core/src/live.rs (the Tauri app's).
import type { Prefs } from './prefs'

/** The timer's wait between two rounds. */
export const LIVE_EVERY_MS = 30 * 60 * 1000
/** The least time between two rounds started by the window coming to the front (or the start). */
export const LIVE_FOCUS_GAP_MS = 10 * 60 * 1000
/** How often the timer looks whether a round is due. */
export const LIVE_TICK_MS = 60 * 1000

export type LiveTrigger = 'start' | 'focus' | 'timer'

/** A wait under the `activity` option: battery doubles it. */
export function liveStretch(activity: Prefs['activity'], ms: number): number {
  return activity === 'battery' ? ms * 2 : ms
}

/** Whether a round runs now; a clock that went back counts as due. */
export function liveDue(
  trigger: LiveTrigger,
  last: number | null,
  now: number,
  activity: Prefs['activity']
): boolean {
  if (last === null) return true
  const since = now - last
  const wait = trigger === 'timer' ? LIVE_EVERY_MS : LIVE_FOCUS_GAP_MS
  return since < 0 || since >= liveStretch(activity, wait)
}
