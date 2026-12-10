import { describe, expect, it } from 'vitest'
import {
  chatPlace,
  dueSnoozes,
  groupChats,
  isWakeChange,
  snoozeChoices,
  snoozedUntil,
  wakeLabel,
  wakePatch
} from '../../src/renderer/lib/snooze'
import { paneSchema } from '../../src/shared/schema'
import type { PaneStatus } from '../../src/shared/types'

/** Local wall-clock time, as the user's clock shows it. */
const at = (s: string): number => new Date(s).getTime()
const iso = (s: string): string => new Date(s).toISOString()

describe('snooze presets (local wall clock)', () => {
  it('a Wednesday afternoon: an hour, this evening 18:00, tomorrow 09:00, Monday 09:00', () => {
    const now = at('2026-12-09T14:20:00') // Wednesday
    const c = snoozeChoices(now)
    expect(c.map((x) => x.id)).toEqual(['1h', '18:00', 'tomorrow 09:00', 'mon 09:00'])
    expect(c.map((x) => x.label)).toEqual(['1 hour', 'This evening', 'Tomorrow', 'Next week'])
    expect(c[0]!.at).toBe(now + 3_600_000)
    expect(c[1]!.at).toBe(at('2026-12-09T18:00:00'))
    expect(c[2]!.at).toBe(at('2026-12-10T09:00:00'))
    expect(c[3]!.at).toBe(at('2026-12-14T09:00:00'))
  })

  it('no "this evening" once 18:00 has passed; a Monday goes to the next Monday', () => {
    const c = snoozeChoices(at('2026-12-14T18:00:00')) // Monday, 18:00 sharp
    expect(c.map((x) => x.id)).toEqual(['1h', 'tomorrow 09:00', 'mon 09:00'])
    expect(c.find((x) => x.id === 'mon 09:00')!.at).toBe(at('2026-12-21T09:00:00'))
  })

  it('a Sunday: next week is tomorrow morning; month and year ends roll over', () => {
    const sun = snoozeChoices(at('2026-12-27T10:00:00'))
    expect(sun.find((x) => x.id === 'mon 09:00')!.at).toBe(at('2026-12-28T09:00:00'))
    const nye = snoozeChoices(at('2026-12-31T23:30:00'))
    expect(nye.find((x) => x.id === 'tomorrow 09:00')!.at).toBe(at('2027-01-01T09:00:00'))
  })

  it('says a wake time briefly: time, Tomorrow, weekday, then the date', () => {
    const now = at('2026-12-09T14:20:00')
    expect(wakeLabel(at('2026-12-09T18:00:00'), now)).toBe('18:00')
    expect(wakeLabel(at('2026-12-10T09:00:00'), now)).toBe('Tomorrow 09:00')
    expect(wakeLabel(at('2026-12-14T09:00:00'), now)).toBe('Mon 09:00')
    expect(wakeLabel(at('2026-12-21T09:00:00'), now)).toBe('21 Dec 09:00')
  })
})

describe('where a chat is listed', () => {
  const now = at('2026-12-09T14:20:00')
  const pane = (id: string, settled = false, until: string | null = null) => ({
    id,
    settled,
    snoozeUntil: until ? iso(until) : null
  })

  it('snoozed until its time, settled until it is woken, never hidden while it needs you', () => {
    expect(chatPlace(pane('a'), 'idle', now)).toBe('main')
    expect(chatPlace(pane('a', true), 'idle', now)).toBe('settled')
    expect(chatPlace(pane('a', false, '2026-12-09T18:00:00'), 'idle', now)).toBe('snoozed')
    // A passed snooze is over even before the ticker clears it.
    expect(chatPlace(pane('a', false, '2026-12-09T14:00:00'), 'idle', now)).toBe('main')
    expect(chatPlace(pane('a', true, '2026-12-09T14:00:00'), null, now)).toBe('settled')
    for (const st of ['approval', 'login'] as PaneStatus[]) {
      expect(chatPlace(pane('a', true), st, now)).toBe('main')
      expect(chatPlace(pane('a', false, '2026-12-09T18:00:00'), st, now)).toBe('main')
    }
    // Settled and still working: hidden all the same (settling never stops it).
    expect(chatPlace(pane('a', true), 'running', now)).toBe('settled')
  })

  it('groups a project in order, the snooze that wakes first on top', () => {
    const panes = [
      pane('late', false, '2026-12-14T09:00:00'),
      pane('main1'),
      pane('done', true),
      pane('soon', false, '2026-12-09T18:00:00'),
      pane('ask', true)
    ]
    const status: Record<string, PaneStatus> = { ask: 'approval' }
    const g = groupChats(panes, (id) => status[id], now)
    expect(g.main.map((p) => p.id)).toEqual(['main1', 'ask'])
    expect(g.settled.map((p) => p.id)).toEqual(['done'])
    expect(g.snoozed.map((p) => p.id)).toEqual(['soon', 'late'])
  })

  it('wakes on a new turn or a question, not on start-up or background work', () => {
    expect(isWakeChange('idle', 'running')).toBe(true)
    expect(isWakeChange('done', 'running')).toBe(true)
    expect(isWakeChange('running', 'approval')).toBe(true)
    expect(isWakeChange('idle', 'login')).toBe(true)
    expect(isWakeChange('starting', 'running')).toBe(false)
    expect(isWakeChange('background', 'running')).toBe(false)
    expect(isWakeChange('running', 'idle')).toBe(false)
    expect(isWakeChange('running', 'running')).toBe(false)
    expect(wakePatch({ settled: true, snoozeUntil: null })).toEqual({
      settled: false,
      snoozeUntil: null
    })
    expect(wakePatch({ settled: false, snoozeUntil: null })).toBeNull()
  })

  it('finds snoozes that ran out (and unreadable ones) for the ticker to clear', () => {
    const panes = [
      pane('past', false, '2026-12-09T14:00:00'),
      pane('future', false, '2026-12-09T18:00:00'),
      pane('none'),
      { id: 'bad', snoozeUntil: 'soon' }
    ]
    expect(dueSnoozes(panes, now)).toEqual(['past', 'bad'])
    expect(snoozedUntil({ snoozeUntil: 'soon' })).toBeNull()
  })

  it('a pane saved without the fields reads as listed; a bad wake time is dropped', () => {
    const base = { id: 'p1', accountId: 'a1', cwd: '~' }
    expect(paneSchema.parse(base)).toMatchObject({ settled: false, snoozeUntil: null })
    const ok = iso('2026-12-10T09:00:00')
    expect(paneSchema.parse({ ...base, settled: true, snoozeUntil: ok })).toMatchObject({
      settled: true,
      snoozeUntil: ok
    })
    expect(
      paneSchema.parse({ ...base, settled: 'yes', snoozeUntil: '2026-12-10T09:00:00+07:00' })
    ).toMatchObject({ settled: false, snoozeUntil: null })
  })
})
