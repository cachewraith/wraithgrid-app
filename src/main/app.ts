import { execFile } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import {
  app,
  BrowserWindow,
  dialog,
  Menu,
  nativeImage,
  nativeTheme,
  net,
  Notification,
  session,
  shell,
  Tray
} from 'electron'
import { autoUpdater, type ProgressInfo } from 'electron-updater'
import whatsNewMd from '../../docs/WHATS-NEW.md?raw'
import { parseWhatsNew } from '@shared/whats-new'
import trayIconPath from '../../build/icon.png?asset'
import { soonestRun } from '@shared/schedule'
import { IPC } from '@shared/ipc-channels'
import type {
  LoginEvent,
  PreviewEventMessage,
  PtyDataEvent,
  UsageLimitsEvent,
  PtyExitEvent,
  UpdateCheckResult,
  UpdateProgress
} from '@shared/ipc-contract'
import type { ChatEventMessage } from '@shared/chat'
import { ChatSessions } from './chat/sessions'
import { Checkpoints } from './chat/checkpoints'
import { forceKillTree, spawnChatChild } from './chat/spawn'
import { Logins } from './login'
import { DevServers } from './preview'
import { isLocalUrl, PREVIEW_PARTITION, type PreviewRequestFailure } from '@shared/preview'
import type { GitRunner } from './git'
import {
  ownerPaneId,
  resolveTheme,
  type CloseMode,
  type Machine,
  type ThemeName
} from '@shared/types'
import { ConfigStore } from './config-store'
import { machineOfPane, registerIpc, withHeadline, type IpcHandle } from './ipc'
import { linkFromArgs, validLink } from './links'
import { PaneRouter } from './pane-router'
import { prepareRemote } from './remote-bin'
import { remotePlan } from './remote-plan'
import { openSshLink, runSsh, sshArgs, type SshLink } from './ssh'
import { configFilePath, resolveUserPath, userDataDir } from './paths'
import { UsageStore } from './usage-store'
import { POLL_MS as USAGE_POLL_MS, UsagePoller } from './usage-poll'
import { activityInterval, activityPaused } from '@shared/background-activity'
import {
  detectDesktop,
  extraBinDirs,
  loginShellPath,
  MAC_TRAFFIC_LIGHTS,
  mergePath,
  minimumWindowSize,
  titleBarOverlayFor
} from './platform'
import { hostPaths } from '../host/paths'
import { connectSocket, hostBinary, startHostProcess } from './host-start'
import { PaneHost, type MismatchChoice } from './pane-host'
import { CommunityCatalog } from './mod-community'
import { UpdateChecker } from './update-check'
import { UpdateInstaller } from './update-install'
import { LIVE_TICK_MS, liveDue, type LiveTrigger } from '@shared/live-alerts'
import { ReleaseNotesStore } from './release-notes'

app.setPath('userData', userDataDir(app.getPath('appData'), process.env))

// Windows only shows toasts for an app with an AppUserModelID (matches electron-builder appId).
if (process.platform === 'win32') app.setAppUserModelId('dev.cachewraith.wraithgrid')

// Two instances would overwrite each other's config; focus the first one instead.
if (!app.requestSingleInstanceLock()) {
  app.exit(0)
}

const homeDir = os.homedir()
const store = new ConfigStore(configFilePath(app.getPath('userData')))
const desktop = detectDesktop(process.platform, process.env)
let mainWindow: BrowserWindow | null = null

// A launcher-started session (Hyprland exec, a .desktop file, the Start menu) often lacks
// the PATH a login shell sets up, so claude and the tools it runs would not be found.
// Started from a terminal (TERM set), PATH is already right and this is skipped.
const envReady: Promise<void> = (async () => {
  const shellPath =
    process.platform !== 'win32' && !process.env.TERM ? await loginShellPath(process.env) : null
  process.env.PATH = mergePath(
    path.delimiter,
    shellPath ?? undefined,
    process.env.PATH,
    extraBinDirs(process.platform, homeDir, process.env).join(path.delimiter)
  )
})()

function send(
  channel: string,
  payload?:
    | PtyDataEvent
    | PtyExitEvent
    | UpdateProgress
    | UpdateCheckResult
    | ChatEventMessage
    | UsageLimitsEvent
    | LoginEvent
    | PreviewEventMessage
    | PreviewRequestFailure
    | string
): void {
  const wc = mainWindow?.webContents
  if (wc && !wc.isDestroyed()) wc.send(channel, payload)
}

