// Settings options of Git and worktrees, Chats, Voice, Background activity and Agent CLIs:
// their pure rules (snooze presets, auto-settle, at the limit, poll pace, CLI arguments, filler
// words, diff colors, worktree cleanup candidates).
import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { DEFAULT_PREFS } from '@shared/prefs'
import { activityInterval, activityPaused } from '@shared/background-activity'
import { CLI_ARGS_PREF, extraArgs, splitArgs, type ArgsCli } from '@shared/cli-args'
import type { AccountLimits } from '@shared/usage'
import type { Pane, PaneStatus, Workspace } from '@shared/types'
import {
  DEFAULT_SNOOZE_PRESETS,
  autoSettleIds,
  parseSnoozePresets,
  snoozeChoices
} from '../../src/renderer/lib/snooze'
import { atLimitPlan, dueResumes, limitResetAt } from '../../src/renderer/lib/at-limit'
import { dropFillers } from '../../src/renderer/lib/voice'
import { diffColorVars } from '../../src/renderer/lib/diff-colors'
import { fileStartsOpen } from '../../src/renderer/lib/diff'
import { cleanupCandidates, cleanupNotice } from '../../src/renderer/lib/worktree-cleanup'
import { SpeechPlayer, pickVoice } from '../../src/renderer/lib/speech-player'

const at = (s: string): number => new Date(s).getTime()
const DAY = 86_400_000

describe('snooze presets', () => {
  it('the default text is the menu as it always was', () => {
    expect(DEFAULT_SNOOZE_PRESETS).toBe(DEFAULT_PREFS.snoozePresets)
    const now = at('2026-12-09T14:20:00') // Wednesday
    expect(snoozeChoices(now).map((c) => [c.label, c.at])).toEqual([
      ['1 hour', now + 3_600_000],
      ['This evening', at('2026-12-09T18:00:00')],
      ['Tomorrow', at('2026-12-10T09:00:00')],
      ['Next week', at('2026-12-14T09:00:00')]
    ])
  })

  it('reads minutes, hours, today, tomorrow and weekdays; drops the rest', () => {
    const r = parseSnoozePresets(
      '30m, 2h,  13:30 , Tomorrow 8:05, fri 17:00, soon, 25:00, 0m, 9999h'
    )
    expect(r.presets.map((p) => p.id)).toEqual(['30m', '2h', '13:30', 'tomorrow 8:05', 'fri 17:00'])
    expect(r.ignored).toEqual(['soon', '25:00', '0m', '9999h'])
    const now = at('2026-12-11T10:00:00') // Friday
    const c = snoozeChoices(now, '30m, 2h, 13:30, 08:00, tomorrow 8:05, fri 17:00, mon 09:00')
    expect(c.map((x) => x.label)).toEqual([
      '30 minutes',
      '2 hours',
      'This afternoon',
      'Tomorrow',
      'Friday',
      'Next week'
    ])
    // 08:00 has passed today: left out. Friday's "fri" is next Friday, never today.
    expect(c.find((x) => x.id === 'fri 17:00')!.at).toBe(at('2026-12-18T17:00:00'))
    expect(c.find((x) => x.id === 'tomorrow 8:05')!.at).toBe(at('2026-12-12T08:05:00'))
  })

  it('keeps 8 at most', () => {
    const r = parseSnoozePresets(Array.from({ length: 10 }, (_, i) => `${i + 1}h`).join(','))
    expect(r.presets).toHaveLength(8)
    expect(r.ignored).toEqual(['9h', '10h'])
  })
})

type P = Pick<Pane, 'id' | 'pinned' | 'settled' | 'snoozeUntil' | 'lastTurnAt'>
const chatP = (id: string, over: Partial<P> = {}): P => ({
  id,
  pinned: false,
  settled: false,
  snoozeUntil: null,
  lastTurnAt: 0,
  ...over
})

describe('auto-settle', () => {
  it('settles quiet chats idle past the days, never busy, asking, pinned or hidden ones', () => {
    const now = 40 * DAY
    const status: Record<string, PaneStatus> = {
      run: 'running',
      ask: 'approval',
      bg: 'background',
      login: 'login'
    }
    const panes = [
      chatP('old'),
      chatP('done', { lastTurnAt: now - 4 * DAY }),
      chatP('recent', { lastTurnAt: now - 2 * DAY }),
      chatP('run'),
      chatP('ask'),
      chatP('bg'),
      chatP('login'),
      chatP('pinned', { pinned: true }),
      chatP('settled', { settled: true }),
      chatP('snoozed', { snoozeUntil: '2026-12-10T02:00:00.000Z' }),
      chatP('new', { lastTurnAt: null })
    ]
    expect(autoSettleIds(panes, (id) => status[id], now, 3)).toEqual(['old', 'done'])
    expect(autoSettleIds(panes, (id) => status[id], now, 0)).toEqual([])
  })
})

