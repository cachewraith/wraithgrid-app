import { copyFile, readFile, stat, mkdir, realpath, rm } from 'node:fs/promises'
import os from 'node:os'
import { writeFileAtomic } from './config-store'
import path from 'node:path'
import {
  app,
  clipboard,
  dialog,
  ipcMain,
  session,
  shell,
  webContents,
  type BrowserWindow,
  type IpcMainEvent,
  type IpcMainInvokeEvent
} from 'electron'
import type { z } from 'zod'
import { ARGS_CLIS, CLI_ARGS_PREF, extraArgs, type ArgsCli } from '@shared/cli-args'
import type { Prefs } from '@shared/prefs'
import { marketplaceOf } from '@shared/mods'
import { contractHome } from '@shared/paths'
import { PROJECT_MARKER_FILES, suggestProjectIcons, type MarkerFile } from '@shared/project-icons'
import {
  IPC,
  chatApproveArgs,
  chatPaneArgs,
  chatListFilesArgs,
  chatSaveArgs,
  chatSendArgs,
  chatSetModelArgs,
  chatSetModeArgs,
  chatStartArgs,
  chatMoveAccountArgs,
  chatCliSessionsArgs,
  chatCliTranscriptArgs,
  type CliSessionsResult,
  type CliTranscriptResult,
  chatStopArgs,
  noArgs,
  type AliveChat,
  type HostPane,
  chatRewindArgs,
  voiceSpeakArgs,
  voiceStopSpeakingArgs,
  type ChatStartResult,
  type SpeakResult,
  accountCreateDirArgs,
  accountDeleteDirArgs,
  loginAccountArgs,
  loginCodeArgs,
  claudeDetectArgs,
  openExternalArgs,
  sharedApplyArgs,
  updateCheckArgs,
  updateInstallArgs,
  updateNotesArgs,
  gitPaneArgs,
  gitCreatePrArgs,
  gitSourceDiffArgs,
  gitIssuesArgs,
  gitIssueArgs,
  type GitSourceDiffResult,
  type GitPrViewResult,
  type GitIssuesResult,
  type GitIssueResult,
  projectIconArgs,
  gitWorktreeAddArgs,
  gitCloneArgs,
  gitWorktreeArgs,
  gitWorktreeRemoveArgs,
  gitHeadArgs,
  gitWorktreeSetupArgs,
  gitRaceCompareArgs,
  gitRaceKeepArgs,
  gitRaceDiscardArgs,
  gitCommitArgs,
  gitDiscardArgs,
  gitLogArgs,
  gitShowArgs,
  gitSwitchArgs,
  type GitBranchesResult,
  modsCatalogArgs,
  modsCommunityArgs,
  modsInstallArgs,
  modsChangeArgs,
  modsMarketplacesArgs,
  modsPullArgs,
  modsMarketplaceAddArgs,
  modsMarketplaceRemoveArgs,
  modsListArgs,
  modsSetEnabledArgs,
  mcpListArgs,
  mcpAddArgs,
  mcpRemoveArgs,
  mcpSetEnabledArgs,
  mcpProjectArgs,
  mcpProjectAddArgs,
  mcpProjectRemoveArgs,
  type ProjectMcpResult,
  themesDeleteArgs,
  themesExportArgs,
  BACKUP_MAX,
  backupOpenArgs,
  backupSaveArgs,
  type BackupOpenResult,
  themesSaveArgs,
  communityRepoArgs,
  communityIdArgs,
  type CommunityThemesResult,
  themesNoArgs,
  type ThemeImportResult,
  type ThemeListResult,
  notifyPaneArgs,
  notifyAppArgs,
  livePollArgs,
  previewCaptureArgs,
  previewCaptureFrameArgs,
  previewPaneArgs,
  pickPathArgs,
  folderPathArgs,
  shellListArgs,
  clipboardImageArgs,
  cliActionSchema,
  cliResultArgs,
  machineTestArgs,
  type CliActionResult,
  ptyCreateArgs,
  ptyKillArgs,
  ptyReadArgs,
  ptyResizeArgs,
  ptyWriteArgs,
  type AccountMods,
  type AppInfo,
  type CreateDirResult,
  type FolderFacts,
  type GitDiffResult,
  type GitStatus,
  type GitWorktreeResult,
  type GitCloneResult,
  type GitActionResult,
  type GitCreatePrResult,
  type GitPrDraftResult,
  type GitRaceCompareResult,
  type GitWorktreeSetupResult,
  type ModCatalogResult,
  type ModCloneResult,
  type ModPullResult,
  type MarketplaceInfo,
  type MarketplacesResult,
  type CatalogMod,
  type ModInstallResult,
  type ModInfo,
  type PtyCreateResult,
  type PtyReadResult,
  type SharedApplyResult,
  type SharedReportEntry,
  type ShellOption,
  type FolderListResult,
  type SimpleResult,
  type GitLogResult,
  type GitShowResult,
  type ReleaseNotesView,
  type UpdateCheckResult,
  type UpdateInstallResult
} from '@shared/ipc-contract'
import { access } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import {
  imagePasteText,
  pickImageMime,
  readClipboardImage,
  saveClipboardImage
} from './clipboard-image'
import { detectClaude, findOnPath, resolveClaudePath } from './claude-detect'
import { AGENT_CLI_BIN, CONTINUE_AS_CLIS, type AgentCli } from '@shared/agent-clis'
import { ownerPaneId, type Account, type Config } from '@shared/types'
import type { ConfigStore } from './config-store'
import {
  GITHUB_REPO,
  INSTALL_TIMEOUT_MS,
  MARKETPLACE_NAME,
  claudeRunner,
  lastLine,
  listMarketplaces,
  listModCatalog,
  listMods,
  marketplaceAddArgs,
  marketplaceRemoveArgs,
  mergeCatalogs,
  modChangeArgs,
  modInstallArgs,
  modToggleArgs,
  withModLinks,
  type Marketplace
} from './mods'
import type { CommunityCatalog, CommunityMods } from './mod-community'
import { createMcp, projectAccount, type McpRunner } from './mcp'
import { checkMcpServer } from '@shared/mcp'
import { buildPaneEnv } from './pane-env'
import { copySetupFiles, runSetupCommand, topLevelNames } from './worktree-setup'
import {
  SETUP_TIMEOUT_MS,
  setupCommand,
  suggestSetupCommand,
  worktreePortOf
} from '@shared/worktree-setup'
import {
  addWorktree,
  checkWorktree,
  compareTrees,
  discardRunner,
  headCommit,
  keepRunner,
  snapshotTree,
  cloneRepo,
  commitAll,
  commitFiles,
  discardFile,
  gitDiff,
  isOwnWorktree,
  gitStatus,
  listBranches,
  pullRequestLink,
  prDraft,
  createPullRequest,
  pullBranch,
  pushBranch,
  gitLog,
  gitShow,
  removeWorktree,
  switchBranch,
  type GitRunner
} from './git'
import { folderFacts, NO_FOLDER } from './git-folder'
import { branchDiff, issueList, issueView, prView } from './git-review'
import {
  accountsRoot,
  isStrictlyInside,
  newWorktreesRoot,
  resolveUserPath,
  themesRoot,
  worktreesRoot
} from './paths'
import { deleteTheme, importTheme, listThemes, saveTheme } from './themes'
import { CommunityThemes, repoFromUrl } from './community-themes'
import type { Fetch } from './update-check'
import type { UsageStore } from './usage-store'
import { EMPTY_USAGE, type UsageData } from '@shared/usage'
import { THEMES_FILE_MAX, themeSlug } from '@shared/themes'
import { listShells, type DesktopInfo } from './platform'
import {
  SHARE_SPECS,
  legacySourceDir,
  linkShared,
  prepareShared,
  sharedDir,
  unlinkShared,
  type ItemResult
} from './shared-config'
import type { PaneRouter } from './pane-router'
import { sshConfigHosts } from './ssh'
import type { SpawnSpec } from './spawn-resolve'
import { resolveSpawn } from './spawn-resolve'
import { chatAdapterFor } from './chat/adapter'
import { readPicked } from './chat/attach'
import { makeFileLister, rankPaths } from './chat/files'
import { listFolder } from './folders'
import { copyCodexRollout, copyTranscript } from './chat/transcript'
import {
  mergeSessions,
  readTranscript,
  scanAccount,
  type CliAccount,
  type ProjectFolder
} from './chat/cli-sessions'
import { LOGIN_FLOWS, type Logins } from './login'
import { detectDevCommand, PREVIEW_PARTITION, shellLaunch } from '@shared/preview'
import { readProjectFiles, type DevServers } from './preview'
import {
  CHAT_IMAGE_MAX,
  type ChatImage,
  type ChatPickResult,
  type RewindPreview,
  type RewindResult
} from '@shared/chat'
import type { ChatChild, ChatLaunch, ChatSessions } from './chat/sessions'
import { NOT_GIT, type Checkpoints } from './chat/checkpoints'
import type { UpdateChecker } from './update-check'
import type { UpdateInstaller } from './update-install'
import { noteHeadline } from '@shared/whats-new'

/**
 * A newer release with its notes' headline and whether it installs here: electron-updater
 * does on Windows and Linux; macOS builds offer the release page (createInstaller in app.ts).
 */
export function withHeadline(r: UpdateCheckResult): UpdateCheckResult {
  if (r.status !== 'available') return r
  return { ...r, headline: noteHeadline(r.latest.notes), inPlace: process.platform !== 'darwin' }
}

/** A chat CLI's extra arguments from Settings, flags Wraithgrid sets left out. */
function chatExtraArgs(cli: string, prefs: Prefs): string[] {
  if (!(ARGS_CLIS as readonly string[]).includes(cli)) return []
  const c = cli as ArgsCli
  const line = prefs[CLI_ARGS_PREF[c]]
  return typeof line === 'string' ? extraArgs(c, line, process.platform === 'win32').args : []
}

export interface IpcDeps {
  getWindow: () => BrowserWindow | null
  /** The `wraithgrid://` link waiting for the renderer, once (links.ts). */
  takeLink?: () => string | null
  store: ConfigStore
  ptys: Pick<
    PaneRouter,
    'create' | 'spawnOn' | 'attach' | 'write' | 'resize' | 'kill' | 'probe' | 'list' | 'read'
  >
  homeDir: string
  desktop: DesktopInfo
  /** Resolves once PATH from the login shell is merged in (launcher-started sessions). */
  envReady: Promise<void>
  updates: UpdateChecker
  /** The claudemod.com mod list; read only when the user opens it. */
  community: CommunityCatalog
  /** The community theme gallery (#24); fetch injected. */
  themeFetch?: Fetch
  appVersion?: string
  installer: UpdateInstaller
  /** Keeps the found release's notes (every check that reached GitHub). */
  onUpdateCheck?: (r: UpdateCheckResult) => void
  /** About's release notes, kept across updates. */
  releaseNotes: () => Promise<ReleaseNotesView>
  /** Launch-time update checks only run in packaged builds. */
  isPackaged: boolean
  /** Sees every launch-time check result (e.g. to raise an OS notification). */
  onLaunchUpdateCheck?: (result: UpdateCheckResult) => void
  /** Called after a valid config replaced the old one. */
  onConfigChanged?: (prev: Config, next: Config) => void
  git: GitRunner
  /** GitHub's `gh` for pull requests made in the app; none: gh counts as not installed. */
  gh?: GitRunner
  /** Shows an OS notification about a pane; a click should bring that pane forward. */
  notifyPane: (paneId: string, title: string, body: string) => void
  /** A newer version or a server note; a click should send `live:reveal` with the kind. */
  notifyApp?: (kind: 'update' | 'note', title: string, body: string) => void
  /** Live checks (src/shared/live-alerts.ts): the renderer started or the window came back. */
  livePoll?: (reason: 'start' | 'focus') => void
  /** Chat panes' headless CLI processes (ADR 0002). */
  chats: ChatSessions
  /** Where each chat pane's conversation view is saved (`<paneId>.json`). */
  chatDir: string
  /** Chat-turn usage and plan limits (userData/usage.json). */
  usage?: Pick<UsageStore, 'get'>
  /** Sign-in dialogs' `claude auth login` runs. */
  logins?: Logins
  /** Preview panes' dev servers (#74). */
  devServers?: DevServers
  /** Git checkpoints to rewind chat turns (#170). */
  checkpoints?: Checkpoints
  /** Starts a worktree's setup command (#168); none: setup only copies files. */
  spawnSetup?: (launch: ChatLaunch) => ChatChild
}

