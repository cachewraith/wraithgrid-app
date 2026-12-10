import type { AgentCli } from './agent-clis'
import type { ChatEffort, ChatMode } from './chat'
import type { ScheduledJob } from './schedule'
import type { Prefs } from './prefs'
import type { WorktreePort, WorktreeSetup } from './worktree-setup'

// Domain model shared by main, preload and renderer. Persisted shape lives in schema.ts.

/** The theme actually drawn. */
export type ThemeName = 'dark' | 'light'
/** What the user picked; `system` follows the OS light/dark setting. */
export type ThemePreference = ThemeName | 'system'

export function resolveTheme(pref: ThemePreference, systemDark: boolean): ThemeName {
  return pref === 'system' ? (systemDark ? 'dark' : 'light') : pref
}

export const ACCENTS = ['violet', 'blue', 'teal', 'amber', 'rose'] as const
export type AccentName = (typeof ACCENTS)[number]

/** `match` follows the app theme and accent; the rest are fixed terminal color schemes. */
export const TERMINAL_PALETTES = [
  'match',
  'dracula',
  'nord',
  'tokyo-night',
  'gruvbox-dark',
  'solarized-dark',
  'solarized-light'
] as const
export type TerminalPalette = (typeof TERMINAL_PALETTES)[number]

export const TERMINAL_FONTS = [
  'JetBrains Mono',
  'Fira Code',
  'IBM Plex Mono',
  'Source Code Pro'
] as const
export type TerminalFont = (typeof TERMINAL_FONTS)[number]

export const SHARED_MODES = ['overall', 'per-account'] as const
export type SharedMode = (typeof SHARED_MODES)[number]

/** How an agent pane is shown: a chat over the CLI's headless mode, or its own terminal UI. */
export const PANE_VIEWS = ['chat', 'terminal', 'preview'] as const
export type PaneView = (typeof PANE_VIEWS)[number]

/** What closing the window does while agents run: ask, stop them, or keep them running. */
export const CLOSE_MODES = ['ask', 'stop', 'keep'] as const
/** At an account's limit (#61, #161): ask before switching, switch on its own, or stay. */
export const AUTO_SWITCH_MODES = ['ask', 'auto', 'off'] as const
export type AutoSwitchMode = (typeof AUTO_SWITCH_MODES)[number]
export type CloseMode = (typeof CLOSE_MODES)[number]

export const FONT_SIZE_MIN = 10
export const FONT_SIZE_MAX = 20
export const FONT_SIZE_DEFAULT = 13

/** App zoom (Ctrl+= / Ctrl+- / Ctrl+0), the steps a browser uses. */
export const UI_ZOOM_STEPS = [0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2] as const

/** The next zoom step up (+1) or down (-1) from `z`; 0 resets to 100%. */
export function stepZoom(z: number, delta: -1 | 0 | 1): number {
  if (delta === 0) return 1
  const steps = UI_ZOOM_STEPS as readonly number[]
  if (delta > 0) return steps.find((s) => s > z + 0.001) ?? steps[steps.length - 1]!
  return [...steps].reverse().find((s) => s < z - 0.001) ?? steps[0]!
}
export const SIDEBAR_WIDTH_MIN = 180
export const SIDEBAR_WIDTH_MAX = 480
export const SIDEBAR_WIDTH_DEFAULT = 236
export const DIFF_WIDTH_MIN = 280
export const DIFF_WIDTH_MAX = 1000
export const DIFF_WIDTH_DEFAULT = 440
export const DENSE_FONT_SIZE = 11
export const MOD_DIRS_MAX = 16
/** A pane a mod opens unasked is seated from this many columns (claude's own rule). */
export const MOD_PANE_MIN_COLS = 110

export const ACCOUNT_COLORS = [
  { name: 'violet', value: '#7c5cff' },
  { name: 'teal', value: '#2dd4bf' },
  { name: 'amber', value: '#f5a524' },
  { name: 'rose', value: '#f43f5e' }
] as const

