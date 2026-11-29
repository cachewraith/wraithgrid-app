// The Race view (#168): one column per runner with its live state, time, cost or tokens, files
// changed and lines; any runner's diff against the base commit or against another runner; a
// Preview per runner on its own port; Keep this one. RaceBar is the strip over the grid that
// leads here while a race is being decided.
import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { AGENT_CLI_SPECS } from '@shared/agent-clis'
import type { DiffStat } from '@shared/ipc-contract'
import { PANE_STATUS_LABEL, type PaneStatus, type Race, type RaceRunner } from '@shared/types'
import { worktreePortOf } from '@shared/worktree-setup'
import { useActions, useApp, useServices } from '../app/services'
import { activeWorkspace } from '../app/store'
import { parsePatch } from '../lib/diff'
import {
  clockTime,
  costLine,
  diffTotals,
  openRace,
  runnerStats,
  type DiffTotals
} from '../lib/race'
import { ago } from '../lib/time'
import { FileDiff } from './DiffPanel'
import { ProviderLogo } from './ProviderLogo'
import { IconBack, IconBranch, IconCheck, IconDiff, IconGlobe, IconRace } from './icons'

/** How often each runner's files are counted again. */
const STATS_POLL_MS = 4000

function stateOf(status: PaneStatus | undefined, gone: boolean): { word: string; tone: string } {
  if (gone) return { word: 'closed', tone: '' }
  switch (status) {
    case undefined:
    case 'starting':
      return { word: 'starting', tone: ' working' }
    case 'running':
    case 'background':
      return { word: 'working', tone: ' working' }
    case 'approval':
      return { word: 'needs approval', tone: ' warn' }
    case 'login':
      return { word: 'sign in', tone: ' warn' }
    case 'exited':
      return { word: 'exited', tone: ' warn' }
    default:
      return { word: status === 'done' ? 'done' : PANE_STATUS_LABEL[status], tone: ' ok' }
  }
}

/** Ticks every second while mounted: timers in the columns. */
function useNow(ms = 1000): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), ms)
    return () => clearInterval(t)
  }, [ms])
  return now
}

