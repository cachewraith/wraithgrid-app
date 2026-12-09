// Find in chat (Ctrl+F / ⌘F): where a query occurs in the transcript's text nodes, and stepping
// through the matches. The DOM walk and the highlights are in components/chat/FindBar.tsx.
// Pure, so it is tested without a window.

/** More matches than this are not marked (a one-letter query in a long chat). */
export const FIND_MAX = 999

export interface FindHit {
  /** Index of the text it is in. */
  node: number
  start: number
  end: number
}

/**
 * Every place `query` occurs in `texts`, ignoring case, in order. A match never spans two
 * texts (a word split across elements is rare in settled messages).
 */
export function findInTexts(texts: readonly string[], query: string, max = FIND_MAX): FindHit[] {
  const q = query.toLowerCase()
  const hits: FindHit[] = []
  if (!q.trim()) return hits
  for (let node = 0; node < texts.length && hits.length < max; node++) {
    const raw = texts[node]!
    const low = raw.toLowerCase()
    // Lower case that changes a length (e.g. "İ") would move the offsets: search as written.
    const hay = low.length === raw.length ? low : raw
    const needle = hay === low ? q : query
    let at = hay.indexOf(needle)
    while (at >= 0 && hits.length < max) {
      hits.push({ node, start: at, end: at + needle.length })
      at = hay.indexOf(needle, at + needle.length)
    }
  }
  return hits
}

/** The next (dir 1) or previous (dir -1) match, wrapping around; -1 when there are none. */
export function stepFind(cur: number, total: number, dir: 1 | -1): number {
  if (total <= 0) return -1
  if (cur < 0 || cur >= total) return dir === 1 ? 0 : total - 1
  return (cur + dir + total) % total
}

/** "3 of 12", "No results", "999+" past the cap. */
export function findCount(cur: number, total: number, max = FIND_MAX): string {
  if (total === 0) return 'No results'
  return `${cur + 1} of ${total >= max ? `${max}+` : total}`
}
