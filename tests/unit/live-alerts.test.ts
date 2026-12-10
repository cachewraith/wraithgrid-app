import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { livePollArgs, notifyAppArgs } from '@shared/ipc-contract'
import type { Announcement, UpdateAvailable, WraithApi } from '@shared/ipc-contract'
import { LIVE_EVERY_MS, LIVE_FOCUS_GAP_MS, liveDue } from '@shared/live-alerts'
import { DEFAULT_PREFS, type Prefs } from '@shared/prefs'
import { defaultConfig } from '@shared/schema'
import { HEADLINE_MAX, noteHeadline, parseWhatsNew } from '@shared/whats-new'
import type { KeyStore } from '../../src/renderer/lib/drafts'
import {
  FIRST_RUN_NEW_MS,
  alertPlan,
  announcementNotice,
  cleanAnnouncement,
  downloadUrl,
  httpsUrl,
  markNotified,
  markSeen,
  readSeen,
  sortAnnouncements,
  updateNotice,
  wasNotified
} from '../../src/renderer/lib/live-alerts'
import { createAppStore } from '../../src/renderer/app/store'
import { ChatBus } from '../../src/renderer/lib/chat-bus'
import { PtyBus } from '../../src/renderer/lib/pty-bus'
import { RectRegistry } from '../../src/renderer/lib/scheduling'

const MIN = 60_000
const ROOT = path.resolve(__dirname, '../..')

function mapStore(): KeyStore & { map: Map<string, string> } {
  const map = new Map<string, string>()
  return {
    map,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => void map.set(k, v),
    removeItem: (k) => void map.delete(k)
  }
}

describe('live check cadence', () => {
  it('every 30 minutes, on focus at most every 10, battery doubles both', () => {
    const t0 = 1_000_000_000
    for (const t of ['start', 'focus', 'timer'] as const)
      expect(liveDue(t, null, t0, 'balanced')).toBe(true)
    expect(liveDue('focus', t0, t0 + 9 * MIN, 'balanced')).toBe(false)
    expect(liveDue('focus', t0, t0 + 10 * MIN, 'balanced')).toBe(true)
    expect(liveDue('timer', t0, t0 + 29 * MIN, 'balanced')).toBe(false)
    expect(liveDue('timer', t0, t0 + 30 * MIN, 'balanced')).toBe(true)
    expect(liveDue('start', t0, t0 + MIN, 'performance')).toBe(false)
    expect(liveDue('focus', t0, t0 + 19 * MIN, 'battery')).toBe(false)
    expect(liveDue('focus', t0, t0 + 20 * MIN, 'battery')).toBe(true)
    expect(liveDue('timer', t0, t0 + 59 * MIN, 'battery')).toBe(false)
    expect(liveDue('timer', t0, t0 + 60 * MIN, 'battery')).toBe(true)
    expect(liveDue('focus', t0, t0 - MIN, 'balanced')).toBe(true)
  })

  it('app-rs uses the same waits', () => {
    const rust = fs.readFileSync(path.join(ROOT, 'app-rs/crates/core/src/live.rs'), 'utf8')
    const ms = (name: string): number => {
      const m = new RegExp(`pub const ${name}: i64 = ([\\d *]+);`).exec(rust)
      if (!m) throw new Error(`${name} not in live.rs`)
      return m[1]!.split('*').reduce((a, b) => a * Number(b.trim()), 1)
    }
    expect(ms('EVERY_MS')).toBe(LIVE_EVERY_MS)
    expect(ms('FOCUS_GAP_MS')).toBe(LIVE_FOCUS_GAP_MS)
  })

  it('the IPC arguments are checked', () => {
    expect(livePollArgs.safeParse({ reason: 'focus' }).success).toBe(true)
    expect(livePollArgs.safeParse({ reason: 'timer' }).success).toBe(false)
    expect(notifyAppArgs.safeParse({ kind: 'update', title: 'x', body: '' }).success).toBe(true)
    expect(notifyAppArgs.safeParse({ kind: 'pane', title: 'x', body: '' }).success).toBe(false)
    expect(notifyAppArgs.safeParse({ kind: 'note', title: '', body: '' }).success).toBe(false)
    expect(
      notifyAppArgs.safeParse({ kind: 'note', title: 'x', body: 'b'.repeat(301) }).success
    ).toBe(false)
  })
})

describe('release headline', () => {
  it('is the title, else the first line, as plain text', () => {
    expect(noteHeadline('## Live update alerts, and more\n\nIntro.')).toBe(
      'Live update alerts, and more'
    )
    expect(noteHeadline("## What's new in 2.16.0: alerts while it runs\n\nx")).toBe(
      'Alerts while it runs'
    )
    expect(
      noteHeadline(
        '\n- **Bold** see [the page](https://x.dev) and `code`\n\n| New | x |\n|---|---|\n'
      )
    ).toBe('Bold see the page and code')
    expect(noteHeadline('| New | x |\n|---|---|\n| a | b |')).toBeNull()
    expect(noteHeadline('')).toBeNull()
    const long = noteHeadline('word '.repeat(60))!
    expect([...long]).toHaveLength(HEADLINE_MAX)
    expect(long.endsWith('…')).toBe(true)
  })

  it('reads the release body the script prints for the newest version', () => {
    const md = fs.readFileSync(path.join(ROOT, 'docs/WHATS-NEW.md'), 'utf8')
    const n = parseWhatsNew(md)[0]!
    const title = n.title.charAt(0).toUpperCase() + n.title.slice(1)
    expect(noteHeadline(`## ${title}\n\n${n.notes}`)).toBe(title)
  })
})

