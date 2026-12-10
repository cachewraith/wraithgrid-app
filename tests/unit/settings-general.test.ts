import { describe, expect, it } from 'vitest'
import { DEFAULT_PREFS, PREFS } from '@shared/prefs'
import { MONO_FONTS, contrastVars, styleOverrides } from '@shared/themes'
import { fmtWhen } from '@shared/schedule'
import type { Pane, PaneStatus, Workspace } from '@shared/types'
import { clockOpts, clockTime, hhmm, messageTime } from '../../src/renderer/lib/time'
import {
  isWorkingStatus,
  orderChats,
  orderProjects,
  projectActivity,
  workingChats
} from '../../src/renderer/lib/side-order'
import { mayToast } from '../../src/renderer/lib/notify-rules'
import { isQuitKey, quitPress, QUIT_DOUBLE_MS } from '../../src/renderer/lib/quit-key'
import { enterSends } from '../../src/renderer/lib/send-key'
import { slashMenuItems, type SlashItem } from '../../src/renderer/lib/slash'
import { heard, titleWithState } from '../../src/renderer/lib/chat-announce'
import type { ChatItem } from '../../src/renderer/lib/chat-thread'
import { shownPct } from '../../src/renderer/lib/usage-format'

// The options of Settings → General, Appearance and Chat added together.

describe('the options table', () => {
  it('every default keeps how the app looked and behaved', () => {
    expect(DEFAULT_PREFS).toMatchObject({
      inAppToasts: false,
      projectOrder: 'manual',
      chatOrder: 'recent',
      workingSection: false,
      quitKey: 'direct',
      confirmDeleteChat: true,
      usageShows: 'used',
      clock: 'locale',
      contrast: 100,
      chatWidth: 'comfortable',
      effortDisplay: 'label',
      codeFont: 'theme',
      codeTextSize: 0,
      fontSmoothing: true,
      sendWith: 'enter',
      slashSkills: true,
      chatToolCalls: 'all',
      announce: 'status',
      titleStatus: false
    })
  })

  it('the code fonts are the mono fonts a theme can name', () => {
    expect(PREFS.codeFont.of).toEqual(['theme', ...Object.keys(MONO_FONTS)])
  })
})

describe('clock', () => {
  const at = new Date(2026, 11, 10, 15, 7)
  it('locale leaves each label as it was', () => {
    expect(clockOpts({ hour: '2-digit', hourCycle: 'h23' }, 'locale')).toEqual({
      hour: '2-digit',
      hourCycle: 'h23'
    })
    expect(hhmm(new Date(2026, 0, 1, 9, 5), 'locale')).toBe('09:05')
    expect(fmtWhen(at.getTime(), at.getTime())).toBe('15:07')
  })
  it('12h and 24h decide over the label own hour cycle', () => {
    expect(clockOpts({ hourCycle: 'h23' }, '12h')).toEqual({ hour12: true })
    expect(clockTime(at, { hourCycle: 'h23' }, '12h', 'en-US')).toMatch(/03:07\s?PM/)
    expect(clockTime(at, {}, '24h', 'en-US')).toBe('15:07')
    expect(fmtWhen(at.getTime(), at.getTime(), (d) => hhmm(d, '12h'))).toMatch(/PM/)
    expect(messageTime(at.getTime(), at.getTime(), '24h')).not.toMatch(/PM/)
  })
})

describe('contrast and code', () => {
  const own = { '--mu': '#888888', '--fa': '#666666', '--line': '#333333', '--line2': '#444444' }
  it('100 is the theme itself', () => {
    expect(contrastVars(own, 100)).toEqual({})
  })
  it('above 100 goes toward the text, below toward the background; lines half as far', () => {
    expect(contrastVars(own, 150)).toEqual({
      '--mu': 'color-mix(in srgb, var(--tx) 50%, #888888)',
      '--fa': 'color-mix(in srgb, var(--tx) 50%, #666666)',
      '--line': 'color-mix(in srgb, var(--tx) 25%, #333333)',
      '--line2': 'color-mix(in srgb, var(--tx) 25%, #444444)'
    })
    expect(contrastVars(own, 50)['--mu']).toBe('color-mix(in srgb, var(--bg) 50%, #888888)')
  })
  it('code font and size are set only when chosen', () => {
    expect(styleOverrides(DEFAULT_PREFS)).toEqual({})
    expect(styleOverrides({ ...DEFAULT_PREFS, codeFont: 'Fira Code', codeTextSize: 14 })).toEqual({
      '--font-code': MONO_FONTS['Fira Code'],
      '--code-size': '14px'
    })
  })
})

