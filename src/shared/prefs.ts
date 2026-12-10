// The options of the settings screen (#174, #175), as one table: each key with its kind and
// default. Kept under `settings.prefs`; an unknown or invalid value falls back to its default,
// so a config from another version always loads. app-rs/crates/core/src/prefs.rs holds the
// same table (tests/unit/prefs.test.ts compares them).
import { z } from 'zod'

type Bool = { readonly kind: 'bool'; readonly def: boolean }
type One<T extends string> = { readonly kind: 'one'; readonly of: readonly T[]; readonly def: T }
type Num<T extends number> = { readonly kind: 'num'; readonly of: readonly T[]; readonly def: T }
type Int = {
  readonly kind: 'int'
  readonly min: number
  readonly max: number
  readonly def: number
}
type Text = { readonly kind: 'text'; readonly max: number; readonly def: string }

const bool = (def: boolean): Bool => ({ kind: 'bool', def })
/** The first one is the default. */
const one = <const T extends readonly [string, ...string[]]>(...of: T): One<T[number]> => ({
  kind: 'one',
  of,
  def: of[0]
})
const num = <const T extends readonly number[]>(def: T[number], ...of: T): Num<T[number]> => ({
  kind: 'num',
  of,
  def
})
const int = (min: number, max: number, def: number): Int => ({ kind: 'int', min, max, def })
const text = (max: number, def = ''): Text => ({ kind: 'text', max, def })

// prettier-ignore
export const PREFS = {
  // General
  openAtLogin: bool(false),
  startInTray: bool(false),
  confirmCloseRunning: bool(true),
  keepAwake: bool(false),
  inAppToasts: bool(false),
  projectOrder: one('manual', 'recent', 'created'),
  chatOrder: one('recent', 'created'),
  workingSection: bool(false),
  quitKey: one('direct', 'hold', 'double'),
  confirmDeleteChat: bool(true),
  usageShows: one('used', 'left'),
  clock: one('locale', '12h', '24h'),
  // Appearance: "theme" leaves it to the theme's own style
  paneStyle: one('sheet', 'cards'),
  translucentMenus: bool(false),
  statusBar: bool(false),
  uiFont: one('theme', 'Geist', 'System', 'Inter', 'IBM Plex Sans', 'Noto Sans'),
  uiDensity: one('theme', 'compact', 'comfortable', 'spacious'),
  uiCorners: one('theme', 'small', 'medium', 'large'),
  uiMotion: one('theme', 'on', 'faster', 'off'),
  chatLayout: one('theme', 'lane', 'classic'),
  showUsageCard: bool(true),
  showChatCounts: bool(true),
  sidebarStyle: one('list', 'cards', 'compact'),
  contrast: int(50, 200, 100),
  chatWidth: one('comfortable', 'wide', 'full'),
  effortDisplay: one('label', 'bars'),
  codeFont: one('theme', 'JetBrains Mono', 'System', 'IBM Plex Mono', 'Fira Code', 'Cascadia Code'),
  codeTextSize: num(0, 0, 11, 12, 13, 14, 15),
  fontSmoothing: bool(true),
  // Notifications (settings.notifyPanes is the main switch)
  notifyFinished: bool(true),
  notifyApproval: bool(true),
  notifyLogin: bool(true),
  notifyLimit: bool(true),
  notifySound: one('warm', 'none', 'soft', 'chime'),
  notifyVolume: int(0, 100, 60),
  notifyBackgroundOnly: bool(false),
  quietHours: one('off', 'on'),
  quietFrom: text(5, '22:00'),
  quietTo: text(5, '07:00'),
  // Chat
  sendWith: one('enter', 'ctrl-enter', 'ctrl-enter-multiline'),
  whileWorking: one('steer', 'queue'),
  voiceLanguage: one('detect', 'en', 'km', 'fr', 'de', 'es', 'ja', 'zh'),
  chatTextSize: num(0, 0, 13, 14, 15, 16, 17),
  thinkingView: one('collapsed', 'hidden', 'open'),
  toolView: one('collapsed', 'open'),
  chatToolCalls: one('all', 'hideSuccessful', 'zen', 'hideAll'),
  wrapCode: bool(false),
  showTimes: bool(false),
  slashSkills: bool(true),
  announce: one('status', 'messages', 'everything'),
  titleStatus: bool(false),
  // Usage and limits
  switchOrder: one('list', 'room'),
  warnAt: num(80, 0, 70, 80, 90),
  // Agent CLIs
  mcpAddTo: one('ask', 'all'),
  mcpTimeout: int(5, 120, 60),
  modsAutoUpdate: bool(false),
  // Terminal
  termLineHeight: int(100, 200, 115),
  termCursor: one('block', 'bar', 'underline'),
  termBlink: bool(true),
  termScrollback: num(5000, 1000, 5000, 20000, 50000),
  termCopyOnSelect: bool(false),
  termBell: one('off', 'visual', 'sound'),
  // Git and worktrees
  branchPrefix: text(40),
  worktreeOnDelete: one('ask', 'keep', 'remove'),
  worktreeFolder: text(1024),
  diffLayout: one('unified', 'split'),
  diffIgnoreWhitespace: bool(false),
  confirmPush: bool(true),
  diffColors: one('red-green', 'blue-orange'),
  diffCollapsed: bool(false),
  openChangesAfterTurn: bool(false),
  newChatWhere: one('folder', 'worktree'),
  worktreeFromRemote: bool(false),
  worktreeSubmodules: one('none', 'recursive', 'top'),
  worktreeCleanupDays: num(0, 0, 7, 30, 90),
  // Chats: the Snooze menu (`Nm`, `Nh`, `HH:MM`, `tomorrow HH:MM`, `mon HH:MM`), settling, limits
  snoozePresets: text(200, '1h, 18:00, tomorrow 09:00, mon 09:00'),
  autoSettleDays: num(0, 0, 1, 3, 7, 14, 30),
  atLimitNoAccount: one('stop', 'resumeAtReset', 'snoozeUntilReset'),
  // Voice typing and Read aloud (readSpeed in percent)
  voiceTranslate: bool(false),
  voiceFillers: bool(false),
  voiceUnload: one('never', '2m', '5m', '15m', '1h'),
  readSpeed: num(100, 80, 100, 125, 150),
  readVoice: text(100),
  // Background activity: how often git and usage are polled
  activity: one('balanced', 'performance', 'battery'),
  // Extra arguments for chat CLIs, after Wraithgrid's own (src/shared/cli-args.ts)
  cliArgsClaude: text(1000),
  cliArgsCodex: text(1000),
  cliArgsAgy: text(1000),
  // Web access
  unpairIdleDays: num(0, 0, 30, 90),
  // Data and storage (0: keep all)
  usageKeepDays: num(90, 0, 30, 90, 365),
  checkpointKeepDays: num(0, 0, 7, 30),
  // Usage statistics sent to the Wraithgrid server (hours open, feature counts)
  shareUsageStats: bool(true),
  // Updates
  channel: one('stable', 'beta'),
  backgroundDownload: bool(false),
  // A newer version or a server note while the app runs: bar + notification, bar only, or off
  updateAlerts: one('notify', 'bar', 'off')
} as const

