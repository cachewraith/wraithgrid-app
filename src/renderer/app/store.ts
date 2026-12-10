import { playSound } from '../lib/sounds'
import { moveItem } from '../lib/reorder'
import { EMPTY_THREAD, addNotice, newThread } from '../lib/chat-thread'
import { threadFromCli } from '../lib/cli-sessions'
import { crossedLimit, mayNotify, maySound, mayToast } from '../lib/notify-rules'
import type { PrefKey, Prefs } from '@shared/prefs'
import type { SettingsPageId } from '../lib/settings-page'
import { withoutStopped, type RunKind, type RunningSnapshot } from '../lib/running'
import { createStore, type StoreApi } from 'zustand/vanilla'
import type {
  AccountMods,
  Announcement,
  AnnouncementsEvent,
  AppInfo,
  ClaudeDetectResult,
  CliAction,
  CliActionResult,
  CliSession,
  DiffSourceKind,
  GitActionResult,
  GitStatus,
  GitWorktreeResult,
  ModInfo,
  PtyExitEvent,
  ReleaseNotesView,
  SharedReportEntry,
  UnsupportedVersion,
  UpdateAvailable,
  UpdateCheckResult,
  UpdateProgress,
  WraithApi
} from '@shared/ipc-contract'
import { aliveChatSchema, hostPaneSchema, parseRows } from '@shared/ipc-contract'
import {
  AGENT_CLI_LABEL,
  AGENT_PROVIDER_LABEL,
  AGENT_CLI_SPECS,
  CONTINUE_AS_CLIS,
  DIALOG_LOGIN_CLIS
} from '@shared/agent-clis'
import type {
  ApprovalDecision,
  ChatAnswers,
  ChatAccountInfo,
  ChatDrop,
  ChatEffort,
  ChatMode,
  ChatImage,
  ChatModel
} from '@shared/chat'
import { baseName, contractHome, expandHome, slugify } from '@shared/paths'
import { activityInterval, activityPaused } from '@shared/background-activity'
import { PROJECT_ICON_ID } from '@shared/project-icons'
import { defaultConfig } from '@shared/schema'
import { type AccountLimits, EMPTY_USAGE, type UsageData } from '@shared/usage'
import {
  BUILT_IN_THEMES,
  pickTheme,
  withAccent,
  type AppTheme,
  type ThemeFile
} from '@shared/themes'
import {
  ACCOUNT_COLORS,
  type Account,
  type AgentCli,
  type Config,
  type LayoutNode,
  type Pane,
  type PaneDrawer,
  type PaneStatus,
  type TeamAgent,
  type PaneView,
  resolveTheme,
  type Settings,
  type SharedMode,
  type ThemeName,
  type Workspace,
  type Race,
  type RaceRunner,
  type ProjectAction,
  HISTORY_MAX,
  DRAWER_HEIGHT_DEFAULT,
  DRAWER_HEIGHT_MIN,
  DRAWER_HEIGHT_SAVED_MAX,
  drawerOwnerId,
  drawerPaneId,
  isSidePaneId,
  ownerPaneId,
  sidePaneId,
  RACES_MAX,
  RACE_PROMPT_MAX,
  RACE_RUNNERS_MAX,
  RACE_RUNNERS_MIN,
  TEAM_MAX
} from '@shared/types'
import { isLocalUrl, PREVIEW_LOG_MAX } from '@shared/preview'
import { SCHEDULES_MAX } from '@shared/schedule'
import {
  assignWorktreePort,
  defaultWorktreeSetup,
  withPort,
  worktreePortOf,
  WORKTREE_PORTS_MAX,
  type WorktreeSetup
} from '@shared/worktree-setup'

/** How often scheduled jobs are checked (#77). */
const SCHEDULE_TICK_MS = 15_000
/** Settle and snooze offer Undo for this long. */
const HIDE_UNDO_MS = 5000
/** A chat closed to History comes back unpinned, unsettled and awake. */
const UNLISTED = { pinned: false, settled: false, snoozeUntil: null, lastTurnAt: null } as const
import {
  isWorktreeCwd,
  maybeWorktreeCwd,
  planTeam,
  projectFolder,
  teamBranch,
  teamPaneIds,
  teamWarnings
} from '../lib/team'
import { neighborInDirection, type Direction } from '../layout/focus'
import { buildPreset, type PresetId } from '../layout/presets'
import {
  autoGrid,
  normalizeLayout,
  paneIds,
  placeNewPane,
  removePane,
  setSizesAt,
  split,
  swapPanes,
  type Path
} from '../layout/tree'
import { keepMessage, raceBranch, raceSlug } from '../lib/race'
import { buildHandoff, buildRewindSeed } from '../lib/chat-handoff'
import { forkDivider, forkItems, forkSeed, forkTitle, sideSeed } from '../lib/fork'
import {
  codeRewindNotice,
  rewindDivider,
  touchesChat,
  touchesFiles,
  type RewindMode
} from '../lib/rewind'
import { decideSwitch, isLimitError, nextAccount, peakUse } from '../lib/auto-switch'
import {
  dueAction,
  nextRun,
  settleOf,
  toLocal,
  withRun,
  type ScheduledJob,
  type ScheduleRun
} from '@shared/schedule'
import { newId } from '../lib/ids'
import type { ChatBus } from '../lib/chat-bus'
import type { PtyBus } from '../lib/pty-bus'
import type { RectRegistry } from '../lib/scheduling'
import { StaggeredQueue } from '../lib/scheduling'
import { turnFailed, waitsItsTurn, type QueuedMessage } from '../lib/chat-queue'
import { lastReplyText, titleFromReply } from '../lib/chat-title'
import { makeQuote, splitQuotes, withQuotes } from '../lib/quotes'
import { clearDraft, loadDraft, localStore, saveDraft } from '../lib/drafts'
import {
  LATER_MS,
  alertPlan,
  announcementNotice,
  cleanAnnouncement,
  markNotified,
  markSeen,
  readSeen,
  sortAnnouncements,
  updateNotice,
  wasNotified
} from '../lib/live-alerts'
import { actionInput, upsertAction } from '../lib/project-actions'
import { autoSettleIds, dueSnoozes, isWakeChange, wakeLabel, wakePatch } from '../lib/snooze'
import { RESUME_TEXT, atLimitPlan, dueResumes, limitResetAt } from '../lib/at-limit'
import { CLEANUP_EVERY_MS, cleanupCandidates, cleanupNotice } from '../lib/worktree-cleanup'
import { lastTurnEdits } from '../lib/turn-edits'
import { KeepAwake, isWorking } from '../lib/keep-awake'
import { deriveStatus, lastErrorLine } from '../lib/status'
import { setShortcutBindings } from './shortcuts'
import { eventName, track } from '../lib/usage-track'
import { clockTime } from '../lib/time'

export interface ExitInfo {
  code: number
  signal: number | null
  at: number
  message: string | null
  /** The process never started (bad binary, missing folder). */
  spawnError: boolean
}

export interface PaneRuntime {
  requested: boolean
  started: boolean
  pid: number | null
  status: PaneStatus
  exit: ExitInfo | null
  /** Opened from an account's Login action. */
  loginFlow: boolean
  /** The user pressed "Run /login" in the banner. */
  loginStarted: boolean
  /** When it last ran (the sidebar's "2m"); null until it has, this session. */
  activeAt: number | null
  /** When this window started its process (the Running page's "since"); null when it reattached. */
  startedAt: number | null
}

/** `project`: the active workspace's chats and history (the sidebar's project click). */
/** `race`: the Race view (#168) of `raceId`. */
export type View =
  | 'grid'
  | 'project'
  | 'accounts'
  | 'mods'
  | 'mcp'
  | 'settings'
  | 'usage'
  | 'scheduled'
  | 'running'
  | 'race'
export type AccountsMode = 'list' | 'add' | 'import'
export type AccountResult = { ok: true; id: string } | { ok: false; error: string }
export type Modal =
  /** `branchFrom`: a pane whose repo the new pane gets a branch of (a worktree, #162). */
  /** `accountId`: open with this account picked (the Accounts page's "Open a pane"). */
  | { kind: 'newPane'; slotId: string | null; branchFrom?: string; accountId?: string }
  | { kind: 'shortcuts' }
  /** Send feedback (server#46); `report` fills it in for a chat that crashed. */
  | { kind: 'feedback'; report?: { title: string; log: string } }
  | { kind: 'profile' }
  | { kind: 'workspaces' }
  /** `git`: open on Git repository, filled in from a `wraithgrid://clone` link. */
  | { kind: 'newProject'; git?: NewProjectGit }
  | { kind: 'removeAccount'; accountId: string }
  | { kind: 'palette' }
  | { kind: 'removeWorktree'; cwd: string; title: string }
  | { kind: 'deleteChat'; wsId: string; paneId: string }
  | { kind: 'switchChatAccount'; paneId: string; accountId: string }
  /** Rewind to before a user message of a chat (#170). */
  | { kind: 'rewind'; paneId: string; itemId: string }
  | { kind: 'login'; accountId: string }
  /**
   * `at`: where it was opened (a right-click); null: centred (the palette). `open`: the branch
   * opens in a new pane on its own worktree instead of being checked out here (#162).
   */
  | {
      kind: 'branches'
      paneId: string
      at: { x: number; y: number } | null
      mode?: 'switch' | 'open'
    }
  | { kind: 'projectIcon'; wsId: string }
  /** Before Start team (#79) when an agent's account is missing or at its limit. */
  | { kind: 'startTeam'; wsId: string; only: string | null }
  /** Before Stop team when an agent is working. */
  | { kind: 'stopTeam'; wsId: string }
  /** New or edit a scheduled job (#77); null: new. */
  | { kind: 'job'; jobId: string | null }
  /** Race this prompt (#168): from a chat's box (`paneId`) or the palette (null). */
  | { kind: 'race'; paneId: string | null; prompt: string; focus?: 'runners' }
  /** Keep one runner of a race, then clean up the others. */
  | { kind: 'raceKeep'; raceId: string; runnerId: string }

/** Commit / pull / push picked in the top bar's Git menu (#162), done in the Changes panel. */
export interface GitAsk {
  id: number
  paneId: string
  what: 'commit' | 'pull' | 'push'
}

/** A source the Changes panel opens on, asked from outside it (a turn's View diff). */
export interface DiffSourceAsk {
  id: number
  paneId: string
  source: DiffSourceKind
}

/** A chat at its account's limit, waiting for an answer before it switches account (#161). */
/** An in-app note (Settings → In-app notes); a click shows its chat. */
export interface Toast {
  id: string
  paneId: string
  title: string
  body: string
}
/** In-app notes on screen at once. */
const TOASTS_MAX = 3

export interface SwitchAsk {
  paneId: string
  fromId: string
  /** Where it would go; null: no other account of its CLI has room. */
  toId: string | null
  reason: string
  /** The limit refused the last message: it is sent again after the switch. */
  resend: boolean
}

export interface NewProjectInput {
  name: string
  /** The project's folder; '' = none picked. */
  folder: string
  /** Default account for its chats; null: the app-wide default. */
  accountId: string | null
  /** Where its panes run (H5); null: this computer. */
  machineId: string | null
  /** Open the first chat right away (needs a folder and an account). */
  startChat: boolean
  /** Put in the first chat's message box, not sent (a link's question). */
  prompt?: string
}

/** A repository to clone, as a `wraithgrid://clone` link gave it (lib/deep-link.ts). */
export interface NewProjectGit {
  repo: string
  branch: string | null
  prompt: string
}

/** One runner to start in a race (#168): an account (its CLI) and a model. */
export interface RaceTarget {
  accountId: string
  model: string | null
}

export interface StartRaceInput {
  wsId: string
  /** The folder whose HEAD every runner starts from, and whose branch a winner joins. */
  cwd: string
  prompt: string
  targets: RaceTarget[]
  /** Every runner's permission mode; null: the app's default. */
  mode: ChatMode | null
}

export interface NewPaneInput {
  accountId: string | null
  cwd: string
  args: string[]
  shell: boolean
  slotId: string | null
  /** 'terminal' for a `wraithgrid new` pane; agent panes are chats otherwise (#110). */
  view?: PaneView
  /** A team agent's start (#79): its role as the title, its model/effort/mode, its id. */
  team?: Pick<Pane, 'title' | 'model' | 'effort' | 'chatMode' | 'teamAgentId'>
}

/**
 * A side chat docked in a chat pane: a temporary session (`sidePaneId`) with the pane's
 * account, CLI, model and folder, seeded with the conversation so far. Its thread is in ChatBus.
 */
export interface SideChat {
  /** Its chat session id, `<paneId>-side`. */
  id: string
  /** Which opening this is: a start that answers after a close is dropped. */
  gen: number
  started: boolean
  /** Why it could not start or stopped; null while fine. */
  error: string | null
}

export interface AppState {
  ready: boolean
  config: Config
  info: AppInfo
  claude: ClaudeDetectResult | null
  /** What the last change to CLAUDE.md/skills sharing did, for Settings to show. */
  sharedReport: SharedReportEntry[] | null
  runtime: Record<string, PaneRuntime>
  /** Preview panes' dev servers (#74), by pane id. */
  previews: Record<string, PreviewState>
  /** Reports handed to a chat's box (a preview's), by chat pane id, until the box takes them. */
  chatDrops: Record<string, ChatDrop>
  /** Where a chat moved before its first message came from (#176). */
  chatFrom: Record<string, string>
  /** Messages waiting for a chat's turn to end, oldest first (`whileWorking`). */
  chatQueue: Record<string, QueuedMessage[]>
  view: View
  /** The race the Race view shows (#168). */
  raceId: string | null
  accountsMode: AccountsMode
  modal: Modal | null
  /** Switches waiting for an answer, one dialog at a time, oldest first (#161). */
  switchAsks: SwitchAsk[]
  /** What was just removed and can be put back, for a few seconds; only the latest. */
  undo: { id: string; text: string; run: () => void; ms?: number; plain?: boolean } | null
  /** Settings → In-app notes: a chat that finished or waits, while another one is in view. */
  toasts: Toast[]
  focusedPaneId: string | null
  /** The pane under the pointer (the sidebar's usage follows it). */
  hoverPaneId: string | null
  zoomedPaneId: string | null
  closingPaneId: string | null
  /** Chats whose terminal drawer shell is mounted (running, maybe hidden), by pane id. */
  drawerLive: Record<string, true>
  /** Side chats open in a chat pane, by that pane's id; never saved. */
  sideChats: Record<string, SideChat>
  /** What main and the pty host run now (the Running page and its count); null until asked. */
  running: RunningSnapshot | null
  /** Workspaces whose panes have been started this session. */
  activated: Record<string, true>
  /** The OS light/dark setting, used when the theme is `system`. */
  systemTheme: ThemeName
  update: {
    checking: boolean
    result: UpdateCheckResult | null
    /** An in-app install in progress, and the last one's error. */
    install: UpdateProgress
    installError: { error: string; manual: boolean } | null
    /** Release notes for About (installed + earlier versions), kept across updates. */
    notes: ReleaseNotesView | null
    /** "Updated to …" shown once after an update; null once seen or dismissed. */
    updatedTo: string | null
  }
  /** What the live checks found (lib/live-alerts.ts): the bars and notes over the main area. */
  alerts: {
    /** The release the update bar offers; null: none, or Update alerts is off. */
    update: UpdateAvailable | null
    /** Later: the bar stays hidden until then (this run only). */
    laterUntil: number
    /** A background download of this version runs first; the alert waits for it. */
    waiting: string | null
    /** This version is below the server's minimum: a bar that stays. */
    unsupported: UnsupportedVersion | null
    /** Important announcements not dismissed yet, newest first. */
    important: Announcement[]
    /** Quiet notes (update/info) until dismissed. */
    notes: Announcement[]
    /** Whose announcements these are (seen ids are kept per user). */
    userId: string | null
  }
  /** A Settings section to scroll to once, then cleared. */
  settingsAnchor: 'updates' | null
  /** A project page section to open and scroll to once, then cleared. */
  projectAnchor: 'cliSessions' | null
  /** The settings page shown (#174). */
  settingsPage: SettingsPageId
  /** Branch and change count per pane, polled for the active workspace. */
  git: Record<string, GitStatus>
  /** The diff panel beside the grid, showing the focused pane's folder. */
  diffOpen: boolean
  /** The top bar's Git menu asked the Changes panel to commit, pull or push (#162); it takes it. */
  gitAsk: GitAsk | null
  /** A chat's View diff asked the Changes panel for a source (Last turn); it takes it. */
  diffSourceAsk: DiffSourceAsk | null
  /** Each account's plan and models, as its CLI said when a chat last started (not saved). */
  accountInfo: Record<string, { info: ChatAccountInfo | null; models: ChatModel[] }>
  /** Installed mods per claude account, as each account's CLI last listed them. */
  mods: { loading: boolean; accounts: AccountMods[] | null }
  /** Built-in themes, then the user's from ~/.wraithgrid/themes. */
  themes: AppTheme[]
  /** The theme editor's draft (#24): drawn over the whole app while it is open. */
  themeDraft: ThemeFile | null
  /** Theme files that could not be loaded, and why. */
  themeProblems: { file: string; error: string }[]
  /** Chat usage and plan limits from main; limits also update live from chat events. */
  usage: UsageData

  init(): Promise<void>
  updateConfig(fn: (c: Config) => Config): void

