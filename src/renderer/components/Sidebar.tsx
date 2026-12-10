import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type DragEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode
} from 'react'
import {
  SIDEBAR_WIDTH_DEFAULT,
  SIDEBAR_WIDTH_MAX,
  SIDEBAR_WIDTH_MIN,
  PANE_STATUS_LABEL,
  type Config,
  type Pane,
  type PaneStatus,
  type Workspace
} from '@shared/types'
import { useActions, useApp, usePref, useServices } from '../app/services'
import { accountById, activeWorkspace } from '../app/store'
import { SHORTCUT_HINT } from '../app/shortcuts'
import { AccountAvatar, ProviderLogo } from './ProviderLogo'
import { ProjectIcon } from './ProjectIcon'
import { UserAvatar, useUserPhoto } from './UserAvatar'
import { ContextMenu, menuPoint, type MenuPoint } from './ContextMenu'
import { EdgeResizer } from './EdgeResizer'
import { useReorder } from './useReorder'
import { useCloud } from '../app/cloud'
import {
  IconArrowDown,
  IconArrowUp,
  IconChevron,
  IconClock,
  IconGlobe,
  IconCompose,
  IconGauge,
  IconLogin,
  IconMonitor,
  IconPlus,
  IconRename,
  IconSearch,
  IconSettings,
  IconSidebar,
  IconTrash,
  IconFeedback,
  IconUser,
  IconUserPlus,
  IconUsers,
  IconPlay,
  IconStop,
  IconPin,
  IconClose,
  IconTerminal,
  IconSettle,
  IconSnooze,
  IconShield,
  IconCheck,
  IconError,
  IconBranch,
  IconActivity
} from './icons'
import { ago, clockTime } from '../lib/time'
import { useNow } from './ProjectView'
import { fmtDayMonth, limitAccounts, shownPct, type UsageShows } from '../lib/usage-format'
import { sessionLimitLabel, useSessionLimit, useTicker } from './UsageView'
import { nextAccount } from '../lib/auto-switch'
import { liveWindow, type UsageWindow as UsageWin } from '@shared/usage'
import { pinnedChats } from '../lib/project-actions'
import { orderChats, orderProjects, workingChats } from '../lib/side-order'
import {
  chatPlace,
  groupChats,
  snoozeChoices,
  snoozedUntil,
  wakeLabel,
  type ChatPlace
} from '../lib/snooze'
import type { MenuItem } from './ContextMenu'
import { cardDetail, cardMeta, compactState, type RowState } from '../lib/sidebar-style'
import { knownPrNumber } from '../lib/pr-known'
import { useRunningCount } from './RunningView'

export function accountColorsFor(config: Config, wsId: string): string[] {
  const ws = config.workspaces.find((w) => w.id === wsId)
  if (!ws) return []
  const ids = [...new Set(ws.panes.map((p) => p.accountId).filter((x): x is string => !!x))]
  return ids.flatMap((id) => config.accounts.find((a) => a.id === id)?.color ?? [])
}

/** Below this window width (CSS px, so zoom counts) the sidebar folds to its rail. */
const NARROW_PX = 900

function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(() => window.innerWidth < NARROW_PX)
  useEffect(() => {
    const sync = (): void => setNarrow(window.innerWidth < NARROW_PX)
    window.addEventListener('resize', sync)
    return () => window.removeEventListener('resize', sync)
  }, [])
  return narrow
}

/** How long the collapse/expand transition runs (matches `.side` in base.css), plus slack. */
const SIDE_MOVE_MS = 260

