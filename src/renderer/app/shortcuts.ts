// The keymap: every command a key can run, its chord and where it works (`when`). Defaults
// here; the user's changes are `settings.shortcuts` (overrides only). All of it pure, so the
// matching, the rules and old configs are unit-tested (tests/unit/shortcuts.test.ts). Mirrored
// in app-rs core shortcuts.rs.
import {
  SHORTCUT_IDS,
  type ShortcutId,
  type ShortcutSetting,
  type ShortcutWhen
} from '@shared/types'
import type { Direction } from '../layout/focus'

/**
 * On macOS app shortcuts use Cmd (⌘) where Linux and Windows use Ctrl, as in every Mac
 * app; Ctrl then belongs to the terminal (Ctrl+C, Ctrl+R, Ctrl+_ in claude).
 */
export const IS_MAC = /Mac/i.test(globalThis.navigator?.platform ?? '')

export type ShortcutAction =
  | { type: ShortcutId }
  | { type: 'focus'; dir: Direction }
  | { type: 'workspace'; index: number }
  /** +1 / -1 zooms the whole app a step; 0 resets it to 100%. */
  | { type: 'uiZoom'; delta: -1 | 0 | 1 }

/** Commands whose own view runs them (the chat's find, the box's stash and voice, reply). */
export const LOCAL_COMMANDS: ReadonlySet<string> = new Set<ShortcutId>([
  'find',
  'stash',
  'voice',
  'reply'
])

export interface KeyLike {
  key: string
  code: string
  ctrlKey: boolean
  shiftKey: boolean
  altKey: boolean
  metaKey: boolean
}

const ARROWS: Record<string, Direction> = {
  ArrowLeft: 'left',
  ArrowRight: 'right',
  ArrowUp: 'up',
  ArrowDown: 'down'
}

/**
 * A chord. `mod` is the app modifier (⌘ on macOS, Ctrl elsewhere); `ctrl` is Ctrl on every
 * platform (the drawer's Ctrl+`: ⌘` is macOS's own window cycling); null is no modifier,
 * for function keys only.
 */
export interface Binding {
  mod: 'mod' | 'ctrl' | null
  shift: boolean
  alt: boolean
  code: string
}

export interface KeyEntry {
  chord: Binding | null
  when: ShortcutWhen
}
export type Keymap = Record<ShortcutId, KeyEntry>

/** Where the key was pressed: in a chat pane, in a terminal (xterm), or anywhere else. */
export type KeyContext = 'chat' | 'terminal' | 'other'

export type ShortcutGroup = 'App' | 'Chat' | 'Terminal' | 'Panels'
export const SHORTCUT_GROUPS: readonly ShortcutGroup[] = ['App', 'Chat', 'Terminal', 'Panels']

interface CommandSpec {
  label: string
  group: ShortcutGroup
  /** The default chord as saved (`mod+shift+KeyN`), or null for none. */
  chord: string | null
  when: ShortcutWhen
}

