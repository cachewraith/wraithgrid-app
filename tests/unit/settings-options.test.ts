import { describe, expect, it } from 'vitest'
import { DEFAULT_PREFS } from '@shared/prefs'
import { defaultConfig } from '@shared/schema'
import { nextAccount } from '../../src/renderer/lib/auto-switch'
import { crossedLimit, isQuiet, mayNotify, maySound } from '../../src/renderer/lib/notify-rules'
import { PATTERNS, playSound } from '../../src/renderer/lib/sounds'
import {
  exportSettings,
  importSettings,
  resetSettings
} from '../../src/renderer/lib/settings-backup'
import {
  FILE_BYTES,
  fileName,
  fileProblem,
  keepDraft,
  takeDraft
} from '../../src/renderer/lib/feedback'
import { clampCrop, photoProblem } from '../../src/renderer/lib/photo-crop'
import { buildPreset, detectPreset } from '../../src/renderer/layout/presets'

const at = (h: number, m = 0): Date => new Date(2026, 10, 30, h, m)

describe('notifications (#174)', () => {
  const p = { ...DEFAULT_PREFS, quietHours: 'on' as const }
  it('quiet hours may cross midnight', () => {
    expect([21, 22, 3, 7].map((h) => isQuiet(p, at(h)))).toEqual([false, true, true, false])
    const day = { ...p, quietFrom: '09:00', quietTo: '17:30' }
    expect([8, 9, 17, 18].map((h) => isQuiet(day, at(h)))).toEqual([false, true, true, false])
    expect(isQuiet({ ...p, quietFrom: '25:00' }, at(23))).toBe(false)
    expect(isQuiet({ ...p, quietHours: 'off' }, at(23))).toBe(false)
  })
  it('each kind has its switch; approvals come through quiet hours, not the main switch', () => {
    const s = { notifyPanes: true, prefs: p }
    expect(mayNotify('finished', s, at(23), false)).toBe(false)
    expect(mayNotify('approval', s, at(23), false)).toBe(true)
    expect(mayNotify('approval', { ...s, notifyPanes: false }, at(12), false)).toBe(false)
    const off = { ...s, prefs: { ...p, notifyFinished: false, notifyBackgroundOnly: true } }
    expect(mayNotify('finished', off, at(12), false)).toBe(false)
    expect(mayNotify('approval', off, at(12), true)).toBe(false)
  })
  it('the sound plays with the window in front; background only is for the popup (#193)', () => {
    const s = { notifyPanes: true, prefs: { ...DEFAULT_PREFS, notifyBackgroundOnly: true } }
    expect(mayNotify('finished', s, at(12), true)).toBe(false)
    expect(maySound('finished', s, at(12))).toBe(true)
    expect(maySound('limit', s, at(12))).toBe(true)
    // Quiet hours, the per-kind switches and the main switch still hold the sound too.
    const quiet = { ...s, prefs: { ...s.prefs, quietHours: 'on' as const } }
    expect(maySound('finished', quiet, at(23))).toBe(false)
    expect(maySound('approval', quiet, at(23))).toBe(true)
    expect(
      maySound('finished', { ...s, prefs: { ...s.prefs, notifyFinished: false } }, at(12))
    ).toBe(false)
    expect(maySound('finished', { ...s, notifyPanes: false }, at(12))).toBe(false)
  })
  it('Warm at 60% is the default sound, with a version per event (#193)', () => {
    expect(DEFAULT_PREFS.notifySound).toBe('warm')
    expect(DEFAULT_PREFS.notifyVolume).toBe(60)
    expect(PATTERNS.done.map(([st]) => st)).toEqual([0, 7])
    expect(PATTERNS.ask.map(([st]) => st)).toEqual([5, 5])
    expect(PATTERNS.limit.map(([st]) => st)).toEqual([0, -5])
    // No AudioContext here: nothing plays and nothing throws.
    expect(() => playSound('warm', 'ask', 60)).not.toThrow()
  })
  it('warns once, when a limit is crossed', () => {
    expect(crossedLimit(79, 80, 80)).toBe(true)
    expect(crossedLimit(80, 85, 80)).toBe(false)
    expect(crossedLimit(10, 95, 0)).toBe(false)
  })
})

describe('switch order', () => {
  it('follows the list, or the most room', () => {
    const acc = (id: string) => ({
      id,
      name: id,
      cli: 'claude' as const,
      configDir: '~/x',
      color: '#fff',
      signedIn: true,
      imported: false,
      icon: '',
      folderId: null
    })
    const accounts = [acc('a'), acc('b'), acc('c')] as unknown as ReturnType<
      typeof defaultConfig
    >['accounts']
    const use = (u: number) => ({
      fiveHour: { utilization: u, resetsAt: 2e12 },
      sevenDay: null,
      at: 1
    })
    const limits = { a: use(1), b: use(0.6), c: use(0.1) } as never
    expect(nextAccount(accounts, accounts[0]!, limits, 1, 95)?.id).toBe('b')
    expect(nextAccount(accounts, accounts[0]!, limits, 1, 95, 'room')?.id).toBe('c')
  })
})

