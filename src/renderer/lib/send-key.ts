// Which Enter sends a message (Settings → Send with, `sendWith`); the others start a new line.
// Pure, so the rules are tested without a window.
export type SendWith = 'enter' | 'ctrl-enter' | 'ctrl-enter-multiline'

/**
 * Whether this Enter sends. enter: Enter (Shift+Enter is a new line); ctrl-enter: Ctrl/⌘+Enter;
 * ctrl-enter-multiline: Enter while the message is one line, Ctrl/⌘+Enter once it has more.
 */
export function enterSends(
  mode: SendWith,
  e: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean },
  text: string
): boolean {
  const mod = e.ctrlKey || e.metaKey
  if (mode === 'ctrl-enter') return mod
  if (mode === 'ctrl-enter-multiline' && text.includes('\n')) return mod
  return mod || !e.shiftKey
}