type Value<S> = S extends Bool
  ? boolean
  : S extends One<infer T>
    ? T
    : S extends Num<infer T>
      ? T
      : S extends Int
        ? number
        : string

export type PrefKey = keyof typeof PREFS
export type Prefs = { [K in PrefKey]: Value<(typeof PREFS)[K]> }

/** One value, or its default when it is missing or not allowed. */
export function prefValue<K extends PrefKey>(key: K, v: unknown): Prefs[K] {
  const p = PREFS[key] as Bool | One<string> | Num<number> | Int | Text
  const ok =
    p.kind === 'bool'
      ? typeof v === 'boolean'
      : p.kind === 'one'
        ? typeof v === 'string' && p.of.includes(v)
        : p.kind === 'num'
          ? typeof v === 'number' && p.of.includes(v)
          : p.kind === 'int'
            ? typeof v === 'number' && Number.isInteger(v) && v >= p.min && v <= p.max
            : typeof v === 'string' && v.length <= p.max && !v.includes('\0')
  return (ok ? v : p.def) as Prefs[K]
}

export function parsePrefs(raw: unknown): Prefs {
  const o = typeof raw === 'object' && raw !== null ? (raw as Record<string, unknown>) : {}
  return Object.fromEntries(
    (Object.keys(PREFS) as PrefKey[]).map((k) => [k, prefValue(k, o[k])])
  ) as unknown as Prefs
}

export const DEFAULT_PREFS: Prefs = parsePrefs({})

/** Never fails: whatever is there becomes a complete set. */
export const prefsSchema = z
  .unknown()
  .transform(parsePrefs)
  .prefault({}) as unknown as z.ZodType<Prefs>
