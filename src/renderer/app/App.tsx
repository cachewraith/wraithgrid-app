import { useEffect, useRef, useState } from 'react'
import { RemoveAccountDialog } from '../components/AccountsView'
import { CommandPalette } from '../components/CommandPalette'
import { RemoveWorktreeDialog } from '../components/RemoveWorktreeDialog'
import { DeleteChatDialog } from '../components/DeleteChatDialog'
import { SwitchAccountDialog } from '../components/SwitchAccountDialog'
import { RewindDialog } from '../components/RewindDialog'
import { LoginDialog } from '../components/LoginDialog'
import { BranchPicker } from '../components/BranchPicker'
import { ProjectIconPicker } from '../components/ProjectIconPicker'
import { DiffPanel } from '../components/DiffPanel'
import { diffColorVars } from '../lib/diff-colors'
import { NewPaneDialog } from '../components/NewPaneDialog'
import { PaneGrid } from '../components/PaneGrid'
import { ProjectView } from '../components/ProjectView'
import { SettingsView } from '../components/SettingsView'
import { ShortcutsSheet } from '../components/ShortcutsSheet'
import { UsageView } from '../components/UsageView'
import { Sidebar } from '../components/Sidebar'
import { StatusBar } from '../components/StatusBar'
import { FeedbackDialog } from '../components/FeedbackDialog'
import { ProfileDialog } from '../components/ProfileDialog'
import { RaceDialog } from '../components/RaceDialog'
import { RaceKeepDialog } from '../components/RaceKeepDialog'
import { RaceBar, RaceView } from '../components/RaceView'
import { JobDialog, ScheduledView } from '../components/ScheduledView'
import { RunningView, useRunningPoll } from '../components/RunningView'
import { StartTeamDialog, StopTeamDialog } from '../components/TeamSection'
import { TitleBar } from '../components/TitleBar'
import { TopBar } from '../components/TopBar'
import { UndoNotice } from '../components/UndoNotice'
import { Toasts } from '../components/Toasts'
import { LiveBars, LiveNotes } from '../components/LiveBars'
import { setClock } from '../lib/time'
import { WorkspaceSwitcher } from '../components/WorkspaceSwitcher'
import { NewProjectDialog } from '../components/NewProjectDialog'
import { useApp, usePref, useServices } from './services'
import { IS_MAC, LOCAL_COMMANDS, keyContext, matchShortcut } from './shortcuts'
import { cycleFocus } from '../lib/focus-cycle'
import { QUIT_DOUBLE_MS, QUIT_HINT, QUIT_HOLD_MS, isQuitKey, quitPress } from '../lib/quit-key'
import { isRedoKey } from '@shared/text-undo'
import { paneIds } from '../layout/tree'
import { terminalTheme } from '../lib/term-theme'
import { AutoSwitchDialog } from '../components/AutoSwitchDialog'
import { AuthGate } from '../components/AuthGate'
import { RelayRequestDialog } from '../components/RelayAccessRow'
import { isGated, useCloud } from './cloud'
import {
  DENSE_PANE_COUNT,
  activeWorkspace,
  currentTheme,
  drawnTheme,
  findPane,
  paneView
} from './store'
import { stepZoom } from '@shared/types'
import { parseDeepLink } from '../lib/deep-link'
import {
  MOTION_TIME,
  OPTION_ONLY_VARS,
  contrastVars,
  styleOverrides,
  themeVars
} from '@shared/themes'

/** Settings and the pages in it that have their own view (#174). */
const SETTINGS_VIEWS: ReadonlySet<string> = new Set(['settings', 'accounts', 'mods', 'mcp'])

/** The last finished answer of a chat, for Read aloud. */
function lastAnswer(
  items: readonly { kind: string; id: string; text?: string }[],
  busy: boolean
): { id: string; text: string } | null {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i]!
    // The one still streaming has no Read aloud button yet either.
    if (it.kind !== 'assistant' || (busy && i === items.length - 1)) continue
    return { id: it.id, text: it.text ?? '' }
  }
  return null
}