/** One project (workspace): click to switch, right-click to rename, re-icon or delete. */
function WorkspaceRow({
  w,
  index,
  manual,
  onMove
}: {
  w: Workspace
  index: number
  /** Settings → Project order is Manual: it can be moved. */
  manual: boolean
  onMove: (id: string, index: number) => void
}) {
  const counts = usePref('showChatCounts')
  const actions = useActions()
  const config = useApp((s) => s.config)
  // Highlighted on its own screen; in the grid the focused chat's row is.
  const on = useApp((s) => s.config.activeWorkspace === w.id && s.view === 'project')
  const running = useApp((s) => w.panes.some((p) => s.runtime[p.id]?.status === 'running'))
  const background = useApp((s) => w.panes.some((p) => s.runtime[p.id]?.status === 'background'))
  const waiting = useApp((s) =>
    w.panes.some((p) => {
      const st = s.runtime[p.id]?.status
      return st === 'approval' || st === 'login'
    })
  )
  const openList = useApp((s) => s.config.settings.sidebarOpenProjects)
  const [menu, setMenu] = useState<MenuPoint | null>(null)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [renaming, setRenaming] = useState<string | null>(null)
  // Ctrl+1…9 go by the arranged order, whatever order Settings shows the projects in.
  const saved = config.workspaces.findIndex((x) => x.id === w.id)
  const key = saved >= 0 && saved < 9 ? saved + 1 : null
  const canDelete = config.workspaces.length > 1
  const panes = w.panes.length
  const teamOn = w.panes.some((p) => w.team.some((a) => a.id === p.teamAgentId))
  const history = w.history.length
  const count = panes
    ? `${panes} ${panes === 1 ? 'chat' : 'chats'}`
    : history
      ? `${history} in history`
      : 'No chats yet'
  const state = waiting ? 'needs you' : running ? 'working' : 'in background'
  const busy = waiting || running || background
  const hint = key ? ` (${SHORTCUT_HINT.workspaceN(key)})` : ''
  const machine = config.machines.find((m) => m.id === w.machineId)
  // Where the panes run can change only while there are none: running ones stay where they are.
  const runOn = [
    { id: null, name: 'this computer' },
    ...config.machines.map((m) => ({ id: m.id, name: m.name }))
  ]
    .filter((t) => t.id !== (w.machineId ?? null))
    .map((t) => ({
      label: panes ? `Run on ${t.name} (close its panes first)` : `Run on ${t.name}`,
      icon: <IconMonitor small />,
      disabled: panes > 0,
      onSelect: () => actions.setWorkspaceMachine(w.id, t.id)
    }))

  // A dropdown of the project's chats (#67); open or closed is saved per project. Empty
  // projects open too, to a "New chat" row, so every project keeps its chevron (#87).
  const open = openList.includes(w.id)
  const setOpen = (next: boolean): void => {
    if (next === open) return
    const ids = new Set(config.workspaces.map((x) => x.id))
    const kept = openList.filter((id) => id !== w.id && ids.has(id))
    actions.updateSettings({ sidebarOpenProjects: next ? [...kept, w.id] : kept })
  }
  const listId = `side-chats-${w.id}`

  const saveRename = (): void => {
    if (renaming?.trim()) actions.renameWorkspace(w.id, renaming)
    setRenaming(null)
  }
  const newChat = (): void => {
    actions.switchWorkspace(w.id)
    actions.openModal({ kind: 'newPane', slotId: null })
  }

  if (renaming !== null) {
    return (
      <div className="ws-row on">
        <input
          className="inpt sans ws-in"
          value={renaming}
          maxLength={64}
          aria-label="Project name"
          autoFocus
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => setRenaming(e.target.value)}
          onBlur={saveRename}
          onKeyDown={(e) => {
            if (e.key === 'Enter') saveRename()
            if (e.key === 'Escape') {
              e.stopPropagation()
              setRenaming(null)
            }
          }}
        />
      </div>
    )
  }

  return (
    <div
      className={`proj${panes ? '' : ' proj-empty'}${!open && (running || background) ? ' working' : ''}`}
      data-ws={w.id}
    >
      <div className={`ws-wrap${menu ? ' menu' : ''}`}>
        <button
          className="ws-tg"
          aria-label={open ? `Hide chats in ${w.name}` : `Show chats in ${w.name}`}
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          onMouseDown={keepFocus}
          onClick={() => setOpen(!open)}
        >
          <IconChevron small className={`chev-i${open ? ' open' : ''}`} />
        </button>
        <button
          className={`ws-row${on ? ' on' : ''}${menu ? ' menu' : ''}`}
          aria-current={on ? 'true' : undefined}
          title={[w.name, count, busy ? state : null].filter(Boolean).join(' · ') + hint}
          onMouseDown={keepFocus}
          onClick={() => actions.openProject(w.id)}
          aria-keyshortcuts={manual ? 'Alt+ArrowUp Alt+ArrowDown' : undefined}
          onKeyDown={(e) => {
            if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
              if (!manual) return
              if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
              e.preventDefault()
              onMove(w.id, index + (e.key === 'ArrowUp' ? -1 : 1))
            } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
              e.preventDefault()
              setOpen(e.key === 'ArrowRight')
            }
          }}
          onContextMenu={(e) => {
            e.preventDefault()
            setConfirmDelete(false)
            setMenu(menuPoint(e))
          }}
        >
          <ProjectIcon icon={w.icon} />
          <span className="ws-name">{w.name}</span>
          {machine ? (
            <span className="ws-mach" title={`Runs on ${machine.name} (${machine.sshHost})`}>
              {machine.name}
            </span>
          ) : null}
          {/* A closed project says it's working; approvals show on the chat only (#75). */}
          {!open && (running || background) ? (
            <span className="sch-st working">working</span>
          ) : panes && counts ? (
            <span className="ws-n">{panes}</span>
          ) : null}
        </button>
        <button
          className="ws-add"
          aria-label={`New chat in ${w.name}`}
          title={`New chat in ${w.name}`}
          onClick={newChat}
        >
          <IconPlus small />
        </button>
      </div>
      {open ? <ProjectChats w={w} id={listId} onNewChat={newChat} /> : null}
      {menu ? (
        <ContextMenu
          at={menu}
          label={`Project ${w.name}`}
          onClose={() => setMenu(null)}
          items={[
            { label: 'New chat', icon: <IconCompose small />, onSelect: newChat },
            ...(w.team.length
              ? [
                  teamOn
                    ? {
                        label: 'Stop team',
                        icon: <IconStop small />,
                        onSelect: () => actions.stopTeam(w.id)
                      }
                    : {
                        label: 'Start team',
                        icon: <IconPlay small />,
                        onSelect: () => void actions.startTeam(w.id)
                      }
                ]
              : []),
            ...(w.machineId
              ? []
              : [
                  {
                    label: 'Preview',
                    icon: <IconGlobe small />,
                    onSelect: () => void actions.openPreview(w.id)
                  }
                ]),
            // Project actions: each opens a terminal in the project's folder that runs it.
            ...w.actions.map((a, i) => ({
              label: a.name,
              icon: <IconTerminal small />,
              heading: i === 0 ? 'Actions' : undefined,
              divider: i === 0,
              onSelect: () => void actions.runProjectAction(w.id, a.id)
            })),
            {
              label: 'Rename',
              icon: <IconRename small />,
              divider: w.actions.length > 0,
              onSelect: () => setRenaming(w.name)
            },
            {
              label: 'Change icon',
              icon: <ProjectIcon icon={w.icon} size={14} />,
              onSelect: () => actions.openModal({ kind: 'projectIcon', wsId: w.id })
            },
            ...(manual && config.workspaces.length > 1
              ? [
                  {
                    label: 'Move to top',
                    icon: <IconArrowUp small />,
                    divider: true,
                    disabled: index === 0,
                    onSelect: () => onMove(w.id, 0)
                  },
                  {
                    label: 'Move up',
                    icon: <IconArrowUp small />,
                    kbd: SHORTCUT_HINT.moveProjectUp,
                    disabled: index === 0,
                    onSelect: () => onMove(w.id, index - 1)
                  },
                  {
                    label: 'Move down',
                    icon: <IconArrowDown small />,
                    kbd: SHORTCUT_HINT.moveProjectDown,
                    disabled: index === config.workspaces.length - 1,
                    onSelect: () => onMove(w.id, index + 1)
                  }
                ]
              : []),
            ...(config.machines.length ? runOn : []),
            {
              label: !canDelete
                ? 'Delete (last project)'
                : confirmDelete
                  ? panes
                    ? `Click again: closes ${panes} ${panes === 1 ? 'pane' : 'panes'}`
                    : 'Click again to delete'
                  : 'Delete project',
              icon: <IconTrash small />,
              danger: true,
              disabled: !canDelete,
              onSelect: () => {
                if (!confirmDelete) {
                  setConfirmDelete(true)
                  return false
                }
                actions.deleteWorkspace(w.id)
              }
            }
          ]}
        />
      ) : null}
    </div>
  )
}