describe('at the limit with no account to move to', () => {
  const now = 1_000_000
  const lim = (five: number, fiveAt: number, week: number, weekAt: number): AccountLimits => ({
    fiveHour: { utilization: five, resetsAt: fiveAt },
    sevenDay: { utilization: week, resetsAt: weekAt },
    at: now
  })

  it('waits for the latest reset of the full windows', () => {
    expect(limitResetAt(lim(1, now + 10, 0.5, now + 99), now, 95, false)).toBe(now + 10)
    expect(limitResetAt(lim(1, now + 10, 0.97, now + 99), now, 95, false)).toBe(now + 99)
    // A limit error with no window that full: the fullest one's reset.
    expect(limitResetAt(lim(0.4, now + 10, 0.6, now + 99), now, 95, true)).toBe(now + 99)
    expect(limitResetAt(lim(0.4, now + 10, 0.6, now + 99), now, 95, false)).toBeNull()
    expect(limitResetAt(undefined, now, 95, true)).toBeNull()
    // Passed windows read as empty.
    expect(limitResetAt(lim(1, now - 1, 0, now - 1), now, 95, true)).toBeNull()
  })

  it('stops by default; resumes only a cut-off turn; snoozes a chat that cannot go on', () => {
    const r = now + 60_000
    expect(atLimitPlan('stop', r, now, true, true)).toEqual({ kind: 'stop' })
    expect(atLimitPlan('resumeAtReset', r, now, true, false)).toEqual({ kind: 'resume', at: r })
    expect(atLimitPlan('resumeAtReset', r, now, false, true)).toEqual({ kind: 'stop' })
    expect(atLimitPlan('snoozeUntilReset', r, now, false, true)).toEqual({ kind: 'snooze', at: r })
    expect(atLimitPlan('snoozeUntilReset', r, now, false, false)).toEqual({ kind: 'stop' })
    expect(atLimitPlan('resumeAtReset', null, now, true, true)).toEqual({ kind: 'stop' })
    expect(atLimitPlan('resumeAtReset', now, now, true, true)).toEqual({ kind: 'stop' })
    expect(
      dueResumes(
        new Map([
          ['a', now],
          ['b', now + 1]
        ]),
        now
      )
    ).toEqual(['a'])
  })
})

describe('background activity', () => {
  it('balanced is today; performance halves; battery triples and pauses while hidden', () => {
    expect(DEFAULT_PREFS.activity).toBe('balanced')
    expect(activityInterval('balanced', 5000)).toBe(5000)
    expect(activityInterval('performance', 5000)).toBe(2500)
    expect(activityInterval('battery', 120_000)).toBe(360_000)
    expect(activityPaused('battery', true)).toBe(true)
    expect(activityPaused('battery', false)).toBe(false)
    expect(activityPaused('balanced', true)).toBe(false)
  })
})

describe('extra CLI arguments', () => {
  it('the shared cases (same file as the Rust tests)', () => {
    const cases = JSON.parse(
      fs.readFileSync(path.resolve(__dirname, '../fixtures/cli-args-cases.json'), 'utf8')
    ) as {
      cli: ArgsCli
      text: string
      windows: boolean
      args: string[]
      dropped: string[]
      error: boolean
    }[]
    for (const c of cases) {
      const r = extraArgs(c.cli, c.text, c.windows)
      if (c.error) expect(r.error, c.text).not.toBeNull()
      else
        expect({ args: r.args, dropped: r.dropped }, c.text).toEqual({
          args: c.args,
          dropped: c.dropped
        })
    }
  })

  it('a line per chat CLI, empty by default, never through a shell', () => {
    for (const k of Object.values(CLI_ARGS_PREF)) expect(DEFAULT_PREFS[k]).toBe('')
    expect(splitArgs('$(rm -rf ~) `x` ; | &')).toEqual({
      ok: true,
      args: ['$(rm', '-rf', '~)', '`x`', ';', '|', '&']
    })
    expect(extraArgs('claude', 'a'.repeat(2000)).dropped).toHaveLength(1)
    expect(
      extraArgs('claude', Array.from({ length: 40 }, (_, i) => `--x${i}`).join(' ')).args
    ).toHaveLength(32)
  })
})

describe('filler words', () => {
  it('drops standalone fillers and tidies the commas around them', () => {
    expect(dropFillers('So, um, we ship it')).toBe('So, we ship it')
    expect(dropFillers('Um, so we ship')).toBe('So we ship')
    expect(dropFillers('I think uh we can')).toBe('I think we can')
    expect(dropFillers('we ship it, uh.')).toBe('we ship it.')
    expect(dropFillers('Erm. Hmm, right')).toBe('Right')
    expect(dropFillers('an umbrella ahead, ah well')).toBe('an umbrella ahead, well')
    expect(dropFillers('Ummm uhh')).toBe('')
    expect(dropFillers('plain text')).toBe('plain text')
  })
})