/** App shortcuts, caught in the capture phase so a focused terminal never sees them. */
function useGlobalShortcuts(): void {
  const { api, store, chat, speech } = useServices()
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      // Redo in a message box with something to redo (#187) is the box's, even where it is also
      // a shortcut (Ctrl+Shift+Z zooms a pane): with nothing to redo the shortcut still works.
      if ((e.target as HTMLElement | null)?.hasAttribute?.('data-redo') && isRedoKey(e, IS_MAC))
        return
      const s = store.getState()
      const focused = s.view === 'grid' ? s.focusedPaneId : null
      const chatId = focused && paneView(s.config, focused) === 'chat' ? focused : null
      const action = matchShortcut(e, keyContext(e.target as Element | null, !!chatId))
      // Find, stash, voice and reply are run by their own views, which see the key next.
      if (!action || LOCAL_COMMANDS.has(action.type)) return
      // The sign-in screen owns the keyboard: no app shortcuts behind it.
      if (isGated()) return
      // Dialogs own the keyboard, except that a sheet's own shortcut toggles it.
      const toggles =
        (action.type === 'shortcuts' && s.modal?.kind === 'shortcuts') ||
        (action.type === 'palette' && s.modal?.kind === 'palette')
      if (s.modal && !toggles) return
      e.preventDefault()
      e.stopPropagation()
      const pane = focused ? (findPane(s.config, focused)?.pane ?? null) : null
      switch (action.type) {
        case 'newPane':
          s.openModal({ kind: 'newPane', slotId: null })
          break
        case 'newChat':
          // Like the focused one (its project and account); with none, the New chat dialog.
          if (!focused || s.startChatWith(focused, '') !== null)
            s.openModal({ kind: 'newPane', slotId: null })
          break
        case 'closePane':
          if (focused) s.closePane(focused)
          break
        case 'toggleZoom':
          s.toggleZoom()
          break
        case 'focus':
          if (s.view === 'grid') s.focusDirection(action.dir)
          break
        case 'focusNext':
        case 'focusPrev':
          cycleFocus(action.type === 'focusNext' ? 1 : -1)
          break
        case 'workspace':
          s.switchWorkspaceIndex(action.index)
          break
        case 'shortcuts':
          if (s.modal) s.closeModal()
          else s.openModal({ kind: 'shortcuts' })
          break
        case 'palette':
          if (s.modal) s.closeModal()
          else s.openModal({ kind: 'palette' })
          break
        case 'diff':
          s.toggleDiff()
          break
        case 'toggleSidebar':
          s.toggleSidebar()
          break
        case 'drawer':
          if (focused) s.toggleDrawer(focused)
          break
        case 'settings':
          s.openSettings(s.settingsPage)
          break
        case 'nextApproval':
          s.revealNextApproval()
          break
        case 'feedback':
          if (api.cloud) s.openModal({ kind: 'feedback' })
          break
        case 'pinChat':
          if (pane) s.togglePin(pane.id)
          break
        case 'settleChat':
          if (pane && (pane.settled || pane.snoozeUntil)) s.wakePane(pane.id)
          else if (pane) s.settlePane(pane.id)
          break
        case 'forkChat':
          if (chatId) s.forkChat(chatId, null)
          break
        case 'sideChat': {
          if (!chatId) break
          const focusBox = (): void =>
            document
              .querySelector<HTMLElement>('section.pane.focused aside.sc-panel textarea')
              ?.focus()
          if (s.sideChats[chatId]) focusBox()
          else {
            void s.openSideChat(chatId, '', null).then((err) => {
              if (err) chat.notice(chatId, 'error', `Side chat: ${err}`)
            })
            requestAnimationFrame(() => requestAnimationFrame(focusBox))
          }
          break
        }
        case 'readAloud': {
          if (!chatId || !speech) break
          const t = chat.thread(chatId)
          const last = lastAnswer(t.items, t.busy)
          if (last) speech.toggle(`${chatId}:${last.id}`, last.text)
          break
        }
        case 'uiZoom':
          s.updateSettings({ uiZoom: stepZoom(s.config.settings.uiZoom, action.delta) })
          break
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [api, store, chat, speech])
}