describe('settings as a file', () => {
  const s = defaultConfig().settings
  it('round-trips looks and options, never paths, binaries or permissions', () => {
    const mine = {
      ...s,
      accent: 'teal' as const,
      shellPath: '/bin/evil',
      chatMode: 'auto' as const,
      cliAccess: true,
      prefs: { ...s.prefs, paneStyle: 'cards' as const }
    }
    const text = exportSettings(mine)
    expect(text).not.toMatch(/evil|"cliAccess"|"chatMode"|"defaultAccountId"|"modDirs"/)
    const r = importSettings(text, s)
    expect(r.ok && r.settings).toMatchObject({ accent: 'teal', shellPath: '', cliAccess: false })
    expect(r.ok && r.settings.prefs.paneStyle).toBe('cards')
  })
  it('a crafted file cannot set a path or a permission', () => {
    const text = JSON.stringify({
      wraithgridSettings: 1,
      settings: {
        shellPath: '/tmp/x',
        cliPaths: { codex: '/tmp/x' },
        cliAccess: true,
        modDirs: ['/x'],
        prefs: { worktreeFolder: '/tmp/x', openAtLogin: true, paneStyle: 'cards' }
      }
    })
    const r = importSettings(text, s)
    expect(r.ok && r.settings).toMatchObject({
      shellPath: '',
      cliPaths: {},
      cliAccess: false,
      modDirs: [],
      prefs: { worktreeFolder: '', openAtLogin: false, paneStyle: 'cards' }
    })
  })
  it('refuses other files', () => {
    for (const t of ['', '[]', '{}', '{"settings":{}}', '{"wraithgridSettings":1}'])
      expect(importSettings(t, s).ok).toBe(false)
  })
  it('reset keeps paths and permissions', () => {
    const r = resetSettings({ ...s, shellPath: '/bin/zsh', accent: 'rose', cliAccess: true })
    expect(r).toMatchObject({ shellPath: '/bin/zsh', accent: 'theme', cliAccess: true })
  })
})

describe('feedback files', () => {
  it('names pasted pictures, and says why a file is refused', () => {
    expect(fileName('image.png', 'image/png', ['screenshot-1.png'])).toBe('screenshot-2.png')
    expect(fileName('', 'image/jpeg', [])).toBe('screenshot-1.jpg')
    expect(fileName('a.log', 'text/plain', [])).toBe('a.log')
    expect(fileProblem('x.svg', 10, 0)).toContain('not a supported type')
    expect(fileProblem('x.exe', 10, 0)).toContain('not a supported type')
    expect(fileProblem('x.zip', FILE_BYTES + 1, 0)).toContain('5 MB')
    expect(fileProblem('x.txt', 0, 0)).toContain('empty')
    expect(fileProblem('x.txt', 1, 5)).toContain('up to 5')
    expect(fileProblem('x.PNG', FILE_BYTES, 4)).toBeNull()
  })
  it('keeps a draft until it is sent', () => {
    keepDraft({ ...takeDraft(), title: 'Half' })
    expect(takeDraft().title).toBe('Half')
    keepDraft(null)
    expect(takeDraft().title).toBe('')
  })
})

describe('profile picture', () => {
  it('always covers its frame', () => {
    expect(clampCrop({ zoom: 1, x: 3, y: 3 }, 900, 600)).toEqual({ zoom: 1, x: 0.25, y: 0 })
    expect(clampCrop({ zoom: 9, x: 0, y: -9 }, 500, 500)).toEqual({ zoom: 4, x: 0, y: -1.5 })
  })
  it('takes PNG, JPEG and WebP up to 5 MB', () => {
    expect(photoProblem('image/webp', 100)).toBeNull()
    expect(photoProblem('image/svg+xml', 100)).toContain('not a PNG')
    expect(photoProblem('image/png', 6 * 1024 * 1024)).toContain('6.0 MB')
  })
})

describe('layout presets', () => {
  it('3×2 is built and recognised', () => {
    let n = 0
    const six = buildPreset('6', ['a', 'b', 'c', 'd', 'e', 'f'], () => `s${++n}`)
    expect(detectPreset(six)).toBe('6')
    expect(detectPreset(buildPreset('4', ['a'], () => `s${++n}`))).toBe('4')
  })
})