/** The last part of a folder path: what a card shows when the folder isn't a git repo. */
function folderName(cwd: string): string {
  return cwd.split(/[\\/]/).filter(Boolean).pop() ?? cwd
}

/** A row's icon is never dragged as a picture. */
const noDrag = (e: DragEvent): void => e.preventDefault()

/** Clicks don't move keyboard focus onto sidebar rows, so a later key press shows no ring. */
const keepFocus = (e: MouseEvent): void => e.preventDefault()

/**
 * A chat row looks chosen on press, before its chat is drawn (#178). On the element, not in
 * state: nothing renders; choosing it renders the row's own class over this.
 */
function pressRow(e: PointerEvent<HTMLElement>): void {
  if (e.button !== 0) return
  const row = e.currentTarget
  row.classList.add('press')
  const up = (): void => {
    row.classList.remove('press')
    window.removeEventListener('pointerup', up, true)
    window.removeEventListener('pointercancel', up, true)
  }
  window.addEventListener('pointerup', up, true)
  window.addEventListener('pointercancel', up, true)
}

/** The snooze presets as menu items, each with its wake time at the end. */
function snoozeItems(
  paneId: string,
  now: number,
  snooze: (paneId: string, at: number) => void,
  presets: string
): MenuItem[] {
  return snoozeChoices(now, presets).map((c, i) => ({
    label: c.label,
    note: wakeLabel(c.at, now),
    heading: i === 0 ? 'Snooze until' : undefined,
    divider: i === 0,
    onSelect: () => snooze(paneId, c.at)
  }))
}

/** A state word in its color, with its icon (working: the sweep instead); never color alone. */
function StateWord({ state, status }: { state: RowState; status: PaneStatus | null }) {
  const tip = status ? PANE_STATUS_LABEL[status] : undefined
  if (state.tone === 'working')
    return (
      <span className="sch-st working" title={tip}>
        {state.word}
      </span>
    )
  return (
    <span className={`sc-st ${state.tone}`} title={tip}>
      {state.icon === 'approve' ? (
        <IconShield small />
      ) : state.icon === 'login' ? (
        <IconLogin small />
      ) : state.icon === 'done' ? (
        <IconCheck small />
      ) : state.icon === 'failed' ? (
        <IconError small />
      ) : null}
      {state.word}
    </span>
  )
}

/**
 * Settings → Sidebar: Cards. A bordered card: the provider mark on the left; the project (only
 * in Pinned and Working), then the title (two lines at most), then a second line: the state,
 * branch and pull request, else the account, with the time on the right. The hover buttons take
 * the time's place, so the title never moves and no card has an empty line.
 */
function CardBody({
  pane,
  mark,
  meta,
  when,
  status,
  branch,
  account
}: {
  pane: Pane
  mark: ReactNode
  meta: string | null
  when: string | null
  status: PaneStatus | null
  branch: string | null
  account: string | null
}) {
  const exitCode = useApp((s) => s.runtime[pane.id]?.exit?.code ?? null)
  const changed = useApp((s) => s.git[pane.id]?.changed ?? 0)
  const detail = cardDetail({
    status,
    exitCode,
    branch,
    changed,
    pr: knownPrNumber(pane.cwd, branch)
  })
  return (
    <span className="sc-card">
      <span className="sc-mark">{mark}</span>
      <span className="sc-body">
        {meta ? <span className="sc-meta">{meta}</span> : null}
        <span className="sch-t">{pane.title}</span>
        {/* Always a second line: state and branch (else the account) on the left, the time on
            the right. The hover buttons take the time's place, so the title never moves. */}
        <span className="sc-l3">
          {account && !detail ? <span className="sc-acct">{account}</span> : null}
          {detail?.state ? <StateWord state={detail.state} status={status} /> : null}
          {detail?.branch ? (
            <span className="sc-br">
              <IconBranch small />
              <span className="sc-brn">{detail.branch}</span>
              {detail.changes ? <span className="sc-ch">{detail.changes}</span> : null}
            </span>
          ) : null}
          {detail?.pr ? <span className="sc-pr">{detail.pr}</span> : null}
          {when ? <span className="sch-when">{when}</span> : null}
        </span>
      </span>
    </span>
  )
}

/** Settings → Sidebar: Compact. One line, no mark; a dot and a word only while not idle. */
function CompactBody({
  pane,
  project,
  when,
  status
}: {
  pane: Pane
  project?: string
  when: string | null
  status: PaneStatus | null
}) {
  const exitCode = useApp((s) => s.runtime[pane.id]?.exit?.code ?? null)
  const state = compactState(status, exitCode)
  return (
    <>
      <i className={`sc-dot${state ? ` ${state.tone}` : ''}`} aria-hidden="true" />
      <span className="sch-t">{pane.title}</span>
      {project ? <span className="sch-pj">{project}</span> : null}
      {state ? (
        <StateWord state={state} status={status} />
      ) : when ? (
        <span className="sch-when">{when}</span>
      ) : null}
    </>
  )
}

/**
 * One open chat as a plain row under its project: its title, and its time or state on the
 * right. Branch (or folder) and account are in its tooltip. In the Pinned section it also
 * names its project, muted. On hover: settle, snooze and pin (in its menu too); a settled or
 * snoozed one offers to come back instead, and a snoozed one shows when it wakes.
 */