/** Defaults reproduce the keys from before the keymap; palette actions start without one. */
const COMMANDS: Record<ShortcutId, CommandSpec> = {
  palette: {
    label: 'Search panes and commands',
    group: 'App',
    chord: 'mod+shift+KeyP',
    when: 'always'
  },
  newPane: { label: 'New pane', group: 'App', chord: 'mod+shift+KeyN', when: 'always' },
  newChat: { label: 'New chat like the focused one', group: 'App', chord: null, when: 'always' },
  closePane: { label: 'Close pane', group: 'App', chord: 'mod+shift+KeyW', when: 'always' },
  nextApproval: {
    label: 'Go to the next chat that needs approval',
    group: 'App',
    chord: 'mod+shift+KeyA',
    when: 'always'
  },
  settings: { label: 'Open settings', group: 'App', chord: 'mod+shift+Comma', when: 'always' },
  shortcuts: {
    label: 'Show the shortcuts sheet',
    group: 'App',
    chord: 'mod+shift+Slash',
    when: 'always'
  },
  feedback: { label: 'Send feedback', group: 'App', chord: 'mod+shift+KeyF', when: 'always' },
  find: { label: 'Find in the chat', group: 'Chat', chord: 'mod+KeyF', when: 'chat' },
  stash: {
    label: 'Stash the message / list stashed ones',
    group: 'Chat',
    chord: 'mod+KeyS',
    when: 'chat'
  },
  voice: {
    label: 'Voice typing: start / done',
    group: 'Chat',
    chord: 'mod+shift+KeyM',
    when: 'chat'
  },
  reply: {
    label: 'Reply to the selected chat text',
    group: 'Chat',
    chord: 'mod+shift+KeyR',
    when: 'notTerminal'
  },
  pinChat: { label: 'Pin / unpin the focused chat', group: 'Chat', chord: null, when: 'always' },
  settleChat: {
    label: 'Settle the focused chat / bring it back',
    group: 'Chat',
    chord: null,
    when: 'always'
  },
  forkChat: { label: 'Fork the focused chat', group: 'Chat', chord: null, when: 'chat' },
  sideChat: { label: 'Open the side chat', group: 'Chat', chord: null, when: 'chat' },
  readAloud: {
    label: 'Read the last answer aloud / stop',
    group: 'Chat',
    chord: null,
    when: 'chat'
  },
  drawer: {
    label: 'Show / hide the chat’s terminal',
    group: 'Terminal',
    chord: 'ctrl+Backquote',
    when: 'always'
  },
  diff: {
    label: 'Show / hide the git diff',
    group: 'Panels',
    chord: 'mod+shift+KeyD',
    when: 'always'
  },
  toggleSidebar: { label: 'Show / hide the sidebar', group: 'Panels', chord: null, when: 'always' },
  toggleZoom: {
    label: 'Zoom pane / back to grid',
    group: 'Panels',
    chord: 'mod+shift+KeyZ',
    when: 'always'
  },
  focusNext: { label: 'Focus the next area', group: 'Panels', chord: 'F6', when: 'always' },
  focusPrev: {
    label: 'Focus the previous area',
    group: 'Panels',
    chord: 'shift+F6',
    when: 'always'
  }
}

export const SHORTCUT_LABEL = Object.fromEntries(
  SHORTCUT_IDS.map((id) => [id, COMMANDS[id].label])
) as Record<ShortcutId, string>

export const SHORTCUT_GROUP = Object.fromEntries(
  SHORTCUT_IDS.map((id) => [id, COMMANDS[id].group])
) as Record<ShortcutId, ShortcutGroup>

export const WHEN_LABEL: Record<ShortcutWhen, string> = {
  always: 'Anywhere',
  chat: 'In a chat',
  terminal: 'In a terminal',
  notTerminal: 'Not in a terminal'
}

/** `mod+shift+KeyN`, as saved in settings. */
export function formatBinding(b: Binding): string {
  return [b.mod ?? '', b.shift ? 'shift' : '', b.alt ? 'alt' : '', b.code].filter(Boolean).join('+')
}

/** A saved chord, by its form only; `bindingProblem` says whether it may be used. */
export function parseBinding(raw: string): Binding | null {
  const m = /^(?:(mod|ctrl)\+)?(shift\+)?(alt\+)?([A-Za-z0-9]{1,24})$/.exec(raw)
  if (!m) return null
  return {
    mod: (m[1] as 'mod' | 'ctrl' | undefined) ?? null,
    shift: !!m[2],
    alt: !!m[3],
    code: m[4]!
  }
}

export function defaultEntry(id: ShortcutId): KeyEntry {
  const spec = COMMANDS[id]
  return { chord: spec.chord ? parseBinding(spec.chord) : null, when: spec.when }
}

export function defaultKeymap(): Keymap {
  return Object.fromEntries(SHORTCUT_IDS.map((id) => [id, defaultEntry(id)])) as Keymap
}

const isFKey = (code: string): boolean => /^F\d{1,2}$/.test(code)

