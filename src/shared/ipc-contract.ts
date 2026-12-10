import { z } from 'zod'
import {
  CHAT_IMAGE_MAX,
  CHAT_IMAGE_TYPES,
  CHAT_IMAGES_MAX,
  CHAT_EFFORTS,
  CHAT_MODES,
  CHAT_MODEL_PATTERN,
  CHAT_SAVE_MAX,
  CHAT_TEXT_MAX,
  chatSessionIdSchema,
  type ApprovalDecision,
  type ChatAnswers,
  type ChatMode,
  type ChatEvent,
  type ChatEventMessage,
  type ChatImage,
  type ChatPickResult,
  type RewindPreview,
  type RewindResult
} from './chat'
import { idSchema, sshHostSchema } from './schema'
import { themeFileSchema, type AppTheme, type ThemeFile } from './themes'
import type { PreviewEvent, PreviewRequestFailure } from './preview'
import type { AccountLimits, UsageData } from './usage'
import type { ReleaseNote } from './whats-new'
import {
  MCP_ARGS_MAX,
  MCP_PAIRS_MAX,
  MCP_TRANSPORTS,
  type McpServer,
  type McpServerInput
} from './mcp'
import { SHARED_MODES, type CloseMode, type Config, type SharedMode } from './types'

export { IPC } from './ipc-channels'

const dim = z.number().int().min(1).max(1000)

export const ptyCreateArgs = z.object({
  paneId: idSchema,
  /** The account is resolved in main from its own config copy, never from a renderer path. */
  accountId: idSchema.nullable(),
  cwd: z.string().min(1).max(4096),
  args: z
    .array(
      z
        .string()
        .max(1000)
        .refine((s) => !s.includes('\0'))
    )
    .max(32),
  shell: z.boolean(),
  /** Start the CLI with its "continue the last conversation" args (a restored pane). */
  resume: z.boolean().default(false),
  /** First start after launch: reattach if the background host still runs this pane. */
  attach: z.boolean().default(false),
  cols: dim,
  rows: dim
})
export type PtyCreateArgs = z.infer<typeof ptyCreateArgs>

/** A chat pane's CLI (ADR 0002); the account is resolved in main, as for pty:create. */
export const chatStartArgs = z.object({
  paneId: idSchema,
  accountId: idSchema,
  cwd: z.string().min(1).max(4096),
  args: ptyCreateArgs.shape.args,
  /** The conversation to resume; null starts one (or continues the folder's last). */
  sessionId: chatSessionIdSchema.nullable(),
  continueLast: z.boolean().default(false),
  model: z.string().regex(CHAT_MODEL_PATTERN).nullable().default(null),
  effort: z.enum(CHAT_EFFORTS).nullable().default(null),
  mode: z.enum(CHAT_MODES).nullable().default(null)
})
export type ChatStartArgs = z.infer<typeof chatStartArgs>
/** Copies a chat's conversation into another claude account's dir before it resumes there. */
export const chatMoveAccountArgs = z.object({
  paneId: idSchema,
  toAccountId: idSchema,
  sessionId: chatSessionIdSchema
})
/** The project page's "From claude and codex": main resolves folders and accounts itself. */
export const chatCliSessionsArgs = z.object({ workspaceId: idSchema })
/** One of those sessions, read as entries for the view when it is opened. */
export const chatCliTranscriptArgs = z.object({
  workspaceId: idSchema,
  accountId: idSchema,
  sessionId: chatSessionIdSchema
})
/** A session a CLI keeps on disk for the project that is no chat here yet. */
export const cliSessionSchema = z.object({
  cli: z.enum(['claude', 'codex']),
  accountId: idSchema,
  sessionId: chatSessionIdSchema,
  /** The first message, on one line, at most 80 characters. */
  title: z.string().max(200),
  startedAt: z.number().nullable(),
  modifiedAt: z.number(),
  /** Messages both ways, when the whole file was read. */
  messages: z.number().nullable(),
  /** The project folder it ran in, as the config writes it: the chat opens there. */
  cwd: z.string().min(1).max(4096)
})
export type CliSession = z.infer<typeof cliSessionSchema>
export type CliSessionsResult = { ok: true; sessions: CliSession[] } | { ok: false; error: string }
/** A message the user sent, or an event folded into the view like a live one. */
export type CliTranscriptEntry = { at: number | null } & ({ user: string } | { event: ChatEvent })
export type CliTranscriptResult =
  { ok: true; entries: CliTranscriptEntry[]; cwd: string } | { ok: false; error: string }
export const chatSendArgs = z.object({
  paneId: idSchema,
  text: z.string().max(CHAT_TEXT_MAX),
  images: z
    .array(
      z.object({
        mediaType: z.enum(CHAT_IMAGE_TYPES),
        data: z
          .string()
          .max(CHAT_IMAGE_MAX)
          .regex(/^[A-Za-z0-9+/=]*$/)
      })
    )
    .max(CHAT_IMAGES_MAX),
  /** The message's id: main saves a checkpoint to rewind to before sending it (#170). */
  checkpoint: idSchema.optional()
})
/** Rewind (#170): the pane and the message; main resolves the folder from its config. */
export const chatRewindArgs = z.object({ paneId: idSchema, turnId: idSchema })
export const chatApproveArgs = z.object({
  paneId: idSchema,
  reqId: z.string().min(1).max(200),
  decision: z.enum(['allow', 'always', 'deny']),
  answers: z.record(z.string().max(2000), z.string().max(4000)).optional()
})
export const chatPaneArgs = z.object({ paneId: idSchema })
/** The `@` menu (#159): the pane only, never a path; main resolves its folder. */
export const chatListFilesArgs = z.object({ paneId: idSchema, query: z.string().max(500) })
export const chatSetModelArgs = z.object({
  paneId: idSchema,
  model: z.string().regex(CHAT_MODEL_PATTERN)
})
export const chatSetModeArgs = z.object({ paneId: idSchema, mode: z.enum(CHAT_MODES) })
export const chatStopArgs = z.object({ paneId: idSchema, forget: z.boolean() })
export const chatSaveArgs = z.object({ paneId: idSchema, data: z.string().max(CHAT_SAVE_MAX) })

export const ptyWriteArgs = z.object({ paneId: idSchema, data: z.string().max(1_000_000) })
export const ptyResizeArgs = z.object({ paneId: idSchema, cols: dim, rows: dim })
export const ptyKillArgs = z.object({ paneId: idSchema })
/** The Running page's viewer: a pty's screen as plain text, from the host's own copy. */
export const ptyReadArgs = z.object({ paneId: idSchema })
export type PtyReadResult = { ok: true; text: string } | { ok: false; error: string }
/** The Running page asks with no arguments (`chat:alive`, `pty:list`). */
export const noArgs = z.object({}).optional()
/** A chat CLI process main runs now (`chat:alive`): busy or idle, never just a saved session. */
export const aliveChatSchema = z.object({
  paneId: idSchema,
  pid: z.number().int().nullable(),
  /** Mid-turn or with background work. */
  busy: z.boolean(),
  /** When it started (ms since the epoch). */
  startedAt: z.number()
})
export type AliveChat = z.infer<typeof aliveChatSchema>
/**
 * A pane this computer's background host keeps (`pty:list`), any window's. `foreground`: a job
 * runs in front of its shell (Linux, read from /proc); null where that can't be known.
 */