/** Each runner's files against the base commit, counted again every few seconds. */
function useRunnerFiles(race: Race): Record<string, DiffStat[] | { error: string }> {
  const { api } = useServices()
  const [files, setFiles] = useState<Record<string, DiffStat[] | { error: string }>>({})
  const key = race.runners.map((r) => r.dir).join('\n')
  useEffect(() => {
    let live = true
    const read = (): void => {
      for (const r of race.runners)
        void api.git.raceCompare(r.dir, null, race.base.sha, false).then((d) => {
          if (live) setFiles((f) => ({ ...f, [r.id]: d.ok ? d.files : { error: d.error } }))
        })
    }
    read()
    const t = setInterval(read, STATS_POLL_MS)
    return () => {
      live = false
      clearInterval(t)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the runners' folders are the key
  }, [api, key, race.base.sha])
  return files
}

/** A chat's thread, re-read whenever it changes. */
function useThread(paneId: string) {
  const { chat } = useServices()
  return useSyncExternalStore(
    (cb) => chat.subscribe(paneId, cb),
    () => chat.thread(paneId)
  )
}

function Totals({ t }: { t: DiffTotals | null }) {
  if (!t) return <span className="race-v">…</span>
  return (
    <span className="race-v">
      {t.files} {t.files === 1 ? 'file' : 'files'} <span className="add">+{t.added}</span>{' '}
      <span className="del">−{t.removed}</span>
    </span>
  )
}

function RunnerCard({
  race,
  runner,
  n,
  files,
  now,
  selected,
  onDiff
}: {
  race: Race
  runner: RaceRunner
  n: number
  files: DiffStat[] | { error: string } | undefined
  now: number
  selected: boolean
  onDiff: () => void
}) {
  const actions = useActions()
  const account = useApp((s) => s.config.accounts.find((a) => a.id === runner.accountId))
  const status = useApp((s) => s.runtime[runner.paneId]?.status)
  const gone = useApp(
    (s) => !s.config.workspaces.some((w) => w.panes.some((p) => p.id === runner.paneId))
  )
  const port = useApp((s) => worktreePortOf(activeWorkspace(s).worktreePorts, runner.dir))
  const thread = useThread(runner.paneId)
  const stats = runnerStats(thread, now)
  const st = stateOf(status, gone)
  const kept = race.keptId === runner.id
  const totals = files && !('error' in files) ? diffTotals(files) : null
  return (
    <article
      className={`race-col${selected ? ' sel' : ''}${kept ? ' kept' : ''}`}
      aria-label={`Runner #${n}`}
    >
      <header className="race-col-hd">
        <span className="race-n">#{n}</span>
        {account ? <ProviderLogo cli={account.cli} fallbackName={account.name} size={16} /> : null}
        <span className="race-who">
          <b>{account?.name ?? 'Account removed'}</b>
          <small>
            {account ? AGENT_CLI_SPECS[account.cli].label : ''}
            {runner.model ? ` · ${runner.model}` : ''}
          </small>
        </span>
        <span className={`race-st sch-st${st.tone}`} aria-label={`Runner #${n} status`}>
          {kept ? 'kept' : st.word}
        </span>
      </header>
      <div className="race-br-row">
        <IconBranch small />
        <code>{runner.branch}</code>
        {port !== null ? <span className="race-port">:{port}</span> : null}
      </div>
      <dl className="race-stats">
        <div>
          <dt>Time</dt>
          <dd>{stats.timeMs === null ? '–' : clockTime(stats.timeMs)}</dd>
        </div>
        <div>
          <dt>Cost</dt>
          <dd>{costLine(stats)}</dd>
        </div>
        <div className="race-wide">
          <dt>Changes</dt>
          <dd>
            {files && 'error' in files ? (
              <span className="race-v team-warn" title={files.error}>
                can’t read
              </span>
            ) : (
              <Totals t={totals} />
            )}
          </dd>
        </div>
      </dl>
      {totals && totals.files ? (
        <ul className="race-files" aria-label={`Runner #${n} files`}>
          {(files as DiffStat[]).slice(0, 6).map((f) => (
            <li key={f.path} title={f.path}>
              <span className="race-fp">{f.path}</span>
              <span className="add">+{Math.max(0, f.added)}</span>
              <span className="del">−{Math.max(0, f.removed)}</span>
            </li>
          ))}
          {(files as DiffStat[]).length > 6 ? (
            <li className="race-more">and {(files as DiffStat[]).length - 6} more</li>
          ) : null}
        </ul>
      ) : (
        <p className="race-none">{totals ? 'No changes yet' : ' '}</p>
      )}
      <div className="race-col-ft">
        <button className={`btn gh${selected ? ' on' : ''}`} onClick={onDiff}>
          <IconDiff small /> Diff
        </button>
        <button
          className="btn gh"
          title={port !== null ? `Its dev server on PORT ${port}` : 'Its dev server'}
          onClick={() => actions.openRunnerPreview(race.id, runner.id)}
        >
          <IconGlobe small /> Preview
        </button>
        {!gone ? (
          <button className="btn gh" onClick={() => actions.revealPane(runner.paneId)}>
            Chat
          </button>
        ) : null}
        {race.keptId === null ? (
          <button
            className="btn race-keep"
            onClick={() =>
              actions.openModal({ kind: 'raceKeep', raceId: race.id, runnerId: runner.id })
            }
          >
            <IconCheck small /> Keep this one
          </button>
        ) : null}
      </div>
    </article>
  )
}

type Side = 'base' | string

function Compare({
  race,
  a,
  b,
  onA,
  onB
}: {
  race: Race
  a: string
  b: Side
  onA: (id: string) => void
  onB: (id: Side) => void
}) {
  const { api } = useServices()
  const [diff, setDiff] = useState<
    { patch: string; truncated: boolean } | { error: string } | null
  >(null)
  const [reload, setReload] = useState(0)
  const dir = race.runners.find((r) => r.id === a)?.dir ?? null
  const other = b === 'base' ? null : (race.runners.find((r) => r.id === b) ?? null)
  const otherDir = other?.dir ?? null
  useEffect(() => {
    let live = true
    if (!dir) return
    void api.git.raceCompare(dir, otherDir, race.base.sha, true).then((d) => {
      if (live)
        setDiff(d.ok ? { patch: d.patch ?? '', truncated: d.truncated } : { error: d.error })
    })
    return () => {
      live = false
    }
  }, [api, dir, otherDir, race.base.sha, reload])
  const files = useMemo(() => (diff && 'patch' in diff ? parsePatch(diff.patch) : []), [diff])
  const name = (r: RaceRunner): string => `#${race.runners.indexOf(r) + 1} ${r.branch}`
  return (
    <section className="race-cmp" aria-label="Compare">
      <div className="race-cmp-hd">
        <h2 className="pj-h">Diff</h2>
        <select
          className="inpt sans"
          aria-label="Runner to show"
          value={a}
          onChange={(e) => onA(e.target.value)}
        >
          {race.runners.map((r) => (
            <option key={r.id} value={r.id}>
              {name(r)}
            </option>
          ))}
        </select>
        <span className="race-against">against</span>
        <select
          className="inpt sans"
          aria-label="Compare against"
          value={b}
          onChange={(e) => onB(e.target.value)}
        >
          <option value="base">the base ({race.base.sha.slice(0, 7)})</option>
          {race.runners
            .filter((r) => r.id !== a)
            .map((r) => (
              <option key={r.id} value={r.id}>
                {name(r)}
              </option>
            ))}
        </select>
        <button className="btn gh" onClick={() => setReload((n) => n + 1)}>
          Refresh
        </button>
      </div>
      <div className="race-diff" aria-label="Race diff">
        {diff === null ? (
          <p className="race-none">Reading the diff…</p>
        ) : 'error' in diff ? (
          <p className="hint err">{diff.error}</p>
        ) : files.length === 0 ? (
          <p className="race-none">
            {other ? 'These two runners have the same files.' : 'No changes against the base yet.'}
          </p>
        ) : (
          <>
            {files.map((f) => (
              <FileDiff
                key={`${f.oldPath ?? ''}>${f.path}`}
                file={f}
                initiallyOpen={files.length <= 8}
              />
            ))}
            {diff.truncated ? <p className="race-none">The diff was cut: it is very big.</p> : null}
          </>
        )}
      </div>
    </section>
  )
}

export function RaceView() {
  const actions = useActions()
  const raceId = useApp((s) => s.raceId)
  const race = useApp((s) => activeWorkspace(s).races.find((r) => r.id === s.raceId) ?? null)
  const now = useNow()
  const [a, setA] = useState<string | null>(null)
  const [b, setB] = useState<Side>('base')
  if (!race) {
    return (
      <div className="page race-page">
        <div className="pj">
          <div className="pj-empty">
            <h2>No race here</h2>
            <p>Start one with “Race this prompt…” in a chat’s box or the command palette.</p>
            <button className="btn" onClick={() => actions.setView('grid')}>
              Back to the chats
            </button>
          </div>
        </div>
      </div>
    )
  }
  return <RaceBody key={raceId} race={race} now={now} a={a} b={b} setA={setA} setB={setB} />
}

function RaceBody({
  race,
  now,
  a,
  b,
  setA,
  setB
}: {
  race: Race
  now: number
  a: string | null
  b: Side
  setA: (id: string) => void
  setB: (id: Side) => void
}) {
  const actions = useActions()
  const files = useRunnerFiles(race)
  const shown = a && race.runners.some((r) => r.id === a) ? a : race.runners[0]!.id
  const against =
    b !== 'base' && (b === shown || !race.runners.some((r) => r.id === b)) ? 'base' : b
  const kept = race.runners.find((r) => r.id === race.keptId) ?? null
  return (
    <div className="page race-page">
      <div className="race">
        <header className="race-hd">
          <div className="race-hd-t">
            <h1>
              <IconRace /> Race
            </h1>
            <p className="race-prompt" title={race.prompt}>
              {race.prompt}
            </p>
            <p className="race-meta">
              From <b>{race.base.branch ?? 'detached HEAD'}</b> at{' '}
              <code>{race.base.sha.slice(0, 7)}</code> · {race.runners.length} runners · started{' '}
              {ago(race.createdAt, now) === 'now' ? 'just now' : `${ago(race.createdAt, now)} ago`}
            </p>
          </div>
          <div className="race-hd-act">
            <button className="btn gh" onClick={() => actions.setView('grid')}>
              <IconBack small /> Chats
            </button>
            {kept ? (
              <button className="btn" onClick={() => actions.finishRace(race.id)}>
                End race
              </button>
            ) : null}
          </div>
        </header>
        {kept ? (
          <div className="race-kept-bar" role="status">
            <IconCheck small /> Kept #{race.runners.indexOf(kept) + 1} <code>{kept.branch}</code>
            <button
              className="btn gh"
              onClick={() =>
                actions.openModal({ kind: 'raceKeep', raceId: race.id, runnerId: kept.id })
              }
            >
              Clean up the others…
            </button>
          </div>
        ) : null}
        <div
          className="race-cols"
          style={{ gridTemplateColumns: `repeat(${race.runners.length}, minmax(0, 1fr))` }}
        >
          {race.runners.map((r, i) => (
            <RunnerCard
              key={r.id}
              race={race}
              runner={r}
              n={i + 1}
              files={files[r.id]}
              now={now}
              selected={r.id === shown}
              onDiff={() => {
                setA(r.id)
                setB('base')
              }}
            />
          ))}
        </div>
        <Compare race={race} a={shown} b={against} onA={setA} onB={setB} />
      </div>
    </div>
  )
}

/** Over the grid while the project has a race to decide: what it is, and the way to compare. */
export function RaceBar() {
  const actions = useActions()
  const race = useApp((s) => (s.view === 'grid' ? openRace(activeWorkspace(s)) : null))
  const running = useApp((s) =>
    race
      ? race.runners.filter((r) => {
          const st = s.runtime[r.paneId]?.status
          return st === 'running' || st === 'starting' || st === 'background'
        }).length
      : 0
  )
  if (!race) return null
  return (
    <div className="race-bar" role="region" aria-label="Race">
      <IconRace small />
      <span className="race-bar-t">
        Race · <span title={race.prompt}>{race.prompt}</span>
      </span>
      <span className="race-bar-n">
        {running
          ? `${running} of ${race.runners.length} working`
          : `${race.runners.length} runners`}
      </span>
      <button className="btn sm" onClick={() => actions.openRace(race.id)}>
        Compare
      </button>
    </div>
  )
}
