// Voice typing's pure parts (the hook is components/chat/useVoiceTyping.ts): where spoken text
// goes in the message box, and the labels the bar under the box shows.

/**
 * Puts `spoken` where the caret (or selection) is, with a space on each side only where words
 * would otherwise run together. Returns the new text and where the caret goes (after it).
 */
export function insertSpoken(
  text: string,
  start: number,
  end: number,
  spoken: string
): { text: string; caret: number } {
  const words = spoken.trim()
  const a = Math.max(0, Math.min(start, text.length))
  const b = Math.max(a, Math.min(end, text.length))
  if (!words) return { text, caret: b }
  const before = text.slice(0, a)
  const after = text.slice(b)
  const lead = before && !/\s$/.test(before) ? ' ' : ''
  const trail = after && !/^[\s.,!?;:)\]}]/.test(after) ? ' ' : ''
  const head = before + lead + words + trail
  return { text: head + after, caret: head.length }
}

/** 0:07, 1:30 */
export function clock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

/** 190 MB */
export function megabytes(bytes: number): string {
  return `${Math.round(bytes / 1_000_000)} MB`
}

export function percent(done: number, total: number): number {
  return total > 0 ? Math.min(100, Math.floor((done / total) * 100)) : 0
}

/** The live words type out at least this fast (characters a second)… */
export const TYPE_MIN_CPS = 30
/** …and faster when behind, so they never trail what was heard by more than about this. */
export const TYPE_CATCH_UP_MS = 350

/**
 * One frame of typing the words heard: from `shown` characters toward `target`, `dtMs` later.
 * Fractional, so slow frames and fast ones type the same; floor it to show.
 */
export function typeAhead(shown: number, target: number, dtMs: number): number {
  if (shown >= target) return target
  const cps = Math.max(TYPE_MIN_CPS, ((target - shown) * 1000) / TYPE_CATCH_UP_MS)
  return Math.min(target, shown + (cps * Math.max(0, dtMs)) / 1000)
}

/** Bars the recording waveform keeps (#185): enough to fill a wide box; a narrow one shows the
 *  newest that fit. */
export const WAVE_BARS = 160

/**
 * The waveform after one more reading: the mic level (0–1, speech sits low, so it is lifted)
 * joins at the right and the oldest drops off the left, so the bars scroll right to left.
 */
export function pushLevel(bars: readonly number[], level: number, max = WAVE_BARS): number[] {
  const lifted = Math.min(1, Math.max(0, Math.sqrt(Math.max(0, level) * 4)))
  const next = [...bars, Number.isFinite(lifted) ? lifted : 0]
  return next.length > max ? next.slice(next.length - max) : next
}

/** The tail of the live words that fits one faint line above the waveform. */
export function liveTail(text: string, max = 90): string {
  const t = text.replace(/\s+/g, ' ').trim()
  if (t.length <= max) return t
  const cut = t.slice(t.length - max)
  const space = cut.indexOf(' ')
  return `…${space >= 0 && space < 20 ? cut.slice(space + 1) : cut}`
}

/** Hesitation sounds Settings → Remove filler words takes out (whole words only). */
const FILLER = /^(?:u+m+|u+h+m*|e+r+m+|a+h+|h+m+)$/i

/**
 * The dictated text without standalone fillers ("um", "uh", "erm", "ah", "hmm"), commas around
 * them tidied: "So, um, we ship" → "So, we ship"; "Um, so" → "So"; "ship, uh." → "ship.".
 * Words that only start the same ("umbrella", "ahead") stay.
 */
export function dropFillers(text: string): string {
  const out: string[] = []
  let capital = false
  for (const w of text.split(/\s+/).filter(Boolean)) {
    const [, , core = '', tail = ''] = /^([(["'“‘]*)(.*?)([.,!?;:…)\]"'”’]*)$/.exec(w) ?? []
    if (!FILLER.test(core)) {
      out.push(capital ? w.replace(/\p{L}/u, (c) => c.toUpperCase()) : w)
      capital = false
      continue
    }
    const last = out.length - 1
    // A sentence it started now starts with the next word, as written.
    if ((last < 0 || /[.!?…]$/.test(out[last]!)) && /^\p{Lu}/u.test(core)) capital = true
    // A sentence it ended ends on the word before it.
    const end = tail.replace(/,/g, '')
    if (end && last >= 0) out[last] = out[last]!.replace(/[,;:]+$/, '') + end
  }
  return out.join(' ')
}