export const hostPaneSchema = z.object({
  paneId: idSchema,
  pid: z.number().int(),
  state: z.enum(['running', 'idle', 'blocked', 'exited']),
  foreground: z.boolean().nullable()
})
export type HostPane = z.infer<typeof hostPaneSchema>
/** Whatever came back, as valid rows only (an older main may answer something else). */
export function parseRows<T>(schema: z.ZodType<T>, raw: unknown): T[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((r) => {
    const p = schema.safeParse(r)
    return p.success ? [p.data] : []
  })
}
export const pickPathArgs = z.object({ defaultPath: z.string().max(4096).optional() })
export const claudeDetectArgs = z.object({ override: z.string().max(4096).optional() })
export const accountCreateDirArgs = z.object({
  slug: z.string().regex(/^[a-z0-9][a-z0-9_-]{0,47}$/)
})
export const loginAccountArgs = z.object({ accountId: idSchema })
/** The code a sign-in page shows: printable, no spaces or line breaks (it is typed into claude). */
export const loginCodeArgs = z.object({
  accountId: idSchema,
  code: z.string().regex(/^[\x21-\x7e]{1,2048}$/)
})
/** `claude auth login` in a dialog: the sign-in link, then how it ended. */
export type LoginEvent =
  /** `deviceCode`: the one-time code to type on the page (codex device sign-in). */
  | { accountId: string; state: 'url'; url: string; deviceCode?: string }
  | {
      accountId: string
      state: 'done'
      ok: boolean
      email: string | null
      plan: string | null
      error: string | null
    }

export const accountDeleteDirArgs = z.object({
  dir: z.string().min(1).max(4096),
  confirm: z.literal(true)
})
export const openExternalArgs = z.object({ url: z.string().max(8192) })
/** A folder the picker browses or reveals: `~`, absolute, or relative to home; main resolves it. */
export const folderPathArgs = z.object({ path: z.string().max(4096) })
export const sharedApplyArgs = z.object({ mode: z.enum(SHARED_MODES) })
/** `launch` checks are skipped in unpackaged (dev and test) builds; `manual` always runs. */
export const updateCheckArgs = z.object({ reason: z.enum(['launch', 'manual']) })
/** Live checks (src/shared/live-alerts.ts): the renderer started, or the window came to the front. */
export const livePollArgs = z.object({ reason: z.enum(['start', 'focus']) })
export const updateInstallArgs = z.object({})
export const updateNotesArgs = z.object({})
/** git runs in the pane's folder as main has it in its own config, never a renderer path. */
export const shellListArgs = z.object({})
export const clipboardImageArgs = z.object({ paneId: idSchema })
export const gitPaneArgs = z.object({ paneId: idSchema })
export const projectIconArgs = z.object({ wsId: idSchema })
export const gitLogArgs = z.object({ paneId: idSchema, skip: z.number().int().min(0).max(100_000) })
export const gitShowArgs = z.object({ paneId: idSchema, sha: z.string().regex(/^[0-9a-f]{7,40}$/) })
export const gitWorktreeAddArgs = z.object({
  cwd: z.string().min(1).max(4096),
  branch: z.string().min(1).max(100),
  /** A team agent's branch (#79): use its folder or branch again if it is already there. */
  reuse: z.boolean().default(false),
  /** `local`/`remote`: open a branch the repo has instead of creating one (#162). */
  from: z.enum(['new', 'local', 'remote']).default('new'),
  /** A new branch starts at this commit, not at HEAD: every runner of a race (#168). */
  base: z
    .string()
    .regex(/^[0-9a-f]{7,64}$/)
    .nullable()
    .default(null)
})
const commitIdSchema = z.string().regex(/^[0-9a-f]{7,64}$/)
const cwdSchema = z.string().min(1).max(4096)
/** The branch and HEAD commit of a folder: where a race starts from (#168). */
export const gitHeadArgs = z.object({ cwd: cwdSchema })
/**
 * After a worktree is made (#168): main copies the project's files (`.env*`) from the main
 * checkout and runs the project's setup command from its own config, with `port` as PORT.
 */
export const gitWorktreeSetupArgs = z.object({
  wsId: idSchema,
  cwd: cwdSchema,
  port: z.number().int().min(1).max(65535).nullable()
})
/** A runner's worktree against the race's base commit, or against another runner's. */
export const gitRaceCompareArgs = z.object({
  cwd: cwdSchema,
  against: cwdSchema.nullable(),
  base: commitIdSchema,
  patch: z.boolean()
})
/** Keep a runner: its branch merged (or cherry-picked) into `target`, still on `branch`. */
export const gitRaceKeepArgs = z.object({
  cwd: cwdSchema,
  target: cwdSchema,
  branch: z.string().min(1).max(255),
  base: commitIdSchema,
  how: z.enum(['merge', 'cherry-pick']),
  message: z.string().min(1).max(5000)
})
/**
 * New project from a Git repository: cloned into `parent/<repo name>`. Main checks the URL
 * again (remote https/ssh only, see wraithgrid-git's clone.rs); `parent` is the user's pick.
 */
export const gitCloneArgs = z.object({
  url: z.string().min(1).max(2000),
  parent: z.string().min(1).max(4096),
  branch: z.string().min(1).max(100).nullable().default(null)
})
export const appTakeLinkArgs = z.object({})
export const gitCommitArgs = z.object({
  paneId: idSchema,
  message: z.string().min(1).max(5000),
  /** Only these files (as the diff lists them); null commits everything. */
  files: z.array(z.string().min(1).max(4096)).min(1).max(5000).nullable().default(null)
})
/** A pull request made in the app through gh; main checks the base against git's own list. */
export const PR_TITLE_MAX = 256
export const PR_BODY_MAX = 65_536
export const gitCreatePrArgs = z.object({
  paneId: idSchema,
  title: z.string().max(PR_TITLE_MAX),
  body: z.string().max(PR_BODY_MAX),
  base: z.string().min(1).max(255),
  draft: z.boolean()
})
export type GitCreatePrArgs = z.infer<typeof gitCreatePrArgs>
/** The Changes panel's read-only sources: the chat's last turn, or the whole branch. */
export const DIFF_SOURCES = ['turn', 'branch'] as const
export type DiffSourceKind = (typeof DIFF_SOURCES)[number]
export const gitSourceDiffArgs = z.object({ paneId: idSchema, source: z.enum(DIFF_SOURCES) })
/** The repository's issues through gh (Issues tab). */
export const gitIssuesArgs = z.object({ paneId: idSchema, state: z.enum(['open', 'closed']) })
export const gitIssueArgs = z.object({
  paneId: idSchema,
  number: z.number().int().min(1).max(1_000_000_000)
})
export const gitDiscardArgs = z.object({
  paneId: idSchema,
  path: z.string().min(1).max(4096),
  stamp: z.string().min(1).max(100)
})
/** A worktree folder under ~/.wraithgrid/worktrees; main checks that before touching it. */
export const gitWorktreeArgs = z.object({ cwd: z.string().min(1).max(4096) })
export const gitWorktreeRemoveArgs = gitWorktreeArgs.extend({ force: z.boolean() })
/** Idle worktrees to remove (Settings → Git and worktrees); each is checked again in main. */
export const gitWorktreeCleanupArgs = z.object({
  dirs: z.array(z.string().min(1).max(4096)).max(200)
})
/** A race runner's worktree and its `race/…` branch, both gone. */
export const gitRaceDiscardArgs = gitWorktreeRemoveArgs
export const modsListArgs = z.object({})
/** Names one row of the last list; main checks it against its own copy before acting. */
export const modsSetEnabledArgs = z.object({
  accountId: idSchema,
  id: z.string().min(1).max(200),
  scope: z.string().min(1).max(32),
  projectPath: z.string().max(4096).nullable(),
  enabled: z.boolean()
})
export const modsCatalogArgs = z.object({})
/** Names a mod of the last catalog or list; main checks it against its own copy before installing. */
export const modsCommunityArgs = z.object({})
export const modsInstallArgs = z.object({ id: z.string().min(1).max(200) })
export const modsChangeArgs = z.object({
  id: z.string().min(1).max(200),
  change: z.enum(['uninstall', 'update'])
})
/** A downloaded mod's folder name under ~/.wraithgrid/mods; main resolves the folder. */
export const modsPullArgs = z.object({ name: z.string().min(1).max(120) })
export const modsMarketplacesArgs = z.object({})
export const modsMarketplaceAddArgs = z.object({ source: z.string().min(1).max(500) })
export const modsMarketplaceRemoveArgs = z.object({ name: z.string().min(1).max(120) })
/** MCP servers (#172): a server as the Add dialog sends it; main checks it with `checkMcpServer`. */
const mcpPair = z.object({ key: z.string().max(128), value: z.string().max(8192) })
export const mcpServerInput = z.object({
  name: z.string().max(64),
  transport: z.enum(MCP_TRANSPORTS),
  command: z.string().max(1024),
  args: z.array(z.string().max(4096)).max(MCP_ARGS_MAX),
  url: z.string().max(2048),
  env: z.array(mcpPair).max(MCP_PAIRS_MAX),
  headers: z.array(mcpPair).max(MCP_PAIRS_MAX)
})
export const mcpListArgs = z.object({})
export const mcpAddArgs = z.object({
  server: mcpServerInput,
  accountIds: z.array(idSchema).min(1).max(200)
})
/** Names one row of the last list; main checks it against its own copy before acting. */
export const mcpRemoveArgs = z.object({ accountId: idSchema, name: z.string().min(1).max(200) })
export const mcpSetEnabledArgs = mcpRemoveArgs.extend({ enabled: z.boolean() })
/** A project by id: main takes its folder and account from its own config. */
export const mcpProjectArgs = z.object({ workspaceId: idSchema })
export const mcpProjectAddArgs = mcpProjectArgs.extend({ server: mcpServerInput })
export const mcpProjectRemoveArgs = mcpProjectArgs.extend({ name: z.string().min(1).max(200) })
export const themesNoArgs = z.object({})
/** A theme file's id (its name in ~/.wraithgrid/themes); main builds the path. */
export const themesDeleteArgs = z.object({ id: z.string().regex(/^[a-z0-9][a-z0-9-]{0,39}$/) })
export const themesExportArgs = z.object({ theme: themeFileSchema })
export const BACKUP_MAX = 256 * 1024
/** A Markdown file the save dialog suggests (a plan): lowercase slug + `.md`, nothing else. */
export const MARKDOWN_NAME = /^[a-z0-9][a-z0-9-]{0,78}\.md$/
export const backupSaveArgs = z.object({
  text: z.string().max(BACKUP_MAX),
  markdownName: z.string().regex(MARKDOWN_NAME).optional()
})
export const backupOpenArgs = z.object({})
/** A settings file the user picked, as text; the renderer checks what is in it. */
export type BackupOpenResult = { ok: true; text: string } | { ok: false; error: string } | null
/** The editor's theme; main checks it again with parseThemeFile before writing. */
export const themesSaveArgs = z.object({ theme: z.unknown() })
const cliArgs = z
  .array(
    z
      .string()
      .max(1000)
      .refine((s) => !s.includes('\0'))
  )
  .max(32)
