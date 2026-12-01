// Dragging a list into a new order (#179): the arithmetic, tested without a window. Positions
// are in the list's content, so scrolling under a held row changes nothing here.

export interface RowBox {
  top: number
  height: number
}

/** `list` with the item at `from` moved to `to` (clamped); the same list when nothing moves. */
export function moveItem<T>(list: T[], from: number, to: number): T[] {
  if (from < 0 || from >= list.length || !Number.isFinite(to)) return list
  const at = Math.min(Math.max(Math.round(to), 0), list.length - 1)
  if (at === from) return list
  const next = list.slice()
  const [item] = next.splice(from, 1)
  next.splice(at, 0, item!)
  return next
}

/**
 * Where the row at `from` would land with its top at `top`: past a row above once over its
 * middle, past one below the same way.
 */
export function dropIndex(rows: RowBox[], from: number, top: number): number {
  const h = rows[from]!.height
  let at = from
  for (let i = from - 1; i >= 0 && top < rows[i]!.top + rows[i]!.height / 2; i--) at = i
  for (let i = from + 1; i < rows.length && top + h > rows[i]!.top + rows[i]!.height / 2; i++)
    at = i
  return at
}

/** How far each row gives way for the gap at `to` (the dragged one itself: 0). */
export function makeRoom(rows: RowBox[], from: number, to: number): number[] {
  const me = rows[from]!
  const next = rows[from + 1]
  const prev = rows[from - 1]
  const gap = next ? next.top - (me.top + me.height) : prev ? me.top - (prev.top + prev.height) : 0
  const step = me.height + gap
  return rows.map((_, i) => (i > from && i <= to ? -step : i < from && i >= to ? step : 0))
}

const EDGE_PX = 40
const EDGE_MAX = 14

/** Px per frame the list scrolls with the pointer at `y` in a box this tall; faster at the edge. */
export function edgeScroll(y: number, height: number): number {
  const edge = Math.min(EDGE_PX, height / 4)
  const into = y < edge ? y - edge : y > height - edge ? y - (height - edge) : 0
  return Math.max(-1, Math.min(1, into / edge)) * EDGE_MAX
}