function ChatRow({
  pane,
  now,
  project,
  place = 'main'
}: {
  pane: Pane
  now: number
  project?: string
  place?: ChatPlace
}) {
  const actions = useActions()
  const [menu, setMenu] = useState<MenuPoint | null>(null)
  const [snoozeAt, setSnoozeAt] = useState<MenuPoint | null>(null)
  /** When a menu opened: its snooze times count from then. */
  const [openedAt, setOpenedAt] = useState(0)
  const account = useApp((s) => accountById(s.config, pane.accountId))
  const presets = useApp((s) => s.config.settings.prefs.snoozePresets)
  const status = useApp((s) => s.runtime[pane.id]?.status ?? null)
  // This session's activity, else the saved time of its last turn (chats restored at launch).
  const activeAt = useApp((s) => s.runtime[pane.id]?.activeAt ?? null) ?? pane.lastTurnAt
  const branch = useApp((s) => s.git[pane.id]?.branch ?? null)
  const on = useApp((s) => s.focusedPaneId === pane.id && s.view === 'grid')
  const style = usePref('sidebarStyle')
  const busy = status === 'running' || status === 'starting' || status === 'background'
  const loud = status === 'approval' || status === 'login'
  const until = place === 'snoozed' ? snoozedUntil(pane) : null
  const when = until !== null ? wakeLabel(until, now) : activeAt ? ago(activeAt, now) : null
  const tip = [
    pane.title,
    project,
    branch ?? folderName(pane.cwd),
    account?.name,
    until !== null ? `snoozed until ${wakeLabel(until, now)}` : null,
    place === 'settled' ? 'settled' : null
  ].filter(Boolean)
  const pin = pane.pinned ? 'Unpin' : 'Pin to top'
  const back = place === 'snoozed' ? 'Wake now' : 'Back to the list'
  const mark = account ? (
    <ProviderLogo
      cli={account.cli}
      fallbackName={account.name}
      size={style === 'cards' ? 14 : 13}
    />
  ) : (
    <IconMonitor small />
  )
  const openSnooze = (e: MouseEvent<HTMLButtonElement>): void => {
    const r = e.currentTarget.getBoundingClientRect()
    setOpenedAt(Date.now())
    setSnoozeAt({ x: r.left, y: r.bottom + 4 })
  }
  return (
    <div
      className={`sch-wrap${menu || snoozeAt ? ' menu' : ''}`}
      style={{ '--sch-acts': place === 'main' ? 3 : 2 } as CSSProperties}
    >
      <button
        className={`side-chat${on ? ' on' : ''}${busy ? ' busy' : ''}`}
        aria-current={on ? 'true' : undefined}
        title={tip.join(' · ')}
        onPointerDown={pressRow}
        onMouseDown={keepFocus}
        onClick={() => actions.revealPane(pane.id)}
        onContextMenu={(e) => {
          e.preventDefault()
          setOpenedAt(Date.now())
          setMenu(menuPoint(e))
        }}
      >
        {style === 'cards' ? (
          <CardBody
            pane={pane}
            mark={mark}
            meta={cardMeta(project)}
            when={when}
            status={status}
            branch={branch}
            account={account?.name ?? null}
          />
        ) : style === 'compact' ? (
          <CompactBody pane={pane} project={project} when={when} status={status} />
        ) : (
          <>
            {mark}
            <span className="sch-t">{pane.title}</span>
            {project ? <span className="sch-pj">{project}</span> : null}
            {/* States as words (#75): a light sweeps across "working"; no spinners or dots. */}
            {loud && status ? (
              <span className="sch-st warn" title={PANE_STATUS_LABEL[status]}>
                {status === 'login' ? 'sign in' : 'needs you'}
              </span>
            ) : busy ? (
              <span className="sch-st working" title={PANE_STATUS_LABEL[status!]}>
                {status === 'background' ? 'background' : 'working'}
              </span>
            ) : when ? (
              <span className="sch-when">{when}</span>
            ) : null}
          </>
        )}
      </button>
      {/* Not named after the chat: a search by its title finds the row alone. */}
      <span className="sch-acts">
        {place === 'main' ? (
          <>
            <button
              className="sch-act"
              aria-label="Settle"
              title="Settle: done for now (it keeps running)"
              onMouseDown={keepFocus}
              onClick={() => actions.settlePane(pane.id)}
            >
              <IconSettle small />
            </button>
            <button
              className={`sch-act${snoozeAt ? ' on' : ''}`}
              aria-label="Snooze"
              aria-haspopup="menu"
              title="Snooze: hide it until later"
              onMouseDown={keepFocus}
              onClick={openSnooze}
            >
              <IconSnooze small />
            </button>
          </>
        ) : (
          <button
            className="sch-act"
            aria-label={back}
            title={back}
            onMouseDown={keepFocus}
            onClick={() => actions.wakePane(pane.id)}
          >
            <IconArrowUp small />
          </button>
        )}
        <button
          className={`sch-pin${pane.pinned ? ' on' : ''}`}
          aria-label={pin}
          aria-pressed={pane.pinned}
          title={pin}
          onMouseDown={keepFocus}
          onClick={() => actions.togglePin(pane.id)}
        >
          <IconPin small />
        </button>
      </span>
      {snoozeAt ? (
        <ContextMenu
          at={snoozeAt}
          label={`Snooze ${pane.title}`}
          onClose={() => setSnoozeAt(null)}
          items={snoozeItems(pane.id, openedAt, actions.snoozePane, presets)}
        />
      ) : null}
      {menu ? (
        <ContextMenu
          at={menu}
          label={`Chat ${pane.title}`}
          onClose={() => setMenu(null)}
          items={[
            { label: 'Open', onSelect: () => actions.revealPane(pane.id) },
            { label: pin, icon: <IconPin small />, onSelect: () => actions.togglePin(pane.id) },
            place === 'main'
              ? {
                  label: 'Settle',
                  icon: <IconSettle small />,
                  onSelect: () => actions.settlePane(pane.id)
                }
              : {
                  label: back,
                  icon: <IconArrowUp small />,
                  onSelect: () => actions.wakePane(pane.id)
                },
            ...(place === 'snoozed'
              ? []
              : snoozeItems(pane.id, openedAt, actions.snoozePane, presets)),
            {
              label: 'Close chat',
              icon: <IconClose small />,
              divider: true,
              onSelect: () => actions.closePane(pane.id)
            }
          ]}
        />
      ) : null}
    </div>
  )
}

/** Pinned chats from every project, above the projects; nothing when none is pinned. Settled
    and snoozed ones wait in their project's groups instead. */
