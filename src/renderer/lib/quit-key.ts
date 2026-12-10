// Ctrl+Q (⌘Q on macOS) quits through the window's own quit, which asks about running chats as
// Settings → When the window closes says. Settings → Quit key (`quitKey`) may ask for more than
// one press: hold the key, or press it twice. In a terminal Ctrl+Q stays the terminal's
// (outside macOS, where ⌘ never reaches it). Pure, so the rules are tested without a window.
import type { KeyContext } from '../app/shortcuts'

export type QuitKey = 'direct' | 'hold' | 'double'

/** How long "hold" waits, and how close together "double"'s two presses must be. */
export const QUIT_HOLD_MS = 1200
export const QUIT_DOUBLE_MS = 1000

export const QUIT_HINT: Record<Exclude<QuitKey, 'direct'>, string> = {
  hold: 'Keep holding to quit',
  double: 'Press again to quit'
}

interface KeyLike {
  code: string
  ctrlKey: boolean
  metaKey: boolean
  altKey: boolean
  shiftKey: boolean
}

/** Is this the quit key, where it was pressed? */
export function isQuitKey(e: KeyLike, ctx: KeyContext, mac: boolean): boolean {
  if (e.code !== 'KeyQ' || e.altKey || e.shiftKey) return false
  if (mac) return e.metaKey && !e.ctrlKey
  return e.ctrlKey && !e.metaKey && ctx !== 'terminal'
}

/**
 * A press of the quit key (not a key repeat). `armedAt`: when the last press that counts was
 * (double), or when the hold began. Says whether to quit now, and what to remember.
 */
export function quitPress(
  mode: QuitKey,
  armedAt: number | null,
  now: number
): { quit: boolean; armedAt: number | null } {
  if (mode === 'direct') return { quit: true, armedAt: null }
  if (mode === 'double' && armedAt !== null && now - armedAt <= QUIT_DOUBLE_MS)
    return { quit: true, armedAt: null }
  return { quit: false, armedAt: now }
}
