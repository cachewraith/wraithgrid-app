// The settings screen's pages (#174). An option is listed here once it does something.
import { useId, useMemo, useState, type FC, type KeyboardEvent } from 'react'
import {
  CHAT_EFFORTS,
  CHAT_MODE_HINT,
  CHAT_MODE_LABEL,
  EFFORT_LABEL,
  type ChatEffort,
  type ChatMode
} from '@shared/chat'
import { contractHome } from '@shared/paths'
import { UI_ZOOM_STEPS, stepZoom, type AutoSwitchMode, type CloseMode } from '@shared/types'
import { IS_MAC, chord } from '../../app/shortcuts'
import { useActions, useApp, usePref, useServices } from '../../app/services'
import { useCloud } from '../../app/cloud'
import { playSound } from '../../lib/sounds'
import { UpdatesCard, WhatsNew } from '../AboutView'
import { AccountsView } from '../AccountsView'
import { CloudAccountRow } from '../CloudAccountRow'
import { McpView } from '../McpView'
import { ModsView } from '../ModsView'
import { RelayAccessRow } from '../RelayAccessRow'
import { Select } from '../Select'
import {
  IconBell,
  IconBranch,
  IconChat,
  IconClose,
  IconData,
  IconFolder,
  IconGauge,
  IconGlobe,
  IconInfo,
  IconKeyboard,
  IconMods,
  IconMonitor,
  IconServer,
  IconSettings,
  IconSun,
  IconTerminal,
  IconTool,
  IconUser,
  IconUsers
} from '../icons'
import {
  AccentRow,
  ClaudeBinaryRow,
  CliPathsRow,
  CliRow,
  FALLBACK_MODELS,
  FontRow,
  MachinesRow,
  PaletteRow,
  SharedRow,
  ShellRow,
  ThemeRow
} from './OldRows'
import { KeymapList } from './KeymapRows'
import type { SettingsPageId } from '../../lib/settings-page'
import type { SidebarStyle } from '../../lib/sidebar-style'
import { Row, Stepper, Switch, item, prefPick, prefStep, prefSwitch, type Item } from './rows'
import { ExportRow, ImportRow, LocationRow, ResetRow, SystemDetailsRow } from './DataRows'
import { CliArgsRow, ReadVoiceRow, SnoozePresetsRow } from './ExtraRows'

export interface SettingsPage {
  id: SettingsPageId
  group: string
  label: string
  desc: string
  icon: FC<{ small?: boolean }>
  sections?: { title?: string; items: Item[] }[]
  /** A screen of its own, shown in place of rows. */
  View?: FC
  /** Only where there is a Wraithgrid account to show (the Tauri app). */
  cloud?: boolean
}

// ---- rows of settings outside prefs ------------------------------------------------------

const CLOSE: { value: CloseMode; label: string }[] = [
  { value: 'ask', label: 'Ask each time' },
  { value: 'keep', label: 'Keep agents running' },
  { value: 'stop', label: 'Stop agents and quit' }
]
function CloseRow() {
  const actions = useActions()
  const mode = useApp((s) => s.config.settings.onWindowClose)
  return (
    <Row
      title="When the window closes"
      desc="Kept agents go on using CPU and your plan. The tray icon brings them back."
    >
      <Select
        label="When the window closes"
        value={mode}
        options={CLOSE}
        onChange={(v) => actions.updateSettings({ onWindowClose: v as CloseMode })}
      />
    </Row>
  )
}

function FolderRow() {
  const { api } = useServices()
  const actions = useActions()
  const saved = useApp((s) => s.config.settings.defaultCwd)
  const home = useApp((s) => s.info.homeDir)
  const [dir, setDir] = useState(saved)
  const set = (v: string): void => {
    setDir(v)
    if (v.trim()) actions.updateSettings({ defaultCwd: v.trim() })
  }
  const browse = async (): Promise<void> => {
    const picked = await api.dialog.pickFolder(dir || '~')
    if (picked) set(contractHome(picked, home))
  }
  return (
    <Row title="Default working directory" desc="Where the folder picker opens.">
      <input
        className="inpt"
        aria-label="Default working directory"
        value={dir}
        onChange={(e) => set(e.target.value)}
        spellCheck={false}
      />
      <button className="btn" onClick={() => void browse()}>
        <IconFolder />
        Browse…
      </button>
    </Row>
  )
}

