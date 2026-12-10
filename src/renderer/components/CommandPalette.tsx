// One search box for everything: jump to any pane in any workspace, switch workspace, open
// a claude pane as an account, or run an app command. Type to filter, arrows and Enter.
import { useMemo, useRef, useState, type ReactNode } from 'react'
import { PANE_STATUS_LABEL } from '@shared/types'
import { useActions, useApp } from '../app/services'
import { currentTheme, findPane, paneView, type AppState } from '../app/store'
import { SHORTCUT_HINT } from '../app/shortcuts'
import { matches } from '../lib/search'
import { Initial } from './AccountIcon'
import { Dialog } from './Dialog'
import { ProjectIcon } from './ProjectIcon'
import {
  IconBranch,
  IconCompose,
  IconDiff,
  IconFolder,
  IconImport,
  IconClock,
  IconGlobe,
  IconPlay,
  IconRace,
  IconStop,
  IconKeyboard,
  IconMoon,
  IconSearch,
  IconMods,
  IconServer,
  IconSettings,
  IconSidebar,
  IconSun,
  IconUserPlus,
  IconPin,
  IconTerminal,
  IconFork,
  IconSettle,
  IconSnooze,
  IconArrowUp,
  IconActivity
} from './icons'
import { snoozeChoices, wakeLabel } from '../lib/snooze'

interface Item {
  id: string
  group: 'Panes' | 'Commands' | 'Projects' | 'Accounts'
  label: string
  sub?: string
  icon: ReactNode
  hint?: string
  run: () => void
}

/** The focused chat's snooze presets: the palette's second step after "Snooze chat…". */
function snoozeItemsFor(s: AppState, paneId: string): Item[] {
  const now = Date.now()
  return snoozeChoices(now, s.config.settings.prefs.snoozePresets).map((c) => ({
    id: `snooze:${c.id}`,
    group: 'Commands',
    label: `Snooze until ${c.label.toLowerCase()}`,
    sub: wakeLabel(c.at, now),
    icon: <IconSnooze />,
    run: () => {
      s.snoozePane(paneId, c.at)
      s.closeModal()
    }
  }))
}

