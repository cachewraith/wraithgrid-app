import { useRef, useState, type MouseEvent } from 'react'
import { useActions, useApp, useServices } from '../app/services'
import { activeWorkspace, soloPaneId } from '../app/store'
import { SHORTCUT_HINT } from '../app/shortcuts'
import { PRESETS, detectPreset, type PresetId } from '../layout/presets'
import { paneIds } from '../layout/tree'
import {
  IconBack,
  IconFeedback,
  IconKeyboard,
  IconPreset1,
  IconPreset2,
  IconPreset3,
  IconPreset4,
  IconPreset6,
  IconMods,
  IconServer,
  IconMore,
  IconSettings,
  IconUnzoom,
  IconZoom
} from './icons'
import { ContextMenu, type MenuItem, type MenuPoint } from './ContextMenu'
import { GitButton } from './GitButton'
import { ActionsButton } from './ActionsButton'
import { useTitleDoubleClick, WindowControls } from './TitleBar'
import { UsageButton } from './UsageView'
import { useSegThumb } from '../lib/seg-thumb'

export const PRESET_ICON: Record<PresetId, () => React.JSX.Element> = {
  '1': () => <IconPreset1 />,
  '2': () => <IconPreset2 />,
  '4': () => <IconPreset4 />,
  '3': () => <IconPreset3 />,
  '6': () => <IconPreset6 />
}

export function TopBar() {
  const actions = useActions()
  const ws = useApp(activeWorkspace)
  const view = useApp((s) => s.view)
  const zoomedId = useApp((s) => s.zoomedPaneId)

  const shown = paneIds(ws.layout)
  const hiddenCount = ws.panes.length - shown.length
  const zoomedPane = zoomedId ? ws.panes.find((p) => p.id === zoomedId) : undefined
  const solo = useApp((s) => soloPaneId(s) !== null)
  const onDoubleClick = useTitleDoubleClick()

  // One chat on screen: its own header is the top row (#89).
  if (solo) return null

  if (view === 'project') {
    return (
      <header className="top" onDoubleClick={onDoubleClick}>
        <span className="top-title">{ws.name}</span>
        <span className="top-sub">Project</span>
        <ActionsButton />
        <div className="top-sp" />
        {ws.panes.length ? (
          <button className="btn" onClick={() => actions.setView('grid')}>
            Open chats
            <span className="top-cnt">{ws.panes.length}</span>
          </button>
        ) : null}
        <UtilityButtons />
      </header>
    )
  }

  if (view !== 'grid') {
    return (
      <header className="top" onDoubleClick={onDoubleClick}>
        <button
          className="btn gh"
          onClick={() => actions.setView('grid')}
          style={{ padding: '0 8px' }}
        >
          <IconBack />
          {ws.name}
        </button>
        <div className="vsep" />
        <span className="top-title">
          {view === 'accounts'
            ? 'Accounts'
            : view === 'mods'
              ? 'Mods'
              : view === 'mcp'
                ? 'MCP servers'
                : view === 'usage'
                  ? 'Usage'
                  : view === 'running'
                    ? 'Running'
                    : view === 'scheduled'
                      ? 'Scheduled'
                      : view === 'race'
                        ? 'Race'
                        : 'Settings'}
        </span>
        <div className="top-sp" />
        <UtilityButtons />
      </header>
    )
  }

  if (zoomedPane) {
    const cells = shown.slice(0, 8)
    const cols =
      cells.length >= 5 ? 4 : cells.length === 3 ? 3 : Math.max(1, Math.min(cells.length, 2))
    return (
      <header className="top" onDoubleClick={onDoubleClick}>
        <span className="top-title">{zoomedPane.title}</span>
        <span className="top-sub">zoomed · {ws.name}</span>
        <GitButton />
        <div className="top-sp" />
        <div
          className="minimap"
          style={{ gridTemplateColumns: `repeat(${cols}, 1fr)` }}
          aria-hidden="true"
        >
          {(cells.length ? cells : [zoomedPane.id]).map((id) => (
            <span key={id} className={id === zoomedPane.id ? 'on' : ''} />
          ))}
        </div>
        <button
          className="btn pri"
          onClick={() => actions.toggleZoom()}
          title={`Back to grid (${SHORTCUT_HINT.zoom})`}
        >
          <IconUnzoom />
          Back to grid<kbd>{SHORTCUT_HINT.zoom}</kbd>
        </button>
        <div className="vsep" />
        <UtilityButtons />
      </header>
    )
  }

  const empty = !ws.layout
  return (
    <header className="top" onDoubleClick={onDoubleClick}>
      <ProjectLink />
      <span className="top-chip">
        {empty ? 'No chats yet' : `${ws.panes.length} ${ws.panes.length === 1 ? 'chat' : 'chats'}`}
      </span>
      {hiddenCount > 0 ? <HiddenChip count={hiddenCount} /> : null}
      <GitButton />
      <ActionsButton />
      <div className="top-sp" />
      {empty ? null : (
        <LayoutPresets>
          <span className="seg-sep" aria-hidden="true" />
          <button
            className="seg-btn"
            onClick={() => actions.toggleZoom()}
            disabled={ws.panes.length === 0}
            aria-label={`Zoom focused pane (${SHORTCUT_HINT.zoom})`}
            title={`Zoom focused pane (${SHORTCUT_HINT.zoom})`}
          >
            <IconZoom />
          </button>
        </LayoutPresets>
      )}
      <UtilityButtons />
    </header>
  )
}