/** Which modifier key a chord holds on this platform. */
function held(m: Binding['mod'], mac: boolean): 'ctrl' | 'meta' | null {
  if (m === 'mod') return mac ? 'meta' : 'ctrl'
  return m === 'ctrl' ? 'ctrl' : null
}

/** The same keys on this platform (`mod` and `ctrl` are one key off macOS). */
export function sameChord(a: Binding, b: Binding, mac = IS_MAC): boolean {
  return (
    held(a.mod, mac) === held(b.mod, mac) &&
    a.shift === b.shift &&
    a.alt === b.alt &&
    a.code === b.code
  )
}

export function whenMatches(when: ShortcutWhen, ctx: KeyContext): boolean {
  if (when === 'always') return true
  if (when === 'notTerminal') return ctx !== 'terminal'
  return when === ctx
}

/** Two `when`s that can both hold for one key press. */
export function whensOverlap(a: ShortcutWhen, b: ShortcutWhen): boolean {
  return (['chat', 'terminal', 'other'] as const).some(
    (ctx) => whenMatches(a, ctx) && whenMatches(b, ctx)
  )
}

/** A saved override as an entry, or null when it is malformed (the default stays). */
export function entryFromSetting(id: ShortcutId, s: ShortcutSetting): KeyEntry | null {
  if (typeof s === 'string') {
    const chord = parseBinding(s)
    return chord ? { chord, when: COMMANDS[id].when } : null
  }
  if (s.chord === null) return { chord: null, when: s.when }
  const chord = parseBinding(s.chord)
  return chord ? { chord, when: s.when } : null
}

/**
 * What to save for an entry: nothing when it is the default, the chord alone when only the
 * chord changed (the form older versions read), else `{ chord, when }`.
 */
export function settingFor(
  id: ShortcutId,
  entry: KeyEntry,
  mac = IS_MAC
): ShortcutSetting | undefined {
  const d = defaultEntry(id)
  const sameKeys =
    entry.chord && d.chord ? sameChord(entry.chord, d.chord, mac) : entry.chord === d.chord
  if (sameKeys && entry.when === d.when) return undefined
  const chord = sameKeys ? d.chord : entry.chord
  if (entry.when === d.when && chord) return formatBinding(chord)
  return { chord: chord ? formatBinding(chord) : null, when: entry.when }
}

/**
 * Why a chord can't run `id` where `when` says, or null when it can. Keys the terminal or a
 * text box needs and the fixed chords are refused; so is a chord another command already
 * has where both could apply.
 */
export function bindingProblem(
  b: Binding,
  id: ShortcutId,
  when: ShortcutWhen = keymap[id].when,
  all: Keymap = keymap,
  mac = IS_MAC
): string | null {
  const mod = mac ? '⌘' : 'Ctrl'
  if (!b.mod && !isFKey(b.code)) return `Add ${mod}: a key alone is for typing.`
  const inTerminal = when === 'always' || when === 'terminal'
  if (b.mod && !b.shift && !b.alt && inTerminal && b.code !== 'Backquote' && !isFKey(b.code))
    return 'Add Shift or Alt: the plain chord belongs to the terminal (or make it work only in a chat).'
  const hold = held(b.mod, mac)
  if (mac && hold === 'ctrl' && !b.shift && !b.alt && /^Key/.test(b.code))
    return 'Reserved for moving the caret in text.'
  if (hold === (mac ? 'meta' : 'ctrl')) {
    if (b.alt && !b.shift && /^Arrow/.test(b.code)) return 'Reserved for moving focus.'
    if (b.shift && !b.alt && /^Digit[1-9]$/.test(b.code)) return 'Reserved for switching projects.'
    if (b.shift && b.code === 'Minus') return "Reserved for claude's undo."
    if (b.shift && b.code === 'KeyC') return 'Reserved for copy.'
    if (b.shift && b.code === 'KeyV') return 'Reserved for paste.'
    if (b.shift && !b.alt && b.code === 'KeyR' && id !== 'reply')
      return 'Reserved for replying to chat text.'
    if (b.shift && !b.alt && b.code === 'KeyM' && id !== 'voice')
      return 'Reserved for voice typing.'
    if (!b.alt && /^(?:Equal|NumpadAdd)$/.test(b.code)) return 'Reserved for zooming the app.'
    if (!b.shift && !b.alt) {
      if (/^(?:Minus|Digit0|NumpadSubtract|Numpad0)$/.test(b.code))
        return 'Reserved for zooming the app.'
      if (/^Key[ACVXYZ]$/.test(b.code)) return 'Reserved for editing text.'
      if (mac && /^Key[HMQ]$/.test(b.code)) return 'Reserved by macOS.'
      if (mac && b.code === 'Backquote') return 'Reserved by macOS for switching windows.'
    }
  }
  const taken = SHORTCUT_IDS.find((other) => {
    const o = all[other]
    return other !== id && !!o.chord && sameChord(o.chord, b, mac) && whensOverlap(o.when, when)
  })
  return taken ? `Already used by ${SHORTCUT_LABEL[taken]}.` : null
}