/**
 * Ctrl+Q / ⌘Q quits through main's own quit (which asks about running agents as Settings says),
 * at once or, as Settings → Quit key says, once held or pressed twice. Returns the hint to show.
 */
function useQuitKey(): string | null {
  const { api, store } = useServices()
  const [hint, setHint] = useState<string | null>(null)
  useEffect(() => {
    const quit = api.window.quit
    if (!quit) return
    let armedAt: number | null = null
    let holdTimer = 0
    let hintTimer = 0
    const show = (text: string | null, ms = 0): void => {
      window.clearTimeout(hintTimer)
      setHint(text)
      if (text && ms) hintTimer = window.setTimeout(() => setHint(null), ms)
    }
    const stopHold = (): void => {
      if (!holdTimer) return
      window.clearTimeout(holdTimer)
      holdTimer = 0
      armedAt = null
      show(null)
    }
    const onDown = (e: KeyboardEvent): void => {
      const s = store.getState()
      const focused = s.view === 'grid' ? s.focusedPaneId : null
      const inChat = !!focused && paneView(s.config, focused) === 'chat'
      if (!isQuitKey(e, keyContext(e.target as Element | null, inChat), IS_MAC)) return
      e.preventDefault()
      e.stopPropagation()
      if (e.repeat) return
      const mode = s.config.settings.prefs.quitKey
      const press = quitPress(mode, armedAt, Date.now())
      armedAt = press.armedAt
      if (press.quit) {
        show(null)
        quit()
      } else if (mode === 'hold') {
        show(QUIT_HINT.hold)
        holdTimer = window.setTimeout(() => {
          holdTimer = 0
          armedAt = null
          show(null)
          quit()
        }, QUIT_HOLD_MS)
      } else show(QUIT_HINT.double, QUIT_DOUBLE_MS)
    }
    // Letting go of Q or of Ctrl / ⌘ before the time is up keeps the app open.
    const onUp = (e: KeyboardEvent): void => {
      if (e.code === 'KeyQ' || e.key === 'Control' || e.key === 'Meta') stopHold()
    }
    window.addEventListener('keydown', onDown, true)
    window.addEventListener('keyup', onUp, true)
    window.addEventListener('blur', stopHold)
    return () => {
      window.removeEventListener('keydown', onDown, true)
      window.removeEventListener('keyup', onUp, true)
      window.removeEventListener('blur', stopHold)
      window.clearTimeout(holdTimer)
      window.clearTimeout(hintTimer)
    }
  }, [api, store])
  return hint
}

/** Many panes: the sidebar folds away once when the grid gets dense (8-pane density). */
function useDenseSidebar(): void {
  const { store } = useServices()
  const dense = useApp((s) => paneIds(activeWorkspace(s).layout).length >= DENSE_PANE_COUNT)
  const wasDense = useRef(dense)
  useEffect(() => {
    if (dense && !wasDense.current && !store.getState().config.settings.sidebarCollapsed) {
      store.getState().updateSettings({ sidebarCollapsed: true })
    }
    wasDense.current = dense
  }, [dense, store])
}