export {
  AGENT_CLIS,
  AGENT_CLI_LABEL,
  AGENT_CLI_BIN,
  AGENT_CLI_SPECS,
  type AgentCli
} from './agent-clis'
/**
 * Every command a key can run (the keymap, `src/renderer/app/shortcuts.ts`). Focus arrows,
 * project digits and app zoom stay fixed. Mirrored by `ShortcutId` in app-rs core types.rs.
 */
export const SHORTCUT_IDS = [
  'newPane',
  'closePane',
  'toggleZoom',
  'palette',
  'diff',
  'shortcuts',
  'settings',
  'nextApproval',
  'feedback',
  'find',
  'stash',
  'voice',
  'reply',
  'drawer',
  'focusNext',
  'focusPrev',
  'newChat',
  'toggleSidebar',
  'pinChat',
  'settleChat',
  'forkChat',
  'sideChat',
  'readAloud'
] as const
export type ShortcutId = (typeof SHORTCUT_IDS)[number]
/**
 * Where a key works: anywhere, with focus in a chat pane (transcript, message box), in a
 * terminal (an xterm, the drawer's too), or anywhere but a terminal.
 */
export const SHORTCUT_WHENS = ['always', 'chat', 'terminal', 'notTerminal'] as const
export type ShortcutWhen = (typeof SHORTCUT_WHENS)[number]
/**
 * A saved override: a chord (`mod+shift+KeyN`, `ctrl+Backquote`, `shift+F6`; the command's
 * own `when`), or both parts, where a null chord means no key.
 */
export type ShortcutSetting = string | { chord: string | null; when: ShortcutWhen }

export interface Account {
  id: string
  name: string
  /** Which CLI its panes run. */
  cli: AgentCli
  /**
   * Passed to the CLI in its config-dir variable (AGENT_CLI_SPECS[cli].configDirVar); unused
   * by CLIs without one. May start with `~`. Never read by Wraithgrid.
   */
  configDir: string
  color: string
  /** Wraithgrid's own flag. It is never derived from files inside configDir. */
  signedIn: boolean
  imported: boolean
  /** An icon id or emoji (see shared/icons.ts). Empty string: the first letter. */
  icon: string
  /** The sidebar folder it sits in, or null for the top level. */
  folderId: string | null
}

/** A sidebar folder that groups accounts. One level deep. */
export interface AccountFolder {
  id: string
  name: string
  collapsed: boolean
  /** An icon id or emoji. Empty string: a plain folder glyph. */
  icon: string
  /** Icon tint, '#rrggbb', or '' for neutral. */
  color: string
}

/** Quick picks for an account icon; any emoji can be typed in as well. */
export const ACCOUNT_ICONS = [
  '🤖',
  '👾',
  '🦊',
  '🐙',
  '🐳',
  '🦉',
  '🐝',
  '🌵',
  '🔥',
  '⚡',
  '🌙',
  '⭐',
  '🚀',
  '🛠️',
  '💼',
  '🏠',
  '🎓',
  '🧪',
  '🎨',
  '📚',
  '💡',
  '🔒',
  '🧠',
  '👻'
] as const