/** Back to the project's overview, under its name. */
export function ProjectLink() {
  const actions = useActions()
  const ws = useApp(activeWorkspace)
  return (
    <button
      className="top-link"
      title="Project overview: open chats and history"
      onClick={() => actions.openProject(ws.id)}
    >
      <IconBack />
      <span className="top-title">{ws.name}</span>
    </button>
  )
}

/** Panes left out of the layout, one click from coming back. */
export function HiddenChip({ count }: { count: number }) {
  const actions = useActions()
  return (
    <button
      className="hidden-chip"
      onClick={actions.showAllPanes}
      title="Show all panes in the grid"
    >
      +{count} hidden
    </button>
  )
}

/** The layout preset buttons (and whatever follows them in the same group). */
export function LayoutPresets({
  children,
  className
}: {
  children?: React.ReactNode
  className?: string
}) {
  const actions = useActions()
  const preset = useApp((s) => detectPreset(activeWorkspace(s).layout))
  const ref = useRef<HTMLDivElement>(null)
  useSegThumb(ref, preset)
  return (
    <div
      className={`seg thumb${className ? ` ${className}` : ''}`}
      role="group"
      aria-label="Layout preset"
      ref={ref}
    >
      {PRESETS.map((p) => (
        <button
          key={p.id}
          className={`seg-btn${preset === p.id ? ' on' : ''}`}
          aria-pressed={preset === p.id}
          aria-label={p.label}
          title={p.label}
          onClick={() => actions.applyPreset(p.id)}
        >
          {PRESET_ICON[p.id]()}
        </button>
      ))}
      {children}
    </div>
  )
}

/**
 * The layout presets as one "Layout" button with a menu: a lone chat's row shows it in place
 * of the preset buttons when it runs short (refresh.css), so the title and branch keep room.
 */
export function LayoutMenu() {
  const actions = useActions()
  const preset = useApp((s) => detectPreset(activeWorkspace(s).layout))
  const [menu, setMenu] = useState<MenuPoint | null>(null)
  const current = PRESETS.find((p) => p.id === preset)
  const label = `Layout${current ? `: ${current.label}` : ''}`
  return (
    <>
      <button
        className={`top-git lay-menu${menu ? ' open' : ''}`}
        aria-label={label}
        aria-haspopup="menu"
        title={label}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          setMenu({ x: r.right - 200, y: r.bottom + 6 })
        }}
      >
        {current ? PRESET_ICON[current.id]() : <IconPreset4 />}
        <span className="top-git-b">Layout</span>
      </button>
      {menu ? (
        <ContextMenu
          at={menu}
          width={200}
          label="Layout"
          onClose={() => setMenu(null)}
          items={PRESETS.map((p) => ({
            label: p.label,
            icon: PRESET_ICON[p.id](),
            checked: p.id === preset,
            onSelect: () => actions.applyPreset(p.id)
          }))}
        />
      ) : null}
    </>
  )
}

/** Shortcuts, Mods and Settings: the More menu's items (also the lone chat's ⋯, #89). */
export function utilityItems(
  actions: ReturnType<typeof useActions>,
  feedback: boolean
): MenuItem[] {
  return [
    ...(feedback
      ? [
          {
            label: 'Send feedback',
            icon: <IconFeedback small />,
            onSelect: () => actions.openModal({ kind: 'feedback' })
          }
        ]
      : []),
    {
      label: 'Keyboard shortcuts',
      kbd: SHORTCUT_HINT.shortcuts,
      icon: <IconKeyboard small />,
      onSelect: () => actions.openModal({ kind: 'shortcuts' })
    },
    { label: 'Mods', icon: <IconMods small />, onSelect: () => actions.setView('mods') },
    { label: 'MCP servers', icon: <IconServer small />, onSelect: () => actions.setView('mcp') },
    {
      label: 'Settings',
      icon: <IconSettings small />,
      onSelect: () => actions.setView('settings')
    }
  ]
}

/** Shortcuts, Mods and Settings behind one button: they are also in the account menu. */
function UtilityButtons() {
  const actions = useActions()
  const { api } = useServices()
  const [menu, setMenu] = useState<{ at: MenuPoint; width: number } | null>(null)
  const open = (e: MouseEvent<HTMLButtonElement>): void => {
    const r = e.currentTarget.getBoundingClientRect()
    // Right-aligned under the button.
    setMenu({ at: { x: r.right - 260, y: r.bottom + 6 }, width: 260 })
  }
  return (
    <>
      <UsageButton />
      <button
        className={`icon-btn top-more${menu ? ' open' : ''}`}
        aria-label="More"
        aria-haspopup="menu"
        title="More"
        onClick={open}
      >
        <IconMore />
      </button>
      {menu ? (
        <ContextMenu
          at={menu.at}
          width={menu.width}
          className="top-menu"
          label="More"
          onClose={() => setMenu(null)}
          items={utilityItems(actions, !!api.cloud)}
        />
      ) : null}
      <WindowControls />
    </>
  )
}
