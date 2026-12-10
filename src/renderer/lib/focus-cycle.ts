// F6 / Shift+F6: keyboard focus moves between the window's areas in a fixed order, skipping
// the ones not shown. The order is pure (`nextArea`, tested); `cycleFocus` finds the areas in
// the page and focuses one. Rings come from the existing :focus-visible styles.

export type FocusArea = 'sidebar' | 'pane' | 'side' | 'changes' | 'drawer'

/** Sidebar → the focused pane → its side chat → the Changes panel → its terminal drawer. */
export const FOCUS_ORDER: readonly FocusArea[] = ['sidebar', 'pane', 'side', 'changes', 'drawer']

/**
 * The area after (`dir` 1) or before (-1) `current` among those `shown`, wrapping around.
 * From outside every area, forward starts at the first one shown and back at the last.
 * Null when none is shown.
 */
export function nextArea(
  shown: Iterable<FocusArea>,
  current: FocusArea | null,
  dir: 1 | -1
): FocusArea | null {
  const set = new Set(shown)
  const order = FOCUS_ORDER.filter((a) => set.has(a))
  if (!order.length) return null
  const at = current ? FOCUS_ORDER.indexOf(current) : -1
  if (at < 0) return dir === 1 ? order[0]! : order[order.length - 1]!
  // Walk the full order from `current`, so an area that just closed still has a place.
  for (let i = 1; i <= FOCUS_ORDER.length; i++) {
    const a = FOCUS_ORDER[(at + dir * i + FOCUS_ORDER.length * 2) % FOCUS_ORDER.length]!
    if (set.has(a)) return a
  }
  return null
}

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

function shownEl(el: Element | null | undefined): el is HTMLElement {
  return (
    el instanceof HTMLElement &&
    el.getClientRects().length > 0 &&
    !el.closest('[hidden], [inert], [aria-hidden="true"]')
  )
}

function firstFocusable(root: Element | null, skip = '[role="separator"]'): HTMLElement | null {
  if (!root) return null
  for (const el of root.querySelectorAll<HTMLElement>(FOCUSABLE))
    if (!el.matches(skip) && shownEl(el)) return el
  return null
}

/** Where each area takes focus now, or null when it isn't shown. */
function targets(doc: Document): Record<FocusArea, HTMLElement | null> {
  const side = doc.querySelector('aside.side')
  const sideRow = shownEl(side)
    ? ([
        side.querySelector('.side-chat[aria-current]'),
        side.querySelector('[aria-current]'),
        side.querySelector('.side-chat, .ws-row')
      ].find(shownEl) ?? firstFocusable(side))
    : null
  const pane = doc.querySelector('section.pane.focused')
  const paneEl = shownEl(pane)
    ? (([
        pane.querySelector('.chat .cc textarea'),
        pane.querySelector('.term-host:not(.pdrawer-term) .xterm-helper-textarea')
      ].find((el) => el instanceof HTMLElement && shownEl(el.closest('.chat, .term-host'))) as
        HTMLElement | undefined) ??
      firstFocusable(pane.querySelector('.pv-host, .chat-host, .term-host')))
    : null
  const sideChat = shownEl(pane) ? pane.querySelector('aside.side-chat') : null
  const sideEl = shownEl(sideChat)
    ? ((sideChat.querySelector('textarea') as HTMLElement | null) ?? firstFocusable(sideChat))
    : null
  const changes = doc.querySelector('aside.dp')
  const drawer = shownEl(pane) ? pane.querySelector('.pdrawer') : null
  return {
    sidebar: sideRow ?? null,
    pane: paneEl ?? null,
    side: sideEl,
    changes: shownEl(changes) ? firstFocusable(changes) : null,
    drawer: shownEl(drawer)
      ? ((drawer.querySelector('.xterm-helper-textarea') as HTMLElement | null) ??
        firstFocusable(drawer))
      : null
  }
}

/** The area holding `el`; the drawer and side chat sit inside a pane, so they come first. */
function areaOf(el: Element | null): FocusArea | null {
  if (!el) return null
  if (el.closest('.pdrawer')) return 'drawer'
  if (el.closest('aside.side-chat')) return 'side'
  if (el.closest('aside.side')) return 'sidebar'
  if (el.closest('aside.dp')) return 'changes'
  if (el.closest('section.pane')) return 'pane'
  return null
}

/** Moves focus to the next (1) or previous (-1) area shown; false when there is none. */
export function cycleFocus(dir: 1 | -1, doc: Document = document): boolean {
  const all = targets(doc)
  const shown = FOCUS_ORDER.filter((a) => all[a])
  const to = nextArea(shown, areaOf(doc.activeElement), dir)
  const el = to ? all[to] : null
  if (!el) return false
  el.focus()
  return true
}