// What chat turns used and each account's plan limits, as the chat events pass by.
const usage = new UsageStore({
  file: path.join(app.getPath('userData'), 'usage.json'),
  owner: (id) => {
    // A side chat's turns count for its chat's account and project.
    const paneId = ownerPaneId(id)
    for (const w of store.get().workspaces) {
      const p = w.panes.find((x) => x.id === paneId)
      if (p) return { accountId: p.accountId, workspaceId: w.id, title: p.title }
    }
    return null
  },
  keepDays: () => store.get().settings.prefs.usageKeepDays
})
void usage.load()

// Live limits (claude accounts): polled while the window is open, saved and pushed to it.
const usagePoll = new UsagePoller({
  accounts: () => store.get().accounts,
  configDir: (a) => resolveUserPath(a.configDir, homeDir),
  readFile: (f) => readFile(f, 'utf8'),
  fetch: (url, init) => fetch(url, init),
  onLimits: (accountId, limits) => {
    usage.setLimits(accountId, limits)
    send(IPC.usageLimits, { accountId, limits })
  }
})

// Git checkpoints to rewind a chat turn (#170); a turn's end is saved before it is told.
const checkpoints = new Checkpoints()
// Chat panes' headless CLIs (ADR 0002) run here, not in the host: they stop on quit.
const chats = new ChatSessions({
  spawn: spawnChatChild,
  emit: (paneId, event) => {
    if (event.t === 'turnEnd') void checkpoints.turnEnded(paneId)
    usage.onChatEvent(paneId, event)
    send(IPC.chatEvent, { paneId, event })
  },
  forceKill: forceKillTree
})

// Preview panes' dev servers (#74): over pipes in the project folder; stopped on quit.
const devServers = new DevServers({
  spawn: spawnChatChild,
  emit: (paneId, event) => send(IPC.previewEvent, { paneId, event }),
  forceKill: forceKillTree
})

// Sign-in dialogs: claude's own `auth login` over pipes; stopped on quit like chats.
const logins = new Logins({
  spawn: spawnChatChild,
  run: (l, stderr) =>
    new Promise((resolve) => {
      const args = typeof l.args === 'string' ? [l.args] : l.args
      execFile(
        l.file,
        args,
        {
          cwd: l.cwd,
          env: l.env,
          timeout: 15_000,
          windowsHide: true,
          windowsVerbatimArguments: typeof l.args === 'string'
        },
        (_err, stdout, err) =>
          resolve(stderr ? `${String(stdout)}\n${String(err)}` : String(stdout))
      )
    }),
  emit: (e) => send(IPC.loginEvent, e)
})

// ---- Background pty host (ADR 0001): panes live there, so they can outlive this process.

const uid = process.getuid?.() ?? -1
const hostFiles = hostPaths({
  platform: process.platform,
  env: process.env,
  userData: app.getPath('userData'),
  tmpDir: os.tmpdir(),
  uid,
  userName: os.userInfo().username
})

/** The background host binary of this build (ADR 0004), or null when it has none. */
const rustHostBin = hostBinary(__dirname, process.platform)

/** A static Rust host this build can copy to a Linux machine (scripts/build-remote-hosts.sh). */
async function remoteHostBinary(target: string): Promise<Buffer | null> {
  const name = `wraithgrid-host-${target}`
  const file = app.isPackaged
    ? path.join(process.resourcesPath, 'remote', name)
    : path.join(__dirname, '../../host-rs/target/remote', name)
  return readFile(file).catch(() => null)
}

/** Starts the host detached: the Rust `wraithgrid-host` of this build (ADR 0004). */
async function startHost(): Promise<void> {
  await envReady
  await startHostProcess({
    paths: hostFiles,
    appVersion: app.getVersion(),
    bin: rustHostBin,
    cwd: homeDir,
    env: process.env,
    uid
  })
}

/** A host from another Wraithgrid version still runs agents: restart them, or leave them. */
async function askMismatch(info: { appVersion: string; live: number }): Promise<MismatchChoice> {
  const { response } = await dialog.showMessageBox({
    type: 'question',
    message: `${info.live} agent${info.live === 1 ? ' is' : 's are'} running in an older background host`,
    detail: `They were started by Wraithgrid ${info.appVersion}. Restart them now to see them here (panes that had a conversation continue it), or keep them running and quit this window.`,
    buttons: ['Restart them now', 'Keep them running'],
    defaultId: 0,
    cancelId: 1
  })
  return response === 0 ? 'restart' : 'keep'
}

