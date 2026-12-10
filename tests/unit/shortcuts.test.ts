import { afterEach, describe, expect, it } from 'vitest'
import { SHORTCUT_IDS, SHORTCUT_WHENS, type ShortcutWhen } from '@shared/types'
import { defaultConfig, parseConfig, parseShortcutSettings } from '@shared/schema'
import {
  SHORTCUT_HINT,
  bindingFromEvent,
  bindingHint,
  bindingKeys,
  bindingProblem,
  buildKeymap,
  chord,
  chordKeys,
  commandFor,
  defaultKeymap,
  entryFromSetting,
  isCommandKey,
  keyContext,
  matchShortcut,
  parseBinding,
  setShortcutBindings,
  settingFor,
  whensOverlap,
  type KeyContext,
  type KeyLike
} from '../../src/renderer/app/shortcuts'

const key = (k: Partial<KeyLike>): KeyLike => ({
  key: '',
  code: '',
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  metaKey: false,
  ...k
})
const ctrlShift = (code: string, k = ''): KeyLike =>
  key({ code, key: k, ctrlKey: true, shiftKey: true })
const ctrl = (code: string, k = ''): KeyLike => key({ code, key: k, ctrlKey: true })

/** Linux/Windows bindings away from chats and terminals; macOS is tested on its own below. */
const match = (k: KeyLike, ctx: KeyContext = 'other') => matchShortcut(k, ctx, false)
const b = (raw: string) => parseBinding(raw)!

afterEach(() => setShortcutBindings({}, false))

describe('matchShortcut', () => {
  it('maps the default bindings', () => {
    expect(match(ctrlShift('KeyN', 'N'))).toEqual({ type: 'newPane' })
    expect(match(ctrlShift('KeyW', 'W'))).toEqual({ type: 'closePane' })
    expect(match(ctrlShift('KeyZ', 'Z'))).toEqual({ type: 'toggleZoom' })
    expect(match(ctrlShift('Slash', '?'))).toEqual({ type: 'shortcuts' })
    expect(match(ctrlShift('KeyP', 'P'))).toEqual({ type: 'palette' })
    expect(match(ctrlShift('KeyD', 'D'))).toEqual({ type: 'diff' })
    expect(match(ctrlShift('Comma', '<'))).toEqual({ type: 'settings' })
    expect(match(ctrlShift('KeyA', 'A'))).toEqual({ type: 'nextApproval' })
    expect(match(ctrlShift('KeyF', 'F'))).toEqual({ type: 'feedback' })
  })

  it('takes the app shortcuts from a terminal and a chat too (when: always)', () => {
    for (const ctx of ['chat', 'terminal'] as const) {
      expect(match(ctrlShift('KeyN', 'N'), ctx)).toEqual({ type: 'newPane' })
      expect(match(ctrlShift('KeyP', 'P'), ctx)).toEqual({ type: 'palette' })
    }
  })

  it('maps Ctrl+Shift+1..9 to workspace indexes by physical key', () => {
    expect(match(ctrlShift('Digit1', '!'))).toEqual({ type: 'workspace', index: 0 })
    expect(match(ctrlShift('Digit9', '('))).toEqual({ type: 'workspace', index: 8 })
    expect(match(ctrlShift('Digit0', ')'))).toBeNull()
  })

  it('maps Ctrl+Alt+Arrow to focus moves', () => {
    const arrow = (k: string): KeyLike => key({ key: k, code: k, ctrlKey: true, altKey: true })
    expect(match(arrow('ArrowLeft'))).toEqual({ type: 'focus', dir: 'left' })
    expect(match(arrow('ArrowRight'))).toEqual({ type: 'focus', dir: 'right' })
    expect(match(arrow('ArrowUp'))).toEqual({ type: 'focus', dir: 'up' })
    expect(match(arrow('ArrowDown'), 'terminal')).toEqual({ type: 'focus', dir: 'down' })
  })

  it('leaves terminal keys alone', () => {
    const t = (k: KeyLike) => match(k, 'terminal')
    expect(t(ctrl('KeyC', 'c'))).toBeNull() // Ctrl+C
    expect(t(key({ key: 'ArrowUp', code: 'ArrowUp' }))).toBeNull()
    expect(t(key({ key: 'ArrowLeft', code: 'ArrowLeft', ctrlKey: true }))).toBeNull()
    expect(t(ctrlShift('KeyC', 'C'))).toBeNull() // copy is handled by the terminal
    expect(t(ctrlShift('KeyV', 'V'))).toBeNull() // paste too
    expect(t(key({ key: 'Escape', code: 'Escape' }))).toBeNull()
    expect(t(ctrl('KeyN', 'n'))).toBeNull()
    // The chat keys stay with the terminal: find, stash, voice, reply.
    expect(t(ctrl('KeyF', 'f'))).toBeNull()
    expect(t(ctrl('KeyS', 's'))).toBeNull()
    expect(t(ctrlShift('KeyM', 'M'))).toBeNull()
    expect(t(ctrlShift('KeyR', 'R'))).toBeNull()
  })

  it('ignores extra modifiers', () => {
    expect(match(key({ code: 'KeyN', ctrlKey: true, shiftKey: true, altKey: true }))).toBeNull()
    expect(match(key({ code: 'KeyN', ctrlKey: true, shiftKey: true, metaKey: true }))).toBeNull()
    expect(match(key({ key: 'ArrowLeft', ctrlKey: true, altKey: true, shiftKey: true }))).toBeNull()
    expect(match(key({ code: 'F6', ctrlKey: true }))).toBeNull()
  })

  it('maps Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 to font size, leaving Ctrl+_ to the terminal', () => {
    const c = (code: string, k: string, shiftKey = false): KeyLike =>
      key({ code, key: k, ctrlKey: true, shiftKey })
    expect(match(c('Equal', '='))).toEqual({ type: 'uiZoom', delta: 1 })
    expect(match(c('Equal', '+', true))).toEqual({ type: 'uiZoom', delta: 1 })
    expect(match(c('NumpadAdd', '+'))).toEqual({ type: 'uiZoom', delta: 1 })
    expect(match(c('Minus', '-'))).toEqual({ type: 'uiZoom', delta: -1 })
    expect(match(c('Digit0', '0'))).toEqual({ type: 'uiZoom', delta: 0 })
    expect(match(c('Minus', '_', true), 'terminal')).toBeNull()
  })
})