const cliPath = z
  .string()
  .min(1)
  .max(4096)
  .refine((s) => !s.includes('\0'))

/** A `wraithgrid new|split` command, relayed by the host to the window (H6). */
export const cliActionSchema = z.discriminatedUnion('kind', [
  z.object({
    kind: z.literal('new'),
    /** Account id or name; default: the focused pane's account, else the first one. */
    account: z.string().max(200).optional(),
    cwd: cliPath.optional(),
    shell: z.boolean().default(false),
    args: cliArgs.default([]),
    /** Workspace id or name; default: the active one. */
    workspace: z.string().max(200).optional()
  }),
  z.object({
    kind: z.literal('split'),
    /** Pane id; the new pane opens beside it with its account and folder unless given. */
    paneId: idSchema,
    account: z.string().max(200).optional(),
    cwd: cliPath.optional(),
    shell: z.boolean().optional(),
    args: cliArgs.optional()
  }),
  /** `wraithgrid send` pressed Enter in this pane: it has a conversation to resume (H6). */
  z.object({ kind: z.literal('sent'), paneId: idSchema })
])
export type CliAction = z.infer<typeof cliActionSchema>
export type CliActionResult = { ok: true; paneId: string } | { ok: false; error: string }
export const cliResultArgs = z.object({
  id: z.number().int().nonnegative(),
  result: z.union([
    z.object({ ok: z.literal(true), paneId: idSchema }),
    z.object({ ok: z.literal(false), error: z.string().max(500) })
  ])
})

export const machineTestArgs = z.object({
  name: z.string().min(1).max(64),
  sshHost: sshHostSchema
})
export type MachineTestResult =
  { ok: true; appVersion: string; live: number } | { ok: false; error: string }

export const previewPaneArgs = z.object({ paneId: idSchema })
export const previewCaptureArgs = z.object({ webContentsId: z.number().int().positive() })
/** Tauri (#171): the preview <iframe>'s box in the window and the window's width, CSS px. */
const regionPx = z.number().finite().min(0).max(20_000)
export const previewCaptureFrameArgs = z.object({
  x: regionPx,
  y: regionPx,
  width: regionPx.min(1),
  height: regionPx.min(1),
  viewportWidth: regionPx.min(1)
})
export type PreviewFrameRegion = z.infer<typeof previewCaptureFrameArgs>

export interface PreviewEventMessage {
  paneId: string
  event: PreviewEvent
}

/** Read aloud's OS speech (`voice:speak`): the text, at most SPEAK_TEXT_MAX chars. */
export const SPEAK_TEXT_MAX = 20_000
export const voiceSpeakArgs = z.object({
  text: z.string().min(1).max(SPEAK_TEXT_MAX)
})
export const voiceStopSpeakingArgs = z.object({})

export const notifyPaneArgs = z.object({
  paneId: idSchema,
  title: z.string().min(1).max(120),
  body: z.string().max(300)
})

/** A newer version or a server note; a click sends `live:reveal` with the kind. */
export const notifyAppArgs = z.object({
  kind: z.enum(['update', 'note']),
  title: z.string().min(1).max(120),
  body: z.string().max(300)
})

export interface SharedReportEntry {
  account: string
  item: string
  outcome: 'linked' | 'already-linked' | 'unlinked' | 'restored' | 'failed'
  /** Where an existing file was moved to (linking) or restored from (unlinking). */
  backup?: string
  error?: string
}
export type SharedApplyResult =
  { ok: true; report: SharedReportEntry[] } | { ok: false; error: string }

export type PtyCreateResult =
  | {
      ok: true
      pid: number
      /** Reattached to a pane the background host kept; set if it ended while detached. */
      exit?: { exitCode: number; signal: number | null } | null
    }
  | { ok: false; error: string }

export interface PtyDataEvent {
  paneId: string
  data: string
  /** A reattached pane's screen: drawn, but not counted as new output. */
  replay?: boolean
}

export interface PtyExitEvent {
  paneId: string
  exitCode: number
  signal: number | null
  /** Set when the process never started (bad path, missing cwd). */
  error?: string
  /** The connection to its machine dropped; the process may still run there (H5). */
  disconnected?: boolean
}

export interface ClaudeDetectResult {
  /** The binary that will be spawned, or null when nothing usable was found. */
  path: string | null
  source: 'override' | 'path' | null
  version: string | null
  ok: boolean
  error?: string
}

export interface AppInfo {
  homeDir: string
  platform: string
  configPath: string
  version: string
  /**
   * custom: our title bar; overlay: Windows caption buttons; tiling: tiling compositor;
   * mac: macOS traffic lights inset at the left.
   */
  chrome: 'custom' | 'overlay' | 'tiling' | 'mac'
  desktop: string | null
}

export interface ReleaseInfo {
  /** Without the leading `v`, e.g. "1.2.0". */
  version: string
  /** The release page on GitHub, built by main from the tag, never taken from the response. */
  url: string
  /** Release notes as plain text (Markdown source), trimmed. */
  notes: string
  publishedAt: string | null
}

export type UpdateCheckResult =
  | {
      status: 'available'
      current: string
      latest: ReleaseInfo
      checkedAt: number
      /** The notes' title or first line, plain text (older mains: absent). */
      headline?: string | null
      /** This copy installs it itself; false: only the release page (absent: unknown). */
      inPlace?: boolean
    }
  | { status: 'current'; current: string; latest: ReleaseInfo; checkedAt: number }
  | { status: 'skipped'; current: string }
  | { status: 'error'; current: string; error: string; checkedAt: number }