function PinnedChats() {
  const workspaces = useApp((s) => s.config.workspaces)
  const runtime = useApp((s) => s.runtime)
  const now = useNow()
  const pins = pinnedChats({ workspaces }).filter(
    ({ pane }) => chatPlace(pane, runtime[pane.id]?.status, now) === 'main'
  )
  if (!pins.length) return null
  return (
    <>
      <div className="sec-hd">
        <span>Pinned</span>
      </div>
      <div className="side-chats side-pins" role="group" aria-label="Pinned chats">
        {pins.map(({ pane, ws }) => (
          <ChatRow key={pane.id} pane={pane} now={now} project={ws.name} />
        ))}
      </div>
    </>
  )
}

/** Settings → Working section: every chat that works or waits for an approval, under Pinned. */
function WorkingChats() {
  const workspaces = useApp((s) => s.config.workspaces)
  const runtime = useApp((s) => s.runtime)
  const now = useNow()
  const busy = workingChats(workspaces, (id) => runtime[id]?.status)
  if (!busy.length) return null
  return (
    <>
      <div className="sec-hd">
        <span>Working ({busy.length})</span>
      </div>
      <div className="side-chats side-pins" role="group" aria-label="Working chats">
        {busy.map(({ pane, ws }) => (
          <ChatRow key={pane.id} pane={pane} now={now} project={ws.name} />
        ))}
      </div>
    </>
  )
}

/** "Snoozed 1" / "Settled 2" under a project's chats: closed until clicked. */
function ChatGroup({
  label,
  panes,
  place,
  now,
  wsName
}: {
  label: string
  panes: Pane[]
  place: ChatPlace
  now: number
  wsName: string
}) {
  const [open, setOpen] = useState(false)
  if (!panes.length) return null
  return (
    <>
      <button
        className="side-chat side-grp"
        aria-expanded={open}
        title={`${label} chats in ${wsName}`}
        onMouseDown={keepFocus}
        onClick={() => setOpen(!open)}
      >
        <IconChevron small className={`chev-i${open ? ' open' : ''}`} />
        <span className="sch-t">
          {label} ({panes.length})
        </span>
      </button>
      {open
        ? panes.map((pane) => <ChatRow key={pane.id} pane={pane} now={now} place={place} />)
        : null}
    </>
  )
}

/**
 * A project's open chats in Settings → Chat order (by default most recently active first,
 * never-active ones keeping their order), then its Snoozed and Settled groups; an empty project
 * offers "New chat" instead.
 */
function ProjectChats({ w, id, onNewChat }: { w: Workspace; id: string; onNewChat: () => void }) {
  const runtime = useApp((s) => s.runtime)
  const order = usePref('chatOrder')
  const now = useNow()
  const sorted = orderChats(w.panes, order, (paneId) => runtime[paneId]?.activeAt)
  const groups = groupChats(sorted, (paneId) => runtime[paneId]?.status, now)
  return (
    <div className="side-chats" id={id} role="group" aria-label={`Chats in ${w.name}`}>
      {groups.main.map((pane) => (
        <ChatRow key={pane.id} pane={pane} now={now} />
      ))}
      {sorted.length ? null : (
        <button className="side-chat side-new" onMouseDown={keepFocus} onClick={onNewChat}>
          <IconPlus small />
          <span className="sch-t">New chat</span>
        </button>
      )}
      <ChatGroup label="Snoozed" panes={groups.snoozed} place="snoozed" now={now} wsName={w.name} />
      <ChatGroup label="Settled" panes={groups.settled} place="settled" now={now} wsName={w.name} />
    </div>
  )
}

/** When a window resets: the time today, else the day ("13:40", "06 Dec"; #190). */
function resetLabel(at: number, now: number): string {
  const d = new Date(at)
  return at - now < 20 * 3_600_000 ? clockTime(d, { hourCycle: 'h23' }) : fmtDayMonth(at)
}

function UsageWindow({
  name,
  w,
  now,
  mark,
  shows
}: {
  name: string
  w: UsageWin
  now: number
  mark: number
  shows: UsageShows
}) {
  const pct = Math.round(w.utilization * 100)
  const sev = pct >= 95 ? ' full' : pct >= 80 ? ' hot' : ''
  // Settings → Usage shows: the bar and number are what is left, the mark where that runs low.
  const bar = shownPct(pct, shows)
  return (
    <span className={`su-win${sev}`}>
      <span>{name}</span>
      <span className="su-meter">
        <i style={{ width: `${Math.min(bar, 100)}%` }} />
        <b style={{ left: `${shownPct(mark, shows)}%` }} />
      </span>
      <span className="su-pct">{bar}%</span>
      <span className="su-at">{resetLabel(w.resetsAt, now)}</span>
    </span>
  )
}

/**
 * Usage under New chat and Search (#75): the account of the chat under the pointer, else of the
 * focused one, else the one new chats use. A line per
 * window (5-hour, week) with its reset, colour only near the limit, and where auto-switch
 * (#61) would go. Opens the Usage screen.
 */
function SidebarUsage() {
  const actions = useActions()
  const on = useApp((s) => s.view === 'usage')
  const limit = useSessionLimit(true)
  const accounts = useApp((s) => s.config.accounts)
  const limits = useApp((s) => s.usage.limits)
  const auto = useApp((s) => s.config.settings.autoSwitchMode !== 'off')
  const at = useApp((s) => s.config.settings.autoSwitchAt)
  const order = usePref('switchOrder')
  const shows = usePref('usageShows')
  const now = useTicker(60_000)
  const account = accounts.find((a) => a.id === limit.account?.id) ?? null
  const lim = account ? limits[account.id] : undefined
  const five = liveWindow(lim?.fiveHour ?? null, now)
  const week = liveWindow(lim?.sevenDay ?? null, now)
  const next = account && auto ? nextAccount(accounts, account, limits, now, at, order) : null
  return (
    <button
      className={`side-use${on ? ' on' : ''}`}
      aria-current={on ? 'page' : undefined}
      aria-label={`${sessionLimitLabel(limit, shows)}; open the Usage screen`}
      title={sessionLimitLabel(limit, shows)}
      onClick={() => actions.setView('usage')}
    >
      <span className="su-hd">
        {account ? (
          <ProviderLogo cli={account.cli} fallbackName={account.name} size={12} />
        ) : (
          <IconGauge small />
        )}
        <span className="su-nm">{account?.name ?? 'Usage'}</span>
        <IconChevron small className="su-go" />
      </span>
      {five ? <UsageWindow name="5h" w={five} now={now} mark={at} shows={shows} /> : null}
      {week ? <UsageWindow name="week" w={week} now={now} mark={at} shows={shows} /> : null}
      {!five && !week ? (
        <span className="su-ft">
          {account && !limitAccounts([account]).length
            ? 'no limits from this agent'
            : 'no limits yet'}
        </span>
      ) : null}
      {(five || week) && next ? (
        <span className="su-ft">
          at {shownPct(at, shows)}%{shows === 'left' ? ' left' : ''} switches to <b>{next.name}</b>
        </span>
      ) : null}
    </button>
  )
}