/** Theme, accent and terminal palette, applied to the document as tokens. */
function useAppearance(): void {
  const { store, api } = useServices()
  const theme = useApp(currentTheme)
  const drawn = useApp(drawnTheme)
  const accent = useApp((s) => s.config.settings.accent)
  const palette = useApp((s) => s.config.settings.terminalPalette)
  const zoom = useApp((s) => s.config.settings.uiZoom)
  const prefs = useApp((s) => s.config.settings.prefs)

  useEffect(() => api.app.setZoom(zoom), [api, zoom])

  // Tracked always, so switching to `system` is instant.
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)')
    const sync = (): void => store.getState().setSystemTheme(mq.matches ? 'dark' : 'light')
    sync()
    mq.addEventListener('change', sync)
    return () => mq.removeEventListener('change', sync)
  }, [store])

  useEffect(() => {
    const root = document.documentElement
    root.dataset.theme = theme
    root.dataset.accent = accent
    const motion = prefs.uiMotion === 'theme' ? (drawn.style?.motion ?? 'on') : prefs.uiMotion
    root.dataset.motion = motion === 'faster' ? 'on' : motion
    root.dataset.layout =
      prefs.chatLayout === 'theme' ? (drawn.style?.layout ?? 'classic') : prefs.chatLayout
    root.dataset.panes = prefs.paneStyle
    root.dataset.wrap = prefs.wrapCode ? 'on' : 'off'
    root.dataset.menus = prefs.translucentMenus ? 'clear' : 'solid'
    root.dataset.width = prefs.chatWidth
    root.dataset.smooth = prefs.fontSmoothing ? 'on' : 'off'
    // Theme colors are hex values checked by the theme schema, set as CSS variables.
    const own = themeVars(drawn)
    const vars = { ...own, ...styleOverrides(prefs), ...contrastVars(own, prefs.contrast) }
    for (const name of OPTION_ONLY_VARS) if (!(name in vars)) root.style.removeProperty(name)
    for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value)
    root.style.setProperty('--motion-x', motion === 'faster' ? MOTION_TIME.faster : MOTION_TIME.on)
    // A fixed terminal palette also colors the pane around the terminal.
    if (palette === 'match') root.style.removeProperty('--term-bg')
    else root.style.setProperty('--term-bg', terminalTheme(palette, drawn).background!)
  }, [theme, accent, palette, drawn, prefs])
}

/** Added and removed lines' colors (Settings → Git and worktrees), as root variables. */
function useDiffColors(): void {
  const choice = useApp((s) => s.config.settings.prefs.diffColors)
  const mode = useApp((s) => drawnTheme(s).mode)
  useEffect(() => {
    const root = document.documentElement
    for (const [name, value] of Object.entries(diffColorVars(choice, mode)))
      root.style.setProperty(name, value)
  }, [choice, mode])
}

/** "110%" for a moment after the zoom changes, like a browser. */
function ZoomBadge() {
  const zoom = useApp((s) => s.config.settings.uiZoom)
  const [shown, setShown] = useState<number | null>(null)
  const first = useRef(true)
  useEffect(() => {
    if (first.current) {
      first.current = false
      return
    }
    setShown(zoom)
    const t = setTimeout(() => setShown(null), 1200)
    return () => clearTimeout(t)
  }, [zoom])
  if (shown === null) return null
  return (
    <div className="zoom-badge" role="status" key={shown}>
      {Math.round(shown * 100)}%
    </div>
  )
}

/** A file dropped anywhere but a drop target must not replace the app with that file (#175). */
function useNoStrayDrops(): void {
  useEffect(() => {
    const stop = (e: DragEvent): void => {
      if (e.defaultPrevented || !e.dataTransfer?.types.includes('Files')) return
      e.preventDefault()
      if (e.type === 'dragover') e.dataTransfer.dropEffect = 'none'
    }
    window.addEventListener('dragover', stop)
    window.addEventListener('drop', stop)
    return () => {
      window.removeEventListener('dragover', stop)
      window.removeEventListener('drop', stop)
    }
  }, [])
}

