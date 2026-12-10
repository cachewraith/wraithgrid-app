// Running: everything Wraithgrid keeps running in the background (chat CLIs, side chats,
// terminals, dev servers), one plain row each with what, where, since when and Stop. A row
// opens a viewer on this page (RunPeek) showing what runs there; only its Open button leaves
// the page. The rules (groups, order, words, what asks first) are lib/running.ts.
import { Fragment, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { activityInterval, activityPaused } from '@shared/background-activity'
import { useActions, useApp, useServices } from '../app/services'
import { paneView, type AppState } from '../app/store'
import {
  allRows,
  idleRows,
  rowKey,
  runningCount,
  runningGroups,
  sinceLabel,
  stopManyText,
  stopOneText,
  type RunGroups,
  type RunRow
} from '../lib/running'
import { hhmm } from '../lib/time'
import { fmtDayMonth } from '../lib/usage-format'
import { useNow } from './ProjectView'
import { Dialog } from './Dialog'
import { ProviderLogo } from './ProviderLogo'
import { RunPeek, toneOf } from './RunPeek'
import { IconGlobe, IconSideChat, IconTerminal } from './icons'

/** How often the page asks main and the host while it is shown; the count, in the background. */
const SHOWN_MS = 2000
const BACKGROUND_MS = 10_000

type Inputs = Pick<
  AppState,
  'config' | 'runtime' | 'running' | 'drawerLive' | 'previews' | 'sideChats'
>

export function groupsOf(s: Inputs): RunGroups {
  return runningGroups({
    workspaces: s.config.workspaces,
    accounts: s.config.accounts,
    runtime: s.runtime,
    viewOf: (id) => paneView(s.config, id),
    snapshot: s.running,
    drawerLive: s.drawerLive,
    previews: s.previews,
    sideChats: s.sideChats
  })
}

/** The groups, worked out again only when one of their inputs changes. */
function useGroups(): RunGroups {
  const config = useApp((s) => s.config)
  const runtime = useApp((s) => s.runtime)
  const running = useApp((s) => s.running)
  const drawerLive = useApp((s) => s.drawerLive)
  const previews = useApp((s) => s.previews)
  const sideChats = useApp((s) => s.sideChats)
  return useMemo(
    () => groupsOf({ config, runtime, running, drawerLive, previews, sideChats }),
    [config, runtime, running, drawerLive, previews, sideChats]
  )
}

/** The sidebar's count beside Running (0 until main and the host have been asked). */
export function useRunningCount(): number {
  return useApp((s) => runningCount(groupsOf(s)))
}

/**
 * Keeps the Running snapshot fresh: often while the page is shown, else at Settings →
 * Background activity's pace (battery skips while the window is hidden). Mounted once, in App.
 */
export function useRunningPoll(): void {
  const { store } = useServices()
  const shown = useApp((s) => s.view === 'running' && s.ready)
  const ready = useApp((s) => s.ready)
  useEffect(() => {
    if (!ready) return
    let timer: ReturnType<typeof setTimeout> | null = null
    let asking = false
    const tick = (): void => {
      const activity = store.getState().config.settings.prefs.activity
      const hidden = typeof document !== 'undefined' && document.hidden
      timer = setTimeout(tick, shown ? SHOWN_MS : activityInterval(activity, BACKGROUND_MS))
      if (asking || (!shown && activityPaused(activity, hidden))) return
      asking = true
      void store
        .getState()
        .refreshRunning()
        .finally(() => (asking = false))
    }
    timer = setTimeout(tick, shown ? 0 : 1500)
    return () => {
      if (timer) clearTimeout(timer)
    }
  }, [store, shown, ready])
}

interface Ask {
  rows: RunRow[]
  title: string
  body: string
  confirm: string
  cancel: string
}

function Mark({ row }: { row: RunRow }) {
  if (row.kind === 'server') return <IconGlobe small />
  if (row.kind === 'side') return <IconSideChat small />
  if (row.cli) return <ProviderLogo cli={row.cli} fallbackName={row.title} size={14} />
  return <IconTerminal small />
}

/** Below this page width the viewer opens under its row instead of beside the list. */
const NARROW_PX = 900

const rowEl = (key: string): HTMLElement | null =>
  [...document.querySelectorAll<HTMLElement>('.run-row')].find((el) => el.dataset.key === key) ??
  null

function Row({
  row,
  now,
  selected,
  onSelect,
  onStop,
  onArrow
}: {
  row: RunRow
  now: number
  selected: boolean
  onSelect: (row: RunRow) => void
  onStop: (row: RunRow, from: HTMLElement | null) => void
  /** Focus moved to another row by an arrow key (its key). */
  onArrow: (key: string) => void
}) {
  const since = sinceLabel(row.since, now, hhmm, (at) => fmtDayMonth(at))
  const tone = toneOf(row)
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.target !== e.currentTarget) return
    if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault()
      onStop(row, e.currentTarget)
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      onSelect(row)
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const all = [...document.querySelectorAll<HTMLElement>('.run-row')]
      const next = all[all.indexOf(e.currentTarget) + (e.key === 'ArrowDown' ? 1 : -1)]
      if (!next) return
      next.focus()
      if (next.dataset.key) onArrow(next.dataset.key)
    }
  }
  return (
    <div
      className={`run-row${selected ? ' on' : ''}`}
      role="row"
      tabIndex={0}
      aria-selected={selected}
      data-run={row.id}
      data-key={rowKey(row)}
      aria-label={`${row.title}, ${row.word}${row.note ? `, ${row.note}` : ''}${row.where ? `, ${row.where}` : ''}`}
      aria-keyshortcuts="Enter Delete Escape"
      onKeyDown={onKeyDown}
      onClick={() => onSelect(row)}
    >
      <span className="run-mk" role="gridcell">
        <Mark row={row} />
      </span>
      <span className="run-main" role="gridcell">
        <span className="run-t" title={row.title}>
          {row.title}
        </span>
        <span className="run-sub">{[row.note, row.where, since].filter(Boolean).join(' · ')}</span>
      </span>
      <span className={`run-st${tone ? ` ${tone}` : ''}`} role="gridcell">
        {row.word}
      </span>
      <span className="run-stop" role="gridcell">
        <button
          className="btn sm"
          aria-label={`Stop ${row.title}`}
          onClick={(e) => {
            e.stopPropagation()
            onStop(row, e.currentTarget.closest<HTMLElement>('.run-row'))
          }}
        >
          Stop
        </button>
      </span>
    </div>
  )
}