const PLAN_LABEL = { free: 'Free', pro: 'Pro', team: 'Team' } as const

/**
 * The footer. Signed in to a Wraithgrid account: that profile (the menu still switches which
 * agent CLI account new chats use). Without accounts (Electron build): the agent CLI account.
 */
function AccountSwitcher({ compact }: { compact: boolean }) {
  const actions = useActions()
  const cloudAccount = useCloud()
  const me = cloudAccount?.status?.user ?? null
  const photo = useUserPhoto()
  const folders = useApp((s) => s.config.accountFolders.length > 0)
  const accounts = useApp((s) => s.config.accounts)
  const defaultId = useApp((s) => s.config.settings.defaultAccountId)
  const [menu, setMenu] = useState<{ at: MenuPoint; width: number } | null>(null)
  const current = accounts.find((a) => a.id === defaultId) ?? accounts[0]
  const plans = useApp((s) => s.accountInfo)
  const plan = (current ? plans[current.id]?.info?.plan : null) ?? null
  const running = useRunningCount()
  const open = (e: MouseEvent<HTMLButtonElement>): void => {
    const r = e.currentTarget.getBoundingClientRect()
    // Sits on top of the button, as wide as it (a little wider than the icon rail's).
    setMenu({ at: { x: r.left, y: r.top - 6 }, width: Math.max(r.width, 270) })
  }
  const label = current ? current.name : 'No account'
  return (
    <>
      <button
        className={`acct-sw${compact ? ' compact' : ''}${menu ? ' open' : ''}`}
        aria-label={
          me ? `${me.name}, ${PLAN_LABEL[me.plan]} plan. Account menu` : `${label}. Account menu`
        }
        aria-haspopup="menu"
        title={compact ? (me ? `${me.name} · ${me.email}` : label) : undefined}
        onClick={open}
      >
        {me ? (
          <UserAvatar name={me.name} size={26} photo={photo} />
        ) : current ? (
          <AccountAvatar cli={current.cli} name={current.name} size={26} />
        ) : (
          <span className="acct-none">
            <IconUserPlus small />
          </span>
        )}
        {compact ? null : me ? (
          <>
            <span className="acct-txt">
              <span className="acct-nm">{me.name}</span>
              <span className="acct-sub">
                <span>
                  {PLAN_LABEL[me.plan]} plan
                  {me.status === 'past_due' ? ' · payment due' : ''}
                </span>
              </span>
            </span>
            <IconChevron small className="acct-chev" />
          </>
        ) : (
          <>
            <span className="acct-txt">
              <span className="acct-nm">{label}</span>
              <span className="acct-sub">
                <span>
                  {accounts.length === 0
                    ? 'Add one to start'
                    : current && !current.signedIn
                      ? 'Login needed'
                      : `${plan ?? `${accounts.length} account${accounts.length === 1 ? '' : 's'}`}`}
                </span>
              </span>
            </span>
            <IconChevron small className="acct-chev" />
          </>
        )}
      </button>
      {menu ? (
        <ContextMenu
          at={menu.at}
          width={menu.width}
          above
          className="acct-menu"
          label="Accounts"
          onClose={() => setMenu(null)}
          items={[
            ...(me
              ? [
                  {
                    label: 'Edit profile',
                    icon: <IconUser small />,
                    onSelect: () => actions.openModal({ kind: 'profile' })
                  }
                ]
              : []),
            accounts.length || folders
              ? {
                  label: me ? 'Agent accounts' : 'Manage accounts',
                  icon: <IconUsers small />,
                  note: accounts.some((a) => !a.signedIn)
                    ? 'Login needed'
                    : String(accounts.length),
                  noteWarn: accounts.some((a) => !a.signedIn),
                  onSelect: () => actions.setView('accounts')
                }
              : {
                  label: me ? 'Add an agent account' : 'New account',
                  icon: <IconUserPlus small />,
                  onSelect: () => actions.setAccountsMode('add')
                },
            {
              label: 'Usage',
              icon: <IconGauge small />,
              onSelect: () => actions.setView('usage')
            },
            {
              label: 'Running',
              icon: <IconActivity small />,
              note: running ? String(running) : undefined,
              onSelect: () => actions.setView('running')
            },
            {
              label: 'Settings',
              icon: <IconSettings small />,
              onSelect: () => actions.setView('settings')
            },
            ...(cloudAccount
              ? [
                  {
                    label: 'Send feedback',
                    icon: <IconFeedback small />,
                    onSelect: () => actions.openModal({ kind: 'feedback' })
                  }
                ]
              : []),
            ...(me && cloudAccount
              ? [
                  {
                    label: 'Sign out',
                    icon: <IconLogin small />,
                    divider: true,
                    note: me.email,
                    onSelect: () => void cloudAccount.cloud.signOut()
                  }
                ]
              : [])
          ]}
        />
      ) : null}
    </>
  )
}

/** Compact project navigation retains identity and work state when the sidebar is collapsed. */
function RailProject({ w }: { w: Workspace }) {
  const actions = useActions()
  const on = useApp((s) => s.config.activeWorkspace === w.id)
  const working = useApp((s) =>
    w.panes.some((p) =>
      ['running', 'starting', 'background'].includes(s.runtime[p.id]?.status ?? '')
    )
  )
  return (
    <button
      className={`rail-ws${on ? ' on' : ''}${working ? ' working' : ''}`}
      data-ws={w.id}
      aria-label={`Open project ${w.name}${working ? ', working' : ''}`}
      aria-current={on ? 'page' : undefined}
      title={`${w.name}${working ? ' · working' : ''}`}
      onClick={() => actions.openProject(w.id)}
    >
      <ProjectIcon icon={w.icon} size={20} />
    </button>
  )
}

