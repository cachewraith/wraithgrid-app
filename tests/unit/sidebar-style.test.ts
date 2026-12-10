import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { DEFAULT_PREFS, parsePrefs } from '@shared/prefs'
import {
  cardDetail,
  cardMeta,
  compactState,
  hoverButtons,
  rowState
} from '../../src/renderer/lib/sidebar-style'
import { knownPrNumber, prNumberOf, rememberPr } from '../../src/renderer/lib/pr-known'

describe('sidebar style option', () => {
  it('defaults to today’s list and keeps only known styles', () => {
    expect(DEFAULT_PREFS.sidebarStyle).toBe('list')
    expect(parsePrefs({ sidebarStyle: 'cards' }).sidebarStyle).toBe('cards')
    expect(parsePrefs({ sidebarStyle: 'compact' }).sidebarStyle).toBe('compact')
    expect(parsePrefs({ sidebarStyle: 'grid' }).sidebarStyle).toBe('list')
  })
})

describe('row states', () => {
  it('names every state that has something to say, with a tone and an icon', () => {
    expect(rowState('running')).toEqual({ word: 'Working', tone: 'working', icon: null })
    expect(rowState('starting')?.word).toBe('Working')
    expect(rowState('background')).toMatchObject({ word: 'Background', tone: 'working' })
    expect(rowState('approval')).toEqual({ word: 'Needs you', tone: 'warn', icon: 'approve' })
    expect(rowState('login')).toEqual({ word: 'Sign in', tone: 'warn', icon: 'login' })
    expect(rowState('done')).toEqual({ word: 'Done', tone: 'done', icon: 'done' })
    expect(rowState('exited', 1)).toEqual({ word: 'Failed', tone: 'bad', icon: 'failed' })
    expect(rowState('exited', null)?.word).toBe('Failed')
    expect(rowState('exited', 0)).toMatchObject({ word: 'Stopped', tone: 'done' })
  })

  it('says nothing for an idle or unknown chat', () => {
    expect(rowState('idle')).toBeNull()
    expect(rowState(null)).toBeNull()
    expect(compactState('idle')).toBeNull()
    expect(compactState('approval')?.word).toBe('Needs you')
  })
})

describe('cards', () => {
  const base = { status: null, branch: null, changed: 0, pr: null }

  it('has no third line when there is nothing to say', () => {
    expect(cardDetail(base)).toBeNull()
    expect(cardDetail({ ...base, status: 'idle', changed: 4 })).toBeNull()
    expect(cardDetail({ ...base, branch: '  ' })).toBeNull()
  })

  it('shows the state, the branch with its changes, and a known pull request', () => {
    expect(cardDetail({ ...base, status: 'running' })).toEqual({
      state: { word: 'Working', tone: 'working', icon: null },
      branch: null,
      changes: null,
      pr: null
    })
    expect(cardDetail({ status: 'idle', branch: 'feat/x', changed: 3, pr: 42 })).toEqual({
      state: null,
      branch: 'feat/x',
      changes: '3 changed',
      pr: '#42'
    })
    expect(cardDetail({ ...base, branch: 'feat/y', pr: 0 })).toMatchObject({
      changes: null,
      pr: null
    })
  })

  it('a clean main or master says nothing; with changes or a pull request it shows', () => {
    expect(cardDetail({ ...base, branch: 'main' })).toBeNull()
    expect(cardDetail({ ...base, branch: 'master', pr: 0 })).toBeNull()
    expect(cardDetail({ ...base, status: 'running', branch: 'main' })?.branch).toBeNull()
    expect(cardDetail({ ...base, branch: 'main', changed: 2 })).toMatchObject({
      branch: 'main',
      changes: '2 changed'
    })
    expect(cardDetail({ ...base, branch: 'main', pr: 7 })?.pr).toBe('#7')
    expect(cardDetail({ ...base, branch: 'develop' })?.branch).toBe('develop')
  })

  it('names the project only where it isn’t obvious (no repeated line inside a project)', () => {
    expect(cardMeta('Shop')).toBe('Shop')
    expect(cardMeta(undefined)).toBeNull()
    expect(cardMeta(' ')).toBeNull()
  })
})

describe('compact hover buttons keep ~60% for the title', () => {
  // 24px indent + 6px dot + 6px gap beside the title (side-styles.css).
  const FIXED = 36

  it('drops buttons as the row narrows', () => {
    expect(hoverButtons(400, FIXED, 3)).toBe(3)
    expect(hoverButtons(285, FIXED, 3)).toBe(3)
    expect(hoverButtons(284, FIXED, 3)).toBe(2)
    expect(hoverButtons(228, FIXED, 3)).toBe(2)
    expect(hoverButtons(227, FIXED, 3)).toBe(1)
    expect(hoverButtons(164, FIXED, 3)).toBe(1)
    expect(hoverButtons(164, FIXED, 2)).toBe(1)
    expect(hoverButtons(300, FIXED, 0)).toBe(0)
  })

  it('the stylesheet uses the same widths, and the title keeps ~60% at the narrowest row', () => {
    const css = fs.readFileSync(
      path.resolve(__dirname, '../../src/renderer/styles/side-styles.css'),
      'utf8'
    )
    expect(css).toContain('@container side-chats (width < 285px)')
    expect(css).toContain('@container side-chats (width < 228px)')
    // Sidebar min 180px minus the list's 8px padding each side: a 164px row, one button.
    const title = 164 - FIXED - 32
    expect(title / 164).toBeGreaterThan(0.58)
  })
})

describe('cards hover buttons keep ~60% of the first line for the title', () => {
  // Card content = card width − 46px (1px borders, 10px padding, 16px mark, 8px gap); a
  // button takes 25px, the last one 21px (side-styles.css).
  const room = (card: number, buttons: number) => {
    const content = card - 46
    return (content - (buttons * 25 - 4)) / content
  }
  const css = fs.readFileSync(
    path.resolve(__dirname, '../../src/renderer/styles/side-styles.css'),
    'utf8'
  )

  it('drops to two buttons below a 224px card and one below 161px', () => {
    expect(css).toContain('@container side-chats (width < 224px)')
    expect(css).toContain('@container side-chats (width < 161px)')
    expect(room(224, 3)).toBeGreaterThanOrEqual(0.6)
    expect(room(223, 3)).toBeLessThan(0.6)
    expect(room(161, 2)).toBeGreaterThanOrEqual(0.6)
    expect(room(160, 2)).toBeLessThan(0.6)
  })

  it('a project card at the narrowest sidebar keeps most of its line with one button', () => {
    // 180px sidebar − 8px padding each side − the 15px hang under the project.
    expect(room(180 - 16 - 15, 1)).toBeGreaterThan(0.75)
  })
})

describe('known pull requests', () => {
  it('reads the number from the link', () => {
    expect(prNumberOf('https://github.com/o/r/pull/42')).toBe(42)
    expect(prNumberOf('https://github.com/o/r/pull/7/files')).toBe(7)
    expect(prNumberOf('https://github.com/o/r/compare/main...x')).toBeNull()
    expect(prNumberOf(undefined)).toBeNull()
  })

  it('remembers one per folder and branch', () => {
    rememberPr('/w', 'feat', 'https://github.com/o/r/pull/9')
    expect(knownPrNumber('/w', 'feat')).toBe(9)
    expect(knownPrNumber('/w', 'main')).toBeNull()
    expect(knownPrNumber('/w', null)).toBeNull()
  })
})