export interface Pane {
  id: string
  /** null only for plain shell panes. */
  accountId: string | null
  cwd: string
  args: string[]
  shell: boolean
  title: string
  /** Continue the pane's conversation when Wraithgrid restores it (the per-pane toggle). */
  resume: boolean
  /** Something was sent to the agent, so there is a conversation to continue. */
  hasConversation: boolean
  /** Chat or terminal; shell panes and CLIs without a chat adapter are always terminals. */
  view: PaneView
  /** The chat view's conversation id, resumed when the pane starts again. */
  chatSessionId: string | null
  /** The chat's model (a CLI alias like `sonnet`); null: the account's default. */
  model: string | null
  /** The chat's effort level; null: the CLI's default. */
  effort: ChatEffort | null
  /** The chat's permission mode; null: the CLI's default (ask before edits). */
  chatMode: ChatMode | null
  /** The project team agent it was started as (#79), so Start team focuses it. */
  teamAgentId: string | null
  /** Shown in the sidebar's Pinned section; closing the chat unpins it. */
  pinned: boolean
  /** A chat's terminal drawer: shown or hidden, and its height; null/absent: never opened. */
  drawer: PaneDrawer | null
  /** Done for now: listed in its project's "Settled" group; new activity brings it back. */
  settled: boolean
  /** Hidden until then (ISO, UTC, `SNOOZE_UNTIL_PATTERN`) in the "Snoozed" group; null: not. */
  snoozeUntil: string | null
  /** When its last turn ended (ms); null: none since this was saved. Auto-settle reads it. */
  lastTurnAt: number | null
}

/** A snooze's wake time as `Date#toISOString` writes it; the same check in Rust (config.rs). */
export const SNOOZE_UNTIL_PATTERN = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/

/** Named commands saved on a project, each run in a terminal in its folder. */
export const PROJECT_ACTIONS_MAX = 20
export const PROJECT_ACTION_NAME_MAX = 40
export const PROJECT_ACTION_COMMAND_MAX = 2000

export interface ProjectAction {
  id: string
  name: string
  /** One shell line, typed into a new terminal in the project's folder. */
  command: string
  /** An icon id (the project icon set) or ''. */
  icon: string
}

/** The shell docked under a chat: its own host pty, `drawerPaneId`. */
export interface PaneDrawer {
  open: boolean
  /** In CSS px; drawn at most DRAWER_MAX_SHARE of the pane. */
  height: number
}
export const DRAWER_HEIGHT_DEFAULT = 280
export const DRAWER_HEIGHT_MIN = 180
/** Saved heights above this are a bad value (the pane clamps lower anyway). */
export const DRAWER_HEIGHT_SAVED_MAX = 4000
export const DRAWER_MAX_SHARE = 0.75
const DRAWER_SUFFIX = '-drawer'

/** The host pty id of a pane's drawer shell (still an id: `[A-Za-z0-9_-]`, ≤ 64). */
export function drawerPaneId(paneId: string): string {
  return `${paneId.slice(0, 64 - DRAWER_SUFFIX.length)}${DRAWER_SUFFIX}`
}

/** The pane a pty belongs to: a drawer's chat, else the id itself. Same in Rust (config.rs). */
export function drawerOwnerId(ptyId: string): string {
  return ptyId.endsWith(DRAWER_SUFFIX) ? ptyId.slice(0, -DRAWER_SUFFIX.length) : ptyId
}

const SIDE_SUFFIX = '-side'

/** The chat session id of a pane's side chat (a temporary chat docked in it, never saved). */
export function sidePaneId(paneId: string): string {
  return `${paneId.slice(0, 64 - SIDE_SUFFIX.length)}${SIDE_SUFFIX}`
}

/** True for a side chat's session id: it has no saved view and no checkpoints. */
export function isSidePaneId(id: string): boolean {
  return id.endsWith(SIDE_SUFFIX)
}

/**
 * The pane an id belongs to, for its account, folder, machine and PORT: a drawer's or side
 * chat's pane, else the id itself. Same in Rust (`pane_owner` in config.rs).
 */
export function ownerPaneId(id: string): string {
  return isSidePaneId(id) ? id.slice(0, -SIDE_SUFFIX.length) : drawerOwnerId(id)
}

/** Agents saved on a project and started together (#79). */
export const TEAM_MAX = 8

/** One agent of a project's team: started as a chat titled with its role. */
export interface TeamAgent {
  id: string
  role: string
  accountId: string | null
  model: string | null
  effort: ChatEffort | null
  chatMode: ChatMode | null
  /** Sent as its first message when it starts; '' = none. */
  prompt: string
  /** Its own git worktree on `team/<role>`, or the project's folder (shared with the others). */
  folder: 'worktree' | 'shared'
}