const SECTIONS: { key: keyof RunGroups; title: string }[] = [
  { key: 'chats', title: 'Chats' },
  { key: 'side', title: 'Side chats' },
  { key: 'terminals', title: 'Terminals' },
  { key: 'servers', title: 'Dev servers' }
]

export function RunningView() {
  const actions = useActions()
  const groups = useGroups()
  const loaded = useApp((s) => s.running !== null)
  const now = useNow()
  const [ask, setAsk] = useState<Ask | null>(null)
  const [said, setSaid] = useState('')
  /** The row the viewer shows, as it was when picked (kept once it stops). */
  const [picked, setPicked] = useState<RunRow | null>(null)
  const [narrow, setNarrow] = useState(false)
  const pageRef = useRef<HTMLDivElement>(null)
  const focusAfter = useRef<HTMLElement | null>(null)
  const rows = allRows(groups)
  const idle = idleRows(groups)
  const selKey = picked ? rowKey(picked) : null
  const current = selKey ? (rows.find((r) => rowKey(r) === selKey) ?? null) : null
  const peekRow = current ?? picked

  useEffect(() => {
    const el = pageRef.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(() => setNarrow(el.clientWidth < NARROW_PX))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  const stop = (list: RunRow[]): void => {
    for (const r of list) actions.stopRunning(r.kind, r.id)
    setSaid(list.length === 1 ? `Stopped ${list[0]!.title}` : `Stopped ${list.length}`)
    const next = focusAfter.current
    focusAfter.current = null
    if (next) requestAnimationFrame(() => next.focus())
  }
  const neighbour = (el: HTMLElement | null): HTMLElement | null => {
    const all = [...document.querySelectorAll<HTMLElement>('.run-row')]
    const at = el ? all.indexOf(el) : -1
    return at < 0 ? null : (all[at + 1] ?? all[at - 1] ?? null)
  }
  const onStop = (row: RunRow, from: HTMLElement | null): void => {
    focusAfter.current = neighbour(from)
    const q = stopOneText(row)
    if (!q) return stop([row])
    setAsk({ rows: [row], ...q, confirm: 'Stop', cancel: 'Keep running' })
  }
  // Picking a row shows it here; nothing else changes (project, focused pane, view).
  const onSelect = (row: RunRow): void => setPicked(row)
  const onArrow = (key: string): void => {
    if (!picked) return
    const next = rows.find((r) => rowKey(r) === key)
    if (next) setPicked(next)
  }
  const close = (): void => {
    const key = selKey
    setPicked(null)
    if (key) requestAnimationFrame(() => rowEl(key)?.focus())
  }
  // The only way off the page: the viewer's "Open in “project”".
  const onOpen = (row: RunRow): void => {
    if (!row.openId) return
    actions.revealPane(row.openId)
    if (row.openDrawer) actions.toggleDrawer(row.openId, true)
  }
  const onPageKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== 'Escape' || !picked || ask || e.defaultPrevented) return
    e.preventDefault()
    close()
  }

  const peek = peekRow ? (
    <RunPeek
      row={peekRow}
      gone={!current}
      now={now}
      inline={narrow}
      onStop={(r) => onStop(r, rowEl(rowKey(r)))}
      onOpen={onOpen}
      onClose={close}
    />
  ) : null
  // Narrow: under its row; a row that stopped is no longer listed, so above the lists.
  const peekUnder = narrow && current ? selKey : null

  return (
    <div
      ref={pageRef}
      className={`page run-page${peek && !narrow ? ' peeking' : ''}`}
      onKeyDown={onPageKey}
    >
      <div className="pj">
        <header className="pj-hd">
          <div>
            <h1>Running</h1>
            <p>Chats, terminals and dev servers Wraithgrid keeps running in the background.</p>
          </div>
          <div className="run-acts">
            <button
              className="btn"
              disabled={!idle.length}
              title="Idle chats and shells at their prompt"
              onClick={() => stop(idle)}
            >
              Stop idle{idle.length ? ` (${idle.length})` : ''}
            </button>
            <button
              className="btn dng"
              disabled={!rows.length}
              onClick={() =>
                setAsk({
                  rows,
                  ...stopManyText(rows),
                  confirm: 'Stop all',
                  cancel: 'Cancel'
                })
              }
            >
              Stop all…
            </button>
          </div>
        </header>
        <span className="sr-only" role="status">
          {said}
        </span>
        {narrow && peek && !peekUnder ? peek : null}
        {!loaded ? null : rows.length === 0 ? (
          <p className="run-empty">Nothing is running in the background.</p>
        ) : (
          SECTIONS.map(({ key, title }) =>
            groups[key].length ? (
              <section key={key} className="run-sec" aria-label={title}>
                <h2 className="pj-h">
                  {title} <span className="sch-n">{groups[key].length}</span>
                </h2>
                <div className="run-list" role="grid" aria-label={title}>
                  {groups[key].map((r) => (
                    <Fragment key={rowKey(r)}>
                      <Row
                        row={r}
                        now={now}
                        selected={rowKey(r) === selKey}
                        onSelect={onSelect}
                        onStop={onStop}
                        onArrow={onArrow}
                      />
                      {peekUnder === rowKey(r) ? (
                        <div className="run-peek-row" role="row">
                          <div role="gridcell">{peek}</div>
                        </div>
                      ) : null}
                    </Fragment>
                  ))}
                </div>
              </section>
            ) : null
          )
        )}
      </div>
      {peek && !narrow ? peek : null}
      {ask ? (
        <Dialog
          onClose={() => setAsk(null)}
          className="w4"
          role="alertdialog"
          labelledBy="run-ask-t"
        >
          <div className="dlg-hd">
            <h2 id="run-ask-t">{ask.title}</h2>
          </div>
          <div className="dlg-bd">
            <p className="hint run-ask">{ask.body}</p>
          </div>
          <div className="dlg-ft">
            <button className="btn gh" onClick={() => setAsk(null)} data-autofocus>
              {ask.cancel}
            </button>
            <button
              className="btn dng"
              onClick={() => {
                const list = ask.rows
                setAsk(null)
                stop(list)
              }}
            >
              {ask.confirm}
            </button>
          </div>
        </Dialog>
      ) : null}
    </div>
  )
}
