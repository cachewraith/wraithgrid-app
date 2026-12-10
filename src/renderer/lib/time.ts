// Time labels. Settings → Clock (`clock`) picks 12- or 24-hour times for all of them; "locale"
// leaves each label as it was (the system's way, or the label's own fixed one).
export type Clock = 'locale' | '12h' | '24h'

let clock: Clock = 'locale'

/** Set by the app whenever Settings → Clock changes. */
export function setClock(c: Clock): void {
  clock = c
}

/** Options that make a time label follow the clock; `opts` as they are with "locale". */
export function clockOpts(
  opts: Intl.DateTimeFormatOptions = {},
  c: Clock = clock
): Intl.DateTimeFormatOptions {
  if (c === 'locale') return opts
  // `hour12` decides, not any `hourCycle` the label had.
  const out = { ...opts, hour12: c === '12h' }
  delete out.hourCycle
  return out
}

/** "14:32" / "2:32 PM": hours and minutes. */
export function clockTime(
  at: number | Date,
  opts: Intl.DateTimeFormatOptions = {},
  c: Clock = clock,
  locale: string | string[] | undefined = []
): string {
  return new Date(at).toLocaleTimeString(
    locale,
    clockOpts({ hour: '2-digit', minute: '2-digit', ...opts }, c)
  )
}

/** "09:05" whatever the locale (the label's own fixed way); with 12h/24h set, that clock's. */
export function hhmm(at: number | Date, c: Clock = clock): string {
  const d = new Date(at)
  if (c !== 'locale') return clockTime(d, {}, c)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

/** "14:32", with the day in front when it wasn't today: when a chat message was sent. */
export function messageTime(at: number, now = Date.now(), c: Clock = clock): string {
  const d = new Date(at)
  const time = clockTime(d, {}, c)
  if (d.toDateString() === new Date(now).toDateString()) return time
  const year = d.getFullYear() === new Date(now).getFullYear() ? undefined : 'numeric'
  return `${d.toLocaleDateString([], { day: 'numeric', month: 'short', year })}, ${time}`
}

/** "now", "4m", "2h", "3d", "5w": how long ago, as short as a chat app's history shows it. */
export function ago(then: number, now: number): string {
  const s = Math.max(0, Math.floor((now - then) / 1000))
  if (s < 60) return 'now'
  if (s < 3600) return `${Math.floor(s / 60)}m`
  if (s < 86400) return `${Math.floor(s / 3600)}h`
  if (s < 7 * 86400) return `${Math.floor(s / 86400)}d`
  return `${Math.floor(s / (7 * 86400))}w`
}