export type SplitDir = 'row' | 'col'

export type LayoutNode =
  | { type: 'pane'; paneId: string }
  | { type: 'empty'; slotId: string }
  | { type: 'split'; dir: SplitDir; sizes: number[]; children: LayoutNode[] }

export interface Workspace {
  id: string
  name: string
  /** An icon id or emoji. Empty string: the first letter. */
  icon: string
  /** Icon tint, '#rrggbb', or '' for neutral. */
  color: string
  /** Every pane in the workspace. Panes missing from `layout` are hidden, not closed. */
  panes: Pane[]
  layout: LayoutNode | null
  /** The machine its panes run on (H5); null: this computer. */
  machineId: string | null
  /** The project's folder: where its new chats start. '' = none picked. */
  folder: string
  /** Web preview (#74): its dev server command and fixed address ('' = read from its output). */
  preview: { command: string; url: string }
  /** Default account for its new chats; null: the app-wide default. */
  accountId: string | null
  /** Chats closed here, newest first: the project screen's History, reopened from there. */
  history: ArchivedChat[]
  /** Its team (#79): agents started together; [] = none. */
  team: TeamAgent[]
  /** New panes start on a branch of their own, a git worktree (#162): the dialog's last choice. */
  worktreePanes: boolean
  /** What a new worktree gets (#168): files copied, a command run, its own PORT. */
  worktreeSetup: WorktreeSetup
  /** The PORT given to each worktree folder made here. */
  worktreePorts: WorktreePort[]
  /** Races (#168): one prompt to several agents, each on its own worktree. */
  races: Race[]
  /** Its actions: named commands run in a terminal in its folder; [] = none. */
  actions: ProjectAction[]
  /** When it was made (ms); missing on projects from before it was kept. */
  createdAt?: number
}

export const RACE_RUNNERS_MIN = 2
export const RACE_RUNNERS_MAX = 4
export const RACES_MAX = 4
export const RACE_PROMPT_MAX = 4000

/** One agent of a race: a chat pane on its own worktree branch `race/<slug>-<n>`. */
export interface RaceRunner {
  id: string
  paneId: string
  accountId: string
  model: string | null
  branch: string
  /** Its worktree folder, as the pane has it. */
  dir: string
}

/** The same prompt from the same commit to 2–4 runners (#168), compared, then one kept. */
export interface Race {
  id: string
  prompt: string
  createdAt: number
  /** Where it started: the folder whose branch a winner is merged into, at commit `sha`. */
  base: { cwd: string; branch: string | null; sha: string }
  runners: RaceRunner[]
  /** The runner that was kept; null while the race is open. */
  keptId: string | null
}

/** A closed chat, kept so it can be reopened and carry on (its saved view keeps its id). */
export interface ArchivedChat {
  pane: Pane
  closedAt: number
}

/** History entries kept per project; older ones are dropped with their saved views. */
export const HISTORY_MAX = 100

/** Another computer whose Wraithgrid runs this workspace's panes, reached with `ssh` (H5). */
export interface Machine {
  id: string
  name: string
  /** What `ssh` connects to: a Host from ~/.ssh/config, or [user@]host. */
  sshHost: string
}