/** A live check found a newer release (`update:available`). */
export type UpdateAvailable = Extract<UpdateCheckResult, { status: 'available' }>

/** This version is below the server's `minAppVersion` (`update:unsupported`). */
export interface UnsupportedVersion {
  current: string
  minVersion: string
}

/** One of the server's announcements (`GET /v1/announcements`, read by app-rs cloud notices.rs). */
export interface Announcement {
  id: string
  title: string
  /** Plain text, never rendered as HTML. */
  body: string
  createdAt: string | null
  /** https only; null without one. */
  url: string | null
  level: 'info' | 'update' | 'important'
}

/** `cloud:announcements`: the signed-in user's, newest first. */
export interface AnnouncementsEvent {
  userId: string
  announcements: Announcement[]
}

/** Where an in-app update is; sent from main while it downloads and installs. */
export type UpdateProgress =
  | { phase: 'idle' }
  | { phase: 'checking' }
  /** Bytes are null until the download reports them. */
  | {
      phase: 'downloading'
      version: string
      percent: number
      transferred: number | null
      total: number | null
    }
  /** Downloaded and checked; installs when the user picks Restart now. */
  | { phase: 'ready'; version: string }
  | { phase: 'installing'; version: string }

export type UpdateInstallResult =
  | { ok: true }
  /** `manual`: this build can't update itself (e.g. a tarball); offer the release page. */
  | { ok: false; error: string; manual: boolean }
  /** The user cancelled the download: back to "available", nothing to report. */
  | { ok: false; cancelled: true }

/** About's notes: the installed version's (bundled or saved) and earlier ones, newest first. */
export interface ReleaseNotesView {
  current: string
  /** The version that ran before an update, for one "Updated to …" notice; else null. */
  updatedFrom: string | null
  installed: ReleaseNote | null
  earlier: ReleaseNote[]
}

export interface GitStatus {
  /** False when the folder is not inside a git work tree (or git is missing). */
  repo: boolean
  /** null on a detached HEAD. */
  branch: string | null
  ahead: number
  behind: number
  /** Changed, staged and untracked paths. */
  changed: number
}

/** A changed file, by its path from the repo's top. */
export interface GitChange {
  path: string
  /** Where a renamed file was. */
  from: string | null
  /** git's letter (M, A, D, R, T, U), or `?` for an untracked file. */
  status: string
  /** What the file on disk looked like when listed; `gone` or `dir` when it is not a file. */
  stamp: string
}
export type GitDiffResult =
  | { ok: true; patch: string; truncated: boolean; changes: GitChange[] }
  | { ok: false; error: string }

export type GitWorktreeResult =
  | {
      ok: true
      dir: string
      /** Something went another way: offline (started from HEAD), submodules not checked out. */
      note?: string
    }
  | { ok: false; error: string }
/** What the idle-worktree cleanup did: the folders removed, and why the others stayed. */
export type GitCleanupResult =
  | { ok: true; removed: string[]; kept: { dir: string; why: string }[] }
  | { ok: false; error: string }
export type GitHeadResult =
  { ok: true; branch: string | null; sha: string } | { ok: false; error: string }
/** `error`: the setup command failed (its last lines); the worktree is still usable. */
export type GitWorktreeSetupResult =
  | { ok: true; copied: string[]; command: string; error: string | null }
  | { ok: false; error: string }
/** One file's lines added and removed (-1 both: a binary file). */
export interface DiffStat {
  path: string
  added: number
  removed: number
}
export type GitRaceCompareResult =
  | { ok: true; files: DiffStat[]; patch: string | null; truncated: boolean }
  | { ok: false; error: string }
export interface RaceKeepRequest {
  cwd: string
  target: string
  branch: string
  base: string
  how: 'merge' | 'cherry-pick'
  message: string
}

/** A commit, push or worktree removal; `detail` is a short line for the user. */
/** One folder's subfolders for the New chat picker; paths are shown with `~`. */
export type FolderListResult =
  | {
      ok: true
      path: string
      /** null at the root. */
      parent: string | null
      entries: { name: string; hidden: boolean; git: boolean }[]
      /** More folders than the cap: only the first ones are listed. */
      truncated: boolean
      /** The folder's own git branch, when it is a repository. */
      branch: string | null
    }
  | { ok: false; path: string; parent: string | null; error: string }

/** A changed file for the first screen: path from the pane's folder; -1 lines: binary or new. */
export interface FolderFile {
  path: string
  status: string
  added: number
  removed: number
}
/** A repository directly inside a pane's folder. */
export interface FolderRepo {
  name: string
  branch: string | null
  changed: number
  added: number
  removed: number
  /** Its last commit; '' and 0 when it has none. */
  subject: string
  time: number
}
/**
 * What a new chat's first screen says about its folder (#176), read only. `repo`: the folder is
 * in one; `folder`: it isn't (its `repos` are the ones directly inside); `none`: not readable.
 */
export interface FolderFacts {
  kind: 'repo' | 'folder' | 'empty' | 'none'
  /** The folder that was read: a pane that just moved is read again. */
  path: string
  branch: string | null
  changed: number
  added: number
  removed: number
  files: FolderFile[]
  commits: { sha: string; subject: string; time: number }[]
  repos: FolderRepo[]
}

export type GitActionResult = { ok: true; detail: string } | { ok: false; error: string }
/**
 * Whether `gh` can make the pull request (else the compare page opens, saying why) and the
 * form's starting values: title = last commit subject, body = commit subjects since `base`.
 */
export type GhState = 'ready' | 'missing' | 'signed-out' | 'not-github'
export interface PrDraft {
  gh: GhState
  branch: string
  /** The remote's default branch, one of `bases`. */
  base: string
  bases: string[]
  title: string
  body: string
}
export type GitPrDraftResult = { ok: true; draft: PrDraft } | { ok: false; error: string }
/** `existed`: gh said the branch already had this open pull request. */
export type GitCreatePrResult =
  { ok: true; url: string; existed: boolean } | { ok: false; error: string }
/**
 * A read-only patch for Last turn / Branch: `base` = the turn's id or `origin/main`; `live` =
 * the new side is the work tree now (a running turn); `at` = the turn's checkpoint time (s).
 */
export type GitSourceDiffResult =
  | { ok: true; patch: string; truncated: boolean; base: string; live: boolean; at: number | null }
  | { ok: false; error: string }
export type PrState = 'open' | 'draft' | 'merged' | 'closed'
export type CheckState = 'pass' | 'fail' | 'pending' | 'skipped' | 'neutral'
/** A comment on a pull request or issue; `at` is an ISO time or ''. */
export interface GhComment {
  author: string
  body: string
  at: string
}
/** The branch's pull request as gh reads it (links: https only, the page github.com only). */
export interface PrView {
  number: number
  title: string
  body: string
  state: PrState
  url: string
  head: string
  base: string
  reviewDecision: 'approved' | 'changes-requested' | 'review-required' | null
  mergeable: 'mergeable' | 'conflicting' | null
  checks: { name: string; state: CheckState; url: string | null }[]
  reviews: (GhComment & { state: string })[]
  comments: GhComment[]
}
/** `pr` null: gh found no pull request for the branch, or `gh` says why it can't be asked. */
export type GitPrViewResult =
  { ok: true; gh: GhState; pr: PrView | null } | { ok: false; error: string }
export interface IssueRow {
  number: number
  title: string
  labels: string[]
  author: string
  updatedAt: string
  url: string
}
export type GitIssuesResult =
  { ok: true; gh: GhState; issues: IssueRow[] } | { ok: false; error: string }
export interface IssueView {
  number: number
  title: string
  body: string
  author: string
  labels: string[]
  comments: GhComment[]
  url: string
}
export type GitIssueResult = { ok: true; issue: IssueView } | { ok: false; error: string }
/** `existing`: the folder already held a clone of that repository and is used as it is. */
export type GitCloneResult =
  { ok: true; dir: string; existing: boolean } | { ok: false; error: string }