/** What the status bar says about updates, where it is off (#175). */
function UpdateNotice() {
  const actions = useActions()
  const update = useApp((s) =>
    s.update.result?.status === 'available' ? s.update.result.latest.version : null
  )
  const updatedTo = useApp((s) => s.update.updatedTo)
  if (!update && !updatedTo) return null
  return (
    <div className="side-upd">
      <button
        className="upd"
        onClick={() => {
          actions.showUpdates()
          if (updatedTo) actions.dismissUpdated()
        }}
      >
        {updatedTo ? `Updated to ${updatedTo} · See what’s new` : `Update available: ${update}`}
      </button>
      {updatedTo ? (
        <button
          className="upd-x"
          aria-label="Dismiss"
          title="Dismiss"
          onClick={actions.dismissUpdated}
        >
          ×
        </button>
      ) : null}
    </div>
  )
}

function SidebarMeta() {
  const workspace = useApp(activeWorkspace)
  const paneCount = workspace.panes.length
  const accounts = new Set(workspace.panes.flatMap((p) => (p.accountId ? [p.accountId] : []))).size
  const version = useApp((s) => s.info.version)
  return (
    <div className="side-meta">
      <span>
        {paneCount} {paneCount === 1 ? 'pane' : 'panes'}
      </span>
      <span>
        {accounts} {accounts === 1 ? 'account' : 'accounts'}
      </span>
      {version ? <span className="side-version">v{version}</span> : null}
    </div>
  )
}