function buildItems(s: AppState, openSnooze: (paneId: string) => void): Item[] {
  const { config } = s
  const items: Item[] = []
  for (const ws of config.workspaces) {
    for (const p of ws.panes) {
      const account = config.accounts.find((a) => a.id === p.accountId)
      const status = s.runtime[p.id]?.status
      const branch = s.git[p.id]?.branch
      items.push({
        id: `pane:${p.id}`,
        group: 'Panes',
        label: p.title,
        sub: [account?.name ?? 'shell', ws.name, branch, status ? PANE_STATUS_LABEL[status] : null]
          .filter(Boolean)
          .join(' · '),
        icon: account ? <Initial name={account.name} size={18} /> : <Initial name="$" size={18} />,
        run: () => s.revealPane(p.id)
      })
    }
  }
  const dark = currentTheme(s) === 'dark'
  items.push(
    {
      id: 'cmd:new-pane',
      group: 'Commands',
      label: 'New pane…',
      icon: <IconCompose />,
      hint: SHORTCUT_HINT.newPane,
      run: () => s.openModal({ kind: 'newPane', slotId: null })
    },
    {
      id: 'cmd:diff',
      group: 'Commands',
      label: s.diffOpen ? 'Hide changes' : 'Show changes (git diff)',
      icon: <IconDiff />,
      hint: SHORTCUT_HINT.diff,
      run: () => {
        s.toggleDiff()
        s.closeModal()
      }
    },
    ...(s.focusedPaneId && s.git[s.focusedPaneId]?.repo
      ? [
          {
            id: 'cmd:branch',
            group: 'Commands' as const,
            label: 'Switch branch…',
            sub: s.git[s.focusedPaneId]?.branch ?? undefined,
            icon: <IconBranch />,
            run: () => s.openModal({ kind: 'branches', paneId: s.focusedPaneId!, at: null })
          },
          // Each pane its own branch (#162): worktrees are made on this computer only.
          ...(findPane(config, s.focusedPaneId)?.ws.machineId
            ? []
            : [
                {
                  id: 'cmd:branch-pane',
                  group: 'Commands' as const,
                  label: 'New pane on a new branch…',
                  sub: 'its own folder (git worktree)',
                  icon: <IconBranch />,
                  run: () =>
                    s.openModal({ kind: 'newPane', slotId: null, branchFrom: s.focusedPaneId! })
                },
                {
                  id: 'cmd:branch-open',
                  group: 'Commands' as const,
                  label: 'Open a branch in a new pane…',
                  icon: <IconBranch />,
                  run: () =>
                    s.openModal({
                      kind: 'branches',
                      paneId: s.focusedPaneId!,
                      at: null,
                      mode: 'open'
                    })
                }
              ])
        ]
      : []),
    // Pin or unpin the focused chat (the sidebar's Pinned section).
    ...(() => {
      const found = s.focusedPaneId ? findPane(config, s.focusedPaneId) : null
      if (!found) return []
      const { pane } = found
      const chat = paneView(config, pane.id) === 'chat'
      return [
        ...(chat
          ? [
              {
                id: 'cmd:fork',
                group: 'Commands' as const,
                label: `Fork chat: ${pane.title}`,
                sub: 'A new chat that carries this conversation on',
                icon: <IconFork />,
                run: () => {
                  s.closeModal()
                  s.forkChat(pane.id, null)
                }
              }
            ]
          : []),
        {
          id: 'cmd:pin',
          group: 'Commands' as const,
          label: `${pane.pinned ? 'Unpin' : 'Pin'} chat: ${pane.title}`,
          sub: found.ws.name,
          icon: <IconPin />,
          run: () => {
            s.togglePin(pane.id)
            s.closeModal()
          }
        },
        // Settle or snooze it (the sidebar's groups), or bring it back.
        pane.settled || pane.snoozeUntil
          ? {
              id: 'cmd:wake',
              group: 'Commands' as const,
              label: `Back to the list: ${pane.title}`,
              sub: pane.snoozeUntil ? 'snoozed' : 'settled',
              icon: <IconArrowUp />,
              run: () => {
                s.wakePane(pane.id)
                s.closeModal()
              }
            }
          : {
              id: 'cmd:settle',
              group: 'Commands' as const,
              label: `Settle chat: ${pane.title}`,
              sub: 'done for now; back on its next turn',
              icon: <IconSettle />,
              run: () => {
                s.settlePane(pane.id)
                s.closeModal()
              }
            },
        {
          id: 'cmd:snooze',
          group: 'Commands' as const,
          label: 'Snooze chat…',
          sub: `${pane.title}: hide it until later`,
          icon: <IconSnooze />,
          run: () => openSnooze(pane.id)
        }
      ]
    })(),
    // The project's actions: each opens a terminal in its folder that runs the command.
    ...(config.workspaces.find((w) => w.id === config.activeWorkspace)?.actions ?? []).map(
      (a): Item => ({
        id: `action:${a.id}`,
        group: 'Commands',
        label: `Run action: ${a.name}`,
        sub: a.command,
        icon: <IconTerminal />,
        run: () => void s.runProjectAction(config.activeWorkspace, a.id)
      })
    ),
    // A project's team (#79): start it, or stop it while its agents run.
    ...config.workspaces
      .filter((w) => w.team.length)
      .map((w): Item => {
        const on = w.panes.some((p) => w.team.some((a) => a.id === p.teamAgentId))
        return {
          id: `team:${w.id}`,
          group: 'Commands',
          label: `${on ? 'Stop' : 'Start'} team: ${w.name}`,
          sub: w.team.map((a) => a.role).join(' · '),
          icon: on ? <IconStop /> : <IconPlay />,
          run: () => (on ? s.stopTeam(w.id) : void s.startTeam(w.id))
        }
      }),
    // Race this prompt (#168): from the focused chat's folder, or the project's.
    ...(() => {
      const ws = config.workspaces.find((w) => w.id === config.activeWorkspace)
      if (!ws || ws.machineId) return []
      const items: Item[] = [
        {
          id: 'cmd:race',
          group: 'Commands',
          label: 'Race this prompt…',
          sub: 'several agents, each on its own branch; keep the best',
          icon: <IconRace />,
          run: () => s.openModal({ kind: 'race', paneId: s.focusedPaneId, prompt: '' })
        }
      ]
      for (const r of ws.races)
        items.push({
          id: `race:${r.id}`,
          group: 'Commands',
          label: `Race: compare ${r.runners.length} runners`,
          sub: r.prompt.slice(0, 80),
          icon: <IconRace />,
          run: () => s.openRace(r.id)
        })
      return items
    })(),
    {
      id: 'cmd:new-job',
      group: 'Commands',
      label: 'New scheduled job…',
      icon: <IconClock />,
      run: () => s.openModal({ kind: 'job', jobId: null })
    },
    {
      id: 'cmd:scheduled',
      group: 'Commands',
      label: 'Scheduled',
      icon: <IconClock />,
      run: () => s.setView('scheduled')
    },
    {
      id: 'cmd:running',
      group: 'Commands',
      label: 'Running processes…',
      sub: 'Chats, terminals and dev servers in the background, with Stop',
      icon: <IconActivity />,
      run: () => s.setView('running')
    },
    // Settings → Appearance → Sidebar, without opening Settings.
    ...(['list', 'cards', 'compact'] as const)
      .filter((v) => v !== config.settings.prefs.sidebarStyle)
      .map((v) => ({
        id: `cmd:side-style-${v}`,
        group: 'Commands' as const,
        label: `Sidebar style: ${v === 'list' ? 'List' : v === 'cards' ? 'Cards' : 'Compact'}`,
        icon: <IconSidebar />,
        run: () => {
          s.setPref('sidebarStyle', v)
          s.closeModal()
        }
      })),
    ...(() => {
      const ws = config.workspaces.find((w) => w.id === config.activeWorkspace)
      return ws && !ws.machineId
        ? [
            {
              id: 'cmd:preview',
              group: 'Commands' as const,
              label: `Preview: open for ${ws.name}`,
              icon: <IconGlobe />,
              run: () => void s.openPreview(ws.id)
            }
          ]
        : []
    })(),
    ...(config.workspaces.some((w) => w.id === config.activeWorkspace)
      ? [
          {
            id: 'cmd:cli-sessions',
            group: 'Commands' as const,
            label: 'Import a session from claude/codex…',
            icon: <IconImport />,
            run: () => s.openCliSessions()
          }
        ]
      : []),
    {
      id: 'cmd:new-project',
      group: 'Commands',
      label: 'New project…',
      icon: <IconFolder />,
      run: () => s.openModal({ kind: 'newProject' })
    },
    {
      id: 'cmd:workspaces',
      group: 'Commands',
      label: 'Switch project…',
      icon: <IconSidebar />,
      run: () => s.openModal({ kind: 'workspaces' })
    },
    {
      id: 'cmd:sidebar',
      group: 'Commands',
      label: config.settings.sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar',
      icon: <IconSidebar />,
      run: () => {
        s.toggleSidebar()
        s.closeModal()
      }
    },
    {
      id: 'cmd:theme',
      group: 'Commands',
      label: dark ? 'Switch to light theme' : 'Switch to dark theme',
      icon: dark ? <IconSun /> : <IconMoon />,
      run: () => {
        s.updateSettings({ theme: dark ? 'light' : 'dark' })
        s.closeModal()
      }
    },
    {
      id: 'cmd:accounts',
      group: 'Commands',
      label: 'Accounts',
      icon: <IconUserPlus />,
      run: () => s.setView('accounts')
    },
    {
      id: 'cmd:mods',
      group: 'Commands',
      label: 'Mods',
      icon: <IconMods />,
      run: () => s.setView('mods')
    },
    {
      id: 'cmd:mcp',
      group: 'Commands',
      label: 'MCP servers',
      icon: <IconServer />,
      run: () => s.setView('mcp')
    },
    {
      id: 'cmd:settings',
      group: 'Commands',
      label: 'Settings',
      icon: <IconSettings />,
      run: () => s.setView('settings')
    },
    {
      id: 'cmd:shortcuts',
      group: 'Commands',
      label: 'Keyboard shortcuts',
      icon: <IconKeyboard />,
      hint: SHORTCUT_HINT.shortcuts,
      run: () => s.openModal({ kind: 'shortcuts' })
    }
  )
  config.workspaces.forEach((w, i) =>
    items.push({
      id: `ws:${w.id}`,
      group: 'Projects',
      label: w.name,
      sub: `${w.panes.length} ${w.panes.length === 1 ? 'pane' : 'panes'}`,
      icon: <ProjectIcon icon={w.icon} />,
      hint: i < 9 ? SHORTCUT_HINT.workspaceN(i + 1) : undefined,
      run: () => s.switchWorkspace(w.id)
    })
  )
  const cwd = config.recentFolders[0] ?? config.settings.defaultCwd
  for (const a of config.accounts) {
    items.push({
      id: `acc:${a.id}`,
      group: 'Accounts',
      label: `New claude pane as ${a.name}`,
      sub: `in ${cwd}`,
      icon: <Initial name={a.name} size={18} />,
      run: () => {
        s.createPane({ accountId: a.id, cwd, args: [], shell: false, slotId: null })
      }
    })
  }
  return items
}