/** The PORT of a pane on a Wraithgrid worktree (#168), from its project's saved ports. */
export function panePort(cfg: Config, ptyId: string): number | null {
  const paneId = ownerPaneId(ptyId)
  for (const ws of cfg.workspaces) {
    const pane = ws.panes.find((p) => p.id === paneId)
    if (pane) return worktreePortOf(ws.worktreePorts, pane.cwd)
  }
  return null
}

const log = (msg: string): void => console.warn(`[wraithgrid] ${msg}`)

/** The machine a pane's workspace runs on (H5); null: this computer. */
export function machineOfPane(cfg: Config, ptyId: string): string | null {
  // A chat's drawer shell and side chat run where its chat's project runs.
  const paneId = ownerPaneId(ptyId)
  return cfg.workspaces.find((w) => w.panes.some((p) => p.id === paneId))?.machineId ?? null
}
const fileExists = (f: string): Promise<boolean> =>
  access(f).then(
    () => true,
    () => false
  )

export interface IpcHandle {
  /** Carries out a `wraithgrid new|split` command in the window (relayed by the host). */
  runCliAction(action: Record<string, unknown>): Promise<CliActionResult>
  /** Has the window save its chat views and waits for them on disk (quit, #136). */
  flushChats(): Promise<void>
}

export function registerIpc(deps: IpcDeps): IpcHandle {
  const { store, ptys, homeDir } = deps

  /** Only our own window may call in; anything else (e.g. a navigated frame) is refused. */
  const trusted = (e: IpcMainEvent | IpcMainInvokeEvent): boolean => {
    const win = deps.getWindow()
    return (
      !!win &&
      !win.isDestroyed() &&
      e.sender === win.webContents &&
      e.senderFrame === win.webContents.mainFrame
    )
  }

  function handle<S extends z.ZodType, R>(
    channel: string,
    schema: S,
    fn: (args: z.infer<S>) => Promise<R> | R,
    rejected: R
  ): void {
    ipcMain.handle(channel, async (e, raw: unknown) => {
      if (!trusted(e)) {
        log(`refused ${channel} from an untrusted sender`)
        return rejected
      }
      const parsed = schema.safeParse(raw ?? {})
      if (!parsed.success) {
        log(`refused ${channel}: invalid arguments`)
        return rejected
      }
      try {
        return await fn(parsed.data)
      } catch (err) {
        log(`${channel} failed: ${(err as Error).message}`)
        return rejected
      }
    })
  }

  function listen<S extends z.ZodType>(
    channel: string,
    schema: S,
    fn: (args: z.infer<S>) => void
  ): void {
    ipcMain.on(channel, (e, raw: unknown) => {
      if (!trusted(e)) return
      const parsed = schema.safeParse(raw)
      if (parsed.success) fn(parsed.data)
    })
  }

  const fail = (error: string): { ok: false; error: string } => ({ ok: false, error })
  const dirOf = (acc: { configDir: string }): string => resolveUserPath(acc.configDir, homeDir)

  // One brain per provider (~/.wraithgrid/shared/<cli>), seeded once per run so panes that
  // start together never copy at the same time.
  const prepared = new Map<AgentCli, Promise<string>>()
  const sharedFor = (cli: AgentCli): Promise<string> | null => {
    const spec = SHARE_SPECS[cli]
    if (!spec) return null
    let p = prepared.get(cli)
    if (!p) {
      p = prepareShared(homeDir, cli, spec)
      p.catch(() => prepared.delete(cli))
      prepared.set(cli, p)
    }
    return p
  }
  const targetOf = (acc: { configDir: string; cli: AgentCli }): string =>
    path.join(dirOf(acc), SHARE_SPECS[acc.cli]?.sub ?? '')
  /** Takes an account's shared links out: today's and the old ~/.claude ones. */
  const unshare = async (acc: { configDir: string; cli: AgentCli }): Promise<ItemResult[]> => {
    const spec = SHARE_SPECS[acc.cli]
    if (!spec) return []
    const target = targetOf(acc)
    return [
      ...(await unlinkShared(sharedDir(homeDir, acc.cli), target, spec.items)),
      ...(await unlinkShared(legacySourceDir(homeDir, spec), target, spec.items))
    ]
  }

  /** Links its provider's shared instructions and skills into one account, if sharing is overall. */
  const syncShared = async (accountId: string): Promise<void> => {
    const cfg = store.get()
    const account = cfg.accounts.find((x) => x.id === accountId)
    if (cfg.settings.sharedMode !== 'overall' || !account) return
    const source = sharedFor(account.cli)
    if (!source) return
    try {
      const failed = (
        await linkShared(await source, targetOf(account), {
          items: SHARE_SPECS[account.cli]!.items
        })
      ).filter((r) => r.outcome === 'failed')
      failed.forEach((r) => log(`could not link shared ${r.item} for ${account.name}: ${r.error}`))
    } catch (err) {
      log(`could not share instructions and skills with ${account.name}: ${(err as Error).message}`)
    }
  }

  // ---- PTY -------------------------------------------------------------------------

  handle(
    IPC.ptyCreate,
    ptyCreateArgs,
    async (a): Promise<PtyCreateResult> => {
      if (a.attach) {
        const kept = await ptys.attach(a.paneId, a.cols, a.rows)
        if (kept) return { ok: true, pid: kept.pid, exit: kept.exit }
      }
      const cfg = store.get()
      let configDir: string | null = null
      let cli: AgentCli = 'claude'
      if (!a.shell) {
        const account = cfg.accounts.find((x) => x.id === a.accountId)
        if (!account) return fail('This pane has no account. Pick one in the New pane dialog.')
        configDir = account.configDir
        cli = account.cli
      }
      const spec: SpawnSpec = {
        paneId: a.paneId,
        cli,
        shell: a.shell,
        configDir,
        cwd: a.cwd,
        args: a.args,
        resume: a.resume,
        cols: a.cols,
        rows: a.rows
      }
      // A remote workspace's panes are resolved and started on that machine (H5).
      const machine = machineOfPane(cfg, a.paneId)
      if (machine) return ptys.spawnOn(machine, spec)

      await deps.envReady
      if (!a.shell && a.accountId) await syncShared(a.accountId)
      const resolved = await resolveSpawn(spec, {
        platform: process.platform,
        env: process.env,
        homeDir,
        claudePath: cfg.claudePath,
        cliPaths: cfg.settings.cliPaths,
        shellPath: cfg.settings.shellPath,
        shellArgs: cfg.settings.shellArgs,
        modDirs: cfg.settings.modDirs
      })
      if (!resolved.ok) return fail(resolved.error)
      // A pane on a Wraithgrid worktree runs its dev servers on that worktree's port (#168).
      const port = panePort(cfg, a.paneId)
      if (port) resolved.req.env.PORT = String(port)
      return ptys.create(resolved.req)
    },
    fail('Invalid request')
  )

  // ---- Chat panes (ADR 0002) -------------------------------------------------------

  const { chats } = deps
  // Switching a chat's account (#29, #60): the conversation file is copied into the other
  // account's dir; both accounts come from main's own config, use the same CLI (claude or
  // codex) and live in Wraithgrid's own folder.
  handle(
    IPC.chatMoveAccount,
    chatMoveAccountArgs,
    async (a): Promise<SimpleResult> => {
      const cfg = store.get()
      const pane = cfg.workspaces.flatMap((w) => w.panes).find((p) => p.id === a.paneId)
      if (!pane) return fail('That pane is gone.')
      // The renderer stopped it already; make sure the process is gone before copying.
      await chats.stop(a.paneId)
      const from = cfg.accounts.find((x) => x.id === pane.accountId)
      const to = cfg.accounts.find((x) => x.id === a.toAccountId)
      if (!from || !to) return fail('That account is gone.')
      if (from.cli !== to.cli || !CONTINUE_AS_CLIS.includes(from.cli))
        return fail('This chat can only switch to another account of the same CLI.')
      return (from.cli === 'codex' ? copyCodexRollout : copyTranscript)(
        resolveUserPath(from.configDir, homeDir),
        resolveUserPath(to.configDir, homeDir),
        a.sessionId,
        accountsRoot(homeDir)
      )
    },
    fail('Could not switch the account')
  )

  // "From claude and codex" on the project page: sessions the CLIs keep for the project's
  // folders (its own, its worktrees', its chats') that are no chat here yet. Folders and
  // accounts come from main's config, never from the window.
  const cliProject = (workspaceId: string) => {
    const cfg = store.get()
    const ws = cfg.workspaces.find((w) => w.id === workspaceId)
    if (!ws) return { error: 'That project is gone.' } as const
    if (ws.machineId) return { error: 'Only on this computer for now' } as const
    const seen = new Set<string>()
    const folders: ProjectFolder[] = []
    for (const c of [
      ws.folder,
      ...ws.worktreePorts.map((w) => w.dir),
      ...ws.panes.map((p) => p.cwd),
      ...ws.history.map((h) => h.pane.cwd)
    ]) {
      const p = c.trim() ? resolveUserPath(c, homeDir) : ''
      if (p && !seen.has(p) && folders.length < 32) {
        seen.add(p)
        folders.push({ configured: c, path: p })
      }
    }
    const toCli = (a: (typeof cfg.accounts)[number]): CliAccount | null =>
      a.cli === 'claude' || a.cli === 'codex'
        ? { id: a.id, cli: a.cli, dir: resolveUserPath(a.configDir, homeDir) }
        : null
    const accounts = [...cfg.accounts]
      .sort((a, b) => Number(b.id === ws.accountId) - Number(a.id === ws.accountId))
      .map(toCli)
      .filter((a): a is CliAccount => !!a)
    return { cfg, folders, accounts } as const
  }
  handle(
    IPC.chatCliSessions,
    chatCliSessionsArgs,
    async (a): Promise<CliSessionsResult> => {
      const p = cliProject(a.workspaceId)
      if (p.error !== undefined) return fail(p.error)
      const known = new Set(
        p.cfg.workspaces
          .flatMap((w) => [...w.panes, ...w.history.map((h) => h.pane)])
          .flatMap((x) => (x.chatSessionId ? [x.chatSessionId] : []))
      )
      const rows = await Promise.all(p.accounts.map((acc) => scanAccount(acc, p.folders)))
      return { ok: true, sessions: mergeSessions(rows, known) }
    },
    fail('Could not read the sessions.')
  )
  handle(
    IPC.chatCliTranscript,
    chatCliTranscriptArgs,
    async (a): Promise<CliTranscriptResult> => {
      const p = cliProject(a.workspaceId)
      if (p.error !== undefined) return fail(p.error)
      const acc = p.accounts.find((x) => x.id === a.accountId)
      if (!acc) return fail('That account is gone.')
      return readTranscript(acc, p.folders, a.sessionId)
    },
    fail('Could not read the conversation.')
  )

  // Bumped by every chat start and stop of a pane: a start still waiting on PATH or the
  // shared brain when a newer start or a stop came in spawns nothing (#135).
  const chatGen = new Map<string, number>()
  const bumpChat = (paneId: string): number => {
    const gen = (chatGen.get(paneId) ?? 0) + 1
    chatGen.set(paneId, gen)
    return gen
  }
  handle(
    IPC.chatStart,
    chatStartArgs,
    async (a): Promise<ChatStartResult> => {
      // The window reloaded (renderer crash): its process kept running.
      if (chats.has(a.paneId)) return { ok: true, pid: null, attached: true }
      const gen = bumpChat(a.paneId)
      const cfg = store.get()
      if (machineOfPane(cfg, a.paneId))
        return fail('Chat runs on this computer only. Switch this pane to Terminal.')
      const account = cfg.accounts.find((x) => x.id === a.accountId)
      if (!account) return fail('This pane has no account. Pick one in the New pane dialog.')
      const adapter = chatAdapterFor(account.cli)
      if (!adapter)
        return fail(`${account.cli} has no chat view yet. Switch this pane to Terminal.`)
      await deps.envReady
      await syncShared(account.id)
      const resolved = await resolveSpawn(
        {
          paneId: a.paneId,
          cli: account.cli,
          shell: false,
          configDir: account.configDir,
          cwd: a.cwd,
          args: [
            ...a.args,
            ...adapter.args({
              sessionId: a.sessionId,
              continueLast: a.continueLast,
              model: a.model,
              effort: a.effort,
              mode: a.mode
            }),
            // The user's extra arguments (Settings → Agent CLIs), after Wraithgrid's own.
            ...chatExtraArgs(account.cli, cfg.settings.prefs)
          ],
          resume: false,
          cols: 80,
          rows: 24
        },
        {
          platform: process.platform,
          env: process.env,
          homeDir,
          claudePath: cfg.claudePath,
          cliPaths: cfg.settings.cliPaths,
          shellPath: cfg.settings.shellPath,
          shellArgs: cfg.settings.shellArgs,
          modDirs: cfg.settings.modDirs
        }
      )
      if (!resolved.ok) return fail(resolved.error)
      // A chat on a Wraithgrid worktree starts dev servers on that worktree's port (#168).
      const port = panePort(cfg, a.paneId)
      if (port) resolved.req.env.PORT = String(port)
      // Superseded: the newer start answers for the pane, a stop wanted none.
      if (chatGen.get(a.paneId) !== gen) return { ok: true, pid: null, attached: true }
      const { file, args, cwd, env } = resolved.req
      const { pid } = chats.start(a.paneId, { file, args, cwd, env }, adapter)
      const here = localCwd(a.paneId, cfg)
      if (here) deps.checkpoints?.remember(a.paneId, here)
      const list = adapter.listModels
      if (list)
        execFile(file, list.args, { cwd, env, timeout: 30_000, maxBuffer: 1 << 20 }, (err, out) => {
          const models = err ? [] : list.parse(String(out))
          if (models.length)
            chats.announce(a.paneId, { t: 'capabilities', models, account: null, commands: [] })
        })
      return { ok: true, pid, attached: false }
    },
    fail('Invalid request')
  )
  // A message with a checkpoint id goes once its folder's checkpoint is saved (#170); a
  // pane's messages stay in order behind it.
  const localCwd = (paneId: string, cfg = store.get()): string | null => {
    const pane = cfg.workspaces.flatMap((w) => w.panes).find((p) => p.id === paneId)
    return pane && !machineOfPane(cfg, paneId) ? resolveUserPath(pane.cwd, homeDir) : null
  }
  const sending = new Map<string, Promise<void>>()
  listen(IPC.chatSend, chatSendArgs, (a) => {
    const cwd = a.checkpoint && deps.checkpoints ? localCwd(a.paneId) : null
    const go = async (): Promise<void> => {
      if (cwd && a.checkpoint) await deps.checkpoints!.beforeTurn(a.paneId, cwd, a.checkpoint)
      chats.send(a.paneId, a.text, a.images)
    }
    const next = (sending.get(a.paneId) ?? Promise.resolve()).then(go, go)
    sending.set(a.paneId, next)
    void next.finally(() => {
      if (sending.get(a.paneId) === next) sending.delete(a.paneId)
    })
  })
  handle(
    IPC.chatRewindPreview,
    chatRewindArgs,
    async (a): Promise<RewindPreview> => {
      const cwd = localCwd(a.paneId)
      if (!cwd || !deps.checkpoints) return { ok: false, reason: 'notGit', error: NOT_GIT }
      return deps.checkpoints.preview(a.paneId, cwd, a.turnId)
    },
    { ok: false, reason: 'error', error: 'Invalid request' }
  )
  handle(
    IPC.chatRewind,
    chatRewindArgs,
    async (a): Promise<RewindResult> => {
      const cwd = localCwd(a.paneId)
      if (!cwd || !deps.checkpoints) return fail(NOT_GIT)
      if (chats.isBusy(a.paneId)) return fail('Wait for the turn to end, or stop it first.')
      return deps.checkpoints.rewind(a.paneId, cwd, a.turnId)
    },
    fail('Invalid request')
  )
  listen(IPC.chatApprove, chatApproveArgs, (a) =>
    chats.approve(a.paneId, a.reqId, a.decision, a.answers)
  )
  listen(IPC.chatInterrupt, chatPaneArgs, (a) => chats.interrupt(a.paneId))
  listen(IPC.chatSetModel, chatSetModelArgs, (a) => chats.setModel(a.paneId, a.model))
  listen(IPC.chatSetMode, chatSetModeArgs, (a) => chats.setMode(a.paneId, a.mode))
  const chatFile = (paneId: string): string => path.join(deps.chatDir, `${paneId}.json`)
  listen(IPC.chatStop, chatStopArgs, (a) => {
    bumpChat(a.paneId)
    void chats.stop(a.paneId)
    if (a.forget) {
      void rm(chatFile(a.paneId), { force: true }).catch(() => {})
      // A deleted chat takes its checkpoints along (open, or from a project's History).
      const cfg = store.get()
      const pane =
        cfg.workspaces.flatMap((w) => w.panes).find((p) => p.id === a.paneId) ??
        cfg.workspaces.flatMap((w) => w.history).find((h) => h.pane.id === a.paneId)?.pane
      deps.checkpoints?.forget(a.paneId, pane ? resolveUserPath(pane.cwd, homeDir) : null)
    }
  })
  handle(IPC.chatAlive, noArgs, (): AliveChat[] => chats.alive(), [])
  handle(
    IPC.chatLoad,
    chatPaneArgs,
    (a) => readFile(chatFile(a.paneId), 'utf8').catch(() => null),
    null
  )
  const chatWrites = new Set<Promise<void>>()
  listen(IPC.chatSave, chatSaveArgs, (a) => {
    const w = mkdir(deps.chatDir, { recursive: true, mode: 0o700 })
      .then(() => writeFileAtomic(chatFile(a.paneId), a.data))
      .catch((err: Error) => log(`could not save chat ${a.paneId}: ${err.message}`))
      .finally(() => chatWrites.delete(w))
    chatWrites.add(w)
  })
  let chatFlushed: (() => void) | null = null
  ipcMain.on(IPC.chatFlushed, (e) => {
    if (trusted(e)) chatFlushed?.()
  })

  listen(IPC.ptyWrite, ptyWriteArgs, (a) => ptys.write(a.paneId, a.data))
  listen(IPC.ptyResize, ptyResizeArgs, (a) => ptys.resize(a.paneId, a.cols, a.rows))
  listen(IPC.ptyKill, ptyKillArgs, (a) => ptys.kill(a.paneId))
  // The Running page: this computer's host panes. Whether a shell runs a job in front is read
  // from /proc in the Tauri app only; here it is unknown.
  handle(
    IPC.ptyList,
    noArgs,
    async (): Promise<HostPane[]> =>
      (await ptys.list()).map((p) => ({
        paneId: p.paneId,
        pid: p.pid,
        state: p.state,
        foreground: null
      })),
    []
  )
  handle(IPC.ptyRead, ptyReadArgs, (a) => ptys.read(a.paneId), {
    ok: false,
    error: 'Refused'
  } as PtyReadResult)

  // ---- Config ----------------------------------------------------------------------

  ipcMain.handle(IPC.configGet, (e) => (trusted(e) ? store.get() : null))
  ipcMain.handle(IPC.configSet, (e, raw: unknown): SimpleResult => {
    if (!trusted(e)) return fail('Refused')
    const prev = store.get()
    const result = store.set(raw)
    if (!result.ok) log('refused config:set: validation failed')
    else deps.onConfigChanged?.(prev, store.get())
    return result
  })

  // ---- Dialogs ---------------------------------------------------------------------

  const pick = async (
    kind: 'openDirectory' | 'openFile',
    defaultPath?: string
  ): Promise<string | null> => {
    const win = deps.getWindow()
    if (!win) return null
    const res = await dialog.showOpenDialog(win, {
      properties: kind === 'openDirectory' ? ['openDirectory', 'createDirectory'] : ['openFile'],
      defaultPath: defaultPath ? resolveUserPath(defaultPath, homeDir) : homeDir
    })
    return res.canceled ? null : (res.filePaths[0] ?? null)
  }
  handle(IPC.dialogPickFolder, pickPathArgs, (a) => pick('openDirectory', a.defaultPath), null)
  handle(IPC.dialogPickFile, pickPathArgs, (a) => pick('openFile', a.defaultPath), null)

  // The New chat folder picker: main resolves the path and lists folders only.
  handle(
    IPC.fsListFolder,
    folderPathArgs,
    (a): Promise<FolderListResult> => listFolder(a.path, homeDir),
    { ok: false, path: '~', parent: null, error: 'This folder can’t be read.' }
  )
  handle(
    IPC.fsReveal,
    folderPathArgs,
    async (a): Promise<SimpleResult> => {
      const dir = resolveUserPath(a.path.trim() || '~', homeDir)
      const isDir = await stat(dir)
        .then((s) => s.isDirectory())
        .catch(() => false)
      if (!isDir) return fail('That folder does not exist.')
      const err = await shell.openPath(dir)
      return err ? fail(err) : { ok: true }
    },
    fail('Could not open the folder')
  )

  // ---- Usage -------------------------------------------------------------------------

  handle(IPC.usageGet, themesNoArgs, (): UsageData => deps.usage?.get() ?? EMPTY_USAGE, EMPTY_USAGE)

  // ---- Themes (~/.wraithgrid/themes) ------------------------------------------------

  const themesDir = themesRoot(homeDir)
  const communityThemes = new CommunityThemes({
    fetch: deps.themeFetch ?? (() => Promise.reject(new Error('offline'))),
    dir: themesDir,
    appVersion: deps.appVersion ?? '0.0.0'
  })
  handle(IPC.themesList, themesNoArgs, (): Promise<ThemeListResult> => listThemes(themesDir), {
    themes: [],
    problems: []
  })
  handle(
    IPC.themesImport,
    themesNoArgs,
    async (): Promise<ThemeImportResult | null> => {
      const win = deps.getWindow()
      if (!win) return null
      const res = await dialog.showOpenDialog(win, {
        title: 'Import theme',
        properties: ['openFile'],
        filters: [{ name: 'Wraithgrid theme', extensions: ['json'] }],
        defaultPath: homeDir
      })
      const file = res.canceled ? null : res.filePaths[0]
      if (!file) return null
      const r = await importTheme(file, themesDir)
      if (r.ok) log(`imported theme ${r.id}`)
      return r
    },
    fail('Could not import the theme')
  )
  handle(
    IPC.themesDelete,
    themesDeleteArgs,
    async (a): Promise<SimpleResult> =>
      (await deleteTheme(a.id, themesDir)) ? { ok: true } : fail('Not a theme of yours.'),
    fail('Could not delete the theme')
  )
  handle(
    IPC.themesExport,
    themesExportArgs,
    async (a): Promise<SimpleResult | null> => {
      const win = deps.getWindow()
      if (!win) return null
      const res = await dialog.showSaveDialog(win, {
        title: 'Export theme',
        defaultPath: path.join(homeDir, `${themeSlug(a.theme.name)}.json`),
        filters: [{ name: 'Wraithgrid theme', extensions: ['json'] }]
      })
      if (res.canceled || !res.filePath) return null
      const text = `${JSON.stringify(a.theme, null, 2)}\n`
      if (text.length > THEMES_FILE_MAX) return fail('Theme is too large.')
      await writeFileAtomic(res.filePath, text)
      return { ok: true }
    },
    fail('Could not export the theme')
  )
  handle(
    IPC.backupSave,
    backupSaveArgs,
    async (a): Promise<SimpleResult | null> => {
      const win = deps.getWindow()
      if (!win) return null
      const md = a.markdownName
      const res = await dialog.showSaveDialog(win, {
        title: md ? 'Save plan' : 'Export settings',
        defaultPath: path.join(homeDir, md ?? 'wraithgrid-settings.json'),
        filters: md
          ? [{ name: 'Markdown', extensions: ['md'] }]
          : [{ name: 'Wraithgrid settings', extensions: ['json'] }]
      })
      if (res.canceled || !res.filePath) return null
      await writeFileAtomic(res.filePath, a.text)
      return { ok: true }
    },
    fail('Could not save the settings')
  )
  handle(
    IPC.backupOpen,
    backupOpenArgs,
    async (): Promise<BackupOpenResult> => {
      const win = deps.getWindow()
      if (!win) return null
      const res = await dialog.showOpenDialog(win, {
        title: 'Import settings',
        defaultPath: homeDir,
        filters: [{ name: 'Wraithgrid settings', extensions: ['json'] }],
        properties: ['openFile']
      })
      const file = res.filePaths[0]
      if (res.canceled || !file) return null
      if ((await stat(file)).size > BACKUP_MAX) return fail('That file is too large.')
      return { ok: true, text: await readFile(file, 'utf8') }
    },
    fail('Could not read that file')
  )
  handle(
    IPC.themesCommunity,
    themesNoArgs,
    async (): Promise<CommunityThemesResult> => {
      try {
        return { ok: true, ...(await communityThemes.list()) }
      } catch (err) {
        return fail((err as Error).message)
      }
    },
    fail('Could not read the community themes')
  )
  handle(
    IPC.themesCommunityShot,
    communityRepoArgs,
    (a): Promise<string | null> => communityThemes.screenshot(a.repo),
    null
  )
  handle(
    IPC.themesCommunityInstall,
    communityRepoArgs,
    async (a): Promise<ThemeImportResult> => {
      const repo = repoFromUrl(a.repo)
      if (!repo) return fail('Give a GitHub repository: owner/repo or its github.com address.')
      const r = await communityThemes.install(repo)
      if (r.ok) log(`installed community theme ${r.id} from ${repo}`)
      return r
    },
    fail('Could not install the theme')
  )
  handle(
    IPC.themesCommunityRemove,
    communityIdArgs,
    async (a): Promise<SimpleResult> =>
      (await communityThemes.uninstall(a.id)) ? { ok: true } : fail('Not a community theme.'),
    fail('Could not remove the theme')
  )
  handle(
    IPC.themesSave,
    themesSaveArgs,
    async (a): Promise<ThemeImportResult> => {
      const r = await saveTheme(a.theme, themesDir)
      if (r.ok) log(`saved theme ${r.id}`)
      return r
    },
    fail('Could not save the theme')
  )
  handle(
    IPC.themesOpenFolder,
    themesNoArgs,
    async (): Promise<SimpleResult> => {
      await mkdir(themesDir, { recursive: true })
      const err = await shell.openPath(themesDir)
      return err ? fail(err) : { ok: true }
    },
    fail('Could not open the themes folder')
  )

  // ---- Window ----------------------------------------------------------------------

  ipcMain.on(IPC.windowMinimize, (e) => {
    if (trusted(e)) deps.getWindow()?.minimize()
  })
  ipcMain.on(IPC.windowMaximize, (e) => {
    const win = deps.getWindow()
    if (!trusted(e) || !win) return
    if (win.isMaximized()) win.unmaximize()
    else win.maximize()
  })
  ipcMain.on(IPC.windowClose, (e) => {
    if (trusted(e)) deps.getWindow()?.close()
  })

  // ---- claude binary ---------------------------------------------------------------

  handle(
    IPC.claudeDetect,
    claudeDetectArgs,
    async (a) => {
      await deps.envReady
      return detectClaude(a.override ?? store.get().claudePath, homeDir)
    },
    { path: null, source: null, version: null, ok: false, error: 'Detection failed' }
  )

  // ---- Account dirs ----------------------------------------------------------------

  handle(
    IPC.accountCreateDir,
    accountCreateDirArgs,
    async (a): Promise<CreateDirResult> => {
      const dir = path.join(accountsRoot(homeDir), a.slug)
      await mkdir(dir, { recursive: true, mode: 0o700 })
      return { ok: true, dir: contractHome(dir, homeDir) }
    },
    fail('Could not create the config dir')
  )

  // ---- Sign-in dialog: the CLI's own login (LOGIN_FLOWS), in the account's config dir -

  const authLaunch = async (
    account: Account,
    args: string[]
  ): Promise<{ ok: true; launch: ChatLaunch } | { ok: false; error: string }> => {
    const cfg = store.get()
    const r = await resolveSpawn(
      {
        paneId: `login-${account.id}`,
        cli: account.cli,
        shell: false,
        configDir: account.configDir,
        cwd: '~',
        args,
        resume: false,
        cols: 80,
        rows: 24
      },
      {
        platform: process.platform,
        env: process.env,
        homeDir,
        claudePath: cfg.claudePath,
        cliPaths: cfg.settings.cliPaths,
        shellPath: cfg.settings.shellPath,
        shellArgs: cfg.settings.shellArgs,
        modDirs: cfg.settings.modDirs
      }
    )
    if (!r.ok) return r
    const { file, args: a, cwd, env } = r.req
    return { ok: true, launch: { file, args: a, cwd, env } }
  }
  handle(
    IPC.loginStart,
    loginAccountArgs,
    async (a): Promise<SimpleResult> => {
      const account = store.get().accounts.find((x) => x.id === a.accountId)
      if (!account) return fail('No such account.')
      const flow = LOGIN_FLOWS[account.cli]
      if (!flow) return fail(`${account.cli} signs in from a terminal.`)
      if (!deps.logins) return fail('Sign-in is not available.')
      await deps.envReady
      await syncShared(account.id)
      const login = await authLaunch(account, flow.login)
      const status = await authLaunch(account, flow.status)
      if (!login.ok) return fail(login.error)
      if (!status.ok) return fail(status.error)
      deps.logins.start(account.id, login.launch, status.launch, flow)
      return { ok: true }
    },
    fail('Could not start the sign-in')
  )
  listen(IPC.loginCode, loginCodeArgs, (a) => deps.logins?.code(a.accountId, a.code))
  listen(IPC.loginCancel, loginAccountArgs, (a) => deps.logins?.cancel(a.accountId))

  handle(
    IPC.accountDeleteDir,
    accountDeleteDirArgs,
    async (a): Promise<SimpleResult> => {
      const target = resolveUserPath(a.dir, homeDir)
      // Only a dir that a current account points at, and only inside the home dir.
      const owned = store
        .get()
        .accounts.some((acc) => resolveUserPath(acc.configDir, homeDir) === target)
      if (!owned) return fail('That folder does not belong to an account')
      if (!isStrictlyInside(target, homeDir))
        return fail('Refusing to delete a folder outside your home directory')
      let real: string
      try {
        real = await realpath(target)
      } catch {
        return { ok: true } // Already gone.
      }
      const realHome = await realpath(homeDir)
      if (!isStrictlyInside(real, realHome))
        return fail('Refusing to delete a folder outside your home directory')
      // Drop the shared links first so a recursive delete can never reach through them.
      const owner = store
        .get()
        .accounts.find((acc) => resolveUserPath(acc.configDir, homeDir) === target)
      if (owner) await unshare({ configDir: real, cli: owner.cli })
      await rm(real, { recursive: true, force: true })
      log(`deleted account config dir ${contractHome(target, homeDir)} at the user's request`)
      return { ok: true }
    },
    fail('Could not delete the config dir')
  )

  // ---- Shared instructions and skills (one brain per provider) ------------------------

  handle(
    IPC.sharedApply,
    sharedApplyArgs,
    async (a): Promise<SharedApplyResult> => {
      const cfg = store.get()
      const report: SharedReportEntry[] = []
      const add = (account: string, results: ItemResult[]): void => {
        results.forEach((r) => report.push({ account, ...r }))
      }
      for (const acc of cfg.accounts) {
        const spec = SHARE_SPECS[acc.cli]
        if (!spec) continue
        if (a.mode === 'overall') {
          const source = await sharedFor(acc.cli)!
          add(acc.name, await linkShared(source, targetOf(acc), { items: spec.items }))
        } else {
          // Take the links out, restoring what they replaced.
          add(acc.name, await unshare(acc))
        }
      }
      log(
        a.mode === 'overall'
          ? `sharing one brain per provider with ${cfg.accounts.length} accounts`
          : 'stopped sharing instructions and skills'
      )
      return { ok: true, report }
    },
    fail('Could not update the shared CLAUDE.md and skills')
  )

  // ---- Web preview (#74): a preview pane's dev server, in its project's folder ------

  /** A preview pane on this computer, with its project. */
  const previewPane = (paneId: string) => {
    for (const ws of store.get().workspaces) {
      const pane = ws.panes.find((p) => p.id === paneId)
      if (pane) return pane.view === 'preview' && !ws.machineId ? { ws, pane } : null
    }
    return null
  }
  handle(
    IPC.previewDetect,
    previewPaneArgs,
    async (a): Promise<{ command: string; source: string } | null> => {
      const found = previewPane(a.paneId)
      if (!found) return null
      return detectDevCommand(await readProjectFiles(resolveUserPath(found.pane.cwd, homeDir)))
    },
    null
  )
  handle(
    IPC.previewStart,
    previewPaneArgs,
    async (a): Promise<SimpleResult> => {
      const found = previewPane(a.paneId)
      if (!found) return fail('Not a preview on this computer.')
      const command = found.ws.preview.command.trim()
      if (!command) return fail('Set the command that starts the dev server.')
      if (!deps.devServers) return fail('Previews are not available.')
      await deps.envReady
      const env: Record<string, string> = {}
      for (const [k, v] of Object.entries(process.env)) if (v !== undefined) env[k] = v
      // The server is shown here: tools that open a browser tab themselves shouldn't.
      env.BROWSER = 'none'
      const port = worktreePortOf(found.ws.worktreePorts, found.pane.cwd)
      if (port) env.PORT = String(port)
      const { file, args } = shellLaunch(command, process.platform, env)
      const cwd = resolveUserPath(found.pane.cwd, homeDir)
      log(`preview ${a.paneId}: ${command} in ${contractHome(cwd, homeDir)}`)
      deps.devServers.start(a.paneId, { file, args, cwd, env })
      return { ok: true }
    },
    fail('Could not start the dev server')
  )
  listen(IPC.previewStop, previewPaneArgs, (a) => deps.devServers?.stop(a.paneId))
  // Attach to chat: only a preview page's own web contents can be captured.
  handle(
    IPC.previewCapture,
    previewCaptureArgs,
    async (
      a
    ): Promise<
      { ok: true; image: ChatImage; width: number; height: number } | { ok: false; error: string }
    > => {
      const wc = webContents.fromId(a.webContentsId)
      if (
        !wc ||
        wc.getType() !== 'webview' ||
        wc.session !== session.fromPartition(PREVIEW_PARTITION)
      )
        return fail('That is not a preview.')
      let img = await wc.capturePage()
      if (img.isEmpty()) return fail('The page has nothing to show yet.')
      // A chat image stays small: at most 1600 px wide, JPEG when a PNG is too big.
      if (img.getSize().width > 1600) img = img.resize({ width: 1600 })
      const { width, height } = img.getSize()
      const png = img.toPNG()
      const image: ChatImage =
        png.length * 1.37 < CHAT_IMAGE_MAX
          ? { mediaType: 'image/png', data: png.toString('base64') }
          : { mediaType: 'image/jpeg', data: img.toJPEG(80).toString('base64') }
      return { ok: true, image, width, height }
    },
    fail('Could not take the screenshot')
  )

  // Tauri's <iframe> capture (#171); Electron's preview is a <webview>: preview:capture.
  handle(
    IPC.previewCaptureFrame,
    previewCaptureFrameArgs,
    () => fail('Use the preview’s own screenshot.'),
    fail('Could not take the screenshot')
  )

  // ---- External links --------------------------------------------------------------

  handle(
    IPC.shellOpenExternal,
    openExternalArgs,
    async (a): Promise<SimpleResult> => {
      let url: URL
      try {
        url = new URL(a.url)
      } catch {
        return fail('Invalid URL')
      }
      if (url.protocol !== 'http:' && url.protocol !== 'https:')
        return fail('Only http and https links open')
      await shell.openExternal(url.href)
      return { ok: true }
    },
    fail('Could not open the link')
  )

  // ---- Updates ---------------------------------------------------------------------

  handle(
    IPC.updateCheck,
    updateCheckArgs,
    async (a): Promise<UpdateCheckResult> => {
      if (a.reason === 'launch' && !deps.isPackaged) {
        return { status: 'skipped', current: app.getVersion() }
      }
      const r = withHeadline(await deps.updates.check())
      if (r.status === 'error') log(`update check failed: ${r.error}`)
      deps.onUpdateCheck?.(r)
      if (a.reason === 'launch') deps.onLaunchUpdateCheck?.(r)
      return r
    },
    {
      status: 'error',
      current: app.getVersion(),
      error: 'The update check failed.',
      checkedAt: Date.now()
    }
  )

  handle(
    IPC.updateDownload,
    updateInstallArgs,
    (): Promise<UpdateInstallResult> => deps.installer.download(),
    { ok: false, error: 'The update could not be downloaded.', manual: false }
  )
  handle(
    IPC.updateRestart,
    updateInstallArgs,
    (): Promise<UpdateInstallResult> => deps.installer.restart(),
    { ok: false, error: 'The update could not be installed.', manual: false }
  )
  handle(IPC.updateCancel, updateInstallArgs, (): void => deps.installer.cancel(), undefined)
  handle(IPC.updateNotes, updateNotesArgs, (): Promise<ReleaseNotesView> => deps.releaseNotes(), {
    current: app.getVersion(),
    updatedFrom: null,
    installed: null,
    earlier: []
  })

  // ---- Git -------------------------------------------------------------------------

  /** The pane's folder from main's own config copy. */
  const paneCwd = (paneId: string): string | null => {
    for (const ws of store.get().workspaces) {
      const pane = ws.panes.find((p) => p.id === paneId)
      if (pane) return resolveUserPath(pane.cwd, homeDir)
    }
    return null
  }
  // Attach files to a chat message: picked in main's own dialog, starting in the pane's folder.
  handle(
    IPC.chatPickFiles,
    chatPaneArgs,
    async (a): Promise<ChatPickResult | null> => {
      const win = deps.getWindow()
      if (!win) return null
      const res = await dialog.showOpenDialog(win, {
        title: 'Attach files',
        properties: ['openFile', 'multiSelections'],
        defaultPath: paneCwd(a.paneId) ?? homeDir
      })
      return res.canceled ? null : readPicked(res.filePaths)
    },
    null
  )

  // The `@` menu (#159): files under the pane's own folder; chats on ssh machines get none.
  const listFiles = makeFileLister(deps.git)
  handle(
    IPC.chatListFiles,
    chatListFilesArgs,
    async (a): Promise<string[]> => {
      const cwd = machineOfPane(store.get(), a.paneId) ? null : paneCwd(a.paneId)
      if (!cwd) return []
      await deps.envReady
      return rankPaths(await listFiles(cwd), a.query)
    },
    []
  )

  // Project icons (#80): the project's own folder (from main's config, never a renderer
  // path), top-level marker files only, small ones only; nothing for remote projects.
  handle(
    IPC.projectSuggestIcons,
    projectIconArgs,
    async (a): Promise<string[] | null> => {
      const ws = store.get().workspaces.find((w) => w.id === a.wsId)
      if (!ws) return null
      if (ws.machineId) return []
      const dir = ws.folder || ws.panes[0]?.cwd
      if (!dir) return []
      const root = resolveUserPath(dir, homeDir)
      const files: Partial<Record<MarkerFile, string | null>> = {}
      await Promise.all(
        PROJECT_MARKER_FILES.map(async (f) => {
          try {
            const p = path.join(root, f)
            const st = await stat(p)
            files[f] = st.isFile() && st.size <= 256 * 1024 ? await readFile(p, 'utf8') : ''
          } catch {
            files[f] = null
          }
        })
      )
      return suggestProjectIcons(files)
    },
    []
  )

  const noRepo: GitStatus = { repo: false, branch: null, ahead: 0, behind: 0, changed: 0 }

  handle(
    IPC.gitStatus,
    gitPaneArgs,
    async (a): Promise<GitStatus> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return noRepo
      await deps.envReady
      return gitStatus(deps.git, cwd)
    },
    noRepo
  )

  handle(
    IPC.gitFolder,
    gitPaneArgs,
    async (a): Promise<FolderFacts> => {
      const cwd = paneCwd(a.paneId)
      const ws = store.get().workspaces.find((w) => w.panes.some((p) => p.id === a.paneId))
      if (!cwd || ws?.machineId) return NO_FOLDER
      await deps.envReady
      return folderFacts(deps.git, cwd)
    },
    NO_FOLDER
  )

  handle(
    IPC.gitDiff,
    gitPaneArgs,
    async (a): Promise<GitDiffResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return gitDiff(deps.git, cwd, store.get().settings.prefs.diffIgnoreWhitespace)
    },
    fail('Could not read the diff')
  )

  handle(
    IPC.gitWorktreeAdd,
    gitWorktreeAddArgs,
    async (a): Promise<GitWorktreeResult> => {
      const cwd = resolveUserPath(a.cwd, homeDir)
      try {
        if (!(await stat(cwd)).isDirectory()) return fail(`Not a folder: ${a.cwd}`)
      } catch {
        return fail(`Folder not found: ${a.cwd}`)
      }
      const root = newWorktreesRoot(homeDir, store.get().settings.prefs.worktreeFolder)
      if (!root) return fail('The worktree folder in Settings must be a full path.')
      await deps.envReady
      const prefs = store.get().settings.prefs
      const r = await addWorktree(deps.git, cwd, a.branch, root, a.reuse, a.from, a.base, {
        fromRemote: prefs.worktreeFromRemote,
        submodules: prefs.worktreeSubmodules
      })
      if (!r.ok) return r
      log(
        `created worktree ${contractHome(r.dir, homeDir)} on ${a.from === 'new' ? 'new ' : ''}branch ${a.branch}`
      )
      const dir = contractHome(r.dir, homeDir)
      return r.note ? { ok: true, dir, note: r.note } : { ok: true, dir }
    },
    fail('Could not create the worktree')
  )

  // New project from a Git repository: the one git call on a folder the renderer names (the
  // parent the user picked); the URL is checked again in cloneRepo.
  handle(
    IPC.gitClone,
    gitCloneArgs,
    async (a): Promise<GitCloneResult> => {
      const parent = resolveUserPath(a.parent, homeDir)
      try {
        await mkdir(parent, { recursive: true })
      } catch (err) {
        return fail(`Could not make ${a.parent}: ${(err as Error).message}`)
      }
      await deps.envReady
      const r = await cloneRepo(deps.git, parent, a.url, a.branch)
      if (!r.ok) return r
      const dir = contractHome(r.dir, homeDir)
      log(`${r.existing ? 'reused' : 'cloned into'} ${dir}`)
      return { ...r, dir }
    },
    fail('Could not clone the repository')
  )

  /**
   * A Wraithgrid worktree folder (real path under ~/.wraithgrid/worktrees, or one made in the
   * folder chosen in Settings, which git's own dir says we made), or null.
   */
  const ownWorktree = async (cwd: string): Promise<string | null> => {
    try {
      const dir = await realpath(resolveUserPath(cwd, homeDir))
      const root = await realpath(worktreesRoot(homeDir)).catch(() => null)
      if (root && isStrictlyInside(dir, root)) return dir
      return (await isOwnWorktree(dir)) ? dir : null
    } catch {
      return null
    }
  }

  handle(
    IPC.gitWorktreeCheck,
    gitWorktreeArgs,
    async (a) => {
      const dir = await ownWorktree(a.cwd)
      if (!dir) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const r = await checkWorktree(deps.git, dir)
      return r.ok ? { ok: true as const, branch: r.branch, changed: r.changed } : r
    },
    fail('Could not check the worktree')
  )

  handle(
    IPC.gitWorktreeRemove,
    gitWorktreeRemoveArgs,
    async (a): Promise<GitActionResult> => {
      const dir = await ownWorktree(a.cwd)
      if (!dir) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const r = await removeWorktree(deps.git, dir, a.force)
      if (r.ok) log(`removed worktree ${contractHome(dir, homeDir)}${a.force ? ' (forced)' : ''}`)
      return r
    },
    fail('Could not remove the worktree')
  )

  // ---- Worktree setup and races (#168): only worktrees Wraithgrid made, and the race's own source folder for Keep; the setup command is the project's, from main's config.

  handle(
    IPC.gitHead,
    gitHeadArgs,
    async (a) => {
      await deps.envReady
      return headCommit(deps.git, resolveUserPath(a.cwd, homeDir))
    },
    fail('Could not read the branch')
  )

  handle(
    IPC.gitSetupSuggest,
    gitHeadArgs,
    async (a): Promise<string | null> =>
      suggestSetupCommand(await topLevelNames(resolveUserPath(a.cwd, homeDir))),
    null
  )

  handle(
    IPC.gitWorktreeSetup,
    gitWorktreeSetupArgs,
    async (a): Promise<GitWorktreeSetupResult> => {
      const ws = store.get().workspaces.find((w) => w.id === a.wsId)
      if (!ws) return fail('That project is gone.')
      const dir = await ownWorktree(a.cwd)
      if (!dir) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const check = await checkWorktree(deps.git, dir)
      if (!check.ok) return check
      const copied = await copySetupFiles(check.mainRoot, dir, ws.worktreeSetup.copy)
      const command = setupCommand(ws.worktreeSetup, await topLevelNames(dir))
      log(
        `set up worktree ${contractHome(dir, homeDir)}: ${copied.length} copied${command ? `, running ${command}` : ''}`
      )
      if (!command || !deps.spawnSetup) return { ok: true, copied, command, error: null }
      const env: Record<string, string> = {}
      for (const [k, v] of Object.entries(process.env)) if (v !== undefined) env[k] = v
      env.BROWSER = 'none'
      if (a.port) env.PORT = String(a.port)
      const { file, args } = shellLaunch(command, process.platform, env)
      const error = await runSetupCommand(
        deps.spawnSetup,
        { file, args, cwd: dir, env },
        command,
        SETUP_TIMEOUT_MS
      )
      return { ok: true, copied, command, error }
    },
    fail('Could not set up the worktree')
  )

  /** A worktree's files as a tree id, through a throwaway index (never its real one). */
  let snapSeq = 0
  const snapshot = async (dir: string) => {
    const index = path.join(os.tmpdir(), `wg-race-${process.pid}-${++snapSeq}.index`)
    try {
      return await snapshotTree(deps.git, dir, index, (f, t) => copyFile(f, t))
    } finally {
      await rm(index, { force: true }).catch(() => undefined)
    }
  }

  handle(
    IPC.gitRaceCompare,
    gitRaceCompareArgs,
    async (a): Promise<GitRaceCompareResult> => {
      const dir = await ownWorktree(a.cwd)
      const other = a.against === null ? null : await ownWorktree(a.against)
      if (!dir || (a.against !== null && !other)) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const to = await snapshot(dir)
      if (!to.ok) return to
      let from = a.base
      if (other) {
        const t = await snapshot(other)
        if (!t.ok) return t
        from = t.tree
      }
      return compareTrees(deps.git, dir, from, to.tree, a.patch)
    },
    fail('Could not compare')
  )

  handle(
    IPC.gitRaceKeep,
    gitRaceKeepArgs,
    async (a): Promise<GitActionResult> => {
      const dir = await ownWorktree(a.cwd)
      if (!dir) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const target = resolveUserPath(a.target, homeDir)
      const r = await keepRunner(deps.git, dir, target, a.branch, a.base, a.how, a.message)
      if (r.ok) log(`race kept: ${r.detail}`)
      return r
    },
    fail('Could not keep it')
  )

  handle(
    IPC.gitRaceDiscard,
    gitRaceDiscardArgs,
    async (a): Promise<GitActionResult> => {
      const dir = await ownWorktree(a.cwd)
      if (!dir) return fail('Not a Wraithgrid worktree.')
      await deps.envReady
      const r = await discardRunner(deps.git, dir, a.force)
      if (r.ok) log(`race runner removed: ${r.detail}${a.force ? ' (forced)' : ''}`)
      return r
    },
    fail('Could not delete it')
  )

  /** Git runs here: a pane on another machine has its folder there (H5). */
  const NO_REMOTE_FILES = 'Files of panes on another machine can’t be chosen from here yet.'
  const remoteFail = (paneId: string): { ok: false; error: string } | null =>
    machineOfPane(store.get(), paneId)
      ? fail('Branches of panes on another machine can’t be switched from here yet.')
      : null

  handle(
    IPC.gitBranches,
    gitPaneArgs,
    async (a): Promise<GitBranchesResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      const remote = remoteFail(a.paneId)
      if (remote) return remote
      await deps.envReady
      return listBranches(deps.git, cwd)
    },
    fail('Invalid request')
  )

  handle(
    IPC.gitSwitch,
    gitSwitchArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      const remote = remoteFail(a.paneId)
      if (remote) return remote
      await deps.envReady
      return switchBranch(deps.git, cwd, { kind: a.kind, name: a.name })
    },
    fail('Invalid request')
  )

  handle(
    IPC.gitCommit,
    gitCommitArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      if (!a.files) return commitAll(deps.git, cwd, a.message)
      if (machineOfPane(store.get(), a.paneId)) return fail(NO_REMOTE_FILES)
      return commitFiles(deps.git, cwd, a.message, a.files)
    },
    fail('Could not commit')
  )

  handle(
    IPC.gitDiscard,
    gitDiscardArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      if (machineOfPane(store.get(), a.paneId)) return fail(NO_REMOTE_FILES)
      await deps.envReady
      const r = await discardFile(deps.git, cwd, a.path, a.stamp)
      if (r.ok) log(`discarded a file's changes in ${contractHome(cwd, homeDir)}`)
      return r
    },
    fail('Could not discard it')
  )

  handle(
    IPC.gitPush,
    gitPaneArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return pushBranch(deps.git, cwd)
    },
    fail('Could not push')
  )

  handle(
    IPC.gitPull,
    gitPaneArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return pullBranch(deps.git, cwd)
    },
    fail('Could not pull')
  )

  handle(
    IPC.gitLog,
    gitLogArgs,
    async (a): Promise<GitLogResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return { ok: false, error: 'That pane is gone.' }
      await deps.envReady
      return gitLog(deps.git, cwd, a.skip)
    },
    { ok: false, error: 'Could not read the history' }
  )

  handle(
    IPC.gitShow,
    gitShowArgs,
    async (a): Promise<GitShowResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return { ok: false, error: 'That pane is gone.' }
      await deps.envReady
      return gitShow(deps.git, cwd, a.sha)
    },
    { ok: false, error: 'Could not read the commit' }
  )

  handle(
    IPC.gitOpenPr,
    gitPaneArgs,
    async (a): Promise<GitActionResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      const r = await pullRequestLink(deps.git, cwd)
      if (!r.ok) return r
      await shell.openExternal(r.url)
      return { ok: true, detail: 'Opened in your browser' }
    },
    fail('Could not open the pull request page')
  )

  // Pull requests through gh (git.ts); without gh the renderer opens the compare page.
  const gh: GitRunner =
    deps.gh ??
    (() => Promise.reject(Object.assign(new Error('spawn gh ENOENT'), { code: 'ENOENT' })))

  handle(
    IPC.gitPrDraft,
    gitPaneArgs,
    async (a): Promise<GitPrDraftResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return prDraft(deps.git, gh, cwd)
    },
    fail('Could not read the branch')
  )

  handle(
    IPC.gitCreatePr,
    gitCreatePrArgs,
    async ({ paneId, ...req }): Promise<GitCreatePrResult> => {
      const cwd = paneCwd(paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return createPullRequest(deps.git, gh, cwd, req)
    },
    fail('Could not create the pull request')
  )

  // The Changes panel's read-only sources (git-review.ts; a turn's from the checkpoints).
  handle(
    IPC.gitSourceDiff,
    gitSourceDiffArgs,
    async (a): Promise<GitSourceDiffResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      const plain = store.get().settings.prefs.diffIgnoreWhitespace
      if (a.source === 'branch') return branchDiff(deps.git, cwd, plain)
      const here = localCwd(a.paneId)
      if (!here || !deps.checkpoints) return fail('This chat’s turns have no checkpoints here.')
      return deps.checkpoints.turnDiff(a.paneId, here, plain)
    },
    fail('Could not read the diff')
  )

  // Pull request review and issues through gh (git-review.ts).
  handle(
    IPC.gitPrView,
    gitPaneArgs,
    async (a): Promise<GitPrViewResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return prView(deps.git, gh, cwd)
    },
    fail('Could not read the pull request')
  )

  handle(
    IPC.gitIssues,
    gitIssuesArgs,
    async (a): Promise<GitIssuesResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return issueList(deps.git, gh, cwd, a.state)
    },
    fail('Could not list the issues')
  )

  handle(
    IPC.gitIssue,
    gitIssueArgs,
    async (a): Promise<GitIssueResult> => {
      const cwd = paneCwd(a.paneId)
      if (!cwd) return fail('That pane is gone.')
      await deps.envReady
      return issueView(deps.git, gh, cwd, a.number)
    },
    fail('Could not read the issue')
  )

  // ---- Shells ----------------------------------------------------------------------

  handle(
    IPC.shellList,
    shellListArgs,
    async (): Promise<ShellOption[]> => {
      await deps.envReady
      return listShells(process.platform, process.env, findOnPath, fileExists, (f) =>
        readFile(f, 'utf8').catch(() => null)
      )
    },
    []
  )

  // ---- Clipboard images ------------------------------------------------------------

  handle(
    IPC.clipboardImage,
    clipboardImageArgs,
    async (a): Promise<string | null> => {
      const cfg = store.get()
      const pane = cfg.workspaces.flatMap((w) => w.panes).find((p) => p.id === a.paneId)
      const account = pane && !pane.shell && cfg.accounts.find((x) => x.id === pane.accountId)
      if (!account) return null
      const image = await readClipboardImage({
        readNative: async () => {
          for (const item of await clipboard.read()) {
            const picked = pickImageMime(item.types)
            if (!picked) continue
            const blob = await item.getType(picked[0])
            if (blob instanceof Blob)
              return { data: Buffer.from(await blob.arrayBuffer()), ext: picked[1] }
          }
          return null
        },
        run: (file, args) =>
          new Promise((resolve) =>
            execFile(
              file,
              args,
              { encoding: 'buffer', timeout: 3000, maxBuffer: 64 * 1024 * 1024, windowsHide: true },
              (err, stdout) => resolve(err ? null : stdout)
            )
          ),
        wayland: deps.desktop.wayland
      })
      if (!image) return null
      const file = await saveClipboardImage(
        image,
        path.join(app.getPath('temp'), 'wraithgrid-paste')
      )
      return imagePasteText(account.cli, file)
    },
    null
  )

  // ---- Mods ------------------------------------------------------------------------

  /** What each account's claude last listed; a toggle must name a row from here. */
  const listedMods = new Map<string, ModInfo[]>()
  /** The marketplaces each account's claude last listed: mod links, and what an install adds. */
  const marketplaces = new Map<string, Marketplace[]>()
  const MODS_PARALLEL = 4

  /** The claude binary as a runner, or the reason there is none. */
  const modRunner = async (): Promise<
    { ok: true; run: ReturnType<typeof claudeRunner> } | { ok: false; error: string }
  > => {
    await deps.envReady
    const resolved = await resolveClaudePath(store.get().claudePath, homeDir)
    if (!resolved.path) return fail('claude was not found on PATH. Set its path in Settings.')
    return { ok: true, run: claudeRunner(resolved.path) }
  }
  const accountEnv = (configDir: string): Record<string, string> =>
    buildPaneEnv({ baseEnv: process.env, shell: false, cli: 'claude', configDir, homeDir })
  /** Links are an extra: an account whose claude cannot list marketplaces still lists its mods. */
  const readMarketplaces = async (
    run: ReturnType<typeof claudeRunner>,
    acc: Config['accounts'][number]
  ): Promise<Marketplace[]> => {
    const found = await listMarketplaces(run, accountEnv(acc.configDir), homeDir).catch(() => [])
    marketplaces.set(acc.id, found)
    return found
  }

  handle(
    IPC.modsList,
    modsListArgs,
    async (): Promise<AccountMods[]> => {
      const accounts = store.get().accounts.filter((x) => x.cli === 'claude')
      const runner = await modRunner()
      if (!runner.ok) return accounts.map((x) => ({ accountId: x.id, ...runner }))
      const out: AccountMods[] = []
      for (let i = 0; i < accounts.length; i += MODS_PARALLEL) {
        const batch = accounts
          .slice(i, i + MODS_PARALLEL)
          .map(async (acc): Promise<AccountMods> => {
            try {
              const env = accountEnv(acc.configDir)
              const [markets, plain] = await Promise.all([
                readMarketplaces(runner.run, acc),
                listMods(runner.run, env, homeDir)
              ])
              const mods = withModLinks(plain, markets)
              listedMods.set(acc.id, mods)
              return { accountId: acc.id, ok: true, mods }
            } catch (err) {
              listedMods.delete(acc.id)
              return { accountId: acc.id, ok: false, error: (err as Error).message }
            }
          })
        out.push(...(await Promise.all(batch)))
      }
      return out
    },
    []
  )

  handle(
    IPC.modsSetEnabled,
    modsSetEnabledArgs,
    async (a): Promise<SimpleResult> => {
      const account = store.get().accounts.find((x) => x.id === a.accountId && x.cli === 'claude')
      const mod = listedMods
        .get(a.accountId)
        ?.find((m) => m.id === a.id && m.scope === a.scope && m.projectPath === a.projectPath)
      if (!account || !mod) return fail('That mod is no longer listed. Refresh the list.')
      const args = modToggleArgs(mod, a.enabled)
      if (!args) return fail('That mod cannot be changed from here.')
      const runner = await modRunner()
      if (!runner.ok) return runner
      // A project-scoped mod is switched from its own project folder, as claude lists it.
      let cwd = homeDir
      if (mod.projectPath) {
        try {
          if ((await stat(mod.projectPath)).isDirectory()) cwd = mod.projectPath
        } catch {
          return fail(`Project folder not found: ${contractHome(mod.projectPath, homeDir)}`)
        }
      }
      try {
        await runner.run(args, { env: accountEnv(account.configDir), cwd })
      } catch (err) {
        return fail((err as Error).message)
      }
      log(`${a.enabled ? 'enabled' : 'disabled'} mod ${mod.id} for ${account.name}`)
      return { ok: true }
    },
    fail('Could not change the mod')
  )

  /** The ids the last catalog offered; an install must name one of them or a listed mod. */
  let offeredMods = new Set<string>()
  /** The same for the community list, with the repository each mod's marketplace comes from. */
  let community: CommunityMods = { mods: [], marketplaces: [] }
  const claudeAccounts = (): Config['accounts'] =>
    store.get().accounts.filter((x) => x.cli === 'claude')

  handle(
    IPC.modsCatalog,
    modsCatalogArgs,
    async (): Promise<ModCatalogResult> => {
      const accounts = claudeAccounts()
      if (accounts.length === 0) return fail('No claude account yet.')
      const runner = await modRunner()
      if (!runner.ok) return runner
      // Every account's marketplaces, merged: an install adds the marketplace where missing.
      const lists: CatalogMod[][] = []
      let error = ''
      for (let i = 0; i < accounts.length; i += MODS_PARALLEL) {
        const batch = accounts.slice(i, i + MODS_PARALLEL).map(async (account) => {
          try {
            const markets = await readMarketplaces(runner.run, account)
            return await listModCatalog(runner.run, accountEnv(account.configDir), homeDir, markets)
          } catch (err) {
            error ||= (err as Error).message
            return null
          }
        })
        for (const list of await Promise.all(batch)) if (list) lists.push(list)
      }
      if (lists.length === 0) return fail(error)
      const mods = mergeCatalogs(lists)
      offeredMods = new Set(mods.map((m) => m.id))
      return { ok: true, mods }
    },
    fail('Could not read the mod catalog')
  )

  handle(
    IPC.modsCommunity,
    modsCommunityArgs,
    async (): Promise<ModCatalogResult> => {
      try {
        community = await deps.community.read()
        return { ok: true, mods: community.mods }
      } catch (err) {
        return fail((err as Error).message)
      }
    },
    fail('Could not read claudemod.com')
  )

  handle(
    IPC.modsInstall,
    modsInstallArgs,
    async (a): Promise<ModInstallResult> => {
      const args = modInstallArgs(a.id)
      const has = (accountId: string): boolean =>
        listedMods.get(accountId)?.some((m) => m.id === a.id && m.scope === 'user') ?? false
      const accounts = claudeAccounts()
      const offered = offeredMods.has(a.id) || community.mods.some((m) => m.id === a.id && !m.clone)
      if (!args || !(offered || accounts.some((x) => has(x.id))))
        return fail('That mod is no longer offered. Refresh the list.')
      const runner = await modRunner()
      if (!runner.ok) return runner
      const market = marketplaceOf(a.id)
      // A marketplace an account already has wins over the community list's one of that name.
      const source = [...[...marketplaces.values()].flat(), ...community.marketplaces].find(
        (m) => m.name === market && m.add
      )
      const addArgs = source?.add ? marketplaceAddArgs(source.add) : null
      const failed: { account: string; error: string }[] = []
      // One account at a time: accounts that share ~/.claude write the same plugin files.
      for (const account of accounts.filter((x) => !has(x.id))) {
        const opts = {
          env: accountEnv(account.configDir),
          cwd: homeDir,
          timeoutMs: INSTALL_TIMEOUT_MS
        }
        try {
          const known = marketplaces.get(account.id)
          if (addArgs && known && !known.some((m) => m.name === market)) {
            await runner.run(addArgs, opts)
            marketplaces.set(account.id, [...known, source!])
            log(`added marketplace ${market} for ${account.name}`)
          }
          await runner.run(args, opts)
          log(`installed mod ${a.id} for ${account.name}`)
        } catch (err) {
          failed.push({ account: account.name, error: (err as Error).message })
        }
      }
      return { ok: true, failed }
    },
    fail('Could not install the mod')
  )

  /** Runs `args` for each account in turn, collecting the ones claude refused. */
  const forEachAccount = async (
    accounts: Config['accounts'],
    argsFor: (account: Config['accounts'][number]) => { args: string[]; cwd?: string } | null,
    what: string
  ): Promise<ModInstallResult> => {
    const runner = await modRunner()
    if (!runner.ok) return runner
    const failed: { account: string; error: string }[] = []
    // One account at a time: accounts that share ~/.claude write the same plugin files.
    for (const account of accounts) {
      const step = argsFor(account)
      if (!step) continue
      try {
        await runner.run(step.args, {
          env: accountEnv(account.configDir),
          cwd: step.cwd ?? homeDir,
          timeoutMs: INSTALL_TIMEOUT_MS
        })
        log(`${what} for ${account.name}`)
      } catch (err) {
        failed.push({ account: account.name, error: (err as Error).message })
      }
    }
    return { ok: true, failed }
  }

  handle(
    IPC.modsChange,
    modsChangeArgs,
    async (a): Promise<ModInstallResult> => {
      // Only rows the last list showed: a project-scoped mod changes from its own folder.
      const rowFor = (accountId: string): ModInfo | undefined =>
        listedMods.get(accountId)?.find((m) => m.id === a.id)
      const accounts = claudeAccounts().filter((x) => rowFor(x.id))
      if (accounts.length === 0) return fail('That mod is no longer listed. Refresh the list.')
      return forEachAccount(
        accounts,
        (account) => {
          const row = rowFor(account.id)!
          const args = modChangeArgs(row, a.change)
          return args ? { args, cwd: row.projectPath ?? homeDir } : null
        },
        `${a.change === 'uninstall' ? 'uninstalled' : 'updated'} mod ${a.id}`
      )
    },
    fail('Could not change the mod')
  )

  handle(
    IPC.modsMarketplaces,
    modsMarketplacesArgs,
    async (): Promise<MarketplacesResult> => {
      const accounts = claudeAccounts()
      const runner = await modRunner()
      if (!runner.ok) return runner
      const lists = await Promise.all(accounts.map((acc) => readMarketplaces(runner.run, acc)))
      const merged = new Map<string, MarketplaceInfo>()
      for (const m of lists.flat()) {
        const had = merged.get(m.name)
        merged.set(m.name, {
          name: m.name,
          url: had?.url ?? m.url,
          accounts: (had?.accounts ?? 0) + 1
        })
      }
      return { ok: true, marketplaces: [...merged.values()], total: accounts.length }
    },
    fail('Could not list the marketplaces')
  )

  handle(
    IPC.modsMarketplaceAdd,
    modsMarketplaceAddArgs,
    async (a): Promise<ModInstallResult> => {
      const source = a.source.trim()
      const args = marketplaceAddArgs(source)
      if (!args) return fail('Give a GitHub repository (owner/repo) or an https address.')
      return forEachAccount(claudeAccounts(), () => ({ args }), `added marketplace ${source}`)
    },
    fail('Could not add the marketplace')
  )

  handle(
    IPC.modsMarketplaceRemove,
    modsMarketplaceRemoveArgs,
    async (a): Promise<ModInstallResult> => {
      const args = marketplaceRemoveArgs(a.name)
      if (!args) return fail('Not a marketplace name.')
      const has = (id: string): boolean =>
        marketplaces.get(id)?.some((m) => m.name === a.name) ?? false
      const accounts = claudeAccounts().filter((x) => has(x.id))
      if (accounts.length === 0) return fail('No account has that marketplace. Refresh the list.')
      const r = await forEachAccount(accounts, () => ({ args }), `removed marketplace ${a.name}`)
      for (const x of accounts)
        marketplaces.set(
          x.id,
          (marketplaces.get(x.id) ?? []).filter((m) => m.name !== a.name)
        )
      return r
    },
    fail('Could not remove the marketplace')
  )

  handle(
    IPC.modsClone,
    modsInstallArgs,
    async (a): Promise<ModCloneResult> => {
      // Only a repository the last community list offered, into a folder named by its mod.
      const mod = community.mods.find((m) => m.id === a.id && m.clone)
      if (!mod?.clone || !GITHUB_REPO.test(mod.clone) || !MARKETPLACE_NAME.test(mod.name))
        return fail('That mod is no longer offered. Refresh the list.')
      const root = path.join(homeDir, '.wraithgrid', 'mods')
      const dir = path.join(root, mod.name)
      if (!isStrictlyInside(dir, root)) return fail('Not a safe folder name.')
      try {
        await stat(dir)
        return fail(`${contractHome(dir, homeDir)} already exists.`)
      } catch {
        // Not there yet: clone it.
      }
      await mkdir(root, { recursive: true })
      await deps.envReady
      try {
        await deps.git(
          ['clone', '--depth', '1', '--', `https://github.com/${mod.clone}.git`, dir],
          root,
          { slow: true }
        )
      } catch (err) {
        const e = err as { stderr?: string; message?: string }
        return fail(lastLine(e.stderr || e.message || '') ?? 'git clone failed')
      }
      log(`downloaded mod ${mod.name} from ${mod.clone}`)
      return { ok: true, dir: contractHome(dir, homeDir) }
    },
    fail('Could not download the mod')
  )

  handle(
    IPC.modsPull,
    modsPullArgs,
    async (a): Promise<ModPullResult> => {
      // Only a clone Download made: a folder of the user's own is theirs to update.
      if (!MARKETPLACE_NAME.test(a.name)) return fail('Not a mod name.')
      const root = path.join(homeDir, '.wraithgrid', 'mods')
      const dir = path.join(root, a.name)
      if (!isStrictlyInside(dir, root)) return fail('Not a safe folder name.')
      try {
        await stat(path.join(dir, '.git'))
      } catch {
        return fail(`${contractHome(dir, homeDir)} is not a downloaded mod.`)
      }
      await deps.envReady
      try {
        const before = await deps.git(['rev-parse', 'HEAD'], dir)
        await deps.git(['pull', '--ff-only'], dir, { slow: true })
        const after = await deps.git(['rev-parse', 'HEAD'], dir)
        if (before.trim() !== after.trim()) log(`updated mod ${a.name}`)
        return { ok: true, changed: before.trim() !== after.trim() }
      } catch (err) {
        const e = err as { stderr?: string; message?: string }
        return fail(lastLine(e.stderr || e.message || '') ?? 'git pull failed')
      }
    },
    fail('Could not update the mod')
  )

  // ---- MCP servers (#172) ---------------------------------------------------------------

  /** Each CLI's binary as this config resolves it; a missing one says so on the run. */
  const mcpRun: McpRunner = async (cli, args, opts) => {
    await deps.envReady
    const cfg = store.get()
    let file: string | null
    if (cli === 'claude') file = (await resolveClaudePath(cfg.claudePath, homeDir)).path
    else {
      const custom = (cfg.settings.cliPaths[cli as AgentCli] ?? '').trim()
      file = custom
        ? resolveUserPath(custom, homeDir)
        : await findOnPath(AGENT_CLI_BIN[cli as AgentCli] ?? cli, process.env)
    }
    if (!file) throw new Error(`${cli} was not found on PATH. Set its path in Settings.`)
    return claudeRunner(file)(args, opts)
  }
  const mcp = createMcp({
    accounts: () => store.get().accounts,
    run: mcpRun,
    envFor: (acc) =>
      buildPaneEnv({
        baseEnv: process.env,
        shell: false,
        cli: acc.cli,
        configDir: acc.configDir,
        homeDir
      }),
    homeDir,
    log,
    listTimeoutMs: () => store.get().settings.prefs.mcpTimeout * 1000
  })

  /** A project's folder from the config: its own, else the one folder all its chats use. */
  const projectDir = async (
    wsId: string
  ): Promise<{ ok: true; dir: string; account: string } | { ok: false; error: string }> => {
    const cfg = store.get()
    const ws = cfg.workspaces.find((w) => w.id === wsId)
    if (!ws) return fail('That project is no longer here.')
    if (ws.machineId)
      return fail('MCP servers of a project on another machine are not managed here yet.')
    const cwds = [...new Set([...ws.panes, ...ws.history.map((h) => h.pane)].map((p) => p.cwd))]
    const folder = ws.folder.trim() || (cwds.length === 1 ? cwds[0]! : '')
    if (!folder) return fail('This project has no folder yet.')
    const dir = resolveUserPath(folder, homeDir)
    try {
      if (!(await stat(dir)).isDirectory()) throw new Error('not a folder')
    } catch {
      return fail(`Project folder not found: ${folder}`)
    }
    const acc = projectAccount(cfg.accounts, ws.accountId)
    if (!acc) return fail('No claude account yet.')
    return { ok: true, dir, account: acc.id }
  }

  handle(IPC.mcpList, mcpListArgs, () => mcp.list(), [])
  handle(
    IPC.mcpAdd,
    mcpAddArgs,
    async (a) => {
      const checked = checkMcpServer(a.server)
      if (!checked.ok) return checked
      return mcp.add(checked.server, a.accountIds)
    },
    fail('Could not add the server')
  )
  handle(
    IPC.mcpRemove,
    mcpRemoveArgs,
    (a) => mcp.remove(a.accountId, a.name),
    fail('Could not remove the server')
  )
  handle(
    IPC.mcpSetEnabled,
    mcpSetEnabledArgs,
    (a) => mcp.setEnabled(a.accountId, a.name, a.enabled),
    fail('Could not switch the server')
  )
  handle(
    IPC.mcpProject,
    mcpProjectArgs,
    async (a): Promise<ProjectMcpResult> => {
      const p = await projectDir(a.workspaceId)
      if (!p.ok) return p
      try {
        return { ok: true, accountId: p.account, servers: await mcp.project(p.account, p.dir) }
      } catch (err) {
        return fail((err as Error).message)
      }
    },
    fail("Could not list the project's servers")
  )
  handle(
    IPC.mcpProjectAdd,
    mcpProjectAddArgs,
    async (a): Promise<SimpleResult> => {
      const checked = checkMcpServer(a.server)
      if (!checked.ok) return checked
      const p = await projectDir(a.workspaceId)
      if (!p.ok) return p
      return mcp.addProject(checked.server, p.account, p.dir)
    },
    fail('Could not add the server')
  )
  handle(
    IPC.mcpProjectRemove,
    mcpProjectRemoveArgs,
    async (a): Promise<SimpleResult> => {
      const p = await projectDir(a.workspaceId)
      if (!p.ok) return p
      return mcp.removeProject(p.dir, a.name)
    },
    fail('Could not remove the server')
  )

  // ---- Pane notifications ----------------------------------------------------------

  listen(IPC.notifyPane, notifyPaneArgs, (a) => {
    if (paneCwd(a.paneId)) deps.notifyPane(a.paneId, a.title, a.body)
  })
  listen(IPC.notifyApp, notifyAppArgs, (a) => deps.notifyApp?.(a.kind, a.title, a.body))
  listen(IPC.livePoll, livePollArgs, (a) => deps.livePoll?.(a.reason))

  // ---- App info --------------------------------------------------------------------

  ipcMain.handle(IPC.appTakeLink, (e): string | null =>
    trusted(e) ? (deps.takeLink?.() ?? null) : null
  )

  ipcMain.handle(IPC.appInfo, (e): AppInfo | null =>
    trusted(e)
      ? {
          homeDir,
          platform: process.platform,
          configPath: contractHome(store.file, homeDir),
          version: app.getVersion(),
          chrome: deps.desktop.chrome,
          desktop: deps.desktop.desktop
        }
      : null
  )

  // ---- Read aloud ------------------------------------------------------------------
  // Chromium has voices of its own on every OS, so this build has no OS speech fallback.

  handle(
    IPC.voiceSpeak,
    voiceSpeakArgs,
    (): SpeakResult => ({
      ok: false,
      code: 'unavailable',
      error: 'No speech voice on this computer'
    }),
    { ok: false, error: 'Invalid request' } as SpeakResult
  )
  handle(IPC.voiceStopSpeaking, voiceStopSpeakingArgs, () => ({ ok: true }) as const, {
    ok: true
  } as const)

  // ---- Machines (H5) -----------------------------------------------------------------

  ipcMain.handle(IPC.machineSshHosts, async (e): Promise<string[]> => {
    if (!trusted(e)) return []
    try {
      return sshConfigHosts(await readFile(path.join(homeDir, '.ssh', 'config'), 'utf8'))
    } catch {
      return []
    }
  })
  handle(
    IPC.machineTest,
    machineTestArgs,
    (a) => ptys.probe({ id: 'probe', name: a.name, sshHost: a.sshHost }),
    fail('Invalid machine')
  )

  // ---- wraithgrid new|split (H6): the host relays them; the window owns the layout --

  const pendingCli = new Map<number, (r: CliActionResult) => void>()
  let nextCliId = 1
  listen(IPC.cliResult, cliResultArgs, (a) => {
    const done = pendingCli.get(a.id)
    pendingCli.delete(a.id)
    done?.(a.result)
  })

  return {
    async flushChats() {
      const win = deps.getWindow()
      if (win && !win.isDestroyed()) {
        // Its saves arrive before its answer: one channel order per sender.
        await new Promise<void>((resolve) => {
          const timer = setTimeout(done, 1500)
          function done(): void {
            clearTimeout(timer)
            chatFlushed = null
            resolve()
          }
          chatFlushed = done
          win.webContents.send(IPC.chatFlush)
        })
      }
      await Promise.allSettled([...chatWrites])
    },
    async runCliAction(raw) {
      const parsed = cliActionSchema.safeParse(raw)
      if (!parsed.success) return fail('Invalid command')
      const action = parsed.data
      if (action.kind !== 'sent' && action.cwd) {
        try {
          if (!(await stat(resolveUserPath(action.cwd, homeDir))).isDirectory())
            return fail(`Not a folder: ${action.cwd}`)
        } catch {
          return fail(`Folder not found: ${action.cwd}`)
        }
      }
      const win = deps.getWindow()
      if (!win || win.isDestroyed())
        return fail('The Wraithgrid window is closed. Open it to add panes.')
      const id = nextCliId++
      return new Promise((resolve) => {
        const timer = setTimeout(() => {
          pendingCli.delete(id)
          resolve(fail('The Wraithgrid window did not answer.'))
        }, 20_000)
        pendingCli.set(id, (r) => {
          clearTimeout(timer)
          resolve(r)
        })
        win.webContents.send(IPC.cliAction, { id, action })
      })
    }
  }
}