let ipcHandle: IpcHandle | null = null
const ptys = new PaneHost({
  connect: () => connectSocket(hostFiles.socket),
  start: startHost,
  readToken: async () => (await readFile(hostFiles.token, 'utf8')).trim(),
  appVersion: app.getVersion(),
  onData: (paneId, data, replay) => send(IPC.ptyData, { paneId, data, replay }),
  onExit: (e) => send(IPC.ptyExit, e),
  onMismatch: askMismatch,
  onGuiAction: (action) =>
    ipcHandle
      ? ipcHandle.runCliAction(action)
      : Promise.resolve({ ok: false, error: 'Wraithgrid is still starting.' }),
  log: (msg) => console.warn(`[wraithgrid] host: ${msg}`)
})

/**
 * A machine's host, over `ssh … wraithgrid host-stdio` (H5), or over the Rust host's bridge
 * copied there when the Rust host is on (ADR 0004 phase 5). WRAITHGRID_SSH: tests' stand-in.
 */
function remoteHost(m: Machine): PaneHost {
  let link: SshLink | null = null
  /** The Rust bridge's ssh command, once the machine has it. */
  let bridge: string[] | null = null
  const log = (msg: string): void => console.warn(`[wraithgrid] ${m.name}: ${msg}`)
  return new PaneHost({
    connect: async () => {
      const ssh = process.env.WRAITHGRID_SSH || 'ssh'
      if (!bridge) {
        bridge = await prepareRemote({
          version: app.getVersion(),
          run: (command, input) => runSsh(ssh, sshArgs(m.sshHost, [command]), input),
          binary: remoteHostBinary,
          log
        }).catch((err: Error) => (log(`preparing the Rust host: ${err.message}`), null))
      }
      link = await openSshLink(ssh, sshArgs(m.sshHost, bridge ?? undefined))
      return link.stream
    },
    plan: (spec) => (bridge ? { ...remotePlan(spec) } : null),
    // Nothing to start from here: the remote end starts its own host.
    start: () => {
      const why = link?.stderr()
      return Promise.reject(
        new Error(
          `Could not reach ${m.name} (${m.sshHost})${why ? `: ${why}` : ''}. It needs ssh with a key or agent${bridge ? '' : ', and Wraithgrid installed there with wraithgrid on PATH'}.`
        )
      )
    },
    readToken: async () => '', // host-stdio puts in the remote host's token
    appVersion: app.getVersion(),
    onData: (paneId, data, replay) => send(IPC.ptyData, { paneId, data, replay }),
    onExit: (e) => send(IPC.ptyExit, e),
    onMismatch: askMismatch,
    lostMessage: `Disconnected from ${m.name}. Restart to reconnect; the agent may still be running there.`,
    helloTimeoutMs: 30_000,
    log
  })
}

const router = new PaneRouter({
  local: ptys,
  remote: remoteHost,
  machine: (id) => store.get().machines.find((m) => m.id === id),
  machineOf: (paneId) => machineOfPane(store.get(), paneId)
})

/** The theme being drawn right now; `system` follows the OS. */
const currentTheme = (): ThemeName =>
  resolveTheme(store.get().settings.theme, nativeTheme.shouldUseDarkColors)