function Modals() {
  const modal = useApp((s) => s.modal)
  if (!modal) return null
  switch (modal.kind) {
    case 'newPane':
      return (
        <NewPaneDialog
          slotId={modal.slotId}
          branchFrom={modal.branchFrom ?? null}
          presetAccount={modal.accountId ?? null}
        />
      )
    case 'feedback':
      return <FeedbackDialog report={modal.report} />
    case 'profile':
      return <ProfileDialog />
    case 'shortcuts':
      return <ShortcutsSheet />
    case 'workspaces':
      return <WorkspaceSwitcher />
    case 'newProject':
      // A new link while it is open starts it over with that link.
      return (
        <NewProjectDialog
          key={modal.git ? `${modal.git.repo}\n${modal.git.prompt}` : ''}
          git={modal.git}
        />
      )
    case 'removeAccount':
      return <RemoveAccountDialog accountId={modal.accountId} />
    case 'palette':
      return <CommandPalette />
    case 'removeWorktree':
      return <RemoveWorktreeDialog cwd={modal.cwd} title={modal.title} />
    case 'login':
      return <LoginDialog accountId={modal.accountId} />
    case 'deleteChat':
      return <DeleteChatDialog wsId={modal.wsId} paneId={modal.paneId} />
    case 'switchChatAccount':
      return <SwitchAccountDialog paneId={modal.paneId} accountId={modal.accountId} />
    case 'rewind':
      return <RewindDialog key={modal.itemId} paneId={modal.paneId} itemId={modal.itemId} />
    case 'branches':
      return <BranchPicker paneId={modal.paneId} at={modal.at} mode={modal.mode ?? 'switch'} />
    case 'projectIcon':
      return <ProjectIconPicker wsId={modal.wsId} />
    case 'startTeam':
      return <StartTeamDialog wsId={modal.wsId} only={modal.only} />
    case 'stopTeam':
      return <StopTeamDialog wsId={modal.wsId} />
    case 'job':
      return <JobDialog jobId={modal.jobId} />
    case 'race':
      return <RaceDialog paneId={modal.paneId} prompt={modal.prompt} focus={modal.focus} />
    case 'raceKeep':
      return <RaceKeepDialog raceId={modal.raceId} runnerId={modal.runnerId} />
  }
}

/**
 * `wraithgrid://clone` links (the website's "Open in Wraithgrid"): New project on Git
 * repository, filled in. Taken only once the app is ready and signed in; main keeps a link
 * that arrives before that.
 */
function useDeepLinks(on: boolean): void {
  const { api, store } = useServices()
  useEffect(() => {
    const links = api.links
    if (!on || !links) return
    const take = (): void => {
      void links.take().then((link) => {
        if (!link) return
        const parsed = parseDeepLink(link)
        if (!parsed) {
          console.warn('wraithgrid: ignored a link it does not know')
          return
        }
        const { repo, branch, prompt } = parsed
        store.getState().openModal({ kind: 'newProject', git: { repo, branch, prompt } })
      })
    }
    take()
    return links.onLink(take)
  }, [api, store, on])
}

export function App() {
  const ready = useApp((s) => s.ready)
  const view = useApp((s) => s.view)
  const diffOpen = useApp((s) => s.diffOpen && s.view === 'grid')
  const statusBar = usePref('statusBar')
  // Every time label reads it as it is drawn (lib/time.ts).
  setClock(usePref('clock'))
  const quitHint = useQuitKey()
  useGlobalShortcuts()
  useDenseSidebar()
  useAppearance()
  useDiffColors()
  useNoStrayDrops()
  useRunningPoll()

  const account = useCloud()
  // Until signed in (or while that's not known yet) the account gate covers everything.
  const gated = account !== null && !account.status?.signedIn
  useDeepLinks(ready && !gated)

  if (!ready) return <div className="app" />
  return (
    <>
      <div className="app" inert={gated}>
        <TitleBar />
        <div className="row">
          <Sidebar />
          <main className="main">
            <TopBar />
            <LiveBars />
            <RaceBar />
            <div className="work">
              <div className="content">
                <PaneGrid />
                {view === 'project' ? <ProjectView /> : null}
                {view === 'usage' ? <UsageView /> : null}
                {view === 'scheduled' ? <ScheduledView /> : null}
                {view === 'running' ? <RunningView /> : null}
                {SETTINGS_VIEWS.has(view) ? <SettingsView /> : null}
                {view === 'race' ? <RaceView /> : null}
              </div>
              {diffOpen ? <DiffPanel /> : null}
            </div>
            {statusBar ? <StatusBar /> : null}
          </main>
        </div>
        <ZoomBadge />
        {quitHint ? (
          <div className="quit-hint" role="status">
            {quitHint}
          </div>
        ) : null}
        <UndoNotice />
        <LiveNotes />
        <Toasts />
        <Modals />
        <AutoSwitchDialog />
        <RelayRequestDialog />
      </div>
      <AuthGate />
    </>
  )
}