export function CommandPalette() {
  const actions = useActions()
  // The whole state: rows show panes, statuses, branches and settings. Open only briefly.
  const state = useApp((s) => s)
  const [query, setQuery] = useState('')
  const [cursor, setCursor] = useState(0)
  /** "Snooze chat…" picked: the list is that chat's snooze presets. */
  const [snoozing, setSnoozing] = useState<string | null>(null)
  const listRef = useRef<HTMLDivElement>(null)

  const items = useMemo(() => {
    const all = snoozing
      ? snoozeItemsFor(state, snoozing)
      : buildItems(state, (paneId) => {
          setSnoozing(paneId)
          setQuery('')
          setCursor(0)
        })
    return query.trim() ? all.filter((i) => matches(query, `${i.label} ${i.sub ?? ''}`)) : all
  }, [state, query, snoozing])
  const at = Math.min(cursor, items.length - 1)

  const move = (to: number): void => {
    setCursor(to)
    listRef.current
      ?.querySelector<HTMLElement>(`[data-idx="${to}"]`)
      ?.scrollIntoView({ block: 'nearest' })
  }

  const onKey = (e: React.KeyboardEvent): void => {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      move(Math.min(at + 1, items.length - 1))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      move(Math.max(at - 1, 0))
    } else if (e.key === 'Enter' && items[at]) {
      e.preventDefault()
      items[at].run()
    }
  }

  return (
    <Dialog onClose={actions.closeModal} className="w6 pal" label="Search panes and commands">
      <div onKeyDown={onKey}>
        <div className="srch">
          <IconSearch />
          <input
            value={query}
            placeholder={
              snoozing ? 'Snooze until…' : 'Search panes, projects, accounts and commands'
            }
            aria-label="Search"
            aria-controls="cp-list"
            aria-activedescendant={items[at] ? `cp-${at}` : undefined}
            spellCheck={false}
            data-autofocus
            onChange={(e) => {
              setQuery(e.target.value)
              setCursor(0)
            }}
          />
          <kbd>Esc</kbd>
        </div>
        <div className="cp-list" id="cp-list" role="listbox" ref={listRef}>
          {items.length === 0 ? <div className="wsl-empty">Nothing matches “{query}”.</div> : null}
          {items.map((item, i) => {
            const head = i === 0 || items[i - 1]!.group !== item.group ? item.group : null
            return (
              <div key={item.id} role="presentation">
                {head ? <div className="cp-grp">{head}</div> : null}
                <div
                  id={`cp-${i}`}
                  data-idx={i}
                  role="option"
                  aria-selected={i === at}
                  className={`cp-row${i === at ? ' on' : ''}`}
                  onMouseMove={() => i !== at && setCursor(i)}
                  onClick={() => item.run()}
                >
                  <span className="cp-ic">{item.icon}</span>
                  <span
                    className="cp-tx"
                    title={item.sub ? `${item.label}\n${item.sub}` : item.label}
                  >
                    <span className="cp-lb">{item.label}</span>
                    {item.sub ? <span className="cp-sb">{item.sub}</span> : null}
                  </span>
                  {item.hint ? <kbd>{item.hint}</kbd> : null}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </Dialog>
  )
}
