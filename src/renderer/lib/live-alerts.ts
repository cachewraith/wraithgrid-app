// What the live checks (src/shared/live-alerts.ts) turn into on screen: the update bar at the
// top of the main area, the desktop notification once per version, and the server's
// announcements (important: a bar until dismissed; update/info: a quiet note). Settings →
// Updates → Update alerts: `notify` = bar + notification, `bar` = bar only, `off` = only the
// status bar / sidebar item. Notifications keep to the quiet hours. Pure, with localStorage
// injected: `wg.update.notified` (versions already announced) and
// `wg.announcements.seen.<userId>` (ids already shown, per signed-in user).
import type { Announcement } from '@shared/ipc-contract'
import type { Prefs } from '@shared/prefs'
import { releasePageUrl } from '@shared/whats-new'
import type { KeyStore } from './drafts'
import { isQuiet } from './notify-rules'

export const NOTIFIED_KEY = 'wg.update.notified'
export const SEEN_PREFIX = 'wg.announcements.seen.'
/** Later hides the update bar this long (or until the next launch). */
export const LATER_MS = 24 * 60 * 60 * 1000
/** On a user's first answer, update/info notes older than this count as already seen. */
export const FIRST_RUN_NEW_MS = 3 * 24 * 60 * 60 * 1000
const KEEP_VERSIONS = 20
const KEEP_SEEN = 200
/** Where Download goes when no release has been found yet. */
export const LATEST_RELEASE_URL = 'https://github.com/cachewraith/wraithgrid/releases/latest'

function readList(store: KeyStore | null, key: string): string[] | null {
  try {
    const raw = store?.getItem(key)
    if (!raw) return null
    const v: unknown = JSON.parse(raw)
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : null
  } catch {
    return null
  }
}

function writeList(store: KeyStore | null, key: string, list: string[], keep: number): void {
  try {
    store?.setItem(key, JSON.stringify(list.slice(-keep)))
  } catch {
    // Full or refused: worst case the same alert comes once more.
  }
}

/** This version's notification was already shown (or its bar seen with the window in front). */
export function wasNotified(store: KeyStore | null, version: string): boolean {
  return readList(store, NOTIFIED_KEY)?.includes(version) ?? false
}

export function markNotified(store: KeyStore | null, version: string): void {
  const list = (readList(store, NOTIFIED_KEY) ?? []).filter((v) => v !== version)
  writeList(store, NOTIFIED_KEY, [...list, version], KEEP_VERSIONS)
}

export interface AlertPlan {
  bar: boolean
  notify: boolean
}

/**
 * Bar and/or notification for something new. The notification only where the bar can't be
 * seen (window in the background), once (`already`), and never in the quiet hours.
 */
export function alertPlan(
  prefs: Pick<Prefs, 'updateAlerts' | 'quietHours' | 'quietFrom' | 'quietTo'>,
  o: { already: boolean; focused: boolean; at: Date }
): AlertPlan {
  if (prefs.updateAlerts === 'off') return { bar: false, notify: false }
  const notify =
    prefs.updateAlerts === 'notify' && !o.already && !o.focused && !isQuiet(prefs as Prefs, o.at)
  return { bar: true, notify }
}

/** The update notification's words; `ready`: downloaded already, a restart installs it. */
export function updateNotice(version: string, ready: boolean): { title: string; body: string } {
  return ready
    ? { title: `Wraithgrid ${version} is ready`, body: 'Restart to update.' }
    : { title: `Wraithgrid ${version} is available`, body: 'Click to update.' }
}

/** A link the app opens: https only. */
export function httpsUrl(v: unknown): string | null {
  if (typeof v !== 'string' || v.length > 2048 || /\s/.test(v)) return null
  try {
    const u = new URL(v)
    return u.protocol === 'https:' ? u.href : null
  } catch {
    return null
  }
}

/** Where Download goes for `version` (its release page; the latest one when unknown). */
export function downloadUrl(version: string | null): string {
  return version ? releasePageUrl(version) : LATEST_RELEASE_URL
}

/** One announcement as main sent it, checked again here (plain text, https links). */
export function cleanAnnouncement(raw: unknown): Announcement | null {
  if (!raw || typeof raw !== 'object') return null
  const a = raw as Record<string, unknown>
  const id = typeof a.id === 'string' ? a.id.trim() : ''
  const text = (v: unknown, max: number): string =>
    typeof v === 'string' ? v.slice(0, max).trim() : ''
  const title = text(a.title, 120)
  const body = text(a.body, 600)
  if (!id || id.length > 100 || (!title && !body)) return null
  const level = a.level === 'important' || a.level === 'update' ? a.level : 'info'
  return {
    id,
    title,
    body,
    createdAt: typeof a.createdAt === 'string' ? a.createdAt : null,
    url: httpsUrl(a.url),
    level
  }
}

const seenKey = (userId: string): string => SEEN_PREFIX + userId

/** Ids already shown to this user; null before the first answer was ever kept. */
export function readSeen(store: KeyStore | null, userId: string): Set<string> | null {
  const list = readList(store, seenKey(userId))
  return list ? new Set(list) : null
}

export function markSeen(store: KeyStore | null, userId: string, ids: readonly string[]): void {
  const list = readList(store, seenKey(userId)) ?? []
  const fresh = ids.filter((id) => !list.includes(id))
  writeList(store, seenKey(userId), [...list, ...fresh], KEEP_SEEN)
}

export interface AnnouncementSort {
  /** Important ones not dismissed yet: a bar each until dismissed (marked seen then). */
  important: Announcement[]
  /** New update/info ones: a quiet note once (marked seen at once). */
  notes: Announcement[]
  /** Ids to remember as seen now: the notes, and on a first answer the old ones too. */
  seen: string[]
}

/**
 * Splits an answer (newest first) by what was seen. On the user's very first answer, update and
 * info notes older than FIRST_RUN_NEW_MS are taken as seen, so a new install doesn't get three
 * months of them at once; important ones still show until dismissed.
 */
export function sortAnnouncements(
  list: readonly Announcement[],
  seen: Set<string> | null,
  now: number
): AnnouncementSort {
  const out: AnnouncementSort = { important: [], notes: [], seen: [] }
  for (const a of list) {
    if (seen?.has(a.id)) continue
    if (a.level === 'important') {
      out.important.push(a)
      continue
    }
    out.seen.push(a.id)
    const at = a.createdAt ? Date.parse(a.createdAt) : NaN
    const old = !seen && (!Number.isFinite(at) || now - at > FIRST_RUN_NEW_MS)
    if (!old) out.notes.push(a)
  }
  return out
}

/** A notification's text from an announcement (the OS shows at most a few lines). */
export function announcementNotice(a: Announcement): { title: string; body: string } {
  const title = (a.title || 'Wraithgrid').slice(0, 120)
  return { title, body: a.body.replace(/\s+/g, ' ').trim().slice(0, 300) }
}