/** `hidden`: a scheduled job is due while the window was closed to the tray (#77). */
function createWindow(hidden = false): void {
  const theme = currentTheme()
  const min = minimumWindowSize(desktop.chrome)
  const win = new BrowserWindow({
    width: 1440,
    height: 900,
    minWidth: min.width,
    minHeight: min.height,
    // Windows keeps its native caption buttons (and snap layouts) over our title bar;
    // macOS keeps its traffic lights, inset into it.
    ...(desktop.chrome === 'overlay'
      ? { titleBarStyle: 'hidden' as const, titleBarOverlay: titleBarOverlayFor(theme) }
      : desktop.chrome === 'mac'
        ? { titleBarStyle: 'hidden' as const, trafficLightPosition: MAC_TRAFFIC_LIGHTS }
        : { frame: false }),
    show: false,
    title: 'Wraithgrid',
    backgroundColor: theme === 'light' ? '#ffffff' : '#1c1c1c',
    webPreferences: {
      preload: path.join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      spellcheck: false,
      // Web preview panes (#74); main locks every one down in will-attach-webview.
      webviewTag: true
    }
  })
  mainWindow = win
  // Only while someone can see it: no polling with the window closed (agents kept running).
  usagePoll.start(
    () => activityInterval(store.get().settings.prefs.activity, USAGE_POLL_MS),
    () => activityPaused(store.get().settings.prefs.activity, !win.isVisible() || win.isMinimized())
  )

  win.once('ready-to-show', () => {
    if (!hidden) win.show()
  })

  // A crashed renderer only loses its screens: the panes live in the host, and the reloaded
  // window reattaches them with their screens.
  win.webContents.on('render-process-gone', (_e, details) => {
    if (cleaning || details.reason === 'clean-exit') return
    console.warn(`[wraithgrid] renderer gone (${details.reason}); reattaching panes`)
    if (!win.isDestroyed()) win.webContents.reload()
  })

  // Close button, window manager close, Alt+F4: the user decides what happens to agents.
  win.on('close', (e) => {
    if (quitIntent || hidingToTray) return
    e.preventDefault()
    void chooseOnClose().then((choice) => {
      if (choice === 'cancel') return
      // The window goes without unloading: its chat views are saved first (#136).
      if (choice === 'keep')
        void (ipcHandle?.flushChats() ?? Promise.resolve()).then(() => {
          if (!win.isDestroyed()) keepInTray(win)
        })
      else {
        quitIntent = 'stop'
        app.quit()
      }
    })
  })

  win.on('closed', () => {
    if (mainWindow === win) {
      mainWindow = null
      usagePoll.stop()
    }
  })

  if (!app.isPackaged && process.env.ELECTRON_RENDERER_URL) {
    void win.loadURL(process.env.ELECTRON_RENDERER_URL)
  } else {
    void win.loadFile(path.join(__dirname, '../renderer/index.html'))
  }
  if (!app.isPackaged) {
    // Surface renderer errors (CSP violations, exceptions) in the dev terminal.
    win.webContents.on('console-message', (e) => {
      if (e.level === 'error' || e.level === 'warning')
        console.warn(`[renderer:${e.level}] ${e.message}`)
    })
    if (process.platform !== 'darwin') win.setIcon(path.join(__dirname, '../../build/icon.png'))
  }
  if (process.env.WRAITHGRID_DEVTOOLS === '1') win.webContents.openDevTools({ mode: 'detach' })
}