describe('diff colors and the Changes panel', () => {
  it('red-green is the theme green and red; blue-orange per mode', () => {
    expect(DEFAULT_PREFS.diffColors).toBe('red-green')
    expect(diffColorVars('red-green', 'dark')).toEqual({
      '--dadd': 'var(--ok)',
      '--ddel': 'var(--err)',
      '--dadd-bg': 'var(--addbg)',
      '--ddel-bg': 'var(--delbg)'
    })
    expect(diffColorVars('blue-orange', 'dark')['--dadd']).toBe('#56b4e9')
    expect(diffColorVars('blue-orange', 'light')['--ddel']).toBe('#b35a00')
  })

  it('files open as before unless collapsed', () => {
    expect(DEFAULT_PREFS.diffCollapsed).toBe(false)
    expect(fileStartsOpen('uncommitted', 500, false)).toBe(true)
    expect(fileStartsOpen('source', 30, false)).toBe(true)
    expect(fileStartsOpen('source', 31, false)).toBe(false)
    expect(fileStartsOpen('commit', 1, false)).toBe(true)
    expect(fileStartsOpen('commit', 2, false)).toBe(false)
    for (const l of ['uncommitted', 'source', 'commit'] as const)
      expect(fileStartsOpen(l, 1, true)).toBe(false)
  })
})

describe('idle worktree cleanup', () => {
  const pane = (id: string, cwd: string, over: Partial<Pane> = {}): Pane =>
    ({ id, cwd, settled: true, lastTurnAt: 0, ...over }) as Pane
  const ws = (over: Partial<Workspace>): Workspace =>
    ({ machineId: null, panes: [], history: [], worktreePorts: [], ...over }) as Workspace

  it('offers worktrees whose chats are all closed or settled and idle; off at 0', () => {
    const now = 100 * DAY
    const w = ws({
      worktreePorts: [
        { dir: '~/wt/r/a', port: 3001 },
        { dir: '~/wt/r/b', port: 3002 },
        { dir: '~/wt/r/c', port: 3003 },
        { dir: '~/wt/r/d', port: 3004 },
        { dir: '~/wt/r/e', port: 3005 }
      ],
      panes: [
        pane('p1', '~/wt/r/b', { settled: false }),
        pane('p2', '~/wt/r/c'),
        pane('p3', '~/wt/r/d', { lastTurnAt: now - DAY }),
        pane('p4', '~/wt/r/e')
      ],
      history: [{ pane: pane('h1', '~/wt/r/a'), closedAt: now - 2 * DAY }]
    })
    const status = (id: string): PaneStatus | null => (id === 'p4' ? 'running' : 'idle')
    expect(cleanupCandidates([w], status, now, 7)).toEqual(['~/wt/r/c'])
    expect(cleanupCandidates([w], status, now + 30 * DAY, 7)).toEqual([
      '~/wt/r/a',
      '~/wt/r/c',
      '~/wt/r/d'
    ])
    expect(cleanupCandidates([w], status, now, 0)).toEqual([])
    // A project on another machine: its folders are never offered here.
    expect(cleanupCandidates([{ ...w, machineId: 'm1' }], status, now + 30 * DAY, 7)).toEqual([])
    expect(cleanupNotice(['~/wt/r/feat-a', '/x/feat-b/'])).toBe(
      'Cleaned up 2 idle worktrees: feat-a, feat-b'
    )
  })
})

describe('read aloud speed and voice', () => {
  it('sets the chosen voice and speed on each piece; the usual ones change nothing', () => {
    const voices = [{ name: 'Alice' }, { name: 'Bob' }] as SpeechSynthesisVoice[]
    expect(pickVoice(voices, 'Bob')).toBe(voices[1])
    expect(pickVoice(voices, '')).toBeNull()
    expect(pickVoice(voices, 'Gone')).toBeNull()
    const made: { rate?: number; voice?: SpeechSynthesisVoice }[] = []
    const deps = (rate: number, voice: string) => ({
      synth: { getVoices: () => voices, speak: vi.fn(), cancel: vi.fn() },
      utterance: (text: string) => {
        const u = { text } as { text: string; rate?: number; voice?: SpeechSynthesisVoice }
        made.push(u)
        return u as unknown as SpeechSynthesisUtterance
      },
      speak: vi.fn(),
      stopSpeaking: vi.fn(),
      rate,
      voice
    })
    new SpeechPlayer(() => deps(150, 'Bob')).toggle('k', 'Hello.')
    expect(made[0]).toMatchObject({ rate: 1.5, voice: voices[1] })
    new SpeechPlayer(() => deps(100, '')).toggle('k2', 'Hello.')
    expect(made[1]!.rate).toBeUndefined()
    expect(made[1]!.voice).toBeUndefined()
  })
})