  // panes
  requestStart(paneId: string): void
  createPane(input: NewPaneInput): string
  closePane(paneId: string, force?: boolean): void
  cancelClose(): void
  /** Hides the Undo notice, and puts back what it offers if asked. */
  closeUndo(id: string, putBack: boolean): void
  /** Hides an in-app note; `open`: its chat is shown too. */
  closeToast(id: string, open: boolean): void
  /** Deletes a chat, asking first unless Settings → Confirm before deleting a chat is off. */
  requestDeleteChat(wsId: string, paneId: string): void
  /** Adds or replaces an agent of a project's team (#79); it applies from its next start. */
  saveTeamAgent(wsId: string, agent: TeamAgent): void
  removeTeamAgent(wsId: string, agentId: string): void
  /**
   * Opens the team's agents as chats (`only`: one of them), focusing the open ones; asks first
   * when an account is missing or at its limit, unless `force`.
   */
  startTeam(wsId: string, opts?: { only?: string | null; force?: boolean }): Promise<void>
  /** Closes the team's panes (their chats go to History); asks first if one is working. */
  stopTeam(wsId: string, force?: boolean): void
  /**
   * Makes a worktree and sets it up (#168): its own PORT, the project's files copied, its setup
   * command run in the background (a chat's first message waits for it). `wsId` null: active.
   */
  makeWorktree(
    wsId: string | null,
    cwd: string,
    branch: string,
    opts?: { reuse?: boolean; from?: 'new' | 'local' | 'remote'; base?: string | null }
  ): Promise<GitWorktreeResult>
  /** A worktree folder was removed: its PORT is free again. */
  forgetWorktree(dir: string): void
  setWorktreeSetup(wsId: string, setup: WorktreeSetup): void
  /** Shows a chat in the sidebar's Pinned section, or takes it out. */
  togglePin(paneId: string): void
  /** Done for now: into its project's Settled group (it keeps running), with Undo. */
  settlePane(paneId: string): void
  /** Hidden in its project's Snoozed group until `at` (ms), with Undo. */
  snoozePane(paneId: string, at: number): void
  /** Back in the main list: unsettled and no longer snoozed. */
  wakePane(paneId: string): void
  /** Brings back the chats whose snooze has run out. */
  tickSnoozes(): void
  /**
   * Every schedule tick: chats that carry on at their limit's reset, auto-settle of idle chats
   * and (once a day) the idle-worktree cleanup, each as Settings has them.
   */
  tickChats(): void
  /** Adds a project action, or replaces the one with its id (max PROJECT_ACTIONS_MAX). */
  saveProjectAction(wsId: string, action: ProjectAction): void
  removeProjectAction(wsId: string, actionId: string): void
  /** Opens a terminal in the project's folder that runs the action; its pane id. */
  runProjectAction(wsId: string, actionId: string): string | null
  /** One prompt to 2–4 runners on fresh `race/…` worktrees (#168); an error, or null. */
  startRace(input: StartRaceInput): Promise<string | null>
  openRace(raceId: string): void
  /** Merge/cherry-pick a runner into the race's source branch, or keep it as a pane. */
  keepRaceRunner(
    raceId: string,
    runnerId: string,
    how: 'merge' | 'cherry-pick' | 'pane'
  ): Promise<GitActionResult>
  /** Closes runners' panes and deletes their worktrees and branches (dirty ones only forced). */
  discardRaceRunners(
    raceId: string,
    items: { runnerId: string; force: boolean }[]
  ): Promise<{ runnerId: string; error: string | null }[]>
  /** The race is over: forgotten (its panes and worktrees stay as they are). */
  finishRace(raceId: string): void
  /** A preview of a runner's worktree, on its own port. */
  openRunnerPreview(raceId: string, runnerId: string): void
  /** Adds or replaces a scheduled job (#77) and works out its next run. */
  saveJob(job: ScheduledJob): void
  deleteJob(id: string): void
  setJobEnabled(id: string, enabled: boolean): void
  /** Runs a job now, off its schedule (its next run stays). */
  runJobNow(id: string): void
  /** Checks every job: runs the due ones, records missed and finished runs. */
  tickSchedules(): void
  /** "Send later" (#77): sends the text in this chat at a time, or when its limit resets. */
  queueMessage(paneId: string, text: string, when: number | 'reset'): void
  restartPane(paneId: string): void
  /** Notes that a prompt was sent to an agent pane, so a restore can continue it. */
  markConversation(paneId: string): void
  /** The per-pane "continue the conversation on restore" toggle. */
  setPaneResume(paneId: string, resume: boolean): void
  /** Shows or hides a chat's terminal drawer (`open` omitted: toggles); hiding keeps its shell. */
  toggleDrawer(paneId: string, open?: boolean): void
  setDrawerHeight(paneId: string, height: number): void
  /** Starts (or, first after launch, reattaches) the drawer's shell; its Terminal calls it. */
  startDrawer(paneId: string): void
  /** Ends the drawer's shell and hides the drawer. */
  killDrawer(paneId: string): void
  /** Chat or terminal (ADR 0002): stops the pane's process and starts it in the other view. */
  setPaneView(paneId: string, view: PaneView): void
  chatSend(paneId: string, text: string, images: ChatImage[]): void
  /** From the message box: sent, or kept until the running turn ends (`whileWorking`). */
  chatSubmit(paneId: string, text: string, images: ChatImage[]): void
  /** A waiting message: sent now, or dropped. */
  sendQueued(paneId: string, id: number): void
  dropQueued(paneId: string, id: number): void
  chatApprove(
    paneId: string,
    reqId: string,
    decision: ApprovalDecision,
    answers?: ChatAnswers
  ): void
  chatInterrupt(paneId: string): void
  /**
   * Moves a chat that has no message yet to another folder and starts its agent there (#176);
   * false once it has one.
   */
  chatMove(paneId: string, cwd: string): boolean
  /** Starts a new chat's agent again after it could not start, on an empty view. */
  chatRetry(paneId: string): void
  /**
   * Makes a worktree from the current branch, moves this new chat there and sends its first
   * message once the agent runs; an error to show (the message is then back in the box), or null.
   */
  chatSendInWorktree(paneId: string, text: string, images: ChatImage[]): Promise<string | null>
  /**
   * Starts a new conversation in a chat pane (#182). One with messages goes to the project's
   * History, and the chat carries on under a new pane id in the same place. Returns the id the
   * chat now has, or null when an answer is still running (it says so in the chat).
   */
  chatNew(paneId: string): string | null
  /** Switches a chat's model; a running chat switches at once. */
  chatSetModel(paneId: string, model: string | null): void
  /** Switches a chat's permission mode; live when it runs, else at its next start. */
  chatSetMode(paneId: string, mode: ChatMode): void
  /** Sets a chat's effort; the chat restarts and carries on the conversation. */
  chatSetEffort(paneId: string, effort: ChatEffort | null): void
  /**
   * Carries the chat on as another account of its CLI (claude, codex): its conversation is
   * copied there, then the
   * chat restarts as that account and resumes. Returns why it could not, or null.
   */
  chatSwitchAccount(paneId: string, accountId: string): Promise<string | null>
  /**
   * Rewinds a chat to before user message `itemId` (#170): its files (`code`), its
   * conversation in a new session (`chat`), or both. Returns why it could not, or null.
   */
  chatRewind(paneId: string, itemId: string, mode: RewindMode): Promise<string | null>
  /**
   * Forks a chat: a new chat in the same project with the same account, CLI, model and folder,
   * titled "<title> (fork)", whose first message carries the conversation up to and including
   * reply `replyId` (all of it for null). The original is untouched. Returns the new pane id,
   * or null (said in the chat) when it could not.
   */
  forkChat(paneId: string, replyId: string | null): string | null
  /**
   * Asks in the chat's side chat: opens it (seeded with the conversation so far) unless it is
   * open, then sends `question` with `quote` above it; '' only opens it. Returns why it could
   * not, or null.
   */
  openSideChat(paneId: string, question: string, quote: string | null): Promise<string | null>
  /** A message typed in the side chat's own box. */
  sideChatSend(paneId: string, text: string, images?: ChatImage[]): void
  sideChatInterrupt(paneId: string): void
  /** Closes the side chat and ends its session (its CLI stops; nothing is kept). */
  closeSideChat(paneId: string): void
  /** Asks main and the host what runs now, for the Running page. */
  refreshRunning(): Promise<void>
  /**
   * Stops something the Running page lists: a chat's CLI (the chat stays and resumes on its
   * next message), a side chat, a terminal's process, a dev server. `id`: its process id.
   */
  stopRunning(kind: RunKind, id: string): void
  /** Opens a project's screen: its open chats and history. */
  openProject(wsId: string): void
  /** Reopens a closed chat from History; it carries on its conversation. */
  reopenChat(wsId: string, paneId: string): void
  /** The active project's page, scrolled to "From claude and codex" (opened). */
  openCliSessions(): void
  clearProjectAnchor(): void
  /**
   * Opens a session a CLI keeps on disk as a chat in project `wsId`: it resumes that session and
   * shows its past messages. An error to show, or null.
   */
  openCliSession(wsId: string, row: CliSession): Promise<string | null>
  /** Deletes a chat, open (stops it, not archived) or in History, with its saved view. */
  deleteChat(wsId: string, paneId: string): void
  /** The pane's name in its header and the sidebar; empty goes back to the folder name. */
  renamePane(paneId: string, title: string): void
  focusPane(paneId: string | null): void
  /** The pointer came over a pane (`on`) or left it. */
  hoverPane(paneId: string, on: boolean): void
  focusDirection(dir: Direction): void
  toggleZoom(paneId?: string): void
  /** Types into a terminal pane as if from the keyboard. */
  typeInPane(paneId: string, text: string): void
  runLogin(paneId: string): void
  /** Switches to the pane's workspace, puts it in the grid if hidden, and focuses it. */
  revealPane(paneId: string): void
  refreshGit(): Promise<void>
  /** Checks out a branch in a pane's folder; returns git's error, or null. */
  switchBranch(
    paneId: string,
    kind: 'local' | 'remote' | 'create',
    name: string
  ): Promise<string | null>
  toggleDiff(open?: boolean): void
  /** Opens the Changes panel to commit, pull or push the pane's repo, with its usual confirm. */
  askGit(paneId: string, what: GitAsk['what']): void
  /** The Changes panel took the ask. */
  takeGitAsk(id: number): void
  /** Opens the Changes panel on the pane's folder, showing `source` (a turn's View diff). */
  openDiffSource(paneId: string, source: DiffSourceKind): void
  takeDiffSourceAsk(id: number): void
  /**
   * A new chat in the pane's project with `prompt` in its box, unsent (an issue's Start a
   * chat); returns an error to show, or null.
   */
  startChatWith(paneId: string, prompt: string): string | null
  /**
   * A new pane like `paneId` (account, view) on a branch of its own: a worktree on a new
   * branch, or on one the repo has (#162). Returns git's error, or null.
   */
  openBranchPane(
    paneId: string,
    from: 'new' | 'local' | 'remote',
    name: string
  ): Promise<string | null>
  /** A notification the pane's program asked its terminal for (e.g. a mod's `$.ui.notify`). */
  paneNotice(paneId: string, title: string, body: string): void

  // layout
  applyPreset(id: PresetId): void
  showAllPanes(): void
  swap(a: string, b: string): void
  setSplitSizes(path: Path, sizes: number[]): void

  // workspaces
  switchWorkspace(id: string): void
  switchWorkspaceIndex(index: number): void
  /** Creates a project (workspace) from the New project dialog; returns an error to show, or null. */
  createProject(input: NewProjectInput): string | null
  renameWorkspace(id: string, name: string): void
  /** Puts a project at `index` in the list (#179); clamped, an unknown id does nothing. */
  moveWorkspace(id: string, index: number): void
  /** A project's icon (#80): `set:name`, or '' for the plain folder. */
  setWorkspaceIcon(id: string, icon: string): void
  /** The project's folder, where its new chats start (#109); '' = none. */
  setWorkspaceFolder(id: string, folder: string): void
  /** The project's web preview (#74): focuses it, or opens one beside the focused pane. */
  openPreview(wsId: string): Promise<void>
  /** Saves the command (and fixed address, '' = from its output), then starts the server. */
  previewStart(paneId: string, command?: string, url?: string): Promise<void>
  previewStop(paneId: string): void
  /**
   * Hands a preview's screenshot and report to the project's last-used chat (a new one when it
   * has none), unsent; returns an error to show, or null.
   */
  previewAttach(paneId: string, drop: Omit<ChatDrop, 'id'>): string | null
  takeChatDrop(paneId: string): void
  /** Runs a workspace's panes on a machine (H5), or here with null; only while it has none. */
  setWorkspaceMachine(id: string, machineId: string | null): void
  /** Adds a machine reached over ssh; returns an error to show, or null. */
  addMachine(name: string, sshHost: string): string | null
  /** Removes a machine; its workspaces run here again (their panes there keep running). */
  removeMachine(id: string): void
  deleteWorkspace(id: string): void

  // accounts
  addAccount(name: string, color: string, cli?: AgentCli): Promise<string | null>
  /** Makes a config dir and adds the account (not signed in yet for claude); its id or why not. */
  createAccount(name: string, cli: AgentCli): Promise<AccountResult>
  /** An existing config dir as an account of `cli`; it is used in place, never copied. */
  importAccount(dir: string, cli?: AgentCli): AccountResult
  /** Name, color or folder of one account; a blank name is ignored. */
  updateAccount(id: string, patch: Partial<Pick<Account, 'name' | 'color' | 'folderId'>>): void
  renameAccount(id: string, name: string): void
  /** null moves the account out of any folder. */
  moveAccountToFolder(id: string, folderId: string | null): void
  createFolder(name: string): string | null
  renameFolder(id: string, name: string): void
  toggleFolder(id: string): void
  /** The folder's accounts move to the top level; none are removed. */
  deleteFolder(id: string): void
  removeAccount(id: string, deleteDir: boolean): Promise<string | null>
  markSignedIn(id: string): void
  /** 'overall' links ~/.claude into every account; 'per-account' takes the links out. */
  setSharedMode(mode: SharedMode): Promise<string | null>
  /** Restarts every started claude pane, e.g. so a new CLAUDE.md or skill is picked up. */
  restartClaudePanes(): number
  /** Signs an account in: a dialog for claude, a pane running the CLI's own login otherwise. */
  loginAccount(id: string): void
  /** Opens a pane running the CLI so it can sign in there. */
  loginInTerminal(id: string): void

  // mods
  loadMods(): Promise<void>
  /** Enables or disables one listed mod; resolves an error message, or null. */
  setModEnabled(accountId: string, mod: ModInfo, enabled: boolean): Promise<string | null>

  loadUsage(): Promise<void>

  // themes
  loadThemes(): Promise<void>
  /** Draws this theme now; it also becomes the theme for its mode when following the OS. */
  chooseTheme(id: string): void
  /** Asks for a theme file and adds it; resolves an error message, or null. */
  importTheme(): Promise<string | null>
  /** Shows a draft theme live (null: back to the chosen one). */
  setThemeDraft(t: ThemeFile | null): void
  /** Saves the draft as a new theme and switches to it; returns why it could not, or null. */
  saveThemeDraft(): Promise<string | null>
  deleteTheme(id: string): Promise<string | null>

  /**
   * The answer to a switch question (#161): `switch` carries the chat on as the asked account
   * (or the next with room, if that one filled up meanwhile); `stay` leaves it. `dontAsk` turns
   * asking off: later switches happen on their own.
   */
  answerSwitch(paneId: string, answer: 'switch' | 'stay', dontAsk?: boolean): void

  // settings
  updateSettings(patch: Partial<Settings>): void
  /** One option of the settings screen (src/shared/prefs.ts). */
  setPref<K extends PrefKey>(key: K, value: Prefs[K]): void
  setClaudePath(path: string): void
  detectClaude(): Promise<void>
  setSystemTheme(theme: ThemeName): void
  checkForUpdates(reason: 'launch' | 'manual'): Promise<void>
  /** Downloads the newest release; it then waits (`ready`) for restartToUpdate. */
  installUpdate(): Promise<void>
  /** Installs the downloaded release; the app restarts. */
  restartToUpdate(): Promise<void>
  cancelUpdate(): void
  /** Hides the one-time "Updated to …" notice. */
  dismissUpdated(): void
  /** A newer release from a live or launch check: status bar, then bar/notification as set. */
  liveUpdate(u: UpdateAvailable): void
  /** Later on the update bar: hidden for 24 h or until the next launch. */
  laterUpdate(): void
  /** A notification was clicked: show its bar again. */
  liveReveal(kind: 'update' | 'note'): void
  liveUnsupported(u: UnsupportedVersion): void
  liveAnnouncements(e: AnnouncementsEvent): void
  /** Closes an announcement's bar or note for good. */
  dismissAnnouncement(id: string): void

  // ui
  setView(view: View): void
  /** Shows the next chat waiting for an answer, after the focused one. */
  revealNextApproval(): void
  /** Settings on one page; Accounts, MCP servers and Mods are their own views. */
  openSettings(page: SettingsPageId): void
  setAccountsMode(mode: AccountsMode): void
  openModal(modal: Modal): void
  closeModal(): void
  toggleSidebar(): void
  /** Opens Settings at the updates section. */
  showUpdates(): void
  clearSettingsAnchor(): void
}

export interface StoreDeps {
  api: WraithApi
  bus: PtyBus
  chat: ChatBus
  rects: RectRegistry
  now?: () => number
  /** Whether the window has the user's attention; notifications only fire when it doesn't. */
  windowFocused?: () => boolean
}

/** A pane must have worked this long before going quiet counts as "finished". */
export const NOTIFY_MIN_RUN_MS = 8000
/** Git status refresh for the active workspace's panes. */
const GIT_POLL_MS = 5000

// ---- Selectors ---------------------------------------------------------------------

export function activeWorkspace(s: Pick<AppState, 'config'>): Workspace {
  const { workspaces, activeWorkspace: id } = s.config
  return workspaces.find((w) => w.id === id) ?? workspaces[0]!
}

export function findPane(config: Config, paneId: string): { ws: Workspace; pane: Pane } | null {
  for (const ws of config.workspaces) {
    const pane = ws.panes.find((p) => p.id === paneId)
    if (pane) return { ws, pane }
  }
  return null
}

/** The theme being drawn: the user's pick, or the OS setting for `system`. */
/** The pane the grid shows alone (one chat, not zoomed): its header is the top row (#89). */
export function soloPaneId(s: Pick<AppState, 'config' | 'view' | 'zoomedPaneId'>): string | null {
  if (s.view !== 'grid') return null
  const ws = activeWorkspace(s)
  if (s.zoomedPaneId && ws.panes.some((p) => p.id === s.zoomedPaneId)) return null
  return ws.layout?.type === 'pane' ? ws.layout.paneId : null
}

export function currentTheme(s: Pick<AppState, 'config' | 'systemTheme'>): ThemeName {
  return resolveTheme(s.config.settings.theme, s.systemTheme === 'dark')
}

const drawnCache = new WeakMap<AppTheme, Map<string, ThemeFile>>()

/** The theme being drawn, with the accent laid over it. Same inputs, same object. */
export function drawnTheme(
  s: Pick<AppState, 'config' | 'systemTheme' | 'themes'> & { themeDraft?: ThemeFile | null }
): ThemeFile {
  if (s.themeDraft) return s.themeDraft
  const mode = currentTheme(s)
  const { themeDark, themeLight, accent } = s.config.settings
  const t = pickTheme(s.themes, mode === 'dark' ? themeDark : themeLight, mode)
  let byAccent = drawnCache.get(t)
  if (!byAccent) drawnCache.set(t, (byAccent = new Map()))
  let d = byAccent.get(accent)
  if (!d) byAccent.set(accent, (d = withAccent(t, accent)))
  return d
}

/** Same rule as the config schema's ssh host: no leading `-`, no spaces or quotes. */
const SSH_HOST = /^[A-Za-z0-9_.@%:[\]][A-Za-z0-9_.@%:[\]-]*$/

export function accountById(config: Config, id: string | null): Account | undefined {
  return id ? config.accounts.find((a) => a.id === id) : undefined
}

/**
 * How a pane is shown. Chat only for an agent pane whose CLI has a chat adapter and runs
 * on this computer (ADR 0002); everything else is a terminal, whatever was saved.
 */
export function paneView(config: Config, paneId: string): PaneView {
  const found = findPane(config, paneId)
  if (found?.pane.view === 'preview') return 'preview'
  if (!found || found.pane.shell || found.pane.view !== 'chat' || found.ws.machineId)
    return 'terminal'
  const cli = accountById(config, found.pane.accountId)?.cli ?? 'claude'
  return AGENT_CLI_SPECS[cli].chat ? 'chat' : 'terminal'
}

/** Whether the pane could be shown as a chat (the header's Chat/Terminal switch). */
export function canChat(config: Config, paneId: string): boolean {
  const found = findPane(config, paneId)
  if (!found || found.pane.shell || found.ws.machineId) return false
  return AGENT_CLI_SPECS[accountById(config, found.pane.accountId)?.cli ?? 'claude'].chat
}

/** A pane's name before anyone named it: its folder (`home` for ~), or `shell`. */
export function autoTitle(pane: Pick<Pane, 'shell' | 'cwd'>): string {
  return pane.shell ? 'shell' : baseName(pane.cwd) === '~' ? 'home' : baseName(pane.cwd)
}

/**
 * A chat's name from its first message, like a chat app's history: one line, long enough to
 * fill a header alone on screen; narrower places cut it themselves.
 */
export function titleFromMessage(text: string): string {
  const line = text.replace(/\s+/g, ' ').trim()
  if (line.length <= 100) return line
  const cut = line.slice(0, 100)
  const word = cut.lastIndexOf(' ')
  return `${(word > 50 ? cut.slice(0, word) : cut).replace(/[\s,.;:!?-]+$/, '')}…`
}

/** Six or more visible panes switch to the compact 8-pane density. */
export const DENSE_PANE_COUNT = 6

export function visiblePaneIds(s: Pick<AppState, 'config' | 'zoomedPaneId'>): string[] {
  const ws = activeWorkspace(s)
  if (s.zoomedPaneId && ws.panes.some((p) => p.id === s.zoomedPaneId)) return [s.zoomedPaneId]
  return paneIds(ws.layout)
}

export function nextFreeColor(accounts: Account[]): string {
  const used = new Set(accounts.map((a) => a.color.toLowerCase()))
  const free = ACCOUNT_COLORS.find((c) => !used.has(c.value))
  return (free ?? ACCOUNT_COLORS[accounts.length % ACCOUNT_COLORS.length]!).value
}

function uniqueSlug(base: string, taken: Set<string>): string {
  let slug = base || 'account'
  for (let i = 2; taken.has(slug); i++) slug = `${base || 'account'}-${i}`
  return slug
}

/** A preview pane's dev server, as the view shows it (#74). */
export interface PreviewState {
  state: 'idle' | 'starting' | 'running' | 'stopped'
  /** Where the page loads from: the project's fixed address, or the first one the server printed. */
  url: string
  log: string[]
  exitCode: number | null
  error: string | null
}

export function freshPreview(): PreviewState {
  return { state: 'idle', url: '', log: [], exitCode: null, error: null }
}

function freshRuntime(extra: Partial<PaneRuntime> = {}): PaneRuntime {
  return {
    requested: false,
    started: false,
    pid: null,
    status: 'starting',
    exit: null,
    loginFlow: false,
    loginStarted: false,
    activeAt: null,
    startedAt: null,
    ...extra
  }
}

function withWorkspace(config: Config, wsId: string, fn: (w: Workspace) => Workspace): Config {
  return { ...config, workspaces: config.workspaces.map((w) => (w.id === wsId ? fn(w) : w)) }
}

/** Repairs every workspace's tree against its panes; a missing tree is auto-arranged. */
export function normalizeWorkspaces(config: Config): Config {
  return {
    ...config,
    workspaces: config.workspaces.map((w) => {
      const ids = w.panes.map((p) => p.id)
      const layout = normalizeLayout(w.layout, ids) ?? autoGrid(ids)
      return { ...w, layout }
    })
  }
}

const RESTART_MARK = (t: Date): string =>
  `\r\n\x1b[2m— restarted ${t.toTimeString().slice(0, 5)} —\x1b[0m\r\n`

// ---- Store -------------------------------------------------------------------------