function hardenSessions(): void {
  const allowed = new Set(['clipboard-read', 'clipboard-sanitized-write'])
  session.defaultSession.setPermissionRequestHandler((_wc, permission, cb) =>
    cb(allowed.has(permission))
  )
  session.defaultSession.setPermissionCheckHandler((_wc, permission) => allowed.has(permission))

  // The web preview's own session (#74): it may ask for nothing.
  const preview = session.fromPartition(PREVIEW_PARTITION)
  preview.setPermissionRequestHandler((_wc, _permission, cb) => cb(false))
  preview.setPermissionCheckHandler(() => false)
  // Failed requests for "Attach to chat": HTTP errors and network errors (not cancellations).
  const failed = (
    d: { webContentsId?: number; method: string; url: string },
    result: string
  ): void => {
    if (d.webContentsId)
      send(IPC.previewRequestFailed, {
        webContentsId: d.webContentsId,
        method: d.method,
        url: d.url,
        result
      })
  }
  preview.webRequest.onCompleted((d) => {
    if (d.statusCode >= 400) failed(d, String(d.statusCode))
  })
  preview.webRequest.onErrorOccurred((d) => {
    if (d.error !== 'net::ERR_ABORTED') failed(d, d.error)
  })

  app.on('web-contents-created', (_e, contents) => {
    const external = (url: string): void => {
      if (/^https?:\/\//i.test(url)) void shell.openExternal(url)
    }
    // A preview moves around its local site; anything else opens in the system browser.
    if (contents.getType() === 'webview') {
      const stay = (e: Electron.Event, url: string): void => {
        if (isLocalUrl(url)) return
        e.preventDefault()
        external(url)
      }
      contents.on('will-navigate', stay)
      contents.on('will-redirect', stay)
      contents.setWindowOpenHandler(({ url }) => {
        external(url)
        return { action: 'deny' }
      })
      return
    }
    // Only a sandboxed page from this computer, in the preview's own session, with no preload.
    contents.on('will-attach-webview', (e, prefs, params) => {
      delete prefs.preload
      prefs.nodeIntegration = false
      prefs.nodeIntegrationInSubFrames = false
      prefs.contextIsolation = true
      prefs.sandbox = true
      prefs.webSecurity = true
      if (params.partition !== PREVIEW_PARTITION || !isLocalUrl(params.src ?? ''))
        e.preventDefault()
    })
    // The app never navigates; links open in the system browser (http/https only).
    contents.on('will-navigate', (e, url) => {
      if (url !== contents.getURL()) e.preventDefault()
    })
    contents.setWindowOpenHandler(({ url }) => {
      if (/^https?:\/\//i.test(url)) void shell.openExternal(url)
      return { action: 'deny' }
    })
  })
}

// ---- Shutdown: agents stop, unless the user chose to keep them -----------------------

type QuitIntent = 'stop' | 'keep'
/** Set once a quit is decided; a quit from code without one follows the setting. */
let quitIntent: QuitIntent | null = null
let cleanedUp = false
let cleaning: Promise<void> | null = null
let hidingToTray = false
let tray: Tray | null = null
let trayTimer: NodeJS.Timeout | null = null

const closeMode = (): CloseMode => store.get().settings.onWindowClose
/** Quits nobody was asked about (code, signals, tests) never keep agents unless set to. */
const silentIntent = (): QuitIntent => (closeMode() === 'keep' ? 'keep' : 'stop')

function cleanup(intent: QuitIntent): Promise<void> {
  cleaning ??= Promise.allSettled([
    ipcHandle?.flushChats(),
    intent === 'keep' ? ptys.detach() : ptys.stopAll(),
    chats.stopAll(),
    logins.stopAll(),
    devServers.stopAll(),
    router.detachRemotes(),
    store.flush(),
    usage.flush()
  ]).then(() => {
    cleanedUp = true
  })
  return cleaning
}

/** Terminal panes still running, plus chats mid-turn (they run in this process, #137). */
const runningAgents = async (): Promise<number> => (await ptys.liveCount()) + chats.busyCount

/** Asks what to do with running agents, unless there are none or the choice is saved. */
async function chooseOnClose(): Promise<QuitIntent | 'cancel'> {
  const live = await runningAgents()
  // No agents, but scheduled jobs: the tray icon stays so they still run (#77).
  if (live === 0) return store.get().schedules.some((j) => j.enabled) ? 'keep' : 'stop'
  const mode = closeMode()
  if (mode !== 'ask') return mode
  const win = mainWindow && !mainWindow.isDestroyed() ? mainWindow : null
  const opts = {
    type: 'question' as const,
    message: `${live} agent${live === 1 ? ' is' : 's are'} running`,
    detail:
      'Keep them running in the background, and Wraithgrid shows them again, screen and all, next time it opens. Or stop them now.',
    buttons: ['Keep running', 'Stop agents and quit', 'Cancel'],
    defaultId: 0,
    cancelId: 2,
    checkboxLabel: 'Remember my choice (Settings → When the window closes)'
  }
  const { response, checkboxChecked } = win
    ? await dialog.showMessageBox(win, opts)
    : await dialog.showMessageBox(opts)
  if (response === 2) return 'cancel'
  const choice: QuitIntent = response === 0 ? 'keep' : 'stop'
  if (checkboxChecked) {
    const cfg = store.get()
    store.set({ ...cfg, settings: { ...cfg.settings, onWindowClose: choice } })
    send(IPC.windowCloseMode, choice)
  }
  return choice
}

/** UI quits (macOS Quit item, tray) ask like the close button does. */
async function requestQuit(): Promise<void> {
  const choice = await chooseOnClose()
  if (choice === 'cancel') return
  quitIntent = choice
  app.quit()
}

/** Closes the window but keeps this process (and its tray icon) while agents run. */
function keepInTray(win: BrowserWindow): void {
  hidingToTray = true
  win.destroy()
  hidingToTray = false
  if (!tray) {
    const size = process.platform === 'darwin' ? 18 : 22
    tray = new Tray(nativeImage.createFromPath(trayIconPath).resize({ width: size, height: size }))
    tray.setToolTip('Wraithgrid: agents running')
    tray.on('click', reopenWindow)
  }
  void refreshTray()
  trayTimer ??= setInterval(() => void refreshTray(), 5000)
}

async function refreshTray(): Promise<void> {
  if (!tray) return
  const live = await runningAgents()
  const jobs = store.get().schedules
  // A scheduled job due soon: wake a window (hidden) to run it (#77).
  const soonest = soonestRun(jobs)
  if (!mainWindow && soonest !== null && soonest <= Date.now() + 10_000) createWindow(true)
  if (live === 0 && !mainWindow && !jobs.some((j) => j.enabled)) {
    // Nothing left to keep running: leave quietly.
    quitIntent = 'stop'
    app.quit()
    return
  }
  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: `${live} agent${live === 1 ? '' : 's'} running`, enabled: false },
      { type: 'separator' },
      { label: 'Open Wraithgrid', click: reopenWindow },
      {
        label: 'Stop all agents and quit',
        click: () => {
          quitIntent = 'stop'
          app.quit()
        }
      },
      {
        label: 'Quit, keep agents running',
        click: () => {
          quitIntent = 'keep'
          app.quit()
        }
      }
    ])
  )
}