function PinnedRow() {
  const { api } = useServices()
  const actions = useActions()
  const pins = useApp((s) => s.config.settings.pinnedFolders)
  const home = useApp((s) => s.info.homeDir)
  const add = async (): Promise<void> => {
    const picked = await api.dialog.pickFolder('~')
    const dir = picked ? contractHome(picked, home) : null
    if (dir && !pins.includes(dir) && pins.length < 20)
      actions.updateSettings({ pinnedFolders: [...pins, dir] })
  }
  return (
    <Row title="Pinned folders" desc="Shown first in the New chat folder picker." stack>
      <ul className="set-list" aria-label="Pinned folders">
        {pins.map((p) => (
          <li key={p}>
            <IconFolder small />
            <span className="mono">{p}</span>
            <button
              className="icon-btn"
              aria-label={`Unpin ${p}`}
              title="Unpin"
              onClick={() => actions.updateSettings({ pinnedFolders: pins.filter((x) => x !== p) })}
            >
              <IconClose small />
            </button>
          </li>
        ))}
      </ul>
      <button className="btn" onClick={() => void add()} disabled={pins.length >= 20}>
        Pin a folder…
      </button>
    </Row>
  )
}

function ZoomRow() {
  const actions = useActions()
  const zoom = useApp((s) => s.config.settings.uiZoom)
  return (
    <Row
      title="Interface size"
      desc={`${chord(['mod', '+'])} and ${chord(['mod', '-'])} change it anywhere.`}
    >
      <Stepper
        label="Interface size"
        text={`${Math.round(zoom * 100)}%`}
        min={zoom <= UI_ZOOM_STEPS[0]}
        max={zoom >= UI_ZOOM_STEPS[UI_ZOOM_STEPS.length - 1]!}
        onStep={(d) => actions.updateSettings({ uiZoom: stepZoom(zoom, d) })}
      />
    </Row>
  )
}

function NotifyRow() {
  const id = useId()
  const actions = useActions()
  const on = useApp((s) => s.config.settings.notifyPanes)
  return (
    <Row
      title="Show notifications"
      desc="Desktop notifications for chats you aren't looking at. Click one to open it."
      id={id}
    >
      <Switch
        on={on}
        labelledBy={id}
        onChange={(v) => actions.updateSettings({ notifyPanes: v })}
      />
    </Row>
  )
}

function SoundRow() {
  const actions = useActions()
  const sound = useApp((s) => s.config.settings.prefs.notifySound)
  const volume = useApp((s) => s.config.settings.prefs.notifyVolume)
  const off = useApp((s) => !s.config.settings.notifyPanes)
  return (
    <Row title="Sound" off={off}>
      <Select
        label="Sound"
        value={sound}
        options={[
          { value: 'warm', label: 'Warm' },
          { value: 'soft', label: 'Soft' },
          { value: 'chime', label: 'Chime' },
          { value: 'none', label: 'None' }
        ]}
        onChange={(v) => {
          const next = v as typeof sound
          actions.setPref('notifySound', next)
          playSound(next, 'done', volume)
        }}
      />
    </Row>
  )
}

/** How loud the sound is (#193): saved and played once the slider is let go. */
function VolumeRow() {
  const actions = useActions()
  const prefs = useApp((s) => s.config.settings.prefs)
  const off = useApp(
    (s) => !s.config.settings.notifyPanes || s.config.settings.prefs.notifySound === 'none'
  )
  const [drag, setDrag] = useState<number | null>(null)
  const value = drag ?? prefs.notifyVolume
  const commit = (): void => {
    if (drag === null) return
    actions.setPref('notifyVolume', drag)
    playSound(prefs.notifySound, 'done', drag)
    setDrag(null)
  }
  return (
    <Row title="Volume" off={off}>
      <span className="set-volume">
        <input
          type="range"
          aria-label="Volume"
          min={0}
          max={100}
          step={5}
          value={value}
          disabled={off}
          onChange={(e) => setDrag(Number(e.target.value))}
          onPointerUp={commit}
          onKeyUp={commit}
          onBlur={commit}
        />
        <span className="set-volume-n">{value}%</span>
      </span>
    </Row>
  )
}

/** Appearance → Contrast: muted text and lines, toward the text or the background. */
function ContrastRow() {
  const actions = useActions()
  const value = useApp((s) => s.config.settings.prefs.contrast)
  return (
    <Row title="Contrast" desc="Faint text and lines: 100% is the theme's own.">
      <span className="set-volume">
        <input
          type="range"
          aria-label="Contrast"
          min={50}
          max={200}
          step={10}
          value={value}
          onChange={(e) => actions.setPref('contrast', Number(e.target.value))}
        />
        <span className="set-volume-n">{value}%</span>
      </span>
    </Row>
  )
}

/** Appearance → Sidebar: how chat rows look, with a small drawing of each style. */
const SIDE_STYLES: { value: SidebarStyle; label: string; desc: string }[] = [
  { value: 'list', label: 'List', desc: 'One line per chat' },
  { value: 'cards', label: 'Cards', desc: 'Title, then state and branch' },
  { value: 'compact', label: 'Compact', desc: 'Short rows for many chats' }
]