export function createAppStore({
  api,
  bus,
  chat,
  rects,
  now = () => Date.now(),
  windowFocused = () => typeof document === 'undefined' || document.hasFocus()
}: StoreDeps): StoreApi<AppState> {
  const startQueue = new StaggeredQueue(150, now)
  /** When each pane last started running, to tell real work from a brief redraw. */
  const runningSince = new Map<string, number>()
  /** Panes started at least once since launch (created here, or restored and started). */
  const spawned = new Set<string>()
  /** Drawer shells asked for since launch: only the first may reattach to a kept one. */
  const drawersAsked = new Set<string>()
  /** Team agents' role prompts, sent when their chat has started. */
  const firstMessages = new Map<string, string>()
  /** Project actions' commands, typed into their new terminal once its shell is up. */
  const startCommands = new Map<string, string>()
  /** The pictures that go with one. */
  const firstImages = new Map<string, ChatImage[]>()
  /** When each pane's last unseen run ended (its "done" status). */
  const doneAt = new Map<string, number>()
  /** Panes just switched between chat and terminal: the next start continues the conversation. */
  const switched = new Set<string>()
  /** Terminals opened to sign in (#110): they turn into chats once the account is signed in. */
  const signInPanes = new Set<string>()
  /** Each project's last focused chat: where a preview's report goes (#74). */
  const lastChat = new Map<string, string>()
  /** Chats stopped by the user: what waits for them stays until the next turn ends well. */
  const stoppedTurns = new Set<string>()
  /**
   * Chats whose CLI the Running page stopped: the view stays usable, and the next message
   * starts the CLI again (resuming the conversation by its session id) before it goes.
   */
  const parked = new Set<string>()
  /** Chats named from their first message, waiting for the first reply's name (#183): that name. */
  const replyTitles = new Map<string, string>()
  let queuedIds = 0
  let sideGens = 0
  /** Side chat messages typed before its CLI was up, by chat pane id. */
  const sidePending = new Map<string, { text: string; images: ChatImage[] }[]>()
  const awake = new KeepAwake((on) => api.window.keepAwake?.(on))
  /** Worktree setups still running (#168), by folder: a chat's first message waits for its own. */
  const setups = new Map<string, Promise<void>>()
  /** Chats that carry on by themselves when their account's limit resets, by when (ms). */
  const resumes = new Map<string, number>()
  /** When the idle-worktree cleanup last ran (ms): at most once a day. */
  let cleanedAt = 0

  /** False only when the CLI's model list says the chosen model has no effort levels. */
  const takesEffort = (models: ChatModel[], model: string | null): boolean => {
    const m = models.find((x) => x.value === (model ?? 'default'))
    return !m || m.efforts.length > 0
  }

  const store = createStore<AppState>()((set, get) => {
    const patchRuntime = (paneId: string, patch: Partial<PaneRuntime>): void => {
      const cur = get().runtime[paneId]
      if (!cur) return
      set({ runtime: { ...get().runtime, [paneId]: { ...cur, ...patch } } })
    }

    /**
     * A newer release to tell about (lib/live-alerts.ts): the update bar, and the notification
     * once per version while the window is in the background; `ready`: downloaded already.
     */
    const raiseUpdate = (u: UpdateAvailable, ready: boolean): void => {
      const { prefs } = get().config.settings
      const version = u.latest.version
      const storage = localStore()
      const focused = windowFocused()
      const plan = alertPlan(prefs, {
        already: wasNotified(storage, version),
        focused,
        at: new Date()
      })
      if (!plan.bar) return
      set({ alerts: { ...get().alerts, update: u } })
      if (plan.notify) {
        const n = updateNotice(version, ready)
        api.notify.app('update', n.title, n.body)
      }
      // Seen: in a notification, or in the bar with the window in front. In the quiet hours it
      // stays unannounced, so a later check can still notify.
      if (plan.notify || focused) markNotified(storage, version)
    }

    /** Changes one pane's saved fields, wherever its workspace is. */
    const patchPane = (paneId: string, patch: Partial<Pane>): void => {
      const found = findPane(get().config, paneId)
      if (!found) return
      get().updateConfig((c) =>
        withWorkspace(c, found.ws.id, (w) => ({
          ...w,
          panes: w.panes.map((p) => (p.id === paneId ? { ...p, ...patch } : p))
        }))
      )
    }

    // Switching account at the limit (#61): the chat carries on as `to` via "Continue as…" (the
    // whole conversation goes with it); a turn the limit refused is sent again there, once.
    // Shared by the automatic switch and the answer to its question (#161).
    const switching = new Set<string>()
    const toldNoneLeft = new Set<string>()
    /** Panes whose question was answered Stay, by the account they stayed on. */
    const declined = new Map<string, string>()
    const runSwitch = async (
      paneId: string,
      to: Account,
      reason: string,
      resend: boolean
    ): Promise<void> => {
      const last = [...chat.thread(paneId).items]
        .reverse()
        .find((it) => it.kind === 'user' || it.kind === 'handoff')
      switching.add(paneId)
      chat.notice(paneId, 'info', `${reason}: switching to ${to.name}`)
      const err = await get().chatSwitchAccount(paneId, to.id)
      switching.delete(paneId)
      if (err) {
        chat.notice(paneId, 'error', `Could not switch to ${to.name}: ${err}`)
        return
      }
      if (resend && (last?.kind === 'user' || last?.kind === 'handoff') && last.text.trim()) {
        // Once the new account's chat is up (a few seconds at most).
        const until = now() + 30_000
        const wait = setInterval(() => {
          if (get().runtime[paneId]?.started) {
            clearInterval(wait)
            if (last.kind === 'handoff') chat.sendPreparedHandoff(paneId)
            else get().chatSend(paneId, last.text, [])
          } else if (now() > until) clearInterval(wait)
        }, 200)
      }
    }
    /** Queues a question for a pane, replacing any it already had. */
    const askSwitch = (ask: SwitchAsk): void =>
      set({ switchAsks: [...get().switchAsks.filter((a) => a.paneId !== ask.paneId), ask] })

    /**
     * Restarts a chat without a word in the view: its conversation resumes by id. For start-up
     * flags (effort), and for a CLI that can't stop a turn or switch model/mode live (agy).
     */
    const restartChatQuietly = (paneId: string): void => {
      if (!get().runtime[paneId]?.requested) return
      api.chat.stop(paneId, false)
      set({ runtime: { ...get().runtime, [paneId]: freshRuntime({ requested: true }) } })
      startQueue.push(() => void spawn(paneId))
    }

    const spawnChat = async (paneId: string, pane: Pane): Promise<void> => {
      switched.delete(paneId)
      parked.delete(paneId)
      await chat.load(paneId)
      if (!pane.accountId) return
      const res = await api.chat.start({
        paneId,
        accountId: pane.accountId,
        cwd: pane.cwd,
        args: pane.args,
        sessionId: pane.chatSessionId,
        // A conversation begun in the terminal view carries on here.
        continueLast: !pane.chatSessionId && pane.hasConversation && pane.resume,
        model: pane.model,
        effort: takesEffort(chat.thread(paneId).models, pane.model) ? pane.effort : null,
        mode: pane.chatMode
      })
      if (!get().runtime[paneId]) {
        if (res.ok) api.chat.stop(paneId, false)
        return
      }
      if (res.ok) {
        patchRuntime(paneId, {
          started: true,
          pid: res.pid,
          exit: null,
          startedAt: res.attached ? null : now()
        })
        track(eventName('cli', accountById(get().config, pane.accountId)?.cli ?? 'claude'))
        if (
          !pane.hasConversation &&
          !chat.thread(paneId).seed &&
          chat.thread(paneId).items.some((it) => it.kind === 'handoff')
        ) {
          chat.sendPreparedHandoff(paneId)
          get().markConversation(paneId)
        }
        // A team agent's role prompt goes once its chat runs (#79).
        const first = firstMessages.get(paneId)
        if (first) {
          firstMessages.delete(paneId)
          // A new worktree's install first (#168): the agent may run what it needs.
          const setup = setups.get(pane.cwd)
          if (setup) await setup
          const pictures = firstImages.get(paneId) ?? []
          firstImages.delete(paneId)
          if (get().runtime[paneId]?.started) get().chatSend(paneId, first, pictures)
        }
      } else {
        chat.notice(paneId, 'error', res.error)
        track('error.chat.start')
        patchRuntime(paneId, {
          started: false,
          pid: null,
          status: 'exited',
          exit: { code: -1, signal: null, at: now(), message: res.error, spawnError: true }
        })
      }
    }

    /**
     * Types a project action's command into its new terminal once the shell has drawn
     * something (its prompt), or after 3 s; a shell reads what was typed before its prompt
     * anyway, the wait only keeps the echo after the prompt.
     */
    const typeWhenReady = (paneId: string, command: string): void => {
      const from = now()
      const tick = (): void => {
        if (!get().runtime[paneId]) return
        if (!(bus.activity(paneId)?.lastOutputAt ?? 0) && now() - from < 3000) {
          setTimeout(tick, 50)
          return
        }
        setTimeout(() => {
          if (get().runtime[paneId]) bus.input(paneId, actionInput(command))
        }, 120)
      }
      tick()
    }

    const spawn = async (paneId: string): Promise<void> => {
      const found = findPane(get().config, paneId)
      if (!found) return
      const { pane } = found
      // A preview runs its dev server from its own view, when there is a command to run.
      if (pane.view === 'preview') return patchRuntime(paneId, { started: true, status: 'idle' })
      if (paneView(get().config, paneId) === 'chat') return spawnChat(paneId, pane)
      const { cols, rows } = bus.size(paneId)
      // Only a pane's first start after launch resumes; a restart or a new pane starts fresh.
      const restored = !spawned.has(paneId)
      spawned.add(paneId)
      const fromChat = switched.delete(paneId)
      const cli = accountById(get().config, pane.accountId)?.cli ?? 'claude'
      bus.setApprovalPattern(paneId, pane.shell ? null : AGENT_CLI_SPECS[cli].approval)
      const res = await api.pty.create({
        paneId,
        accountId: pane.shell ? null : pane.accountId,
        cwd: pane.cwd,
        args: pane.args,
        shell: pane.shell,
        resume: (restored || fromChat) && !pane.shell && pane.resume && pane.hasConversation,
        attach: restored && !fromChat,
        cols,
        rows
      })
      // The pane may have been closed while the process was starting.
      if (!get().runtime[paneId]) {
        if (res.ok) api.pty.kill(paneId)
        return
      }
      if (res.ok && res.exit) {
        // Reattached to a pane that ended while Wraithgrid was closed.
        patchRuntime(paneId, { started: true, pid: res.pid, exit: null })
        onExit({ paneId, exitCode: res.exit.exitCode, signal: res.exit.signal })
      } else if (res.ok) {
        // A first start after launch may have reattached to a kept process: its age is unknown.
        patchRuntime(paneId, {
          started: true,
          pid: res.pid,
          exit: null,
          startedAt: restored ? null : now()
        })
        track(pane.shell ? 'feature.terminal.shell' : eventName('cli', cli))
        const command = startCommands.get(paneId)
        startCommands.delete(paneId)
        if (command) typeWhenReady(paneId, command)
      } else {
        track('error.pane.start')
        bus.writeLocal(paneId, `\x1b[31m${res.error}\x1b[0m\r\n`)
        patchRuntime(paneId, {
          started: false,
          pid: null,
          status: 'exited',
          exit: { code: -1, signal: null, at: now(), message: res.error, spawnError: true }
        })
      }
    }

    const onExit = (e: PtyExitEvent): void => {
      if (!get().runtime[e.paneId]) return
      // The terminal this pane had before it switched to chat.
      if (paneView(get().config, e.paneId) === 'chat') return
      // The link to its machine dropped: Restart first tries to reattach, as at launch.
      if (e.disconnected) spawned.delete(e.paneId)
      if (e.disconnected || e.error)
        track(e.disconnected ? 'error.pane.disconnected' : 'error.pane.spawn')
      patchRuntime(e.paneId, {
        status: 'exited',
        exit: {
          code: e.exitCode,
          signal: e.signal,
          at: now(),
          message: e.error ?? lastErrorLine(bus.tail(e.paneId)),
          spawnError: false
        }
      })
    }

    /** `wraithgrid new|split` (H6): picks the account, workspace and folder, then adds the pane. */
    const runCliAction = (action: CliAction): CliActionResult => {
      // As if typed: Enter in the pane means it has a conversation to resume after a restart.
      if (action.kind === 'sent') {
        if (!findPane(get().config, action.paneId)) return { ok: false, error: 'No such pane.' }
        get().markConversation(action.paneId)
        return { ok: true, paneId: action.paneId }
      }
      const c = get().config
      const byName = <T extends { id: string; name: string }>(
        list: T[],
        q: string
      ): T | undefined =>
        list.find((x) => x.id === q) ?? list.find((x) => x.name.toLowerCase() === q.toLowerCase())
      let base: Pane | undefined
      if (action.kind === 'split') {
        const found = findPane(c, action.paneId)
        if (!found) return { ok: false, error: `No pane ${action.paneId}.` }
        get().switchWorkspace(found.ws.id)
        get().focusPane(found.pane.id)
        base = found.pane
      } else if (action.workspace) {
        const ws = byName(c.workspaces, action.workspace)
        if (!ws) return { ok: false, error: `No workspace "${action.workspace}".` }
        get().switchWorkspace(ws.id)
      }
      const shell = action.shell ?? base?.shell ?? false
      let accountId: string | null = null
      if (!shell) {
        const focused = findPane(get().config, get().focusedPaneId ?? '')?.pane
        const account = action.account
          ? byName(c.accounts, action.account)
          : (accountById(c, (base ?? focused)?.accountId ?? null) ?? c.accounts[0])
        if (!account)
          return {
            ok: false,
            error: action.account ? `No account "${action.account}".` : 'Add an account first.'
          }
        accountId = account.id
      }
      const paneId = get().createPane({
        accountId,
        cwd: action.cwd ?? base?.cwd ?? '~',
        args: shell ? [] : (action.args ?? base?.args ?? []),
        shell,
        slotId: null,
        // The command line drives panes through the pty host, where chat panes do not run.
        view: 'terminal'
      })
      set({ view: 'grid' })
      return { ok: true, paneId }
    }

    /** Ids of the Git menu's asks to the Changes panel (#162). */
    let gitAskSeq = 0

    const placePane = (ws: Workspace, paneId: string, slotId: string | null): LayoutNode => {
      const focused = get().focusedPaneId
      const r = focused ? rects.get(focused) : undefined
      return placeNewPane(ws.layout, paneId, {
        slotId,
        targetId: focused,
        dir: r && r.height > r.width ? 'col' : 'row'
      })
    }

    /** Results of finished setups, for a pane opened on that folder later. */
    const setupDone = new Map<string, string>()
    /** The chat on a worktree being set up says so, and how it went (#168). */
    const announceSetup = (paneId: string, cwd: string): void => {
      // Once per worktree: to the first chat opened on it.
      if (announced.has(cwd)) return
      const say = (): void => {
        const text = setupDone.get(cwd)
        if (!text || !findPane(get().config, paneId)) return
        announced.add(cwd)
        chat.notice(paneId, text.startsWith('!') ? 'error' : 'info', text.replace(/^!/, ''))
      }
      const run = setups.get(cwd)
      if (run) {
        chat.notice(paneId, 'info', 'Setting up this worktree…')
        // After the pane is in the config (this runs before it is added).
        void run.then(() => setTimeout(say, 0))
      } else if (setupDone.has(cwd)) setTimeout(say, 0)
    }
    const announced = new Set<string>()

    const addPaneToActive = (
      input: NewPaneInput,
      runtimeExtra: Partial<PaneRuntime> = {},
      /** A scheduled run (#77): into that project, without taking the focus or the view. */
      quietIn: string | null = null
    ): string => {
      const s = get()
      const ws =
        (quietIn && s.config.workspaces.find((w) => w.id === quietIn)) || activeWorkspace(s)
      const id = newId('p')
      const account = accountById(s.config, input.shell ? null : input.accountId)
      // Signing in happens in the CLI's own screen, so a login pane is a terminal.
      const signIn = !input.shell && (!!runtimeExtra.loginFlow || (!!account && !account.signedIn))
      if (signIn) signInPanes.add(id)
      const pane: Pane = {
        id,
        accountId: input.shell ? null : input.accountId,
        cwd: input.cwd,
        args: input.shell ? [] : input.args,
        shell: input.shell,
        title: autoTitle(input),
        resume: true,
        hasConversation: false,
        view: signIn ? 'terminal' : (input.view ?? 'chat'),
        chatSessionId: null,
        model: s.config.settings.chatModel,
        effort: s.config.settings.chatEffort,
        chatMode: s.config.settings.chatMode,
        teamAgentId: null,
        pinned: false,
        drawer: null,
        settled: false,
        snoozeUntil: null,
        lastTurnAt: null,
        ...input.team
      }
      spawned.add(id)
      announceSetup(id, input.cwd)
      const layout = placePane(ws, id, input.slotId)
      const recent = [input.cwd, ...s.config.recentFolders.filter((f) => f !== input.cwd)].slice(
        0,
        8
      )
      set({
        config: {
          ...withWorkspace(s.config, ws.id, (w) => ({ ...w, panes: [...w.panes, pane], layout })),
          recentFolders: recent
        },
        runtime: { ...s.runtime, [id]: freshRuntime(runtimeExtra) },
        ...(quietIn
          ? { activated: { ...s.activated, [ws.id]: true as const } }
          : { focusedPaneId: id, zoomedPaneId: null, view: 'grid' as const, modal: null })
      })
      return id
    }

    /** An in-app note (Settings → In-app notes); the newest few only. */
    const showToast = (paneId: string, title: string, body: string): void =>
      set({
        toasts: [
          ...get().toasts.filter((t) => t.paneId !== paneId),
          { id: newId('t'), paneId, title, body }
        ].slice(-TOASTS_MAX)
      })

    /** Only for what can truly be put back: `run` restores it exactly. */
    const offerUndo = (text: string, run: () => void, ms?: number): void =>
      set({ undo: { id: newId('u'), text, run, ms } })

    /** Settle or snooze, with an Undo that puts both flags back as they were. */
    const hidePane = (
      paneId: string,
      patch: Pick<Pane, 'settled' | 'snoozeUntil'>,
      text: string
    ): void => {
      const pane = findPane(get().config, paneId)?.pane
      if (!pane) return
      const before = { settled: pane.settled, snoozeUntil: pane.snoozeUntil }
      patchPane(paneId, patch)
      offerUndo(text, () => patchPane(paneId, before), HIDE_UNDO_MS)
    }

    const dropJob = (id: string): void =>
      get().updateConfig((c) => ({ ...c, schedules: c.schedules.filter((j) => j.id !== id) }))

    /** A History chat back into its project, without switching to it (a scheduled run). */
    const reopenQuiet = (wsId: string, paneId: string): boolean => {
      const s = get()
      const ws = s.config.workspaces.find((w) => w.id === wsId)
      const entry = ws?.history.find((h) => h.pane.id === paneId)
      if (!ws || !entry || findPane(s.config, paneId)) return false
      spawned.delete(paneId)
      set({
        config: withWorkspace(s.config, wsId, (w) => ({
          ...w,
          panes: [...w.panes, { ...entry.pane, resume: true }],
          layout: placePane(w, paneId, null),
          history: w.history.filter((h) => h.pane.id !== paneId)
        })),
        runtime: { ...s.runtime, [paneId]: freshRuntime() },
        activated: { ...s.activated, [wsId]: true }
      })
      return true
    }

    // ---- Scheduled chats (#77) ---------------------------------------------------------
    const patchJob = (id: string, fn: (j: ScheduledJob) => ScheduledJob): void =>
      get().updateConfig((c) => ({
        ...c,
        schedules: c.schedules.map((j) => (j.id === id ? fn(j) : j))
      }))
    /** The account window's reset, for `reset` jobs and for waiting at a limit. */
    const resetOf = (job: ScheduledJob): number | null => {
      const l = get().usage.limits[job.accountId]
      if (!l) return null
      if (job.when.kind === 'reset') return l[job.when.window]?.resetsAt ?? null
      const times = [l.fiveHour?.resetsAt, l.sevenDay?.resetsAt].filter(
        (t): t is number => typeof t === 'number' && t > now()
      )
      return times.length ? Math.max(...times) : null
    }
    /** When it runs next after `after`: a reset job waits a little past the reset. */
    const nextOf = (job: ScheduledJob, after: number): number | null => {
      if (job.when.kind !== 'reset') return nextRun(job.when, after)
      const r = resetOf(job)
      return r !== null && r + 30_000 > after ? r + 30_000 : null
    }
    const RUN_BUSY: PaneStatus[] = ['running', 'starting', 'approval', 'background']
    /** Runs this launch started (`jobId:at`); only these may notify "done" (#117). */
    const liveRuns = new Set<string>()

    /** Starts one run of a job; returns the run to record. */
    const startJobRun = (job: ScheduledJob): ScheduleRun => {
      const s = get()
      const at = now()
      const ws = s.config.workspaces.find((w) => w.id === job.wsId)
      let account = accountById(s.config, job.accountId)
      if (!ws || !account)
        return {
          at,
          result: 'failed',
          paneId: null,
          note: ws ? 'account missing' : 'project missing'
        }
      const last = job.runs[0]
      if (last?.result === 'running' && last.paneId) {
        const st = s.runtime[last.paneId]?.status
        if (st && RUN_BUSY.includes(st))
          return { at, result: 'skipped', paneId: last.paneId, note: 'previous run still going' }
      }
      if ((peakUse(s.usage.limits[account.id], at)?.pct ?? 0) >= 100) {
        // A scheduled run has nobody to ask (#161): Ask first switches it on its own too.
        const other =
          job.atLimit === 'switch' && s.config.settings.autoSwitchMode !== 'off'
            ? nextAccount(
                s.config.accounts,
                account,
                s.usage.limits,
                at,
                s.config.settings.autoSwitchAt,
                s.config.settings.prefs.switchOrder
              )
            : null
        if (!other)
          return { at, result: 'waiting', paneId: null, note: `${account.name} is at its limit` }
        account = other
      }
      if (job.target.kind === 'chat') {
        const paneId = job.target.paneId
        if (!findPane(s.config, paneId) && !reopenQuiet(job.wsId, paneId))
          return { at, result: 'failed', paneId: null, note: 'that chat is gone' }
        if (get().runtime[paneId]?.started) get().chatSend(paneId, job.prompt, [])
        else firstMessages.set(paneId, job.prompt)
        liveRuns.add(`${job.id}:${at}`)
        return { at, result: 'running', paneId, note: '' }
      }
      const cwd = projectFolder(ws)
      if (!cwd) return { at, result: 'failed', paneId: null, note: 'project has no folder' }
      const id = addPaneToActive(
        {
          accountId: account.id,
          cwd,
          args: [],
          shell: false,
          slotId: null,
          view: 'chat',
          team: {
            title: autoTitle({ shell: false, cwd }),
            model: job.model,
            effort: job.effort,
            chatMode: job.chatMode,
            teamAgentId: null
          }
        },
        {},
        ws.id
      )
      firstMessages.set(id, job.prompt)
      liveRuns.add(`${job.id}:${at}`)
      return {
        at,
        result: 'running',
        paneId: id,
        note: account.id === job.accountId ? '' : `as ${account.name}`
      }
    }

    /** A running run whose chat went quiet is done (or failed when its chat is gone). */
    const settleRun = (job: ScheduledJob): void => {
      const run = job.runs[0]
      if (run?.result !== 'running' || !run.paneId) return
      const s = get()
      const found = findPane(s.config, run.paneId)
      const st = s.runtime[run.paneId]?.status
      const thread = chat.thread(run.paneId)
      const end = settleOf(run, {
        live: liveRuns.has(`${job.id}:${run.at}`),
        pane: found
          ? 'open'
          : s.config.workspaces.some((w) => w.history.some((h) => h.pane.id === run.paneId))
            ? 'history'
            : 'gone',
        exited: st === 'exited',
        quiet:
          !firstMessages.has(run.paneId) &&
          !!found?.pane.hasConversation &&
          (st === 'idle' || st === 'done') &&
          !thread.busy &&
          !thread.background.length,
        now: now()
      })
      if (!end) return
      liveRuns.delete(`${job.id}:${run.at}`)
      patchJob(job.id, (j) => ({
        ...j,
        runs: [{ ...run, result: end.result, note: end.note }, ...j.runs.slice(1)]
      }))
      const rules = get().config.settings
      const at = new Date(now())
      if (end.notify && found && maySound('scheduled', rules, at)) {
        playSound(rules.prefs.notifySound, 'done', rules.prefs.notifyVolume)
        if (mayNotify('scheduled', rules, at, windowFocused()))
          api.notify.pane(
            run.paneId,
            `Scheduled run done · ${found.ws.name}`.slice(0, 120),
            job.prompt.slice(0, 200)
          )
      }
    }

    /** Limits from any source: kept, and one notification when an account nears one (#174). */
    const takeLimits = (accountId: string, limits: AccountLimits): void => {
      const s = get()
      const before = peakUse(s.usage.limits[accountId], now())?.pct ?? null
      set({ usage: { ...s.usage, limits: { ...s.usage.limits, [accountId]: limits } } })
      const after = peakUse(limits, now())?.pct ?? null
      const { prefs } = s.config.settings
      // A first reading says nothing new: the app just started.
      if (before === null || !crossedLimit(before, after, prefs.warnAt)) return
      const at = new Date(now())
      const account = accountById(s.config, accountId)
      const pane = s.config.workspaces
        .flatMap((w) => w.panes)
        .find((p) => p.accountId === accountId)
      if (!account || !pane) return
      if (mayToast('limit', s.config.settings, at, windowFocused()) && !attending(pane.id))
        showToast(
          pane.id,
          `${account.name} is at ${Math.round(after!)}%`,
          'It nears one of its limits.'
        )
      if (!maySound('limit', s.config.settings, at)) return
      playSound(prefs.notifySound, 'limit', prefs.notifyVolume)
      if (!mayNotify('limit', s.config.settings, at, windowFocused())) return
      api.notify.pane(
        pane.id,
        `${account.name} is at ${Math.round(after!)}%`,
        'It nears one of its limits.'
      )
    }

    /** A chat gone for good: its saved view and its unsent draft. */
    const forgetChat = (paneId: string): void => {
      api.chat.stop(paneId, true)
      clearDraft(localStore(), paneId)
    }
    /**
     * Ends a chat's drawer shell (closing the chat, `/new`, the kill icon) and unmounts its
     * terminal; `exited`: the shell ended by itself. The drawer's saved state is the caller's.
     */
    const endDrawer = (paneId: string, exited = false): void => {
      const id = drawerPaneId(paneId)
      api.pty.kill(id)
      bus.forget(id)
      if (exited) patchPane(paneId, { drawer: { ...drawerOf(paneId), open: false } })
      if (!get().drawerLive[paneId]) return
      const { [paneId]: _gone, ...drawerLive } = get().drawerLive
      set({ drawerLive })
    }
    /** Ends a chat's side chat, if one is open: its CLI stops and nothing of it is kept. */
    const endSideChat = (paneId: string): void => {
      const side = get().sideChats[paneId]
      sidePending.delete(paneId)
      if (!side) return
      api.chat.stop(side.id, true)
      chat.forget(side.id)
      const { [paneId]: _gone, ...sideChats } = get().sideChats
      set({ sideChats })
    }
    const patchSide = (paneId: string, gen: number, patch: Partial<SideChat>): void => {
      const side = get().sideChats[paneId]
      if (side?.gen !== gen) return
      set({ sideChats: { ...get().sideChats, [paneId]: { ...side, ...patch } } })
    }
    const drawerOf = (paneId: string): PaneDrawer =>
      findPane(get().config, paneId)?.pane.drawer ?? {
        open: false,
        height: DRAWER_HEIGHT_DEFAULT
      }

    /** Removes a pane; `archive` keeps it (and its saved chat view) in the project's History. */
    const dropPane = (paneId: string, archive = false): void => {
      // A History chat keeps its unsent draft for when it is reopened. After the box has gone:
      // its unmount writes what was typed in its last moments.
      if (!archive) setTimeout(() => clearDraft(localStore(), paneId), 0)
      startCommands.delete(paneId)
      api.pty.kill(paneId)
      endDrawer(paneId)
      endSideChat(paneId)
      api.chat.stop(paneId, !archive)
      if (get().previews[paneId]) {
        api.preview.stop(paneId)
        const { [paneId]: _gone, ...previews } = get().previews
        set({ previews })
      }
      chat.forget(paneId, archive)
      stoppedTurns.delete(paneId)
      if (get().chatQueue[paneId]) {
        const { [paneId]: _unsent, ...chatQueue } = get().chatQueue
        set({ chatQueue })
      }
      bus.forget(paneId)
      const s = get()
      const found = findPane(s.config, paneId)
      const runtime = { ...s.runtime }
      delete runtime[paneId]
      let config = s.config
      if (found) {
        // Closing a chat unpins it; reopened from History it comes back unpinned.
        const kept = archive
          ? [{ pane: { ...found.pane, ...UNLISTED }, closedAt: now() }, ...found.ws.history]
          : null
        // Past the limit, the oldest entries go, with their saved views.
        kept?.slice(HISTORY_MAX).forEach((h) => forgetChat(h.pane.id))
        config = withWorkspace(config, found.ws.id, (w) => ({
          ...w,
          panes: w.panes.filter((p) => p.id !== paneId),
          layout: removePane(w.layout, paneId),
          history: kept ? kept.slice(0, HISTORY_MAX) : w.history
        }))
      }
      const nextFocus =
        s.focusedPaneId === paneId
          ? (paneIds(activeWorkspace({ config }).layout)[0] ?? null)
          : s.focusedPaneId
      set({
        config,
        runtime,
        focusedPaneId: nextFocus,
        zoomedPaneId: s.zoomedPaneId === paneId ? null : s.zoomedPaneId,
        closingPaneId: s.closingPaneId === paneId ? null : s.closingPaneId
      })
    }

    /**
     * Archives a chat to its project's History and puts `next` (a new id) in its place: layout,
     * runtime, focus, zoom and waiting messages follow. The old id keeps its session and saved
     * view, so History reopens it on its own, and late events of its process can't reach the
     * new one. The caller starts `next` (its runtime is already marked requested).
     */
    const archiveAndReplace = (paneId: string, next: Pane): void => {
      const found = findPane(get().config, paneId)
      if (!found) return
      const id = next.id
      // The unsent draft carries on with the chat, under its new id.
      const store = localStore()
      const draft = loadDraft(store, paneId)
      if (draft) saveDraft(store, id, draft)
      clearDraft(store, paneId)
      api.chat.stop(paneId, false)
      chat.forget(paneId, true)
      api.pty.kill(paneId)
      endDrawer(paneId)
      endSideChat(paneId)
      bus.forget(paneId)
      stoppedTurns.delete(paneId)
      if (get().previews[paneId]) {
        api.preview.stop(paneId)
        const { [paneId]: _gone, ...previews } = get().previews
        set({ previews })
      }
      const s = get()
      const history = [
        { pane: { ...found.pane, ...UNLISTED }, closedAt: now() },
        ...found.ws.history
      ]
      // Past the limit, the oldest entries go, with their saved views.
      history.slice(HISTORY_MAX).forEach((h) => forgetChat(h.pane.id))
      const replace = (node: LayoutNode | null): LayoutNode | null => {
        if (!node) return null
        if (node.type === 'empty') return node
        if (node.type === 'pane') return node.paneId === paneId ? { ...node, paneId: id } : node
        return { ...node, children: node.children.map((child) => replace(child)!) }
      }
      const runtime = { ...s.runtime }
      delete runtime[paneId]
      runtime[id] = freshRuntime({ requested: true })
      const { [paneId]: waiting, ...chatQueue } = s.chatQueue
      if (waiting) chatQueue[id] = waiting
      if (lastChat.get(found.ws.id) === paneId) lastChat.set(found.ws.id, id)
      set({
        config: withWorkspace(s.config, found.ws.id, (w) => ({
          ...w,
          panes: w.panes.map((p) => (p.id === paneId ? next : p)),
          layout: replace(w.layout),
          history: history.slice(0, HISTORY_MAX)
        })),
        runtime,
        chatQueue,
        focusedPaneId: s.focusedPaneId === paneId ? id : s.focusedPaneId,
        zoomedPaneId: s.zoomedPaneId === paneId ? id : s.zoomedPaneId,
        hoverPaneId: s.hoverPaneId === paneId ? id : s.hoverPaneId
      })
    }

    const updateActiveLayout = (fn: (ws: Workspace) => LayoutNode | null): void => {
      const s = get()
      const ws = activeWorkspace(s)
      set({ config: withWorkspace(s.config, ws.id, (w) => ({ ...w, layout: fn(w) })) })
    }

    /** Is the user looking at this pane right now? Then no notification is needed. */
    const attending = (paneId: string): boolean => {
      const s = get()
      return windowFocused() && s.view === 'grid' && visiblePaneIds(s).includes(paneId)
    }

    const maybeNotify = (paneId: string, from: PaneStatus, to: PaneStatus): void => {
      const asks = to === 'approval' && from !== 'approval'
      const done = to === 'done' && from !== 'done'
      const s = get()
      const login = to === 'login' && from !== 'login'
      const kind = asks ? 'approval' : done ? 'finished' : login ? 'login' : null
      const at = new Date(now())
      if (!kind) return
      const found = findPane(s.config, paneId)
      if (!found || found.pane.shell) return
      // Looking at another chat: a note in the window as well, when Settings asks for one.
      if (kind !== 'login' && mayToast(kind, s.config.settings, at, windowFocused()))
        showToast(
          paneId,
          `${found.pane.title} ${asks ? 'needs approval' : 'is done'}`,
          found.ws.name
        )
      if (!maySound(kind, s.config.settings, at)) return
      const { prefs } = s.config.settings
      playSound(prefs.notifySound, done ? 'done' : 'ask', prefs.notifyVolume)
      if (!mayNotify(kind, s.config.settings, at, windowFocused())) return
      const bin = AGENT_CLI_SPECS[accountById(s.config, found.pane.accountId)?.cli ?? 'claude'].bin
      const where = `${found.pane.title} · ${found.ws.name}`
      if (asks)
        api.notify.pane(paneId, `${where} needs approval`, `${bin} is waiting for your answer.`)
      else if (done)
        api.notify.pane(paneId, `${where} is done`, `${bin} finished and is waiting for you.`)
      else api.notify.pane(paneId, `${where} needs a login`, `${bin} is signed out.`)
    }

    /**
     * "done": a run of real work ended while the user was not looking, and they have not
     * looked or typed since. Looking at the pane turns it back into "idle".
     */
    const withDone = (paneId: string, from: PaneStatus, to: PaneStatus, t: number): PaneStatus => {
      // Background work (#39) is part of the run: "done" comes when it ends too.
      if (to === 'running' || to === 'background') {
        if (from !== 'running' && from !== 'background') runningSince.set(paneId, t)
        doneAt.delete(paneId)
        return to
      }
      const since = runningSince.get(paneId)
      runningSince.delete(paneId)
      if (to !== 'idle') {
        doneAt.delete(paneId)
        return to
      }
      if (
        (from === 'running' || from === 'background') &&
        since !== undefined &&
        t - since >= NOTIFY_MIN_RUN_MS
      )
        doneAt.set(paneId, t)
      const at = doneAt.get(paneId)
      if (at === undefined) return to
      if (attending(paneId) || (bus.activity(paneId)?.lastInputAt ?? 0) > at) {
        doneAt.delete(paneId)
        return to
      }
      return 'done'
    }

    const refreshStatuses = (): void => {
      const s = get()
      const t = now()
      let changed = false
      let working = false
      const runtime: Record<string, PaneRuntime> = {}
      const woken: string[] = []
      for (const [paneId, rt] of Object.entries(s.runtime)) {
        const found = findPane(s.config, paneId)
        const account = found ? accountById(s.config, found.pane.accountId) : undefined
        const derived = rt.exit
          ? 'exited'
          : paneView(s.config, paneId) === 'chat'
            ? rt.started
              ? chat.status(paneId)
              : 'starting'
            : deriveStatus({
                started: rt.started,
                exited: false,
                loginNeeded: !!found && !found.pane.shell && !!account && !account.signedIn,
                activity: bus.activity(paneId),
                now: t
              })
        const status = withDone(paneId, rt.status, derived, t)
        if (isWorking(status) && !found?.pane.shell) working = true
        // Minute precision is all the sidebar shows: refresh it every few seconds, not ticks.
        const activeAt =
          status === 'running' && (rt.activeAt === null || t - rt.activeAt >= 5000)
            ? t
            : rt.activeAt
        runtime[paneId] =
          status === rt.status && activeAt === rt.activeAt ? rt : { ...rt, status, activeAt }
        if (activeAt !== rt.activeAt) changed = true
        if (status !== rt.status) {
          changed = true
          if (!attending(paneId)) maybeNotify(paneId, rt.status, status)
          if (found && isWakeChange(rt.status, status) && wakePatch(found.pane)) woken.push(paneId)
        }
      }
      awake.update(s.config.settings.prefs.keepAwake, working, t)
      if (changed) set({ runtime })
      // A settled or snoozed chat that starts a turn or asks something is back in the list.
      for (const id of woken) get().wakePane(id)
    }

    return {
      ready: false,
      config: defaultConfig(),
      info: {
        homeDir: '',
        platform: '',
        configPath: '',
        version: '',
        chrome: 'custom',
        desktop: null
      },
      claude: null,
      sharedReport: null,
      runtime: {},
      previews: {},
      chatDrops: {},
      chatFrom: {},
      chatQueue: {},
      view: 'grid',
      raceId: null,
      accountsMode: 'list',
      modal: null,
      switchAsks: [],
      undo: null,
      toasts: [],
      focusedPaneId: null,
      hoverPaneId: null,
      zoomedPaneId: null,
      closingPaneId: null,
      drawerLive: {},
      sideChats: {},
      running: null,
      activated: {},
      systemTheme: 'dark',
      update: {
        checking: false,
        result: null,
        install: { phase: 'idle' },
        installError: null,
        notes: null,
        updatedTo: null
      },
      alerts: {
        update: null,
        laterUntil: 0,
        waiting: null,
        unsupported: null,
        important: [],
        notes: [],
        userId: null
      },
      settingsAnchor: null,
      projectAnchor: null,
      settingsPage: 'general',
      git: {},
      diffOpen: false,
      gitAsk: null,
      diffSourceAsk: null,
      mods: { loading: false, accounts: null },
      themes: BUILT_IN_THEMES,
      themeDraft: null,
      themeProblems: [],
      usage: EMPTY_USAGE,
      accountInfo: {},

      async init() {
        const [raw, info] = await Promise.all([api.config.get(), api.app.info()])
        const config = normalizeWorkspaces(raw)
        const ws = activeWorkspace({ config })
        bus.start()
        bus.onExit(onExit)
        // `exit` typed in a drawer: it closes, and opening it again starts a new shell.
        bus.onExit((e) => {
          const owner = drawerOwnerId(e.paneId)
          if (owner !== e.paneId && get().drawerLive[owner]) endDrawer(owner, true)
        })
        chat.start()
        chat.onSession((paneId, id) => {
          const pane = findPane(get().config, paneId)?.pane
          if (pane && pane.chatSessionId !== id) patchPane(paneId, { chatSessionId: id })
        })
        chat.onCapabilities((paneId, e) => {
          const accountId = findPane(get().config, paneId)?.pane.accountId
          if (!accountId) return
          set({
            accountInfo: {
              ...get().accountInfo,
              [accountId]: { info: e.account, models: e.models }
            }
          })
        })
        // Limits main polls from the provider (claude): live, no chat turn needed.
        api.usage.onLimits(({ accountId, limits }) => {
          takeLimits(accountId, limits)
        })
        let usageTimer: ReturnType<typeof setTimeout> | null = null
        chat.onUsage((paneId, e) => {
          if (e.t === 'limits') {
            const accountId = findPane(get().config, paneId)?.pane.accountId
            if (!accountId) return
            takeLimits(accountId, e.limits)
            return
          }
          nameFromReply(paneId, e.error)
          afterTurn(paneId)
          if (e.usage && !usageTimer) {
            // Main has recorded the turn by now; read it back once things settle.
            usageTimer = setTimeout(() => {
              usageTimer = null
              void get().loadUsage()
            }, 400)
          }
          void autoSwitch(paneId, e.error)
        })

        // The first turn's reply names the chat, once (#183): only while it still has the name
        // its first message gave it, and only from a reply that ended well.
        const nameFromReply = (paneId: string, error: string | null): void => {
          const placeholder = replyTitles.get(paneId)
          if (placeholder === undefined) return
          replyTitles.delete(paneId)
          if (error || stoppedTurns.has(paneId)) return
          const pane = findPane(get().config, paneId)?.pane
          if (!pane || pane.title !== placeholder) return
          const title = titleFromReply(lastReplyText(chat.thread(paneId).items))
          if (title) patchPane(paneId, { title })
        }

        // A turn ended: its time (auto-settle reads it), and with Settings → Open Changes after
        // a turn, the focused chat's Changes panel on Last turn when the turn edited files.
        const afterTurn = (paneId: string): void => {
          const found = findPane(get().config, paneId)
          if (!found) return
          patchPane(paneId, { lastTurnAt: now() })
          const s = get()
          if (!s.config.settings.prefs.openChangesAfterTurn || s.focusedPaneId !== paneId) return
          if (found.ws.machineId) return
          const home = s.info.homeDir
          const agentDir = accountById(s.config, found.pane.accountId)?.configDir ?? ''
          const edits = lastTurnEdits(
            chat.thread(paneId).items,
            expandHome(found.pane.cwd, home),
            expandHome(agentDir, home)
          )
          if (edits) s.openDiffSource(paneId, 'turn')
        }

        // At the limit with no account to move to (Settings → Usage and limits): carry on by
        // itself when the limit resets, or snooze the chat until then. Stop: nothing (as before).
        const atLimit = (paneId: string, from: Account, error: string | null): void => {
          const s = get()
          const mode = s.config.settings.prefs.atLimitNoAccount
          if (mode === 'stop') return
          const t = now()
          const limits = s.usage.limits[from.id]
          const hit = isLimitError(error)
          const full = (peakUse(limits, t)?.pct ?? 0) >= 100
          const resetAt = limitResetAt(limits, t, s.config.settings.autoSwitchAt, hit)
          const plan = atLimitPlan(mode, resetAt, t, hit, full)
          if (plan.kind === 'resume') {
            resumes.set(paneId, plan.at)
            chat.notice(
              paneId,
              'info',
              `Carries on by itself at ${wakeLabel(plan.at, t)}, when the limit resets.`
            )
          } else if (plan.kind === 'snooze') get().snoozePane(paneId, plan.at)
        }

        // After a turn, a chat at its account's limit carries on as the next account of its CLI
        // with room (#61), once the user says so unless switching is set to happen on its own (#161).
        const autoSwitch = async (paneId: string, error: string | null): Promise<void> => {
          const off = get().config.settings.autoSwitchMode === 'off'
          if (switching.has(paneId)) return
          if (off && get().config.settings.prefs.atLimitNoAccount === 'stop') return
          // The turn's end and "not busy" come as separate messages: let the turn settle.
          for (let i = 0; i < 40 && chat.thread(paneId).busy; i++)
            await new Promise((r) => setTimeout(r, 50))
          const s = get()
          if (switching.has(paneId)) return
          const pane = findPane(s.config, paneId)?.pane
          const from = pane ? accountById(s.config, pane.accountId) : null
          const thread = chat.thread(paneId)
          // Never under running background work: switching restarts the chat.
          if (!pane || !from || thread.busy || thread.background.length) return
          const d = decideSwitch(
            s.config.accounts,
            from,
            s.usage.limits,
            now(),
            s.config.settings.autoSwitchAt,
            error
          )
          // Switching off: no account to move to; only what to do at the limit.
          if (off) {
            if (d.kind !== 'stay') atLimit(paneId, from, error)
            return
          }
          const ask = s.config.settings.autoSwitchMode === 'ask'
          if (d.kind === 'stay') {
            toldNoneLeft.delete(paneId)
            declined.delete(paneId)
            return
          }
          if (d.kind === 'none-left') {
            atLimit(paneId, from, error)
            if (toldNoneLeft.has(paneId)) return
            toldNoneLeft.add(paneId)
            if (ask)
              askSwitch({ paneId, fromId: from.id, toId: null, reason: d.reason, resend: false })
            else
              chat.notice(
                paneId,
                'error',
                `${d.reason}, and no other ${AGENT_CLI_LABEL[from.cli]} account has room.`
              )
            return
          }
          toldNoneLeft.delete(paneId)
          if (ask) {
            // Answered Stay on this account: not again after every turn, only when the limit
            // refuses a message.
            if (declined.get(paneId) === from.id && !d.resend) return
            askSwitch({
              paneId,
              fromId: from.id,
              toId: d.to.id,
              reason: d.reason,
              resend: d.resend
            })
            return
          }
          await runSwitch(paneId, d.to, d.reason, d.resend)
        }
        // claude can change mode itself (leaving plan mode): the next start keeps that.
        chat.onMode((paneId, mode) => {
          const pane = findPane(get().config, paneId)?.pane
          const want = mode === 'default' ? null : mode
          if (pane && pane.chatMode !== want) patchPane(paneId, { chatMode: want })
        })
        chat.onIdle((paneId) => {
          if (stoppedTurns.delete(paneId) || turnFailed(chat.thread(paneId))) return
          const next = get().chatQueue[paneId]?.[0]
          if (next) get().sendQueued(paneId, next.id)
        })
        chat.onExit((paneId, e) => {
          const owner = ownerPaneId(paneId)
          const side = owner !== paneId ? get().sideChats[owner] : undefined
          if (side?.id === paneId) {
            patchSide(owner, side.gen, {
              started: false,
              error: e.error ?? 'The side chat stopped.'
            })
            return
          }
          if (!get().runtime[paneId] || paneView(get().config, paneId) !== 'chat') return
          patchRuntime(paneId, {
            status: 'exited',
            exit: {
              code: e.code ?? -1,
              signal: e.signal,
              at: now(),
              message: e.error,
              spawnError: false
            }
          })
        })
        api.preview.onEvent(({ paneId, event }) => {
          const cur = get().previews[paneId] ?? freshPreview()
          const next: PreviewState =
            event.kind === 'log'
              ? { ...cur, log: [...cur.log, event.line].slice(-PREVIEW_LOG_MAX) }
              : event.kind === 'url'
                ? { ...cur, state: 'running', url: cur.url || event.url }
                : { ...cur, state: 'stopped', exitCode: event.code, error: event.error ?? null }
          set({ previews: { ...get().previews, [paneId]: next } })
        })
        bus.onLoginDetected((paneId) => {
          const found = findPane(get().config, paneId)
          const account = found && accountById(get().config, found.pane.accountId)
          if (account && !account.signedIn) get().markSignedIn(account.id)
        })
        setInterval(refreshStatuses, 500)
        api.update.onProgress((install) => {
          set({ update: { ...get().update, install } })
          // A background download finished: now say it is ready.
          const { alerts, update } = get()
          if (install.phase === 'ready' && alerts.waiting === install.version) {
            set({ alerts: { ...alerts, waiting: null } })
            if (update.result?.status === 'available') raiseUpdate(update.result, true)
          }
        })
        api.update.onShow(() => get().showUpdates())
        api.live.onUpdate((u) => get().liveUpdate(u))
        api.live.onUnsupported((u) => get().liveUnsupported(u))
        api.live.onAnnouncements((e) => get().liveAnnouncements(e))
        api.live.onReveal((kind) => get().liveReveal(kind))
        // Main runs the checks every 30 minutes; coming back to the window asks too (it keeps to
        // at most one round in 10 minutes).
        if (typeof window !== 'undefined')
          window.addEventListener('focus', () => api.live.poll('focus'))
        api.notify.onReveal((paneId) => get().revealPane(paneId))
        api.window.onCloseMode((onWindowClose) => get().updateSettings({ onWindowClose }))
        api.cli.onAction((id, action) => api.cli.reply(id, runCliAction(action)))
        // git can take up to its 15 s timeout on a slow repo: polls must not stack (#141).
        // Settings → Background activity sets the pace (and battery skips while hidden).
        let gitPolling = false
        const gitTick = (): void => {
          const activity = get().config.settings.prefs.activity
          setTimeout(gitTick, activityInterval(activity, GIT_POLL_MS))
          const hidden = typeof document !== 'undefined' && document.hidden
          if (gitPolling || activityPaused(activity, hidden)) return
          gitPolling = true
          void get()
            .refreshGit()
            .finally(() => (gitPolling = false))
        }
        setTimeout(gitTick, activityInterval(config.settings.prefs.activity, GIT_POLL_MS))
        setInterval(() => {
          get().tickSchedules()
          get().tickSnoozes()
          get().tickChats()
        }, SCHEDULE_TICK_MS)
        set({
          config,
          info,
          ready: true,
          activated: { [ws.id]: true },
          focusedPaneId: paneIds(ws.layout)[0] ?? null
        })
        void get().detectClaude()
        // Runs due while the app was closed: run (under an hour late) or record as missed.
        setTimeout(() => {
          get().tickSchedules()
          get().tickSnoozes()
          get().tickChats()
        }, 1500)
        void get().loadThemes()
        void get().loadUsage()
        void get().refreshGit()
        if (config.settings.checkUpdatesOnLaunch) void get().checkForUpdates('launch')
        api.live.poll('start')
        void api.update.notes().then((notes) =>
          set({
            update: { ...get().update, notes, updatedTo: notes.updatedFrom ? notes.current : null }
          })
        )
      },

      updateConfig(fn) {
        set({ config: fn(get().config) })
      },

      // ---- panes ---------------------------------------------------------------

      requestStart(paneId) {
        const rt = get().runtime[paneId]
        if (rt?.requested) return
        set({
          runtime: { ...get().runtime, [paneId]: { ...(rt ?? freshRuntime()), requested: true } }
        })
        startQueue.push(() => void spawn(paneId))
      },

      createPane(input) {
        return addPaneToActive(input)
      },

      closePane(paneId, force = false) {
        const rt = get().runtime[paneId]
        if (
          !force &&
          get().config.settings.prefs.confirmCloseRunning &&
          rt &&
          (rt.status === 'running' || rt.status === 'approval' || rt.status === 'background')
        ) {
          set({ closingPaneId: paneId, focusedPaneId: paneId })
          return
        }
        const found = findPane(get().config, paneId)
        const pane = found?.pane
        // A conversation is kept in the project's History; an unused pane or a shell is not.
        const kept = !!pane && !pane.shell && pane.hasConversation
        dropPane(paneId, kept)
        // The last pane on a Wraithgrid worktree: offer to remove its folder. One in a folder
        // chosen in Settings may be the user's own: main says.
        const { worktreeFolder, worktreeOnDelete: onDelete } = get().config.settings.prefs
        const known =
          !!pane && get().config.workspaces.some((w) => isWorktreeCwd(pane.cwd, w.worktreePorts))
        const lastOnWorktree =
          !!pane &&
          (known || maybeWorktreeCwd(pane.cwd, worktreeFolder, get().info.homeDir)) &&
          !get().config.workspaces.some((w) => w.panes.some((p) => p.cwd === pane.cwd))
        const folderGoes = lastOnWorktree && onDelete !== 'keep'
        if (found && kept && !folderGoes) {
          const layoutOf = (): LayoutNode | null | undefined =>
            get().config.workspaces.find((w) => w.id === found.ws.id)?.layout
          const closed = layoutOf()
          offerUndo(`Closed “${found.pane.title}”`, () => {
            const same = layoutOf() === closed && paneIds(found.ws.layout).includes(paneId)
            get().reopenChat(found.ws.id, paneId)
            // Nothing moved meanwhile: back in its old place.
            if (same && findPane(get().config, paneId))
              get().updateConfig((c) =>
                withWorkspace(c, found.ws.id, (w) => ({ ...w, layout: found.ws.layout }))
              )
          })
        }
        if (pane && folderGoes && !get().modal) {
          const ask = (): void => {
            if (!get().modal)
              set({ modal: { kind: 'removeWorktree', cwd: pane.cwd, title: pane.title } })
          }
          if (onDelete === 'ask' && known) return ask()
          // Never forced: git refuses when files changed after the check, and then it asks.
          void (async () => {
            const check = await api.git.checkWorktree(pane.cwd)
            if (!check.ok && !known) return
            if (onDelete === 'ask' || !check.ok || check.changed > 0) return ask()
            const r = await api.git.removeWorktree(pane.cwd, false)
            if (r.ok) get().forgetWorktree(pane.cwd)
            else ask()
          })()
        }
      },

      cancelClose() {
        set({ closingPaneId: null })
      },

      closeToast(id, open) {
        const toast = get().toasts.find((t) => t.id === id)
        if (!toast) return
        set({ toasts: get().toasts.filter((t) => t.id !== id) })
        if (open && findPane(get().config, toast.paneId)) get().revealPane(toast.paneId)
      },

      requestDeleteChat(wsId, paneId) {
        if (get().config.settings.prefs.confirmDeleteChat)
          get().openModal({ kind: 'deleteChat', wsId, paneId })
        else get().deleteChat(wsId, paneId)
      },

      closeUndo(id, putBack) {
        const undo = get().undo
        if (undo?.id !== id) return
        set({ undo: null })
        if (putBack) track('feature.undo')
        if (putBack) undo.run()
      },

      saveTeamAgent(wsId, agent) {
        get().updateConfig((c) =>
          withWorkspace(c, wsId, (w) => {
            const at = w.team.findIndex((a) => a.id === agent.id)
            if (at < 0 && w.team.length >= TEAM_MAX) return w
            const team = at < 0 ? [...w.team, agent] : w.team.map((a, i) => (i === at ? agent : a))
            return { ...w, team }
          })
        )
      },

      removeTeamAgent(wsId, agentId) {
        get().updateConfig((c) =>
          withWorkspace(c, wsId, (w) => ({ ...w, team: w.team.filter((a) => a.id !== agentId) }))
        )
      },

      togglePin(paneId) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane) return
        if (!pane.pinned) track('feature.chat.pin')
        patchPane(paneId, { pinned: !pane.pinned })
      },

      settlePane(paneId) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane || (pane.settled && pane.snoozeUntil === null)) return
        track('feature.chat.settle')
        hidePane(paneId, { settled: true, snoozeUntil: null }, `Settled “${pane.title}”`)
      },

      snoozePane(paneId, at) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane || !(at > now())) return
        track('feature.chat.snooze')
        hidePane(
          paneId,
          { settled: pane.settled, snoozeUntil: new Date(at).toISOString() },
          `Snoozed “${pane.title}” until ${wakeLabel(at, now())}`
        )
      },

      wakePane(paneId) {
        const pane = findPane(get().config, paneId)?.pane
        const patch = pane && wakePatch(pane)
        if (patch) patchPane(paneId, patch)
      },

      tickSnoozes() {
        const t = now()
        const due = new Set(get().config.workspaces.flatMap((w) => dueSnoozes(w.panes, t)))
        if (!due.size) return
        get().updateConfig((c) => ({
          ...c,
          workspaces: c.workspaces.map((w) =>
            w.panes.some((p) => due.has(p.id))
              ? {
                  ...w,
                  panes: w.panes.map((p) => (due.has(p.id) ? { ...p, snoozeUntil: null } : p))
                }
              : w
          )
        }))
      },

      tickChats() {
        const t = now()
        // Limits that have reset: "Continue." to the chats waiting for it.
        for (const id of dueResumes(resumes, t)) {
          resumes.delete(id)
          if (!findPane(get().config, id) || chat.thread(id).busy) continue
          if (get().runtime[id]?.started) get().chatSend(id, RESUME_TEXT, [])
          else firstMessages.set(id, RESUME_TEXT)
        }
        const s = get()
        const prefs = s.config.settings.prefs
        // Auto-settle: chats with no turn for the chosen days. One with no turn time yet starts
        // counting now.
        if (prefs.autoSettleDays > 0) {
          const chats = (w: Workspace): Pane[] =>
            w.panes.filter((p) => paneView(s.config, p.id) === 'chat')
          const unstamped = new Set(
            s.config.workspaces.flatMap((w) =>
              chats(w)
                .filter((p) => p.lastTurnAt === null)
                .map((p) => p.id)
            )
          )
          const due = new Set(
            s.config.workspaces.flatMap((w) =>
              autoSettleIds(chats(w), (id) => s.runtime[id]?.status, t, prefs.autoSettleDays)
            )
          )
          if (unstamped.size || due.size)
            get().updateConfig((c) => ({
              ...c,
              workspaces: c.workspaces.map((w) =>
                w.panes.some((p) => unstamped.has(p.id) || due.has(p.id))
                  ? {
                      ...w,
                      panes: w.panes.map((p) =>
                        unstamped.has(p.id)
                          ? { ...p, lastTurnAt: t }
                          : due.has(p.id)
                            ? { ...p, settled: true }
                            : p
                      )
                    }
                  : w
              )
            }))
          if (due.size) {
            const n = due.size
            offerUndo(
              `Settled ${n} idle ${n === 1 ? 'chat' : 'chats'}`,
              () => [...due].forEach((id) => patchPane(id, { settled: false })),
              HIDE_UNDO_MS
            )
          }
        }
        // Idle worktrees, at most once a day (main checks each again and keeps any in doubt).
        const cleanup = api.git.cleanupWorktrees
        if (prefs.worktreeCleanupDays > 0 && cleanup && t - cleanedAt >= CLEANUP_EVERY_MS) {
          cleanedAt = t
          const dirs = cleanupCandidates(
            s.config.workspaces,
            (id) => s.runtime[id]?.status,
            t,
            prefs.worktreeCleanupDays
          )
          if (dirs.length)
            void cleanup(dirs.slice(0, 200)).then((r) => {
              if (!r.ok || !r.removed.length) return
              for (const dir of r.removed) get().forgetWorktree(dir)
              set({
                undo: { id: newId('u'), text: cleanupNotice(r.removed), run: () => {}, plain: true }
              })
            })
        }
      },

      saveProjectAction(wsId, action) {
        get().updateConfig((c) =>
          withWorkspace(c, wsId, (w) => ({ ...w, actions: upsertAction(w.actions, action) }))
        )
      },

      removeProjectAction(wsId, actionId) {
        get().updateConfig((c) =>
          withWorkspace(c, wsId, (w) => ({
            ...w,
            actions: w.actions.filter((a) => a.id !== actionId)
          }))
        )
      },

      runProjectAction(wsId, actionId) {
        const s = get()
        const ws = s.config.workspaces.find((w) => w.id === wsId)
        const action = ws?.actions.find((a) => a.id === actionId)
        if (!ws || !action) return null
        track('feature.project.action')
        if (s.config.activeWorkspace !== wsId) get().switchWorkspace(wsId)
        // A machine's project runs it there: the pane router follows the project.
        const cwd = projectFolder(ws) ?? s.config.settings.defaultCwd
        const id = addPaneToActive({
          accountId: null,
          cwd,
          args: [],
          shell: true,
          slotId: null,
          view: 'terminal'
        })
        startCommands.set(id, action.command)
        patchPane(id, { title: action.name })
        return id
      },

      saveJob(job) {
        track(
          get().config.schedules.some((j) => j.id === job.id)
            ? 'feature.schedule.edit'
            : 'feature.schedule.create'
        )
        const t = now()
        const next = { ...job, nextAt: job.enabled ? nextOf(job, t) : null }
        get().updateConfig((c) => {
          const at = c.schedules.findIndex((j) => j.id === job.id)
          if (at < 0 && c.schedules.length >= SCHEDULES_MAX) return c
          const schedules =
            at < 0 ? [...c.schedules, next] : c.schedules.map((j, i) => (i === at ? next : j))
          return { ...c, schedules }
        })
      },

      deleteJob(id) {
        const at = get().config.schedules.findIndex((j) => j.id === id)
        const job = get().config.schedules[at]
        if (!job) return
        dropJob(id)
        offerUndo(job.oneShot ? 'Queued message canceled' : 'Scheduled chat deleted', () =>
          get().updateConfig((c) =>
            c.schedules.some((j) => j.id === id)
              ? c
              : { ...c, schedules: [...c.schedules.slice(0, at), job, ...c.schedules.slice(at)] }
          )
        )
      },

      setJobEnabled(id, enabled) {
        patchJob(id, (j) => ({ ...j, enabled, nextAt: enabled ? nextOf(j, now()) : null }))
      },

      runJobNow(id) {
        const job = get().config.schedules.find((j) => j.id === id)
        if (!job) return
        const run = startJobRun(job)
        if (job.oneShot && run.result === 'running') return dropJob(id)
        patchJob(id, (j) => withRun(j, run))
      },

      queueMessage(paneId, text, when) {
        const found = findPane(get().config, paneId)
        if (!found?.pane.accountId || !text.trim()) return
        const limits = get().usage.limits[found.pane.accountId]
        // The window that is full (the later reset when both are).
        const window =
          (limits?.sevenDay?.utilization ?? 0) > (limits?.fiveHour?.utilization ?? 0)
            ? 'sevenDay'
            : 'fiveHour'
        get().saveJob({
          id: newId('j'),
          wsId: found.ws.id,
          accountId: found.pane.accountId,
          prompt: text.trim(),
          model: null,
          effort: null,
          chatMode: null,
          when: when === 'reset' ? { kind: 'reset', window } : { kind: 'once', at: toLocal(when) },
          target: { kind: 'chat', paneId },
          atLimit: 'wait',
          enabled: true,
          oneShot: true,
          nextAt: null,
          runs: []
        })
      },

      tickSchedules() {
        const t = now()
        for (const job of get().config.schedules) {
          settleRun(job)
          const cur = get().config.schedules.find((j) => j.id === job.id)
          if (!cur?.enabled) continue
          // A reset job learns its time once the CLI has said; a waiting one its reset.
          if (cur.nextAt === null) {
            const n = nextOf(cur, t)
            if (n !== null) patchJob(cur.id, (j) => ({ ...j, nextAt: n }))
            continue
          }
          const act = dueAction(cur, t)
          if (!act) continue
          if (act === 'missed') {
            patchJob(cur.id, (j) =>
              withRun(
                { ...j, nextAt: nextOf(j, t), enabled: j.when.kind !== 'once' },
                { at: t, result: 'missed', paneId: null, note: 'Wraithgrid was not running' }
              )
            )
            continue
          }
          const run = startJobRun(cur)
          if (run.result === 'waiting') {
            const reset = resetOf(cur)
            // Record the wait once; try again just after the reset.
            patchJob(cur.id, (j) => ({
              ...(j.runs[0]?.result === 'waiting' ? j : withRun(j, run)),
              nextAt: reset !== null ? reset + 30_000 : t + 10 * 60_000
            }))
            continue
          }
          // A queued message is done once sent (or when its chat is gone).
          if (cur.oneShot && run.result !== 'skipped') {
            dropJob(cur.id)
            continue
          }
          patchJob(cur.id, (j) =>
            withRun(
              {
                ...j,
                nextAt: j.when.kind === 'once' ? null : nextOf(j, t),
                enabled: j.when.kind !== 'once' && j.enabled
              },
              run
            )
          )
        }
      },

      async startTeam(wsId, opts = {}) {
        const s = get()
        const ws = s.config.workspaces.find((w) => w.id === wsId)
        if (!ws) return
        let base = projectFolder(ws)
        if (!base) {
          // No folder anywhere: ask for one (saved on the project) rather than start in ~.
          const picked = await api.dialog.pickFolder(s.config.settings.defaultCwd)
          if (!picked) return
          base = contractHome(picked, s.info.homeDir)
          get().setWorkspaceFolder(wsId, base)
        }
        const team = opts.only ? ws.team.filter((a) => a.id === opts.only) : ws.team
        const steps = planTeam(team, s.config.accounts, ws.panes)
        if (!opts.force && teamWarnings(steps, s.usage.limits, now()).length) {
          set({ modal: { kind: 'startTeam', wsId, only: opts.only ?? null } })
          return
        }
        set({ modal: null })
        if (s.config.activeWorkspace !== wsId) get().switchWorkspace(wsId)
        for (const step of steps) {
          if (step.kind !== 'start') continue
          const { agent } = step
          let cwd = base
          let note: string | null = null
          if (agent.folder === 'worktree') {
            const r = await get().makeWorktree(wsId, base, teamBranch(agent.role), { reuse: true })
            if (r.ok) cwd = r.dir
            else note = `No branch folder (${r.error}); this agent runs in the project folder.`
          }
          const id = addPaneToActive({
            accountId: agent.accountId,
            cwd,
            args: [],
            shell: false,
            slotId: null,
            view: 'chat',
            team: {
              title: agent.role,
              model: agent.model,
              effort: agent.effort,
              chatMode: agent.chatMode,
              teamAgentId: agent.id
            }
          })
          if (note) chat.notice(id, 'info', note)
          if (agent.prompt.trim()) firstMessages.set(id, agent.prompt.trim())
        }
        // The whole team: laid out by its size (2 side by side, 3 columns, 4 = 2×2).
        const cur = activeWorkspace(get())
        const ids = teamPaneIds(cur.team, cur.panes)
        if (!opts.only && ids.length) updateActiveLayout(() => autoGrid(ids))
        const first = opts.only
          ? ids.find((id) => cur.panes.some((p) => p.id === id && p.teamAgentId === opts.only))
          : ids[0]
        set({ view: 'grid', zoomedPaneId: null, focusedPaneId: first ?? get().focusedPaneId })
      },

      stopTeam(wsId, force = false) {
        const ws = get().config.workspaces.find((w) => w.id === wsId)
        if (!ws) return
        const ids = teamPaneIds(ws.team, ws.panes)
        const busy = (id: string): boolean => {
          const st = get().runtime[id]?.status
          return st === 'running' || st === 'approval' || st === 'background'
        }
        if (!force && ids.some(busy)) {
          set({ modal: { kind: 'stopTeam', wsId } })
          return
        }
        set({ modal: null })
        // Like closing each, without offering to remove every agent's branch folder.
        for (const id of ids) {
          const pane = findPane(get().config, id)?.pane
          firstMessages.delete(id)
          dropPane(id, !!pane?.hasConversation)
        }
      },

      async makeWorktree(wsId, cwd, branch, opts = {}) {
        const r = await api.git.addWorktree(
          cwd,
          branch,
          opts.reuse ?? false,
          opts.from ?? 'new',
          opts.base ?? null
        )
        if (!r.ok) return r
        const id = wsId ?? get().config.activeWorkspace
        const ws = get().config.workspaces.find((w) => w.id === id)
        // A team agent's folder used again was set up when it was made.
        if (!ws || ws.machineId || worktreePortOf(ws.worktreePorts, r.dir) !== null) return r
        if (opts.reuse && setupDone.has(r.dir)) return r
        const port = assignWorktreePort(
          ws.worktreeSetup.basePort,
          ws.worktreePorts.map((p) => p.port)
        )
        if (port !== null)
          get().updateConfig((c) =>
            withWorkspace(c, id, (w) => ({
              ...w,
              worktreePorts: [...w.worktreePorts, { dir: r.dir, port }].slice(-WORKTREE_PORTS_MAX)
            }))
          )
        const started = now()
        const run = api.git
          .setupWorktree(id, r.dir, port)
          .then((res) => {
            const secs = Math.max(1, Math.round((now() - started) / 1000))
            const copied = res.ok && res.copied.length ? `copied ${res.copied.join(', ')}` : null
            const ran = res.ok && res.command ? `ran ${res.command}` : null
            const port_ = port !== null ? `PORT ${port}` : null
            const said = !res.ok
              ? `!Could not set up this worktree: ${res.error}`
              : res.error
                ? `!Worktree setup: ${res.error}`
                : `Worktree ready: ${[copied, ran, port_].filter(Boolean).join(' · ') || 'nothing to set up'} (${secs} s)`
            // Made another way than Settings asked (offline: from HEAD; submodules failed).
            setupDone.set(r.dir, r.note ? `!${r.note} ${said.replace(/^!/, '')}` : said)
          })
          .catch(() => {
            setupDone.set(r.dir, `!${r.note ? `${r.note} ` : ''}Could not set up this worktree.`)
          })
          .finally(() => setups.delete(r.dir))
        setups.set(r.dir, run)
        return r
      },

      forgetWorktree(dir) {
        setupDone.delete(dir)
        announced.delete(dir)
        get().updateConfig((c) => ({
          ...c,
          workspaces: c.workspaces.map((w) =>
            w.worktreePorts.some((p) => p.dir === dir)
              ? { ...w, worktreePorts: w.worktreePorts.filter((p) => p.dir !== dir) }
              : w
          )
        }))
      },

      setWorktreeSetup(wsId, setup) {
        get().updateConfig((c) => withWorkspace(c, wsId, (w) => ({ ...w, worktreeSetup: setup })))
      },

      async startRace({ wsId, cwd, prompt, targets, mode }) {
        const text = prompt.trim().slice(0, RACE_PROMPT_MAX)
        if (!text) return 'Write the prompt first.'
        if (targets.length < RACE_RUNNERS_MIN || targets.length > RACE_RUNNERS_MAX)
          return `Pick ${RACE_RUNNERS_MIN} to ${RACE_RUNNERS_MAX} runners.`
        const c = get().config
        const ws = c.workspaces.find((w) => w.id === wsId)
        if (!ws) return 'That project is gone.'
        if (ws.machineId) return 'Races run on this computer only.'
        if (targets.some((t) => !accountById(c, t.accountId)))
          return 'An account of this race was removed.'
        const head = await api.git.head(cwd)
        if (!head.ok) return head.error
        const slug = raceSlug(text)
        const made: { target: RaceTarget; branch: string; dir: string }[] = []
        let n = 0
        for (const target of targets) {
          let r: GitWorktreeResult | null = null
          let branch = ''
          // `race/<slug>-<n>`: the next n no earlier race of this prompt took.
          while (n < 50) {
            branch = raceBranch(slug, ++n)
            r = await get().makeWorktree(wsId, cwd, branch, { base: head.sha })
            if (r.ok || !/already (exists|checked out|used)/.test(r.error)) break
          }
          if (!r?.ok) {
            // Half a race is no race: the fresh worktrees go again.
            for (const m of made) {
              void api.git.raceDiscard(m.dir, false)
              get().forgetWorktree(m.dir)
            }
            return r ? r.error : 'Could not make the worktrees.'
          }
          made.push({ target, branch, dir: r.dir })
        }
        if (get().config.activeWorkspace !== wsId) get().switchWorkspace(wsId)
        const runners: RaceRunner[] = made.map(({ target, branch, dir }, i) => {
          const account = accountById(get().config, target.accountId)!
          const paneId = addPaneToActive({
            accountId: target.accountId,
            cwd: dir,
            args: [],
            shell: false,
            slotId: null,
            view: 'chat',
            team: {
              title: `#${i + 1} ${account.name}`,
              model: target.model,
              effort: get().config.settings.chatEffort,
              chatMode: mode ?? get().config.settings.chatMode,
              teamAgentId: null
            }
          })
          firstMessages.set(paneId, text)
          return {
            id: newId('rr'),
            paneId,
            accountId: target.accountId,
            model: target.model,
            branch,
            dir
          }
        })
        const race: Race = {
          id: newId('race'),
          prompt: text,
          createdAt: now(),
          base: { cwd, branch: head.branch, sha: head.sha },
          runners,
          keptId: null
        }
        get().updateConfig((cfg) =>
          withWorkspace(cfg, wsId, (w) => ({
            ...w,
            races: [...w.races, race].slice(-RACES_MAX)
          }))
        )
        // Side by side, one column per runner.
        const ids = runners.map((r) => r.paneId)
        updateActiveLayout(() =>
          split(
            'row',
            ids.map((paneId) => ({ type: 'pane', paneId }))
          )
        )
        set({ view: 'grid', zoomedPaneId: null, focusedPaneId: ids[0] ?? null, modal: null })
        return null
      },

      openRace(raceId) {
        const ws = get().config.workspaces.find((w) => w.races.some((r) => r.id === raceId))
        if (!ws) return
        if (get().config.activeWorkspace !== ws.id) get().switchWorkspace(ws.id)
        set({ view: 'race', raceId, modal: null })
      },

      async keepRaceRunner(raceId, runnerId, how) {
        const ws = get().config.workspaces.find((w) => w.races.some((r) => r.id === raceId))
        const race = ws?.races.find((r) => r.id === raceId)
        const runner = race?.runners.find((r) => r.id === runnerId)
        if (!ws || !race || !runner) return { ok: false, error: 'That race is over.' }
        let detail = `Kept ${runner.branch} as a pane`
        if (how !== 'pane') {
          if (!race.base.branch)
            return {
              ok: false,
              error: 'The race began on a detached HEAD: keep it as a pane and merge by hand.'
            }
          const r = await api.git.raceKeep({
            cwd: runner.dir,
            target: race.base.cwd,
            branch: race.base.branch,
            base: race.base.sha,
            how,
            message: keepMessage(race.prompt)
          })
          if (!r.ok) return r
          detail = r.detail
        }
        get().updateConfig((c) =>
          withWorkspace(c, ws.id, (w) => ({
            ...w,
            races: w.races.map((r) => (r.id === raceId ? { ...r, keptId: runnerId } : r))
          }))
        )
        void get().refreshGit()
        return { ok: true, detail }
      },

      async discardRaceRunners(raceId, items) {
        const race = get()
          .config.workspaces.flatMap((w) => w.races)
          .find((r) => r.id === raceId)
        if (!race) return items.map((i) => ({ runnerId: i.runnerId, error: 'That race is over.' }))
        const out: { runnerId: string; error: string | null }[] = []
        for (const item of items) {
          const runner = race.runners.find((r) => r.id === item.runnerId)
          if (!runner) continue
          // Its agent stops first: nothing may write into the folder while it goes.
          const pane = findPane(get().config, runner.paneId)?.pane
          if (pane) {
            firstMessages.delete(pane.id)
            dropPane(pane.id, pane.hasConversation)
          }
          for (const p of get().config.workspaces.flatMap((w) => w.panes))
            if (p.view === 'preview' && p.cwd === runner.dir) dropPane(p.id)
          const r = await api.git.raceDiscard(runner.dir, item.force)
          if (r.ok) get().forgetWorktree(runner.dir)
          out.push({ runnerId: runner.id, error: r.ok ? null : r.error })
        }
        void get().refreshGit()
        return out
      },

      finishRace(raceId) {
        get().updateConfig((c) => ({
          ...c,
          workspaces: c.workspaces.map((w) =>
            w.races.some((r) => r.id === raceId)
              ? { ...w, races: w.races.filter((r) => r.id !== raceId) }
              : w
          )
        }))
        if (get().raceId === raceId) set({ raceId: null, view: 'grid' })
      },

      openRunnerPreview(raceId, runnerId) {
        const ws = get().config.workspaces.find((w) => w.races.some((r) => r.id === raceId))
        const race = ws?.races.find((r) => r.id === raceId)
        const runner = race?.runners.find((r) => r.id === runnerId)
        if (!ws || !race || !runner) return
        const n = race.runners.indexOf(runner) + 1
        if (get().config.activeWorkspace !== ws.id) get().switchWorkspace(ws.id)
        const open = ws.panes.find((p) => p.view === 'preview' && p.cwd === runner.dir)
        if (open) return get().revealPane(open.id)
        const id = addPaneToActive({
          accountId: null,
          cwd: runner.dir,
          args: [],
          shell: true,
          slotId: null,
          view: 'preview'
        })
        patchPane(id, { title: `Preview #${n}` })
        if (ws.preview.command.trim()) void get().previewStart(id)
      },

      restartPane(paneId) {
        if (!get().runtime[paneId]) return
        if (paneView(get().config, paneId) === 'chat') {
          api.chat.stop(paneId, false)
          chat.notice(paneId, 'info', 'Restarted')
        }
        bus.resetActivity(paneId)
        bus.writeLocal(paneId, RESTART_MARK(new Date(now())))
        set({
          runtime: {
            ...get().runtime,
            [paneId]: {
              ...freshRuntime(),
              requested: true,
              loginFlow: get().runtime[paneId]!.loginFlow
            }
          }
        })
        startQueue.push(() => void spawn(paneId))
      },

      markConversation(paneId) {
        const found = findPane(get().config, paneId)
        if (!found || found.pane.shell || found.pane.hasConversation) return
        patchPane(paneId, { hasConversation: true })
      },

      setPaneResume(paneId, resume) {
        patchPane(paneId, { resume })
      },

      toggleDrawer(paneId, open) {
        if (paneView(get().config, paneId) !== 'chat') return
        const cur = drawerOf(paneId)
        const next = open ?? !cur.open
        if (next !== cur.open) patchPane(paneId, { drawer: { ...cur, open: next } })
        if (next && !get().drawerLive[paneId])
          set({ drawerLive: { ...get().drawerLive, [paneId]: true } })
      },

      setDrawerHeight(paneId, height) {
        const h = Math.round(Math.min(DRAWER_HEIGHT_SAVED_MAX, Math.max(DRAWER_HEIGHT_MIN, height)))
        const cur = drawerOf(paneId)
        if (cur.height !== h) patchPane(paneId, { drawer: { ...cur, height: h } })
      },

      startDrawer(paneId) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane) return
        const id = drawerPaneId(paneId)
        if (!get().drawerLive[paneId]) set({ drawerLive: { ...get().drawerLive, [paneId]: true } })
        const attach = !drawersAsked.has(id)
        drawersAsked.add(id)
        const { cols, rows } = bus.size(id)
        // A plain shell in the chat's folder (its worktree, if it has one), on its machine.
        void api.pty
          .create({
            paneId: id,
            accountId: null,
            cwd: pane.cwd,
            args: [],
            shell: true,
            resume: false,
            attach,
            cols,
            rows
          })
          .then((res) => {
            if (!findPane(get().config, paneId) || !get().drawerLive[paneId]) {
              if (res.ok) api.pty.kill(id)
              return
            }
            if (!res.ok) bus.writeLocal(id, `\x1b[31m${res.error}\x1b[0m\r\n`)
            // Reattached to a shell that ended while Wraithgrid was closed: start a fresh one.
            else if (res.exit) {
              api.pty.kill(id)
              get().startDrawer(paneId)
            } else track('feature.terminal.drawer')
          })
      },

      killDrawer(paneId) {
        endDrawer(paneId)
        patchPane(paneId, { drawer: { ...drawerOf(paneId), open: false } })
      },

      setPaneView(paneId, view) {
        const rt = get().runtime[paneId]
        if (paneView(get().config, paneId) === view || !canChat(get().config, paneId)) return
        // Stop the old view's process; the new view starts its own when it mounts.
        if (view === 'terminal') api.chat.stop(paneId, false)
        else api.pty.kill(paneId)
        switched.add(paneId)
        bus.resetActivity(paneId)
        patchPane(paneId, { view })
        set({
          runtime: {
            ...get().runtime,
            [paneId]: freshRuntime({ loginFlow: rt?.loginFlow ?? false })
          }
        })
      },

      chatSend(paneId, text, images) {
        // Sent by hand before the limit reset: no "Continue." after it.
        resumes.delete(paneId)
        const pane = findPane(get().config, paneId)?.pane
        // The first message names a chat whose name was never changed, until the first reply
        // names it better (#183).
        if (pane && !pane.hasConversation && text.trim() && pane.title === autoTitle(pane)) {
          // A reply to a quote (#164) is named by what was typed, not the quote.
          const title = titleFromMessage(splitQuotes(text).rest.trim() || text)
          patchPane(paneId, { title })
          replyTitles.set(paneId, title)
        }
        if (parked.has(paneId) && get().runtime[paneId]) {
          // Its CLI was stopped from the Running page: start it again, then send this.
          parked.delete(paneId)
          firstMessages.set(paneId, text)
          firstImages.set(paneId, images)
          const rt = get().runtime[paneId]!
          set({
            runtime: {
              ...get().runtime,
              [paneId]: freshRuntime({ requested: true, loginFlow: rt.loginFlow })
            }
          })
          startQueue.push(() => void spawn(paneId))
          track('feature.running.resume')
          get().markConversation(paneId)
          return
        }
        chat.send(paneId, text, images)
        track(images.length ? 'feature.chat.send.images' : 'feature.chat.send')
        get().markConversation(paneId)
      },

      chatSubmit(paneId, text, images) {
        const pane = findPane(get().config, paneId)?.pane
        const cli = accountById(get().config, pane?.accountId ?? null)?.cli ?? null
        const queue = get().chatQueue[paneId] ?? []
        const mode = get().config.settings.prefs.whileWorking
        if (!waitsItsTurn(mode, cli, chat.thread(paneId).busy, queue.length))
          return get().chatSend(paneId, text, images)
        const message = { id: ++queuedIds, text, images }
        set({ chatQueue: { ...get().chatQueue, [paneId]: [...queue, message] } })
      },

      sendQueued(paneId, id) {
        const m = get().chatQueue[paneId]?.find((x) => x.id === id)
        if (!m || !get().runtime[paneId]?.started || get().runtime[paneId]?.exit) return
        get().dropQueued(paneId, id)
        get().chatSend(paneId, m.text, m.images)
      },

      dropQueued(paneId, id) {
        const { [paneId]: queue = [], ...rest } = get().chatQueue
        const left = queue.filter((x) => x.id !== id)
        set({ chatQueue: left.length ? { ...rest, [paneId]: left } : rest })
      },

      chatSetModel(paneId, model) {
        patchPane(paneId, { model })
        if (chat.thread(paneId).controls?.live.model === false) return restartChatQuietly(paneId)
        // null (the default) needs the CLI's own default: claude names it `default`.
        if (get().runtime[paneId]?.started) api.chat.setModel(paneId, model ?? 'default')
      },

      chatSetMode(paneId, mode) {
        patchPane(paneId, { chatMode: mode === 'default' ? null : mode })
        if (chat.thread(paneId).controls?.live.mode === false) return restartChatQuietly(paneId)
        if (get().runtime[paneId]?.started) api.chat.setMode(paneId, mode)
      },

      chatSetEffort(paneId, effort) {
        if (findPane(get().config, paneId)?.pane.effort === effort) return
        patchPane(paneId, { effort })
        // Effort is a start-up flag: restart quietly; the conversation resumes by its id.
        restartChatQuietly(paneId)
      },

      async chatSwitchAccount(paneId, accountId) {
        track('feature.chat.switch-account')
        const pane = findPane(get().config, paneId)?.pane
        if (!pane) return 'That chat is gone.'
        if (pane.accountId === accountId) return null
        const from = accountById(get().config, pane.accountId)
        const to = accountById(get().config, accountId)
        if (!to || !from) return 'That account is gone.'
        if (!to.signedIn) return `${to.name} is not signed in yet.`
        if (chat.thread(paneId).busy) return 'Wait for the answer to finish, or stop it first.'
        if (to.cli !== from.cli) {
          if (!AGENT_CLI_SPECS[to.cli].chat) {
            const found = findPane(get().config, paneId)!
            get().switchWorkspace(found.ws.id)
            addPaneToActive({
              accountId,
              cwd: pane.cwd,
              args: [],
              shell: false,
              view: 'terminal',
              slotId: null
            })
            return null
          }
          const handoff = buildHandoff(chat.thread(paneId).items, from.cli, from.name)
          const id = newId('p')
          archiveAndReplace(paneId, {
            ...pane,
            id,
            accountId,
            args: [],
            view: 'chat',
            resume: false,
            hasConversation: false,
            chatSessionId: null,
            model: null,
            effort: null,
            chatMode: null
          })
          const at = clockTime(now())
          chat.prepareHandoff(
            id,
            handoff,
            to.cli,
            `continued in ${AGENT_PROVIDER_LABEL[to.cli]} as ${to.name} · ${at}`
          )
          // Pane mounting calls requestStart; mark it requested above so only this start runs.
          await spawn(id)
          return null
        }
        const shared = AGENT_CLI_SPECS[from.cli].signIn === 'shared'
        if (!CONTINUE_AS_CLIS.includes(from.cli) && !shared)
          return 'This CLI cannot copy conversations between accounts.'
        const running = !!get().runtime[paneId]?.requested
        if (running) api.chat.stop(paneId, false)
        if (pane.chatSessionId && !shared) {
          const r = await api.chat.moveAccount(paneId, accountId, pane.chatSessionId)
          if (!r.ok) {
            // Nothing changed: carry on as before.
            if (running) {
              set({ runtime: { ...get().runtime, [paneId]: freshRuntime({ requested: true }) } })
              startQueue.push(() => void spawn(paneId))
            }
            return r.error
          }
        }
        patchPane(paneId, { accountId })
        const at = clockTime(now())
        chat.notice(paneId, 'divider', `Continued as ${to.name} · ${at}`)
        // Restart as the new account; the conversation resumes by its id.
        set({ runtime: { ...get().runtime, [paneId]: freshRuntime({ requested: true }) } })
        startQueue.push(() => void spawn(paneId))
        return null
      },

      openProject(wsId) {
        if (!get().config.workspaces.some((w) => w.id === wsId)) return
        get().switchWorkspace(wsId)
        set({ view: 'project' })
      },

      openCliSessions() {
        const id = get().config.activeWorkspace
        if (!get().config.workspaces.some((w) => w.id === id)) return
        get().openProject(id)
        set({ projectAnchor: 'cliSessions' })
      },

      clearProjectAnchor() {
        set({ projectAnchor: null })
      },

      async openCliSession(wsId, row) {
        const ws = get().config.workspaces.find((w) => w.id === wsId)
        if (!ws) return 'That project is gone.'
        if (ws.machineId) return 'Only on this computer for now'
        // Already a chat (opened a moment ago, or a double click): show that one.
        const known = (): boolean => {
          for (const w of get().config.workspaces) {
            const open = w.panes.find((p) => p.chatSessionId === row.sessionId)
            if (open) {
              get().revealPane(open.id)
              return true
            }
            const closed = w.history.find((h) => h.pane.chatSessionId === row.sessionId)
            if (closed) {
              get().reopenChat(w.id, closed.pane.id)
              return true
            }
          }
          return false
        }
        if (known()) return null
        const account = accountById(get().config, row.accountId)
        if (!account) return 'That account is gone.'
        const r = await api.chat.cliTranscript(wsId, row.accountId, row.sessionId)
        if (!r.ok) return r.error
        if (known()) return null
        if (!get().config.workspaces.some((w) => w.id === wsId)) return 'That project is gone.'
        track('feature.chat.cli-import')
        if (get().config.activeWorkspace !== wsId) get().switchWorkspace(wsId)
        const id = addPaneToActive({
          accountId: account.id,
          cwd: r.cwd,
          args: [],
          shell: false,
          view: 'chat',
          slotId: null
        })
        patchPane(id, {
          title: row.title || autoTitle({ cwd: r.cwd, shell: false }),
          chatSessionId: row.sessionId,
          resume: true,
          hasConversation: true
        })
        // The past messages show like a resumed chat's; the CLI resumes the session itself.
        chat.begin(
          id,
          threadFromCli(
            r.entries,
            row.sessionId,
            `Opened from ${row.cli}’s history · ${account.name}`,
            now()
          )
        )
        return null
      },

      reopenChat(wsId, paneId) {
        const ws = get().config.workspaces.find((w) => w.id === wsId)
        const entry = ws?.history.find((h) => h.pane.id === paneId)
        if (!ws || !entry || findPane(get().config, paneId)) return
        get().switchWorkspace(wsId)
        const s = get()
        const active = activeWorkspace(s)
        const layout = placePane(active, paneId, null)
        // Same id as before: its saved chat view loads, and its first start resumes.
        spawned.delete(paneId)
        set({
          config: withWorkspace(s.config, wsId, (w) => ({
            ...w,
            panes: [...w.panes, { ...entry.pane, resume: true }],
            layout,
            history: w.history.filter((h) => h.pane.id !== paneId)
          })),
          runtime: { ...s.runtime, [paneId]: freshRuntime() },
          focusedPaneId: paneId,
          zoomedPaneId: null,
          view: 'grid'
        })
      },

      deleteChat(wsId, paneId) {
        track('feature.chat.delete')
        if (findPane(get().config, paneId)) return dropPane(paneId, false)
        get().updateConfig((c) =>
          withWorkspace(c, wsId, (w) => ({
            ...w,
            history: w.history.filter((h) => h.pane.id !== paneId)
          }))
        )
        forgetChat(paneId)
      },

      renamePane(paneId, title) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane) return
        patchPane(paneId, { title: title.trim().slice(0, 128) || autoTitle(pane) })
      },

      chatApprove(paneId, reqId, decision, answers) {
        chat.approve(paneId, reqId, decision, answers)
      },

      chatInterrupt(paneId) {
        // A CLI with no way to stop a turn (agy): end the process, carry on the conversation.
        if (chat.thread(paneId).controls?.live.interrupt === false) {
          chat.settle(paneId, 'Interrupted')
          return restartChatQuietly(paneId)
        }
        if (chat.thread(paneId).busy) stoppedTurns.add(paneId)
        chat.interrupt(paneId)
      },

      async chatRewind(paneId, itemId, mode) {
        track('feature.chat.rewind')
        const t = chat.thread(paneId)
        const at = t.items.findIndex((it) => it.id === itemId && it.kind === 'user')
        const item = t.items[at]
        if (item?.kind !== 'user') return 'That message is no longer in this chat.'
        if (t.busy) return 'Wait for the turn to end, or stop it first.'
        let files = 0
        if (touchesFiles(mode)) {
          const r = await api.chat.rewind(paneId, itemId)
          if (!r.ok) return r.error
          files = r.files.length
        }
        if (!touchesChat(mode)) {
          chat.notice(paneId, 'info', codeRewindNotice(item.text, files))
          return null
        }
        // The conversation goes on from there in a new session (no CLI here can resume a
        // session at an earlier message): the history before it is sent with the next one.
        const pane = findPane(get().config, paneId)?.pane
        const cli = accountById(get().config, pane?.accountId ?? null)?.cli ?? 'claude'
        const seed = buildRewindSeed(t.items.slice(0, at), cli) || null
        patchPane(paneId, { chatSessionId: null, hasConversation: false })
        get().restartPane(paneId)
        // After the restart's own notice, which the rewind drops with the later messages.
        chat.rewindTo(paneId, itemId, seed, rewindDivider(mode, files, new Date(now())))
        set({
          chatDrops: {
            ...get().chatDrops,
            [paneId]: { id: now(), label: '', text: '', images: [], prompt: item.text }
          }
        })
        return null
      },

      forkChat(paneId, replyId) {
        const found = findPane(get().config, paneId)
        if (!found || paneView(get().config, paneId) !== 'chat') return null
        const { pane, ws } = found
        const t = chat.thread(paneId)
        if (replyId === null && t.busy) {
          chat.notice(
            paneId,
            'info',
            'Wait for the answer to finish, or fork from an earlier reply.'
          )
          return null
        }
        const items = forkItems(t.items, replyId)
        if (!items?.some((it) => it.kind === 'user' || it.kind === 'handoff')) {
          chat.notice(
            paneId,
            'info',
            items ? 'Nothing to fork yet.' : 'That reply is no longer in this chat.'
          )
          return null
        }
        track('feature.chat.fork')
        const cli = accountById(get().config, pane.accountId)?.cli ?? 'claude'
        if (get().config.activeWorkspace !== ws.id) get().switchWorkspace(ws.id)
        const id = addPaneToActive({
          accountId: pane.accountId,
          cwd: pane.cwd,
          args: pane.args,
          shell: false,
          view: 'chat',
          slotId: null
        })
        patchPane(id, {
          title: forkTitle(pane.title),
          model: pane.model,
          effort: pane.effort,
          chatMode: pane.chatMode
        })
        // The view shows the conversation it carries; a new session hears it with the first
        // message, the way a rewound chat does (#170).
        const kept = items.map((it): typeof it =>
          it.kind === 'tool' && it.approval?.decided === null
            ? { ...it, approval: { ...it.approval, decided: 'deny' } }
            : it
        )
        chat.begin(
          id,
          addNotice(
            {
              ...EMPTY_THREAD,
              items: kept,
              seq: t.seq,
              restored: kept.length,
              seed: forkSeed(items, cli) || null
            },
            'divider',
            forkDivider(pane.title, new Date(now()))
          )
        )
        return id
      },

      async openSideChat(paneId, question, quote) {
        const found = findPane(get().config, paneId)
        if (!found || paneView(get().config, paneId) !== 'chat') return 'That chat is gone.'
        const { pane } = found
        const account = accountById(get().config, pane.accountId)
        if (!account) return 'This chat has no account.'
        if (!account.signedIn) return `${account.name} is not signed in yet.`
        if (found.ws.machineId) return 'Side chats run on this computer only.'
        const q = quote ? makeQuote(quote) : null
        const text = withQuotes(q ? [q] : [], question.trim())
        const open = get().sideChats[paneId]
        // One that failed or stopped starts again; a live one takes the question.
        if (open?.error) endSideChat(paneId)
        else if (open) {
          if (text) get().sideChatSend(paneId, text)
          return null
        }
        track('feature.chat.side')
        const id = sidePaneId(paneId)
        const gen = ++sideGens
        const parent = chat.thread(paneId)
        chat.begin(id, { ...EMPTY_THREAD, seed: sideSeed(parent.items, account.cli) || null })
        set({
          sideChats: { ...get().sideChats, [paneId]: { id, gen, started: false, error: null } }
        })
        if (text) sidePending.set(paneId, [{ text, images: [] }])
        const res = await api.chat.start({
          paneId: id,
          accountId: account.id,
          cwd: pane.cwd,
          args: pane.args,
          sessionId: null,
          continueLast: false,
          model: pane.model,
          effort: takesEffort(parent.models, pane.model) ? pane.effort : null,
          mode: pane.chatMode
        })
        // Closed (or closed and opened again) while it started.
        if (get().sideChats[paneId]?.gen !== gen) {
          if (res.ok && !get().sideChats[paneId]) api.chat.stop(id, true)
          return null
        }
        if (!res.ok) {
          sidePending.delete(paneId)
          patchSide(paneId, gen, { error: res.error })
          return res.error
        }
        patchSide(paneId, gen, { started: true })
        const waiting = sidePending.get(paneId) ?? []
        sidePending.delete(paneId)
        for (const m of waiting) chat.send(id, m.text, m.images)
        return null
      },

      sideChatSend(paneId, text, images = []) {
        const side = get().sideChats[paneId]
        if (!side || (!text.trim() && !images.length)) return
        if (!side.started) {
          if (side.error) return
          sidePending.set(paneId, [...(sidePending.get(paneId) ?? []), { text, images }])
          return
        }
        chat.send(side.id, text, images)
      },

      sideChatInterrupt(paneId) {
        const side = get().sideChats[paneId]
        if (side?.started) chat.interrupt(side.id)
      },

      closeSideChat(paneId) {
        endSideChat(paneId)
      },

      async refreshRunning() {
        const [chats, host] = await Promise.all([
          api.chat.alive().catch(() => []),
          api.pty.list().catch(() => [])
        ])
        set({
          running: {
            chats: parseRows(aliveChatSchema, chats),
            host: parseRows(hostPaneSchema, host),
            at: now()
          }
        })
      },

      stopRunning(kind, id) {
        track(`feature.running.stop.${kind}`)
        if (kind === 'chat') {
          // The CLI ends; the chat stays where it is and resumes on its next message.
          if (chat.thread(id).busy) chat.settle(id, 'Stopped from Running')
          api.chat.stop(id, false)
          if (get().runtime[id]?.started) {
            parked.add(id)
            patchRuntime(id, { pid: null, startedAt: null })
          }
        } else if (kind === 'side') {
          const owner = ownerPaneId(id)
          if (isSidePaneId(id) && get().sideChats[owner]?.id === id) endSideChat(owner)
          else api.chat.stop(id, true)
        } else if (kind === 'terminal') {
          const owner = drawerOwnerId(id)
          if (owner !== id && get().drawerLive[owner]) get().killDrawer(owner)
          else api.pty.kill(id)
        } else {
          get().previewStop(id)
        }
        const cur = get().running
        if (cur) set({ running: withoutStopped(cur, kind, id) })
        setTimeout(() => void get().refreshRunning(), 400)
      },

      chatMove(paneId, cwd) {
        const found = findPane(get().config, paneId)
        if (!found || found.ws.machineId || paneView(get().config, paneId) !== 'chat') return false
        const { pane } = found
        if (pane.hasConversation || chat.thread(paneId).busy || !newThread(chat.thread(paneId)))
          return false
        const from = get().chatFrom[paneId] ?? pane.cwd
        const named = pane.title !== autoTitle(pane)
        patchPane(paneId, {
          cwd,
          chatSessionId: null,
          ...(named ? {} : { title: autoTitle({ shell: false, cwd }) })
        })
        set({ chatFrom: { ...get().chatFrom, [paneId]: from } })
        chat.clear(paneId)
        if (get().runtime[paneId]?.requested) restartChatQuietly(paneId)
        return true
      },

      chatRetry(paneId) {
        const pane = findPane(get().config, paneId)?.pane
        if (!pane || pane.hasConversation) return get().restartPane(paneId)
        chat.clear(paneId)
        restartChatQuietly(paneId)
      },

      async chatSendInWorktree(paneId, text, images) {
        track('feature.chat.send.worktree')
        const found = findPane(get().config, paneId)
        if (!found) return 'That chat is gone.'
        const back = (error: string): string => {
          if (findPane(get().config, paneId))
            set({
              chatDrops: {
                ...get().chatDrops,
                [paneId]: { id: now(), label: '', text: '', images, prompt: text }
              }
            })
          return error
        }
        const slug = raceSlug(text).replace(/^race$/, 'chat')
        let made: GitWorktreeResult = { ok: false, error: 'Could not create the worktree.' }
        for (let n = 1; n <= 20; n++) {
          made = await get().makeWorktree(
            found.ws.id,
            found.pane.cwd,
            `chat/${slug}${n > 1 ? `-${n}` : ''}`
          )
          if (made.ok || !/exist/i.test(made.error)) break
        }
        if (!made.ok) return back(made.error)
        firstMessages.set(paneId, text)
        firstImages.set(paneId, images)
        if (!get().chatMove(paneId, made.dir)) {
          firstMessages.delete(paneId)
          firstImages.delete(paneId)
          return back('This chat already has a message.')
        }
        return null
      },

      chatNew(paneId) {
        if (paneView(get().config, paneId) !== 'chat') return null
        track('feature.chat.new')
        const pane = findPane(get().config, paneId)?.pane
        if (!pane) return null
        // Never archive a half-written turn: the user stops it first.
        if (chat.thread(paneId).busy) {
          chat.notice(paneId, 'info', 'Stop the answer first, then start a new conversation.')
          return null
        }
        if (pane.hasConversation) {
          // The old conversation goes to History under its own id, the way closing it would;
          // this chat carries on as a new pane in the same place (#182).
          const id = newId('p')
          archiveAndReplace(paneId, {
            ...pane,
            id,
            hasConversation: false,
            chatSessionId: null,
            title: autoTitle(pane)
          })
          void spawn(id)
          return id
        }
        // Nothing said yet: nothing for History. A new conversation is named by its first message.
        patchPane(paneId, { chatSessionId: null, hasConversation: false, title: autoTitle(pane) })
        get().restartPane(paneId)
        // After the restart's own notice: a new conversation starts on an empty view.
        chat.clear(paneId)
        return paneId
      },

      hoverPane(paneId, on) {
        if (on ? get().hoverPaneId !== paneId : get().hoverPaneId === paneId)
          set({ hoverPaneId: on ? paneId : null })
      },

      focusPane(paneId) {
        if (get().focusedPaneId !== paneId) set({ focusedPaneId: paneId })
        if (paneId && paneView(get().config, paneId) === 'chat') {
          const ws = findPane(get().config, paneId)?.ws
          if (ws) lastChat.set(ws.id, paneId)
        }
      },

      focusDirection(dir) {
        const s = get()
        if (s.zoomedPaneId || !s.focusedPaneId) {
          if (!s.focusedPaneId) set({ focusedPaneId: visiblePaneIds(s)[0] ?? null })
          return
        }
        const next = neighborInDirection(rects.all(), s.focusedPaneId, dir)
        if (next) set({ focusedPaneId: next })
      },

      toggleZoom(paneId) {
        const s = get()
        if (s.zoomedPaneId && (!paneId || paneId === s.zoomedPaneId)) {
          set({ zoomedPaneId: null })
          return
        }
        const ws = activeWorkspace(s)
        const target = paneId ?? s.focusedPaneId ?? paneIds(ws.layout)[0]
        if (target && ws.panes.some((p) => p.id === target)) {
          set({ zoomedPaneId: target, focusedPaneId: target, view: 'grid' })
        }
      },

      revealPane(paneId) {
        const found = findPane(get().config, paneId)
        if (!found) return
        if (get().config.activeWorkspace !== found.ws.id) get().switchWorkspace(found.ws.id)
        const ws = activeWorkspace(get())
        if (!paneIds(ws.layout).includes(paneId)) {
          updateActiveLayout((w) => placePane(w, paneId, null))
        }
        set({ focusedPaneId: paneId, view: 'grid', modal: null, zoomedPaneId: null })
      },

      async switchBranch(paneId, kind, name) {
        const r = await api.git.switchBranch(paneId, kind, name)
        // Every pane on that folder shows the new branch at once, not at the next poll.
        await get().refreshGit()
        return r.ok ? null : r.error
      },

      async refreshGit() {
        if (typeof document !== 'undefined' && document.hidden) return
        const ws = activeWorkspace(get())
        // One git call per folder: panes often share one.
        const byCwd = new Map<string, string[]>()
        for (const p of ws.panes) byCwd.set(p.cwd, [...(byCwd.get(p.cwd) ?? []), p.id])
        const results = await Promise.all(
          [...byCwd.values()].map(async (ids) => [ids, await api.git.status(ids[0]!)] as const)
        )
        const next = { ...get().git }
        let changed = false
        for (const [ids, st] of results) {
          for (const id of ids) {
            const cur = next[id]
            if (
              !cur ||
              cur.repo !== st.repo ||
              cur.branch !== st.branch ||
              cur.changed !== st.changed ||
              cur.ahead !== st.ahead ||
              cur.behind !== st.behind
            ) {
              next[id] = st
              changed = true
            }
          }
        }
        if (changed) set({ git: next })
      },

      toggleDiff(open) {
        const diffOpen = open ?? !get().diffOpen
        if (diffOpen !== get().diffOpen) set({ diffOpen })
      },

      askGit(paneId, what) {
        // The panel shows the focused pane's repo. A new id every time: the last one may be
        // taken already (gitAsk back to null).
        set({ focusedPaneId: paneId, diffOpen: true, gitAsk: { id: ++gitAskSeq, paneId, what } })
      },

      takeGitAsk(id) {
        if (get().gitAsk?.id === id) set({ gitAsk: null })
      },

      openDiffSource(paneId, source) {
        set({
          focusedPaneId: paneId,
          diffOpen: true,
          diffSourceAsk: { id: ++gitAskSeq, paneId, source }
        })
      },

      takeDiffSourceAsk(id) {
        if (get().diffSourceAsk?.id === id) set({ diffSourceAsk: null })
      },

      startChatWith(paneId, prompt) {
        const s = get()
        const found = findPane(s.config, paneId)
        if (!found) return 'That pane is gone.'
        const { ws, pane } = found
        // The pane's own account when it is a chat's, else the project's, else the last used.
        const account =
          [pane.accountId, ws.accountId, s.config.settings.defaultAccountId]
            .map((id) => accountById(s.config, id ?? null))
            .find((a) => a && AGENT_CLI_SPECS[a.cli].chat) ??
          s.config.accounts.find((a) => AGENT_CLI_SPECS[a.cli].chat && a.signedIn)
        if (!account) return 'Add an account to chat with first.'
        if (s.config.activeWorkspace !== ws.id) get().switchWorkspace(ws.id)
        const target = addPaneToActive({
          accountId: account.id,
          cwd: projectFolder(ws) ?? pane.cwd,
          args: [],
          shell: false,
          slotId: null
        })
        set({
          chatDrops: {
            ...get().chatDrops,
            [target]: { id: now(), label: '', text: '', images: [], prompt }
          }
        })
        get().revealPane(target)
        return null
      },

      async openBranchPane(paneId, from, name) {
        const c = get().config
        const found = findPane(c, paneId)
        if (!found) return 'That pane is gone.'
        const base = found.pane
        const r = await get().makeWorktree(found.ws.id, base.cwd, name, { from })
        if (!r.ok) return r.error
        // Same account and view as the pane it came from; a preview has none, so the project's.
        const accountId = base.shell
          ? null
          : ((
              accountById(c, base.accountId) ??
              accountById(c, found.ws.accountId) ??
              accountById(c, c.settings.defaultAccountId) ??
              c.accounts[0]
            )?.id ?? null)
        get().createPane({
          accountId,
          cwd: r.dir,
          args: [],
          shell: base.shell || accountId === null,
          slotId: null,
          view: paneView(c, paneId) === 'terminal' ? 'terminal' : undefined
        })
        void get().refreshGit()
        return null
      },

      typeInPane(paneId, text) {
        bus.input(paneId, text)
      },

      runLogin(paneId) {
        bus.input(paneId, '/login\r')
        patchRuntime(paneId, { loginStarted: true })
      },

      // ---- layout --------------------------------------------------------------

      applyPreset(id) {
        updateActiveLayout((ws) => {
          const shown = paneIds(ws.layout)
          const hidden = ws.panes.map((p) => p.id).filter((p) => !shown.includes(p))
          return buildPreset(id, [...shown, ...hidden], () => newId('s'))
        })
        set({ zoomedPaneId: null })
      },

      showAllPanes() {
        updateActiveLayout((ws) => {
          const shown = paneIds(ws.layout)
          const hidden = ws.panes.map((p) => p.id).filter((p) => !shown.includes(p))
          return autoGrid([...shown, ...hidden])
        })
      },

      swap(a, b) {
        if (a === b) return
        updateActiveLayout((ws) => (ws.layout ? swapPanes(ws.layout, a, b) : ws.layout))
      },

      setSplitSizes(path, sizes) {
        updateActiveLayout((ws) => (ws.layout ? setSizesAt(ws.layout, path, sizes) : ws.layout))
      },

      // ---- workspaces ----------------------------------------------------------

      switchWorkspace(id) {
        const s = get()
        const ws = s.config.workspaces.find((w) => w.id === id)
        if (!ws) return
        set({
          config: { ...s.config, activeWorkspace: id },
          activated: { ...s.activated, [id]: true },
          zoomedPaneId: null,
          closingPaneId: null,
          focusedPaneId: paneIds(ws.layout)[0] ?? null,
          view: 'grid',
          modal: null
        })
      },

      switchWorkspaceIndex(index) {
        const ws = get().config.workspaces[index]
        if (ws) get().switchWorkspace(ws.id)
      },

      createProject(input) {
        const name = input.name.trim().slice(0, 64)
        if (!name) return 'Give the project a name.'
        const s = get()
        if (s.config.workspaces.some((w) => w.name.toLowerCase() === name.toLowerCase()))
          return `A project named ${name} exists.`
        const accountId =
          input.accountId && s.config.accounts.some((a) => a.id === input.accountId)
            ? input.accountId
            : null
        const machineId =
          input.machineId && s.config.machines.some((m) => m.id === input.machineId)
            ? input.machineId
            : null
        const folder = input.folder.trim().slice(0, 4096)
        const ws: Workspace = {
          id: newId('ws'),
          name,
          icon: '',
          color: '',
          machineId,
          folder,
          preview: { command: '', url: '' },
          accountId,
          panes: [],
          layout: null,
          history: [],
          team: [],
          worktreePanes: false,
          worktreeSetup: defaultWorktreeSetup(),
          worktreePorts: [],
          races: [],
          actions: [],
          createdAt: now()
        }
        set({ config: { ...s.config, workspaces: [...s.config.workspaces, ws] } })
        get().switchWorkspace(ws.id)
        // Its icon from what's in the folder (#80), unless one was picked meanwhile.
        if (folder && !machineId) {
          const suggest = async (tries: number): Promise<void> => {
            const ids = await api.project.suggestIcons(ws.id)
            // Main learns of the project once the config is saved: ask again shortly.
            if (ids === null) {
              if (tries > 0) setTimeout(() => void suggest(tries - 1), 300)
              return
            }
            const cur = get().config.workspaces.find((w) => w.id === ws.id)
            if (ids[0] && cur && !cur.icon) get().setWorkspaceIcon(ws.id, ids[0])
          }
          void suggest(10)
        }
        if (input.startChat && folder && accountId) {
          const paneId = get().createPane({
            accountId,
            cwd: folder,
            args: [],
            shell: false,
            slotId: null
          })
          const prompt = input.prompt?.trim()
          if (prompt)
            set({
              chatDrops: {
                ...get().chatDrops,
                [paneId]: { id: now(), label: '', text: '', images: [], prompt }
              }
            })
        }
        track('feature.project.create')
        return null
      },

      setWorkspaceIcon(id, icon) {
        if (icon && !PROJECT_ICON_ID.test(icon)) return
        get().updateConfig((cfg) => withWorkspace(cfg, id, (w) => ({ ...w, icon })))
      },

      async openPreview(wsId) {
        const s = get()
        const ws = s.config.workspaces.find((w) => w.id === wsId)
        if (!ws || ws.machineId) return
        if (s.config.activeWorkspace !== wsId) get().switchWorkspace(wsId)
        const open = ws.panes.find((p) => p.view === 'preview')
        if (open) return get().revealPane(open.id)
        let cwd = projectFolder(ws)
        if (!cwd) {
          const picked = await api.dialog.pickFolder(s.config.settings.defaultCwd)
          if (!picked) return
          cwd = contractHome(picked, s.info.homeDir)
          get().setWorkspaceFolder(wsId, cwd)
        }
        const id = addPaneToActive({
          accountId: null,
          cwd,
          args: [],
          shell: true,
          slotId: null,
          view: 'preview'
        })
        patchPane(id, { title: 'Preview' })
      },

      async previewStart(paneId, command, url) {
        const found = findPane(get().config, paneId)
        if (!found) return
        if (command !== undefined)
          get().updateConfig((c) =>
            withWorkspace(c, found.ws.id, (w) => ({
              ...w,
              preview: { command: command.trim().slice(0, 1000), url: (url ?? '').trim() }
            }))
          )
        const ws = get().config.workspaces.find((w) => w.id === found.ws.id)
        // A worktree's preview runs on its own port (#168).
        const fixed = withPort(
          ws?.preview.url ?? '',
          ws ? worktreePortOf(ws.worktreePorts, found.pane.cwd) : null
        )
        set({
          previews: {
            ...get().previews,
            [paneId]: { ...freshPreview(), state: 'starting', url: isLocalUrl(fixed) ? fixed : '' }
          }
        })
        const r = await api.preview.start(paneId)
        if (!r.ok) {
          const cur = get().previews[paneId] ?? freshPreview()
          set({
            previews: {
              ...get().previews,
              [paneId]: { ...cur, state: 'stopped', exitCode: null, error: r.error }
            }
          })
        }
      },

      previewAttach(paneId, drop) {
        const s = get()
        const ws = findPane(s.config, paneId)?.ws
        if (!ws) return 'That preview is gone.'
        const chats = ws.panes.filter((p) => paneView(s.config, p.id) === 'chat')
        const last = lastChat.get(ws.id)
        let target = chats.find((p) => p.id === last)?.id ?? chats[chats.length - 1]?.id ?? null
        if (!target) {
          const account =
            accountById(s.config, ws.accountId) ??
            accountById(s.config, s.config.settings.defaultAccountId) ??
            s.config.accounts.find((a) => AGENT_CLI_SPECS[a.cli].chat && a.signedIn)
          if (!account) return 'Add an account to chat with first.'
          target = addPaneToActive({
            accountId: account.id,
            cwd: projectFolder(ws) ?? findPane(s.config, paneId)!.pane.cwd,
            args: [],
            shell: false,
            slotId: null
          })
        }
        set({ chatDrops: { ...get().chatDrops, [target]: { ...drop, id: now() } } })
        get().revealPane(target)
        return null
      },

      takeChatDrop(paneId) {
        if (!get().chatDrops[paneId]) return
        const { [paneId]: _taken, ...chatDrops } = get().chatDrops
        set({ chatDrops })
      },

      previewStop(paneId) {
        api.preview.stop(paneId)
        const cur = get().previews[paneId]
        if (cur)
          set({
            previews: { ...get().previews, [paneId]: { ...cur, state: 'stopped', exitCode: null } }
          })
      },

      setWorkspaceFolder(id, folder) {
        const f = folder.trim().slice(0, 4096)
        get().updateConfig((cfg) => withWorkspace(cfg, id, (w) => ({ ...w, folder: f })))
      },

      renameWorkspace(id, name) {
        const trimmed = name.trim().slice(0, 64)
        if (!trimmed) return
        set({ config: withWorkspace(get().config, id, (w) => ({ ...w, name: trimmed })) })
      },

      moveWorkspace(id, index) {
        const { config } = get()
        const from = config.workspaces.findIndex((w) => w.id === id)
        const workspaces = moveItem(config.workspaces, from, index)
        if (workspaces !== config.workspaces) set({ config: { ...config, workspaces } })
      },

      setWorkspaceMachine(id, machineId) {
        const c = get().config
        if (machineId && !c.machines.some((m) => m.id === machineId)) return
        get().updateConfig((cfg) =>
          withWorkspace(cfg, id, (w) => (w.panes.length ? w : { ...w, machineId }))
        )
      },

      addMachine(name, sshHost) {
        const n = name.trim().slice(0, 64)
        const host = sshHost.trim()
        if (!n) return 'Give the machine a name.'
        if (!SSH_HOST.test(host) || host.length > 255)
          return 'Use a Host from ~/.ssh/config or user@host (no spaces, not starting with -).'
        const c = get().config
        if (c.machines.some((m) => m.name.toLowerCase() === n.toLowerCase()))
          return `A machine named ${n} exists.`
        get().updateConfig((cfg) => ({
          ...cfg,
          machines: [...cfg.machines, { id: newId('m'), name: n, sshHost: host }]
        }))
        return null
      },

      removeMachine(id) {
        get().updateConfig((cfg) => ({
          ...cfg,
          machines: cfg.machines.filter((m) => m.id !== id),
          workspaces: cfg.workspaces.map((w) =>
            w.machineId === id ? { ...w, machineId: null } : w
          )
        }))
      },

      deleteWorkspace(id) {
        const s = get()
        if (s.config.workspaces.length <= 1) return
        const ws = s.config.workspaces.find((w) => w.id === id)
        if (!ws) return
        ws.panes.forEach((p) => dropPane(p.id))
        ws.history.forEach((h) => forgetChat(h.pane.id))
        const after = get()
        const workspaces = after.config.workspaces.filter((w) => w.id !== id)
        const activated = { ...after.activated }
        delete activated[id]
        set({ config: { ...after.config, workspaces }, activated })
        if (after.config.activeWorkspace === id) get().switchWorkspace(workspaces[0]!.id)
      },

      // ---- accounts ------------------------------------------------------------

      async addAccount(name, color, cli = 'claude') {
        const res = await get().createAccount(name, cli)
        if (!res.ok) return res.error
        get().updateAccount(res.id, { color })
        return null
      },

      async createAccount(name, cli) {
        const trimmed = name.trim().slice(0, 64)
        if (!trimmed) return { ok: false, error: 'Enter a name.' }
        const s = get()
        if (s.config.accounts.some((a) => a.name.toLowerCase() === trimmed.toLowerCase())) {
          return { ok: false, error: 'An account with that name already exists.' }
        }
        const taken = new Set(s.config.accounts.map((a) => baseName(a.configDir)))
        const slug = uniqueSlug(slugify(trimmed), taken)
        const res = await api.account.createDir(slug)
        if (!res.ok) return { ok: false, error: res.error }
        const account: Account = {
          id: newId('a'),
          name: trimmed,
          cli,
          configDir: res.dir,
          color: nextFreeColor(get().config.accounts),
          // gemini and agy ask to sign in on their first launch; the /login banner is claude's.
          signedIn: cli !== 'claude',
          imported: false,
          icon: '',
          folderId: null
        }
        get().updateConfig((c) => ({
          ...c,
          accounts: [...c.accounts, account],
          settings: { ...c.settings, defaultAccountId: c.settings.defaultAccountId ?? account.id }
        }))
        track(eventName('feature', `account.create.${cli}`))
        return { ok: true, id: account.id }
      },

      importAccount(dir, cli = 'claude') {
        const trimmed = dir.trim()
        if (!trimmed) return { ok: false, error: 'Choose a folder.' }
        const s = get()
        if (s.config.accounts.some((a) => a.configDir === trimmed)) {
          return { ok: false, error: 'That folder is already an account.' }
        }
        const base = slugify(baseName(trimmed).replace(/^\.+/, '')) || 'imported'
        const name = uniqueSlug(base, new Set(s.config.accounts.map((a) => a.name)))
        const account: Account = {
          id: newId('a'),
          name,
          cli,
          configDir: trimmed,
          color: nextFreeColor(s.config.accounts),
          signedIn: true,
          imported: true,
          icon: '',
          folderId: null
        }
        get().updateConfig((c) => ({
          ...c,
          accounts: [...c.accounts, account],
          settings: { ...c.settings, defaultAccountId: c.settings.defaultAccountId ?? account.id }
        }))
        track(eventName('feature', `account.import.${cli}`))
        return { ok: true, id: account.id }
      },

      updateAccount(id, patch) {
        const name = patch.name?.trim().slice(0, 64)
        get().updateConfig((c) => ({
          ...c,
          accounts: c.accounts.map((a) => {
            if (a.id !== id) return a
            const folderId =
              patch.folderId === undefined ||
              (patch.folderId && !c.accountFolders.some((f) => f.id === patch.folderId))
                ? a.folderId
                : patch.folderId
            return {
              ...a,
              name: name || a.name,
              color: patch.color ?? a.color,
              folderId
            }
          })
        }))
      },

      moveAccountToFolder(id, folderId) {
        get().updateConfig((c) => {
          if (folderId && !c.accountFolders.some((f) => f.id === folderId)) return c
          return {
            ...c,
            accounts: c.accounts.map((a) => (a.id === id ? { ...a, folderId } : a))
          }
        })
      },

      createFolder(name) {
        const trimmed = name.trim().slice(0, 64)
        if (!trimmed || get().config.accountFolders.length >= 32) return null
        const id = newId('f')
        get().updateConfig((c) => ({
          ...c,
          accountFolders: [
            ...c.accountFolders,
            { id, name: trimmed, collapsed: false, icon: '', color: '' }
          ]
        }))
        return id
      },

      renameFolder(id, name) {
        const trimmed = name.trim().slice(0, 64)
        if (!trimmed) return
        get().updateConfig((c) => ({
          ...c,
          accountFolders: c.accountFolders.map((f) => (f.id === id ? { ...f, name: trimmed } : f))
        }))
      },

      toggleFolder(id) {
        get().updateConfig((c) => ({
          ...c,
          accountFolders: c.accountFolders.map((f) =>
            f.id === id ? { ...f, collapsed: !f.collapsed } : f
          )
        }))
      },

      deleteFolder(id) {
        get().updateConfig((c) => ({
          ...c,
          accountFolders: c.accountFolders.filter((f) => f.id !== id),
          accounts: c.accounts.map((a) => (a.folderId === id ? { ...a, folderId: null } : a))
        }))
      },

      renameAccount(id, name) {
        const trimmed = name.trim().slice(0, 64)
        if (!trimmed) return
        get().updateConfig((c) => ({
          ...c,
          accounts: c.accounts.map((a) => (a.id === id ? { ...a, name: trimmed } : a))
        }))
      },

      async removeAccount(id, deleteDir) {
        const s = get()
        const account = accountById(s.config, id)
        if (!account) return null
        // Panes first: a running claude must not keep writing into a dir being deleted.
        s.config.workspaces
          .flatMap((w) => w.panes)
          .filter((p) => p.accountId === id)
          .forEach((p) => dropPane(p.id))
        if (deleteDir) {
          const res = await api.account.deleteDir(account.configDir)
          if (!res.ok) return res.error
        }
        get().updateConfig((c) => ({
          ...c,
          accounts: c.accounts.filter((a) => a.id !== id),
          workspaces: c.workspaces.map((w) => (w.accountId === id ? { ...w, accountId: null } : w)),
          settings: {
            ...c.settings,
            defaultAccountId:
              c.settings.defaultAccountId === id ? null : c.settings.defaultAccountId
          }
        }))
        return null
      },

      async setSharedMode(mode) {
        const res = await api.shared.apply(mode)
        if (!res.ok) return res.error
        get().updateSettings({ sharedMode: mode })
        set({ sharedReport: res.report })
        return null
      },

      restartClaudePanes() {
        const s = get()
        const ids = s.config.workspaces
          .flatMap((w) => w.panes)
          .filter((p) => !p.shell && s.runtime[p.id]?.requested)
          .map((p) => p.id)
        ids.forEach((id) => get().restartPane(id))
        return ids.length
      },

      async loadMods() {
        if (get().mods.loading) return
        set({ mods: { ...get().mods, loading: true } })
        const accounts = await api.mods.list()
        set({ mods: { loading: false, accounts } })
      },

      async setModEnabled(accountId, mod, enabled) {
        const res = await api.mods.setEnabled(accountId, mod, enabled)
        if (!res.ok) return res.error
        const same = (m: ModInfo): boolean =>
          m.id === mod.id && m.scope === mod.scope && m.projectPath === mod.projectPath
        const accounts = get().mods.accounts?.map((a) =>
          a.accountId === accountId && a.ok
            ? { ...a, mods: a.mods.map((m) => (same(m) ? { ...m, enabled } : m)) }
            : a
        )
        set({ mods: { ...get().mods, accounts: accounts ?? null } })
        return null
      },

      markSignedIn(id) {
        get().updateConfig((c) => ({
          ...c,
          accounts: c.accounts.map((a) => (a.id === id ? { ...a, signedIn: true } : a))
        }))
        // Its sign-in terminals become chats (nothing else switches a pane to chat now).
        for (const paneId of signInPanes) {
          if (findPane(get().config, paneId)?.pane.accountId !== id) continue
          signInPanes.delete(paneId)
          get().setPaneView(paneId, 'chat')
        }
      },

      loginAccount(id) {
        const account = accountById(get().config, id)
        if (account && DIALOG_LOGIN_CLIS.includes(account.cli))
          set({ modal: { kind: 'login', accountId: id } })
        else if (account) get().loginInTerminal(id)
      },

      loginInTerminal(id) {
        const s = get()
        if (!accountById(s.config, id)) return
        const paneId = addPaneToActive(
          {
            accountId: id,
            cwd: s.config.settings.defaultCwd,
            args: [],
            shell: false,
            slotId: null
          },
          { loginFlow: true }
        )
        set({ zoomedPaneId: paneId })
      },

      paneNotice(paneId, title, body) {
        const s = get()
        const found = findPane(s.config, paneId)
        if (!found || !s.config.settings.notifyPanes || attending(paneId)) return
        const where = `${found.pane.title} · ${found.ws.name}`
        api.notify.pane(paneId, (title ? `${title} · ${where}` : where).slice(0, 120), body)
      },

      async loadUsage() {
        set({ usage: await api.usage.get() })
      },

      // ---- themes --------------------------------------------------------------

      async loadThemes() {
        const r = await api.themes.list()
        set({ themes: [...BUILT_IN_THEMES, ...r.themes], themeProblems: r.problems })
      },

      chooseTheme(id) {
        track('feature.theme.choose')
        const t = get().themes.find((x) => x.id === id)
        if (!t) return
        const slot = t.mode === 'dark' ? 'themeDark' : 'themeLight'
        const follow = get().config.settings.theme === 'system'
        // A theme comes with its own accent; picking one drops an accent laid over the last.
        get().updateSettings({ [slot]: id, accent: 'theme', ...(follow ? {} : { theme: t.mode }) })
      },

      async importTheme() {
        const r = await api.themes.import()
        if (!r) return null
        if (!r.ok) return r.error
        await get().loadThemes()
        get().chooseTheme(r.id)
        return null
      },

      setThemeDraft(t) {
        set({ themeDraft: t })
      },

      async saveThemeDraft() {
        const draft = get().themeDraft
        if (!draft) return null
        const r = await api.themes.save(draft)
        if (!r.ok) return r.error
        await get().loadThemes()
        set({ themeDraft: null })
        get().chooseTheme(r.id)
        return null
      },

      async deleteTheme(id) {
        const r = await api.themes.delete(id)
        if (!r.ok) return r.error
        await get().loadThemes()
        return null
      },

      // ---- settings ------------------------------------------------------------

      answerSwitch(paneId, answer, dontAsk = false) {
        track(`feature.autoswitch.${answer}`)
        const ask = get().switchAsks.find((a) => a.paneId === paneId)
        set({ switchAsks: get().switchAsks.filter((a) => a.paneId !== paneId) })
        const s = get()
        const pane = findPane(s.config, paneId)?.pane
        const from = pane ? accountById(s.config, pane.accountId) : null
        // A pane closed or switched by hand meanwhile: nothing to do.
        if (!ask || !from || from.id !== ask.fromId || !ask.toId) return
        if (answer === 'stay') {
          declined.set(paneId, from.id)
          return
        }
        if (dontAsk) s.updateSettings({ autoSwitchMode: 'auto' })
        if (switching.has(paneId)) return
        // The asked account may have filled up or signed out while the question was open.
        const at = s.config.settings.autoSwitchAt
        const asked = accountById(s.config, ask.toId)
        const room = (a: Account): boolean =>
          a.signedIn && (peakUse(s.usage.limits[a.id], now())?.pct ?? 0) < at
        const to =
          asked && room(asked)
            ? asked
            : nextAccount(
                s.config.accounts,
                from,
                s.usage.limits,
                now(),
                at,
                s.config.settings.prefs.switchOrder
              )
        if (!to) {
          askSwitch({ ...ask, toId: null })
          return
        }
        void runSwitch(paneId, to, ask.reason, ask.resend)
      },

      updateSettings(patch) {
        get().updateConfig((c) => ({ ...c, settings: { ...c.settings, ...patch } }))
      },

      setPref(key, value) {
        track('feature.settings.change')
        get().updateConfig((c) => ({
          ...c,
          settings: { ...c.settings, prefs: { ...c.settings.prefs, [key]: value } }
        }))
      },

      setClaudePath(path) {
        get().updateConfig((c) => ({ ...c, claudePath: path }))
      },

      async detectClaude() {
        const claude = await api.claude.detect(get().config.claudePath)
        set({ claude })
      },

      setSystemTheme(theme) {
        if (theme !== get().systemTheme) set({ systemTheme: theme })
      },

      async checkForUpdates(reason) {
        if (get().update.checking) return
        set({ update: { ...get().update, checking: true } })
        const result = await api.update.check(reason)
        // A skipped launch check keeps whatever an earlier check found.
        set({
          update: {
            ...get().update,
            checking: false,
            result: result.status === 'skipped' ? get().update.result : result
          }
        })
        if (result.status !== 'available') return
        if (reason === 'launch') get().liveUpdate(result)
        else if (get().config.settings.prefs.backgroundDownload) void get().installUpdate()
      },

      async installUpdate() {
        if (get().update.install.phase !== 'idle') return
        set({ update: { ...get().update, installError: null } })
        const r = await api.update.download()
        // On success main reports `ready`; a cancelled download is not an error.
        if (!r.ok && !('cancelled' in r)) {
          set({
            update: {
              ...get().update,
              install: { phase: 'idle' },
              installError: { error: r.error, manual: r.manual }
            }
          })
        }
        // A background download that didn't finish: say there is a version, as without one.
        const { alerts, update } = get()
        if (!r.ok && alerts.waiting) {
          set({ alerts: { ...alerts, waiting: null } })
          if (update.result?.status === 'available') raiseUpdate(update.result, false)
        }
      },

      async restartToUpdate() {
        if (get().update.install.phase !== 'ready') return
        set({ update: { ...get().update, installError: null } })
        const r = await api.update.restart()
        // On success the app is quitting; there is nothing left to show.
        if (!r.ok && !('cancelled' in r)) {
          set({ update: { ...get().update, installError: { error: r.error, manual: r.manual } } })
        }
      },

      cancelUpdate() {
        void api.update.cancel()
      },

      dismissUpdated() {
        if (get().update.updatedTo) set({ update: { ...get().update, updatedTo: null } })
      },

      liveUpdate(u) {
        const s = get()
        // The status bar and sidebar item, whatever Update alerts says.
        if (!s.update.checking) set({ update: { ...s.update, result: u } })
        const { prefs } = s.config.settings
        const version = u.latest.version
        const install = get().update.install
        if (install.phase !== 'idle') {
          // Already on its way (or ready): only the bar.
          if (prefs.updateAlerts !== 'off' && s.alerts.waiting !== version)
            set({ alerts: { ...get().alerts, update: u } })
          return
        }
        if (prefs.backgroundDownload && u.inPlace !== false) {
          set({ alerts: { ...get().alerts, waiting: version } })
          void get().installUpdate()
          return
        }
        raiseUpdate(u, false)
      },

      laterUpdate() {
        const until = Date.now() + LATER_MS
        set({ alerts: { ...get().alerts, laterUntil: until } })
        setTimeout(() => {
          if (get().alerts.laterUntil === until) set({ alerts: { ...get().alerts, laterUntil: 0 } })
        }, LATER_MS)
      },

      liveReveal(kind) {
        if (kind === 'update') set({ alerts: { ...get().alerts, laterUntil: 0 } })
      },

      liveUnsupported(u) {
        const cur = get().alerts.unsupported
        if (cur?.minVersion !== u.minVersion) set({ alerts: { ...get().alerts, unsupported: u } })
      },

      liveAnnouncements(e) {
        const list = e.announcements
          .map(cleanAnnouncement)
          .filter((a): a is Announcement => a !== null)
        const store = localStore()
        const sorted = sortAnnouncements(list, readSeen(store, e.userId), Date.now())
        markSeen(store, e.userId, sorted.seen)
        const alerts = get().alerts
        const sameUser = alerts.userId === e.userId
        const known = new Set(sameUser ? alerts.notes.map((a) => a.id) : [])
        const notes = [
          ...sorted.notes.filter((a) => !known.has(a.id)),
          ...(sameUser ? alerts.notes : [])
        ].slice(0, 3)
        set({
          alerts: { ...get().alerts, userId: e.userId, important: sorted.important, notes }
        })
        // One notification per round, for the newest new note.
        const newest = sorted.notes[0]
        const plan = alertPlan(get().config.settings.prefs, {
          already: false,
          focused: windowFocused(),
          at: new Date()
        })
        if (newest && plan.notify) {
          const n = announcementNotice(newest)
          api.notify.app('note', n.title, n.body)
        }
      },

      dismissAnnouncement(id) {
        const alerts = get().alerts
        if (alerts.userId) markSeen(localStore(), alerts.userId, [id])
        set({
          alerts: {
            ...alerts,
            important: alerts.important.filter((a) => a.id !== id),
            notes: alerts.notes.filter((a) => a.id !== id)
          }
        })
      },

      // ---- ui ------------------------------------------------------------------

      setView(view) {
        if (view !== get().view) track(eventName('screen', view))
        set({ view, modal: null, accountsMode: 'list' })
      },

      revealNextApproval() {
        const s = get()
        const all = s.config.workspaces.flatMap((w) => w.panes.map((p) => p.id))
        const at = s.focusedPaneId ? all.indexOf(s.focusedPaneId) : -1
        const next = [...all.slice(at + 1), ...all.slice(0, at + 1)].find(
          (id) => s.runtime[id]?.status === 'approval'
        )
        if (next) get().revealPane(next)
      },

      openSettings(page) {
        const own = page === 'accounts' || page === 'mcp' || page === 'mods'
        track(eventName('screen', own ? page : `settings.${page}`))
        set({
          view: own ? page : 'settings',
          modal: null,
          accountsMode: 'list',
          ...(own ? {} : { settingsPage: page })
        })
      },

      setAccountsMode(mode) {
        if (mode !== 'list') track(eventName('screen', `accounts.${mode}`))
        set({ view: 'accounts', accountsMode: mode, modal: null })
      },

      openModal(modal) {
        if (modal) track(eventName('screen', `modal.${modal.kind}`))
        set({ modal })
      },

      closeModal() {
        set({ modal: null })
      },

      toggleSidebar() {
        get().updateSettings({ sidebarCollapsed: !get().config.settings.sidebarCollapsed })
      },

      showUpdates() {
        set({
          view: 'settings',
          modal: null,
          accountsMode: 'list',
          settingsAnchor: 'updates',
          settingsPage: 'about'
        })
      },

      clearSettingsAnchor() {
        set({ settingsAnchor: null })
      }
    }
  })

  // Rebound shortcuts apply at once, to the key handlers and to every hint drawn after.
  store.subscribe((s, prev) => {
    if (s.config.settings.shortcuts !== prev.config.settings.shortcuts)
      setShortcutBindings(s.config.settings.shortcuts)
  })

  // Persist every config change; main validates and writes it debounced (300 ms).
  store.subscribe((s, prev) => {
    if (s.ready && s.config !== prev.config) {
      void api.config.set(s.config).then((r) => {
        if (!r.ok) console.warn('[wraithgrid] config was rejected:', r.error)
      })
    }
  })

  return store
}