function reopenWindow(): void {
  if (trayTimer) clearInterval(trayTimer)
  trayTimer = null
  tray?.destroy()
  tray = null
  if (mainWindow) {
    if (mainWindow.isMinimized()) mainWindow.restore()
    mainWindow.show()
    mainWindow.focus()
  } else createWindow()
}

app.on('before-quit', (e) => {
  if (cleanedUp) return
  e.preventDefault()
  quitIntent ??= silentIntent()
  void cleanup(quitIntent).then(() => app.quit())
})

app.on('window-all-closed', () => {
  if (tray) return
  quitIntent ??= silentIntent()
  void cleanup(quitIntent).then(() => app.quit())
})

for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP'] as const) {
  process.on(signal, () => {
    void cleanup(quitIntent ?? silentIntent()).then(() => app.exit(0))
  })
}

/** A `wraithgrid://` link waiting for the renderer (`app:takeLink`). */
let pendingLink: string | null = linkFromArgs(process.argv)

function deliverLink(link: string | null): void {
  if (!link || !validLink(link)) return
  pendingLink = link
  mainWindow?.webContents.send(IPC.appLink)
}

app.on('second-instance', (_e, argv) => {
  deliverLink(linkFromArgs(argv))
  reopenWindow()
})
// macOS hands links over as an event, at launch and while running.
app.on('open-url', (e, url) => {
  e.preventDefault()
  deliverLink(url)
  if (app.isReady()) reopenWindow()
})

/** A newer version or a server note; clicking brings the window back at its bar or note. */
function showAppNotice(kind: 'update' | 'note', title: string, body: string): void {
  if (!Notification.isSupported()) return
  const n = new Notification({ title, body, icon: path.join(__dirname, '../../build/icon.png') })
  n.on('click', () => {
    if (!mainWindow || mainWindow.isDestroyed()) return
    if (mainWindow.isMinimized()) mainWindow.restore()
    mainWindow.show()
    mainWindow.focus()
    send(IPC.liveReveal, kind)
  })
  n.show()
}

/** A pane finished or wants approval; clicking brings the window back at that pane. */
function showPaneNotice(paneId: string, title: string, body: string): void {
  if (!Notification.isSupported()) return
  const n = new Notification({ title, body, icon: path.join(__dirname, '../../build/icon.png') })
  n.on('click', () => {
    if (!mainWindow || mainWindow.isDestroyed()) return
    if (mainWindow.isMinimized()) mainWindow.restore()
    mainWindow.show()
    mainWindow.focus()
    send(IPC.paneReveal, paneId)
  })
  n.show()
}

/**
 * git without a shell. Optional locks off: status polling must never take index.lock
 * while claude is committing in the same repo. No prompts: a credential ask would hang.
 */
const runGit: GitRunner = (args, cwd, opts) =>
  new Promise((resolve, reject) => {
    execFile(
      'git',
      args,
      {
        cwd,
        timeout: opts?.slow ? 180_000 : 15_000,
        maxBuffer: 8 * 1024 * 1024,
        windowsHide: true,
        env: {
          ...process.env,
          GIT_OPTIONAL_LOCKS: '0',
          GIT_TERMINAL_PROMPT: '0',
          LC_ALL: 'C',
          ...opts?.env
        }
      },
      (err, stdout, stderr) => {
        // Past maxBuffer, `stdout` is what came before: a big diff shows that much (#140).
        if (err) reject(Object.assign(err, { stderr: String(stderr), stdout: String(stdout) }))
        else resolve(String(stdout))
      }
    )
  })

