// A chat's terminal drawer: how tall it is drawn. Kept here (not in the .tsx) so
// node unit tests can reach it.
import { DRAWER_HEIGHT_MIN, DRAWER_MAX_SHARE } from '@shared/types'

/**
 * The drawer's drawn height: the saved one, at least DRAWER_HEIGHT_MIN and at most 75% of the
 * pane (on a pane too short for both, the 75%). A pane not laid out yet keeps the saved one.
 */
export function drawerHeight(saved: number, paneHeight: number): number {
  const h = Math.max(saved, DRAWER_HEIGHT_MIN)
  if (paneHeight <= 0) return Math.round(h)
  return Math.round(Math.min(h, paneHeight * DRAWER_MAX_SHARE))
}