describe('when: where a key works', () => {
  it('runs the chat keys in a chat only, by default', () => {
    expect(match(ctrl('KeyF', 'f'), 'chat')).toEqual({ type: 'find' })
    expect(match(ctrl('KeyF', 'f'), 'other')).toBeNull()
    expect(match(ctrl('KeyS', 's'), 'chat')).toEqual({ type: 'stash' })
    expect(match(ctrlShift('KeyM', 'M'), 'chat')).toEqual({ type: 'voice' })
    expect(match(ctrlShift('KeyM', 'M'), 'other')).toBeNull()
  })

  it('runs reply anywhere but a terminal', () => {
    expect(match(ctrlShift('KeyR', 'R'), 'chat')).toEqual({ type: 'reply' })
    expect(match(ctrlShift('KeyR', 'R'), 'other')).toEqual({ type: 'reply' })
    expect(match(ctrlShift('KeyR', 'R'), 'terminal')).toBeNull()
  })

  it('isCommandKey asks for one command where it was pressed', () => {
    expect(isCommandKey('find', ctrl('KeyF'), 'chat', false)).toBe(true)
    expect(isCommandKey('find', ctrl('KeyF'), 'terminal', false)).toBe(false)
    expect(isCommandKey('find', ctrlShift('KeyF'), 'chat', false)).toBe(false)
    expect(isCommandKey('find', key({ code: 'KeyF', metaKey: true }), 'chat', true)).toBe(true)
    expect(isCommandKey('find', ctrl('KeyF'), 'chat', true)).toBe(false)
    expect(
      isCommandKey('stash', key({ code: 'KeyS', ctrlKey: true, altKey: true }), 'chat', false)
    ).toBe(false)
  })

  it('says which whens can hold for the same key press', () => {
    const yes: [ShortcutWhen, ShortcutWhen][] = [
      ['always', 'chat'],
      ['always', 'terminal'],
      ['always', 'notTerminal'],
      ['chat', 'notTerminal'],
      ['chat', 'chat'],
      ['terminal', 'terminal']
    ]
    const no: [ShortcutWhen, ShortcutWhen][] = [
      ['chat', 'terminal'],
      ['terminal', 'notTerminal']
    ]
    for (const [a, c] of yes)
      expect([a, c, whensOverlap(a, c), whensOverlap(c, a)]).toEqual([a, c, true, true])
    for (const [a, c] of no)
      expect([a, c, whensOverlap(a, c), whensOverlap(c, a)]).toEqual([a, c, false, false])
    for (const w of SHORTCUT_WHENS) expect(whensOverlap(w, w)).toBe(true)
  })

  it('reads the context from the focused element', () => {
    const el = (inside: string[], tagName = 'DIV') => ({
      tagName,
      closest: (sel: string) => (inside.includes(sel) ? {} : null)
    })
    expect(keyContext(el(['.xterm', 'section.pane.is-chat']), true)).toBe('terminal')
    expect(keyContext(el(['section.pane.is-chat']), false)).toBe('chat')
    expect(keyContext(el([]), true)).toBe('other')
    // Nothing focused (a click on transcript text): the focused pane decides.
    expect(keyContext(el([], 'BODY'), true)).toBe('chat')
    expect(keyContext(el([], 'BODY'), false)).toBe('other')
    expect(keyContext(null, true)).toBe('chat')
  })
})