/**
 * GitHub's `gh` for pull requests made in the app (git.ts): no shell, no prompts, no colour.
 * Its output is only parsed for the link, never logged.
 */
const runGh: GitRunner = (args, cwd, opts) =>
  new Promise((resolve, reject) => {
    execFile(
      'gh',
      args,
      {
        cwd,
        timeout: opts?.slow ? 180_000 : 15_000,
        maxBuffer: 1024 * 1024,
        windowsHide: true,
        env: {
          ...process.env,
          GH_PROMPT_DISABLED: '1',
          GH_NO_UPDATE_NOTIFIER: '1',
          GH_SPINNER_DISABLED: '1',
          NO_COLOR: '1',
          GIT_TERMINAL_PROMPT: '0'
        }
      },
      (err, stdout, stderr) => {
        if (err) reject(Object.assign(err, { stderr: String(stderr), stdout: String(stdout) }))
        else resolve(String(stdout))
      }
    )
  })

/**
 * macOS only works with an application menu: without one, Cmd+Q, Cmd+H and Cmd+C/V in text
 * fields do nothing. Kept minimal; there is no Cmd+W item, since that would close the
 * window and every pane with it.
 */
function macMenu(): Menu {
  return Menu.buildFromTemplate([
    {
      label: app.name,
      submenu: [
        { role: 'about' },
        { type: 'separator' },
        { role: 'hide' },
        { role: 'hideOthers' },
        { role: 'unhide' },
        { type: 'separator' },
        { label: `Quit ${app.name}`, accelerator: 'Command+Q', click: () => void requestQuit() }
      ]
    },
    {
      label: 'Edit',
      submenu: [
        { role: 'undo' },
        { role: 'redo' },
        { type: 'separator' },
        { role: 'cut' },
        { role: 'copy' },
        { role: 'paste' },
        { role: 'selectAll' }
      ]
    },
    {
      label: 'Window',
      submenu: [
        { role: 'minimize' },
        { role: 'zoom' },
        { role: 'togglefullscreen' },
        { role: 'front' }
      ]
    }
  ])
}

/** In-app updates through electron-updater, which picks the installer for this package type. */
function createInstaller(): UpdateInstaller {
  // Downloads start only from the Settings button, and nothing installs on a plain quit:
  // on Linux that would raise a password prompt out of nowhere.
  autoUpdater.autoDownload = false
  autoUpdater.autoInstallOnAppQuit = false
  autoUpdater.logger = null
  // An 'error' event with no listener throws; the promises below already carry each error.
  autoUpdater.on('error', () => {})
  // Each check hands out a fresh token; cancel() stops the download it belongs to.
  let token: NonNullable<
    Awaited<ReturnType<typeof autoUpdater.checkForUpdates>>
  >['cancellationToken']
  return new UpdateInstaller({
    currentVersion: app.getVersion(),
    // macOS builds are ad-hoc signed; Squirrel.Mac only installs updates signed by the same
    // Developer ID, so there the release page is offered instead (null = manual).
    check: async () => {
      if (process.platform === 'darwin') return null
      const r = await autoUpdater.checkForUpdates()
      token = r?.cancellationToken
      return r?.updateInfo.version ?? null
    },
    download: async (onProgress) => {
      const listener = (p: ProgressInfo): void =>
        onProgress({ percent: p.percent, transferred: p.transferred, total: p.total })
      autoUpdater.on('download-progress', listener)
      try {
        await autoUpdater.downloadUpdate(token)
      } finally {
        autoUpdater.off('download-progress', listener)
      }
    },
    cancel: () => token?.cancel(),
    // Linux installs synchronously here (pkexec pacman/apt/dnf) and reports failure as an
    // 'error' event, e.g. a cancelled password prompt; on success the app quits and relaunches.
    install: async () => {
      // The new version cannot replace a binary the host still runs (Windows), and a new
      // GUI could not talk to an old host anyway: updating stops the agents, after asking.
      const live = await ptys.liveCount()
      if (live > 0) {
        const { response } = await dialog.showMessageBox({
          type: 'question',
          message: `Updating stops ${live} running agent${live === 1 ? '' : 's'}`,
          detail: 'Panes that had a conversation continue it after the update.',
          buttons: ['Stop and update', 'Cancel'],
          defaultId: 0,
          cancelId: 1
        })
        if (response === 1) return 'Update cancelled; agents are still running.'
      }
      quitIntent = 'stop'
      // Linux installs here and reports a cancelled or failed install without quitting: the
      // panes must still be running then (#138); a good install quits, and quitting stops them.
      if (process.platform !== 'linux') await ptys.stopAll()
      let failed: string | null = null
      const onError = (e: Error): void => {
        failed = e.message
      }
      autoUpdater.on('error', onError)
      try {
        autoUpdater.quitAndInstall(true, true)
      } finally {
        autoUpdater.off('error', onError)
      }
      if (failed) quitIntent = null
      return failed
    },
    report: (p) => send(IPC.updateProgress, p),
    log: (msg) => console.warn(`[wraithgrid] ${msg}`)
  })
}