describe('sidebar order and the Working section', () => {
  const pane = (id: string, shell = false): Pane => ({ id, shell }) as unknown as Pane
  const ws = (id: string, panes: string[], over: object = {}): Workspace =>
    ({ id, panes: panes.map((p) => pane(p)), history: [], ...over }) as unknown as Workspace
  const at: Record<string, number> = { a1: 50, b1: 300, c1: 100 }
  const activeAt = (id: string): number | undefined => at[id]

  it('manual keeps the arranged order', () => {
    const list = [ws('a', ['a1']), ws('b', ['b1'])]
    expect(orderProjects(list, 'manual', activeAt)).toBe(list)
  })
  it('recent: latest chat activity first, History counts, ties as arranged', () => {
    const list = [
      ws('a', ['a1']),
      ws('b', ['b1']),
      ws('c', [], { history: [{ closedAt: 200 }] }),
      ws('d', []),
      ws('e', [])
    ]
    expect(projectActivity(list[2]!, activeAt)).toBe(200)
    expect(orderProjects(list, 'recent', activeAt).map((w) => w.id)).toEqual([
      'b',
      'c',
      'a',
      'd',
      'e'
    ])
  })
  it('created: oldest first; ones from before creation times were kept first, as arranged', () => {
    const list = [ws('a', [], { createdAt: 30 }), ws('b', []), ws('c', [], { createdAt: 10 })]
    expect(orderProjects(list, 'created', activeAt).map((w) => w.id)).toEqual(['b', 'c', 'a'])
  })
  it('chats: recent puts the latest first, created keeps their order', () => {
    const panes = [pane('x'), pane('c1'), pane('b1')]
    expect(orderChats(panes, 'recent', activeAt).map((p) => p.id)).toEqual(['b1', 'c1', 'x'])
    expect(orderChats(panes, 'created', activeAt).map((p) => p.id)).toEqual(['x', 'c1', 'b1'])
  })
  it('working: busy or waiting for approval, no plain shells', () => {
    const st: Record<string, PaneStatus> = {
      a1: 'running',
      a2: 'approval',
      b1: 'idle',
      b2: 'background',
      s: 'running'
    }
    const list = [
      ws('a', ['a1', 'a2']),
      { ...ws('b', ['b1', 'b2']), panes: [pane('b1'), pane('b2'), pane('s', true)] }
    ]
    expect(workingChats(list, (id) => st[id]).map(({ pane: p, ws: w }) => [w.id, p.id])).toEqual([
      ['a', 'a1'],
      ['a', 'a2'],
      ['b', 'b2']
    ])
    expect(isWorkingStatus('login')).toBe(false)
  })
})

describe('in-app notes', () => {
  const at = new Date(2026, 11, 10, 12, 0)
  const on = { notifyPanes: false, prefs: { ...DEFAULT_PREFS, inAppToasts: true } }
  it('only when asked for, with the window in front, for done, approval and limits', () => {
    expect(mayToast('finished', on, at, true)).toBe(true)
    expect(mayToast('limit', on, at, true)).toBe(true)
    expect(mayToast('login', on, at, true)).toBe(false)
    expect(mayToast('finished', on, at, false)).toBe(false)
    expect(mayToast('finished', { ...on, prefs: DEFAULT_PREFS }, at, true)).toBe(false)
  })
  it('follows the kind switches and quiet hours, not "background only"', () => {
    const p = { ...on.prefs, notifyBackgroundOnly: true }
    expect(mayToast('approval', { ...on, prefs: p }, at, true)).toBe(true)
    expect(mayToast('finished', { ...on, prefs: { ...p, notifyFinished: false } }, at, true)).toBe(
      false
    )
    const quiet = { ...p, quietHours: 'on' as const, quietFrom: '11:00', quietTo: '13:00' }
    expect(mayToast('finished', { ...on, prefs: quiet }, at, true)).toBe(false)
    expect(mayToast('approval', { ...on, prefs: quiet }, at, true)).toBe(true)
  })
})

describe('quit key', () => {
  const key = (over: object = {}) => ({
    code: 'KeyQ',
    ctrlKey: true,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    ...over
  })
  it('Ctrl+Q outside a terminal, ⌘Q anywhere on a Mac', () => {
    expect(isQuitKey(key(), 'chat', false)).toBe(true)
    expect(isQuitKey(key(), 'terminal', false)).toBe(false)
    expect(isQuitKey(key({ shiftKey: true }), 'other', false)).toBe(false)
    expect(isQuitKey(key({ ctrlKey: false, metaKey: true }), 'terminal', true)).toBe(true)
    expect(isQuitKey(key(), 'other', true)).toBe(false)
  })
  it('direct quits; double needs a second press in time; hold waits', () => {
    expect(quitPress('direct', null, 0)).toEqual({ quit: true, armedAt: null })
    expect(quitPress('double', null, 100)).toEqual({ quit: false, armedAt: 100 })
    expect(quitPress('double', 100, 100 + QUIT_DOUBLE_MS)).toEqual({ quit: true, armedAt: null })
    expect(quitPress('double', 100, 101 + QUIT_DOUBLE_MS)).toEqual({
      quit: false,
      armedAt: 101 + QUIT_DOUBLE_MS
    })
    expect(quitPress('hold', null, 5)).toEqual({ quit: false, armedAt: 5 })
  })
})