/** One commit in the history graph; `refs` as git decorates it (`HEAD -> main`, `tag: v1`). */
export interface GitCommit {
  sha: string
  parents: string[]
  author: string
  /** Committer time in ms. */
  time: number
  refs: string[]
  subject: string
}
export type GitLogResult =
  { ok: true; commits: GitCommit[]; more: boolean } | { ok: false; error: string }
export type GitShowResult =
  { ok: true; patch: string; truncated: boolean } | { ok: false; error: string }

/** A folder's branches, newest commit first; `remote` lists only ones not checked out locally. */
export interface GitBranches {
  current: string | null
  local: { name: string; when: string; upstream: string | null }[]
  remote: { name: string; when: string }[]
}
export type GitBranchesResult = ({ ok: true } & GitBranches) | { ok: false; error: string }
export const gitSwitchArgs = z.object({
  paneId: idSchema,
  kind: z.enum(['local', 'remote', 'create']),
  name: z.string().min(1).max(255)
})

export type GitWorktreeCheck =
  | { ok: true; branch: string | null; changed: number; mainRoot: string }
  | { ok: false; error: string }

/** An installed shell offered in Settings; `args` are the ones it needs (Git Bash: login). */
export interface ShellOption {
  name: string
  path: string
  args: string[]
}

/** One installed mod (a claude plugin), as the account's own `claude plugin list` reports it. */
export interface ModInfo {
  /** `name@marketplace`. */
  id: string
  version: string
  /** user, project, local, synced… as claude names it. */
  scope: string
  enabled: boolean
  /** Set for project and local scopes: the project it is installed for. */
  projectPath: string | null
  /** The page of the marketplace it came from, when that has one. */
  url: string | null
  /** claude's own remarks, e.g. that another mod of the same name takes precedence. */
  notes: string[]
}

/** A mod offered by a marketplace, as an account's `claude plugin list --available` reports it. */
export interface CatalogMod {
  /** `name@marketplace`: what `claude plugin install` takes. */
  id: string
  name: string
  description: string
  marketplace: string
  version: string | null
  /** How many installs the marketplace counts, where it says. */
  installs: number | null
  /** Its repository's GitHub stars, for a mod from the community list. */
  stars: number | null
  /** The mod's https source page, when it has one. */
  url: string | null
  /**
   * `owner/repo` of a community mod that is a bare plugin (no marketplace file): it is not
   * installed but downloaded into a mod folder. Null for everything `plugin install` takes.
   */
  clone: string | null
}

/** A marketplace merged over the claude accounts: how many of them have it. */
export interface MarketplaceInfo {
  name: string
  url: string | null
  accounts: number
}

export type MarketplacesResult =
  { ok: true; marketplaces: MarketplaceInfo[]; total: number } | { ok: false; error: string }

export type ModCloneResult = { ok: true; dir: string } | { ok: false; error: string }

/** `changed` is false when the mod was already up to date. */
export type ModPullResult = { ok: true; changed: boolean } | { ok: false; error: string }

export type ModCatalogResult = { ok: true; mods: CatalogMod[] } | { ok: false; error: string }

/** An install covers every claude account; `failed` names the ones claude refused it for. */
export type ModInstallResult =
  { ok: true; failed: { account: string; error: string }[] } | { ok: false; error: string }

export type AccountMods =
  { accountId: string; ok: true; mods: ModInfo[] } | { accountId: string; ok: false; error: string }

export type AccountMcp =
  | { accountId: string; ok: true; servers: McpServer[] }
  | { accountId: string; ok: false; error: string }

/** The servers only a project has, read with `accountId`'s claude. */
export type ProjectMcpResult =
  { ok: true; accountId: string; servers: McpServer[] } | { ok: false; error: string }

export type ChatStartResult =
  { ok: true; pid: number | null; attached: boolean } | { ok: false; error: string }

export type SimpleResult = { ok: true } | { ok: false; error: string }

export interface ThemeListResult {
  themes: AppTheme[]
  /** Files in the themes folder that could not be loaded, and why. */
  problems: { file: string; error: string }[]
}
export type ThemeImportResult = { ok: true; id: string } | { ok: false; error: string }

/** One theme in the community gallery (#24), from its repository's manifest. */
export interface CommunityTheme {
  /** `owner/repo` on GitHub. */
  repo: string
  name: string
  author: string
  version: string
  minAppVersion: string | null
  description: string
  modes: ('dark' | 'light')[]
  /** Installed as this theme id, at this version; null when not installed. */
  installedId: string | null
  installedVersion: string | null
  update: boolean
  /** Needs a newer Wraithgrid than this one. */
  tooNew: boolean
}
export interface CommunityThemeList {
  themes: CommunityTheme[]
}
export type CommunityThemesResult =
  ({ ok: true } & CommunityThemeList) | { ok: false; error: string }
export const communityRepoArgs = z.object({ repo: z.string().min(3).max(300) })
export const communityIdArgs = z.object({ id: z.string().regex(/^[a-z0-9][a-z0-9-]{0,39}$/) })
export type CreateDirResult = { ok: true; dir: string } | { ok: false; error: string }