describe('update alerts', () => {
  const prefs = (p: Partial<Prefs> = {}): Prefs => ({ ...DEFAULT_PREFS, ...p })
  const noon = new Date(2026, 11, 10, 12, 0)
  const night = new Date(2026, 11, 10, 23, 30)

  it('notify: bar, and a notification once while in the background', () => {
    const o = { already: false, focused: false, at: noon }
    expect(alertPlan(prefs(), o)).toEqual({ bar: true, notify: true })
    expect(alertPlan(prefs(), { ...o, already: true })).toEqual({ bar: true, notify: false })
    expect(alertPlan(prefs(), { ...o, focused: true })).toEqual({ bar: true, notify: false })
    expect(alertPlan(prefs({ quietHours: 'on' }), { ...o, at: night })).toEqual({
      bar: true,
      notify: false
    })
    expect(alertPlan(prefs({ updateAlerts: 'bar' }), o)).toEqual({ bar: true, notify: false })
    expect(alertPlan(prefs({ updateAlerts: 'off' }), o)).toEqual({ bar: false, notify: false })
  })

  it('remembers announced versions', () => {
    const s = mapStore()
    expect(wasNotified(s, '2.16.0')).toBe(false)
    markNotified(s, '2.16.0')
    markNotified(s, '2.16.0')
    expect(wasNotified(s, '2.16.0')).toBe(true)
    expect(wasNotified(s, '2.17.0')).toBe(false)
    expect(JSON.parse(s.map.get('wg.update.notified')!)).toEqual(['2.16.0'])
    for (let i = 0; i < 30; i++) markNotified(s, `3.0.${i}`)
    expect(JSON.parse(s.map.get('wg.update.notified')!)).toHaveLength(20)
    s.map.set('wg.update.notified', 'not json')
    expect(wasNotified(s, '2.16.0')).toBe(false)
    expect(wasNotified(null, '2.16.0')).toBe(false)
  })

  it('words and links', () => {
    expect(updateNotice('2.16.0', false)).toEqual({
      title: 'Wraithgrid 2.16.0 is available',
      body: 'Click to update.'
    })
    expect(updateNotice('2.16.0', true).title).toBe('Wraithgrid 2.16.0 is ready')
    expect(downloadUrl('2.16.0')).toBe(
      'https://github.com/cachewraith/wraithgrid/releases/tag/v2.16.0'
    )
    expect(downloadUrl(null)).toBe('https://github.com/cachewraith/wraithgrid/releases/latest')
  })
})

describe('announcements', () => {
  const now = Date.parse('2026-12-10T12:00:00.000Z')
  const ann = (id: string, level: Announcement['level'], daysAgo = 0): Announcement => ({
    id,
    title: id,
    body: 'b',
    createdAt: new Date(now - daysAgo * 86_400_000).toISOString(),
    url: null,
    level
  })

  it('only https links open; bad items are dropped; unknown levels are info', () => {
    expect(httpsUrl('https://wraithgrid.dev/a')).toBe('https://wraithgrid.dev/a')
    for (const bad of ['http://x.dev', 'javascript:alert(1)', 'file:///etc', 'https://a b', 3])
      expect(httpsUrl(bad)).toBeNull()
    expect(
      cleanAnnouncement({ id: 'a', title: 'T', body: 'B', url: 'http://x', level: 'loud' })
    ).toEqual({ id: 'a', title: 'T', body: 'B', createdAt: null, url: null, level: 'info' })
    expect(cleanAnnouncement({ title: 'no id' })).toBeNull()
    expect(cleanAnnouncement({ id: 'x', title: '', body: '' })).toBeNull()
    expect(cleanAnnouncement('x')).toBeNull()
    // An old server: no url, no level.
    expect(cleanAnnouncement({ id: 'o', title: 'Old', body: 'x', createdAt: 'z' })?.level).toBe(
      'info'
    )
  })

  it('first answer: recent notes and every important one; then only new ones', () => {
    const list = [
      ann('new-info', 'info'),
      ann('imp-old', 'important', 30),
      ann('old-update', 'update', FIRST_RUN_NEW_MS / 86_400_000 + 1)
    ]
    const first = sortAnnouncements(list, null, now)
    expect(first.notes.map((a) => a.id)).toEqual(['new-info'])
    expect(first.important.map((a) => a.id)).toEqual(['imp-old'])
    expect(first.seen).toEqual(['new-info', 'old-update'])

    const s = mapStore()
    expect(readSeen(s, 'u1')).toBeNull()
    markSeen(s, 'u1', first.seen)
    const again = sortAnnouncements([ann('newer', 'update'), ...list], readSeen(s, 'u1'), now)
    expect(again.notes.map((a) => a.id)).toEqual(['newer'])
    // Important stays until dismissed (marked seen then).
    expect(again.important.map((a) => a.id)).toEqual(['imp-old'])
    markSeen(s, 'u1', ['imp-old'])
    expect(sortAnnouncements(list, readSeen(s, 'u1'), now).important).toEqual([])
    // Per user.
    expect(readSeen(s, 'u2')).toBeNull()
  })

  it('notification text is plain and short', () => {
    const a = { ...ann('x', 'info'), title: 'Hello', body: 'line\n\nnext   one' }
    expect(announcementNotice(a)).toEqual({ title: 'Hello', body: 'line next one' })
    expect(announcementNotice({ ...a, title: '' }).title).toBe('Wraithgrid')
  })
})