/**
 * The keymap in effect: the defaults with the user's overrides on top. An override that is
 * malformed, breaks a rule or clashes is dropped (its default stays), one at a time until none
 * does; the defaults never clash with each other.
 */
export function buildKeymap(
  saved: Partial<Record<ShortcutId, ShortcutSetting>>,
  mac = IS_MAC
): Keymap {
  const map = defaultKeymap()
  const own = new Set<ShortcutId>()
  for (const id of SHORTCUT_IDS) {
    const s = saved[id]
    const e = s === undefined ? null : entryFromSetting(id, s)
    if (!e) continue
    map[id] = e
    own.add(id)
  }
  for (;;) {
    const bad = SHORTCUT_IDS.find((id) => {
      const c = own.has(id) ? map[id].chord : null
      return !!c && bindingProblem(c, id, map[id].when, map, mac) !== null
    })
    if (!bad) return map
    map[bad] = defaultEntry(bad)
    own.delete(bad)
  }
}

let keymap: Keymap = defaultKeymap()

export function setShortcutBindings(
  saved: Partial<Record<ShortcutId, ShortcutSetting>>,
  mac = IS_MAC
): void {
  keymap = buildKeymap(saved, mac)
}

export function currentKeymap(): Keymap {
  return keymap
}

export function currentEntry(id: ShortcutId): KeyEntry {
  return keymap[id]
}

export function currentBinding(id: ShortcutId): Binding | null {
  return keymap[id].chord
}

export function defaultBinding(id: ShortcutId): Binding | null {
  return defaultEntry(id).chord
}

/** While Settings records a new chord, no key is an app shortcut. */
let recording = false
export function setRecordingShortcut(on: boolean): void {
  recording = on
}

const RECORDABLE =
  /^(?:Key[A-Z]|Digit\d|F\d{1,2}|Slash|Backslash|Period|Comma|Semicolon|Quote|BracketLeft|BracketRight|Backquote)$/

/**
 * The chord a keydown asks for while recording one, or null for a lone modifier, a key that
 * can't be bound, or a plain key that isn't a function key (it keeps listening).
 */
export function bindingFromEvent(e: KeyLike, mac = IS_MAC): Binding | null {
  if (e.ctrlKey && e.metaKey) return null
  if (!mac && e.metaKey) return null
  const mod: Binding['mod'] = mac
    ? e.metaKey
      ? 'mod'
      : e.ctrlKey
        ? 'ctrl'
        : null
    : e.ctrlKey
      ? 'mod'
      : null
  if (!RECORDABLE.test(e.code)) return null
  if (!mod && !isFKey(e.code)) return null
  return { mod, shift: e.shiftKey, alt: e.altKey, code: e.code }
}