/** Shape of `window.wraith`, exposed by the preload script. */
export interface WraithApi {
  pty: {
    create(args: PtyCreateArgs): Promise<PtyCreateResult>
    write(paneId: string, data: string): void
    resize(paneId: string, cols: number, rows: number): void
    kill(paneId: string): void
    onData(cb: (e: PtyDataEvent) => void): () => void
    onExit(cb: (e: PtyExitEvent) => void): () => void
    /** Panes this computer's background host keeps, with their state (the Running page). */
    list(): Promise<HostPane[]>
    /**
     * A pane's screen as the host keeps it (plain text, the visible rows), without attaching:
     * a second view of a pty another view owns. Never starts a host.
     */
    read(paneId: string): Promise<PtyReadResult>
  }
  /** Chat panes (ADR 0002): the CLI runs headless and speaks ChatEvents. */
  chat: {
    start(args: ChatStartArgs): Promise<ChatStartResult>
    /** Copies the conversation to another claude account's dir (the chat must be stopped). */
    moveAccount(paneId: string, toAccountId: string, sessionId: string): Promise<SimpleResult>
    /** Sessions the project's claude/codex accounts keep for its folders that are no chat yet. */
    cliSessions(workspaceId: string): Promise<CliSessionsResult>
    /** One of those sessions as entries for the view. */
    cliTranscript(
      workspaceId: string,
      accountId: string,
      sessionId: string
    ): Promise<CliTranscriptResult>
    /** `checkpoint`: the message's id; a checkpoint of the folder is saved before it goes (#170). */
    send(paneId: string, text: string, images: ChatImage[], checkpoint?: string): void
    /** What rewinding the files to before message `turnId` would change (#170). */
    rewindPreview(paneId: string, turnId: string): Promise<RewindPreview>
    /** Puts the files back as they were before message `turnId`; the chat must be idle. */
    rewind(paneId: string, turnId: string): Promise<RewindResult>
    approve(paneId: string, reqId: string, decision: ApprovalDecision, answers?: ChatAnswers): void
    interrupt(paneId: string): void
    /** Switches the running chat's model at once (the next turn uses it). */
    setModel(paneId: string, model: string): void
    /** Switches the running chat's permission mode at once. */
    setMode(paneId: string, mode: ChatMode): void
    /** Stops the process; `forget` also deletes the saved conversation view. */
    stop(paneId: string, forget: boolean): void
    /** The chat CLI processes running now, side chats included (the Running page). */
    alive(): Promise<AliveChat[]>
    onEvent(cb: (m: ChatEventMessage) => void): () => void
    /** The conversation view saved for this pane, as `save` got it. */
    load(paneId: string): Promise<string | null>
    save(paneId: string, data: string): void
    /** Main is quitting: save every view now, then answer with `flushed` (#136). */
    onFlush(cb: () => void): () => void
    flushed(): void
    /** The native file picker in the pane's folder; null when cancelled. */
    pickFiles(paneId: string): Promise<ChatPickResult | null>
    /** Paths under the pane's folder matching `query` for the `@` menu, relative, `/`-separated; folders end with `/`. */
    listFiles(paneId: string, query: string): Promise<string[]>
    /** A dropped file's path on disk ('' when it has none). */
    filePath(file: File): string
  }
  config: {
    get(): Promise<Config>
    set(config: Config): Promise<SimpleResult>
  }
  dialog: {
    pickFolder(defaultPath?: string): Promise<string | null>
    pickFile(defaultPath?: string): Promise<string | null>
  }
  fs: {
    /** A folder's subfolders (names and kind only), resolved and read in main. */
    listFolder(path: string): Promise<FolderListResult>
    /** Opens the folder in the system file manager. */
    reveal(path: string): Promise<SimpleResult>
  }
  window: {
    minimize(): void
    maximize(): void
    close(): void
    /**
     * Quits the app (Ctrl+Q), asking about running agents as the close button does; Tauri
     * only.
     */
    quit?(): void
    /** Chats work, or none does: main holds sleep off when Settings says so (Tauri only). */
    keepAwake?(on: boolean): void
    /** Main saved a "remember my choice" from the close dialog. */
    onCloseMode(cb: (mode: CloseMode) => void): () => void
  }
  claude: {
    detect(override?: string): Promise<ClaudeDetectResult>
  }
  account: {
    createDir(slug: string): Promise<CreateDirResult>
    deleteDir(dir: string): Promise<SimpleResult>
  }
  /** Signs a claude account in from a dialog (`claude auth login` over pipes in main). */
  login: {
    start(accountId: string): Promise<SimpleResult>
    code(accountId: string, code: string): void
    cancel(accountId: string): void
    onEvent(cb: (e: LoginEvent) => void): () => void
  }
  shell: {
    openExternal(url: string): Promise<SimpleResult>
  }
  shared: {
    /** Points every other account at this account's CLAUDE.md and skills (null: stop sharing). */
    apply(mode: SharedMode): Promise<SharedApplyResult>
  }
  app: {
    info(): Promise<AppInfo>
    /** Zooms the whole page (Chromium page zoom, so terminal mouse input stays exact). */
    setZoom(factor: number): void
  }
  update: {
    /** Asks GitHub Releases whether a newer version than this one is published. */
    check(reason: 'launch' | 'manual'): Promise<UpdateCheckResult>
    /** Downloads the newest release and checks it; then it waits for restart(). */
    download(): Promise<UpdateInstallResult>
    /** Installs the downloaded release over this one and restarts the app. */
    restart(): Promise<UpdateInstallResult>
    /** Stops a download in progress. */
    cancel(): Promise<void>
    /** Release notes for About, kept across updates. */
    notes(): Promise<ReleaseNotesView>
    onProgress(cb: (p: UpdateProgress) => void): () => void
    /** The user clicked the new-release notification: show the updates section. */
    onShow(cb: () => void): () => void
  }
  /**
   * Checks while the app runs (every 30 minutes, and when the window comes back after 10):
   * main runs them and sends what they found; the renderer decides what to show.
   */
  live: {
    /** The renderer is listening (`start`) or the window came to the front (`focus`). */
    poll(reason: 'start' | 'focus'): void
    onUpdate(cb: (u: UpdateAvailable) => void): () => void
    onUnsupported(cb: (u: UnsupportedVersion) => void): () => void
    /** Tauri only (signed in); the Electron build never sends them. */
    onAnnouncements(cb: (e: AnnouncementsEvent) => void): () => void
    /** The user clicked an update or note notification. */
    onReveal(cb: (kind: 'update' | 'note') => void): () => void
  }
  project: {
    /**
     * Icons that fit a project, read from its folder's marker files (#80); [] when remote,
     * null while main doesn't know the project yet (just created, config not saved).
     */
    suggestIcons(wsId: string): Promise<string[] | null>
  }
  git: {
    status(paneId: string): Promise<GitStatus>
    diff(paneId: string): Promise<GitDiffResult>
    /** The pane's folder for a new chat's first screen (#176): never a path from the renderer. */
    folder(paneId: string): Promise<FolderFacts>
    /**
     * Creates a worktree for `cwd`'s repo on a new branch, or on one it has (`from`, #162);
     * returns its folder.
     */
    addWorktree(
      cwd: string,
      branch: string,
      reuse?: boolean,
      from?: 'new' | 'local' | 'remote',
      base?: string | null
    ): Promise<GitWorktreeResult>
    /** The folder's branch and HEAD commit (#168). */
    head(cwd: string): Promise<GitHeadResult>
    /** The install command the folder's lockfile suggests, or null. */
    setupSuggest(cwd: string): Promise<string | null>
    /** Copies the project's files into a new worktree and runs its setup command (#168). */
    setupWorktree(wsId: string, cwd: string, port: number | null): Promise<GitWorktreeSetupResult>
    /** A race runner against the base commit (`against` null) or another runner. */
    raceCompare(
      cwd: string,
      against: string | null,
      base: string,
      patch: boolean
    ): Promise<GitRaceCompareResult>
    /** Merges or cherry-picks a race runner into the folder the race started from. */
    raceKeep(req: RaceKeepRequest): Promise<GitActionResult>
    /** Removes a race runner's worktree and deletes its branch. */
    raceDiscard(cwd: string, force: boolean): Promise<GitActionResult>
    /** Local and remote branches of the pane's folder. */
    branches(paneId: string): Promise<GitBranchesResult>
    /** Checks out a branch in the pane's folder (every pane on that folder sees it). */
    switchBranch(
      paneId: string,
      kind: 'local' | 'remote' | 'create',
      name: string
    ): Promise<GitActionResult>
    /** Commits the chosen files (paths of the diff's list), or everything (`files` null). */
    commit(paneId: string, message: string, files?: string[] | null): Promise<GitActionResult>
    /** Throws one listed file's changes away, if it is still as listed (`stamp`). */
    discard(paneId: string, path: string, stamp: string): Promise<GitActionResult>
    /** Pushes the pane's branch (sets the upstream on the first push). */
    push(paneId: string): Promise<GitActionResult>
    /** Fetches and pulls the pane's branch from its upstream (git's own merge/rebase setting). */
    pull(paneId: string): Promise<GitActionResult>
    /** A page of the history (all branches and tags), newest first. */
    log(paneId: string, skip: number): Promise<GitLogResult>
    /** One commit's patch. */
    show(paneId: string, sha: string): Promise<GitShowResult>
    /** Opens the pull-request page for the pane's branch in the browser. */
    openPullRequest(paneId: string): Promise<GitActionResult>
    /** Whether gh can make a pull request here, and the form's starting values. */
    prDraft(paneId: string): Promise<GitPrDraftResult>
    /** Pushes the branch if needed, then `gh pr create` in the pane's folder. */
    createPullRequest(req: GitCreatePrArgs): Promise<GitCreatePrResult>
    /** The chat's last turn (its checkpoint against its end or now), or the whole branch. */
    sourceDiff(paneId: string, source: DiffSourceKind): Promise<GitSourceDiffResult>
    /** The branch's pull request through gh, with checks, reviews and comments. */
    prView(paneId: string): Promise<GitPrViewResult>
    /** The repository's open or closed issues through gh (50 at most). */
    issues(paneId: string, state: 'open' | 'closed'): Promise<GitIssuesResult>
    /** One issue with its comments. */
    issue(paneId: string, number: number): Promise<GitIssueResult>
    /** Branch and uncommitted count of a Wraithgrid worktree, before removing it. */
    checkWorktree(
      cwd: string
    ): Promise<{ ok: true; branch: string | null; changed: number } | { ok: false; error: string }>
    removeWorktree(cwd: string, force: boolean): Promise<GitActionResult>
    /** Removes idle Wraithgrid worktrees that have nothing to lose (Tauri app only). */
    cleanupWorktrees?(dirs: string[]): Promise<GitCleanupResult>
    /** Clones a repository for a new project (Tauri app only); returns its folder. */
    clone?(url: string, parent: string, branch: string | null): Promise<GitCloneResult>
  }
  shells: {
    /** Shells installed on this machine, for the Settings picker. */
    list(): Promise<ShellOption[]>
  }
  clipboard: {
    /**
     * Saves the clipboard's image to a temp file and returns the text to paste for it into
     * this agent pane (its path, or `@path` for gemini/agy); null when there is no image.
     */
    image(paneId: string): Promise<string | null>
  }
  /** Chat-turn cost and tokens (90 days) and plan limits, recorded in main. */
  usage: {
    get(): Promise<UsageData>
    /** An account's limits as main polls them (#live usage): no chat turn needed. */
    onLimits(cb: (e: UsageLimitsEvent) => void): () => void
    /**
     * Counts one usage-statistics event (`cli.claude`, `feature.chat.send`, …) for the
     * Wraithgrid server; dropped when signed out or Settings → Share usage statistics is off.
     * Never pass user content in the name.
     */
    track(name: string): void
  }
  /** Theme files in ~/.wraithgrid/themes. Import and export ask for a file; null = canceled. */
  /** A copy of the settings as a file the user picks (#174). null: cancelled. */
  backup: {
    /** With `markdownName`: a Markdown file (a plan) instead of the settings. */
    save(text: string, markdownName?: string): Promise<SimpleResult | null>
    open(): Promise<BackupOpenResult>
  }
  themes: {
    list(): Promise<ThemeListResult>
    import(): Promise<ThemeImportResult | null>
    delete(id: string): Promise<SimpleResult>
    export(theme: ThemeFile): Promise<SimpleResult | null>
    /** The community gallery; its screenshots one at a time (data URLs). */
    community(): Promise<CommunityThemesResult>
    communityShot(repo: string): Promise<string | null>
    /** Installs or updates a theme from `owner/repo` or a github.com URL. */
    communityInstall(repo: string): Promise<ThemeImportResult>
    communityRemove(id: string): Promise<SimpleResult>
    /** Saves the editor's theme as a new file in the themes folder. */
    save(theme: ThemeFile): Promise<ThemeImportResult>
    openFolder(): Promise<SimpleResult>
  }
  mods: {
    /** Asks each claude account's CLI for its installed mods. */
    list(): Promise<AccountMods[]>
    /** Enables or disables one listed mod through the account's CLI. */
    setEnabled(
      accountId: string,
      mod: Pick<ModInfo, 'id' | 'scope' | 'projectPath'>,
      enabled: boolean
    ): Promise<SimpleResult>
    /** Every mod the marketplaces of all claude accounts offer, merged by id. */
    catalog(): Promise<ModCatalogResult>
    /** The mods claudemod.com lists that can be installed; contacts that site and GitHub. */
    community(): Promise<ModCatalogResult>
    /** Installs a mod for every claude account that lacks it (user scope), each through its CLI. */
    install(id: string): Promise<ModInstallResult>
    /** Uninstalls or updates a listed mod in every claude account that has it. */
    change(id: string, change: 'uninstall' | 'update'): Promise<ModInstallResult>
    /** Downloads a community bare-plugin mod into ~/.wraithgrid/mods; returns its folder. */
    clone(id: string): Promise<ModCloneResult>
    /** Pulls the newest commit of a downloaded mod (`~/.wraithgrid/mods/<name>`). */
    pull(name: string): Promise<ModPullResult>
    /** The marketplaces of all claude accounts, merged by name. */
    marketplaces(): Promise<MarketplacesResult>
    /** Adds a marketplace (`owner/repo` or an https address) to every account that lacks it. */
    addMarketplace(source: string): Promise<ModInstallResult>
    /** Removes a marketplace from every account that has it. */
    removeMarketplace(name: string): Promise<ModInstallResult>
  }
  /** MCP servers (#172), through each account's own claude/codex/agy `mcp` command. */
  mcp: {
    /** Each claude, codex and agy account's servers (user level), without secrets. */
    list(): Promise<AccountMcp[]>
    /** Adds a server for each account (user scope); `failed` names the CLIs that refused it. */
    add(server: McpServerInput, accountIds: string[]): Promise<ModInstallResult>
    /** Removes one listed server from one account. */
    remove(accountId: string, name: string): Promise<SimpleResult>
    /** Switches one listed server on or off, where its CLI has a command for it (agy). */
    setEnabled(accountId: string, name: string, enabled: boolean): Promise<SimpleResult>
    /** The servers only the project's folder has (`.mcp.json`, claude's local scope). */
    project(workspaceId: string): Promise<ProjectMcpResult>
    addProject(workspaceId: string, server: McpServerInput): Promise<SimpleResult>
    removeProject(workspaceId: string, name: string): Promise<SimpleResult>
  }
  /** Web preview (#74): the dev server of a preview pane, in its project's folder. */
  preview: {
    /** The command found in the pane's folder (package.json, lockfile, artisan), or null. */
    detect(paneId: string): Promise<{ command: string; source: string } | null>
    /** Runs the project's saved command; output and exit arrive as events. */
    start(paneId: string): Promise<SimpleResult>
    stop(paneId: string): void
    onEvent(cb: (m: PreviewEventMessage) => void): () => void
    /** A screenshot of a preview's page (by its webview's web contents id). */
    capture(
      webContentsId: number
    ): Promise<
      { ok: true; image: ChatImage; width: number; height: number } | { ok: false; error: string }
    >
    /** Tauri (#171): a screenshot of the window's part showing the preview's <iframe>. */
    captureFrame(
      region: PreviewFrameRegion
    ): Promise<
      { ok: true; image: ChatImage; width: number; height: number } | { ok: false; error: string }
    >
    /** Requests from any preview page that failed; each view keeps its own by id. */
    onRequestFailed(cb: (f: PreviewRequestFailure) => void): () => void
  }
  notify: {
    /** An OS notification about a pane; clicking it brings the window back to that pane. */
    pane(paneId: string, title: string, body: string): void
    onReveal(cb: (paneId: string) => void): () => void
    /** A newer version or a server note; a click comes back as `live.onReveal(kind)`. */
    app(kind: 'update' | 'note', title: string, body: string): void
  }
  machines: {
    /** Host names from ~/.ssh/config, for the Add machine field. */
    sshHosts(): Promise<string[]>
    /** Connects over ssh once and says which Wraithgrid answered. */
    test(name: string, sshHost: string): Promise<MachineTestResult>
  }
  cli: {
    /** A `wraithgrid new|split` command to carry out; answer it with `reply`. */
    onAction(cb: (id: number, action: CliAction) => void): () => void
    reply(id: number, result: CliActionResult): void
  }
  /**
   * `wraithgrid://` links (the website's "Open in Wraithgrid"; Tauri app only). Main keeps the
   * latest until it is taken; `onLink` says one arrived while running.
   */
  links?: {
    take(): Promise<string | null>
    onLink(cb: () => void): () => void
  }
  /** Read aloud's fallback when the window has no voice of its own: the OS speech command. */
  speech: SpeechApi
  /**
   * Voice typing in the chat box (Tauri app only): the microphone, turned into text by a local
   * Whisper model that is downloaded once (`download`). Nothing leaves the computer.
   */
  voice?: VoiceApi
  /**
   * The Wraithgrid account on wraithgrid-server (Tauri app only; absent in the Electron build).
   * Not the agent CLIs' accounts.
   */
  cloud?: {
    status(): Promise<CloudStatus>
    /** The server's public config; null when it can't be reached. */
    config(): Promise<CloudConfig | null>
    /** Google/GitHub: opens the browser and waits (up to 10 minutes) until sign-in finishes. */
    signIn(provider: 'google' | 'github'): Promise<CloudSignInResult>
    /**
     * Email + password typed in the app (no browser). `code` `email_not_verified` = the server
     * just emailed a 6-digit code: confirm with `emailVerify`.
     */
    emailSignIn(email: string, password: string): Promise<CloudSignInResult>
    /** Creates an account; the server emails a 6-digit code for `emailVerify`. */
    emailSignUp(name: string, email: string, password: string): Promise<CloudResult>
    /** The emailed code confirms the address and signs this computer in. */
    emailVerify(email: string, otp: string): Promise<CloudSignInResult>
    /** A new confirmation code (same answer whether or not the account exists). */
    emailResend(email: string): Promise<CloudResult>
    /** Emails a 6-digit code to set a new password (same answer for unknown emails). */
    emailReset(email: string): Promise<CloudResult>
    /** Is this reset code right? Doesn't use it up, so the new password can be asked next. */
    emailResetCheck(email: string, otp: string): Promise<CloudResult>
    /** Code + new password: signs every other computer out and this one in. */
    emailResetConfirm(email: string, otp: string, password: string): Promise<CloudSignInResult>
    updateName(name: string): Promise<CloudSignInResult>
    /** Needs the current password; other computers are signed out. */
    changePassword(current: string, next: string): Promise<CloudResult>
    cancel(): Promise<SimpleResult>
    /** Signs this computer out here and on the server. */
    signOut(): Promise<SimpleResult>
    /** Reloads the profile and plan from the server. */
    refresh(): Promise<CloudStatus>
    onChanged(cb: (s: CloudStatus) => void): () => void
    /** The profile picture as a data URL; null without one, or when it can't be loaded. */
    photo(): Promise<string | null>
    /** A cropped image, base64 (PNG, JPEG or WebP, at most 1 MB). */
    photoSet(data: string): Promise<CloudSignInResult>
    photoRemove(): Promise<CloudSignInResult>
    feedback(form: FeedbackForm, files: FeedbackUpload[]): Promise<CloudResult>
    /** The computers signed in to this account, last seen first. */
    devices(): Promise<{ ok: true; devices: CloudDevice[] } | { ok: false; error: string }>
    /** Signs another computer out on the server (this one: `signOut`). */
    signOutDevice(id: string): Promise<SimpleResult>
    /**
     * The relay to a paired web app (src/renderer/lib/relay/host.ts): a pending pairing
     * with its one-time code (plus the server and the web app's URL for the pairing link).
     */
    relayPair(): Promise<
      | {
          ok: true
          pairing: { id: string; deviceName: string; expiresAt: string }
          code: string
          server: string
          appUrl: string
        }
      | { ok: false; error: string; code?: string }
    >
    relayPairings(): Promise<
      | {
          ok: true
          pairings: {
            id: string
            status: string
            phoneName: string | null
            phoneKey: string | null
          }[]
        }
      | { ok: false; error: string }
    >
    relayUnpair(id: string): Promise<SimpleResult>
    /**
     * Opens the relay WebSocket in main (with a fresh ticket); `gen` names this connection in
     * its `relay:event`s (open, frame, closed). Frames are text, sealed by the renderer.
     */
    relayConnect(gen: number): Promise<SimpleResult>
    relaySend(gen: number, text: string): Promise<SimpleResult>
    relayClose(gen: number): Promise<SimpleResult>
    onRelay(cb: (e: RelayEvent) => void): () => void
    /** relay.json (keys and pairings), owner-only in the user-data dir; null when none. */
    relayLoad(): Promise<unknown>
    relaySave(data: unknown): Promise<SimpleResult>
    /** One-click pairing: this desktop's public key for a browser's request. */
    relayRequestKey(id: string, desktopKey: string): Promise<SimpleResult>
    /** One-click pairing: Allow (true) or Deny on this desktop. */
    relayRequestAnswer(id: string, allow: boolean): Promise<SimpleResult>
  }
}