describe('send with', () => {
  const plain = { shiftKey: false, ctrlKey: false, metaKey: false }
  const shift = { ...plain, shiftKey: true }
  const ctrl = { ...plain, ctrlKey: true }
  it('enter and ctrl-enter as before', () => {
    expect([enterSends('enter', plain, ''), enterSends('enter', shift, '')]).toEqual([true, false])
    expect([enterSends('ctrl-enter', plain, ''), enterSends('ctrl-enter', ctrl, '')]).toEqual([
      false,
      true
    ])
  })
  it('multiline: Enter sends one line; past that only Ctrl/⌘+Enter', () => {
    expect(enterSends('ctrl-enter-multiline', plain, 'one line')).toBe(true)
    expect(enterSends('ctrl-enter-multiline', shift, 'one line')).toBe(false)
    expect(enterSends('ctrl-enter-multiline', plain, 'two\nlines')).toBe(false)
    expect(enterSends('ctrl-enter-multiline', ctrl, 'two\nlines')).toBe(true)
    expect(enterSends('ctrl-enter-multiline', { ...plain, metaKey: true }, 'a\nb')).toBe(true)
  })
})

describe('skills in the / menu', () => {
  const item = (
    name: string,
    group: SlashItem['group'],
    sigil: SlashItem['sigil'] = '/'
  ): SlashItem => ({
    name,
    group,
    sigil,
    description: '',
    argumentHint: '',
    aliases: [],
    source: null
  })
  const items: SlashItem[] = [
    item('new', 'app'),
    item('review', 'skill'),
    item('pdf', 'skill', '$'),
    item('compact', 'builtin')
  ]
  it('off leaves our commands and the built-in ones', () => {
    expect(slashMenuItems(items, true)).toBe(items)
    expect(slashMenuItems(items, false).map((i) => i.name)).toEqual(['new', 'compact'])
  })
})

describe('read out and the window title', () => {
  const idle = { busy: false, asking: false }
  const busy = { busy: true, asking: false }
  const answer = (id: string, text: string): ChatItem => ({ kind: 'assistant', id, text })
  const step: ChatItem = {
    kind: 'tool',
    id: 't',
    name: 'Bash',
    toolKind: 'shell',
    subtitle: 'npm test',
    preview: { type: 'code', text: 'npm test' },
    output: null,
    isError: false,
    approval: null
  }
  it('status: working, approval, done', () => {
    expect(heard(idle, busy, [], 0, 'status', '/p', '/h').say).toEqual(['Working'])
    expect(heard(busy, { busy: true, asking: true }, [], 0, 'status', '/p', '/h').say).toEqual([
      'Needs approval'
    ])
    const end = heard(busy, idle, [answer('a', 'Hi')], 0, 'status', '/p', '/h')
    expect(end).toEqual({ say: ['Done'], from: 1 })
  })
  it('messages: an answer once it is finished, its start only', () => {
    const items = [answer('a', `**Fixed** it. ${'x'.repeat(400)}`)]
    const still = heard(busy, busy, items, 0, 'messages', '/p', '/h')
    expect(still).toEqual({ say: [], from: 0 })
    const done = heard(busy, idle, items, 0, 'messages', '/p', '/h')
    expect(done.say[0]!.startsWith('Fixed it.')).toBe(true)
    expect(done.say[0]!.length).toBeLessThanOrEqual(200)
    expect(done.say[1]).toBe('Done')
  })
  it('everything: also each step as it starts, once', () => {
    const first = heard(busy, busy, [step], 0, 'everything', '/p', '/h')
    expect(first).toEqual({ say: ['Ran npm test'], from: 1 })
    expect(heard(busy, busy, [step], first.from, 'everything', '/p', '/h').say).toEqual([])
    expect(heard(busy, busy, [step], 0, 'messages', '/p', '/h').say).toEqual([])
  })
  it('the title starts with the focused chat state', () => {
    expect(titleWithState('Wraithgrid — app', 'running')).toBe('● Working — Wraithgrid — app')
    expect(titleWithState('Wraithgrid — app', 'approval')).toBe('Approval — Wraithgrid — app')
    expect(titleWithState('Wraithgrid — app', 'idle')).toBe('Wraithgrid — app')
    expect(titleWithState('Wraithgrid — app', null)).toBe('Wraithgrid — app')
  })
})

describe('usage shows', () => {
  it('used as it was, or what is left', () => {
    expect(shownPct(42, 'used')).toBe(42)
    expect(shownPct(42, 'left')).toBe(58)
    expect(shownPct(130, 'left')).toBe(0)
  })
})