export function Sidebar() {
  const actions = useActions()
  const savedCollapsed = useApp((s) => s.config.settings.sidebarCollapsed)
  const activeWs = useApp((s) => s.config.activeWorkspace)
  // A narrow window shows the rail; expanding it opens the full sidebar over the content
  // (a drawer) without changing the saved choice.
  const narrow = useNarrow()
  const [drawer, setDrawer] = useState(false)
  if (drawer && !narrow) setDrawer(false)
  const collapsed = narrow ? !drawer : savedCollapsed
  const toggle = narrow ? (): void => setDrawer(!drawer) : actions.toggleSidebar
  const width = useApp((s) => s.config.settings.sidebarWidth)
  const usageCard = usePref('showUsageCard')
  const statusBar = usePref('statusBar')
  const sideRef = useRef<HTMLElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const indRef = useRef<HTMLDivElement>(null)
  const config = useApp((s) => s.config)
  const view = useApp((s) => s.view)
  const projectOrder = usePref('projectOrder')
  const manual = projectOrder === 'manual'
  const working = usePref('workingSection')
  const sideStyle = usePref('sidebarStyle')
  const runningCount = useRunningCount()
  // Settings → Project order: worked out in the selector, so only a new order renders.
  const orderKey = useApp((s) =>
    orderProjects(s.config.workspaces, projectOrder, (id) => s.runtime[id]?.activeAt)
      .map((w) => w.id)
      .join('\n')
  )
  const workspaces = (() => {
    const byId = new Map(config.workspaces.map((w) => [w.id, w]))
    return orderKey.split('\n').flatMap((id) => byId.get(id) ?? [])
  })()

  // The project holding the focused chat opens its dropdown (#67), once per focus change.
  const focusWs = useApp(
    (s) => s.config.workspaces.find((w) => w.panes.some((p) => p.id === s.focusedPaneId))?.id
  )
  const { store } = useServices()
  useEffect(() => {
    const st = store.getState()
    const open = st.config.settings.sidebarOpenProjects
    if (focusWs && !open.includes(focusWs))
      st.updateSettings({ sidebarOpenProjects: [...open, focusWs] })
  }, [focusWs, store])

  // The drawer closes once you go somewhere, or on Escape.
  const place = `${view}:${activeWs}`
  const [lastPlace, setLastPlace] = useState(place)
  if (place !== lastPlace) {
    setLastPlace(place)
    setDrawer(false)
  }
  useEffect(() => {
    if (!drawer) return
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') setDrawer(false)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [drawer])
  const toggleLabel = collapsed ? 'Expand sidebar' : 'Collapse sidebar'
  const newLabel = 'New chat'

  // While the width animates, the content keeps a fixed width (`.moving`) so it is revealed
  // or clipped instead of reflowing. Only then: at rest it must fit beside a scrollbar.
  const [shown, setShown] = useState(collapsed)
  const [moving, setMoving] = useState(false)
  if (shown !== collapsed) {
    setShown(collapsed)
    setMoving(true)
  }
  useEffect(() => {
    if (!moving) return
    const t = setTimeout(() => setMoving(false), SIDE_MOVE_MS)
    return () => clearTimeout(t)
  }, [moving, collapsed])

  const newPane = (): void => actions.openModal({ kind: 'newPane', slotId: null })
  const search = (): void => actions.openModal({ kind: 'palette' })

  // One highlight that slides to the selected row: the focused chat if its project is open,
  // else the active project. Moved by style, not state, so it never re-renders the list.
  const placeMarker = useRef<() => void>(() => {})
  useLayoutEffect(() => {
    const list = listRef.current
    const ind = indRef.current
    if (!list || !ind) return
    const place = (): void => {
      const on = list.querySelector<HTMLElement>('.ws-row.on')
      const row = on?.closest<HTMLElement>('.ws-wrap') ?? on
      if (!row) {
        ind.style.opacity = '0'
        return
      }
      const top =
        row.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop
      ind.style.opacity = '1'
      ind.style.transform = `translateY(${top}px)`
      ind.style.height = `${row.offsetHeight}px`
      ind.style.left = `${row.getBoundingClientRect().left - list.getBoundingClientRect().left}px`
      ind.style.width = `${row.offsetWidth}px`
    }
    place()
    placeMarker.current = place
    const ro = new ResizeObserver(place)
    ro.observe(list)
    return () => {
      ro.disconnect()
      placeMarker.current = () => {}
    }
  }, [view, config, collapsed, width])

  // Arranged by hand (#179): drag, menu or keyboard; said aloud once it is done.
  const [said, setSaid] = useState('')
  const ids = workspaces.map((w) => w.id)
  const { onPointerDown, move } = useReorder({
    listRef,
    ids,
    stamp: `${collapsed}:${workspaces
      .map((w) => `${w.id}=${w.name}`)
      .sort()
      .join()}`,
    onMove: (id, to) => {
      actions.moveWorkspace(id, to)
      const after = store.getState().config.workspaces
      const at = after.findIndex((w) => w.id === id)
      if (at !== ids.indexOf(id))
        setSaid(`Moved ${after[at]!.name} to ${at + 1} of ${after.length}`)
    },
    onSettled: () => placeMarker.current()
  })

  return (
    <>
      <aside
        ref={sideRef}
        className={`side${collapsed ? ' col' : ''}${moving ? ' moving' : ''}${narrow && drawer ? ' drawer' : ''}`}
        aria-label="Sidebar"
        data-side-style={sideStyle === 'list' ? undefined : sideStyle}
        style={{ '--side-width': `${width}px` } as CSSProperties}
      >
        <div className="side-hd">
          {collapsed ? null : <span className="side-brand">Wraithgrid</span>}
          <button
            className="icon-btn"
            aria-label={toggleLabel}
            title={toggleLabel}
            onClick={toggle}
          >
            <IconSidebar />
          </button>
        </div>

        <span className="sr-only" role="status" aria-label="Project order">
          {said}
        </span>
        {collapsed ? (
          <>
            <div
              className="rail"
              ref={listRef}
              onPointerDown={manual ? onPointerDown : undefined}
              onDragStart={noDrag}
            >
              <button
                className="icon-btn"
                aria-label={`${newLabel} (${SHORTCUT_HINT.newPane})`}
                title={`${newLabel} (${SHORTCUT_HINT.newPane})`}
                onClick={newPane}
              >
                <IconCompose />
              </button>
              <button
                className="icon-btn"
                aria-label={`Search (${SHORTCUT_HINT.palette})`}
                title={`Search (${SHORTCUT_HINT.palette})`}
                onClick={search}
              >
                <IconSearch />
              </button>
              <button
                className={`icon-btn${view === 'usage' ? ' on' : ''}`}
                aria-label="Usage"
                title="Usage"
                onClick={() => actions.setView('usage')}
              >
                <IconGauge />
              </button>
              <button
                className={`icon-btn${view === 'running' ? ' on' : ''}`}
                aria-label={runningCount ? `Running, ${runningCount}` : 'Running'}
                title={runningCount ? `Running (${runningCount})` : 'Running'}
                onClick={() => actions.setView('running')}
              >
                <IconActivity />
              </button>
              <div className="rail-sep" />
              {workspaces.map((w) => (
                <RailProject key={w.id} w={w} />
              ))}
            </div>
            <div className="side-ft">
              <AccountSwitcher compact />
            </div>
          </>
        ) : (
          <>
            <nav className="side-nav" aria-label="Quick actions">
              <button
                className="nav-row"
                onClick={newPane}
                title={`${newLabel} (${SHORTCUT_HINT.newPane})`}
              >
                <IconCompose />
                <span>{newLabel}</span>
                <kbd>{SHORTCUT_HINT.newPane}</kbd>
              </button>
              <button
                className="nav-row"
                onClick={search}
                title={`Search (${SHORTCUT_HINT.palette})`}
              >
                <IconSearch />
                <span>Search</span>
                <kbd>{SHORTCUT_HINT.palette}</kbd>
              </button>
              <button
                className={`nav-row${view === 'scheduled' ? ' on' : ''}`}
                aria-current={view === 'scheduled' ? 'page' : undefined}
                onClick={() => actions.setView('scheduled')}
                title="Scheduled chats"
              >
                <IconClock />
                <span>Scheduled</span>
              </button>
              <button
                className={`nav-row${view === 'running' ? ' on' : ''}`}
                aria-current={view === 'running' ? 'page' : undefined}
                aria-label={runningCount ? `Running, ${runningCount}` : 'Running'}
                onClick={() => actions.setView('running')}
                title="What runs in the background, with Stop"
              >
                <IconActivity />
                <span>Running</span>
                {runningCount ? <span className="nav-n">{runningCount}</span> : null}
              </button>
            </nav>
            <div
              className={`sec side-list${manual && workspaces.length > 1 ? ' sortable' : ''}`}
              ref={listRef}
              onPointerDown={manual ? onPointerDown : undefined}
              onDragStart={noDrag}
            >
              <div className="side-ind" ref={indRef} aria-hidden="true" />
              <PinnedChats />
              {working ? <WorkingChats /> : null}
              <div className="sec-hd">
                <span>Projects</span>
                <button
                  onClick={() => actions.openModal({ kind: 'newProject' })}
                  title="New project"
                  aria-label="New project"
                >
                  <IconPlus small />
                </button>
              </div>
              {workspaces.map((w, i) => (
                <WorkspaceRow key={w.id} w={w} index={i} manual={manual} onMove={move} />
              ))}
            </div>
            {usageCard ? <SidebarUsage /> : null}
            <div className="side-ft">
              {statusBar ? null : <UpdateNotice />}
              <AccountSwitcher compact={false} />
              {statusBar ? <SidebarMeta /> : null}
            </div>
          </>
        )}
      </aside>
      {narrow && drawer ? (
        <div className="side-scrim" aria-hidden="true" onClick={() => setDrawer(false)} />
      ) : null}
      {collapsed || narrow ? null : (
        <EdgeResizer
          target={sideRef}
          cssVar="--side-w"
          edge="right"
          min={SIDEBAR_WIDTH_MIN}
          max={SIDEBAR_WIDTH_MAX}
          label="Resize sidebar"
          onCommit={(w) => actions.updateSettings({ sidebarWidth: w })}
          onReset={() => actions.updateSettings({ sidebarWidth: SIDEBAR_WIDTH_DEFAULT })}
        />
      )}
    </>
  )
}