/** A computer signed in to the Wraithgrid account. */
export interface CloudDevice {
  id: string
  name: string
  platform: 'linux' | 'macos' | 'windows'
  appVersion: string
  /** ISO time. */
  lastSeenAt: string
}

/** `code` is the server's error code (`invalid_code`, `code_expired`, `email_not_verified`…). */
export type CloudResult = { ok: true } | { ok: false; error: string; code?: string }
export type CloudSignInResult =
  { ok: true; status: CloudStatus } | { ok: false; error: string; code?: string }

/** wraithgrid-protocol `PublicConfig`, the parts the app reads. */
export interface CloudConfig {
  /** Browser sign-ins the server has set up (missing on older servers = none). */
  providers?: ('google' | 'github')[]
  /** What this server can store (missing on older servers = nothing). */
  uploads?: { photos: boolean; feedbackFiles: boolean }
}

/** wraithgrid-protocol `FeedbackCreate`, as the desktop sends it. */
export interface FeedbackForm {
  source: 'desktop'
  type: 'bug' | 'ui' | 'idea' | 'other'
  title: string
  details: string
  rating?: number
  version?: string
  os?: string
}

/** A file sent with it, base64. */
export interface FeedbackUpload {
  name: string
  type: string
  data: string
}

/** Ways to sign in to a Wraithgrid account (wraithgrid-protocol `Provider`). */
export type CloudProvider = 'google' | 'github' | 'email'