/** The key press is this chord on this platform. */
export function eventMatches(e: KeyLike, b: Binding, mac = IS_MAC): boolean {
  const h = held(b.mod, mac)
  return (
    e.code === b.code &&
    e.ctrlKey === (h === 'ctrl') &&
    e.metaKey === (h === 'meta') &&
    e.shiftKey === b.shift &&
    e.altKey === b.alt
  )
}

/** The command a key press runs where it was pressed, or null. */
export function commandFor(
  e: KeyLike,
  ctx: KeyContext,
  mac = IS_MAC,
  map: Keymap = keymap
): ShortcutId | null {
  if (recording) return null
  return (
    SHORTCUT_IDS.find((id) => {
      const { chord, when } = map[id]
      return !!chord && whenMatches(when, ctx) && eventMatches(e, chord, mac)
    }) ?? null
  )
}

/** For the views that run their own command (find, stash, voice, reply). */
export function isCommandKey(id: ShortcutId, e: KeyLike, ctx: KeyContext, mac = IS_MAC): boolean {
  const { chord, when } = keymap[id]
  return !recording && !!chord && whenMatches(when, ctx) && eventMatches(e, chord, mac)
}

interface Closest {
  closest(selector: string): unknown
  tagName?: string
}

/**
 * Where a key was pressed, from its target: a terminal (an xterm, the drawer's too), a chat
 * pane (`section.pane.is-chat`), else other. With nothing focused (the page itself, after a
 * click on plain transcript text) it is the focused pane's, so `chatFocused` says.
 */
export function keyContext(target: Closest | null, chatFocused: boolean): KeyContext {
  if (target && typeof target.closest === 'function') {
    if (target.closest('.xterm')) return 'terminal'
    if (target.closest('section.pane.is-chat')) return 'chat'
  }
  const loose = !target || target.tagName === 'BODY' || target.tagName === 'HTML'
  return loose && chatFocused ? 'chat' : 'other'
}

/**
 * Maps a keydown to an app action, or null when the key belongs to where it was pressed
 * (the terminal, a text box). Keymap commands first, then the fixed keys: focus arrows,
 * project digits and app zoom. Uses `code` because Shift changes `key` ('!' for 1, '?' for /).
 * `mac` swaps Ctrl for Cmd; the other of the two must not be held.
 */
export function matchShortcut(e: KeyLike, ctx: KeyContext, mac = IS_MAC): ShortcutAction | null {
  if (recording) return null
  const id = commandFor(e, ctx, mac)
  if (id) return { type: id }
  if (mac ? e.ctrlKey : e.metaKey) return null
  const mod = mac ? e.metaKey : e.ctrlKey
  if (mod && e.altKey && !e.shiftKey) {
    const dir = ARROWS[e.key]
    return dir ? { type: 'focus', dir } : null
  }
  // Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 zoom the app, like a browser. Ctrl+Shift+- stays with the
  // terminal: it is claude's undo (Ctrl+_).
  if (mod && !e.altKey) {
    if (e.code === 'Equal' || e.code === 'NumpadAdd' || e.key === '+')
      return { type: 'uiZoom', delta: 1 }
    if (!e.shiftKey && (e.code === 'Minus' || e.code === 'NumpadSubtract'))
      return { type: 'uiZoom', delta: -1 }
    if (!e.shiftKey && (e.code === 'Digit0' || e.code === 'Numpad0'))
      return { type: 'uiZoom', delta: 0 }
  }
  if (mod && e.shiftKey && !e.altKey) {
    const digit = /^Digit([1-9])$/.exec(e.code)
    if (digit) return { type: 'workspace', index: Number(digit[1]) - 1 }
  }
  return null
}

/** What a key code shows as: KeyN → N, Digit3 → 3, Slash → /. */
function keyName(code: string): string {
  const named: Record<string, string> = {
    Slash: '/',
    Backslash: '\\',
    Period: '.',
    Comma: ',',
    Semicolon: ';',
    Quote: "'",
    BracketLeft: '[',
    BracketRight: ']',
    Backquote: '`'
  }
  return named[code] ?? code.replace(/^(?:Key|Digit)/, '')
}