void app.whenReady().then(() => {
  store.load()
  const updates = new UpdateChecker({
    currentVersion: app.getVersion(),
    fetch: (url, init) => net.fetch(url, init)
  })
  const releaseNotes = new ReleaseNotesStore({
    file: path.join(app.getPath('userData'), 'release-notes.json'),
    currentVersion: app.getVersion(),
    bundled: parseWhatsNew(whatsNewMd)
  })
  const releaseNotesReady = releaseNotes.start()
  // Every check that reached GitHub keeps the latest release's notes for after the update.
  const remember = (r: UpdateCheckResult): void => {
    if (r.status === 'available' || r.status === 'current') void releaseNotes.remember(r.latest)
  }
  // Live checks (src/shared/live-alerts.ts): what they find goes to the renderer, which decides
  // on the bar and the notification. Electron has no Wraithgrid account: updates only.
  let liveLast: number | null = null
  const livePoll = (trigger: LiveTrigger): void => {
    const { settings } = store.get()
    const now = Date.now()
    if (!liveDue(trigger, liveLast, now, settings.prefs.activity)) return
    liveLast = now
    if (!app.isPackaged || !settings.checkUpdatesOnLaunch) return
    void updates.check().then((r) => {
      remember(r)
      if (r.status === 'available') send(IPC.updateAvailable, withHeadline(r))
    })
  }
  setInterval(() => livePoll('timer'), LIVE_TICK_MS).unref()
  Menu.setApplicationMenu(process.platform === 'darwin' ? macMenu() : null)
  hardenSessions()
  ipcHandle = registerIpc({
    getWindow: () => mainWindow,
    takeLink: () => {
      const link = pendingLink
      pendingLink = null
      return link
    },
    store,
    ptys: router,
    homeDir,
    desktop,
    envReady,
    updates,
    community: new CommunityCatalog((url, init) => net.fetch(url, init)),
    themeFetch: (url, init) => net.fetch(url, init),
    appVersion: app.getVersion(),
    installer: createInstaller(),
    onUpdateCheck: remember,
    livePoll,
    notifyApp: showAppNotice,
    releaseNotes: () => releaseNotesReady.then(() => releaseNotes.view()),
    isPackaged: app.isPackaged,
    git: runGit,
    gh: runGh,
    notifyPane: showPaneNotice,
    chats,
    checkpoints,
    logins,
    devServers,
    spawnSetup: spawnChatChild,
    chatDir: path.join(app.getPath('userData'), 'chats'),
    usage,
    onConfigChanged: (prev, next) => {
      if (prev.settings.cliAccess !== next.settings.cliAccess) {
        ptys.setCliAccess(next.settings.cliAccess)
        if (next.settings.cliAccess) void ptys.connect()
      }
      const dark = nativeTheme.shouldUseDarkColors
      const theme = resolveTheme(next.settings.theme, dark)
      if (desktop.chrome === 'overlay' && resolveTheme(prev.settings.theme, dark) !== theme) {
        mainWindow?.setTitleBarOverlay(titleBarOverlayFor(theme))
      }
    }
  })
  // The OS switched light/dark: the caption buttons follow when the theme is `system`.
  nativeTheme.on('updated', () => {
    if (desktop.chrome === 'overlay' && store.get().settings.theme === 'system') {
      mainWindow?.setTitleBarOverlay(titleBarOverlayFor(currentTheme()))
    }
  })
  ptys.setCliAccess(store.get().settings.cliAccess)
  if (store.get().settings.cliAccess) void ptys.connect()
  createWindow()
})