export interface Settings {
  fontFamily: TerminalFont
  fontSize: number
  /** The whole app's zoom factor, 0.67–2. */
  uiZoom: number
  /** Dark, light, or follow the OS; which theme each mode draws is themeDark / themeLight. */
  theme: ThemePreference
  themeDark: string
  themeLight: string
  /** `theme` keeps the theme's own accent. */
  accent: AccentName | 'theme'
  terminalPalette: TerminalPalette
  defaultAccountId: string | null
  defaultCwd: string
  /** Folders pinned at the top of the New chat folder picker. */
  pinnedFolders: string[]
  sidebarCollapsed: boolean
  /** Projects whose chats show as a dropdown in the sidebar (#67). */
  sidebarOpenProjects: string[]
  /** Expanded sidebar width in px; dragged from its right edge. */
  sidebarWidth: number
  /** Changes (git diff) panel width in px; dragged from its left edge. */
  diffWidth: number
  /**
   * 'overall': each provider's accounts share one brain in ~/.wraithgrid/shared/<cli>
   * (claude: CLAUDE.md, skills…; codex: AGENTS.md, skills…). 'per-account': each keeps its own.
   */
  sharedMode: SharedMode
  /** Ask GitHub for a newer release once at startup. */
  checkUpdatesOnLaunch: boolean
  /** OS notification when a pane you aren't looking at finishes or needs approval. */
  notifyPanes: boolean
  /** After a turn, a chat at its account's limit carries on as the next account (#61): asking first (#161), on its own, or not at all. */
  autoSwitchMode: AutoSwitchMode
  /** The limit, in percent of the 5-hour or weekly window, that counts as reached. */
  autoSwitchAt: number
  /** The shell plain shell panes run: a path or a name on PATH. Empty: automatic. */
  shellPath: string
  /** Arguments for `shellPath`, e.g. `--login -i` for Git Bash. */
  shellArgs: string[]
  /** Binary overrides for the non-claude CLIs; a missing or empty entry is found on PATH. */
  cliPaths: Partial<Record<AgentCli, string>>
  /**
   * Changed keys only, by command: a chord string (`mod+shift+KeyN`, key codes; saved before
   * `when` existed and still written when only the chord changed) or `{ chord, when }`.
   */
  shortcuts: Partial<Record<ShortcutId, ShortcutSetting>>
  /**
   * Local mod folders (claude plugins under development) that every claude pane loads,
   * passed as CLAUDE_CODE_PLUGIN_DIRS. May start with `~`.
   */
  modDirs: string[]
  /** Draw visible terminals with the GPU, so frame-rate redraws (mod animations) stay smooth. */
  gpuTerminal: boolean
  /** Closing the window with agents running (ADR 0001); `ask` until the user remembers one. */
  onWindowClose: CloseMode
  /** Let `wraithgrid list|read|send|wait|new|split|stop` reach panes (H6). Off by default. */
  cliAccess: boolean
  /** No longer read: chat-capable agent panes always open as chats (#110). */
  newPaneView: PaneView
  /** Saved terminal views of chat-capable panes were turned into chats once (#110). */
  chatOnlyMigrated: boolean
  /** Model and effort new chats start with; null: the CLI's default. */
  chatModel: string | null
  chatEffort: ChatEffort | null
  /** Permission mode for new chats; null: ask before edits. */
  chatMode: ChatMode | null
  /** The settings screen's options (#174): a table of simple values, src/shared/prefs.ts. */
  prefs: Prefs
}

export const CONFIG_VERSION = 1

export interface Config {
  version: typeof CONFIG_VERSION
  /** Override for the claude binary. Empty string means auto-detect from PATH. */
  claudePath: string
  accounts: Account[]
  accountFolders: AccountFolder[]
  workspaces: Workspace[]
  machines: Machine[]
  activeWorkspace: string
  recentFolders: string[]
  settings: Settings
  /** Scheduled chats (#77). */
  schedules: ScheduledJob[]
}

/**
 * `done`: a run finished while the user looked elsewhere; it turns `idle` once seen.
 * `background`: a chat's turn ended but work it started still runs (#39).
 */
export type PaneStatus =
  'starting' | 'running' | 'background' | 'idle' | 'done' | 'approval' | 'exited' | 'login'

export const PANE_STATUS_LABEL: Record<PaneStatus, string> = {
  starting: 'starting',
  running: 'running',
  background: 'in background',
  idle: 'idle',
  done: 'done',
  approval: 'needs approval',
  exited: 'exited',
  login: 'login needed'
}