/** The keys of a binding, one per <kbd>. */
export function bindingKeys(b: Binding, mac = IS_MAC): string[] {
  const mods = b.mod === 'mod' ? ['mod'] : b.mod === 'ctrl' ? [mac ? '⌃' : 'Ctrl'] : []
  return chordKeys(
    [...mods, ...(b.shift ? ['shift'] : []), ...(b.alt ? ['alt'] : []), keyName(b.code)],
    mac
  )
}

export function bindingHint(b: Binding | null, mac = IS_MAC): string {
  if (!b) return 'no key'
  return bindingKeys(b, mac).join(mac ? '' : '+')
}

/** How a chord is written on this platform: "Ctrl+Shift+N", or "⌘⇧N" on macOS. */
export function chord(keys: ('mod' | 'shift' | 'alt' | string)[], mac = IS_MAC): string {
  const parts = chordKeys(keys, mac)
  return mac ? parts.join('') : parts.join('+')
}

/** The keys of a chord, one per <kbd>: ["Ctrl", "Shift", "N"] or ["⌘", "⇧", "N"]. */
export function chordKeys(keys: string[], mac = IS_MAC): string[] {
  const glyph: Record<string, string> = mac
    ? { mod: '⌘', shift: '⇧', alt: '⌥' }
    : { mod: 'Ctrl', shift: 'Shift', alt: 'Alt' }
  return keys.map((k) => glyph[k] ?? k)
}

const hint = (id: ShortcutId): string => bindingHint(keymap[id].chord)

/** Read when drawn, so a rebound shortcut shows its new keys ("no key" when it has none). */
export const SHORTCUT_HINT = {
  get newPane() {
    return hint('newPane')
  },
  get closePane() {
    return hint('closePane')
  },
  get zoom() {
    return hint('toggleZoom')
  },
  focus: chord(['mod', 'alt', 'Arrow']),
  workspace: chord(['mod', 'shift', '1…9']),
  get shortcuts() {
    return hint('shortcuts')
  },
  get palette() {
    return hint('palette')
  },
  get diff() {
    return hint('diff')
  },
  moveProjectUp: chord(['alt', '↑']),
  moveProjectDown: chord(['alt', '↓']),
  get reply() {
    return hint('reply')
  },
  get voice() {
    return hint('voice')
  },
  get find() {
    return hint('find')
  },
  get stash() {
    return hint('stash')
  },
  get drawer() {
    return hint('drawer')
  },
  fontSize: IS_MAC ? '⌘= / ⌘- / ⌘0' : 'Ctrl+= / Ctrl+- / Ctrl+0',
  /** Ctrl+Shift+3 or ⌘⇧3: switch to workspace n. */
  workspaceN: (n: number) => chord(['mod', 'shift', String(n)])
}

/** Keys that stay fixed, shown with the keymap in Settings and the sheet. */
export function fixedRows(mac = IS_MAC): { label: string; group: ShortcutGroup; keys: string[] }[] {
  return [
    {
      label: 'Focus pane left / up / right / down',
      group: 'Panels',
      keys: chordKeys(['mod', 'alt', '←', '↑', '→', '↓'], mac)
    },
    {
      label: 'Switch project',
      group: 'Panels',
      keys: chordKeys(['mod', 'shift', '1', '…', '9'], mac)
    },
    {
      label: 'Move the focused project up / down',
      group: 'Panels',
      keys: chordKeys(['alt', '↑', '/', '↓'], mac)
    },
    {
      label: 'Zoom the app in / out / reset',
      group: 'App',
      keys: chordKeys(['mod', '+', '-', '0'], mac)
    },
    { label: 'New line in claude', group: 'Terminal', keys: ['Shift', 'Enter'] },
    {
      label: 'Copy / paste in a terminal',
      group: 'Terminal',
      keys: mac ? ['⌘', 'C', '/', 'V'] : ['Ctrl', 'Shift', 'C', '/', 'V']
    }
  ]
}