describe('drawer and focus keys', () => {
  it('drawer is Ctrl+` on every platform (⌘` is macOS window cycling) and taken from a terminal', () => {
    const ctrlTick = key({ code: 'Backquote', key: '`', ctrlKey: true })
    expect(match(ctrlTick, 'terminal')).toEqual({ type: 'drawer' })
    expect(matchShortcut(ctrlTick, 'terminal', true)).toEqual({ type: 'drawer' })
    expect(matchShortcut(key({ code: 'Backquote', metaKey: true }), 'other', true)).toBeNull()
    expect(match(ctrlShift('Backquote', '~'))).toBeNull()
    expect(match(key({ code: 'Backquote', key: '`' }))).toBeNull()
    expect(SHORTCUT_HINT.drawer).toMatch(/`$/)
    expect(bindingHint(b('ctrl+Backquote'), true)).toBe('⌃`')
  })

  it('F6 and Shift+F6 cycle focus everywhere, on every platform', () => {
    for (const ctx of ['chat', 'terminal', 'other'] as const) {
      expect(match(key({ code: 'F6', key: 'F6' }), ctx)).toEqual({ type: 'focusNext' })
      expect(match(key({ code: 'F6', key: 'F6', shiftKey: true }), ctx)).toEqual({
        type: 'focusPrev'
      })
      expect(matchShortcut(key({ code: 'F6', key: 'F6' }), ctx, true)).toEqual({
        type: 'focusNext'
      })
    }
    expect(bindingHint(b('shift+F6'), false)).toBe('Shift+F6')
    expect(bindingHint(b('F6'), true)).toBe('F6')
  })
})

describe('macOS bindings', () => {
  const cmd = (k: Partial<KeyLike>): KeyLike => key({ metaKey: true, ...k })
  const mac = (k: KeyLike, ctx: KeyContext = 'other') => matchShortcut(k, ctx, true)

  it('uses Cmd where Linux and Windows use Ctrl', () => {
    expect(mac(cmd({ code: 'KeyN', shiftKey: true }))).toEqual({ type: 'newPane' })
    expect(mac(cmd({ code: 'KeyP', shiftKey: true }))).toEqual({ type: 'palette' })
    expect(mac(cmd({ code: 'KeyF' }), 'chat')).toEqual({ type: 'find' })
    expect(mac(cmd({ code: 'Digit2', shiftKey: true }))).toEqual({ type: 'workspace', index: 1 })
    expect(mac(cmd({ code: 'Equal', key: '=' }))).toEqual({ type: 'uiZoom', delta: 1 })
    expect(mac(cmd({ key: 'ArrowLeft', code: 'ArrowLeft', altKey: true }))).toEqual({
      type: 'focus',
      dir: 'left'
    })
  })

  it('leaves every Ctrl chord but the drawer to the terminal', () => {
    expect(mac(ctrlShift('KeyN', 'N'), 'terminal')).toBeNull()
    expect(mac(ctrl('KeyF'), 'chat')).toBeNull()
    expect(mac(key({ code: 'Minus', ctrlKey: true, shiftKey: true }))).toBeNull()
    expect(mac(key({ code: 'Equal', ctrlKey: true }))).toBeNull()
    // Cmd+C / Cmd+V are copy and paste (the Edit menu), not app shortcuts.
    expect(mac(cmd({ code: 'KeyC', key: 'c' }))).toBeNull()
    expect(mac(cmd({ code: 'KeyV', key: 'v' }))).toBeNull()
  })

  it('writes hints the platform way', () => {
    expect(chord(['mod', 'shift', 'N'], true)).toBe('⌘⇧N')
    expect(chord(['mod', 'shift', 'N'], false)).toBe('Ctrl+Shift+N')
    expect(chordKeys(['mod', 'alt', '←'], true)).toEqual(['⌘', '⌥', '←'])
    expect(bindingKeys(b('mod+shift+KeyN'), true)).toEqual(['⌘', '⇧', 'N'])
    expect(bindingKeys(b('ctrl+Backquote'), false)).toEqual(['Ctrl', '`'])
  })

  it('refuses the keys macOS keeps, and Ctrl+letter (caret keys in text)', () => {
    expect(bindingProblem(b('mod+KeyQ'), 'newChat', 'chat', defaultKeymap(), true)).toMatch(/macOS/)
    expect(bindingProblem(b('mod+Backquote'), 'newChat', 'chat', defaultKeymap(), true)).toMatch(
      /switching windows/
    )
    expect(bindingProblem(b('ctrl+KeyA'), 'newChat', 'chat', defaultKeymap(), true)).toMatch(
      /caret/
    )
    // The same chords are free off macOS (in a chat).
    expect(bindingProblem(b('mod+KeyQ'), 'newChat', 'chat', defaultKeymap(), false)).toBeNull()
  })
})

describe('the default keymap', () => {
  it('has no clashes and breaks no rule, on any platform', () => {
    for (const mac of [false, true]) {
      const map = defaultKeymap()
      for (const id of SHORTCUT_IDS) {
        const { chord: c, when } = map[id]
        if (c) expect([id, bindingProblem(c, id, when, map, mac)]).toEqual([id, null])
      }
    }
  })

  it('reproduces the keys from before: chat keys in a chat, the drawer and F6 everywhere', () => {
    const map = defaultKeymap()
    expect(map.find).toEqual({ chord: b('mod+KeyF'), when: 'chat' })
    expect(map.stash).toEqual({ chord: b('mod+KeyS'), when: 'chat' })
    expect(map.voice).toEqual({ chord: b('mod+shift+KeyM'), when: 'chat' })
    expect(map.reply).toEqual({ chord: b('mod+shift+KeyR'), when: 'notTerminal' })
    expect(map.drawer).toEqual({ chord: b('ctrl+Backquote'), when: 'always' })
    expect(map.focusNext).toEqual({ chord: b('F6'), when: 'always' })
    expect(map.focusPrev).toEqual({ chord: b('shift+F6'), when: 'always' })
    for (const id of ['newChat', 'toggleSidebar', 'pinChat', 'settleChat', 'forkChat'] as const)
      expect(map[id].chord).toBeNull()
  })
})

describe('rules for a new chord', () => {
  const all = defaultKeymap()
  const problem = (raw: string, id: Parameters<typeof bindingProblem>[1], when: ShortcutWhen) =>
    bindingProblem(b(raw), id, when, all, false)

  it('keeps the old rules where a terminal could have the key', () => {
    expect(bindingProblem(b('mod+KeyK'), 'newPane')).toMatch(/Shift or Alt/)
    expect(bindingProblem(b('mod+shift+Digit2'), 'newPane')).toMatch(/projects/)
    expect(bindingProblem(b('mod+shift+KeyC'), 'newPane')).toMatch(/copy/)
    expect(bindingProblem(b('mod+shift+KeyV'), 'newPane')).toMatch(/paste/)
    expect(bindingProblem(b('mod+shift+Minus'), 'newPane')).toMatch(/undo/)
    expect(bindingProblem(b('mod+shift+KeyP'), 'newPane')).toMatch(/Search panes/)
    expect(bindingProblem(b('mod+shift+KeyK'), 'newPane')).toBeNull()
    expect(problem('mod+KeyK', 'pinChat', 'terminal')).toMatch(/Shift or Alt/)
  })

  it('keeps Ctrl+Shift+R and Ctrl+Shift+M reserved for reply and voice', () => {
    expect(problem('mod+shift+KeyR', 'newPane', 'always')).toMatch(/replying/)
    expect(problem('mod+shift+KeyR', 'forkChat', 'chat')).toMatch(/replying/)
    expect(problem('mod+shift+KeyM', 'newPane', 'always')).toMatch(/voice/)
    // Their own command may have them (Reset puts them back).
    expect(problem('mod+shift+KeyR', 'reply', 'notTerminal')).toBeNull()
    expect(problem('mod+shift+KeyM', 'voice', 'chat')).toBeNull()
  })

  it('allows a plain chord away from terminals, but not the text-editing or zoom ones', () => {
    expect(problem('mod+KeyK', 'forkChat', 'chat')).toBeNull()
    expect(problem('mod+KeyK', 'pinChat', 'notTerminal')).toBeNull()
    expect(problem('mod+KeyC', 'forkChat', 'chat')).toMatch(/editing/)
    expect(problem('mod+KeyZ', 'forkChat', 'notTerminal')).toMatch(/editing/)
    expect(problem('mod+Digit0', 'forkChat', 'chat')).toMatch(/zooming/)
  })

  it('takes a function key alone, never another key alone', () => {
    expect(problem('F7', 'toggleSidebar', 'always')).toBeNull()
    expect(problem('alt+F7', 'toggleSidebar', 'always')).toBeNull()
    expect(problem('shift+KeyK', 'toggleSidebar', 'chat')).toMatch(/Add Ctrl/)
    expect(problem('KeyK', 'toggleSidebar', 'chat')).toMatch(/key alone/)
  })

  it('refuses a chord another command has where both could apply, naming it', () => {
    expect(problem('mod+KeyF', 'forkChat', 'chat')).toBe('Already used by Find in the chat.')
    expect(problem('mod+KeyF', 'forkChat', 'notTerminal')).toBe('Already used by Find in the chat.')
    expect(problem('F6', 'toggleSidebar', 'terminal')).toBe('Already used by Focus the next area.')
    // Ctrl+F means find in a chat; outside one it is free for something else.
    const map = buildKeymap({ pinChat: { chord: 'mod+alt+KeyK', when: 'terminal' } }, false)
    expect(bindingProblem(b('mod+alt+KeyK'), 'forkChat', 'chat', map, false)).toBeNull()
    expect(bindingProblem(b('mod+alt+KeyK'), 'forkChat', 'always', map, false)).toMatch(
      /Pin \/ unpin/
    )
  })

  it('compares chords as the platform presses them (mod is Ctrl off macOS)', () => {
    expect(problem('mod+Backquote', 'toggleSidebar', 'always')).toMatch(/terminal/)
    expect(bindingProblem(b('mod+Backquote'), 'toggleSidebar', 'always', all, true)).toMatch(
      /macOS/
    )
  })
})

describe('saved keys (settings.shortcuts)', () => {
  it('uses an old plain chord with the default when, and shows it in hints', () => {
    setShortcutBindings({ newPane: 'mod+alt+KeyT' }, false)
    expect(match(ctrlShift('KeyN', 'N'))).toBeNull()
    expect(match(key({ code: 'KeyT', ctrlKey: true, altKey: true }), 'terminal')).toEqual({
      type: 'newPane'
    })
    expect(SHORTCUT_HINT.newPane).toMatch(/Alt\+T$|⌥T$/)
  })

  it('ignores a saved chord that is malformed, against the rules or taken', () => {
    setShortcutBindings(
      { newPane: 'mod+KeyC', closePane: 'mod+shift+KeyP', diff: 'hyper+KeyD', settings: '' },
      false
    )
    expect(match(ctrlShift('KeyN', 'N'))).toEqual({ type: 'newPane' })
    expect(match(ctrlShift('KeyP', 'P'))).toEqual({ type: 'palette' })
    expect(match(ctrlShift('KeyW', 'W'))).toEqual({ type: 'closePane' })
    expect(match(ctrlShift('KeyD', 'D'))).toEqual({ type: 'diff' })
    expect(match(ctrlShift('Comma', '<'))).toEqual({ type: 'settings' })
  })

  it('takes two commands that swapped their keys', () => {
    const map = buildKeymap({ palette: 'mod+shift+KeyN', newPane: 'mod+shift+KeyP' }, false)
    expect(commandFor(ctrlShift('KeyN'), 'other', false, map)).toBe('palette')
    expect(commandFor(ctrlShift('KeyP'), 'other', false, map)).toBe('newPane')
  })

  it('drops the second of two saved commands on one chord, keeping the rest', () => {
    const map = buildKeymap(
      { pinChat: 'mod+shift+KeyK', settleChat: 'mod+shift+KeyK', forkChat: 'mod+shift+KeyL' },
      false
    )
    // pinChat comes first and clashes, so it goes back to none; settleChat keeps the chord.
    expect(map.pinChat.chord).toBeNull()
    expect(commandFor(ctrlShift('KeyK'), 'other', false, map)).toBe('settleChat')
    expect(commandFor(ctrlShift('KeyL'), 'chat', false, map)).toBe('forkChat')
  })

  it('reads { chord, when }, and a null chord leaves the command without a key', () => {
    setShortcutBindings(
      {
        find: { chord: 'mod+KeyG', when: 'notTerminal' },
        stash: { chord: null, when: 'chat' },
        focusNext: { chord: 'F6', when: 'notTerminal' }
      },
      false
    )
    expect(match(ctrl('KeyG'), 'other')).toEqual({ type: 'find' })
    expect(match(ctrl('KeyF'), 'chat')).toBeNull()
    expect(match(ctrl('KeyS'), 'chat')).toBeNull()
    expect(SHORTCUT_HINT.stash).toBe('no key')
    // F6 now stays with the terminal.
    expect(match(key({ code: 'F6' }), 'terminal')).toBeNull()
    expect(match(key({ code: 'F6' }), 'chat')).toEqual({ type: 'focusNext' })
  })

  it('drops a saved when that breaks a rule for the default chord', () => {
    // Plain Ctrl+F in a terminal is the terminal's.
    const map = buildKeymap({ find: { chord: 'mod+KeyF', when: 'always' } }, false)
    expect(map.find).toEqual(defaultKeymap().find)
  })

  it('turns an entry into what is saved: nothing, the chord alone, or both parts', () => {
    const e = (raw: string | null, when: ShortcutWhen) => ({
      chord: raw ? b(raw) : null,
      when
    })
    expect(settingFor('palette', e('mod+shift+KeyP', 'always'), false)).toBeUndefined()
    expect(settingFor('palette', e('mod+alt+KeyK', 'always'), false)).toBe('mod+alt+KeyK')
    expect(settingFor('palette', e('mod+shift+KeyP', 'notTerminal'), false)).toEqual({
      chord: 'mod+shift+KeyP',
      when: 'notTerminal'
    })
    expect(settingFor('stash', e(null, 'chat'), false)).toEqual({ chord: null, when: 'chat' })
    expect(settingFor('newChat', e(null, 'always'), false)).toBeUndefined()
    // Ctrl+` recorded off macOS is `mod+Backquote`: the same keys as the drawer's default.
    expect(settingFor('drawer', e('mod+Backquote', 'always'), false)).toBeUndefined()
    expect(settingFor('drawer', e('mod+Backquote', 'always'), true)).toBe('mod+Backquote')
    expect(entryFromSetting('find', 'mod+KeyG')).toEqual(e('mod+KeyG', 'chat'))
    expect(entryFromSetting('find', 'nope+KeyG')).toBeNull()
  })

  it('records a chord with the app modifier or a function key', () => {
    expect(bindingFromEvent(ctrlShift('KeyK'), false)).toEqual(b('mod+shift+KeyK'))
    expect(
      bindingFromEvent(key({ code: 'ShiftLeft', ctrlKey: true, shiftKey: true }), false)
    ).toBeNull()
    expect(bindingFromEvent(key({ code: 'KeyK', shiftKey: true }), false)).toBeNull()
    expect(bindingFromEvent(key({ code: 'KeyK', metaKey: true }), false)).toBeNull()
    expect(bindingFromEvent(key({ code: 'F6', shiftKey: true }), false)).toEqual(b('shift+F6'))
    expect(bindingFromEvent(key({ code: 'KeyK', metaKey: true }), true)).toEqual(b('mod+KeyK'))
    expect(bindingFromEvent(key({ code: 'Backquote', ctrlKey: true }), true)).toEqual(
      b('ctrl+Backquote')
    )
    expect(bindingFromEvent(key({ code: 'KeyK', metaKey: true, ctrlKey: true }), true)).toBeNull()
    expect(bindingFromEvent(key({ code: 'ArrowLeft', ctrlKey: true }), false)).toBeNull()
  })

  it('parses chords by form', () => {
    expect(parseBinding('mod+shift+alt+F5')).toEqual({
      mod: 'mod',
      shift: true,
      alt: true,
      code: 'F5'
    })
    expect(parseBinding('shift+F6')).toEqual({ mod: null, shift: true, alt: false, code: 'F6' })
    expect(parseBinding('alt+shift+KeyK')).toBeNull()
    expect(parseBinding('meta+KeyK')).toBeNull()
    expect(parseBinding('')).toBeNull()
  })
})

describe('settings.shortcuts in the config schema', () => {
  it('reads an old plain map and the new entries; a bad entry drops alone', () => {
    expect(
      parseShortcutSettings({
        newPane: 'mod+alt+KeyT',
        find: { chord: 'mod+KeyG', when: 'chat' },
        stash: { chord: null, when: 'chat' },
        palette: { chord: 'mod+KeyG' },
        drawer: { chord: 'ctrl+Backquote', when: 'somewhere' },
        diff: 'mod+shift+Key D',
        unknownCommand: 'mod+shift+KeyK',
        focusNext: 'F6'
      })
    ).toEqual({
      newPane: 'mod+alt+KeyT',
      find: { chord: 'mod+KeyG', when: 'chat' },
      stash: { chord: null, when: 'chat' },
      focusNext: 'F6'
    })
    expect(parseShortcutSettings(null)).toEqual({})
    expect(parseShortcutSettings(['mod+KeyK'])).toEqual({})
    expect(parseShortcutSettings('mod+KeyK')).toEqual({})
  })

  it('loads an old config and round-trips a new one', () => {
    const old = { ...defaultConfig(), settings: { ...defaultConfig().settings } } as Record<
      string,
      unknown
    >
    ;(old.settings as Record<string, unknown>).shortcuts = { palette: 'mod+alt+KeyK' }
    const r = parseConfig(JSON.parse(JSON.stringify(old)))
    expect(r.ok && r.config.settings.shortcuts).toEqual({ palette: 'mod+alt+KeyK' })

    const cfg = defaultConfig()
    cfg.settings.shortcuts = {
      palette: 'mod+alt+KeyK',
      find: { chord: null, when: 'notTerminal' },
      toggleSidebar: { chord: 'mod+KeyB', when: 'chat' }
    }
    const again = parseConfig(JSON.parse(JSON.stringify(cfg)))
    expect(again.ok && again.config.settings.shortcuts).toEqual(cfg.settings.shortcuts)
    const missing = parseConfig(JSON.parse(JSON.stringify({ ...cfg, settings: {} })))
    expect(missing.ok && missing.config.settings.shortcuts).toEqual({})
  })
})
