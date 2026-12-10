// Background activity (Settings → General): how often the app polls git status and the
// accounts' usage. Balanced is the pace it always had; performance polls twice as often;
// battery a third as often, and not at all while the window is hidden. Pure, so both pollers
// (renderer git, main/Rust usage) and the tests agree; app-rs/crates/core/src/prefs.rs has
// the same rule for the Tauri usage poll.
import type { Prefs } from './prefs'

export type Activity = Prefs['activity']

/** A poll's interval under `activity`, from its balanced (today's) `baseMs`. */
export function activityInterval(activity: Activity, baseMs: number): number {
  return activity === 'performance'
    ? Math.round(baseMs / 2)
    : activity === 'battery'
      ? baseMs * 3
      : baseMs
}

/** Whether a background poll skips its turn now. */
export function activityPaused(activity: Activity, hidden: boolean): boolean {
  return activity === 'battery' && hidden
}