function SideStylePreview({ style }: { style: SidebarStyle }) {
  if (style === 'cards')
    return (
      <span className="ss-pv cards" aria-hidden="true">
        {[0, 1].map((n) => (
          <span key={n} className="ss-card">
            <span className="ss-row">
              <span className="ss-mk" />
              <i className="t" />
            </span>
            <i className="m" />
          </span>
        ))}
      </span>
    )
  const rows = style === 'compact' ? 6 : 4
  return (
    <span className={`ss-pv ${style}`} aria-hidden="true">
      {Array.from({ length: rows }, (_, n) => (
        <span key={n} className="ss-row">
          {style === 'list' ? <span className="ss-mk" /> : null}
          <i />
        </span>
      ))}
    </span>
  )
}

function SidebarStyleRow() {
  const id = useId()
  const actions = useActions()
  const value = usePref('sidebarStyle')
  const pick = (v: SidebarStyle): void => actions.setPref('sidebarStyle', v)
  const onKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const step =
      e.key === 'ArrowRight' || e.key === 'ArrowDown'
        ? 1
        : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
          ? -1
          : 0
    if (!step) return
    e.preventDefault()
    const at = SIDE_STYLES.findIndex((o) => o.value === value)
    const next = SIDE_STYLES[(at + step + SIDE_STYLES.length) % SIDE_STYLES.length]!
    pick(next.value)
    e.currentTarget.querySelector<HTMLElement>(`[data-v='${next.value}']`)?.focus()
  }
  return (
    <Row title="Sidebar" desc="How chats are listed in the sidebar." id={id} stack>
      <div className="ss-pick" role="radiogroup" aria-labelledby={id} onKeyDown={onKey}>
        {SIDE_STYLES.map((o) => (
          <button
            key={o.value}
            type="button"
            role="radio"
            className="ss-opt"
            data-v={o.value}
            aria-checked={value === o.value}
            tabIndex={value === o.value ? 0 : -1}
            title={o.desc}
            onClick={() => pick(o.value)}
          >
            <SideStylePreview style={o.value} />
            <span>{o.label}</span>
          </button>
        ))}
      </div>
    </Row>
  )
}

function QuietRow() {
  const id = useId()
  const actions = useActions()
  const prefs = useApp((s) => s.config.settings.prefs)
  const off = useApp((s) => !s.config.settings.notifyPanes)
  const on = prefs.quietHours === 'on'
  return (
    <Row title="Quiet hours" desc="Approvals still come through." off={off} id={id}>
      {on ? (
        <>
          <input
            type="time"
            className="inpt time"
            aria-label="Quiet from"
            value={prefs.quietFrom}
            onChange={(e) => e.target.value && actions.setPref('quietFrom', e.target.value)}
          />
          <input
            type="time"
            className="inpt time"
            aria-label="Quiet until"
            value={prefs.quietTo}
            onChange={(e) => e.target.value && actions.setPref('quietTo', e.target.value)}
          />
        </>
      ) : null}
      <Switch
        on={on}
        labelledBy={id}
        onChange={(v) => actions.setPref('quietHours', v ? 'on' : 'off')}
      />
    </Row>
  )
}

function ModelRow() {
  const actions = useActions()
  const model = useApp((s) => s.config.settings.chatModel)
  // The first account's own list, once one of its chats has started.
  const known = useApp((s) => {
    const id = s.config.settings.defaultAccountId ?? s.config.accounts[0]?.id
    return (id ? s.accountInfo[id]?.models : undefined) ?? null
  })
  const models = (known?.length ? known : FALLBACK_MODELS).filter((m) => m.value !== 'default')
  return (
    <Row title="Model" desc="Each chat can switch from its message box.">
      <Select
        label="Model"
        value={model ?? ''}
        options={[
          { value: '', label: 'Account default' },
          ...models.map((m) => ({ value: m.value, label: m.label }))
        ]}
        onChange={(v) => actions.updateSettings({ chatModel: v || null })}
      />
    </Row>
  )
}

function EffortRow() {
  const actions = useActions()
  const effort = useApp((s) => s.config.settings.chatEffort)
  return (
    <Row title="Effort" desc="Higher is slower and uses more of your plan.">
      <Select
        label="Effort"
        value={effort ?? ''}
        options={[
          { value: '', label: 'Default' },
          ...CHAT_EFFORTS.map((e) => ({ value: e, label: EFFORT_LABEL[e] }))
        ]}
        onChange={(v) => actions.updateSettings({ chatEffort: (v || null) as ChatEffort | null })}
      />
    </Row>
  )
}

const MODES = ['default', 'acceptEdits', 'plan', 'auto', 'dontAsk'] as const
function ModeRow() {
  const actions = useActions()
  const mode = useApp((s) => s.config.settings.chatMode) ?? 'default'
  return (
    <Row title="Mode" desc={`${CHAT_MODE_HINT[mode]}. Full access is only offered per chat.`}>
      <Select
        label="Mode"
        value={mode}
        options={MODES.map((m) => ({ value: m, label: CHAT_MODE_LABEL[m] }))}
        onChange={(v) =>
          actions.updateSettings({ chatMode: v === 'default' ? null : (v as ChatMode) })
        }
      />
    </Row>
  )
}