describe('store: live alerts', () => {
  function setup(focused: boolean, p: Partial<Prefs> = {}) {
    const calls: unknown[][] = []
    const group = (name: string): unknown =>
      new Proxy(
        {},
        {
          get:
            (_t, key: string) =>
            (...args: unknown[]) => {
              calls.push([`${name}.${key}`, ...args])
              if (key.startsWith('on')) return () => {}
              return Promise.resolve({ ok: true })
            }
        }
      )
    const api = new Proxy({}, { get: (_t, key: string) => group(key) }) as WraithApi
    const store = createAppStore({
      api,
      bus: new PtyBus(api.pty),
      chat: new ChatBus(api.chat),
      rects: new RectRegistry(),
      windowFocused: () => focused
    })
    const config = defaultConfig()
    config.settings.prefs = { ...DEFAULT_PREFS, ...p }
    store.setState({ config })
    return { store, calls }
  }
  const found: UpdateAvailable = {
    status: 'available',
    current: '2.15.0',
    latest: {
      version: '2.16.0',
      url: 'https://github.com/cachewraith/wraithgrid/releases/tag/v2.16.0',
      notes: '## Alerts',
      publishedAt: null
    },
    checkedAt: 1,
    headline: 'Alerts',
    inPlace: true
  }
  const notified = (calls: unknown[][]) => calls.filter((c) => c[0] === 'notify.app')

  it('in the background: the bar, the status bar item and a notification', () => {
    const { store, calls } = setup(false)
    store.getState().liveUpdate(found)
    expect(store.getState().alerts.update?.latest.version).toBe('2.16.0')
    expect(store.getState().update.result).toEqual(found)
    expect(notified(calls)).toEqual([
      ['notify.app', 'update', 'Wraithgrid 2.16.0 is available', 'Click to update.']
    ])
    store.getState().laterUpdate()
    expect(store.getState().alerts.laterUntil).toBeGreaterThan(Date.now())
    store.getState().liveReveal('update')
    expect(store.getState().alerts.laterUntil).toBe(0)
  })

  it('bar only, off, and a background download first', () => {
    const bar = setup(false, { updateAlerts: 'bar' })
    bar.store.getState().liveUpdate(found)
    expect(bar.store.getState().alerts.update).not.toBeNull()
    expect(notified(bar.calls)).toEqual([])

    const off = setup(false, { updateAlerts: 'off' })
    off.store.getState().liveUpdate(found)
    expect(off.store.getState().alerts.update).toBeNull()
    expect(off.store.getState().update.result).toEqual(found)

    const bg = setup(false, { backgroundDownload: true })
    bg.store.getState().liveUpdate(found)
    expect(bg.store.getState().alerts.waiting).toBe('2.16.0')
    expect(bg.calls.some((c) => c[0] === 'update.download')).toBe(true)
    expect(notified(bg.calls)).toEqual([])
  })

  it('announcements: important as a bar, a new note with one notification', () => {
    const { store, calls } = setup(false)
    store.getState().liveAnnouncements({
      userId: 'u1',
      announcements: [
        {
          id: 'a1',
          title: 'Hello',
          body: 'b',
          createdAt: new Date().toISOString(),
          url: 'javascript:x',
          level: 'info'
        },
        { id: 'a2', title: 'Heads up', body: '', createdAt: null, url: null, level: 'important' }
      ]
    })
    const { alerts } = store.getState()
    expect(alerts.notes.map((a) => [a.id, a.url])).toEqual([['a1', null]])
    expect(alerts.important.map((a) => a.id)).toEqual(['a2'])
    expect(notified(calls)).toEqual([['notify.app', 'note', 'Hello', 'b']])
    store.getState().dismissAnnouncement('a2')
    expect(store.getState().alerts.important).toEqual([])
  })

  it('a version below the minimum', () => {
    const { store } = setup(true)
    store.getState().liveUnsupported({ current: '2.15.0', minVersion: '2.16.0' })
    expect(store.getState().alerts.unsupported?.minVersion).toBe('2.16.0')
  })
})