/** The signed-in Wraithgrid user (wraithgrid-protocol `User`). */
export interface CloudUser {
  id: string
  name: string
  email: string
  image: string | null
  providers: CloudProvider[]
  plan: 'free' | 'pro' | 'team'
  status: 'active' | 'past_due' | 'suspended'
  createdAt: string
}

export interface VoiceStatus {
  ok: true
  /** The speech model is on disk. */
  ready: boolean
  /** Its download size. */
  bytes: number
  downloading: boolean
  /** A recording stops by itself after this long (`onEnded`). */
  maxSeconds: number
}

export interface VoiceApi {
  status(): Promise<VoiceStatus>
  /** Downloads the speech model (resolves when done); `onProgress` while it runs. */
  download(): Promise<SimpleResult>
  cancelDownload(): Promise<SimpleResult>
  onProgress(cb: (p: { done: number; total: number }) => void): () => void
  /** Starts the microphone; `code: 'no_model'` until the model is downloaded. */
  start(): Promise<{ ok: true } | { ok: false; error: string; code?: string }>
  /** Stops the microphone and gives what was said ('' for silence). */
  stop(): Promise<{ ok: true; text: string } | { ok: false; error: string }>
  /** Stops the microphone and throws the recording away. */
  cancel(): Promise<SimpleResult>
  /** How loud the microphone is (0–1), about ten times a second while recording. */
  onLevel(cb: (level: number) => void): () => void
  /** The recording hit its time limit and stopped itself: call `stop` for the text. */
  onEnded(cb: () => void): () => void
  /** Everything heard so far while recording, re-read every moment (`stop` gives the final text). */
  onPartial(cb: (text: string) => void): () => void
}

/**
 * Speaks with the computer's own speech command (Linux spd-say, then espeak-ng; macOS say;
 * Windows System.Speech). `stopped`: ended by `stop` or by a newer `speak`.
 */
export type SpeakResult =
  { ok: true; stopped: boolean } | { ok: false; error: string; code?: 'unavailable' }

export interface SpeechApi {
  /** Resolves once it has been said, stopped, or could not start. One at a time. */
  speak(text: string): Promise<SpeakResult>
  stop(): Promise<SimpleResult>
}

/** The relay socket in main (`relay:event`). */
export type RelayEvent =
  | { gen: number; kind: 'open' }
  | { gen: number; kind: 'frame'; text: string }
  | { gen: number; kind: 'closed'; error?: string }

export interface CloudStatus {
  /** The server this app signs in to. */
  server: string
  signedIn: boolean
  user: CloudUser | null
  deviceId: string | null
  /** A sign-in is open in the browser. */
  pending: boolean
}

/** Main polled an account's plan limits from its provider (claude: every 2 minutes). */
export interface UsageLimitsEvent {
  accountId: string
  limits: AccountLimits
}