const SWITCH: { value: AutoSwitchMode; label: string }[] = [
  { value: 'ask', label: 'Ask first' },
  { value: 'auto', label: 'Automatically' },
  { value: 'off', label: 'Off' }
]
function AutoSwitchRow() {
  const actions = useActions()
  const mode = useApp((s) => s.config.settings.autoSwitchMode)
  return (
    <Row
      title="Switch account"
      desc="The chat carries on, with the whole conversation, as the next account of the same CLI with room."
    >
      <Select
        label="Switch account"
        value={mode}
        options={SWITCH}
        onChange={(v) => actions.updateSettings({ autoSwitchMode: v as AutoSwitchMode })}
      />
    </Row>
  )
}

function SwitchAtRow() {
  const actions = useActions()
  const at = useApp((s) => s.config.settings.autoSwitchAt)
  const off = useApp((s) => s.config.settings.autoSwitchMode === 'off')
  return (
    <Row title="Counts as reached at" off={off}>
      <Select
        label="Counts as reached at"
        value={String(at)}
        options={[...new Set([80, 90, 95, 100, at])]
          .sort((a, b) => a - b)
          .map((p) => ({ value: String(p), label: `${p}%` }))}
        onChange={(v) => actions.updateSettings({ autoSwitchAt: Number(v) })}
      />
    </Row>
  )
}

function UsageLinkRow() {
  const actions = useActions()
  return (
    <Row title="Limits and spend" desc="Every account's windows, and what chats used.">
      <button className="btn" onClick={() => actions.setView('usage')}>
        Open usage
      </button>
    </Row>
  )
}

function GpuRow() {
  const id = useId()
  const actions = useActions()
  const on = useApp((s) => s.config.settings.gpuTerminal)
  return (
    <Row title="Draw with the GPU" desc="Keeps mods that animate all the time smooth." id={id}>
      <Switch
        on={on}
        labelledBy={id}
        onChange={(v) => actions.updateSettings({ gpuTerminal: v })}
      />
    </Row>
  )
}

function BranchPrefixRow() {
  const actions = useActions()
  const prefix = useApp((s) => s.config.settings.prefs.branchPrefix)
  return (
    <Row title="Branch name prefix" desc="Put before the branch of a new worktree, like feat/.">
      <input
        className="inpt"
        aria-label="Branch name prefix"
        value={prefix}
        maxLength={40}
        placeholder="none"
        spellCheck={false}
        onChange={(e) => actions.setPref('branchPrefix', e.target.value.replace(/\s/g, ''))}
      />
    </Row>
  )
}

function WorktreeFolderRow() {
  const { api } = useServices()
  const actions = useActions()
  const saved = useApp((s) => s.config.settings.prefs.worktreeFolder)
  const home = useApp((s) => s.info.homeDir)
  const browse = async (): Promise<void> => {
    const picked = await api.dialog.pickFolder(saved || '~')
    if (picked) actions.setPref('worktreeFolder', contractHome(picked, home))
  }
  return (
    <Row title="Worktree folder" desc="Where new worktrees are made. The ones there now stay.">
      <input
        className="inpt"
        aria-label="Worktree folder"
        value={saved}
        maxLength={1024}
        placeholder="~/.wraithgrid/worktrees"
        spellCheck={false}
        onChange={(e) => actions.setPref('worktreeFolder', e.target.value)}
      />
      <button className="btn" onClick={() => void browse()}>
        <IconFolder />
        Browse…
      </button>
    </Row>
  )
}

function FeedbackRow() {
  const actions = useActions()
  const { api } = useServices()
  if (!api.cloud) return null
  return (
    <Row title="Send feedback" desc="Report a bug or share an idea, with files.">
      <button className="btn" onClick={() => actions.openModal({ kind: 'feedback' })}>
        Send feedback
      </button>
    </Row>
  )
}

function Updates() {
  return <UpdatesCard />
}

function Profile() {
  const account = useCloud()
  return account?.status?.user ? <CloudAccountRow /> : null
}

const notify = (p: unknown, on: boolean): boolean => on

// ---- the pages ---------------------------------------------------------------------------

export const SETTINGS_PAGES: readonly SettingsPage[] = [
  {
    id: 'profile',
    group: '',
    label: 'Profile',
    desc: 'Your Wraithgrid sign-in on this computer.',
    icon: IconUser,
    cloud: true,
    sections: [
      {
        items: [
          item('Profile', Profile, 'photo name password plan sign out email devices computers')
        ]
      }
    ]
  },
  {
    id: 'general',
    group: 'App',
    label: 'General',
    desc: 'Starting, quitting, the sidebar and folders.',
    icon: IconSettings,
    sections: [
      {
        title: 'Starting',
        items: [
          prefSwitch('openAtLogin', 'Open at login', 'Starts Wraithgrid when you sign in.'),
          prefSwitch(
            'startInTray',
            'Start in the tray',
            'The tray icon opens the window. Where there is no tray, the window opens.'
          )
        ]
      },
      {
        title: 'While agents run',
        items: [
          item('When the window closes', CloseRow, 'quit keep agents running tray'),
          prefSwitch('confirmCloseRunning', 'Confirm before closing a running chat'),
          prefSwitch(
            'keepAwake',
            'Keep the computer awake while agents work',
            'The screen may still turn off.'
          ),
          prefSwitch(
            'inAppToasts',
            'Notes in the window',
            'A small note in the corner when another chat finishes, needs approval or nears its limit.'
          )
        ]
      },
      {
        title: 'Quitting and deleting',
        items: [
          prefPick(
            'quitKey',
            `Quit with ${chord(['mod', 'Q'])}`,
            ['At once', 'Hold it a moment', 'Press it twice'],
            IS_MAC
              ? 'Asks about running agents as closing the window does.'
              : 'Asks about running agents as closing the window does. A terminal keeps Ctrl+Q.'
          ),
          prefSwitch(
            'confirmDeleteChat',
            'Confirm before deleting a chat',
            'A deleted chat cannot be reopened.'
          )
        ]
      },
      {
        title: 'Sidebar',
        items: [
          prefPick(
            'projectOrder',
            'Project order',
            ['Manual', 'Recent activity', 'Created'],
            'Projects can be dragged in Manual only.'
          ),
          prefPick(
            'chatOrder',
            'Chat order',
            ['Recent activity', 'Created'],
            'The chats under each project.'
          ),
          prefSwitch(
            'workingSection',
            'Working section',
            'Every chat that works or waits for approval, at the top.'
          ),
          prefPick(
            'usageShows',
            'Usage shows',
            ['Used', 'Left'],
            'The limit bars and numbers here and in the top bar.'
          )
        ]
      },
      {
        title: 'Time',
        items: [prefPick('clock', 'Clock', ['System', '12-hour', '24-hour'], 'Every time shown.')]
      },
      {
        title: 'Folders',
        items: [
          item('Default working directory', FolderRow, 'folder cwd'),
          item('Pinned folders', PinnedRow)
        ]
      },
      {
        title: 'Background activity',
        items: [
          prefPick(
            'activity',
            'Background activity',
            ['Balanced', 'Performance', 'Battery saver'],
            'How often git and usage are checked. Battery saver checks less, and not while the window is hidden.'
          )
        ]
      }
    ]
  },
  {
    id: 'appearance',
    group: 'App',
    label: 'Appearance',
    desc: 'Color, size and motion.',
    icon: IconSun,
    sections: [
      {
        items: [
          item('Theme', ThemeRow, 'color dark light import community customize os system'),
          item('Accent color', AccentRow)
        ]
      },
      {
        title: 'Interface',
        items: [
          item('Interface size', ZoomRow, 'zoom'),
          prefPick('uiFont', 'Interface font', ['From theme']),
          prefPick('uiDensity', 'Density', ['From theme', 'Compact', 'Comfortable', 'Spacious']),
          prefPick('uiCorners', 'Corners', ['From theme', 'Small', 'Medium', 'Large']),
          prefPick('paneStyle', 'Panes', ['One sheet', 'Separate cards']),
          prefPick('uiMotion', 'Animations', ['From theme', 'On', 'Faster', 'Off']),
          prefPick('chatLayout', 'Chat layout', ['From theme', 'Centered lane', 'Classic']),
          item('Contrast', ContrastRow, 'muted faint lines text'),
          prefSwitch('fontSmoothing', 'Smooth text', 'Off: the system draws text its own way.'),
          prefSwitch('translucentMenus', 'Translucent menus', 'Can be slow on some graphics.')
        ]
      },
      {
        title: 'Chats',
        items: [
          prefPick('chatWidth', 'Chat width', ['Comfortable', 'Wide', 'Full width']),
          prefPick(
            'effortDisplay',
            'Effort in the message box',
            ['Name', 'Bars'],
            'Bars as a narrow message box shows them.'
          ),
          prefPick('codeFont', 'Code font', ['From theme'], 'Code in chats.'),
          prefPick(
            'codeTextSize',
            'Code text size',
            ['From theme', '11 px', '12 px', '13 px', '14 px', '15 px'],
            'Code blocks, commands and diffs in chats.'
          )
        ]
      },
      {
        title: 'Around the chats',
        items: [
          prefSwitch('showUsageCard', 'Usage in the sidebar'),
          item('Sidebar', SidebarStyleRow, 'sidebar style list cards compact rows chats'),
          prefSwitch('showChatCounts', 'Chat counts on projects'),
          prefSwitch('statusBar', 'Status bar', 'Counts, version and shortcuts.')
        ]
      }
    ]
  },
  {
    id: 'notifications',
    group: 'App',
    label: 'Notifications',
    desc: 'When Wraithgrid may interrupt you.',
    icon: IconBell,
    sections: [
      { items: [item('Show notifications', NotifyRow)] },
      {
        title: 'Notify me when',
        items: [
          prefSwitch('notifyFinished', 'A chat finishes', undefined, notify),
          prefSwitch('notifyApproval', 'A chat needs approval', undefined, notify),
          prefSwitch('notifyLimit', 'An account nears its limit', undefined, notify),
          prefSwitch('notifyLogin', 'An account needs a login', undefined, notify)
        ]
      },
      {
        title: 'Delivery',
        items: [
          item('Sound', SoundRow, 'chime warm'),
          item('Volume', VolumeRow, 'sound loud quiet'),
          prefSwitch(
            'notifyBackgroundOnly',
            'Only when the window is in the background',
            "For the popups. The sound still plays for a chat that isn't in view.",
            notify
          ),
          item('Quiet hours', QuietRow, 'night do not disturb')
        ]
      }
    ]
  },
  {
    id: 'keyboard',
    group: 'App',
    label: 'Keyboard',
    desc: 'The key of every command, and where it works.',
    icon: IconKeyboard,
    sections: [
      {
        items: [
          item('Keyboard shortcuts', KeymapList, 'keys binding chord keymap focus F6 when terminal')
        ]
      }
    ]
  },
  {
    id: 'accounts',
    group: 'Agents',
    label: 'Accounts',
    desc: 'Agent CLI accounts on this computer.',
    icon: IconUsers,
    View: AccountsView
  },
  {
    id: 'chat',
    group: 'Agents',
    label: 'Chat',
    desc: 'What new chats start with and how they read.',
    icon: IconChat,
    sections: [
      {
        title: 'New chats',
        items: [
          item('Model', ModelRow),
          item('Effort', EffortRow, 'thinking'),
          item('Mode', ModeRow, 'permission approval plan')
        ]
      },
      {
        title: 'Message box',
        items: [
          prefPick(
            'sendWith',
            'Send with',
            ['Enter', chord(['mod', 'Enter']), `Enter, ${chord(['mod', 'Enter'])} past one line`],
            'The other one starts a new line.'
          ),
          prefPick(
            'whileWorking',
            'Message sent while it works',
            ['Joins the turn', 'Waits for the turn to end'],
            'claude and codex can take it into the turn. Others always wait.'
          ),
          prefPick(
            'voiceLanguage',
            'Voice typing language',
            ['Detect', 'English', 'Khmer', 'French', 'German', 'Spanish', 'Japanese', 'Chinese'],
            'A chosen one is faster and steadier than detecting it.'
          ),
          prefSwitch(
            'slashSkills',
            'Skills in the / menu',
            'Off: Wraithgrid and built-in commands only. Typing $ still lists codex skills.'
          )
        ]
      },
      {
        title: 'Conversation',
        items: [
          prefPick('chatTextSize', 'Text size', [
            'From theme',
            '13 px',
            '14 px',
            '15 px',
            '16 px',
            '17 px'
          ]),
          prefPick('thinkingView', 'Thinking', ['Collapsed', 'Hidden', 'Open']),
          prefPick('toolView', 'Tool calls', ['Collapsed', 'Open']),
          prefPick(
            'chatToolCalls',
            'Tool calls shown',
            ['All', 'Hide successful', 'Zen', 'Hide all'],
            'Zen keeps only the answers, questions, failures and the files changed. Hide all keeps a line per run.'
          ),
          prefSwitch('wrapCode', 'Wrap long code lines'),
          prefSwitch('showTimes', 'Show message times', 'For messages from now on.')
        ]
      },
      {
        title: 'Accessibility',
        items: [
          prefPick(
            'announce',
            'Screen readers hear',
            ['The state', 'The state and answers', 'Everything'],
            "Working, done and approvals; then each answer's start; then each step."
          ),
          prefSwitch(
            'titleStatus',
            'Chat state in the window title',
            'Working or Approval, for the chat in focus.'
          )
        ]
      },
      {
        title: 'Settle and snooze',
        items: [
          item('Snooze menu', SnoozePresetsRow, 'snooze presets later remind'),
          prefPick(
            'autoSettleDays',
            'Settle idle chats',
            [
              'Never',
              'After a day',
              'After 3 days',
              'After a week',
              'After 2 weeks',
              'After 30 days'
            ],
            'Chats with no turn for that long. Never pinned ones, or ones working or waiting for you.'
          )
        ]
      },
      {
        title: 'Voice and read aloud',
        items: [
          prefSwitch(
            'voiceTranslate',
            'Translate voice typing to English',
            'Speak any language; English goes into the box.'
          ),
          prefSwitch(
            'voiceFillers',
            'Remove filler words',
            'Um, uh, erm and ah are left out of what goes into the box.'
          ),
          prefPick(
            'voiceUnload',
            'Free the speech model when idle',
            ['Never', 'After 2 minutes', 'After 5 minutes', 'After 15 minutes', 'After an hour'],
            'Frees its memory. Loading it again takes a second or two.'
          ),
          prefPick('readSpeed', 'Read aloud speed', ['0.8×', 'Normal', '1.25×', '1.5×']),
          item('Read aloud voice', ReadVoiceRow, 'speech speak tts')
        ]
      }
    ]
  },
  {
    id: 'limits',
    group: 'Agents',
    label: 'Usage and limits',
    desc: 'What happens when an account reaches its limit.',
    icon: IconGauge,
    sections: [
      { items: [item('Limits and spend', UsageLinkRow, 'cost tokens usage')] },
      {
        title: 'At the limit',
        items: [
          item('Switch account', AutoSwitchRow, 'auto'),
          item('Counts as reached at', SwitchAtRow, 'percent threshold'),
          prefPick('switchOrder', 'Switch order', ['Order in Accounts', 'Most room left']),
          prefPick(
            'atLimitNoAccount',
            'When no account has room',
            ['Stop', 'Carry on at the reset', 'Snooze until the reset'],
            'Carry on sends "Continue." to a turn the limit cut off, once the limit resets while Wraithgrid is open.'
          ),
          prefPick(
            'warnAt',
            'Warn me at',
            ['Off', '70%', '80%', '90%'],
            'One notification.',
            notify
          )
        ]
      }
    ]
  },
  {
    id: 'mcp',
    group: 'Agents',
    label: 'MCP servers',
    desc: 'Tools your agents can call.',
    icon: IconServer,
    View: McpView
  },
  {
    id: 'mods',
    group: 'Agents',
    label: 'Mods',
    desc: "Plugins that change claude's screen.",
    icon: IconMods,
    View: ModsView
  },
  {
    id: 'clis',
    group: 'Agents',
    label: 'Agent CLIs',
    desc: 'Where each CLI is found, and what accounts share.',
    icon: IconTool,
    sections: [
      {
        items: [
          item('claude binary', ClaudeBinaryRow, 'path override'),
          item('Other agent CLIs', CliPathsRow, 'codex gemini agy opencode cursor copilot path'),
          item(
            'Extra arguments for chats',
            CliArgsRow,
            'flags options launch args claude codex agy'
          ),
          item('Shared instructions and skills', SharedRow, 'CLAUDE.md AGENTS.md brain')
        ]
      },
      {
        title: 'MCP servers',
        items: [
          prefPick(
            'mcpAddTo',
            'Add a server to',
            ['Accounts you pick', 'All accounts'],
            'What the Add MCP server dialog starts with.'
          ),
          prefStep(
            'mcpTimeout',
            'Wait for the server list',
            5,
            (n) => `${n} s`,
            'How long a CLI may take to list and check its MCP servers.'
          )
        ]
      },
      {
        title: 'Mods',
        items: [
          prefSwitch(
            'modsAutoUpdate',
            'Update mods automatically',
            'Once a day, in the background. Running chats keep the version they started with.'
          )
        ]
      }
    ]
  },
  {
    id: 'terminal',
    group: 'Workspace',
    label: 'Terminal',
    desc: 'Colors, text and behavior of terminals.',
    icon: IconTerminal,
    sections: [
      {
        items: [
          item('Terminal colors', PaletteRow, 'palette dracula nord solarized'),
          item('Terminal font', FontRow, 'size mono')
        ]
      },
      {
        title: 'Text and cursor',
        items: [
          prefStep('termLineHeight', 'Line height', 5, (n) => (n / 100).toFixed(2)),
          prefPick('termCursor', 'Cursor', ['Block', 'Bar', 'Underline']),
          prefSwitch('termBlink', 'Blinking cursor')
        ]
      },
      {
        title: 'Behavior',
        items: [
          item('Shell for plain panes', ShellRow, 'bash zsh fish powershell'),
          prefPick(
            'termScrollback',
            'Scrollback',
            ['1,000 lines', '5,000 lines', '20,000 lines', '50,000 lines'],
            'For terminals opened from now on.'
          ),
          prefSwitch('termCopyOnSelect', 'Copy on select'),
          prefPick('termBell', 'Bell', ['Off', 'Visual', 'Sound']),
          item('Draw with the GPU', GpuRow, 'webgl')
        ]
      }
    ]
  },
  {
    id: 'git',
    group: 'Workspace',
    label: 'Git and worktrees',
    desc: 'Branches, worktree chats and the Changes panel.',
    icon: IconBranch,
    sections: [
      {
        title: 'Worktrees',
        items: [
          item('Branch name prefix', BranchPrefixRow),
          item('Worktree folder', WorktreeFolderRow, 'path location where'),
          prefPick(
            'worktreeOnDelete',
            'When the last chat on a worktree closes',
            ['Ask', 'Keep the folder', 'Remove the folder'],
            'The branch and its commits stay. Uncommitted work is never removed without asking.'
          ),
          prefPick(
            'newChatWhere',
            'New chats start',
            ['In the project folder', 'On a new branch'],
            'What "Work on a new branch" in New chat starts as.'
          ),
          prefSwitch(
            'worktreeFromRemote',
            'Branch from the remote',
            "New branches start from origin's default branch, fetched first. Offline, from this folder's commit."
          ),
          prefPick(
            'worktreeSubmodules',
            'Submodules',
            ['Leave out', 'Check out, nested ones too', 'Check out, top level only'],
            'In new worktrees.'
          ),
          prefPick(
            'worktreeCleanupDays',
            'Remove idle worktrees',
            ['Never', 'After 7 days', 'After 30 days', 'After 90 days'],
            'Only ones Wraithgrid made, with every chat closed or settled, nothing uncommitted and no commit that is only there. The branch stays.'
          )
        ]
      },
      {
        title: 'Changes panel',
        items: [
          prefPick('diffLayout', 'Diff layout', ['Unified', 'Split']),
          prefPick(
            'diffColors',
            'Diff colors',
            ['Green and red', 'Blue and orange'],
            'Blue and orange stay apart for red–green color blindness.'
          ),
          prefSwitch('diffCollapsed', 'Files start collapsed'),
          prefSwitch(
            'openChangesAfterTurn',
            'Open after a turn that edits files',
            "Shows the chat's Last turn, for the chat you are in."
          ),
          prefSwitch('diffIgnoreWhitespace', 'Ignore whitespace changes'),
          prefSwitch('confirmPush', 'Confirm before push')
        ]
      }
    ]
  },
  {
    id: 'web',
    group: 'Connections',
    label: 'Web access',
    desc: "Use this computer's projects from a browser.",
    icon: IconGlobe,
    cloud: true,
    sections: [
      {
        items: [
          item('Web access', RelayAccessRow, 'browser pair relay remote phone'),
          prefPick(
            'unpairIdleDays',
            'Unpair browsers not seen for',
            ['Never', '30 days', '90 days'],
            'Counted from when this computer last saw the browser.'
          )
        ]
      }
    ]
  },
  {
    id: 'machines',
    group: 'Connections',
    label: 'Machines and CLI',
    desc: 'Other computers over SSH, and the wraithgrid command.',
    icon: IconMonitor,
    sections: [
      {
        items: [
          item('Machines', MachinesRow, 'ssh remote'),
          item('Command line', CliRow, 'wraithgrid command')
        ]
      }
    ]
  },
  {
    id: 'data',
    group: 'System',
    label: 'Data and storage',
    desc: 'Where settings live, a copy of them, what is kept and what is sent.',
    icon: IconData,
    sections: [
      {
        items: [
          item('Settings file', LocationRow, 'config.json path'),
          item('Export settings', ExportRow, 'back up backup'),
          item('Import settings', ImportRow, 'restore backup'),
          item('Reset all settings', ResetRow, 'defaults')
        ]
      },
      {
        title: 'Kept on this computer',
        items: [
          prefPick('usageKeepDays', 'Keep usage for', ['Always', '30 days', '90 days', 'One year']),
          prefPick(
            'checkpointKeepDays',
            'Keep rewind checkpoints for',
            ['Always', '7 days', '30 days'],
            'The newest 50 of each chat at most. Older messages can no longer rewind files.'
          )
        ]
      },
      {
        title: 'Sent to Wraithgrid',
        items: [
          prefSwitch(
            'shareUsageStats',
            'Share usage statistics',
            'Sends hours used and feature counts to Wraithgrid. Never prompts, code, file paths or terminal output.'
          )
        ]
      }
    ]
  },
  {
    id: 'about',
    group: 'System',
    label: 'Updates and about',
    desc: 'Versions, and how to reach us.',
    icon: IconInfo,
    sections: [
      {
        items: [
          item('Updates', Updates, 'version release'),
          prefPick(
            'channel',
            'Update channel',
            ['Stable', 'Beta'],
            'Beta also offers versions still being tried out.'
          ),
          prefSwitch(
            'backgroundDownload',
            'Download updates in the background',
            'Installed when you restart.'
          ),
          prefPick(
            'updateAlerts',
            'Update alerts',
            ['Bar and notification', 'Bar only', 'Off'],
            'When a new version or a note from Wraithgrid arrives while the app is open. Off leaves the status bar item only.'
          ),
          item('Send feedback', FeedbackRow, 'bug idea report attach'),
          item('System details', SystemDetailsRow, 'report problem copy'),
          item("What's new", WhatsNew, 'release notes changelog')
        ]
      }
    ]
  }
]

/** The pages this build has. */
export function useSettingsPages(): readonly SettingsPage[] {
  const cloud = useCloud() !== null
  return useMemo(() => SETTINGS_PAGES.filter((p) => cloud || !p.cloud), [cloud])
}
